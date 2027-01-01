//! Robrix's per-process notifications setup and the crate's two interaction handlers.

use makepad_widgets::{Cx, error};
use matrix_sdk_ui::timeline::TimelineEventItemId;
use robius_notifications::{AppIdentity, Completion, Delivery, Interaction, InteractionKind, Launch};
use ruma::{EventId, RoomId};
use crate::{background_time::BackgroundTime, sliding_sync::{MatrixRequest, start_matrix_core, submit_async_request}};
use super::{
    MARK_AS_READ_ACTION_ID, META_EVENT_ID, META_READ_TARGETS, META_ROOM_ID, META_THREAD_ROOT_EVENT_ID, META_TRANSACTION_ID,
    NotificationKey, NotificationsAction, ParsedInteraction, ParsedInteractionKind, PendingAction, REPLY_ACTION_ID, ReadTargets, parse_conversation_id,
};

/// Robrix's id with the OS's notifications and push services. Dev builds get their own,
/// so they never take over a packaged Robrix's notifications or pushes.
pub(crate) const APP_ID: &str = if cfg!(packaging_build) { "rs.robius.robrix" } else { "rs.robius.robrix.dev" };

/// What the system calls Robrix.
pub(crate) const APP_NAME: &str = if cfg!(packaging_build) { "Robrix" } else { "Robrix (dev)" };

/// Registers Robrix with the OS's notifications; runs once per process, before any UI.
pub fn init_process() {
    let identity = AppIdentity::new(APP_ID, APP_NAME)
        .set_status_icon(include_bytes!("../../resources/icons/notification_small_icon.png"))
        .set_single_instance(true)
        .set_background_launch(crate::autostart::was_started_at_login());
    match robius_notifications::register_app(identity) {
        Ok(Launch::Exit) => std::process::exit(0),
        Ok(_) => {}
        Err(e) => error!("Couldn't register Robrix for system notifications: {e}"),
    }
    if let Err(e) = robius_notifications::set_interaction_handler(handle_interaction) {
        error!("Couldn't set the notification interaction handler: {e}");
    }
    // A process the OS started without a UI, for notifications or pushes, ends once the crate says it's idle.
    if let Err(e) = robius_notifications::set_idle_handler(Cx::quit_background_launch) {
        error!("Couldn't set the notification idle handler: {e}");
    }
    // While Robrix is active, it shows what each pushed message needs itself.
    robius_notifications::set_present_pushed_while_active(false);
}

/// The crate's background handler: actions go to the executor, everything else waits for a UI.
pub(crate) fn handle_interaction(interaction: Interaction, completion: Completion) -> Delivery {
    let Some(parsed) = ParsedInteraction::parse(&interaction) else { return Delivery::Handled };
    // Right away, since whoever handles this could still be waiting to write to a database.
    let completion = BackgroundTime::from(completion);
    match parsed.kind {
        ParsedInteractionKind::Action(action) => {
            start_matrix_core();
            submit_async_request(MatrixRequest::NotificationAction { action, completion });
        }
        ParsedInteractionKind::ResumeWork => {
            start_matrix_core();
            submit_async_request(MatrixRequest::ResumeNotificationWork { completion });
        }
        // Only a running core has state to clear, so a dismissal never starts one.
        ParsedInteractionKind::Dismissed { key } => submit_async_request(MatrixRequest::NotificationDismissed { key, completion }),
        // Taps and the settings link need a UI; this brings one up where the OS doesn't.
        _ => {
            Cx::request_ui();
            return Delivery::DeferToUi(interaction);
        }
    }
    Delivery::Handled
}

/// The crate's UI handler, set at each Startup: hands the interactions it held to the UI thread.
pub(crate) fn handle_ui_interaction(interaction: Interaction) {
    if let Some(parsed) = ParsedInteraction::parse(&interaction) {
        Cx::post_action(NotificationsAction::Interaction(parsed));
    }
}

impl ParsedInteraction {
    /// Parses an interaction with one of our notifications, or returns `None` if it's not one we act on.
    fn parse(interaction: &Interaction) -> Option<Self> {
        let get_metadata = |key: &str| interaction.metadata.iter().find_map(|(k, value)| (k == key).then_some(value.as_str()));
        let key = NotificationKey::from_notification_id(&interaction.notification_id);
        // The thread whose notification it is, if any.
        let key_thread_root_event_id = key.as_ref().and_then(NotificationKey::thread_root_event_id).map(ToOwned::to_owned);
        // A message in a room's notification from before threads had notifications of their own says which thread it's in.
        let get_thread_root_event_id = || key_thread_root_event_id.clone()
            .or_else(|| get_metadata(META_THREAD_ROOT_EVENT_ID).and_then(|id| EventId::parse(id).ok()));
        let kind = match (&interaction.kind, &key) {
            (InteractionKind::ResumeWork, _) => ParsedInteractionKind::ResumeWork,
            (InteractionKind::OpenSettings, _) => ParsedInteractionKind::OpenSettings,
            (InteractionKind::OpenConversation { conversation_id }, _) => {
                let timeline = parse_conversation_id(conversation_id)?;
                ParsedInteractionKind::OpenConversation {
                    room_id: timeline.room_id().clone(),
                    thread_root_event_id: timeline.thread_root_event_id().cloned(),
                }
            }
            // A placeholder that doesn't name an account only says which room its newest message is in.
            (InteractionKind::Activated, None) => match get_metadata(META_ROOM_ID).and_then(|id| RoomId::parse(id).ok()) {
                Some(room_id) => ParsedInteractionKind::OpenConversation { room_id, thread_root_event_id: None },
                None => ParsedInteractionKind::OpenApp,
            },
            // These open the room of the newest invite or message they're about.
            (InteractionKind::Activated, Some(NotificationKey::Invites { .. } | NotificationKey::Placeholder { .. })) => {
                match get_metadata(META_ROOM_ID).and_then(|id| RoomId::parse(id).ok()) {
                    Some(room_id) => ParsedInteractionKind::OpenRoom { room_id, thread_root_event_id: None, timeline_event_id: None },
                    None => ParsedInteractionKind::OpenApp,
                }
            }
            (InteractionKind::Activated, Some(NotificationKey::Test { .. })) => ParsedInteractionKind::OpenApp,
            (InteractionKind::Activated, Some(NotificationKey::UnsentMessage { timeline, transaction_id, .. })) => ParsedInteractionKind::OpenRoom {
                room_id: timeline.room_id().clone(),
                thread_root_event_id: timeline.thread_root_event_id().cloned(),
                timeline_event_id: Some(TimelineEventItemId::TransactionId(transaction_id.clone())),
            },
            (InteractionKind::Activated, Some(NotificationKey::UnsentEdit { timeline, event_id, .. }
                | NotificationKey::UnsentDeletion { timeline, event_id, .. })) => ParsedInteractionKind::OpenRoom {
                room_id: timeline.room_id().clone(),
                thread_root_event_id: timeline.thread_root_event_id().cloned(),
                timeline_event_id: Some(TimelineEventItemId::EventId(event_id.clone())),
            },
            (InteractionKind::Activated, Some(key)) => ParsedInteractionKind::OpenRoom {
                room_id: key.room_id()?.to_owned(),
                thread_root_event_id: get_thread_root_event_id(),
                timeline_event_id: get_metadata(META_EVENT_ID)
                    .and_then(|id| EventId::parse(id).ok())
                    .map(TimelineEventItemId::EventId)
                    .or_else(|| get_metadata(META_TRANSACTION_ID).map(|id| TimelineEventItemId::TransactionId(id.into()))),
            },
            (InteractionKind::Reply { action_id, text }, Some(NotificationKey::Room { user_id, room_id } | NotificationKey::Thread { user_id, room_id, .. }))
                if action_id == REPLY_ACTION_ID =>
            {
                ParsedInteractionKind::Action(PendingAction::Reply {
                    user_id: user_id.clone(),
                    room_id: room_id.clone(),
                    text: text.trim().to_owned(),
                    thread_root_event_id: get_thread_root_event_id(),
                    read_targets: ReadTargets::from_metadata(get_metadata(META_READ_TARGETS)?)?,
                })
            }
            (InteractionKind::Action { id }, Some(NotificationKey::Room { user_id, room_id } | NotificationKey::Thread { user_id, room_id, .. }))
                if id == MARK_AS_READ_ACTION_ID =>
            {
                ParsedInteractionKind::Action(PendingAction::MarkAsRead {
                    user_id: user_id.clone(),
                    room_id: room_id.clone(),
                    thread_root_event_id: key_thread_root_event_id.clone(),
                    read_targets: ReadTargets::from_metadata(get_metadata(META_READ_TARGETS)?)?,
                })
            }
            (InteractionKind::Dismissed, Some(key)) => ParsedInteractionKind::Dismissed { key: key.clone() },
            _ => return None,
        };
        Some(Self {
            user_id: key.map(|key| key.user_id().to_owned()),
            kind,
            activation_token: interaction.activation_token.clone(),
        })
    }
}
