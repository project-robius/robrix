//! The executor, which runs Reply and Mark as read with or without a UI, one per process.

use std::sync::Arc;
use makepad_widgets::{error, warning};
use matrix_sdk::{
    Client, HttpError, QueueWedgeError, Room, RoomState,
    send_queue::{LocalEcho, LocalEchoContent, RoomSendQueueError, RoomSendQueueUpdate},
};
use robius_notifications::ReplyUpdate;
use ruma::{MilliSecondsSinceUnixEpoch, OwnedRoomId, OwnedUserId, RoomId, TransactionId, UserId, api::error::ErrorKind};
use rustc_hash::{FxHashMap, FxHashSet};
use tokio::{
    runtime::Handle,
    sync::{Mutex, broadcast::error::RecvError, mpsc::{UnboundedReceiver, unbounded_channel}, oneshot, watch},
    time::{Instant, sleep, sleep_until},
};
use uuid::Uuid;
use crate::{background_time::BackgroundTime, persistence, sliding_sync::{SEND_QUEUE_RETRY_DELAY, get_send_retry_delay, is_foreground_sync_desired}};
use super::{
    ExecutorRequest, ExecutorSender, NotificationPrefs, NotificationsRequest, NotificationsRequestSender,
    PendingAction, SessionEnd, SessionState, ThreadReadTarget,
    actions::{build_quick_reply, send_notification_receipts},
    journal::{self, JournalEntry},
    pushed::{
        PushedBadge, PushedEvent, PushedShown, get_active_notification_ids, get_counted_messages, get_shown_timelines,
        load_posted_read_targets, load_pushed_events, save_pushed_event,
    },
    render::get_room_name,
    status::{ReplyFailure, ReplyOutcome, ReplyStatus},
    unsent_messages::{UnsentMessages, is_rejected_message},
    unsent_room_actions::UnsentRoomActions,
};

pub(crate) fn spawn_executor(session: watch::Receiver<SessionState>) -> ExecutorSender {
    let (sender, requests) = unbounded_channel();
    let link = watch::Sender::new(TaskLink::default());
    let executor = Executor {
        unsent_messages: UnsentMessages::new(session.clone(), link.subscribe(), sender.clone()),
        unsent_room_actions: UnsentRoomActions::new(session.clone(), link.subscribe()),
        session,
        sender: sender.clone(),
        link,
        replays: watch::Sender::new(()),
        in_flight: FxHashSet::default(),
        entries: FxHashMap::default(),
        finished: FxHashSet::default(),
        held: Vec::new(),
        num_loading_replays: 0,
        reply_chains: FxHashMap::default(),
        has_pending_work: false,
        signed_in_user_id: None,
        saved_badge_lock: Arc::default(),
    };
    Handle::current().spawn(executor.run(requests));
    sender
}

struct Executor {
    session: watch::Receiver<SessionState>,
    /// Lets job tasks report back to us.
    sender: ExecutorSender,
    link: watch::Sender<TaskLink>,
    /// Wakes the jobs waiting to retry, since a replay comes when retrying is likely to work.
    replays: watch::Sender<()>,
    in_flight: FxHashSet<Uuid>,
    /// The journal entries we know of, from our own loads and writes.
    /// The key is an entry's ID, and the value is the account it's for.
    entries: FxHashMap<Uuid, OwnedUserId>,
    /// Entries that finished in this process, so a replay that loaded one just before can't rerun it.
    finished: FxHashSet<Uuid>,
    /// The time that the OS gave us, held until nothing needs it anymore.
    held: Vec<BackgroundTime>,
    /// How many replays are still loading what the journal holds, which can need that time too.
    num_loading_replays: usize,
    /// Each room's latest reply job, so the next one goes into the room's send queue after it.
    /// The key is a room ID, and the value is that job's entry ID and what tells us it's queued.
    reply_chains: FxHashMap<OwnedRoomId, (Uuid, oneshot::Receiver<()>)>,
    /// What we last passed to `set_has_pending_work`.
    has_pending_work: bool,
    /// The account of the latest `Ready` session, whose entries a logout removes.
    signed_in_user_id: Option<OwnedUserId>,
    /// Held while a job updates the saved badge, so two jobs can't undo each other's change.
    saved_badge_lock: Arc<Mutex<()>>,
    /// The messages that the user sent in Robrix itself, which can need the OS's time as well.
    unsent_messages: UnsentMessages,
    /// What else the user did in their rooms, like reading them, which can need that time too.
    unsent_room_actions: UnsentRoomActions,
}

/// The session's notifications task while one runs, and the prefs it forwarded to us.
#[derive(Default)]
pub(crate) struct TaskLink {
    requests: Option<NotificationsRequestSender>,
    prefs: Option<NotificationPrefs>,
}

impl TaskLink {
    /// Returns the notifications task's sender, unless that task is gone.
    pub(crate) fn get_task(&self) -> Option<NotificationsRequestSender> {
        self.requests.clone().filter(|requests| !requests.0.is_closed())
    }
}

/// Why an action can't get to its room.
enum RoomUnavailable {
    /// The user logged out, so the action is dropped without a word.
    LoggedOut,
    /// Robrix is signed out or its session expired, so the same account can still sign in again.
    SignedOut,
    OtherAccount,
    NotJoined,
}

impl Executor {
    async fn run(mut self, mut requests: UnboundedReceiver<ExecutorRequest>) {
        persistence::remove_leftover_temp_files(&journal::get_journal_dir()).await;
        let mut is_session_open = true;
        loop {
            let unsent_deadline = self.unsent_messages.get_deadline().into_iter()
                .chain(self.unsent_room_actions.get_deadline())
                .min();
            tokio::select! {
                Some(request) = requests.recv() => {
                    // It could be about the session that just started.
                    if self.session.has_changed().unwrap_or(false) {
                        self.session.mark_unchanged();
                        self.handle_session_change().await;
                    }
                    self.handle_request(request).await;
                }
                changed = self.session.changed(), if is_session_open => match changed {
                    Ok(()) => self.handle_session_change().await,
                    // The login task is gone, but our jobs can still use the last session it published.
                    Err(_) => is_session_open = false,
                },
                update = self.unsent_messages.next_update() => self.unsent_messages.handle_update(update).await,
                update = self.unsent_room_actions.next_update() => self.unsent_room_actions.handle_update(update).await,
                _ = async { if let Some(deadline) = unsent_deadline { sleep_until(deadline).await } }, if unsent_deadline.is_some() => {}
            }
            self.unsent_messages.do_due_work().await;
            self.unsent_room_actions.do_due_work().await;
            self.report_pending_work();
            let needs_background_time = !self.in_flight.is_empty()
                || self.num_loading_replays > 0
                || self.unsent_messages.needs_background_time()
                || self.unsent_room_actions.needs_background_time();
            if !needs_background_time {
                self.held.clear();
            }
        }
    }

    async fn handle_request(&mut self, request: ExecutorRequest) {
        // In the background, we can't save anything without some time from the OS.
        if self.held.is_empty() && !is_foreground_sync_desired() {
            self.held.extend(BackgroundTime::begin_for_databases());
        }
        match request {
            ExecutorRequest::Submit { action, completion } => self.submit(action, completion).await,
            ExecutorRequest::Replay { completion } => {
                // The OS gives us time for messages that haven't been sent, too.
                if completion.is_some() {
                    self.unsent_messages.retry_in_background().await;
                }
                self.held.extend(completion);
                self.num_loading_replays += 1;
                // A replay skips the entries still in flight, so this wakes the ones waiting to retry.
                self.replays.send_replace(());
                let mut session = self.session.clone();
                let sender = self.sender.clone();
                // The session may still be restoring, so we wait for it here rather than in our loop.
                Handle::current().spawn(async move {
                    let user_id = session.wait_for(|state| !matches!(state, SessionState::Restoring)).await
                        .ok()
                        .and_then(|state| match &*state {
                            SessionState::Ready(client) => client.user_id().map(ToOwned::to_owned),
                            _ => None,
                        });
                    let entries = match &user_id {
                        Some(user_id) => journal::load_entries_for(user_id).await,
                        None => Vec::new(),
                    };
                    let _ = sender.send(ExecutorRequest::ReplayLoaded { entries });
                });
            }
            ExecutorRequest::ReplayLoaded { entries } => {
                self.num_loading_replays -= 1;
                self.spawn_loaded_entries(entries);
                // The OS starts us for these once there's a connection.
                if !self.held.is_empty() {
                    self.unsent_room_actions.send_all().await;
                }
            }
            ExecutorRequest::Finished { entry_id, keep_entry } => {
                self.in_flight.remove(&entry_id);
                self.reply_chains.retain(|_, (latest_entry_id, _)| *latest_entry_id != entry_id);
                if !keep_entry {
                    self.entries.remove(&entry_id);
                    self.finished.insert(entry_id);
                }
                self.unsent_messages.finish_quick_reply(entry_id).await;
            }
            ExecutorRequest::Dismissed { key, completion } => {
                // Without a task there's nothing to save, so the completion just drops.
                if let Some(task) = self.link.borrow().get_task() {
                    let _ = task.0.send(NotificationsRequest::Dismissed { key, completion });
                }
            }
            ExecutorRequest::RoomActions { user_id, room_id, actions } => self.unsent_room_actions.add(&user_id, room_id, actions).await,
            ExecutorRequest::Synced => self.unsent_room_actions.send_all().await,
            ExecutorRequest::OwnReceiptAdded { user_id, receipt } => {
                if let Some(task) = self.link.borrow().get_task() {
                    let _ = task.0.send(NotificationsRequest::OwnReceiptAdded { user_id, receipt });
                }
            }
            ExecutorRequest::SetNotificationsTask(Some(requests)) => self.link.send_modify(|link| link.requests = Some(requests)),
            // The prefs it forwarded were its UI's, so they go with it.
            ExecutorRequest::SetNotificationsTask(None) => {
                self.link.send_replace(TaskLink::default());
            }
            ExecutorRequest::SetPrefs(prefs) => self.link.send_modify(|link| link.prefs = Some(prefs)),
            ExecutorRequest::SetInForeground { is_in_foreground, hold } => {
                self.held.extend(hold);
                self.unsent_room_actions.set_in_foreground(is_in_foreground).await;
                self.unsent_messages.set_in_foreground(is_in_foreground).await;
            }
            ExecutorRequest::SetAppActive { is_app_active } => {
                self.unsent_room_actions.set_app_active(is_app_active);
                self.unsent_messages.set_app_active(is_app_active);
            }
            ExecutorRequest::ShowRejectionPopup { room_id, popup } => self.unsent_messages.show_rejection_popup(room_id, popup).await,
            ExecutorRequest::ShowWaitingPopups => self.unsent_messages.show_waiting_popups(),
            ExecutorRequest::GetUnsentChanges { timeline_kind } => {
                self.unsent_messages.return_rejected_edits_to(&timeline_kind).await;
                self.unsent_room_actions.show_votes(timeline_kind.room_id());
            }
            ExecutorRequest::TakeUnsentVote { room_id, poll_start_event_id, reply } => {
                let _ = reply.send(self.unsent_room_actions.take_vote(&room_id, &poll_start_event_id).await);
            }
            ExecutorRequest::ForgetRejectedEdit { transaction_id } => self.unsent_messages.forget_rejected_edit(&transaction_id).await,
            ExecutorRequest::UiDetached { ack } => {
                // The last of these to drop its half lets the UI go on.
                let ack = Arc::new(ack);
                self.unsent_room_actions.prepare_to_quit(ack.clone());
                self.unsent_messages.prepare_to_quit(ack).await;
            }
        }
    }

    /// Journals an action that just arrived, before anything waits on it, then runs it.
    async fn submit(&mut self, action: PendingAction, completion: BackgroundTime) {
        if let PendingAction::Reply { text, .. } = &action && text.is_empty() {
            // There's nothing to send, but this still stops the notification's reply spinner.
            let notification_id = action.to_notification_key().to_notification_id();
            if let Err(e) = robius_notifications::update_after_reply(&notification_id, ReplyUpdate::default()) {
                warning!("Couldn't update notification {notification_id} after an empty reply: {e}");
            }
            return;
        }
        let entry = JournalEntry {
            id: Uuid::new_v4(),
            created_at: MilliSecondsSinceUnixEpoch::now(),
            transaction_id: matches!(action, PendingAction::Reply { .. }).then(TransactionId::new),
            action,
            replied_read_targets: None,
        };
        if let Err(e) = journal::save_entry(&entry).await {
            error!("Failed to save notification action {} to the journal: {e}", entry.id);
        }
        self.entries.insert(entry.id, entry.action.user_id().to_owned());
        if let Some(status) = ReplyStatus::from_entry(&entry, true) {
            status.set_unfinished_notice(&completion, None, false);
            // That notice can show, so opening the room has to clear it.
            if let Some(task) = self.link.borrow().get_task() {
                let _ = task.0.send(NotificationsRequest::StatusNoticeShown { key: status.key });
            }
        }
        // The room's older replies have to be queued before this one, but a replay may not have started them yet.
        // If this session can't send it, they wait for its account's next replay instead.
        if let PendingAction::Reply { user_id, room_id, .. } = &entry.action {
            let can_send = match &*self.session.borrow() {
                SessionState::Restoring => true,
                session => get_client_for(session, user_id).is_ok(),
            };
            if can_send {
                let older_replies = journal::load_entries_for(user_id).await.into_iter().filter(|older| {
                    older.id != entry.id
                        && matches!(&older.action, PendingAction::Reply { room_id: older_room_id, .. } if older_room_id == room_id)
                });
                self.spawn_loaded_entries(older_replies);
            }
        }
        self.spawn_job(entry, Some(completion));
    }

    /// Runs each loaded entry that isn't running or finished already.
    fn spawn_loaded_entries(&mut self, entries: impl IntoIterator<Item = JournalEntry>) {
        for entry in entries {
            if self.finished.contains(&entry.id) || self.in_flight.contains(&entry.id) { continue }
            self.entries.insert(entry.id, entry.action.user_id().to_owned());
            self.spawn_job(entry, None);
        }
    }

    /// Runs `entry` in its own task, which reports back with `Finished`.
    ///
    /// Each room's replies go into its send queue one at a time, in the order we spawn their jobs.
    fn spawn_job(&mut self, entry: JournalEntry, completion: Option<BackgroundTime>) {
        self.in_flight.insert(entry.id);
        if let (PendingAction::Reply { room_id, .. }, Some(transaction_id)) = (&entry.action, &entry.transaction_id) {
            self.unsent_messages.add_quick_reply(entry.id, room_id.clone(), transaction_id.clone());
        }
        let (after, queued) = match &entry.action {
            PendingAction::Reply { room_id, .. } => {
                let (queued, queued_receiver) = oneshot::channel();
                let after = self.reply_chains.insert(room_id.clone(), (entry.id, queued_receiver));
                (after.map(|(_, after)| after), Some(queued))
            }
            PendingAction::MarkAsRead { .. } => (None, None),
        };
        Handle::current().spawn(run_job(
            entry,
            completion,
            after,
            queued,
            self.session.clone(),
            self.link.subscribe(),
            self.replays.subscribe(),
            self.sender.clone(),
            self.saved_badge_lock.clone(),
        ));
    }

    /// Logging out drops that account's journal, and any session change can change our pending work.
    async fn handle_session_change(&mut self) {
        self.unsent_messages.handle_session_change().await;
        self.unsent_room_actions.handle_session_change().await;
        let logged_out_user_id = match &*self.session.borrow() {
            SessionState::Ready(client) => {
                self.signed_in_user_id = client.user_id().map(ToOwned::to_owned);
                None
            }
            SessionState::SignedOut { ended } => self.signed_in_user_id.take().filter(|_| *ended == Some(SessionEnd::Logout)),
            SessionState::Restoring => None,
        };
        if let Some(user_id) = &logged_out_user_id {
            self.entries.retain(|_, entry_user_id| *entry_user_id != *user_id);
        }
        // Logout already removed every notification, so the account's actions end without a word.
        if let Some(user_id) = logged_out_user_id {
            self.held.clear();
            Handle::current().spawn(async move {
                for entry in journal::load_entries_for(&user_id).await {
                    journal::remove_entry(entry.id).await;
                }
            });
        }
    }

    /// Tells the crate whether there's work the OS should start Robrix again for, if that changed.
    ///
    /// Work for another account, or while signed out, doesn't count, since starting Robrix can't do it.
    fn report_pending_work(&mut self) {
        let has_pending_work = match &*self.session.borrow() {
            SessionState::Restoring => !self.in_flight.is_empty(),
            SessionState::Ready(client) => {
                !self.in_flight.is_empty()
                    || self.unsent_messages.has_pending_work()
                    || self.unsent_room_actions.has_pending_work()
                    || client.user_id().is_some_and(|user_id| self.entries.values().any(|entry_user_id| **entry_user_id == *user_id))
            }
            SessionState::SignedOut { .. } => false,
        };
        if has_pending_work == self.has_pending_work { return }
        self.has_pending_work = has_pending_work;
        if let Err(e) = robius_notifications::set_has_pending_work(has_pending_work) {
            warning!("Couldn't tell the OS about pending notification work: {e}");
        }
    }
}

/// Runs one journal entry: its first status if it just arrived, its work, then its last status.
///
/// Only an entry that just arrived has a `completion`, the OS's hold on this process.
/// A reply waits for `after` before it's queued, and then sends on `queued`.
async fn run_job(
    mut entry: JournalEntry,
    completion: Option<BackgroundTime>,
    mut after: Option<oneshot::Receiver<()>>,
    mut queued: Option<oneshot::Sender<()>>,
    mut session: watch::Receiver<SessionState>,
    link: watch::Receiver<TaskLink>,
    mut replays: watch::Receiver<()>,
    executor: ExecutorSender,
    saved_badge_lock: Arc<Mutex<()>>,
) {
    let is_new = completion.is_some();
    // A new Mark as read takes its notification down, unless the task handles that itself.
    let mut should_cancel = is_new;
    let task = link.borrow().get_task();
    if is_new && let Some(task) = task {
        // Once the task acks, no quiet re-render of the room can land after our first status.
        let (ack, acked) = oneshot::channel();
        let _ = task.0.send(NotificationsRequest::ActionSubmitted { action: entry.action.clone(), ack });
        should_cancel = !acked.await.unwrap_or(false);
    }
    // Only a new reply says it's sending, since a retry just carries on.
    if is_new && let Some(status) = ReplyStatus::from_entry(&entry, true) {
        status.report(&ReplyOutcome::Sending, None, &link).await;
    }
    let mut retry_delay = SEND_QUEUE_RETRY_DELAY;
    let keep_entry = loop {
        let keep_entry = match entry.action {
            PendingAction::Reply { .. } => {
                run_reply(&mut entry, completion.as_ref(), &mut after, &mut queued, &mut session, &link, &saved_badge_lock).await
            }
            PendingAction::MarkAsRead { .. } => {
                let is_from_newest = is_from_newest_message(&entry).await;
                run_mark_as_read(&entry, should_cancel, is_from_newest, &mut session, &link, &saved_badge_lock).await
            }
        };
        should_cancel = false;
        if !keep_entry { break false }
        // While its account is signed in, what kept it is an error that can pass, like a failing store.
        if get_client_for(&session.borrow(), entry.action.user_id()).is_ok() {
            tokio::select! {
                _ = sleep(retry_delay) => retry_delay *= 2,
                Ok(()) = replays.changed() => retry_delay = SEND_QUEUE_RETRY_DELAY,
                Ok(()) = session.changed() => {}
            }
        }
        // Otherwise it waits for that account to sign in again, unless it logged out.
        if let Err(unavailable) = get_client_for(&session.borrow(), entry.action.user_id()) {
            break !matches!(unavailable, RoomUnavailable::LoggedOut);
        }
    };
    if !keep_entry {
        journal::remove_entry(entry.id).await;
    }
    // This releases the OS's hold once every status reached the OS, since the task acks each one after its crate calls.
    drop(completion);
    let _ = executor.send(ExecutorRequest::Finished { entry_id: entry.id, keep_entry });
}

/// Sends a journaled reply, shows how it went, then sends its receipts; returns whether to keep its journal entry.
///
/// Once the reply is sent, `entry` becomes the Mark as read for those receipts.
async fn run_reply(
    entry: &mut JournalEntry,
    completion: Option<&BackgroundTime>,
    after: &mut Option<oneshot::Receiver<()>>,
    queued: &mut Option<oneshot::Sender<()>>,
    session: &mut watch::Receiver<SessionState>,
    link: &watch::Receiver<TaskLink>,
    saved_badge_lock: &Mutex<()>,
) -> bool {
    let PendingAction::Reply { user_id, room_id, text, thread_root_event_id, read_targets } = &entry.action else { return false };
    let Some(transaction_id) = &entry.transaction_id else {
        error!("BUG: journaled reply {} has no transaction ID", entry.id);
        return false;
    };
    // The room's earlier replies go into its send queue first.
    if let Some(after) = after.take() {
        let _ = after.await;
    }
    // The room's notification may show messages newer than the one replied to, which the saved state tells us.
    let is_reply_shown = is_from_newest_message(entry).await;
    let Some(status) = ReplyStatus::from_entry(entry, is_reply_shown) else { return false };
    let room = match get_joined_room(session, user_id, room_id).await {
        Ok(room) => room,
        Err(unavailable) => {
            let failure = match unavailable {
                RoomUnavailable::LoggedOut => return false,
                RoomUnavailable::SignedOut => ReplyFailure::SignedOut,
                RoomUnavailable::OtherAccount => ReplyFailure::OtherAccount,
                RoomUnavailable::NotJoined => ReplyFailure::NotInRoom,
            };
            return finish_reply(&status, ReplyOutcome::Failed(failure), None, link).await;
        }
    };
    let room_name = get_room_name(&room).await;
    if let Some(completion) = completion {
        let is_content_shown = get_prefs(link, user_id).await.is_content_shown;
        status.set_unfinished_notice(completion, Some(&room_name), is_content_shown);
    }

    let queue = room.send_queue();
    // We subscribe before queueing the reply, so its `SentEvent` can't slip by.
    let (echoes, mut updates) = match queue.subscribe().await {
        Ok(subscription) => subscription,
        Err(e) => {
            error!("Failed to read the send queue of room {room_id} for a quick reply: {e}");
            return true;
        }
    };
    match echoes.iter().find(|echo| echo.transaction_id == *transaction_id) {
        // The server rejected an earlier try, which gets another go now.
        Some(LocalEcho { content: LocalEchoContent::Event { send_handle, send_error: Some(_), .. }, .. }) => {
            if let Err(e) = send_handle.unwedge().await {
                warning!("Couldn't retry a quick reply in room {room_id}: {e}");
            }
        }
        Some(_) => {}
        None => {
            // A thread reply goes to its thread even if the metadata had no room left for its read target.
            let reply_thread = thread_root_event_id.as_ref().map(|root_event_id| {
                read_targets.get_thread(root_event_id).cloned().unwrap_or_else(|| ThreadReadTarget {
                    root_event_id: root_event_id.clone(),
                    event_id: root_event_id.clone(),
                })
            });
            let content = match build_quick_reply(&room, text, reply_thread.as_ref()).await {
                Ok(content) => content,
                Err(failure) => return finish_reply(&status, ReplyOutcome::Failed(failure), Some(&room_name), link).await,
            };
            match queue.send(content.into()).with_transaction_id(transaction_id.clone()).await {
                Ok(_) => {}
                Err(RoomSendQueueError::RoomNotJoined) => {
                    return finish_reply(&status, ReplyOutcome::Failed(ReplyFailure::NotInRoom), Some(&room_name), link).await;
                }
                Err(e) => {
                    error!("Failed to queue a quick reply in room {room_id}: {e}");
                    return true;
                }
            }
        }
    }
    if let Some(queued) = queued.take() {
        let _ = queued.send(());
    }
    if is_blocked_by_earlier_message(&echoes, transaction_id) {
        return finish_reply(&status, ReplyOutcome::Failed(ReplyFailure::Blocked), Some(&room_name), link).await;
    }
    if !queue.is_enabled() {
        queue.set_enabled(true);
    }

    let mut retry_at: Option<Instant> = None;
    let mut is_not_sent_yet_shown = false;
    // The receipts left to send once the reply went out, or else how the reply ended.
    let result = loop {
        tokio::select! {
            update = updates.recv() => match update {
                Ok(RoomSendQueueUpdate::SentEvent { transaction_id: sent_id, event_id }) if sent_id == *transaction_id => {
                    break Ok(read_targets.with_newest_event(thread_root_event_id.as_deref(), event_id));
                }
                // This turns the room's queue off, and without sync nothing else turns it back on.
                Ok(RoomSendQueueUpdate::SendError { error, is_recoverable: true, .. }) => {
                    if !is_not_sent_yet_shown {
                        status.report(&ReplyOutcome::NotSentYet, Some(&room_name), link).await;
                        is_not_sent_yet_shown = true;
                    }
                    retry_at = Some(Instant::now() + get_send_retry_delay(&error));
                }
                // A rejected token ends the session, so the session arm below reports that instead.
                Ok(RoomSendQueueUpdate::SendError { transaction_id: failed_id, error, .. }) if failed_id == *transaction_id => {
                    if !matches!(QueueWedgeError::from(&*error), QueueWedgeError::ExpiredAccessToken) {
                        break Err(ReplyOutcome::Failed(ReplyFailure::Rejected));
                    }
                }
                // Another request failed, which only holds ours back if it's a message the user has to deal with.
                Ok(RoomSendQueueUpdate::SendError { .. }) => {
                    if let Ok((echoes, _)) = queue.subscribe().await
                        && is_blocked_by_earlier_message(&echoes, transaction_id)
                    {
                        break Err(ReplyOutcome::Failed(ReplyFailure::Blocked));
                    }
                }
                Ok(RoomSendQueueUpdate::CancelledLocalEvent { transaction_id: cancelled_id }) if cancelled_id == *transaction_id => {
                    break Err(ReplyOutcome::Cancelled);
                }
                Ok(_) => {}
                // We missed some updates, so our reply was sent if it isn't queued anymore.
                Err(RecvError::Lagged(_)) => match queue.subscribe().await {
                    Ok((echoes, new_updates)) => {
                        updates = new_updates;
                        if echoes.iter().all(|echo| echo.transaction_id != *transaction_id) {
                            break Ok(read_targets.clone());
                        }
                    }
                    Err(e) => {
                        error!("Failed to read the send queue of room {room_id} for a quick reply: {e}");
                        return true;
                    }
                },
                Err(RecvError::Closed) => return true,
            },
            _ = async { sleep_until(retry_at.unwrap()).await }, if retry_at.is_some() => {
                retry_at = None;
                queue.set_enabled(true);
            }
            Ok(()) = session.changed() => match get_client_for(&session.borrow(), user_id) {
                Ok(_) => {}
                Err(RoomUnavailable::LoggedOut) => return false,
                Err(_) => break Err(ReplyOutcome::Failed(ReplyFailure::SignedOut)),
            },
        }
    };
    let sent_targets = match result {
        Ok(sent_targets) => sent_targets,
        Err(outcome) => return finish_reply(&status, outcome, Some(&room_name), link).await,
    };
    if let Some(completion) = completion {
        completion.clear_unfinished_notice();
    }
    // A replay from here on only sends these receipts, so it can never send the reply twice.
    let receipts_entry = JournalEntry {
        id: entry.id,
        created_at: entry.created_at,
        action: PendingAction::MarkAsRead {
            user_id: user_id.clone(),
            room_id: room_id.clone(),
            thread_root_event_id: thread_root_event_id.clone(),
            read_targets: sent_targets,
        },
        transaction_id: None,
        replied_read_targets: Some(read_targets.clone()),
    };
    let is_saved = match journal::save_entry(&receipts_entry).await {
        Ok(()) => true,
        // If they can't be saved, the reply's entry goes instead, so a replay can't send it again.
        Err(e) => {
            error!("Failed to save the receipts of sent reply {} to the journal: {e}", entry.id);
            journal::remove_entry(entry.id).await;
            false
        }
    };
    status.report(&ReplyOutcome::Sent, Some(&room_name), link).await;
    *entry = receipts_entry;
    // Receipts we couldn't save only go out while this job runs.
    run_mark_as_read(entry, false, is_reply_shown, session, link, saved_badge_lock).await && is_saved
}

/// Sends a journaled Mark as read's receipts; returns whether to keep its journal entry.
async fn run_mark_as_read(
    entry: &JournalEntry,
    should_cancel: bool,
    is_from_newest_message: bool,
    session: &mut watch::Receiver<SessionState>,
    link: &watch::Receiver<TaskLink>,
    saved_badge_lock: &Mutex<()>,
) -> bool {
    let PendingAction::MarkAsRead { user_id, room_id, read_targets, .. } = &entry.action else { return false };
    // Marking an older message as read leaves the newer ones up.
    if should_cancel && is_from_newest_message {
        let notification_id = entry.action.to_notification_key().to_notification_id();
        if let Err(e) = robius_notifications::cancel(&notification_id) {
            warning!("Couldn't remove notification {notification_id}: {e}");
        }
    }
    let room = loop {
        let room = match get_joined_room(session, user_id, room_id).await {
            Ok(room) => room,
            // The same account sends them after signing in again.
            Err(RoomUnavailable::SignedOut) => return true,
            Err(_) => return false,
        };
        let receipt_type = get_prefs(link, user_id).await.receipt_type;
        let error = match send_notification_receipts(&room, read_targets, receipt_type).await {
            Ok(()) => break room,
            Err(error) => error,
        };
        // A token that's really rejected ends the session, which then keeps this entry for after sign-in.
        if !is_transient_error(&error) {
            error!("Failed to mark room {room_id} as read from a notification: {error}");
            return false;
        }
        warning!("Couldn't mark room {room_id} as read from a notification, so we'll try again: {error}");
        tokio::select! {
            _ = sleep(get_send_retry_delay(&error)) => {}
            Ok(()) = session.changed() => {}
        }
    };
    // Once its newest message is read, the room leaves the saved badge, unless a notifications task keeps the badge
    // or another of the room's notifications still shows, like one of its threads'.
    let has_task = link.borrow().get_task().is_some();
    if has_task || !is_from_newest_message { return false }
    let timeline = entry.action.timeline();
    let shown_timelines = get_shown_timelines(&get_active_notification_ids().await, user_id);
    if shown_timelines.iter().any(|shown| shown.room_id() == room_id && *shown != timeline) { return false }
    let _saved_badge_guard = saved_badge_lock.lock().await;
    // The rooms and invites the notification service extension showed since we saved the badge count too.
    let mut pushed_events: Vec<_> = load_pushed_events(user_id).await.into_iter().filter_map(|(_, pushed)| pushed).collect();
    // The receipt covers the whole room, unless it's only for a thread.
    if timeline.thread_root_event_id().is_some() {
        let state = persistence::load_notifications_state(user_id).await.unwrap_or_default();
        let has_other_unread = get_counted_messages(&state, &pushed_events, Some(&room.read_receipts()), room_id, false)
            .is_none_or(|messages| messages.iter().any(|message| message.thread_root_event_id.as_ref() != timeline.thread_root_event_id()));
        if has_other_unread { return false }
    }
    let was_pushed = pushed_events.iter().any(|pushed| pushed.room_id == *room_id);
    let state = match persistence::remove_room_from_saved_badge(user_id, room_id).await {
        Some(state) => state,
        None if was_pushed => persistence::load_notifications_state(user_id).await.unwrap_or_default(),
        None => return false,
    };
    if was_pushed {
        // The extension goes by this once the next push comes.
        let read = PushedEvent::new_uncounted(room_id, PushedShown::ReadElsewhere);
        if let Err(e) = save_pushed_event(user_id, &read) {
            warning!("Couldn't save that room {room_id} was marked as read: {e:#}");
        }
        pushed_events.push(read);
    }
    let is_enabled = get_prefs(link, user_id).await.is_enabled;
    let mut badge = PushedBadge::new(&state, &pushed_events);
    badge.rooms.extend(shown_timelines.iter().map(|shown| shown.room_id().clone()).filter(|shown_room_id| shown_room_id != room_id));
    let count = if is_enabled { badge.get_count() } else { 0 };
    if let Err(e) = robius_notifications::set_app_badge(count) {
        warning!("Couldn't set the app badge: {e}");
    }
    false
}

/// Returns whether a request that failed like this is worth another try, since network trouble, busy servers
/// and token refreshes pass.
pub(super) fn is_transient_error(error: &matrix_sdk::Error) -> bool {
    match error {
        matrix_sdk::Error::Timeout => true,
        matrix_sdk::Error::Http(http) => {
            let mut http = &**http;
            while let HttpError::Cached(cached) = http {
                http = cached;
            }
            matches!(http, HttpError::Reqwest(_) | HttpError::RefreshToken(_))
                || matches!(http.client_api_error_kind(), Some(ErrorKind::UnknownToken { .. }))
                || http.as_client_api_error().is_some_and(|e| e.status_code.as_u16() == 429 || e.status_code.is_server_error())
        }
        _ => false,
    }
}

/// Shows a reply's last status; returns whether to keep its journal entry.
async fn finish_reply(
    status: &ReplyStatus<'_>,
    outcome: ReplyOutcome,
    room_name: Option<&str>,
    link: &watch::Receiver<TaskLink>,
) -> bool {
    status.report(&outcome, room_name, link).await;
    // The same account sends it after signing in again.
    matches!(outcome, ReplyOutcome::Failed(ReplyFailure::SignedOut))
}

/// Returns the UI's current prefs while a notifications task runs, or else the saved ones.
pub(crate) async fn get_prefs(link: &watch::Receiver<TaskLink>, user_id: &UserId) -> NotificationPrefs {
    let live_prefs = link.borrow().prefs.clone();
    match live_prefs {
        Some(prefs) => prefs,
        None => persistence::load_saved_app_prefs(user_id).await.as_ref().map(NotificationPrefs::from).unwrap_or_default(),
    }
}

/// Waits for the session, then gets the room that an action of `user_id` is for.
async fn get_joined_room(
    session: &mut watch::Receiver<SessionState>,
    user_id: &UserId,
    room_id: &RoomId,
) -> Result<Room, RoomUnavailable> {
    let room = loop {
        let client = session.wait_for(|state| !matches!(state, SessionState::Restoring)).await
            .map_err(|_| RoomUnavailable::SignedOut)
            .and_then(|state| get_client_for(&state, user_id))?;
        match client.get_room(room_id) {
            Some(room) => break room,
            // A fresh login's store gets its rooms from the first sync, so we wait for that.
            None if client.rooms().is_empty() => tokio::select! {
                room = client.await_room_remote_echo(room_id) => break room,
                Ok(()) = session.changed() => {}
            },
            None => return Err(RoomUnavailable::NotJoined),
        }
    };
    (room.state() == RoomState::Joined).then_some(room).ok_or(RoomUnavailable::NotJoined)
}

/// Returns the session's client if it's signed in to `user_id`, or why it isn't.
fn get_client_for(session: &SessionState, user_id: &UserId) -> Result<Client, RoomUnavailable> {
    match session {
        SessionState::Ready(client) if client.user_id() == Some(user_id) => Ok(client.clone()),
        SessionState::Ready(_) => Err(RoomUnavailable::OtherAccount),
        SessionState::SignedOut { ended: Some(SessionEnd::Logout) } => Err(RoomUnavailable::LoggedOut),
        SessionState::Restoring | SessionState::SignedOut { .. } => Err(RoomUnavailable::SignedOut),
    }
}

/// Returns whether an entry came from the newest message of its notification,
/// going by the saved state and what the notification service extension showed since.
async fn is_from_newest_message(entry: &JournalEntry) -> bool {
    let (PendingAction::Reply { user_id, read_targets, .. } | PendingAction::MarkAsRead { user_id, read_targets, .. }) = &entry.action;
    let posted = load_posted_read_targets(user_id, &entry.action.timeline()).await;
    entry.replied_read_targets.as_ref().unwrap_or(read_targets).is_from_newest_message(posted.as_ref())
}

/// Returns whether a message queued before ours failed for good.
///
/// That holds ours back until the user retries or cancels it in the room.
fn is_blocked_by_earlier_message(echoes: &[LocalEcho], transaction_id: &TransactionId) -> bool {
    echoes.iter()
        .take_while(|echo| *echo.transaction_id != *transaction_id)
        .any(is_rejected_message)
}
