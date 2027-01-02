//! A modal dialog for creating a new TSP wallet.

use makepad_widgets::*;

use crate::shared::password_input::PasswordTextInputWidgetExt;
use crate::tsp::{self, TspWalletMetadata};


script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*


    mod.widgets.CreateWalletModal = set_type_default() do #(CreateWalletModal::register_widget(vm)) {
        ..mod.widgets.SmallModal
        align: Align{x: 0.5}

        status_color_error: (COLOR_FG_DANGER_RED)
        status_color_pending: (COLOR_ACTIVE_PRIMARY_DARKER)
        status_color_success: (COLOR_FG_ACCEPT_GREEN)

        title := ModalTitle { text: "Create New TSP Wallet" }

        RoundedView {
            width: Fill { max: 350 },
            height: Fit,
            spacing: 15,
            padding: 15,
            max_side_padding: "6vw"
            align: Align{x: 0.5}
            flow: Down,

            show_bg: true
            draw_bg +: {
                color: (COLOR_MODAL_PANEL_BG)
                border_radius: 4.0
            }

            wallet_name_input := RobrixTextInput {
                width: Fill,
                height: Fit,
                padding: 10,
                draw_text +: {
                    text_style: REGULAR_TEXT {font_size: 12},
                    color: (COLOR_MODAL_INPUT_TEXT)
                }
                empty_text: "Wallet Name",
            }

            password_input := mod.widgets.PasswordTextInput {
                text_input +: {
                    empty_text: "Wallet Password",
                    content_type: NewPassword,
                    draw_text +: {
                        text_style: REGULAR_TEXT {font_size: 12},
                        color: (COLOR_MODAL_INPUT_TEXT)
                    }
                }
            }

            confirm_password_input := mod.widgets.PasswordTextInput {
                text_input +: {
                    empty_text: "Confirm Wallet Password",
                    content_type: NewPassword,
                    draw_text +: {
                        text_style: REGULAR_TEXT {font_size: 12},
                        color: (COLOR_MODAL_INPUT_TEXT)
                    }
                }
            }

            View {
                width: Fill, height: Fit
                flow: Down

                wallet_file_name_input := RobrixTextInput {
                    width: Fill, height: Fit,
                    flow: Flow.Right { wrap: false },
                    padding: Inset { left: 10, right: 10, top: 5, bottom: 5 }
                    empty_text: "my_wallet_file",
                    autocapitalize: None,
                    autocorrect: Disabled,
                    draw_text +: {
                        text_style: REGULAR_TEXT {font_size: 10.0}
                    }
                }

                View {
                    width: Fill,
                    height: Fit,
                    flow: Right,
                    padding: Inset{top: 5, left: 2, right: 2, bottom: 2}
                    spacing: 0.0,
                    align: Align{x: 0.5, y: 0.5} // center horizontally and vertically

                    left_line := LineH {
                        draw_bg.color: (COLOR_LABELED_DIVIDER)
                    }

                    Label {
                        width: Fit{max: "100%"}, height: Fit
                        flow: Flow.Right{wrap: true}
                        align: Align{x: 0.5}
                        padding: 0
                        draw_text +: {
                            color: (COLOR_TSP_FIELD_CAPTION_TEXT)
                            text_style: REGULAR_TEXT {font_size: 9}
                        }
                        text: "Wallet File Name (optional)"
                    }

                    right_line := LineH {
                        draw_bg.color: (COLOR_LABELED_DIVIDER)
                    }
                }
            }
        }

        buttons_view := ModalButtonsRow {
            cancel_button := RobrixNegativeIconButton {
                width: Fit{min: "min(100px, 100%)", max: "100%"},
                align: Align{x: 0.5, y: 0.5}
                padding: 15,
                draw_icon.svg: (ICON_FORBIDDEN)
                icon_walk: Walk{width: 16, height: 16, margin: Inset{left: -2, right: -1} }
                text: "Cancel"
            }

            accept_button := RobrixPositiveIconButton {
                width: Fit{min: "min(140px, 100%)", max: "100%"}
                align: Align{x: 0.5, y: 0.5}
                padding: 15,
                draw_icon.svg: (ICON_CHECKMARK)
                icon_walk: Walk{width: 16, height: 16, margin: Inset{left: -2, right: -1} }
                text: "Create Wallet"
            }

            okay_button := RobrixIconButton {
                visible: false
                width: Fit{min: "min(140px, 100%)", max: "100%"}
                align: Align{x: 0.5, y: 0.5}
                padding: 15,
                draw_icon.svg: (ICON_CHECKMARK)
                icon_walk: Walk{width: 16, height: 16, margin: Inset{left: -2, right: -1} }
                text: "Okay"
            }
        }

        status_label := ModalBody {
            align: Align{x: 0.5, y: 0.0}
            draw_text +: {
                text_style: REGULAR_TEXT {font_size: 11}
            }
            text: "status label"
        }
    }
}

/// Actions emitted by other widgets to instruct the main settings screen
/// to open or close the `CreateWalletModal`.
#[derive(Clone, Copy, Debug)]
pub enum CreateWalletModalAction {
    /// The settings screen should open the modal.
    Open,
    /// The settings screen should close the modal.
    Close,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum CreateWalletModalState {
    /// Waiting for the user to enter wallet details.
    #[default]
    WaitingForUserInput,
    /// Waiting for the wallet to be created.
    WaitingForWalletCreation,
    /// The wallet was created successfully.
    WalletCreated,
    /// An error occurred while creating the wallet.
    WalletCreationError,
}


#[derive(Script, Widget)]
pub struct CreateWalletModal {
    #[deref] view: View,

    #[live] status_color_error: Vec4f,
    #[live] status_color_pending: Vec4f,
    #[live] status_color_success: Vec4f,

    #[rust] state: CreateWalletModalState,
    #[rust] is_showing_error: bool,
}

impl ScriptHook for CreateWalletModal {
    fn on_after_reload(&mut self, vm: &mut ScriptVm) {
        vm.with_cx_mut(|cx| self.update_status_color(cx));
    }
}

impl Widget for CreateWalletModal {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        self.view.handle_event(cx, event, scope);
        self.widget_match_event(cx, event, scope);
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        self.view.draw_walk(cx, scope, walk)
    }
}

impl WidgetMatchEvent for CreateWalletModal {
    fn handle_actions(&mut self, cx: &mut Cx, actions: &Actions, _scope: &mut Scope) {
        let accept_button = self.view.button(cx, ids!(accept_button));
        let cancel_button = self.view.button(cx, ids!(cancel_button));
        let okay_button = self.view.button(cx, ids!(okay_button));

        // Handle canceling/closing the modal.
        let cancel_clicked = cancel_button.clicked(actions);
        if cancel_clicked ||
            actions.iter().any(|a| matches!(a.downcast_ref(), Some(ModalAction::Dismissed)))
        {
            // If the modal was dismissed by clicking outside of it, we MUST NOT emit
            // a `CreateWalletModalAction::Close` action, as that would cause
            // an infinite action feedback loop.
            if cancel_clicked {
                cx.action(CreateWalletModalAction::Close);
            }

            // TODO: if possible, cancel the wallet creation request if it's still pending.

            return;
        }

        let wallet_name_input = self.view.text_input(cx, ids!(wallet_name_input));
        let wallet_file_name_input = self.view.text_input(cx, ids!(wallet_file_name_input));
        let password_input = self.view.password_text_input(cx, ids!(password_input));
        let confirm_password_input = self.view.password_text_input(cx, ids!(confirm_password_input));
        let status_label = self.view.label(cx, ids!(status_label));

        // Handle clicking the accept button.
        let mut needs_redraw = false;
        if accept_button.clicked(actions) || okay_button.clicked(actions) {
            match self.state {
                // If the modal is in the "final" state, just close the modal.
                CreateWalletModalState::WalletCreated => {
                    self.state = CreateWalletModalState::WaitingForUserInput;
                    cx.action(CreateWalletModalAction::Close);
                }

                CreateWalletModalState::WaitingForUserInput => {
                    let wallet_name = wallet_name_input.text();
                    let password = password_input.text();
                    let confirm_password = confirm_password_input.text();

                    // Check to ensure that the user has entered all required fields.
                    if password.is_empty() || confirm_password.is_empty() {
                        self.is_showing_error = true;
                        status_label.set_text(cx, "Please enter a wallet password.");
                        self.update_status_color(cx);
                    } else if password != confirm_password {
                        self.is_showing_error = true;
                        status_label.set_text(cx, "Passwords do not match.");
                        self.update_status_color(cx);
                    } else if wallet_name.is_empty() {
                        self.is_showing_error = true;
                        status_label.set_text(cx, "Please enter a wallet name.");
                        self.update_status_color(cx);
                    } else {
                        let url = tsp::TspWalletSqliteUrl::from_wallet_file_name(
                            match wallet_file_name_input.text() {
                                empty if empty.is_empty() => wallet_file_name_input.empty_text(),
                                non_empty => tsp::sanitize_wallet_name(&non_empty),
                            }
                            .as_str()
                        );
                        let metadata = TspWalletMetadata {
                            wallet_name,
                            url,
                            password,
                        };
                        // Submit the wallet creation request to the TSP async worker thread.
                        tsp::submit_tsp_request(tsp::TspRequest::CreateWallet { metadata });
                        self.state = CreateWalletModalState::WaitingForWalletCreation;
                        self.is_showing_error = false;
                        status_label.set_text(cx, "Waiting for wallet to be created...");
                        self.update_status_color(cx);
                        accept_button.set_enabled(cx, false);
                        cancel_button.set_enabled(cx, false); // TODO: support canceling the wallet creation request?
                        wallet_name_input.set_is_read_only(cx, true);
                        wallet_file_name_input.set_is_read_only(cx, true);
                        password_input.set_is_read_only(cx, true);
                        confirm_password_input.set_is_read_only(cx, true);
                    }

                    needs_redraw = true;
                }

                _ => { }
            }
        }


        // Clear the error message if the user changes any of the input fields.
        if self.is_showing_error {
            if wallet_name_input.changed(actions).is_some()
                || wallet_file_name_input.changed(actions).is_some()
                || password_input.changed(actions).is_some()
                || confirm_password_input.changed(actions).is_some()
            {
                self.is_showing_error = false;
                self.view.label(cx, ids!(status_label)).set_text(cx, "");
                self.state = CreateWalletModalState::WaitingForUserInput;
                accept_button.set_enabled(cx, true);
                needs_redraw = true;
            }
        }

        // If the wallet name is changed, update the path's empty text to show
        // a sanitized version of the wallet name.
        if let Some(name) = wallet_name_input.changed(actions) {
            wallet_file_name_input.set_empty_text(cx, tsp::sanitize_wallet_name(&name));
        }

        for action in actions {
            match action.downcast_ref() {
                // Handle the wallet creation success action.
                Some(tsp::TspWalletAction::CreateWalletSuccess { metadata, is_default }) => {
                    self.state = CreateWalletModalState::WalletCreated;
                    self.is_showing_error = false;
                    let message = if *is_default {
                        format!("Wallet \"{}\" created successfully and set as the default.", metadata.wallet_name)
                    } else {
                        format!("Wallet \"{}\" created successfully.", metadata.wallet_name)
                    };
                    status_label.set_text(cx, &message);
                    self.update_status_color(cx);
                    accept_button.set_visible(cx, false);
                    cancel_button.set_visible(cx, false);
                    okay_button.set_visible(cx, true);
                }

                // Handle the wallet creation error action.
                Some(tsp::TspWalletAction::CreateWalletError { error, .. }) => {
                    self.state = CreateWalletModalState::WalletCreationError;
                    self.is_showing_error = true;
                    let message = format!("Failed to create wallet: {error}.");
                    status_label.set_text(cx, &message);
                    self.update_status_color(cx);
                    accept_button.set_enabled(cx, false);
                    cancel_button.set_enabled(cx, true);
                    wallet_name_input.set_is_read_only(cx, false);
                    wallet_file_name_input.set_is_read_only(cx, false);
                    password_input.set_is_read_only(cx, false);
                    confirm_password_input.set_is_read_only(cx, false);
                }

                _ => { }
            }
        }
        
        if needs_redraw {
            self.view.redraw(cx);
        }
    }
}

impl CreateWalletModal {
    fn update_status_color(&self, cx: &mut Cx) {
        let color = match self.state {
            CreateWalletModalState::WaitingForWalletCreation => self.status_color_pending,
            CreateWalletModalState::WalletCreated => self.status_color_success,
            CreateWalletModalState::WaitingForUserInput | CreateWalletModalState::WalletCreationError => self.status_color_error,
        };
        self.view.label(cx, ids!(status_label)).set_text_color(cx, color);
    }

    pub fn show(&mut self, cx: &mut Cx) {
        self.state = CreateWalletModalState::WaitingForUserInput;
        let accept_button = self.view.button(cx, ids!(accept_button));
        let cancel_button = self.view.button(cx, ids!(cancel_button));
        let okay_button = self.view.button(cx, ids!(okay_button));
        cancel_button.set_text(cx, "Cancel");
        accept_button.reset_hover(cx);
        cancel_button.reset_hover(cx);
        okay_button.reset_hover(cx);
        accept_button.set_enabled(cx, true);
        cancel_button.set_enabled(cx, true);
        accept_button.set_visible(cx, true);
        cancel_button.set_visible(cx, true);
        okay_button.set_visible(cx, false);
        self.view.text_input(cx, ids!(wallet_name_input)).set_is_read_only(cx, false);
        self.view.text_input(cx, ids!(wallet_file_name_input)).set_is_read_only(cx, false);
        self.view.password_text_input(cx, ids!(password_input)).set_is_read_only(cx, false);
        self.view.password_text_input(cx, ids!(confirm_password_input)).set_is_read_only(cx, false);
        self.view.label(cx, ids!(status_label)).set_text(cx, "");
        self.is_showing_error = false;
        self.view.redraw(cx);        
    }
}

impl CreateWalletModalRef {
    pub fn show(&self, cx: &mut Cx) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.show(cx);
    }
}
