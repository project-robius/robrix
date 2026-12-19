//! Saving and loading each account's notification state across runs.

use std::{collections::VecDeque, io::ErrorKind};
use makepad_widgets::error;
use matrix_sdk::ruma::{MilliSecondsSinceUnixEpoch, OwnedEventId, OwnedMxcUri, OwnedRoomId, OwnedUserId, RoomId, UserId};
use rustc_hash::{FxHashMap, FxHashSet};
use serde::{Deserialize, Serialize};
use crate::{
    notifications::{MessageBody, MessageImage, ReadTargets},
    persistence::{persistent_state_dir, write_file_atomically},
};

const NOTIFICATIONS_STATE_FILE_NAME: &str = "notifications.json";

/// The events each room already handled, what the app badge counts, the pending invites and what each
/// notification showed, as saved for one account.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct SavedNotificationsState {
    /// The newest events handled in each room, oldest first.
    #[serde(default)]
    pub handled_events: FxHashMap<OwnedRoomId, VecDeque<OwnedEventId>>,
    /// The joined rooms the app badge counts.
    #[serde(default)]
    pub badge_rooms: FxHashSet<OwnedRoomId>,
    /// The pending invites in the order we keep them, along with whether the user has seen each one.
    #[serde(default)]
    pub invites: Vec<(OwnedRoomId, bool)>,
    /// What each room's notification showed when it was last posted.
    #[serde(default)]
    pub posted_events: FxHashMap<OwnedRoomId, ReadTargets>,
    /// The messages each room's notification showed when it was last posted, oldest first.
    #[serde(default)]
    pub posted_messages: FxHashMap<OwnedRoomId, Vec<SavedMessage>>,
}

/// A message a room's notification showed, saved so a later run can show it again.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedMessage {
    pub event_id: OwnedEventId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_root_event_id: Option<OwnedEventId>,
    #[serde(default)]
    pub is_mention: bool,
    #[serde(default)]
    pub is_noisy: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_targets: Option<ReadTargets>,
    /// The name of the image file the notification showed with it, which we keep while the OS may still show it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_file: Option<String>,
    /// What the notification showed for it, so the notification service extension can show it again
    /// along with a new message, and so we can show it again before our event cache has its event.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<SavedMessageContent>,
}

/// What a room's notification showed for one of its messages.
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
