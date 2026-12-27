//! A background task that tells an open timeline what the user hasn't read in it yet,
//! so that they can jump there.

use std::{sync::Arc, time::Duration};
use makepad_widgets::SignalToUI;
use matrix_sdk::{Room, serde_helpers::extract_relation};
use matrix_sdk_ui::Timeline;
use ruma::{MilliSecondsSinceUnixEpoch, OwnedEventId, OwnedRoomId, events::{fully_read::FullyReadEventContent, relation::RelationType}};

use crate::{home::room_screen::TimelineUpdate, sliding_sync::{TimelineKind, get_room_event_cache}};

/// How long we hold back new mentions, so that the UI gets the messages themselves first.
///
/// Otherwise, it'd briefly offer to jump to a message that's about to show up on screen anyway.
const NEW_MENTION_DELAY: Duration = Duration::from_millis(200);

/// What the user hasn't read yet in a room or thread timeline.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Unreads {
    /// The messages that mention the user, from oldest to newest.
    /// Those of a room include the ones in its threads.
    pub mentions: Vec<UnreadMention>,
    /// Where the user stopped reading the room, which is right before the "New Messages" divider.
    /// Threads don't have one.
    ///
    /// If the read marker is on an event that the timeline doesn't show (e.g., a reaction),
    /// this is the closest one before it that it does show, once that's loaded.
    pub last_read_event_id: Option<OwnedEventId>,
    /// The event that the room's read marker is on, which only changes when the marker moves.
    pub read_marker: Option<OwnedEventId>,
    /// Whether the room has any unread messages.
    ///
    /// There may be none after `last_read_event_id`, e.g., if the user only read them in a client that doesn't move it.
    pub has_unread_messages: bool,
}

/// An unread message that mentions the user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnreadMention {
    /// The message as the timeline knows it. If an edit added the mention, this is the message that was edited.
    pub event_id: OwnedEventId,
    /// The root of the thread that the message is in, or `None` if it's in the main timeline.
    pub thread_root_event_id: Option<OwnedEventId>,
    /// When the message was sent, if known.
    pub sent_at: Option<MilliSecondsSinceUnixEpoch>,
    /// Whether an edit added the mention to the message.
    ///
    /// A read receipt on the message doesn't cover that edit, since it comes after the message.
    pub is_added_by_edit: bool,
}

impl UnreadMention {
    /// Returns the timeline that shows this message, given the room it's in.
    pub fn timeline_kind(&self, room_id: &OwnedRoomId) -> TimelineKind {
        let room_id = room_id.clone();
        match &self.thread_root_event_id {
            Some(thread_root_event_id) => TimelineKind::Thread { room_id, thread_root_event_id: thread_root_event_id.clone() },
            None => TimelineKind::MainRoom { room_id },
        }
    }
}

/// Sends what's unread in the given timeline to the UI that shows it, initially and whenever it changes.
pub async fn unreads_subscriber_handler(
    timeline: Arc<Timeline>,
    timeline_kind: TimelineKind,
    timeline_update_sender: crossbeam_channel::Sender<TimelineUpdate>,
) {
    let room = timeline.room();
    let mut room_info_updates = room.subscribe_info();
    let mut last_read_updates = timeline.subscribe_fully_read_event_id();
    let mut latest_events = Vec::new();
    let mut mentions = Vec::new();
    let mut sent_unreads = None;
    let mut has_waited = false;
    loop {
        let read_receipts = room.read_receipts();
        let has_unread_messages = read_receipts.num_unread > 0;
        // The events that mention the user, each with the root of the thread it's in.
        let in_threads = read_receipts.thread_mentions.into_iter().map(|mention| (mention.event_id, Some(mention.thread_root)));
        let (events, last_read_event_id, read_marker): (Vec<_>, _, _) = match &timeline_kind {
            TimelineKind::MainRoom { .. } => (
                read_receipts.mentions.into_iter().map(|event_id| (event_id, None)).chain(in_threads).collect(),
                timeline.fully_read_event_id(),
                get_read_marker(room).await,
            ),
            TimelineKind::Thread { thread_root_event_id, .. } => (
                in_threads.filter(|(_, root)| root.as_ref() == Some(thread_root_event_id)).collect(),
                None,
                None,
            ),
        };
        if events != latest_events {
            let has_new_mentions = events.iter().any(|(event_id, _)| !latest_events.iter().any(|(latest_id, _)| latest_id == event_id));
            if has_new_mentions && sent_unreads.is_some() && !has_waited {
                tokio::time::sleep(NEW_MENTION_DELAY).await;
                has_waited = true;
                continue;
            }
            mentions = find_mentions(room, &events).await;
            latest_events = events;
        }
        has_waited = false;

        let unreads = Unreads { mentions: mentions.clone(), last_read_event_id, read_marker, has_unread_messages };
        if sent_unreads.as_ref() != Some(&unreads) {
            if timeline_update_sender.send(TimelineUpdate::Unreads(unreads.clone())).is_err() {
                return;
            }
            SignalToUI::set_ui_signal();
            sent_unreads = Some(unreads);
        }

        let has_ended = tokio::select! {
            room_info = room_info_updates.next() => room_info.is_none(),
            event_id = last_read_updates.next() => event_id.is_none(),
        };
        if has_ended { return }
    }
}

/// Returns the event that the given room's read marker is on.
async fn get_read_marker(room: &Room) -> Option<OwnedEventId> {
    let marker = room.account_data_static::<FullyReadEventContent>().await.ok()??;
    Some(marker.deserialize().ok()?.content.event_id)
}

/// Returns the messages that the mentions in the given `events` show up in, from oldest to newest.
///
/// Each event comes with the root of the thread that it's in.
async fn find_mentions(room: &Room, events: &[(OwnedEventId, Option<OwnedEventId>)]) -> Vec<UnreadMention> {
    // The client has received every event that it knows to mention the user, so there's no need to ask the homeserver.
    let event_cache = get_room_event_cache(&room.client(), room.room_id()).await;
    let mut mentions = Vec::with_capacity(events.len());
    for (event_id, thread_root_event_id) in events {
        let mut mention = UnreadMention {
            event_id: event_id.clone(),
            thread_root_event_id: thread_root_event_id.clone(),
            sent_at: None,
            is_added_by_edit: false,
        };
        if let Some((event_cache, _drop_handles)) = &event_cache
            && let Ok(Some(event)) = event_cache.find_event(event_id).await
        {
            // The push rule for room upgrades marks those like a mention, but they aren't messages.
            if matches!(event.raw().get_field::<String>("state_key"), Ok(Some(_))) { continue }
            mention.sent_at = event.timestamp();
            // The timeline doesn't show an edit by itself, only as part of the message that it's for.
            if let Some((RelationType::Replacement, edited_event_id)) = extract_relation(event.raw()) {
                mention.sent_at = match event_cache.find_event(&edited_event_id).await {
                    Ok(Some(edited_event)) => edited_event.timestamp(),
                    _ => None,
                };
                mention.event_id = edited_event_id;
                mention.is_added_by_edit = true;
            }
        }
        mentions.push(mention);
    }
    // A message that was edited more than once can have more than one mention.
    mentions.sort_by(|a, b| (a.sent_at, &a.event_id).cmp(&(b.sent_at, &b.event_id)));
    mentions.dedup_by(|later, kept| {
        let is_same_message = later.event_id == kept.event_id;
        if is_same_message {
            kept.is_added_by_edit |= later.is_added_by_edit;
        }
        is_same_message
    });
    mentions
}
