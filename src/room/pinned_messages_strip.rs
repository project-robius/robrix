//! A strip above a room's timeline that shows its pinned messages, one at a time.
//! Scrolling over it or swiping it goes to the next or previous one.
//!
//! The user can minimize it into a small bubble that floats over the top right corner of the timeline.
//! It stays there until they expand it again, or until the room's pinned messages change.

use std::sync::Arc;

use makepad_widgets::{
    animator::Ease,
    makepad_platform::event::{DigitId, ScrollEvent, ScrollPhase, finger::TAP_COUNT_DISTANCE},
    scroll_motion::{ScrollSample, estimate_release_velocity, push_sample, rested_before_release},
    *,
};
use matrix_sdk::ruma::{EventId, OwnedEventId, OwnedRoomId};
use matrix_sdk_ui::timeline::{TimelineDetails, TimelineItem};

use crate::{
    event_preview::text_preview_of_timeline_item,
    home::{rooms_list::RoomsListRef, unread_jumps::{PILL_HEIGHT, PILL_TOP_MARGIN}},
    profile::user_profile_cache::{UserProfilesUpdated, get_user_display_name_for_room},
    settings::media_preview_config::RoomMediaRules,
    shared::{hover_highlight::can_highlight, html_or_plaintext::{HtmlOrPlaintextRef, HtmlOrPlaintextWidgetRefExt}},
    sliding_sync::{RoomDataKind, TimelineEndpointsRecreated, TimelineKind},
    utils::{self, keep_key_focus_on_press, unwrapped_text_width},
};
use super::{
    message_list::RoomDataSubscription,
    pinned_messages_list::PinnedMessagesAction,
    room_action_bar::RoomActionTooltip,
    room_input_bar::min_room_height,
};

/// How high the strip is, which makes its one line of text easy to tap.
const STRIP_HEIGHT: f64 = 40.0;
const STRIP_PADDING: f64 = 14.0;
/// The space above and below the strip's buttons.
const STRIP_BUTTON_MARGIN: f64 = 4.0;
const STRIP_TOGGLE_WIDTH: f64 = 36.0;

/// The bubble is next to the pills that jump to unread messages, so it's on the same line and just as high.
const BUBBLE_HEIGHT: f64 = PILL_HEIGHT;
const BUBBLE_TOP_MARGIN: f64 = PILL_TOP_MARGIN;
/// This keeps the bubble clear of the timeline's scroll bar.
const BUBBLE_RIGHT_MARGIN: f64 = 16.0;
const BUBBLE_PADDING: f64 = 11.0;
const BUBBLE_TOGGLE_WIDTH: f64 = 24.0;

/// The strip's bottom corners are as round as those of the header above the list of rooms, and the bubble's sides are half circles.
/// Like for any `border_radius`, the radius that we see is twice as big.
const STRIP_BORDER_RADIUS: f64 = 4.0;
const BUBBLE_BORDER_RADIUS: f64 = BUBBLE_HEIGHT / 4.0;
/// How far the timeline must reach up behind the strip to show in the space that its round corners leave free.
pub const STRIP_CORNER_HEIGHT: f64 = 2.0 * STRIP_BORDER_RADIUS + 2.0 * BORDER_SIZE;
/// How far the strip's background reaches past the top of the timeline, which hides its round corners there.
const BACKGROUND_TOP_OVERHANG: f64 = 20.0;
/// The background's edge is this far inside of it, so the strip reaches past the sides of the timeline by as much.
const BORDER_SIZE: f64 = 1.0;
const PIN_ICON_SIZE: f64 = 15.0;
/// The space on both sides of the shown message, and of the text beside it.
const MESSAGE_SPACING: f64 = 9.0;
const COUNT_PADDING: f64 = 7.0;
/// A strip that's narrower than this leaves out which one of the messages it shows.
/// Otherwise, there'd be hardly any more room for that message than for the name of who sent it.
const MIN_WIDTH_WITH_COUNT: f64 = 260.0;
/// A strip that's narrower than this also leaves out our pin icon, and who sent the shown message.
/// Otherwise, there'd be no room for more than a word or two of that message.
const MIN_WIDTH_WITH_SENDER: f64 = 200.0;
/// With any less room than this, only the ellipsis at the end of the shown message would be left of it.
const MIN_MESSAGE_WIDTH: f64 = 20.0;
/// If we'd leave less height than this for the timeline, we aren't shown.
/// It's enough for a short message with its sender's name, and the room info strip beneath it.
const MIN_TIMELINE_HEIGHT: f64 = 80.0;

/// How long it takes for the strip to turn into the bubble (and the other way around), and for a message to slide into place.
const ANIMATION_DURATION_SECS: f64 = 0.25;

/// The space between two messages that slide through the strip sideways.
const SLIDE_SPACING: f64 = 24.0;
/// How far a message must be swiped to go to another one, unless half of its width (or height) is less than that.
/// This is as far as swiping a message in the timeline to reply to it.
const SWIPE_DISTANCE: f64 = 64.0;
/// A swipe counts as if it went on at its last speed for this long, so a short flick is enough.
const SWIPE_COAST_SECS: f64 = 0.3;
/// Turns of a mouse wheel with less time than this between them are all part of the same scroll.
const WHEEL_PAUSE_SECS: f64 = 0.1;
/// A scroll goes to another message right when it starts, and then again each time that it has gone on for this long.
/// Otherwise, scrolling just a bit would already skip a message.
const SCROLL_DISTANCE: f64 = 120.0;

/// How long we wait for a pinned message to load before we show something else in its place.
/// It usually takes much less time than this, so that would only flicker.
const LOADING_TIMEOUT_SECS: f64 = 1.0;

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    mod.widgets.PinnedMessagesStripButton = RobrixIconButton {
        margin: 0
        padding: 0
        spacing: 0
        align: Align{x: 0.5, y: 0.5}
        // Clicking this shouldn't take the focus or the keyboard away from the message that the user is writing.
        grab_key_focus: false
        hide_keyboard_on_tap: false
        // This shows the tooltip.
        enable_long_press: true
        draw_icon.color: (COLOR_TEXT_MUTED)
        draw_bg +: {
            color: (COLOR_TRANSPARENT)
            color_hover: (COLOR_BG_LAVENDER_DOWN)
            color_down: (COLOR_BG_LAVENDER_DOWN)
        }
        draw_text +: {
            color: (COLOR_TEXT_MUTED)
            color_hover: (COLOR_TEXT_MUTED)
            color_down: (COLOR_TEXT_MUTED)
            text_style: REGULAR_TEXT { font_size: 9 }
        }
    }

    mod.widgets.PinnedMessagesStripMessage = View {
        width: Fill, height: Fill
        align: Align{y: 0.5}
        preview := mod.widgets.MessagePreview {
            latest_message +: {
                html_view +: { html +: {
                    max_lines: 1
                    font_size: 10
                    text_style_normal +: { font_size: 10 }
                    text_style_italic +: { font_size: 10 }
                    text_style_bold +: { font_size: 10 }
                    text_style_bold_italic +: { font_size: 10 }
                    text_style_fixed +: { font_size: 10 }
                } }
                plaintext_view +: { pt_label +: {
                    max_lines: 1
                    draw_text +: { text_style +: { font_size: 10 } }
                    text: ""
                } }
            }
        }
    }

    // Where each of these goes depends on how far the strip is expanded.
    mod.widgets.PinnedMessagesStrip = #(PinnedMessagesStrip::register_widget(vm)) {
        width: Fill, height: Fill
        color: (COLOR_BG_LAVENDER)
        color_hover: (COLOR_BG_LAVENDER_HOVER)
        color_down: (COLOR_BG_LAVENDER_DOWN)
        draw_count +: {
            text_style: REGULAR_TEXT { font_size: 9 }
        }
        draw_fade +: {
            is_on_right: instance(0.0)
            pixel: fn() {
                let alpha = mix(1.0 - self.pos.x, self.pos.x, self.is_on_right)
                return vec4(self.color.rgb * alpha, alpha)
            }
        }

        background := RoundedShadowView {
            draw_bg +: {
                border_size: #(BORDER_SIZE)
                border_color: (COLOR_MENTION_POPUP_BORDER)
                shadow_color: (COLOR_SHADOW_SOFT)
                shadow_radius: 6.0
                shadow_offset: vec2(0.0, 1.0)
            }
        }
        pin_icon := Icon {
            padding: 0
            draw_icon.svg: (ICON_PIN)
            draw_icon.color: (COLOR_TEXT_PURPLE)
            icon_walk: Walk{width: #(PIN_ICON_SIZE), height: #(PIN_ICON_SIZE)}
        }
        // One of these is the shown message. The other one is only visible while they slide past each other.
        message_1 := mod.widgets.PinnedMessagesStripMessage {}
        message_2 := mod.widgets.PinnedMessagesStripMessage {}
        // Says which one of the pinned messages is shown, or how many there are if we're minimized.
        count_button := mod.widgets.PinnedMessagesStripButton {
            // The end of this text stays in place when its first number gets another digit.
            align: Align{x: 1.0, y: 0.5}
            padding: Inset{right: #(COUNT_PADDING)}
        }
        // This points to the right if it minimizes us, and turns around to point to the left if it expands us.
        toggle_button := mod.widgets.PinnedMessagesStripButton {
            draw_icon.svg: (ICON_CHEVRON_RIGHT)
            icon_walk: Walk{width: 12, height: 12}
        }
    }
}

/// Widget actions emitted by a [`PinnedMessagesStrip`].
#[derive(Clone, Debug, Default)]
pub enum PinnedMessagesStripAction {
    /// The user clicked on the given pinned message, which is in the given timeline of our room.
    MessageClicked {
        timeline_kind: TimelineKind,
        event_id: OwnedEventId,
        /// What to call this message while searching the timeline for it.
        description: String,
    },
    /// The user wants to see all of the pinned messages in their own pane, or to close that again.
    TogglePane,
    /// The user wants to minimize the strip, or to expand the bubble.
    ToggleMinimized,
    #[default]
    None,
}

/// What a [`PinnedMessagesStrip`] knows about its room, which is saved while that room isn't shown.
#[derive(Default)]
pub struct SavedPinnedMessagesStrip {
    /// The IDs of the room's pinned messages, most recently pinned last.
    pinned_events: Vec<OwnedEventId>,
    /// The ones of them that could be loaded.
    messages: Arc<Vec<Arc<TimelineItem>>>,
    /// The ones that the homeserver doesn't have, or doesn't let us see.
    unavailable: Vec<OwnedEventId>,
    /// The pinned message that the user went to, or `None` for the most recently pinned one.
    chosen_event_id: Option<OwnedEventId>,
}

impl SavedPinnedMessagesStrip {
    /// Returns the loaded messages, most recently pinned first, each with its position among all pinned messages.
    fn loaded_messages(&self) -> impl Iterator<Item = (usize, &Arc<TimelineItem>)> {
        self.pinned_events.iter().rev().enumerate()
            .filter_map(|(index, event_id)| Some((index, self.messages.iter().find(|item| is_event(item, event_id))?)))
    }

    /// Returns the message that we should show, with its position among all pinned messages.
    /// If that one isn't available, this returns the most recently pinned one that is.
    ///
    /// Returns `None` if it isn't loaded.
    fn message_to_show(&self) -> Option<(usize, &Arc<TimelineItem>)> {
        let event_id = self.chosen_event_id.as_ref().or(self.pinned_events.last())?;
        self.loaded_messages().find(|(_, item)| is_event(item, event_id) || self.unavailable.contains(event_id))
    }

    /// Returns the loaded message after or before the one at the given position, with its own position.
    /// After the last one comes the first one again, and the other way around.
    ///
    /// Returns `None` if no other message is loaded.
    fn neighbor_of(&self, index: usize, neighbor: Neighbor) -> Option<(usize, &Arc<TimelineItem>)> {
        match neighbor {
            Neighbor::Next => self.loaded_messages().find(|(other, _)| *other > index)
                .or_else(|| self.loaded_messages().next()),
            Neighbor::Previous => self.loaded_messages().take_while(|(other, _)| *other < index).last()
                .or_else(|| self.loaded_messages().last()),
        }.filter(|(other, _)| *other != index)
    }

    fn is_loading(&self) -> bool {
        self.message_to_show().is_none() && self.pinned_events.iter().any(|event_id| !self.unavailable.contains(event_id))
    }
}

fn is_event(item: &TimelineItem, event_id: &EventId) -> bool {
    item.as_event().is_some_and(|event| event.event_id() == Some(event_id))
}

/// One of the two messages around the shown one. They're most recently pinned first, so the next one was pinned earlier.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Neighbor {
    Previous,
    Next,
}

/// A pinned message that a [`PinnedMessagesStrip`] shows.
struct ShownMessage {
    /// Its position among all pinned messages, most recently pinned first.
    index: usize,
    item: Arc<TimelineItem>,
    sender_name: String,
    /// Whether the images in it are shown.
    is_showing_media: bool,
}

/// What the mouse or a finger is doing with the shown message, or with the bubble.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum PressState {
    #[default]
    None,
    Hovered,
    Pressed,
}

/// The way of something from where it was when this started to where it belongs.
struct Animation {
    from: f64,
    /// When this started, from [`Cx::monotonic_now()`].
    started_at: f64,
    next_frame: NextFrame,
}

impl Animation {
    fn new(from: f64) -> Self {
        Self { from, started_at: Cx::monotonic_now(), next_frame: NextFrame::default() }
    }

    /// Returns where it is now on its way to the given value, or `None` once it's there. Call this each time it's drawn.
    fn advance(&mut self, cx: &mut Cx, to: f64) -> Option<f64> {
        let progress = (Cx::monotonic_now() - self.started_at) / ANIMATION_DURATION_SECS;
        if progress >= 1.0 { return None }
        self.next_frame = cx.new_next_frame();
        Some(self.from + (to - self.from) * Ease::OutCubic.map(progress))
    }
}

/// How the messages slide through the strip when the user goes from one to another.
struct Slide {
    /// Whether they slide sideways, or up and down.
    axis: Vec2Index,
    /// How far the shown message is from its place, relative to the space that each message has along this axis.
    /// At 1, the previous message would be in its place, and at -1, the next one.
    offset: f64,
    motion: SlideMotion,
}

enum SlideMotion {
    None,
    /// A finger moves the shown message, whose offset was `from` when this started.
    /// The samples are how far the finger has gone since then, in pixels.
    Held { from: f64, samples: Vec<ScrollSample> },
    /// The shown message slides into its place.
    Settling(Animation),
}

impl Default for Slide {
    fn default() -> Self {
        Self { axis: Vec2Index::X, offset: 0.0, motion: SlideMotion::None }
    }
}

impl Slide {
    /// Returns which other message is visible, if the shown one is out of its place.
    fn visible_neighbor(&self) -> Option<Neighbor> {
        if self.offset > 0.0 {
            Some(Neighbor::Previous)
        } else if self.offset < 0.0 {
            Some(Neighbor::Next)
        } else {
            None
        }
    }

    fn is_held(&self) -> bool {
        matches!(self.motion, SlideMotion::Held { .. })
    }

    fn is_settling(&self) -> bool {
        matches!(self.motion, SlideMotion::Settling(_))
    }

    fn set_axis(&mut self, axis: Vec2Index) {
        if self.axis != axis {
            self.axis = axis;
            self.offset = 0.0;
        }
    }

    /// Has a finger hold the shown message, wherever that is at the moment.
    fn hold(&mut self, axis: Vec2Index) {
        self.set_axis(axis);
        self.motion = SlideMotion::Held { from: self.offset, samples: Vec::new() };
    }

    /// Moves the held message along with the finger, which has gone the given distance since it started to hold it.
    /// The `length` is the space that each message has along our axis.
    fn drag(&mut self, distance: f64, length: f64, time: f64) {
        if let SlideMotion::Held { from, samples } = &mut self.motion {
            push_sample(samples, distance, time);
            self.offset = (*from + distance / length).clamp(-1.0, 1.0);
        }
    }

    /// Lets go of the held message, which slides back into its place.
    ///
    /// Returns which other message to go to instead, if it was swiped far enough.
    fn let_go(&mut self, length: f64, time: f64) -> Option<Neighbor> {
        let SlideMotion::Held { samples, .. } = &self.motion else { return None };
        let speed = if rested_before_release(samples, time) { 0.0 } else { estimate_release_velocity(samples).0 };
        // A swipe that turned around only goes back.
        let distance = self.offset.signum() * (self.offset * length + speed * SWIPE_COAST_SECS);
        let neighbor = self.visible_neighbor().filter(|_| distance >= SWIPE_DISTANCE.min(length / 2.0));
        self.settle();
        neighbor
    }

    /// Has the shown message slide back into its place.
    fn settle(&mut self) {
        self.motion = SlideMotion::Settling(Animation::new(self.offset));
    }

    /// Has the given neighbor of the shown message slide into the place of that one.
    fn go_to(&mut self, axis: Vec2Index, neighbor: Neighbor) {
        self.set_axis(axis);
        self.offset += match neighbor {
            Neighbor::Previous => -1.0,
            Neighbor::Next => 1.0,
        };
        self.settle();
    }

    /// Moves the message along if it's sliding into its place. Call this each time it's drawn.
    fn advance(&mut self, cx: &mut Cx) {
        if let SlideMotion::Settling(animation) = &mut self.motion {
            if let Some(offset) = animation.advance(cx, 0.0) {
                self.offset = offset;
            } else {
                *self = Self::default();
            }
        }
    }
}

/// A finger, or the mouse, that pressed the shown message and can swipe it.
struct Press {
    digit_id: DigitId,
    /// Where it was when it turned out to be a swipe.
    swipe_start: Option<Vec2d>,
}

/// The user's latest scroll over the strip.
#[derive(Default)]
struct StripScroll {
    /// Which way the fingers on a trackpad are scrolling, once that's clear.
    axis: Option<Vec2Index>,
    /// How far those fingers have gone.
    travel: Vec2d,
    /// How far this has scrolled since it last went to another message.
    distance: f64,
    /// When the mouse wheel was last turned, and how far.
    last_turn: (f64, f64),
}

fn bubble_width(count_width: f64) -> f64 {
    BUBBLE_PADDING + PIN_ICON_SIZE + count_width + BUBBLE_TOGGLE_WIDTH
}

/// Where each part of a [`PinnedMessagesStrip`] is.
#[derive(Clone, Copy)]
struct Places {
    /// All of it, i.e., the strip, the bubble, or whatever is in between those while it turns from one into the other.
    whole: Rect,
    pin_icon: Rect,
    message: Rect,
    count_button: Rect,
    toggle_button: Rect,
}

impl Places {
    /// How much space each message has along the given axis while they slide through the strip.
    fn message_length(&self, axis: Vec2Index) -> f64 {
        match axis {
            Vec2Index::X => self.message.size.x + SLIDE_SPACING,
            Vec2Index::Y => self.message.size.y,
        }
    }
}

#[derive(Script, Widget)]
pub struct PinnedMessagesStrip {
    #[source] source: ScriptObjectRef,
    #[deref] view: View,
    /// This puts us over the text of the messages beneath us.
    #[redraw] #[live] draw_list: DrawList2d,
    /// Only measures the text of the `count_button`, so it has the same style.
    #[live] draw_count: DrawText,
    /// Fades out the messages at both sides while they slide past each other.
    #[live] draw_fade: DrawColor,
    #[live] color: Vec4f,
    #[live] color_hover: Vec4f,
    #[live] color_down: Vec4f,

    #[rust] room_id: Option<OwnedRoomId>,
    #[rust] saved: SavedPinnedMessagesStrip,
    /// Our subscription to the room's pinned messages, which we only need while we're expanded.
    #[rust] subscription: Option<RoomDataSubscription>,
    /// What our `message_1` and our `message_2` show. The one at `shown_view` is the shown message.
    #[rust] messages: [Option<ShownMessage>; 2],
    #[rust] shown_view: usize,
    /// Whether something changed that our texts depend on.
    #[rust] needs_update: bool,
    /// While this is running, we keep our current texts until the message that we should show has been loaded.
    #[rust] loading_timeout: Timer,
    /// Whether we show someone's user ID until we know their name.
    #[rust] is_waiting_on_profile: bool,
    /// Whether the strip is too narrow for everything that we usually show in it.
    #[rust] is_narrow: bool,
    /// Whether the room is high enough for us.
    #[rust] has_space: bool,

    #[rust] is_minimized: bool,
    /// How far we're expanded, from 0 (the bubble) to 1 (the strip).
    #[rust] expanded_fraction: f64,
    #[rust] animation: Option<Animation>,
    /// Where the mobile view's header ends, if there is one.
    #[rust] header_bottom: Option<f64>,
    /// Whether we've been drawn since our room was shown, even if it had no pinned messages.
    #[rust] is_drawn: bool,
    /// Where we were last drawn, or `None` if there was nothing to show.
    #[rust] places: Option<Places>,
    #[rust] press_state: PressState,
    #[rust] slide: Slide,
    #[rust] press: Option<Press>,
    #[rust] scroll: StripScroll,
    #[rust] tooltip: RoomActionTooltip,
}

impl ScriptHook for PinnedMessagesStrip {
    fn on_after_reload(&mut self, _vm: &mut ScriptVm) {
        // A reload resets all of our child widgets.
        self.needs_update = true;
    }
}

impl Widget for PinnedMessagesStrip {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        let slide_animation = match &self.slide.motion {
            SlideMotion::Settling(animation) => Some(animation),
            _ => None,
        };
        if self.animation.iter().chain(slide_animation).any(|animation| animation.next_frame.is_event(event).is_some()) {
            self.redraw(cx);
        }
        if self.loading_timeout.is_event(event).is_some() {
            self.loading_timeout = Timer::empty();
            self.redraw(cx);
        }
        if let Event::Actions(actions) = event {
            self.handle_actions(cx, actions);
        }
        let Some(places) = self.places else { return };

        keep_key_focus_on_press(cx, event, |_cx, abs| places.whole.contains(abs));
        let tooltips: &[(LiveId, &str)] = if self.is_minimized {
            &[(id!(background), "Show pinned messages")]
        } else {
            &[(id!(count_button), "See all pinned messages"), (id!(toggle_button), "Minimize")]
        };
        let tooltips = tooltips.iter().map(|(id, text)| (self.view.child(*id), *text));
        self.tooltip.handle_event_with_text_buttons(cx, event, tooltips, TooltipPosition::Bottom);

        self.handle_hits(cx, event, &places);
        // The bubble acts like a single button, which we've just handled ourselves.
        if !self.is_minimized || !utils::is_interactive_hit_event(event) {
            self.view.handle_event(cx, event, scope);
        }
        if let Event::Scroll(e) = event {
            self.handle_scroll(cx, e, &places);
        }
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        self.is_drawn = true;
        let space = cx.walk_turtle(walk);
        // The mobile view's header is drawn over us, so if it's right above us, our background also shows behind its round corners.
        // The views around us would clip that off, so we don't let them clip us.
        let overhang = if self.header_bottom == Some(space.pos.y) { BACKGROUND_TOP_OVERHANG } else { 0.0 };
        self.draw_list.begin_always(cx);
        cx.begin_unclipped_root_turtle_for_pass(Layout::flow_overlay());
        cx.push_clip_rect(Rect {
            pos: space.pos - dvec2(0.0, overhang),
            size: space.size + dvec2(0.0, overhang),
        });
        if self.is_shown() {
            self.draw_parts(cx, scope, space);
        } else {
            self.places = None;
        }
        cx.pop_clip_rect();
        cx.end_pass_sized_turtle_no_clip();
        self.draw_list.end(cx);
        DrawStep::done()
    }
}

impl PinnedMessagesStrip {
    fn is_shown(&self) -> bool {
        self.has_space && !self.saved.pinned_events.is_empty()
    }

    fn handle_actions(&mut self, cx: &mut Cx, actions: &Actions) {
        let Some(our_room_id) = self.room_id.clone() else { return };
        for action in actions {
            match action.downcast_ref() {
                Some(PinnedMessagesAction::Updated { room_id, messages, unavailable, .. }) if *room_id == our_room_id => {
                    if !Arc::ptr_eq(&self.saved.messages, messages) || self.saved.unavailable != *unavailable {
                        self.saved.messages = messages.clone();
                        self.saved.unavailable = unavailable.clone();
                        self.needs_update = true;
                        self.redraw(cx);
                    }
                }
                Some(PinnedMessagesAction::Failed { room_id, error }) if *room_id == our_room_id => {
                    warning!("Failed to load the messages for the strip with room {room_id}'s pinned messages: {error}");
                }
                _ => {}
            }
            if self.subscription.is_some()
                && let Some(TimelineEndpointsRecreated { room_id }) = action.downcast_ref()
                && *room_id == our_room_id
            {
                // That ended our subscription, so we need a new one.
                RoomDataSubscription::subscribe(&mut self.subscription, &our_room_id, RoomDataKind::PinnedMessages);
            }
            if self.is_waiting_on_profile && action.downcast_ref::<UserProfilesUpdated>().is_some() {
                self.needs_update = true;
                self.redraw(cx);
            }
        }

        if self.view.child(id!(count_button)).as_button().clicked(actions) {
            cx.widget_action(self.widget_uid(), PinnedMessagesStripAction::TogglePane);
        }
        if self.view.child(id!(toggle_button)).as_button().clicked(actions) {
            cx.widget_action(self.widget_uid(), PinnedMessagesStripAction::ToggleMinimized);
        }
    }

    /// Handles the mouse or a finger on the shown message, or anywhere on the bubble.
    fn handle_hits(&mut self, cx: &mut Cx, event: &Event, places: &Places) {
        if let Event::ClearHover = event {
            self.set_press_state(cx, PressState::None);
            if self.press.take().is_some() && self.slide.is_held() {
                self.slide.settle();
                self.redraw(cx);
            }
        }
        let area = self.view.child(id!(background)).area();
        let buttons_left = if self.is_minimized { f64::INFINITY } else { places.count_button.pos.x };
        let hit = event.hits_with_test(cx, area, |abs, rect, inset|
            Inset::rect_contains_with_inset(abs, rect, inset) && abs.x < buttons_left
        );
        match hit {
            Hit::FingerHoverIn(e) => {
                cx.set_cursor(MouseCursor::Hand);
                // The bubble is a button, so it always reacts to the mouse.
                if self.is_minimized || can_highlight(cx, &e.device) {
                    self.set_press_state(cx, PressState::Hovered);
                }
            }
            Hit::FingerHoverOut(_) => self.set_press_state(cx, PressState::None),
            Hit::FingerDown(fe) if fe.is_primary_hit() => {
                if self.is_minimized || can_highlight(cx, &fe.device) {
                    self.set_press_state(cx, PressState::Pressed);
                }
                // In the mobile view, swiping to the right goes back. That still works from the edge of the screen,
                // i.e., if it starts to the left of the message.
                let can_swipe = !self.is_minimized && fe.abs.x >= places.message.pos.x && self.has_neighbors();
                if can_swipe {
                    cx.claim_finger_drag(fe.digit_id);
                }
                self.press = can_swipe.then_some(Press { digit_id: fe.digit_id, swipe_start: None });
            }
            Hit::FingerMove(fe) => self.handle_finger_move(cx, &fe, places),
            Hit::FingerUp(fe) => {
                let is_still_hovered = fe.is_over && fe.device.has_hovers() && self.press_state == PressState::Pressed;
                self.set_press_state(cx, if is_still_hovered { PressState::Hovered } else { PressState::None });
                self.press = None;
                if self.slide.is_held() {
                    if fe.is_sweep {
                        // The system took this finger over, e.g., to go back.
                        self.slide.settle();
                        self.redraw(cx);
                    } else {
                        self.let_go(cx, places, fe.time);
                    }
                } else if fe.is_over && fe.is_primary_hit() && fe.was_tap() {
                    self.on_click(cx);
                }
            }
            _ => {}
        }
    }

    /// Has the shown message follow the finger that pressed it, once that has gone too far to be a click.
    fn handle_finger_move(&mut self, cx: &mut Cx, fe: &FingerMoveEvent, places: &Places) {
        let Some(press) = self.press.as_mut().filter(|press| press.digit_id == fe.digit_id) else { return };
        let start = match press.swipe_start {
            Some(start) => start,
            None if fe.move_distance() < TAP_COUNT_DISTANCE => return,
            None => {
                let travel = fe.abs - fe.abs_start;
                self.slide.hold(if travel.x.abs() >= travel.y.abs() { Vec2Index::X } else { Vec2Index::Y });
                press.swipe_start = Some(fe.abs);
                if !fe.device.has_hovers() {
                    self.set_press_state(cx, PressState::None);
                }
                fe.abs
            }
        };
        let axis = self.slide.axis;
        self.slide.drag((fe.abs - start).index(axis), places.message_length(axis), fe.time);
        self.redraw(cx);
    }

    /// Goes through the messages while the user scrolls over the strip, in either direction.
    ///
    /// On a trackpad, the shown message follows fingers that go sideways. All other scrolling goes from one message to the next.
    fn handle_scroll(&mut self, cx: &mut Cx, e: &ScrollEvent, places: &Places) {
        let area = self.view.child(id!(background)).area();
        let can_scroll = !self.is_minimized && places.whole.contains(e.abs) && self.has_neighbors();
        // We take both directions, such that nothing else scrolls along, and the mobile view doesn't go back.
        let is_ours = [Vec2Index::X, Vec2Index::Y].map(|axis| cx.is_scroll_owner(e, area, axis, can_scroll));
        if is_ours == [false; 2] { return }
        match e.phase {
            // A mouse wheel, or a trackpad on a platform where that acts like one.
            ScrollPhase::None => {
                let axis = if e.scroll.x.abs() > e.scroll.y.abs() { Vec2Index::X } else { Vec2Index::Y };
                let distance = e.scroll.index(axis);
                if distance == 0.0 { return }
                let (last_time, last_distance) = std::mem::replace(&mut self.scroll.last_turn, (e.time, distance));
                let is_start = e.time - last_time > WHEEL_PAUSE_SECS;
                // After the fingers let go of such a trackpad, it keeps scrolling for a while, but slower and slower.
                let is_coasting = !is_start && distance.abs() < last_distance.abs();
                if !is_coasting {
                    self.scroll_by(cx, axis, distance, is_start);
                }
            }
            // This also comes if the system took the scroll over.
            ScrollPhase::Began => {
                self.scroll = StripScroll::default();
                if self.slide.is_held() {
                    self.slide.settle();
                    self.redraw(cx);
                }
            }
            ScrollPhase::Changed => {
                self.scroll.travel += e.scroll;
                let travel = self.scroll.travel;
                match self.scroll.axis {
                    Some(Vec2Index::X) => {
                        self.slide.drag(-travel.x, places.message_length(Vec2Index::X), e.time);
                        self.redraw(cx);
                    }
                    Some(Vec2Index::Y) => self.scroll_by(cx, Vec2Index::Y, e.scroll.y, false),
                    None if travel.length() < TAP_COUNT_DISTANCE => {}
                    None if travel.x.abs() > travel.y.abs() => {
                        self.scroll = StripScroll { axis: Some(Vec2Index::X), ..Default::default() };
                        self.slide.hold(Vec2Index::X);
                    }
                    None => {
                        self.scroll.axis = Some(Vec2Index::Y);
                        self.scroll_by(cx, Vec2Index::Y, travel.y, true);
                    }
                }
            }
            ScrollPhase::Ended => {
                self.scroll = StripScroll::default();
                if self.slide.is_held() {
                    self.let_go(cx, places, e.time);
                }
            }
            // Once the fingers are lifted, we stay at the message that they went to.
            ScrollPhase::Touched | ScrollPhase::Momentum | ScrollPhase::MomentumEnded => {}
        }
    }

    /// Goes to another message at the start of a scroll, and then each time that it has gone on for long enough.
    fn scroll_by(&mut self, cx: &mut Cx, axis: Vec2Index, distance: f64, is_start: bool) {
        self.scroll.distance += distance;
        if is_start || (self.scroll.distance.abs() >= SCROLL_DISTANCE && !self.slide.is_settling()) {
            self.scroll.distance = 0.0;
            self.go_to(cx, axis, if distance > 0.0 { Neighbor::Next } else { Neighbor::Previous });
        }
    }

    /// Lets go of the shown message, which makes way for another one if it was swiped far enough.
    fn let_go(&mut self, cx: &mut Cx, places: &Places, time: f64) {
        let axis = self.slide.axis;
        if let Some(neighbor) = self.slide.let_go(places.message_length(axis), time) {
            self.go_to(cx, axis, neighbor);
        }
        self.redraw(cx);
    }

    /// Returns the message that we show, if it's loaded.
    fn shown_message(&self) -> Option<&ShownMessage> {
        self.messages[self.shown_view].as_ref()
    }

    /// Whether there are any other messages to go to.
    fn has_neighbors(&self) -> bool {
        self.shown_message().is_some_and(|shown| self.saved.neighbor_of(shown.index, Neighbor::Next).is_some())
    }

    /// Goes to the next or previous message, which slides along the given axis into the place of the shown one.
    fn go_to(&mut self, cx: &mut Cx, axis: Vec2Index, neighbor: Neighbor) {
        let Some(event_id) = self.shown_message()
            .and_then(|shown| self.saved.neighbor_of(shown.index, neighbor)?.1.as_event()?.event_id())
            .map(ToOwned::to_owned)
        else { return };
        self.saved.chosen_event_id = Some(event_id);
        // The message that was shown until now stays in its view, and slides out of sight in there.
        self.shown_view = 1 - self.shown_view;
        self.slide.go_to(axis, neighbor);
        self.needs_update = true;
        self.update_texts(cx);
        self.redraw(cx);
    }

    fn set_press_state(&mut self, cx: &mut Cx, press_state: PressState) {
        if self.press_state != press_state {
            self.press_state = press_state;
            self.redraw(cx);
        }
    }

    /// Handles a click on the shown message, or anywhere on the bubble.
    fn on_click(&mut self, cx: &mut Cx) {
        let uid = self.widget_uid();
        if self.is_minimized {
            cx.widget_action(uid, PinnedMessagesStripAction::ToggleMinimized);
            return;
        }
        let Some(room_id) = self.room_id.clone() else { return };
        let Some(shown) = self.shown_message() else {
            // The pane says why there's no message to show.
            cx.widget_action(uid, PinnedMessagesStripAction::TogglePane);
            return;
        };
        let Some(event) = shown.item.as_event() else { return };
        let Some(event_id) = event.event_id() else { return };
        // The main timeline doesn't show thread replies, so a reply must be shown in its thread.
        let timeline_kind = match event.content().thread_root() {
            Some(thread_root_event_id) => TimelineKind::Thread { room_id, thread_root_event_id },
            None => TimelineKind::MainRoom { room_id },
        };
        cx.widget_action(uid, PinnedMessagesStripAction::MessageClicked {
            timeline_kind,
            event_id: event_id.to_owned(),
            description: format!("the pinned message from {}", shown.sender_name),
        });
        // The next click is for the next message.
        self.go_to(cx, Vec2Index::Y, Neighbor::Next);
    }

    /// Draws each of our parts in its place within the given `space`.
    fn draw_parts(&mut self, cx: &mut Cx2d, scope: &mut Scope, space: Rect) {
        self.slide.advance(cx);
        let is_narrow = space.size.x < MIN_WIDTH_WITH_SENDER;
        if self.is_narrow != is_narrow {
            self.is_narrow = is_narrow;
            self.needs_update = true;
        }
        self.update_texts(cx);
        let [background, pin_icon, count_button, toggle_button] =
            [id!(background), id!(pin_icon), id!(count_button), id!(toggle_button)].map(|id| self.view.child(id));
        let num_pinned = self.saved.pinned_events.len();
        let count_width = if self.is_minimized {
            self.count_width(cx, &num_pinned.to_string())
        } else if space.size.x >= MIN_WIDTH_WITH_COUNT && !count_button.text().is_empty() {
            // All digits are equally wide, so this has enough space for any of the messages.
            self.count_width(cx, &format!("{num_pinned} of {num_pinned}"))
        } else {
            0.0
        };
        let places = self.find_places(space, count_width);
        self.places = Some(places);

        let color = match self.press_state {
            PressState::None => self.color,
            PressState::Hovered => self.color_hover,
            PressState::Pressed => self.color_down,
        };
        let border_radius = BUBBLE_BORDER_RADIUS + (STRIP_BORDER_RADIUS - BUBBLE_BORDER_RADIUS) * self.expanded_fraction;
        if let Some(mut background) = background.borrow_mut::<View>() {
            background.draw_bg.set_dyn_instance(cx, id!(color), &[color.x, color.y, color.z, color.w]);
            background.draw_bg.set_uniform(cx, id!(border_radius), &[border_radius as f32]);
        }
        let overhang = dvec2(BORDER_SIZE, BACKGROUND_TOP_OVERHANG) * self.expanded_fraction;
        background.draw_walk_all(cx, scope, Walk::abs_rect(Rect {
            pos: places.whole.pos - overhang,
            size: places.whole.size + dvec2(2.0 * overhang.x, overhang.y),
        }));
        cx.push_clip_rect(places.whole);
        pin_icon.draw_walk_all(cx, scope, Walk::abs_rect(places.pin_icon));
        cx.pop_clip_rect();
        if places.message.size.x >= MIN_MESSAGE_WIDTH {
            self.draw_messages(cx, scope, &places, color);
        }
        count_button.set_visible(cx, count_width > 0.0);
        count_button.draw_walk_all(cx, scope, Walk::abs_rect(places.count_button));
        if let Some(mut button) = toggle_button.borrow_mut::<Button>() {
            button.draw_icon.rotation = ((1.0 - self.expanded_fraction) * std::f64::consts::PI) as f32;
        }
        toggle_button.draw_walk_all(cx, scope, Walk::abs_rect(places.toggle_button));
    }

    /// Draws the shown message, and the other one that slides past it (if any), on a background with the given color.
    fn draw_messages(&mut self, cx: &mut Cx2d, scope: &mut Scope, places: &Places, color: Vec4f) {
        let place = places.message;
        let Slide { axis, offset, .. } = self.slide;
        if offset == 0.0 {
            self.message_view(self.shown_view).draw_walk_all(cx, scope, Walk::abs_rect(place));
            return;
        }
        cx.push_clip_rect(Rect {
            pos: place.pos - dvec2(MESSAGE_SPACING, 0.0),
            size: place.size + dvec2(2.0 * MESSAGE_SPACING, -2.0 * BORDER_SIZE),
        });
        for (view, offset) in [(self.shown_view, offset), (1 - self.shown_view, offset - offset.signum())] {
            let pos = place.pos + Vec2d::from_index_pair(axis, offset * places.message_length(axis), 0.0);
            self.message_view(view).draw_walk_all(cx, scope, Walk::abs_rect(Rect { pos, size: place.size }));
        }
        self.draw_fade.color = color;
        for (is_on_right, left) in [(0.0, place.pos.x - MESSAGE_SPACING), (1.0, place.pos.x + place.size.x)] {
            self.draw_fade.set_dyn_instance(cx, id!(is_on_right), &[is_on_right]);
            self.draw_fade.draw_abs(cx, Rect { pos: dvec2(left, place.pos.y), size: dvec2(MESSAGE_SPACING, place.size.y) });
        }
        cx.pop_clip_rect();
    }

    /// Returns how wide the `count_button` is with the given text.
    fn count_width(&self, cx: &mut Cx, count: &str) -> f64 {
        unwrapped_text_width(cx, &self.draw_count, count).ceil() + 2.0 * COUNT_PADDING
    }

    /// Finds the place for each of our parts within the given `space`, which is the timeline and any space that we have above it.
    fn find_places(&self, space: Rect, count_width: f64) -> Places {
        let between = |bubble: f64, strip: f64| bubble + (strip - bubble) * self.expanded_fraction;
        let space_right = space.pos.x + space.size.x;
        let left = between(space_right - BUBBLE_RIGHT_MARGIN - bubble_width(count_width), space.pos.x);
        let right = between(space_right - BUBBLE_RIGHT_MARGIN, space_right);
        let whole = Rect {
            pos: dvec2(left, space.pos.y + between(BUBBLE_TOP_MARGIN, 0.0)),
            size: dvec2(right - left, between(BUBBLE_HEIGHT, STRIP_HEIGHT)),
        };
        let button_margin = between(0.0, STRIP_BUTTON_MARGIN);
        let button = |left: f64, width: f64| Rect {
            pos: dvec2(left, whole.pos.y + button_margin),
            size: dvec2(width, whole.size.y - 2.0 * button_margin),
        };
        let toggle_width = between(BUBBLE_TOGGLE_WIDTH, STRIP_TOGGLE_WIDTH);
        let toggle_button = button(right - button_margin - toggle_width, toggle_width);
        let count_button = button(toggle_button.pos.x - count_width, count_width);
        // In a narrow strip, this icon is out of sight past the left edge.
        let pin_icon_left = between(BUBBLE_PADDING, if self.is_narrow { -PIN_ICON_SIZE } else { STRIP_PADDING });
        let pin_icon = Rect {
            pos: dvec2(left + pin_icon_left, whole.pos.y + (whole.size.y - PIN_ICON_SIZE) / 2.0),
            size: dvec2(PIN_ICON_SIZE, PIN_ICON_SIZE),
        };
        let message_left = left + (pin_icon_left + PIN_ICON_SIZE + MESSAGE_SPACING).max(STRIP_PADDING);
        let message = Rect {
            pos: dvec2(message_left, whole.pos.y),
            size: dvec2((count_button.pos.x - MESSAGE_SPACING - message_left).max(0.0), whole.size.y),
        };
        Places { whole, pin_icon, message, count_button, toggle_button }
    }

    /// Returns our `message_1` or our `message_2`.
    fn message_view(&self, view: usize) -> WidgetRef {
        self.view.child([id!(message_1), id!(message_2)][view])
    }

    fn message_preview(&self, view: usize) -> HtmlOrPlaintextRef {
        self.message_view(view).child_by_path(ids!(preview.latest_message)).as_html_or_plaintext()
    }

    /// Has our child widgets show the current message, the one that slides past it (if any), and how many there are,
    /// if anything about that has changed.
    fn update_texts(&mut self, cx: &mut Cx) {
        let Some(room_id) = self.room_id.clone() else { return };
        let media_rules = if cx.has_global::<RoomsListRef>() {
            cx.get_global::<RoomsListRef>().get_room_media_rules(&room_id)
        } else {
            None
        }.unwrap_or_default();
        // The user can change whose images are shown at any time.
        let has_media_changed = self.messages.iter().flatten().any(|shown|
            shown.item.as_event().is_some_and(|event| media_rules.should_show_media_from(cx, event.sender()) != shown.is_showing_media)
        );
        let needs_update = (self.needs_update || has_media_changed)
            && (self.is_minimized || self.loading_timeout.is_empty() || !self.saved.is_loading());
        if needs_update {
            self.needs_update = false;
            self.is_waiting_on_profile = false;
            let message_to_show = self.saved.message_to_show().or_else(|| self.saved.loaded_messages().next())
                .map(|(index, item)| (index, item.clone()));
            self.show_message(cx, &room_id, &media_rules, self.shown_view, message_to_show);

            let num_pinned = self.saved.pinned_events.len();
            let count = match self.shown_message() {
                _ if self.is_minimized => num_pinned.to_string(),
                Some(shown) if num_pinned > 1 => format!("{} of {num_pinned}", shown.index + 1),
                // We either show the only pinned message, or say how many there are in the message's place.
                _ => String::new(),
            };
            self.view.child(id!(count_button)).set_text(cx, &count);
        }

        let other_view = 1 - self.shown_view;
        let neighbor = self.slide.visible_neighbor()
            .and_then(|neighbor| self.saved.neighbor_of(self.shown_message()?.index, neighbor))
            .map(|(index, item)| (index, item.clone()));
        if let Some((_, item)) = &neighbor
            && (needs_update || self.messages[other_view].as_ref().is_none_or(|other| !Arc::ptr_eq(&other.item, item)))
        {
            self.show_message(cx, &room_id, &media_rules, other_view, neighbor);
        }
    }

    /// Has our `message_1` or our `message_2` show the given message, which has the given position among all pinned messages.
    /// Without a message, it says how many there are.
    fn show_message(
        &mut self,
        cx: &mut Cx,
        room_id: &OwnedRoomId,
        media_rules: &RoomMediaRules,
        view: usize,
        message: Option<(usize, Arc<TimelineItem>)>,
    ) {
        let preview = self.message_preview(view);
        self.messages[view] = None;
        if let Some((index, item)) = message && let Some(event) = item.as_event() {
            let sender_name = match event.sender_profile() {
                TimelineDetails::Ready(profile) => profile.display_name.clone(),
                _ => {
                    let name = get_user_display_name_for_room(cx, event.sender().to_owned(), Some(room_id), true);
                    self.is_waiting_on_profile |= !name.was_found();
                    name.into_option()
                }
            }.unwrap_or_else(|| event.sender().to_string());
            let text_preview = text_preview_of_timeline_item(event.content(), event.sender(), &sender_name);
            let html = if self.is_narrow {
                text_preview.format_under_username(&sender_name, true)
            } else {
                text_preview.format_with(&sender_name, true)
            };
            let is_showing_media = media_rules.should_show_media_from(cx, event.sender());
            preview.show_message_html(cx, &utils::replace_linebreaks_separators(&html, true), is_showing_media);
            self.messages[view] = Some(ShownMessage { index, item: item.clone(), sender_name, is_showing_media });
        } else {
            let num_pinned = self.saved.pinned_events.len();
            preview.show_plaintext(cx, if num_pinned == 1 { "1 pinned message".to_string() } else { format!("{num_pinned} pinned messages") });
        }
    }

    /// Stops any swiping or scrolling through the messages, right where the shown one belongs.
    fn stop_sliding(&mut self) {
        self.slide = Slide::default();
        self.press = None;
        self.scroll = StripScroll::default();
    }
}

impl PinnedMessagesStripRef {
    /// Shows the messages with the given IDs (most recently pinned last), which are the ones that are pinned in the given room.
    /// This hides us if there are none, or if a room of the given size is too low for us.
    /// The `header_bottom` is where the mobile view's header ends, if there is one.
    ///
    /// Call this right before we're drawn. It returns how much space we need above the timeline.
    pub fn update(
        &self,
        cx: &mut Cx,
        room_id: &OwnedRoomId,
        pinned_events: &[OwnedEventId],
        is_minimized: bool,
        room_size: Vec2d,
        header_bottom: Option<f64>,
    ) -> f64 {
        let Some(mut inner) = self.borrow_mut() else { return 0.0 };
        let inner = &mut *inner;
        inner.header_bottom = header_bottom;
        if inner.room_id.as_ref() != Some(room_id) {
            inner.room_id = Some(room_id.clone());
        }

        let target_fraction = if is_minimized { 0.0 } else { 1.0 };
        let was_shown = inner.is_shown();
        let had_space = inner.has_space;
        inner.has_space = room_size.y >= min_room_height(room_size.x) + STRIP_HEIGHT + MIN_TIMELINE_HEIGHT;
        let are_pins_changed = inner.saved.pinned_events != pinned_events;
        if are_pins_changed {
            // If something new was pinned, we show that. Otherwise, we keep showing the same message if it's still pinned.
            let is_something_new = pinned_events.last().is_some_and(|event_id| !inner.saved.pinned_events.contains(event_id));
            inner.saved.chosen_event_id.take_if(|event_id| is_something_new || !pinned_events.contains(event_id));
            inner.saved.pinned_events = pinned_events.to_vec();
            inner.needs_update = true;
            inner.stop_sliding();
        }
        if !inner.is_shown() {
            inner.subscription = None;
            inner.animation = None;
            inner.press_state = PressState::None;
            inner.tooltip.hide(cx);
            return 0.0;
        }

        if inner.is_minimized != is_minimized || !was_shown {
            inner.is_minimized = is_minimized;
            inner.needs_update = true;
            inner.press_state = PressState::None;
            inner.stop_sliding();
            inner.view.button(cx, ids!(toggle_button)).reset_hover(cx);
            inner.tooltip.hide(cx);
            if !was_shown {
                inner.expanded_fraction = if had_space { 0.0 } else { target_fraction };
            }
            // When a room is shown, we're there from the start.
            inner.animation = (inner.is_drawn && inner.expanded_fraction != target_fraction)
                .then(|| Animation::new(inner.expanded_fraction));
        }
        if let Some(fraction) = inner.animation.as_mut().and_then(|animation| animation.advance(cx, target_fraction)) {
            inner.expanded_fraction = fraction;
        } else {
            inner.expanded_fraction = target_fraction;
            inner.animation = None;
        }

        if is_minimized {
            inner.subscription = None;
        } else {
            let was_subscribed = inner.subscription.is_some();
            if !was_subscribed {
                RoomDataSubscription::subscribe(&mut inner.subscription, room_id, RoomDataKind::PinnedMessages);
            }
            if (are_pins_changed || !was_subscribed) && inner.saved.is_loading() {
                cx.stop_timer(inner.loading_timeout);
                inner.loading_timeout = cx.start_timeout(LOADING_TIMEOUT_SECS);
            }
        }
        // The timeline keeps its end in place, so this doesn't move its messages,
        // except at its very top, where there are no others to fill this space.
        (STRIP_HEIGHT * inner.expanded_fraction).round()
    }

    /// Returns where we float over the given rect of the timeline if we're minimized, or are about to be.
    pub fn bubble_rect(&self, cx: &mut Cx, timeline: Rect) -> Option<Rect> {
        let inner = self.borrow()?;
        if !inner.is_shown() || !inner.is_minimized { return None }
        let width = bubble_width(inner.count_width(cx, &inner.saved.pinned_events.len().to_string()));
        Some(Rect {
            pos: dvec2(timeline.pos.x + timeline.size.x - BUBBLE_RIGHT_MARGIN - width, timeline.pos.y + BUBBLE_TOP_MARGIN),
            size: dvec2(width, BUBBLE_HEIGHT),
        })
    }

    /// Returns whether the given position is on us.
    pub fn contains(&self, abs: Vec2d) -> bool {
        self.borrow().is_some_and(|inner| inner.places.is_some_and(|places| places.whole.contains(abs)))
    }

    /// Forgets everything about the current room, such that we can show another one, and returns what we need to show it again.
    pub fn save_state(&self) -> SavedPinnedMessagesStrip {
        let Some(mut inner) = self.borrow_mut() else { return SavedPinnedMessagesStrip::default() };
        inner.stop_sliding();
        std::mem::take(&mut inner.saved)
    }

    /// Shows a room again that was shown before.
    pub fn restore_state(&self, saved: SavedPinnedMessagesStrip) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.saved = saved;
            inner.needs_update = true;
        }
    }

    /// Forgets everything about the current room, such that we can show another one.
    pub fn reset(&self, cx: &mut Cx) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.room_id = None;
        inner.saved = SavedPinnedMessagesStrip::default();
        inner.subscription = None;
        inner.messages = [None, None];
        for view in 0..2 {
            inner.message_preview(view).show_plaintext(cx, "");
        }
        inner.view.child(id!(count_button)).set_text(cx, "");
        inner.is_waiting_on_profile = false;
        inner.animation = None;
        inner.is_drawn = false;
        inner.places = None;
        inner.press_state = PressState::None;
        inner.stop_sliding();
        inner.tooltip.hide(cx);
    }
}
