//! System notifications for new messages and invites, shown through `robius-notifications`.

use matrix_sdk::Client;
use robius_notifications::{Completion, ReplyUpdate};
use ruma::{OwnedEventId, OwnedRoomId, OwnedUserId, UserId, api::client::receipt::create_receipt::v3::ReceiptType};
use serde::{Deserialize, Serialize};
use tokio::{sync::{mpsc::UnboundedSender, oneshot}, task::JoinHandle};
use uuid::Uuid;
use crate::{settings::app_preferences::AutoShowMedia, sliding_sync::TimelineKind};
use self::journal::JournalEntry;

mod actions;
mod avatars;
mod executor;
mod handled;
mod ids;
mod images;
mod interaction;
mod journal;
mod pipeline;
mod read_state;
mod render;
mod status;
mod task;
mod ui;

pub use self::{
    ids::*,
    interaction::init_process,
    ui::{
        init, handle_action, on_visible_screens_changed, clear_tapped_timeline, on_app_active_changed, save_state, on_shutdown,
        get_permission_state, request_permission, check_permission, open_system_settings,
    },
};
pub(crate) use self::{executor::spawn_executor, task::spawn_notifications_task};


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
    OpenedFromTap(TimelineKind),
}

/// Emitted once a timeline that a notification tap opened is on screen, which counts as reading what it shows.
///
/// This is NOT a widget action.
#[derive(Clone, Debug)]
pub(crate) struct TappedTimelineShown {
    pub timeline_kind: TimelineKind,
}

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
    OpenRoom { room_id: OwnedRoomId, thread_root_event_id: Option<OwnedEventId> },
    OpenConversation { room_id: OwnedRoomId },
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
        thread_root_event_id: Option<OwnedEventId>,
        read_targets: ReadTargets,
    },
    MarkAsRead {
        user_id: OwnedUserId,
        room_id: OwnedRoomId,
        read_targets: ReadTargets,
    },
}

impl PendingAction {
    pub fn user_id(&self) -> &UserId {
        match self {
            Self::Reply { user_id, .. } | Self::MarkAsRead { user_id, .. } => user_id,
        }
    }

    pub fn to_room_key(&self) -> NotificationKey {
        let (Self::Reply { user_id, room_id, .. } | Self::MarkAsRead { user_id, room_id, .. }) = self;
        NotificationKey::Room { user_id: user_id.clone(), room_id: room_id.clone() }
    }

    /// Returns whether this came from the newest message of a room notification that carried `posted`.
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
    Submit { action: PendingAction, completion: Completion },
    Replay { completion: Option<Completion> },
    /// From the replay task: what the journal holds for the signed-in user (empty when signed out).
    ReplayLoaded { entries: Vec<JournalEntry> },
    Finished { entry_id: Uuid, keep_entry: bool },
    Dismissed { key: NotificationKey },
    /// From the matrix worker: the server took one of the user's own receipts, which we pass on to the notifications task.
    OwnReceiptSent { user_id: OwnedUserId, receipt: OwnReceipt },
    SetNotificationsTask(Option<NotificationsRequestSender>),
    SetPrefs(NotificationPrefs),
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

    /// Tells the task no UI is attached and waits until it wrote its dedup state.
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
}

pub(crate) struct NotificationsTask {
    pub join_handle: JoinHandle<()>,
    pub requests: NotificationsRequestSender,
}

pub(crate) enum NotificationsRequest {
    SetPrefs(NotificationPrefs),
    /// A new UI's first request, which attaches it once we know what it shows.
    UiReady { is_app_active: bool, visible: VisibleScreens },
    SetAppActive { is_app_active: bool },
    SetVisibleScreens(VisibleScreens),
    RequestPermission,
    CheckPermission,
    /// Opens a joined room or an invite, ignoring any other room so we never offer to join it.
    OpenRoom { room_id: OwnedRoomId, thread_root_event_id: Option<OwnedEventId>, is_notification_tap: bool },
    UiAttached,
    UiDetached { ack: oneshot::Sender<()> },
    /// From the UI's pause, background and quit, after which the OS can stop Robrix without warning.
    SaveState,
    /// The ack is `true` if the task took care of the notification itself.
    ActionSubmitted { action: PendingAction, ack: oneshot::Sender<bool> },
    StatusNoticeShown { key: NotificationKey },
    /// How a reply is going, from the executor. It goes on the room's notification only while that
    /// still shows the reply; otherwise only the reply's status notice (`key`) shows it.
    UpdateAfterReply { key: NotificationKey, update: Box<ReplyUpdate>, ack: oneshot::Sender<()> },
    Dismissed { key: NotificationKey },
    /// The server took one of the user's own receipts, so what it covers goes without waiting for sync to bring it back.
    OwnReceiptSent { user_id: OwnedUserId, receipt: OwnReceipt },
    EndSession { end: SessionEnd, ack: oneshot::Sender<()> },
}
