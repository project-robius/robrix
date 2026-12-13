//! A cache of the devices (sessions) that users are logged in on, indexed by user ID.
//!
//! The cache is only accessible from the main UI thread.

use crossbeam_queue::SegQueue;
use makepad_widgets::{Cx, SignalToUI};
use matrix_sdk::{encryption::identities::Device, ruma::{OwnedDeviceId, OwnedUserId, UserId}, Client};
use rustc_hash::{FxBuildHasher, FxHashMap};
use std::{cell::RefCell, collections::{hash_map::Entry, BTreeSet}, rc::Rc};

use crate::sliding_sync::{submit_async_request, MatrixRequest};

thread_local! {
    /// The devices of each user that the UI has asked about, indexed by user ID.
    static USER_DEVICES_CACHE: RefCell<FxHashMap<OwnedUserId, UserDevicesCacheEntry>> = const { RefCell::new(FxHashMap::with_hasher(FxBuildHasher)) };
}

enum UserDevicesCacheEntry {
    /// We're fetching this user's devices for the first time.
    Requested,
    /// The user's devices, which we'll re-fetch the next time they're shown if they're `is_stale`.
    Loaded {
        devices: Rc<[UserDevice]>,
        is_stale: bool,
    },
    /// We couldn't get this user's devices, which we'll retry the next time they're refreshed.
    Failed,
}

/// A device (session) that a user is logged in on.
#[derive(Clone, Debug)]
pub struct UserDevice {
    pub device_id: OwnedDeviceId,
    /// The device's name, which many homeservers don't share with other users.
    pub display_name: Option<String>,
    /// Whether this device's owner has verified it, or we verified it ourselves.
    pub is_verified: bool,
    /// Whether this is the device that we're logged in on right now.
    pub is_this_device: bool,
}
impl UserDevice {
    pub fn new(device: &Device, client: &Client) -> Self {
        let is_ours = client.user_id() == Some(device.user_id());
        Self {
            device_id: device.device_id().to_owned(),
            display_name: device.display_name()
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .map(ToOwned::to_owned),
            // We always trust the keys of the device we're logged in on,
            // so only our own cross-signing identity can verify one of our devices.
            is_verified: device.is_cross_signed_by_owner() || (!is_ours && device.is_locally_trusted()),
            is_this_device: is_ours && client.device_id() == Some(device.device_id()),
        }
    }
}

/// What the cache knows about a user's devices.
#[derive(Clone, Debug)]
pub enum UserDevicesState {
    /// We're fetching the user's devices for the first time.
    Loading,
    /// The user's devices, which can be empty.
    Loaded(Rc<[UserDevice]>),
    /// We couldn't get the user's devices.
    Failed,
}

/// Returns the given user's cached devices, fetching them in the background if they're missing or stale.
pub fn get_or_fetch_user_devices(_cx: &mut Cx, user_id: &UserId) -> UserDevicesState {
    USER_DEVICES_CACHE.with_borrow_mut(|cache| match cache.entry(user_id.to_owned()) {
        Entry::Occupied(mut entry) => match entry.get_mut() {
            UserDevicesCacheEntry::Requested => UserDevicesState::Loading,
            UserDevicesCacheEntry::Loaded { devices, is_stale } => {
                if *is_stale {
                    *is_stale = false;
                    // The store already has their latest devices, so there's no need to ask the server again.
                    submit_async_request(MatrixRequest::GetUserDevices { user_id: user_id.to_owned(), query_server: false });
                }
                UserDevicesState::Loaded(devices.clone())
            }
            UserDevicesCacheEntry::Failed => UserDevicesState::Failed,
        },
        Entry::Vacant(entry) => {
            entry.insert(UserDevicesCacheEntry::Requested);
            submit_async_request(MatrixRequest::GetUserDevices { user_id: user_id.to_owned(), query_server: true });
            UserDevicesState::Loading
        }
    })
}

/// Fetches the given user's latest devices from the server in the background,
/// still showing their cached devices (if any) in the meantime.
pub fn refresh_user_devices(_cx: &mut Cx, user_id: &UserId) {
    USER_DEVICES_CACHE.with_borrow_mut(|cache| {
        match cache.get_mut(user_id) {
            // That request will already get their latest devices.
            Some(UserDevicesCacheEntry::Requested) => return,
            Some(UserDevicesCacheEntry::Loaded { is_stale, .. }) => *is_stale = false,
            Some(entry @ UserDevicesCacheEntry::Failed) => *entry = UserDevicesCacheEntry::Requested,
            None => { cache.insert(user_id.to_owned(), UserDevicesCacheEntry::Requested); }
        }
        submit_async_request(MatrixRequest::GetUserDevices { user_id: user_id.to_owned(), query_server: true });
    });
}

/// The queue of device updates waiting to be processed by the UI thread's event handler.
static PENDING_USER_DEVICES_UPDATES: SegQueue<UserDevicesUpdate> = SegQueue::new();

/// Enqueues a new device update and signals the UI that an update is available.
pub fn enqueue_user_devices_update(update: UserDevicesUpdate) {
    PENDING_USER_DEVICES_UPDATES.push(update);
    SignalToUI::set_ui_signal();
}

pub enum UserDevicesUpdate {
    /// The latest devices of this user.
    Fetched {
        user_id: OwnedUserId,
        devices: Vec<UserDevice>,
    },
    /// We couldn't get the devices of this user.
    FetchFailed {
        user_id: OwnedUserId,
    },
    /// The devices of these users may have changed.
    Changed(BTreeSet<OwnedUserId>),
    /// Any user's devices may have changed, e.g., because a device was deleted,
    /// but we don't know whose it was.
    AllChanged,
}

/// Emitted after users' devices were updated in the cache,
/// so that every widget showing a user's devices can redraw them.
///
/// This is NOT a widget action.
#[derive(Debug)]
pub struct UserDevicesUpdated;

/// Processes all pending device updates, emitting [`UserDevicesUpdated`] if there were any.
///
/// The App calls this upon every Signal, before any widget handles that Signal.
pub fn process_user_devices_updates(cx: &mut Cx) {
    let mut has_updates = false;
    USER_DEVICES_CACHE.with_borrow_mut(|cache| {
        while let Some(update) = PENDING_USER_DEVICES_UPDATES.pop() {
            has_updates = true;
            match update {
                UserDevicesUpdate::Fetched { user_id, devices } => {
                    // Fetching a user's devices clears their `is_stale` flag, so if it's set,
                    // their devices changed during this fetch, which may have missed those changes.
                    let is_stale = matches!(cache.get(&user_id), Some(UserDevicesCacheEntry::Loaded { is_stale: true, .. }));
                    cache.insert(user_id, UserDevicesCacheEntry::Loaded { devices: devices.into(), is_stale });
                }
                // Keep showing the devices we already have, if any.
                UserDevicesUpdate::FetchFailed { user_id } => {
                    if let Some(entry @ UserDevicesCacheEntry::Requested) = cache.get_mut(&user_id) {
                        *entry = UserDevicesCacheEntry::Failed;
                    }
                }
                UserDevicesUpdate::Changed(user_ids) => {
                    for user_id in user_ids {
                        if let Some(UserDevicesCacheEntry::Loaded { is_stale, .. }) = cache.get_mut(&user_id) {
                            *is_stale = true;
                        }
                    }
                }
                UserDevicesUpdate::AllChanged => {
                    for entry in cache.values_mut() {
                        if let UserDevicesCacheEntry::Loaded { is_stale, .. } = entry {
                            *is_stale = true;
                        }
                    }
                }
            }
        }
    });
    if has_updates {
        cx.action(UserDevicesUpdated);
    }
}

/// Clears the cache of users' devices.
pub fn clear_user_devices_cache(_cx: &mut Cx) {
    USER_DEVICES_CACHE.with_borrow_mut(|cache| cache.clear());
}
