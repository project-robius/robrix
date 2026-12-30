//! A modal dialog for creating a new poll, or for editing one of the user's polls.

use std::collections::HashSet;

use makepad_widgets::{text::selection::Cursor, *};
use matrix_sdk::ruma::{
    OwnedUserId, UInt, UserId,
    events::poll::{
        start::PollKind,
        unstable_start::{NewUnstablePollStartEventContent, UnstablePollAnswer, UnstablePollAnswers, UnstablePollStartContentBlock},
    },
};
use matrix_sdk_ui::timeline::{PollResult, PollState, TimelineEventItemId};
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
            text: "Create a Poll"
        }

        // The form, which makes way for `confirm_label` while the user confirms what saving would do to the votes.
        form_view := View {
            width: Fill, height: Fit
            flow: Down

            // When editing a poll that people have voted in, says what changing it does to their votes.
            votes_notice := ModalWarning {
                padding: 0
                margin: Inset{top: 0, bottom: 18}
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

            multiple_choice_toggle := FormToggle { text: "Allow more than one answer" }

            disclosed_toggle := FormToggle { text: "Show results before the poll ends" }
            FieldDescription { text: "People can see the results once they vote. Otherwise, nobody sees them until the poll ends." }
        }

        // What saving the user's changes would do to other people's votes, which the user must confirm.
        confirm_label := ModalBody {
            visible: false
            padding: 0
            text: ""
        }

        error_label := ModalBody {
            visible: false
            // Lines up with the form, like `votes_notice`.
            padding: 0
            margin: Inset{top: 18}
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

            // Takes the cancel button's place while the user confirms what saving would do to the votes.
            back_button := RobrixNeutralIconButton {
                visible: false
                width: Fit{min: FitBound.Abs(120.0)}
                align: Align{x: 0.5, y: 0.5}
                padding: 15,
                draw_icon.svg: (ICON_ARROW_LEFT)
                icon_walk: Walk{width: 16, height: 16, margin: Inset{left: -2, right: -1} }
                text: "Go Back"
            }

            submit_button := RobrixIconButton {
                width: Fit{min: FitBound.Abs(120.0)}
                align: Align{x: 0.5, y: 0.5}
                padding: 15,
                draw_icon.svg: (ICON_POLL)
                icon_walk: Walk{width: 16, height: 16, margin: Inset{left: -2, right: -1} }
                text: "Create Poll"
            }

            // Takes the submit button's place while the user confirms what saving would do to the votes.
            save_anyway_button := RobrixNegativeIconButton {
                visible: false
                width: Fit{min: FitBound.Abs(120.0)}
                align: Align{x: 0.5, y: 0.5}
                padding: 15,
                draw_icon.svg: (ICON_POLL)
                icon_walk: Walk{width: 16, height: 16, margin: Inset{left: -2, right: -1} }
                text: "Save Anyway"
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
    /// Opens the modal to edit the given poll, which is one of the user's own.
    Edit {
        timeline_kind: TimelineKind,
        timeline_event_item_id: TimelineEventItemId,
        poll: EditablePoll,
        /// The user's earlier edit of this poll if that was rejected, which the form starts with instead.
        rejected_edit: Option<EditablePoll>,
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
    /// Other people voted in the poll while its creator was editing it, when nobody else had voted before,
    /// and the edit would clear or change the meaning of their votes, which its creator wasn't asked to confirm.
    /// Holds who has voted now.
    GotVotes(PollVoters),
    /// The edit couldn't be sent, for the given reason.
    Failed(String),
}

impl std::fmt::Display for PollEditError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Ended => f.write_str("Your changes weren't saved, because the poll ended while you were editing it."),
            Self::GotVotes(_) => f.write_str("Your changes weren't saved, because someone voted in the poll while you were editing it."),
            Self::Failed(reason) => write!(f, "Your changes weren't saved: {reason}"),
        }
    }
}

/// Who has voted in a poll, as far as its editor needs to know.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PollVoters {
    /// How many people other than the current user have voted.
    pub others: usize,
    /// Whether the current user has voted.
    pub includes_user: bool,
}

impl PollVoters {
    /// Returns who has voted, according to the given poll results.
    ///
    /// Like the poll itself, this only counts each voter's latest vote, and not if they took it back.
    pub fn new(results: &PollResult, own_user_id: &UserId) -> Self {
        let voters: HashSet<&OwnedUserId> = results.votes.values().flatten().collect();
        let includes_user = voters.iter().any(|voter| own_user_id == *voter);
        Self {
            others: voters.len() - includes_user as usize,
            includes_user,
        }
    }
}

/// The parts of a poll that its creator can choose, and who has voted in it.
#[derive(Clone, Debug, Default)]
pub struct EditablePoll {
    pub question: String,
    /// Each answer's ID and text.
    pub answers: Vec<(String, String)>,
    /// The most answers that a voter may choose.
    pub max_selections: usize,
    pub is_disclosed: bool,
    pub voters: PollVoters,
}

impl EditablePoll {
    /// Returns the given poll as `own_user_id` can edit it.
    pub fn new(poll: &PollState, own_user_id: &UserId) -> Self {
        let results = poll.results();
        let voters = PollVoters::new(&results, own_user_id);
        Self {
            question: results.question,
            answers: results.answers.into_iter().map(|answer| (answer.id, answer.text)).collect(),
            max_selections: usize::try_from(results.max_selections).unwrap_or(usize::MAX),
            is_disclosed: matches!(results.kind, PollKind::Disclosed),
            voters,
        }
    }
}

impl From<UnstablePollStartContentBlock> for EditablePoll {
    fn from(poll: UnstablePollStartContentBlock) -> Self {
        Self {
            question: poll.question.text,
            answers: poll.answers.iter().map(|answer| (answer.id.clone(), answer.text.clone())).collect(),
            max_selections: usize::try_from(poll.max_selections).unwrap_or(usize::MAX),
            is_disclosed: matches!(poll.kind, PollKind::Disclosed),
            voters: PollVoters::default(),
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
/// Votes name answers by ID, so a vote for an answer's old text, whether it was sent before the edit
/// or arrives after it, would count for the new text. With a new ID, that vote is discarded instead,
/// and the voter can vote again. Since a vote that names an answer the poll doesn't have
/// doesn't count at all (MSC3381), this clears the rest of that voter's vote too.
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

/// The changes in an edit to a poll that matter to the people who have voted in it.
#[derive(Debug, Default)]
struct EditEffects {
    /// How many answers the user reworded, which clears the vote of everyone who chose them
    /// (see [`renew_changed_answer_ids()`]).
    reworded_answers: usize,
    /// How many answers the user removed, which also clears the vote of everyone who chose them.
    removed_answers: usize,
    /// Whether the user changed the question, which leaves everyone's votes as they are.
    changed_question: bool,
    /// Whether voters could choose more than one answer before, but only one now,
    /// after which only the first answer in each vote counts (MSC3381).
    became_single_choice: bool,
}

impl EditEffects {
    /// Compares the poll being edited with the given question, answers (each an ID and trimmed text,
    /// before [`renew_changed_answer_ids()`]), and the most answers that a voter may choose.
    fn new(original: &PollBeingEdited, question: &str, answers: &[(String, String)], max_selections: usize) -> Self {
        let mut effects = Self {
            changed_question: question != original.question.trim(),
            became_single_choice: original.max_selections > 1 && max_selections <= 1,
            ..Default::default()
        };
        for (original_id, original_text) in &original.answers {
            match answers.iter().find(|(id, _)| id == original_id) {
                Some((_, text)) if text != original_text.trim() => effects.reworded_answers += 1,
                Some(_) => {}
                None => effects.removed_answers += 1,
            }
        }
        effects
    }

    fn is_empty(&self) -> bool {
        self.reworded_answers == 0 && self.removed_answers == 0 && !self.changed_question && !self.became_single_choice
    }
}

/// Returns who has voted, e.g., "3 people have voted in this poll."
fn voters_text(voters: PollVoters) -> String {
    match (voters.includes_user, voters.others) {
        (false, 1) => "1 person has voted in this poll.".into(),
        (false, others) => format!("{others} people have voted in this poll."),
        (true, 0) => "You've voted in this poll.".into(),
        (true, 1) => "You and 1 other person have voted in this poll.".into(),
        (true, others) => format!("You and {others} others have voted in this poll."),
    }
}

/// Returns the notice above an edited poll's form, which says what changing the poll does to its votes,
/// or `None` if nobody has voted in it.
fn votes_notice_text(voters: PollVoters) -> Option<String> {
    let consequences = match voters {
        PollVoters { others: 0, includes_user: false } => return None,
        PollVoters { others: 0, includes_user: true } =>
            "Rewording or removing an answer you chose clears your vote, but changing the question keeps it.",
        _ => "Rewording or removing an answer clears the vote of everyone who chose it, \
            but changing the question keeps everyone's votes.",
    };
    Some(format!("{} {consequences}", voters_text(voters)))
}

/// Returns what saving an edit with the given effects would do to other people's votes,
/// which the user must confirm first, or `None` if there's nothing to confirm.
fn confirmation_text(voters: PollVoters, effects: &EditEffects) -> Option<String> {
    if voters.others == 0 || effects.is_empty() {
        return None;
    }
    // Each effect gets its own paragraph.
    let mut text = voters_text(voters);
    let changed_answers = effects.reworded_answers + effects.removed_answers;
    if changed_answers > 0 {
        let changes = match (effects.reworded_answers, effects.removed_answers) {
            (reworded, 0) => format!("reworded {}", answers_text(reworded)),
            (0, removed) => format!("removed {}", answers_text(removed)),
            (1, 1) => "reworded one answer and removed another".into(),
            (reworded, 1) => format!("reworded {} and removed one", answers_text(reworded)),
            (reworded, removed) => format!("reworded {} and removed {removed}", answers_text(reworded)),
        };
        let chosen = match changed_answers {
            1 => "it",
            2 => "either of them",
            _ => "any of them",
        };
        text.push_str(&format!("\n\nYou {changes}, so everyone who chose {chosen} will have their vote cleared and need to vote again."));
    }
    if effects.changed_question {
        text.push_str("\n\nYou changed the question, but everyone's votes will stay as they are, so make sure they still fit the new question.");
    }
    if effects.became_single_choice {
        text.push_str("\n\nNow that people can choose only one answer, anyone who chose more than one will have only one of them counted.");
    }
    Some(text)
}

/// Returns "an answer" or "N answers".
fn answers_text(count: usize) -> String {
    if count == 1 { "an answer".into() } else { format!("{count} answers") }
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


/// A modal dialog for creating a new poll, or for editing one of the user's polls.
///
/// A poll can be edited even after people have voted in it, which MSC3381 allows.
/// The editor says what the user's changes would do to their votes, and asks the user to confirm
/// any changes that would clear other people's votes or change what they mean.
#[derive(Script, Widget)]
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
    /// Whether to scroll down to the error once it's drawn, since only then do we know how far down it is.
    #[rust] is_error_scroll_pending: bool,
    /// Where the form was scrolled to when the user was asked to confirm what saving would do to the votes,
    /// to return to if the user goes back to the form.
    #[rust] form_scroll_pos: Vec2d,
}

impl ScriptHook for PollEditorModal {
    fn on_after_reload(&mut self, vm: &mut ScriptVm) {
        // A theme switch or a rotation resets the icon of a disabled button, so we set it again.
        vm.with_cx_mut(|cx| {
            if self.view.button(cx, ids!(submit_button)).disabled(cx) {
                self.set_submit_button_enabled(cx, false);
            }
        });
    }
}

/// The poll that a [`PollEditorModal`] is editing.
struct PollBeingEdited {
    timeline_event_item_id: TimelineEventItemId,
    /// Its question before the user edited it.
    question: String,
    /// The most answers that its voters could choose.
    max_selections: usize,
    /// Its answers before the user edited them, each an ID and text.
    answers: Vec<(String, String)>,
    /// Who had voted in it, the last we heard.
    voters: PollVoters,
    /// What saving the user's changes would do to other people's votes, while the user is being asked to confirm that.
    confirmation: Option<String>,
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
        if std::mem::take(&mut self.is_error_scroll_pending) {
            let max_scroll_pos = self.view.max_scroll_pos();
            if self.view.scroll_pos() != max_scroll_pos {
                self.view.set_scroll_pos(cx, max_scroll_pos);
                cx.redraw_area_in_draw(self.view.area());
            }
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

        if self.view.button(cx, ids!(back_button)).clicked(actions) {
            self.hide_confirmation(cx);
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
            self.submit(cx, false);
        }
        if self.view.button(cx, ids!(save_anyway_button)).clicked(actions) {
            self.submit(cx, true);
        }
    }
}

impl PollEditorModal {
    /// Shows an empty form for a new poll in `timeline_kind`, or a form for the given poll,
    /// filled in with `rejected_edit` if there is one, and otherwise with that poll.
    fn show(
        &mut self,
        cx: &mut Cx,
        timeline_kind: TimelineKind,
        existing_poll: Option<(TimelineEventItemId, EditablePoll)>,
        rejected_edit: Option<EditablePoll>,
    ) {
        self.timeline_kind = Some(timeline_kind);
        let is_editing = existing_poll.is_some();
        let (poll, editing) = match existing_poll {
            Some((timeline_event_item_id, poll)) => {
                let editing = PollBeingEdited {
                    timeline_event_item_id,
                    question: poll.question.clone(),
                    max_selections: poll.max_selections,
                    answers: poll.answers.clone(),
                    voters: poll.voters,
                    confirmation: None,
                    is_saving: false,
                };
                (rejected_edit.unwrap_or(poll), Some(editing))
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

        // Start at the top of the form, even if the modal was closed while scrolled down,
        // or while it was asking the user to confirm an edit.
        self.show_page(cx, false);
        self.view.set_scroll_pos(cx, Vec2d::default());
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
        self.hide_error(cx);
        self.update_votes_notice(cx);
        self.update_add_answer_button(cx);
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
        // The error is at the bottom of the form, just above the buttons, which a modal that's too tall
        // for the window can leave out of view, so we scroll all the way down to them.
        self.is_error_scroll_pending = true;
        self.redraw(cx);
    }

    fn hide_error(&mut self, cx: &mut Cx) {
        self.view.label(cx, ids!(error_label)).set_visible(cx, false);
        self.is_error_scroll_pending = false;
    }

    /// Sends the new poll and closes the modal, or sends the edit to the existing poll
    /// and waits to hear whether it was sent.
    ///
    /// If saving the edit would clear other people's votes or change what they mean, this first asks
    /// the user to confirm that, unless `is_confirmed`: the user clicked "Save Anyway" after reading it.
    fn submit(&mut self, cx: &mut Cx, is_confirmed: bool) {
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
        // A multiple-choice poll lets voters choose any of its answers, unless an edited poll had a lower limit.
        let num_answers = answers.len();
        let max_selections = if self.view.check_box(cx, ids!(multiple_choice_toggle)).active(cx) {
            match &self.editing {
                Some(editing) if (2..num_answers).contains(&editing.max_selections) => editing.max_selections,
                _ => num_answers,
            }
        } else {
            1
        };

        // Whether to save the edit only if nobody else has voted: the edit would clear or change the meaning
        // of other people's votes, and the user wasn't asked to confirm that, since nobody else had voted.
        let mut only_if_no_other_votes = false;
        if let Some(editing) = self.editing.as_mut() {
            let effects = EditEffects::new(editing, &question, &answers, max_selections);
            let confirmation = confirmation_text(editing.voters, &effects);
            // The user confirmed what saving would do only if it hasn't changed since they read it.
            if confirmation.is_some() && !(is_confirmed && editing.confirmation == confirmation) {
                editing.confirmation = confirmation;
                self.show_confirmation(cx);
                return;
            }
            only_if_no_other_votes = editing.voters.others == 0 && !effects.is_empty();
        }
        let answers = match &self.editing {
            Some(editing) => renew_changed_answer_ids(answers, &editing.answers),
            None => answers,
        };

        let fallback_text = poll_fallback_text(&question, answers.iter().map(|(_, text)| text.as_str()));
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
            only_if_no_other_votes,
        });
        // Stay open until we hear whether the edit was sent, so if it wasn't, the user can see why
        // without losing their changes.
        editing.is_saving = true;
        self.hide_confirmation(cx);
        self.view.button(cx, ids!(submit_button)).set_text(cx, "Saving…");
        self.set_submit_button_enabled(cx, false);
        self.hide_error(cx);
        self.redraw(cx);
    }

    /// Closes this modal if its edit was sent, or shows why it wasn't.
    fn handle_edit_result(&mut self, cx: &mut Cx, result: Result<(), PollEditError>) {
        let Some(editing) = self.editing.as_mut() else { return };
        editing.is_saving = false;
        self.view.button(cx, ids!(submit_button)).set_text(cx, "Save Changes");
        match result {
            Ok(()) => cx.action(PollEditorModalAction::Close),
            Err(error @ PollEditError::GotVotes(voters)) => {
                // Now the notice says what the user's changes do to those votes, and saving again
                // asks the user to confirm any changes that would clear them.
                editing.voters = voters;
                self.update_votes_notice(cx);
                self.set_submit_button_enabled(cx, true);
                self.show_error(cx, &format!("{error} Check what your changes would do to their votes, then save again."));
            }
            Err(error) => {
                // Saving again can't work once the poll has ended.
                self.set_submit_button_enabled(cx, matches!(error, PollEditError::Failed(_)));
                self.show_error(cx, &error.to_string());
            }
        }
    }

    /// Shows or hides the notice about what changing the poll being edited does to its votes.
    fn update_votes_notice(&mut self, cx: &mut Cx) {
        let notice = self.editing.as_ref().and_then(|editing| votes_notice_text(editing.voters));
        let notice_label = self.view.label(cx, ids!(votes_notice));
        notice_label.set_visible(cx, notice.is_some());
        notice_label.set_text(cx, notice.as_deref().unwrap_or_default());
        self.redraw(cx);
    }

    /// Asks the user to confirm what saving their changes would do to other people's votes,
    /// which replaces the form until the user goes back to it or saves anyway.
    fn show_confirmation(&mut self, cx: &mut Cx) {
        let Some(confirmation) = self.editing.as_ref().and_then(|editing| editing.confirmation.clone()) else { return };
        if self.view.view(cx, ids!(form_view)).visible() {
            self.form_scroll_pos = self.view.scroll_pos();
        }
        self.view.label(cx, ids!(confirm_label)).set_text(cx, &confirmation);
        self.hide_error(cx);
        self.show_page(cx, true);
        // The confirmation replaces the form, which the user may have scrolled down.
        self.view.set_scroll_pos(cx, Vec2d::default());
    }

    /// Brings back the form, if the user was being asked to confirm what saving would do to other people's votes.
    fn hide_confirmation(&mut self, cx: &mut Cx) {
        if self.editing.as_mut().and_then(|editing| editing.confirmation.take()).is_none() {
            return;
        }
        self.show_page(cx, false);
        // The form wasn't drawn while it was hidden, so its scroll position can't be limited to what was drawn.
        self.view.set_scroll_pos_no_clip(cx, self.form_scroll_pos);
    }

    /// Shows the form, or in its place, what saving the user's changes would do to other people's votes,
    /// each with its own buttons.
    fn show_page(&mut self, cx: &mut Cx, is_confirmation: bool) {
        // Hidden text inputs still get key presses, so we take key focus away from the form's inputs.
        if is_confirmation {
            cx.set_key_focus(Area::Empty);
        }
        let title = match (is_confirmation, self.editing.is_some()) {
            (true, _) => "Save Changes?",
            (false, true) => "Edit Poll",
            (false, false) => "Create a Poll",
        };
        self.view.label(cx, ids!(title)).set_text(cx, title);
        self.view.view(cx, ids!(form_view)).set_visible(cx, !is_confirmation);
        self.view.label(cx, ids!(confirm_label)).set_visible(cx, is_confirmation);
        for (button, is_shown) in [
            (ids!(cancel_button), !is_confirmation),
            (ids!(submit_button), !is_confirmation),
            (ids!(back_button), is_confirmation),
            (ids!(save_anyway_button), is_confirmation),
        ] {
            let button = self.view.button(cx, button);
            button.set_visible(cx, is_shown);
            button.reset_hover(cx);
        }
        self.redraw(cx);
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
    /// See [`PollEditorModal::show()`].
    pub fn show(
        &self,
        cx: &mut Cx,
        timeline_kind: TimelineKind,
        existing_poll: Option<(TimelineEventItemId, EditablePoll)>,
        rejected_edit: Option<EditablePoll>,
    ) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.show(cx, timeline_kind, existing_poll, rejected_edit);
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
