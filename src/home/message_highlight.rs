//! The highlight of a message that the user just jumped to, e.g., by clicking on a reply's preview of it.
//!
//! It makes that message impossible to miss: the message jumps to the side and gets a ring and a glow
//! that flashes a few times, while the rest of the timeline gets darker.
//!
//! The timeline draws this rather than the message, since most of it is around the message,
//! where nothing in the timeline's list can be drawn by one of its items.
//! It also stays on its message that way, even if that moves to a different item in the meantime.

use std::f64::consts::{PI, TAU};

use makepad_widgets::*;
use matrix_sdk_ui::timeline::{TimelineEventItemId, TimelineItem};

use super::{
    speech_bubble::{BubbleStyle, DrawSpeechBubble},
    timeline_items::is_timeline_event,
};

/// How many times the glow flashes.
const NUM_FLASHES: f64 = 3.0;
/// How long each of those flashes takes, in seconds.
const FLASH_DURATION: f64 = 0.8;
/// How long the ring and the glow take to fade out after the last flash, in seconds.
const FADE_OUT_DURATION: f64 = 1.2;
/// How long the rest of the timeline stays dark, in seconds, unless the user scrolls away from the message before that.
/// It gets lighter during the last flash, so that the user can read on.
const DIM_DURATION: f64 = 1.8;
/// How long it takes to get as light as usual again after that, in seconds.
const DIM_FADE_OUT_DURATION: f64 = 0.8;
/// When the message starts to jump, which is once the user can see that it's highlighted, in seconds.
const JUMP_DELAY: f64 = 0.1;
/// How far each of its jumps goes, in points, and how long it takes, in seconds. It comes to rest like a ball.
const JUMPS: [(f64, f64); 3] = [(22.0, 0.30), (11.0, 0.24), (4.0, 0.18)];

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    // Everything that a highlight draws around its message, in one of the cells that the timeline is split into.
    mod.widgets.DrawMessageHighlight = mod.widgets.DrawSpeechBubble {
        color: (COLOR_MESSAGE_HIGHLIGHT)
        dim_color: uniform((COLOR_MESSAGE_HIGHLIGHT_BACKDROP))

        // Where the message is, and the part of it in this cell that isn't in its bubble: left, top, width, and height.
        message: instance(vec4(0))
        part: instance(vec4(0))
        part_radius: instance(0.0)

        // See `HighlightLook`.
        strength: uniform(0.0)
        flash: uniform(0.0)
        dim: uniform(0.0)

        pixel: fn() {
            let pixels = self.draw_pass.dpi_factor
            let point = self.pos * self.rect_size
            let in_message = point - vec2(self.message.x, self.message.y)
            let message_size = vec2(self.message.z, self.message.w)
            let outside = self.outside_of_bubble(in_message, message_size, self.tail_height)

            // The message and everything that belongs to it stays as it is.
            let half_size = vec2(self.part.z, self.part.w) * 0.5
            let from_corner = abs(point - vec2(self.part.x, self.part.y) - half_size) - half_size + vec2(self.part_radius, self.part_radius)
            let outside_of_part = length(max(from_corner, vec2(0.0, 0.0))) - self.part_radius
            // Those parts are drawn by an `Sdf2d`, whose smooth edges are half a pixel further in than a bubble's.
            let is_outside = clamp(0.5 + min(outside * pixels, outside_of_part * pixels + 0.5), 0.0, 1.0)
            let backdrop = vec4(self.dim_color.rgb, 1.0) * (self.dim_color.a * self.dim)

            // The glow gets weaker the further it is from the message. A bubble's tail would make it pointy.
            let outside_of_body = max(self.outside_of_bubble(in_message, message_size, 0.0), 0.0)
            let glow_size = 7.0 + 9.0 * self.flash
            let glow = self.color * (self.strength * (0.55 + 0.45 * self.flash) * exp(0.0 - outside_of_body / glow_size))

            // The ring is within the message's edges, where there's always some room for it.
            let in_ring = clamp(0.5 + (outside + 3.0) * pixels, 0.0, 1.0) * clamp(0.5 - outside * pixels, 0.0, 1.0)

            return (glow + backdrop * (1.0 - glow.a)) * is_outside + self.color * (in_ring * self.strength)
        }
    }
}

/// Where a highlighted message was drawn, and what else belongs to it.
#[derive(Debug)]
pub struct HighlightShape {
    /// The message itself, or the speech bubble that it's in.
    pub rect: Rect,
    /// The kind of speech bubble that the message is in, if any.
    pub bubble_style: Option<BubbleStyle>,
    /// The parts of the message that are around its bubble, e.g., its reactions.
    pub parts: Vec<HighlightedPart>,
}

/// A part of a highlighted message that isn't in its speech bubble.
#[derive(Clone, Copy, Debug)]
pub struct HighlightedPart {
    pub rect: Rect,
    /// How round its corners are.
    pub radius: f64,
}

/// What a highlight looks like at a certain time.
#[derive(Clone, Copy, Debug, Default)]
struct HighlightLook {
    /// How far the message is from where it belongs, toward the middle of the timeline.
    offset: f64,
    /// How strong the ring and the glow are, from 0 to 1.
    strength: f64,
    /// How bright the glow is because of a flash, from 0 to 1.
    flash: f64,
    /// How dark the rest of the timeline is, from 0 to 1.
    dim: f64,
}

/// The highlight of the message that the user just jumped to, which is over after a few seconds.
pub struct MessageHighlight {
    timeline_event_id: TimelineEventItemId,
    /// When this started, from [`Cx::monotonic_now()`].
    started_at: f64,
    /// How many seconds ago that was, as of the timeline's current draw.
    time: f64,
    /// How dark the rest of the timeline already was at the start, because of the previous highlight.
    initial_dim: f64,
    /// When the rest of the timeline starts to get lighter again, in seconds since the start.
    dim_end: f64,
    /// What this looks like in the timeline's current draw.
    look: HighlightLook,
    next_frame: NextFrame,
}

impl MessageHighlight {
    /// Starts to highlight the given message, which takes over from the `previous` highlight.
    pub fn new(timeline_event_id: TimelineEventItemId, previous: Option<Self>) -> Self {
        Self {
            timeline_event_id,
            started_at: Cx::monotonic_now(),
            time: 0.0,
            initial_dim: previous.map_or(0.0, |previous| previous.look.dim),
            dim_end: DIM_DURATION,
            look: HighlightLook::default(),
            next_frame: NextFrame::default(),
        }
    }

    /// Returns whether the given timeline item is the highlighted message.
    pub fn is_on(&self, item: &TimelineItem) -> bool {
        is_timeline_event(item, &self.timeline_event_id)
    }

    /// Returns whether `event` is the next frame of the highlight, which the timeline needs to draw.
    pub fn is_next_frame(&self, event: &Event) -> bool {
        self.next_frame.is_event(event).is_some()
    }

    /// Works out what the highlight looks like in this whole draw. Returns `false` if it's already over.
    pub fn prepare_for_draw(&mut self) -> bool {
        self.time = Cx::monotonic_now() - self.started_at;
        let time = self.time;
        let flashes_end = NUM_FLASHES * FLASH_DURATION;
        self.look = HighlightLook {
            offset: jump_offset(time - JUMP_DELAY),
            strength: ease(0.0, 0.15, time) * (1.0 - ease(flashes_end, flashes_end + FADE_OUT_DURATION, time)),
            flash: if time < flashes_end { 0.5 - 0.5 * (TAU * time / FLASH_DURATION).cos() } else { 0.0 },
            dim: (self.initial_dim + (1.0 - self.initial_dim) * ease(0.0, 0.2, time))
                * (1.0 - ease(self.dim_end, self.dim_end + DIM_FADE_OUT_DURATION, time)),
        };
        time < flashes_end + FADE_OUT_DURATION
    }

    /// Returns how far to draw the message from where it belongs, toward the middle of the timeline.
    pub fn offset(&self) -> f64 {
        self.look.offset
    }

    /// Draws everything around the message within the timeline's `viewport`, given the message's `shape` if it's on screen.
    ///
    /// The timeline's list must have already placed the message where it'll be shown.
    pub fn draw(&mut self, cx: &mut Cx2d, draw_highlight: &mut DrawSpeechBubble, viewport: Rect, shape: Option<HighlightShape>) {
        /// The radius of the corners of a message's background, unless it's in a speech bubble.
        const CORNER_RADIUS: f32 = 8.0;
        /// Where something is that isn't there: so far away that nothing of it is visible.
        const FAR_AWAY: Rect = Rect { pos: Vec2d { x: -10000.0, y: -10000.0 }, size: Vec2d { x: 100.0, y: 100.0 } };
        let HighlightShape { rect, bubble_style, mut parts } = shape
            .unwrap_or(HighlightShape { rect: FAR_AWAY, bubble_style: None, parts: Vec::new() });
        if !rect.intersects(viewport) {
            self.dim_end = self.dim_end.min(self.time);
        }
        if parts.is_empty() {
            parts.push(HighlightedPart { rect: FAR_AWAY, radius: 0.0 });
        }

        if let Some(BubbleStyle { is_own, is_continuation, is_continued, .. }) = bubble_style {
            draw_highlight.set_shape(is_own, is_continuation, is_continued, 1.0);
        } else {
            draw_highlight.set_box_shape(CORNER_RADIUS);
        }
        let HighlightLook { strength, flash, dim, .. } = self.look;
        for (id, value) in [(id!(strength), strength), (id!(flash), flash), (id!(dim), dim)] {
            draw_highlight.set_uniform(cx, id, &[value as f32]);
        }
        let dpi_factor = cx.current_dpi_factor();
        for (cell, part) in split_into_cells(viewport, &mut parts, dpi_factor) {
            for (id, rect) in [(id!(message), rect), (id!(part), part.rect)] {
                let Rect { pos, size } = rect.translate(-cell.pos);
                draw_highlight.draw_vars.set_dyn_instance(cx, id, &[pos.x as f32, pos.y as f32, size.x as f32, size.y as f32]);
            }
            draw_highlight.draw_vars.set_dyn_instance(cx, id!(part_radius), &[part.radius as f32]);
            draw_highlight.draw_abs(cx, cell);
        }
        self.next_frame = cx.new_next_frame();
    }
}

/// Splits the timeline's `viewport` into cells that each contain only one of the given parts of a message.
///
/// The parts are in rows, like the reactions beneath a message.
fn split_into_cells(viewport: Rect, parts: &mut [HighlightedPart], dpi_factor: f64) -> Vec<(Rect, HighlightedPart)> {
    // Two cells meet between two whole pixels, so that nothing shines through there.
    let between = |end: f64, start: f64| ((end + start) * 0.5 * dpi_factor).round() / dpi_factor;
    let viewport_end = viewport.pos + viewport.size;
    parts.sort_by(|a, b| a.rect.pos.y.total_cmp(&b.rect.pos.y).then(a.rect.pos.x.total_cmp(&b.rect.pos.x)));

    let mut cells = Vec::with_capacity(parts.len());
    let mut top = viewport.pos.y;
    let mut rows = parts.chunk_by(|a, b| a.rect.pos.y == b.rect.pos.y).peekable();
    while let Some(row) = rows.next() {
        let bottom = rows.peek().map_or(viewport_end.y, |next| between(row[0].rect.pos.y + row[0].rect.size.y, next[0].rect.pos.y));
        let mut left = viewport.pos.x;
        for (i, part) in row.iter().enumerate() {
            let right = row.get(i + 1).map_or(viewport_end.x, |next| between(part.rect.pos.x + part.rect.size.x, next.rect.pos.x));
            let cell = Rect { pos: dvec2(left, top), size: dvec2(right - left, bottom - top) };
            cells.push((cell.clip((viewport.pos, viewport_end)), *part));
            left = right;
        }
        top = bottom;
    }
    cells
}

/// Goes smoothly from 0 to 1 while `time` goes from `start` to `end`.
fn ease(start: f64, end: f64, time: f64) -> f64 {
    let progress = ((time - start) / (end - start)).clamp(0.0, 1.0);
    progress * progress * (3.0 - 2.0 * progress)
}

/// Returns how far away the message is at the given `time` since it started its first jump.
fn jump_offset(mut time: f64) -> f64 {
    for (distance, duration) in JUMPS {
        if time < duration {
            return distance * (PI * time.max(0.0) / duration).sin();
        }
        time -= duration;
    }
    0.0
}
