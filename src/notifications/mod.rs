//! System notifications for new messages and invites, shown through `robius-notifications`.

use matrix_sdk::Client;
use matrix_sdk_ui::timeline::TimelineEventItemId;
use robius_notifications::{Notification, ReplyUpdate};
use ruma::{OwnedEventId, OwnedRoomId, OwnedTransactionId, OwnedUserId, UserId, api::client::receipt::create_receipt::v3::ReceiptType};
use serde::{Deserialize, Serialize};
use tokio::{sync::{mpsc::UnboundedSender, oneshot}, task::JoinHandle, time::Instant};
use uuid::Uuid;
use crate::{background_time::BackgroundTime, home::poll::ChosenPollVote, push::PushSubject, settings::app_preferences::AutoShowMedia, shared::popup_list::PopupItem, sliding_sync::TimelineKind};
use self::journal::JournalEntry;

mod actions;
mod avatars;
mod executor;
mod extension;
mod gaps;
mod handled;
mod ids;
mod images;
mod interaction;
mod journal;
mod levels;
mod missed;
mod pipeline;
mod push_work;
mod pushed;
mod read_elsewhere;
mod read_state;
mod rejected_edits;
mod render;
mod status;
mod task;
mod ui;
mod unsent_messages;
mod unsent_room_actions;

pub use self::{
    gaps::Gap,
    ids::*,
    interaction::init_process,
    levels::{NotificationLevel, NotifyAbout},
    rejected_edits::RejectedEdit,
    ui::{
        init, handle_action, on_visible_screens_changed, set_timeline_at_bottom, set_shown_unsent_changes, clear_tapped_timeline,
        on_app_active_changed, on_background, on_foreground, save_state, on_shutdown, get_permission_state,
        request_permission, check_permission, open_system_settings, show_test_notification,
    },
};
pub(crate) use self::{
    executor::spawn_executor,
    extension::handle_pushed_notification,
    images::MessageImage,
    interaction::{APP_ID, APP_NAME},
    levels::{are_bot_messages_on, needs_every_encrypted_message, set_bot_messages_on},
    missed::{fetch_invited_rooms, fetch_rooms},
    render::{MessageBody, TEST_NOTIFICATION_TITLE, get_message_type_text, get_test_notification_body},
    task::spawn_notifications_task,
    unsent_messages::is_rejected_message,
    unsent_room_actions::{PinChanges, RoomAction},
};


/// The prefs the task and the executor need; `From<&AppPreferences>` and `Default` live in app_preferences.rs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct NotificationPrefs {
    pub is_enabled: bool,
    pub is_content_shown: bool,
    pub are_user_avatars_hidden: bool,
    pub are_room_avatars_hidden: bool,
    /// Where others' images show right away, which each room's media rules can override.
    pub auto_show_media: AutoShowMedia,
    /// Whether `auto_show_media` is a choice the user made here that isn't saved to their account yet,
    /// which then wins over the account's media preview config, like it does in the timeline.
    pub is_auto_show_media_unsaved: bool,
    pub receipt_type: ReceiptType,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SessionEnd {
    Logout,
    TokenExpired,
}

/// The Matrix core's session, as the login task publishes it.
#[derive(Clone)]
pub(crate) enum SessionState {
    Restoring,
    Ready(Client),
    SignedOut {
        /// How the last session ended, if a logout or an expired token ended it.
        ended: Option<SessionEnd>,
    },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PermissionState {
    #[default]
    Unknown,
    Granted,
    Denied,
    /// Notifications can't be shown here at all.
    Unavailable,
}

/// What the user can see right now: every timeline on screen and any invite screen shown.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct VisibleScreens {
    pub timelines: Vec<TimelineKind>,
    /// Those of `timelines` that aren't scrolled up, so they show the user's messages that haven't been sent yet.
    pub timelines_at_bottom: Vec<TimelineKind>,
    /// The messages in `timelines` that are on screen and that the user edited or deleted, but where that hasn't been sent yet.
    pub unsent_changes: Vec<OwnedEventId>,
    pub invites: Vec<OwnedRoomId>,
}

/// Actions posted to the UI thread by the crate's UI handler and the task.
///
/// This is NOT a widget action.
#[derive(Debug)]
pub(crate) enum NotificationsAction {
    TaskStarted { user_id: OwnedUserId, requests: NotificationsRequestSender },
    PermissionChanged(PermissionState),
    Interaction(ParsedInteraction),
    /// A notification tap is opening this timeline, which counts as reading what it shows once it's on screen.
    OpenedFromTap(TappedTimeline),
    /// We don't know this room yet, like when the user was invited to it while Robrix was closed.
    OpenOnceLoaded(RoomToOpen),
}

/// What a tap on a notification or on a shortcut opens.
#[derive(Clone, Debug)]
pub(crate) struct RoomToOpen {
    pub room_id: OwnedRoomId,
    pub thread_root_event_id: Option<OwnedEventId>,
    /// The message to go to there.
    pub timeline_event_id: Option<TimelineEventItemId>,
    pub is_notification_tap: bool,
}

/// A timeline that a notification tap opens.
#[derive(Clone, Debug)]
pub(crate) struct TappedTimeline {
    pub timeline_kind: TimelineKind,
    /// The message to go to there: the one the notification was for, or the earliest of several.
    /// One that hasn't been sent only has a transaction ID.
    pub timeline_event_id: Option<TimelineEventItemId>,
}

/// Emitted once a timeline that a notification tap opened is on screen, which counts as reading what it shows.
///
/// This is NOT a widget action.
#[derive(Clone, Debug)]
pub(crate) struct TappedTimelineShown(pub TappedTimeline);

/// A notification interaction, parsed off the UI thread without touching the SDK.
#[derive(Clone, Debug)]
pub(crate) struct ParsedInteraction {
    /// The account it belongs to; `None` when it names no notification.
    pub user_id: Option<OwnedUserId>,
    pub kind: ParsedInteractionKind,
    /// Hand it to the main window's `activate` as soon as this reaches the UI, since it's only good briefly.
    pub activation_token: Option<String>,
}

#[derive(Clone, Debug)]
pub(crate) enum ParsedInteractionKind {
    OpenRoom {
        room_id: OwnedRoomId,
        thread_root_event_id: Option<OwnedEventId>,
        /// The message to go to there, if the notification was for messages.
        timeline_event_id: Option<TimelineEventItemId>,
    },
    OpenConversation { room_id: OwnedRoomId, thread_root_event_id: Option<OwnedEventId> },
    OpenApp,
    OpenSettings,
    /// Reply or Mark as read, for the executor.
    Action(PendingAction),
    Dismissed { key: NotificationKey },
    /// The OS started Robrix to finish its pending work.
    ResumeWork,
}

/// A Reply or Mark as read, as the executor journals it.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum PendingAction {
    Reply {
        user_id: OwnedUserId,
        room_id: OwnedRoomId,
        text: String,
        /// The thread it goes to, whose notification it came from, or `None` for the main timeline.
        thread_root_event_id: Option<OwnedEventId>,
        read_targets: ReadTargets,
    },
    MarkAsRead {
        user_id: OwnedUserId,
        room_id: OwnedRoomId,
        /// The thread whose notification it came from, or `None` for the main timeline's.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        thread_root_event_id: Option<OwnedEventId>,
        read_targets: ReadTargets,
    },
}

impl PendingAction {
    pub fn user_id(&self) -> &UserId {
        match self {
            Self::Reply { user_id, .. } | Self::MarkAsRead { user_id, .. } => user_id,
        }
    }

    /// Returns the timeline whose notification this came from.
    pub fn timeline(&self) -> TimelineKind {
        let (Self::Reply { room_id, thread_root_event_id, .. } | Self::MarkAsRead { room_id, thread_root_event_id, .. }) = self;
        TimelineKind::new(room_id.clone(), thread_root_event_id.clone())
    }

    /// Returns the key of the notification this came from.
    pub fn to_notification_key(&self) -> NotificationKey {
        NotificationKey::for_timeline(self.user_id(), &self.timeline())
    }

    /// Returns whether this came from the newest message of a notification that carried `posted`.
    pub fn is_from_newest_message(&self, posted: Option<&ReadTargets>) -> bool {
        let (Self::Reply { read_targets, .. } | Self::MarkAsRead { read_targets, .. }) = self;
        read_targets.is_from_newest_message(posted)
    }
}

/// What one of the user's own read receipts or read markers covers.
pub(crate) enum OwnReceipt {
    /// Its timeline, up to and including its event.
    Timeline { timeline: TimelineKind, event_id: OwnedEventId },
    /// All of a room the user marked as read.
    Room { room_id: OwnedRoomId },
}

pub(crate) enum ExecutorRequest {
    Submit { action: PendingAction, completion: BackgroundTime },
    Replay { completion: Option<BackgroundTime> },
    /// From the replay task: what the journal holds for the signed-in user (empty when signed out).
    ReplayLoaded { entries: Vec<JournalEntry> },
    Finished { entry_id: Uuid, keep_entry: bool },
    Dismissed { key: NotificationKey, completion: BackgroundTime },
    /// From the matrix worker: what the user did in a room, in the order in which their homeserver should hear about it.
    RoomActions { user_id: OwnedUserId, room_id: OwnedRoomId, actions: Vec<RoomAction> },
    /// From the UI's session: we're up to date with the homeserver again, or for the first time.
    Synced,
    /// From the matrix worker: the user has read something, which we pass on to the notifications task.
    OwnReceiptAdded { user_id: OwnedUserId, receipt: OwnReceipt },
    SetNotificationsTask(Option<NotificationsRequestSender>),
    SetPrefs(NotificationPrefs),
    /// From the UI, see `NotificationsRequest::SetInForeground`.
    SetInForeground { is_in_foreground: bool, hold: Option<BackgroundTime> },
    /// From the notifications task, which knows whether the user is using Robrix right now.
    SetAppActive { is_app_active: bool },
    /// Shows a popup that says that a message in this room was rejected, unless a notification says the same.
    ShowRejectionPopup { room_id: OwnedRoomId, popup: PopupItem },
    /// Shows the rejection popups that waited, since the OS doesn't show our notifications about unsent messages.
    ShowWaitingPopups,
    /// From a timeline that was just loaded, which gets its rejected edits and the user's votes that we haven't sent yet.
    GetUnsentChanges { timeline_kind: TimelineKind },
    /// From the matrix worker, which takes over sending the user's vote in this poll if we haven't sent it yet.
    TakeUnsentVote { room_id: OwnedRoomId, poll_start_event_id: OwnedEventId, reply: oneshot::Sender<Option<ChosenPollVote>> },
    /// From the UI: the user has sent this rejected edit again or given up on it.
    ForgetRejectedEdit { transaction_id: OwnedTransactionId },
    /// The UI went away, which waits until the ack drops while we finish sending what we can
    /// and tell the user about messages that haven't been sent.
    UiDetached { ack: oneshot::Sender<()> },
}

pub(crate) type ExecutorSender = UnboundedSender<ExecutorRequest>;

#[derive(Clone, Debug)]
pub(crate) struct NotificationsRequestSender(UnboundedSender<NotificationsRequest>);

impl NotificationsRequestSender {
    pub(crate) fn set_prefs(&self, prefs: NotificationPrefs) {
        let _ = self.0.send(NotificationsRequest::SetPrefs(prefs));
    }

    pub(crate) fn notify_ui_attached(&self) {
        let _ = self.0.send(NotificationsRequest::UiAttached);
    }

    /// Tells the task no UI is attached and waits until it wrote its dedup state,
    /// and until the user knows about any message that didn't get sent.
    pub(crate) async fn notify_ui_detached(&self) {
        let (ack, acked) = oneshot::channel();
        let _ = self.0.send(NotificationsRequest::UiDetached { ack });
        let _ = acked.await;
    }

    /// Ends this session's notifications and waits until the task made its cleanup calls.
    pub(crate) async fn end_session(&self, end: SessionEnd) {
        let (ack, acked) = oneshot::channel();
        let _ = self.0.send(NotificationsRequest::EndSession { end, ack });
        let _ = acked.await;
    }

    /// Has the task handle what the push `id` is about, even without a UI; `done` gets an answer
    /// (or drops) once it's handled or `deadline` passed.
    pub(crate) fn push_received(&self, id: u64, subject: PushSubject, deadline: Instant, done: oneshot::Sender<()>) {
        let _ = self.0.send(NotificationsRequest::PushReceived { id, subject, deadline, done });
    }

    /// Shows whatever's pending now, saves the task's state and ends the work for the push `id`,
    /// since the OS is taking back the time it gave us for it; returns once that's done.
    pub(crate) async fn finish_push_work(&self, id: u64) {
        let (ack, acked) = oneshot::channel();
        let _ = self.0.send(NotificationsRequest::FinishPushWork { id, ack });
        let _ = acked.await;
    }
}

pub(crate) struct NotificationsTask {
    pub join_handle: JoinHandle<()>,
    pub requests: NotificationsRequestSender,
}

pub(crate) enum NotificationsRequest {
    SetPrefs(NotificationPrefs),
    /// A new UI's first request, which attaches it once we know what it shows.
    UiReady { is_app_active: bool, is_in_foreground: bool, visible: VisibleScreens },
    SetAppActive { is_app_active: bool },
    /// Whether the app is in the foreground, outside of which the OS may stop it at any time.
    /// The `hold` is what keeps it running until everything is sent.
    SetInForeground { is_in_foreground: bool, hold: Option<BackgroundTime> },
    /// Takes over what the notification service extension showed, before sync starts again.
    ImportPushed,
    SetVisibleScreens(VisibleScreens),
    RequestPermission,
    CheckPermission,
    /// Opens a joined room or an invite. We never offer to join any other room,
    /// but answer with [`NotificationsAction::OpenOnceLoaded`], since the sync may still bring it.
    OpenRoom(RoomToOpen),
    UiAttached,
    UiDetached { ack: oneshot::Sender<()> },
    /// From the UI's pause, background and quit, after which the OS can stop Robrix without warning.
    SaveState,
    /// The ack is `true` if the task took care of the notification itself.
    ActionSubmitted { action: PendingAction, ack: oneshot::Sender<bool> },
    StatusNoticeShown { key: NotificationKey },
    /// Shows that a message, an edit or a deletion hasn't been sent, unless the user has that message on screen.
    ShowUnsentMessage { key: NotificationKey, notification: Box<Notification> },
    CancelStatusNotice { key: NotificationKey },
    /// How a reply is going, from the executor. It goes on the notification it came from, which is that of the thread
    /// with the given root or else the room's main timeline's, only while that still shows the reply;
    /// otherwise only the reply's status notice (`key`) shows it.
    UpdateAfterReply {
        key: NotificationKey,
        thread_root_event_id: Option<OwnedEventId>,
        update: Box<ReplyUpdate>,
        ack: oneshot::Sender<()>,
    },
    /// Dropping `completion` tells the OS that we're done with the dismissal.
    Dismissed { key: NotificationKey, completion: BackgroundTime },
    /// The user has read something, so what that covers goes without waiting for sync to bring back their receipt.
    OwnReceiptAdded { user_id: OwnedUserId, receipt: OwnReceipt },
    EndSession { end: SessionEnd, ack: oneshot::Sender<()> },
    /// A push came, so we judge candidates even without a UI until what it's about is handled or `deadline` passes,
    /// and then answer on `done`.
    PushReceived { id: u64, subject: PushSubject, deadline: Instant, done: oneshot::Sender<()> },
    /// The OS is taking back the time it gave us for the push `id`, so what's pending shows now.
    FinishPushWork { id: u64, ack: oneshot::Sender<()> },
    /// A test push that the user asked for came through this push service.
    ShowTestNotification { provider_name: String },
}
