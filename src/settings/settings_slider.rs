//! A settings control for picking one of many values by moving a handle along a track.

use makepad_widgets::{makepad_platform::event::{DigitId, finger::TAP_COUNT_DISTANCE}, *};

/// The radius of the handle, whose edges are at the ends of the track at the first and last step.
const HANDLE_RADIUS: f64 = 8.0;
/// How far from the middle of the handle a finger can still grab it, about half as wide as a fingertip.
const HANDLE_TOUCH_RADIUS: f64 = 20.0;
/// The space between the track and the value.
const VALUE_GAP: f64 = 12.0;
/// How much larger we draw a value that's only a symbol, like "∞", which would otherwise be half as tall as a number.
const SYMBOL_SCALE: f32 = 1.5;
/// How many steps the Page Up and Page Down keys move the handle.
const STEPS_PER_PAGE: usize = 10;

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    mod.widgets.RobrixSettingsSlider = #(SettingsSlider::register_widget(vm)) {
        height: 28
        margin: Inset{top: 6, bottom: 6}

        draw_value +: {
            color: (MESSAGE_TEXT_COLOR)
            text_style: SETTINGS_REGULAR_TEXT_STYLE {}
        }

        draw_bg +: {
            color_track: uniform((COLOR_TOGGLE_BG_HOVER))
            // The handle and the part of the track before it look like an enabled toggle, also when hovered.
            color: uniform((COLOR_ROBRIX_PURPLE))
            color_hover: uniform((COLOR_TOGGLE_BG_ACTIVE_HOVER))
            color_focus: uniform((COLOR_ACTIVE_PRIMARY_DARKER))
            color_focus_gap: uniform((COLOR_TEXT_ON_ACCENT))
            track_radius: uniform(2.0)

            // Where the handle is, from 0 at the first step to 1 at the last one.
            handle_position: instance(0.0)
            hover: instance(0.0)
            // Whether to show that the keyboard moves the handle.
            focus: instance(0.0)

            pixel: fn() {
                let x = self.pos.x * self.rect_size.x
                let y = (self.pos.y - 0.5) * self.rect_size.y
                let pixels = self.draw_pass.dpi_factor
                let handle_radius = #(HANDLE_RADIUS)
                let handle_x = mix(handle_radius, self.rect_size.x - handle_radius, self.handle_position)
                let color = self.color.mix(self.color_hover, self.hover)

                let half_width = self.rect_size.x * 0.5
                let past_end = max(abs(x - half_width) - half_width + self.track_radius, 0.0)
                let outside_of_track = length(vec2(past_end, y)) - self.track_radius
                let track_color = self.color_track.mix(color, step(x, handle_x))
                let track = vec4(track_color.rgb * track_color.a, track_color.a) * clamp(0.5 - outside_of_track * pixels, 0.0, 1.0)

                // With the key focus, the handle has a ring around it, with a gap in between.
                let outside_of_handle = length(vec2(x - handle_x, y)) - handle_radius
                let in_ring = clamp(0.5 + (outside_of_handle + 1.5) * pixels, 0.0, 1.0) * self.focus
                let in_gap = clamp(0.5 + (outside_of_handle + 3.0) * pixels, 0.0, 1.0) * self.focus
                let handle_color = color.mix(self.color_focus_gap, in_gap).mix(self.color_focus, in_ring)
                return track.mix(vec4(handle_color.rgb, 1.0), clamp(0.5 - outside_of_handle * pixels, 0.0, 1.0))
            }
        }
    }
}

/// The actions emitted by a [`SettingsSlider`].
#[derive(Clone, Debug, Default)]
enum SettingsSliderAction {
    /// The user moved the handle to this step.
    Changed(usize),
    #[default]
    None,
}

/// What a press on the slider is doing.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Press {
    #[default]
    None,
    /// A finger landed on the slider, but it may still turn out to be scrolling the page.
    Undecided(DigitId),
    /// The handle follows the pointer.
    Dragging {
        digit_id: DigitId,
        /// How far the middle of the handle is to the right of the pointer.
        handle_offset: f64,
        /// Where the handle is, which can be between two steps.
        handle_position: f64,
    },
}

/// A track with a handle, which the user can move from step 0 at its left end to the last step at its right end.
/// The value that a step stands for is shown after the track, and both together fill the rest of their row.
#[derive(Script, ScriptHook, Widget)]
pub struct SettingsSlider {
    #[uid] uid: WidgetUid,
    #[source] source: ScriptObjectRef,
    #[walk] walk: Walk,
    #[redraw] #[live] draw_bg: DrawQuad,
    #[live] draw_value: DrawText,
    #[live] last_step: usize,
    /// The room for the value, which should fit any of them, so that the track is always the same size.
    #[live] value_width: f64,

    #[rust] step: usize,
    #[rust] value: String,
    #[rust] press: Press,
    #[rust] is_hovered: bool,
}

impl Widget for SettingsSlider {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, _scope: &mut Scope) {
        if let Event::ClearHover = event {
            self.set_hovered(cx, false);
        }
        // A finger can also press just above or below us.
        let options = HitOptions::new().with_touch_margin(Inset { top: 8.0, bottom: 8.0, ..Default::default() });
        match event.hits_with_options(cx, self.draw_bg.area(), options) {
            Hit::FingerHoverIn(_) | Hit::FingerHoverOver(_) => {
                cx.set_cursor(MouseCursor::Hand);
                self.set_hovered(cx, true);
            }
            Hit::FingerHoverOut(_) => self.set_hovered(cx, false),
            Hit::FingerDown(fe) if fe.is_primary_hit() => {
                if fe.device.is_touch() {
                    self.press = Press::Undecided(fe.digit_id);
                } else {
                    self.start_drag(cx, fe.digit_id, fe.abs.x, fe.rect, HANDLE_RADIUS);
                }
            }
            Hit::FingerMove(fe) => {
                if self.press == Press::Undecided(fe.digit_id) {
                    let travel = fe.abs - fe.abs_start;
                    if travel.x.abs().max(travel.y.abs()) < TAP_COUNT_DISTANCE {
                        return;
                    }
                    if travel.y.abs() > travel.x.abs() {
                        self.press = Press::None;
                        return;
                    }
                    self.start_drag(cx, fe.digit_id, fe.abs_start.x, fe.rect, HANDLE_TOUCH_RADIUS);
                }
                self.drag_to(cx, fe.digit_id, fe.abs.x, fe.rect);
            }
            Hit::FingerUp(fe) if fe.is_primary_hit() => {
                // The page's scrolling takes a press from us with a sweep.
                if self.press == Press::Undecided(fe.digit_id) && !fe.is_sweep {
                    self.start_drag(cx, fe.digit_id, fe.abs.x, fe.rect, HANDLE_TOUCH_RADIUS);
                }
                // The handle now goes from where it was let go to the nearest step.
                self.press = Press::None;
                self.redraw(cx);
            }
            Hit::KeyDown(ke) => match ke.key_code {
                KeyCode::ArrowLeft => self.pick(cx, self.step.saturating_sub(1)),
                KeyCode::ArrowRight => self.pick(cx, (self.step + 1).min(self.last_step)),
                KeyCode::PageDown => self.pick(cx, self.step.saturating_sub(STEPS_PER_PAGE)),
                KeyCode::PageUp => self.pick(cx, (self.step + STEPS_PER_PAGE).min(self.last_step)),
                KeyCode::Home => self.pick(cx, 0),
                KeyCode::End => self.pick(cx, self.last_step),
                _ => {}
            }
            Hit::KeyFocus(_) | Hit::KeyFocusLost(_) => self.redraw(cx),
            _ => {}
        }
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, _scope: &mut Scope, walk: Walk) -> DrawStep {
        let handle_position = self.handle_position();
        let is_dragged = matches!(self.press, Press::Dragging { .. });
        // Tabbing to us shows where the key focus is, while a press already shows that.
        let is_focus_shown = cx.has_key_focus_from_user(self.draw_bg.area());
        let as_f32 = |is_on: bool| if is_on { 1.0 } else { 0.0 };
        self.draw_bg.set_dyn_instance(cx, id!(handle_position), &[handle_position as f32]);
        self.draw_bg.set_dyn_instance(cx, id!(hover), &[as_f32(self.is_hovered || is_dragged)]);
        self.draw_bg.set_dyn_instance(cx, id!(focus), &[as_f32(is_focus_shown)]);

        // The track should have a pixel for each step. If this row has less room than that, we end up in the next one.
        let width_beside_track = walk.margin.width() + VALUE_GAP + self.value_width;
        let room_in_row = cx.turtle().unused_inner_width_for_current_row() - cx.turtle_next_walk_offset().x - width_beside_track;
        let is_room_enough = room_in_row - 2.0 * HANDLE_RADIUS >= self.last_step as f64;
        let room = if is_room_enough { room_in_row } else { cx.turtle().inner_width() - width_beside_track };
        // It's a whole number, since any rounding error would be enough to move us to the next row.
        let track_width = room.max(2.0 * HANDLE_RADIUS).floor();
        cx.begin_turtle(
            Walk { width: Size::fit(), ..walk },
            Layout { flow: Flow::right(), spacing: VALUE_GAP, align: Align { x: 0.0, y: 0.5 }, ..Layout::default() },
        );
        self.draw_bg.draw_walk(cx, Walk::new(Size::Fixed(track_width), Size::fill()));
        let is_symbol = !self.value.contains(char::is_alphanumeric);
        self.draw_value.font_scale = if is_symbol { SYMBOL_SCALE } else { 1.0 };
        self.draw_value.draw_walk(cx, Walk::new(Size::Fixed(self.value_width), Size::fit()), Align::default(), &self.value);
        cx.end_turtle();
        cx.add_nav_stop(self.draw_bg.area(), NavRole::TextInput, Inset::default());
        DrawStep::done()
    }
}

impl SettingsSlider {
    /// Returns where the handle is, from 0 at the first step to 1 at the last one.
    fn handle_position(&self) -> f64 {
        match self.press {
            Press::Dragging { handle_position, .. } => handle_position,
            _ => self.step as f64 / self.last_step.max(1) as f64,
        }
    }

    /// Makes the handle follow the pointer that pressed us at `x`, given our `rect`.
    ///
    /// The handle goes there, unless the press was within `grab_radius` of the middle of the handle.
    fn start_drag(&mut self, cx: &mut Cx, digit_id: DigitId, x: f64, rect: Rect, grab_radius: f64) {
        // Keeps the page from scrolling along.
        cx.claim_finger_drag(digit_id);
        cx.set_key_focus(self.draw_bg.area());
        let handle_position = self.handle_position();
        let handle_x = rect.pos.x + HANDLE_RADIUS + handle_position * (rect.size.x - 2.0 * HANDLE_RADIUS);
        let handle_offset = Some(handle_x - x).filter(|offset| offset.abs() <= grab_radius).unwrap_or_default();
        self.press = Press::Dragging { digit_id, handle_offset, handle_position };
        self.drag_to(cx, digit_id, x, rect);
    }

    /// Moves the handle along with the pointer that's dragging it, which is now at `x`.
    fn drag_to(&mut self, cx: &mut Cx, pointer: DigitId, x: f64, rect: Rect) {
        let Press::Dragging { digit_id, handle_offset, handle_position } = &mut self.press else { return };
        if *digit_id != pointer {
            return;
        }
        let track_width = (rect.size.x - 2.0 * HANDLE_RADIUS).max(1.0);
        *handle_position = ((x + *handle_offset - rect.pos.x - HANDLE_RADIUS) / track_width).clamp(0.0, 1.0);
        let step = (*handle_position * self.last_step as f64).round() as usize;
        self.redraw(cx);
        self.pick(cx, step);
    }

    /// Selects the step that the user moved the handle to, if it isn't selected already.
    fn pick(&mut self, cx: &mut Cx, step: usize) {
        if self.step != step {
            self.step = step;
            self.redraw(cx);
            cx.widget_action(self.uid, SettingsSliderAction::Changed(step));
        }
    }

    fn set_hovered(&mut self, cx: &mut Cx, is_hovered: bool) {
        if self.is_hovered != is_hovered {
            self.is_hovered = is_hovered;
            self.redraw(cx);
        }
    }
}

impl SettingsSliderRef {
    /// Moves the handle to the given step, which stands for the given `value`, without emitting an action.
    pub fn set_step(&self, cx: &mut Cx, step: usize, value: String) {
        let Some(mut inner) = self.borrow_mut() else { return };
        if inner.step != step || inner.value != value {
            inner.step = step;
            inner.value = value;
            inner.redraw(cx);
        }
    }

    /// Returns the step that the user just moved the handle to, if any.
    pub fn changed(&self, actions: &Actions) -> Option<usize> {
        actions.filter_widget_actions(self.widget_uid())
            .filter_map(|action| match action.cast() {
                SettingsSliderAction::Changed(step) => Some(step),
                SettingsSliderAction::None => None,
            })
            .last()
    }
}
