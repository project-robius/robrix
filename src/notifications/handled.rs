//! The events each room already handled, so no event notifies twice, plus what counts as history.

use std::collections::VecDeque;
use makepad_widgets::error;
use matrix_sdk::{Client, latest_events::LatestEventValue, serde_helpers::extract_timestamp};
use matrix_sdk_ui::room_list_service::DEFAULT_ROOM_SUBSCRIPTION_TIMELINE_LIMIT;
use ruma::{EventId, MilliSecondsSinceUnixEpoch, OwnedEventId, OwnedRoomId, RoomId};
use rustc_hash::FxHashMap;
use crate::persistence::{SavedNotificationsState, save_notifications_state};
use super::{pushed::delete_pushed_event_files, task::NotificationsTaskState};

/// How many handled events each room remembers, which is the most events
/// a sliding sync reset or a room re-subscription can send us again.
pub(crate) const MAX_HANDLED_EVENTS_PER_ROOM: usize = DEFAULT_ROOM_SUBSCRIPTION_TIMELINE_LIMIT as usize;

/// The events we already handled in each room, and which events are too old to notify.
#[derive(Default)]
pub(crate) struct HandledEvents {
    /// The newest events handled in each room, oldest first.
    rings: FxHashMap<OwnedRoomId, VecDeque<OwnedEventId>>,
    history: History,
    /// When we asked for the last sync of every room that came in, which brought everything the homeserver had by then.
    last_sync_time: Option<MilliSecondsSinceUnixEpoch>,
    has_unsaved_sync_time: bool,
    /// When we asked for the sync that's under way.
    next_sync_time: Option<MilliSecondsSinceUnixEpoch>,
    pub has_unsaved_changes: bool,
}

/// Which events came before we started notifying, so they never do.
#[derive(Default)]
enum History {
    /// We lost track of what we handled, so it's whatever each room's newest event was when we started.
    Watermarks(FxHashMap<OwnedRoomId, MilliSecondsSinceUnixEpoch>),
    /// After a fresh login, we don't know yet, since that takes the first sync.
    WaitingForFirstSync,
    /// After a fresh login, it's everything up to the newest event that the first sync brought in.
    UpTo(MilliSecondsSinceUnixEpoch),
    /// Nothing is, since we know every event this account handled.
    #[default]
    None,
}

impl HandledEvents {
    /// Starts from the events we saved last time, or treats what each room already has as history.
    pub(crate) fn new(
        client: &Client,
        saved_events: Option<FxHashMap<OwnedRoomId, VecDeque<OwnedEventId>>>,
        last_sync_time: Option<MilliSecondsSinceUnixEpoch>,
        is_fresh_login: bool,
    ) -> Self {
        let history = if is_fresh_login {
            History::WaitingForFirstSync
        } else if saved_events.is_some() {
            History::None
        } else {
            History::Watermarks(get_newest_event_timestamps(client).collect())
        };
        Self {
            rings: saved_events.unwrap_or_default(),
            history,
            last_sync_time,
            has_unsaved_sync_time: false,
            next_sync_time: None,
            has_unsaved_changes: false,
        }
    }

    pub(crate) fn is_handled(&self, room_id: &RoomId, event_id: &EventId) -> bool {
        self.rings.get(room_id).is_some_and(|ring| ring.iter().any(|id| id == event_id))
    }

    pub(crate) fn mark_event_as_handled(&mut self, room_id: &RoomId, event_id: &EventId) {
        if self.is_handled(room_id, event_id) { return }
        let ring = self.rings.entry(room_id.to_owned()).or_default();
        if ring.len() >= MAX_HANDLED_EVENTS_PER_ROOM {
            ring.pop_front();
        }
        ring.push_back(event_id.to_owned());
        self.has_unsaved_changes = true;
    }

    /// Remembers that a sync just came in, right after which we ask for the next one.
    ///
    /// The new time alone is no reason to save our state after each sync, so it goes with the next change, or once
    /// the user leaves.
    pub(crate) fn record_sync(&mut self, has_every_room: bool) {
        let asked_at = self.next_sync_time.replace(MilliSecondsSinceUnixEpoch::now());
        if has_every_room && asked_at.is_some() {
            self.last_sync_time = asked_at;
            self.has_unsaved_sync_time = true;
        }
    }

    /// Returns whether an event in the given room, sent at `timestamp`, came before we started notifying.
    ///
    /// The `timestamp` is the event's `origin_server_ts`, capped at the current time.
    pub(crate) fn is_history(&self, room_id: &RoomId, timestamp: MilliSecondsSinceUnixEpoch) -> bool {
        match &self.history {
            History::Watermarks(watermarks) => watermarks.get(room_id).is_some_and(|watermark| timestamp <= *watermark),
            History::WaitingForFirstSync => true,
            History::UpTo(boundary) => timestamp <= *boundary,
            History::None => false,
        }
    }

    pub(crate) fn is_waiting_for_first_sync(&self) -> bool {
        matches!(self.history, History::WaitingForFirstSync)
    }

    /// After a fresh login, makes everything up to the newest event we know of into history.
    ///
    /// A room's newest event is only known once the rooms list subscribes to it, so the first sync's events count too.
    pub(crate) fn set_first_sync_boundary(
        &mut self,
        client: &Client,
        first_sync_timestamps: impl Iterator<Item = MilliSecondsSinceUnixEpoch>,
    ) {
        if !self.is_waiting_for_first_sync() { return }
        self.history = get_newest_event_timestamps(client)
            .map(|(_, timestamp)| timestamp)
            .chain(first_sync_timestamps)
            .max()
            .map_or(History::None, History::UpTo);
    }

    /// Drops what we know about a room we're no longer in.
    pub(crate) fn remove_room(&mut self, room_id: &RoomId) {
        if let History::Watermarks(watermarks) = &mut self.history {
            watermarks.remove(room_id);
        }
        self.has_unsaved_changes |= self.rings.remove(room_id).is_some();
    }
}

impl NotificationsTaskState {
    /// Starts saving the handled events, the badge, the invites and what each notification showed,
    /// in the background if any changed.
    ///
    /// A write that's still running has older data, so we only start the next one after it.
    pub(crate) fn save_state_if_changed(&mut self) {
        if self.state_write.is_some()
            || !(self.handled.has_unsaved_changes
                || self.badge.has_unsaved_changes
                || self.invites.has_unsaved_changes
                || self.has_unsaved_posted_events)
        {
            return;
        }
        self.handled.has_unsaved_changes = false;
        self.handled.has_unsaved_sync_time = false;
        self.badge.has_unsaved_changes = false;
        self.invites.has_unsaved_changes = false;
        self.has_unsaved_posted_events = false;
        let mut state = SavedNotificationsState {
            handled_events: self.handled.rings.clone(),
            last_sync_time: self.handled.last_sync_time,
            badge_rooms: self.badge.rooms.clone(),
            invites: self.invites.pending.iter().map(|invite| (invite.room_id.clone(), invite.is_seen)).collect(),
            ..SavedNotificationsState::default()
        };
        state.set_posted(&self.posted_events, &self.posted_messages);
        let user_id = self.own_user_id.clone();
        let pushed_event_files = std::mem::take(&mut self.pushed_event_files);
        self.state_write = Some(tokio::spawn(async move {
            match save_notifications_state(&user_id, &state).await {
                // What the notification service extension showed is in our state now.
                Ok(()) => delete_pushed_event_files(pushed_event_files).await,
                Err(e) => error!("Failed to save the notifications state of {user_id}: {e}"),
            }
        }));
    }

    /// Waits until every change so far is saved.
    pub(crate) async fn finish_saving_state(&mut self) {
        if let Some(write) = self.state_write.take() {
            let _ = write.await;
        }
        self.handled.has_unsaved_changes |= self.handled.has_unsaved_sync_time;
        self.save_state_if_changed();
        if let Some(write) = self.state_write.take() {
            let _ = write.await;
        }
    }
}

/// Returns each room's newest event timestamp, as capped by the SDK when that event arrived.
///
/// We skip local echoes and invites, since their timestamps come from this device's clock.
fn get_newest_event_timestamps(client: &Client) -> impl Iterator<Item = (OwnedRoomId, MilliSecondsSinceUnixEpoch)> {
    let now = MilliSecondsSinceUnixEpoch::now();
    client.rooms().into_iter().filter_map(move |room| {
        let LatestEventValue::Remote(event) = room.latest_event() else { return None };
        let timestamp = event.timestamp_raw().or_else(|| extract_timestamp(event.raw(), now))?;
        Some((room.room_id().to_owned(), timestamp))
    })
}
