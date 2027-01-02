use makepad_widgets::{text::selection::Cursor, *};
use matrix_sdk::{
    room::edit::EditedContent,
    ruma::{
        OwnedTransactionId, TransactionId,
        events::{Mentions, room::message::{FormattedBody, MessageType, RoomMessageEventContentWithoutRelation}},
    },
};
use matrix_sdk_ui::timeline::{EventTimelineItem, MsgLikeKind, TimelineEventItemId, TimelineItemContent};

use crate::shared::mentionable_text_input::{contains_room_mention, contains_user_mention, MentionableTextInputWidgetExt, MentionableTextInputWidgetRefExt, MentionableTextInputState};
use crate::{
    home::send_status_indicator::stringify_timeline_send_error,
    notifications::RejectedEdit,
    shared::popup_list::{enqueue_popup_notification, PopupKind},
    sliding_sync::{submit_async_request, MatrixRequest, TimelineKind},
    utils::{self, has_only_soft_keyboard},
};

/// How tall this pane is with one line of text. In a room that's narrower than `MIN_WIDTH_FOR_ONE_ROW_HEADER`,
/// its title is above the buttons. In a room that's too low for that, it's left out.
const HEIGHT: f64 = 129.0;
const HEIGHT_WITH_TWO_ROW_HEADER: f64 = 164.0;
const HEIGHT_WITHOUT_TITLE: f64 = 107.0;
const MIN_WIDTH_FOR_ONE_ROW_HEADER: f64 = 180.0;
/// How much taller it is once the two buttons inside the text input are stacked.
const STACKED_BUTTONS_HEIGHT: f64 = 32.0;
/// In a room that's lower still, the buttons are beside the text input, unless the room is narrower than this.
/// Then the text input couldn't even show a word there.
const MIN_WIDTH_FOR_ONE_ROW: f64 = 200.0;
/// The width of both buttons, including the space around them.
const BUTTONS_WIDTH: f64 = 104.0;

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*


    mod.widgets.EditingContent = RoundedView {
        width: Fill,
        height: Fit,
        // The text input's maximum height only accounts for margins, so there's no `spacing` or bottom padding here.
        padding: Inset{ left: 20, right: 20, top: 10 }
        max_side_padding: "6.25vw"
        // `fit_into_room()` changes this in a low room.
        flow: Down,
        align: Align{y: 1.0}

        // this must match the RoomInputBar exactly such that it overlaps atop it.
        margin: Inset{left: -4, right: -4, bottom: -4 }
        show_bg: true,
        draw_bg +: {
            color: (COLOR_PRIMARY)
            border_radius: 5.0
            border_color: (COLOR_SECONDARY)
            border_size: 2.0
            // shadow_color: #0006
            // shadow_radius: 0.0
            // shadow_offset: vec2(0.0,0.0)
        }

        View {
            width: Fill, height: Fit
            flow: Right
            // Leaves enough room for the title beside the buttons.
            stack_below_width: 165
            align: Align{x: 1.0, y: 0.5}
            padding: Inset{left: 5, right: 5}
            margin: Inset{bottom: 10}

            title := Label {
                width: Fill,
                flow: Flow.Right { wrap: true },
                margin: Inset{top: 3}
                draw_text +: {
                    text_style: USERNAME_TEXT_STYLE {},
                    color: (COLOR_INPUT_BAR_HEADER_TEXT),
                }
                text: "Editing:"
            }

            View {
                width: Fit, height: Fit
                flow: Right

                cancel_button := RobrixNegativeIconButton {
                    padding: 13,
                    spacing: 0,
                    margin: Inset{left: 5, right: 5},

                    draw_icon.svg: (ICON_CLOSE)
                    icon_walk: Walk{width: 16, height: 16, margin: 0}
                }

                accept_button := RobrixPositiveIconButton {
                    padding: 13,
                    spacing: 0,
                    margin: Inset{left: 5},

                    draw_icon.svg: (ICON_CHECKMARK)
                    icon_walk: Walk{width: 16, height: 16, margin: 0}
                }
            }
        }

        line_below_header := LineH { margin: Inset{bottom: 10} }

        edit_text_input := MentionableTextInput {
            // `fit_into_room()` sets the margins and the maximum height.
            width: Fill, height: Fit
            // Editing sends an edit rather than a new message, so slash commands don't apply.
            allow_slash_commands: false
        }
    }


    mod.widgets.EditingPane = #(EditingPane::register_widget(vm)) {
        ..mod.widgets.RoundedView

        visible: false,
        width: Fill,
        height: Fit
        align: Align{x: 0.5, y: 1.0}

        editing_content := mod.widgets.EditingContent { }
        
        slide: 1.0,

        animator: Animator{
            panel: {
                default: @hide
                show: AnimatorState{
                    redraw: true,
                    from: {all: Forward {duration: 0.5}}
                    ease: ExpDecay {d1: 0.80, d2: 0.97}
                    apply: { slide: 0.0 }
                }
                hide: AnimatorState{
                    redraw: true,
                    from: {all: Forward {duration: 0.5}}
                    ease: ExpDecay {d1: 0.80, d2: 0.97}
                    apply: { slide: 1.0 }
                }
            }
        }
    }
}

/// Action emitted by the EditingPane widget.
#[derive(Clone, Default, Debug)]
pub enum EditingPaneAction {
    /// The user has just saved or canceled their edit, so the editing pane is about to close.
    Finished,
    /// The editing pane has been fully closed/hidden.
    Hidden,
    #[default]
    None,
}

impl ActionDefaultRef for EditingPaneAction {
    fn default_ref() -> &'static Self {
        static DEFAULT: EditingPaneAction = EditingPaneAction::None;
        &DEFAULT
    }
}

/// The information maintained by the EditingPane widget.
struct EditingPaneInfo {
    event_tl_item: EventTimelineItem,
    timeline_kind: TimelineKind,
    /// The ID of the rejected edit that this pane was shown with, if any.
    rejected_edit_id: Option<OwnedTransactionId>,
}

/// A view that slides in from the bottom of the screen to allow editing a message.
#[derive(Script, ScriptHook, Widget, Animator)]
pub struct EditingPane {
    #[source] source: ScriptObjectRef,
    #[deref] view: View,
    #[apply_default] animator: Animator,
    #[live] slide: f32,

    #[rust] info: Option<EditingPaneInfo>,
    #[rust] is_animating_out: bool,
    /// Whether this edit can't be sent right now, e.g., because the user can no longer post in this room.
    #[rust] is_submit_blocked: bool,
    #[rust] last_content_height: f64,
    /// Whether to put the key focus in the text input once it's drawn, since it can't take it before that.
    #[rust] is_input_focus_pending: bool,
    /// Used to force this widget's parent to do a re-draw
    /// after the hide animation completes on this pane.
    #[rust] next_frame: NextFrame,
}

impl Widget for EditingPane {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        // Handle the next-frame event scheduled after hide animation completes.
        // This forces a full redraw cycle so the parent relayouts properly.
        if self.next_frame.is_event(event).is_some() {
            cx.redraw_all();
        }

        self.view.handle_event(cx, event, scope);

        if !self.visible { return; }

        let animator_action = self.animator_handle_event(cx, event);
        if animator_action.must_redraw() {
            // During hide, redraw the entire UI so the parent RoomInputBar
            // can animate the input_bar height in its draw_walk.
            // During show, only this widget needs to redraw.
            if self.is_animating_out {
                cx.redraw_all();
            } else {
                self.redraw(cx);
            }
        }
        // If we started animating the hide, check if the track has finished.
        // `is_track_animating` returns false once the track has fully completed,
        // even on the same frame that returned the last `Animating` action.
        if self.is_animating_out {
            if !self.animator.is_track_animating(id!(panel)) {
                self.visible = false;
                self.is_animating_out = false;
                self.info = None;
                cx.widget_action(self.widget_uid(), EditingPaneAction::Hidden);
                self.release_key_focus(cx);
                self.redraw(cx);
                self.next_frame = cx.new_next_frame();
                return;
            }
        } else if self.animator_in_state(cx, ids!(panel.hide))
            && matches!(animator_action, AnimatorAction::Animating { .. })
        {
            self.is_animating_out = true;
        }

        if let Event::Actions(actions) = event {
            let mentionable_input = self.mentionable_text_input(cx, ids!(editing_content.edit_text_input));
            let edit_text_input = mentionable_input.text_input_ref();

            // Hide the editing pane if the cancel button was clicked
            // or if the `Escape` key was pressed within the edit text input.
            if self.button(cx, ids!(cancel_button)).clicked(actions)
                || edit_text_input.escaped(actions)
            {
                self.hide(cx);
                cx.widget_action(self.widget_uid(), EditingPaneAction::Finished);
                return;
            }

            let Some(info) = self.info.as_ref() else { return };

            if self.button(cx, ids!(accept_button)).clicked(actions)
                || edit_text_input.returned(actions).is_some()
            {
                if self.is_submit_blocked {
                    enqueue_popup_notification(
                        "You can't send this edit because you can't post in this room right now.",
                        PopupKind::Warning,
                        Some(5.0),
                    );
                    return;
                }
                // The edit is the text as shown now, so stop adding dictated words to it.
                mentionable_input.cancel_dictation(cx);
                let edited_text = mentionable_input.add_via_to_room_links(edit_text_input.text().trim());
                let edit = match info.event_tl_item.content() {
                    TimelineItemContent::MsgLike(msg_like_content) => {
                        match &msg_like_content.kind {
                            MsgLikeKind::Message(message) => {
                                // Re-add the original message's mentions, but only if they're still present in the edited text.
                                let mut mentions = mentionable_input.get_mentions_in(&edited_text);
                                if let Some(existing) = message.mentions() {
                                    for user_id in &existing.user_ids {
                                        if contains_user_mention(&edited_text, user_id) {
                                            mentions.user_ids.insert(user_id.clone());
                                        }
                                    }
                                    mentions.room |= existing.room && contains_room_mention(&edited_text);
                                }
                                let Some(edit) = MessageEdit::new(message.msgtype(), edited_text, mentions) else {
                                    enqueue_popup_notification(
                                        "That message type cannot be edited.",
                                        PopupKind::Error,
                                        None,
                                    );
                                    self.hide(cx);
                                    return;
                                };
                                edit
                            }
                            // This pane can still have the text of a rejected edit.
                            MsgLikeKind::Redacted => {
                                enqueue_popup_notification(
                                    "That message was deleted, so it cannot be edited.",
                                    PopupKind::Error,
                                    None,
                                );
                                return;
                            }
                            // Polls are edited in the poll editor modal, not here.
                            _ => {
                                enqueue_popup_notification(
                                    "That event type cannot be edited.",
                                    PopupKind::Error,
                                    None,
                                );
                                return;
                            }
                        }
                    }
                    _ => {
                        enqueue_popup_notification(
                            "That event type cannot be edited.",
                            PopupKind::Error,
                            None,
                        );
                        return;
                    },
                };

                submit_async_request(MatrixRequest::EditMessage {
                    timeline_kind: info.timeline_kind.clone(),
                    timeline_event_item_id: info.event_tl_item.identifier(),
                    edit,
                });
                mentionable_input.clear_mentions();
                cx.widget_action(self.widget_uid(), EditingPaneAction::Finished);

                // TODO: show a loading spinner within the accept button.
            }
        }
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, mut walk: Walk) -> DrawStep {
        if self.info.is_none() {
            self.visible = false;
        };

        // Our own height animates, so we cap our content by our parent's max height instead.
        let editing_content = self.view(cx, ids!(editing_content));
        let max_height = cx.current_turtle_max_height();
        if let Some(mut ec) = editing_content.borrow_mut() {
            ec.walk.max_height = max_height.map(FitBound::Abs);
        }

        // Animate both the layout height and content position simultaneously:
        // 1. walk.height grows from 0 to ch (and shrinks back during hide),
        //    so the RoomInputBar border grows/shrinks smoothly.
        // 2. Balanced margins on editing_content slide it within the pane:
        //    margin.top pushes content below the clip boundary,
        //    margin.bottom compensates so the Fit height stays constant.
        //    The pane's show_bg provides the clipping.
        let ch = self.last_content_height;
        if self.slide > 0.001 {
            let offset = if ch > 0.0 {
                ch * self.slide as f64
            } else {
                10000.0
            };
            if let Some(mut ec) = editing_content.borrow_mut() {
                ec.walk.margin.top = offset;
                ec.walk.margin.bottom = -offset;
            }
            // Animate the layout height alongside the content slide,
            // so the RoomInputBar border grows/shrinks smoothly.
            if ch > 0.0 {
                walk.height = Size::Fixed((ch * (1.0 - self.slide as f64)).max(0.0));
            } else {
                walk.height = Size::Fixed(0.0);
            }
        } else {
            // Fully shown or not animating: reset margins.
            if let Some(mut ec) = editing_content.borrow_mut() {
                ec.walk.margin.top = 0.0;
                ec.walk.margin.bottom = 0.0;
            }
        }

        let step = self.view.draw_walk(cx, scope, walk);
        if step.is_done() && std::mem::take(&mut self.is_input_focus_pending) {
            self.mentionable_text_input(cx, ids!(editing_content.edit_text_input)).text_input_ref().set_key_focus(cx);
        }

        // Read area rect AFTER drawing to capture this frame's layout.
        let ec_height = editing_content.area().rect(cx).size.y;
        if ec_height > 0.0 {
            self.last_content_height = ec_height;
        }

        step
    }
}

impl EditingPane {
    fn hide(&mut self, cx: &mut Cx) {
        self.forget_rejected_edit();
        let input = self.mentionable_text_input(cx, ids!(editing_content.edit_text_input));
        input.cancel_dictation(cx);
        input.hide_popup(cx);
        self.is_input_focus_pending = false;
        self.is_animating_out = true;
        self.animator_play(cx, ids!(panel.hide));
        self.release_key_focus(cx);
        self.redraw(cx);
    }

    /// Takes the key focus away from this pane, which can't use it once it's hidden.
    fn release_key_focus(&self, cx: &mut Cx) {
        // Without this check, a pane that was never drawn would seem to have the key focus if nothing else does.
        if cx.key_focus().is_empty() { return }
        let edit_text_input = self.mentionable_text_input(cx, ids!(editing_content.edit_text_input)).text_input_ref();
        if edit_text_input.key_focus(cx)
            || self.button(cx, ids!(accept_button)).key_focus(cx)
            || self.button(cx, ids!(cancel_button)).key_focus(cx)
        {
            cx.set_key_focus(Area::Empty);
        }
    }

    /// Drops the rejected edit that this pane was shown with, if any, now that the user has sent it again or given up on it.
    fn forget_rejected_edit(&mut self) {
        if let Some(transaction_id) = self.info.as_mut().and_then(|info| info.rejected_edit_id.take()) {
            submit_async_request(MatrixRequest::ForgetRejectedEdit { transaction_id });
            // This timeline's next one can be shown now.
            SignalToUI::set_ui_signal();
        }
    }

    /// Returns `true` if this pane is currently being shown.
    pub fn is_currently_shown(&self, _cx: &mut Cx) -> bool {
        self.visible
    }

    /// Returns whether the user is in the middle of an edit, i.e., this pane is shown and isn't closing.
    pub fn is_editing(&self) -> bool {
        self.visible && !self.is_animating_out
    }

    /// Sets whether the edit in this pane can be sent. The pane stays shown either way,
    /// so the user never loses what they typed, and trying to send it tells them why they can't.
    pub fn set_submit_blocked(&mut self, is_blocked: bool) {
        self.is_submit_blocked = is_blocked;
    }

    /// Shows this pane to edit the given event again, with the text of an edit that was rejected.
    ///
    /// This works even if the event can't be edited anymore, e.g., because it was deleted,
    /// so that the user can still get at what they typed.
    pub fn show_rejected_edit(&mut self, cx: &mut Cx, event_tl_item: EventTimelineItem, edit: RejectedEdit) {
        let info = EditingPaneInfo {
            event_tl_item,
            timeline_kind: edit.timeline_kind,
            rejected_edit_id: Some(edit.transaction_id),
        };
        self.show_with_text(cx, info, &edit.text);
        self.mentionable_text_input(cx, ids!(editing_content.edit_text_input)).add_possible_mentions(&edit.mentions);
    }

    /// Call this when the result of an edit operation is received.
    ///
    /// This will handle the result, and either show a success message
    /// and hide this editing pane, or show an error message.
    pub fn handle_edit_result(
        &mut self,
        cx: &mut Cx,
        timeline_event_item_id: TimelineEventItemId,
        edit_result: Result<(), matrix_sdk_ui::timeline::Error>,
    ) {
        let Some(info) = self.info.as_ref() else {
            error!("Editing pane received and edit result but had no info set.");
            return;
        };
        if info.event_tl_item.identifier() != timeline_event_item_id {
            error!("Editing pane received an edit result for a different event.");
            return;
        }
        match edit_result {
            Ok(()) => {
                self.hide(cx);
            },
            Err(e) => {
                enqueue_popup_notification(
                    format!("Couldn't send your edit: {}", stringify_timeline_send_error(&e)),
                    PopupKind::Error,
                    None,
                );
            },
        }
    }

    /// Shows the editing pane and sets it up to edit the given `event`'s content.
    pub fn show(
        &mut self,
        cx: &mut Cx,
        event_tl_item: EventTimelineItem,
        timeline_kind: TimelineKind,
    ) {
        if !event_tl_item.is_editable() {
            enqueue_popup_notification(
                "That message cannot be edited.",
                PopupKind::Error,
                None,
            );
            return;
        }

        let Some(message) = event_tl_item.content().as_message() else {
            enqueue_popup_notification(
                "That message cannot be edited.",
                PopupKind::Error,
                Some(4.0),
            );
            return;
        };
        let text = utils::markdown_from_message(message.msgtype());
        self.show_with_text(cx, EditingPaneInfo { event_tl_item, timeline_kind, rejected_edit_id: None }, &text);
    }

    fn show_with_text(&mut self, cx: &mut Cx, info: EditingPaneInfo, text: &str) {
        // The user can start another edit while this pane is shown.
        self.forget_rejected_edit();
        self.info = Some(info);
        let edit_text_input = self.mentionable_text_input(cx, ids!(editing_content.edit_text_input));
        edit_text_input.set_text(cx, text);

        self.visible = true;
        self.is_animating_out = false;
        self.button(cx, ids!(accept_button)).reset_hover(cx);
        self.button(cx, ids!(cancel_button)).reset_hover(cx);
        self.animator_play(cx, ids!(panel.show));

        // Put the text input's cursor at the end of the message.
        let inner_text_input = edit_text_input.text_input_ref();
        let text_len = edit_text_input.text().len();
        inner_text_input.set_cursor(
            cx,
            Cursor { index: text_len, prefer_next_row: false },
            false,
        );
        // The text input can't take the key focus until it's drawn. Without a physical keyboard,
        // we leave it unfocused, since focusing it would pop up the on-screen keyboard.
        self.is_input_focus_pending = !has_only_soft_keyboard(cx);
        self.redraw(cx); 
    }

    /// Returns the state of this `EditingPane`, if any.
    pub fn save_state(&self) -> Option<EditingPaneState> {
        // A cancel already took effect even if navigation interrupts its hide animation.
        if self.is_animating_out {
            return None;
        }
        let info = self.info.as_ref()?;
        let mentionable_input = self.child_by_path(ids!(editing_content.edit_text_input)).as_mentionable_text_input();
        mentionable_input.release_microphone();
        Some(EditingPaneState {
            event_tl_item: info.event_tl_item.clone(),
            rejected_edit_id: info.rejected_edit_id.clone(),
            mentionable_input_state: mentionable_input.save_state(),
        })
    }

    /// Restores the state of this `EditingPane` from the given `editing_pane_state`.
    pub fn restore_state(
        &mut self,
        cx: &mut Cx,
        editing_pane_state: EditingPaneState,
        timeline_kind: TimelineKind,
    ) {
        let EditingPaneState { event_tl_item, rejected_edit_id, mentionable_input_state } = editing_pane_state;
        self.mentionable_text_input(cx, ids!(editing_content.edit_text_input))
            .restore_state(cx, mentionable_input_state);
        self.info = Some(EditingPaneInfo {
            event_tl_item,
            timeline_kind,
            rejected_edit_id,
        });
        self.visible = true;
        self.is_animating_out = false;
        self.button(cx, ids!(accept_button)).reset_hover(cx);
        self.button(cx, ids!(cancel_button)).reset_hover(cx);
        self.animator_play(cx, ids!(panel.show));
        self.redraw(cx);

        // In this function, we do not give key focus to the text input,
        // because we don't want the IME/soft keyboard to pop up immediately
        // when the user navigates back to a room they were previously editing a message in.
        // That soft-keyboard pop-up effect is jarring and unpleasant.
    }
}

impl EditingPaneRef {
    /// See [`EditingPane::is_currently_shown()`].
    pub fn is_currently_shown(&self, cx: &mut Cx) -> bool {
        let Some(inner) = self.borrow() else {
            return false;
        };
        inner.is_currently_shown(cx)
    }

    /// Returns the current slide value (0.0 = fully shown, 1.0 = fully hidden).
    pub fn slide(&self) -> f32 {
        self.borrow().map_or(1.0, |inner| inner.slide)
    }

    /// Returns the smallest height this pane can be while still showing a full line of its text input.
    pub fn get_min_height(&self, cx: &mut Cx) -> f64 {
        let Some(inner) = self.borrow() else { return 0.0 };
        let content_top = inner.view(cx, ids!(editing_content)).area().rect(cx).pos.y;
        let input = inner.mentionable_text_input(cx, ids!(editing_content.edit_text_input));
        let text_input_top = input.text_input_ref().area().rect(cx).pos.y;
        let margin_bottom = input.borrow().map_or(0.0, |input| input.walk.margin.bottom);
        text_input_top - content_top + input.speech_text_input_ref().get_min_text_input_height(cx) + margin_bottom
    }

    /// Leaves out our title if our room is too low for it, e.g., above a phone's keyboard.
    /// If that's not enough, the buttons move beside the text input.
    pub fn fit_into_room(&self, cx: &mut Cx, room_size: Vec2d) {
        let Some(inner) = self.borrow() else { return };
        let full_height = if room_size.x < MIN_WIDTH_FOR_ONE_ROW_HEADER { HEIGHT_WITH_TWO_ROW_HEADER } else { HEIGHT };
        let has_title = room_size.y >= full_height;
        let is_one_row = room_size.y < HEIGHT_WITHOUT_TITLE && room_size.x >= MIN_WIDTH_FOR_ONE_ROW;
        let content = inner.view(cx, ids!(editing_content));
        content.label(cx, ids!(title)).set_visible(cx, has_title);
        content.view(cx, ids!(line_below_header)).set_visible(cx, has_title);
        // The text input only takes the height that's left below the header, but at least one line of text.
        let (flow, max_height, margin) = if is_one_row {
            // These margins center a single line of text beside the buttons.
            (Flow::Overlay, Base::Full, Inset { left: 0.0, right: BUTTONS_WIDTH, top: 1.5, bottom: 11.5 })
        } else if has_title {
            (Flow::Down, Base::Unused, Inset { top: 5.0, bottom: 15.0, ..Inset::default() })
        } else {
            (Flow::Down, Base::Unused, Inset { bottom: 10.0, ..Inset::default() })
        };
        if let Some(mut content) = content.borrow_mut() {
            content.layout.flow = flow;
        }
        let text_input = content.mentionable_text_input(cx, ids!(edit_text_input));
        let speech_text_input = text_input.speech_text_input_ref();
        let height = if has_title { full_height } else { HEIGHT_WITHOUT_TITLE };
        speech_text_input.set_can_stack_buttons(cx, room_size.y >= height + STACKED_BUTTONS_HEIGHT);
        let min_height = speech_text_input.get_min_text_input_height(cx) + margin.height();
        if let Some(mut text_input) = text_input.borrow_mut() {
            text_input.walk.height = Size::Fit {
                min: Some(FitBound::Abs(min_height)),
                max: Some(FitBound::Rel { base: max_height, factor: 1.0 }),
            };
            text_input.walk.margin = margin;
        }
    }

    /// See [`EditingPane::handle_edit_result()`].
    pub fn handle_edit_result(
        &self,
        cx: &mut Cx,
        timeline_event_item_id: TimelineEventItemId,
        edit_result: Result<(), matrix_sdk_ui::timeline::Error>,
    ) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.handle_edit_result(cx, timeline_event_item_id, edit_result);
    }

    /// Returns whether the user has just saved or canceled their edit in this `EditingPane`.
    pub fn was_finished(&self, actions: &Actions) -> bool {
        matches!(
            actions.find_widget_action(self.widget_uid()).cast_ref(),
            EditingPaneAction::Finished,
        )
    }

    /// Returns whether this `EditingPane` was hidden by the given actions, i.e.,
    /// `true` if `actions` contains an [`EditingPaneAction::Hidden`] for this widget.
    pub fn was_hidden(&self, actions: &Actions) -> bool {
        matches!(
            actions.find_widget_action(self.widget_uid()).cast_ref(),
            EditingPaneAction::Hidden,
        )
    }

    /// See [`EditingPane::show()`].
    pub fn show(
        &self,
        cx: &mut Cx,
        event_tl_item: EventTimelineItem,
        timeline_kind: TimelineKind,
    ) {
        let Some(mut inner) = self.borrow_mut() else { return; };
        inner.show(cx, event_tl_item, timeline_kind);
    }

    /// See [`EditingPane::save_state()`].
    pub fn save_state(&self) -> Option<EditingPaneState> {
        self.borrow()?.save_state()
    }

    /// Restores the state of this `EditingPane` from the given `event_tl_item` and `text_input_state`.
    ///
    /// The arguments should be the result of a previous call to [`Self::save_state()`].
    pub fn restore_state(
        &self,
        cx: &mut Cx,
        editing_pane_state: EditingPaneState,
        timeline_kind: TimelineKind,
    ) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.restore_state(cx, editing_pane_state, timeline_kind);
    }

    /// See [`EditingPane::is_editing()`].
    pub fn is_editing(&self) -> bool {
        self.borrow().is_some_and(|inner| inner.is_editing())
    }

    /// See [`EditingPane::set_submit_blocked()`].
    pub fn set_submit_blocked(&self, is_blocked: bool) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.set_submit_blocked(is_blocked);
    }

    /// See [`EditingPane::show_rejected_edit()`].
    pub fn show_rejected_edit(&self, cx: &mut Cx, event_tl_item: EventTimelineItem, edit: RejectedEdit) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.show_rejected_edit(cx, event_tl_item, edit);
    }

    /// Returns whether this pane was shown with the rejected edit with the given ID.
    pub fn has_rejected_edit(&self, transaction_id: &TransactionId) -> bool {
        self.borrow().is_some_and(|inner| {
            inner.info.as_ref().is_some_and(|info| info.rejected_edit_id.as_deref() == Some(transaction_id))
        })
    }

    /// See [`EditingPane::forget_rejected_edit()`].
    pub fn forget_rejected_edit(&self) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.forget_rejected_edit();
    }

    /// Hides the editing pane immediately and clears its state without animating it out.
    ///
    /// This function *DOES NOT* emit an [`EditingPaneAction::Hidden`] action.
    pub fn force_reset_hide(&self, cx: &mut Cx) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.mentionable_text_input(cx, ids!(editing_content.edit_text_input))
            .cancel_dictation(cx);
        inner.mentionable_text_input(cx, ids!(editing_content.edit_text_input))
            .hide_popup(cx);
        inner.release_key_focus(cx);
        inner.visible = false;
        inner.animator_cut(cx, ids!(panel.hide));
        inner.is_animating_out = false;
        inner.info = None;
        // Reset editing_content margins in case we interrupted an animation.
        if let Some(mut ec) = inner.view(cx, ids!(editing_content)).borrow_mut() {
            ec.walk.margin.top = 0.0;
            ec.walk.margin.bottom = 0.0;
        }
        // Redraw all so the parent RoomInputBar restores the input_bar
        // height (its draw_walk reads the slide value, which is now 1.0).
        cx.redraw_all();
    }
}

/// The state of the EditingPane, used for saving/restoring its state.
pub struct EditingPaneState {
    event_tl_item: EventTimelineItem,
    rejected_edit_id: Option<OwnedTransactionId>,
    mentionable_input_state: MentionableTextInputState,
}

/// An edit of a message's text, before it's built into the edited content to send.
///
/// Building that content means parsing Markdown, so the background task
/// that sends the edit builds it with [`MessageEdit::into_content()`], not the UI thread.
#[derive(Clone, Debug)]
pub struct MessageEdit {
    /// The message before this edit, which keeps everything but its text.
    original: MessageType,
    /// The edited text, in Markdown.
    text: String,
    mentions: Mentions,
}

impl MessageEdit {
    /// Returns an edit of the given message's text, or `None` if that type of message can't be edited.
    fn new(original: &MessageType, text: String, mentions: Mentions) -> Option<Self> {
        matches!(
            original,
            MessageType::Text(_) | MessageType::Emote(_) | MessageType::Image(_)
                | MessageType::Audio(_) | MessageType::File(_) | MessageType::Video(_)
        ).then(|| Self { original: original.clone(), text, mentions })
    }

    /// Builds the edited content to send.
    ///
    /// This parses Markdown, so don't call it on the UI thread.
    pub fn into_content(self) -> EditedContent {
        /// Replaces a media message's caption with the given Markdown.
        fn set_caption(body: &mut String, formatted: &mut Option<FormattedBody>, markdown: &str) {
            *body = utils::plain_body_from_markdown(markdown);
            *formatted = utils::formatted_body_from_markdown(markdown);
        }

        let text = self.text.as_str();
        let msgtype = match self.original {
            // TODO: try to distinguish between plaintext, markdown, and html messages,
            //       For now, we just assume that all messages are markdown.
            //       But this is a problem, since the body of the text/emote message might not be markdown.

            // TODO: also handle "/html" or "/plain" prefixes, just like when sending new messages.
            MessageType::Emote(_) => utils::with_fixed_bodies(MessageType::emote_markdown(text)),
            // TODO: support adding/removing attachments.
            //       For now, we just support modifying the body/formatted body of the message.
            // TODO: once we update the matrix-sdk dependency, we can use the new
            //       `EditedContent::MediaCaption` variant to edit media messages captions only.
            MessageType::Image(mut image) => {
                set_caption(&mut image.body, &mut image.formatted, text);
                MessageType::Image(image)
            }
            MessageType::Audio(mut audio) => {
                set_caption(&mut audio.body, &mut audio.formatted, text);
                MessageType::Audio(audio)
            }
            MessageType::File(mut file) => {
                set_caption(&mut file.body, &mut file.formatted, text);
                MessageType::File(file)
            }
            MessageType::Video(mut video) => {
                set_caption(&mut video.body, &mut video.formatted, text);
                MessageType::Video(video)
            }
            // `new()` allows only text messages besides the types above.
            _ => utils::with_fixed_bodies(MessageType::text_markdown(text)),
        };
        let mut content = RoomMessageEventContentWithoutRelation::new(msgtype);
        // TODO: once we update the matrix-sdk dependency, also set the
        //       mentions on the EditedContent::MediaCaption variant.
        content.mentions = Some(self.mentions);
        EditedContent::RoomMessage(content)
    }
}
