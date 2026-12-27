//! Opening the links that the OS passes to Robrix, through `robius-url-handler`:
//! the browser login's redirect back to Robrix, links to Matrix rooms, spaces, messages and users
//! (`matrix:` URIs and matrix.to links), and Robrix's own links to its settings.
//!
//! This also opens the Matrix links that are clicked in Robrix outside of a `RoomScreen`, e.g., in a space's topic.

use makepad_widgets::*;
use matrix_sdk::ruma::matrix_uri::MatrixId;
use robius_url_handler::{AppUrls, Launch, OpenedUrl};
use crate::{
    app::{AppState, AppStateAction},
    home::{
        navigation_tab_bar::{NavigationBarAction, SelectedTab},
        room_screen::{NavigateToLinkAction, RoomLink, RoomLinkDestination, RoomLinkResolved},
        rooms_list::{RoomsListUpdate, enqueue_rooms_list_update},
    },
    login::login_screen::LoginAction,
    logout::logout_confirm_modal::LogoutAction,
    room::BasicRoomDetails,
    settings::{settings_catalog::parse_settings_link, settings_screen::open_settings},
    shared::popup_list::{PopupKind, enqueue_popup_notification},
    sliding_sync::{MatrixRequest, submit_async_request},
    utils,
};

/// The scheme of the browser login's redirect back to Robrix. OAuth servers only accept a scheme
/// that reverses the host of our `client_uri` (`robius.rs`).
pub(crate) const LOGIN_REDIRECT_SCHEME: &str = "rs.robius.robrix";
/// Where the browser login redirects to, where the OS opens the scheme above in this Robrix.
pub(crate) const LOGIN_REDIRECT_URI: &str = "rs.robius.robrix:/login";
/// The scheme of Matrix URIs, e.g., `matrix:r/robrix:matrix.org`.
const MATRIX_SCHEME: &str = "matrix";
/// The scheme of Robrix's own links, e.g., `robrix://settings/appearance/theme`.
const ROBRIX_SCHEME: &str = "robrix";

/// The URLs that Robrix opens, which its packaging registers it for.
pub(crate) fn get_app_urls() -> AppUrls {
    AppUrls::new(crate::notifications::APP_ID)
        .add_scheme(MATRIX_SCHEME)
        .add_scheme(ROBRIX_SCHEME)
        .add_scheme(LOGIN_REDIRECT_SCHEME)
}

/// Starts taking the links that the OS opens in Robrix. Runs once per process, before any UI,
/// and before the notifications' single instance, which would take a later launch without its links.
pub fn init_process() {
    match robius_url_handler::register(get_app_urls()) {
        // The running Robrix took this launch's links.
        Ok(Launch::Exit) => std::process::exit(0),
        Ok(_) => {}
        Err(e) => error!("Couldn't register Robrix to open links: {e}"),
    }
    // Links wait for our UI, which a process that started without one (e.g., for a push) brings up for them.
    robius_url_handler::set_wake_handler(Cx::request_ui);
}

/// Call from App's Startup: takes the links that came so far, and those that come later.
pub fn init() {
    robius_url_handler::set_handler(|opened| Cx::post_action(DeepLinkAction::Opened(opened)));
}

/// Call as Robrix shuts down, so a link opened from now on starts a new Robrix instead of being lost.
pub fn on_shutdown() {
    robius_url_handler::on_app_exit();
}

/// A link to open in Robrix. This is NOT a widget action.
#[derive(Debug)]
enum DeepLinkAction {
    /// A link that the OS opened in Robrix.
    Opened(OpenedUrl),
    /// A link that the home screen can show now, e.g., one that waited for the login.
    OpenInApp(String),
}

/// The links of one UI, kept in a `cx.global`.
#[derive(Default)]
struct DeepLinksUiState {
    /// The latest link that came before a login, which we open once logged in.
    parked_link: Option<String>,
    /// The room link we're resolving, whose destination we show once it's resolved.
    resolving_link: Option<RoomLink>,
}

/// Opens the given Matrix link in Robrix, wherever it was clicked.
///
/// A `RoomScreen` handles the links in it by itself, since it can also jump to an event in its timeline.
pub fn open_in_app(url: String) {
    Cx::post_action(DeepLinkAction::OpenInApp(url));
}

/// Handles the links to open in Robrix; returns whether `action` was consumed.
pub fn handle_action(cx: &mut Cx, action: &Action, app_state: &AppState, ui: &WidgetRef) -> bool {
    match action.downcast_ref() {
        Some(DeepLinkAction::Opened(opened)) => {
            // Activation tokens go stale fast, so we raise the window before anything else.
            ui.window(cx, ids!(main_window)).activate(cx, opened.activation_token.clone());
            open_url(cx, app_state, &opened.url);
            return true;
        }
        Some(DeepLinkAction::OpenInApp(url)) => {
            open_link(cx, app_state, url.clone());
            return true;
        }
        None => {}
    }

    if let Some(RoomLinkResolved { link, result }) = action.downcast_ref() {
        let state = cx.global::<DeepLinksUiState>();
        if state.resolving_link.as_ref() != Some(link) {
            return false;
        }
        state.resolving_link = None;
        match result {
            Ok(destination) => show_link_destination(cx, app_state, link, destination),
            Err(error_message) => enqueue_popup_notification(error_message.clone(), PopupKind::Error, None),
        }
        return true;
    }

    // A link that we're still resolving was for the account that just logged out.
    if let Some(LogoutAction::ClearAppState { .. }) = action.downcast_ref() {
        cx.global::<DeepLinksUiState>().resolving_link = None;
    }
    // The app handles a login itself too, so this doesn't consume it.
    // The link goes through the queue, so it lands once the home screen replaced the login screen.
    if let Some(LoginAction::LoginSuccess) = action.downcast_ref()
        && let Some(url) = cx.global::<DeepLinksUiState>().parked_link.take()
    {
        Cx::post_action(DeepLinkAction::OpenInApp(url));
    }
    false
}

/// Opens a link that the OS opened in Robrix.
fn open_url(cx: &mut Cx, app_state: &AppState, url: &str) {
    if url.starts_with(LOGIN_REDIRECT_URI) {
        // Only a login in progress waits for its redirect, which never happens while we're logged in.
        if app_state.logged_in {
            warning!("Ignoring a login redirect, since we're already logged in.");
        } else {
            submit_async_request(MatrixRequest::BrowserLoginRedirect { url: url.to_owned() });
        }
        return;
    }
    // Some apps write Matrix URIs with a `//` that MSC2312 doesn't have, e.g., `matrix://r/robrix:matrix.org`.
    let url = match url.split_once(':') {
        Some((scheme, rest)) if scheme.eq_ignore_ascii_case(MATRIX_SCHEME) => {
            format!("{MATRIX_SCHEME}:{}", rest.trim_start_matches('/'))
        }
        _ => url.to_owned(),
    };
    if utils::parse_matrix_link(&url).is_none() && parse_settings_link(&url).is_none() {
        enqueue_popup_notification(format!("Robrix can't open this link: {url}"), PopupKind::Error, None);
        return;
    }
    // The login screen covers everything that a link opens.
    if !app_state.logged_in {
        cx.global::<DeepLinksUiState>().parked_link = Some(url);
        enqueue_popup_notification("Robrix will open your link once you're logged in.", PopupKind::Info, Some(5.0));
        return;
    }
    open_link(cx, app_state, url);
}

/// Opens a link to the settings screen or to something in Matrix, once logged in.
fn open_link(cx: &mut Cx, app_state: &AppState, url: String) {
    match parse_settings_link(&url) {
        Some(target) => open_settings(target),
        None => open_matrix_link(cx, app_state, url),
    }
}

/// Opens a Matrix link: a user in the AddRoom screen, which shows their profile,
/// and anything else in the screen that shows it, once we know which one that is.
fn open_matrix_link(cx: &mut Cx, app_state: &AppState, url: String) {
    let Some((matrix_id, _via)) = utils::parse_matrix_link(&url) else { return };
    let (room_or_alias_id, event_id) = match matrix_id {
        MatrixId::Room(room_id) => (room_id.into(), None),
        MatrixId::RoomAlias(alias) => (alias.into(), None),
        MatrixId::Event(room_or_alias_id, event_id) => (room_or_alias_id, Some(event_id)),
        MatrixId::User(_) => {
            search_in_add_room(cx, app_state, url);
            return;
        }
        _ => {
            enqueue_popup_notification(format!("Robrix can't open this link: {url}"), PopupKind::Error, None);
            return;
        }
    };
    let link = RoomLink { room_or_alias_id, event_id, url };
    cx.global::<DeepLinksUiState>().resolving_link = Some(link.clone());
    submit_async_request(MatrixRequest::ResolveRoomLink { link, known_room_id: None });
}

/// Shows the screen of a link's room, space, or event, from whichever tab is shown now.
fn show_link_destination(cx: &mut Cx, app_state: &AppState, link: &RoomLink, destination: &RoomLinkDestination) {
    let (room_name_id, thread_root_event_id) = match destination {
        RoomLinkDestination::Timeline { room_name_id, timeline_kind } => match &link.event_id {
            Some(event_id) => {
                // The dock only shows the event's timeline in the Home and space tabs.
                reveal_home(cx, app_state);
                enqueue_rooms_list_update(RoomsListUpdate::ScrollToRoom(room_name_id.room_id().clone()));
                cx.action(NavigateToLinkAction::Event {
                    room_name_id: room_name_id.clone(),
                    timeline_kind: timeline_kind.clone(),
                    event_id: event_id.clone(),
                    description: String::from("the linked message"),
                });
                return;
            }
            None => (room_name_id, timeline_kind.thread_root_event_id().cloned()),
        },
        RoomLinkDestination::Invite(room_name_id) => (room_name_id, None),
        RoomLinkDestination::Space(space_name_id) => {
            cx.action(AppStateAction::NavigateToSpace { space_name_id: space_name_id.clone() });
            return;
        }
        RoomLinkDestination::NotJoined => {
            search_in_add_room(cx, app_state, link.url.clone());
            return;
        }
    };
    // This also leaves the AddRoom and Settings tabs, which would hide the room.
    cx.action(AppStateAction::NavigateToRoom {
        room_to_close: None,
        destination_room: BasicRoomDetails::Name(room_name_id.clone()),
        thread_root_event_id,
    });
}

/// Shows the link in the AddRoom screen, which shows what it leads to, e.g., a room's preview or a user's profile.
fn search_in_add_room(cx: &mut Cx, app_state: &AppState, url: String) {
    // The AddRoom screen only searches for links that come from the Home and space tabs.
    reveal_home(cx, app_state);
    cx.action(NavigationBarAction::GoToAddRoom { search_for: Some(url) });
}

/// Switches to the Home tab, unless the Home tab or a space's tab is shown already.
fn reveal_home(cx: &mut Cx, app_state: &AppState) {
    if !matches!(app_state.selected_tab, SelectedTab::Home | SelectedTab::Space { .. }) {
        cx.action(NavigationBarAction::GoToHome);
    }
}
