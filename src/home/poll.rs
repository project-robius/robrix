//! Polls (MSC3381): the card that shows a poll in a room timeline,
//! where the user can vote, see the results, and end the poll.

use std::collections::{BTreeSet, HashSet};

use makepad_widgets::{animator::Ease, *};
use matrix_sdk::{
    check_validity_of_replacement_events, deserialized_responses::TimelineEvent, ruma::{
        MilliSecondsSinceUnixEpoch, OwnedUserId, UserId, events::{
            AnySyncMessageLikeEvent, AnySyncTimelineEvent, SyncMessageLikeEvent, poll::{compile_unstable_poll_results, start::PollKind},
            room::power_levels::RoomPowerLevels,
        }
    }
};
use matrix_sdk_ui::timeline::{EventTimelineItem, PollState, TimelineEventItemId};
use serde::{Deserialize, Serialize};

use crate::{
    LivePtr, widget_ref_from_live_ptr,
    settings::app_preferences::MaxTextWidth,
    shared::popup_list::{PopupKind, enqueue_popup_notification},
    sliding_sync::is_offline,
};

/// How long the result bars take to grow or shrink to their new length.
const BAR_ANIMATION_SECS: f64 = 0.45;

/// How far each answer's result bar is indented when the answers have radio buttons or checkboxes,
/// past one (18) and the space after it (10), so that the bar lines up with the answer's text.
const RESULT_BAR_INDENT: f64 = 28.0;

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    // The radio button (single-choice poll) or checkbox (multiple-choice poll) beside an answer.
    mod.widgets.PollOptionIndicator = View {
        width: 18, height: 18
        // Centers it on the first line of the answer's text,
        // between the middle of its capital letters and the middle of its lowercase ones.
        baseline: Baseline.At(14)
        show_bg: true
        draw_bg +: {
            checked: instance(0.0)
            is_checkbox: instance(0.0)
            // Shown more faintly when the user can't (or can no longer) vote.
            dimmed: instance(0.0)
            // Once a poll has ended, only the answers that the user chose show theirs,
            // since the others' empty ones would look like they could still be chosen.
            ended: instance(0.0)
            ring_color: uniform(COLOR_POLL_INDICATOR_BORDER)
            checked_color: uniform(COLOR_POLL_INDICATOR_CHECKED)
            mark_color: uniform(COLOR_POLL_INDICATOR_CHECK_MARK)

            pixel: fn() {
                if self.ended > 0.5 && self.checked < 0.5 {
                    return vec4(0.0)
                }
                let sdf = Sdf2d.viewport(self.pos * self.rect_size)
                let size = min(self.rect_size.x, self.rect_size.y)
                let c = size * 0.5
                let ring = vec4(self.ring_color.x, self.ring_color.y, self.ring_color.z, self.ring_color.w * (1.0 - 0.55 * self.dimmed))
                if self.is_checkbox > 0.5 {
                    // `box` draws twice this radius.
                    sdf.box(1.0, 1.0, size - 2.0, size - 2.0, 2.0)
                    if self.checked > 0.5 {
                        sdf.fill(self.checked_color)
                        sdf.move_to(size * 0.28, size * 0.52)
                        sdf.line_to(size * 0.44, size * 0.68)
                        sdf.line_to(size * 0.73, size * 0.35)
                        sdf.stroke(self.mark_color, 1.8)
                    } else {
                        sdf.stroke(ring, 1.5)
                    }
                } else {
                    sdf.circle(c, c, c - 1.0)
                    if self.checked > 0.5 {
                        sdf.stroke(self.checked_color, 1.5)
                        sdf.circle(c, c, c * 0.42)
                        sdf.fill(self.checked_color)
                    } else {
                        sdf.stroke(ring, 1.5)
                    }
                }
                return sdf.result
            }
        }
    }

    // A thin bar that fills up with the share of voters who chose an answer.
    mod.widgets.PollResultBar = View {
        width: Fill, height: 6
        show_bg: true
        draw_bg +: {
            progress: instance(0.0)
            selected: instance(0.0)
            winner: instance(0.0)
            track_color: uniform(COLOR_POLL_BAR_TRACK)
            fill_color: uniform(COLOR_POLL_BAR_FILL)
            fill_color_selected: uniform(COLOR_POLL_BAR_FILL_SELECTED)
            fill_color_winner: uniform(COLOR_POLL_BAR_FILL_WINNER)

            pixel: fn() {
                let sdf = Sdf2d.viewport(self.pos * self.rect_size)
                let h = self.rect_size.y
                sdf.box(0.0, 0.0, self.rect_size.x, h, h * 0.5)
                sdf.fill(self.track_color)
                if self.progress > 0.001 {
                    sdf.box(0.0, 0.0, max(h, self.rect_size.x * self.progress), h, h * 0.5)
                    sdf.fill(self.fill_color.mix(self.fill_color_selected, self.selected).mix(self.fill_color_winner, self.winner))
                }
                return sdf.result
            }
        }
    }

    // The list of a poll's answers, each one drawn from the `item` template.
    mod.widgets.PollOptionList = #(PollOptionList::register_widget(vm)) {
        width: Fill, height: Fit
        flow: Down
        spacing: 7
        item: View {
            width: Fill, height: Fit
            flow: Down
            padding: Inset{top: 10, bottom: 10, left: 11, right: 12}
            max_side_padding: "8.5%"
            spacing: 8

            show_bg: true
            draw_bg +: {
                hover: instance(0.0)
                selected: instance(0.0)
                winner: instance(0.0)
                bg_color: uniform(COLOR_POLL_OPTION_BG)
                bg_color_hover: uniform(COLOR_POLL_OPTION_BG_HOVER)
                bg_color_selected: uniform(COLOR_POLL_OPTION_BG_SELECTED)
                bg_color_winner: uniform(COLOR_POLL_OPTION_BG_WINNER)
                border_color: uniform(COLOR_POLL_OPTION_BORDER)
                border_color_hover: uniform(COLOR_POLL_OPTION_BORDER_HOVER)
                border_color_selected: uniform(COLOR_POLL_OPTION_BORDER_SELECTED)
                border_color_winner: uniform(COLOR_POLL_OPTION_BORDER_WINNER)
                border_size: uniform(1.0)
                border_radius: uniform(4.0)

                pixel: fn() {
                    let sdf = Sdf2d.viewport(self.pos * self.rect_size)
                    sdf.box(
                        self.border_size,
                        self.border_size,
                        self.rect_size.x - self.border_size * 2.0,
                        self.rect_size.y - self.border_size * 2.0,
                        self.border_radius
                    )
                    sdf.fill_keep(self.bg_color
                        .mix(self.bg_color_hover, self.hover)
                        .mix(self.bg_color_selected, self.selected)
                        .mix(self.bg_color_winner, self.winner))
                    sdf.stroke(self.border_color
                        .mix(self.border_color_hover, self.hover)
                        .mix(self.border_color_selected, self.selected)
                        .mix(self.border_color_winner, self.winner), self.border_size)
                    return sdf.result
                }
            }

            animator: Animator{
                hover: {
                    default: @off
                    off: AnimatorState{
                        from: {all: Snap}
                        apply: { draw_bg: {hover: 0.0} }
                    }
                    on: AnimatorState{
                        from: {all: Snap}
                        apply: { draw_bg: {hover: 1.0} }
                    }
                }
            }

            top_row := View {
                width: Fill, height: Fit
                flow: Flow.Right{row_align: RowAlign.Baseline}
                spacing: 10
                indicator := mod.widgets.PollOptionIndicator {}
                answer_text := Label {
                    width: Fill, height: Fit
                    flow: Flow.Right{wrap: true}
                    padding: 0
                    draw_text +: {
                        text_style: MESSAGE_TEXT_STYLE {}
                        color: (MESSAGE_TEXT_COLOR)
                    }
                    text: ""
                }
                trophy := View {
                    visible: false
                    width: Fit, height: Fit
                    // Sits closer to the vote count than the row's spacing, so they read as one unit,
                    // and is centered on the vote count's digits.
                    margin: Inset{right: -5}
                    baseline: Baseline.At(12)
                    Icon {
                        draw_icon +: {
                            svg: (ICON_TROPHY)
                            color: (COLOR_POLL_TROPHY)
                        }
                        icon_walk: Walk{width: 15, height: 15}
                    }
                }
                vote_count := Label {
                    width: Fit, height: Fit
                    padding: 0
                    draw_text +: {
                        text_style: REGULAR_TEXT {font_size: 9.5}
                        color: (COLOR_TEXT_SUBTLE)
                    }
                    text: ""
                }
            }

            // Indented to line up with the answer's text, past its radio button or checkbox
            // (see `RESULT_BAR_INDENT`).
            bar := mod.widgets.PollResultBar {
                margin: Inset{left: 28}
            }
        }
    }

    // A poll as shown in a room timeline: its question, its answers, and its results.
    mod.widgets.PollView = set_type_default() do #(PollView::register_widget(vm)) {
        ..mod.widgets.RoundedView
        width: Fill{max: 520}
        height: Fit
        flow: Down
        margin: Inset{top: 2, bottom: 4}
        padding: Inset{top: 11, bottom: 12, left: 13, right: 13}
        max_side_padding: "8%"
        draw_bg +: {
            color: (COLOR_POLL_CARD_BG)
            border_color: (COLOR_POLL_CARD_BORDER)
            border_size: 1.0
            border_radius: 5.0
        }

        header := View {
            width: Fill, height: Fit
            flow: Right
            spacing: 6
            align: Align{y: 0.5}
            margin: Inset{bottom: 6}
            poll_icon := Icon {
                draw_icon +: {
                    svg: (ICON_POLL)
                    color: (COLOR_POLL_LABEL)
                }
                icon_walk: Walk{width: 14, height: 14}
            }
            poll_label := Label {
                padding: 0
                draw_text +: {
                    text_style: theme.font_bold {font_size: 9}
                    color: (COLOR_POLL_LABEL)
                }
                text: "Poll"
            }
            ended_label := Label {
                visible: false
                padding: 0
                draw_text +: {
                    text_style: theme.font_bold {font_size: 9}
                    color: (COLOR_TEXT_SUBTLE)
                }
                text: "· Ended"
            }
        }

        question := Label {
            width: Fill, height: Fit
            flow: Flow.Right{wrap: true}
            padding: 0
            draw_text +: {
                text_style: theme.font_bold {font_size: 12, line_spacing: 1.3}
                color: (COLOR_TEXT_TITLE)
            }
            text: ""
        }

        hint := Label {
            width: Fill, height: Fit
            flow: Flow.Right{wrap: true}
            padding: 0
            margin: Inset{top: 3}
            draw_text +: {
                text_style: REGULAR_TEXT {font_size: 9.5}
                color: (COLOR_TEXT_SUBTLE)
            }
            text: ""
        }

        options := mod.widgets.PollOptionList {
            margin: Inset{top: 10}
        }

        footer := View {
            width: Fill, height: Fit
            flow: Right
            // Leaves at least 50 for the status beside the button.
            stack_below_width: 145
            spacing: 10
            align: Align{y: 0.5}
            margin: Inset{top: 10}

            View {
                width: Fill, height: Fit
                flow: Right
                spacing: 6
                align: Align{y: 0.5}

                // Shown while the user's latest vote is being sent, like a message's.
                sending_spinner := LoadingSpinner {
                    visible: false
                    width: 13, height: 13
                    draw_bg +: {
                        color: (COLOR_ACTIVE_PRIMARY)
                        stroke_width: 2.0
                    }
                }

                status := Label {
                    width: Fill, height: Fit
                    flow: Flow.Right{wrap: true}
                    padding: 0
                    draw_text +: {
                        text_style: REGULAR_TEXT {font_size: 9.5}
                        color: (COLOR_TEXT_SUBTLE)
                    }
                    text: ""
                }
            }

            end_poll_button := RobrixIconButton {
                visible: false
                padding: Inset{top: 6, bottom: 6, left: 9, right: 11}
                spacing: 6
                draw_bg +: {
                    color: (COLOR_POLL_OPTION_BG)
                    color_hover: (COLOR_POLL_OPTION_BG_HOVER)
                    color_down: (COLOR_BG_ACCENT_TINT_DOWN)
                    border_size: 1.0
                    border_color: (COLOR_POLL_OPTION_BORDER)
                    border_color_hover: (COLOR_POLL_OPTION_BORDER_HOVER)
                    border_color_down: (COLOR_POLL_OPTION_BORDER_HOVER)
                }
                draw_icon.color: (COLOR_TEXT_BODY)
                icon_walk: Walk{width: 14, height: 14}
                draw_icon.svg: (ICON_POLL_END)
                draw_text +: {
                    color: (COLOR_TEXT_BODY)
                    color_hover: (COLOR_TEXT_BODY)
                    color_down: (COLOR_TEXT_BODY)
                    text_style: REGULAR_TEXT {font_size: 9.5}
                }
                text: "End poll"
            }
        }
    }
}


/// Everything a [`PollView`] shows about a poll, from the current user's point of view.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PollData {
    pub question: String,
    pub answers: Vec<PollAnswer>,
    /// The most answers that a voter may choose.
    pub max_selections: usize,
    /// Whether voters may see the results before the poll ends.
    pub is_disclosed: bool,
    /// How many people other than the current user have voted.
    pub other_voters: usize,
    pub has_ended: bool,
    /// Whether the current user can vote right now: the poll was sent, hasn't ended, and they're allowed to.
    pub can_vote: bool,
    /// Whether the current user isn't allowed to vote in this room at all.
    pub lacks_vote_permission: bool,
    /// Whether the current user can end the poll right now.
    pub can_end: bool,
    /// How the user's latest vote is going, if the timeline doesn't show it yet.
    pub vote_status: Option<PollVoteStatus>,
    /// Whether we might not have all of the poll's votes, in which case we can't tell how many there are or who won.
    ///
    /// This is never the case in a timeline, since that has all events after the poll.
    pub is_missing_votes: bool,
}

/// One of the answers that a poll's voters can choose.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PollAnswer {
    pub id: String,
    pub text: String,
    /// How many people other than the current user chose this answer.
    pub other_votes: usize,
    /// Whether the current user chose this answer.
    pub is_own_vote: bool,
}

impl PollAnswer {
    pub fn votes(&self) -> usize {
        self.other_votes + self.is_own_vote as usize
    }
}

impl PollData {
    /// Returns the data to show for the given poll.
    ///
    /// * `own_user_id`: the current user, whose votes are shown as selected.
    /// * `is_sent`: whether the poll was sent, since nobody can vote in (or end) a local echo.
    /// * `can_vote_in_room`: whether the current user is allowed to respond to polls in this room.
    /// * `can_end`: whether the current user is allowed to end this poll, ended or not.
    pub fn new(
        poll: &PollState,
        own_user_id: Option<&UserId>,
        is_sent: bool,
        can_vote_in_room: bool,
        can_end: bool,
    ) -> Self {
        let results = poll.results();
        let is_own = |user: &OwnedUserId| own_user_id.is_some_and(|own| own == user);
        let other_voters = results.votes.values()
            .flatten()
            .filter(|user| !is_own(user))
            .collect::<HashSet<_>>()
            .len();
        let answers = results.answers.into_iter()
            .map(|answer| {
                let voters = results.votes.get(&answer.id).map_or(&[][..], Vec::as_slice);
                let is_own_vote = voters.iter().any(is_own);
                PollAnswer {
                    other_votes: voters.len() - is_own_vote as usize,
                    is_own_vote,
                    id: answer.id,
                    text: answer.text,
                }
            })
            .collect();
        let has_ended = results.end_time.is_some();
        Self {
            question: results.question,
            answers,
            max_selections: usize::try_from(results.max_selections).unwrap_or(usize::MAX).max(1),
            is_disclosed: matches!(results.kind, PollKind::Disclosed),
            other_voters,
            has_ended,
            can_vote: is_sent && !has_ended && can_vote_in_room,
            lacks_vote_permission: !can_vote_in_room,
            can_end: is_sent && !has_ended && can_end,
            vote_status: None,
            is_missing_votes: false,
        }
    }

    /// Returns the data to show for the given poll, based on the events that relate to it: its votes, edits, and end.
    ///
    /// This is for a poll that isn't in a timeline. It follows the same rules as a timeline does,
    /// except that it treats all voters alike, as it doesn't know which one is the current user.
    /// The `power_levels` are the current ones of the poll's room, which decide who can end the poll.
    ///
    /// Returns `None` if the given event isn't a poll, e.g., because it was deleted.
    pub fn from_events<'a>(
        poll: &TimelineEvent,
        related_events: impl IntoIterator<Item = &'a TimelineEvent>,
        power_levels: &RoomPowerLevels,
    ) -> Option<Self> {
        let Ok(AnySyncTimelineEvent::MessageLike(
            AnySyncMessageLikeEvent::UnstablePollStart(SyncMessageLikeEvent::Original(original))
        )) = poll.raw().deserialize() else { return None };

        let mut votes = Vec::new();
        let mut edits = Vec::new();
        let mut end_times = Vec::new();
        for event in related_events {
            let Ok(AnySyncTimelineEvent::MessageLike(message)) = event.raw().deserialize() else { continue };
            match message {
                AnySyncMessageLikeEvent::UnstablePollResponse(SyncMessageLikeEvent::Original(vote)) => votes.push(vote),
                AnySyncMessageLikeEvent::UnstablePollStart(SyncMessageLikeEvent::Original(edit)) => {
                    let validity = check_validity_of_replacement_events(
                        poll.raw(),
                        poll.encryption_info().map(|info| &**info),
                        event.raw(),
                        event.encryption_info().map(|info| &**info),
                    );
                    if validity.is_ok() {
                        edits.push(edit);
                    }
                }
                AnySyncMessageLikeEvent::UnstablePollEnd(SyncMessageLikeEvent::Original(end))
                    if can_user_end_poll(&end.sender, &original.sender, power_levels) =>
                {
                    end_times.push(end.origin_server_ts);
                }
                // Anything else isn't about the poll's state, was deleted, or is from someone who can't end the poll.
                _ => {}
            }
        }

        // If the poll was ended more than once, only the first time counts.
        let end_time = end_times.into_iter().min();
        // The newest edit wins, but an ended poll can't be edited anymore.
        let newest_edit = edits.iter()
            .filter(|edit| end_time.is_none_or(|end_time| edit.origin_server_ts <= end_time))
            .max_by_key(|edit| (edit.origin_server_ts, &edit.event_id));
        let content = newest_edit.map_or(&original.content, |edit| &edit.content).poll_start();
        // This only counts each user's last vote before the poll ended.
        let voters = compile_unstable_poll_results(content, votes.iter().map(|vote| vote.data()), end_time);
        let answers = content.answers.iter()
            .map(|answer| PollAnswer {
                id: answer.id.clone(),
                text: answer.text.clone(),
                other_votes: voters.get(answer.id.as_str()).map_or(0, BTreeSet::len),
                is_own_vote: false,
            })
            .collect();
        Some(Self {
            question: content.question.text.clone(),
            answers,
            max_selections: usize::try_from(content.max_selections).unwrap_or(usize::MAX).max(1),
            is_disclosed: matches!(content.kind, PollKind::Disclosed),
            other_voters: voters.values().flatten().collect::<HashSet<_>>().len(),
            has_ended: end_time.is_some(),
            ..Default::default()
        })
    }

    /// Shows the given vote as the user's vote, if it hasn't been sent and shown by the timeline yet.
    ///
    /// Until then, the timeline may show one of their earlier votes instead.
    pub fn show_chosen_vote(&mut self, vote: Option<&ChosenPollVote>) {
        let Some(vote) = vote else { return };
        // An ended poll shows the votes that made it in before it ended.
        if !self.can_vote {
            return;
        }
        for answer in &mut self.answers {
            answer.is_own_vote = vote.answers.contains(&answer.id);
        }
        self.vote_status = Some(vote.status);
    }

    pub fn is_multiple_choice(&self) -> bool {
        self.max_selections > 1
    }

    pub fn has_voted(&self) -> bool {
        self.answers.iter().any(|answer| answer.is_own_vote)
    }

    /// Returns how many people voted, including the current user.
    pub fn total_voters(&self) -> usize {
        self.other_voters + self.has_voted() as usize
    }

    /// Returns the IDs of the answers that the current user chose.
    pub fn own_answer_ids(&self) -> Vec<String> {
        self.answers.iter()
            .filter(|answer| answer.is_own_vote)
            .map(|answer| answer.id.clone())
            .collect()
    }

    /// Returns whether to show how many votes each answer got.
    ///
    /// Everyone sees the results of an ended poll. Before that, the results of a disclosed poll
    /// are shown once the user has voted (or if they can't vote), so they don't sway the user's vote.
    pub fn shows_results(&self) -> bool {
        self.has_ended || (self.is_disclosed && (self.has_voted() || !self.can_vote))
    }

    /// Returns the answers that got the most votes, once the poll has ended.
    fn is_winner(&self, answer: &PollAnswer) -> bool {
        self.has_ended
            && answer.votes() > 0
            && self.answers.iter().all(|other| other.votes() <= answer.votes())
    }

    /// Returns a few words about the poll's votes: how many people voted, or which answers won once the poll has ended.
    ///
    /// Returns `None` if nobody has voted yet, or if we might not have all votes.
    pub fn votes_summary(&self) -> Option<String> {
        if self.is_missing_votes {
            return None;
        }
        if self.has_ended {
            // A tie has more than one winner.
            let winners: Vec<&str> = self.answers.iter()
                .filter(|answer| self.is_winner(answer))
                .map(|answer| answer.text.as_str())
                .collect();
            return Some(if winners.is_empty() { "No votes".into() } else { format!("🏆 {}", winners.join(", ")) });
        }
        match self.total_voters() {
            0 => None,
            votes => Some(votes_text(votes)),
        }
    }

    /// Returns how much of each answer's result bar to fill, or `None` if the results are hidden.
    fn bar_fractions(&self) -> Option<Vec<f64>> {
        self.shows_results().then(|| {
            let total = self.total_voters();
            self.answers.iter()
                .map(|answer| if total == 0 { 0.0 } else { answer.votes() as f64 / total as f64 })
                .collect()
        })
    }

    /// Returns the line beneath the question that tells the user how to vote, if there's anything to say.
    fn hint_text(&self) -> Option<String> {
        if self.has_ended {
            None
        } else if self.lacks_vote_permission {
            Some("You don't have permission to vote in this room.".into())
        } else if !self.is_multiple_choice() {
            Some("Choose one answer".into())
        } else if self.max_selections >= self.answers.len() {
            Some("Choose as many answers as you like".into())
        } else {
            Some(format!("Choose up to {} answers", self.max_selections))
        }
    }

    /// Returns how the user's vote changes when they choose the answer at `index`.
    ///
    /// In a single-choice poll, this votes for that answer instead of any other.
    /// In a multiple-choice poll, this adds or removes that answer, up to the most that the user can choose.
    fn choose_answer(&self, index: usize) -> VoteChange {
        let Some(answer) = self.answers.get(index) else { return VoteChange::Unchanged };
        let mut new_poll = self.clone();
        if !self.is_multiple_choice() {
            // Choosing the answer that the user already voted for changes nothing.
            if answer.is_own_vote {
                return VoteChange::Unchanged;
            }
            for (i, answer) in new_poll.answers.iter_mut().enumerate() {
                answer.is_own_vote = i == index;
            }
        } else if answer.is_own_vote {
            new_poll.answers[index].is_own_vote = false;
        } else if self.own_answer_ids().len() >= self.max_selections {
            return VoteChange::TooManyAnswers;
        } else {
            new_poll.answers[index].is_own_vote = true;
        }
        VoteChange::Changed(new_poll)
    }

    /// Returns the poll's status, shown at the bottom of the poll.
    fn status_text(&self) -> String {
        // A vote for no answers takes back the user's earlier vote.
        let vote_text = match (self.vote_status, self.has_voted()) {
            (Some(PollVoteStatus::Sending), true) => Some("Sending your vote…"),
            (Some(PollVoteStatus::Sending), false) => Some("Taking back your vote…"),
            (Some(PollVoteStatus::Waiting), true) => Some("Will send your vote when online."),
            (Some(PollVoteStatus::Waiting), false) => Some("Will take back your vote when online."),
            (Some(PollVoteStatus::Retrying), true) => Some("Couldn't send your vote, retrying…"),
            (Some(PollVoteStatus::Retrying), false) => Some("Couldn't take back your vote, retrying…"),
            (Some(PollVoteStatus::Sent | PollVoteStatus::Dropped) | None, _) => None,
        };
        if let Some(vote_text) = vote_text {
            return vote_text.into();
        }
        let total = self.total_voters();
        if self.has_ended {
            return match total {
                0 => "The poll ended with no votes".into(),
                _ => format!("Final results based on {}", votes_text(total)),
            };
        }
        let votes = match total {
            0 => "No votes yet".to_string(),
            _ => votes_text(total),
        };
        if !self.is_disclosed {
            format!("{votes} · Results will be shown when the poll ends")
        } else if self.shows_results() {
            votes
        } else {
            format!("{votes} · Vote to see the results")
        }
    }
}

/// How the user's vote changes when they choose an answer.
#[derive(Debug, PartialEq)]
enum VoteChange {
    /// The user's vote is now the one in this poll.
    Changed(PollData),
    /// The user chose the answer they had already voted for in a single-choice poll.
    Unchanged,
    /// The user has already chosen as many answers as they can.
    TooManyAnswers,
}

/// Returns whether the current user can edit the given event: one of their own messages,
/// or one of their own polls that hasn't ended.
///
/// Unlike [`EventTimelineItem::is_editable()`], this lets the user edit a poll after people have voted,
/// which MSC3381 allows. The poll editor tells the user what their changes do to the existing votes.
pub fn is_editable(event_tl_item: &EventTimelineItem) -> bool {
    match event_tl_item.content().as_poll() {
        Some(poll) => event_tl_item.is_own() && poll.results().end_time.is_none(),
        None => event_tl_item.is_editable(),
    }
}

/// Returns whether the given user can end a poll, i.e., whether they started it or can delete others' messages.
///
/// If anyone else tries to end it, the poll just continues.
pub fn can_user_end_poll(user_id: &UserId, poll_creator: &UserId, power_levels: &RoomPowerLevels) -> bool {
    user_id == poll_creator || power_levels.user_can_redact_event_of_other(user_id)
}

/// Returns "1 vote" or "N votes".
pub fn votes_text(count: usize) -> String {
    if count == 1 { "1 vote".into() } else { format!("{count} votes") }
}

/// Returns the fallback text of a poll end event, which names the answers that got the most votes.
///
/// This is the same text that other clients (via Ruma) generate.
pub fn poll_end_fallback_text(poll: &PollState) -> String {
    let results = poll.results();
    let max_votes = results.votes.values().map(Vec::len).max().unwrap_or(0);
    let top_answers: Vec<&str> = results.answers.iter()
        .filter(|answer| max_votes > 0 && results.votes.get(&answer.id).is_some_and(|voters| voters.len() == max_votes))
        .map(|answer| answer.text.as_str())
        .collect();
    match top_answers.as_slice() {
        [] => "The poll has closed with no top answer".into(),
        [answer] => format!("The poll has closed. Top answer: {answer}"),
        answers => format!("The poll has closed. Top answers: {}", answers.join(", ")),
    }
}


/// The answers that the user chose last in a poll, which the poll shows as their vote
/// until it has been sent and the timeline shows it too.
///
/// Until then, the timeline shows one of their earlier votes instead, if there are any.
/// Every timeline of the poll's room keeps these (see `TimelineUpdate::PollVote`),
/// so the poll shows them even when its widget is redrawn from scratch.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChosenPollVote {
    /// The IDs of these answers, or none if the user took back their vote.
    pub answers: Vec<String>,
    /// When the user chose these answers, which tells this vote apart from (and orders it among) their others.
    pub chosen_at: MilliSecondsSinceUnixEpoch,
    #[serde(skip)]
    pub status: PollVoteStatus,
}

/// How far along the user's vote in a poll is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PollVoteStatus {
    /// It's being sent, or it's next.
    Sending,
    /// It'll be sent once we have a connection.
    #[default]
    Waiting,
    /// It couldn't be sent yet, so we keep trying.
    Retrying,
    /// It has been sent, but the timeline may not show it yet.
    Sent,
    /// It won't be sent, so the poll goes back to the vote that the timeline shows.
    Dropped,
}

impl PollVoteStatus {
    /// Returns the status of a vote that the user has just chosen.
    pub fn of_new_vote() -> Self {
        if is_offline() { Self::Waiting } else { Self::Sending }
    }
}

impl ChosenPollVote {
    /// Returns whether the given poll, as the timeline shows it, shows this vote as the given user's vote.
    pub fn is_shown_in(&self, poll: &PollState, user_id: &UserId) -> bool {
        let results = poll.results();
        results.answers.iter().all(|answer| {
            let is_users_vote = results.votes.get(&answer.id)
                .is_some_and(|voters| voters.iter().any(|voter| voter == user_id));
            is_users_vote == self.answers.contains(&answer.id)
        })
    }
}

/// Actions emitted by a [`PollView`] when the user votes or ends the poll.
#[derive(Clone, Debug, Default)]
pub enum PollViewAction {
    /// The user changed their vote, which is now the given answer IDs (none to take back their vote).
    Vote(Vec<String>),
    /// The user clicked the "End poll" button.
    End,
    #[default]
    None,
}

/// The list of a poll's answers, which [`PollView`] fills in and handles clicks on.
#[derive(Script, Widget)]
pub struct PollOptionList {
    #[uid] uid: WidgetUid,
    #[source] source: ScriptObjectRef,
    #[redraw] #[rust] area: Area,
    #[walk] walk: Walk,
    #[layout] layout: Layout,
    /// The template for each answer's row.
    #[live] item: Option<LivePtr>,
    #[rust] rows: Vec<ViewRef>,
}

impl ScriptHook for PollOptionList {
    fn on_after_reload(&mut self, _vm: &mut ScriptVm) {
        // The rows were built from the old template, so we let the `PollView` rebuild them.
        self.rows.clear();
    }
}

impl Widget for PollOptionList {
    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        if self.rows.is_empty() {
            self.area = Area::Empty;
            return DrawStep::done();
        }
        cx.begin_turtle(walk, self.layout);
        for row in self.rows.iter_mut() {
            let _ = row.draw(cx, scope);
        }
        cx.end_turtle_with_area(&mut self.area);
        DrawStep::done()
    }

    fn handle_event(&mut self, _cx: &mut Cx, _event: &Event, _scope: &mut Scope) { }
}

impl PollOptionList {
    /// Returns exactly `count` rows, building any that are missing from our template.
    fn rows(&mut self, cx: &mut Cx, count: usize) -> Vec<ViewRef> {
        self.rows.truncate(count);
        while self.rows.len() < count {
            self.rows.push(widget_ref_from_live_ptr(cx, self.item).as_view());
        }
        self.rows.clone()
    }
}

/// The result bars' animation from one set of results to another.
struct BarAnimation {
    /// When the animation started, from [`Cx::monotonic_now()`].
    started_at: f64,
    from: Vec<f64>,
    to: Vec<f64>,
    next_frame: NextFrame,
}

/// A poll as shown in a room timeline, where the user can vote, see the results, and end the poll.
#[derive(Script, Widget)]
pub struct PollView {
    #[source] source: ScriptObjectRef,
    #[deref] view: View,
    /// The poll being shown, including any vote that the user just cast.
    #[rust] poll: Option<PollData>,
    /// The poll's timeline item, so we can tell when we're given a different poll.
    #[rust] poll_id: Option<TimelineEventItemId>,
    #[rust] option_list: Option<PollOptionListRef>,
    #[rust] bar_animation: Option<BarAnimation>,
    /// Whether to rebuild our answer rows at the next draw, e.g., after a script reload dropped them.
    #[rust] needs_rebuild: bool,
}

impl ScriptHook for PollView {
    fn on_after_reload(&mut self, _vm: &mut ScriptVm) {
        self.option_list = None;
        self.bar_animation = None;
        self.needs_rebuild = true;
    }
}

impl Widget for PollView {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        if let Some(animation) = &mut self.bar_animation
            && animation.next_frame.is_event(event).is_some()
        {
            let progress = ((Cx::monotonic_now() - animation.started_at) / BAR_ANIMATION_SECS).min(1.0);
            let eased = Ease::OutCubic.map(progress);
            let fractions: Vec<f64> = animation.from.iter().zip(&animation.to)
                .map(|(from, to)| from + (to - from) * eased)
                .collect();
            if progress < 1.0 {
                animation.next_frame = cx.new_next_frame();
            } else {
                self.bar_animation = None;
            }
            self.set_bar_fractions(cx, &fractions);
            self.view.redraw(cx);
        }

        // Like a view's children, the answers get the first chance at each press and hover,
        // since whatever claims one first (e.g., a view with a cursor) hides it from the rest.
        self.handle_answer_hits(cx, event);

        self.view.handle_event(cx, event, scope);

        if let Event::Actions(actions) = event
            && self.view.button(cx, ids!(end_poll_button)).clicked(actions)
        {
            cx.widget_action(self.widget_uid(), PollViewAction::End);
        }
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        if self.needs_rebuild {
            self.needs_rebuild = false;
            self.bar_animation = None;
            self.show_poll(cx, None);
        }
        let max_width = MaxTextWidth::current_bound(cx);
        self.view.draw_walk(cx, scope, Walk { max_width, ..walk })
    }
}

impl PollView {
    fn option_list(&mut self, cx: &mut Cx) -> PollOptionListRef {
        self.option_list
            .get_or_insert_with(|| self.view.poll_option_list(cx, ids!(options)))
            .clone()
    }

    /// Returns the rows of our answers, building any that are missing.
    fn answer_rows(&mut self, cx: &mut Cx) -> Vec<ViewRef> {
        let count = self.poll.as_ref().map_or(0, |poll| poll.answers.len());
        let option_list = self.option_list(cx);
        let Some(mut option_list) = option_list.borrow_mut() else { return Vec::new() };
        option_list.rows(cx, count)
    }

    /// Clicking/tapping an answer votes for it, or, in a multiple-choice poll, toggles it.
    fn handle_answer_hits(&mut self, cx: &mut Cx, event: &Event) {
        if !self.poll.as_ref().is_some_and(|poll| poll.can_vote) {
            return;
        }
        let rows = self.answer_rows(cx);
        for (index, row) in rows.iter().enumerate() {
            match event.hits(cx, row.area()) {
                Hit::FingerHoverIn(_) | Hit::FingerHoverOver(_) => {
                    cx.set_cursor(MouseCursor::Hand);
                    row.animator_cut(cx, ids!(hover.on));
                }
                Hit::FingerHoverOut(_) => {
                    row.animator_cut(cx, ids!(hover.off));
                }
                Hit::FingerDown(fde) => {
                    // A touch has no hover, so we show the press instead.
                    if fde.device.is_touch() {
                        row.animator_cut(cx, ids!(hover.on));
                    }
                }
                Hit::FingerUp(fue) => {
                    if !(fue.device.has_hovers() && fue.is_over) {
                        row.animator_cut(cx, ids!(hover.off));
                    }
                    if fue.is_over && fue.is_primary_hit() && fue.was_tap() {
                        self.toggle_answer(cx, index);
                        return;
                    }
                }
                Hit::FingerScroll(_) => {
                    row.animator_cut(cx, ids!(hover.off));
                }
                _ => {}
            }
        }
    }

    /// Votes for the answer at `index`, or, in a multiple-choice poll, toggles it.
    fn toggle_answer(&mut self, cx: &mut Cx, index: usize) {
        let Some(poll) = self.poll.as_ref() else { return };
        match poll.choose_answer(index) {
            VoteChange::Changed(mut new_poll) => {
                let answer_ids = new_poll.own_answer_ids();
                // We show the user's vote right away, before it's sent.
                new_poll.vote_status = Some(PollVoteStatus::of_new_vote());
                let old_poll = self.poll.replace(new_poll);
                self.show_poll(cx, old_poll.as_ref());
                cx.widget_action(self.widget_uid(), PollViewAction::Vote(answer_ids));
            }
            VoteChange::TooManyAnswers => enqueue_popup_notification(
                format!("You can choose up to {} answers in this poll.", poll.max_selections),
                PopupKind::Info,
                Some(4.0),
            ),
            VoteChange::Unchanged => {}
        }
    }

    /// Shows the given poll, which is the timeline item `poll_id`.
    fn set_poll(&mut self, cx: &mut Cx, poll_id: &TimelineEventItemId, poll: PollData) {
        let is_same_poll = self.poll_id.as_ref() == Some(poll_id);
        if is_same_poll && self.poll.as_ref() == Some(&poll) {
            return;
        }
        self.poll_id = Some(poll_id.clone());
        let old_poll = self.poll.replace(poll);
        // Only animate a change to the poll that the user is looking at, not a recycled widget.
        self.show_poll(cx, old_poll.as_ref().filter(|_| is_same_poll));
    }

    /// Shows our poll, animating the result bars from `old_poll`'s results if they changed.
    fn show_poll(&mut self, cx: &mut Cx, old_poll: Option<&PollData>) {
        let Some(poll) = self.poll.clone() else { return };
        // Each answer's "0 votes" and empty bar would say nothing that the status doesn't already.
        let shows_results = poll.shows_results() && poll.total_voters() > 0;

        self.view.label(cx, ids!(header.ended_label)).set_visible(cx, poll.has_ended);
        self.view.label(cx, ids!(question)).set_text(cx, &poll.question);
        let hint_label = self.view.label(cx, ids!(hint));
        let hint = poll.hint_text();
        hint_label.set_visible(cx, hint.is_some());
        hint_label.set_text(cx, hint.as_deref().unwrap_or_default());

        let is_checkbox = if poll.is_multiple_choice() { 1.0 } else { 0.0 };
        let dimmed = if poll.can_vote { 0.0 } else { 1.0 };
        let ended = if poll.has_ended { 1.0 } else { 0.0 };
        // An ended poll shows only the radio buttons or checkboxes that the user checked (each answer
        // keeps room for one, so that the answers' text lines up), or none at all if they didn't vote.
        let has_indicators = !poll.has_ended || poll.has_voted();
        // The result bars line up with the answers' text, which is past the radio buttons or checkboxes, if any.
        let bar_indent = if has_indicators { RESULT_BAR_INDENT } else { 0.0 };
        let rows = self.answer_rows(cx);
        for (row, answer) in rows.iter().zip(&poll.answers) {
            let selected = if answer.is_own_vote { 1.0 } else { 0.0 };
            let winner = if poll.is_winner(answer) { 1.0 } else { 0.0 };
            let mut row = row.clone();
            script_apply_eval!(cx, row, {
                draw_bg +: {
                    selected: #(selected)
                    winner: #(winner)
                }
            });
            if !poll.can_vote {
                row.animator_cut(cx, ids!(hover.off));
            }
            let mut indicator = row.view(cx, ids!(indicator));
            indicator.set_visible(cx, has_indicators);
            script_apply_eval!(cx, indicator, {
                draw_bg +: {
                    checked: #(selected)
                    is_checkbox: #(is_checkbox)
                    dimmed: #(dimmed)
                    ended: #(ended)
                }
            });
            row.label(cx, ids!(answer_text)).set_text(cx, &answer.text);
            row.view(cx, ids!(trophy)).set_visible(cx, winner > 0.5);
            let vote_count = row.label(cx, ids!(vote_count));
            vote_count.set_visible(cx, shows_results);
            vote_count.set_text(cx, &votes_text(answer.votes()));
            let mut bar = row.view(cx, ids!(bar));
            bar.set_visible(cx, shows_results);
            script_apply_eval!(cx, bar, {
                margin +: { left: #(bar_indent) }
                draw_bg +: {
                    selected: #(selected)
                    winner: #(winner)
                }
            });
        }

        // The result bars grow into place when the results first appear or change.
        self.bar_animation = None;
        let new_fractions = poll.bar_fractions();
        if let Some(to) = new_fractions {
            let from = old_poll
                .filter(|old| old.answers.len() == to.len())
                .map(|old| old.bar_fractions().unwrap_or_else(|| vec![0.0; to.len()]));
            match from {
                Some(from) if from != to => {
                    self.set_bar_fractions(cx, &from);
                    self.bar_animation = Some(BarAnimation {
                        started_at: Cx::monotonic_now(),
                        from,
                        to,
                        next_frame: cx.new_next_frame(),
                    });
                }
                _ => self.set_bar_fractions(cx, &to),
            }
        }

        let is_sending_vote = matches!(poll.vote_status, Some(PollVoteStatus::Sending | PollVoteStatus::Retrying));
        self.view.widget(cx, ids!(footer.sending_spinner)).set_visible(cx, is_sending_vote);
        self.view.label(cx, ids!(footer.status)).set_text(cx, &poll.status_text());
        let end_poll_button = self.view.button(cx, ids!(footer.end_poll_button));
        if end_poll_button.visible() != poll.can_end {
            end_poll_button.reset_hover(cx);
        }
        end_poll_button.set_visible(cx, poll.can_end);
        self.view.redraw(cx);
    }

    /// Sets how much of each result bar is filled.
    fn set_bar_fractions(&mut self, cx: &mut Cx, fractions: &[f64]) {
        let rows = self.answer_rows(cx);
        for (row, fraction) in rows.iter().zip(fractions) {
            let mut bar = row.view(cx, ids!(bar));
            let fraction = *fraction;
            script_apply_eval!(cx, bar, {
                draw_bg +: { progress: #(fraction) }
            });
        }
    }
}

impl PollViewRef {
    /// Draws this poll without the card that's usually around it, e.g., in a speech bubble.
    pub fn draw_without_card(&self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) {
        let Some(mut inner) = self.borrow_mut() else { return };
        let had_card = std::mem::replace(&mut inner.view.show_bg, false);
        let old_padding = std::mem::take(&mut inner.view.layout.padding);
        inner.draw_walk_all(cx, scope, walk);
        inner.view.show_bg = had_card;
        inner.view.layout.padding = old_padding;
    }

    /// Shows the given poll, which is the timeline item `poll_id`.
    pub fn set_poll(&self, cx: &mut Cx, poll_id: &TimelineEventItemId, poll: PollData) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.set_poll(cx, poll_id, poll);
    }

    /// Returns the action that this poll emitted, if any.
    pub fn action(&self, actions: &Actions) -> PollViewAction {
        actions.find_widget_action(self.widget_uid()).cast()
    }
}

#[cfg(test)]
mod tests {
    use matrix_sdk::ruma::{
        events::room::power_levels::RoomPowerLevelsEventContent, int, owned_user_id, room_version_rules::AuthorizationRules, serde::Raw
    };
    use serde_json::{Value, json};
    use crate::event_preview::text_preview_of_poll_with_votes;
    use super::*;

    fn event(event_id: &str, sender: &str, timestamp: u64, event_type: &str, content: Value) -> TimelineEvent {
        let event = json!({
            "event_id": event_id,
            "sender": sender,
            "origin_server_ts": timestamp,
            "type": event_type,
            "content": content,
        });
        TimelineEvent::from_plaintext(Raw::new(&event).unwrap().cast_unchecked())
    }

    fn poll_start(question: &str) -> Value {
        json!({
            "question": { "org.matrix.msc1767.text": question },
            "kind": "org.matrix.msc3381.poll.disclosed",
            "max_selections": 1,
            "answers": [
                { "id": "cat", "org.matrix.msc1767.text": "Cat" },
                { "id": "dog", "org.matrix.msc1767.text": "Dog" },
            ],
        })
    }

    /// The poll that all votes, edits, and ends in these tests are for.
    fn bobs_poll() -> TimelineEvent {
        event("$poll", "@bob:localhost", 1, "org.matrix.msc3381.poll.start", json!({
            "org.matrix.msc3381.poll.start": poll_start("Best pet?"),
        }))
    }

    fn vote(sender: &str, timestamp: u64, answer: &str) -> TimelineEvent {
        event(&format!("$vote{timestamp}"), sender, timestamp, "org.matrix.msc3381.poll.response", json!({
            "org.matrix.msc3381.poll.response": { "answers": [answer] },
            "m.relates_to": { "rel_type": "m.reference", "event_id": "$poll" },
        }))
    }

    fn edit(sender: &str, timestamp: u64, question: &str) -> TimelineEvent {
        event(&format!("$edit{timestamp}"), sender, timestamp, "org.matrix.msc3381.poll.start", json!({
            // This is only for apps that don't support edits.
            "org.matrix.msc3381.poll.start": poll_start(&format!("* {question}")),
            "m.new_content": { "org.matrix.msc3381.poll.start": poll_start(question) },
            "m.relates_to": { "rel_type": "m.replace", "event_id": "$poll" },
        }))
    }

    fn end(timestamp: u64) -> TimelineEvent {
        end_by("@bob:localhost", timestamp)
    }

    fn end_by(sender: &str, timestamp: u64) -> TimelineEvent {
        event(&format!("$end{timestamp}"), sender, timestamp, "org.matrix.msc3381.poll.end", json!({
            "org.matrix.msc3381.poll.end": {},
            "org.matrix.msc1767.text": "The poll has closed.",
            "m.relates_to": { "rel_type": "m.reference", "event_id": "$poll" },
        }))
    }

    fn deleted(event: &TimelineEvent) -> TimelineEvent {
        let mut event: Value = event.raw().deserialize_as_unchecked().unwrap();
        event["content"] = json!({});
        event["unsigned"] = json!({
            "redacted_because": {
                "event_id": "$redaction",
                "sender": "@bob:localhost",
                "origin_server_ts": 100,
                "type": "m.room.redaction",
                "content": {},
            },
        });
        TimelineEvent::from_plaintext(Raw::new(&event).unwrap().cast_unchecked())
    }

    /// The power levels of the poll's room, in which only Carol can delete others' messages.
    fn power_levels() -> RoomPowerLevels {
        let mut content = RoomPowerLevelsEventContent::new(&AuthorizationRules::V11);
        content.users.insert(owned_user_id!("@carol:localhost"), int!(50));
        RoomPowerLevels::new(Some(content).into(), &AuthorizationRules::V11, [])
    }

    /// Returns what the rooms list shows for Bob's poll, given the events that relate to it in either order.
    fn preview(mut related_events: Vec<TimelineEvent>) -> String {
        let mut get_text = || {
            related_events.reverse();
            let poll = PollData::from_events(&bobs_poll(), &related_events, &power_levels()).unwrap();
            text_preview_of_poll_with_votes(&poll).format_under_username("Bob", false)
        };
        let text = get_text();
        assert_eq!(text, get_text(), "the order of the events shouldn't matter");
        text
    }

    #[test]
    fn a_users_last_vote_counts() {
        assert_eq!(preview(vec![]), "[Poll]: Best pet?");
        assert_eq!(preview(vec![vote("@alice:localhost", 2, "cat")]), "[Poll]: Best pet? · 1 vote");
        let votes = vec![vote("@alice:localhost", 2, "cat"), vote("@carol:localhost", 3, "dog"), vote("@alice:localhost", 4, "dog")];
        assert_eq!(preview(votes.clone()), "[Poll]: Best pet? · 2 votes");
        let poll = PollData::from_events(&bobs_poll(), &votes, &power_levels()).unwrap();
        assert_eq!(poll.answers.iter().map(PollAnswer::votes).collect::<Vec<_>>(), [0, 2]);
        // The last vote takes back their earlier ones if it's for no (known) answer.
        assert_eq!(preview(vec![vote("@alice:localhost", 2, "cat"), vote("@alice:localhost", 3, "fish")]), "[Poll]: Best pet?");
    }

    #[test]
    fn an_ended_poll_shows_who_won_before_it_ended() {
        assert_eq!(preview(vec![end(5)]), "[Poll ended]: Best pet? · No votes");
        let in_time = [vote("@alice:localhost", 2, "dog"), vote("@carol:localhost", 3, "cat"), vote("@dan:localhost", 4, "dog")];
        let too_late = [vote("@alice:localhost", 6, "cat"), vote("@erin:localhost", 7, "cat")];
        let events = |ends: &[TimelineEvent]| [&in_time, &too_late[..], ends].concat();
        assert_eq!(preview(events(&[end(5)])), "[Poll ended]: Best pet? · 🏆 Dog");
        assert_eq!(preview(events(&[end(5), end(8)])), "[Poll ended]: Best pet? · 🏆 Dog");
        assert_eq!(preview(events(&[end(8)])), "[Poll ended]: Best pet? · 🏆 Cat");
    }

    #[test]
    fn only_the_creator_and_moderators_can_end_a_poll() {
        let votes = [vote("@alice:localhost", 2, "cat"), vote("@dan:localhost", 5, "dog"), vote("@erin:localhost", 7, "dog")];
        let events = |ends: &[TimelineEvent]| [&votes, ends].concat();
        // Alice can't end Bob's poll.
        assert_eq!(preview(events(&[end_by("@alice:localhost", 3)])), "[Poll]: Best pet? · 3 votes");
        // But Bob can, and so can Carol, who's a moderator.
        assert_eq!(preview(events(&[end_by("@alice:localhost", 3), end(6)])), "[Poll ended]: Best pet? · 🏆 Cat, Dog");
        assert_eq!(preview(events(&[end_by("@alice:localhost", 1), end_by("@carol:localhost", 3), end(6)])), "[Poll ended]: Best pet? · 🏆 Cat");
    }

    #[test]
    fn missing_votes_could_change_who_won() {
        for (related_events, expected) in [
            (vec![vote("@alice:localhost", 2, "cat"), end(3)], "[Poll ended]: Best pet?"),
            (vec![vote("@alice:localhost", 2, "cat")], "[Poll]: Best pet?"),
        ] {
            let mut poll = PollData::from_events(&bobs_poll(), &related_events, &power_levels()).unwrap();
            poll.is_missing_votes = true;
            assert_eq!(text_preview_of_poll_with_votes(&poll).format_under_username("Bob", false), expected);
        }
    }

    #[test]
    fn the_newest_edit_before_the_end_wins() {
        let edits = vec![edit("@bob:localhost", 3, "Best animal?"), edit("@bob:localhost", 5, "Cutest pet?")];
        assert_eq!(preview(edits.clone()), "[Poll]: Cutest pet?");
        assert_eq!(preview([&edits[..], &[vote("@alice:localhost", 2, "cat"), end(6)]].concat()), "[Poll ended]: Cutest pet? · 🏆 Cat");
        assert_eq!(preview([&edits[..], &[end(4)]].concat()), "[Poll ended]: Best animal? · No votes");
        // Nobody else can edit Bob's poll.
        assert_eq!(preview(vec![edit("@alice:localhost", 3, "Worst pet?")]), "[Poll]: Best pet?");
    }

    #[test]
    fn deleted_events_dont_count() {
        let events = [vote("@alice:localhost", 2, "cat"), edit("@bob:localhost", 3, "Cutest pet?"), end(4)];
        assert_eq!(preview(events.to_vec()), "[Poll ended]: Cutest pet? · 🏆 Cat");
        assert_eq!(preview(events.iter().map(deleted).collect()), "[Poll]: Best pet?");
        assert_eq!(PollData::from_events(&deleted(&bobs_poll()), &events, &power_levels()), None);
    }
}
