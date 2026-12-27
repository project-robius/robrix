//! The Messaging category of the settings screen: sending, gestures and emoji.

use makepad_widgets::*;

use crate::{
    app::AppState,
    home::quick_reaction::QuickReaction,
    settings::{is_settings_screen_shown, select_radio, set_input_enabled, app_preferences::{AppPreferences, AppPreferencesGlobal, DoubleTapAction}},
    shared::popup_list::{enqueue_popup_notification, PopupKind},
};

#[cfg(target_vendor = "apple")]
const SEND_SHORTCUT_TOGGLE_LABEL: &str = "Send with Cmd⌘ + Enter";
#[cfg(not(target_vendor = "apple"))]
const SEND_SHORTCUT_TOGGLE_LABEL: &str = "Send with Ctrl + Enter";

#[cfg(target_vendor = "apple")]
const SEND_SHORTCUT_DESC_CMD: &str = "Currently: 'Cmd⌘ + Enter' to send, 'Enter' for a new line";
#[cfg(not(target_vendor = "apple"))]
const SEND_SHORTCUT_DESC_CMD: &str = "Currently: 'Ctrl + Enter' to send, 'Enter' for a new line";

/// The radio buttons of each [`DoubleTapAction`] choice, in the order of its indexes.
const DOUBLE_TAP_ACTION_RADIOS: &[&[LiveId]] = ids_array!(double_tap_react_radio, double_tap_reply_or_edit_radio, double_tap_nothing_radio);

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    mod.widgets.MessageSettings = #(MessageSettings::register_widget(vm)) {
        width: Fill, height: Fit
        flow: Down,

        mod.widgets.SettingsGroupTitle { text: "Sending" }
        mod.widgets.SettingsCard {
            send_shortcut_setting := mod.widgets.SettingsItem {
                send_on_cmd_enter_toggle := mod.widgets.RobrixSettingsToggle {
                    active: false,
                    text: "" // we set this text dynamically based on the toggle state and target platform
                }

                send_shortcut_description := mod.widgets.SettingsSectionDescription {
                    body: "Currently: 'Enter' to send, 'Shift + Enter' for a new line"
                }

                // An `Html` can't be hidden, so this wraps it.
                send_shortcut_soft_keyboard_warning := View {
                    visible: false
                    width: Fill, height: Fit

                    mod.widgets.SettingsSectionDescription {
                        font_color: (COLOR_TEXT_WARNING_NOT_FOUND)
                        body: "Note: this only applies to physical (hardware) keyboards."
                    }
                }
            }
        }

        mod.widgets.SettingsGroupTitle { text: "Gestures" }
        mod.widgets.SettingsCard {
            double_tap_setting := mod.widgets.SettingsItem {
                mod.widgets.SettingsItemLabel {
                    margin: Inset{top: 8, bottom: 5}
                    text: "Double-tap/click on a message to:"
                }
                View {
                    width: Fill, height: Fit
                    flow: Down,
                    margin: Inset{bottom: 4},
                    spacing: 4,

                    View {
                        width: Fill, height: Fit
                        flow: Right,
                        align: Align{y: 0.5}
                        spacing: 6,

                        double_tap_react_radio := mod.widgets.RobrixSettingsRadioButton {
                            text: "React with:"
                        }
                        // Read-only unless `double_tap_react_radio` is selected.
                        quick_reaction_input := RobrixTextInput {
                            width: 50, height: Fit
                            padding: Inset{left: 8, right: 8, top: 5, bottom: 5}
                            empty_text: ":+1:"
                            autocapitalize: None,
                            autocorrect: Disabled,
                        }
                    }
                    double_tap_reply_or_edit_radio := mod.widgets.RobrixSettingsRadioButton {
                        text: "Reply to it (or edit your own)"
                    }
                    double_tap_nothing_radio := mod.widgets.RobrixSettingsRadioButton {
                        text: "Do nothing"
                    }
                }
            }

            swipe_setting := mod.widgets.SettingsItem {
                swipe_gestures_on_messages_toggle := mod.widgets.RobrixSettingsToggle {
                    active: true,
                    text: "Swipe left on a message to reply or edit"
                }
            }
        }

        mod.widgets.SettingsGroupTitle { text: "Emoji" }
        mod.widgets.SettingsCard {
            sync_recent_emoji_setting := mod.widgets.SettingsItem {
                sync_recent_emojis_toggle := mod.widgets.RobrixSettingsToggle {
                    active: true,
                    text: "Sync recent emoji across devices"
                }
            }
            enlarge_emoji_setting := mod.widgets.SettingsItem {
                enlarge_emoji_only_messages_toggle := mod.widgets.RobrixSettingsToggle {
                    active: true,
                    text: "Make emoji-only messages bigger"
                }
            }
        }
    }
}


/// The Messaging category of the settings screen.
#[derive(Script, Widget)]
pub struct MessageSettings {
    #[deref] view: View,
}

impl ScriptHook for MessageSettings {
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
            Self::populate_safe(cx, &self.view, &prefs);
        });
    }
}

impl Widget for MessageSettings {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        if let Event::Actions(actions) = event {
            self.handle_actions(cx, actions, scope);
        }
        self.view.handle_event(cx, event, scope);
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        self.view.draw_walk(cx, scope, walk)
    }
}

impl MessageSettings {
    fn handle_actions(&mut self, cx: &mut Cx, actions: &Actions, scope: &mut Scope) {
        let is_shown = is_settings_screen_shown(scope);
        let app_state = scope.data.get_mut::<AppState>().unwrap();

        if is_shown && let Some(cmd_enter_active) = self.view.check_box(cx, ids!(send_on_cmd_enter_toggle)).changed(actions)
        {
            // The toggle's "active" state is the invert of `send_on_enter`.
            let new_send_on_enter = !cmd_enter_active;
            if new_send_on_enter != app_state.app_prefs.send_on_enter {
                app_state.app_prefs.send_on_enter = new_send_on_enter;
                Self::update_send_shortcut_description(cx, &self.view, new_send_on_enter);
                app_state.app_prefs.on_send_on_enter_changed(cx);
                enqueue_popup_notification(
                    "Updated send message shortcut.",
                    PopupKind::Success,
                    Some(3.0),
                );
            }
        }

        if is_shown && let Some(index) = self.view.radio_button_set(cx, DOUBLE_TAP_ACTION_RADIOS).selected(cx, actions) {
            let new_action = DoubleTapAction::from_index(index);
            if new_action != app_state.app_prefs.double_tap_action {
                app_state.app_prefs.double_tap_action = new_action;
                set_input_enabled(cx, &self.view, ids!(quick_reaction_input), new_action == DoubleTapAction::React, Animate::Yes);
                app_state.app_prefs.on_double_tap_action_changed(cx);
                enqueue_popup_notification(
                    "Updated double-tap gesture.",
                    PopupKind::Success,
                    Some(3.0),
                );
            }
        }

        if is_shown
            && let Some(enabled) = self.view.check_box(cx, ids!(swipe_gestures_on_messages_toggle)).changed(actions)
            && enabled != app_state.app_prefs.swipe_gestures_on_messages
        {
            app_state.app_prefs.swipe_gestures_on_messages = enabled;
            app_state.app_prefs.on_swipe_gestures_on_messages_changed(cx);
            enqueue_popup_notification(
                "Updated swipe gestures.",
                PopupKind::Success,
                Some(3.0),
            );
        }

        if is_shown
            && let Some(enabled) = self.view.check_box(cx, ids!(sync_recent_emojis_toggle)).changed(actions)
            && enabled != app_state.app_prefs.sync_recent_emojis
        {
            app_state.app_prefs.sync_recent_emojis = enabled;
            app_state.app_prefs.on_sync_recent_emojis_changed(cx);
            enqueue_popup_notification(
                "Updated syncing of recent emoji.",
                PopupKind::Success,
                Some(3.0),
            );
        }

        if is_shown
            && let Some(enabled) = self.view.check_box(cx, ids!(enlarge_emoji_only_messages_toggle)).changed(actions)
            && enabled != app_state.app_prefs.enlarge_emoji_only_messages
        {
            app_state.app_prefs.enlarge_emoji_only_messages = enabled;
            app_state.app_prefs.on_enlarge_emoji_only_messages_changed(cx);
            enqueue_popup_notification(
                "Updated the size of emoji-only messages.",
                PopupKind::Success,
                Some(3.0),
            );
        }

        let quick_reaction_input = self.view.text_input(cx, ids!(quick_reaction_input));
        if quick_reaction_input.returned(actions).is_some() || quick_reaction_input.key_focus_lost(actions) {
            // A blank input goes back to the default reaction.
            let new_reaction = QuickReaction::from_typed_text(&quick_reaction_input.text()).unwrap_or_default();
            quick_reaction_input.set_text(cx, new_reaction.as_str());
            if new_reaction != app_state.app_prefs.quick_reaction {
                app_state.app_prefs.quick_reaction = new_reaction;
                app_state.app_prefs.on_quick_reaction_changed(cx);
                enqueue_popup_notification(
                    "Updated quick reaction.",
                    PopupKind::Success,
                    Some(3.0),
                );
            }
        }
    }

    /// Populates the widget from the given prefs. Called on initial open
    /// or when fresh prefs arrive.
    ///
    /// Don't call from `Event::ScriptReapply`; see [`Self::populate_safe`].
    pub fn populate(&mut self, cx: &mut Cx, prefs: &AppPreferences) {
        Self::populate_safe(cx, &self.view, prefs);

        // These use `set_active(Animate::No)`, which would panic from `on_after_apply`.
        self.view.check_box(cx, ids!(send_on_cmd_enter_toggle))
            .set_active(cx, !prefs.send_on_enter, Animate::No);
        select_radio(cx, &self.view, DOUBLE_TAP_ACTION_RADIOS, prefs.double_tap_action.to_index(), Animate::No);
        self.view.check_box(cx, ids!(swipe_gestures_on_messages_toggle))
            .set_active(cx, prefs.swipe_gestures_on_messages, Animate::No);
        self.view.check_box(cx, ids!(sync_recent_emojis_toggle))
            .set_active(cx, prefs.sync_recent_emojis, Animate::No);
        self.view.check_box(cx, ids!(enlarge_emoji_only_messages_toggle))
            .set_active(cx, prefs.enlarge_emoji_only_messages, Animate::No);

        // Only write `quick_reaction_input`'s text on initial populate.
        // `on_after_apply` leaves it alone so in-progress edits survive.
        self.view.text_input(cx, ids!(quick_reaction_input)).set_text(cx, prefs.quick_reaction.as_str());
    }

    /// Re-populated fields set by code, for use after an apply action reset things to DSL defaults.
    ///
    /// This is safe to call from `on_after_apply` inside `vm.with_cx_mut`.
    fn populate_safe(cx: &mut Cx, view: &View, prefs: &AppPreferences) {
        set_input_enabled(cx, view, ids!(quick_reaction_input), prefs.double_tap_action == DoubleTapAction::React, Animate::No);

        view.check_box(cx, ids!(send_on_cmd_enter_toggle))
            .set_text(SEND_SHORTCUT_TOGGLE_LABEL);
        Self::update_send_shortcut_description(cx, view, prefs.send_on_enter);

        // The send shortcut only applies to a physical keyboard, so the
        // soft-keyboard caveat is only relevant on iOS/Android.
        view.widget(cx, ids!(send_shortcut_soft_keyboard_warning))
            .set_visible(cx, cfg!(any(target_os = "ios", target_os = "android")));
    }

    fn update_send_shortcut_description(cx: &mut Cx, view: &View, send_on_enter: bool) {
        let text = if send_on_enter {
            "Currently: 'Enter' to send, 'Shift + Enter' for a new line"
        } else {
            SEND_SHORTCUT_DESC_CMD
        };
        view.html(cx, ids!(send_shortcut_description)).set_text(cx, text);
    }
}

impl MessageSettingsRef {
    /// See [`MessageSettings::populate`].
    pub fn populate(&self, cx: &mut Cx, prefs: &AppPreferences) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.populate(cx, prefs);
    }
}
