//! The Privacy category of the settings screen: who sees your read receipts and typing,
//! and the list of blocked/ignored users.

use makepad_widgets::*;
use matrix_sdk::ruma::OwnedUserId;

use crate::{
    app::AppState,
    block_user_modal::{BlockUserModalAction, BlockUserRequest},
    settings::{is_settings_screen_shown, update_toggle_description, app_preferences::{AppPreferences, AppPreferencesGlobal, ReadReceiptsPrivacy}},
    shared::popup_list::{enqueue_popup_notification, PopupKind},
    sliding_sync::{BlockedUsersUpdated, get_blocked_users},
};

const READ_RECEIPTS_PRIVACY_DESC_EVERYONE: &str =
    "Currently: others can see how far you've read.";
const READ_RECEIPTS_PRIVACY_DESC_OWN_DEVICES: &str =
    "Currently: only your own devices can see how far you've read.";

// The descriptions beneath each on/off toggle, as `(on, off)` pairs.
const SEND_TYPING_NOTICES_DESC: (&str, &str) = (
    "Currently: others can see when you're typing a message.",
    "Currently: others can't see when you're typing.",
);

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    // A single blocked user in the blocked users list.
    mod.widgets.BlockedUserEntry = #(BlockedUserEntry::register_widget(vm)) {
        width: Fill, height: Fit
        flow: Down

        View {
            width: Fill, height: Fit
            flow: Right,
            // Leaves at least 80 for the user ID beside the button.
            stack_below_width: 180
            padding: 10,
            spacing: 10,
            align: Align{y: 0.5}

            unblock_button := RobrixPositiveIconButton {
                min_height: mod.widgets.SETTINGS_BUTTON_HEIGHT,
                padding: Inset{top: 10, bottom: 10, left: 12, right: 15}
                icon_walk: Walk{width: 0, height: 0}
                spacing: 0
                text: "Unblock"
            }

            user_id := Label {
                width: Fill, height: Fit
                flow: Flow.Right{wrap: true},
                max_lines: 2,
                text_overflow: Ellipsis,
                draw_text +: {
                    color: (MESSAGE_TEXT_COLOR),
                    text_style: theme.font_bold { font_size: 12 },
                }
            }
        }

        // Hidden beneath the last entry, which sits on the list's border.
        separator := LineH { padding: 10, margin: Inset{left: 5, right: 5} }
    }

    mod.widgets.PrivacySettings = #(PrivacySettings::register_widget(vm)) {
        width: Fill, height: Fit
        flow: Down

        mod.widgets.SettingsGroupTitle { text: "Your activity" }
        mod.widgets.SettingsCard {
            read_receipts_privacy_setting := mod.widgets.SettingsItem {
                mod.widgets.SettingsRow {
                    mod.widgets.SettingsRowLabel { text: "Send read receipts to:" }
                    read_receipts_privacy_dropdown := mod.widgets.RobrixSettingsDropDown {
                        labels: ["Everyone (default)", "Only my own devices"]
                        selected_item: 0
                    }
                }
                read_receipts_privacy_description := mod.widgets.SettingsItemDescription {
                    body: "" // set dynamically, see `READ_RECEIPTS_PRIVACY_DESC_*`
                }
            }
            send_typing_notices_setting := mod.widgets.SettingsItem {
                send_typing_notices_toggle := mod.widgets.RobrixSettingsToggle {
                    active: true,
                    text: "Let others see when you're typing"
                }
                send_typing_notices_description := mod.widgets.SettingsSectionDescription {
                    body: "" // set dynamically, see `SEND_TYPING_NOTICES_DESC`
                }
            }
        }

        mod.widgets.SettingsGroupTitle { text: "Blocked users" }
        mod.widgets.SettingsCard {
            blocked_users_setting := mod.widgets.SettingsItem {
                mod.widgets.SettingsInfoList {
                    margin: Inset{left: 0, top: 8, bottom: 2, right: 5}
                    body: "<ul><li>You won't see any messages or invites from a blocked user, in any room.</li></ul>"
                }

                // Centered between the note above it and the bottom of the card.
                no_blocked_users_label := View {
                    width: Fill, height: Fit
                    Label {
                        width: Fill, height: Fit
                        padding: 0
                        margin: Inset{top: 10, bottom: 4, left: 13, right: 10},
                        flow: Flow.Right{wrap: true},
                        draw_text +: {
                            color: (COLOR_TEXT_WARNING_NOT_FOUND),
                            text_style: MESSAGE_TEXT_STYLE { font_size: 11 },
                        }
                        text: "You haven't blocked anyone."
                    }
                }

                // Hidden while the list is empty, so that it takes no room beneath `no_blocked_users_label`.
                blocked_users_list_box := mod.widgets.SettingsListBox {
                    blocked_users_list := FlatList {
                        width: Fill,
                        height: Fit,
                        spacing: 0.0
                        flow: Down,

                        grab_key_focus: true,
                        drag_scrolling: true,
                        scroll_bars: ScrollBars { show_scroll_x: false, show_scroll_y: false },

                        blocked_user_entry := mod.widgets.BlockedUserEntry { }
                    }
                }
            }
        }
    }
}


/// A single blocked user shown in the list of blocked users.
///
/// Note that this intentionally excludes the blocked users' display names
/// and avatars, and they may be offensive and our current user won't want to see them.
#[derive(Script, ScriptHook, Widget)]
pub struct BlockedUserEntry {
    #[deref] view: View,
    #[rust] user_id: Option<OwnedUserId>,
}

impl Widget for BlockedUserEntry {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        self.view.handle_event(cx, event, scope);

        let Some(user_id) = self.user_id.as_ref() else { return };
        let Event::Actions(actions) = event else { return };
        if is_settings_screen_shown(scope) && self.view.button(cx, ids!(unblock_button)).clicked(actions) {
            cx.action(BlockUserModalAction::Open(BlockUserRequest {
                user_id: user_id.clone(),
                display_name: None,
                block: false,
                reject_invite_to: None,
            }));
        }
        if actions.iter().any(|a| matches!(a.downcast_ref(), Some(BlockUserModalAction::Close))) {
            self.view.button(cx, ids!(unblock_button)).reset_hover(cx);
        }
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        let user_id = scope.props.get::<OwnedUserId>().unwrap();
        self.view.label(cx, ids!(user_id)).set_text(cx, user_id.as_str());
        if self.user_id.as_ref() != Some(user_id) {
            self.user_id = Some(user_id.clone());
        }

        self.view.draw_walk(cx, scope, walk)
    }
}


/// The Privacy category of the settings screen, which includes the users blocked by this account.
#[derive(Script, Widget)]
pub struct PrivacySettings {
    #[deref] view: View,

    /// The blocked users known to this widget, or `None` if they haven't been loaded yet.
    #[rust] blocked_users: Option<Vec<OwnedUserId>>,
}

impl ScriptHook for PrivacySettings {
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

impl Widget for PrivacySettings {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        if let Event::Actions(actions) = event {
            for action in actions {
                if let Some(BlockedUsersUpdated(blocked_users)) = action.downcast_ref() {
                    self.blocked_users = Some(blocked_users.clone());
                    self.view.redraw(cx);
                }
            }
            self.handle_actions(cx, actions, scope);
        }
        self.view.handle_event(cx, event, scope);
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        let blocked_users = &*self.blocked_users.get_or_insert_with(get_blocked_users);
        self.view.view(cx, ids!(no_blocked_users_label)).set_visible(cx, blocked_users.is_empty());
        self.view.view(cx, ids!(blocked_users_list_box)).set_visible(cx, !blocked_users.is_empty());

        while let Some(subview) = self.view.draw_walk(cx, scope, walk).step() {
            // Here, we only need to handle drawing the blocked users list.
            let flat_list_ref = subview.as_flat_list();
            let Some(mut list) = flat_list_ref.borrow_mut() else {
                error!("!!! PrivacySettings::draw_walk(): BUG: expected a FlatList widget, but got something else");
                continue;
            };
            for (i, user_id) in blocked_users.iter().enumerate() {
                if let Some(item) = list.item(cx, LiveId::from_str(user_id.as_str()), id!(blocked_user_entry)) {
                    item.view(cx, ids!(separator)).set_visible(cx, i + 1 < blocked_users.len());
                    item.draw_all(cx, &mut Scope::with_props(user_id));
                }
            }
            // Drop the entries for any users who were unblocked and removed from this list.
            list.items.retain_visible();
        }
        DrawStep::done()
    }
}

impl PrivacySettings {
    fn handle_actions(&mut self, cx: &mut Cx, actions: &Actions, scope: &mut Scope) {
        if !is_settings_screen_shown(scope) {
            return;
        }
        let app_state = scope.data.get_mut::<AppState>().unwrap();

        if let Some(index) = self.view.drop_down2(cx, ids!(read_receipts_privacy_dropdown)).changed(actions) {
            let new_privacy = ReadReceiptsPrivacy::from_index(index);
            if new_privacy != app_state.app_prefs.read_receipts_privacy {
                app_state.app_prefs.read_receipts_privacy = new_privacy;
                Self::update_read_receipts_privacy_description(cx, &self.view, new_privacy);
                app_state.app_prefs.on_read_receipts_privacy_changed(cx);
                enqueue_popup_notification(
                    "Updated read receipt privacy.",
                    PopupKind::Success,
                    Some(3.0),
                );
            }
        }

        if let Some(send) = self.view.check_box(cx, ids!(send_typing_notices_toggle)).changed(actions)
            && send != app_state.app_prefs.send_typing_notices
        {
            app_state.app_prefs.send_typing_notices = send;
            update_toggle_description(cx, &self.view, ids!(send_typing_notices_description), send, SEND_TYPING_NOTICES_DESC);
            app_state.app_prefs.on_send_typing_notices_changed(cx);
            enqueue_popup_notification(
                "Updated typing notification send setting.",
                PopupKind::Success,
                Some(3.0),
            );
        }
    }

    /// Populates the widget from the given prefs and reloads the list of blocked users.
    ///
    /// Don't call from `Event::ScriptReapply`; see [`Self::populate_safe`].
    pub fn populate(&mut self, cx: &mut Cx, prefs: &AppPreferences) {
        Self::populate_safe(cx, &self.view, prefs);
        // This uses `set_active(Animate::No)`, which would panic from `on_after_apply`.
        self.view.check_box(cx, ids!(send_typing_notices_toggle))
            .set_active(cx, prefs.send_typing_notices, Animate::No);
        self.blocked_users = Some(get_blocked_users());
        self.redraw(cx);
    }

    /// Re-populated fields set by code, for use after an apply action reset things to DSL defaults.
    ///
    /// This is safe to call from `on_after_apply` inside `vm.with_cx_mut`.
    fn populate_safe(cx: &mut Cx, view: &View, prefs: &AppPreferences) {
        view.drop_down2(cx, ids!(read_receipts_privacy_dropdown))
            .set_selected_item(cx, prefs.read_receipts_privacy.to_index());
        Self::update_read_receipts_privacy_description(cx, view, prefs.read_receipts_privacy);
        update_toggle_description(cx, view, ids!(send_typing_notices_description), prefs.send_typing_notices, SEND_TYPING_NOTICES_DESC);
    }

    fn update_read_receipts_privacy_description(cx: &mut Cx, view: &View, privacy: ReadReceiptsPrivacy) {
        let text = match privacy {
            ReadReceiptsPrivacy::Everyone => READ_RECEIPTS_PRIVACY_DESC_EVERYONE,
            ReadReceiptsPrivacy::OnlyMyDevices => READ_RECEIPTS_PRIVACY_DESC_OWN_DEVICES,
        };
        view.html(cx, ids!(read_receipts_privacy_description)).set_text(cx, text);
    }
}

impl PrivacySettingsRef {
    /// See [`PrivacySettings::populate()`].
    pub fn populate(&self, cx: &mut Cx, prefs: &AppPreferences) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.populate(cx, prefs);
    }
}
