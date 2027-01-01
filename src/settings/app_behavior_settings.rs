//! The App Behavior category of the settings screen: whether Robrix starts automatically (and hides its window then),
//! whether it keeps running in the system tray (and with which icon), and scrolling behavior.

use makepad_widgets::*;
use robius_autostart::Status as AutostartStatus;
use robius_system_tray::{Icon, TrayEvent};

use crate::{
    app::AppState,
    autostart::{self, AutostartAction},
    persistence,
    settings::{IS_MOUSE_LIKE_TOUCH, is_settings_screen_shown, set_toggle_enabled, update_toggle_description, app_preferences::{AppPreferences, AppPreferencesGlobal}},
    shared::popup_list::{enqueue_popup_notification, PopupKind},
    system_tray::{self, SystemTrayAction, TRAY_NAME},
};

// The descriptions beneath each on/off toggle, as `(on, off)` pairs.
const AUTOSTART_DESC: (&str, &str) = (
    "Currently: Robrix starts when you log in to your computer.",
    "Currently: Robrix doesn't start by itself.",
);
const AUTOSTART_DESC_NEEDS_APPROVAL: &str =
    "Currently: your system's settings keep Robrix from starting by itself.";

const HIDE_WINDOW_ON_LOGIN_DESC_MINIMIZED: &str =
    "Currently: Robrix starts with its window minimized.";
const HIDE_WINDOW_ON_LOGIN_DESC_OFF: &str =
    "Currently: Robrix starts with its window open.";
const HIDE_WINDOW_ON_LOGIN_DESC_DISABLED: &str =
    "Currently: not used, since Robrix doesn't start by itself.";

const SINGLE_COLOR_ICON_DESC: (&str, &str) = (
    "Currently: the icon is in one color, like the others in the menu bar.",
    "Currently: the icon is in color.",
);
const SINGLE_COLOR_ICON_DESC_DISABLED: &str =
    "Currently: there's no icon, since closing the window quits Robrix.";

const MOUSE_DRAG_SCROLLING_DESC: (&str, &str) = (
    "Currently: scroll via mouse wheel, trackpad, or clicking and dragging.",
    "Currently: scroll via mouse wheel or trackpad swipes.",
);

/// How long the tray icon has to show up after the user turned on `keep_running_toggle`.
const TRAY_CHECK_DELAY_SECS: f64 = 3.0;

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    mod.widgets.AppBehaviorSettings = #(AppBehaviorSettings::register_widget(vm)) {
        width: Fill, height: Fit
        flow: Down,

        // Only shown where the system can start Robrix automatically.
        automatic_startup_group := View {
            visible: false
            width: Fill, height: Fit
            flow: Down,

            mod.widgets.SettingsGroupTitle { text: "Automatic Startup" }
            mod.widgets.SettingsCard {
                autostart_setting := mod.widgets.SettingsItem {
                    autostart_toggle := mod.widgets.RobrixSettingsToggle {
                        active: false,
                        text: "Open Robrix when your computer starts"
                    }
                    autostart_description := mod.widgets.SettingsSectionDescription {
                        body: "" // set dynamically, see `AUTOSTART_DESC`
                    }
                }
                hide_window_on_login_setting := mod.widgets.SettingsItem {
                    hide_window_on_login_toggle := mod.widgets.RobrixSettingsToggle {
                        active: true,
                        text: "Hide (minimize) app window on login"
                    }
                    hide_window_on_login_description := mod.widgets.SettingsSectionDescription {
                        body: "" // set dynamically
                    }
                }
            }
        }

        // Only shown where Robrix can keep running without its window.
        system_tray_group := View {
            visible: false
            width: Fill, height: Fit
            flow: Down,

            mod.widgets.SettingsGroupTitle { text: "Menu Bar / System Tray" }
            mod.widgets.SettingsCard {
                keep_running_setting := mod.widgets.SettingsItem {
                    keep_running_toggle := mod.widgets.RobrixSettingsToggle {
                        active: true,
                        text: "Keep running when closed"
                    }
                    keep_running_description := mod.widgets.SettingsSectionDescription {
                        body: "" // set dynamically
                    }
                }
                // Hidden where every icon is in color.
                single_color_icon_setting := mod.widgets.SettingsItem {
                    single_color_icon_toggle := mod.widgets.RobrixSettingsToggle {
                        active: false,
                        text: "Use a single-color icon"
                    }
                    single_color_icon_description := mod.widgets.SettingsSectionDescription {
                        body: "" // set dynamically, see `SINGLE_COLOR_ICON_DESC`
                    }
                }
            }
        }

        mod.widgets.SettingsGroupTitle { text: "Scrolling" }
        mod.widgets.SettingsCard {
            hide_header_on_scroll_setting := mod.widgets.SettingsItem {
                hide_header_on_scroll_toggle := mod.widgets.RobrixSettingsToggle {
                    active: true,
                    text: "Hide top bar while scrolling"
                }
            }
            hide_bottom_bars_on_scroll_setting := mod.widgets.SettingsItem {
                hide_bottom_bars_on_scroll_toggle := mod.widgets.RobrixSettingsToggle {
                    active: false,
                    text: "Fully hide bottom bar while scrolling"
                }
            }
            // Hidden where a mouse acts like a touch, which can always drag to scroll.
            mouse_drag_scrolling_setting := mod.widgets.SettingsItem {
                mouse_drag_scrolling_toggle := mod.widgets.RobrixSettingsToggle {
                    active: true,
                    text: "Click and drag to scroll"
                }
                mouse_drag_scrolling_description := mod.widgets.SettingsSectionDescription {
                    body: "" // set dynamically, see `MOUSE_DRAG_SCROLLING_DESC`
                }
            }
        }
    }
}


/// The App Behavior category of the settings screen.
#[derive(Script, Widget)]
pub struct AppBehaviorSettings {
    #[deref] view: View,
    /// Runs until the tray icon should have shown up, see [`TRAY_CHECK_DELAY_SECS`].
    #[rust] tray_check_timer: Timer,
    /// Whether the system starts Robrix automatically, as far as we know.
    #[rust(AutostartStatus::Disabled)] autostart_status: AutostartStatus,
    /// What the user last chose for that, while the system is still changing it.
    #[rust] new_autostart_choice: Option<bool>,
}

impl ScriptHook for AppBehaviorSettings {
    fn on_after_apply(
        &mut self,
        vm: &mut ScriptVm,
        apply: &Apply,
        _scope: &mut Scope,
        _value: ScriptValue,
    ) {
        // See `AppearanceSettings::on_after_apply()`.
        if !apply.is_script_reapply() {
            return;
        }
        vm.with_cx_mut(|cx| {
            let prefs = cx.global::<AppPreferencesGlobal>().0.clone();
            self.populate_safe(cx, &prefs);
        });
    }
}

impl Widget for AppBehaviorSettings {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        if self.tray_check_timer.is_event(event).is_some() {
            self.update_keep_running_setting(cx);
        }
        // The user may have changed this in the system's settings meanwhile.
        if let Event::AppActiveChanged(true) = event && is_settings_screen_shown(scope) {
            autostart::check_status();
        }
        if let Event::Actions(actions) = event {
            self.handle_actions(cx, actions, scope);
        }
        self.view.handle_event(cx, event, scope);
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        self.view.draw_walk(cx, scope, walk)
    }
}

impl AppBehaviorSettings {
    fn handle_actions(&mut self, cx: &mut Cx, actions: &Actions, scope: &mut Scope) {
        let is_shown = is_settings_screen_shown(scope);
        let app_state = scope.data.get_mut::<AppState>().unwrap();

        for action in actions {
            if let Some(SystemTrayAction::Event(TrayEvent::VisibilityChanged(_))) = action.downcast_ref() {
                self.update_keep_running_setting(cx);
            }
            match action.downcast_ref() {
                // While we're changing it, only the result of that counts.
                Some(AutostartAction::Checked(status)) if self.new_autostart_choice.is_none() => {
                    self.show_autostart_status(cx, *status, Animate::No);
                }
                Some(AutostartAction::Changed { is_enabled, result }) => {
                    self.handle_autostart_change(cx, *is_enabled, result);
                }
                _ => {}
            }
        }

        if is_shown && let Some(is_enabled) = self.view.check_box(cx, ids!(autostart_toggle)).changed(actions) {
            // The system makes one change at a time, and then we go on with what the user chose meanwhile.
            if self.new_autostart_choice.replace(is_enabled).is_none() {
                autostart::set_enabled(is_enabled);
            }
        }

        if is_shown && let Some(hide_window) = self.view.check_box(cx, ids!(hide_window_on_login_toggle)).changed(actions) {
            match persistence::save_hide_window_on_login(hide_window) {
                Ok(()) => {
                    self.update_hide_window_on_login_setting(cx, Animate::No);
                    enqueue_popup_notification(
                        "Updated whether Robrix's window is hidden on login.",
                        PopupKind::Success,
                        Some(3.0),
                    );
                }
                Err(e) => {
                    error!("Failed to save whether Robrix's window is hidden on login. Error: {e}");
                    self.view.check_box(cx, ids!(hide_window_on_login_toggle)).set_active(cx, !hide_window, Animate::Yes);
                    enqueue_popup_notification(
                        "Failed to save whether Robrix's window is hidden on login.",
                        PopupKind::Error,
                        Some(4.0),
                    );
                }
            }
        }

        if is_shown && let Some(keep_running) = self.view.check_box(cx, ids!(keep_running_toggle)).changed(actions) {
            match system_tray::set_keep_running_when_closed(cx, keep_running) {
                Ok(()) => {
                    Self::update_keep_running_description(cx, &self.view, keep_running);
                    self.update_hide_window_on_login_setting(cx, Animate::No);
                    Self::update_single_color_icon_setting(cx, &self.view, keep_running, Animate::Yes);
                    // The icon isn't there right away, so we only check later whether there's still a tray.
                    self.tray_check_timer = cx.start_timeout(TRAY_CHECK_DELAY_SECS);
                    enqueue_popup_notification(
                        "Updated what closing the window does.",
                        PopupKind::Success,
                        Some(3.0),
                    );
                }
                Err(e) => {
                    error!("Failed to save whether Robrix keeps running when closed. Error: {e}");
                    self.view.check_box(cx, ids!(keep_running_toggle)).set_active(cx, !keep_running, Animate::Yes);
                    enqueue_popup_notification(
                        "Failed to save what closing the window does.",
                        PopupKind::Error,
                        Some(4.0),
                    );
                }
            }
        }

        if is_shown && let Some(is_single_color) = self.view.check_box(cx, ids!(single_color_icon_toggle)).changed(actions) {
            match system_tray::set_single_color_icon(cx, is_single_color) {
                Ok(()) => {
                    update_toggle_description(cx, &self.view, ids!(single_color_icon_description), is_single_color, SINGLE_COLOR_ICON_DESC);
                    enqueue_popup_notification(
                        "Updated Robrix's icon.",
                        PopupKind::Success,
                        Some(3.0),
                    );
                }
                Err(e) => {
                    error!("Failed to save whether the tray icon has a single color. Error: {e}");
                    self.view.check_box(cx, ids!(single_color_icon_toggle)).set_active(cx, !is_single_color, Animate::Yes);
                    enqueue_popup_notification(
                        "Failed to save which icon Robrix has.",
                        PopupKind::Error,
                        Some(4.0),
                    );
                }
            }
        }

        if is_shown
            && let Some(hide) = self.view.check_box(cx, ids!(hide_header_on_scroll_toggle)).changed(actions)
            && hide != app_state.app_prefs.hide_header_on_scroll
        {
            app_state.app_prefs.hide_header_on_scroll = hide;
            app_state.app_prefs.on_hide_header_on_scroll_changed(cx);
            enqueue_popup_notification(
                "Updated top bar scrolling.",
                PopupKind::Success,
                Some(3.0),
            );
        }

        if is_shown
            && let Some(hide) = self.view.check_box(cx, ids!(hide_bottom_bars_on_scroll_toggle)).changed(actions)
            && hide != app_state.app_prefs.hide_bottom_bars_on_scroll
        {
            app_state.app_prefs.hide_bottom_bars_on_scroll = hide;
            app_state.app_prefs.on_hide_bottom_bars_on_scroll_changed(cx);
            enqueue_popup_notification(
                "Updated bottom bar scrolling.",
                PopupKind::Success,
                Some(3.0),
            );
        }

        if is_shown
            && let Some(enabled) = self.view.check_box(cx, ids!(mouse_drag_scrolling_toggle)).changed(actions)
            && enabled != app_state.app_prefs.mouse_drag_scrolling
        {
            app_state.app_prefs.mouse_drag_scrolling = enabled;
            update_toggle_description(cx, &self.view, ids!(mouse_drag_scrolling_description), enabled, MOUSE_DRAG_SCROLLING_DESC);
            app_state.app_prefs.on_mouse_drag_scrolling_changed(cx);
            enqueue_popup_notification(
                "Updated mouse drag scrolling.",
                PopupKind::Success,
                Some(3.0),
            );
        }
    }

    /// Populates the widget from the given prefs. Called on initial open
    /// or when fresh prefs arrive.
    ///
    /// Don't call from `Event::ScriptReapply`; see [`Self::populate_safe`].
    pub fn populate(&mut self, cx: &mut Cx, prefs: &AppPreferences) {
        self.populate_safe(cx, prefs);
        autostart::check_status();

        // These use `set_active(Animate::No)`, which would panic from `on_after_apply`.
        self.view.check_box(cx, ids!(hide_window_on_login_toggle))
            .set_active(cx, persistence::load_hide_window_on_login(), Animate::No);
        self.view.check_box(cx, ids!(keep_running_toggle))
            .set_active(cx, persistence::load_keep_running_when_closed(), Animate::No);
        self.view.check_box(cx, ids!(single_color_icon_toggle))
            .set_active(cx, persistence::load_single_color_tray_icon(), Animate::No);
        self.view.check_box(cx, ids!(mouse_drag_scrolling_toggle))
            .set_active(cx, prefs.mouse_drag_scrolling, Animate::No);
        self.view.check_box(cx, ids!(hide_header_on_scroll_toggle))
            .set_active(cx, prefs.hide_header_on_scroll, Animate::No);
        self.view.check_box(cx, ids!(hide_bottom_bars_on_scroll_toggle))
            .set_active(cx, prefs.hide_bottom_bars_on_scroll, Animate::No);
    }

    /// Re-populated fields set by code, for use after an apply action reset things to DSL defaults.
    ///
    /// This is safe to call from `on_after_apply` inside `vm.with_cx_mut`.
    fn populate_safe(&self, cx: &mut Cx, prefs: &AppPreferences) {
        let view = &self.view;
        let can_start_automatically = autostart::is_supported();
        view.view(cx, ids!(automatic_startup_group)).set_visible(cx, can_start_automatically);
        // Searches and links go by the settings themselves.
        view.widget(cx, ids!(autostart_setting)).set_visible(cx, can_start_automatically);
        view.widget(cx, ids!(hide_window_on_login_setting)).set_visible(cx, can_start_automatically);
        self.update_keep_running_setting(cx);

        update_toggle_description(cx, view, ids!(mouse_drag_scrolling_description), prefs.mouse_drag_scrolling, MOUSE_DRAG_SCROLLING_DESC);
        view.widget(cx, ids!(mouse_drag_scrolling_setting)).set_visible(cx, !IS_MOUSE_LIKE_TOUCH);
    }

    /// Goes on after the system changed whether it starts Robrix automatically.
    fn handle_autostart_change(&mut self, cx: &mut Cx, is_enabled: bool, result: &robius_autostart::Result<AutostartStatus>) {
        let Some(choice) = self.new_autostart_choice else { return };
        if choice != is_enabled {
            autostart::set_enabled(choice);
            return;
        }
        self.new_autostart_choice = None;
        match result {
            Ok(status) => {
                self.show_autostart_status(cx, *status, Animate::Yes);
                if is_enabled && *status == AutostartStatus::NeedsApproval {
                    autostart::open_system_settings();
                    enqueue_popup_notification(
                        "To open Robrix when your computer starts, please allow it in your system's settings.",
                        PopupKind::Info,
                        Some(10.0),
                    );
                } else {
                    enqueue_popup_notification(
                        "Updated whether Robrix opens when your computer starts.",
                        PopupKind::Success,
                        Some(3.0),
                    );
                }
            }
            Err(e) => {
                error!("Failed to set whether Robrix starts automatically to {is_enabled}. Error: {e}");
                self.show_autostart_status(cx, self.autostart_status, Animate::Yes);
                enqueue_popup_notification(
                    "Failed to change whether Robrix opens when your computer starts.",
                    PopupKind::Error,
                    Some(4.0),
                );
            }
        }
    }

    fn show_autostart_status(&mut self, cx: &mut Cx, status: AutostartStatus, animate: Animate) {
        self.autostart_status = status;
        self.view.check_box(cx, ids!(autostart_toggle))
            .set_active(cx, status == AutostartStatus::Enabled, animate);
        let (on_text, off_text) = AUTOSTART_DESC;
        let text = match status {
            AutostartStatus::Enabled => on_text,
            AutostartStatus::NeedsApproval => AUTOSTART_DESC_NEEDS_APPROVAL,
            _ => off_text,
        };
        self.view.html(cx, ids!(autostart_description)).set_text(cx, text);
        self.update_hide_window_on_login_setting(cx, animate);
    }

    /// Shows how Robrix's window starts, and grays out that choice while Robrix doesn't start automatically.
    fn update_hide_window_on_login_setting(&self, cx: &mut Cx, animate: Animate) {
        let is_used = self.autostart_status == AutostartStatus::Enabled;
        set_toggle_enabled(cx, &self.view, ids!(hide_window_on_login_setting), ids!(hide_window_on_login_toggle), is_used, animate);
        let text = match persistence::load_hide_window_on_login() {
            _ if !is_used => HIDE_WINDOW_ON_LOGIN_DESC_DISABLED,
            true if system_tray::can_start_without_window(cx) => {
                &format!("Currently: Robrix starts with only its icon in the {TRAY_NAME}.")
            }
            true => HIDE_WINDOW_ON_LOGIN_DESC_MINIMIZED,
            false => HIDE_WINDOW_ON_LOGIN_DESC_OFF,
        };
        self.view.html(cx, ids!(hide_window_on_login_description)).set_text(cx, text);
    }

    /// Shows whether Robrix keeps running when its window closes, and with which icon, if it can do that.
    fn update_keep_running_setting(&self, cx: &mut Cx) {
        let view = &self.view;
        let keep_running = persistence::load_keep_running_when_closed();
        // The icon isn't there while this is off, but the user could only turn it off where there's a tray.
        let can_keep_running = !keep_running || system_tray::can_run_without_window(cx);
        view.view(cx, ids!(system_tray_group)).set_visible(cx, can_keep_running);
        // Searches and links go by the setting itself.
        view.widget(cx, ids!(keep_running_setting)).set_visible(cx, can_keep_running);
        view.widget(cx, ids!(single_color_icon_setting)).set_visible(cx, can_keep_running && Icon::is_template_supported());
        Self::update_keep_running_description(cx, view, keep_running);
        Self::update_single_color_icon_setting(cx, view, keep_running, Animate::No);
        // How the window starts depends on this, too.
        self.update_hide_window_on_login_setting(cx, Animate::No);
    }

    fn update_keep_running_description(cx: &mut Cx, view: &View, keep_running: bool) {
        let running_text = format!("Currently: closing the window leaves Robrix running in the {TRAY_NAME}.");
        let desc = (running_text.as_str(), "Currently: closing the window quits Robrix.");
        update_toggle_description(cx, view, ids!(keep_running_description), keep_running, desc);
    }

    /// Grays out the choice of the icon while there is none.
    fn update_single_color_icon_setting(cx: &mut Cx, view: &View, has_icon: bool, animate: Animate) {
        set_toggle_enabled(cx, view, ids!(single_color_icon_setting), ids!(single_color_icon_toggle), has_icon, animate);
        let (on_text, off_text) = SINGLE_COLOR_ICON_DESC;
        let text = match persistence::load_single_color_tray_icon() {
            _ if !has_icon => SINGLE_COLOR_ICON_DESC_DISABLED,
            true => on_text,
            false => off_text,
        };
        view.html(cx, ids!(single_color_icon_description)).set_text(cx, text);
    }
}

impl AppBehaviorSettingsRef {
    /// See [`AppBehaviorSettings::populate`].
    pub fn populate(&self, cx: &mut Cx, prefs: &AppPreferences) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.populate(cx, prefs);
    }
}
