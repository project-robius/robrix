//! The soft glow at the bottom of a timeline, which seems to come from the room input bar beneath it.

use makepad_widgets::*;

/// The height of the glow, and of the room info strip and the typing notice that are shown in it.
pub const INPUT_BAR_GLOW_HEIGHT: f64 = 30.0;
/// In a timeline that's lower than this, e.g., above a phone's keyboard, there's no room for their text.
pub const MIN_TIMELINE_HEIGHT_FOR_TEXT: f64 = 19.0;

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*


    // The glow itself, which ends in the color of the input bar's border.
    mod.widgets.InputBarGlow = View {
        width: Fill
        height: #(INPUT_BAR_GLOW_HEIGHT)
        // In a timeline that's lower than this, its top gets cut off instead of its bottom.
        margin: Inset{top: #(-INPUT_BAR_GLOW_HEIGHT)}
        show_bg: true
        draw_bg +: {
            // If this isn't transparent, it covers whatever is behind the glow.
            color: instance((COLOR_TRANSPARENT))
            glow_color: instance((COLOR_SECONDARY))
            glow_height: uniform(#(INPUT_BAR_GLOW_HEIGHT))
            opacity: instance(1.0)
            // How much of the glow has slid down beneath the input bar, from 0.0 to 1.0.
            offset: instance(0.0)
            // How far above the glow the `color` starts to fade in, compared to the glow's height.
            // It's solid from right above the text in the glow.
            fade: instance(0.0)
            pixel: fn() {
                // Where we are in the glow, from 0.0 at its top to 1.0 at its bottom, which is also our own bottom.
                let y = 1.0 - (1.0 - self.pos.y) * self.rect_size.y / self.glow_height
                let cover = smoothstep(-self.fade, 0.38, y)
                // This must match `get_strength_at_bottom()`.
                let rise = clamp((y - self.offset) * 1.02, 0.0, 1.0)
                return mix(self.color * cover, self.glow_color, rise * rise) * self.opacity
            }
        }
    }

    // The background of a timeline and the input bar beneath it. The glow goes on in the part behind the input bar,
    // which can be seen around the input bar's rounded corners.
    mod.widgets.InputBarGlowBackground = View {
        width: Fill
        height: Fill
        show_bg: true
        draw_bg +: {
            color: instance((COLOR_PRIMARY_DARKER))
            glow_color: instance((COLOR_SECONDARY))
            glow_opacity: instance(0.0)
            // Where the glow ends and goes on behind the input bar. There might be panes beside it.
            glow_left: instance(0.0)
            glow_right: instance(0.0)
            glow_bottom: instance(0.0)
            pixel: fn() {
                let p = self.pos * self.rect_size
                let is_below_glow = step(self.glow_left, p.x) * step(p.x, self.glow_right) * step(self.glow_bottom, p.y)
                return mix(self.color, self.glow_color, self.glow_opacity * is_below_glow)
            }
        }
    }
}

/// Returns how strong the glow is at its bottom edge, from 0.0 to 1.0.
fn get_strength_at_bottom(offset: f64) -> f64 {
    // It reaches its full strength just before that, so that its last row of pixels has the exact color of the border.
    ((1.0 - offset) * 1.02).clamp(0.0, 1.0).powi(2)
}

/// Moves the glow along with the room info strip that's shown in it, and has the background behind the input bar match that.
///
/// The timeline and the input bar must already have been drawn, as only then do we know where everything is.
///
/// * `offset`: how much of the glow has slid down beneath the input bar, from 0.0 to 1.0.
/// * `typing_notice_opacity`: how much the typing notice covers the glow with its own one, from 0.0 to 1.0.
pub fn update_input_bar_glow(
    cx: &mut Cx,
    glow: &ViewRef,
    background: &ViewRef,
    input_bar: Rect,
    offset: f64,
    typing_notice_opacity: f64,
) {
    let glow_rect = glow.area().rect(cx);
    let glow_bottom = glow_rect.pos.y + glow_rect.size.y;
    // There might be a pane in between, if it's docked beneath the timeline.
    let is_above_input_bar = (glow_bottom - input_bar.pos.y).abs() < 1.0;
    let opacity = if is_above_input_bar {
        1.0 - (1.0 - get_strength_at_bottom(offset)) * (1.0 - typing_notice_opacity)
    } else {
        0.0
    };
    let origin = background.area().rect(cx).pos;
    let left = glow_rect.pos.x - origin.x;
    set_drawn_bg_value(cx, glow, id!(offset), offset);
    set_drawn_bg_value(cx, background, id!(glow_opacity), opacity);
    set_drawn_bg_value(cx, background, id!(glow_left), left);
    set_drawn_bg_value(cx, background, id!(glow_right), left + glow_rect.size.x);
    set_drawn_bg_value(cx, background, id!(glow_bottom), glow_bottom - origin.y);
}

/// Changes a value of the given view's background, even if that has already been drawn.
fn set_drawn_bg_value(cx: &mut Cx, view: &ViewRef, id: LiveId, value: f64) {
    let Some(mut view) = view.borrow_mut() else { return };
    view.draw_bg.set_dyn_instance(cx, id, &[value as f32]);
    view.draw_bg.draw_vars.update_instance_area_value(cx, &[id]);
}
