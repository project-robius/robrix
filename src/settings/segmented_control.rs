//! A settings control that shows its choices side by side, with a highlight on the selected one.

use makepad_widgets::{animator::Ease, *};

/// How long the highlight takes to slide over to a newly selected choice.
const SLIDE_SECS: f64 = 0.18;
/// How far the highlight is from the control's edges, including its border.
const HIGHLIGHT_INSET: f64 = 3.0;

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    // The choices go from off to fully on, and the further on the selected one is, the stronger its highlight.
    mod.widgets.RobrixSettingsSegmentedControl = #(SegmentedControl::register_widget(vm)) {
        height: 32
        margin: Inset{top: 5, bottom: 5}
        // Leaves 11 on each side of "Sound", the widest label, and at least 3 if there's less space, like on a phone.
        choice_width: 65
        min_choice_width: 49
        min_label_margin: 3
        num_columns: 3

        highlight_color_off: (COLOR_TOGGLE_BG_HOVER)
        highlight_color_partly_on: (COLOR_BG_LAVENDER_DOWN)
        highlight_color_on: (COLOR_ROBRIX_PURPLE)
        highlight_color_disabled: (COLOR_TOGGLE_BG)

        label_color: (COLOR_TEXT_MUTED)
        label_color_off: (MESSAGE_TEXT_COLOR)
        label_color_partly_on: (COLOR_TEXT_PURPLE)
        label_color_on: (COLOR_TEXT_ON_ACCENT)
        label_color_disabled: (COLOR_TOGGLE_TEXT_DISABLED)

        draw_label +: {
            text_style: SETTINGS_REGULAR_TEXT_STYLE {}
        }

        draw_bg +: {
            color: uniform((COLOR_PRIMARY))
            color_hover: uniform((COLOR_TOGGLE_BG))
            border_color: uniform((COLOR_SECONDARY_DARKER))
            border_color_focus: uniform((COLOR_ACTIVE_PRIMARY_DARKER))
            border_color_disabled: uniform((COLOR_TOGGLE_BORDER_DISABLED))
            border_size: uniform(1.0)
            border_radius: uniform(4.0)

            // Where the highlight and the hovered choice start, and how wide they are.
            choice_width: instance(0.0)
            highlight_left: instance(0.0)
            highlight_color: instance(#0000)
            hovered_left: instance(0.0)
            hover: instance(0.0)
            focus: instance(0.0)
            disabled: instance(0.0)

            pixel: fn() {
                let sdf = Sdf2d.viewport(self.pos * self.rect_size)
                sdf.box(
                    self.border_size
                    self.border_size
                    self.rect_size.x - self.border_size * 2.0
                    self.rect_size.y - self.border_size * 2.0
                    self.border_radius
                )
                sdf.fill_keep(self.color)
                sdf.stroke(
                    self.border_color
                        .mix(self.border_color_focus, self.focus)
                        .mix(self.border_color_disabled, self.disabled)
                    self.border_size
                )

                let inset = #(HIGHLIGHT_INSET)
                let height = self.rect_size.y - inset * 2.0
                sdf.box(self.hovered_left, inset, self.choice_width, height, 3.0)
                sdf.fill(self.color_hover * self.hover)
                sdf.box(self.highlight_left, inset, self.choice_width, height, 3.0)
                sdf.fill(self.highlight_color)
                return sdf.result
            }
        }
    }
}

/// The actions emitted by a [`SegmentedControl`].
#[derive(Clone, Debug, Default)]
enum SegmentedControlAction {
    /// The user selected the choice at this index.
    Changed(usize),
    #[default]
    None,
}

/// The highlight sliding from one choice to another, whose positions are their indices.
struct Slide {
    /// When it started, from [`Cx::monotonic_now()`].
    started_at: f64,
    from: f64,
    to: f64,
    next_frame: NextFrame,
}

/// A row of choices from off to fully on, of which one is selected.
#[derive(Script, ScriptHook, Widget)]
pub struct SegmentedControl {
    #[uid] uid: WidgetUid,
    #[source] source: ScriptObjectRef,
    #[walk] walk: Walk,
    #[redraw] #[live] draw_bg: DrawQuad,
    #[live] draw_label: DrawText,
    /// What each choice says, from left to right.
    #[live] labels: Vec<String>,
    #[live] choice_width: f64,
    /// How narrow the choices can get before the whole control moves to the next row instead.
    #[live] min_choice_width: f64,
    /// The space on each side of the widest label at which the labels start to shrink, if even a whole row is too narrow.
    #[live] min_label_margin: f64,
    /// How many choices to leave space for, so that controls below each other line up even if one has fewer.
    #[live] num_columns: f64,

    #[live] highlight_color_off: Vec4f,
    #[live] highlight_color_partly_on: Vec4f,
    #[live] highlight_color_on: Vec4f,
    #[live] highlight_color_disabled: Vec4f,
    #[live] label_color: Vec4f,
    #[live] label_color_off: Vec4f,
    #[live] label_color_partly_on: Vec4f,
    #[live] label_color_on: Vec4f,
    #[live] label_color_disabled: Vec4f,

    #[rust] selected: Option<usize>,
    /// The choice that the highlight is on, or how far it is between two choices while it slides.
    #[rust] highlight_position: f64,
    #[rust] slide: Option<Slide>,
    /// The choice that the mouse is over, or that's being pressed.
    #[rust] hovered: Option<usize>,
    #[rust] is_disabled: bool,
    /// How wide each choice is right now.
    #[rust] shown_choice_width: f64,
}

impl Widget for SegmentedControl {
    fn set_disabled(&mut self, cx: &mut Cx, disabled: bool) {
        if self.is_disabled != disabled {
            self.is_disabled = disabled;
            self.hovered = None;
            self.redraw(cx);
        }
    }

    fn disabled(&self, _cx: &Cx) -> bool {
        self.is_disabled
    }

    fn handle_event(&mut self, cx: &mut Cx, event: &Event, _scope: &mut Scope) {
        if let Some(slide) = &mut self.slide
            && slide.next_frame.is_event(event).is_some()
        {
            let progress = ((Cx::monotonic_now() - slide.started_at) / SLIDE_SECS).min(1.0);
            self.highlight_position = slide.from + (slide.to - slide.from) * Ease::OutCubic.map(progress);
            if progress < 1.0 {
                slide.next_frame = cx.new_next_frame();
            } else {
                self.slide = None;
            }
            self.redraw(cx);
        }

        if let Event::ClearHover = event {
            self.set_hovered(cx, None);
        }
        if self.is_disabled { return }

        // A finger can also press just above or below us.
        let options = HitOptions::new().with_touch_margin(Inset { top: 5.0, bottom: 5.0, ..Default::default() });
        match event.hits_with_options(cx, self.draw_bg.area(), options) {
            Hit::FingerHoverIn(fe) | Hit::FingerHoverOver(fe) => {
                cx.set_cursor(MouseCursor::Hand);
                self.set_hovered(cx, self.find_choice_at(fe.abs.x - fe.rect.pos.x));
            }
            Hit::FingerHoverOut(_) => self.set_hovered(cx, None),
            Hit::FingerDown(fe) if fe.is_primary_hit() => {
                self.set_hovered(cx, self.find_choice_at(fe.abs.x - fe.rect.pos.x));
            }
            Hit::FingerUp(fe) if fe.is_primary_hit() => {
                let choice = self.find_choice_at(fe.abs.x - fe.rect.pos.x).filter(|_| fe.is_over);
                // Touch never gets a hover-out.
                self.set_hovered(cx, choice.filter(|_| fe.device.has_hovers()));
                // The press has to end on the choice it started on, and one that a scroll took over isn't over us.
                if let Some(choice) = choice.filter(|_| choice == self.find_choice_at(fe.abs_start.x - fe.rect.pos.x)) {
                    cx.set_key_focus(self.draw_bg.area());
                    self.pick(cx, choice);
                }
            }
            Hit::KeyDown(ke) => {
                let last = self.labels.len().saturating_sub(1);
                match ke.key_code {
                    KeyCode::ArrowLeft => self.pick(cx, self.selected.map_or(0, |selected| selected.saturating_sub(1))),
                    KeyCode::ArrowRight => self.pick(cx, self.selected.map_or(0, |selected| (selected + 1).min(last))),
                    KeyCode::Home => self.pick(cx, 0),
                    KeyCode::End => self.pick(cx, last),
                    _ => {}
                }
            }
            Hit::KeyFocus(_) | Hit::KeyFocusLost(_) => self.redraw(cx),
            _ => {}
        }
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, _scope: &mut Scope, walk: Walk) -> DrawStep {
        let label_sizes: Vec<Vec2d> = self.labels.iter()
            .map(|label| {
                let size = self.draw_label.layout(cx, 0.0, 0.0, None, false, Align::default(), label).size_in_lpxs;
                dvec2(size.width as f64, size.height as f64) * self.draw_label.font_scale as f64
            })
            .collect();
        let num_choices = self.labels.len() as f64;
        let num_columns = self.num_columns.max(num_choices);
        let get_fitting_width = |row_width: f64| ((row_width - walk.margin.width() - HIGHLIGHT_INSET * 2.0) / num_columns).floor();
        let mut fitting_width = get_fitting_width(cx.turtle().unused_inner_width_for_current_row() - cx.turtle_next_walk_offset().x);
        if fitting_width < self.min_choice_width {
            fitting_width = get_fitting_width(cx.turtle().inner_rect().size.x);
        }
        let choice_width = self.choice_width.min(fitting_width);
        self.shown_choice_width = choice_width;
        let widest_label = label_sizes.iter().map(|size| size.x).fold(1.0, f64::max);
        let label_scale = ((choice_width - self.min_label_margin * 2.0) / widest_label).clamp(0.1, 1.0);
        let mut walk = Walk { width: Size::Fixed(choice_width * num_choices + HIGHLIGHT_INSET * 2.0), ..walk };
        walk.margin.right += (num_columns - num_choices) * choice_width;

        let highlight_color = match self.selected {
            None => vec4(0.0, 0.0, 0.0, 0.0),
            Some(_) if self.is_disabled => self.highlight_color_disabled,
            Some(_) => self.get_color(self.highlight_color_off, self.highlight_color_partly_on, self.highlight_color_on),
        };
        // Tabbing to us shows where the key focus is, while a press already shows that.
        let is_focus_shown = cx.has_key_focus_from_user(self.draw_bg.area());
        let left_of = |position: f64| (HIGHLIGHT_INSET + position * choice_width) as f32;
        let hovered = self.hovered.filter(|hovered| Some(*hovered) != self.selected);
        self.draw_bg.set_dyn_instance(cx, id!(choice_width), &[choice_width as f32]);
        self.draw_bg.set_dyn_instance(cx, id!(highlight_left), &[left_of(self.highlight_position)]);
        self.draw_bg.set_dyn_instance(cx, id!(highlight_color), &[highlight_color.x, highlight_color.y, highlight_color.z, highlight_color.w]);
        self.draw_bg.set_dyn_instance(cx, id!(hovered_left), &[left_of(hovered.unwrap_or_default() as f64)]);
        self.draw_bg.set_dyn_instance(cx, id!(hover), &[if hovered.is_some() { 1.0 } else { 0.0 }]);
        self.draw_bg.set_dyn_instance(cx, id!(focus), &[if is_focus_shown { 1.0 } else { 0.0 }]);
        self.draw_bg.set_dyn_instance(cx, id!(disabled), &[if self.is_disabled { 1.0 } else { 0.0 }]);
        let rect = self.draw_bg.draw_walk(cx, walk);

        let selected_label_color = self.get_color(self.label_color_off, self.label_color_partly_on, self.label_color_on);
        let font_scale = self.draw_label.font_scale;
        self.draw_label.font_scale *= label_scale as f32;
        for (index, (label, size)) in self.labels.iter().zip(label_sizes).enumerate() {
            let size = size * label_scale;
            // How much of this choice the highlight covers.
            let covered = match self.selected {
                Some(_) => (1.0 - (self.highlight_position - index as f64).abs()).max(0.0),
                None => 0.0,
            };
            self.draw_label.color = if self.is_disabled {
                self.label_color_disabled
            } else {
                Vec4f::from_lerp(self.label_color, selected_label_color, covered as f32)
            };
            let left = HIGHLIGHT_INSET + index as f64 * choice_width + (choice_width - size.x) * 0.5;
            let position = rect.pos + dvec2(left, (rect.size.y - size.y) * 0.5);
            self.draw_label.draw_abs(cx, position, label);
        }
        self.draw_label.font_scale = font_scale;
        if !self.is_disabled {
            cx.add_nav_stop(self.draw_bg.area(), NavRole::TextInput, Inset::default());
        }
        DrawStep::done()
    }
}

impl SegmentedControl {
    /// Selects the choice at the given index, or none of them, without emitting an action.
    pub fn set_selected(&mut self, cx: &mut Cx, selected: Option<usize>, animate: Animate) {
        if self.selected == selected { return }
        // Without a highlight that's already there, there's nothing to slide over.
        let was_shown = self.selected.is_some();
        self.selected = selected;
        self.slide = None;
        if let Some(selected) = selected {
            if was_shown && matches!(animate, Animate::Yes) {
                self.slide = Some(Slide {
                    started_at: Cx::monotonic_now(),
                    from: self.highlight_position,
                    to: selected as f64,
                    next_frame: cx.new_next_frame(),
                });
            } else {
                self.highlight_position = selected as f64;
            }
        }
        self.redraw(cx);
    }

    /// Selects the choice that the user picked, if it isn't selected already.
    fn pick(&mut self, cx: &mut Cx, choice: usize) {
        if self.selected == Some(choice) { return }
        self.set_selected(cx, Some(choice), Animate::Yes);
        cx.widget_action(self.uid, SegmentedControlAction::Changed(choice));
    }

    fn set_hovered(&mut self, cx: &mut Cx, hovered: Option<usize>) {
        if self.hovered != hovered {
            self.hovered = hovered;
            self.redraw(cx);
        }
    }

    /// Returns the choice at the given x position, relative to our left edge.
    fn find_choice_at(&self, x: f64) -> Option<usize> {
        let index = ((x - HIGHLIGHT_INSET) / self.shown_choice_width).floor();
        (self.shown_choice_width > 0.0).then(|| (index.max(0.0) as usize).min(self.labels.len().saturating_sub(1)))
    }

    /// Returns the color for where the highlight is now, given the ones for the first choice, those in between, and the last one.
    fn get_color(&self, off: Vec4f, partly_on: Vec4f, on: Vec4f) -> Vec4f {
        let last = self.labels.len().saturating_sub(1);
        let color_of = |index: usize| match index {
            0 => off,
            index if index >= last => on,
            _ => partly_on,
        };
        let start = self.highlight_position.max(0.0).floor();
        Vec4f::from_lerp(color_of(start as usize), color_of(start as usize + 1), (self.highlight_position - start) as f32)
    }
}

impl SegmentedControlRef {
    /// See [`SegmentedControl::set_selected()`].
    pub fn set_selected(&self, cx: &mut Cx, selected: Option<usize>, animate: Animate) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.set_selected(cx, selected, animate);
    }

    /// Returns the index of the choice that the user just selected, if any.
    pub fn changed(&self, actions: &Actions) -> Option<usize> {
        match actions.find_widget_action(self.widget_uid()).cast() {
            SegmentedControlAction::Changed(index) => Some(index),
            SegmentedControlAction::None => None,
        }
    }
}
