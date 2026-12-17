//! Swiping a message to the left with a finger replies to it, or edits it if it's the user's own.
//!
//! The message follows the finger exactly until it reaches its action point, and then slows down.
//! When the finger turns back, the message follows it exactly again, so its action is soon canceled.
//! Moving away, it uncovers an icon in a circle near the right edge, which shows what letting go will do.
//! The circle then moves along with the middle of the space that the message left behind.
//! At the action point, the circle fills in and springs a bit bigger, and the device taps.
//! Letting go then takes that action, and the message slides back into place either way.
//!
//! Only a touch can swipe a message: a mouse drag selects text instead.
//! The swipe goes to the left because swiping to the right goes back, e.g., in the mobile view.

use std::f64::consts::PI;

use makepad_widgets::{makepad_platform::event::{DigitId, finger::{TAP_COUNT_DISTANCE, TouchState}}, *};
use robius_haptics::Feedback;

use super::{new_message_context_menu::{MessageAbilities, MessageDetails}, room_screen::MessageAction};

/// How far a finger must go sideways before we decide whether it's swiping a message.
const SWIPE_DECISION_DISTANCE: f64 = 10.0;
/// How steeply a swipe can start out, as how far it goes up or down for each pixel that it goes left: tan(30°).
const SWIPE_MAX_SLOPE: f64 = 0.577;
/// How far a message must be swiped to take its action.
const ACTION_DISTANCE: f64 = 64.0;
/// How fast a message moves further past its action point, compared to the finger. It comes back as fast as the finger.
const SPEED_PAST_ACTION: f64 = 0.25;
/// How long a message takes to slide back into place once it's let go, in seconds.
const SETTLE_DURATION: f64 = 0.25;
/// The width and height of the circle that the icon is drawn in.
const CIRCLE_SIZE: f64 = 28.0;
/// The width and height of the icon.
const ICON_SIZE: f64 = 16.0;
/// How far the circle is from the timeline's right edge before the message has moved far enough to center it.
const CIRCLE_RIGHT_MARGIN: f64 = 10.0;
/// How much bigger the circle is while letting go would take the swipe's action.
const ARMED_SCALE: f64 = 1.12;
/// The biggest that the circle gets, when it overshoots its armed size.
const MAX_SCALE: f64 = 1.2;
/// How long the circle takes to spring to its new size, in seconds.
const SPRING_DURATION: f64 = 0.3;

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    mod.widgets.MessageSwipeBase = #(MessageSwipe::script_component(vm))

    // The icon that swiping a message reveals, whose circle fills in once the message has gone far enough to take its action.
    mod.widgets.MessageSwipe = mod.widgets.MessageSwipeBase {
        circle_color: (COLOR_BG_NEUTRAL)
        circle_color_reply: (COLOR_ROBRIX_PURPLE)
        circle_color_edit: (COLOR_ACTIVE_PRIMARY)
        icon_color: (COLOR_TEXT_MUTED)
        icon_color_active: (COLOR_TEXT_ON_ACCENT)

        draw_circle: mod.draw.DrawColor {
            pixel: fn() {
                let sdf = Sdf2d.viewport(self.pos * self.rect_size)
                let c = self.rect_size.x * 0.5
                sdf.circle(c, c, c - 1.0)
                return sdf.fill(self.color)
            }
        }
        draw_reply_icon: mod.draw.DrawSvg { svg: (ICON_REPLY) }
        draw_edit_icon: mod.draw.DrawSvg { svg: (ICON_EDIT) }
    }
}

/// What letting go of a swiped message does, which double-tapping it can also do (see [`super::message_double_tap`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReplyOrEdit {
    Reply,
    Edit,
}

impl ReplyOrEdit {
    /// The user's own message is edited, if it can be edited, and any other message is replied to.
    pub fn for_message(abilities: MessageAbilities) -> Option<Self> {
        // Only the user's own messages can be edited.
        if abilities.contains(MessageAbilities::CanEdit) {
            Some(Self::Edit)
        } else if abilities.contains(MessageAbilities::CanReplyTo) {
            Some(Self::Reply)
        } else {
            None
        }
    }

    /// The action that replies to the given message, or edits it.
    pub fn message_action(self, details: MessageDetails) -> MessageAction {
        match self {
            Self::Reply => MessageAction::Reply(details),
            Self::Edit => MessageAction::Edit(details),
        }
    }
}

/// What a swipe did, which its message has to act on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SwipeUpdate {
    /// Nothing that the message needs to know about.
    None,
    /// The finger swiping the message moved it, changed its icon, or took its press from something within it,
    /// so it must be drawn again.
    Moved,
    /// The message or its icon moved along with an animation, so it must be drawn again.
    Animated,
    /// A finger started swiping the message.
    Started,
    /// The finger let go of the message, which takes the given action, if any.
    /// The message now slides back into place.
    Released(Option<ReplyOrEdit>),
    /// The message has slid back into place.
    Ended,
}

#[derive(Clone, Copy, Debug, Default)]
enum SwipeState {
    #[default]
    Idle,
    /// A finger landed on the message, which may turn out to be a swipe once it has moved far enough to tell.
    Pressed { digit_id: DigitId, action: ReplyOrEdit },
    /// A finger is swiping the message, which takes its `action` if it's let go while `is_armed`.
    /// The finger has gone at most `peak` to the left of where it landed.
    Swiping { digit_id: DigitId, action: ReplyOrEdit, is_armed: bool, peak: f64 },
    /// The message is sliding back into place from `from`, where it was let go.
    Settling { from: f64, animation: Animation },
}

/// An animation that starts at the first frame after it's created.
#[derive(Clone, Copy, Debug, Default)]
struct Animation {
    start_time: Option<f64>,
}

impl Animation {
    /// Returns how far along the animation is at the given frame `time`, from 0 to 1.
    fn progress(&mut self, time: f64, duration: f64) -> f64 {
        let start_time = *self.start_time.get_or_insert(time);
        ((time - start_time) / duration).clamp(0.0, 1.0)
    }
}

/// A message's swipe, which its `Message` gives events to, and the icon that it reveals.
#[derive(Script, ScriptHook)]
pub struct MessageSwipe {
    #[source] source: ScriptObjectRef,
    /// The colors of the circle and its icon, which change once the message has gone far enough to take its action.
    /// The circle then fills in with that action's color.
    #[live] circle_color: Vec4f,
    #[live] circle_color_reply: Vec4f,
    #[live] circle_color_edit: Vec4f,
    #[live] icon_color: Vec4f,
    #[live] icon_color_active: Vec4f,
    #[live] draw_circle: DrawColor,
    #[live] draw_reply_icon: DrawSvg,
    #[live] draw_edit_icon: DrawSvg,

    /// Where a finger can start swiping the message: the place where it belongs in the timeline.
    #[rust] area: Area,
    #[rust] state: SwipeState,
    /// How far to the left of where it belongs the message is.
    #[rust] offset: f64,
    /// The action whose icon the swipe reveals, if any.
    #[rust] icon: Option<ReplyOrEdit>,
    /// Whether letting go takes the `icon`'s action, which fills in its circle.
    #[rust] is_icon_active: bool,
    /// The circle's spring to its new size, while it's springing.
    #[rust] spring: Option<Animation>,
    /// How far along the circle's latest spring is, from 0 to 1.
    #[rust] spring_progress: f64,
    /// The circle's scale when its latest spring started.
    #[rust] spring_from: f64,
    /// The frame that an animation asked for, while one is running.
    #[rust] next_frame: Option<NextFrame>,
}

impl MessageSwipe {
    /// Handles an event for the message, which may swipe it.
    ///
    /// Call it after the message and everything in it have handled the event, given the area
    /// that had claimed the pointer before them (see [`Event::pointer_claimed_area()`]),
    /// and the `action` that swiping the message takes, if it can be swiped.
    pub fn handle_event(&mut self, cx: &mut Cx, event: &Event, claim_before: Area, action: Option<ReplyOrEdit>) -> SwipeUpdate {
        // A hidden message (e.g., one scrolled out of view) misses the frame that it asked for,
        // and gets a later one once it's shown again, so any later frame counts too.
        if let Event::NextFrame(ne) = event
            && self.next_frame.is_some_and(|next_frame| ne.set.iter().any(|frame| frame.0 >= next_frame.0))
        {
            self.next_frame = None;
            return self.animate(cx, ne.time);
        }
        // The press on the message was cleared, e.g., when the timeline scrolled the message out of view,
        // where it never sees the finger lift. No one would see it slide back there, so it goes right back into place.
        if let Event::ClearHover = event {
            return match self.state {
                SwipeState::Idle => SwipeUpdate::None,
                SwipeState::Pressed { .. } => {
                    self.state = SwipeState::Idle;
                    SwipeUpdate::None
                }
                SwipeState::Swiping { .. } | SwipeState::Settling { .. } => {
                    self.reset();
                    SwipeUpdate::Ended
                }
            };
        }
        // A press that's taken from us (e.g., by the timeline, once it's a scroll) ends with a canceled FingerUp.
        // When we take the press for a swipe, it's canceled for whatever in the message held it, like the message itself,
        // which lets go of its highlight then, so the message must highlight itself again.
        if let Event::FingerCancel(cancel) = event {
            return match event.hits(cx, self.area) {
                Hit::FingerUp(fe) => self.handle_finger_up(cx, &fe),
                _ if matches!(self.state, SwipeState::Swiping { digit_id, .. } if digit_id == cancel.digit_id) => SwipeUpdate::Moved,
                _ => SwipeUpdate::None,
            };
        }
        let Event::TouchUpdate(e) = event else { return SwipeUpdate::None };
        // Like a scroller, we join a press that something in the message holds (e.g., a link, or the message itself),
        // and take it from that once it's a swipe. A press that something in front of the message took isn't ours.
        let joins = claim_before.is_empty() && matches!(e.touches.as_slice(), [touch]
            if touch.state == TouchState::Start
                && !touch.handled.get().is_empty()
                && touch.handled.get() != self.area
                && self.area.clipped_rect(cx).contains(touch.abs)
                && cx.fingers.can_take_over_press(live_id_num!(touch, touch.uid).into(), Vec2Index::X, self.area)
        );
        match event.hits_with_capture_overload(cx, self.area, joins) {
            Hit::FingerDown(fe) => self.handle_finger_down(cx, &fe, e.touches.len(), action),
            Hit::FingerMove(fe) => self.handle_finger_move(cx, &fe),
            Hit::FingerUp(fe) => self.handle_finger_up(cx, &fe),
            _ => SwipeUpdate::None,
        }
    }

    fn handle_finger_down(&mut self, cx: &mut Cx, fe: &FingerDownEvent, touch_count: usize, action: Option<ReplyOrEdit>) -> SwipeUpdate {
        match self.state {
            // A message that's still sliding back into place can't be swiped again until it's there.
            SwipeState::Settling { .. } => SwipeUpdate::None,
            // Another finger landed while one is swiping the message, so it's a pinch or the like, not a swipe.
            SwipeState::Swiping { .. } => self.let_go(cx, None),
            SwipeState::Idle | SwipeState::Pressed { .. } => {
                // Only a single finger swipes, and nothing can be swiped while something like a menu blocks the timeline.
                self.state = match action {
                    Some(action) if touch_count == 1 && cx.is_scrolling_allowed_within(&self.area) => {
                        SwipeState::Pressed { digit_id: fe.digit_id, action }
                    }
                    _ => SwipeState::Idle,
                };
                SwipeUpdate::None
            }
        }
    }

    fn handle_finger_move(&mut self, cx: &mut Cx, fe: &FingerMoveEvent) -> SwipeUpdate {
        let travel = fe.abs - fe.abs_start;
        match self.state {
            SwipeState::Pressed { digit_id, action } if digit_id == fe.digit_id => {
                // We wait for it to go a bit sideways, which tells its direction more reliably than its first few pixels.
                // But the timeline takes it as a scroll once it goes the tap distance up or down, so we decide by then.
                if travel.x.abs() < SWIPE_DECISION_DISTANCE && travel.y.abs() < TAP_COUNT_DISTANCE {
                    return SwipeUpdate::None;
                }
                // It's a swipe if it goes left without much up or down, since a thumb rarely starts out straight sideways.
                // That's unless something in the message scrolls sideways (e.g., a wide code block),
                // or the press already opened the message's context menu.
                let is_swipe = travel.x < 0.0
                    && travel.y.abs() <= -travel.x * SWIPE_MAX_SLOPE
                    && !fe.has_long_press_occurred
                    && cx.is_scroll_drag_owner(fe.digit_id, Vec2Index::X, self.area);
                if !is_swipe {
                    // A scroll, or a swipe the other way, e.g., to go back.
                    self.state = SwipeState::Idle;
                    return SwipeUpdate::None;
                }
                // Like a scroll, a swipe takes the press from everything else that holds it: whatever in the message has it
                // (e.g., a link) then doesn't take it as a tap, and the timeline doesn't scroll along with it,
                // even when it started out a bit diagonally. It's not a swipe if something else already took the press.
                if !cx.claim_finger_gesture(fe.digit_id, self.area) {
                    self.state = SwipeState::Idle;
                    return SwipeUpdate::None;
                }
                robius_haptics::prepare(Feedback::GestureThresholdActivate);
                self.state = SwipeState::Swiping { digit_id, action, is_armed: false, peak: -travel.x };
                self.icon = Some(action);
                self.is_icon_active = false;
                self.spring = None;
                self.offset = swiped_offset(-travel.x, -travel.x);
                SwipeUpdate::Started
            }
            SwipeState::Swiping { digit_id, action, is_armed, peak } if digit_id == fe.digit_id => {
                let peak = peak.max(-travel.x);
                self.offset = swiped_offset(-travel.x, peak);
                let now_armed = self.offset >= ACTION_DISTANCE;
                self.state = SwipeState::Swiping { digit_id, action, is_armed: now_armed, peak };
                if now_armed != is_armed {
                    self.set_icon_active(cx, now_armed);
                    let feedback = if now_armed { Feedback::GestureThresholdActivate } else { Feedback::GestureThresholdDeactivate };
                    // Haptics are a nicety, and many devices don't have them.
                    let _ = robius_haptics::perform(feedback);
                }
                SwipeUpdate::Moved
            }
            _ => SwipeUpdate::None,
        }
    }

    fn handle_finger_up(&mut self, cx: &mut Cx, fe: &FingerUpEvent) -> SwipeUpdate {
        match self.state {
            SwipeState::Pressed { digit_id, .. } if digit_id == fe.digit_id => {
                self.state = SwipeState::Idle;
                SwipeUpdate::None
            }
            SwipeState::Swiping { digit_id, action, is_armed, .. } if digit_id == fe.digit_id => {
                // A touch that was canceled, e.g., when the system took it for its back gesture, takes no action.
                let action = (is_armed && !fe.is_sweep).then_some(action);
                self.let_go(cx, action)
            }
            _ => SwipeUpdate::None,
        }
    }

    /// Lets go of the message, which takes the given action and slides back into place.
    fn let_go(&mut self, cx: &mut Cx, action: Option<ReplyOrEdit>) -> SwipeUpdate {
        self.state = SwipeState::Settling { from: self.offset, animation: Animation::default() };
        // An armed swipe that gets canceled (e.g., by a second finger) empties its circle.
        self.set_icon_active(cx, action.is_some());
        self.next_frame = Some(cx.new_next_frame());
        SwipeUpdate::Released(action)
    }

    /// Fills in the icon's circle (or empties it), which then springs to its new size.
    fn set_icon_active(&mut self, cx: &mut Cx, is_active: bool) {
        if is_active == self.is_icon_active {
            return;
        }
        self.spring_from = self.circle_scale();
        self.is_icon_active = is_active;
        self.spring = Some(Animation::default());
        self.spring_progress = 0.0;
        self.next_frame = Some(cx.new_next_frame());
    }

    /// Moves the message and its icon along to the given frame `time`.
    fn animate(&mut self, cx: &mut Cx, time: f64) -> SwipeUpdate {
        if let Some(spring) = self.spring.as_mut() {
            self.spring_progress = spring.progress(time, SPRING_DURATION);
            if self.spring_progress >= 1.0 {
                self.spring = None;
            }
        }
        if let SwipeState::Settling { from, mut animation } = self.state {
            let progress = animation.progress(time, SETTLE_DURATION);
            if progress >= 1.0 {
                self.reset();
                return SwipeUpdate::Ended;
            }
            self.state = SwipeState::Settling { from, animation };
            // It slows down as it gets there.
            self.offset = from * (1.0 - progress).powi(3);
        }
        if self.spring.is_some() || matches!(self.state, SwipeState::Settling { .. }) {
            self.next_frame = Some(cx.new_next_frame());
        }
        SwipeUpdate::Animated
    }

    /// Puts the message right back into place, e.g., once it shows a different event.
    pub fn reset(&mut self) {
        self.state = SwipeState::Idle;
        self.offset = 0.0;
        self.icon = None;
        self.is_icon_active = false;
        self.spring = None;
        self.next_frame = None;
    }

    /// How far to the left of where it belongs the message is.
    pub fn offset(&self) -> f64 {
        self.offset
    }

    /// Sets where a finger can start swiping the message, i.e., its `rect` in the timeline once it's back in place.
    ///
    /// Call this while the message is drawn, so that this moves along with it, e.g., when the timeline scrolls.
    pub fn set_area(&mut self, cx: &mut Cx2d, rect: Rect) {
        cx.add_rect_area(&mut self.area, rect);
    }

    /// The scale of the circle, which springs a bit bigger while the message is armed, and back when it isn't.
    fn circle_scale(&self) -> f64 {
        let to = if self.is_icon_active { ARMED_SCALE } else { 1.0 };
        if self.spring.is_none() {
            return to;
        }
        // It overshoots and swings back, like a loose spring.
        let p = self.spring_progress;
        to + (self.spring_from - to) * (1.0 - p).powi(2) * (3.0 * PI * p).cos()
    }

    /// Draws the icon that the swipe reveals to the right of the message at `message_rect`,
    /// vertically centered on the part of the message that's within the timeline's `viewport`.
    ///
    /// The timeline's list must have already placed the message where it'll be shown.
    pub fn draw_icon(&mut self, cx: &mut Cx2d, message_rect: Rect, viewport: Rect) {
        let Some(action) = self.icon else { return };
        if self.offset <= 0.0 {
            return;
        }
        let top = message_rect.pos.y.max(viewport.pos.y);
        let bottom = (message_rect.pos.y + message_rect.size.y).min(viewport.pos.y + viewport.size.y);
        if bottom <= top {
            return;
        }
        // The circle may be taller than a one-line message, but it stays within the timeline, even at its biggest.
        let max_radius = CIRCLE_SIZE * MAX_SCALE * 0.5;
        let center_y = ((top + bottom) * 0.5)
            .min(viewport.pos.y + viewport.size.y - max_radius)
            .max(viewport.pos.y + max_radius);
        let message_right = message_rect.pos.x + message_rect.size.x;
        let timeline_right = message_right + self.offset;
        // It starts out pinned near the timeline's right edge, and once the gap is wide enough,
        // it moves along with the middle of the gap, halfway between the timeline's right edge and the message.
        let pinned_x = timeline_right - CIRCLE_RIGHT_MARGIN - CIRCLE_SIZE * 0.5;
        let center = dvec2(pinned_x.min(timeline_right - self.offset * 0.5), center_y);
        let scale = self.circle_scale();
        let square = |size: f64| {
            let size = size * scale;
            Rect { pos: center - dvec2(size, size) * 0.5, size: dvec2(size, size) }
        };

        // The circle is beneath the message, which uncovers it as it moves away.
        cx.push_clip_rect(Rect {
            pos: dvec2(message_right, viewport.pos.y),
            size: dvec2(self.offset, viewport.size.y),
        });
        let (draw_icon, circle_color_active) = match action {
            ReplyOrEdit::Reply => (&mut self.draw_reply_icon, self.circle_color_reply),
            ReplyOrEdit::Edit => (&mut self.draw_edit_icon, self.circle_color_edit),
        };
        self.draw_circle.color = if self.is_icon_active { circle_color_active } else { self.circle_color };
        self.draw_circle.draw_abs(cx, square(CIRCLE_SIZE));
        draw_icon.color = if self.is_icon_active { self.icon_color_active } else { self.icon_color };
        draw_icon.draw_abs(cx, square(ICON_SIZE));
        cx.pop_clip_rect();
    }
}

/// Returns how far to the left of where it belongs a message is, once the finger swiping it is `distance`
/// to the left of where it landed, having gone at most `peak` that way.
///
/// The message follows the finger exactly until its action point, and then moves more slowly.
/// But when the finger turns back, the message follows it exactly again, so its action is soon canceled.
/// It never goes to the right of where it belongs.
fn swiped_offset(distance: f64, peak: f64) -> f64 {
    let peak_offset = if peak <= ACTION_DISTANCE {
        peak
    } else {
        ACTION_DISTANCE + (peak - ACTION_DISTANCE) * SPEED_PAST_ACTION
    };
    (peak_offset - (peak - distance)).max(0.0)
}
