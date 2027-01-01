use makepad_widgets::*;

use crate::{app::AppState, home::navigation_tab_bar::SelectedTab, settings::settings_widgets::SettingsItemWidgetExt};

pub mod settings_screen;
pub mod settings_catalog;
pub mod settings_widgets;
pub mod segmented_control;
pub mod settings_slider;
pub mod timeline_layout_picker;
pub mod account_settings;
pub mod appearance_settings;
pub mod app_behavior_settings;
pub mod message_settings;
pub mod media_settings;
pub mod encryption_settings;
pub mod notification_settings;
pub mod privacy_settings;
pub mod rooms_settings;
pub mod room_directory_settings;
pub mod about_settings;
pub mod app_preferences;
pub mod media_preview_config;
pub mod text_rendering;
pub mod system_theme;

pub fn script_mod(vm: &mut ScriptVm) {
    // `settings_widgets` is registered earlier by the app, since the TSP Wallet's settings use it too.
    account_settings::script_mod(vm);
    timeline_layout_picker::script_mod(vm);
    settings_slider::script_mod(vm);
    appearance_settings::script_mod(vm);
    app_behavior_settings::script_mod(vm);
    message_settings::script_mod(vm);
    media_settings::script_mod(vm);
    segmented_control::script_mod(vm);
    notification_settings::script_mod(vm);
    encryption_settings::script_mod(vm);
    privacy_settings::script_mod(vm);
    rooms_settings::script_mod(vm);
    room_directory_settings::script_mod(vm);
    about_settings::script_mod(vm);
    settings_screen::script_mod(vm);
}

/// A mouse on iOS/Android acts like a touch, which can always drag to scroll and never hovers over anything.
const IS_MOUSE_LIKE_TOUCH: bool = cfg!(any(target_os = "ios", target_os = "android"));

/// How a settings sub-widget should be (re)populated. Both modes re-apply
/// `script_apply_eval` outputs and code-derived text.
/// They only differ on *user-mutable* text inputs (currently `display_name_input`,
/// `thumb_custom_input` and `quick_reaction_input`).
#[derive(Clone, Copy)]
pub(crate) enum PopulateMode {
    /// Full populate. Writes user-mutable inputs from the cached source
    /// of truth and resets derived button states (e.g. display-name
    /// accept/cancel) to their "not editing" defaults. Used on initial
    /// open or when fresh prefs / a fresh profile arrive.
    Initial,
    /// Refresh after `Apply::ScriptReapply`. Same as `Initial` but leaves
    /// user-mutable inputs alone (preserves in-progress edits) and
    /// re-derives "edited" button states from the current input.
    AfterReapply,
}

/// Returns whether the `SettingsScreen` is the currently-shown top-level view.
pub(crate) fn is_settings_screen_shown(scope: &mut Scope) -> bool {
    scope.data
        .get::<AppState>()
        .is_some_and(|a| matches!(a.selected_tab, SelectedTab::Settings))
}

fn update_toggle_description(cx: &mut Cx, view: &View, description: &[LiveId], is_on: bool, (on_text, off_text): (&str, &str)) {
    view.html(cx, description).set_text(cx, if is_on { on_text } else { off_text });
}

/// Makes the given text input editable or read-only, with the matching enabled or disabled look.
fn set_input_enabled(cx: &mut Cx, view: &View, input: &[LiveId], enabled: bool, animate: Animate) {
    let input_ref = view.text_input(cx, input);
    input_ref.set_is_read_only(cx, !enabled);
    let Some(mut input) = input_ref.borrow_mut() else { return };
    input.animator_toggle(cx, !enabled, animate, ids!(disabled.on), ids!(disabled.off));
}

/// Selects the radio button at the `selected` index among the given `radios`, and unselects the others.
fn select_radio(cx: &mut Cx, view: &View, radios: &[&[LiveId]], selected: usize, animate: Animate) {
    for (index, radio) in view.radio_button_set(cx, radios).iter().enumerate() {
        radio.set_active(cx, index == selected, animate);
    }
}

/// Makes the given setting's toggle clickable or not, with the matching enabled or disabled look,
/// which also grays out the setting's descriptions.
fn set_toggle_enabled(cx: &mut Cx, view: &View, setting: &[LiveId], toggle: &[LiveId], enabled: bool, animate: Animate) {
    view.settings_item(cx, setting).set_enabled(cx, enabled);
    let toggle_ref = view.check_box(cx, toggle);
    let Some(mut toggle) = toggle_ref.borrow_mut() else { return };
    toggle.animator_toggle(cx, !enabled, animate, ids!(disabled.on), ids!(disabled.off));
}
