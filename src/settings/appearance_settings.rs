//! The Appearance category of the settings screen: the theme, layout and zoom, highlighting items on hover,
//! how the timeline shows messages, whether it shows read receipts and typing notices, scrolling behavior,
//! whether Robrix starts automatically (and hides its window then), and whether it keeps running in the system tray
//! (and with which icon).

use makepad_widgets::*;
use robius_autostart::Status as AutostartStatus;
use robius_system_tray::{Icon, TrayEvent};

use crate::{
    app::AppState,
    autostart::{self, AutostartAction},
    persistence,
    settings::{is_settings_screen_shown, set_toggle_enabled, update_toggle_description, app_preferences::{AppPreferences, AppPreferencesAction, AppPreferencesGlobal, Appearance, AppearanceGlobal, MaxTextWidth, UiZoom, ViewModeOverride, set_appearance}, settings_slider::SettingsSliderWidgetExt, text_rendering::{is_simpler_text_rendering_enabled, set_simpler_text_rendering}, timeline_layout_picker::TimelineLayoutPickerWidgetExt},
    shared::popup_list::{enqueue_popup_notification, PopupKind},
    system_tray::{self, SystemTrayAction, TRAY_NAME},
};

#[cfg(target_vendor = "apple")]
const UI_ZOOM_DESCRIPTION: &str = "Scales the entire UI uniformly.<br>'Cmd⌘ + +/-' zooms in or out, 'Cmd⌘ + 0' resets zoom";
#[cfg(not(target_vendor = "apple"))]
const UI_ZOOM_DESCRIPTION: &str = "Scales the entire UI uniformly.<br>'Ctrl + +/-' zooms in or out, 'Ctrl + 0' resets zoom.";

const APPEARANCE_DESC_AUTO: &str =
    "Currently: Robrix matches your system's light or dark appearance.";
const APPEARANCE_DESC_LIGHT: &str =
    "Currently: Robrix always uses the light theme.";
const APPEARANCE_DESC_DARK: &str =
    "Currently: Robrix always uses the dark theme.";

const VIEW_MODE_DESC_AUTOMATIC: &str =
    "Currently: Robrix adapts its layout to the window's width.";
const VIEW_MODE_DESC_FORCE_WIDE: &str =
    "Currently: Robrix always uses the wide (desktop) layout.";
const VIEW_MODE_DESC_FORCE_NARROW: &str =
    "Currently: Robrix always uses the narrow (mobile) layout.";

// The descriptions beneath each on/off toggle, as `(on, off)` pairs.
const HIGHLIGHT_ON_HOVER_DESC: (&str, &str) = (
    "Currently: messages, rooms, and other items are highlighted when you hover over them.",
    "Currently: messages, rooms, and other items aren't highlighted when you hover over them.",
);
const SHOW_READ_RECEIPTS_DESC: (&str, &str) = (
    "Currently: each message shows the avatars of people who have read it.",
    "Currently: messages don't show who has read them.",
);
const SHOW_TYPING_NOTICES_DESC: (&str, &str) = (
    "Currently: a notice appears in a room when others are typing.",
    "Currently: you won't see when others are typing.",
);
const MOUSE_DRAG_SCROLLING_DESC: (&str, &str) = (
    "Currently: scroll via mouse wheel, trackpad, or clicking and dragging.",
    "Currently: scroll via mouse wheel or trackpad swipes.",
);
const SINGLE_COLOR_ICON_DESC: (&str, &str) = (
    "Currently: the icon is in one color, like the others in the menu bar.",
    "Currently: the icon is in color.",
);
const SINGLE_COLOR_ICON_DESC_DISABLED: &str =
    "Currently: there's no icon, since closing the window quits Robrix.";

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

/// How long the tray icon has to show up after the user turned on `keep_running_toggle`.
const TRAY_CHECK_DELAY_SECS: f64 = 3.0;

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    mod.widgets.AppearanceSettings = #(AppearanceSettings::register_widget(vm)) {
        width: Fill, height: Fit
        flow: Down,

        mod.widgets.SettingsGroupTitle { text: "Display" }
        mod.widgets.SettingsCard {
            theme_setting := mod.widgets.SettingsItem {
                mod.widgets.SettingsRow {
                    mod.widgets.SettingsRowLabel { text: "Theme:" }
                    appearance_dropdown := mod.widgets.RobrixSettingsDropDown {
                        labels: ["Auto (follow system)", "Light Theme", "Dark Theme"]
                        selected_item: 0
                    }
                }
                appearance_description := mod.widgets.SettingsItemDescription {
                    body: "" // set dynamically, see `APPEARANCE_DESC_*`
                }
            }

            view_mode_setting := mod.widgets.SettingsItem {
                mod.widgets.SettingsRow {
                    mod.widgets.SettingsRowLabel { text: "View mode:" }
                    view_mode_dropdown := mod.widgets.RobrixSettingsDropDown {
                        labels: ["Automatic (default)", "Force wide (desktop)", "Force narrow (mobile)"]
                        selected_item: 0
                    }
                }
                view_mode_description := mod.widgets.SettingsItemDescription {
                    body: "" // set dynamically, see `VIEW_MODE_DESC_*`
                }
            }

            ui_zoom_setting := mod.widgets.SettingsItem {
                mod.widgets.SettingsRow {
                    mod.widgets.SettingsRowLabel { text: "UI zoom:" }

                    ui_zoom_controls := View {
                        width: Fit
                        height: Fit
                        flow: Right,
                        margin: Inset{left: -0.5, top: 6, bottom: 6}
                        align: Align{y: 0.5}
                        spacing: 4

                        ui_zoom_minus_button := RobrixNeutralIconButton {
                            width: 28, height: 28,
                            padding: 0
                            align: Align{x: 0.5, y: 0.5}
                            draw_text +: {
                                text_style: mod.widgets.SETTINGS_REGULAR_TEXT_STYLE { font_size: 14 },
                            }
                            text: "-"
                        }

                        ui_zoom_input := RobrixTextInput {
                            width: 60, height: Fit
                            align: Align {y: 0.5}
                            padding: Inset{left: 8, right: 8, top: 5, bottom: 5}
                            empty_text: "100%"
                            autocapitalize: None,
                            autocorrect: Disabled,
                        }

                        ui_zoom_plus_button := RobrixNeutralIconButton {
                            width: 28, height: 28,
                            padding: 0
                            align: Align{x: 0.5, y: 0.5}
                            draw_text +: {
                                text_style: mod.widgets.SETTINGS_REGULAR_TEXT_STYLE { font_size: 14 },
                            }
                            text: "+"
                        }
                    }
                }
                ui_zoom_description := mod.widgets.SettingsItemDescription {
                    body: "" // see UI_ZOOM_DESCRIPTION
                }
            }

            // Hidden where a mouse acts like a touch, which never hovers over anything.
            highlight_on_hover_setting := mod.widgets.SettingsItem {
                highlight_on_hover_toggle := mod.widgets.RobrixSettingsToggle {
                    active: true,
                    text: "Highlight items on hover"
                }
                highlight_on_hover_description := mod.widgets.SettingsSectionDescription {
                    body: "" // set dynamically, see `HIGHLIGHT_ON_HOVER_DESC`
                }
            }

            // Hidden where there's nothing simpler to switch to.
            text_rendering_setting := mod.widgets.SettingsItem {
                simpler_text_rendering_toggle := mod.widgets.RobrixSettingsToggle {
                    active: false,
                    text: "Use simpler text rendering"
                }
                mod.widgets.SettingsSectionDescription {
                    body: "Draws text faster on older devices, but it may look slightly softer."
                }
            }
        }

        mod.widgets.SettingsGroupTitle { text: "Timeline" }
        mod.widgets.SettingsCard {
            timeline_layout_setting := mod.widgets.SettingsItem {
                mod.widgets.SettingsItemLabel {
                    margin: Inset{top: 8, bottom: 8}
                    text: "Layout of messages:"
                }
                timeline_layout_picker := mod.widgets.TimelineLayoutPicker {
                    margin: Inset{bottom: 6}
                }
            }
            max_text_width_setting := mod.widgets.SettingsItem {
                mod.widgets.SettingsRow {
                    mod.widgets.SettingsRowLabel { text: "Max width of text:" }
                    max_text_width_slider := mod.widgets.RobrixSettingsSlider {
                        last_step: #(MaxTextWidth::LAST_STEP)
                        // Just wider than "1500".
                        value_width: 36
                    }
                }
            }
            show_read_receipts_setting := mod.widgets.SettingsItem {
                show_read_receipts_toggle := mod.widgets.RobrixSettingsToggle {
                    active: true,
                    text: "Show who has seen/read a message"
                }
                show_read_receipts_description := mod.widgets.SettingsSectionDescription {
                    body: "" // set dynamically, see `SHOW_READ_RECEIPTS_DESC`
                }
            }
            show_typing_notices_setting := mod.widgets.SettingsItem {
                show_typing_notices_toggle := mod.widgets.RobrixSettingsToggle {
                    active: true,
                    text: "Show when others are typing"
                }
                show_typing_notices_description := mod.widgets.SettingsSectionDescription {
                    body: "" // set dynamically, see `SHOW_TYPING_NOTICES_DESC`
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
    }
}


/// The Appearance category of the settings screen.
///
/// Like the other categories, it reads and writes [`AppState::app_prefs`] in response to user interactions,
/// and emits [`AppPreferencesAction`]s so other widgets can apply changes live.
#[derive(Script, Widget)]
pub struct AppearanceSettings {
    #[deref] view: View,
    /// Runs until the tray icon should have shown up, see [`TRAY_CHECK_DELAY_SECS`].
    #[rust] tray_check_timer: Timer,
    /// Whether the system starts Robrix automatically, as far as we know.
    #[rust(AutostartStatus::Disabled)] autostart_status: AutostartStatus,
    /// What the user last chose for that, while the system is still changing it.
    #[rust] new_autostart_choice: Option<bool>,
}

impl ScriptHook for AppearanceSettings {
    fn on_after_apply(
        &mut self,
        vm: &mut ScriptVm,
        apply: &Apply,
        _scope: &mut Scope,
        _value: ScriptValue,
    ) {
        // The apply walk just reset every code-set field here to its DSL default.
        // Restore them inline before any draw fires, since doing it later
        // in `handle_event` would produce a one-frame flicker.
        //
        // Prefs come from the global mirror cuz the apply walk runs with
        // an empty `Scope`. The mirror is kept in sync by `on_*_changed`
        // in `app_preferences.rs`.
        if !apply.is_script_reapply() {
            return;
        }
        vm.with_cx_mut(|cx| {
            let prefs = cx.global::<AppPreferencesGlobal>().0.clone();
            self.populate_safe(cx, &prefs);
        });
    }
}

impl Widget for AppearanceSettings {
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

impl AppearanceSettings {
    fn handle_actions(&mut self, cx: &mut Cx, actions: &Actions, scope: &mut Scope) {
        // A hidden settings screen can't be clicked, but certainly actions (non-interactive)
        // should still be handled even if the settings screen isn't shown.
        let is_shown = is_settings_screen_shown(scope);
        let app_state = scope.data.get_mut::<AppState>().unwrap();

        if is_shown && let Some(index) = self.view.drop_down2(cx, ids!(appearance_dropdown)).changed(actions) {
            let new_appearance = Appearance::from_index(index);
            if new_appearance != cx.global::<AppearanceGlobal>().0 {
                set_appearance(cx, new_appearance);
                Self::update_appearance_description(cx, &self.view, new_appearance);
                enqueue_popup_notification(
                    "Updated appearance setting.",
                    PopupKind::Success,
                    Some(3.0),
                );
            }
        }

        if is_shown && let Some(index) = self.view.drop_down2(cx, ids!(view_mode_dropdown)).changed(actions) {
            let new_mode = ViewModeOverride::from_index(index);
            if new_mode != app_state.app_prefs.view_mode {
                app_state.app_prefs.view_mode = new_mode;
                Self::update_view_mode_description(cx, &self.view, new_mode);
                app_state.app_prefs.on_view_mode_changed(cx);
                enqueue_popup_notification(
                    "Updated view mode setting.",
                    PopupKind::Success,
                    Some(3.0),
                );
            }
        }

        let ui_zoom_input = self.view.text_input(cx, ids!(ui_zoom_input));

        // A tap on minus or plus can blur the input in the same batch, so we commit what was typed first.
        if ui_zoom_input.returned(actions).is_some() || ui_zoom_input.key_focus_lost(actions) {
            let text = ui_zoom_input.text();
            match parse_zoom_percent(&text) {
                Some(multiplier) => {
                    let new_zoom = UiZoom::new(multiplier);
                    if new_zoom != app_state.app_prefs.ui_zoom {
                        app_state.app_prefs.ui_zoom = new_zoom;
                        app_state.app_prefs.on_ui_zoom_changed(cx);
                    } else {
                        ui_zoom_input.set_text(cx, &new_zoom.format_percent());
                    }
                }
                None if !text.trim().is_empty() => {
                    enqueue_popup_notification(
                        "UI zoom must be a positive percentage, like 100 or 125%.",
                        PopupKind::Error,
                        Some(4.0),
                    );
                    ui_zoom_input.set_text(cx, &app_state.app_prefs.ui_zoom.format_percent());
                }
                None => { }
            }
        }

        if is_shown && self.view.button(cx, ids!(ui_zoom_minus_button)).clicked(actions) {
            let new_zoom = app_state.app_prefs.ui_zoom.zoom_out_by(UiZoom::BUTTON_STEP);
            if new_zoom != app_state.app_prefs.ui_zoom {
                app_state.app_prefs.ui_zoom = new_zoom;
                app_state.app_prefs.on_ui_zoom_changed(cx);
            }
        }

        if is_shown && self.view.button(cx, ids!(ui_zoom_plus_button)).clicked(actions) {
            let new_zoom = app_state.app_prefs.ui_zoom.zoom_in_by(UiZoom::BUTTON_STEP);
            if new_zoom != app_state.app_prefs.ui_zoom {
                app_state.app_prefs.ui_zoom = new_zoom;
                app_state.app_prefs.on_ui_zoom_changed(cx);
            }
        }

        for action in actions {
            if let Some(AppPreferencesAction::UiZoomChanged(new_zoom)) = action.downcast_ref() {
                let new_zoom = *new_zoom;
                if new_zoom != app_state.app_prefs.ui_zoom {
                    app_state.app_prefs.ui_zoom = new_zoom;
                }
                ui_zoom_input.set_text(cx, &new_zoom.format_percent());
            }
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

        if is_shown
            && let Some(enabled) = self.view.check_box(cx, ids!(highlight_on_hover_toggle)).changed(actions)
            && enabled != app_state.app_prefs.highlight_on_hover
        {
            app_state.app_prefs.highlight_on_hover = enabled;
            update_toggle_description(cx, &self.view, ids!(highlight_on_hover_description), enabled, HIGHLIGHT_ON_HOVER_DESC);
            app_state.app_prefs.on_highlight_on_hover_changed(cx);
            enqueue_popup_notification(
                "Updated highlighting on hover.",
                PopupKind::Success,
                Some(3.0),
            );
        }

        if is_shown
            && let Some(enabled) = self.view.check_box(cx, ids!(simpler_text_rendering_toggle)).changed(actions)
            && enabled != is_simpler_text_rendering_enabled(cx)
        {
            set_simpler_text_rendering(cx, enabled);
            enqueue_popup_notification(
                "Updated text rendering.",
                PopupKind::Success,
                Some(3.0),
            );
        }

        if is_shown
            && let Some(layout) = self.view.timeline_layout_picker(cx, ids!(timeline_layout_picker)).changed(actions)
            && layout != app_state.app_prefs.timeline_layout
        {
            app_state.app_prefs.timeline_layout = layout;
            app_state.app_prefs.on_timeline_layout_changed(cx);
            enqueue_popup_notification(
                "Updated the layout of messages.",
                PopupKind::Success,
                Some(3.0),
            );
        }

        // The slider shows each change right beside it, so there's no popup for those.
        if is_shown && let Some(step) = self.view.settings_slider(cx, ids!(max_text_width_slider)).changed(actions) {
            let max_width = MaxTextWidth::from_step(step);
            app_state.app_prefs.max_text_width = max_width;
            Self::update_max_text_width_slider(cx, &self.view, max_width);
            app_state.app_prefs.on_max_text_width_changed(cx);
        }

        if is_shown
            && let Some(show) = self.view.check_box(cx, ids!(show_read_receipts_toggle)).changed(actions)
            && show != app_state.app_prefs.show_read_receipts
        {
            app_state.app_prefs.show_read_receipts = show;
            update_toggle_description(cx, &self.view, ids!(show_read_receipts_description), show, SHOW_READ_RECEIPTS_DESC);
            app_state.app_prefs.on_show_read_receipts_changed(cx);
            enqueue_popup_notification(
                "Updated read receipt visibility.",
                PopupKind::Success,
                Some(3.0),
            );
        }

        if is_shown
            && let Some(show) = self.view.check_box(cx, ids!(show_typing_notices_toggle)).changed(actions)
            && show != app_state.app_prefs.show_typing_notices
        {
            app_state.app_prefs.show_typing_notices = show;
            update_toggle_description(cx, &self.view, ids!(show_typing_notices_description), show, SHOW_TYPING_NOTICES_DESC);
            app_state.app_prefs.on_show_typing_notices_changed(cx);
            enqueue_popup_notification(
                "Updated typing notification visibility.",
                PopupKind::Success,
                Some(3.0),
            );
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
    }

    /// Populates the widget from the given prefs. Called on initial open
    /// or when fresh prefs arrive.
    ///
    /// Don't call from `Event::ScriptReapply`. Code-set fields are handled
    /// in [`Self::on_after_apply`], and animator-driven fields are restored
    /// by the codegen apply chain.
    pub fn populate(&mut self, cx: &mut Cx, prefs: &AppPreferences) {
        self.populate_safe(cx, prefs);
        autostart::check_status();

        // The animator setup below uses `set_active(Animate::No)` →
        // `animator_cut` → `cx.with_vm`, which would panic from
        // `on_after_apply`. Fine here cuz we're outside any apply walk.
        self.view.check_box(cx, ids!(highlight_on_hover_toggle))
            .set_active(cx, prefs.highlight_on_hover, Animate::No);
        self.view.check_box(cx, ids!(show_read_receipts_toggle))
            .set_active(cx, prefs.show_read_receipts, Animate::No);
        self.view.check_box(cx, ids!(show_typing_notices_toggle))
            .set_active(cx, prefs.show_typing_notices, Animate::No);
        self.view.check_box(cx, ids!(mouse_drag_scrolling_toggle))
            .set_active(cx, prefs.mouse_drag_scrolling, Animate::No);
        self.view.check_box(cx, ids!(hide_header_on_scroll_toggle))
            .set_active(cx, prefs.hide_header_on_scroll, Animate::No);
        self.view.check_box(cx, ids!(hide_bottom_bars_on_scroll_toggle))
            .set_active(cx, prefs.hide_bottom_bars_on_scroll, Animate::No);
        let is_simpler_text_rendering = is_simpler_text_rendering_enabled(cx);
        self.view.check_box(cx, ids!(simpler_text_rendering_toggle))
            .set_active(cx, is_simpler_text_rendering, Animate::No);
        self.view.check_box(cx, ids!(hide_window_on_login_toggle))
            .set_active(cx, persistence::load_hide_window_on_login(), Animate::No);
        self.view.check_box(cx, ids!(keep_running_toggle))
            .set_active(cx, persistence::load_keep_running_when_closed(), Animate::No);
        self.view.check_box(cx, ids!(single_color_icon_toggle))
            .set_active(cx, persistence::load_single_color_tray_icon(), Animate::No);
    }

    /// Re-populated fields set by code, for use after an apply action reset things to DSL defaults.
    ///
    /// This is safe to call from `on_after_apply` inside `vm.with_cx_mut`,
    /// which hands the VM back to `cx` so the animator can run right away.
    fn populate_safe(&mut self, cx: &mut Cx, prefs: &AppPreferences) {
        let view = &self.view;
        let appearance = cx.global::<AppearanceGlobal>().0;
        view.drop_down2(cx, ids!(appearance_dropdown))
            .set_selected_item(cx, appearance.to_index());
        Self::update_appearance_description(cx, view, appearance);

        view.drop_down2(cx, ids!(view_mode_dropdown))
            .set_selected_item(cx, prefs.view_mode.to_index());
        Self::update_view_mode_description(cx, view, prefs.view_mode);

        update_toggle_description(cx, view, ids!(highlight_on_hover_description), prefs.highlight_on_hover, HIGHLIGHT_ON_HOVER_DESC);
        view.timeline_layout_picker(cx, ids!(timeline_layout_picker)).set_selected(cx, prefs.timeline_layout);
        Self::update_max_text_width_slider(cx, view, prefs.max_text_width);
        update_toggle_description(cx, view, ids!(show_read_receipts_description), prefs.show_read_receipts, SHOW_READ_RECEIPTS_DESC);
        update_toggle_description(cx, view, ids!(show_typing_notices_description), prefs.show_typing_notices, SHOW_TYPING_NOTICES_DESC);
        update_toggle_description(cx, view, ids!(mouse_drag_scrolling_description), prefs.mouse_drag_scrolling, MOUSE_DRAG_SCROLLING_DESC);

        view.text_input(cx, ids!(ui_zoom_input))
            .set_text(cx, &prefs.ui_zoom.format_percent());
        view.html(cx, ids!(ui_zoom_description))
            .set_text(cx, UI_ZOOM_DESCRIPTION);

        // A mouse on iOS/Android acts like a touch, which can always drag to scroll and never hovers over anything.
        let is_mouse_like_touch = cfg!(any(target_os = "ios", target_os = "android"));
        view.widget(cx, ids!(mouse_drag_scrolling_setting)).set_visible(cx, !is_mouse_like_touch);
        view.widget(cx, ids!(highlight_on_hover_setting)).set_visible(cx, !is_mouse_like_touch);
        // Linux and Windows already draw small text from the atlas, so there's nothing simpler to switch to.
        view.widget(cx, ids!(text_rendering_setting))
            .set_visible(cx, !cfg!(any(target_os = "linux", target_os = "windows")));
        let can_start_automatically = autostart::is_supported();
        view.view(cx, ids!(automatic_startup_group)).set_visible(cx, can_start_automatically);
        // Searches and links go by the settings themselves.
        view.widget(cx, ids!(autostart_setting)).set_visible(cx, can_start_automatically);
        view.widget(cx, ids!(hide_window_on_login_setting)).set_visible(cx, can_start_automatically);
        self.update_keep_running_setting(cx);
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

    fn update_appearance_description(cx: &mut Cx, view: &View, appearance: Appearance) {
        let text = match appearance {
            Appearance::Auto => APPEARANCE_DESC_AUTO,
            Appearance::Light => APPEARANCE_DESC_LIGHT,
            Appearance::Dark => APPEARANCE_DESC_DARK,
        };
        view.html(cx, ids!(appearance_description)).set_text(cx, text);
    }

    fn update_view_mode_description(cx: &mut Cx, view: &View, view_mode: ViewModeOverride) {
        let text = match view_mode {
            ViewModeOverride::Automatic => VIEW_MODE_DESC_AUTOMATIC,
            ViewModeOverride::ForceWide => VIEW_MODE_DESC_FORCE_WIDE,
            ViewModeOverride::ForceNarrow => VIEW_MODE_DESC_FORCE_NARROW,
        };
        view.html(cx, ids!(view_mode_description)).set_text(cx, text);
    }

    fn update_max_text_width_slider(cx: &mut Cx, view: &View, max_width: MaxTextWidth) {
        let value = match max_width {
            MaxTextWidth::Unlimited => "∞".to_string(),
            MaxTextWidth::Pixels(pixels) => pixels.to_string(),
        };
        view.settings_slider(cx, ids!(max_text_width_slider)).set_step(cx, max_width.to_step(), value);
    }
}

impl AppearanceSettingsRef {
    /// See [`AppearanceSettings::populate`].
    pub fn populate(&self, cx: &mut Cx, prefs: &AppPreferences) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.populate(cx, prefs);
    }
}

fn parse_zoom_percent(text: &str) -> Option<f32> {
    let trimmed = text.trim().trim_end_matches('%').trim();
    if trimmed.is_empty() {
        return None;
    }
    let percent = trimmed.parse::<f32>().ok()?;
    if percent.is_finite() && percent > 0.0 {
        Some(percent / 100.0)
    } else {
        None
    }
}
