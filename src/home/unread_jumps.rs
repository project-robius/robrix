//! The two pills that float over the top of a timeline and jump to what the user hasn't read in it:
//! one for the messages that mention them, and one for the first unread message.
//!
//! These can't just go by what's unread. A click anywhere in the timeline marks everything up to the messages
//! on screen as read, which is the whole timeline if it's at the bottom. So if that skips over something
//! that the user hasn't seen yet, they can still jump there.

use std::sync::Arc;
use imbl::Vector;
use makepad_widgets::*;
use matrix_sdk_ui::timeline::{EventTimelineItem, MsgLikeKind, TimelineItem, TimelineItemContent};
use ruma::{EventId, OwnedEventId};

use crate::{
    home::{kept_place::KeptPlace, state_event_group::StateEventGroups, timeline_items::index_of_event},
    room::room_action_bar::RoomActionTooltip,
    sliding_sync::TimelineKind,
    unreads_sync::{UnreadMention, Unreads},
    utils::unwrapped_text_width,
};

pub const PILL_HEIGHT: f64 = 30.0;
/// The space between two pills on the same line, and between two lines.
pub const PILL_SPACING: f64 = 10.0;
const PILL_LINE_SPACING: f64 = 6.0;
/// The least space between the pills and the sides of the timeline.
const PILL_MARGIN: f64 = 8.0;
/// The space between the top of the timeline and the pills, which keeps them clear of the shadow of the header above it.
pub const PILL_TOP_MARGIN: f64 = 16.0;
/// A timeline that's lower than this has only one line of pills, since two of them would cover more than half of it.
const MIN_HEIGHT_FOR_TWO_LINES: f64 = 150.0;
/// Each pill, with how much wider than its text it is, which is the sum of all other widths in it.
const PILLS: [(LiveId, f64); 2] = [
    (id!(mentions_pill), 46.0),
    (id!(unread_pill), 69.0),
];

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    mod.widgets.JumpPill = RoundedShadowView {
        visible: false
        padding: 1
        flow: Right
        // Claim presses and hovers between our buttons too, so they don't fall through to the messages beneath us.
        cursor: MouseCursor.Default
        grab_key_focus: false
        draw_bg +: {
            color: (COLOR_BG_FLOATING)
            border_radius: 7.5
            border_size: 1.0
            border_color: (COLOR_MENTION_POPUP_BORDER)
            shadow_color: (COLOR_SHADOW_SOFT)
            shadow_radius: 6.0
            shadow_offset: vec2(0.0, 1.0)
        }
    }

    mod.widgets.JumpPillButton = RobrixIconButton {
        width: Fill, height: Fill
        margin: 0
        spacing: 0
        // Don't grab the focus, or pressing Space or Enter after a click would jump again.
        grab_key_focus: false
        // A click can open something that keeps us from hearing that the mouse has left.
        reset_hover_on_click: true
        // The text ends with an ellipsis if there isn't room for all of it.
        label_walk: Walk{width: Fill, height: Fit}
        draw_icon.color: (COLOR_TEXT_MUTED)
        draw_bg +: {
            border_radius: 7.0
            color: (COLOR_TRANSPARENT)
            color_hover: (COLOR_FLOATING_ITEM_BG_HOVER)
            color_down: (COLOR_CONTEXT_MENU_ITEM_BG_DOWN)
        }
        draw_text +: {
            color: (COLOR_TEXT_BODY)
            color_hover: (COLOR_TEXT_BODY)
            color_down: (COLOR_TEXT_BODY)
            text_style: REGULAR_TEXT {}
            max_lines: 1
            text_overflow: Ellipsis
        }
    }

    // The pills go next to each other, or on two lines if the timeline is too narrow for that.
    mod.widgets.UnreadPills = #(UnreadPills::register_widget(vm)) {
        width: Fill, height: Fill
        visible: false
        draw_text +: {
            text_style: REGULAR_TEXT {}
        }
        up_icon: (ICON_CHEVRON_UP)
        down_icon: (ICON_CHEVRON_DOWN)

        // Jumps to the next message that mentions the user.
        mentions_pill := mod.widgets.JumpPill {
            jump_button := mod.widgets.JumpPillButton {
                padding: Inset{left: 11, right: 13}
                draw_icon.svg: (ICON_AT_SIGN)
                draw_icon.color: (COLOR_FG_DANGER_RED)
                icon_walk: Walk{width: 14, height: 14, margin: Inset{right: 6}}
            }
        }
        // Jumps to the first message that the user hasn't read, right after the "New Messages" divider.
        unread_pill := mod.widgets.JumpPill {
            jump_button := mod.widgets.JumpPillButton {
                padding: Inset{left: 12, right: 6}
                icon_walk: Walk{width: 12, height: 12, margin: Inset{right: 7}}
            }
            dismiss_button := mod.widgets.JumpPillButton {
                width: 30
                padding: Inset{right: 3}
                align: Align{x: 0.5, y: 0.5}
                label_walk: Walk{width: Fit, height: Fit}
                draw_icon.svg: (ICON_CLOSE)
                icon_walk: Walk{width: 9, height: 9}
                // This shows the tooltip.
                enable_long_press: true
            }
        }
    }
}

/// The pills that jump to what the user hasn't read, which say how much of it there is.
/// The one for unread messages also has an "x" that hides it.
#[derive(Script, ScriptHook, Widget)]
pub struct UnreadPills {
    #[source] source: ScriptObjectRef,
    #[deref] view: View,
    /// This puts us over the text of the messages beneath us.
    ///
    /// A `new_batch` would too, but it keeps showing what it last drew if only the timeline is drawn again.
    #[live] draw_list: DrawList2d,
    /// Only measures the pills' texts, so it has the same style.
    #[live] draw_text: DrawText,
    /// These say in which direction the first unread message is.
    #[live] up_icon: Option<ScriptHandleRef>,
    #[live] down_icon: Option<ScriptHandleRef>,
    /// Where each of the `PILLS` goes. One that's hidden can still have a place, which is then left empty.
    #[rust] places: [Option<Rect>; 2],
    #[rust] is_shown: [bool; 2],
    /// The part of the timeline that's on screen.
    #[rust] viewport: Rect,
    /// Where the mouse is, or the last touch.
    #[rust] pointer: Option<Vec2d>,
    #[rust] tooltip: RoomActionTooltip,
}

impl Widget for UnreadPills {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        if !self.view.visible() {
            return;
        }
        let pointer = match event {
            Event::MouseMove(e) => Some(e.abs),
            Event::MouseDown(e) => Some(e.abs),
            Event::TouchUpdate(e) => e.touches.first().map(|touch| touch.abs),
            Event::MouseLeave(_) => None,
            _ => self.pointer,
        };
        let was_over_pills = self.is_pointer_over_pills();
        self.pointer = pointer;
        if was_over_pills && !self.is_pointer_over_pills() {
            // The pills don't have to stay in place anymore.
            self.draw_list.redraw(cx);
        }

        let dismiss_button = self.view.widget(cx, ids!(dismiss_button));
        self.tooltip.handle_event(cx, event, [(dismiss_button, "Dismiss")], TooltipPosition::Bottom);
        self.view.handle_event(cx, event, scope);
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        self.draw_list.begin_always(cx);
        cx.begin_turtle(walk, Layout::flow_overlay());
        for (index, (id, _)) in PILLS.into_iter().enumerate() {
            if self.is_shown[index] && let Some(rect) = self.places[index] {
                self.view.child(id).draw_walk_all(cx, scope, Walk::abs_rect(rect));
            }
        }
        cx.end_turtle();
        self.draw_list.end(cx);
        DrawStep::done()
    }
}

impl UnreadPills {
    fn is_pointer_over_pills(&self) -> bool {
        self.pointer.is_some_and(|pointer| self.places.iter().flatten().any(|place| place.contains(pointer)))
    }

    /// Finds a place for each pill with a width, clear of the `bubble` in the top right corner (if any).
    fn place_pills(&mut self, viewport: Rect, bubble: Option<Rect>, widths: [Option<f64>; 2]) {
        // The viewport's height often changes by itself, e.g., when someone starts typing.
        let is_kept_in_place = self.is_pointer_over_pills()
            && viewport.pos == self.viewport.pos && viewport.size.x == self.viewport.size.x;
        self.viewport = viewport;
        let left_edge = viewport.pos.x + PILL_MARGIN;
        let right_edge = viewport.pos.x + viewport.size.x - PILL_MARGIN;
        let line_height = PILL_HEIGHT + PILL_LINE_SPACING;
        let mut first_line = viewport.pos.y + PILL_TOP_MARGIN;
        let mut first_line_end = right_edge;
        if let Some(bubble) = bubble {
            let end = bubble.pos.x - PILL_SPACING;
            if widths.iter().flatten().all(|width| left_edge + width <= end) {
                first_line_end = end;
            } else {
                // A pill doesn't fit beside the bubble, so they go beneath it.
                first_line += line_height;
            }
        }
        let second_line = first_line + line_height;
        let end_of = |line: f64| if line == first_line { first_line_end } else { right_edge };
        let place = |x: f64, y: f64, width: f64| Rect { pos: dvec2(x, y), size: dvec2(width, PILL_HEIGHT) };
        let centered = |y: f64, width: f64| place(
            (viewport.pos.x + (viewport.size.x - width) / 2.0).round().min(end_of(y) - width),
            y,
            width,
        );

        // Otherwise, a pill that comes or goes would put the other one beneath the pointer of a user
        // who clicks through their mentions. So until they move on, a new pill goes wherever there's room.
        if is_kept_in_place {
            for (index, width) in widths.into_iter().enumerate() {
                let Some(width) = width else { continue };
                self.places[index] = Some(match (self.places[index], self.places[1 - index]) {
                    (Some(old), _) => place(old.pos.x, old.pos.y, width),
                    (None, Some(other)) => {
                        let x = if index == 0 { other.pos.x - PILL_SPACING - width } else { other.pos.x + other.size.x + PILL_SPACING };
                        if x >= left_edge && x + width <= end_of(other.pos.y) {
                            place(x, other.pos.y, width)
                        } else {
                            centered(if other.pos.y == first_line { second_line } else { first_line }, width)
                        }
                    }
                    (None, None) => centered(first_line, width),
                });
            }
            return;
        }
        self.places = match widths {
            [Some(left), Some(right)] if left + PILL_SPACING + right <= first_line_end - left_edge => {
                let both = centered(first_line, left + PILL_SPACING + right);
                [Some(place(both.pos.x, first_line, left)), Some(place(both.pos.x + left + PILL_SPACING, first_line, right))]
            }
            [Some(top), Some(bottom)] => [Some(centered(first_line, top)), Some(centered(second_line, bottom))],
            widths => widths.map(|width| width.map(|width| centered(first_line, width))),
        };
    }
}

impl UnreadPillsRef {
    /// Shows how many mentions and unread messages there are to jump to, or hides the pills that have none.
    ///
    /// This doesn't redraw them. Call it while the timeline is being drawn, before they are,
    /// with the part of the timeline that's on screen as the `viewport`. The `bubble` in its top right corner,
    /// if there is one, holds the room's pinned messages.
    pub(super) fn update(
        &self,
        cx: &mut Cx,
        viewport: Rect,
        bubble: Option<Rect>,
        num_mentions: usize,
        first_unread: Option<&FirstUnread>,
    ) {
        let Some(mut inner) = self.borrow_mut() else { return };
        let inner = &mut *inner;
        // Each pill's text, and a shorter one for a timeline that's too narrow for that.
        let texts = [
            (num_mentions > 0).then(|| (
                format!("{num_mentions} mention{}", if num_mentions == 1 { "" } else { "s" }),
                num_mentions.to_string(),
            )),
            first_unread.map(|first_unread| (first_unread.num_unread.to_string(), first_unread.num_unread.to_short_string())),
        ];
        let max_width = (viewport.size.x - 2.0 * PILL_MARGIN).max(0.0);
        if let Some(first_unread) = first_unread
            && let Some(mut button) = inner.view.button(cx, ids!(unread_pill.jump_button)).borrow_mut()
        {
            button.draw_icon.svg = if first_unread.is_below { &inner.down_icon } else { &inner.up_icon }.clone();
        }
        // What each pill says, and how wide it is.
        let mut pills = [0, 1].map(|index| {
            let (text, short_text) = texts[index].as_ref()?;
            // Any less room than that would cut off the text.
            let mut width_with = |text: &str| unwrapped_text_width(cx, &inner.draw_text, text).ceil() + 1.0 + PILLS[index].1;
            let width = width_with(text);
            Some(if width <= max_width { (text, width) } else { (short_text, width_with(short_text).min(max_width)) })
        });
        // If a low timeline only has room for one of them, the mentions come first, and then the other unread messages.
        let height = viewport.size.y - bubble.map_or(0.0, |bubble| bubble.size.y + PILL_LINE_SPACING);
        if height < MIN_HEIGHT_FOR_TWO_LINES
            && let [Some((_, left)), Some((_, right))] = pills
            && left + PILL_SPACING + right > max_width
        {
            pills[1] = None;
        }
        for (index, (id, _)) in PILLS.into_iter().enumerate() {
            let pill = inner.view.child(id);
            let is_shown = pills[index].is_some();
            if let Some((text, _)) = pills[index] {
                pill.button(cx, ids!(jump_button)).set_text(cx, text);
            } else if inner.is_shown[index] {
                inner.tooltip.hide(cx);
                // The mouse may still be over them, but we won't hear about it leaving.
                for button in [ids!(jump_button), ids!(dismiss_button)] {
                    pill.button(cx, button).reset_hover(cx);
                }
            }
            inner.is_shown[index] = is_shown;
            pill.set_visible(cx, is_shown);
        }
        inner.view.visible = inner.is_shown.contains(&true);
        if inner.view.visible {
            inner.place_pills(viewport, bubble, pills.map(|pill| pill.map(|(_, width)| width)));
        } else {
            inner.places = [None; 2];
        }
    }

    /// Returns how far the pills reach down from the top of the timeline, which is 0 if none are shown.
    pub(super) fn height(&self) -> f64 {
        let Some(inner) = self.borrow() else { return 0.0 };
        inner.places.iter().flatten()
            .map(|place| place.pos.y + place.size.y - inner.viewport.pos.y)
            .fold(0.0, f64::max)
    }

    /// Returns where the pills are that are shown, from right to left.
    pub(super) fn rects(&self) -> Vec<Rect> {
        let Some(inner) = self.borrow() else { return Vec::new() };
        (0..PILLS.len()).rev()
            .filter(|index| inner.is_shown[*index])
            .filter_map(|index| inner.places[index])
            .collect()
    }

    /// Returns whether the given position is on a part of the pills that jumps somewhere, i.e., not on the "x".
    pub(super) fn jumps_at(&self, cx: &mut Cx, abs: Vec2d) -> bool {
        self.borrow().is_some_and(|inner| PILLS.into_iter().zip(inner.is_shown)
            .any(|((id, _), is_shown)| is_shown && inner.view.child(id).button(cx, ids!(jump_button)).area().rect(cx).contains(abs))
        )
    }

    /// Returns whether the user clicked the pill that jumps to the next mention.
    pub(super) fn mentions_clicked(&self, cx: &mut Cx, actions: &Actions) -> bool {
        self.borrow().is_some_and(|inner| inner.view.button(cx, ids!(mentions_pill.jump_button)).clicked(actions))
    }

    /// Returns whether the user clicked the pill that jumps to the first unread message.
    pub(super) fn unread_clicked(&self, cx: &mut Cx, actions: &Actions) -> bool {
        self.borrow().is_some_and(|inner| inner.view.button(cx, ids!(unread_pill.jump_button)).clicked(actions))
    }

    /// Returns whether the user clicked the "x" that hides the pill for unread messages.
    pub(super) fn unread_dismissed(&self, cx: &mut Cx, actions: &Actions) -> bool {
        self.borrow().is_some_and(|inner| inner.view.button(cx, ids!(unread_pill.dismiss_button)).clicked(actions))
    }
}

/// How many messages the user hasn't read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct NumUnread {
    num_loaded: usize,
    /// Whether there are more that aren't loaded yet.
    has_more: bool,
}

impl NumUnread {
    /// Returns this without the word "messages".
    fn to_short_string(self) -> String {
        let plus = if self.has_more { "+" } else { "" };
        format!("{}{plus} new", self.num_loaded)
    }
}

impl std::fmt::Display for NumUnread {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let s = if self.num_loaded == 1 && !self.has_more { "" } else { "s" };
        write!(f, "{} message{s}", self.to_short_string())
    }
}

/// What the user can jump to in a timeline because they haven't read it, or at least haven't seen it.
#[derive(Default)]
pub(super) struct UnreadJumps {
    /// What's unread, as of the latest update.
    unreads: Unreads,
    /// Whether we've heard what's unread since this timeline was (last) shown.
    is_current: bool,
    /// From oldest to newest.
    mentions: Vec<MentionToJumpTo>,
    /// How many jumps to mentions there were.
    num_jumps: usize,
    /// The messages in `mentions` that were on screen when the timeline was last drawn.
    mentions_on_screen: Vec<OwnedEventId>,
    /// The messages in `mentions` that edits added a mention to, whose bottom was on screen when the timeline was last drawn.
    edited_in_view: Vec<OwnedEventId>,
    /// The messages that edits added a mention to, which the user has seen since, but which no read receipt covers.
    seen_edited: Vec<OwnedEventId>,

    /// The event that the room's read marker is on, unless we know that the user has read further than that.
    ///
    /// That's because they sent a message, or because we moved the marker but the homeserver hasn't told us about it yet.
    read_marker: Option<OwnedEventId>,
    /// The last message that the user has read according to that marker.
    last_read_event_id: Option<OwnedEventId>,
    /// If we moved the marker past messages that they hadn't seen yet, the last one that they've read before those.
    skipped_from: Option<OwnedEventId>,
    /// Whether there have been unread messages since the user got here, or since the marker was moved somewhere else.
    ///
    /// They may have read those since then without seeing them, e.g., by sending a message.
    had_unread_messages: bool,
    first_unread_state: FirstUnreadState,
    /// Whether the user jumped further down after they had seen the first unread message, so they skipped the ones in between.
    has_jumped_ahead: bool,
    /// The first unread message, if the user could jump there when the timeline was last drawn.
    first_unread: Option<FirstUnread>,
    /// Whether the first unread message was on screen when the timeline was last drawn.
    is_first_unread_on_screen: bool,
    /// The first unread message, if it was on screen or below that when the timeline was last drawn.
    first_unread_ahead: Option<OwnedEventId>,
    /// Whether the timeline was at its end when it was last drawn.
    was_at_end: bool,
    /// Whether the user left this timeline while it stayed open, and isn't back yet.
    is_away: bool,
}

/// A message that mentions the user, which they may not have seen yet.
struct MentionToJumpTo {
    mention: UnreadMention,
    is_unread: bool,
    is_seen: bool,
    /// Whether the user marked this as read from here even though they hadn't seen it.
    is_skipped: bool,
    /// When the user last jumped here, as a count of their jumps, or 0 if they haven't.
    last_jump: usize,
}

/// The first message that the user hasn't read.
#[derive(Clone)]
pub(super) struct FirstUnread {
    /// The last message that they've read.
    pub last_read_event_id: OwnedEventId,
    /// The first unread message, or `None` if it isn't loaded yet.
    pub event_id: Option<OwnedEventId>,
    /// Whether it's below the messages on screen, rather than above them.
    pub is_below: bool,
    pub num_unread: NumUnread,
}

/// Whether the user is done with the first unread message.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum FirstUnreadState {
    #[default]
    Unseen,
    /// The user has seen it, e.g., by jumping there, so the pill only goes back there from more than a viewport away,
    /// and not while they scroll down from there, since everything they scroll past is about to be marked as read.
    /// If they jumped further ahead from there, it keeps going back there until they scroll down to the end or send a message.
    Seen,
    /// The user scrolled down to the end or sent a message after seeing it, so they're done with the new messages,
    /// and the next ones start after wherever the read marker moves to next.
    ReadThrough,
    /// The user dismissed the pill that goes there, so it stays hidden until they've read everything.
    Dismissed,
}

impl UnreadJumps {
    /// Updates what's unread in the timeline with the given `items`.
    pub fn set_unreads(&mut self, unreads: Unreads, items: &Vector<Arc<TimelineItem>>) {
        let index_of = |event_id: &OwnedEventId| index_of_event(items, event_id, items.len(), usize::MAX);
        let new_marker_index = unreads.read_marker.as_ref().and_then(index_of);
        // If someone else than us moved the read marker, the user has read everything up to there somewhere else,
        // e.g., on another device or by marking the room as read.
        // It's not that if it's only an earlier place that we moved it to, since the homeserver takes a moment to tell us.
        let has_marker_moved = unreads.read_marker != self.unreads.read_marker
            && unreads.read_marker != self.read_marker
            && new_marker_index.zip(self.read_marker.as_ref().and_then(index_of)).is_none_or(|(new, ours)| new > ours);
        if has_marker_moved {
            self.skipped_from = None;
            self.first_unread_state = FirstUnreadState::Unseen;
        }
        if has_marker_moved || unreads.read_marker == self.read_marker {
            self.last_read_event_id = if new_marker_index.is_some() { &unreads.read_marker } else { &unreads.last_read_event_id }.clone();
            self.read_marker = unreads.read_marker.clone();
        }

        for entry in &mut self.mentions {
            entry.is_unread = false;
            if has_marker_moved && entry.is_skipped {
                // If the timeline doesn't have what the marker is on yet, that's newer than everything in it.
                entry.is_skipped = index_of(&entry.mention.event_id).zip(new_marker_index).is_some_and(|(index, marker)| index > marker);
            }
        }
        for mention in &unreads.mentions {
            if let Some(entry) = self.mentions.iter_mut().find(|entry| entry.mention.event_id == mention.event_id) {
                entry.is_unread = true;
                // If it turned out to be in a thread, it's up to that thread's timeline whether the user has seen it.
                entry.is_skipped &= entry.mention.thread_root_event_id == mention.thread_root_event_id;
                entry.mention = mention.clone();
            } else {
                self.mentions.push(MentionToJumpTo { mention: mention.clone(), is_unread: true, is_seen: false, is_skipped: false, last_jump: 0 });
            }
        }
        self.mentions.retain(|entry| entry.is_unread || entry.is_skipped);
        self.mentions.sort_by_key(|entry| entry.mention.sent_at);

        // Whatever the user read while they weren't here, they read somewhere else.
        let was_here = self.is_current && !self.is_away;
        self.had_unread_messages = unreads.has_unread_messages || (self.had_unread_messages && was_here && !has_marker_moved);
        self.unreads = unreads;
        self.is_current = true;
    }

    /// Call this when the user sends a message, which is in the given `items` of the timeline now.
    ///
    /// That marks everything before it as read, but they've only seen what's on screen.
    pub fn on_message_sent(&mut self, timeline_kind: &TimelineKind, items: &Vector<Arc<TimelineItem>>) {
        self.mark_on_screen_as_seen();
        self.remember_skipped_mentions(timeline_kind, items, items.len());
        // Answering means that the user is done with the new messages that they've seen, so the pill doesn't go back to them.
        if self.first_unread_state == FirstUnreadState::Seen {
            self.first_unread_state = FirstUnreadState::ReadThrough;
        }
        // Anything that comes after this is new again, unless the first unread message is right below what's on screen,
        // or isn't loaded yet, since we couldn't jump back there.
        let can_move_on = self.first_unread_state != FirstUnreadState::Unseen
            || self.first_unread.as_ref().is_some_and(|first_unread| first_unread.event_id.is_some());
        if can_move_on && let Some(event_id) = items.iter().rev().find_map(|item| item.as_event()?.event_id()) {
            self.on_read_up_to(&event_id.to_owned());
        }
    }

    /// Call this when the user has read everything up to the given event, e.g., when moving the room's read marker there.
    ///
    /// If the pill goes to the first unread message right now, e.g., because the user jumped far past it,
    /// they skipped the messages after it, so the pill still goes there. Otherwise, the next message is the new first one.
    pub fn on_read_up_to(&mut self, event_id: &OwnedEventId) {
        self.skipped_from = match self.first_unread_state {
            FirstUnreadState::Unseen | FirstUnreadState::Seen => self.first_unread.as_ref().map(|first_unread| first_unread.last_read_event_id.clone()),
            FirstUnreadState::ReadThrough | FirstUnreadState::Dismissed => None,
        };
        if self.skipped_from.is_none() && self.first_unread_state != FirstUnreadState::Dismissed {
            self.first_unread_state = FirstUnreadState::Unseen;
        }
        self.read_marker = Some(event_id.clone());
        self.last_read_event_id = Some(event_id.clone());
    }

    /// Call this when the user has read everything up to the given event, but the room's read marker is further down already.
    ///
    /// If that's because they had skipped messages when we moved it there, the next one of those is the new first unread message.
    pub fn on_skipped_read_up_to(&mut self, event_id: &OwnedEventId, items: &Vector<Arc<TimelineItem>>) {
        // Like above, if the pill goes to the first unread message right now, the user has only skipped ahead again.
        if self.first_unread.is_some() { return }
        let index_of = |event_id: &OwnedEventId| index_of_event(items, event_id, items.len(), usize::MAX);
        if let Some(skipped_from) = &mut self.skipped_from && index_of(event_id) > index_of(skipped_from) {
            *skipped_from = event_id.clone();
            self.first_unread_state = FirstUnreadState::Unseen;
        }
    }

    /// Call this when the user jumps further down in the timeline, rather than scrolling there.
    pub fn on_jump_ahead(&mut self) {
        self.has_jumped_ahead = true;
    }

    /// Call this when the user leaves the timeline while it stays open.
    ///
    /// Any mentions they haven't seen stay, but the next time they come here,
    /// the first unread message is the first one since now.
    pub fn on_timeline_left(&mut self) {
        self.is_away = true;
        self.first_unread = None;
        self.skipped_from = None;
        self.first_unread_state = FirstUnreadState::Unseen;
        self.had_unread_messages = self.unreads.has_unread_messages;
    }

    /// Call this when the timeline that the user left is hidden too,
    /// which means that we won't hear about what's unread until it's shown again.
    pub fn on_timeline_hidden(&mut self) {
        self.is_current = false;
    }

    /// Returns how many mentions there are to jump to, besides the ones on screen.
    pub fn num_mentions(&self) -> usize {
        if !self.is_current { return 0 }
        self.mentions_off_screen().count()
    }

    fn mentions_off_screen(&self) -> impl Iterator<Item = &MentionToJumpTo> {
        self.mentions.iter().filter(|entry| !self.mentions_on_screen.contains(&entry.mention.event_id))
    }

    /// Returns the mention that the user should jump to next, which is the oldest one that they haven't jumped to yet.
    ///
    /// After that, it's the one that they haven't jumped to for the longest.
    pub fn next_mention(&mut self) -> Option<UnreadMention> {
        let event_id = self.mentions_off_screen().min_by_key(|entry| entry.last_jump)?.mention.event_id.clone();
        self.num_jumps += 1;
        let entry = self.mentions.iter_mut().find(|entry| entry.mention.event_id == event_id)?;
        entry.last_jump = self.num_jumps;
        Some(entry.mention.clone())
    }

    /// Returns the mention in the given message if it's in another timeline than the given one, i.e., in a thread of its room.
    pub fn mention_elsewhere(&self, event_id: &EventId, timeline_kind: &TimelineKind) -> Option<&UnreadMention> {
        self.mentions.iter()
            .find(|entry| entry.mention.event_id == event_id && !entry.is_in(timeline_kind))
            .map(|entry| &entry.mention)
    }

    /// Call this if the given mention can't be found, so that we don't keep offering to jump to it once it's read.
    pub fn give_up_on_mention(&mut self, event_id: &EventId) {
        if let Some(entry) = self.mentions.iter_mut().find(|entry| entry.mention.event_id == event_id) {
            entry.mark_as_seen();
        }
        self.mentions.retain(|entry| entry.is_unread || entry.is_skipped);
    }

    /// Returns the first unread message if the user can jump there, which means that it isn't on screen.
    pub fn first_unread(&self) -> Option<&FirstUnread> {
        self.first_unread.as_ref()
    }

    /// Finds the first unread message, even if it's on screen. See [`Self::update_after_draw()`] for the parameters.
    pub fn find_first_unread(
        &self,
        items: &Vector<Arc<TimelineItem>>,
        kept_place: Option<&KeptPlace>,
        is_fully_paginated: bool,
    ) -> Option<FirstUnread> {
        let last_read_event_id = self.last_read()?;
        let index_of_last_read = index_of_event(items, last_read_event_id, items.len(), usize::MAX);
        let num_not_shown = kept_place.map_or(0, |place| place.num_new_messages);
        FirstUnread::find(last_read_event_id, index_of_last_read, items, num_not_shown, is_fully_paginated)
            .map(|(_, first_unread)| first_unread)
    }

    /// Returns the last message that the user has read, before the first unread one.
    fn last_read(&self) -> Option<&OwnedEventId> {
        self.skipped_from.as_ref().or(self.last_read_event_id.as_ref())
    }

    /// Returns whether there may be something to jump to if the user goes somewhere else in the timeline,
    /// even if it's all on screen now, or if we haven't heard what's unread yet.
    pub fn may_show_pills(&self) -> bool {
        !self.is_current || self.had_unread_messages || !self.mentions.is_empty()
    }

    /// Returns whether the last message that the user has read is loaded, and thus the first unread one too.
    pub fn is_last_read_loaded(&self, items: &Vector<Arc<TimelineItem>>) -> bool {
        self.last_read().is_some_and(|event_id| index_of_event(items, event_id, items.len(), usize::MAX).is_some())
    }

    /// Stops offering to jump to the first unread message.
    pub fn dismiss_first_unread(&mut self) {
        self.first_unread = None;
        self.skipped_from = None;
        self.first_unread_state = FirstUnreadState::Dismissed;
    }

    /// Call this when the user must have seen what was on screen when the timeline was last drawn.
    pub fn mark_on_screen_as_seen(&mut self) {
        for event_id in &self.edited_in_view {
            if !self.seen_edited.contains(event_id)
                && self.mentions.iter().any(|entry| entry.is_unread && entry.mention.event_id == *event_id)
            {
                self.seen_edited.push(event_id.clone());
            }
        }
        for entry in self.mentions.iter_mut().filter(|entry| self.mentions_on_screen.contains(&entry.mention.event_id)) {
            entry.mark_as_seen();
        }
        self.mentions.retain(|entry| entry.is_unread || entry.is_skipped);
        if std::mem::take(&mut self.is_first_unread_on_screen) {
            self.first_unread_state = FirstUnreadState::Seen;
            self.has_jumped_ahead = false;
        }
    }

    /// Returns the messages that edits added a mention to, which the user has seen since.
    ///
    /// Those mentions count as read now, but no read receipt covers them, since the edits come after the messages.
    pub fn take_seen_edited(&mut self) -> Vec<OwnedEventId> {
        std::mem::take(&mut self.seen_edited)
    }

    /// Call this before the user marks everything in the timeline before `end` as read.
    ///
    /// This remembers the mentions that they haven't seen out of those.
    pub fn remember_skipped_mentions(&mut self, timeline_kind: &TimelineKind, items: &Vector<Arc<TimelineItem>>, end: usize) {
        for entry in self.mentions.iter_mut().filter(|entry| entry.is_unread && !entry.is_seen && entry.is_in(timeline_kind)) {
            entry.is_skipped |= index_of_event(items, &entry.mention.event_id, items.len(), usize::MAX)
                .is_none_or(|index| index < end);
        }
    }

    /// Updates which of the unread messages are on screen. Call this after the timeline's list was drawn.
    ///
    /// `kept_place` is set if the list doesn't show the timeline's latest items yet, but only older `items`,
    /// `is_fully_paginated` is whether the timeline's oldest message is loaded,
    /// `did_scroll_down` is whether the user scrolled down since the last draw,
    /// and `will_mark_as_read` is whether what's on screen gets marked as read once they're done scrolling.
    pub fn update_after_draw(
        &mut self,
        cx: &mut Cx,
        timeline_kind: &TimelineKind,
        items: &Vector<Arc<TimelineItem>>,
        groups: &StateEventGroups,
        portal_list: &PortalListRef,
        kept_place: Option<&KeptPlace>,
        is_fully_paginated: bool,
        did_scroll_down: bool,
        will_mark_as_read: bool,
    ) {
        self.is_away = false;
        if did_scroll_down {
            // Everything that the user scrolls down past counts as seen.
            self.mark_on_screen_as_seen();
        }
        // Scrolling down to the end means that the user has read all of the new messages, so the pill doesn't go back to them anymore.
        let was_at_end = std::mem::replace(&mut self.was_at_end, kept_place.is_none() && portal_list.is_at_end());
        if did_scroll_down && self.was_at_end && !was_at_end && self.first_unread_state == FirstUnreadState::Seen {
            self.first_unread_state = FirstUnreadState::ReadThrough;
            self.skipped_from = None;
        }
        self.mentions_on_screen.clear();
        self.edited_in_view.clear();
        self.first_unread = None;
        self.is_first_unread_on_screen = false;
        let first_unread_ahead = self.first_unread_ahead.take();
        let viewport_height = portal_list.area().rect(cx).size.y;
        // A message counts as on screen if at least half of it is visible, or if it takes up at least half of the viewport.
        let is_on_screen = |slot: DrawnSlot| {
            let visible_height = (slot.start + slot.size).min(viewport_height) - slot.start.max(0.0);
            visible_height > 0.0 && visible_height >= slot.size.min(viewport_height) / 2.0
        };

        if self.mentions.iter().any(|entry| entry.is_in(timeline_kind)) {
            let mut index = portal_list.first_id();
            while let Some(item) = items.get(index)
                && let Some(slot) = portal_list.drawn_slot(index)
                && slot.start < viewport_height
            {
                if let Some(event_id) = item.as_event().and_then(|event| event.event_id())
                    && let Some(entry) = self.mentions.iter().find(|entry| entry.mention.event_id == event_id)
                {
                    if is_on_screen(slot) {
                        self.mentions_on_screen.push(event_id.to_owned());
                    }
                    // Like a read receipt, which covers a message once its bottom has been on screen.
                    let bottom = slot.start + slot.size;
                    if entry.mention.is_added_by_edit && bottom > 0.0 && bottom <= viewport_height + 1.0 {
                        self.edited_in_view.push(event_id.to_owned());
                    }
                }
                index = groups.next_drawn_after(index, items.len());
            }
        }

        if !self.is_current || !self.had_unread_messages { return }
        let Some(last_read_event_id) = self.last_read() else { return };
        let index_of_last_read = index_of_event(items, last_read_event_id, items.len(), usize::MAX);
        // The user may have read some of the latest messages somewhere else, so we can't tell where the new ones start yet.
        if kept_place.is_some() && index_of_last_read.is_none() { return }
        let num_not_shown = kept_place.map_or(0, |place| place.num_new_messages);
        let Some((index, mut first_unread)) = FirstUnread::find(last_read_event_id, index_of_last_read, items, num_not_shown, is_fully_paginated) else {
            // Once the user has read everything, whatever comes in next is new to them, even if they dismissed the pill before.
            if index_of_last_read.is_some() {
                self.first_unread_state = FirstUnreadState::Unseen;
            }
            return;
        };
        let slot = portal_list.drawn_slot(index);
        // If it isn't shown yet, it comes after everything else.
        let is_shown = index < items.len();
        let is_above = is_shown && (first_unread.event_id.is_none()
            || slot.map_or(index < portal_list.first_id(), |slot| slot.start < 0.0 && !is_on_screen(slot)));
        if !is_above {
            self.first_unread_ahead = first_unread.event_id.clone();
        } else if did_scroll_down && self.first_unread_state == FirstUnreadState::Unseen
            && first_unread_ahead.is_some() && first_unread_ahead == first_unread.event_id
        {
            // The user scrolled past it, maybe so fast that it was never drawn.
            self.is_first_unread_on_screen = true;
            self.mark_on_screen_as_seen();
            return;
        }
        // While the user reads one new message after the other, the next one is always right below the viewport.
        // So we only point down there once they've scrolled up past the last message that they've read.
        first_unread.is_below = index_of_last_read.is_some_and(|index| {
            let index = groups.last_drawn_at_or_before(index);
            portal_list.drawn_slot(index).map_or(index > portal_list.first_id(), |slot| slot.start >= viewport_height)
        });
        // Once the user has been there, it's easy enough for them to scroll back from less than a viewport away,
        // like for the jump to bottom button.
        let far_direction = || {
            let start = portal_list.item_start(index)?;
            let end = portal_list.item_start(index + 1)?;
            if end < -viewport_height {
                Some(false)
            } else if start > 2.0 * viewport_height {
                Some(true)
            } else {
                None
            }
        };
        match self.first_unread_state {
            FirstUnreadState::Dismissed | FirstUnreadState::ReadThrough => {}
            FirstUnreadState::Unseen if is_above || first_unread.is_below => self.first_unread = Some(first_unread),
            FirstUnreadState::Seen if let Some(is_below) = far_direction()
                && (is_below || self.has_jumped_ahead || !will_mark_as_read) =>
            {
                first_unread.is_below = is_below;
                self.first_unread = Some(first_unread);
            }
            _ => self.is_first_unread_on_screen = is_shown && slot.is_some_and(is_on_screen),
        }
    }
}

impl MentionToJumpTo {
    fn mark_as_seen(&mut self) {
        self.is_seen = true;
        self.is_skipped = false;
    }

    /// Returns whether the given timeline itself shows this message, rather than one of the room's (other) threads.
    fn is_in(&self, timeline_kind: &TimelineKind) -> bool {
        self.mention.thread_root_event_id.as_ref() == timeline_kind.thread_root_event_id()
    }
}

impl FirstUnread {
    /// Finds the first message from somebody else after the last one that the user has read,
    /// or after the start of what's loaded if that isn't. This returns its index too.
    ///
    /// `num_not_shown` is how many new messages come after the `items`. If the first one is among those, its index is the end of the `items`.
    ///
    /// Changes to the room's state don't count, since the user wouldn't jump anywhere just for those.
    fn find(
        last_read_event_id: &EventId,
        index_of_last_read: Option<usize>,
        items: &Vector<Arc<TimelineItem>>,
        num_not_shown: usize,
        is_fully_paginated: bool,
    ) -> Option<(usize, Self)> {
        let start = index_of_last_read.map_or(0, |index| index + 1);
        let mut unread = items.focus().narrow(start..).into_iter().enumerate()
            .filter_map(|(index, item)| Some((start + index, item.as_event().filter(|event| counts_as_unread(event))?)))
            .peekable();
        let (index, first_event_id) = match unread.peek() {
            Some((index, event)) => (*index, event.event_id()),
            None if num_not_shown > 0 => (items.len(), None),
            None => return None,
        };
        // If what they've last read isn't in the timeline at all, everything in it is unread.
        let is_loaded = index_of_last_read.is_some() || is_fully_paginated;
        Some((
            index,
            Self {
                last_read_event_id: last_read_event_id.to_owned(),
                event_id: first_event_id.filter(|_| is_loaded).map(ToOwned::to_owned),
                is_below: false,
                // There are always more between the ones that are shown and the ones that aren't.
                num_unread: NumUnread { num_loaded: unread.count() + num_not_shown, has_more: !is_loaded || num_not_shown > 0 },
            },
        ))
    }
}

/// Returns whether the given event would be an unread message, going by the same rules as the SDK.
pub(super) fn counts_as_unread(event: &EventTimelineItem) -> bool {
    !event.is_own() && matches!(
        event.content(),
        TimelineItemContent::MsgLike(content) if matches!(
            content.kind,
            MsgLikeKind::Message(_) | MsgLikeKind::Sticker(_) | MsgLikeKind::Poll(_) | MsgLikeKind::UnableToDecrypt(_)
        )
    )
}
