//! Push notifications: the account's homeserver pushes new messages to this device through the push service
//! that `robius-push` registers with, which wakes Robrix's sync so the notifications task shows them.
//!
//! The pusher manager keeps the account's pusher in step with the push service's endpoint, tests that pushes
//! come through, and has the session sync while it handles a push. It also has the homeserver push every encrypted
//! message if only a device can tell which ones notify the user.

mod encrypted_messages;
mod manager;
mod processing;
mod pusher;
mod self_check;
mod ui;

use makepad_widgets::{error, log, warning};
use robius_push::PushEvent;
use ruma::{EventId, OwnedEventId, OwnedRoomId, RoomId};
use serde_json::Value;
use crate::{notifications::APP_ID, sliding_sync::{MatrixRequest, start_matrix_core, submit_async_request}};

pub(crate) use self::{
    manager::{delete_pusher_before_logout, on_logout_failed, spawn_pusher_manager},
    self_check::record_test_push_arrival,
};
pub use self::{
    manager::{PushPrefs, PushRequest},
    processing::ReceivedPush,
    ui::{
        PushAction, PushProvider, PushState, PushStatus, PushTest, get_push_status, handle_action, on_app_active_changed,
        are_encrypted_mentions_blocked, on_notifications_allowed_changed, request_push_status, request_push_test, turn_off_emails,
    },
};

/// Starts listening for pushes; runs once per process, before any UI, since the OS can start Robrix just for a push.
pub fn init_process() {
    match init_push() {
        Ok(()) => {}
        // The settings say so, and there's nothing to retry.
        Err(robius_push::Error::Unsupported) => log!("Push notifications aren't supported on this platform."),
        Err(e) => error!("Couldn't set up push notifications: {e}"),
    }
}

/// Starts listening for pushes, which the pusher manager retries if it failed at startup.
fn init_push() -> robius_push::Result<()> {
    robius_push::init(APP_ID, handle_push_event)
}

/// The push service's handler, which runs on any thread: it hands each event to the pusher manager.
fn handle_push_event(event: PushEvent) {
    // Taken before the event leaves this thread, so that a process without a UI can't end
    // while the event is on its way to the pusher manager.
    let process_hold = robius_notifications::hold_process();
    if process_hold.is_none() {
        warning!("A push event came as this process was ending, so its work may be lost.");
    }
    // A push can come before the Matrix core runs, since the OS may have started Robrix just for it.
    start_matrix_core();
    match event {
        PushEvent::Message(message) => {
            let (room_id, event_id) = parse_push_payload(message.data());
            submit_async_request(MatrixRequest::PushReceived { room_id, event_id, hold: message, process_hold });
        }
        event => submit_async_request(MatrixRequest::Push(PushRequest::Event(event, process_hold))),
    }
}

/// Returns the room and event that a push is about, as far as it says.
///
/// Web Push gateways forward the homeserver's notification as `{"notification": {"room_id": …, "event_id": …}}`,
/// while APNs pushes have them at the top level. A push without them only brings new unread counts.
fn parse_push_payload(data: &[u8]) -> (Option<OwnedRoomId>, Option<OwnedEventId>) {
    let Ok(Value::Object(mut payload)) = serde_json::from_slice::<Value>(data) else { return (None, None) };
    if let Some(Value::Object(notification)) = payload.remove("notification") {
        payload = notification;
    }
    let room_id = payload.get("room_id").and_then(Value::as_str).and_then(|id| RoomId::parse(id).ok());
    // An event is only worth waiting for in a room we know.
    let event_id = room_id.as_ref()
        .and(payload.get("event_id").and_then(Value::as_str))
        .and_then(|id| EventId::parse(id).ok());
    (room_id, event_id)
}
