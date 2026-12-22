//! Keeps what the user typed in their rejected edits, even if Robrix gets restarted, so they can try again.

use makepad_widgets::{SignalToUI, warning};
use matrix_sdk::{Client, Room, serde_helpers::extract_thread_root, store::SerializableEventContent};
use ruma::{
    OwnedEventId, OwnedTransactionId, UserId,
    events::{
        AnyMessageLikeEventContent, Mentions,
        poll::unstable_start::{UnstablePollStartContentBlock, UnstablePollStartEventContent},
        room::message::Relation,
    },
};
use serde::{Deserialize, Serialize};
use crate::{
    home::room_screen::TimelineUpdate,
    sliding_sync::{TimelineKind, get_room_event_cache, get_timeline_and_sender},
    utils,
};
use super::NotificationKey;

/// Where the SDK's store keeps the user's rejected edits.
const REJECTED_EDITS_KEY: &[u8] = b"robrix_rejected_edits";

/// An edit that was rejected, which we keep until the user has sent it again or given up on it.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RejectedEdit {
    /// The ID of the request that was rejected. If the user tries again and that gets rejected too, that's another edit.
    pub transaction_id: OwnedTransactionId,
    /// The timeline that has the edited message.
    pub timeline_kind: TimelineKind,
    /// The message or poll that was edited.
    pub event_id: OwnedEventId,
    /// What the user typed, in Markdown. For a poll, that's its question and answers in plain text.
    pub text: String,
    /// Who that text mentions.
    pub mentions: Mentions,
    /// The poll as the user edited it, if this is an edit of a poll.
    pub poll: Option<UnstablePollStartContentBlock>,
}

impl RejectedEdit {
    /// Returns `None` if the rejected request with the given content isn't an edit.
    pub(crate) async fn new(room: &Room, transaction_id: OwnedTransactionId, content: &SerializableEventContent) -> Option<Self> {
        let (event_id, text, mentions, poll) = match content.deserialize().ok()? {
            AnyMessageLikeEventContent::RoomMessage(message) => {
                let Some(Relation::Replacement(edit)) = message.relates_to else { return None };
                let text = utils::markdown_from_message(&edit.new_content.msgtype);
                (edit.event_id, text, edit.new_content.mentions.unwrap_or_default(), None)
            }
            AnyMessageLikeEventContent::UnstablePollStart(UnstablePollStartEventContent::Replacement(edit)) => {
                let edit = edit.relates_to;
                (edit.event_id, edit.new_content.text.unwrap_or_default(), Mentions::new(), Some(edit.new_content.poll_start))
            }
            _ => return None,
        };
        // An edit doesn't say which thread its message is in.
        let message = match get_room_event_cache(&room.client(), room.room_id()).await {
            Some((event_cache, _drop_handles)) => event_cache.find_event(&event_id).await.ok().flatten(),
            None => None,
        };
        let thread_root_event_id = message.and_then(|message| extract_thread_root(message.raw()));
        Some(Self {
            transaction_id,
            timeline_kind: TimelineKind::new(room.room_id().to_owned(), thread_root_event_id),
            event_id,
            text,
            mentions,
            poll,
        })
    }

    pub(crate) fn get_key(&self, own_user_id: &UserId) -> NotificationKey {
        NotificationKey::RejectedEdit {
            user_id: own_user_id.to_owned(),
            timeline: self.timeline_kind.clone(),
            transaction_id: self.transaction_id.clone(),
        }
    }

    /// Passes this edit to its timeline, which puts it back in the editor once it has loaded the edited message,
    /// or for a poll, once the user edits that poll again.
    /// Returns whether it already has.
    pub(crate) async fn return_to_timeline(&self) -> bool {
        // If the timeline isn't loaded, it asks for its rejected edits once it is.
        let Some((timeline, sender)) = get_timeline_and_sender(&self.timeline_kind) else { return false };
        let _ = sender.send(TimelineUpdate::EditRejected(self.clone()));
        SignalToUI::set_ui_signal();
        timeline.item_by_event_id(&self.event_id).await.is_some()
    }
}

pub(crate) async fn load_rejected_edits(client: &Client) -> Vec<RejectedEdit> {
    match client.state_store().get_custom_value(REJECTED_EDITS_KEY).await {
        Ok(edits) => edits.and_then(|edits| serde_json::from_slice(&edits).ok()).unwrap_or_default(),
        Err(e) => {
            warning!("Couldn't load the rejected edits: {e}");
            Vec::new()
        }
    }
}

pub(crate) async fn save_rejected_edits(client: &Client, edits: &[RejectedEdit]) {
    let Ok(value) = serde_json::to_vec(edits) else { return };
    if let Err(e) = client.state_store().set_custom_value_no_read(REJECTED_EDITS_KEY, value).await {
        warning!("Couldn't save the rejected edits: {e}");
    }
}
