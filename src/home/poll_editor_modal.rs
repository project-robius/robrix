//! A modal dialog for creating a new poll, or for editing a poll that nobody has voted in yet.

use makepad_widgets::{text::selection::Cursor, *};
use matrix_sdk::ruma::{
    UInt,
    events::poll::{
        start::PollKind,
        unstable_start::{NewUnstablePollStartEventContent, UnstablePollAnswer, UnstablePollAnswers, UnstablePollStartContentBlock},
    },
};
use matrix_sdk_ui::timeline::{PollState, TimelineEventItemId};
use rand::{Rng, distributions::Alphanumeric, thread_rng};

use crate::{
    LivePtr, widget_ref_from_live_ptr,
    sliding_sync::{MatrixRequest, TimelineKind, submit_async_request},
    utils::has_only_soft_keyboard,
};

/// The most answers that a poll can have.
const MAX_ANSWERS: usize = 20;
/// The fewest answers that a poll can have, since a poll with one answer isn't much of a poll.
const MIN_ANSWERS: usize = 2;

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    // A label above one of the form's fields.
    let FieldLabel = Label {
        width: Fill, height: Fit
        flow: Flow.Right{wrap: true}
        padding: 0
        margin: Inset{top: 18, bottom: 8}
        draw_text +: {
            text_style: mod.widgets.SETTINGS_BOLD_TEXT_STYLE {}
            color: (MESSAGE_TEXT_COLOR)
        }
    }

    // A short explanation beneath one of the form's fields.
    let FieldDescription = Label {
        width: Fill, height: Fit
        flow: Flow.Right{wrap: true}
        padding: 0
        margin: Inset{top: 6}
        draw_text +: {
            text_style: REGULAR_TEXT {font_size: 9.5}
            color: (COLOR_TEXT_MUTED)
        }
        text: ""
    }

    // A long question or answer wraps onto more lines, but Enter still goes to the next field.
    let FormTextInput = RobrixTextInput {
        is_multiline: true
        submit_on_enter: true
        draw_text +: {
            text_style: REGULAR_TEXT {font_size: 11}
            color: (COLOR_MODAL_INPUT_TEXT)
        }
    }

    let FormToggle = mod.widgets.RobrixSettingsToggle {
        margin: Inset{left: 0.5, top: 16.5, bottom: -1.5}
    }

    // The text inputs for each of a poll's answers, each one drawn from the `item` template.
    mod.widgets.PollAnswerInputs = #(PollAnswerInputs::register_widget(vm)) {
        width: Fill, height: Fit
        flow: Down
        spacing: 14
        padding: Inset{top: 3, bottom: 3}
        item: View {
            width: Fill, height: Fit
            flow: Right
            spacing: 8
            // Keeps the remove button beside the first line of an answer that wraps.
            align: Align{y: 0.0}

            answer_input := FormTextInput {
                empty_text: "Answer"
            }
            remove_answer_button := RobrixNeutralIconButton {
                // A button's default margin would push it below the top of the answer.
                margin: 0
                spacing: 0
                padding: 11
                draw_icon.svg: (ICON_CLOSE)
                icon_walk: Walk{width: 12, height: 12}
                text: ""
            }
        }
    }

    mod.widgets.PollEditorModal = set_type_default() do #(PollEditorModal::register_widget(vm)) {
        ..mod.widgets.SmallModal
        width: Fill {max: 540}
        submit_icon_color: (COLOR_TEXT_ON_ACCENT)
        submit_icon_color_disabled: (COLOR_FG_DISABLED)

        title := ModalTitle {
            margin: Inset{bottom: 12}
            text: "Create a Poll"
        }

        FieldLabel {
            margin: Inset{top: 0, bottom: 8}
            text: "Question"
        }
        question_input := FormTextInput {
            empty_text: "What would you like to ask?"
        }

        FieldLabel { text: "Answers" }
        answer_inputs := mod.widgets.PollAnswerInputs {}

        add_answer_button := RobrixIconButton {
            margin: Inset{top: 6, left: -2}
            padding: Inset{top: 8, bottom: 8, left: 8, right: 12}
            spacing: 6
            draw_bg +: {
                color: (COLOR_TRANSPARENT)
                color_hover: (COLOR_BG_ACCENT_TINT)
                color_down: (COLOR_BG_ACCENT_TINT_DOWN)
            }
            draw_icon.svg: (ICON_ADD)
            draw_icon.color: (COLOR_ACTIVE_PRIMARY_DARKER)
            icon_walk: Walk{width: 14, height: 14}
            draw_text +: {
                color: (COLOR_ACTIVE_PRIMARY_DARKER)
                color_hover: (COLOR_ACTIVE_PRIMARY_DARKER)
                color_down: (COLOR_ACTIVE_PRIMARY_DARKER)
                text_style: REGULAR_TEXT {font_size: 10.5}
            }
            text: "Add an answer"
        }

        multiple_choice_toggle := FormToggle { text: "Let people choose more than one answer" }

        disclosed_toggle := FormToggle { text: "Show the results before the poll ends" }
        FieldDescription { text: "People can see the results once they vote. Otherwise, nobody sees them until the poll ends." }

        error_label := ModalBody {
            visible: false
            margin: Inset{top: 15}
            draw_text +: { color: (COLOR_FG_DANGER_RED) }
            text: ""
        }

        buttons_view := ModalButtonsRow {
            cancel_button := RobrixNeutralIconButton {
                width: Fit{min: FitBound.Abs(120.0)}
                align: Align{x: 0.5, y: 0.5}
                padding: 15,
                draw_icon.svg: (ICON_FORBIDDEN)
                icon_walk: Walk{width: 16, height: 16, margin: Inset{left: -2, right: -1} }
                text: "Cancel"
            }

            submit_button := RobrixIconButton {
                width: Fit{min: FitBound.Abs(120.0)}
                align: Align{x: 0.5, y: 0.5}
                padding: 15,
                draw_icon.svg: (ICON_POLL)
                icon_walk: Walk{width: 16, height: 16, margin: Inset{left: -2, right: -1} }
                text: "Create Poll"
            }
        }
    }
}


/// Actions that open or close the [`PollEditorModal`], or say whether its edit to a poll was sent.
///
/// These are NOT widget actions.
#[derive(Clone, Debug)]
pub enum PollEditorModalAction {
    /// Opens the modal with an empty form, to create a new poll in the given room or thread.
    Create(TimelineKind),
    /// Opens the modal to edit the given poll, which nobody has voted in yet.
    Edit {
        timeline_kind: TimelineKind,
        timeline_event_item_id: TimelineEventItemId,
        poll: EditablePoll,
    },
    /// Says whether the edit to the given poll was sent, from the background worker.
    EditResult {
        timeline_event_item_id: TimelineEventItemId,
        result: Result<(), PollEditError>,
    },
    /// Closes the modal.
    Close,
}

/// Why an edit to a poll wasn't sent.
#[derive(Clone, Debug)]
pub enum PollEditError {
    /// The poll ended while its creator was editing it.
    Ended,
    /// Someone voted in the poll while its creator was editing it.
    HasVotes,
    /// The edit couldn't be sent, for the given reason.
    Failed(String),
}

impl std::fmt::Display for PollEditError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Ended => f.write_str("Your changes weren't saved, because the poll ended while you were editing it."),
            Self::HasVotes => f.write_str(
                "Your changes weren't saved, because someone voted in the poll while you were editing it. \
                A poll can't be changed once people have voted, since that could change what their votes mean."
            ),
            Self::Failed(reason) => write!(f, "Your changes weren't saved: {reason}"),
        }
    }
}

/// The parts of a poll that its creator can choose.
#[derive(Clone, Debug, Default)]
pub struct EditablePoll {
    pub question: String,
    /// Each answer's ID and text.
    pub answers: Vec<(String, String)>,
    /// The most answers that a voter may choose.
    pub max_selections: usize,
    pub is_disclosed: bool,
}

impl EditablePoll {
    pub fn new(poll: &PollState) -> Self {
        let results = poll.results();
        Self {
            question: results.question,
            answers: results.answers.into_iter().map(|answer| (answer.id, answer.text)).collect(),
            max_selections: usize::try_from(results.max_selections).unwrap_or(usize::MAX),
            is_disclosed: matches!(results.kind, PollKind::Disclosed),
        }
    }
}

/// Returns a poll's plain-text fallback, for clients that can't show polls: its question and numbered answers.
pub fn poll_fallback_text<'a>(question: &str, answers: impl IntoIterator<Item = &'a str>) -> String {
    let mut text = question.to_owned();
    for (i, answer) in answers.into_iter().enumerate() {
        text.push_str(&format!("\n{}. {answer}", i + 1));
    }
    text
}

/// Returns a new random ID for a poll answer.
fn new_answer_id() -> String {
    thread_rng().sample_iter(&Alphanumeric).take(16).map(char::from).collect()
}

/// Gives a new ID to each of an edited poll's answers whose text the user changed.
///
/// Votes name answers by ID, so if a vote for an answer's old text arrived after the edit,
/// it would count for the new text. With a new ID, that vote is discarded instead,
/// and the voter can vote again.
fn renew_changed_answer_ids(answers: Vec<(String, String)>, original_answers: &[(String, String)]) -> Vec<(String, String)> {
    answers.into_iter()
        .map(|(id, text)| {
            let is_changed = original_answers.iter()
                .find(|(original_id, _)| *original_id == id)
                .is_some_and(|(_, original_text)| original_text.trim() != text);
            if is_changed { (new_answer_id(), text) } else { (id, text) }
        })
        .collect()
}


/// One answer's row in a [`PollAnswerInputs`].
struct AnswerRow {
    view: ViewRef,
    /// The answer's ID, which an edited poll's answers keep.
    id: String,
}

/// The text inputs for each of a poll's answers, which the user can add to and remove from.
#[derive(Script, Widget)]
pub struct PollAnswerInputs {
    #[uid] uid: WidgetUid,
    #[source] source: ScriptObjectRef,
    #[redraw] #[rust] area: Area,
    #[walk] walk: Walk,
    #[layout] layout: Layout,
    /// The template for each answer's row.
    #[live] item: Option<LivePtr>,
    #[rust] rows: Vec<AnswerRow>,
    /// Whether to rebuild the rows at the next draw, e.g., after a script reload changed our template.
    #[rust] needs_rebuild: bool,
    /// The answer to put the key focus in once it's drawn, since a new answer can't take it before that.
    #[rust] focus_on_draw: Option<usize>,
}

impl ScriptHook for PollAnswerInputs {
    fn on_after_reload(&mut self, _vm: &mut ScriptVm) {
        self.needs_rebuild = true;
    }
}

impl Widget for PollAnswerInputs {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        for row in &self.rows {
            row.view.handle_event(cx, event, scope);
        }
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        if self.needs_rebuild {
            // Rebuild the rows from the new template, keeping what the user typed.
            self.needs_rebuild = false;
            let answers: Vec<(String, String)> = self.rows.iter()
                .map(|row| (row.id.clone(), row.view.text_input(cx, ids!(answer_input)).text()))
                .collect();
            self.set_answers(cx, answers);
        }
        cx.begin_turtle(walk, self.layout);
        for row in self.rows.iter_mut() {
            let _ = row.view.draw(cx, scope);
        }
        cx.end_turtle_with_area(&mut self.area);
        if let Some(row) = self.focus_on_draw.take().and_then(|index| self.rows.get(index)) {
            row.view.text_input(cx, ids!(answer_input)).set_key_focus(cx);
        }
        DrawStep::done()
    }
}

impl PollAnswerInputs {
    /// Replaces all of the rows with the given answers, each an ID and text.
    fn set_answers(&mut self, cx: &mut Cx, answers: Vec<(String, String)>) {
        self.rows.clear();
        for (id, text) in answers {
            self.push_row(cx, id, &text);
        }
        self.update_remove_buttons(cx);
        self.redraw(cx);
    }

    fn push_row(&mut self, cx: &mut Cx, id: String, text: &str) {
        let view = widget_ref_from_live_ptr(cx, self.item).as_view();
        view.text_input(cx, ids!(answer_input)).set_text(cx, text);
        self.rows.push(AnswerRow { view, id });
    }

    /// Adds an empty answer at the end and focuses it, unless the poll already has as many answers as it can.
    fn add_answer(&mut self, cx: &mut Cx) {
        if self.rows.len() >= MAX_ANSWERS {
            return;
        }
        self.push_row(cx, new_answer_id(), "");
        self.update_remove_buttons(cx);
        self.focus(cx, self.rows.len() - 1);
        self.redraw(cx);
    }

    /// Removes the answer at `index`, though a poll always keeps at least [`MIN_ANSWERS`].
    fn remove_answer(&mut self, cx: &mut Cx, index: usize) {
        if self.rows.len() <= MIN_ANSWERS || index >= self.rows.len() {
            return;
        }
        self.rows.remove(index);
        self.update_remove_buttons(cx);
        self.redraw(cx);
    }

    /// Puts the key focus in the answer at `index`, once it's drawn.
    fn focus(&mut self, cx: &mut Cx, index: usize) {
        self.focus_on_draw = Some(index);
        self.redraw(cx);
    }

    /// Only shows the buttons to remove answers if there are more than the fewest a poll can have.
    fn update_remove_buttons(&self, cx: &mut Cx) {
        let can_remove = self.rows.len() > MIN_ANSWERS;
        for row in &self.rows {
            let button = row.view.button(cx, ids!(remove_answer_button));
            button.set_visible(cx, can_remove);
            button.reset_hover(cx);
        }
    }

    /// Returns each answer's ID and trimmed text, skipping any blank answers.
    fn answers(&self, cx: &mut Cx) -> Vec<(String, String)> {
        self.rows.iter()
            .map(|row| (row.id.clone(), row.view.text_input(cx, ids!(answer_input)).text().trim().to_owned()))
            .filter(|(_, text)| !text.is_empty())
            .collect()
    }

    /// Handles the user removing an answer, or pressing Enter in one to go to the next.
    ///
    /// Returns whether the number of answers changed.
    fn handle_actions(&mut self, cx: &mut Cx, actions: &Actions) -> bool {
        for index in 0..self.rows.len() {
            let row = &self.rows[index].view;
            if row.button(cx, ids!(remove_answer_button)).clicked(actions) {
                self.remove_answer(cx, index);
                return true;
            }
            if pressed_enter(cx, &row.text_input(cx, ids!(answer_input)), actions) {
                if index + 1 < self.rows.len() {
                    self.focus(cx, index + 1);
                } else if self.rows.len() < MAX_ANSWERS {
                    self.add_answer(cx);
                    return true;
                }
                return false;
            }
        }
        false
    }
}

/// Returns whether the user pressed Enter in `input`, the question's or an answer's, to go to the next field.
///
/// Those inputs are multi-line so that long text wraps, but a phone's keyboard can't press Enter
/// in a multi-line input, only type a line break. So without a physical keyboard, a line break
/// that the user just typed counts as Enter, and is taken back out.
fn pressed_enter(cx: &mut Cx, input: &TextInputRef, actions: &Actions) -> bool {
    if input.returned(actions).is_some() {
        return true;
    }
    if input.changed(actions).is_none() || !has_only_soft_keyboard(cx) {
        return false;
    }
    // A line break that was just typed is right before the cursor. If there's another one,
    // the text already had more than one line (pasted, or from another app), so leave it be.
    let text = input.text();
    let cursor = input.cursor().index;
    let typed_line_break = text.matches('\n').count() == 1
        && text.get(..cursor).is_some_and(|before| before.ends_with('\n'));
    typed_line_break && input.replace_range(cx, cursor - 1..cursor, "", UndoGroup::New).is_ok()
}

impl PollAnswerInputsRef {
    fn set_answers(&self, cx: &mut Cx, answers: Vec<(String, String)>) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.set_answers(cx, answers);
    }

    fn add_answer(&self, cx: &mut Cx) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.add_answer(cx);
    }

    fn focus(&self, cx: &mut Cx, index: usize) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.focus(cx, index);
    }

    fn len(&self) -> usize {
        self.borrow().map_or(0, |inner| inner.rows.len())
    }

    fn answers(&self, cx: &mut Cx) -> Vec<(String, String)> {
        self.borrow().map(|inner| inner.answers(cx)).unwrap_or_default()
    }

    fn handle_actions(&self, cx: &mut Cx, actions: &Actions) -> bool {
        let Some(mut inner) = self.borrow_mut() else { return false };
        inner.handle_actions(cx, actions)
    }
}


/// A modal dialog for creating a new poll, or for editing a poll that nobody has voted in yet.
#[derive(Script, ScriptHook, Widget)]
pub struct PollEditorModal {
    #[source] source: ScriptObjectRef,
    #[deref] view: View,
    /// The color of the submit button's icon, which has no disabled color of its own.
    #[live] submit_icon_color: Vec4f,
    #[live] submit_icon_color_disabled: Vec4f,
    /// The room or thread that the poll is in.
    #[rust] timeline_kind: Option<TimelineKind>,
    /// The poll being edited, or `None` for a new poll.
    #[rust] editing: Option<PollBeingEdited>,
    /// Whether to put the key focus in the question once it's drawn, since it can't take it before that.
    #[rust] is_question_focus_pending: bool,
}

/// The poll that a [`PollEditorModal`] is editing.
struct PollBeingEdited {
    timeline_event_item_id: TimelineEventItemId,
    /// The most answers that its voters could choose.
    max_selections: usize,
    /// Its answers before the user edited them, each an ID and text.
    answers: Vec<(String, String)>,
    /// Whether its edit went to the background worker, which hasn't yet said whether the edit was sent.
    is_saving: bool,
}

impl Widget for PollEditorModal {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        self.view.handle_event(cx, event, scope);
        self.widget_match_event(cx, event, scope);
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        let step = self.view.draw_walk(cx, scope, walk);
        if std::mem::take(&mut self.is_question_focus_pending) {
            self.view.text_input(cx, ids!(question_input)).set_key_focus(cx);
        }
        step
    }
}

impl WidgetMatchEvent for PollEditorModal {
    fn handle_actions(&mut self, cx: &mut Cx, actions: &Actions, _scope: &mut Scope) {
        if self.view.button(cx, ids!(cancel_button)).clicked(actions) {
            cx.action(PollEditorModalAction::Close);
            return;
        }

        let answer_inputs = self.view.poll_answer_inputs(cx, ids!(answer_inputs));
        if answer_inputs.handle_actions(cx, actions) {
            self.update_add_answer_button(cx);
        }
        if self.view.button(cx, ids!(add_answer_button)).clicked(actions) {
            answer_inputs.add_answer(cx);
            self.update_add_answer_button(cx);
        }
        // Pressing Enter in the question goes to the first answer.
        if pressed_enter(cx, &self.view.text_input(cx, ids!(question_input)), actions) {
            answer_inputs.focus(cx, 0);
        }

        if self.view.button(cx, ids!(submit_button)).clicked(actions) {
            self.submit(cx);
        }
    }
}

impl PollEditorModal {
    /// Shows an empty form for a new poll in `timeline_kind`, or a filled-in form for the given poll.
    fn show(&mut self, cx: &mut Cx, timeline_kind: TimelineKind, existing_poll: Option<(TimelineEventItemId, EditablePoll)>) {
        self.timeline_kind = Some(timeline_kind);
        let is_editing = existing_poll.is_some();
        let (poll, editing) = match existing_poll {
            Some((timeline_event_item_id, poll)) => {
                let editing = PollBeingEdited {
                    timeline_event_item_id,
                    max_selections: poll.max_selections,
                    answers: poll.answers.clone(),
                    is_saving: false,
                };
                (poll, Some(editing))
            }
            None => (
                EditablePoll {
                    answers: (0..MIN_ANSWERS).map(|_| (new_answer_id(), String::new())).collect(),
                    max_selections: 1,
                    ..Default::default()
                },
                None,
            ),
        };
        self.editing = editing;

        self.view.label(cx, ids!(title)).set_text(cx, if is_editing { "Edit Poll" } else { "Create a Poll" });
        let submit_button = self.view.button(cx, ids!(submit_button));
        submit_button.set_text(cx, if is_editing { "Save Changes" } else { "Create Poll" });
        // An earlier edit that couldn't be saved may have disabled this button.
        self.set_submit_button_enabled(cx, true);
        let question_input = self.view.text_input(cx, ids!(question_input));
        question_input.set_text(cx, &poll.question);
        // Like editing a message, so the user can add to the end of the question right away.
        question_input.set_cursor(cx, Cursor { index: poll.question.len(), prefer_next_row: false }, false);
        self.view.poll_answer_inputs(cx, ids!(answer_inputs)).set_answers(cx, poll.answers);
        self.view.check_box(cx, ids!(multiple_choice_toggle)).set_active(cx, poll.max_selections > 1, Animate::No);
        self.view.check_box(cx, ids!(disclosed_toggle)).set_active(cx, poll.is_disclosed, Animate::No);
        self.view.label(cx, ids!(error_label)).set_visible(cx, false);
        self.update_add_answer_button(cx);
        for button in [ids!(cancel_button), ids!(submit_button), ids!(add_answer_button)] {
            self.view.button(cx, button).reset_hover(cx);
        }
        // On a touchscreen, focusing the question would pop up a keyboard that covers most of the form.
        self.is_question_focus_pending = !has_only_soft_keyboard(cx);
        self.redraw(cx);
    }

    /// Hides the "Add an answer" button once the poll has as many answers as it can.
    fn update_add_answer_button(&mut self, cx: &mut Cx) {
        let num_answers = self.view.poll_answer_inputs(cx, ids!(answer_inputs)).len();
        let add_answer_button = self.view.button(cx, ids!(add_answer_button));
        add_answer_button.set_visible(cx, num_answers < MAX_ANSWERS);
        add_answer_button.reset_hover(cx);
        self.redraw(cx);
    }

    fn show_error(&mut self, cx: &mut Cx, error: &str) {
        let error_label = self.view.label(cx, ids!(error_label));
        error_label.set_text(cx, error);
        error_label.set_visible(cx, true);
        self.redraw(cx);
    }

    /// Sends the new poll and closes the modal, or sends the edit to the existing poll
    /// and waits to hear whether it was sent.
    fn submit(&mut self, cx: &mut Cx) {
        if self.editing.as_ref().is_some_and(|editing| editing.is_saving) {
            return;
        }
        let Some(timeline_kind) = self.timeline_kind.clone() else { return };
        let question_input = self.view.text_input(cx, ids!(question_input));
        let question = question_input.text().trim().to_owned();
        if question.is_empty() {
            self.show_error(cx, "Please enter a question.");
            question_input.set_key_focus(cx);
            return;
        }
        let answers = self.view.poll_answer_inputs(cx, ids!(answer_inputs)).answers(cx);
        if answers.len() < MIN_ANSWERS {
            self.show_error(cx, "Please enter at least two answers.");
            return;
        }
        let answers = match &self.editing {
            Some(editing) => renew_changed_answer_ids(answers, &editing.answers),
            None => answers,
        };

        let fallback_text = poll_fallback_text(&question, answers.iter().map(|(_, text)| text.as_str()));
        let num_answers = answers.len();
        let Ok(poll_answers) = UnstablePollAnswers::try_from(
            answers.into_iter().map(|(id, text)| UnstablePollAnswer::new(id, text)).collect::<Vec<_>>()
        ) else {
            self.show_error(cx, &format!("A poll can have between {MIN_ANSWERS} and {MAX_ANSWERS} answers."));
            return;
        };
        let mut poll = UnstablePollStartContentBlock::new(question, poll_answers);
        poll.kind = if self.view.check_box(cx, ids!(disclosed_toggle)).active(cx) {
            PollKind::Disclosed
        } else {
            PollKind::Undisclosed
        };
        // A multiple-choice poll lets voters choose any of its answers, unless an edited poll had a lower limit.
        let max_selections = if self.view.check_box(cx, ids!(multiple_choice_toggle)).active(cx) {
            match &self.editing {
                Some(editing) if (2..num_answers).contains(&editing.max_selections) => editing.max_selections,
                _ => num_answers,
            }
        } else {
            1
        };
        poll.max_selections = UInt::new(max_selections as u64).unwrap_or(UInt::from(1u32));

        let Some(editing) = self.editing.as_mut() else {
            submit_async_request(MatrixRequest::SendPoll {
                timeline_kind,
                poll: NewUnstablePollStartEventContent::plain_text(fallback_text, poll),
            });
            cx.action(PollEditorModalAction::Close);
            return;
        };
        submit_async_request(MatrixRequest::EditPoll {
            timeline_kind,
            timeline_event_item_id: editing.timeline_event_item_id.clone(),
            fallback_text,
            poll,
        });
        // Stay open until we hear whether the edit was sent, so if it wasn't, the user can see why
        // without losing their changes.
        editing.is_saving = true;
        self.view.button(cx, ids!(submit_button)).set_text(cx, "Saving…");
        self.set_submit_button_enabled(cx, false);
        self.view.label(cx, ids!(error_label)).set_visible(cx, false);
        self.redraw(cx);
    }

    /// Closes this modal if its edit was sent, or shows why it wasn't.
    fn handle_edit_result(&mut self, cx: &mut Cx, result: Result<(), PollEditError>) {
        let Some(editing) = self.editing.as_mut() else { return };
        editing.is_saving = false;
        self.view.button(cx, ids!(submit_button)).set_text(cx, "Save Changes");
        match result {
            Ok(()) => cx.action(PollEditorModalAction::Close),
            Err(error) => {
                // Saving again can't work once the poll has ended or anyone has voted in it.
                self.set_submit_button_enabled(cx, matches!(error, PollEditError::Failed(_)));
                self.show_error(cx, &error.to_string());
            }
        }
    }

    /// Sets whether the submit button can be clicked, and makes it look that way too.
    fn set_submit_button_enabled(&mut self, cx: &mut Cx, is_enabled: bool) {
        let button = self.view.button(cx, ids!(submit_button));
        button.set_enabled(cx, is_enabled);
        button.set_disabled(cx, !is_enabled);
        if let Some(mut button) = button.borrow_mut() {
            button.draw_icon.color = if is_enabled { self.submit_icon_color } else { self.submit_icon_color_disabled };
        }
    }
}

impl PollEditorModalRef {
    /// Shows an empty form for a new poll in `timeline_kind`, or a filled-in form for the given poll.
    pub fn show(&self, cx: &mut Cx, timeline_kind: TimelineKind, existing_poll: Option<(TimelineEventItemId, EditablePoll)>) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.show(cx, timeline_kind, existing_poll);
    }

    /// Returns whether this modal is waiting to hear whether its edit to the given poll was sent.
    pub fn is_saving(&self, timeline_event_item_id: &TimelineEventItemId) -> bool {
        self.borrow().is_some_and(|inner| inner.editing.as_ref().is_some_and(|editing|
            editing.is_saving && editing.timeline_event_item_id == *timeline_event_item_id
        ))
    }

    /// Closes this modal if its edit was sent, or shows why it wasn't.
    pub fn handle_edit_result(&self, cx: &mut Cx, result: Result<(), PollEditError>) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.handle_edit_result(cx, result);
    }
}
