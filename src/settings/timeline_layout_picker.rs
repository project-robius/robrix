//! A settings control for choosing the timeline's layout, which shows a small preview of each one.

use makepad_widgets::*;

use crate::{
    home::speech_bubble::{
        AVATAR_OVERHANG, AVATAR_SIZE, BUBBLE_MARGIN, DrawSpeechBubble, GAP_AFTER_NAME,
        GROUP_SPACING, JOINED_SPACING, NAME_INSET, TAIL_WIDTH, TEXT_INSET,
    },
    settings::app_preferences::TimelineLayout,
};

/// The layouts to choose from, from left to right, and what each one is called.
const CHOICES: [(TimelineLayout, &str); 3] = [
    (TimelineLayout::AllOnLeft, "All on the left"),
    (TimelineLayout::OwnOnRight, "Yours on the right"),
    (TimelineLayout::SpeechBubbles, "Speech bubbles"),
];

/// The widest that a preview gets, since more room would only move its messages further apart.
const MAX_PREVIEW_WIDTH: f64 = 190.0;
/// The space between two previews.
const PREVIEW_SPACING: f64 = 10.0;
/// The space on the left and right side of the timeline in a preview, away from its border.
const PREVIEW_PADDING: f64 = 4.0;
/// The space between a preview and what it's called.
const LABEL_MARGIN_TOP: f64 = 6.0;
/// How much smaller the labels can get if that lets each one fit on a single line.
const MIN_LABEL_SCALE: f64 = 0.85;

/// How big a preview is compared to the actual timeline, if there's enough room for it.
const MAX_SCALE: f64 = 0.65;
/// How much of the timeline each preview shows at least, in the timeline's own size.
/// The width fits the longest message with some room beside it, which shows what side the message is on.
const TIMELINE_SIZE: DVec2 = DVec2 { x: 170.0, y: 170.0 };
/// The space between messages from two different users if they aren't in bubbles.
const USER_SPACING: f64 = 18.0;

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    mod.widgets.TimelineLayoutPicker = #(TimelineLayoutPicker::register_widget(vm)) {
        width: Fill, height: Fit

        // Stands for another user in the previews, and then for the user themselves.
        avatar_color: (COLOR_AVATAR_BG)
        avatar_color_own: (COLOR_ROBRIX_PURPLE)
        bubble_color: (COLOR_SPEECH_BUBBLE_BG)
        bubble_color_own: (COLOR_SPEECH_BUBBLE_BG_OWN)

        // The background of a preview, which looks like the timeline.
        draw_preview +: {
            color: uniform((COLOR_PRIMARY))
            border_color: uniform((COLOR_SECONDARY_DARKER))
            // A hovered preview gets the same color as the selected one, but a thinner border.
            border_color_selected: uniform((COLOR_TEXT_PURPLE))
            border_color_focus: uniform((COLOR_ACTIVE_PRIMARY_DARKER))
            radius: uniform(8.0)
            hover: instance(0.0)
            selected: instance(0.0)
            // Whether to show that the keyboard changes the selection.
            focus: instance(0.0)

            pixel: fn() {
                let from_corner = (abs(self.pos - vec2(0.5, 0.5)) - vec2(0.5, 0.5)) * self.rect_size + vec2(self.radius, self.radius)
                let outside = min(max(from_corner.x, from_corner.y), 0.0) + length(max(from_corner, vec2(0.0, 0.0))) - self.radius
                let pixels = self.draw_pass.dpi_factor
                let border_size = mix(1.0, 2.0, self.selected)
                let border_color = self.border_color
                    .mix(self.border_color_selected, max(self.hover, self.selected))
                    .mix(self.border_color_focus, self.focus)
                let in_border = clamp(0.5 + (outside + border_size) * pixels, 0.0, 1.0)
                let color = mix(self.color, border_color, in_border)
                return vec4(color.rgb, 1.0) * clamp(0.5 - outside * pixels, 0.0, 1.0)
            }
        }
        draw_bubble: DrawSpeechBubble {}
        draw_avatar: mod.draw.DrawColor {
            pixel: fn() {
                let from_center = length(self.pos - vec2(0.5, 0.5)) * self.rect_size.x
                let outside = from_center - self.rect_size.x * 0.5
                return vec4(self.color.rgb, 1.0) * clamp(0.5 - outside * self.draw_pass.dpi_factor, 0.0, 1.0)
            }
        }
        // All fonts in a preview are 2 points larger than in the timeline, to be easier to read when they're scaled down.
        draw_initial +: {
            text_style: TITLE_TEXT { font_size: 15 }
            color: (COLOR_TEXT_ON_ACCENT)
        }
        draw_name +: {
            text_style: USERNAME_TEXT_STYLE { font_size: 13 }
            color: (USERNAME_TEXT_COLOR)
        }
        draw_message +: {
            text_style: MESSAGE_TEXT_STYLE { font_size: 13 }
            color: (MESSAGE_TEXT_COLOR)
        }
        draw_label +: {
            text_style: SETTINGS_REGULAR_TEXT_STYLE { font_size: 10 }
            color: (MESSAGE_TEXT_COLOR)
            shrink_to_fit: true
        }
        draw_selected_label +: {
            text_style: SETTINGS_BOLD_TEXT_STYLE { font_size: 10 }
            color: (COLOR_TEXT_PURPLE)
            shrink_to_fit: true
        }
    }
}

/// The actions emitted by a [`TimelineLayoutPicker`].
#[derive(Clone, Debug, Default)]
enum TimelineLayoutPickerAction {
    /// The user selected this layout.
    Changed(TimelineLayout),
    #[default]
    None,
}

/// A row of small previews of the timeline, one for each layout, of which one is selected.
#[derive(Script, ScriptHook, Widget)]
pub struct TimelineLayoutPicker {
    #[uid] uid: WidgetUid,
    #[source] source: ScriptObjectRef,
    #[walk] walk: Walk,
    #[redraw] #[live] draw_preview: DrawQuad,
    #[live] draw_bubble: DrawSpeechBubble,
    #[live] draw_avatar: DrawColor,
    #[live] draw_initial: DrawText,
    #[live] draw_name: DrawText,
    #[live] draw_message: DrawText,
    #[live] draw_label: DrawText,
    #[live] draw_selected_label: DrawText,

    #[live] avatar_color: Vec4f,
    #[live] avatar_color_own: Vec4f,
    #[live] bubble_color: Vec4f,
    #[live] bubble_color_own: Vec4f,

    #[rust] selected: TimelineLayout,
    /// The index of the choice that the mouse is over, or that's being pressed.
    #[rust] hovered: Option<usize>,
    /// How wide each preview is right now.
    #[rust] preview_width: f64,
    #[area] #[rust] area: Area,
}

impl Widget for TimelineLayoutPicker {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, _scope: &mut Scope) {
        if let Event::ClearHover = event {
            self.set_hovered(cx, None);
        }
        match event.hits(cx, self.area) {
            Hit::FingerHoverIn(fe) | Hit::FingerHoverOver(fe) => {
                let hovered = self.find_choice_at(fe.abs - fe.rect.pos);
                cx.set_cursor(if hovered.is_some() { MouseCursor::Hand } else { MouseCursor::Default });
                self.set_hovered(cx, hovered);
            }
            Hit::FingerHoverOut(_) => self.set_hovered(cx, None),
            Hit::FingerDown(fe) if fe.is_primary_hit() => {
                self.set_hovered(cx, self.find_choice_at(fe.abs - fe.rect.pos));
            }
            Hit::FingerUp(fe) if fe.is_primary_hit() => {
                let choice = self.find_choice_at(fe.abs - fe.rect.pos).filter(|_| fe.is_over);
                // Touch never gets a hover-out.
                self.set_hovered(cx, choice.filter(|_| fe.device.has_hovers()));
                // The press has to end on the choice it started on, and one that a scroll took over isn't over us.
                if let Some(choice) = choice.filter(|_| choice == self.find_choice_at(fe.abs_start - fe.rect.pos)) {
                    cx.set_key_focus(self.area);
                    self.pick(cx, choice);
                }
            }
            Hit::KeyDown(ke) => {
                let selected = self.selected_index();
                let last = CHOICES.len() - 1;
                match ke.key_code {
                    KeyCode::ArrowLeft => self.pick(cx, selected.saturating_sub(1)),
                    KeyCode::ArrowRight => self.pick(cx, (selected + 1).min(last)),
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
        // A label can be a bit wider than its preview.
        cx.begin_turtle(walk, Layout { clip_x: false, clip_y: false, ..Layout::default() });
        let origin = cx.turtle().origin();
        let total_spacing = PREVIEW_SPACING * (CHOICES.len() - 1) as f64;
        self.preview_width = ((cx.turtle().inner_width() - total_spacing) / CHOICES.len() as f64)
            .floor()
            .clamp(0.0, MAX_PREVIEW_WIDTH);
        let timeline_width = (self.preview_width - 2.0 * PREVIEW_PADDING).max(0.0);
        let scale = (timeline_width / TIMELINE_SIZE.x).min(MAX_SCALE);
        let preview_size = dvec2(self.preview_width, (TIMELINE_SIZE.y * scale).round());

        // Each label gets the room that it needs in bold, so nothing moves when another one is selected.
        // This leaves some space between two labels.
        let label_width = self.preview_width + PREVIEW_SPACING * 0.8;
        let widest_label = CHOICES.iter()
            .map(|(_, label)| text_size(cx, &self.draw_selected_label, label, None).x)
            .fold(0.0, f64::max);
        let fitting_scale = (label_width / widest_label).min(1.0);
        let (label_scale, wrap_width) = if fitting_scale >= MIN_LABEL_SCALE {
            (fitting_scale, None)
        } else {
            (1.0, Some(label_width))
        };
        let label_height = CHOICES.iter()
            .map(|(_, label)| text_size(cx, &self.draw_selected_label, label, wrap_width).y * label_scale)
            .fold(0.0, f64::max);

        // Tabbing to us shows where the key focus is, while a press already shows that.
        let is_focus_shown = cx.has_key_focus_from_user(self.area);
        for (index, (layout, label)) in CHOICES.into_iter().enumerate() {
            let is_selected = layout == self.selected;
            let left = index as f64 * (self.preview_width + PREVIEW_SPACING);
            let preview = Rect { pos: origin + dvec2(left, 0.0), size: preview_size };
            let as_f32 = |is_on: bool| if is_on { 1.0 } else { 0.0 };
            self.draw_preview.set_dyn_instance(cx, id!(hover), &[as_f32(self.hovered == Some(index))]);
            self.draw_preview.set_dyn_instance(cx, id!(selected), &[as_f32(is_selected)]);
            self.draw_preview.set_dyn_instance(cx, id!(focus), &[as_f32(is_selected && is_focus_shown)]);
            self.draw_preview.draw_abs(cx, preview);

            // The messages are in the middle of the preview, however tall they are.
            let range_start = cx.align_list_len();
            let messages_height = self.draw_messages(cx, layout, preview.pos + dvec2(PREVIEW_PADDING, 0.0), timeline_width, scale);
            let range = TurtleAlignRange { start: range_start, end: cx.align_list_len() };
            cx.shift_align_range(&range, dvec2(0.0, (preview.size.y - messages_height) / 2.0));

            let label_walk = Walk {
                abs_pos: Some(preview.pos + dvec2((self.preview_width - label_width) / 2.0, preview.size.y + LABEL_MARGIN_TOP)),
                width: Size::Fixed(label_width),
                ..Walk::fit()
            };
            let draw_label = if is_selected { &mut self.draw_selected_label } else { &mut self.draw_label };
            draw_label.font_scale = label_scale as f32;
            draw_label.draw_walk_with_wrap(cx, label_walk, Align { x: 0.5, y: 0.0 }, wrap_width.is_some(), label);
        }

        let width = CHOICES.len() as f64 * self.preview_width + total_spacing;
        cx.turtle_mut().set_used(width, preview_size.y + LABEL_MARGIN_TOP + label_height);
        cx.end_turtle_with_area(&mut self.area);
        cx.add_nav_stop(self.area, NavRole::TextInput, Inset::default());
        DrawStep::done()
    }
}

impl TimelineLayoutPicker {
    /// Draws a message from another user and the user's answers to it in the given layout,
    /// into a timeline of the given width at `origin`, and returns how tall they are.
    ///
    /// They look just like in the actual timeline, but smaller, so all sizes here are the timeline's own ones,
    /// except for the slightly larger fonts.
    fn draw_messages(&mut self, cx: &mut Cx2d, layout: TimelineLayout, origin: DVec2, width: f64, scale: f64) -> f64 {
        const MESSAGES: [(&str, &[&str]); 2] = [("Alice", &["Lunch?"]), ("You", &["Sure!", "At noon?"])];

        let has_bubbles = layout == TimelineLayout::SpeechBubbles;
        // How far the avatar and the text are from the sender's side of the timeline, how big the avatar is,
        // and the space before and beneath the name. In a bubble, only the name is beside the avatar.
        let (avatar_margin, text_margin, avatar_size, name_spacing) = if has_bubbles {
            (BUBBLE_MARGIN - AVATAR_OVERHANG, BUBBLE_MARGIN + TEXT_INSET.x, AVATAR_SIZE, dvec2(NAME_INSET - TEXT_INSET.x, GAP_AFTER_NAME))
        } else {
            (7.0, 54.0, 36.0, dvec2(0.0, 1.0))
        };
        let timeline_width = width / scale;
        let to_preview = |x: f64, y: f64| origin + dvec2(x, y) * scale;
        for draw_text in [&mut self.draw_name, &mut self.draw_message] {
            draw_text.font_scale = scale as f32;
        }
        let initial_scale = scale * avatar_size / 36.0;
        self.draw_initial.font_scale = initial_scale as f32;

        let mut y = 0.0;
        for (sender, texts) in MESSAGES {
            let is_own = sender == "You";
            let is_on_right = is_own && layout != TimelineLayout::AllOnLeft;
            // Mirrors something of the given width if it's on the right.
            let x_of = |x: f64, width: f64| if is_on_right { timeline_width - x - width } else { x };
            if y > 0.0 {
                y += if has_bubbles { GROUP_SPACING } else { USER_SPACING };
            }

            // The user's own bubbles have no avatar and no name.
            let shows_sender = !(has_bubbles && is_own);
            let mut name_size = DVec2::default();
            if shows_sender {
                let avatar = Rect {
                    pos: to_preview(x_of(avatar_margin, avatar_size), y),
                    size: dvec2(avatar_size, avatar_size) * scale,
                };
                self.draw_avatar.color = if is_own { self.avatar_color_own } else { self.avatar_color };
                self.draw_avatar.draw_abs(cx, avatar);
                let initial = &sender[..1];
                let initial_size = text_size(cx, &self.draw_initial, initial, None) * initial_scale;
                self.draw_initial.draw_abs(cx, avatar.pos + (avatar.size - initial_size) * 0.5, initial);
                name_size = text_size(cx, &self.draw_name, sender, None) + name_spacing;
                if has_bubbles {
                    y += AVATAR_OVERHANG;
                }
            }

            for (index, text) in texts.iter().enumerate() {
                let is_first = index == 0;
                let name_size = if is_first { name_size } else { DVec2::default() };
                let message_size = text_size(cx, &self.draw_message, text, None);
                let content_size = dvec2(message_size.x.max(name_size.x), name_size.y + message_size.y);
                if has_bubbles {
                    if !is_first {
                        y += JOINED_SPACING;
                    }
                    let tail_width = if is_own { TAIL_WIDTH } else { 0.0 };
                    let size = content_size + TEXT_INSET * 2.0 + dvec2(tail_width, 0.0);
                    let left = x_of(BUBBLE_MARGIN - tail_width, size.x);
                    self.draw_bubble.color = if is_own { self.bubble_color_own } else { self.bubble_color };
                    self.draw_bubble.set_shape(is_own, !is_first, index + 1 < texts.len(), scale);
                    self.draw_bubble.draw_abs(cx, Rect { pos: to_preview(left, y), size: size * scale });
                    y += TEXT_INSET.y;
                }

                if shows_sender && is_first {
                    self.draw_name.draw_abs(cx, to_preview(x_of(text_margin, name_size.x) + name_spacing.x, y), sender);
                }
                self.draw_message.draw_abs(cx, to_preview(x_of(text_margin, message_size.x), y + name_size.y), text);
                y += content_size.y + if has_bubbles { TEXT_INSET.y } else { 0.0 };
            }
        }
        y * scale
    }

    fn selected_index(&self) -> usize {
        CHOICES.iter().position(|(layout, _)| *layout == self.selected).unwrap_or_default()
    }

    /// Selects the choice that the user picked, if it isn't selected already.
    fn pick(&mut self, cx: &mut Cx, index: usize) {
        let layout = CHOICES[index].0;
        if self.selected != layout {
            self.selected = layout;
            self.redraw(cx);
            cx.widget_action(self.uid, TimelineLayoutPickerAction::Changed(layout));
        }
    }

    fn set_hovered(&mut self, cx: &mut Cx, hovered: Option<usize>) {
        if self.hovered != hovered {
            self.hovered = hovered;
            self.redraw(cx);
        }
    }

    /// Returns the choice at the given position within us, if any.
    fn find_choice_at(&self, position: DVec2) -> Option<usize> {
        let column_width = self.preview_width + PREVIEW_SPACING;
        let index = (position.x / column_width).floor();
        let is_in_choice = index >= 0.0 && position.x - index * column_width <= self.preview_width;
        (is_in_choice && (index as usize) < CHOICES.len()).then_some(index as usize)
    }
}

impl TimelineLayoutPickerRef {
    /// Selects the given layout without emitting an action.
    pub fn set_selected(&self, cx: &mut Cx, layout: TimelineLayout) {
        let Some(mut inner) = self.borrow_mut() else { return };
        if inner.selected != layout {
            inner.selected = layout;
            inner.redraw(cx);
        }
    }

    /// Returns the layout that the user just selected, if any.
    pub fn changed(&self, actions: &Actions) -> Option<TimelineLayout> {
        match actions.find_widget_action(self.widget_uid()).cast() {
            TimelineLayoutPickerAction::Changed(layout) => Some(layout),
            TimelineLayoutPickerAction::None => None,
        }
    }
}

/// Returns the size of the given text, without the scale that it's drawn at.
/// It's on one line if there's no `wrap_width`.
fn text_size(cx: &mut Cx, draw_text: &DrawText, text: &str, wrap_width: Option<f64>) -> DVec2 {
    let max_width = wrap_width.map(|width| width as f32);
    let size = draw_text.layout(cx, 0.0, 0.0, max_width, max_width.is_some(), Align::default(), text).size_in_lpxs;
    dvec2(size.width as f64, size.height as f64)
}
