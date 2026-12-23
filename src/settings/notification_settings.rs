//! Notification settings within the SettingsScreen: the notifications shown on this device,
//! whether new messages are pushed to it, and the account's notification rules.

use std::{borrow::Cow, cell::RefCell, collections::VecDeque};

use indexmap::IndexSet;
use makepad_widgets::*;
use matrix_sdk::{Client, NotificationSettingsError, config::RequestConfig, notification_settings::{IsEncrypted, IsOneToOne, RoomNotificationMode}, ruma::{api::client::push::set_pushrule_actions, events::push_rules::PushRulesEventContent, push::{Action, HighlightTweakValue, PredefinedOverrideRuleId, RuleKind, SoundTweakValue, Tweak}}};
use tokio::{runtime::Handle, sync::{broadcast::{self, error::RecvError}, mpsc::UnboundedSender, watch}};

use crate::{
    app::{AppState, ConfirmDeleteAction},
    notifications::{self, NotificationsAction, PermissionState, SessionState},
    push::{self, PushAction, PushState, PushStatus, PushTest},
    settings::{is_settings_screen_shown, set_input_enabled, set_toggle_enabled, update_toggle_description, app_preferences::{AppPreferences, AppPreferencesGlobal}, settings_widgets::SettingsItemWidgetExt},
    shared::{confirmation_modal::ConfirmationModalContent, icon_button::set_icon_button_enabled, popup_list::{enqueue_popup_notification, PopupKind}},
    sliding_sync::{MatrixRequest, submit_async_request},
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
const SHOW_NOTIFICATION_CONTENT_DESC: (&str, &str) = (
    "Currently: notifications show the sender and content of a new message.",
    "Currently: notifications only show who sent a new message.",
);
const PLAY_SOUND_FOR_ALL_NEW_MESSAGES_DESC: (&str, &str) = (
    "Currently: every message that notifies you makes a sound, in any room.",
    "Currently: only DMs, mentions, keywords, and rooms you individually set to \"All messages\" make a sound.",
);
const NOTIFY_ROOM_MENTIONS_DESC: (&str, &str) = (
    "Currently: a message that mentions @room notifies you.",
    "Currently: @room mentions don't notify you.",
);
const NOTIFY_INVITES_DESC: (&str, &str) = (
    "Currently: you're notified when someone invites you to a room.",
    "Currently: invites don't notify you.",
);
const NOTIFY_KEYWORDS_DESC: (&str, &str) = (
    "Currently: a message with any of the keywords below notifies you.",
    "Currently: keywords don't notify you.",
);

const NOTIFICATIONS_STATUS_DESC_DENIED: &str =
    "Notifications are disabled for Robrix in your system settings. Please enable them!";
const NOTIFICATIONS_STATUS_DESC_UNAVAILABLE: &str =
    "Robrix can't show notifications here.";

/// The radio buttons of the choices in [`NotifyFor::ALL`], in the same order.
const NOTIFY_FOR_RADIOS: &[&[LiveId]] = ids_array!(notify_all_messages_radio, notify_direct_messages_radio, notify_mentions_only_radio);

/// Each kind of room that has its own default notification mode.
const ROOM_KINDS: [(IsEncrypted, IsOneToOne); 4] = [
    (IsEncrypted::Yes, IsOneToOne::Yes),
    (IsEncrypted::No, IsOneToOne::Yes),
    (IsEncrypted::Yes, IsOneToOne::No),
    (IsEncrypted::No, IsOneToOne::No),
];

/// The older rule for @room mentions, which a server may have along with the newer one, or instead of it.
#[allow(deprecated)]
const LEGACY_ROOM_MENTION_RULE: PredefinedOverrideRuleId = PredefinedOverrideRuleId::RoomNotif;


script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    mod.widgets.NotificationSettings = #(NotificationSettings::register_widget(vm)) {
        width: Fill, height: Fit
        flow: Down

        add_keyword_icon_color: (COLOR_FG_ACCEPT_GREEN)
        add_keyword_icon_color_disabled: (COLOR_FG_DISABLED)
        push_test_icon_color: (COLOR_TEXT_ON_ACCENT)
        push_test_icon_color_disabled: (COLOR_FG_DISABLED)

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
                        height: mod.widgets.SETTINGS_BUTTON_HEIGHT,
                        padding: Inset{left: 12, right: 15}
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

            // Disabled while `show_system_notifications_toggle` is off.
            notification_sound_setting := mod.widgets.SettingsItem {
                play_sound_for_all_new_messages_toggle := mod.widgets.RobrixSettingsToggle {
                    active: false,
                    text: "Play a sound for all new messages"
                }
                play_sound_for_all_new_messages_description := mod.widgets.SettingsSectionDescription {
                    body: "" // set dynamically, see `PLAY_SOUND_FOR_ALL_NEW_MESSAGES_DESC`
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
                        width: 246
                    }
                }
                push_notifications_description := mod.widgets.SettingsItemDescription {
                    body: "" // set dynamically, see `get_push_description`
                }
                // Shown while push is set up or failed.
                push_test_row := View {
                    visible: false
                    width: Fill, height: Fit
                    flow: Right,
                    align: Align{y: 0.5}
                    spacing: 5
                    margin: Inset{bottom: 5.5}

                    // Sends a test push, which shows a test notification once it comes back; disabled while push is busy.
                    push_test_button := RobrixIconButton {
                        height: mod.widgets.SETTINGS_BUTTON_HEIGHT,
                        padding: Inset{left: 12, right: 15}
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
                width: Fit
                margin: 0
                text: "Account default rules"
            }
            // Shown while we're saving our changes to the account's notification rules.
            account_rules_spinner := LoadingSpinner {
                width: 13, height: 13
                visible: false
                draw_bg.color: (COLOR_ACTIVE_PRIMARY)
            }
        }
        mod.widgets.SettingsGroupDescription {
            body: "Room-specific notification settings will override these."
        }

        // Disabled until we know the account's notification rules.
        mod.widgets.SettingsCard {
            default_notifications_setting := mod.widgets.SettingsItem {
                mod.widgets.SettingsItemLabel {
                    margin: Inset{top: 8, bottom: 5}
                    text: "Notify me about:"
                }
                View {
                    width: Fill, height: Fit
                    flow: Down,
                    margin: Inset{bottom: 4},
                    spacing: 4,

                    notify_all_messages_radio := mod.widgets.RobrixSettingsRadioButton {
                        text: "All messages"
                    }
                    notify_direct_messages_radio := mod.widgets.RobrixSettingsRadioButton {
                        text: "People (DMs), mentions, and keywords"
                    }
                    notify_mentions_only_radio := mod.widgets.RobrixSettingsRadioButton {
                        text: "Mentions and keywords only"
                    }
                }
            }

            room_mentions_setting := mod.widgets.SettingsItem {
                notify_room_mentions_toggle := mod.widgets.RobrixSettingsToggle {
                    active: true,
                    text: "Notify me about @room mentions"
                }
                notify_room_mentions_description := mod.widgets.SettingsSectionDescription {
                    body: "" // set dynamically, see `NOTIFY_ROOM_MENTIONS_DESC`
                }
            }

            invite_notifications_setting := mod.widgets.SettingsItem {
                notify_invites_toggle := mod.widgets.RobrixSettingsToggle {
                    active: true,
                    text: "Notify me about invites"
                }
                notify_invites_description := mod.widgets.SettingsSectionDescription {
                    body: "" // set dynamically, see `NOTIFY_INVITES_DESC`
                }
            }

            keywords_setting := mod.widgets.SettingsItem {
                notify_keywords_toggle := mod.widgets.RobrixSettingsToggle {
                    active: true,
                    text: "Notify me when someone uses a keyword"
                }
                notify_keywords_description := mod.widgets.SettingsSectionDescription {
                    body: "" // set dynamically, see `NOTIFY_KEYWORDS_DESC`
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


/// Which new messages notify the user by default, in rooms without their own notification setting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotifyFor {
    AllMessages,
    DirectMessagesMentionsAndKeywords,
    MentionsAndKeywordsOnly,
}

impl NotifyFor {
    const ALL: [Self; 3] = [Self::AllMessages, Self::DirectMessagesMentionsAndKeywords, Self::MentionsAndKeywordsOnly];

    /// Returns the default mode this gives one-to-one rooms, or else all other rooms.
    fn get_mode(self, is_one_to_one: IsOneToOne) -> RoomNotificationMode {
        match (self, is_one_to_one) {
            (Self::AllMessages, _) | (Self::DirectMessagesMentionsAndKeywords, IsOneToOne::Yes) => RoomNotificationMode::AllMessages,
            (Self::DirectMessagesMentionsAndKeywords, IsOneToOne::No) | (Self::MentionsAndKeywordsOnly, _) => RoomNotificationMode::MentionsAndKeywordsOnly,
        }
    }
}

#[derive(Clone, Debug)]
struct AccountNotificationRules {
    /// Which of our choices the default notification modes match, if any.
    notify_for: Option<NotifyFor>,
    notify_room_mentions: bool,
    notify_invites: bool,
    notify_keywords: bool,
    /// Newest first, like the server lists them.
    keywords: IndexSet<String>,
}

impl AccountNotificationRules {
    /// Makes the given change to these rules, the same way the server makes it.
    fn apply(&mut self, change: &AccountNotificationRulesChange) {
        match change {
            AccountNotificationRulesChange::NotifyFor(notify_for) => self.notify_for = Some(*notify_for),
            AccountNotificationRulesChange::NotifyRoomMentions(is_enabled) => self.notify_room_mentions = *is_enabled,
            AccountNotificationRulesChange::NotifyInvites(is_enabled) => self.notify_invites = *is_enabled,
            AccountNotificationRulesChange::NotifyKeywords(is_enabled) => self.notify_keywords = *is_enabled,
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
    NotifyFor(NotifyFor),
    NotifyRoomMentions(bool),
    NotifyInvites(bool),
    NotifyKeywords(bool),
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
    #[live] push_test_icon_color: Vec4f,
    #[live] push_test_icon_color_disabled: Vec4f,
    /// The account's notification rules with our changes made, once we know them.
    #[rust] account_rules: Option<AccountNotificationRules>,
    /// Our changes to the account's notification rules, of which we're making the first.
    #[rust] account_rules_changes: VecDeque<AccountNotificationRulesChange>,
    /// The state of the push test as we last showed it.
    #[rust] last_push_test: PushTest,
    /// Runs while we say that a test push was sent.
    #[rust] push_test_sent_timer: Timer,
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
            set_toggle_enabled(cx, &self.view, ids!(notification_sound_setting), ids!(play_sound_for_all_new_messages_toggle), show, Animate::Yes);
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

        if is_shown
            && let Some(is_enabled) = self.view.check_box(cx, ids!(play_sound_for_all_new_messages_toggle)).changed(actions)
            && is_enabled != app_state.app_prefs.play_sound_for_all_new_messages
        {
            app_state.app_prefs.play_sound_for_all_new_messages = is_enabled;
            update_toggle_description(cx, &self.view, ids!(play_sound_for_all_new_messages_description), is_enabled, PLAY_SOUND_FOR_ALL_NEW_MESSAGES_DESC);
            app_state.app_prefs.on_play_sound_for_all_new_messages_changed(cx);
            enqueue_popup_notification(
                "Updated sounds for new messages.",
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

        if is_shown
            && let Some(index) = self.view.radio_button_set(cx, NOTIFY_FOR_RADIOS).selected(cx, actions)
            && let Some(&notify_for) = NotifyFor::ALL.get(index)
        {
            self.change_account_rules(cx, AccountNotificationRulesChange::NotifyFor(notify_for));
        }

        if is_shown && let Some(is_enabled) = self.view.check_box(cx, ids!(notify_room_mentions_toggle)).changed(actions) {
            self.change_account_rules(cx, AccountNotificationRulesChange::NotifyRoomMentions(is_enabled));
        }

        if is_shown && let Some(is_enabled) = self.view.check_box(cx, ids!(notify_invites_toggle)).changed(actions) {
            self.change_account_rules(cx, AccountNotificationRulesChange::NotifyInvites(is_enabled));
        }

        if is_shown && let Some(is_enabled) = self.view.check_box(cx, ids!(notify_keywords_toggle)).changed(actions) {
            self.change_account_rules(cx, AccountNotificationRulesChange::NotifyKeywords(is_enabled));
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
        self.view.check_box(cx, ids!(play_sound_for_all_new_messages_toggle))
            .set_active(cx, prefs.play_sound_for_all_new_messages, Animate::No);
        self.show_account_rules(cx);
        submit_async_request(MatrixRequest::GetAccountNotificationRules);
    }

    /// Shows the given prefs in the fields that an apply resets, so this is safe to call from `on_after_apply`.
    fn populate_safe(&mut self, cx: &mut Cx, prefs: &AppPreferences) {
        let view = &self.view;
        update_toggle_description(cx, view, ids!(show_notification_content_description), prefs.show_notification_content, SHOW_NOTIFICATION_CONTENT_DESC);
        set_toggle_enabled(cx, view, ids!(notification_content_setting), ids!(show_notification_content_toggle), prefs.show_system_notifications, Animate::No);
        update_toggle_description(cx, view, ids!(play_sound_for_all_new_messages_description), prefs.play_sound_for_all_new_messages, PLAY_SOUND_FOR_ALL_NEW_MESSAGES_DESC);
        set_toggle_enabled(cx, view, ids!(notification_sound_setting), ids!(play_sound_for_all_new_messages_toggle), prefs.show_system_notifications, Animate::No);
        let permission = notifications::get_permission_state(cx);
        Self::update_notifications_status(cx, view, permission, prefs.show_system_notifications);
        let push_status = push::get_push_status(cx);
        self.show_push_status(cx, &push_status, prefs.show_system_notifications);
    }

    /// Says when notifications are shown, which is even while Robrix is closed once new messages are pushed here.
    fn update_system_notifications_description(cx: &mut Cx, view: &View, show_system_notifications: bool, push_status: &PushStatus) {
        let description = ids!(show_system_notifications_description);
        if show_system_notifications && push_status.state == PushState::On {
            view.html(cx, description).set_text(cx, SHOW_SYSTEM_NOTIFICATIONS_DESC_WITH_PUSH);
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
        set_icon_button_enabled(cx, &test_button, !is_busy, self.push_test_icon_color, self.push_test_icon_color_disabled);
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
        // A disabled radio button still takes clicks, so this also undoes those.
        self.show_account_rules(cx);
    }

    /// Shows the account's notification rules, which can only be changed once we know them.
    fn show_account_rules(&mut self, cx: &mut Cx) {
        let rules = self.account_rules.as_ref();
        let is_known = rules.is_some();
        let notify_for = rules.and_then(|rules| rules.notify_for);
        for (radio, choice) in self.view.radio_button_set(cx, NOTIFY_FOR_RADIOS).iter().zip(NotifyFor::ALL) {
            let radio_ref = radio.as_radio_button();
            let is_selected = notify_for == Some(choice);
            // Setting the state a control already has would cut its animation short.
            if radio_ref.active(cx) != is_selected {
                radio_ref.set_active(cx, is_selected, Animate::No);
            }
            radio.set_disabled(cx, !is_known);
        }
        self.view.settings_item(cx, ids!(default_notifications_setting)).set_enabled(cx, is_known);

        // Until we know them, these show the server's defaults.
        for (setting, toggle, description, is_on, descriptions) in [
            (ids!(room_mentions_setting), ids!(notify_room_mentions_toggle), ids!(notify_room_mentions_description), rules.is_none_or(|rules| rules.notify_room_mentions), NOTIFY_ROOM_MENTIONS_DESC),
            (ids!(invite_notifications_setting), ids!(notify_invites_toggle), ids!(notify_invites_description), rules.is_none_or(|rules| rules.notify_invites), NOTIFY_INVITES_DESC),
            (ids!(keywords_setting), ids!(notify_keywords_toggle), ids!(notify_keywords_description), rules.is_none_or(|rules| rules.notify_keywords), NOTIFY_KEYWORDS_DESC),
        ] {
            let toggle_ref = self.view.check_box(cx, toggle);
            if toggle_ref.active(cx) != is_on {
                toggle_ref.set_active(cx, is_on, Animate::No);
            }
            set_toggle_enabled(cx, &self.view, setting, toggle, is_known, Animate::No);
            update_toggle_description(cx, &self.view, description, is_on, descriptions);
        }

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
        // Only keywords' own rules store whether keywords notify, so we remember it while there are none.
        let mut notify_keywords = true;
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
            let (client, notification_settings, _) = match &mut session_settings {
                Some(session_settings) => session_settings,
                None => {
                    // This marks the session as seen, so only a later session makes `changed()` drop these settings.
                    let client = match &*session_state.borrow_and_update() {
                        SessionState::Ready(client) => client.clone(),
                        _ => continue,
                    };
                    let notification_settings = client.notification_settings().await;
                    let rules_changes = notification_settings.subscribe_to_changes();
                    notify_keywords = true;
                    has_account_rules = match client.account().account_data::<PushRulesEventContent>().await {
                        Ok(push_rules) => push_rules.is_some(),
                        Err(error) => {
                            error!("Failed to load the account's notification rules: {error}");
                            enqueue_popup_notification(
                                format!("Failed to load your notification rules: {error}"),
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
                    Cx::post_action(AccountNotificationRulesAction::Fetched(get_account_notification_rules(notification_settings, &mut notify_keywords).await));
                }
                continue;
            };
            let result = match &change {
                AccountNotificationRulesChange::NotifyFor(notify_for) => {
                    let mut result = Ok(());
                    for (is_encrypted, is_one_to_one) in ROOM_KINDS {
                        result = notification_settings.set_default_room_notification_mode(is_encrypted, is_one_to_one, notify_for.get_mode(is_one_to_one)).await;
                        if result.is_err() { break }
                    }
                    result
                }
                // The SDK switches the older rule along with this newer one, which some servers lack.
                AccountNotificationRulesChange::NotifyRoomMentions(is_enabled) => {
                    match notification_settings.set_push_rule_enabled(RuleKind::Override, PredefinedOverrideRuleId::IsRoomMention, *is_enabled).await {
                        Err(error) if error.is_rule_not_found() => notification_settings.set_push_rule_enabled(RuleKind::Override, LEGACY_ROOM_MENTION_RULE, *is_enabled).await,
                        result => result,
                    }
                }
                AccountNotificationRulesChange::NotifyInvites(is_enabled) => {
                    notification_settings.set_push_rule_enabled(RuleKind::Override, PredefinedOverrideRuleId::InviteForMe, *is_enabled).await
                }
                AccountNotificationRulesChange::NotifyKeywords(is_enabled) => {
                    notify_keywords = *is_enabled;
                    set_keyword_rules_enabled(notification_settings, None, *is_enabled).await
                }
                AccountNotificationRulesChange::AddKeyword(keyword) => async {
                    notification_settings.add_keyword(keyword.clone()).await?;
                    highlight_keyword(client, notification_settings, keyword).await?;
                    // A keyword's rule starts out on, so we turn it off while keywords don't notify.
                    if !notify_keywords {
                        set_keyword_rules_enabled(notification_settings, Some(keyword.as_str()), false).await?;
                    }
                    Ok::<_, NotificationSettingsError>(())
                }.await,
                AccountNotificationRulesChange::RemoveKeyword(keyword) => notification_settings.remove_keyword(keyword).await,
            };
            let (past_verb, verb, what): (_, _, Cow<str>) = match &change {
                AccountNotificationRulesChange::NotifyFor(_) => ("Updated", "update", "which messages notify you".into()),
                AccountNotificationRulesChange::NotifyRoomMentions(_) => ("Updated", "update", "notifications for @room mentions".into()),
                AccountNotificationRulesChange::NotifyInvites(_) => ("Updated", "update", "notifications for invites".into()),
                AccountNotificationRulesChange::NotifyKeywords(_) => ("Updated", "update", "notifications for keywords".into()),
                AccountNotificationRulesChange::AddKeyword(keyword) => ("Added", "add", format!("the keyword \"{keyword}\"").into()),
                AccountNotificationRulesChange::RemoveKeyword(keyword) => ("Removed", "remove", format!("the keyword \"{keyword}\"").into()),
            };
            match result {
                Ok(()) => enqueue_popup_notification(
                    format!("{past_verb} {what}."),
                    PopupKind::Success,
                    Some(3.0),
                ),
                Err(error) => {
                    error!("Failed to {verb} {what}: {error}");
                    enqueue_popup_notification(
                        format!("Failed to {verb} {what}: {error}"),
                        PopupKind::Error,
                        Some(5.0),
                    );
                }
            }
            Cx::post_action(AccountNotificationRulesAction::Changed(get_account_notification_rules(notification_settings, &mut notify_keywords).await));
        }
    });
    sender
}

/// Returns the account's notification rules, as the given settings see them.
///
/// The account can't store whether keywords notify without any keywords, so `notify_keywords` keeps that for us.
async fn get_account_notification_rules(notification_settings: &matrix_sdk::notification_settings::NotificationSettings, notify_keywords: &mut bool) -> AccountNotificationRules {
    let mut modes = Vec::with_capacity(ROOM_KINDS.len());
    for (is_encrypted, is_one_to_one) in ROOM_KINDS {
        modes.push((is_one_to_one, notification_settings.get_default_room_notification_mode(is_encrypted, is_one_to_one).await));
    }
    let ruleset = notification_settings.ruleset().await;
    // Every content rule that isn't one of the server's defaults is a keyword.
    let keyword_rules: Vec<_> = ruleset.content.iter().filter(|rule| !rule.default).collect();
    if !keyword_rules.is_empty() {
        *notify_keywords = keyword_rules.iter().any(|rule| rule.enabled);
    }
    AccountNotificationRules {
        notify_for: NotifyFor::ALL.into_iter().find(|notify_for| modes.iter().all(|&(is_one_to_one, mode)| notify_for.get_mode(is_one_to_one) == mode)),
        // A server may lack any of these rules, which counts as off.
        notify_room_mentions: notification_settings.is_push_rule_enabled(RuleKind::Override, PredefinedOverrideRuleId::IsRoomMention).await.unwrap_or(false)
            || notification_settings.is_push_rule_enabled(RuleKind::Override, LEGACY_ROOM_MENTION_RULE).await.unwrap_or(false),
        notify_invites: notification_settings.is_push_rule_enabled(RuleKind::Override, PredefinedOverrideRuleId::InviteForMe).await.unwrap_or(false),
        notify_keywords: *notify_keywords,
        keywords: keyword_rules.iter().map(|rule| rule.pattern.clone()).collect(),
    }
}

/// Makes the rules of the given keyword highlight the messages they apply to, as a mention's rule does.
///
/// The SDK makes a keyword's rule only notify with a sound.
async fn highlight_keyword(client: &Client, notification_settings: &matrix_sdk::notification_settings::NotificationSettings, keyword: &str) -> Result<(), NotificationSettingsError> {
    let ruleset = notification_settings.ruleset().await;
    for rule in ruleset.content.iter().filter(|rule| !rule.default && rule.pattern == keyword && !rule.actions.iter().any(Action::is_highlight)) {
        let actions = vec![
            Action::Notify,
            Action::SetTweak(Tweak::Sound(SoundTweakValue::Default)),
            Action::SetTweak(Tweak::Highlight(HighlightTweakValue::Yes)),
        ];
        let request = set_pushrule_actions::v3::Request::new(RuleKind::Content, rule.rule_id.clone(), actions);
        client.send(request).with_request_config(RequestConfig::short_retry()).await.map_err(|error| {
            error!("Failed to make the rule for keyword \"{keyword}\" highlight messages: {error}");
            NotificationSettingsError::UnableToUpdatePushRule
        })?;
    }
    Ok(())
}

/// Turns the rules of the given keyword on or off, or of every keyword if it's `None`.
async fn set_keyword_rules_enabled(notification_settings: &matrix_sdk::notification_settings::NotificationSettings, keyword: Option<&str>, is_enabled: bool) -> Result<(), NotificationSettingsError> {
    let ruleset = notification_settings.ruleset().await;
    for rule in ruleset.content.iter().filter(|rule| !rule.default && rule.enabled != is_enabled && keyword.is_none_or(|keyword| rule.pattern == keyword)) {
        notification_settings.set_push_rule_enabled(RuleKind::Content, &rule.rule_id, is_enabled).await?;
    }
    Ok(())
}
