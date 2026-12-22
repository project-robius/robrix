//! Tells the user about messages and edits that haven't been sent, unless those are on screen, and keeps trying to send them
//! for as long as the OS lets Robrix run in the background.

use std::{mem, time::Duration};
use makepad_widgets::{error, warning};
use matrix_sdk::{
    Client, QueueWedgeError, Room, RoomState,
    send_queue::{LocalEcho, LocalEchoContent, RoomSendQueueUpdate, SendQueueUpdate},
    serde_helpers::extract_thread_root_from_content,
};
use robius_notifications::{Completion, LockScreenVisibility, Notification, SettingsScope};
use ruma::{
    MilliSecondsSinceUnixEpoch, OwnedRoomId, OwnedTransactionId, RoomId, TransactionId, UserId,
    events::{AnyMessageLikeEventContent, room::message::{MessageType, Relation}},
};
use rustc_hash::FxHashMap;
use serde::{Deserialize, Serialize};
use tokio::{sync::{broadcast::{self, error::RecvError}, oneshot, watch}, time::Instant};
use uuid::Uuid;
use crate::{
    home::send_status_indicator::stringify_send_error,
    shared::popup_list::{PopupItem, PopupKind, enqueue_popup_item},
    sliding_sync::{SEND_QUEUE_RETRY_DELAY, TimelineKind, get_send_retry_delay, has_own_timeline_item},
    utils::{RoomNameId, UNKNOWN_ERROR_TEXT},
};
use super::{
    ExecutorRequest, ExecutorSender, META_EVENT_ID, NotificationKey, NotificationPrefs, NotificationsRequest, SessionState, UNSENT_CHANNEL,
    executor::{TaskLink, get_prefs},
    get_event_id_metadata,
    rejected_edits::{RejectedEdit, load_rejected_edits, save_rejected_edits},
    render::{get_room_name, get_shown_text},
};

/// How long sending a message can keep failing before the user hears about it, since most failures pass sooner.
const NOT_SENT_YET_DELAY: Duration = Duration::from_secs(10);
/// How long we ask the OS to keep Robrix running in the background while sending keeps failing,
/// which is a bit less than the 30 seconds that iOS gives us.
const BACKGROUND_RETRY_DURATION: Duration = Duration::from_secs(25);
/// The longest that we wait between two tries in the background.
const MAX_RETRY_DELAY: Duration = Duration::from_secs(5 * 60);
/// How long quitting waits for the messages that are being sent.
const QUIT_TIMEOUT: Duration = Duration::from_secs(2);

/// What there is to tell the user about a message that hasn't been sent.
///
/// The user hears about each of these once at most, and never about an earlier one after a later one.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
enum UnsentStatus {
    /// Sending it keeps failing, but Robrix keeps trying.
    Retrying,
    /// Robrix is in the background or quitting, so it can't keep trying for long.
    Paused,
    /// It was rejected, so it waits for the user to retry or cancel it.
    Rejected,
}

/// Follows what's in the send queues, one per process.
pub(crate) struct UnsentMessages {
    session: watch::Receiver<SessionState>,
    link: watch::Receiver<TaskLink>,
    /// The executor's own request sender, for what the OS answers us.
    executor: ExecutorSender,
    /// The updates of every send queue in the current session.
    updates: Option<broadcast::Receiver<SendQueueUpdate>>,
    /// The rooms that couldn't send something, and outside of the foreground, every room with something to send.
    rooms: FxHashMap<OwnedRoomId, UnsentRoom>,
    /// The quick replies that report how they're going themselves.
    /// The key is a reply's journal entry ID, and the value is its room and transaction ID.
    quick_replies: FxHashMap<Uuid, (OwnedRoomId, OwnedTransactionId)>,
    /// The edits that were rejected, oldest first, which the SDK's store keeps for when Robrix gets restarted.
    rejected_edits: Vec<RejectedEdit>,
    /// Whether there's a UI in the foreground, whose session decides when to retry what failed.
    is_in_foreground: bool,
    /// Whether the user is using Robrix right now, so they'd see a popup.
    is_app_active: bool,
    /// The popups about rejected messages and edits that wait until the user is back, each with its message's room.
    /// One about an edit has none, since the user already got a notification about that.
    waiting_popups: Vec<(Option<OwnedRoomId>, PopupItem)>,
    /// When Robrix went to the background, or when the OS last started it to finish its work there.
    background_since: Instant,
    /// While Robrix is quitting: how long that waits for messages to be sent, and what lets it go on.
    quit: Option<(Instant, oneshot::Sender<()>)>,
}

/// A room with something in its send queue.
#[derive(Default)]
struct UnsentRoom {
    /// The oldest message in there, if there is one. The others only wait for it, so the user just hears about this one.
    message: Option<UnsentMessage>,
    /// Whether the queue goes on without the user, which it doesn't once a message was rejected.
    can_send: bool,
    /// Set once sending fails in a way that can pass, until something gets sent.
    failure: Option<SendFailure>,
    /// The time that the OS gives us to empty the queue in the background.
    hold: Option<Completion>,
}

struct UnsentMessage {
    key: NotificationKey,
    /// The text that its notification shows, if it has any.
    text: Option<String>,
    /// Why it was rejected, if it was.
    rejection: Option<&'static str>,
    /// The latest status that the user knows about, which the SDK's store keeps for when Robrix gets restarted.
    told: Option<UnsentStatus>,
    /// Whether the room's `hold` has a notice about it, which shows if the OS takes our time back too early.
    has_unfinished_notice: bool,
}

struct SendFailure {
    reason: &'static str,
    since: Instant,
    /// When to try again, which is up to us only in the background.
    retry_at: Option<Instant>,
    retry_delay: Duration,
}

impl UnsentMessages {
    pub(crate) fn new(session: watch::Receiver<SessionState>, link: watch::Receiver<TaskLink>, executor: ExecutorSender) -> Self {
        Self {
            session,
            link,
            executor,
            updates: None,
            rooms: FxHashMap::default(),
            quick_replies: FxHashMap::default(),
            rejected_edits: Vec::new(),
            is_in_foreground: false,
            is_app_active: false,
            waiting_popups: Vec::new(),
            background_since: Instant::now(),
            quit: None,
        }
    }

    fn get_client(&self) -> Option<Client> {
        match &*self.session.borrow() {
            SessionState::Ready(client) => Some(client.clone()),
            SessionState::Restoring | SessionState::SignedOut { .. } => None,
        }
    }

    /// Starts over with the session that's ready now, if there is one.
    pub(crate) async fn handle_session_change(&mut self) {
        self.rooms.clear();
        self.waiting_popups.clear();
        self.rejected_edits.clear();
        self.updates = None;
        let Some(client) = self.get_client() else { return };
        self.background_since = Instant::now();
        self.rejected_edits = load_rejected_edits(&client).await;
        // We subscribe first, so we can't miss what happens while we load the messages of earlier runs.
        self.updates = Some(client.send_queue().subscribe());
        self.refresh_all_rooms(&client).await;
    }

    /// Waits for the next update of any send queue, which never comes while there's no session.
    pub(crate) async fn next_update(&mut self) -> Result<SendQueueUpdate, RecvError> {
        match &mut self.updates {
            Some(updates) => updates.recv().await,
            None => std::future::pending().await,
        }
    }

    pub(crate) async fn handle_update(&mut self, update: Result<SendQueueUpdate, RecvError>) {
        let Some(client) = self.get_client() else { return };
        let SendQueueUpdate { room_id, update } = match update {
            Ok(update) => update,
            // We missed some updates, so any room could have changed.
            Err(RecvError::Lagged(_)) => return self.refresh_all_rooms(&client).await,
            Err(RecvError::Closed) => {
                self.updates = None;
                return;
            }
        };
        match update {
            // An upload's progress changes nothing for us, and there's a lot of it.
            RoomSendQueueUpdate::MediaUpload { .. } => {}
            RoomSendQueueUpdate::SendError { error, is_recoverable: true, .. } => {
                self.record_failure(&room_id, stringify_send_error(&error), get_send_retry_delay(&error));
                self.refresh_room(&client, &room_id).await;
            }
            RoomSendQueueUpdate::SendError { transaction_id, error, .. } => {
                if let Some(echo) = get_echo(&client, &room_id, &transaction_id).await {
                    self.return_rejected_edit(&client, &room_id, &echo, Some(stringify_send_error(&error))).await;
                }
                self.refresh_room(&client, &room_id).await;
                // The queue itself only keeps a rough reason.
                if let Some(message) = self.get_message(&room_id, &transaction_id) && message.rejection.is_some() {
                    message.rejection = Some(stringify_send_error(&error));
                }
            }
            // In the foreground, we only follow the rooms that couldn't send something.
            _ if self.is_in_foreground && !self.rooms.contains_key(&room_id) => {}
            RoomSendQueueUpdate::SentEvent { .. } => {
                if let Some(room) = self.rooms.get_mut(&room_id) {
                    room.failure = None;
                }
                self.refresh_room(&client, &room_id).await;
            }
            // The user retried or edited it, so they hear about it again if that gets rejected too.
            RoomSendQueueUpdate::RetryEvent { transaction_id } | RoomSendQueueUpdate::ReplacedLocalEvent { transaction_id, .. } => {
                if let Some(message) = self.get_message(&room_id, &transaction_id) && message.told == Some(UnsentStatus::Rejected) {
                    message.set_told(&client, None).await;
                }
                self.refresh_room(&client, &room_id).await;
            }
            RoomSendQueueUpdate::NewLocalEvent(_) | RoomSendQueueUpdate::CancelledLocalEvent { .. } => {
                self.refresh_room(&client, &room_id).await;
            }
        }
    }

    /// Records that sending failed in a way that can pass, which turns off the room's queue until something turns it back on.
    fn record_failure(&mut self, room_id: &RoomId, reason: &'static str, min_retry_delay: Duration) {
        let now = Instant::now();
        let failure = self.rooms.entry(room_id.to_owned()).or_default().failure.get_or_insert(SendFailure {
            reason,
            since: now,
            retry_at: None,
            retry_delay: SEND_QUEUE_RETRY_DELAY,
        });
        failure.reason = reason;
        if !self.is_in_foreground {
            failure.retry_at = Some(now + failure.retry_delay.max(min_retry_delay));
            failure.retry_delay = (failure.retry_delay * 2).min(MAX_RETRY_DELAY);
        }
    }

    /// Returns the message that we follow in the given room if it's the one with this transaction ID.
    fn get_message(&mut self, room_id: &RoomId, transaction_id: &TransactionId) -> Option<&mut UnsentMessage> {
        self.rooms.get_mut(room_id)?.message.as_mut().filter(|message|
            matches!(&message.key, NotificationKey::UnsentMessage { transaction_id: id, .. } if **id == *transaction_id)
        )
    }

    /// Takes in what's in every send queue now.
    async fn refresh_all_rooms(&mut self, client: &Client) {
        match client.send_queue().local_echoes().await {
            Ok(mut queues) => {
                for room_id in self.rooms.keys() {
                    queues.entry(room_id.clone()).or_default();
                }
                for (room_id, echoes) in queues {
                    for echo in &echoes {
                        self.return_rejected_edit(client, &room_id, echo, None).await;
                    }
                    self.set_queued(client, &room_id, echoes).await;
                }
            }
            Err(e) => error!("Failed to read the send queues for unsent messages: {e}"),
        }
    }

    /// Takes in what's in a room's send queue now.
    async fn refresh_room(&mut self, client: &Client, room_id: &RoomId) {
        let Some(room) = client.get_room(room_id) else {
            self.rooms.remove(room_id);
            return;
        };
        match room.send_queue().subscribe().await {
            Ok((echoes, _)) => self.set_queued(client, room_id, echoes).await,
            Err(e) => error!("Failed to read the send queue of room {room_id} for unsent messages: {e}"),
        }
    }

    async fn set_queued(&mut self, client: &Client, room_id: &RoomId, mut echoes: Vec<LocalEcho>) {
        let Some(own_user_id) = client.user_id() else { return };
        // Attachments come last in this list, whenever they were queued.
        echoes.sort_by_key(|echo| get_queued_at(&echo.content));
        let mut message = echoes.iter()
            .filter(|echo| self.quick_replies.values().all(|(_, transaction_id)| *transaction_id != echo.transaction_id))
            .find_map(|echo| UnsentMessage::from_echo(echo, room_id, own_user_id));

        let mut room = self.rooms.remove(room_id).unwrap_or_default();
        match (&mut message, room.message.take()) {
            (Some(message), Some(old_message)) if message.key == old_message.key => {
                message.told = old_message.told;
                message.has_unfinished_notice = old_message.has_unfinished_notice;
                if message.rejection.is_some() {
                    message.rejection = old_message.rejection.or(message.rejection);
                }
            }
            (message, old_message) => {
                // It was sent or cancelled, so there's nothing to tell the user about it anymore.
                if let Some(mut old_message) = old_message {
                    if let Some(hold) = room.hold.as_ref().filter(|_| old_message.has_unfinished_notice) {
                        hold.clear_unfinished_notice();
                    }
                    if old_message.told.is_some() {
                        old_message.set_told(client, None).await;
                    }
                    // The OS could still show the unfinished notice of an earlier run, so this isn't up to `told`.
                    self.cancel_notice(old_message.key);
                }
                if let Some(message) = message {
                    message.load_told(client).await;
                }
            }
        }
        if echoes.is_empty() { return }
        room.message = message;
        room.can_send = !echoes.iter().any(is_rejected_message);
        if !room.can_send {
            room.failure = None;
        }
        let has_missed_failure = room.can_send && room.failure.is_none() && !is_sending(client, room_id);
        self.rooms.insert(room_id.to_owned(), room);
        if has_missed_failure {
            self.record_failure(room_id, UNKNOWN_ERROR_TEXT, Duration::ZERO);
        }
    }

    /// Gives the user back what they typed in an edit that was rejected and tells them about it, then cancels that edit,
    /// since they can't do that themselves and it holds back everything after it. This skips any other request.
    ///
    /// If Robrix gets stopped on the way, the edit is still queued, so the next run starts over with it.
    async fn return_rejected_edit(&mut self, client: &Client, room_id: &RoomId, echo: &LocalEcho, reason: Option<&'static str>) {
        let LocalEchoContent::Event { serialized_event, send_handle, send_error: Some(error) } = &echo.content else { return };
        let (Some(room), Some(own_user_id)) = (client.get_room(room_id), client.user_id()) else { return };
        let Some(edit) = RejectedEdit::new(&room, echo.transaction_id.clone(), serialized_event).await else { return };
        if self.rejected_edits.iter().all(|known| known.transaction_id != edit.transaction_id) {
            self.rejected_edits.push(edit.clone());
            save_rejected_edits(client, &self.rejected_edits).await;
        }
        let is_loaded = edit.return_to_timeline().await;

        // The queue itself only keeps a rough reason.
        let reason = reason.unwrap_or_else(|| stringify_wedge_error(error));
        let room_name = RoomNameId::from_room(&room).await;
        let outcome = if is_loaded {
            "What you typed was kept, so you can try again.".to_owned()
        } else {
            format!("What you typed was kept, so you can try again once you're back at that message:\n\n{}", edit.text)
        };
        let popup = PopupItem {
            message: format!("Couldn't send your edit in {room_name}: {reason}\n\n{outcome}").into(),
            kind: PopupKind::Error,
            auto_dismissal_duration: is_loaded.then_some(8.0),
        };
        let prefs = if self.is_app_active { None } else { get_notification_prefs(&room, &self.link).await };
        if let Some(prefs) = prefs {
            let key = edit.get_key(own_user_id);
            let text = serialized_event.deserialize().ok().and_then(|content| get_message_text(&content));
            let status_text = format!("Couldn't send your edit: {reason}");
            let mut notification = build_notification(&key, &room, status_text, text.as_deref(), &prefs).await;
            if let Some(event_id) = get_event_id_metadata(&edit.event_id) {
                notification = notification.add_metadata(META_EVENT_ID, event_id);
            }
            self.show_notification(key, notification, self.quit.is_some());
            self.hold_popup(None, popup);
        } else {
            enqueue_popup_item(popup);
        }

        if let Err(e) = send_handle.abort().await {
            error!("Failed to cancel rejected edit {} in room {room_id}: {e}", edit.transaction_id);
        }
    }

    /// Passes the rejected edits of the given timeline to it, now that it's loaded.
    pub(crate) async fn return_rejected_edits_to(&self, timeline_kind: &TimelineKind) {
        for edit in self.rejected_edits.iter().filter(|edit| edit.timeline_kind == *timeline_kind) {
            edit.return_to_timeline().await;
        }
    }

    /// Drops a rejected edit that the user has sent again or given up on, along with its notification.
    pub(crate) async fn forget_rejected_edit(&mut self, transaction_id: &TransactionId) {
        let Some(client) = self.get_client() else { return };
        let Some(index) = self.rejected_edits.iter().position(|edit| edit.transaction_id == *transaction_id) else { return };
        let edit = self.rejected_edits.remove(index);
        save_rejected_edits(&client, &self.rejected_edits).await;
        if let Some(own_user_id) = client.user_id() {
            self.cancel_notice(edit.get_key(own_user_id));
        }
    }

    fn cancel_notice(&self, key: NotificationKey) {
        let task = self.link.borrow().get_task();
        if let Some(task) = task {
            let _ = task.0.send(NotificationsRequest::CancelStatusNotice { key });
        } else if let Err(e) = robius_notifications::cancel(&key.to_notification_id()) {
            warning!("Couldn't take down the notification for an unsent message: {e}");
        }
    }

    /// Leaves it to a quick reply's job to tell the user how that reply is going.
    pub(crate) fn add_quick_reply(&mut self, entry_id: Uuid, room_id: OwnedRoomId, transaction_id: OwnedTransactionId) {
        self.quick_replies.insert(entry_id, (room_id, transaction_id));
    }

    /// Takes over a quick reply whose job is done. If it's still queued, its job told the user why.
    pub(crate) async fn finish_quick_reply(&mut self, entry_id: Uuid) {
        let Some((room_id, transaction_id)) = self.quick_replies.remove(&entry_id) else { return };
        let Some(client) = self.get_client() else { return };
        self.refresh_room(&client, &room_id).await;
        if let Some(message) = self.get_message(&room_id, &transaction_id) {
            let status = if message.rejection.is_some() { UnsentStatus::Rejected } else { UnsentStatus::Paused };
            message.set_told(&client, Some(status)).await;
        }
    }

    /// Records whether Robrix is in the foreground. Outside of it, whatever is left to send needs the OS's time,
    /// which `hold` gives us until we've asked for it.
    pub(crate) async fn set_in_foreground(&mut self, is_in_foreground: bool, hold: Option<Completion>) {
        if mem::replace(&mut self.is_in_foreground, is_in_foreground) == is_in_foreground { return }
        if is_in_foreground {
            for failure in self.rooms.values_mut().filter_map(|room| room.failure.as_mut()) {
                failure.retry_at = None;
            }
        } else if let Some(client) = self.get_client() {
            self.refresh_all_rooms(&client).await;
            self.retry_in_background().await;
            self.do_due_work().await;
        }
        drop(hold);
    }

    /// Records whether the user is using Robrix right now. Once they're back, they get the popups that waited for them,
    /// except for the ones that say the same as a notification they got.
    pub(crate) fn set_app_active(&mut self, is_app_active: bool) {
        self.is_app_active = is_app_active;
        if !is_app_active { return }
        self.waiting_popups.retain(|(room_id, _)| {
            let Some(room_id) = room_id else { return false };
            let message = self.rooms.get(room_id).and_then(|room| room.message.as_ref());
            !message.is_some_and(|message| message.told == Some(UnsentStatus::Rejected))
        });
        self.show_waiting_popups();
    }

    /// Shows a popup that says that a message in the given room was rejected.
    ///
    /// If the user isn't using Robrix but gets a notification about that message, the popup waits until they're back.
    pub(crate) async fn show_rejection_popup(&mut self, room_id: OwnedRoomId, popup: PopupItem) {
        let room = self.get_client().and_then(|client| client.get_room(&room_id));
        let is_notified = match &room {
            Some(room) if !self.is_app_active => get_notification_prefs(room, &self.link).await.is_some(),
            _ => false,
        };
        if is_notified {
            self.hold_popup(Some(room_id), popup);
        } else {
            enqueue_popup_item(popup);
        }
    }

    /// Holds back a popup that says the same as a notification, unless the system doesn't show that notification.
    fn hold_popup(&mut self, message_room_id: Option<OwnedRoomId>, popup: PopupItem) {
        self.waiting_popups.push((message_room_id, popup));
        // The system's settings can hide our notifications too, on Android even just those about unsent messages.
        let executor = self.executor.clone();
        let scope = SettingsScope::Channel { channel_id: UNSENT_CHANNEL.id.to_owned() };
        let result = robius_notifications::get_notification_settings(scope, move |settings| {
            if !settings.is_ok_and(|settings| settings.enabled) {
                let _ = executor.send(ExecutorRequest::ShowWaitingPopups);
            }
        });
        if result.is_err() {
            self.show_waiting_popups();
        }
    }

    pub(crate) fn show_waiting_popups(&mut self) {
        for (_, popup) in self.waiting_popups.drain(..) {
            enqueue_popup_item(popup);
        }
    }

    /// Tries to send everything again now that the OS lets us run in the background, which it does for a while from now on.
    pub(crate) async fn retry_in_background(&mut self) {
        if self.is_in_foreground { return }
        let Some(client) = self.get_client() else { return };
        let now = Instant::now();
        self.background_since = now;
        for room in self.rooms.values_mut() {
            // The OS took back what it gave us earlier, so we ask for more.
            if room.hold.as_ref().is_some_and(Completion::has_expired) {
                room.end_hold(&client).await;
            }
            if let Some(failure) = &mut room.failure {
                failure.retry_at = Some(now);
                failure.retry_delay = SEND_QUEUE_RETRY_DELAY;
            }
        }
    }

    /// Gives the messages that are being sent a moment to go out before Robrix quits,
    /// then tells the user about the ones that didn't, and answers on `ack`.
    pub(crate) async fn prepare_to_quit(&mut self, ack: oneshot::Sender<()>) {
        self.is_app_active = false;
        // Where only the UI goes away, Robrix went to the background first, which took care of them already.
        if self.is_in_foreground && let Some(client) = self.get_client() {
            self.refresh_all_rooms(&client).await;
            self.quit = Some((Instant::now() + QUIT_TIMEOUT, ack));
        }
    }

    /// Returns whether we still need the time that the OS gave us in the background.
    pub(crate) fn needs_background_time(&self) -> bool {
        self.rooms.values().any(|room| room.hold.as_ref().is_some_and(|hold| !hold.has_expired()))
    }

    /// Returns whether there's something that the OS should start Robrix again for.
    pub(crate) fn has_pending_work(&self) -> bool {
        !self.is_in_foreground && self.rooms.values().any(|room| room.can_send)
    }

    /// Returns when `do_due_work` has something to do next, if we already know.
    pub(crate) fn get_deadline(&self) -> Option<Instant> {
        let client = self.get_client()?;
        let now = Instant::now();
        self.rooms.iter()
            .flat_map(|(room_id, room)| {
                let is_sending = is_sending(&client, room_id);
                [
                    room.failure.as_ref().and_then(|failure| failure.retry_at),
                    self.get_next_status(room, is_sending, now).map(|(_, due_at)| due_at),
                    (room.hold.is_some() && !is_sending).then(|| self.background_since + BACKGROUND_RETRY_DURATION),
                ]
            })
            .flatten()
            .chain(self.quit.as_ref().map(|(deadline, _)| *deadline))
            .min()
    }

    /// Returns what to tell the user next about the room's message, and when, if there's something they don't know yet.
    fn get_next_status(&self, room: &UnsentRoom, is_sending: bool, now: Instant) -> Option<(UnsentStatus, Instant)> {
        let message = room.message.as_ref()?;
        let (status, due_at) = match (message.rejection, &room.failure) {
            (Some(_), _) => (UnsentStatus::Rejected, now),
            // This try can still go well.
            _ if is_sending => return None,
            (None, Some(failure)) if self.is_in_foreground => (UnsentStatus::Retrying, failure.since + NOT_SENT_YET_DELAY),
            // They hear about it before we stop asking for time.
            (None, Some(failure)) => (
                UnsentStatus::Paused,
                (failure.since.max(self.background_since) + NOT_SENT_YET_DELAY).min(self.background_since + BACKGROUND_RETRY_DURATION),
            ),
            (None, None) => return None,
        };
        (message.told < Some(status)).then_some((status, due_at))
    }

    /// Retries what's due, tells the user what they have to know by now, and takes or gives back the OS's time.
    pub(crate) async fn do_due_work(&mut self) {
        let Some(client) = self.get_client() else {
            self.rooms.clear();
            self.quit = None;
            return;
        };
        let now = Instant::now();
        let is_quitting_now = self.quit.as_ref().is_some_and(|(deadline, _)|
            *deadline <= now || !self.rooms.iter().any(|(room_id, room)| room.can_send && is_sending(&client, room_id))
        );
        let mut rooms = mem::take(&mut self.rooms);
        for (room_id, unsent_room) in &mut rooms {
            let Some(room) = client.get_room(room_id) else {
                *unsent_room = UnsentRoom::default();
                continue;
            };
            unsent_room.check_hold(&client).await;
            if let Some(failure) = &mut unsent_room.failure
                && failure.retry_at.take_if(|retry_at| *retry_at <= now).is_some()
            {
                room.send_queue().set_enabled(true);
            }
            let is_sending = is_sending(&client, room_id);

            let mut status = self.get_next_status(unsent_room, is_sending, now)
                .and_then(|(status, due_at)| (due_at <= now).then_some(status));
            if is_quitting_now {
                status = status.max(Some(UnsentStatus::Paused));
            }
            if let Some(status) = status {
                self.tell_user(&client, &room, unsent_room, status, is_quitting_now).await;
            }

            // Something that's being sent can take as long as the OS lets it, unlike something that keeps failing.
            let needs_hold = !self.is_in_foreground
                && unsent_room.can_send
                && (is_sending || now < self.background_since + BACKGROUND_RETRY_DURATION);
            if needs_hold {
                self.hold_room(&room, unsent_room).await;
            } else {
                unsent_room.end_hold(&client).await;
            }
        }
        self.rooms = rooms;
        if is_quitting_now && let Some((_, ack)) = self.quit.take() {
            self.is_in_foreground = false;
            let _ = ack.send(());
        }
    }

    /// Tells the user about the status of the room's message, unless they know it already or have that message on screen.
    async fn tell_user(&self, client: &Client, room: &Room, unsent_room: &mut UnsentRoom, status: UnsentStatus, is_quitting: bool) {
        let Some(message) = unsent_room.message.as_mut().filter(|message| message.told < Some(status)) else { return };
        // This one says more than the unfinished notice, whose place it takes.
        if mem::take(&mut message.has_unfinished_notice) && let Some(hold) = &unsent_room.hold {
            hold.clear_unfinished_notice();
        }
        message.set_told(client, Some(status)).await;
        let reason = unsent_room.failure.as_ref().map(|failure| failure.reason);
        let Some(notification) = message.build_notification(room, status, reason, &self.link).await else { return };
        self.show_notification(message.key.clone(), notification, is_quitting);
    }

    fn show_notification(&self, key: NotificationKey, notification: Notification, is_quitting: bool) {
        // The notifications task knows what's on screen, but Robrix could be gone before it gets to this.
        let task = self.link.borrow().get_task().filter(|_| !is_quitting);
        if let Some(task) = task {
            let _ = task.0.send(NotificationsRequest::ShowUnsentMessage { key, notification: Box::new(notification) });
        } else if let Err(e) = notification.show() {
            warning!("Couldn't show that a message or an edit hasn't been sent: {e}");
        }
    }

    /// Asks the OS for time to empty the room's queue, with a notice in case that's not enough.
    async fn hold_room(&self, room: &Room, unsent_room: &mut UnsentRoom) {
        let hold = unsent_room.hold.get_or_insert_with(robius_notifications::begin_work);
        let Some(message) = &mut unsent_room.message else { return };
        if hold.has_expired() || message.has_unfinished_notice || message.told >= Some(UnsentStatus::Paused) { return }
        let Some(notice) = message.build_notification(room, UnsentStatus::Paused, None, &self.link).await else { return };
        if let Err(e) = hold.set_unfinished_notice(notice) {
            warning!("Couldn't set the notice for a message in room {} that hasn't been sent: {e}", room.room_id());
            return;
        }
        message.has_unfinished_notice = true;
        // That notice can show, so opening the message's timeline has to clear it.
        if let Some(task) = self.link.borrow().get_task() {
            let _ = task.0.send(NotificationsRequest::StatusNoticeShown { key: message.key.clone() });
        }
    }
}

impl UnsentRoom {
    /// If the OS took its time back, the user has seen the notice that we had set for that.
    async fn check_hold(&mut self, client: &Client) {
        if let Some(message) = &mut self.message
            && message.has_unfinished_notice
            && self.hold.as_ref().is_some_and(Completion::has_expired)
        {
            message.has_unfinished_notice = false;
            message.set_told(client, message.told.max(Some(UnsentStatus::Paused))).await;
        }
    }

    /// Gives the OS its time back, along with the notice for running out of it.
    async fn end_hold(&mut self, client: &Client) {
        self.check_hold(client).await;
        self.hold = None;
        if let Some(message) = &mut self.message {
            message.has_unfinished_notice = false;
        }
    }
}

impl UnsentMessage {
    /// Returns `None` for what isn't a message of its own, like an edit or a reaction.
    fn from_echo(echo: &LocalEcho, room_id: &RoomId, own_user_id: &UserId) -> Option<Self> {
        let LocalEchoContent::Event { serialized_event, send_error, .. } = &echo.content else { return None };
        if !has_own_timeline_item(serialized_event) { return None }
        Some(Self {
            key: NotificationKey::UnsentMessage {
                user_id: own_user_id.to_owned(),
                timeline: TimelineKind::new(room_id.to_owned(), extract_thread_root_from_content(serialized_event.raw().0.clone())),
                transaction_id: echo.transaction_id.clone(),
            },
            text: serialized_event.deserialize().ok().and_then(|content| get_message_text(&content)),
            rejection: send_error.clone()
                .filter(|_| is_rejected_message(echo))
                .map(|error| stringify_wedge_error(&error)),
            told: None,
            has_unfinished_notice: false,
        })
    }

    /// Where the SDK's store keeps `told`.
    fn get_told_key(&self) -> Vec<u8> {
        format!("robrix_unsent_message_told {}", self.key.to_notification_id()).into_bytes()
    }

    async fn load_told(&mut self, client: &Client) {
        match client.state_store().get_custom_value(&self.get_told_key()).await {
            Ok(told) => self.told = told.and_then(|told| serde_json::from_slice(&told).ok()),
            Err(e) => warning!("Couldn't load what the user knows about an unsent message: {e}"),
        }
    }

    async fn set_told(&mut self, client: &Client, told: Option<UnsentStatus>) {
        self.told = told;
        let key = self.get_told_key();
        let result = match told.and_then(|told| serde_json::to_vec(&told).ok()) {
            Some(told) => client.state_store().set_custom_value_no_read(&key, told).await,
            None => client.state_store().remove_custom_value(&key).await.map(drop),
        };
        if let Err(e) = result {
            warning!("Couldn't save what the user knows about an unsent message: {e}");
        }
    }

    /// Builds the notification that tells the user about `status`, or `None` if they don't want to get any.
    async fn build_notification(
        &self,
        room: &Room,
        status: UnsentStatus,
        failure_reason: Option<&str>,
        link: &watch::Receiver<TaskLink>,
    ) -> Option<Notification> {
        let prefs = get_notification_prefs(room, link).await?;
        let status_text = match (status, self.rejection, failure_reason) {
            (UnsentStatus::Rejected, reason, _) => format!("Couldn't send: {}", reason.unwrap_or(UNKNOWN_ERROR_TEXT)),
            (UnsentStatus::Retrying, _, Some(reason)) => format!("Not sent yet: {reason} Robrix will keep trying."),
            (UnsentStatus::Paused, _, Some(reason)) => format!("Not sent yet: {reason} Open Robrix to try again now."),
            (_, _, None) => "Not sent yet. Open Robrix to send it now.".to_owned(),
        };
        let notification = build_notification(&self.key, room, status_text, self.text.as_deref(), &prefs).await
            // This only replaces an earlier one that says about the same.
            .set_only_alert_once(status == UnsentStatus::Paused);
        Some(notification)
    }
}

/// Builds the notification about a message or an edit in the given room that hasn't been sent.
async fn build_notification(
    key: &NotificationKey,
    room: &Room,
    status_text: String,
    text: Option<&str>,
    prefs: &NotificationPrefs,
) -> Notification {
    let room_name = get_room_name(room).await;
    let title = if key.thread_root_event_id().is_some() { format!("Thread in {room_name}") } else { room_name };
    let notification = Notification::new()
        .set_id(key.to_notification_id())
        .set_channel(UNSENT_CHANNEL.into())
        .set_title(title);
    match text.filter(|_| prefs.is_content_shown) {
        Some(text) => notification
            .set_body(format!("{status_text}\n{text}"))
            .set_lock_screen_visibility(LockScreenVisibility::Private),
        None => notification.set_body(status_text),
    }
}

fn stringify_wedge_error(error: &QueueWedgeError) -> &'static str {
    stringify_send_error(&matrix_sdk::Error::SendQueueWedgeError(Box::new(error.clone())))
}

/// Returns the user's prefs if they want to be notified about their unsent messages in the given room.
async fn get_notification_prefs(room: &Room, link: &watch::Receiver<TaskLink>) -> Option<NotificationPrefs> {
    let prefs = get_prefs(link, room.own_user_id()).await;
    // The user can't open a room that they're not in.
    (prefs.is_enabled && room.state() == RoomState::Joined).then_some(prefs)
}

/// Returns whether the room's queue is trying to send something, if there's something in it.
/// Otherwise, it waits for something to turn it back on after an error.
fn is_sending(client: &Client, room_id: &RoomId) -> bool {
    client.get_room(room_id).is_some_and(|room| room.send_queue().is_enabled())
}

/// Returns the request with this transaction ID in the room's send queue.
async fn get_echo(client: &Client, room_id: &RoomId, transaction_id: &TransactionId) -> Option<LocalEcho> {
    let (echoes, _) = client.get_room(room_id)?.send_queue().subscribe().await.ok()?;
    echoes.into_iter().find(|echo| echo.transaction_id == transaction_id)
}

fn get_queued_at(content: &LocalEchoContent) -> MilliSecondsSinceUnixEpoch {
    let (LocalEchoContent::Event { send_handle, .. }
        | LocalEchoContent::React { send_handle, .. }
        | LocalEchoContent::Redaction { send_handle, .. }) = content;
    send_handle.created_at
}

/// Returns whether this is a message that failed for good, which holds back everything queued after it
/// until the user retries or cancels it.
///
/// Failed edits, reactions and deletions get cancelled for us, so they never hold anything back.
/// Nor does a rejected token, since a token refresh sends whatever it held back.
pub(crate) fn is_rejected_message(echo: &LocalEcho) -> bool {
    matches!(
        &echo.content,
        LocalEchoContent::Event { serialized_event, send_error: Some(error), .. }
            if !matches!(error, QueueWedgeError::ExpiredAccessToken) && has_own_timeline_item(serialized_event)
    )
}

/// Returns the text of one of the user's own messages or edits, which is an attachment's caption or else its file name,
/// or `None` if it has none that a notification can show.
fn get_message_text(content: &AnyMessageLikeEventContent) -> Option<String> {
    let text = match content {
        AnyMessageLikeEventContent::RoomMessage(message) => {
            // Outside of its new content, an edit only has a fallback for apps that don't support edits.
            let msgtype = match &message.relates_to {
                Some(Relation::Replacement(edit)) => &edit.new_content.msgtype,
                _ => &message.msgtype,
            };
            let (body, formatted, filename) = match msgtype {
                MessageType::Text(text) => (Some(text.body.as_str()), text.formatted.as_ref(), None),
                MessageType::Notice(notice) => (Some(notice.body.as_str()), notice.formatted.as_ref(), None),
                MessageType::Emote(emote) => (Some(emote.body.as_str()), emote.formatted.as_ref(), None),
                MessageType::Image(image) => (image.caption(), image.formatted_caption(), Some(image.filename())),
                MessageType::Video(video) => (video.caption(), video.formatted_caption(), Some(video.filename())),
                MessageType::Audio(audio) => (audio.caption(), audio.formatted_caption(), Some(audio.filename())),
                MessageType::File(file) => (file.caption(), file.formatted_caption(), Some(file.filename())),
                _ => return None,
            };
            match body {
                Some(body) => get_shown_text(body, formatted)?,
                None => filename?.to_owned(),
            }
        }
        AnyMessageLikeEventContent::UnstablePollStart(poll) => poll.poll_start().question.text.clone(),
        AnyMessageLikeEventContent::Sticker(sticker) => sticker.body.clone(),
        _ => return None,
    };
    Some(text).filter(|text| !text.trim().is_empty())
}
