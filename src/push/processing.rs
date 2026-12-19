//! Handling a push: the session syncs until the notifications task has shown or skipped what it's about.

use std::time::Duration;
use makepad_widgets::log;
use robius_notifications::ProcessHold;
use robius_push::PushMessage;
use ruma::{OwnedEventId, OwnedRoomId};
use tokio::{
    sync::{mpsc::UnboundedSender, oneshot, watch},
    time::{Instant, sleep_until, timeout},
};
use crate::{
    notifications::{NotificationsRequestSender, SessionState},
    sliding_sync::{BackgroundSyncHold, BackgroundSyncRequest},
};

/// How long a push keeps sync going, which stays within the time every OS gives the app for one.
const PUSH_WORK_TIMEOUT: Duration = Duration::from_secs(20);
/// How long the notifications task gets to show what's pending for a push once its time is up.
const FINISH_TIMEOUT: Duration = Duration::from_secs(3);

/// A push that arrived, with the room and event it's about, as far as it says.
pub struct ReceivedPush {
    pub room_id: Option<OwnedRoomId>,
    pub event_id: Option<OwnedEventId>,
    /// Dropping it gives the OS back the time it gave us for this push.
    pub message: PushMessage,
    /// Keeps a process without a UI running until the pusher manager is done with this push.
    pub process_hold: Option<ProcessHold>,
}

/// Has the session sync until the notifications task handled what `push` is about or its time is up,
/// then gives the OS its time back. `id` tells this push apart from the others the task handles.
pub(super) async fn process_push(
    push: ReceivedPush,
    id: u64,
    session: watch::Receiver<SessionState>,
    background_syncs: UnboundedSender<BackgroundSyncRequest>,
) {
    let ReceivedPush { room_id, event_id, message, .. } = push;
    let deadline = Instant::now() + PUSH_WORK_TIMEOUT;
    let (expiring_sender, expiring) = oneshot::channel();
    message.on_expiring(move || { let _ = expiring_sender.send(()); });
    let instance = message.instance().map(ToOwned::to_owned);
    let mut sync_hold = None;
    let mut notifications = None;
    let is_expiring = tokio::select! {
        _ = handle_push(id, room_id, event_id, instance, session, background_syncs, deadline, &mut sync_hold, &mut notifications) => false,
        // The task ends the push's work at its deadline, so this only stops waiting for a task that's stuck.
        _ = sleep_until(deadline + FINISH_TIMEOUT) => {
            log!("The notifications task didn't finish its work for a push in time.");
            false
        }
        // It's dropped without being sent if the OS never takes the time back.
        Ok(()) = expiring => true,
    };
    if is_expiring
        && let Some(notifications) = &notifications
        && timeout(FINISH_TIMEOUT, notifications.finish_push_work(id)).await.is_err()
    {
        log!("The notifications task didn't finish its work for a push in time.");
    }
    // Sync stops now unless a UI in the foreground or another push wants it, and then the OS gets its time back.
    drop(sync_hold);
    drop(message);
}

#[allow(clippy::too_many_arguments)]
async fn handle_push(
    id: u64,
    room_id: Option<OwnedRoomId>,
    event_id: Option<OwnedEventId>,
    instance: Option<String>,
    mut session: watch::Receiver<SessionState>,
    background_syncs: UnboundedSender<BackgroundSyncRequest>,
    deadline: Instant,
    sync_hold: &mut Option<BackgroundSyncHold>,
    notifications: &mut Option<NotificationsRequestSender>,
) {
    // The OS can start Robrix just for this push, so the session may still be restoring.
    let Ok(state) = session.wait_for(|state| !matches!(state, SessionState::Restoring)).await.map(|state| state.clone()) else { return };
    let SessionState::Ready(client) = state else {
        log!("Ignoring a push, since no account is logged in.");
        return;
    };
    let Some(user_id) = client.user_id().map(ToOwned::to_owned) else { return };
    // Each account registers as its own instance, but APNs doesn't say which one a push is for.
    if instance.is_some_and(|instance| instance != user_id.as_str()) {
        log!("Ignoring a push for an account that isn't logged in.");
        return;
    }
    *sync_hold = Some(BackgroundSyncHold::new("push received"));
    let (reply, replied) = oneshot::channel();
    if background_syncs.send(BackgroundSyncRequest { user_id, room_id: room_id.clone(), reply }).is_err() { return }
    let Ok(Some(requests)) = replied.await else { return };
    let (done, finished) = oneshot::channel();
    requests.push_received(id, room_id, event_id, deadline, done);
    *notifications = Some(requests);
    // It's dropped without an answer if the session ends first.
    let _ = finished.await;
}
