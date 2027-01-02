//! Speech bubbles: a layout of the timeline that puts each message in a bubble, like many other messenger apps do.
//!
//! The user's own messages are on the right side, and everyone else's on the left side.
//! Several messages in a row from the same sender are close together, and only the first one shows who sent them:
//! the user's own bubble has a tail at its top right corner, and anyone else's has their avatar on its top left corner.
//! The avatar thus takes no room away from the bubbles, which can be almost as wide as the timeline.
//!
//! A message's timestamp is at the bottom right of its bubble, along with anything else to know about the message,
//! e.g., that it was edited. Its reactions and the summary of its thread are right beneath the bubble.
//! Its read receipts are at the other edge of the timeline, where there's always room for them,
//! so a message never gets taller when someone reads it.
//!
//! A bubble has no content of its own: it draws the parts of its message, which are the same as in any other layout.
//! Anything about them that's different in a bubble is thus only changed while we draw them.

use makepad_widgets::{makepad_draw::turtle::RowAlign, *};

use crate::{
    home::{
        link_preview::{LinkPreviewRef, LinkPreviewWidgetExt},
        message_footer::{MessageFooterRef, link_footer_to_message},
        message_highlight::{HighlightShape, HighlightedPart},
        poll::{PollView, PollViewRef, PollViewWidgetRefExt},
        timeline_items::is_timeline_narrow,
    },
    room::reply_preview::CollapsiblePreviewWidgetRefExt,
    settings::app_preferences::MaxTextWidth,
    shared::{
        html_or_plaintext::{HtmlOrPlaintextRef, HtmlOrPlaintextWidgetExt, HtmlOrPlaintextWidgetRefExt, PillColors, draw_html_fitted, draw_with_pill_colors},
        lazy_view::{LazyViewRef, LazyViewWidgetExt},
        text_or_image::{TextOrImageRef, TextOrImageWidgetExt},
        timestamp::{TimestampRef, TimestampWidgetExt},
        username_label::{UsernameLabelRef, UsernameLabelWidgetExt},
    },
};

/// The space between a bubble and the edge of the timeline on its sender's side.
pub const BUBBLE_MARGIN: f64 = 15.0;
/// How far the tail of the user's own bubble sticks out into that space.
pub const TAIL_WIDTH: f64 = 7.0;
/// The avatar of anyone else fits beside their name, without reaching down to the text beneath it.
pub const AVATAR_SIZE: f64 = 32.0;
/// How far the avatar sticks out past the left and top edges of the bubble whose corner it's on.
pub const AVATAR_OVERHANG: f64 = 10.0;
/// The space around the avatar, which separates it from the bubble.
const AVATAR_GAP: f64 = 2.5;
/// How far the sender's name is from the left edge of the bubble, which leaves room for the avatar.
pub const NAME_INSET: f64 = AVATAR_SIZE - AVATAR_OVERHANG + 6.0;
/// How much room a bubble always gets, however narrow the timeline is.
const MIN_ROOM_FOR_BUBBLE: f64 = 120.0;
/// The room on the other side of a bubble, which fits a row of three read receipts with the same space on both of its sides.
const MIN_FAR_GUTTER: f64 = 51.0;
/// That room also shows which side a long message belongs to, so it grows along with the timeline.
const FAR_GUTTER_FRACTION: f64 = 0.08;
/// The same in a narrow timeline, where the read receipts go beneath a bubble that's too wide for them.
const NARROW_FAR_GUTTER: f64 = 6.0;
/// How far the read receipts are from the edge of the timeline.
const RECEIPTS_MARGIN: f64 = 8.0;
/// The least space between the read receipts and a bubble.
const RECEIPTS_GAP: f64 = 4.0;

/// The space between two messages in a row from the same sender. Each of them has half of it on its side,
/// which is already in the template of a condensed message.
pub const JOINED_SPACING: f64 = 4.0;
/// The space between messages from two different senders.
pub const GROUP_SPACING: f64 = 10.0;
/// The space above an avatar, which is less than that, since only a small part of the avatar is close to the message above it.
pub const AVATAR_SPACING: f64 = 5.0;

/// The space between the edges of a bubble and the text in it.
pub const TEXT_INSET: DVec2 = DVec2 { x: 12.0, y: 7.0 };
/// The same for a box, like the message that this one replied to. It's in line with the bubble's rounded corners.
const BOX_INSET: DVec2 = DVec2 { x: 6.0, y: 6.0 };
/// The same for a picture, which is in line with the text, and has enough of its bubble around it to clearly see that.
const PICTURE_INSET: DVec2 = DVec2 { x: TEXT_INSET.x, y: 12.0 };
/// The space between two different things in a bubble.
const GAP: f64 = 5.0;
/// The space between the sender's name and the text beneath it, which also keeps that text away from the avatar.
pub const GAP_AFTER_NAME: f64 = 3.0;
/// The space around the message that this one replied to, within its box. The box has a bar on its left.
const QUOTE_PADDING: Inset = Inset { left: 11.0, top: 5.0, right: 11.0, bottom: 6.0 };

/// The radius of a bubble's corners, which makes the ends of a bubble with one line of text almost round.
const CORNER_RADIUS: f64 = 15.0;
/// The radius of the corners between two messages in a row from the same sender, which shows that they belong together.
const JOINED_CORNER_RADIUS: f64 = 5.0;

/// The space between the timestamp and the right edge of its bubble.
/// Along with the space around its last letter, this lines it up with the right edge of a picture above it.
const TIMESTAMP_MARGIN_RIGHT: f64 = 11.0;
/// The least space between a line of text and the timestamp after it.
const TIMESTAMP_MARGIN_LEFT: f64 = 10.0;
/// How far the timestamp is beneath the line of text that it's on, so that it doesn't look like it's part of the text.
const TIMESTAMP_DROP: f64 = 2.0;

/// Whatever comes with a picture is as wide as that picture, or at least this wide if it's a narrow one.
const MIN_WIDTH_WITH_PICTURE: f64 = 220.0;
/// The widest that these get on their own, since more room doesn't make them any better.
const MAX_POLL_WIDTH: f64 = 420.0;
const MAX_LINK_PREVIEW_WIDTH: f64 = 460.0;
/// Fits the buttons to download and share a file, and the longest status beside them ("Download failed").
/// It's always this wide, so that the bubble doesn't change when the status does.
const DOWNLOAD_SECTION_WIDTH: f64 = 350.0;

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    // The background of a speech bubble, whose top corner on its sender's side can have a tail or an avatar.
    mod.widgets.DrawSpeechBubble = set_type_default() do #(DrawSpeechBubble::script_shader(vm)){
        ..mod.draw.DrawQuad

        // The smaller one of two distances, which goes smoothly from one to the other if they're about the same.
        smooth_min: fn(a: float, b: float, smoothness: float) -> float {
            let overlap = max(smoothness - abs(a - b), 0.0) / smoothness
            return min(a, b) - overlap * overlap * smoothness * 0.25
        }

        // How far a point is outside of a bubble that has the given size, including the room for its tail.
        outside_of_bubble: fn(point: vec2, size: vec2, tail_height: float) -> float {
            // The sender is on the left here. The user's own bubble is a mirror image of that.
            let x = mix(point.x, size.x - point.x, self.is_own)
            let y = point.y

            // The bubble's body is a box whose corners can all have a different radius.
            let half_size = vec2(size.x - self.tail_width, size.y) * 0.5
            let from_center = vec2(x - self.tail_width - half_size.x, y - half_size.y)
            let sender_side_radius = mix(self.sender_top_radius, self.sender_bottom_radius, step(0.0, from_center.y))
            let radius = mix(sender_side_radius, self.radius, step(0.0, from_center.x))
            let from_corner = abs(from_center) - half_size + vec2(radius, radius)
            let mut outside = min(max(from_corner.x, from_corner.y), 0.0)
                + length(max(from_corner, vec2(0.0, 0.0)))
                - radius

            if tail_height > 0.0 {
                // The tail continues the bubble's top edge. From its tip, its other edge goes down to the bubble's side.
                let edge_length = length(vec2(self.tail_width, tail_height))
                let below_edge = (y * self.tail_width - x * tail_height) / edge_length
                let left_of_side = self.tail_width - x
                let left_of_both = self.smooth_min(below_edge, left_of_side, 4.0)
                // Rounds off the tip a bit.
                let outside_of_tail = 0.0 - self.smooth_min(0.0 - left_of_both, y, 2.5)
                // The tail has nothing to do with the other corners.
                let away_from_tail = max(x - self.tail_width, y - tail_height) - 8.0
                outside = min(outside, max(outside_of_tail, away_from_tail))
            }
            if self.avatar_radius > 0.0 {
                // The avatar cuts a circle out of the corner. The two ends of that cut are slightly rounded.
                let outside_of_avatar = length(vec2(x - self.avatar_center, y - self.avatar_center)) - self.avatar_radius
                outside = 0.0 - self.smooth_min(0.0 - outside, outside_of_avatar, 3.0)
            }
            return outside
        }

        pixel: fn() {
            let outside = self.outside_of_bubble(self.pos * self.rect_size, self.rect_size, self.tail_height)
            let pixels = self.draw_pass.dpi_factor
            let in_border = clamp(0.5 + (outside + self.border_size) * pixels, 0.0, 1.0) * step(0.01, self.border_size)
            let color = mix(mix(self.color, self.color_hover, self.hover), self.border_color, in_border)
            return vec4(color.rgb * color.a, color.a) * clamp(0.5 - outside * pixels, 0.0, 1.0)
        }
    }

    mod.widgets.SpeechBubble = #(SpeechBubble::register_widget(vm)) {
        width: Fill, height: Fit

        color: (COLOR_SPEECH_BUBBLE_BG)
        color_hover: (COLOR_SPEECH_BUBBLE_BG_HOVER)
        color_own: (COLOR_SPEECH_BUBBLE_BG_OWN)
        color_own_hover: (COLOR_SPEECH_BUBBLE_BG_OWN_HOVER)
        color_mention: (COLOR_SPEECH_BUBBLE_BG_MENTION)
        color_mention_hover: (COLOR_SPEECH_BUBBLE_BG_MENTION_HOVER)
        border_color_mention: (COLOR_MENTION_HIGHLIGHT_BAR)
        timestamp_color: (COLOR_SPEECH_BUBBLE_TIMESTAMP)
        pill_color: (COLOR_SPEECH_BUBBLE_PILL_BG)
        pill_text_color: (COLOR_SPEECH_BUBBLE_PILL_TEXT)
        box_color: (COLOR_SPEECH_BUBBLE_BOX_BG)
        box_color_own: (COLOR_SPEECH_BUBBLE_BOX_BG_OWN)
        box_color_mention: (COLOR_SPEECH_BUBBLE_BOX_BG_MENTION)
        accent_color: (COLOR_SPEECH_BUBBLE_ACCENT)
        accent_color_mention: (COLOR_SPEECH_BUBBLE_ACCENT_MENTION)

        // The box around the message that this one replied to, with a bar along its left edge.
        draw_quote: mod.draw.DrawColor {
            bar_color: instance(#0000)
            bar_width: uniform(3.0)
            radius: uniform(8.0)
            pixel: fn() {
                let from_corner = (abs(self.pos - vec2(0.5, 0.5)) - vec2(0.5, 0.5)) * self.rect_size + vec2(self.radius, self.radius)
                let outside = length(max(from_corner, vec2(0.0, 0.0))) - self.radius
                let pixels = self.draw_pass.dpi_factor
                let in_bar = clamp(0.5 + (self.bar_width - self.pos.x * self.rect_size.x) * pixels, 0.0, 1.0)
                let color = mix(self.color, self.bar_color, in_bar)
                return vec4(color.rgb * color.a, color.a) * clamp(0.5 - outside * pixels, 0.0, 1.0)
            }
        }
    }
}

/// The background of a speech bubble, which includes the room for a tail if it's the user's own, even without one.
#[derive(Script, ScriptHook)]
#[repr(C)]
pub struct DrawSpeechBubble {
    #[deref] draw_super: DrawQuad,
    #[live] pub color: Vec4f,
    #[live] pub color_hover: Vec4f,
    /// This is 1 if the mouse is over the message, or a finger is pressing it, or else 0.
    #[live] pub hover: f32,
    #[live] pub border_color: Vec4f,
    #[live] pub border_size: f32,
    /// The radius of the two corners away from the sender.
    #[live] pub radius: f32,
    /// The radius of the two corners on the sender's side. The top one has to be zero if there's a tail or an avatar.
    #[live] pub sender_top_radius: f32,
    #[live] pub sender_bottom_radius: f32,
    #[live] pub tail_width: f32,
    /// How far down the bubble's side the tail goes, or zero if there's no tail.
    #[live] pub tail_height: f32,
    /// How far the middle of the sender's avatar is from the bubble's top edge, and from its side.
    #[live] pub avatar_center: f32,
    /// The radius of the avatar along with the space around it, or zero if there's no avatar.
    #[live] pub avatar_radius: f32,
    /// This is 1 if the sender's side is the right one, or else 0.
    #[live] pub is_own: f32,
}

impl DrawSpeechBubble {
    /// Sets the shape of the bubble of the given kind.
    pub fn set_shape(&mut self, is_own: bool, is_continuation: bool, is_continued: bool, scale: f64) {
        /// Reaches about a third of the way down a bubble with one line of text.
        const TAIL_HEIGHT: f64 = 11.0;

        let corner_radius = |is_joined| (scale * if is_joined { JOINED_CORNER_RADIUS } else { CORNER_RADIUS }) as f32;
        self.radius = corner_radius(false);
        self.sender_top_radius = if is_continuation { corner_radius(true) } else { 0.0 };
        self.sender_bottom_radius = corner_radius(is_continued);
        let scaled_if = |is_shown, size| if is_shown { (scale * size) as f32 } else { 0.0 };
        self.tail_width = scaled_if(is_own, TAIL_WIDTH);
        self.tail_height = scaled_if(is_own && !is_continuation, TAIL_HEIGHT);
        self.avatar_center = scaled_if(!is_own, AVATAR_SIZE / 2.0 - AVATAR_OVERHANG);
        self.avatar_radius = scaled_if(!is_own && !is_continuation, AVATAR_SIZE / 2.0 + AVATAR_GAP);
        self.is_own = if is_own { 1.0 } else { 0.0 };
    }

    /// Sets the shape of a box whose corners have the given radius, without a tail or an avatar.
    pub fn set_box_shape(&mut self, radius: f32) {
        (self.radius, self.sender_top_radius, self.sender_bottom_radius) = (radius, radius, radius);
        (self.tail_width, self.tail_height, self.avatar_radius, self.is_own) = (0.0, 0.0, 0.0, 0.0);
    }
}

/// What kind of speech bubble a message is in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BubbleStyle {
    /// Whether the user sent the message, which puts it on the right side.
    pub is_own: bool,
    /// Whether the message comes right after another one from the same sender.
    pub is_continuation: bool,
    /// Whether another message from the same sender comes right after this one.
    pub is_continued: bool,
    /// Whether the message mentions the user.
    pub is_mention: bool,
    /// Whether the message looks better without a bubble around it, e.g., a sticker.
    pub is_bare: bool,
}

/// The parts of a message that we draw in and around its bubble.
#[derive(Clone)]
struct MessageParts {
    avatar: WidgetRef,
    /// The first letter of the sender's name, which the avatar shows instead of a picture.
    avatar_letter: LabelRef,
    verification_badge: WidgetRef,
    sender_name: UsernameLabelRef,
    replied_to_message: LazyViewRef,
    content: MessageContent,
    link_preview: LinkPreviewRef,
    download_section: LazyViewRef,
    footer: MessageFooterRef,
    thread_root_summary: LazyViewRef,
    /// What goes before the timestamp, from left to right.
    before_timestamp: [WidgetRef; 4],
    timestamp: TimestampRef,
}

/// The main part of a message, which depends on the template that it was built from.
#[derive(Clone)]
enum MessageContent {
    Text(HtmlOrPlaintextRef),
    Picture {
        picture: TextOrImageRef,
        caption_view: ViewRef,
        caption: HtmlOrPlaintextRef,
    },
    Poll(PollViewRef),
}

impl MessageParts {
    fn new(cx: &mut Cx, message_view: &View) -> Self {
        let message = message_view.widget(cx, ids!(content.message));
        let content = if message.borrow::<PollView>().is_some() {
            MessageContent::Poll(message.as_poll_view())
        } else {
            let picture = message_view.text_or_image(cx, ids!(content.message.image));
            if picture.borrow().is_some() {
                MessageContent::Picture {
                    picture,
                    caption_view: message_view.view(cx, ids!(content.message.caption_view)),
                    caption: message_view.html_or_plaintext(cx, ids!(content.message.caption_view.caption)),
                }
            } else {
                MessageContent::Text(message.as_html_or_plaintext())
            }
        };
        Self {
            avatar: message_view.widget(cx, ids!(header.avatar_box.avatar)),
            avatar_letter: message_view.label(cx, ids!(header.avatar_box.avatar.text_view.text)),
            verification_badge: message_view.widget(cx, ids!(header.avatar_box.verification_badge)),
            sender_name: message_view.username_label(cx, ids!(header.username)),
            replied_to_message: message_view.lazy_view(cx, ids!(replied_to_message)),
            content,
            link_preview: message_view.link_preview(cx, ids!(content.link_preview_view)),
            download_section: message_view.lazy_view(cx, ids!(content.download_section)),
            footer: link_footer_to_message(cx, message_view),
            thread_root_summary: message_view.lazy_view(cx, ids!(content.thread_root_summary)),
            before_timestamp: [
                message_view.widget(cx, ids!(profile.tsp_sign_indicator)),
                message_view.widget(cx, ids!(profile.message_shield)),
                message_view.widget(cx, ids!(profile.pinned_badge)),
                message_view.widget(cx, ids!(profile.edited_indicator)),
            ],
            timestamp: message_view.timestamp(cx, ids!(profile.timestamp)),
        }
    }

    fn set_avatar_letter_scale(&self, scale: f64) {
        if let Some(mut letter) = self.avatar_letter.borrow_mut() {
            letter.draw_text.font_scale = scale as f32;
        }
    }
}

/// Keeps track of what's in a bubble, which only gets its final width once everything in it has been drawn.
struct BubbleContents {
    /// The space that the tail takes up on the right side of the bubble.
    tail_width: f64,
    /// The widest that the bubble can be, without its tail.
    max_width: f64,
    /// How wide the bubble has to be for what's in it so far, without its tail.
    width: f64,
    is_empty: bool,
}

impl BubbleContents {
    /// Returns where something goes that's `inset` away from the edges of the bubble,
    /// or `gap` beneath what's already in there. It's as wide as it can be.
    fn next_walk(&mut self, inset: DVec2, gap: f64) -> Walk {
        let top = if std::mem::replace(&mut self.is_empty, false) { inset.y } else { gap };
        Walk {
            margin: Inset {
                left: inset.x,
                right: self.tail_width + inset.x,
                top,
                bottom: 0.0,
            },
            ..Walk::fill_fit()
        }
    }

    /// Returns how wide something can be that's `inset` away from the edges of the bubble.
    fn max_width_within(&self, inset: DVec2) -> f64 {
        self.max_width - 2.0 * inset.x
    }

    /// Makes the bubble wide enough for something of the given `width` that's `inset` away from its edges.
    fn make_room(&mut self, inset: DVec2, width: f64) {
        self.width = self.width.max((width + 2.0 * inset.x).ceil().min(self.max_width));
    }

    /// Draws the given text as the next thing in the bubble, with the given color behind its quotes and code,
    /// and returns the empty space after its last line, unless it ends in a box like a code block.
    fn draw_text(&mut self, cx: &mut Cx2d, scope: &mut Scope, text: &HtmlOrPlaintextRef, box_color: Vec4f, gap: f64) -> Option<Rect> {
        let walk = self.next_walk(TEXT_INSET, gap);
        let text_width = text.draw_fitted(cx, |cx| text.draw_with_box_color(cx, scope, walk, box_color));
        self.make_room(TEXT_INSET, text_width);
        text.last_line_free_space(cx)
    }
}

/// Draws a message in a speech bubble. See the module-level docs for more detail.
#[derive(Script, ScriptHook, Widget)]
pub struct SpeechBubble {
    #[uid] uid: WidgetUid,
    #[source] source: ScriptObjectRef,
    #[walk] walk: Walk,

    #[live] color: Vec4f,
    #[live] color_hover: Vec4f,
    #[live] color_own: Vec4f,
    #[live] color_own_hover: Vec4f,
    #[live] color_mention: Vec4f,
    #[live] color_mention_hover: Vec4f,
    #[live] border_color_mention: Vec4f,
    #[live] timestamp_color: Vec4f,
    #[live] pill_color: Vec4f,
    #[live] pill_text_color: Vec4f,
    #[live] box_color: Vec4f,
    #[live] box_color_own: Vec4f,
    #[live] box_color_mention: Vec4f,
    #[live] accent_color: Vec4f,
    #[live] accent_color_mention: Vec4f,

    #[redraw] #[live] draw_bubble: DrawSpeechBubble,
    #[live] draw_quote: DrawColor,

    #[rust] parts: Option<MessageParts>,
    #[rust] style: BubbleStyle,
    /// Where the timestamp is, along with what comes before it.
    #[rust] timestamp_area: Area,
    #[area] #[rust] area: Area,
}

impl Widget for SpeechBubble {
    // Everything in the bubble gets its events from the message that it's a part of.
    fn handle_event(&mut self, _cx: &mut Cx, _event: &Event, _scope: &mut Scope) { }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        let Some(parts) = self.parts.clone() else { return DrawStep::done() };
        let BubbleStyle { is_own, is_continuation, .. } = self.style;
        // Our message is as wide as the timeline.
        let is_narrow = is_timeline_narrow(cx);
        let shows_avatar = !is_own && !is_continuation;
        let (margin_top, margin_bottom) = if is_continuation {
            (0.0, 0.0)
        } else {
            let spacing = if shows_avatar { AVATAR_SPACING + AVATAR_OVERHANG } else { GROUP_SPACING };
            (spacing - JOINED_SPACING / 2.0, JOINED_SPACING / 2.0)
        };

        // The read receipts are beside the bubble, and the avatar is on top of it.
        cx.begin_turtle(walk, Layout { flow: Flow::Overlay, ..Layout::default() });
        let row_origin = cx.turtle().origin();
        let row_width = cx.turtle().inner_width();
        let read_receipts = parts.footer.read_receipts(cx);
        let receipts_size = read_receipts.get_one_line_size(cx);
        let (far_gutter, min_bubble_width) = if is_narrow {
            (NARROW_FAR_GUTTER, 0.0)
        } else {
            (MIN_FAR_GUTTER.max(row_width * FAR_GUTTER_FRACTION), MIN_ROOM_FOR_BUBBLE)
        };
        let (margin_left, margin_right) = if is_own { (0.0, BUBBLE_MARGIN - TAIL_WIDTH) } else { (BUBBLE_MARGIN, 0.0) };
        let max_bubble_width = (row_width - BUBBLE_MARGIN - far_gutter).max(min_bubble_width);

        cx.begin_turtle(
            Walk::fill_fit(),
            Layout {
                flow: Flow::Down,
                padding: Inset { left: margin_left, top: margin_top, right: margin_right, bottom: margin_bottom },
                align: Align { x: if is_own { 1.0 } else { 0.0 }, y: 0.0 },
                ..Layout::default()
            },
        );
        let pill_colors = PillColors { background: self.pill_color, text: self.pill_text_color };
        draw_with_pill_colors(cx, pill_colors, |cx| self.draw_bubble(cx, scope, &parts, max_bubble_width));
        self.draw_beneath_bubble(cx, scope, &parts, max_bubble_width);
        cx.end_turtle();

        if shows_avatar {
            cx.begin_turtle(
                Walk {
                    margin: Inset { left: BUBBLE_MARGIN - AVATAR_OVERHANG, top: margin_top - AVATAR_OVERHANG, ..Inset::default() },
                    ..Walk::fixed(AVATAR_SIZE, AVATAR_SIZE)
                },
                Layout { flow: Flow::Overlay, align: Align { x: 1.0, y: 0.0 }, ..Layout::default() },
            );
            // Its letter gets smaller along with the avatar, which is larger in the other layouts.
            if let Size::Fixed(usual_size) = parts.avatar.walk(cx).width {
                parts.set_avatar_letter_scale(AVATAR_SIZE / usual_size);
            }
            parts.avatar.draw_walk_all(cx, scope, Walk::fixed(AVATAR_SIZE, AVATAR_SIZE));
            parts.set_avatar_letter_scale(1.0);
            if parts.verification_badge.visible() {
                parts.verification_badge.draw_all(cx, scope);
            }
            cx.end_turtle();
        }

        if let Some(receipts_size) = receipts_size {
            let bubble_rect = self.draw_bubble.area().rect(cx);
            let room = if is_own {
                bubble_rect.pos.x - row_origin.x
            } else {
                row_origin.x + row_width - bubble_rect.pos.x - bubble_rect.size.x
            };
            // They're on the same line as the timestamp, or only their "+N" is, if it's beneath their avatars.
            let timestamp_center = parts.timestamp.area().rect(cx).center().y - row_origin.y;
            let bottom = timestamp_center + receipts_size.y / 2.0;
            let walk_at_edge = |size: DVec2| Walk {
                margin: Inset {
                    left: if is_own { RECEIPTS_MARGIN } else { row_width - RECEIPTS_MARGIN - size.x },
                    top: (bottom - size.y).max(0.0),
                    ..Inset::default()
                },
                ..Walk::fit()
            };
            if RECEIPTS_MARGIN + receipts_size.x + RECEIPTS_GAP <= room {
                read_receipts.draw_walk_all(cx, scope, walk_at_edge(receipts_size));
            } else if is_narrow {
                let mut walk = walk_at_edge(receipts_size);
                walk.margin.top = cx.turtle().used_height() + RECEIPTS_GAP;
                read_receipts.draw_walk_all(cx, scope, walk);
            } else {
                read_receipts.draw_with_plus_beneath(cx, scope, walk_at_edge);
            }
        } else {
            // This also makes it forget where it was.
            read_receipts.draw_walk_all(cx, scope, Walk::fit());
        }

        cx.end_turtle_with_area(&mut self.area);
        DrawStep::done()
    }
}

impl SpeechBubble {
    /// Draws the bubble with everything that's in it, which is as wide as it needs to be, up to `max_width`.
    fn draw_bubble(&mut self, cx: &mut Cx2d, scope: &mut Scope, parts: &MessageParts, max_width: f64) {
        let BubbleStyle { is_own, is_continuation, is_continued, is_mention, is_bare } = self.style;

        let (color, color_hover, box_color) = if is_mention {
            (self.color_mention, self.color_mention_hover, self.box_color_mention)
        } else if is_own {
            (self.color_own, self.color_own_hover, self.box_color_own)
        } else {
            (self.color, self.color_hover, self.box_color)
        };
        (self.draw_bubble.color, self.draw_bubble.color_hover) = if is_bare {
            // This message only gets a bubble while it's hovered over.
            (Vec4f { w: 0.0, ..color }, color)
        } else {
            (color, color_hover)
        };
        self.draw_bubble.border_color = self.border_color_mention;
        self.draw_bubble.border_size = if is_mention { 1.0 } else { 0.0 };
        self.draw_bubble.set_shape(is_own, is_continuation, is_continued, 1.0);

        let mut contents = BubbleContents {
            tail_width: if is_own { TAIL_WIDTH } else { 0.0 },
            max_width,
            width: 0.0,
            is_empty: true,
        };
        let picture_width = match &parts.content {
            MessageContent::Picture { picture, .. } => picture.get_fitted_width(cx, contents.max_width_within(PICTURE_INSET)),
            _ => None,
        };
        let has_download_section = parts.download_section.visible();
        if let Some(picture_width) = picture_width {
            contents.max_width = (picture_width + 2.0 * PICTURE_INSET.x).max(MIN_WIDTH_WITH_PICTURE).min(max_width);
        } else if !has_download_section {
            contents.max_width = get_max_width_for_text(cx, max_width);
        }

        // We lay out everything with as much room as there is, and then make the bubble only as wide as it needs to be.
        self.draw_bubble.begin(cx, Walk::fit(), Layout { flow: Flow::Down, ..Layout::default() });
        cx.turtle_mut().set_width(contents.max_width + contents.tail_width);

        let mut gap = GAP;
        if !is_own && !is_continuation {
            // The name is beside the avatar, so that everything else can go beneath both of them.
            const INDENT: f64 = NAME_INSET - TEXT_INSET.x;
            let mut walk = contents.next_walk(TEXT_INSET, gap);
            walk.margin.left += INDENT;
            parts.sender_name.draw_walk_all(cx, scope, walk);
            contents.make_room(TEXT_INSET, INDENT + parts.sender_name.area().rect(cx).size.x);
            gap = GAP_AFTER_NAME;
        }

        let has_quote = parts.replied_to_message.visible();
        let has_link_preview = !parts.link_preview.is_empty();
        if has_quote {
            let accent_color = if is_mention { self.accent_color_mention } else { self.accent_color };
            let walk = contents.next_walk(BOX_INSET, GAP);
            self.draw_quote.color = box_color;
            self.draw_quote.set_dyn_instance(cx, id!(bar_color), &[accent_color.x, accent_color.y, accent_color.z, accent_color.w]);
            self.draw_quote.begin(cx, walk, Layout { flow: Flow::Down, ..Layout::default() });
            let quote_width = parts.replied_to_message.content().as_collapsible_preview()
                .draw_in_box(cx, scope, QUOTE_PADDING, accent_color);
            self.draw_quote.end(cx);
            contents.make_room(BOX_INSET, quote_width);
            gap = GAP;
        }

        // The empty space after the last line of text, if there's nothing else beneath it.
        let mut last_line = None;
        match &parts.content {
            MessageContent::Text(text) => last_line = contents.draw_text(cx, scope, text, box_color, gap),
            MessageContent::Picture { picture, caption_view, caption } => {
                if caption_view.visible() {
                    last_line = contents.draw_text(cx, scope, caption, box_color, gap);
                }
                if let Some(picture_width) = picture_width {
                    let walk = Walk { width: Size::Fixed(picture_width), ..contents.next_walk(PICTURE_INSET, GAP) };
                    if is_bare {
                        picture.draw_walk_all(cx, scope, walk);
                    } else {
                        picture.draw_with_rounded_corners(cx, scope, walk);
                    }
                    contents.make_room(PICTURE_INSET, picture_width);
                    last_line = None;
                }
            }
            MessageContent::Poll(poll) => {
                /// A poll has some room around it, like it does in its usual card.
                const POLL_INSET: DVec2 = DVec2 { x: TEXT_INSET.x, y: 10.0 };
                let poll_width = contents.max_width_within(POLL_INSET).min(MAX_POLL_WIDTH);
                let walk = Walk { width: Size::Fixed(poll_width), ..contents.next_walk(POLL_INSET, POLL_INSET.y - GAP) };
                poll.draw_without_card(cx, scope, walk);
                contents.make_room(POLL_INSET, poll_width);
            }
        }

        if has_link_preview {
            // It's as wide as the text above it if that's even wider.
            let text_width = contents.width - 2.0 * TEXT_INSET.x;
            let preview_width = contents.max_width_within(TEXT_INSET).min(MAX_LINK_PREVIEW_WIDTH.max(text_width));
            let walk = Walk { width: Size::Fixed(preview_width), ..contents.next_walk(TEXT_INSET, GAP) };
            parts.link_preview.draw_with_box_color(cx, scope, walk, box_color);
            contents.make_room(TEXT_INSET, preview_width);
            last_line = None;
        }

        if has_download_section {
            let section_width = contents.max_width_within(TEXT_INSET).min(DOWNLOAD_SECTION_WIDTH);
            let walk = Walk { width: Size::Fixed(section_width), ..contents.next_walk(TEXT_INSET, 2.0 * GAP) };
            parts.download_section.draw_walk_all(cx, scope, walk);
            contents.make_room(TEXT_INSET, section_width);
            last_line = None;
        }

        let height = self.draw_timestamp(cx, scope, parts, &mut contents, last_line);

        cx.turtle_mut().set_width(f64::NAN);
        cx.turtle_mut().set_used(contents.width + contents.tail_width, height);
        if has_quote {
            let quote_area = self.draw_quote.area();
            let mut quote_rect = quote_area.rect(cx);
            quote_rect.size.x = contents.width - 2.0 * BOX_INSET.x;
            quote_area.set_rect(cx, &quote_rect);
        }
        self.draw_bubble.end(cx);
    }

    /// Draws the timestamp and what comes before it at the bottom right of the bubble, and returns how tall the bubble is.
    ///
    /// They're in the empty space after the `last_line` if they fit there, or else on a line of their own.
    fn draw_timestamp(
        &mut self,
        cx: &mut Cx2d,
        scope: &mut Scope,
        parts: &MessageParts,
        contents: &mut BubbleContents,
        last_line: Option<Rect>,
    ) -> f64 {
        let content_height = cx.turtle().used_height();
        let bubble_left = cx.turtle().origin().x;

        // We only know where these go once we know how wide they are, so we draw them on their own line first,
        // or on several lines if they're wider than the bubble can be.
        let range_start = cx.align_list_len();
        let max_row_width = contents.max_width_within(TEXT_INSET);
        cx.begin_turtle(
            Walk { width: Size::Fit { min: None, max: Some(FitBound::Abs(max_row_width)) }, ..Walk::fit() },
            Layout {
                flow: Flow::Right { row_align: RowAlign::Baseline, wrap: is_timeline_narrow(cx) },
                align: Align { x: 1.0, y: 0.0 },
                spacing: 6.0,
                clip_x: false,
                clip_y: false,
                ..Layout::default()
            },
        );
        for widget in &parts.before_timestamp {
            if widget.visible() {
                widget.draw_walk_all(cx, scope, Walk::fit());
            }
        }
        parts.timestamp.draw_in_color(cx, scope, Walk::fit(), self.timestamp_color);
        let rect = cx.end_turtle_with_area(&mut self.timestamp_area);
        let range = TurtleAlignRange { start: range_start, end: cx.align_list_len() };

        let width_on = |line: &Rect| (line.pos.x - bubble_left + TIMESTAMP_MARGIN_LEFT + rect.size.x + TIMESTAMP_MARGIN_RIGHT).ceil();
        let (move_down, height) = if let Some(line) = last_line.filter(|line| width_on(line) <= contents.max_width) {
            contents.width = contents.width.max(width_on(&line));
            let timestamp_rect = parts.timestamp.area().rect(cx);
            let timestamp_bottom = timestamp_rect.pos.y + timestamp_rect.size.y;
            (
                line.pos.y + line.size.y + TIMESTAMP_DROP - timestamp_bottom,
                content_height + TEXT_INSET.y,
            )
        } else {
            // There's already some room beneath a line of text, but not beneath a picture or a box.
            let gap = if last_line.is_some() { 2.0 } else { 4.0 };
            contents.make_room(TEXT_INSET, rect.size.x);
            (gap, content_height + gap + rect.size.y + TEXT_INSET.y - TIMESTAMP_DROP)
        };
        let right = bubble_left + contents.width - TIMESTAMP_MARGIN_RIGHT;
        cx.shift_align_range(&range, dvec2(right - rect.pos.x - rect.size.x, move_down));
        height
    }

    /// Draws the reactions, the send status, and the summary of the message's thread, which aren't wider than a bubble can be.
    ///
    /// The summary is lined up with the bubble, and everything else with the text in it. That puts the first reaction
    /// next to the flat part of the bubble's bottom edge, and not its rounded corner.
    fn draw_beneath_bubble(&mut self, cx: &mut Cx2d, scope: &mut Scope, parts: &MessageParts, max_width: f64) {
        let is_own = self.style.is_own;
        let margin = Inset { right: if is_own { TAIL_WIDTH } else { 0.0 }, ..Inset::default() };
        let walk = Walk { width: Size::Fixed(max_width), margin, ..Walk::fit() };
        let mut footer_walk = Walk { width: Size::Fixed(max_width - TEXT_INSET.x), ..walk };
        if is_own {
            footer_walk.margin.right += TEXT_INSET.x;
        } else {
            footer_walk.margin.left += TEXT_INSET.x;
        }
        parts.footer.draw_under_bubble(cx, scope, footer_walk, is_own);
        if parts.thread_root_summary.visible() {
            // Like the bubble, it's only as wide as it needs to be, which we don't know until its text has been drawn.
            let summary = parts.thread_root_summary.content();
            let text_view = summary.view(cx, ids!(thread_summary_latest_view));
            let text = text_view.html(cx, ids!(thread_summary_latest));
            let range_start = cx.align_list_len();
            let walk = Walk {
                width: Size::Fixed(get_max_width_for_text(cx, max_width)),
                margin: Inset { top: JOINED_SPACING, ..margin },
                ..walk
            };
            let text_width = draw_html_fitted(cx, &text, |cx| summary.draw_walk_all(cx, scope, walk));
            let text_rect = text_view.area().rect(cx);
            let max_right = text_rect.pos.x + text_rect.size.x;
            // In a narrow timeline, the text is below the number of replies and the icon, which can be wider than it.
            // Without room for the icon, the number takes up most of the width.
            let icon_rect = summary.widget(cx, ids!(thread_summary_icon)).area().rect(cx);
            let first_row_right = if icon_rect.size.x > 0.0 { icon_rect.pos.x + icon_rect.size.x } else { max_right };
            let unused_width = max_right - (text_rect.pos.x + text_width).max(first_row_right);
            let mut rect = summary.area().rect(cx);
            rect.size.x -= unused_width;
            summary.area().set_rect(cx, &rect);
            if is_own {
                let range = TurtleAlignRange { start: range_start, end: cx.align_list_len() };
                cx.shift_align_range(&range, dvec2(unused_width, 0.0));
            }
        }
    }
}

/// Returns how wide a bubble with nothing but text in it can be, which can be less than the `max_width` of any bubble.
fn get_max_width_for_text(cx: &mut Cx, max_width: f64) -> f64 {
    max_width.min(MaxTextWidth::current(cx) + 2.0 * TEXT_INSET.x)
}

impl SpeechBubbleRef {
    /// Finds the parts of the given message, which this bubble draws from now on.
    pub fn set_message(&self, cx: &mut Cx, message_view: &View) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.parts = Some(MessageParts::new(cx, message_view));
    }

    /// Sets what this bubble looks like the next time it's drawn.
    pub fn set_style(&self, style: BubbleStyle) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.style = style;
    }

    /// Sets how much the bubble shows that it's hovered over (see [`DrawSpeechBubble`]).
    ///
    /// Like an animator, this changes what's already drawn, so nothing has to be drawn again.
    pub fn set_hover(&self, cx: &mut Cx, hover: f32) {
        let Some(mut inner) = self.borrow_mut() else { return };
        let draw_bubble = &mut inner.draw_bubble;
        if draw_bubble.hover != hover {
            draw_bubble.hover = hover;
            draw_bubble.draw_vars.update_instance_area_value(cx, ids!(hover));
        }
    }

    /// Returns where the bubble was drawn, and what else belongs to its message.
    pub fn get_highlight_shape(&self, cx: &mut Cx) -> Option<HighlightShape> {
        /// How round the corners of a reaction and of a thread summary are, including their borders.
        const REACTION_RADIUS: f64 = 7.5;
        const THREAD_SUMMARY_RADIUS: f64 = 9.5;

        let inner = self.borrow()?;
        let style = inner.style;
        let mut shape = HighlightShape {
            rect: inner.draw_bubble.area().rect(cx),
            bubble_style: Some(style),
            parts: Vec::new(),
        };
        if let Some(parts) = &inner.parts {
            if !style.is_own && !style.is_continuation {
                let rect = parts.avatar.area().rect(cx);
                shape.parts.push(HighlightedPart { rect, radius: rect.size.x * 0.5 });
            }
            shape.parts.extend(parts.footer.reaction_rects(cx).into_iter().map(|rect| HighlightedPart { rect, radius: REACTION_RADIUS }));
            if parts.thread_root_summary.visible() {
                shape.parts.push(HighlightedPart { rect: parts.thread_root_summary.area().rect(cx), radius: THREAD_SUMMARY_RADIUS });
            }
        }
        Some(shape)
    }

    /// Returns where the bubble is, without its tail.
    pub fn get_rect(&self, cx: &Cx) -> Rect {
        let Some(inner) = self.borrow() else { return Rect::default() };
        let mut rect = inner.draw_bubble.area().rect(cx);
        if inner.style.is_own {
            rect.size.x -= TAIL_WIDTH;
        }
        rect
    }

    /// Returns where the timestamp is, along with what comes before it, e.g., that the message was edited.
    pub fn get_timestamp_rect(&self, cx: &Cx) -> Rect {
        self.borrow().map_or(Rect::default(), |inner| inner.timestamp_area.rect(cx))
    }
}
