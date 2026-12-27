//! A modal for deleting the user's account, on the homeserver's website if it has a page for that.

use makepad_widgets::*;
use matrix_sdk::ruma::api::client::uiaa::AuthData;
use url::Url;

use crate::{
    home::home_screen::effective_is_desktop,
    settings::account_settings::AccountManagementUrl,
    shared::password_input::PasswordTextInputWidgetExt,
    sliding_sync::{ApprovalMethod, MatrixRequest, current_user_id, password_auth_data, submit_async_request},
    utils::open_url,
};
use super::{logout_confirm_modal::LogoutAction, logout_state_machine::{AccountDeletion, is_logout_past_point_of_no_return}};

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    mod.widgets.DeleteAccountModal = set_type_default() do #(DeleteAccountModal::register_widget(vm)) {
        ..mod.widgets.SmallModal

        title := ModalTitle {}

        View {
            width: Fill, height: Fit
            flow: Flow.Right{wrap: false}
            align: Align{y: 0.5}
            spacing: 8

            busy_spinner := LoadingSpinner {
                visible: false
                width: 13, height: 13
                draw_bg.color: (COLOR_ACTIVE_PRIMARY)
            }

            body := ModalBody { padding: 0 }
        }

        hide_messages_checkbox := ModalCheckBox {
            margin: Inset{top: 12}
            text: "Hide my old messages from people who join those rooms later"
        }

        password_input := mod.widgets.PasswordTextInput {
            visible: false
            width: Fill {max: 350}
            margin: Inset{top: 14}
            text_input +: {
                draw_text +: {
                    text_style: REGULAR_TEXT {font_size: 12},
                    color: (COLOR_MODAL_INPUT_TEXT)
                }
            }
        }

        error_label := ModalBody {
            visible: false
            margin: Inset{top: 10}
            padding: 0
            draw_text +: {
                text_style: REGULAR_TEXT {font_size: 11}
                color: (COLOR_FG_DANGER_RED)
            }
        }

        buttons_view := ModalButtonsRow {
            cancel_button := RobrixNeutralIconButton {
                width: Fit{min: FitBound.Abs(120.0)},
                align: Align{x: 0.5, y: 0.5}
                padding: 15,
                draw_icon.svg: (ICON_CLOSE)
                icon_walk: Walk{width: 16, height: 16, margin: Inset{left: -2, right: -1} }
                text: "Cancel"
            }

            back_button := RobrixNeutralIconButton {
                width: Fit{min: FitBound.Abs(120.0)},
                align: Align{x: 0.5, y: 0.5}
                padding: 15,
                draw_icon.svg: (ICON_ARROW_LEFT)
                icon_walk: Walk{width: 16, height: 16, margin: Inset{left: -2, right: -1} }
                text: "Go Back"
            }

            delete_button := RobrixNegativeIconButton {
                width: Fit{min: FitBound.Abs(120)},
                align: Align{x: 0.5, y: 0.5}
                padding: 15,
                draw_icon.svg: (ICON_TRASH)
                icon_walk: Walk{width: 16, height: 16, margin: Inset{left: -2, right: -1} }
                text: "Delete Account"
            }

            confirm_button := RobrixNegativeIconButton {
                width: Fit{min: FitBound.Abs(120)},
                align: Align{x: 0.5, y: 0.5}
                padding: 15,
                draw_icon.svg: (ICON_TRASH)
                icon_walk: Walk{width: 16, height: 16, margin: Inset{left: -2, right: -1} }
                text: "Yes, Delete"
            }

            open_website_button := RobrixNegativeIconButton {
                width: Fit{min: FitBound.Abs(120)},
                align: Align{x: 0.5, y: 0.5}
                padding: 15,
                draw_icon.svg: (ICON_EXTERNAL_LINK)
                icon_walk: Walk{width: 16, height: 16, margin: Inset{left: -2, right: -1} }
                text: "Open Website"
            }

            quit_button := RobrixNegativeIconButton {
                width: Fit{min: FitBound.Abs(120)},
                align: Align{x: 0.5, y: 0.5}
                padding: 15,
                draw_icon.svg: (ICON_LOGOUT)
                icon_walk: Walk{width: 16, height: 16, margin: Inset{left: -2, right: -1} }
                text: "Quit Robrix"
            }
        }
    }
}

pub const HOMESERVER_UNREACHABLE_TEXT: &str = "Couldn't reach your homeserver. Please try again later.";

/// Why the homeserver hasn't deleted the user's account.
#[derive(Clone, Debug, PartialEq)]
pub enum AccountNotDeleted {
    /// The user must approve it first.
    NeedsApproval {
        method: ApprovalMethod,
        /// The homeserver's ID for this attempt to approve it.
        session: Option<String>,
        /// Why the homeserver didn't accept the user's last attempt, if there was one.
        error: Option<String>,
    },
    Failed(String),
}

/// Actions for showing and updating the [`DeleteAccountModal`].
#[derive(Clone, Debug)]
pub enum DeleteAccountModalAction {
    /// The modal should be opened by its parent widget.
    Open,
    /// The modal requested its parent widget to close it.
    Close,
    /// Result of [`MatrixRequest::GetAccountDeletionUrl`].
    UrlFetched(AccountManagementUrl),
    /// Result of [`MatrixRequest::DeleteAccount`] if the account still exists.
    ///
    /// Otherwise, that request ends with a [`LogoutAction`].
    NotDeleted(AccountNotDeleted),
}

/// How far along the user is in deleting their account.
#[derive(Clone, Debug, Default)]
enum DeletionStep {
    /// Waiting to find out if the homeserver has a web page for this.
    #[default]
    Loading,
    /// The user must confirm that they want to delete their account.
    Confirm,
    /// The user must confirm it once more, since they can't undo it.
    ConfirmAgain,
    /// The user must delete their account on this web page.
    OpenWebsite(Url),
    /// Waiting for the homeserver to delete the account.
    Deleting,
    NotDeleted(AccountNotDeleted),
    /// The account was deleted, but Robrix couldn't clean up after it.
    NeedsRestart,
}

#[derive(Script, ScriptHook, Widget)]
pub struct DeleteAccountModal {
    #[deref] view: View,

    #[rust] step: DeletionStep,
    #[rust] is_password_focus_pending: bool,
}

impl Widget for DeleteAccountModal {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        self.view.handle_event(cx, event, scope);
        self.widget_match_event(cx, event, scope);
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        let step = self.view.draw_walk(cx, scope, walk);
        // A just-shown input has no area until it's drawn, so we can't focus it any earlier.
        if std::mem::take(&mut self.is_password_focus_pending) {
            self.view.password_text_input(cx, ids!(password_input)).set_key_focus(cx);
        }
        step
    }
}

impl WidgetMatchEvent for DeleteAccountModal {
    fn handle_actions(&mut self, cx: &mut Cx, actions: &Actions, _scope: &mut Scope) {
        for action in actions {
            let is_deleting = matches!(self.step, DeletionStep::Deleting);
            match action.downcast_ref() {
                Some(DeleteAccountModalAction::UrlFetched(url)) if matches!(self.step, DeletionStep::Loading) => {
                    let step = match url {
                        AccountManagementUrl::Known(url) => DeletionStep::OpenWebsite(url.clone()),
                        AccountManagementUrl::Unavailable => DeletionStep::Confirm,
                        AccountManagementUrl::Unknown | AccountManagementUrl::OpenWhenKnown => DeletionStep::NotDeleted(
                            AccountNotDeleted::Failed(String::from(HOMESERVER_UNREACHABLE_TEXT))
                        ),
                    };
                    self.set_step(cx, step);
                }
                Some(DeleteAccountModalAction::NotDeleted(reason)) if is_deleting => {
                    if let AccountNotDeleted::NeedsApproval { method: ApprovalMethod::Browser(url), .. } = reason {
                        open_url(url.as_str());
                    }
                    self.set_step(cx, DeletionStep::NotDeleted(reason.clone()));
                }
                _ => {}
            }
            match action.downcast_ref() {
                Some(LogoutAction::LogoutFailure(error)) if is_deleting => {
                    self.set_step(cx, if is_logout_past_point_of_no_return() {
                        DeletionStep::NeedsRestart
                    } else {
                        DeletionStep::NotDeleted(AccountNotDeleted::Failed(error.clone()))
                    });
                }
                Some(LogoutAction::ApplicationRequiresRestart { .. }) if is_deleting => {
                    self.set_step(cx, DeletionStep::NeedsRestart);
                }
                _ => {}
            }
        }

        if self.view.button(cx, ids!(cancel_button)).clicked(actions) {
            cx.action(DeleteAccountModalAction::Close);
        }
        if self.view.button(cx, ids!(open_website_button)).clicked(actions) {
            if let DeletionStep::OpenWebsite(url) = &self.step {
                open_url(url.as_str());
            }
            cx.action(DeleteAccountModalAction::Close);
        }
        if self.view.button(cx, ids!(quit_button)).clicked(actions) {
            cx.request_quit(QuitReason::App);
        }
        if self.view.button(cx, ids!(back_button)).clicked(actions) {
            self.set_step(cx, DeletionStep::Confirm);
        }
        if self.view.button(cx, ids!(delete_button)).clicked(actions)
            || self.view.password_text_input(cx, ids!(password_input)).returned(actions).is_some()
        {
            match self.step {
                DeletionStep::Confirm => self.set_step(cx, DeletionStep::ConfirmAgain),
                // This was a double click, which mustn't count as confirming it again.
                DeletionStep::ConfirmAgain => {}
                _ => self.delete_account(cx),
            }
        }
        if self.view.button(cx, ids!(confirm_button)).clicked(actions) {
            self.delete_account(cx);
        }
    }
}

impl DeleteAccountModal {
    /// Shows the first step, once the homeserver told us which one that is.
    fn start(&mut self, cx: &mut Cx) {
        self.view.check_box(cx, ids!(hide_messages_checkbox)).set_active(cx, true, Animate::No);
        self.set_step(cx, DeletionStep::Loading);
        submit_async_request(MatrixRequest::GetAccountDeletionUrl);
    }

    /// Asks the homeserver to delete the account, with the user's approval if it already asked for that.
    fn delete_account(&mut self, cx: &mut Cx) {
        let auth = match &self.step {
            DeletionStep::ConfirmAgain => None,
            DeletionStep::NotDeleted(AccountNotDeleted::NeedsApproval { method, session, .. }) => match method {
                ApprovalMethod::Password => {
                    let password = self.view.password_text_input(cx, ids!(password_input)).text();
                    let Some(user_id) = current_user_id().filter(|_| !password.is_empty()) else { return };
                    Some(password_auth_data(&user_id, password, session.clone()))
                }
                ApprovalMethod::Browser(_) => session.clone().map(AuthData::fallback_acknowledgement),
            },
            _ => return,
        };
        submit_async_request(MatrixRequest::DeleteAccount {
            deletion: AccountDeletion {
                auth,
                hide_messages: self.view.check_box(cx, ids!(hide_messages_checkbox)).active(cx),
            },
            is_desktop: effective_is_desktop(cx),
        });
        self.set_step(cx, DeletionStep::Deleting);
    }

    fn set_step(&mut self, cx: &mut Cx, step: DeletionStep) {
        const CONFIRM_TITLE: &str = "Delete your account?";
        let user_id = current_user_id().map_or_else(|| String::from("your account"), |user_id| user_id.to_string());
        let mut error_text = None;
        let mut is_busy = false;
        let mut is_password_needed = false;
        let (title, body) = match &step {
            DeletionStep::Loading => {
                is_busy = true;
                (CONFIRM_TITLE, String::from("Asking your homeserver how to do this..."))
            }
            DeletionStep::Confirm => (CONFIRM_TITLE, format!(
                "This permanently deletes {user_id}. You'll leave all of your rooms, lose your encrypted messages, \
                and be logged out on all of your devices.\n\n\
                You can't undo this, and nobody will be able to use this user ID again."
            )),
            DeletionStep::ConfirmAgain => ("Are you sure?", format!(
                "You're about to permanently delete {user_id}. This can't be undone."
            )),
            DeletionStep::OpenWebsite(_) => (CONFIRM_TITLE, format!(
                "You can permanently delete {user_id} on your homeserver's website. \
                After logging in there, look for an option to delete or deactivate your account."
            )),
            DeletionStep::Deleting => {
                is_busy = true;
                ("Deleting your account", String::from("Waiting for your homeserver..."))
            }
            DeletionStep::NotDeleted(AccountNotDeleted::NeedsApproval { method, error, .. }) => {
                error_text = error.as_deref();
                is_password_needed = *method == ApprovalMethod::Password;
                if is_password_needed {
                    ("Confirm your password", format!("Enter your password to permanently delete {user_id}."))
                } else {
                    ("Approve this in your browser", String::from(
                        "Your homeserver's approval page is now open in your browser. \
                        Once you've approved it there, come back to delete your account."
                    ))
                }
            }
            DeletionStep::NotDeleted(AccountNotDeleted::Failed(error)) => {
                ("Couldn't delete your account", error.clone())
            }
            DeletionStep::NeedsRestart => ("Please restart Robrix", String::from(
                "Your account was deleted, but Robrix couldn't finish logging out."
            )),
        };
        self.view.label(cx, ids!(title)).set_text(cx, title);
        self.view.label(cx, ids!(body)).set_text(cx, &body);
        self.view.widget(cx, ids!(busy_spinner)).set_visible(cx, is_busy);
        self.view.widget(cx, ids!(hide_messages_checkbox)).set_visible(cx, matches!(step, DeletionStep::Confirm));
        let password_input = self.view.password_text_input(cx, ids!(password_input));
        password_input.set_visible(cx, is_password_needed);
        password_input.set_text(cx, "");
        self.is_password_focus_pending = is_password_needed;
        let error_label = self.view.label(cx, ids!(error_label));
        error_label.set_visible(cx, error_text.is_some());
        error_label.set_text(cx, error_text.unwrap_or_default());

        let is_failed = matches!(step, DeletionStep::NotDeleted(AccountNotDeleted::Failed(_)));
        self.view.button(cx, ids!(cancel_button)).set_text(cx, if is_failed { "Close" } else { "Cancel" });
        for (button, is_visible) in [
            (ids!(cancel_button), !matches!(step, DeletionStep::ConfirmAgain | DeletionStep::Deleting | DeletionStep::NeedsRestart)),
            (ids!(back_button), matches!(step, DeletionStep::ConfirmAgain)),
            (ids!(delete_button), matches!(step, DeletionStep::Confirm | DeletionStep::NotDeleted(AccountNotDeleted::NeedsApproval { .. }))),
            (ids!(confirm_button), matches!(step, DeletionStep::ConfirmAgain)),
            (ids!(open_website_button), matches!(step, DeletionStep::OpenWebsite(_))),
            (ids!(quit_button), matches!(step, DeletionStep::NeedsRestart)),
        ] {
            let button = self.view.button(cx, button);
            button.set_visible(cx, is_visible);
            button.reset_hover(cx);
        }
        self.step = step;
        self.redraw(cx);
    }
}

impl DeleteAccountModalRef {
    /// See [`DeleteAccountModal::start()`].
    pub fn start(&self, cx: &mut Cx) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.start(cx);
    }
}
