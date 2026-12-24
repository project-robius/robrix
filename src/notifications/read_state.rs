//! Whether the user already read an event, going by their own receipts.

use std::time::Duration;
use futures_util::future::join_all;
use makepad_widgets::warning;
use matrix_sdk::{Client, Room, event_cache::is_implicit_read_receipt, serde_helpers::extract_thread_root};
use ruma::{
    EventId, MilliSecondsSinceUnixEpoch, OwnedEventId, OwnedRoomId, RoomId,
    api::error::ErrorKind,
    events::receipt::{Receipt, ReceiptThread, ReceiptType},
};
use rustc_hash::{FxHashMap, FxHashSet};
use tokio::{sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel}, task::JoinHandle, time::{Instant, sleep}};
use crate::sliding_sync::{get_room_event_cache, get_thread_event_cache};

/// How long messages can take to show after the read receipts that came in with them.
const NEW_RECEIPT_TIME: Duration = Duration::from_secs(60);
/// How long a room's shown messages have to stay the same before we check its receipts.
const RECEIPT_CHECK_DELAY: Duration = Duration::from_millis(500);

/// What to conclude when neither the event nor one of the user's receipts turns up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReadCheck {
    /// A new candidate, which is in memory by then unless someone was just blocked, so it's unread.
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
                Some((thread, _drop_handles)) => match thread.read_receipts().await {
                    // The count also starts at 0 again once the event cache was emptied,
                    // so it only says something if the user read the thread after that event came.
                    Ok(receipts) if receipts.num_unread == 0 => {
                        let last_read_time = receipts.latest_active.and_then(|receipt| receipt.time)
                            .max(load_newest_receipt(room, &root).await.and_then(|(_, receipt)| receipt.ts));
                        last_read_time >= timestamps.get(&event_id).copied()
                    }
                    _ => false,
                },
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
    load_own_receipts_with_events(room, thread).await.into_iter().map(|(event_id, _)| event_id).collect()
}

/// Returns the user's public and private read receipts in a thread, along with the events they point to.
async fn load_own_receipts_with_events(room: &Room, thread: ReceiptThread) -> Vec<(OwnedEventId, Receipt)> {
    let mut receipts = Vec::new();
    for receipt_type in [ReceiptType::Read, ReceiptType::ReadPrivate] {
        if let Ok(Some(receipt)) = room.load_user_receipt(receipt_type, &thread, room.own_user_id()).await {
            receipts.push(receipt);
        }
    }
    receipts
}

/// Returns the user's newest read receipt that covers a thread, along with the event it points to.
async fn load_newest_receipt(room: &Room, thread_root_event_id: &EventId) -> Option<(OwnedEventId, Receipt)> {
    let mut receipts = load_own_receipts_with_events(room, ReceiptThread::Unthreaded).await;
    receipts.extend(load_own_receipts_with_events(room, ReceiptThread::Thread(thread_root_event_id.to_owned())).await);
    receipts.into_iter().max_by_key(|(_, receipt)| receipt.ts)
}

/// Returns whether the homeserver doesn't return an event, like a message from a user that the user blocked.
pub(super) fn is_unavailable(error: &matrix_sdk::Error) -> bool {
    matches!(error.client_api_error_kind(), Some(ErrorKind::NotFound | ErrorKind::Forbidden))
}

/// Returns when the user last read a thread, if the homeserver doesn't return the message they read last.
///
/// The SDK only takes care of that in main timelines.
async fn get_last_read_time(room: &Room, thread_root_event_id: &EventId) -> Option<MilliSecondsSinceUnixEpoch> {
    let (event_id, receipt) = load_newest_receipt(room, thread_root_event_id).await?;
    let (event_cache, _drop_handles) = get_room_event_cache(&room.client(), room.room_id()).await?;
    if event_cache.find_event(&event_id).await.is_ok_and(|event| event.is_some()) { return None }
    // This tries for about three minutes, since the device may have just woken up.
    let request_config = room.client().request_config().retry_limit(10);
    match room.event(&event_id, Some(request_config)).await {
        Ok(_) => None,
        Err(e) if is_unavailable(&e) => receipt.ts,
        Err(e) => {
            warning!("Couldn't check which messages the user read in a thread: {e}");
            None
        }
    }
}

/// Watches the read receipts of every thread with shown messages, so a read elsewhere clears them.
pub(crate) struct ThreadWatchers {
    // The key is a room ID, and the value is the watchers of that room's threads,
    // keyed by thread root event ID.
    watchers: FxHashMap<OwnedRoomId, FxHashMap<OwnedEventId, ThreadWatcher>>,
    // The key is a room ID, and the value is when the user's receipts there may have last changed.
    receipt_times: FxHashMap<OwnedRoomId, Instant>,
    // The key is a room ID, and the value is the newest check of the user's receipts in its watched threads.
    receipt_checks: FxHashMap<OwnedRoomId, ThreadWatcher>,
    changes_sender: UnboundedSender<ThreadChange>,
    changes_receiver: UnboundedReceiver<ThreadChange>,
}

/// A change to what the user read in the watched threads.
pub(crate) enum ThreadChange {
    /// The user's receipts in one of the room's threads changed.
    Receipts { room_id: OwnedRoomId },
    /// The user read a thread up to a message that the homeserver doesn't return, so we only know when that was.
    ReadUntil { room_id: OwnedRoomId, thread_root_event_id: OwnedEventId, time: MilliSecondsSinceUnixEpoch },
}

impl Default for ThreadWatchers {
    fn default() -> Self {
        let (changes_sender, changes_receiver) = unbounded_channel();
        Self {
            watchers: FxHashMap::default(),
            receipt_times: FxHashMap::default(),
            receipt_checks: FxHashMap::default(),
            changes_sender,
            changes_receiver,
        }
    }
}

impl ThreadWatchers {
    /// Has the user's newest receipts in a room's watched threads checked, from the next time those threads are set.
    ///
    /// That goes on for a while, since what came in with a receipt may not show yet. Messages that come in
    /// after that are newer than the receipt, even if they were sent before it.
    pub(crate) fn start_receipt_checks(&mut self, room_id: &RoomId) {
        self.receipt_times.insert(room_id.to_owned(), Instant::now());
    }

    /// Watches exactly the given threads of a room, starting and stopping watchers as needed.
    pub(crate) fn set_watched_threads(&mut self, client: &Client, room_id: &RoomId, thread_roots: &FxHashSet<&EventId>) {
        if thread_roots.is_empty() {
            self.watchers.remove(room_id);
            self.receipt_checks.remove(room_id);
            return;
        }
        if self.receipt_times.get(room_id).is_some_and(|time| time.elapsed() < NEW_RECEIPT_TIME) {
            let thread_roots = thread_roots.iter().map(|root| (*root).to_owned()).collect();
            let task = tokio::spawn(check_receipts(client.clone(), room_id.to_owned(), thread_roots, self.changes_sender.clone()));
            self.receipt_checks.insert(room_id.to_owned(), ThreadWatcher(task));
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
                    if changes_sender.send(ThreadChange::Receipts { room_id: room_id.clone() }).is_err() { return }
                    while let Some(info) = thread_info.next().await {
                        if info.read_receipts != read_receipts {
                            read_receipts = info.read_receipts;
                            if changes_sender.send(ThreadChange::Receipts { room_id: room_id.clone() }).is_err() { return }
                        }
                    }
                }
            });
            watchers.insert(root, ThreadWatcher(task));
        }
    }

    /// Waits until what the user read changes in a watched thread.
    pub(crate) async fn next_change(&mut self) -> Option<ThreadChange> {
        self.changes_receiver.recv().await
    }
}

/// Finds the threads that the user read up to a message that the homeserver doesn't return (see [`get_last_read_time`]).
async fn check_receipts(client: Client, room_id: OwnedRoomId, thread_roots: Vec<OwnedEventId>, changes_sender: UnboundedSender<ThreadChange>) {
    sleep(RECEIPT_CHECK_DELAY).await;
    let Some(room) = client.get_room(&room_id) else { return };
    join_all(thread_roots.into_iter().map(async |thread_root_event_id| {
        if let Some(time) = get_last_read_time(&room, &thread_root_event_id).await {
            let _ = changes_sender.send(ThreadChange::ReadUntil { room_id: room_id.clone(), thread_root_event_id, time });
        }
    })).await;
}

/// The task watching one thread or checking a room's receipts, which stops once this is dropped.
struct ThreadWatcher(JoinHandle<()>);

impl Drop for ThreadWatcher {
    fn drop(&mut self) {
        self.0.abort();
    }
}
