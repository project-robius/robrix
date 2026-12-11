use makepad_widgets::{Scope, ScriptVm};

use crate::{app::AppState, home::navigation_tab_bar::SelectedTab};

pub mod settings_screen;
pub mod account_settings;
pub mod encryption_settings;
pub mod app_settings;
pub mod privacy_settings;
pub mod room_directory_settings;
pub mod about_settings;
pub mod app_preferences;
pub mod media_preview_config;
pub mod text_rendering;
pub mod system_theme;

pub fn script_mod(vm: &mut ScriptVm) {
    account_settings::script_mod(vm);
    app_settings::script_mod(vm);
    encryption_settings::script_mod(vm);
    privacy_settings::script_mod(vm);
    room_directory_settings::script_mod(vm);
    about_settings::script_mod(vm);
    settings_screen::script_mod(vm);
}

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
