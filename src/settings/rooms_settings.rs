//! The Rooms category of the settings screen: the rooms list's message previews and filters, marking rooms as read,
//! and loading room history in the background. Its room directories come from `RoomDirectorySettings`.

use makepad_widgets::*;

use crate::{
    app::AppState,
    persistence,
    settings::{is_settings_screen_shown, app_preferences::{AppPreferences, AppPreferencesGlobal, MarkAsReadBehavior, ShowLatestMessagePreview}},
    shared::popup_list::{enqueue_popup_notification, PopupKind},
};

const SHOW_LATEST_MESSAGE_PREVIEW_DESC_AUTOMATIC: &str =
    "Currently: each room shows its latest message if the list is wide enough.";
const SHOW_LATEST_MESSAGE_PREVIEW_DESC_ALWAYS: &str =
    "Currently: each room shows its latest message, even in a narrow list.";
const SHOW_LATEST_MESSAGE_PREVIEW_DESC_NEVER: &str =
    "Currently: each room only shows its avatar and name.";

const MARK_AS_READ_DESC_VIEWING: &str =
    "Currently: messages are marked as read after you scroll or interact with a timeline.";
const MARK_AS_READ_DESC_MANUAL: &str =
    "Currently: you must mark each room as read manually.";

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    mod.widgets.RoomsSettings = #(RoomsSettings::register_widget(vm)) {
        width: Fill, height: Fit
        flow: Down,

        mod.widgets.SettingsGroupTitle { text: "Rooms list" }
        mod.widgets.SettingsCard {
            show_latest_message_preview_setting := mod.widgets.SettingsItem {
                mod.widgets.SettingsRow {
                    mod.widgets.SettingsRowLabel { text: "Show preview of latest message:" }
                    show_latest_message_preview_dropdown := mod.widgets.RobrixSettingsDropDown {
                        width: "min(240px, 100%)",
                        labels: ["Automatic (default)", "Always", "Never"]
                        selected_item: 0
                    }
                }
                show_latest_message_preview_description := mod.widgets.SettingsItemDescription {
                    body: "" // set dynamically, see `SHOW_LATEST_MESSAGE_PREVIEW_DESC_*`
                }
            }
            show_invites_in_unreads_setting := mod.widgets.SettingsItem {
                show_invites_in_unread_filters_toggle := mod.widgets.RobrixSettingsToggle {
                    active: false,
                    text: "Show Invites under Unreads & Mentions"
                }
            }
            mark_as_read_setting := mod.widgets.SettingsItem {
                mod.widgets.SettingsRow {
                    mod.widgets.SettingsRowLabel { text: "Mark a room as read:" }
                    mark_as_read_dropdown := mod.widgets.RobrixSettingsDropDown {
                        width: "min(240px, 100%)",
                        labels: ["When viewing messages", "Only manually"]
                        selected_item: 0
                    }
                }
                mark_as_read_description := mod.widgets.SettingsItemDescription {
                    body: "" // set dynamically, see `MARK_AS_READ_DESC_*`
                }
            }
        }

        mod.widgets.SettingsGroupTitle { text: "Room history" }
        mod.widgets.SettingsCard {
            background_loading_setting := mod.widgets.SettingsItem {
                automatic_back_pagination_toggle := mod.widgets.RobrixSettingsToggle {
                    active: true,
                    text: "Load older messages in the background"
                }
                mod.widgets.SettingsSectionDescription {
                    body: "Automatically back paginates room history for a more accurate latest message and unread count, and to notify you about messages you missed. Uses more data. Only takes effect after restarting Robrix."
                }
            }
        }
    }
}


/// The Rooms category of the settings screen, apart from its room directories.
#[derive(Script, Widget)]
pub struct RoomsSettings {
    #[deref] view: View,
}

impl ScriptHook for RoomsSettings {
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

impl Widget for RoomsSettings {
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

impl RoomsSettings {
    fn handle_actions(&mut self, cx: &mut Cx, actions: &Actions, scope: &mut Scope) {
        let is_shown = is_settings_screen_shown(scope);
        let app_state = scope.data.get_mut::<AppState>().unwrap();

        if is_shown && let Some(index) = self.view.drop_down2(cx, ids!(show_latest_message_preview_dropdown)).changed(actions) {
            let new_choice = ShowLatestMessagePreview::from_index(index);
            if new_choice != app_state.app_prefs.show_latest_message_preview {
                app_state.app_prefs.show_latest_message_preview = new_choice;
                Self::update_show_latest_message_preview_description(cx, &self.view, new_choice);
                app_state.app_prefs.on_show_latest_message_preview_changed(cx);
                enqueue_popup_notification(
                    "Updated the rooms list.",
                    PopupKind::Success,
                    Some(3.0),
                );
            }
        }

        if is_shown
            && let Some(show) = self.view.check_box(cx, ids!(show_invites_in_unread_filters_toggle)).changed(actions)
            && show != app_state.app_prefs.show_invites_in_unread_filters
        {
            app_state.app_prefs.show_invites_in_unread_filters = show;
            app_state.app_prefs.on_show_invites_in_unread_filters_changed(cx);
            enqueue_popup_notification(
                "Updated the Unreads and Mentions filters.",
                PopupKind::Success,
                Some(3.0),
            );
        }

        if is_shown && let Some(index) = self.view.drop_down2(cx, ids!(mark_as_read_dropdown)).changed(actions) {
            let new_behavior = MarkAsReadBehavior::from_index(index);
            if new_behavior != app_state.app_prefs.mark_as_read_behavior {
                app_state.app_prefs.mark_as_read_behavior = new_behavior;
                Self::update_mark_as_read_description(cx, &self.view, new_behavior);
                app_state.app_prefs.on_mark_as_read_behavior_changed(cx);
                enqueue_popup_notification(
                    "Updated mark-as-read behavior.",
                    PopupKind::Success,
                    Some(3.0),
                );
            }
        }

        if is_shown && let Some(enabled) = self.view.check_box(cx, ids!(automatic_back_pagination_toggle)).changed(actions) {
            match persistence::save_automatic_back_pagination(enabled) {
                Ok(()) => enqueue_popup_notification(
                    "Updated background loading. Restart Robrix to apply it.",
                    PopupKind::Success,
                    Some(3.0),
                ),
                Err(e) => {
                    error!("Failed to save the background loading setting. Error: {e}");
                    self.view.check_box(cx, ids!(automatic_back_pagination_toggle)).set_active(cx, !enabled, Animate::Yes);
                    enqueue_popup_notification(
                        "Failed to save the background loading setting.",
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
    /// Don't call from `Event::ScriptReapply`; see [`Self::populate_safe`].
    pub fn populate(&mut self, cx: &mut Cx, prefs: &AppPreferences) {
        Self::populate_safe(cx, &self.view, prefs);

        // These use `set_active(Animate::No)`, which would panic from `on_after_apply`.
        self.view.check_box(cx, ids!(show_invites_in_unread_filters_toggle))
            .set_active(cx, prefs.show_invites_in_unread_filters, Animate::No);
        self.view.check_box(cx, ids!(automatic_back_pagination_toggle))
            .set_active(cx, persistence::load_automatic_back_pagination(), Animate::No);
    }

    /// Re-populated fields set by code, for use after an apply action reset things to DSL defaults.
    ///
    /// This is safe to call from `on_after_apply` inside `vm.with_cx_mut`.
    fn populate_safe(cx: &mut Cx, view: &View, prefs: &AppPreferences) {
        view.drop_down2(cx, ids!(show_latest_message_preview_dropdown))
            .set_selected_item(cx, prefs.show_latest_message_preview.to_index());
        Self::update_show_latest_message_preview_description(cx, view, prefs.show_latest_message_preview);
        view.drop_down2(cx, ids!(mark_as_read_dropdown))
            .set_selected_item(cx, prefs.mark_as_read_behavior.to_index());
        Self::update_mark_as_read_description(cx, view, prefs.mark_as_read_behavior);
    }

    fn update_show_latest_message_preview_description(cx: &mut Cx, view: &View, choice: ShowLatestMessagePreview) {
        let text = match choice {
            ShowLatestMessagePreview::Automatic => SHOW_LATEST_MESSAGE_PREVIEW_DESC_AUTOMATIC,
            ShowLatestMessagePreview::Always => SHOW_LATEST_MESSAGE_PREVIEW_DESC_ALWAYS,
            ShowLatestMessagePreview::Never => SHOW_LATEST_MESSAGE_PREVIEW_DESC_NEVER,
        };
        view.html(cx, ids!(show_latest_message_preview_description)).set_text(cx, text);
    }

    fn update_mark_as_read_description(cx: &mut Cx, view: &View, behavior: MarkAsReadBehavior) {
        let text = match behavior {
            MarkAsReadBehavior::WhenViewingMessages => MARK_AS_READ_DESC_VIEWING,
            MarkAsReadBehavior::Manual => MARK_AS_READ_DESC_MANUAL,
        };
        view.html(cx, ids!(mark_as_read_description)).set_text(cx, text);
    }
}

impl RoomsSettingsRef {
    /// See [`RoomsSettings::populate`].
    pub fn populate(&self, cx: &mut Cx, prefs: &AppPreferences) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.populate(cx, prefs);
    }
}
