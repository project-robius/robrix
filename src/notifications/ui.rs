//! The UI thread's side of notifications: `NotificationsUiState`, taps, and what's on screen.

use std::time::Duration;
use makepad_widgets::*;
use robius_notifications::{SettingsScope, UiHandlerGuard};
use ruma::{OwnedEventId, OwnedUserId};
use rustc_hash::{FxHashMap, FxHashSet};
use crate::{
    app::{AppState, AppStateAction, SelectedRoom},
    home::{
        home_screen::{MainViewVariantChangedAction, effective_is_desktop},
        navigation_tab_bar::{NavigationBarAction, SelectedTab},
        rooms_list::RoomsListAction,
    },
    login::login_screen::LoginAction,
    logout::logout_confirm_modal::LogoutAction,
    settings::{
        app_preferences::{AppPreferencesAction, AppPreferencesGlobal},
        settings_catalog::{SettingsCategory, SettingsTarget},
        settings_screen::open_settings,
    },
    shared::popup_list::{PopupKind, enqueue_popup_notification},
    sliding_sync::{TimelineKind, block_on_async_with_timeout},
};
use super::{
    NotificationPrefs, NotificationsAction, NotificationsRequest, NotificationsRequestSender,
    ParsedInteraction, ParsedInteractionKind, PermissionState, RoomToOpen, TappedTimeline, TappedTimelineShown, VisibleScreens,
    interaction,
    pushed::{AppActivity, AppMarker},
};

/// The notifications state of one UI, kept in a `cx.global`.
#[derive(Default)]
struct NotificationsUiState {
    session: Option<UiSession>,
    /// Whether the app is in the background, where the OS may suspend it at any time.
    is_in_background: bool,
    /// Tells the notification service extension that the session shows new messages itself, while it does.
    app_marker: Option<AppMarker>,
    /// Taps and settings links that came before a session started.
    parked_interactions: Vec<ParsedInteraction>,
    /// What we last told the session's task is on screen.
    last_visible_screens: VisibleScreens,
    /// The timelines that were at the bottom when they were last drawn, even if they're not on screen anymore.
    timelines_at_bottom: FxHashSet<TimelineKind>,
    /// The messages that each timeline showed when it was last drawn whose edit or deletion hadn't been sent yet, if it showed any.
    unsent_changes: FxHashMap<TimelineKind, Vec<OwnedEventId>>,
    /// The timeline a notification tap is opening, until it's on screen or something else gets opened.
    tapped_timeline: Option<TappedTimeline>,
    /// What opens as soon as its room is loaded, unless the user opens something else first.
    awaited_room: Option<RoomToOpen>,
    permission: PermissionState,
    /// Dropping it makes the crate hold taps again until the next UI's Startup.
    _ui_handler: Option<UiHandlerGuard>,
}

/// The notifications task of the session that's running right now.
struct UiSession {
    user_id: OwnedUserId,
    requests: NotificationsRequestSender,
}

impl NotificationsUiState {
    /// Sends `request` to the running task, forgetting that task if it already ended.
    fn send_request(&mut self, request: NotificationsRequest) {
        if let Some(session) = &self.session
            && session.requests.0.send(request).is_err()
        {
            self.session = None;
            self.app_marker = None;
        }
    }
}

/// Tells the notification service extension what Robrix is doing now.
///
/// It shows pushes itself unless there's a session to do that and the OS lets us run.
fn update_app_marker(cx: &mut Cx) {
    let activity = AppActivity::new(cx.is_app_active());
    let state = cx.global::<NotificationsUiState>();
    if state.session.is_none() || state.is_in_background {
        state.app_marker = None;
    } else if let Some(marker) = &state.app_marker {
        marker.set_activity(activity);
    } else {
        state.app_marker = AppMarker::new(activity);
    }
}

/// Call from App's Startup: tracks this UI and lets the crate hand over the taps it held.
pub fn init(cx: &mut Cx) {
    match robius_notifications::set_ui_interaction_handler(interaction::handle_ui_interaction) {
        Ok(ui_handler) => cx.global::<NotificationsUiState>()._ui_handler = Some(ui_handler),
        Err(e) => error!("Couldn't set the notifications UI handler: {e}"),
    }
}

/// Handles notification-related actions on the UI thread; returns whether `action` was consumed.
pub fn handle_action(cx: &mut Cx, action: &Action, app_state: &AppState, ui: &WidgetRef) -> bool {
    if let Some(notifications_action) = action.downcast_ref::<NotificationsAction>() {
        match notifications_action {
            NotificationsAction::TaskStarted { user_id, requests } => {
                let is_app_active = cx.is_app_active();
                let visible = get_visible_screens(cx, app_state);
                let state = cx.global::<NotificationsUiState>();
                state.session = Some(UiSession { user_id: user_id.clone(), requests: requests.clone() });
                state.last_visible_screens = visible.clone();
                let is_in_foreground = !state.is_in_background;
                state.send_request(NotificationsRequest::UiReady { is_app_active, is_in_foreground, visible });
                let parked_interactions = std::mem::take(&mut state.parked_interactions);
                update_app_marker(cx);
                for parsed in parked_interactions {
                    route_interaction(cx, parsed);
                }
            }
            NotificationsAction::PermissionChanged(permission) => {
                cx.global::<NotificationsUiState>().permission = *permission;
                crate::push::on_notifications_allowed_changed(*permission == PermissionState::Granted);
            }
            NotificationsAction::Interaction(parsed) => {
                if matches!(
                    parsed.kind,
                    ParsedInteractionKind::OpenRoom { .. }
                        | ParsedInteractionKind::OpenConversation { .. }
                        | ParsedInteractionKind::OpenApp
                ) {
                    // Activation tokens go stale fast, so we raise the window before anything else.
                    ui.window(cx, ids!(main_window)).activate(cx, parsed.activation_token.clone());
                }
                route_interaction(cx, parsed.clone());
            }
            NotificationsAction::OpenedFromTap(tapped_timeline) => {
                cx.global::<NotificationsUiState>().tapped_timeline = Some(tapped_timeline.clone());
                // It may be on screen already.
                on_visible_screens_changed(cx, app_state);
            }
            NotificationsAction::OpenOnceLoaded(room) => cx.global::<NotificationsUiState>().awaited_room = Some(room.clone()),
        }
        return true;
    }

    let state = cx.global::<NotificationsUiState>();
    if let Some(AppStateAction::RoomLoadedSuccessfully { room_name_id, .. }) = action.downcast_ref()
        && let Some(room) = state.awaited_room.take_if(|room| room.room_id == *room_name_id.room_id())
    {
        state.send_request(NotificationsRequest::OpenRoom(room));
    }
    if state.awaited_room.is_some() {
        let is_opening_something_else = match action.downcast_ref() {
            Some(AppStateAction::NavigateToRoom { .. } | AppStateAction::NavigateToSpace { .. }) => true,
            _ => matches!(action.downcast_ref(), Some(NavigationBarAction::TabSelected(tab)) if !matches!(tab, SelectedTab::Home))
                || matches!(action.as_widget_action().cast_ref(), RoomsListAction::Selected(_)),
        };
        if is_opening_something_else {
            state.awaited_room = None;
        }
    }

    // A tap only counts for the timeline it opens, so opening anything else ends it.
    let state = cx.global::<NotificationsUiState>();
    if let Some(TappedTimeline { timeline_kind: tapped_timeline, .. }) = &state.tapped_timeline {
        let is_opening_another_screen = match action.downcast_ref() {
            Some(AppStateAction::NavigateToRoom { destination_room, thread_root_event_id, .. }) => {
                destination_room.room_id() != tapped_timeline.room_id()
                    || thread_root_event_id.as_ref() != tapped_timeline.thread_root_event_id()
            }
            Some(AppStateAction::NavigateToSpace { .. }) => true,
            _ => match (action.as_widget_action().cast_ref(), tapped_timeline) {
                (RoomsListAction::Selected(SelectedRoom::JoinedRoom { room_name_id }), TimelineKind::MainRoom { room_id }) => {
                    room_name_id.room_id() != room_id
                }
                (
                    RoomsListAction::Selected(SelectedRoom::Thread { room_name_id, thread_root_event_id }),
                    TimelineKind::Thread { room_id, thread_root_event_id: tapped_thread_root_event_id },
                ) => room_name_id.room_id() != room_id || thread_root_event_id != tapped_thread_root_event_id,
                (RoomsListAction::Selected(_), _) => true,
                _ => false,
            },
        };
        if is_opening_another_screen {
            state.tapped_timeline = None;
        }
    }

    if matches!(action.downcast_ref(), Some(NavigationBarAction::TabSelected(_)))
        || action.downcast_ref::<MainViewVariantChangedAction>().is_some()
    {
        on_visible_screens_changed(cx, app_state);
        return false;
    }

    if matches!(
        action.downcast_ref(),
        Some(
            AppPreferencesAction::ShowSystemNotificationsChanged(_)
            | AppPreferencesAction::ShowNotificationContentChanged(_)
            | AppPreferencesAction::PlaySoundForAllNewMessagesChanged(_)
            | AppPreferencesAction::HideAvatarsChanged
            | AppPreferencesAction::AutoShowMediaChanged(_)
            | AppPreferencesAction::ReadReceiptsPrivacyChanged(_)
        )
    ) {
        let prefs = NotificationPrefs {
            is_auto_show_media_unsaved: app_state.unsaved_media_preview_config.media_previews.is_some(),
            ..NotificationPrefs::from(&cx.global::<AppPreferencesGlobal>().0)
        };
        cx.global::<NotificationsUiState>().send_request(NotificationsRequest::SetPrefs(prefs));
        return false;
    }

    if matches!(action.downcast_ref(), Some(LogoutAction::ClearAppState { .. }))
        || (app_state.logged_in && matches!(action.downcast_ref(), Some(LoginAction::LoginFailure(_))))
    {
        let state = cx.global::<NotificationsUiState>();
        state.session = None;
        state.parked_interactions.clear();
        state.tapped_timeline = None;
        state.awaited_room = None;
        update_app_marker(cx);
    }
    false
}

/// Tells the running session what's on screen now; cheap when nothing changed.
pub fn on_visible_screens_changed(cx: &mut Cx, app_state: &AppState) {
    if cx.global::<NotificationsUiState>().session.is_none() {
        return;
    }
    let visible_screens = get_visible_screens(cx, app_state);
    let state = cx.global::<NotificationsUiState>();
    let tapped_timeline = state.tapped_timeline.take_if(|tapped| visible_screens.timelines.contains(&tapped.timeline_kind));
    if state.last_visible_screens != visible_screens {
        state.last_visible_screens = visible_screens.clone();
        state.send_request(NotificationsRequest::SetVisibleScreens(visible_screens));
    }
    if let Some(tapped_timeline) = tapped_timeline {
        cx.action(TappedTimelineShown(tapped_timeline));
    }
}

/// Records whether a timeline that was just drawn is at the bottom; cheap when nothing changed.
pub fn set_timeline_at_bottom(cx: &mut Cx, app_state: &AppState, timeline: &TimelineKind, is_at_bottom: bool) {
    let timelines_at_bottom = &mut cx.global::<NotificationsUiState>().timelines_at_bottom;
    if timelines_at_bottom.contains(timeline) == is_at_bottom { return }
    if is_at_bottom {
        timelines_at_bottom.insert(timeline.clone());
    } else {
        timelines_at_bottom.remove(timeline);
    }
    on_visible_screens_changed(cx, app_state);
}

/// Records the messages that a timeline shows, now that it was drawn, whose edit or deletion hasn't been sent yet;
/// cheap when nothing changed.
pub fn set_shown_unsent_changes(cx: &mut Cx, app_state: &AppState, timeline: &TimelineKind, event_ids: Vec<OwnedEventId>) {
    let unsent_changes = &mut cx.global::<NotificationsUiState>().unsent_changes;
    if unsent_changes.get(timeline).map_or(&[][..], Vec::as_slice) == event_ids { return }
    if event_ids.is_empty() {
        unsent_changes.remove(timeline);
    } else {
        unsent_changes.insert(timeline.clone(), event_ids);
    }
    on_visible_screens_changed(cx, app_state);
}

/// Call where HomeScreen drops a navigation, so a tap it was opening can't count for a later open.
pub fn clear_tapped_timeline(cx: &mut Cx) {
    cx.global::<NotificationsUiState>().tapped_timeline = None;
}

/// Tells the running session whether the user is using Robrix right now.
pub fn on_app_active_changed(cx: &mut Cx, is_app_active: bool) {
    update_app_marker(cx);
    cx.global::<NotificationsUiState>().send_request(NotificationsRequest::SetAppActive { is_app_active });
}

/// Call when the app goes to the background, where the OS may suspend it, so the notification service extension
/// shows pushes from now on, and whatever hasn't been sent yet gets some more time.
pub fn on_background(cx: &mut Cx) {
    let state = cx.global::<NotificationsUiState>();
    state.is_in_background = true;
    state.awaited_room = None;
    if state.session.is_some() {
        // We ask for that time here, since the OS could suspend us before the session finds out what's left to send.
        let hold = Some(robius_notifications::begin_work());
        state.send_request(NotificationsRequest::SetInForeground { is_in_foreground: false, hold });
    }
    update_app_marker(cx);
}

/// Call when the app comes to the foreground, before sync starts again, so the running session
/// takes over what the notification service extension showed in the meantime first.
pub fn on_foreground(cx: &mut Cx) {
    cx.global::<NotificationsUiState>().is_in_background = false;
    update_app_marker(cx);
    let state = cx.global::<NotificationsUiState>();
    state.send_request(NotificationsRequest::SetInForeground { is_in_foreground: true, hold: None });
    state.send_request(NotificationsRequest::ImportPushed);
}

/// Call from App's `persist_runtime_state`, so the running session saves what it changed.
pub fn save_state(cx: &mut Cx) {
    cx.global::<NotificationsUiState>().send_request(NotificationsRequest::SaveState);
}

/// Call first in App's Shutdown, which on some platforms only means this UI is going away.
pub fn on_shutdown(cx: &mut Cx) {
    let state = cx.global::<NotificationsUiState>();
    state._ui_handler = None;
    state.app_marker = None;
    let Some(session) = state.session.take() else { return };
    if block_on_async_with_timeout(Some(Duration::from_secs(3)), session.requests.notify_ui_detached()).is_err() {
        error!("Timed out waiting for the notifications task to save its state before shutdown.");
    }
}

pub fn get_permission_state(cx: &mut Cx) -> PermissionState {
    cx.global::<NotificationsUiState>().permission
}

pub fn request_permission(cx: &mut Cx) {
    cx.global::<NotificationsUiState>().send_request(NotificationsRequest::RequestPermission);
}

/// Checks the permission again without asking, since the user can change it in the system settings.
pub fn check_permission(cx: &mut Cx) {
    cx.global::<NotificationsUiState>().send_request(NotificationsRequest::CheckPermission);
}

/// Opens the system's notification settings for Robrix, or tells the user we couldn't.
pub fn open_system_settings() {
    if let Err(e) = robius_notifications::open_notification_settings(SettingsScope::App) {
        error!("Failed to open the system's notification settings. Error: {e}");
        enqueue_popup_notification(
            "Could not open your system's notification settings.",
            PopupKind::Error,
            Some(6.0),
        );
    }
}

/// Shows the test notification for a test push that the user asked for, which came through `provider_name`.
pub fn show_test_notification(cx: &mut Cx, provider_name: &str) {
    cx.global::<NotificationsUiState>()
        .send_request(NotificationsRequest::ShowTestNotification { provider_name: provider_name.to_owned() });
}

/// Opens what a tap or the settings link asks for, or holds it until a session starts.
fn route_interaction(cx: &mut Cx, parsed: ParsedInteraction) {
    let state = cx.global::<NotificationsUiState>();
    let Some(session) = &state.session else {
        if matches!(
            parsed.kind,
            ParsedInteractionKind::OpenRoom { .. }
                | ParsedInteractionKind::OpenConversation { .. }
                | ParsedInteractionKind::OpenSettings
        ) {
            state.parked_interactions.push(parsed);
        }
        return;
    };
    match parsed.kind {
        ParsedInteractionKind::OpenRoom { room_id, thread_root_event_id, timeline_event_id } => {
            // A tap on another account's notification only raises the window.
            if parsed.user_id.as_ref() == Some(&session.user_id) {
                state.send_request(NotificationsRequest::OpenRoom(RoomToOpen {
                    room_id,
                    thread_root_event_id,
                    timeline_event_id,
                    is_notification_tap: true,
                }));
            }
        }
        ParsedInteractionKind::OpenConversation { room_id, thread_root_event_id } => {
            // A shortcut isn't a tap, even when it opens the timeline a tap was still opening.
            state.tapped_timeline = None;
            state.send_request(NotificationsRequest::OpenRoom(RoomToOpen {
                room_id,
                thread_root_event_id,
                timeline_event_id: None,
                is_notification_tap: false,
            }));
        }
        ParsedInteractionKind::OpenSettings => {
            // Both actions go through the queue, so they land after LoginSuccess's GoToHome.
            open_settings(Some(SettingsTarget::Category(SettingsCategory::Notifications)));
        }
        // Raising the window was all that opening the app asked for.
        ParsedInteractionKind::OpenApp => {}
        // The background handler sends these to the executor instead.
        ParsedInteractionKind::Action(_)
        | ParsedInteractionKind::Dismissed { .. }
        | ParsedInteractionKind::ResumeWork => {}
    }
}

fn get_visible_screens(cx: &mut Cx, app_state: &AppState) -> VisibleScreens {
    let mut visible_screens = VisibleScreens::default();
    // Settings and AddRoom cover every room screen.
    if matches!(app_state.selected_tab, SelectedTab::Settings | SelectedTab::AddRoom) {
        return visible_screens;
    }
    let shown_screens = if effective_is_desktop(cx) {
        app_state.visible_dock_rooms.as_slice()
    } else {
        app_state.selected_room.as_slice()
    };
    for screen in shown_screens {
        match screen {
            SelectedRoom::JoinedRoom { room_name_id } => {
                visible_screens.timelines.push(TimelineKind::MainRoom { room_id: room_name_id.room_id().clone() });
            }
            SelectedRoom::Thread { room_name_id, thread_root_event_id } => {
                visible_screens.timelines.push(TimelineKind::Thread {
                    room_id: room_name_id.room_id().clone(),
                    thread_root_event_id: thread_root_event_id.clone(),
                });
            }
            SelectedRoom::InvitedRoom { room_name_id } => {
                visible_screens.invites.push(room_name_id.room_id().clone());
            }
            SelectedRoom::Space { .. } | SelectedRoom::RoomPane { .. } => {}
        }
    }
    let state = cx.global::<NotificationsUiState>();
    visible_screens.timelines_at_bottom = visible_screens.timelines.iter()
        .filter(|timeline| state.timelines_at_bottom.contains(timeline))
        .cloned()
        .collect();
    visible_screens.unsent_changes = visible_screens.timelines.iter()
        .filter_map(|timeline| state.unsent_changes.get(timeline))
        .flatten()
        .cloned()
        .collect();
    visible_screens
}
