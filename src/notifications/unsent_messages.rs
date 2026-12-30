//! Tells the user about messages, edits and deletions that haven't been sent, unless those are on screen, and keeps trying
//! to send them for as long as the OS lets Robrix run in the background.

use std::{mem, sync::Arc, time::Duration};
use makepad_widgets::{error, warning};
use matrix_sdk::{
    Client, QueueWedgeError, Room, RoomState,
    send_queue::{LocalEcho, LocalEchoContent, RoomSendQueueUpdate, SendQueueUpdate},
    serde_helpers::{extract_thread_root, extract_thread_root_from_content},
    store::SerializableEventContent,
};
use robius_notifications::{LockScreenVisibility, Notification, SettingsScope};
use ruma::{
    EventId, MilliSecondsSinceUnixEpoch, OwnedEventId, OwnedRoomId, OwnedTransactionId, RoomId, TransactionId, UserId,
    events::{AnyMessageLikeEventContent, AnySyncMessageLikeEvent, AnySyncTimelineEvent, room::message::{MessageType, Relation}},
    serde::Raw,
};
use rustc_hash::FxHashMap;
use serde::{Deserialize, Serialize};
use tokio::{sync::{broadcast::{self, error::RecvError}, oneshot, watch}, time::Instant};
use uuid::Uuid;
use crate::{
    background_time::BackgroundTime,
    home::{
        event_reaction_list::get_reaction_name,
        send_status_indicator::{stringify_deletion_error, stringify_send_error},
    },
    shared::popup_list::{PopupItem, PopupKind, enqueue_popup_item},
    sliding_sync::{
        SEND_QUEUE_RETRY_DELAY, TimelineKind, get_edited_event_id, get_room_event_cache, get_send_retry_delay, has_own_timeline_item,
        is_own_timeline_item,
    },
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
/// The longest that we wait between two tries.
pub(super) const MAX_RETRY_DELAY: Duration = Duration::from_secs(5 * 60);
/// How long quitting waits for what's being sent.
pub(super) const QUIT_TIMEOUT: Duration = Duration::from_secs(2);

/// What there is to tell the user about a message, an edit or a deletion that hasn't been sent.
///
/// The user hears about each of these once at most, and never about an earlier one after a later one.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
enum UnsentStatus {
    /// Sending it keeps failing, but Robrix keeps trying.
    Retrying,
    /// Robrix is in the background or quitting, so it can't keep trying for long.
    Paused,
    /// The message was rejected, so it waits for the user to retry or cancel it.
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
    /// The popups about rejected messages, edits and deletions that wait until the user is back, each with its message's room.
    /// One about an edit or a deletion has none, since the user already got a notification about that.
    waiting_popups: Vec<(Option<OwnedRoomId>, PopupItem)>,
    /// When Robrix went to the background, or when the OS last started it to finish its work there.
    background_since: Instant,
    /// While Robrix is quitting: how long that waits for messages to be sent, and what lets it go on once this drops.
    quit: Option<(Instant, Arc<oneshot::Sender<()>>)>,
}

/// A room with something in its send queue.
#[derive(Default)]
struct UnsentRoom {
    /// The oldest message, the oldest edit and the oldest deletion in there.
    /// Any others only wait for those, so the user just hears about these.
    requests: Vec<UnsentRequest>,
    /// Whether the queue goes on without the user, which it doesn't once a message was rejected.
    can_send: bool,
    /// Set once sending fails in a way that can pass, until something gets sent.
    failure: Option<SendFailure>,
    /// The time that the OS gives us to empty the queue in the background.
    hold: Option<BackgroundTime>,
}

/// A message, an edit or a deletion that hasn't been sent.
struct UnsentRequest {
    key: NotificationKey,
    /// The text of the message or the edit, which its notification shows, if it has any.
    /// One about a deletion doesn't show what it deletes.
    text: Option<String>,
    /// Why the message was rejected, if it was.
    rejection: Option<&'static str>,
    /// The latest status that the user knows about, which the SDK's store keeps for when Robrix gets restarted.
    told: Option<UnsentStatus>,
    /// Time from the OS whose notice is about this request, and shows if the OS takes that time back too early.
    notice_hold: Option<BackgroundTime>,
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
                    self.cancel_rejected_request(&client, &room_id, &echo, Some(&error)).await;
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
    fn get_message(&mut self, room_id: &RoomId, transaction_id: &TransactionId) -> Option<&mut UnsentRequest> {
        self.rooms.get_mut(room_id)?.requests.iter_mut().find(|request|
            matches!(&request.key, NotificationKey::UnsentMessage { transaction_id: id, .. } if **id == *transaction_id)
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
                        self.cancel_rejected_request(client, &room_id, echo, None).await;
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
        let message = echoes.iter()
            .filter(|echo| self.quick_replies.values().all(|(_, transaction_id)| *transaction_id != echo.transaction_id))
            .find_map(|echo| UnsentRequest::from_message(echo, room_id, own_user_id));
        let (mut edit, mut deletion) = (None, None);
        if let Some(room) = client.get_room(room_id) {
            let (edits, deletions) = (get_queued_edits(&echoes), get_queued_deletions(&echoes));
            for (event_id, _) in &edits {
                // It doesn't matter anymore how a message was edited that the user has deleted since.
                if deletions.contains(event_id) { continue }
                let latest_text = edits.iter().rfind(|(edited_event_id, _)| edited_event_id == event_id).and_then(|(_, text)| text.clone());
                edit = UnsentRequest::for_edit_of(&room, event_id, latest_text).await;
                if edit.is_some() { break }
            }
            for event_id in &deletions {
                deletion = UnsentRequest::for_deletion_of(&room, event_id).await;
                if deletion.is_some() { break }
            }
        }

        let mut room = self.rooms.remove(room_id).unwrap_or_default();
        let mut old_requests = mem::take(&mut room.requests);
        for mut request in message.into_iter().chain(edit).chain(deletion) {
            if let Some(index) = old_requests.iter().position(|old_request| old_request.key == request.key) {
                let old_request = old_requests.swap_remove(index);
                request.told = old_request.told;
                request.notice_hold = old_request.notice_hold;
                if request.rejection.is_some() {
                    request.rejection = old_request.rejection.or(request.rejection);
                }
            } else {
                request.load_told(client).await;
            }
            room.requests.push(request);
        }
        for old_request in old_requests {
            self.forget_request(client, old_request).await;
        }
        if echoes.is_empty() { return }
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

    /// Drops a request that was sent or cancelled, so there's nothing to tell the user about it anymore.
    async fn forget_request(&self, client: &Client, mut request: UnsentRequest) {
        if request.told.is_some() {
            request.set_told(client, None).await;
        }
        // The OS could still show the unfinished notice of an earlier run, so this isn't up to `told`.
        self.cancel_notice(request.key);
    }

    /// Tells the user about an edit or a deletion that was rejected and then cancels it, since they can't do that themselves
    /// and it holds back everything after it. This skips any other request.
    ///
    /// If Robrix gets stopped on the way, the request is still queued, so the next run starts over with it.
    async fn cancel_rejected_request(&mut self, client: &Client, room_id: &RoomId, echo: &LocalEcho, error: Option<&matrix_sdk::Error>) {
        let (LocalEchoContent::Event { send_handle, send_error: Some(wedge_error), .. }
            | LocalEchoContent::Redaction { send_handle, send_error: Some(wedge_error), .. }) = &echo.content else { return };
        if !is_rejection(wedge_error) { return }
        let Some(room) = client.get_room(room_id) else { return };
        // The queue itself only keeps a rough reason.
        let wedge_error = matrix_sdk::Error::SendQueueWedgeError(Box::new(wedge_error.clone()));
        let error = error.unwrap_or(&wedge_error);
        match &echo.content {
            LocalEchoContent::Event { serialized_event, .. } => {
                let Some(edit) = RejectedEdit::new(&room, echo.transaction_id.clone(), serialized_event).await else { return };
                self.return_rejected_edit(client, &room, edit, serialized_event, stringify_send_error(error)).await;
            }
            LocalEchoContent::Redaction { redacts, .. } => {
                self.tell_about_rejected_deletion(client, &room, redacts, stringify_deletion_error(error)).await;
            }
            LocalEchoContent::React { .. } | LocalEchoContent::Cancelled => return,
        }
        if let Err(e) = send_handle.abort().await {
            error!("Failed to cancel rejected request {} in room {room_id}: {e}", echo.transaction_id);
        }
    }

    /// Gives the user back what they typed in an edit that was rejected, and tells them about it.
    async fn return_rejected_edit(
        &mut self,
        client: &Client,
        room: &Room,
        edit: RejectedEdit,
        content: &SerializableEventContent,
        reason: &str,
    ) {
        if self.rejected_edits.iter().all(|known| known.transaction_id != edit.transaction_id) {
            self.rejected_edits.push(edit.clone());
            save_rejected_edits(client, &self.rejected_edits).await;
        }
        // From now on, this edit has a notification of its own, which stays until the user has dealt with it.
        if let Some(request) = UnsentRequest::for_edit_of(room, &edit.event_id, None).await {
            let key = self.forget_rejected_change(client, room.room_id(), request).await;
            self.cancel_notice(key);
        }
        let is_loaded = edit.return_to_timeline().await;

        let room_name = RoomNameId::from_room(room).await;
        let outcome = if is_loaded {
            "What you typed was kept, so you can try again.".to_owned()
        } else {
            format!("What you typed was kept, so you can try again once you're back at that message:\n\n{}", edit.text)
        };
        let popup = PopupItem {
            message: format!("Couldn't send your edit in {room_name}: {reason}\n\n{outcome}").into(),
            kind: PopupKind::Error,
            auto_dismissal_duration: is_loaded.then_some(8.0),
            id: None,
        };
        let Some(prefs) = self.get_rejection_notification_prefs(room).await else { return enqueue_popup_item(popup) };
        let key = edit.get_key(room.own_user_id());
        let text = content.deserialize().ok().and_then(|content| get_message_text(&content));
        let status_text = format!("Couldn't send your edit: {reason}");
        let mut notification = build_notification(&key, room, status_text, text.as_deref(), &prefs).await;
        if let Some(event_id) = get_event_id_metadata(&edit.event_id) {
            notification = notification.add_metadata(META_EVENT_ID, event_id);
        }
        self.show_notification(key, notification, self.quit.is_some());
        self.hold_popup(None, popup);
    }

    /// Tells the user that a message they deleted or a reaction they took back is still there, if it is,
    /// since that deletion was rejected. For a reaction, a popup is enough.
    async fn tell_about_rejected_deletion(&mut self, client: &Client, room: &Room, event_id: &EventId, reason: &str) {
        let Some(request) = UnsentRequest::for_deletion_of(room, event_id).await else {
            if let Some(reaction) = find_reaction(room, event_id).await {
                enqueue_popup_item(PopupItem {
                    message: format!(
                        "Couldn't take back your {} reaction in {}: {reason}",
                        get_reaction_name(&reaction),
                        RoomNameId::from_room(room).await,
                    ).into(),
                    kind: PopupKind::Error,
                    auto_dismissal_duration: Some(8.0),
                    id: None,
                });
            }
            return;
        };
        let key = self.forget_rejected_change(client, room.room_id(), request).await;
        let popup = PopupItem {
            message: format!("Couldn't delete a message in {}: {reason}", RoomNameId::from_room(room).await).into(),
            kind: PopupKind::Error,
            auto_dismissal_duration: Some(8.0),
            id: None,
        };
        let Some(prefs) = self.get_rejection_notification_prefs(room).await else {
            self.cancel_notice(key);
            return enqueue_popup_item(popup);
        };
        // This takes the place of what they already heard about it.
        let notification = build_notification(&key, room, format!("Couldn't delete a message: {reason}"), None, &prefs).await;
        self.show_notification(key, notification, self.quit.is_some());
        self.hold_popup(None, popup);
    }

    /// Forgets what the user knows about an edit or a deletion that was rejected, since they hear about all of it again
    /// if they try again. Returns the key of the notification that said that it hasn't been sent yet.
    async fn forget_rejected_change(&mut self, client: &Client, room_id: &RoomId, mut change: UnsentRequest) -> NotificationKey {
        change.set_told(client, None).await;
        if let Some(room) = self.rooms.get_mut(room_id) {
            room.requests.retain(|request| request.key != change.key);
        }
        change.key
    }

    /// Returns the user's prefs if a notification should tell them about a rejected edit or deletion.
    /// If they're using Robrix or don't want to be notified, they get a popup instead.
    async fn get_rejection_notification_prefs(&self, room: &Room) -> Option<NotificationPrefs> {
        if self.is_app_active { return None }
        get_notification_prefs(room, &self.link).await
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

    /// Records whether Robrix is in the foreground. Outside of it, whatever is left to send needs the OS's time.
    pub(crate) async fn set_in_foreground(&mut self, is_in_foreground: bool) {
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
    }

    /// Records whether the user is using Robrix right now. Once they're back, they get the popups that waited for them,
    /// except for the ones that say the same as a notification they got.
    pub(crate) fn set_app_active(&mut self, is_app_active: bool) {
        self.is_app_active = is_app_active;
        if !is_app_active { return }
        self.waiting_popups.retain(|(room_id, _)| {
            let Some(room_id) = room_id else { return false };
            !self.rooms.get(room_id).is_some_and(|room| room.requests.iter().any(|request| request.told == Some(UnsentStatus::Rejected)))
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
            if room.hold.as_ref().is_some_and(|hold| hold.has_expired()) {
                room.end_hold(&client).await;
            }
            if let Some(failure) = &mut room.failure {
                failure.retry_at = Some(now);
                failure.retry_delay = SEND_QUEUE_RETRY_DELAY;
            }
        }
    }

    /// Gives the messages that are being sent a moment to go out before Robrix quits,
    /// then tells the user about the ones that didn't, and drops `ack`.
    pub(crate) async fn prepare_to_quit(&mut self, ack: Arc<oneshot::Sender<()>>) {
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
                let retry_at = room.failure.as_ref().and_then(|failure| failure.retry_at);
                let hold_until = (room.hold.is_some() && !is_sending).then(|| self.background_since + BACKGROUND_RETRY_DURATION);
                room.requests.iter()
                    .filter_map(move |request| self.get_next_status(room, request, is_sending, now).map(|(_, due_at)| due_at))
                    .chain(retry_at)
                    .chain(hold_until)
            })
            .chain(self.quit.as_ref().map(|(deadline, _)| *deadline))
            .min()
    }

    /// Returns what to tell the user next about one of the room's requests, and when, if there's something they don't know yet.
    fn get_next_status(&self, room: &UnsentRoom, request: &UnsentRequest, is_sending: bool, now: Instant) -> Option<(UnsentStatus, Instant)> {
        let (status, due_at) = match (request.rejection, &room.failure) {
            (Some(_), _) => (UnsentStatus::Rejected, now),
            // This edit or deletion waits for a rejected message, which the user has to retry or cancel.
            // In the foreground, that room already says so.
            _ if !room.can_send && self.is_in_foreground => return None,
            _ if !room.can_send => (UnsentStatus::Paused, now),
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
        (request.told < Some(status)).then_some((status, due_at))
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
            unsent_room.check_holds(&client).await;
            if let Some(failure) = &mut unsent_room.failure
                && failure.retry_at.take_if(|retry_at| *retry_at <= now).is_some()
            {
                room.send_queue().set_enabled(true);
            }
            let is_sending = is_sending(&client, room_id);

            let mut requests = mem::take(&mut unsent_room.requests);
            for request in &mut requests {
                let mut status = self.get_next_status(unsent_room, request, is_sending, now)
                    .and_then(|(status, due_at)| (due_at <= now).then_some(status));
                if is_quitting_now {
                    status = status.max(Some(UnsentStatus::Paused));
                }
                if let Some(status) = status {
                    self.tell_user(&client, &room, request, status, unsent_room.get_failure_reason(), is_quitting_now).await;
                }
            }
            unsent_room.requests = requests;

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
        if is_quitting_now {
            self.is_in_foreground = false;
            self.quit = None;
        }
    }

    /// Tells the user about the status of a request, unless they know it already or have that message on screen.
    async fn tell_user(
        &self,
        client: &Client,
        room: &Room,
        request: &mut UnsentRequest,
        status: UnsentStatus,
        failure_reason: Option<&str>,
        is_quitting: bool,
    ) {
        if request.told >= Some(status) { return }
        // This says more than its unfinished notice, whose place it takes.
        request.notice_hold = None;
        request.set_told(client, Some(status)).await;
        // Someone else could have deleted that message by now.
        if let NotificationKey::UnsentEdit { event_id, .. } | NotificationKey::UnsentDeletion { event_id, .. } = &request.key
            && is_message_deleted(client, room.room_id(), event_id).await
        {
            return;
        }
        let Some(notification) = request.build_notification(room, status, failure_reason, &self.link).await else { return };
        self.show_notification(request.key.clone(), notification, is_quitting);
    }

    fn show_notification(&self, key: NotificationKey, notification: Notification, is_quitting: bool) {
        // The notifications task knows what's on screen, but Robrix could be gone before it gets to this.
        let task = self.link.borrow().get_task().filter(|_| !is_quitting);
        if let Some(task) = task {
            let _ = task.0.send(NotificationsRequest::ShowUnsentMessage { key, notification: Box::new(notification) });
        } else if let Err(e) = notification.show() {
            warning!("Couldn't show that a message, an edit or a deletion hasn't been sent: {e}");
        }
    }

    /// Asks the OS for time to empty the room's queue, with a notice about each request in case that's not enough.
    async fn hold_room(&self, room: &Room, unsent_room: &mut UnsentRoom) {
        if unsent_room.hold.get_or_insert_with(BackgroundTime::begin).has_expired() { return }
        for request in &mut unsent_room.requests {
            if request.notice_hold.is_some() || request.told >= Some(UnsentStatus::Paused) { continue }
            let Some(notice) = request.build_notification(room, UnsentStatus::Paused, None, &self.link).await else { return };
            let notice_hold = BackgroundTime::begin();
            if let Err(e) = notice_hold.set_unfinished_notice(notice) {
                warning!("Couldn't set the notice about what hasn't been sent in room {}: {e}", room.room_id());
                return;
            }
            request.notice_hold = Some(notice_hold);
            // That notice can show, so having the message on screen has to clear it.
            if let Some(task) = self.link.borrow().get_task() {
                let _ = task.0.send(NotificationsRequest::StatusNoticeShown { key: request.key.clone() });
            }
        }
    }
}

impl UnsentRoom {
    /// Returns why the queue isn't going on, if it isn't and we know why.
    fn get_failure_reason(&self) -> Option<&'static str> {
        if self.can_send { self.failure.as_ref().map(|failure| failure.reason) } else { Some("an earlier message couldn't be sent.") }
    }

    /// If the OS took its time back, the user has seen the notices that we had set for that.
    async fn check_holds(&mut self, client: &Client) {
        for request in &mut self.requests {
            if request.notice_hold.take_if(|hold| hold.has_expired()).is_some() {
                request.set_told(client, request.told.max(Some(UnsentStatus::Paused))).await;
            }
        }
    }

    /// Gives the OS its time back, along with the notices for running out of it.
    async fn end_hold(&mut self, client: &Client) {
        self.check_holds(client).await;
        self.hold = None;
        for request in &mut self.requests {
            request.notice_hold = None;
        }
    }
}

impl UnsentRequest {
    fn new(key: NotificationKey) -> Self {
        Self { key, text: None, rejection: None, told: None, notice_hold: None }
    }

    /// Returns the request that changes the given message to this text, or `None` if that message is gone, whoever deleted it.
    async fn for_edit_of(room: &Room, event_id: &EventId, text: Option<String>) -> Option<Self> {
        if is_message_deleted(&room.client(), room.room_id(), event_id).await { return None }
        let key = NotificationKey::UnsentEdit {
            user_id: room.own_user_id().to_owned(),
            timeline: find_timeline_of(room, event_id).await,
            event_id: event_id.to_owned(),
        };
        Some(Self { text, ..Self::new(key) })
    }

    /// Returns the request that deletes the given message, or `None` if that message is gone already, whoever deleted it,
    /// or if it isn't a message, but e.g. a reaction that the user took back.
    async fn for_deletion_of(room: &Room, event_id: &EventId) -> Option<Self> {
        if let Some(event) = find_message(&room.client(), room.room_id(), event_id).await
            && let Ok(AnySyncTimelineEvent::MessageLike(event)) = event.deserialize()
            && !event.original_content().is_some_and(|content| is_own_timeline_item(&content))
        {
            return None;
        }
        Some(Self::new(NotificationKey::UnsentDeletion {
            user_id: room.own_user_id().to_owned(),
            timeline: find_timeline_of(room, event_id).await,
            event_id: event_id.to_owned(),
        }))
    }

    /// Returns `None` for what isn't a message of its own, like an edit or a reaction.
    fn from_message(echo: &LocalEcho, room_id: &RoomId, own_user_id: &UserId) -> Option<Self> {
        let LocalEchoContent::Event { serialized_event, send_error, .. } = &echo.content else { return None };
        if !has_own_timeline_item(serialized_event) { return None }
        let key = NotificationKey::UnsentMessage {
            user_id: own_user_id.to_owned(),
            timeline: TimelineKind::new(room_id.to_owned(), extract_thread_root_from_content(serialized_event.raw().0.clone())),
            transaction_id: echo.transaction_id.clone(),
        };
        Some(Self {
            text: serialized_event.deserialize().ok().and_then(|content| get_message_text(&content)),
            rejection: send_error.clone()
                .filter(|_| is_rejected_message(echo))
                .map(|error| stringify_send_error(&matrix_sdk::Error::SendQueueWedgeError(Box::new(error)))),
            ..Self::new(key)
        })
    }

    /// Where the SDK's store keeps `told`.
    fn get_told_key(&self) -> Vec<u8> {
        format!("robrix_unsent_message_told {}", self.key.to_notification_id()).into_bytes()
    }

    async fn load_told(&mut self, client: &Client) {
        match client.state_store().get_custom_value(&self.get_told_key()).await {
            Ok(told) => self.told = told.and_then(|told| serde_json::from_slice(&told).ok()),
            Err(e) => warning!("Couldn't load what the user knows about an unsent message, edit or deletion: {e}"),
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
            warning!("Couldn't save what the user knows about an unsent message, edit or deletion: {e}");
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
        let (not_yet, action) = match &self.key {
            NotificationKey::UnsentEdit { .. } => ("Edit not sent yet", "send"),
            NotificationKey::UnsentDeletion { .. } => ("Message not deleted yet", "delete"),
            _ => ("Not sent yet", "send"),
        };
        let status_text = match (status, self.rejection, failure_reason) {
            (UnsentStatus::Rejected, reason, _) => format!("Couldn't send: {}", reason.unwrap_or(UNKNOWN_ERROR_TEXT)),
            (UnsentStatus::Retrying, _, Some(reason)) => format!("{not_yet}: {reason} Robrix will keep trying."),
            (UnsentStatus::Paused, _, Some(reason)) => format!("{not_yet}: {reason} Open Robrix to try again now."),
            (_, _, None) => format!("{not_yet}. Open Robrix to {action} it now."),
        };
        let notification = build_notification(&self.key, room, status_text, self.text.as_deref(), &prefs).await
            // This only replaces an earlier one that says about the same.
            .set_only_alert_once(status == UnsentStatus::Paused);
        Some(notification)
    }
}

/// Builds the notification about a message, an edit or a deletion in the given room that hasn't been sent.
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

/// Returns the given message, if we have it.
async fn find_message(client: &Client, room_id: &RoomId, event_id: &EventId) -> Option<Raw<AnySyncTimelineEvent>> {
    let (event_cache, _drop_handles) = get_room_event_cache(client, room_id).await?;
    event_cache.find_event(event_id).await.ok().flatten().map(|message| message.raw().clone())
}

/// Returns the reaction that was sent with the given event, if that's what it is.
async fn find_reaction(room: &Room, event_id: &EventId) -> Option<String> {
    let event = find_message(&room.client(), room.room_id(), event_id).await?;
    let AnySyncTimelineEvent::MessageLike(AnySyncMessageLikeEvent::Reaction(reaction)) = event.deserialize().ok()? else { return None };
    Some(reaction.as_original()?.content.relates_to.key.clone())
}

/// Returns the timeline that the given message is in: that of its thread, or else the room's main timeline.
pub(super) async fn find_timeline_of(room: &Room, event_id: &EventId) -> TimelineKind {
    let message = find_message(&room.client(), room.room_id(), event_id).await;
    TimelineKind::new(room.room_id().to_owned(), message.as_ref().and_then(extract_thread_root))
}

/// Returns whether we know that the given message has been deleted.
pub(super) async fn is_message_deleted(client: &Client, room_id: &RoomId, event_id: &EventId) -> bool {
    find_message(client, room_id, event_id).await
        .is_some_and(|message| message.deserialize().is_ok_and(|message| message.is_redacted()))
}

/// Returns the user's prefs if they want to be notified about what they couldn't send in the given room.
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

/// Returns `None` for a cancelled message, which stays in the queue until that knows whether the message was sent.
fn get_queued_at(content: &LocalEchoContent) -> Option<MilliSecondsSinceUnixEpoch> {
    match content {
        LocalEchoContent::Event { send_handle, .. }
            | LocalEchoContent::React { send_handle, .. }
            | LocalEchoContent::Redaction { send_handle, .. } => Some(send_handle.created_at),
        LocalEchoContent::Cancelled => None,
    }
}

/// Returns the messages whose edits are in this queue, oldest first, each along with the text it gets.
///
/// This skips rejected edits, which the user knows about already and which are just about to be cancelled.
pub(super) fn get_queued_edits(echoes: &[LocalEcho]) -> Vec<(OwnedEventId, Option<String>)> {
    echoes.iter()
        .filter_map(|echo| {
            let LocalEchoContent::Event { serialized_event, send_error, .. } = &echo.content else { return None };
            if send_error.as_ref().is_some_and(is_rejection) { return None }
            let content = serialized_event.deserialize().ok()?;
            Some((get_edited_event_id(&content)?.to_owned(), get_message_text(&content)))
        })
        .collect()
}

/// Returns the messages whose deletions are in this queue, oldest first, without the rejected ones either.
fn get_queued_deletions(echoes: &[LocalEcho]) -> Vec<OwnedEventId> {
    echoes.iter()
        .filter_map(|echo| match &echo.content {
            LocalEchoContent::Redaction { redacts, send_error, .. } if !send_error.as_ref().is_some_and(is_rejection) => Some(redacts.clone()),
            _ => None,
        })
        .collect()
}

/// Returns whether this is a message that failed for good, which holds back everything queued after it
/// until the user retries or cancels it.
///
/// Failed edits, reactions and deletions get cancelled for us, so they never hold anything back.
pub(crate) fn is_rejected_message(echo: &LocalEcho) -> bool {
    matches!(
        &echo.content,
        LocalEchoContent::Event { serialized_event, send_error: Some(error), .. }
            if is_rejection(error) && has_own_timeline_item(serialized_event)
    )
}

/// Returns whether a request failed for good, unlike with a rejected token, since a token refresh sends whatever that held back.
fn is_rejection(error: &QueueWedgeError) -> bool {
    !matches!(error, QueueWedgeError::ExpiredAccessToken)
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
