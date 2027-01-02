//! A notice at the bottom of a timeline that says who is typing.

use makepad_widgets::*;

use crate::{
    home::timeline_items::is_timeline_narrow, room::input_bar_glow::{INPUT_BAR_GLOW_HEIGHT, MIN_TIMELINE_HEIGHT_FOR_TEXT},
    shared::text_with_names::{TextWithNames, font_scale_to_fit}, utils::unwrapped_text_width,
};

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*


    mod.widgets.TYPING_NOTICE_ANIMATION_DURATION_SECS = 0.5

    let TypingText = Label {
        padding: 0
        draw_text +: {
            color: (TYPING_NOTICE_TEXT_COLOR),
            text_style: REGULAR_TEXT {font_size: 9}
            opacity: instance(0.0)
            // Unlike the text's color, this fades emoji too.
            pixel: fn() {
                return self.sample_text_pixel() * self.opacity
            }
        }
    }

    // This has the same glow as the room info strip at the bottom of the timeline, so it only seems to change the text:
    // first our background fades in on top of that, which hides its text, and then our own text fades in.
    mod.widgets.TypingNotice = set_type_default() do #(TypingNotice::register_widget(vm)) {
        ..mod.widgets.InputBarGlow

        visible: false
        // While the timeline is scrolled up, there are messages beneath us. So we also reach above the glow,
        // where they softly fade out instead of being cut off right above our text.
        height: #(2.0 * INPUT_BAR_GLOW_HEIGHT)
        margin: Inset{top: #(-2.0 * INPUT_BAR_GLOW_HEIGHT)}
        flow: Right
        align: Align{x: 0.5}
        padding: Inset{left: 12.0, top: #(INPUT_BAR_GLOW_HEIGHT + 13.0), bottom: 2.5, right: 12.0}
        draw_bg +: {
            color: (COLOR_PRIMARY_DARKER) // the timeline's background
            opacity: 0.0
        }

        // Names that don't fit get shortened, such that there's always room for the rest.
        // `fit_names()` sets how wide this can be.
        names_label := TypingText {
            width: Fit
            max_lines: 1
            text_overflow: Ellipsis
            text: "Someone"
        }
        typing_label := TypingText { text: " is typing" }

        bouncing_dots := BouncingDots {
            margin: Inset{top: 1.1, left: -1.0, right: -4.5}
            padding: 0.0,
            draw_bg +: {
                color: (TYPING_NOTICE_TEXT_COLOR)
                opacity: 0.0
            }
        }

        animator: Animator{
            typing_notice_animator: {
                default: @hide
                show: AnimatorState{
                    redraw: true,
                    from: { all: Forward { duration: (mod.widgets.TYPING_NOTICE_ANIMATION_DURATION_SECS) } }
                    apply: { shown: 1.0 }
                }
                hide: AnimatorState{
                    redraw: true,
                    from: { all: Forward { duration: (mod.widgets.TYPING_NOTICE_ANIMATION_DURATION_SECS) } }
                    apply: { shown: 0.0 }
                }
            }
        }
    }
}

/// A notice at the bottom of a timeline that says who is typing.
#[derive(Script, Widget, Animator)]
pub struct TypingNotice {
    #[source] source: ScriptObjectRef,
    #[deref] view: View,
    #[apply_default] animator: Animator,
    /// How far along we are in appearing, from 0.0 to 1.0.
    #[live] shown: f64,
    /// Whether we're animating out, after which we stop drawing.
    #[rust] is_hiding: bool,
    /// Who's typing.
    #[rust] names: TextWithNames,
    /// Says what they're doing, after their names.
    #[rust] typing_text: &'static str,
    /// The width that `names` was last fitted into, if it still is.
    #[rust] fitted_width: Option<f64>,
}

impl ScriptHook for TypingNotice {
    fn on_after_reload(&mut self, vm: &mut ScriptVm) {
        // A reload resets our child widgets, so without this, our text would stay invisible.
        self.fitted_width = None;
        vm.with_cx_mut(|cx| self.update_opacity(cx));
    }
}

impl Widget for TypingNotice {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        if self.animator_handle_event(cx, event).must_redraw() {
            self.update_opacity(cx);
            self.redraw(cx);
        }
        // Stop drawing once we've began animated out.
        if self.is_hiding && !self.animator.is_track_animating(id!(typing_notice_animator)) {
            self.is_hiding = false;
            self.view.set_visible(cx, false);
        }
        self.view.handle_event(cx, event, scope);
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        let timeline_size = cx.turtle().rect().size;
        if timeline_size.y < MIN_TIMELINE_HEIGHT_FOR_TEXT {
            return DrawStep::done();
        }
        let is_narrow = is_timeline_narrow(cx);
        self.fit_names(cx, timeline_size.x, is_narrow);
        self.view.draw_walk(cx, scope, walk)
    }
}

impl TypingNotice {
    /// Shows or hides the typing notice based on whether there are any typing users.
    fn show_or_hide(&mut self, cx: &mut Cx, typing_users: &[String], animate: Animate) {
        if typing_users.is_empty() {
            // Fade out the typing notice view.
            self.animator_toggle(cx, false, animate, ids!(typing_notice_animator.show), ids!(typing_notice_animator.hide));
            self.update_opacity(cx);
            match animate {
                Animate::Yes => self.is_hiding = true,
                Animate::No => self.view.set_visible(cx, false),
            }
            self.redraw(cx);
            return;
        }
        // We name up to three people, or two and how many others there are.
        let num_named = if typing_users.len() <= 3 { typing_users.len() } else { 2 };
        let mut names: Vec<TextWithNames> = typing_users[..num_named].iter().map(|user| TextWithNames::name(user.as_str())).collect();
        if typing_users.len() > num_named {
            names.push(format!("{} others", typing_users.len() - num_named).into());
        }
        // The names are only set once we know how much room there is for them, right before we're drawn.
        self.names = TextWithNames::join_with_and(names);
        self.typing_text = if typing_users.len() == 1 { " is typing" } else { " are typing" };
        self.fitted_width = None;
        self.view.label(cx, ids!(typing_label)).set_text(cx, self.typing_text);
        self.view.set_visible(cx, true);
        self.redraw(cx);
        self.is_hiding = false;
        // Fade in the typing notice view.
        self.animator_toggle(cx, true, animate, ids!(typing_notice_animator.show), ids!(typing_notice_animator.hide));
        self.update_opacity(cx);
    }

    /// Fits the names of who's typing into our `width`, shortening them evenly if needed, such that the rest of us fits too.
    fn fit_names(&mut self, cx: &mut Cx, width: f64, is_narrow: bool) {
        if self.fitted_width == Some(width) { return }
        let dots_width = self.view.view(cx, ids!(bouncing_dots)).borrow().map_or(0.0, |dots| {
            let Size::Fixed(width) = dots.walk.width else { return 0.0 };
            width + dots.walk.margin.left + dots.walk.margin.right
        });
        let padding = self.view.layout.padding;
        let max_text_width = width - padding.left - padding.right - dots_width;
        let names_label = self.view.label(cx, ids!(names_label));
        let typing_label = self.view.label(cx, ids!(typing_label));
        let Some(names) = names_label.borrow_mut().map(|mut label| {
            label.draw_text.font_scale = 1.0;
            let full_width = unwrapped_text_width(cx, &label.draw_text, &format!("{}{}", self.names, self.typing_text));
            label.draw_text.font_scale = font_scale_to_fit(full_width, max_text_width, is_narrow);
            if let Some(mut typing_label) = typing_label.borrow_mut() {
                typing_label.draw_text.font_scale = label.draw_text.font_scale;
            }
            let max_width = (max_text_width - unwrapped_text_width(cx, &label.draw_text, self.typing_text)).max(0.0);
            label.walk.width = Size::Fit { min: None, max: Some(FitBound::Abs(max_width)) };
            self.names.fit(cx, &label.draw_text, max_width)
        }) else { return };
        names_label.set_text(cx, &names);
        self.fitted_width = Some(width);
    }

    fn bg_opacity(&self) -> f64 {
        (self.shown * 2.0).min(1.0)
    }

    /// Fades our background in during the first half of appearing, and our text during the second half.
    fn update_opacity(&mut self, cx: &mut Cx) {
        let bg_opacity = self.bg_opacity();
        let text_opacity = (self.shown * 2.0 - 1.0).max(0.0);
        self.view.draw_bg.set_dyn_instance(cx, id!(opacity), &[bg_opacity as f32]);
        for id in [id!(names_label), id!(typing_label)] {
            let mut label = self.view.label(cx, &[id]);
            script_apply_eval!(cx, label, {
                draw_text +: { opacity: #(text_opacity) }
            });
        }
        let mut dots = self.view.view(cx, ids!(bouncing_dots));
        script_apply_eval!(cx, dots, {
            draw_bg +: { opacity: #(text_opacity) }
        });
    }
}

impl TypingNoticeRef {
    /// Shows or hides the typing notice based on whether there are any typing users.
    pub fn show_or_hide(&self, cx: &mut Cx, typing_users: &[String], animate: Animate) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.show_or_hide(cx, typing_users, animate);
        }
    }

    /// Sets how far the messages in the timeline reach down into the glow beneath us, from 0.0 to 1.0,
    /// even if we've already been drawn.
    ///
    /// The further they do, the further above the glow they start to fade out.
    /// So if the timeline is at its end, we don't cover any of the latest message, which is right above the glow then.
    pub fn set_overlap(&self, cx: &mut Cx, overlap: f64) {
        let Some(mut inner) = self.borrow_mut() else { return };
        let draw_bg = &mut inner.view.draw_bg;
        draw_bg.set_dyn_instance(cx, id!(fade), &[overlap as f32]);
        draw_bg.draw_vars.update_instance_area_value(cx, &[id!(fade)]);
    }

    /// Returns how much our background hides what's beneath us right now, from 0.0 to 1.0.
    pub fn bg_opacity(&self) -> f64 {
        self.borrow().map_or(0.0, |inner| if inner.view.visible() { inner.bg_opacity() } else { 0.0 })
    }
}
