//! Notification settings within the SettingsScreen: the notifications shown on this device,
//! whether new messages are pushed to it, and the account's notification rules.

use std::{cell::RefCell, collections::VecDeque};

use indexmap::IndexSet;
use makepad_widgets::*;
use matrix_sdk::{Client, NotificationSettingsError, ruma::{events::push_rules::PushRulesEventContent, push::RuleKind}};
use robius_system_tray::TrayEvent;
use tokio::{runtime::Handle, sync::{broadcast::{self, error::RecvError}, mpsc::UnboundedSender, watch}};

use crate::{
    app::{AppState, ConfirmDeleteAction},
    notifications::{self, NotificationLevel, NotificationsAction, NotifyAbout, PermissionState, SessionState, are_bot_messages_on, set_bot_messages_on},
    push::{self, PushAction, PushState, PushStatus, PushTest},
    settings::{is_settings_screen_shown, set_input_enabled, set_toggle_enabled, update_toggle_description, app_preferences::{AppPreferences, AppPreferencesGlobal}, segmented_control::{SegmentedControlWidgetExt, SegmentedControlWidgetRefExt}, settings_widgets::SettingsItemWidgetExt},
    shared::{confirmation_modal::ConfirmationModalContent, icon_button::set_icon_button_enabled, popup_list::{PopupItem, PopupKind, enqueue_popup_item, enqueue_popup_notification}},
    sliding_sync::{MatrixRequest, is_offline, submit_async_request},
    system_tray::{self, SystemTrayAction},
    utils::{NO_CONNECTION_TEXT, UNKNOWN_ERROR_TEXT, stringify_matrix_error},
};

// The descriptions beneath each on/off toggle, as `(on, off)` pairs.
/// How long we say that a test push was sent, once it came through.
const PUSH_TEST_SENT_SECS: f64 = 3.0;

const SHOW_SYSTEM_NOTIFICATIONS_DESC: (&str, &str) = (
    "Currently: notifications are shown while Robrix is open (based on each room's setting).",
    "Currently: Robrix won't show notifications.",
);
/// The description of `show_system_notifications_toggle` while it's on and new messages are pushed to this device.
const SHOW_SYSTEM_NOTIFICATIONS_DESC_WITH_PUSH: &str =
    "Currently: notifications are shown even while Robrix is closed (based on each room's setting).";
/// The description of `show_system_notifications_toggle` while it's on and Robrix keeps running when its window closes.
const SHOW_SYSTEM_NOTIFICATIONS_DESC_WITH_TRAY: &str =
    "Currently: notifications are shown even while Robrix's window is closed (based on each room's setting).";
const SHOW_NOTIFICATION_CONTENT_DESC: (&str, &str) = (
    "Currently: notifications show the sender and content of a new message.",
    "Currently: notifications only show who sent a new message.",
);

const NOTIFICATIONS_STATUS_DESC_DENIED: &str =
    "Notifications are disabled for Robrix in your system settings. Please enable them!";
const NOTIFICATIONS_STATUS_DESC_UNAVAILABLE: &str =
    "Robrix can't show notifications here.";

/// The setting for each of [`NotifyAbout::ALL`], in the same order.
const LEVEL_SETTINGS: &[&[LiveId]] = ids_array!(
    direct_messages_setting, room_messages_setting, mentions_setting, room_mentions_setting,
    invites_setting, calls_setting, room_upgrades_setting, keywords_setting
);


script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    // Whether something notifies the user, and with a sound or without one.
    mod.widgets.NotificationLevelSetting = mod.widgets.SettingsItem {
        row := mod.widgets.SettingsRow {
            // Also between the control and `mixed_note`, which lines up with the label where it wraps below that.
            spacing: 9
            label := mod.widgets.SettingsRowLabel {
                // Just wider than "@room mentions", the longest of these labels.
                width: Fit{min: "min(127px, 100%)", max: "100%"}
                padding: Inset{top: theme.space_1, bottom: theme.space_1}
            }
            level := mod.widgets.RobrixSettingsSegmentedControl {
                labels: ["Off" "Silent" "Sound"]
            }
            // Shown while no single level is right.
            mixed_note := Label {
                visible: false
                width: Fit{max: "100%"}
                padding: 0
                flow: Flow.Right{wrap: true}
                text: "Currently: different in encrypted rooms."
                draw_text +: {
                    color: (COLOR_TEXT_MUTED)
                    text_style: MESSAGE_TEXT_STYLE { font_size: 11 }
                }
            }
        }
    }

    mod.widgets.NotificationSettings = #(NotificationSettings::register_widget(vm)) {
        width: Fill, height: Fit
        flow: Down

        add_keyword_icon_color: (COLOR_FG_ACCEPT_GREEN)
        add_keyword_icon_color_disabled: (COLOR_FG_DISABLED)
        accent_button_icon_color: (COLOR_TEXT_ON_ACCENT)
        accent_button_icon_color_disabled: (COLOR_FG_DISABLED)

        mod.widgets.SettingsGroupTitle { text: "This device" }
        mod.widgets.SettingsCard {
            show_notifications_setting := mod.widgets.SettingsItem {
                show_system_notifications_toggle := mod.widgets.RobrixSettingsToggle {
                    active: true,
                    text: "Show notifications for new messages"
                }
                show_system_notifications_description := mod.widgets.SettingsSectionDescription {
                    body: "" // set dynamically, see `SHOW_SYSTEM_NOTIFICATIONS_DESC`
                }
                // Shown when the system won't let Robrix show notifications and `show_system_notifications_toggle` is on.
                notifications_status := View {
                    visible: false
                    width: Fill, height: Fit
                    flow: Down,

                    notifications_status_description := mod.widgets.SettingsSectionDescription {
                        font_color: (COLOR_TEXT_WARNING_NOT_FOUND)
                        body: "" // set dynamically, see `NOTIFICATIONS_STATUS_DESC_*`
                    }
                    // Its left margin lines it up with the description above.
                    open_system_notification_settings_button := RobrixIconButton {
                        min_height: mod.widgets.SETTINGS_BUTTON_HEIGHT,
                        padding: Inset{top: 10, bottom: 10, left: 12, right: 15}
                        margin: Inset{left: 42.5, top: 5, bottom: 5}
                        draw_icon.svg: (ICON_EXTERNAL_LINK)
                        icon_walk: Walk{width: 16, height: 16}
                        text: "Open system settings"
                    }
                }
            }

            // Disabled while `show_system_notifications_toggle` is off.
            notification_content_setting := mod.widgets.SettingsItem {
                show_notification_content_toggle := mod.widgets.RobrixSettingsToggle {
                    active: true,
                    text: "Show message content in notifications"
                }
                show_notification_content_description := mod.widgets.SettingsSectionDescription {
                    body: "" // set dynamically, see `SHOW_NOTIFICATION_CONTENT_DESC`
                }
            }

            // Grayed out while `show_system_notifications_toggle` is off, which turns push off too.
            push_notifications_setting := mod.widgets.SettingsItem {
                mod.widgets.SettingsRow {
                    push_notifications_label := mod.widgets.SettingsRowLabel {
                        text: "Push notifications" // set dynamically, see `show_push_status`
                    }
                    // Only shown while there's more than one push service to pick from.
                    // Wide enough for "Google Play services (default)", the usual default's name.
                    push_provider_dropdown := mod.widgets.RobrixSettingsDropDown {
                        visible: false
                        width: "min(246px, 100%)"
                    }
                }
                push_notifications_description := mod.widgets.SettingsItemDescription {
                    body: "" // set dynamically, see `get_push_description`
                }
                // Shown while push is set up or failed.
                push_test_row := View {
                    visible: false
                    width: Fill, height: Fit
                    flow: Flow.Right{wrap: true, row_align: RowAlign.Center},
                    spacing: 5
                    margin: Inset{bottom: 5.5}

                    // Sends a test push, which shows a test notification once it comes back; disabled while push is busy.
                    push_test_button := RobrixIconButton {
                        min_height: mod.widgets.SETTINGS_BUTTON_HEIGHT,
                        padding: Inset{top: 10, bottom: 10, left: 12, right: 15}
                        margin: Inset{top: 5, bottom: 5}
                        draw_icon.svg: (ICON_NOTIFICATIONS)
                        icon_walk: Walk{width: 16, height: 16}
                        text: "Send Test Notification"
                    }
                    // Shown while push is being set up or tested.
                    push_test_spinner := LoadingSpinner {
                        visible: false
                        width: 16, height: 16
                        draw_bg.color: (COLOR_ACTIVE_PRIMARY)
                    }
                    // Shown for a moment in the spinner's place once the test push came through, so the user knows that it was sent.
                    // It looks like the "Sent" of the newest message that the user sent.
                    push_test_sent := View {
                        visible: false
                        width: Fit, height: Fit{min: FitBound.Abs(15.0)}
                        flow: Right
                        spacing: 3
                        mod.widgets.SentLabel {}
                        mod.widgets.SentCheckmark {}
                    }
                }
                // Shown while the account's email notifications keep mentions in encrypted rooms from being pushed.
                encrypted_mentions_note := View {
                    visible: false
                    width: Fill, height: Fit
                    flow: Down,

                    mod.widgets.SettingsItemDescription {
                        font_color: (COLOR_TEXT_WARNING_NOT_FOUND)
                        body: "Mentions in encrypted rooms can't notify you while Robrix is closed, because your account has email notifications on."
                    }
                    View {
                        width: Fill, height: Fit
                        flow: Flow.Right{wrap: true, row_align: RowAlign.Center},
                        spacing: 5
                        margin: Inset{bottom: 5.5}

                        turn_off_emails_button := RobrixIconButton {
                            min_height: mod.widgets.SETTINGS_BUTTON_HEIGHT,
                            padding: Inset{top: 10, bottom: 10, left: 12, right: 15}
                            margin: Inset{top: 5, bottom: 5}
                            draw_icon.svg: (ICON_FORBIDDEN)
                            icon_walk: Walk{width: 16, height: 16}
                            text: "Turn Off Email Notifications"
                        }
                        // Shown while the emails are being turned off.
                        turn_off_emails_spinner := LoadingSpinner {
                            visible: false
                            width: 16, height: 16
                            draw_bg.color: (COLOR_ACTIVE_PRIMARY)
                        }
                    }
                }
            }
        }

        View {
            width: Fill, height: Fit
            flow: Right,
            align: Align{y: 0.5}
            spacing: 8
            // A `Label` applies its margin twice, so these are twice a lone `SettingsGroupTitle`'s margins.
            margin: Inset{top: 24, bottom: 14, left: 18.5}

            mod.widgets.SettingsGroupTitle {
                // Leaves room for the spinner beside it.
                width: Fit{max: "100% - 21px"}
                margin: 0
                text: "Default rules for your account"
            }
            // Shown while we're saving our changes to the account's notification rules.
            account_rules_spinner := LoadingSpinner {
                width: 13, height: 13
                visible: false
                draw_bg.color: (COLOR_ACTIVE_PRIMARY)
            }
        }
        mod.widgets.SettingsGroupDescription {
            body: "Account-wide rules: synced to all devices, but overridden by room-specific choices."
        }

        // Disabled until we know the account's notification rules.
        mod.widgets.SettingsCard {
            direct_messages_setting := mod.widgets.NotificationLevelSetting {
                row +: { label +: { text: "Direct messages" } }
            }
            room_messages_setting := mod.widgets.NotificationLevelSetting {
                row +: { label +: { text: "Room messages" } }
            }
            // While these are on, they notify the user the way that other messages do.
            bot_messages_setting := mod.widgets.NotificationLevelSetting {
                row +: {
                    label +: { text: "Bot messages" }
                    level +: { labels: ["Off" "On"] }
                }
            }
            mentions_setting := mod.widgets.NotificationLevelSetting {
                row +: { label +: { text: "Mentions" } }
            }
            room_mentions_setting := mod.widgets.NotificationLevelSetting {
                row +: { label +: { text: "@room mentions" } }
            }
            invites_setting := mod.widgets.NotificationLevelSetting {
                row +: { label +: { text: "Invites" } }
            }
            calls_setting := mod.widgets.NotificationLevelSetting {
                row +: { label +: { text: "Calls" } }
            }
            room_upgrades_setting := mod.widgets.NotificationLevelSetting {
                row +: { label +: { text: "Room upgrades" } }
            }

            keywords_setting := mod.widgets.NotificationLevelSetting {
                row +: {
                    label +: { text: "Keywords" }
                    mixed_note +: { text: "Currently: different for some keywords." }
                }

                no_keywords_label := mod.widgets.SettingsEmptyListLabel {
                    visible: false
                    label +: { text: "No keywords yet." }
                }

                mod.widgets.SettingsListBox {
                    keywords_list := FlatList {
                        width: Fill, height: Fit
                        flow: Down,
                        scroll_bars: ScrollBars { show_scroll_x: false, show_scroll_y: false },

                        keyword_entry := View {
                            width: Fill, height: Fit
                            flow: Down

                            View {
                                width: Fill, height: Fit
                                flow: Right,
                                stack_below_width: 110
                                padding: Inset{left: 12, right: 10, top: 5, bottom: 5}
                                align: Align{y: 0.5}
                                spacing: 8

                                remove_button := RobrixNegativeIconButton {
                                    spacing: 0
                                    padding: 10
                                    draw_icon.svg: (ICON_TRASH)
                                    icon_walk: Walk{width: 16, height: 16}
                                }

                                keyword_label := Label {
                                    width: Fill, height: Fit
                                    flow: Flow.Right{wrap: true}
                                    padding: 0
                                    draw_text +: {
                                        color: (MESSAGE_TEXT_COLOR),
                                        text_style: mod.widgets.SETTINGS_REGULAR_TEXT_STYLE {},
                                    }
                                }
                            }

                            // Hidden beneath the last entry, which sits on the list's border.
                            separator := LineH { padding: 10, margin: Inset{left: 5, right: 5} }
                        }
                    }
                }

                add_keyword_row := mod.widgets.SettingsAddRow {
                    input +: { empty_text: "Add a keyword" }
                }
            }
        }
    }
}


#[derive(Clone, Debug)]
struct AccountNotificationRules {
    /// The level of each of [`NotifyAbout::ALL`], in the same order, or `None` if no single one is right.
    levels: [Option<NotificationLevel>; NotifyAbout::ALL.len()],
    are_bot_messages_on: bool,
    /// Newest first, like the server lists them.
    keywords: IndexSet<String>,
}

impl AccountNotificationRules {
    /// Makes the given change to these rules, the same way the server makes it.
    fn apply(&mut self, change: &AccountNotificationRulesChange) {
        match change {
            AccountNotificationRulesChange::SetLevel(about, level) => self.levels[*about as usize] = Some(*level),
            AccountNotificationRulesChange::SetBotMessagesOn(are_on) => self.are_bot_messages_on = *are_on,
            AccountNotificationRulesChange::AddKeyword(keyword) => {
                if !self.keywords.contains(keyword) {
                    self.keywords.shift_insert(0, keyword.clone());
                }
            }
            AccountNotificationRulesChange::RemoveKeyword(keyword) => { self.keywords.shift_remove(keyword); }
        }
    }
}

#[derive(Clone, Debug)]
pub enum AccountNotificationRulesChange {
    SetLevel(NotifyAbout, NotificationLevel),
    SetBotMessagesOn(bool),
    AddKeyword(String),
    RemoveKeyword(String),
}

/// The account's notification rules, as posted by the worker.
///
/// This is NOT a widget action.
#[derive(Debug)]
enum AccountNotificationRulesAction {
    Fetched(AccountNotificationRules),
    /// The rules right after we tried to make the first of our changes.
    Changed(AccountNotificationRules),
    /// Another session (or none) replaced the one whose rules we had.
    SessionChanged,
}

/// Actions emitted by the [`NotificationSettings`] widget.
#[derive(Debug)]
enum NotificationSettingsAction {
    /// The user confirmed that we should remove this keyword from the account's notification rules.
    RemoveKeyword(String),
}


/// The notification settings section, for this device's notifications and the account's notification rules.
#[derive(Script, Widget)]
pub struct NotificationSettings {
    #[deref] view: View,
    #[live] add_keyword_icon_color: Vec4f,
    #[live] add_keyword_icon_color_disabled: Vec4f,
    #[live] accent_button_icon_color: Vec4f,
    #[live] accent_button_icon_color_disabled: Vec4f,
    /// The account's notification rules with our changes made, once we know them.
    #[rust] account_rules: Option<AccountNotificationRules>,
    /// Our changes to the account's notification rules, of which we're making the first.
    #[rust] account_rules_changes: VecDeque<AccountNotificationRulesChange>,
    /// The state of the push test as we last showed it.
    #[rust] last_push_test: PushTest,
    /// Runs while we say that a test push was sent.
    #[rust] push_test_sent_timer: Timer,
    /// Whether the account's email notifications are being turned off.
    #[rust] is_turning_off_emails: bool,
}

impl ScriptHook for NotificationSettings {
    fn on_after_apply(
        &mut self,
        vm: &mut ScriptVm,
        apply: &Apply,
        _scope: &mut Scope,
        _value: ScriptValue,
    ) {
        // The apply walk just reset our code-set fields to their DSL defaults,
        // so we restore them inline before anything draws.
        if !apply.is_script_reapply() {
            return;
        }
        vm.with_cx_mut(|cx| {
            let prefs = cx.global::<AppPreferencesGlobal>().0.clone();
            self.populate_safe(cx, &prefs);
            self.show_account_rules(cx);
        });
    }
}

impl Widget for NotificationSettings {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        if let Event::Actions(actions) = event {
            self.handle_actions(cx, actions, scope);
        }
        if self.push_test_sent_timer.is_event(event).is_some() {
            self.push_test_sent_timer = Timer::empty();
            self.view.view(cx, ids!(push_test_sent)).set_visible(cx, false);
        }
        if let Event::AppActiveChanged(true) = event && is_settings_screen_shown(scope) {
            notifications::check_permission(cx);
            // The user may have installed or set up a push service meanwhile.
            push::request_push_status();
        }
        self.view.handle_event(cx, event, scope);
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        while let Some(step) = self.view.draw_walk(cx, scope, walk).step() {
            // Here, we only need to handle drawing the list of keywords.
            let list_ref = step.as_flat_list();
            let Some(mut list) = list_ref.borrow_mut() else { continue };
            let mut keywords = self.account_rules.iter().flat_map(|rules| &rules.keywords).peekable();
            while let Some(keyword) = keywords.next() {
                let Some(item) = list.item(cx, LiveId::from_str(keyword), id!(keyword_entry)) else { continue };
                item.view(cx, ids!(separator)).set_visible(cx, keywords.peek().is_some());
                item.label(cx, ids!(keyword_label)).set_text(cx, keyword);
                item.draw_all(cx, &mut Scope::empty());
            }
            // Drop the entries of any keywords that were removed.
            list.items.retain_visible();
        }
        DrawStep::done()
    }
}

impl NotificationSettings {
    fn handle_actions(&mut self, cx: &mut Cx, actions: &Actions, scope: &mut Scope) {
        let is_shown = is_settings_screen_shown(scope);
        let app_state = scope.data.get_mut::<AppState>().unwrap();

        if is_shown
            && let Some(show) = self.view.check_box(cx, ids!(show_system_notifications_toggle)).changed(actions)
            && show != app_state.app_prefs.show_system_notifications
        {
            app_state.app_prefs.show_system_notifications = show;
            let push_status = push::get_push_status(cx);
            self.show_push_status(cx, &push_status, show);
            let permission = notifications::get_permission_state(cx);
            Self::update_notifications_status(cx, &self.view, permission, show);
            set_toggle_enabled(cx, &self.view, ids!(notification_content_setting), ids!(show_notification_content_toggle), show, Animate::Yes);
            app_state.app_prefs.on_show_system_notifications_changed(cx);
            if show {
                notifications::request_permission(cx);
            }
            enqueue_popup_notification(
                "Updated notifications for new messages.",
                PopupKind::Success,
                Some(3.0),
            );
        }

        if is_shown
            && let Some(show) = self.view.check_box(cx, ids!(show_notification_content_toggle)).changed(actions)
            && show != app_state.app_prefs.show_notification_content
        {
            app_state.app_prefs.show_notification_content = show;
            update_toggle_description(cx, &self.view, ids!(show_notification_content_description), show, SHOW_NOTIFICATION_CONTENT_DESC);
            app_state.app_prefs.on_show_notification_content_changed(cx);
            enqueue_popup_notification(
                "Updated message content in notifications.",
                PopupKind::Success,
                Some(3.0),
            );
        }

        if is_shown && self.view.button(cx, ids!(open_system_notification_settings_button)).clicked(actions) {
            notifications::open_system_settings();
        }

        if is_shown && self.view.button(cx, ids!(push_test_button)).clicked(actions) {
            push::request_push_test();
        }

        if is_shown && self.view.button(cx, ids!(turn_off_emails_button)).clicked(actions) {
            self.is_turning_off_emails = true;
            self.update_encrypted_mentions_note(cx, app_state.app_prefs.show_system_notifications);
            push::turn_off_emails();
        }

        if is_shown
            && let Some(index) = self.view.drop_down2(cx, ids!(push_provider_dropdown)).changed(actions)
            && let push_status = push::get_push_status(cx)
            && let Some(provider_id) = push_status.get_choices().get(index).map(|provider| provider.id.clone())
        {
            // Even the device's default is saved by name, so it stays the pick if the device's default changes.
            let push_provider = Some(provider_id);
            if push_provider != app_state.app_prefs.push_provider {
                app_state.app_prefs.push_provider = push_provider;
                app_state.app_prefs.on_push_provider_changed(cx);
                enqueue_popup_notification(
                    "Updated push notifications.",
                    PopupKind::Success,
                    Some(3.0),
                );
            } else if push_status.provider.map(|provider| provider.id) != push_provider {
                // The pick failed, and pushes come through another push service, so it gets another try.
                push::request_push_test();
            }
        }

        if is_shown {
            for (about, setting) in NotifyAbout::ALL.into_iter().zip(LEVEL_SETTINGS) {
                let level = self.view.widget(cx, setting).segmented_control(cx, ids!(row.level));
                if let Some(&level) = level.changed(actions).and_then(|index| NotificationLevel::ALL.get(index)) {
                    self.change_account_rules(cx, AccountNotificationRulesChange::SetLevel(about, level));
                }
            }
            if let Some(index) = self.view.segmented_control(cx, ids!(bot_messages_setting.row.level)).changed(actions) {
                self.change_account_rules(cx, AccountNotificationRulesChange::SetBotMessagesOn(index == 1));
            }
        }

        if is_shown {
            for (key, item) in self.view.flat_list(cx, ids!(keywords_list)).items_with_actions(actions) {
                let remove_button = item.button(cx, ids!(remove_button));
                if remove_button.clicked(actions)
                    && let Some(keyword) = self.account_rules.iter().flat_map(|rules| &rules.keywords).find(|keyword| LiveId::from_str(keyword) == key)
                {
                    // The confirmation modal covers this button, so it never gets the hover-out event.
                    remove_button.reset_hover(cx);
                    let keyword = keyword.clone();
                    let content = ConfirmationModalContent {
                        title_text: "Remove Keyword".into(),
                        body_text: format!("Remove the keyword \"{keyword}\"? You can add it back at any time.").into(),
                        accept_button_text: Some("Remove".into()),
                        on_accept_clicked: Some(Box::new(move |cx| cx.action(NotificationSettingsAction::RemoveKeyword(keyword)))),
                        ..Default::default()
                    };
                    cx.action(ConfirmDeleteAction::Show(RefCell::new(Some(content))));
                }
            }
        }

        let add_keyword_input = self.view.text_input(cx, ids!(add_keyword_row.input));
        if is_shown
            && (self.view.button(cx, ids!(add_keyword_row.add_button)).clicked(actions) || add_keyword_input.returned(actions).is_some())
            && let Some(rules) = &self.account_rules
        {
            let text = add_keyword_input.text();
            let keyword = text.trim();
            let lowercase_keyword = keyword.to_lowercase();
            match rules.keywords.iter().find(|listed| listed.to_lowercase() == lowercase_keyword) {
                _ if keyword.is_empty() => {}
                Some(listed) => enqueue_popup_notification(
                    format!("The keyword \"{listed}\" is already listed."),
                    PopupKind::Info,
                    Some(4.0),
                ),
                // The SDK uses each keyword as its push rule's ID, which can't start with a dot or contain a slash or backslash.
                None if keyword.starts_with('.') || keyword.contains(['/', '\\']) => enqueue_popup_notification(
                    "Keywords can't start with a dot or contain a slash or backslash.",
                    PopupKind::Error,
                    Some(4.0),
                ),
                None => {
                    let change = AccountNotificationRulesChange::AddKeyword(keyword.to_owned());
                    add_keyword_input.set_text(cx, "");
                    self.change_account_rules(cx, change);
                }
            }
        }

        for action in actions {
            if let Some(NotificationsAction::PermissionChanged(permission)) = action.downcast_ref() {
                Self::update_notifications_status(cx, &self.view, *permission, app_state.app_prefs.show_system_notifications);
            }
            if let Some(PushAction::StatusChanged(status)) = action.downcast_ref() {
                self.show_push_status(cx, status, app_state.app_prefs.show_system_notifications);
            }
            if let Some(PushAction::EncryptedMentionsBlocked(_)) = action.downcast_ref() {
                self.is_turning_off_emails = false;
                self.update_encrypted_mentions_note(cx, app_state.app_prefs.show_system_notifications);
            }
            if let Some(SystemTrayAction::Event(TrayEvent::VisibilityChanged(_))) = action.downcast_ref() {
                let push_status = push::get_push_status(cx);
                Self::update_system_notifications_description(cx, &self.view, app_state.app_prefs.show_system_notifications, &push_status);
            }
            if let Some(NotificationSettingsAction::RemoveKeyword(keyword)) = action.downcast_ref() {
                self.change_account_rules(cx, AccountNotificationRulesChange::RemoveKeyword(keyword.clone()));
            }
            match action.downcast_ref() {
                // That fetch may have missed the changes we're making, so we wait for their own results.
                Some(AccountNotificationRulesAction::Fetched(_)) if !self.account_rules_changes.is_empty() => {}
                Some(AccountNotificationRulesAction::Fetched(rules)) => {
                    self.account_rules = Some(rules.clone());
                    self.show_account_rules(cx);
                }
                Some(AccountNotificationRulesAction::Changed(rules)) => {
                    if self.account_rules_changes.pop_front().is_none() { continue }
                    let mut rules = rules.clone();
                    // Our later changes still apply on top of it.
                    for later_change in &self.account_rules_changes {
                        rules.apply(later_change);
                    }
                    self.account_rules = Some(rules);
                    if let Some(next_change) = self.account_rules_changes.front() {
                        submit_async_request(MatrixRequest::ChangeAccountNotificationRules { change: next_change.clone() });
                    }
                    self.show_account_rules(cx);
                }
                Some(AccountNotificationRulesAction::SessionChanged) => {
                    self.account_rules = None;
                    self.account_rules_changes.clear();
                    // The next account to log in shouldn't see a keyword that this one was typing.
                    add_keyword_input.set_text(cx, "");
                    self.show_account_rules(cx);
                }
                None => {}
            }
        }
    }

    /// Populates the widget from the given prefs and fetches the account's notification rules.
    fn populate(&mut self, cx: &mut Cx, prefs: &AppPreferences) {
        notifications::check_permission(cx);
        push::request_push_status();
        self.populate_safe(cx, prefs);
        self.view.check_box(cx, ids!(show_system_notifications_toggle))
            .set_active(cx, prefs.show_system_notifications, Animate::No);
        self.view.check_box(cx, ids!(show_notification_content_toggle))
            .set_active(cx, prefs.show_notification_content, Animate::No);
        self.show_account_rules(cx);
        submit_async_request(MatrixRequest::GetAccountNotificationRules);
    }

    /// Shows the given prefs in the fields that an apply resets, so this is safe to call from `on_after_apply`.
    fn populate_safe(&mut self, cx: &mut Cx, prefs: &AppPreferences) {
        let view = &self.view;
        update_toggle_description(cx, view, ids!(show_notification_content_description), prefs.show_notification_content, SHOW_NOTIFICATION_CONTENT_DESC);
        set_toggle_enabled(cx, view, ids!(notification_content_setting), ids!(show_notification_content_toggle), prefs.show_system_notifications, Animate::No);
        let permission = notifications::get_permission_state(cx);
        Self::update_notifications_status(cx, view, permission, prefs.show_system_notifications);
        let push_status = push::get_push_status(cx);
        self.show_push_status(cx, &push_status, prefs.show_system_notifications);
    }

    /// Says when notifications are shown, which is even while Robrix is closed once new messages are pushed here,
    /// or while its window is closed if it keeps running then.
    fn update_system_notifications_description(cx: &mut Cx, view: &View, show_system_notifications: bool, push_status: &PushStatus) {
        let description = ids!(show_system_notifications_description);
        if show_system_notifications && push_status.state == PushState::On {
            view.html(cx, description).set_text(cx, SHOW_SYSTEM_NOTIFICATIONS_DESC_WITH_PUSH);
        } else if show_system_notifications && system_tray::can_run_without_window(cx) {
            view.html(cx, description).set_text(cx, SHOW_SYSTEM_NOTIFICATIONS_DESC_WITH_TRAY);
        } else {
            update_toggle_description(cx, view, description, show_system_notifications, SHOW_SYSTEM_NOTIFICATIONS_DESC);
        }
    }

    /// Shows whether new messages are pushed to this device, and which push service brings them.
    fn show_push_status(&mut self, cx: &mut Cx, status: &PushStatus, show_system_notifications: bool) {
        let view = &self.view;
        Self::update_system_notifications_description(cx, view, show_system_notifications, status);
        view.settings_item(cx, ids!(push_notifications_setting)).set_enabled(cx, show_system_notifications);
        let is_set_up = matches!(status.state, PushState::SettingUp | PushState::On | PushState::Failed(_));
        let is_busy = status.state == PushState::SettingUp || status.test == PushTest::Running;
        let test_button = view.button(cx, ids!(push_test_button));
        set_icon_button_enabled(cx, &test_button, !is_busy, self.accent_button_icon_color, self.accent_button_icon_color_disabled);
        view.view(cx, ids!(push_test_row)).set_visible(cx, is_set_up);
        view.widget(cx, ids!(push_test_spinner)).set_visible(cx, is_busy);
        // A test push that just came through says so for a moment.
        if status.test == PushTest::Passed && self.last_push_test == PushTest::Running {
            cx.stop_timer(self.push_test_sent_timer);
            self.push_test_sent_timer = cx.start_timeout(PUSH_TEST_SENT_SECS);
        } else if status.test != PushTest::Passed || is_busy {
            cx.stop_timer(self.push_test_sent_timer);
            self.push_test_sent_timer = Timer::empty();
        }
        self.last_push_test = status.test.clone();
        view.view(cx, ids!(push_test_sent)).set_visible(cx, !self.push_test_sent_timer.is_empty());
        let choices = status.get_choices();
        let can_pick_provider = choices.len() > 1 && is_set_up;
        view.label(cx, ids!(push_notifications_label))
            .set_text(cx, if can_pick_provider { "Push notifications through:" } else { "Push notifications" });
        let dropdown = view.drop_down2(cx, ids!(push_provider_dropdown));
        if can_pick_provider {
            let labels = choices.iter().enumerate()
                .map(|(index, provider)| if index == 0 { format!("{} (default)", provider.name) } else { provider.name.clone() })
                .collect();
            let selected = choices.iter()
                .position(|choice| status.provider.as_ref().is_some_and(|provider| provider.id == choice.id))
                .unwrap_or(0);
            dropdown.set_labels(cx, labels);
            dropdown.set_selected_item(cx, selected);
        }
        dropdown.set_visible(cx, can_pick_provider);
        view.html(cx, ids!(push_notifications_description)).set_text(cx, &get_push_description(status));
        self.update_encrypted_mentions_note(cx, show_system_notifications);
    }

    /// Says that mentions in encrypted rooms can't be pushed, while the account's email notifications keep them from that.
    fn update_encrypted_mentions_note(&self, cx: &mut Cx, show_system_notifications: bool) {
        let are_blocked = show_system_notifications && push::are_encrypted_mentions_blocked(cx);
        self.view.view(cx, ids!(encrypted_mentions_note)).set_visible(cx, are_blocked);
        let button = self.view.button(cx, ids!(turn_off_emails_button));
        set_icon_button_enabled(cx, &button, !self.is_turning_off_emails, self.accent_button_icon_color, self.accent_button_icon_color_disabled);
        self.view.widget(cx, ids!(turn_off_emails_spinner)).set_visible(cx, self.is_turning_off_emails);
    }

    /// Shows why the system won't let Robrix show notifications, if it won't and they're turned on.
    fn update_notifications_status(cx: &mut Cx, view: &View, permission: PermissionState, show_system_notifications: bool) {
        let text = match permission {
            PermissionState::Denied => Some(NOTIFICATIONS_STATUS_DESC_DENIED),
            PermissionState::Unavailable => Some(NOTIFICATIONS_STATUS_DESC_UNAVAILABLE),
            PermissionState::Unknown | PermissionState::Granted => None,
        };
        let Some(text) = text.filter(|_| show_system_notifications) else {
            view.view(cx, ids!(notifications_status)).set_visible(cx, false);
            return;
        };
        view.html(cx, ids!(notifications_status_description)).set_text(cx, text);
        view.button(cx, ids!(open_system_notification_settings_button))
            .set_visible(cx, permission == PermissionState::Denied);
        view.view(cx, ids!(notifications_status)).set_visible(cx, true);
    }

    /// Makes the given change to the account's notification rules, after the changes we're already making.
    fn change_account_rules(&mut self, cx: &mut Cx, change: AccountNotificationRulesChange) {
        if let Some(rules) = &mut self.account_rules {
            rules.apply(&change);
            if self.account_rules_changes.is_empty() {
                submit_async_request(MatrixRequest::ChangeAccountNotificationRules { change: change.clone() });
            }
            self.account_rules_changes.push_back(change);
        }
        self.show_account_rules(cx);
    }

    /// Shows the account's notification rules, which can only be changed once we know them.
    fn show_account_rules(&mut self, cx: &mut Cx) {
        let rules = self.account_rules.as_ref();
        let is_known = rules.is_some();
        for (index, setting) in LEVEL_SETTINGS.iter().enumerate() {
            let setting = self.view.settings_item(cx, setting);
            let level = rules.and_then(|rules| rules.levels[index]);
            let selected = level.and_then(|level| NotificationLevel::ALL.iter().position(|choice| *choice == level));
            let control = setting.segmented_control(cx, ids!(row.level));
            control.set_selected(cx, selected, Animate::Yes);
            control.set_disabled(cx, !is_known);
            setting.label(cx, ids!(row.mixed_note)).set_visible(cx, is_known && level.is_none());
            setting.set_enabled(cx, is_known);
        }
        let bot_messages_setting = self.view.settings_item(cx, ids!(bot_messages_setting));
        let control = bot_messages_setting.segmented_control(cx, ids!(row.level));
        control.set_selected(cx, rules.map(|rules| rules.are_bot_messages_on as usize), Animate::Yes);
        control.set_disabled(cx, !is_known);
        bot_messages_setting.set_enabled(cx, is_known);

        self.view.view(cx, ids!(no_keywords_label)).set_visible(cx, rules.is_some_and(|rules| rules.keywords.is_empty()));
        set_input_enabled(cx, &self.view, ids!(add_keyword_row.input), is_known, Animate::No);
        let add_keyword_button = self.view.button(cx, ids!(add_keyword_row.add_button));
        set_icon_button_enabled(cx, &add_keyword_button, is_known, self.add_keyword_icon_color, self.add_keyword_icon_color_disabled);
        self.view.widget(cx, ids!(account_rules_spinner)).set_visible(cx, !self.account_rules_changes.is_empty());
        self.view.redraw(cx);
    }
}

impl NotificationSettingsRef {
    /// See [`NotificationSettings::populate()`].
    pub fn populate(&self, cx: &mut Cx, prefs: &AppPreferences) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.populate(cx, prefs);
    }
}


/// Returns the description of whether new messages are pushed to this device, as one "Currently:" sentence.
fn get_push_description(status: &PushStatus) -> String {
    let provider_name = status.provider.as_ref().map(|provider| provider.name.as_str());
    let is_testing = status.test == PushTest::Running;
    let mut text = match (&status.state, provider_name) {
        (PushState::Unknown, _) => "Currently: checking for a push service".to_owned(),
        (PushState::Off, _) => "Currently: off, since notifications are off".to_owned(),
        (PushState::SettingUp, Some(name)) => format!("Currently: setting up through {name}"),
        (PushState::SettingUp, None) => "Currently: setting up".to_owned(),
        (PushState::On, Some(name)) if is_testing => format!("Currently: sending a test push through {name}"),
        (PushState::On, None) if is_testing => "Currently: sending a test push".to_owned(),
        (PushState::On, Some(name)) => format!("Currently: on, through {name}"),
        (PushState::On, None) => "Currently: on".to_owned(),
        (PushState::Unavailable(reason), _) => format!("Currently: unavailable: {reason}"),
        (PushState::Failed(error), _) => format!("Currently: failed: {error}"),
    };
    let is_on = matches!(status.state, PushState::SettingUp | PushState::On);
    match (&status.fallback_reason, &status.test) {
        (Some(reason), _) if is_on => {
            text.push_str(", since ");
            text.push_str(reason);
        }
        (_, PushTest::Passed) if is_on => text.push_str(", and the last test push came through"),
        (_, PushTest::Inconclusive(reason)) if is_on => {
            text.push_str(", but it couldn't be tested: ");
            text.push_str(reason);
        }
        _ => {}
    }
    text.push('.');
    htmlize::escape_text(text).into_owned()
}


/// Spawns the task that makes each requested change to the account's notification rules in order, and returns
/// the sender for those requests. It posts the rules after each one and whenever a sync changes them.
pub(crate) fn spawn_account_notification_rules_handler(mut session_state: watch::Receiver<SessionState>) -> UnboundedSender<Option<AccountNotificationRulesChange>> {
    let (sender, mut requests) = tokio::sync::mpsc::unbounded_channel::<Option<AccountNotificationRulesChange>>();
    Handle::current().spawn(async move {
        // We keep the session's notification settings and make every change with them, since they see
        // each change right away, whereas new ones only see it once the server sends it back.
        let mut session_settings: Option<(Client, matrix_sdk::notification_settings::NotificationSettings, broadcast::Receiver<()>)> = None;
        // A new login's settings only have the SDK's defaults until its first sync brings the account's own rules.
        let mut has_account_rules = false;
        // Only keywords' own rules store their level, so we remember it for the next keyword while there are none.
        let mut keywords_level = NotificationLevel::Sound;
        loop {
            // A `None` change just asks for the rules.
            let change = tokio::select! {
                changed = session_state.changed() => {
                    if changed.is_err() { break }
                    session_settings = None;
                    Cx::post_action(AccountNotificationRulesAction::SessionChanged);
                    continue;
                }
                Some(Ok(()) | Err(RecvError::Lagged(_))) = async { Some(session_settings.as_mut()?.2.recv().await) } => {
                    has_account_rules = true;
                    None
                }
                request = requests.recv() => match request {
                    Some(change) => change,
                    None => break,
                },
            };
            let (_, notification_settings, _) = match &mut session_settings {
                Some(session_settings) => session_settings,
                None => {
                    // This marks the session as seen, so only a later session makes `changed()` drop these settings.
                    let client = match &*session_state.borrow_and_update() {
                        SessionState::Ready(client) => client.clone(),
                        _ => continue,
                    };
                    let notification_settings = client.notification_settings().await;
                    let rules_changes = notification_settings.subscribe_to_changes();
                    keywords_level = NotificationLevel::Sound;
                    has_account_rules = match client.account().account_data::<PushRulesEventContent>().await {
                        Ok(push_rules) => push_rules.is_some(),
                        Err(error) => {
                            error!("Failed to load the account's notification rules: {error}");
                            enqueue_popup_notification(
                                format!("Failed to load your notification rules: {}", stringify_matrix_error(&error)),
                                PopupKind::Error,
                                Some(5.0),
                            );
                            false
                        }
                    };
                    session_settings.insert((client, notification_settings, rules_changes))
                }
            };
            let Some(change) = change else {
                if has_account_rules {
                    Cx::post_action(AccountNotificationRulesAction::Fetched(get_account_notification_rules(notification_settings, &mut keywords_level).await));
                }
                continue;
            };
            let result = match &change {
                AccountNotificationRulesChange::SetLevel(about, level) => {
                    if *about == NotifyAbout::Keywords {
                        keywords_level = *level;
                    }
                    about.set_level(notification_settings, *level).await
                }
                AccountNotificationRulesChange::SetBotMessagesOn(are_on) => set_bot_messages_on(notification_settings, *are_on).await,
                AccountNotificationRulesChange::AddKeyword(keyword) => add_keyword(notification_settings, keyword, keywords_level).await,
                AccountNotificationRulesChange::RemoveKeyword(keyword) => notification_settings.remove_keyword(keyword).await,
            };
            let (past_verb, verb, what) = match &change {
                AccountNotificationRulesChange::SetLevel(about, _) => ("Updated", "update", format!("notifications for {}", match about {
                    NotifyAbout::DirectMessages => "direct messages",
                    NotifyAbout::RoomMessages => "room messages",
                    NotifyAbout::Mentions => "mentions",
                    NotifyAbout::RoomMentions => "@room mentions",
                    NotifyAbout::Invites => "invites",
                    NotifyAbout::Calls => "calls",
                    NotifyAbout::RoomUpgrades => "room upgrades",
                    NotifyAbout::Keywords => "keywords",
                })),
                AccountNotificationRulesChange::SetBotMessagesOn(_) => ("Updated", "update", "notifications for bot messages".to_owned()),
                AccountNotificationRulesChange::AddKeyword(keyword) => ("Added", "add", format!("the keyword \"{keyword}\"")),
                AccountNotificationRulesChange::RemoveKeyword(keyword) => ("Removed", "remove", format!("the keyword \"{keyword}\"")),
            };
            match result {
                Ok(()) => enqueue_popup_item(PopupItem {
                    message: format!("{past_verb} {what}.").into(),
                    kind: PopupKind::Success,
                    auto_dismissal_duration: Some(3.0),
                    id: Some(live_id!(changed_account_notification_rules)),
                }),
                Err(error) => {
                    error!("Failed to {verb} {what}: {error}");
                    enqueue_popup_notification(
                        format!("Failed to {verb} {what}: {}", stringify_notification_rules_error()),
                        PopupKind::Error,
                        Some(5.0),
                    );
                }
            }
            Cx::post_action(AccountNotificationRulesAction::Changed(get_account_notification_rules(notification_settings, &mut keywords_level).await));
        }
    });
    sender
}

/// Returns the latter half of an error message explaining why the account's notification rules couldn't be changed.
///
/// The SDK's own error only says that it couldn't change a rule, not why.
pub fn stringify_notification_rules_error() -> &'static str {
    if is_offline() { NO_CONNECTION_TEXT } else { UNKNOWN_ERROR_TEXT }
}

/// Returns the account's notification rules, as the given settings see them.
///
/// The account can't store the keywords' level without any keywords, so `keywords_level` keeps that for us.
async fn get_account_notification_rules(notification_settings: &matrix_sdk::notification_settings::NotificationSettings, keywords_level: &mut NotificationLevel) -> AccountNotificationRules {
    let ruleset = notification_settings.ruleset().await;
    let keywords: IndexSet<String> = ruleset.content.iter().filter(|rule| !rule.default).map(|rule| rule.pattern.clone()).collect();
    let mut levels = NotifyAbout::ALL.map(|about| about.get_level(&ruleset));
    let level = &mut levels[NotifyAbout::Keywords as usize];
    if keywords.is_empty() {
        *level = Some(*keywords_level);
    } else {
        // If the keywords have different levels, a new one gets a sound, like the very first one does.
        *keywords_level = level.unwrap_or(NotificationLevel::Sound);
    }
    AccountNotificationRules { levels, are_bot_messages_on: are_bot_messages_on(&ruleset), keywords }
}

/// Adds a keyword that notifies the user with the given level.
async fn add_keyword(notification_settings: &matrix_sdk::notification_settings::NotificationSettings, keyword: &str, level: NotificationLevel) -> Result<(), NotificationSettingsError> {
    notification_settings.add_keyword(keyword.to_owned()).await?;
    // The SDK always gives a new keyword's rule a sound, but no highlight.
    let ruleset = notification_settings.ruleset().await;
    for rule in ruleset.content.iter().filter(|rule| !rule.default && rule.pattern == keyword) {
        NotifyAbout::Keywords.set_rule_level(notification_settings, RuleKind::Content, &rule.rule_id, level).await?;
    }
    Ok(())
}
