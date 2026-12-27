//! Saving and loading each account's notification state across runs.

use std::io::ErrorKind;
use makepad_widgets::error;
use matrix_sdk::ruma::{MilliSecondsSinceUnixEpoch, OwnedDeviceId, OwnedEventId, OwnedMxcUri, OwnedRoomId, OwnedUserId, RoomId, UserId};
use rustc_hash::{FxHashMap, FxHashSet};
use serde::{Deserialize, Serialize};
use crate::{
    notifications::{Gap, MessageBody, MessageImage, ReadTargets},
    persistence::{persistent_state_dir, write_file_atomically},
    sliding_sync::TimelineKind,
};

const NOTIFICATIONS_STATE_FILE_NAME: &str = "notifications.json";

/// The events each room already handled, what the app badge counts, the pending invites and what each
/// notification showed, as saved for one account.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct SavedNotificationsState {
    /// The newest events handled in each room, oldest first.
    #[serde(default)]
    pub handled_events: FxHashMap<OwnedRoomId, Vec<HandledEvent>>,
    /// The joined rooms the app badge counts.
    #[serde(default)]
    pub badge_rooms: FxHashSet<OwnedRoomId>,
    /// The pending invites in the order we keep them, along with whether the user has seen each one.
    #[serde(default)]
    pub invites: Vec<(OwnedRoomId, bool)>,
    /// What each room's notifications showed when they were last posted, together.
    #[serde(default)]
    pub posted_events: FxHashMap<OwnedRoomId, ReadTargets>,
    /// The messages each room's notifications showed when they were last posted, each one's oldest first.
    #[serde(default)]
    pub posted_messages: FxHashMap<OwnedRoomId, Vec<SavedMessage>>,
    /// Whether each thread had a notification of its own. Before that, a room's notification showed its threads'
    /// messages too, so all that a room's notifications showed belongs to the one of its main timeline.
    #[serde(default)]
    pub has_thread_notifications: bool,
    /// When Robrix asked for the last sync that came in, which brought everything the homeserver had by then,
    /// or `None` if none came in yet since Robrix saves this.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_sync_time: Option<MilliSecondsSinceUnixEpoch>,
    /// The events from before the user logged in, or `None` if they did that before Robrix saved this.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub login_history: Option<LoginHistory>,
    /// The rooms where syncs left a gap that Robrix didn't get to load, so the new messages in it haven't notified the user yet.
    #[serde(default, skip_serializing_if = "FxHashMap::is_empty")]
    pub gaps: FxHashMap<OwnedRoomId, Gap>,
    /// The IDs of the notifications that the OS may not have gotten yet, so the next run posts them again.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unconfirmed_ids: Vec<String>,
}

impl SavedNotificationsState {
    /// Returns what each timeline's notification showed when it was last posted.
    pub fn get_posted_events(&self) -> FxHashMap<TimelineKind, ReadTargets> {
        let mut posted_events = FxHashMap::default();
        for (room_id, read_targets) in &self.posted_events {
            let main_timeline = TimelineKind::MainRoom { room_id: room_id.clone() };
            if !self.has_thread_notifications {
                posted_events.insert(main_timeline, read_targets.clone());
                continue;
            }
            if read_targets.main.is_some() {
                posted_events.insert(main_timeline, read_targets.for_timeline(None));
            }
            for thread in &read_targets.threads {
                let timeline = TimelineKind::new(room_id.clone(), Some(thread.root_event_id.clone()));
                posted_events.insert(timeline, read_targets.for_timeline(Some(&thread.root_event_id)));
            }
        }
        posted_events
    }

    /// Returns the messages each timeline's notification showed when it was last posted, oldest first.
    pub fn get_posted_messages(&self) -> FxHashMap<TimelineKind, Vec<SavedMessage>> {
        let mut posted_messages: FxHashMap<TimelineKind, Vec<SavedMessage>> = FxHashMap::default();
        for (room_id, messages) in &self.posted_messages {
            for message in messages {
                let thread_root_event_id = message.thread_root_event_id.clone().filter(|_| self.has_thread_notifications);
                let timeline = TimelineKind::new(room_id.clone(), thread_root_event_id);
                posted_messages.entry(timeline).or_default().push(message.clone());
            }
        }
        posted_messages
    }

    /// Sets what each timeline's notification showed when it was last posted.
    pub fn set_posted(
        &mut self,
        posted_events: &FxHashMap<TimelineKind, ReadTargets>,
        posted_messages: &FxHashMap<TimelineKind, Vec<SavedMessage>>,
    ) {
        self.posted_events.clear();
        // A main timeline's notification from before threads had their own can show threads too,
        // so the threads' own notifications go last, which replace what that showed of them.
        let mut timelines: Vec<(&TimelineKind, &ReadTargets)> = posted_events.iter().collect();
        timelines.sort_by_key(|(timeline, _)| timeline.thread_root_event_id().is_some());
        for (timeline, read_targets) in timelines {
            let room_targets = self.posted_events.entry(timeline.room_id().clone()).or_default();
            room_targets.main = room_targets.main.take().or_else(|| read_targets.main.clone());
            for thread in &read_targets.threads {
                room_targets.threads.retain(|room_thread| room_thread.root_event_id != thread.root_event_id);
                room_targets.threads.push(thread.clone());
            }
        }
        self.posted_messages.clear();
        for (timeline, messages) in posted_messages {
            self.posted_messages.entry(timeline.room_id().clone()).or_default().extend(messages.iter().cloned());
        }
        self.has_thread_notifications = true;
    }
}

/// The events from before the user logged in, which never notify them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoginHistory {
    /// The device that the login made. Logging in again makes a new one.
    pub device_id: OwnedDeviceId,
    /// When the newest of them was sent, or `None` if there are none that a sync can still bring.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<MilliSecondsSinceUnixEpoch>,
}

impl LoginHistory {
    /// Returns whether an event sent at this time is one of them.
    pub fn contains(&self, sent_at: MilliSecondsSinceUnixEpoch) -> bool {
        self.until.is_some_and(|until| sent_at <= until)
    }
}

/// An event that a room already handled.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "SavedHandledEvent")]
pub struct HandledEvent {
    pub event_id: OwnedEventId,
    /// When it was sent, if we know that.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sent_at: Option<MilliSecondsSinceUnixEpoch>,
    /// Whether we showed it in a notification, or `false` if we decided not to.
    pub was_shown: bool,
}

/// A handled event the way any version of Robrix saved it.
#[derive(Deserialize)]
#[serde(untagged)]
enum SavedHandledEvent {
    /// How it was before Robrix saved more than their IDs.
    OnlyId(OwnedEventId),
    Full {
        event_id: OwnedEventId,
        #[serde(default)]
        sent_at: Option<MilliSecondsSinceUnixEpoch>,
        #[serde(default)]
        was_shown: bool,
    },
}

impl From<SavedHandledEvent> for HandledEvent {
    fn from(saved: SavedHandledEvent) -> Self {
        match saved {
            // Most of them were shown.
            SavedHandledEvent::OnlyId(event_id) => Self { event_id, sent_at: None, was_shown: true },
            SavedHandledEvent::Full { event_id, sent_at, was_shown } => Self { event_id, sent_at, was_shown },
        }
    }
}

/// A message a notification showed, saved so a later run can show it again.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedMessage {
    pub event_id: OwnedEventId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_root_event_id: Option<OwnedEventId>,
    #[serde(default)]
    pub is_mention: bool,
    /// The name of the image file the notification showed with it, which we keep while the OS may still show it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_file: Option<String>,
    /// What the notification showed for it, so the notification service extension can show it again
    /// along with a new message, and so we can show it again before our event cache has its event.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<SavedMessageContent>,
}

/// What a notification showed for one of its messages.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedMessageContent {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) tap_event_id: Option<OwnedEventId>,
    pub(crate) sender_id: OwnedUserId,
    pub(crate) sender_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) sender_avatar_uri: Option<OwnedMxcUri>,
    pub(crate) body: MessageBody,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) image: Option<MessageImage>,
    pub(crate) timestamp: MilliSecondsSinceUnixEpoch,
    /// The session of a message we couldn't decrypt yet, which the notification service extension saves for us.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) session_id: Option<String>,
}

/// Loads the given account's saved notification state, or `None` if there isn't a valid one.
pub async fn load_notifications_state(user_id: &UserId) -> Option<SavedNotificationsState> {
    let path = persistent_state_dir(user_id).join(NOTIFICATIONS_STATE_FILE_NAME);
    let bytes = match tokio::fs::read(&path).await {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == ErrorKind::NotFound => return None,
        Err(e) => {
            error!("Failed to read the notifications state from {}: {e}", path.display());
            return None;
        }
    };
    serde_json::from_slice(&bytes)
        .inspect_err(|e| error!("Failed to parse the notifications state in {}: {e}", path.display()))
        .ok()
}

/// Saves the given account's notification state, replacing the saved file only once it's fully written.
pub async fn save_notifications_state(user_id: &UserId, state: &SavedNotificationsState) -> anyhow::Result<()> {
    let path = persistent_state_dir(user_id).join(NOTIFICATIONS_STATE_FILE_NAME);
    write_file_atomically(&path, &serde_json::to_vec(state)?, false).await?;
    Ok(())
}

/// Deletes the given account's saved notification state, if there is one.
pub async fn delete_notifications_state(user_id: &UserId) {
    let path = persistent_state_dir(user_id).join(NOTIFICATIONS_STATE_FILE_NAME);
    if let Err(e) = tokio::fs::remove_file(&path).await && e.kind() != ErrorKind::NotFound {
        error!("Failed to delete the notifications state at {}: {e}", path.display());
    }
}

/// Takes `room_id` out of the saved badge, returning the saved state if that changed it.
pub async fn remove_room_from_saved_badge(user_id: &UserId, room_id: &RoomId) -> Option<SavedNotificationsState> {
    let mut state = load_notifications_state(user_id).await?;
    if !state.badge_rooms.remove(room_id) { return None }
    if let Err(e) = save_notifications_state(user_id, &state).await {
        error!("Failed to save the notifications state without room {room_id}: {e}");
    }
    Some(state)
}
