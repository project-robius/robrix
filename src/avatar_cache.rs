use std::{cell::RefCell, sync::Arc};
use hashbrown::hash_map::{HashMap, RawEntryMut};
use crossbeam_queue::SegQueue;
use makepad_widgets::{Cx, SignalToUI};
use matrix_sdk::ruma::OwnedMxcUri;

use crate::{sliding_sync::{submit_async_request, MatrixRequest}, utils::stringify_matrix_error};


thread_local! {
    /// A cache of Avatar images, indexed by Matrix URI.
    ///
    /// To be of any use, this cache must only be accessed by the main UI thread.
    static AVATAR_NEW_CACHE: RefCell<HashMap<OwnedMxcUri, AvatarCacheEntry>> = RefCell::new(HashMap::new());
}

/// An entry in the avatar cache.
#[derive(Clone)]
pub enum AvatarCacheEntry {
    Loaded(Arc<[u8]>),
    Requested,
    /// Holds the reason why, see [`stringify_matrix_error()`].
    Failed(&'static str),
}

pub struct AvatarUpdate {
    pub mxc_uri: OwnedMxcUri,
    pub avatar_data: Result<Arc<[u8]>, matrix_sdk::Error>,
}

/// The queue of avatar updates waiting to be processed by the UI thread's event handler.
static PENDING_AVATAR_UPDATES: SegQueue<AvatarUpdate> = SegQueue::new();

/// Enqueues a new avatar update and signals the UI to refresh any avatars that need it.
fn enqueue_avatar_update(update: AvatarUpdate) {
    PENDING_AVATAR_UPDATES.push(update);
    SignalToUI::set_ui_signal();
}

/// Processes all pending avatar updates in the queue.
///
/// Triggers a redraw if any updates arrived.
///
/// The App calls this upon every Signal, before any widget handles that Signal.
pub fn process_avatar_updates(cx: &mut Cx) {
    let mut should_redraw = false;
    AVATAR_NEW_CACHE.with_borrow_mut(|cache| {
        while let Some(update) = PENDING_AVATAR_UPDATES.pop() {
            cache.insert(
                update.mxc_uri,
                match update.avatar_data {
                    Ok(data) => AvatarCacheEntry::Loaded(data),
                    Err(e) => AvatarCacheEntry::Failed(stringify_matrix_error(&e)),
                },
            );
            should_redraw = true;
        }
    });
    if should_redraw {
        cx.redraw_all();
    }
}

/// Returns the cached avatar for the given Matrix URI if it exists,
/// or submits a request to fetch it from the server if it isn't already cached.
///
/// If a request has already been submitted, it will not re-submit a duplicate request
/// and will simply return `AvatarCacheEntry::Requested`.
///
/// This function requires passing in a reference to `Cx`,
/// which isn't used, but acts as a guarantee that this function
/// must only be called by the main UI thread.
pub fn get_or_fetch_avatar(
    _cx: &mut Cx,
    avatar_uri: &OwnedMxcUri,
) -> AvatarCacheEntry {
    AVATAR_NEW_CACHE.with_borrow_mut(|cache| {
        match cache.raw_entry_mut().from_key(avatar_uri) {
            RawEntryMut::Occupied(occupied) => occupied.get().clone(),
            RawEntryMut::Vacant(vacant) => {
                vacant.insert(avatar_uri.clone(), AvatarCacheEntry::Requested);
                submit_async_request(MatrixRequest::FetchAvatar {
                    mxc_uri: avatar_uri.clone(),
                    on_fetched: enqueue_avatar_update,
                });
                AvatarCacheEntry::Requested
            }
        }
    })
}

/// Allows the given avatar to be re-fetched if we previously failed to fetch it.
pub fn forget_failed_avatar(_cx: &mut Cx, avatar_uri: &OwnedMxcUri) {
    AVATAR_NEW_CACHE.with_borrow_mut(|cache| {
        if matches!(cache.get(avatar_uri), Some(AvatarCacheEntry::Failed(_))) {
            cache.remove(avatar_uri);
        }
    });
}

/// Removes all `Requested` and `Failed` entries from the avatar cache,
/// allowing them to be re-fetched.
///
/// This should be called when the app transitions from offline back to online,
/// because any in-flight requests that were submitted while offline have likely
/// failed, leaving stale entries that permanently block re-fetching.
pub fn clear_all_pending_and_failed_requests() {
    AVATAR_NEW_CACHE.with_borrow_mut(|cache| {
        cache.retain(|_, entry| matches!(entry, AvatarCacheEntry::Loaded(_)));
    });
}

/// Clears cached avatars.
/// This function requires passing in a reference to `Cx`,
/// which acts as a guarantee that this function must only be called by the main UI thread.
pub fn clear_avatar_cache(_cx: &mut Cx) {
    AVATAR_NEW_CACHE.with_borrow_mut(|cache| {
        cache.clear();
    });
}
