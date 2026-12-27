//! How a quick reply's progress shows: its status texts, status notices and `ReplyUpdate`s.

use std::borrow::Cow;
use makepad_widgets::warning;
use robius_notifications::{Completion, LockScreenVisibility, Notification, ReplyUpdate};
use ruma::{EventId, TransactionId};
use tokio::sync::{oneshot, watch};
use crate::sliding_sync::TimelineKind;
use super::{
    META_THREAD_ROOT_EVENT_ID, META_TRANSACTION_ID, NotificationKey, NotificationsRequest, PendingAction, UNSENT_CHANNEL,
    executor::{TaskLink, get_prefs},
    journal::JournalEntry,
};

const SENDING_STATUS: &str = "Sending…";
const UNFINISHED_STATUS: &str = "Your reply hasn't been sent yet. Open Robrix to send it now.";
const NOT_SENT_YET_STATUS: &str = "Not sent yet. Robrix will send it when you're back online.";
const SIGNED_OUT_STATUS: &str = "Sign in to Robrix to send it.";
const REJECTED_STATUS: &str = "Couldn't send. Open the room to retry or cancel it.";
const BLOCKED_STATUS: &str = "Not sent: an earlier message in this room hasn't been sent. Open the room to fix it.";

pub(crate) enum ReplyOutcome {
    Sending,
    Sent,
    /// A recoverable error, like being offline, so Robrix keeps trying.
    NotSentYet,
    /// The user cancelled it in the room.
    Cancelled,
    Failed(ReplyFailure),
}

pub(crate) enum ReplyFailure {
    /// Robrix is signed out, or the server rejected its session, so the journal keeps the reply.
    SignedOut,
    /// The server rejected it, so it waits in the room with Retry and Cancel.
    Rejected,
    /// A message queued before it in the room couldn't be sent, which holds it back.
    Blocked,
    OtherAccount,
    NotInRoom,
    CannotPost,
    /// It's a slash command that doesn't send a message, with the command's error if it had one.
    CommandNotSent(Option<String>),
}

/// What a journaled reply's statuses show, and where.
pub(crate) struct ReplyStatus<'a> {
    /// The reply's own status notice.
    pub key: NotificationKey,
    text: &'a str,
    thread_root_event_id: Option<&'a EventId>,
    transaction_id: Option<&'a TransactionId>,
    /// Whether the room's notification still shows the reply, for when no notifications task runs to tell.
    is_reply_shown: bool,
}

impl<'a> ReplyStatus<'a> {
    /// Returns `None` if `entry` isn't a reply.
    pub(crate) fn from_entry(entry: &'a JournalEntry, is_reply_shown: bool) -> Option<Self> {
        match &entry.action {
            PendingAction::Reply { user_id, room_id, text, thread_root_event_id, .. } => Some(Self {
                key: NotificationKey::ReplyStatus { user_id: user_id.clone(), room_id: room_id.clone(), entry_id: entry.id },
                text,
                thread_root_event_id: thread_root_event_id.as_deref(),
                transaction_id: entry.transaction_id.as_deref(),
                is_reply_shown,
            }),
            PendingAction::MarkAsRead { .. } => None,
        }
    }

    /// Sets the notice that shows if the OS takes Robrix's running time back before the reply is sent.
    pub(crate) fn set_unfinished_notice(&self, completion: &Completion, room_name: Option<&str>, is_content_shown: bool) {
        let notice = self.build_notice(room_name, UNFINISHED_STATUS, is_content_shown.then_some(self.text));
        if let Err(e) = completion.set_unfinished_notice(notice) {
            warning!("Couldn't set the notice for a quick reply that hasn't been sent: {e}");
        }
    }

    /// Shows how the reply is going, on the notification it came from or in its own notice.
    ///
    /// A running notifications task picks which, since the room's notification may show newer messages by now.
    pub(crate) async fn report(&self, outcome: &ReplyOutcome, room_name: Option<&str>, link: &watch::Receiver<TaskLink>) {
        let shown_text = get_prefs(link, self.key.user_id()).await.is_content_shown.then_some(self.text);
        let update = match outcome {
            ReplyOutcome::Sending => ReplyUpdate {
                reply: shown_text.map(ToOwned::to_owned),
                status: Some(SENDING_STATUS.to_owned()),
                ..Default::default()
            },
            ReplyOutcome::Sent => ReplyUpdate { is_sent: true, ..Default::default() },
            ReplyOutcome::Cancelled => ReplyUpdate::default(),
            ReplyOutcome::NotSentYet => self.build_unsent_update(NOT_SENT_YET_STATUS.into(), true, shown_text, room_name),
            ReplyOutcome::Failed(failure) => {
                let (status, is_text_kept): (Cow<str>, bool) = match failure {
                    ReplyFailure::SignedOut => (SIGNED_OUT_STATUS.into(), true),
                    ReplyFailure::Rejected => (REJECTED_STATUS.into(), true),
                    ReplyFailure::Blocked => (BLOCKED_STATUS.into(), true),
                    ReplyFailure::OtherAccount => ("Couldn't send: you're signed in to a different account.".into(), false),
                    ReplyFailure::NotInRoom => ("Couldn't send: you're not in that room.".into(), false),
                    ReplyFailure::CannotPost => ("Couldn't send: you can't post in that room.".into(), false),
                    ReplyFailure::CommandNotSent(error) => {
                        let reason = error.as_deref().unwrap_or("that command only works in the room.");
                        (format!("Couldn't send: {reason}").into(), false)
                    }
                };
                self.build_unsent_update(status, is_text_kept, shown_text, room_name)
            }
        };
        let task = link.borrow().get_task();
        match task {
            Some(task) => {
                let (ack, acked) = oneshot::channel();
                let _ = task.0.send(NotificationsRequest::UpdateAfterReply {
                    key: self.key.clone(),
                    thread_root_event_id: self.thread_root_event_id.map(ToOwned::to_owned),
                    update: Box::new(update),
                    ack,
                });
                let _ = acked.await;
            }
            None => {
                if let Err(e) = show_reply_update(&self.key, self.thread_root_event_id, update, self.is_reply_shown) {
                    warning!("Couldn't show how a quick reply is going: {e}");
                }
            }
        }
    }

    /// Builds the update for a reply that wasn't sent.
    ///
    /// Unless `is_text_kept`, the reply's text exists nowhere else, so it goes along even when content is hidden.
    fn build_unsent_update(
        &self,
        status: Cow<str>,
        is_text_kept: bool,
        shown_text: Option<&str>,
        room_name: Option<&str>,
    ) -> ReplyUpdate {
        let text = if is_text_kept { shown_text } else { Some(self.text) };
        ReplyUpdate {
            reply: (!is_text_kept).then(|| self.text.to_owned()),
            notice: Some(self.build_notice(room_name, &status, text)),
            status: Some(status.into_owned()),
            is_sent: false,
        }
    }

    /// Builds the reply's own notice, which shows `status` where notifications have no status line.
    fn build_notice(&self, room_name: Option<&str>, status: &str, text: Option<&str>) -> Notification {
        let mut notice = Notification::new()
            .set_id(self.key.to_notification_id())
            .set_channel(UNSENT_CHANNEL.into())
            .set_title(room_name.unwrap_or("Your reply"))
            .set_body(text.map_or_else(|| status.to_owned(), |text| format!("{status}\n{text}")));
        if text.is_some() {
            notice = notice.set_lock_screen_visibility(LockScreenVisibility::Private);
        }
        if let Some(thread_root_event_id) = self.thread_root_event_id {
            notice = notice.add_metadata(META_THREAD_ROOT_EVENT_ID, thread_root_event_id.as_str());
        }
        if let Some(transaction_id) = self.transaction_id {
            notice = notice.add_metadata(META_TRANSACTION_ID, transaction_id.as_str());
        }
        notice
    }
}

/// Shows how the reply with status notice `key`, which went to the thread with the given root, if any, is going:
/// on the notification it came from while that still shows the reply, else in the reply's own status notice,
/// which goes once the reply is sent.
pub(crate) fn show_reply_update(
    key: &NotificationKey,
    thread_root_event_id: Option<&EventId>,
    update: ReplyUpdate,
    is_reply_shown: bool,
) -> robius_notifications::Result<()> {
    let NotificationKey::ReplyStatus { user_id, room_id, .. } = key else { return Ok(()) };
    let is_sent = update.is_sent;
    let shown = if is_reply_shown {
        let timeline = TimelineKind::new(room_id.clone(), thread_root_event_id.map(ToOwned::to_owned));
        let replied_key = NotificationKey::for_timeline(user_id, &timeline);
        robius_notifications::update_after_reply(&replied_key.to_notification_id(), update)
    } else {
        update.notice.map_or(Ok(()), |notice| notice.show().map(drop))
    };
    let cancelled = if is_sent { robius_notifications::cancel(&key.to_notification_id()) } else { Ok(()) };
    shown.and(cancelled)
}
