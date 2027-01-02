//! A modal dialog for creating a new TSP Decentralized Identity (DID).

use makepad_widgets::*;

use crate::tsp;


script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*


    mod.widgets.CreateDidModal = set_type_default() do #(CreateDidModal::register_widget(vm)) {
        ..mod.widgets.SmallModal
        align: Align{x: 0.5}

        status_color_error: (COLOR_FG_DANGER_RED)
        status_color_pending: (COLOR_ACTIVE_PRIMARY_DARKER)
        status_color_success: (COLOR_FG_ACCEPT_GREEN)

        title := ModalTitle {
            text: "Create New Identity (DID)"
        }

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

            username_input := RobrixTextInput {
                width: Fill,
                height: Fit,
                padding: 10,
                draw_text +: {
                    text_style: REGULAR_TEXT {font_size: 12},
                    color: (COLOR_MODAL_INPUT_TEXT)
                }
                empty_text: "Identity Username",
                autocapitalize: None,
                autocorrect: Disabled,
            }

            alias_input := RobrixTextInput {
                width: Fill,
                height: Fit,
                padding: 10,
                draw_text +: {
                    text_style: REGULAR_TEXT {font_size: 12},
                    color: (COLOR_MODAL_INPUT_TEXT)
                }
                empty_text: "Enter an alias (optional)",
            }

            // Only Web identities can be created so far, so the other types are disabled.
            did_type_radio_buttons := View {
                flow: Flow.Right{wrap: true}
                spacing: 20, wrap_spacing: 10
                width: Fill, height: Fit,
                align: Align{x: 0.5}
                did_web := RadioButtonFlat {
                    text: "Web"
                    draw_text +: { color: (COLOR_TEXT) }
                    animator +: { active: { default: @on } }
                }
                did_webvh := RadioButtonFlat {
                    text: "WebVH"
                    draw_text +: { color: (COLOR_TEXT) }
                    animator +: { disabled: { default: @on } }
                }
                did_peer := RadioButtonFlat {
                    text: "Peer",
                    draw_text +: { color: (COLOR_TEXT) }
                    animator +: { disabled: { default: @on } }
                }
            }

            View {
                width: Fill, height: Fit
                flow: Down

                server_input := RobrixTextInput {
                    width: Fill, height: Fit,
                    flow: Flow.Right { wrap: false },
                    padding: Inset { left: 10, right: 10, top: 5, bottom: 5 }
                    empty_text: "p.teaspoon.world",
                    autocapitalize: None,
                    autocorrect: Disabled,
                    content_type: Url,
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
                        padding:  0
                        draw_text +: {
                            color: (COLOR_TSP_FIELD_CAPTION_TEXT)
                            text_style: REGULAR_TEXT {font_size: 9}
                        }
                        text: "Intermediary server domain"
                    }

                    right_line := LineH {
                        draw_bg.color: (COLOR_LABELED_DIVIDER)
                    }
                }
            }

            View {
                width: Fill, height: Fit
                flow: Down

                did_server_input := RobrixTextInput {
                    width: Fill, height: Fit,
                    flow: Flow.Right { wrap: false },
                    padding: Inset { left: 10, right: 10, top: 5, bottom: 5 }
                    empty_text: "did.teaspoon.world",
                    autocapitalize: None,
                    autocorrect: Disabled,
                    content_type: Url,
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
                        text: "DID server domain"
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
                text: "Create DID"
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
            padding: 0,
            margin: 0,
            align: Align{x: 0.5, y: 0.0}
            draw_text +: {
                text_style: REGULAR_TEXT {font_size: 11}
            }
            text: "status label"
        }
    }
}

/// Actions emitted by other widgets to instruct the main settings screen
/// to open or close the `CreateDidModal`.
#[derive(Clone, Copy, Debug)]
pub enum CreateDidModalAction {
    /// The settings screen should open the modal.
    Open,
    /// The settings screen should close the modal.
    Close,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum CreateDidModalState {
    /// Waiting for the user to enter identity details.
    #[default]
    WaitingForUserInput,
    /// Waiting for the identity to be created.
    WaitingForIdentityCreation,
    /// The identity was created successfully.
    IdentityCreated,
    /// An error occurred while creating the identity.
    IdentityCreationError,
}


#[derive(Script, Widget)]
pub struct CreateDidModal {
    #[deref] view: View,

    #[live] status_color_error: Vec4f,
    #[live] status_color_pending: Vec4f,
    #[live] status_color_success: Vec4f,

    #[rust] state: CreateDidModalState,
    #[rust] is_showing_error: bool,
}

impl ScriptHook for CreateDidModal {
    fn on_after_reload(&mut self, vm: &mut ScriptVm) {
        vm.with_cx_mut(|cx| self.update_status_color(cx));
    }
}

impl Widget for CreateDidModal {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        self.view.handle_event(cx, event, scope);
        self.widget_match_event(cx, event, scope);
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        self.view.draw_walk(cx, scope, walk)
    }
}

impl WidgetMatchEvent for CreateDidModal {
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
            // a `CreateDidModalAction::Close` action, as that would cause
            // an infinite action feedback loop.
            if cancel_clicked {
                cx.action(CreateDidModalAction::Close);
            }

            // TODO: if possible, cancel the wallet creation request if it's still pending.

            return;
        }

        let username_input = self.view.text_input(cx, ids!(username_input));
        let alias_input = self.view.text_input(cx, ids!(alias_input));
        let server_input = self.view.text_input(cx, ids!(server_input));
        let did_server_input = self.view.text_input(cx, ids!(did_server_input));
        let status_label = self.view.label(cx, ids!(status_label));

        // Handle clicking the accept button.
        let mut needs_redraw = false;
        if accept_button.clicked(actions) || okay_button.clicked(actions) {
            match self.state {
                // If the modal is in the "final" state, just close the modal.
                CreateDidModalState::IdentityCreated => {
                    self.state = CreateDidModalState::WaitingForUserInput;
                    cx.action(CreateDidModalAction::Close);
                }

                CreateDidModalState::WaitingForUserInput => {
                    let username_full = username_input.text();
                    let username = username_full.trim();

                    // Check to ensure that the user has entered all required fields.
                    if username.is_empty() {
                        self.is_showing_error = true;
                        status_label.set_text(cx, "Please enter a DID username.");
                        self.update_status_color(cx);
                    } else {
                        let alias = match alias_input.text().trim() {
                            "" => None,
                            non_empty => Some(non_empty.to_string()),
                        };
                        let server = match server_input.text().trim() {
                            "" => server_input.empty_text(),
                            non_empty => non_empty.to_string(),
                        };
                        let did_server = match did_server_input.text().trim() {
                            "" => did_server_input.empty_text(),
                            non_empty => non_empty.to_string(),
                        };

                        // Submit the identity creation request to the TSP async worker thread.
                        tsp::submit_tsp_request(tsp::TspRequest::CreateDid {
                            username: username.to_string(),
                            alias,
                            server,
                            did_server
                        });

                        self.state = CreateDidModalState::WaitingForIdentityCreation;
                        self.is_showing_error = false;
                        status_label.set_text(cx, "Waiting for identity to be created and published...");
                        self.update_status_color(cx);
                        accept_button.set_enabled(cx, false);
                        cancel_button.set_enabled(cx, false); // TODO: support canceling the identity creation request?
                        username_input.set_is_read_only(cx, true);
                        alias_input.set_is_read_only(cx, true);
                        server_input.set_is_read_only(cx, true);
                        did_server_input.set_is_read_only(cx, true);
                    }

                    needs_redraw = true;
                }

                _ => { }
            }
        }


        // If the user changes any of the input fields, clear the error message
        // and reset the accept button to its default state.
        if self.is_showing_error {
            if username_input.changed(actions).is_some()
                || alias_input.changed(actions).is_some()
                || server_input.changed(actions).is_some()
                || did_server_input.changed(actions).is_some()
            {
                self.is_showing_error = false;
                self.view.label(cx, ids!(status_label)).set_text(cx, "");
                self.state = CreateDidModalState::WaitingForUserInput;
                accept_button.set_enabled(cx, true);
                needs_redraw = true;
            }
        }

        for action in actions {
            match action.downcast_ref() {
                Some(tsp::TspIdentityAction::DidCreationResult(Ok(did)))=> {
                    self.state = CreateDidModalState::IdentityCreated;
                    self.is_showing_error = false;
                    let message = format!("Successfully created and published DID: \"{}\"", did);
                    status_label.set_text(cx, &message);
                    self.update_status_color(cx);
                    accept_button.set_visible(cx, false);
                    cancel_button.set_visible(cx, false);
                    okay_button.set_visible(cx, true);
                    needs_redraw = true;
                }

                // Upon an error, update the status label and disable the accept button.
                // Re-enable the input fields so the user can change the input values to try again.
                Some(tsp::TspIdentityAction::DidCreationResult(Err(e)))=> {
                    self.state = CreateDidModalState::IdentityCreationError;
                    self.is_showing_error = true;
                    let message = format!("Failed to create DID: {e}");
                    status_label.set_text(cx, &message);
                    self.update_status_color(cx);
                    accept_button.set_enabled(cx, false);
                    cancel_button.set_enabled(cx, true);
                    username_input.set_is_read_only(cx, false);
                    alias_input.set_is_read_only(cx, false);
                    server_input.set_is_read_only(cx, false);
                    did_server_input.set_is_read_only(cx, false);
                    needs_redraw = true;
                }

                _ => { }
            }
        }
        
        if needs_redraw {
            self.view.redraw(cx);
        }
    }
}

impl CreateDidModal {
    fn update_status_color(&self, cx: &mut Cx) {
        let color = match self.state {
            CreateDidModalState::WaitingForIdentityCreation => self.status_color_pending,
            CreateDidModalState::IdentityCreated => self.status_color_success,
            CreateDidModalState::WaitingForUserInput | CreateDidModalState::IdentityCreationError => self.status_color_error,
        };
        self.view.label(cx, ids!(status_label)).set_text_color(cx, color);
    }

    pub fn show(&mut self, cx: &mut Cx) {
        self.state = CreateDidModalState::WaitingForUserInput;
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
        self.view.text_input(cx, ids!(username_input)).set_is_read_only(cx, false);
        self.view.text_input(cx, ids!(alias_input)).set_is_read_only(cx, false);
        self.view.text_input(cx, ids!(server_input)).set_is_read_only(cx, false);
        self.view.text_input(cx, ids!(did_server_input)).set_is_read_only(cx, false);
        self.view.label(cx, ids!(status_label)).set_text(cx, "");
        self.is_showing_error = false;
        self.view.redraw(cx);        
    }
}

impl CreateDidModalRef {
    pub fn show(&self, cx: &mut Cx) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.show(cx);
    }
}
