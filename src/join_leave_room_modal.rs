//! A modal dialog for joining or leaving rooms in Matrix.
//!
//! Also used as a confirmation dialog for accepting or rejecting room invites.

use std::borrow::Cow;

use makepad_widgets::*;
use matrix_sdk::ruma::{OwnedRoomId, OwnedServerName};

use crate::{home::{invite_screen::{InviteDetails, JoinRoomResultAction, LeaveRoomResultAction, is_invite_pending}, rooms_list::{InviteState, RoomsListRef, set_invite_state}}, room::{BasicRoomDetails, leave_warning::{LeaveImpact, LeaveWarningWidgetExt}}, shared::{icon_button::set_icon_button_enabled, popup_list::{PopupKind, enqueue_popup_notification}}, sliding_sync::{MatrixRequest, submit_async_request}, utils::{self, RoomNameId}};

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*


    mod.widgets.JoinLeaveRoomModal = set_type_default() do #(JoinLeaveRoomModal::register_widget(vm)) {
        ..mod.widgets.SmallModal

        negative_icon_color: (COLOR_FG_DANGER_RED)
        negative_icon_color_disabled: (COLOR_FG_DISABLED)

        title := ModalTitle {}

        body := ModalBody {}

        warning := ModalWarning {}

        leave_warning := LeaveWarning {}

        // Only one cancel button and one accept button are shown at a time,
        // depending on whether the action is positive (joining) or negative (leaving/rejecting).
        buttons_view := ModalButtonsRow {
            cancel_button := RobrixNegativeIconButton {
                width: Fit{min: FitBound.Abs(120.0)},
                align: Align{x: 0.5, y: 0.5}
                padding: 15,
                draw_icon.svg: (ICON_FORBIDDEN)
                icon_walk: Walk{width: 16, height: 16, margin: Inset{left: -2, right: -1} }
                text: "Cancel"
            }

            cancel_neutral_button := RobrixNeutralIconButton {
                visible: false
                width: Fit{min: FitBound.Abs(120.0)},
                align: Align{x: 0.5, y: 0.5}
                padding: 15,
                draw_icon.svg: (ICON_FORBIDDEN)
                icon_walk: Walk{width: 16, height: 16, margin: Inset{left: -2, right: -1} }
                text: "Cancel"
            }

            back_button := RobrixNeutralIconButton {
                visible: false
                width: Fit{min: FitBound.Abs(120.0)},
                align: Align{x: 0.5, y: 0.5}
                padding: 15,
                draw_icon.svg: (ICON_ARROW_LEFT)
                icon_walk: Walk{width: 16, height: 16, margin: Inset{left: -2, right: -1} }
                text: "Go Back"
            }

            accept_button := RobrixPositiveIconButton {
                width: Fit{min: FitBound.Abs(120.0)},
                align: Align{x: 0.5, y: 0.5}
                padding: 15,
                draw_icon.svg: (ICON_CHECKMARK)
                icon_walk: Walk{width: 16, height: 16, margin: Inset{left: -2, right: -1} }
                text: "Yes"
            }

            accept_negative_button := RobrixNegativeIconButton {
                visible: false
                width: Fit{min: FitBound.Abs(120.0)},
                align: Align{x: 0.5, y: 0.5}
                padding: 15,
                draw_icon.svg: (ICON_CHECKMARK)
                icon_walk: Walk{width: 16, height: 16, margin: Inset{left: -2, right: -1} }
                text: "Yes"
            }

            okay_button := RobrixIconButton {
                visible: false
                width: Fit{min: FitBound.Abs(120.0)},
                align: Align{x: 0.5, y: 0.5}
                padding: 15,
                draw_icon.svg: (ICON_CHECKMARK)
                icon_walk: Walk{width: 16, height: 16, margin: Inset{left: -2, right: -1} }
                text: "Okay"
            }
        }

        tip_view := View {
            width: Fill,
            height: Fit,
            align: Align{x: 0.5, y: 0.0}

            tip := Label {
                padding: 0,
                margin: 0,
                width: Fill,
                height: Fit,
                flow: Flow.Right{wrap: true},
                align: Align{x: 0.5}
                draw_text +: {
                    text_style: REGULAR_TEXT {
                        font_size: 9,
                    },
                    color: (COLOR_MODAL_TIP_TEXT),
                }
                text: "Tip: hold Shift when clicking a button to bypass this prompt."
            }
        }
    }
}

#[derive(Script, Widget)]
pub struct JoinLeaveRoomModal {
    #[deref] view: View,

    #[live] negative_icon_color: Vec4f,
    #[live] negative_icon_color_disabled: Vec4f,

    #[rust] kind: Option<JoinLeaveModalKind>,
    /// Whether the user said that they want to leave a room that they help run,
    /// and we're now asking them to confirm that.
    #[rust] is_confirming_leave: bool,
}

impl ScriptHook for JoinLeaveRoomModal {
    fn on_after_reload(&mut self, vm: &mut ScriptVm) {
        // A theme switch or a rotation resets the icon of a disabled button, so we set it again.
        vm.with_cx_mut(|cx| {
            if self.view.button(cx, ids!(accept_negative_button)).disabled(cx) {
                self.set_negative_button_enabled(cx, false);
            }
        });
    }
}

/// Kinds of content that can be shown and handled by the [`JoinLeaveRoomModal`].
#[derive(Clone, Debug)]
pub enum JoinLeaveModalKind {
    /// The user wants to accept an invite to join a new room.
    AcceptInvite(InviteDetails),
    /// The user wants to reject an invite to a room.
    RejectInvite(InviteDetails),
    /// The user wants to join a room that they have not joined yet.
    JoinRoom {
        details: BasicRoomDetails,
        is_space: bool,
        /// Servers to ask about the room, which are needed if our homeserver isn't in it yet.
        via: Vec<OwnedServerName>,
    },
    /// The user wants to leave an already-joined room.
    ///
    /// Use [`MatrixRequest::ConfirmLeavingRoom`] to ask the user about this, as that works out the `impact`.
    LeaveRoom {
        details: BasicRoomDetails,
        impact: LeaveImpact,
    },
}
impl JoinLeaveModalKind {
    pub fn room_id(&self) -> &OwnedRoomId {
        match self {
            JoinLeaveModalKind::AcceptInvite(invite)
            | JoinLeaveModalKind::RejectInvite(invite) => invite.room_id(),
            JoinLeaveModalKind::JoinRoom { details, .. }
            | JoinLeaveModalKind::LeaveRoom { details, .. } => details.room_id(),
        }
    }

    pub fn room_name(&self) -> &RoomNameId {
        match self {
            JoinLeaveModalKind::AcceptInvite(invite)
            | JoinLeaveModalKind::RejectInvite(invite) => invite.room_name_id(),
            JoinLeaveModalKind::JoinRoom { details, .. }
            | JoinLeaveModalKind::LeaveRoom { details, .. } => details.room_name_id(),
        }
    }

    #[allow(unused)] // remove when we use it in navigate_to_room
    pub fn basic_room_details(&self) -> &BasicRoomDetails {
        match self {
            JoinLeaveModalKind::AcceptInvite(invite)
            | JoinLeaveModalKind::RejectInvite(invite) => &invite.room_info,
            JoinLeaveModalKind::JoinRoom { details, .. }
            | JoinLeaveModalKind::LeaveRoom { details, .. } => details,
        }
    }
}

/// Actions handled by the parent widget of the [`JoinLeaveRoomModal`].
#[derive(Debug)]
#[allow(clippy::large_enum_variant)]
pub enum JoinLeaveRoomModalAction {
    /// The modal should be opened by its parent widget.
    Open {
        /// The kind of action to be performed.
        kind: JoinLeaveModalKind,
        /// Whether to show the tip about holding Shift to bypass the prompt.
        show_tip: bool,
    },
    /// The modal requested its parent widget to close.
    Close {
        /// The room that the modal was acting upon.
        room_id: OwnedRoomId,
        /// Whether the modal was dismissed by the user clicking an internal button.
        was_internal: bool,
    },
}


impl Widget for JoinLeaveRoomModal {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        self.view.handle_event(cx, event, scope);
        self.widget_match_event(cx, event, scope);
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        self.view.draw_walk(cx, scope, walk)
    }
}

impl WidgetMatchEvent for JoinLeaveRoomModal {
    fn handle_actions(&mut self, cx: &mut Cx, actions: &Actions, _scope: &mut Scope) {
        let accept_buttons = self.view.button_set(cx, ids_array!(accept_button, accept_negative_button));
        let cancel_buttons = self.view.button_set(cx, ids_array!(cancel_button, cancel_neutral_button));
        let back_button = self.view.button(cx, ids!(back_button));
        let okay_button = self.view.button(cx, ids!(okay_button));

        let cancel_clicked = cancel_buttons.clicked(actions);
        if cancel_clicked ||
            actions.iter().any(|a| matches!(a.downcast_ref(), Some(ModalAction::Dismissed)))
        {
            if let Some(kind) = self.kind.as_ref() {
                // Inform other widgets that this modal has been closed.
                cx.action(JoinLeaveRoomModalAction::Close {
                    room_id: kind.room_id().clone(),
                    was_internal: cancel_clicked,
                });
                self.view.leave_warning(cx, ids!(leave_warning)).hide(cx);
                self.reset_state();
            }
            return;
        }

        let Some(kind) = self.kind.as_ref() else { return };

        if okay_button.clicked(actions) {
            cx.action(JoinLeaveRoomModalAction::Close {
                room_id: kind.room_id().clone(),
                was_internal: true,
            });
            self.reset_state();
            return;
        }

        let leave_warning = self.view.leave_warning(cx, ids!(leave_warning));
        let mut is_accepted = accept_buttons.clicked(actions);
        if let JoinLeaveModalKind::LeaveRoom { impact, .. } = kind
            && impact.own_role.needs_second_confirmation()
        {
            if back_button.clicked(actions) {
                self.set_kind(cx, kind.clone(), false);
                return;
            }
            if self.is_confirming_leave {
                if leave_warning.phrase_changed(cx, actions) {
                    self.set_negative_button_enabled(cx, leave_warning.is_phrase_typed(cx));
                }
                is_accepted = (is_accepted && leave_warning.is_confirmed_by_click(cx))
                    || (leave_warning.phrase_returned(cx, actions) && leave_warning.is_phrase_typed(cx));
            } else if is_accepted {
                self.confirm_leave(cx);
                return;
            }
        }

        let mut needs_redraw = false;

        if is_accepted {
            // This invite may have ended while we were asking, e.g., if it was accepted in another client,
            // in which case rejecting it would make us leave the room that we just joined.
            if matches!(kind, JoinLeaveModalKind::AcceptInvite(_) | JoinLeaveModalKind::RejectInvite(_))
                && !is_invite_pending(cx, kind.room_id())
            {
                enqueue_popup_notification("This invite is no longer valid.", PopupKind::Warning, Some(5.0));
                cx.action(JoinLeaveRoomModalAction::Close {
                    room_id: kind.room_id().clone(),
                    was_internal: true,
                });
                self.reset_state();
                return;
            }
            let title: Cow<str>;
            let description: String;
            let accept_button_text: &str;
            match kind {
                JoinLeaveModalKind::AcceptInvite(invite) => {
                    title = "Accepting this invite...".into();
                    description = format!(
                        "Accepting an invitation to join \"{}\".\n\n\
                        Waiting for confirmation from the homeserver...",
                        invite.room_name_id(),
                    );
                    accept_button_text = "Joining...";
                    submit_async_request(MatrixRequest::JoinRoom {
                        room_name_id: invite.room_name_id().clone(),
                        alias: None,
                        via: Vec::new(),
                    });
                    set_invite_state(cx, invite.room_id(), InviteState::WaitingForJoinResult);
                }
                JoinLeaveModalKind::RejectInvite(invite) => {
                    title = "Rejecting this invite...".into();
                    description = format!(
                        "Rejecting an invitation to join \"{}\".\n\n\
                        Waiting for confirmation from the homeserver...",
                        invite.room_name_id(),
                    );
                    accept_button_text = "Rejecting...";
                    submit_async_request(MatrixRequest::LeaveRoom {
                        room_id: invite.room_id().clone(),
                    });
                    set_invite_state(cx, invite.room_id(), InviteState::WaitingForLeaveResult);
                }
                JoinLeaveModalKind::JoinRoom { details, is_space, via } => {
                    title = format!("Joining this {}...", if *is_space { "space" } else { "room" }).into();
                    description = format!(
                        "Joining \"{}\".\n\n\
                        Waiting for confirmation from the homeserver...",
                        details.room_name_id(),
                    );
                    accept_button_text = "Joining...";
                    submit_async_request(MatrixRequest::JoinRoom {
                        room_name_id: details.room_name_id().clone(),
                        alias: details.alias().cloned(),
                        via: via.clone(),
                    });
                }
                JoinLeaveModalKind::LeaveRoom { details, .. } => {
                    title = "Leaving this room...".into();
                    description = format!(
                        "Leaving \"{}\".\n\n\
                        Waiting for confirmation from the homeserver...",
                        details.room_name_id(),
                    );
                    accept_button_text = "Leaving...";
                    submit_async_request(MatrixRequest::LeaveRoom {
                        room_id: details.room_id().clone(),
                    });
                }
            }

            self.view.label(cx, ids!(title)).set_text(cx, &title);
            self.view.label(cx, ids!(body)).set_text(cx, &description);
            self.view.label(cx, ids!(warning)).set_visible(cx, false);
            leave_warning.hide(cx);
            self.view.view(cx, ids!(tip_view)).set_visible(cx, false);
            for accept_button in accept_buttons.iter() {
                accept_button.set_text(cx, accept_button_text);
            }
            accept_buttons.set_enabled(cx, false);
            // The request is already on its way, so "Cancel" would be a lie.
            for cancel_button in cancel_buttons.iter() {
                cancel_button.set_text(cx, "Close");
            }
            if self.is_confirming_leave {
                back_button.set_visible(cx, false);
                self.view.button(cx, ids!(cancel_neutral_button)).set_visible(cx, true);
            }
            needs_redraw = true;
        }

        let mut is_final_state = false;
        for action in actions {
            match action.downcast_ref() {
                Some(JoinRoomResultAction::Joined { room_id, is_space }) if room_id == kind.room_id() => {
                    self.view.label(cx, ids!(title)).set_text(cx, if *is_space { "Joined space!" } else { "Joined room!" });
                    self.view.label(cx, ids!(body)).set_text(cx, &format!(
                        "Successfully joined \"{}\".",
                        kind.room_name(),
                    ));
                    is_final_state = true;
                }
                Some(JoinRoomResultAction::Failed { room_id, error }) if room_id == kind.room_id() => {
                    self.view.label(cx, ids!(title)).set_text(cx, "Error joining room!");
                    let was_invite = matches!(kind, JoinLeaveModalKind::AcceptInvite(_) | JoinLeaveModalKind::RejectInvite(_));
                    let msg = utils::stringify_join_leave_error(error, kind.room_name(), true, was_invite);
                    self.view.label(cx, ids!(body)).set_text(cx, &msg);
                    is_final_state = true;
                }
                _ => {}
            }

            match action.downcast_ref() {
                Some(LeaveRoomResultAction::Left { room_id }) if room_id == kind.room_id() => {
                    let title: &str;
                    let description: String;
                    if matches!(kind, JoinLeaveModalKind::AcceptInvite(_) | JoinLeaveModalKind::RejectInvite(_)) {
                        title = "Rejected invite!";
                        description = format!(
                            "Successfully rejected invite to \"{}\".",
                            kind.room_name(),
                        );
                    } else {
                        title = "Left room!";
                        description = format!(
                            "Successfully left \"{}\".",
                            kind.room_name(),
                        );
                    }
                    self.view.label(cx, ids!(title)).set_text(cx, title);
                    self.view.label(cx, ids!(body)).set_text(cx, &description);
                    is_final_state = true;
                }
                Some(LeaveRoomResultAction::Failed { room_id, error }) if room_id == kind.room_id() => {
                    let title: &str;
                    let description: String;
                    if matches!(kind, JoinLeaveModalKind::AcceptInvite(_) | JoinLeaveModalKind::RejectInvite(_)) {
                        title = "Error rejecting invite!";
                        description = utils::stringify_join_leave_error(error, kind.room_name(), false, true);
                    } else {
                        title = "Error leaving room!";
                        description = utils::stringify_join_leave_error(error, kind.room_name(), false, false);
                    }

                    self.view.label(cx, ids!(title)).set_text(cx, title);
                    self.view.label(cx, ids!(body)).set_text(cx, &description);
                    is_final_state = true;
                }
                _ => {}
            }
        }

        if is_final_state {
            needs_redraw = true;
            leave_warning.hide(cx);
            accept_buttons.set_visible(cx, false);
            cancel_buttons.set_visible(cx, false);
            back_button.set_visible(cx, false);
            okay_button.set_visible(cx, true);
            okay_button.reset_hover(cx);
        }
        if needs_redraw {
            self.redraw(cx);
        }
    }
}

impl JoinLeaveRoomModal {
    fn reset_state(&mut self) {
        self.kind = None;
        self.is_confirming_leave = false;
    }

    /// Asks the user to confirm that they want to leave a room that they help run,
    /// now that they've said that they want to leave it.
    fn confirm_leave(&mut self, cx: &mut Cx) {
        let Some(JoinLeaveModalKind::LeaveRoom { details, .. }) = self.kind.as_ref() else { return };
        self.is_confirming_leave = true;
        let leave_warning = self.view.leave_warning(cx, ids!(leave_warning));
        leave_warning.start_confirmation(cx);
        self.view.label(cx, ids!(title)).set_text(cx, leave_warning.confirmation_title());
        self.view.label(cx, ids!(body)).set_text(cx, &format!("You're about to leave \"{}\".", details.room_name_id()));

        self.view.button(cx, ids!(cancel_neutral_button)).set_visible(cx, false);
        let back_button = self.view.button(cx, ids!(back_button));
        back_button.set_visible(cx, true);
        back_button.reset_hover(cx);
        let leave_button = self.view.button(cx, ids!(accept_negative_button));
        leave_button.set_text(cx, "Yes, Leave");
        leave_button.reset_hover(cx);
        self.set_negative_button_enabled(cx, leave_warning.is_phrase_typed(cx));
        self.redraw(cx);
    }

    /// Sets whether the button for leaving or rejecting can be clicked, and makes it look that way too.
    fn set_negative_button_enabled(&self, cx: &mut Cx, is_enabled: bool) {
        let button = self.view.button(cx, ids!(accept_negative_button));
        set_icon_button_enabled(cx, &button, is_enabled, self.negative_icon_color, self.negative_icon_color_disabled);
    }

    /// Populates this modal with the proper info based on 
    /// the given `kind of join or leave action.
    fn set_kind(
        &mut self,
        cx: &mut Cx,
        kind: JoinLeaveModalKind,
        show_tip: bool,
    ) {
        log!("Showing JoinLeaveRoomModal for {kind:?}");
        let title: &str;
        let description: String;
        let tip_button: &str;
        let mut warning = None;
        let mut leave_impact = LeaveImpact::default();

        match &kind {
            JoinLeaveModalKind::AcceptInvite(invite) => {
                title = "Accept this invite?";
                description = format!(
                    "Are you sure you want to accept this invite to join \"{}\"?",
                    invite.room_name_id(),
                );
                tip_button = "Join";
            }
            JoinLeaveModalKind::RejectInvite(invite) => {
                title = "Reject this invite?";
                description = format!(
                    "Are you sure you want to reject this invite to join \"{}\"?",
                    invite.room_name_id()
                );
                tip_button = "Reject";
                warning = cx.get_global::<RoomsListRef>().is_room_private(invite.room_id())
                    .then_some("This is a private room. You can't join it without another invite.");
            }
            JoinLeaveModalKind::JoinRoom { details, is_space, .. } => {
                title = if *is_space {
                    "Join this space?"
                } else {
                    "Join this room?"
                };
                description = format!(
                    "Are you sure you want to join \"{}\"?",
                    details.room_name_id()
                );
                tip_button = "Join";
            }
            JoinLeaveModalKind::LeaveRoom { details, impact } => {
                title = "Leave this room?";
                description = format!(
                    "Are you sure you want to leave \"{}\"?",
                    details.room_name_id()
                );
                tip_button = "Leave";
                leave_impact = *impact;
                // If nobody's left in the room, there's nobody to re-invite the user either.
                let can_be_reinvited = !impact.leaves_nobody_behind();
                warning = (can_be_reinvited && cx.get_global::<RoomsListRef>().is_room_private(details.room_id()))
                    .then_some("This is a private room. You can't re-join it without an invite.");
            }
        }

        self.view.label(cx, ids!(title)).set_text(cx, title);
        self.view.label(cx, ids!(body)).set_text(cx, &description);
        let warning_label = self.view.label(cx, ids!(warning));
        warning_label.set_visible(cx, warning.is_some());
        warning_label.set_text(cx, warning.unwrap_or_default());
        self.view.leave_warning(cx, ids!(leave_warning)).show(cx, leave_impact, false, &[]);
        if show_tip && !cfg!(any(target_os = "ios", target_os = "android")) {
            self.view.view(cx, ids!(tip_view)).set_visible(cx, true);
            self.view.label(cx, ids!(tip)).set_text(cx, &format!(
                "Tip: hold Shift when clicking the \"{tip_button}\" button to bypass this prompt.",
            ));
        } else {
            self.view.view(cx, ids!(tip_view)).set_visible(cx, false);
        }

        let is_negative = matches!(kind,
            JoinLeaveModalKind::RejectInvite(_)
            | JoinLeaveModalKind::LeaveRoom { .. }
        );
        // Negative action: accept button is red, cancel button is gray/neutral.
        self.view.button_set(cx, ids_array!(accept_negative_button, cancel_neutral_button)).set_visible(cx, is_negative);
        // Positive action: accept button is green, cancel button is red/negative.
        self.view.button_set(cx, ids_array!(accept_button, cancel_button)).set_visible(cx, !is_negative);
        self.view.button_set(cx, ids_array!(back_button, okay_button)).set_visible(cx, false);

        let accept_buttons = self.view.button_set(cx, ids_array!(accept_button, accept_negative_button));
        let cancel_buttons = self.view.button_set(cx, ids_array!(cancel_button, cancel_neutral_button));
        for accept_button in accept_buttons.iter() {
            accept_button.set_text(cx, "Yes");
        }
        for cancel_button in cancel_buttons.iter() {
            cancel_button.set_text(cx, "Cancel");
        }
        accept_buttons.set_enabled(cx, true);
        self.set_negative_button_enabled(cx, true);
        cancel_buttons.set_enabled(cx, true);
        accept_buttons.reset_hover(cx);
        cancel_buttons.reset_hover(cx);

        self.is_confirming_leave = false;
        self.kind = Some(kind);
    }
}

impl JoinLeaveRoomModalRef {
    /// Sets the details of this join/leave modal.
    pub fn set_kind(
        &self,
        cx: &mut Cx,
        kind: JoinLeaveModalKind,
        show_tip: bool,
    ) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.set_kind(cx, kind, show_tip);
    }
}
