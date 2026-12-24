//! Whether the user already read an event, going by their own receipts.

use matrix_sdk::{Client, Room, event_cache::is_implicit_read_receipt, serde_helpers::extract_thread_root};
use ruma::{EventId, MilliSecondsSinceUnixEpoch, OwnedEventId, OwnedRoomId, RoomId, events::receipt::{ReceiptThread, ReceiptType}};
use rustc_hash::{FxHashMap, FxHashSet};
use tokio::{sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel}, task::JoinHandle};
use crate::sliding_sync::{get_room_event_cache, get_thread_event_cache};

/// What to conclude when neither the event nor one of the user's receipts turns up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReadCheck {
    /// A new candidate, which is in memory by then, so it's unread.
    Candidate,
    /// A shown message checked again, so the room's unread counts decide.
    ShownMessage,
}

/// Returns which of the given events the user already read, going by their own receipts and posts.
///
/// Each event comes with its thread's root, or `None` if it's in the main timeline, and when it was sent, if we know.
pub(crate) async fn get_read_events<'a>(
    room: &Room,
    events: impl IntoIterator<Item = (&'a EventId, Option<&'a EventId>, Option<MilliSecondsSinceUnixEpoch>)>,
    check: ReadCheck,
) -> FxHashSet<OwnedEventId> {
    // The key is an event we haven't come across yet, and the value is its thread's root.
    let mut unfound_events: FxHashMap<OwnedEventId, Option<OwnedEventId>> = FxHashMap::default();
    let mut timestamps: FxHashMap<OwnedEventId, MilliSecondsSinceUnixEpoch> = FxHashMap::default();
    for (event_id, thread_root_event_id, timestamp) in events {
        unfound_events.insert(event_id.to_owned(), thread_root_event_id.map(ToOwned::to_owned));
        if let Some(timestamp) = timestamp {
            timestamps.insert(event_id.to_owned(), timestamp);
        }
    }
    let mut read_events = FxHashSet::default();
    if unfound_events.is_empty() { return read_events }

    // Unthreaded receipts cover every timeline, while the others only cover their own.
    let unthreaded_receipts = load_own_receipts(room, ReceiptThread::Unthreaded).await;
    // The key is a timeline's thread root, or `None` for the main timeline,
    // and the value is the events that the user's receipts in that timeline point to.
    let mut timeline_receipts = FxHashMap::default();
    for thread_root_event_id in unfound_events.values().cloned().collect::<FxHashSet<_>>() {
        let thread = thread_root_event_id.clone().map_or(ReceiptThread::Main, ReceiptThread::Thread);
        timeline_receipts.insert(thread_root_event_id, load_own_receipts(room, thread).await);
    }
    // The homeserver doesn't return messages from blocked users, so if the user read one of those last,
    // the SDK goes by the message before it.
    if let Some(receipts) = timeline_receipts.get_mut(&None) {
        receipts.extend(room.read_receipts().latest_active.map(|receipt| receipt.event_id));
    }
    unfound_events.retain(|event_id, thread_root_event_id| {
        let is_read = unthreaded_receipts.contains(event_id)
            || timeline_receipts.get(thread_root_event_id).is_some_and(|receipts| receipts.contains(event_id));
        if is_read {
            read_events.insert(event_id.clone());
        }
        !is_read
    });
    if unfound_events.is_empty() { return read_events }

    // Going back from the newest event, an event we reach before any of the user's
    // receipts or posts in its timeline is unread, and one we reach after them is read.
    let mut is_all_read = false;
    let mut read_timelines = FxHashSet::default();
    let mut newest_timestamp = None;
    if let Some((event_cache, _drop_handles)) = get_room_event_cache(&room.client(), room.room_id()).await {
        let own_user_id = room.own_user_id();
        let _ = event_cache.rfind_map_event_in_memory_by(|event| {
            newest_timestamp = newest_timestamp.or_else(|| event.timestamp());
            let event_id = event.event_id()?;
            is_all_read |= unthreaded_receipts.iter().any(|receipt| *receipt == event_id);
            for (thread_root_event_id, receipts) in &timeline_receipts {
                if receipts.iter().any(|receipt| *receipt == event_id) {
                    read_timelines.insert(thread_root_event_id.clone());
                }
            }
            if is_implicit_read_receipt(event, own_user_id) {
                read_timelines.insert(extract_thread_root(event.raw()));
            }
            if let Some(thread_root_event_id) = unfound_events.remove(event_id)
                && (is_all_read || read_timelines.contains(&thread_root_event_id))
            {
                read_events.insert(event_id.to_owned());
            }
            unfound_events.is_empty().then_some(())
        }).await;
    }

    // An event that isn't in memory is older than everything that is, so any receipt or post we
    // came across covers it. Without one, a shown message goes by the unread counts.
    for (event_id, thread_root_event_id) in unfound_events {
        // One that's newer than everything in memory hasn't come through our sync yet, like what the notification
        // service extension showed while we weren't active, so neither says anything about it.
        let is_unsynced = timestamps.get(&event_id)
            .is_some_and(|timestamp| newest_timestamp.is_some_and(|newest_timestamp| *timestamp > newest_timestamp));
        if is_unsynced { continue }
        let is_read = is_all_read || read_timelines.contains(&thread_root_event_id) || match (check, thread_root_event_id) {
            (ReadCheck::Candidate, _) => false,
            (ReadCheck::ShownMessage, None) => room.num_unread_messages() == 0,
            (ReadCheck::ShownMessage, Some(root)) => match get_thread_event_cache(&room.client(), room.room_id(), &root).await {
                Some((thread, _drop_handles)) => thread.read_receipts().await.is_ok_and(|receipts| receipts.num_unread == 0),
                None => false,
            },
        };
        if is_read {
            read_events.insert(event_id);
        }
    }
    read_events
}

/// Returns the events the user's public and private read receipts in a thread point to.
pub(super) async fn load_own_receipts(room: &Room, thread: ReceiptThread) -> Vec<OwnedEventId> {
    let mut receipts = Vec::new();
    for receipt_type in [ReceiptType::Read, ReceiptType::ReadPrivate] {
        if let Ok(Some((event_id, _))) = room.load_user_receipt(receipt_type, &thread, room.own_user_id()).await {
            receipts.push(event_id);
        }
    }
    receipts
}

/// Watches the read receipts of every thread with shown messages, so a read elsewhere clears them.
pub(crate) struct ThreadWatchers {
    // The key is a room ID, and the value is the watchers of that room's threads,
    // keyed by thread root event ID.
    watchers: FxHashMap<OwnedRoomId, FxHashMap<OwnedEventId, ThreadWatcher>>,
    changes_sender: UnboundedSender<OwnedRoomId>,
    changes_receiver: UnboundedReceiver<OwnedRoomId>,
}

impl Default for ThreadWatchers {
    fn default() -> Self {
        let (changes_sender, changes_receiver) = unbounded_channel();
        Self { watchers: FxHashMap::default(), changes_sender, changes_receiver }
    }
}

impl ThreadWatchers {
    /// Watches exactly the given threads of a room, starting and stopping watchers as needed.
    pub(crate) fn set_watched_threads(&mut self, client: &Client, room_id: &RoomId, thread_roots: &FxHashSet<&EventId>) {
        if thread_roots.is_empty() {
            self.watchers.remove(room_id);
            return;
        }
        let watchers = self.watchers.entry(room_id.to_owned()).or_default();
        watchers.retain(|root, _| thread_roots.contains(&**root));
        for root in thread_roots {
            if watchers.contains_key(*root) { continue }
            let (client, room_id, root, changes_sender) = (client.clone(), room_id.to_owned(), (*root).to_owned(), self.changes_sender.clone());
            let task = tokio::spawn({
                let root = root.clone();
                async move {
                    let Some((thread, _drop_handles)) = get_thread_event_cache(&client, &room_id, &root).await else { return };
                    let Ok(mut thread_info) = thread.subscribe_to_thread_info().await else { return };
                    // A receipt may have come in before we subscribed, so we report once right away.
                    let mut read_receipts = thread_info.next_now().await.read_receipts;
                    if changes_sender.send(room_id.clone()).is_err() { return }
                    while let Some(info) = thread_info.next().await {
                        if info.read_receipts != read_receipts {
                            read_receipts = info.read_receipts;
                            if changes_sender.send(room_id.clone()).is_err() { return }
                        }
                    }
                }
            });
            watchers.insert(root, ThreadWatcher(task));
        }
    }

    /// Waits until the user's read receipts change in a watched thread, returning that thread's room.
    pub(crate) async fn next_change(&mut self) -> Option<OwnedRoomId> {
        self.changes_receiver.recv().await
    }
}

/// The task watching one thread, which stops once this is dropped.
struct ThreadWatcher(JoinHandle<()>);

impl Drop for ThreadWatcher {
    fn drop(&mut self) {
        self.0.abort();
    }
}
