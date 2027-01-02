use std::cell::RefCell;

use makepad_widgets::{text::selection::Cursor, *};
use matrix_sdk::encryption::{identities::Device, recovery::RecoveryState, VerificationState};
use url::Url;

use crate::{app::ConfirmDeleteAction, home::navigation_tab_bar::get_own_profile, logout::{delete_account_modal::DeleteAccountModalAction, logout_confirm_modal::{LogoutAction, LogoutConfirmModalAction}}, profile::{user_profile::UserProfile, user_profile_cache::UserProfilesUpdated}, settings::{PopulateMode, encryption_settings::VerifyWithRecoveryKeyAction, is_settings_screen_shown}, shared::{avatar::{AvatarState, TextAvatarBgColor, AvatarWidgetExt}, confirmation_modal::ConfirmationModalContent, file_upload_modal::{PendingUpload, handle_picked_file, handle_picker_launch_errors, validate_avatar_image}, popup_list::{PopupKind, enqueue_popup_notification}}, sliding_sync::{get_client, submit_async_request, AccountDataAction, MatrixRequest, RecoveryAction}, utils, verification::VerificationStateAction};

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*


    // The Account category of the settings screen.
    mod.widgets.AccountSettings = #(AccountSettings::register_widget(vm)) {
        width: Fill, height: Fit
        flow: Down

        // Hidden until we know whether this device is verified.
        device_verification_setting := mod.widgets.SettingsItem {
            visible: false
            padding: Inset{left: 0, right: 0, top: 10, bottom: 2}

            verification_banner_verified := RoundedView {
                visible: false
                width: Fill {max: 450},
                height: Fit
                flow: Right
                align: Align {y: 0.5}
                padding: Inset{top: 10, bottom: 9, left: 12, right: 12}
                show_bg: true
                draw_bg +: {
                    color: (COLOR_BG_ACCEPT_GREEN)
                    border_color: (COLOR_FG_ACCEPT_GREEN)
                    border_size: 1.0
                    border_radius: 4.0
                }
                Label {
                    width: Fill, height: Fit
                    flow: Flow.Right{wrap: true}
                    draw_text +: {
                        color: (COLOR_FG_ACCEPT_GREEN),
                        text_style: theme.font_bold { font_size: 11.5 },
                    }
                    text: "This device is verified and can access encrypted messages."
                }
            }

            verification_banner_unverified := RoundedView {
                visible: false
                width: Fill {max: 478},
                height: Fit
                flow: Down,
                align: Align {y: 0.5}
                spacing: 0,
                padding: Inset{top: 10, bottom: 13, left: 12, right: 12}
                show_bg: true
                draw_bg +: {
                    color: (COLOR_BG_DANGER_RED)
                    border_color: (COLOR_FG_DANGER_RED)
                    border_size: 1.0
                    border_radius: 4.0
                }
                Label {
                    width: Fill, height: Fit
                    flow: Flow.Right{wrap: true}
                    draw_text +: {
                        color: (COLOR_FG_DANGER_RED),
                        text_style: theme.font_bold { font_size: 11.5 },
                    }
                    text: "This device is not verified and can't view encrypted messages."
                }

                View {
                    width: Fill, height: Fit
                    flow: Flow.Right{wrap: true}
                    margin: Inset{top: 10, left: 5, bottom: 4}
                    spacing: 10
                    wrap_spacing: 10

                    verify_with_device_button := RobrixIconButton {
                        min_height: mod.widgets.SETTINGS_BUTTON_HEIGHT,
                        padding: Inset{top: 10, bottom: 10, left: 12, right: 15}
                        margin: 0
                        draw_icon.svg: (VERIFICATION_YES)
                        icon_walk: Walk{width: 16, height: 16}
                        text: "Verify with another device"
                    }

                    // Hidden if the account doesn't have a recovery key.
                    verify_with_recovery_key_button := RobrixIconButton {
                        min_height: mod.widgets.SETTINGS_BUTTON_HEIGHT,
                        padding: Inset{top: 10, bottom: 10, left: 12, right: 15}
                        margin: 0
                        draw_icon.svg: (ICON_KEY)
                        icon_walk: Walk{width: 16, height: 16}
                        text: "Verify with recovery key"
                    }
                }

                Label {
                    width: Fill, height: Fit
                    flow: Flow.Right{wrap: true}
                    margin: Inset { top: 4, bottom: 1}
                    draw_text +: {
                        color: (MESSAGE_TEXT_COLOR),
                        text_style: theme.font_regular { font_size: 11.5 },
                    }
                    text: "Or verify it from another client using this info:"
                }

                // Filled in from Rust with the session name + device ID.
                unverified_device_info_label := Label {
                    width: Fill, height: Fit
                    padding: Inset{left: 8}
                    flow: Flow.Right{wrap: true}
                    draw_text +: {
                        color: (MESSAGE_TEXT_COLOR),
                        text_style: theme.font_regular { font_size: 11.5 },
                    }
                    text: ""
                }
            }
        }

        mod.widgets.SettingsGroupTitle { text: "Your Profile" }
        mod.widgets.SettingsCard {
            avatar_setting := mod.widgets.SettingsItem {
                mod.widgets.SettingsItemLabel {
                    margin: Inset{top: 8}
                    text: "Avatar"
                }

                View {
                    width: Fill, height: Fit
                    // `row_align` (not `align.y`) is what centers the buttons beside the avatar.
                    flow: Flow.Right{wrap: true, row_align: RowAlign.Center},
                    // Between the avatar and its buttons, but not before the buttons when they wrap below it.
                    spacing: 20,

                    our_own_avatar := Avatar {
                        width: "min(100px, 74vw)",
                        height: "min(100px, 74vw)",
                        margin: Inset{top: 10, bottom: 10},
                        text_view +: {
                            text +: {
                                draw_text +: {
                                    text_style: theme.font_regular { font_size: 35.0 }
                                }
                            }
                        }
                    }

                    View {
                        width: Fit, height: Fit
                        flow: Down,
                        align: Align{y: 0.5}
                        padding: Inset{right: 10}
                        spacing: 10
                        margin: Inset{top: 10, bottom: 10}

                        View {
                            width: Fit, height: Fit
                            flow: Right,
                            align: Align{y: 0.5}
                            spacing: 10

                            upload_avatar_button := RobrixIconButton {
                                // Narrow windows leave less than 140 for it and its spinner.
                                width: "min(140px, 76vw - 36px)",
                                min_height: mod.widgets.SETTINGS_BUTTON_HEIGHT,
                                padding: Inset{top: 10, bottom: 10, left: 12, right: 15}
                                margin: 0,
                                draw_icon.svg: (ICON_UPLOAD)
                                icon_walk: Walk{width: 16, height: 16}
                                text: "Upload Avatar"
                            }

                            upload_avatar_spinner := LoadingSpinner {
                                width: 16, height: 16
                                visible: false
                                draw_bg.color: (COLOR_ACTIVE_PRIMARY)
                            }
                        }

                        View {
                            width: Fit, height: Fit
                            flow: Right,
                            align: Align{y: 0.5}
                            spacing: 10

                            delete_avatar_button := RobrixNegativeIconButton {
                                // Narrow windows leave less than 140 for it and its spinner.
                                width: "min(140px, 76vw - 36px)",
                                min_height: mod.widgets.SETTINGS_BUTTON_HEIGHT,
                                padding: Inset{top: 10, bottom: 10, left: 12, right: 15}
                                margin: 0,
                                draw_icon.svg: (ICON_TRASH)
                                icon_walk: Walk{ width: 16, height: 16 }
                                text: "Delete Avatar"
                            }

                            delete_avatar_spinner := LoadingSpinner {
                                width: 16, height: 16
                                visible: false
                                draw_bg.color: (COLOR_ACTIVE_PRIMARY)
                            }
                        }
                    }
                }
            }

            display_name_setting := mod.widgets.SettingsItem {
                mod.widgets.SettingsItemLabel {
                    margin: Inset{top: 8, bottom: 6}
                    text: "Display name"
                }

                display_name_input := RobrixTextInput {
                    margin: Inset{top: 3, right: 5, bottom: 8},
                    width: Fill { max: 226}, // to match the button width
                    height: Fit
                    empty_text: "Add a display name..."
                }

                View {
                    width: Fill, height: Fit
                    flow: Flow.Right{wrap: true},
                    align: Align{y: 0.5},
                    margin: Inset{bottom: 4}
                    spacing: 15,
                    wrap_spacing: 10

                    // These buttons start disabled; Rust code enables them when the user
                    // changes the `display_name_input` text, and swaps their styles to
                    // RobrixNeutralIconButton / RobrixPositiveIconButton.
                    cancel_display_name_button := RobrixNeutralIconButton {
                        enabled: false,
                        min_height: mod.widgets.SETTINGS_BUTTON_HEIGHT,
                        padding: 10,
                        draw_icon.svg: (ICON_FORBIDDEN)
                        icon_walk: Walk{width: 16, height: 16, margin: 0}
                        text: "Cancel"
                    }

                    accept_display_name_button := RobrixPositiveIconButton {
                        enabled: false,
                        min_height: mod.widgets.SETTINGS_BUTTON_HEIGHT,
                        padding: 10,
                        draw_icon.svg: (ICON_CHECKMARK)
                        icon_walk: Walk{width: 16, height: 16, margin: 0}
                        text: "Save Name"
                    }

                    save_name_spinner := LoadingSpinner {
                        width: 16, height: 16
                        margin: Inset{left: 5, top: 13} // vertically center with buttons
                        visible: false
                        draw_bg.color: (COLOR_ACTIVE_PRIMARY)
                    }
                }
            }

            user_id_setting := mod.widgets.SettingsItem {
                mod.widgets.SettingsItemLabel {
                    margin: Inset{top: 8, bottom: 6}
                    text: "User ID"
                }

                View {
                    width: Fill, height: Fit
                    flow: Right,
                    margin: Inset{bottom: 4}
                    spacing: 10

                    copy_user_id_button := RobrixNeutralIconButton {
                        enable_long_press: true,
                        padding: 12,
                        spacing: 0,
                        draw_icon.svg: (ICON_COPY)
                        icon_walk: Walk{width: 16, height: 16, margin: Inset{right: -2} }
                    }

                    user_id := Label {
                        width: Fill, height: Fit
                        flow: Flow.Right{wrap: true},
                        // The right makes up for the label's padding, which would make the text wider
                        // than this row and cut off long lines.
                        margin: Inset{top: 9, right: 3}
                        draw_text +: {
                            color: (MESSAGE_TEXT_COLOR),
                            text_style: MESSAGE_TEXT_STYLE { font_size: 11.5 },
                        }
                        text: "You are not logged in."
                    }
                }
            }
        }

        mod.widgets.SettingsGroupTitle { text: "Account management" }
        mod.widgets.SettingsCard {
            account_actions_setting := mod.widgets.SettingsItem {
                padding: Inset{left: 16.5, right: 16.5, top: 11.5, bottom: 11.5}
                View {
                    width: Fill, height: Fit
                    flow: Flow.Right{wrap: true},
                    align: Align{y: 0.5},
                    margin: Inset{top: 5, bottom: 5}
                    spacing: 15,
                    wrap_spacing: 10

                    manage_account_button := RobrixIconButton {
                        min_height: mod.widgets.SETTINGS_BUTTON_HEIGHT,
                        padding: Inset{top: 10, bottom: 10, left: 12, right: 15}
                        draw_icon.svg: (ICON_EXTERNAL_LINK)
                        icon_walk: Walk{width: 16, height: 16}
                        text: "Manage Account"
                    }

                    logout_button := RobrixNegativeIconButton {
                        min_height: mod.widgets.SETTINGS_BUTTON_HEIGHT,
                        padding: Inset{top: 10, bottom: 10, left: 12, right: 15}
                        draw_icon.svg: (ICON_LOGOUT)
                        icon_walk: Walk{ width: 16, height: 16, margin: Inset{right: -2} }
                        text: "Log out"
                    }

                    delete_account_button := RobrixNegativeIconButton {
                        min_height: mod.widgets.SETTINGS_BUTTON_HEIGHT,
                        padding: Inset{top: 10, bottom: 10, left: 12, right: 15}
                        draw_icon.svg: (ICON_TRASH)
                        icon_walk: Walk{ width: 16, height: 16, margin: Inset{right: -2} }
                        text: "Delete Account"
                    }
                }
            }
        }
    }
}

/// Whether the homeserver has a web page for managing the current account.
#[derive(Clone, Debug, Default)]
pub enum AccountManagementUrl {
    /// Not looked up yet, or the last lookup failed.
    #[default]
    Unknown,
    /// A lookup is pending, and we should open the URL when it's fetched.
    OpenWhenKnown,
    /// The homeserver doesn't have an account management page.
    Unavailable,
    /// The URL of the homeserver's account management page is known.
    Known(Url),
}

/// The colors that an account settings button shows while it's enabled.
enum EnabledColors {
    Primary,
    Accept,
    Danger,
}

/// The view containing all user account-related settings.
#[derive(Script, Widget)]
pub struct AccountSettings {
    #[deref] view: View,

    #[rust] own_profile: Option<UserProfile>,
    #[rust(VerificationState::Unknown)] verification_state: VerificationState,
    #[rust(RecoveryState::Unknown)] recovery_state: RecoveryState,
    #[rust] own_device: Option<Device>,
    #[rust] account_management_url: AccountManagementUrl,
}

impl ScriptHook for AccountSettings {
    fn on_after_apply(
        &mut self,
        vm: &mut ScriptVm,
        apply: &Apply,
        _scope: &mut Scope,
        _value: ScriptValue,
    ) {
        // After apply, the DSL fields will be reset to their defaults,
        // so we need to re-populate everything.
        if let Some(client) = get_client() {
            self.verification_state = client.encryption().verification_state().get();
        }
        if self.own_device.is_none() {
            submit_async_request(MatrixRequest::GetOwnDevice);
        }
        let cx = vm.cx_mut();
        self.update_verification_banner(cx);

        // Restore user_id inline so the DSL placeholder never flashes.
        // Anything that goes through `cx.with_vm` (button colors, avatar)
        // can't run here, so it's handled later in `restore_after_reapply`.
        if !apply.is_script_reapply() {
            return;
        }
        let Some(own_profile) = self.own_profile.as_ref() else {
            return;
        };
        let cached_user_id = own_profile.user_id.as_str().to_owned();
        self.view
            .label(cx, ids!(user_id))
            .set_text(cx, &cached_user_id);
    }
}

impl Widget for AccountSettings {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        self.widget_match_event(cx, event, scope);
        self.view.handle_event(cx, event, scope);
        // Handle hovers/long-presses over the copy button, which can only happen on these events.
        if !matches!(event, Event::MouseMove(_) | Event::MouseLeave(_) | Event::LongPress(_))
            || !is_settings_screen_shown(scope)
        {
            return;
        }
        let copy_user_id_button = self.view.button(cx, ids!(copy_user_id_button));
        let copy_user_id_button_area = copy_user_id_button.area();
        match event.hits(cx, copy_user_id_button_area) {
            hit @ (Hit::FingerHoverIn(_) | Hit::FingerLongPress(_)) => {
                if let Hit::FingerLongPress(_) = hit {
                    utils::long_press_feedback(cx);
                }
                cx.widget_action(
                    copy_user_id_button.widget_uid(), 
                    TooltipAction::HoverIn {
                        text: "Copy User ID".to_string(),
                        widget_rect: copy_user_id_button_area.rect(cx),
                        options: CalloutTooltipOptions {
                            position: TooltipPosition::Top,
                            ..Default::default()
                        },
                    },
                );
            }
            Hit::FingerHoverOut(_) => {
                cx.widget_action(
                    copy_user_id_button.widget_uid(), 
                    TooltipAction::HoverOut,
                );
            }
            _ => {}
        }
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        self.view.draw_walk(cx, scope, walk)
    }
}

impl WidgetMatchEvent for AccountSettings {
    fn handle_actions(&mut self, cx: &mut Cx, actions: &Actions, scope: &mut Scope) {
        for action in actions {
            if let Some(VerificationStateAction::Update(state)) = action.downcast_ref() {
                self.verification_state = *state;
                self.update_verification_banner(cx);
                continue;
            }
            if let Some(RecoveryAction::StateChanged(state)) = action.downcast_ref() {
                self.recovery_state = *state;
                self.update_verification_banner(cx);
                continue;
            }

            // Clear account-specific data upon logout.
            if let Some(LogoutAction::ClearAppState { .. }) = action.downcast_ref() {
                self.own_profile = None;
                self.own_device = None;
                self.verification_state = VerificationState::Unknown;
                self.recovery_state = RecoveryState::Unknown;
                self.account_management_url = AccountManagementUrl::Unknown;
                self.view.widget(cx, ids!(upload_avatar_spinner)).set_visible(cx, false);
                self.view.widget(cx, ids!(delete_avatar_spinner)).set_visible(cx, false);
                self.view.widget(cx, ids!(save_name_spinner)).set_visible(cx, false);
                let display_name_input = self.view.text_input(cx, ids!(display_name_input));
                display_name_input.set_is_read_only(cx, false);
                display_name_input.set_disabled(cx, false);
                self.update_verification_banner(cx);
                continue;
            }

            // Fill in our account info as soon as our own profile arrives.
            if self.own_profile.is_none()
                && is_settings_screen_shown(scope)
                && action.downcast_ref::<UserProfilesUpdated>().is_some()
            {
                if let Some(own_profile) = get_own_profile(cx) {
                    self.populate(cx, Some(own_profile));
                }
                continue;
            }

            // Handle LogoutAction::InProgress to update button state
            if let Some(LogoutAction::InProgress(is_in_progress)) = action.downcast_ref() {
                let logout_button = self.view.button(cx, ids!(logout_button));
                logout_button.set_text(cx, if *is_in_progress { "Logging out..." } else { "Log out" });
                logout_button.set_enabled(cx, !*is_in_progress);
                logout_button.reset_hover(cx);
                continue;
            }

            // Handle account data changes.
            // Note: the NavigationTabBar handles removing stale data from the user_profile_cache,
            // so here, we only need to update this widget's local profile info.
            match action.downcast_ref() {
                Some(AccountDataAction::AvatarChanged(new_avatar_url)) => {
                    self.view.widget(cx, ids!(upload_avatar_spinner)).set_visible(cx, false);
                    self.view.widget(cx, ids!(delete_avatar_spinner)).set_visible(cx, false);
                    // Update our cached profile with the new avatar URL
                    if let Some(profile) = self.own_profile.as_mut() {
                        profile.avatar_state = AvatarState::Known(new_avatar_url.clone());
                        self.populate_avatar_views(cx);
                        enqueue_popup_notification(
                            format!("Successfully {} avatar.", if new_avatar_url.is_some() { "updated" } else { "deleted" }),
                            PopupKind::Success,
                            Some(4.0),
                        );
                    }
                    continue;
                }
                Some(AccountDataAction::AvatarChangeFailed(err_msg)) => {
                    self.view.widget(cx, ids!(upload_avatar_spinner)).set_visible(cx, false);
                    self.view.widget(cx, ids!(delete_avatar_spinner)).set_visible(cx, false);
                    // Re-enable the avatar buttons so user can try again
                    Self::enable_upload_avatar_button(cx, true, &self.view.button(cx, ids!(upload_avatar_button)));
                    Self::enable_delete_avatar_button(
                        cx,
                        self.own_profile.as_ref().is_some_and(|p| p.avatar_state.has_avatar()),
                        &self.view.button(cx, ids!(delete_avatar_button))
                    );
                    enqueue_popup_notification(
                        err_msg.clone(),
                        PopupKind::Error,
                        Some(5.0),
                    );
                    continue;
                }
                Some(AccountDataAction::DisplayNameChanged(new_name)) => {
                    self.view.widget(cx, ids!(save_name_spinner)).set_visible(cx, false);
                    // Update our cached profile with the new display name
                    if let Some(profile) = self.own_profile.as_mut() {
                        profile.username = new_name.clone();
                    }
                    // Update the display name text input and disable buttons
                    let (text, len) = new_name.as_deref().map(|s| (s, s.len())).unwrap_or_default();
                    let display_name_input = self.view.text_input(cx, ids!(display_name_input));
                    display_name_input.set_text(cx, text);
                    display_name_input.set_cursor(cx, Cursor { index: len, prefer_next_row: false }, false);
                    display_name_input.set_is_read_only(cx, false);
                    display_name_input.set_disabled(cx, false);
                    Self::enable_display_name_buttons(
                        cx,
                        false,
                        &self.view.button(cx, ids!(accept_display_name_button)),
                        &self.view.button(cx, ids!(cancel_display_name_button)),
                    );
                    // The result popup is enqueued by the worker task, so we only restore the UI here.
                    continue;
                }
                Some(AccountDataAction::DisplayNameChangeFailed(_)) => {
                    self.view.widget(cx, ids!(save_name_spinner)).set_visible(cx, false);
                    // Re-enable the buttons and text input so that the user can try again
                    let display_name_input = self.view.text_input(cx, ids!(display_name_input));
                    display_name_input.set_is_read_only(cx, false);
                    display_name_input.set_disabled(cx, false);
                    Self::enable_display_name_buttons(
                        cx,
                        true,
                        &self.view.button(cx, ids!(accept_display_name_button)),
                        &self.view.button(cx, ids!(cancel_display_name_button)),
                    );
                    // The error popup is enqueued by the worker task, so we only restore the UI here.
                    continue;
                }
                Some(AccountDataAction::OwnDeviceFetched(device)) => {
                    self.own_device = device.as_deref().cloned();
                    self.update_verification_banner(cx);
                    continue;
                }
                Some(AccountDataAction::AccountManagementUrlFetched(url)) => {
                    let was_waiting = matches!(
                        self.account_management_url,
                        AccountManagementUrl::OpenWhenKnown,
                    );
                    self.account_management_url = url.clone();
                    if was_waiting {
                        match url {
                            AccountManagementUrl::Known(url) => utils::open_url(url.as_str()),
                            AccountManagementUrl::Unavailable => Self::notify_no_account_page(),
                            _ => enqueue_popup_notification(
                                "Couldn't reach your homeserver to open the account management page.",
                                PopupKind::Warning,
                                Some(7.0),
                            ),
                        }
                    }
                    continue;
                }
                _ => {}
            }

            match action.downcast_ref() {
                Some(AccountSettingsAction::AvatarDeleteStarted) => {
                    self.view.widget(cx, ids!(delete_avatar_spinner)).set_visible(cx, true);
                    Self::enable_upload_avatar_button(cx, false, &self.view.button(cx, ids!(upload_avatar_button)));
                    Self::enable_delete_avatar_button(cx, false, &self.view.button(cx, ids!(delete_avatar_button)));
                    continue;
                }
                Some(AccountSettingsAction::AvatarUploadStarted) => {
                    self.view.widget(cx, ids!(upload_avatar_spinner)).set_visible(cx, true);
                    Self::enable_upload_avatar_button(cx, false, &self.view.button(cx, ids!(upload_avatar_button)));
                    Self::enable_delete_avatar_button(cx, false, &self.view.button(cx, ids!(delete_avatar_button)));
                    continue;
                }
                _ => {}
            }
        }

        // Handle clicks and edits, which can only happen while the settings screen is shown.
        if !is_settings_screen_shown(scope) {
            return;
        }

        if self.view.button(cx, ids!(verify_with_device_button)).clicked(actions) {
            submit_async_request(MatrixRequest::RequestSelfVerification);
        }
        if self.view.button(cx, ids!(verify_with_recovery_key_button)).clicked(actions) {
            cx.action(VerifyWithRecoveryKeyAction { is_only_option: false });
        }

        if self.view.button(cx, ids!(manage_account_button)).clicked(actions) {
            match &self.account_management_url {
                AccountManagementUrl::Known(url) => utils::open_url(url.as_str()),
                AccountManagementUrl::Unavailable => Self::notify_no_account_page(),
                // Already waiting on a lookup, so let that one finish.
                AccountManagementUrl::OpenWhenKnown => {}
                // If we don't know the URL, fetch it and open it once we get the result.
                AccountManagementUrl::Unknown => {
                    self.account_management_url = AccountManagementUrl::OpenWhenKnown;
                    submit_async_request(MatrixRequest::GetAccountManagementUrl);
                }
            }
        }

        if self.view.button(cx, ids!(logout_button)).clicked(actions) {
            cx.action(LogoutConfirmModalAction::Open);
        }

        if self.view.button(cx, ids!(delete_account_button)).clicked(actions) {
            cx.action(DeleteAccountModalAction::Open);
        }

        let Some(own_profile) = &self.own_profile else { return };

        let accept_display_name_button = self.view.button(cx, ids!(accept_display_name_button));
        let cancel_display_name_button = self.view.button(cx, ids!(cancel_display_name_button));
        let display_name_input = self.view.text_input(cx, ids!(display_name_input));
        let delete_avatar_button = self.view.button(cx, ids!(delete_avatar_button));
        let upload_avatar_button = self.view.button(cx, ids!(upload_avatar_button));

        if upload_avatar_button.clicked(actions) {
            // Don't disable the buttons yet; wait for the user to confirm the
            // picked image in the upload modal, which then posts the `AvatarUploadStarted` action.
            handle_picker_launch_errors(
                robius_file_picker::FileDialog::new()
                    .add_filter("Images", utils::AVATAR_IMAGE_EXTENSIONS)
                    .set_media_representation(robius_file_picker::MediaRepresentation::Compatible)
                    .pick_image(|result| handle_picked_file(result, |file_data| validate_avatar_image(file_data).map(PendingUpload::Avatar)))
            );
        }

        if delete_avatar_button.clicked(actions) {
            // Don't immediately disable the buttons. Instead, wait for the user to confirm
            // in the confirmation modal, and then disable the buttons upon handling `AvatarDeleteStarted`.
            let content = ConfirmationModalContent {
                title_text: "Delete Avatar".into(),
                body_text: "Are you sure you want to delete your avatar?".into(),
                accept_button_text: Some("Delete".into()),
                on_accept_clicked: Some(Box::new(|cx| {
                    submit_async_request(MatrixRequest::SetAvatar { avatar_url: None });
                    cx.action(AccountSettingsAction::AvatarDeleteStarted);
                    enqueue_popup_notification(
                        "Deleting your avatar...",
                        PopupKind::Info,
                        Some(5.0),
                    );
                })),
                ..Default::default()
            };
            cx.action(ConfirmDeleteAction::Show(RefCell::new(Some(content))));
        }

        // Enable the name change buttons if the user modified the display name to be different.
        if let Some(new_name) = display_name_input.changed(actions) {
            let trimmed = new_name.trim();
            let current_name = own_profile.username.as_deref().unwrap_or("");
            let enable = trimmed != current_name;
            Self::enable_display_name_buttons(cx, enable, &accept_display_name_button, &cancel_display_name_button);
        }

        if cancel_display_name_button.clicked(actions) {
            // Reset the display name input and disable the name change buttons.
            let new_text = own_profile.username.as_deref().unwrap_or("");
            display_name_input.set_text(cx, new_text);
            display_name_input.set_cursor(cx, Cursor { index: new_text.len(), prefer_next_row: false }, false);
            Self::enable_display_name_buttons(cx, false, &accept_display_name_button, &cancel_display_name_button);
        }

        if accept_display_name_button.clicked(actions) {
            let new_display_name = match display_name_input.text().trim() {
                "" => None,
                name => Some(name.to_string()),
            };
            // While the request is in flight, show the loading spinner and disable the buttons & text input
            submit_async_request(MatrixRequest::SetDisplayName { new_display_name });
            self.view.widget(cx, ids!(save_name_spinner)).set_visible(cx, true);
            display_name_input.set_disabled(cx, true);
            display_name_input.set_is_read_only(cx, true);
            Self::enable_display_name_buttons(cx, false, &accept_display_name_button, &cancel_display_name_button);
            enqueue_popup_notification(
                "Uploading new display name...",
                PopupKind::Info,
                Some(5.0),
            );
        }

        if self.view.button(cx, ids!(copy_user_id_button)).clicked(actions) {
            cx.copy_to_clipboard(own_profile.user_id.as_str());
            enqueue_popup_notification(
                "Copied your User ID to the clipboard.",
                PopupKind::Success,
                Some(3.0),
            );
        }
    }
}

impl AccountSettings {
    /// Populate avatar-related views with the user's profile data.
    ///
    /// This does nothing if `self.own_profile` is `None`.
    fn populate_avatar_views(&mut self, cx: &mut Cx) {
        let Some(own_profile) = &self.own_profile else {
            error!("BUG: AccountSettings::populate_avatar_views() called with no profile data.");
            return;
        };

        self.view.avatar(cx, ids!(our_own_avatar)).show_user(
            cx,
            &own_profile.user_id,
            own_profile.avatar_state.uri(),
            own_profile.displayable_name(),
            Some(TextAvatarBgColor::Accent),
        );

        let is_avatar_change_pending = self.view.widget(cx, ids!(upload_avatar_spinner)).visible()
            || self.view.widget(cx, ids!(delete_avatar_spinner)).visible();
        Self::enable_upload_avatar_button(
            cx,
            !is_avatar_change_pending,
            &self.view.button(cx, ids!(upload_avatar_button))
        );
        Self::enable_delete_avatar_button(
            cx,
            !is_avatar_change_pending && own_profile.avatar_state.has_avatar(),
            &self.view.button(cx, ids!(delete_avatar_button))
        );
    }

    /// Populates the account settings within the SettingsScreen.
    /// Pass `Some(new_profile)` to replace the cached profile, or `None`
    /// to use the existing `self.own_profile`.
    ///
    /// Don't call this from `Event::ScriptReapply`, since it unconditionally
    /// `set_text`s `display_name_input`, which would wipe any in-progress edit.
    /// Use [`Self::restore_after_reapply`] for that path.
    pub fn populate(&mut self, cx: &mut Cx, new_profile: Option<UserProfile>) {
        if let Some(new_profile) = new_profile {
            self.own_profile = Some(new_profile);
        }
        self.populate_inner(cx, PopulateMode::Initial);
    }

    /// Restores widget state after `Event::ScriptReapply` reset DSL-bound
    /// fields to their `script_mod!` defaults. See
    /// [`PopulateMode::AfterReapply`] for what's re-applied vs left alone.
    pub fn restore_after_reapply(&mut self, cx: &mut Cx) {
        self.populate_inner(cx, PopulateMode::AfterReapply);
    }

    /// Shared core. The two modes only differ at the text-input writes
    /// and display-name button enable logic. Avatar repaint, hover sweep,
    /// and redraw are the same.
    fn populate_inner(&mut self, cx: &mut Cx, mode: PopulateMode) {
        let Some(own_profile) = self.own_profile.as_ref() else { return };

        let cached_user_id = own_profile.user_id.as_str().to_owned();
        let cached_name = own_profile.username.clone().unwrap_or_default();
        // Cloning here releases the `own_profile` borrow,
        // so the `&mut self` calls below don't conflict.

        // `display_name_input` is user-editable, so the modes diverge:
        //   * Initial: write the cached username + user_id, buttons start disabled.
        //   * AfterReapply: leave the input alone to preserve in-progress edits,
        //     skip user_id (already restored in `on_after_apply`),
        //     and re-derive the button enable state from whether the input still matches
        //     and whether a name save is in flight.
        let modified = match mode {
            PopulateMode::Initial => {
                self.view.label(cx, ids!(user_id))
                    .set_text(cx, &cached_user_id);
                self.view.text_input(cx, ids!(display_name_input))
                    .set_text(cx, &cached_name);
                false
            }
            PopulateMode::AfterReapply => {
                !self.view.widget(cx, ids!(save_name_spinner)).visible()
                    && self.view.text_input(cx, ids!(display_name_input)).text() != cached_name
            }
        };

        Self::enable_display_name_buttons(
            cx,
            modified,
            &self.view.button(cx, ids!(accept_display_name_button)),
            &self.view.button(cx, ids!(cancel_display_name_button)),
        );

        self.populate_avatar_views(cx);

        if matches!(mode, PopulateMode::Initial)
            && matches!(
                self.account_management_url,
                AccountManagementUrl::Unknown | AccountManagementUrl::OpenWhenKnown,
            )
        {
            self.account_management_url = AccountManagementUrl::Unknown;
            submit_async_request(MatrixRequest::GetAccountManagementUrl);
        }

        self.view.button(cx, ids!(upload_avatar_button)).reset_hover(cx);
        self.view.button(cx, ids!(delete_avatar_button)).reset_hover(cx);
        self.view.button(cx, ids!(accept_display_name_button)).reset_hover(cx);
        self.view.button(cx, ids!(cancel_display_name_button)).reset_hover(cx);
        self.view.button(cx, ids!(copy_user_id_button)).reset_hover(cx);
        self.view.button(cx, ids!(verify_with_device_button)).reset_hover(cx);
        self.view.button(cx, ids!(verify_with_recovery_key_button)).reset_hover(cx);
        self.view.button(cx, ids!(manage_account_button)).reset_hover(cx);
        self.view.button(cx, ids!(logout_button)).reset_hover(cx);
        self.view.redraw(cx);
    }

    fn notify_no_account_page() {
        enqueue_popup_notification(
            "Your homeserver does not offer an account management page.",
            PopupKind::Warning,
            Some(6.0),
        );
    }

    /// Show verification info based on `self.verification_state`.
    ///
    /// If unknown, nothing will be shown.
    fn update_verification_banner(&mut self, cx: &mut Cx) {
        let (verified, unverified) = match self.verification_state {
            VerificationState::Verified => (true, false),
            VerificationState::Unverified => (false, true),
            VerificationState::Unknown => (false, false),
        };
        self.view.view(cx, ids!(verification_banner_verified)).set_visible(cx, verified);
        self.view.view(cx, ids!(verification_banner_unverified)).set_visible(cx, unverified);
        self.view.widget(cx, ids!(device_verification_setting)).set_visible(cx, verified || unverified);
        self.view.button(cx, ids!(verify_with_recovery_key_button))
            .set_visible(cx, self.recovery_state != RecoveryState::Disabled);

        // Refill the session info even if the banner is hidden, so it's
        // already right if it shows up later.
        let info_text = match self.own_device.as_ref() {
            Some(device) => match device.display_name() {
                Some(name) => format!("Session: \"{name}\",  Device ID: {}", device.device_id()),
                None       => format!("Device ID: {}", device.device_id()),
            },
            None => String::new(),
        };
        self.view.label(cx, ids!(unverified_device_info_label)).set_text(cx, &info_text);
        self.view.redraw(cx);
    }

    /// Enable or disable the delete avatar button.
    fn enable_delete_avatar_button(
        cx: &mut Cx,
        enable: bool,
        delete_avatar_button: &ButtonRef,
    ) {
        Self::enable_button(cx, enable, delete_avatar_button, EnabledColors::Danger);
    }

    /// Enable or disable the upload avatar button.
    fn enable_upload_avatar_button(
        cx: &mut Cx,
        enable: bool,
        upload_avatar_button: &ButtonRef,
    ) {
        Self::enable_button(cx, enable, upload_avatar_button, EnabledColors::Primary);
    }

    /// Enable or disable the display name accept and cancel buttons.
    fn enable_display_name_buttons(
        cx: &mut Cx,
        enable: bool,
        accept_display_name_button: &ButtonRef,
        cancel_display_name_button: &ButtonRef,
    ) {
        Self::enable_button(cx, enable, accept_display_name_button, EnabledColors::Accept);
        Self::enable_button(cx, enable, cancel_display_name_button, EnabledColors::Danger);
    }

    /// Enable or disable the given button, which shows the given colors while it's enabled.
    fn enable_button(
        cx: &mut Cx,
        enable: bool,
        button: &ButtonRef,
        enabled_colors: EnabledColors,
    ) {
        let mut button = button.clone();
        match (enable, enabled_colors) {
            (false, _) => script_apply_eval!(cx, button, {
                enabled: false,
                draw_bg +: {
                    color: mod.widgets.COLOR_BG_DISABLED,
                    border_color: mod.widgets.COLOR_FG_DISABLED,
                }
                draw_icon +: {
                    color: mod.widgets.COLOR_FG_DISABLED,
                }
                draw_text +: {
                    color: mod.widgets.COLOR_FG_DISABLED,
                }
            }),
            (true, EnabledColors::Primary) => script_apply_eval!(cx, button, {
                enabled: true,
                draw_bg +: {
                    color: mod.widgets.COLOR_ACTIVE_PRIMARY,
                    border_color: mod.widgets.COLOR_TEXT_ON_ACCENT,
                }
                draw_icon +: {
                    color: mod.widgets.COLOR_TEXT_ON_ACCENT,
                }
                draw_text +: {
                    color: mod.widgets.COLOR_TEXT_ON_ACCENT,
                }
            }),
            (true, EnabledColors::Accept) => script_apply_eval!(cx, button, {
                enabled: true,
                draw_bg +: {
                    color: mod.widgets.COLOR_BG_ACCEPT_GREEN,
                    border_color: mod.widgets.COLOR_FG_ACCEPT_GREEN,
                }
                draw_icon +: {
                    color: mod.widgets.COLOR_FG_ACCEPT_GREEN,
                }
                draw_text +: {
                    color: mod.widgets.COLOR_FG_ACCEPT_GREEN,
                }
            }),
            (true, EnabledColors::Danger) => script_apply_eval!(cx, button, {
                enabled: true,
                draw_bg +: {
                    color: mod.widgets.COLOR_BG_DANGER_RED,
                    color_hover: mod.widgets.COLOR_BG_DANGER_RED_HOVER,
                    color_down: mod.widgets.COLOR_BG_DANGER_RED_DOWN,
                    border_color: mod.widgets.COLOR_FG_DANGER_RED,
                }
                draw_icon +: {
                    color: mod.widgets.COLOR_FG_DANGER_RED,
                }
                draw_text +: {
                    color: mod.widgets.COLOR_FG_DANGER_RED,
                    color_hover: mod.widgets.COLOR_FG_DANGER_RED,
                    color_down: mod.widgets.COLOR_FG_DANGER_RED,
                }
            }),
        }
    }
}

impl AccountSettingsRef {
    /// See [`AccountSettings::populate()`].
    pub fn populate(&self, cx: &mut Cx, new_profile: Option<UserProfile>) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.populate(cx, new_profile);
    }

    /// See [`AccountSettings::restore_after_reapply()`].
    pub fn restore_after_reapply(&self, cx: &mut Cx) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.restore_after_reapply(cx);
    }
}

/// Actions that are handled by the AccountSettings widget.
#[derive(Debug)]
pub enum AccountSettingsAction {
    /// The avatar delete operation was started (e.g., confirmed in a modal).
    AvatarDeleteStarted,
    /// The avatar upload operation was started (e.g., confirmed in a modal).
    AvatarUploadStarted,
}
