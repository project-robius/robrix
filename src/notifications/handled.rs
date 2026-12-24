//! The events each room already handled, so no event notifies twice, plus which ones came before the user logged in.

use makepad_widgets::error;
use matrix_sdk::{Client, latest_events::LatestEventValue, serde_helpers::extract_timestamp};
use robius_notifications::MAX_CONVERSATION_MESSAGES;
use ruma::{EventId, MilliSecondsSinceUnixEpoch, OwnedEventId, OwnedRoomId, RoomId};
use rustc_hash::FxHashMap;
use crate::persistence::{HandledEvent, LoginHistory, SavedNotificationsState, save_notifications_state};
use super::{NotificationKey, pushed::{delete_pushed_event_files, merge_by_time}, task::NotificationsTaskState};

/// How many handled events each room remembers, which is the most messages that a notification can show.
/// A sliding sync reset or a room re-subscription sends us fewer again.
const MAX_HANDLED_EVENTS_PER_ROOM: usize = MAX_CONVERSATION_MESSAGES;
/// How long after we have every room their older events can still come in, since the rooms list only subscribes
/// to each room then. It's also longer than the notification service extension looks back from the last sync.
const HISTORY_TIMEOUT_MILLIS: u32 = 5 * 60 * 1000;

/// The events we already handled in each room, and which events are too old to notify.
pub(crate) struct HandledEvents {
    /// The newest events handled in each room, oldest first.
    rooms: FxHashMap<OwnedRoomId, Vec<HandledEvent>>,
    /// Which events came before the user logged in. After a fresh login, we only know once the first sync is in.
    login_history: Option<LoginHistory>,
    /// When a sync first brought us up to date in every room since we started.
    has_every_room_since: Option<MilliSecondsSinceUnixEpoch>,
    /// When we asked for the last sync of every room that came in, which brought everything the homeserver had by then.
    pub last_sync_time: Option<MilliSecondsSinceUnixEpoch>,
    has_unsaved_sync_time: bool,
    /// When we asked for the sync that's under way.
    next_sync_time: Option<MilliSecondsSinceUnixEpoch>,
    pub has_unsaved_changes: bool,
}

/// Returns which events came before the user logged in, going by what we saved last time,
/// or `None` after a fresh login, since we only know once the first sync is in.
///
/// Only call it before the sync starts.
pub(crate) fn get_login_history(client: &Client, saved: &SavedNotificationsState) -> Option<LoginHistory> {
    let device_id = client.device_id()?;
    match &saved.login_history {
        Some(login_history) => (login_history.device_id == device_id).then(|| login_history.clone()),
        // The user logged in before Robrix saved this, unless there are no rooms yet.
        None => (!client.rooms().is_empty()).then(|| LoginHistory { device_id: device_id.to_owned(), until: None }),
    }
}

impl HandledEvents {
    /// Starts from what we saved last time.
    pub(crate) fn new(
        rooms: FxHashMap<OwnedRoomId, Vec<HandledEvent>>,
        last_sync_time: Option<MilliSecondsSinceUnixEpoch>,
        login_history: Option<LoginHistory>,
    ) -> Self {
        Self {
            rooms,
            login_history,
            has_every_room_since: None,
            last_sync_time,
            has_unsaved_sync_time: false,
            next_sync_time: None,
            has_unsaved_changes: false,
        }
    }

    pub(crate) fn is_handled(&self, room_id: &RoomId, event_id: &EventId) -> bool {
        self.rooms.get(room_id).is_some_and(|events| events.iter().any(|handled| handled.event_id == event_id))
    }

    /// Returns whether we remember showing the event in a notification.
    pub(crate) fn was_shown(&self, room_id: &RoomId, event_id: &EventId) -> bool {
        self.rooms.get(room_id).is_some_and(|events| events.iter().any(|handled| handled.was_shown && handled.event_id == event_id))
    }

    /// Returns the newest events that we handled in the room, oldest first.
    pub(crate) fn get_handled_events(&self, room_id: &RoomId) -> Vec<OwnedEventId> {
        self.rooms.get(room_id).into_iter().flatten().map(|handled| handled.event_id.clone()).collect()
    }

    /// Returns when the newest event that we handled in the room was sent.
    pub(crate) fn get_last_handled_time(&self, room_id: &RoomId) -> Option<MilliSecondsSinceUnixEpoch> {
        self.rooms.get(room_id)?.iter().filter_map(|handled| handled.sent_at).max()
    }

    /// Returns the oldest event that we remember handling in the room, or `None` if we haven't forgotten any older ones.
    pub(crate) fn get_oldest_remembered_event(&self, room_id: &RoomId) -> Option<&EventId> {
        let events = self.rooms.get(room_id).filter(|events| events.len() >= MAX_HANDLED_EVENTS_PER_ROOM)?;
        events.first().map(|oldest| &*oldest.event_id)
    }

    /// Remembers that we handled an event, which came before the last `num_newer_events` handled ones in the room.
    pub(crate) fn mark_event_as_handled(&mut self, room_id: &RoomId, event: HandledEvent, num_newer_events: usize) {
        if self.is_handled(room_id, &event.event_id) { return }
        let events = self.rooms.entry(room_id.to_owned()).or_default();
        events.insert(events.len().saturating_sub(num_newer_events), event);
        self.forget_oldest_events(room_id);
    }

    /// Remembers that we handled these events, which are oldest first, going by when they were sent.
    pub(crate) fn mark_events_as_handled(&mut self, room_id: &RoomId, events: impl IntoIterator<Item = HandledEvent>) {
        if merge_by_time(self.rooms.entry(room_id.to_owned()).or_default(), events) {
            self.forget_oldest_events(room_id);
        }
    }

    fn forget_oldest_events(&mut self, room_id: &RoomId) {
        if let Some(events) = self.rooms.get_mut(room_id) {
            events.drain(..events.len().saturating_sub(MAX_HANDLED_EVENTS_PER_ROOM));
        }
        self.has_unsaved_changes = true;
    }

    /// Remembers that a sync just came in, right after which we ask for the next one.
    ///
    /// The new time alone is no reason to save our state after each sync, so it goes with the next change, or once
    /// the user leaves.
    pub(crate) fn record_sync(&mut self, has_every_room: bool) {
        let now = MilliSecondsSinceUnixEpoch::now();
        let asked_at = self.next_sync_time.replace(now);
        if !has_every_room { return }
        let has_every_room_since = *self.has_every_room_since.get_or_insert(now);
        let Some(asked_at) = asked_at else { return };
        self.last_sync_time = Some(asked_at);
        self.has_unsaved_sync_time = true;
        // From now on, everything that comes in is new, even if its time says otherwise.
        if asked_at.get().saturating_sub(has_every_room_since.get()) >= HISTORY_TIMEOUT_MILLIS.into()
            && self.login_history.as_mut().is_some_and(|login_history| login_history.until.take().is_some())
        {
            self.has_unsaved_changes = true;
        }
    }

    /// Returns whether an event sent at `timestamp` came before the user logged in.
    ///
    /// The `timestamp` is the event's `origin_server_ts`, capped at the current time.
    pub(crate) fn is_history(&self, timestamp: MilliSecondsSinceUnixEpoch) -> bool {
        self.login_history.as_ref().is_none_or(|login_history| login_history.contains(timestamp))
    }

    /// Returns whether the user just logged in, so everything is history until the first sync is in.
    pub(crate) fn is_waiting_for_first_sync(&self) -> bool {
        self.login_history.is_none()
    }

    /// After a fresh login, makes everything up to the newest event we know of into history.
    ///
    /// A room's newest event is only known once the rooms list subscribes to it, so the first sync's events count too.
    pub(crate) fn set_login_history(
        &mut self,
        client: &Client,
        first_sync_timestamps: impl Iterator<Item = MilliSecondsSinceUnixEpoch>,
    ) {
        let Some(device_id) = client.device_id() else { return };
        let until = get_newest_event_timestamps(client).chain(first_sync_timestamps).max();
        self.login_history = Some(LoginHistory { device_id: device_id.to_owned(), until });
        self.has_unsaved_changes = true;
    }

    /// Drops what we know about a room we're no longer in.
    pub(crate) fn remove_room(&mut self, room_id: &RoomId) {
        self.has_unsaved_changes |= self.rooms.remove(room_id).is_some();
    }
}

impl NotificationsTaskState {
    /// Starts saving the handled events, the gaps, the badge, the invites, and what each notification showed,
    /// in the background if any changed.
    ///
    /// A write that's still running has older data, so we only start the next one after it.
    /// After a fresh login, we don't save anything before the first sync, since the next run has to know what's history too.
    pub(crate) fn save_state_if_changed(&mut self) {
        if self.state_write.is_some()
            || self.handled.is_waiting_for_first_sync()
            || !(self.handled.has_unsaved_changes
                || self.gaps.has_unsaved_changes
                || self.badge.has_unsaved_changes
                || self.invites.has_unsaved_changes
                || self.has_unsaved_posted_events)
        {
            return;
        }
        self.handled.has_unsaved_changes = false;
        self.handled.has_unsaved_sync_time = false;
        self.gaps.has_unsaved_changes = false;
        self.badge.has_unsaved_changes = false;
        self.invites.has_unsaved_changes = false;
        self.has_unsaved_posted_events = false;
        let mut state = SavedNotificationsState {
            handled_events: self.handled.rooms.clone(),
            last_sync_time: self.handled.last_sync_time,
            login_history: self.handled.login_history.clone(),
            gaps: self.gaps.to_saved(),
            unconfirmed_ids: self.unconfirmed_posts.keys().map(NotificationKey::to_notification_id).collect(),
            badge_rooms: self.badge.rooms.clone(),
            invites: self.invites.pending.iter().map(|invite| (invite.room_id.clone(), invite.is_seen)).collect(),
            ..SavedNotificationsState::default()
        };
        state.set_posted(&self.posted_events, &self.posted_messages);
        let user_id = self.own_user_id.clone();
        let pushed_event_files = self.pushed_event_files.clone();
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
fn get_newest_event_timestamps(client: &Client) -> impl Iterator<Item = MilliSecondsSinceUnixEpoch> {
    let now = MilliSecondsSinceUnixEpoch::now();
    client.rooms().into_iter().filter_map(move |room| {
        let LatestEventValue::Remote(event) = room.latest_event() else { return None };
        event.timestamp_raw().or_else(|| extract_timestamp(event.raw(), now))
    })
}
