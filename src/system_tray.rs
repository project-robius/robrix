//! Robrix's icon in the system tray (the menu bar on macOS), which keeps Robrix running after its window closes,
//! e.g., so that notifications keep coming where no push service brings them.

use std::{thread, time::Duration};
use makepad_widgets::{image_cache::ImageBuffer, *};
use robius_notifications::{Notification, Sound};
use robius_system_tray::{Category, Icon, MenuItem, TrayEvent, TrayIcon};
use crate::{app::AppState, autostart, notifications::APP_ID, persistence};

/// The IDs of the entries in the icon's menu.
const OPEN_ID: &str = "open";
const QUIT_ID: &str = "quit";

/// The radius of the unread dot and the width of the gap around it, relative to the icon's size.
const DOT_RADIUS: f32 = 0.195;
const DOT_GAP: f32 = 0.065;
/// The same red as the badges of unread mentions.
const DOT_COLOR: [u8; 4] = [0xE7, 0x13, 0x36, 0xFF];

/// What the settings' descriptions call the place where the icon is.
pub const TRAY_NAME: &str = if cfg!(target_os = "macos") { "menu bar" } else { "system tray" };

/// The ID of the notification that the first closed window shows, and what it says.
const FIRST_CLOSE_NOTICE_ID: &str = "first close";
const FIRST_CLOSE_NOTICE: &str = if cfg!(target_os = "macos") {
    "To quit, right-click its icon in the menu bar or the Dock."
} else {
    "To quit, right-click its icon in the system tray (it may be behind the arrow there)."
};
/// Some desktops close every window as the user logs out, which ends Robrix sooner than this,
/// so the notice waits for a close where the user can read it.
const FIRST_CLOSE_NOTICE_DELAY: Duration = Duration::from_secs(2);
/// How long the icon has to show up when Robrix started without its window.
/// The rest of the desktop is still starting then, which can take a while on a slow computer.
const START_WITHOUT_WINDOW_TIMEOUT: Duration = Duration::from_secs(60);

/// Posted to the UI thread. This is NOT a widget action.
#[derive(Debug)]
pub(crate) enum SystemTrayAction {
    /// What the user did with the icon, or whether they can see it.
    Event(TrayEvent),
    HasUnreadChanged(bool),
    /// By now, the icon is there if the desktop has a tray.
    CheckIcon,
}

/// The tray icon of one UI, kept in a `cx.global`.
#[derive(Default)]
struct SystemTrayState {
    /// `None` while the user doesn't want Robrix to keep running, and on platforms where it has no icon.
    icon: Option<TrayIcon>,
    has_unread: bool,
}

/// Call from App's Startup: shows the icon, unless the user doesn't want Robrix to keep running.
pub fn init(cx: &mut Cx) {
    if persistence::load_keep_running_when_closed() {
        show_icon(cx);
    }
}

/// Call from App's Startup after [`init()`]: if the user logging in to their computer started Robrix,
/// this hides its window, unless they don't want that.
pub fn hide_window_on_login(cx: &mut Cx, ui: &WidgetRef) {
    if !autostart::was_started_at_login() || !persistence::load_hide_window_on_login() { return }
    let mut main_window = ui.window(cx, ids!(main_window));
    if !can_start_without_window(cx) {
        log!("Started when the user logged in to their computer, so the main window starts minimized.");
        main_window.minimize(cx);
        return;
    }
    log!("Started when the user logged in to their computer, so the main window stays closed.");
    script_apply_eval!(cx, main_window, { create_on_start: false });
    // The icon says once it's there, but not that it never will be.
    thread::spawn(|| {
        thread::sleep(START_WITHOUT_WINDOW_TIMEOUT);
        Cx::post_action(SystemTrayAction::CheckIcon);
    });
}

/// Returns whether Robrix can leave its window closed when it starts hidden, rather than only minimize it.
///
/// The icon isn't there yet at that point, so this goes by whether it was there before.
pub fn can_start_without_window(cx: &mut Cx) -> bool {
    persistence::load_keep_running_when_closed()
        && (can_run_without_window(cx) || persistence::load_can_run_without_window())
}

/// Call as Robrix shuts down, so the icon doesn't outlast it.
pub fn on_shutdown(cx: &mut Cx) {
    cx.global::<SystemTrayState>().icon = None;
}

fn show_icon(cx: &mut Cx) {
    let state = cx.global::<SystemTrayState>();
    let icon = match draw_icon(state.has_unread) {
        Ok(icon) => icon,
        Err(e) => {
            error!("Failed to draw the tray icon: {e}");
            return;
        }
    };
    let result = TrayIcon::builder(APP_ID, "Robrix", icon)
        .category(Category::Communications)
        .menu([
            MenuItem::new(OPEN_ID, "Open Robrix"),
            MenuItem::separator(),
            MenuItem::new(QUIT_ID, "Quit Robrix"),
        ])
        .show(|event| Cx::post_action(SystemTrayAction::Event(event)));
    match result {
        Ok(icon) => state.icon = Some(icon),
        Err(robius_system_tray::Error::Unsupported) => {}
        Err(e) => error!("Failed to show the tray icon: {e}"),
    }
}

/// Draws the icon again after something about it changed, if it's there.
fn redraw_icon(cx: &mut Cx) {
    let state = cx.global::<SystemTrayState>();
    let Some(icon) = &state.icon else { return };
    match draw_icon(state.has_unread) {
        Ok(new_icon) => icon.set_icon(new_icon),
        Err(e) => error!("Failed to draw the tray icon: {e}"),
    }
}

/// Returns Robrix's logo, with a dot in its corner if `has_unread`.
fn draw_icon(has_unread: bool) -> anyhow::Result<Icon> {
    let logo = ImageBuffer::from_png(include_bytes!("../resources/robrix_logo_alpha.png"))?;
    let size = logo.width as f32;
    let dot_center = (size * (1.0 - DOT_RADIUS), size * DOT_RADIUS);
    let mut rgba = Vec::with_capacity(logo.data.len() * 4);
    let mut dot = Vec::with_capacity(logo.data.len() * 4);
    for (index, pixel) in logo.data.iter().enumerate() {
        let [a, r, g, b] = pixel.to_be_bytes();
        let (x, y) = ((index % logo.width) as f32, (index / logo.width) as f32);
        let distance_to_dot = (x - dot_center.0).hypot(y - dot_center.1) / size - DOT_RADIUS;
        rgba.extend(if has_unread && distance_to_dot < DOT_GAP { [0; 4] } else { [r, g, b, a] });
        dot.extend(if has_unread && distance_to_dot < 0.0 { DOT_COLOR } else { [0; 4] });
    }
    let (width, height) = (logo.width as u32, logo.height as u32);
    let mut icon = Icon::from_rgba(width, height, rgba)?;
    if persistence::load_single_color_tray_icon() {
        icon = icon.as_template();
    }
    // The dot is a badge, so it stays red either way.
    Ok(icon.with_badge(Icon::from_rgba(width, height, dot)?))
}

/// Handles tray-related actions on the UI thread; returns whether `action` was consumed.
pub fn handle_action(cx: &mut Cx, action: &Action, ui: &WidgetRef) -> bool {
    let Some(tray_action) = action.downcast_ref::<SystemTrayAction>() else { return false };
    match tray_action {
        SystemTrayAction::Event(TrayEvent::MenuItem { id, .. }) if id == QUIT_ID => {
            cx.quit();
        }
        SystemTrayAction::Event(TrayEvent::Click { activation_token } | TrayEvent::MenuItem { activation_token, .. }) => {
            ui.window(cx, ids!(main_window)).activate(cx, activation_token.clone());
        }
        SystemTrayAction::Event(_) | SystemTrayAction::CheckIcon => {
            let can_run = can_run_without_window(cx);
            if !can_run {
                reopen_window(cx, ui);
            }
            // As the user logs out, the icon can go away before Robrix quits, but it'll be back at the next login.
            let is_settled = can_run || matches!(tray_action, SystemTrayAction::CheckIcon);
            if is_settled && can_run != persistence::load_can_run_without_window()
                && let Err(e) = persistence::save_can_run_without_window(can_run)
            {
                error!("Failed to save whether Robrix can run without its window: {e}");
            }
        }
        SystemTrayAction::HasUnreadChanged(has_unread) => {
            let state = cx.global::<SystemTrayState>();
            if state.has_unread == *has_unread { return true }
            state.has_unread = *has_unread;
            redraw_icon(cx);
        }
    }
    true
}

/// Opens the main window again if it's closed.
pub fn reopen_window(cx: &mut Cx, ui: &WidgetRef) {
    let main_window = ui.window(cx, ids!(main_window));
    if main_window.window_id().is_some_and(|id| !cx.windows[id].is_created) {
        main_window.activate(cx, None);
    }
}

/// Returns whether the user wants Robrix to keep running, and could get back to it without its window.
pub fn can_run_without_window(cx: &mut Cx) -> bool {
    cx.global::<SystemTrayState>().icon.as_ref().is_some_and(TrayIcon::can_run_without_window)
}

/// Returns whether Robrix keeps running after its window closes, which it only does while the user is logged in.
pub fn keeps_running_when_closed(cx: &mut Cx, app_state: &AppState) -> bool {
    app_state.logged_in && can_run_without_window(cx)
}

/// Sets whether Robrix keeps running after its window closes, which also shows or removes the icon.
pub fn set_keep_running_when_closed(cx: &mut Cx, keep_running: bool) -> anyhow::Result<()> {
    persistence::save_keep_running_when_closed(keep_running)?;
    if keep_running {
        show_icon(cx);
    } else {
        cx.global::<SystemTrayState>().icon = None;
        // The icon doesn't say this itself once it's dropped.
        cx.action(SystemTrayAction::Event(TrayEvent::VisibilityChanged(false)));
    }
    Ok(())
}

/// Sets whether the icon has a single color, like the others in the menu bar on macOS.
pub fn set_single_color_icon(cx: &mut Cx, is_single_color: bool) -> anyhow::Result<()> {
    persistence::save_single_color_tray_icon(is_single_color)?;
    redraw_icon(cx);
    Ok(())
}

/// Tells the user, once per device, that Robrix keeps running and how to quit it.
pub fn show_first_close_notice() {
    if persistence::load_is_first_close_notice_shown() { return }
    thread::spawn(|| {
        thread::sleep(FIRST_CLOSE_NOTICE_DELAY);
        let result = Notification::new()
            .set_id(FIRST_CLOSE_NOTICE_ID)
            .set_title("Robrix is still running")
            .set_body(FIRST_CLOSE_NOTICE)
            .set_sound(Sound::Silent)
            .show();
        match result {
            Ok(_) => if let Err(e) = persistence::save_is_first_close_notice_shown() {
                error!("Failed to save that we said that Robrix keeps running: {e}");
            }
            Err(e) => error!("Failed to say that Robrix keeps running: {e}"),
        }
    });
}
