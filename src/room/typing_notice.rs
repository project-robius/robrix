//! A notice at the bottom of a timeline that says who is typing.

use makepad_widgets::*;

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
        flow: Right
        align: Align{x: 0.5}
        padding: Inset{left: 12.0, top: 9.0, bottom: 6.5, right: 12.0}
        draw_bg +: {
            color: (COLOR_PRIMARY_DARKER) // the timeline's background
            opacity: 0.0
        }

        // Names that don't fit get cut off, such that there's always room for the rest.
        names_label := TypingText {
            width: Fit{max: "100% - 80px"}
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
#[derive(Script, ScriptHook, Widget, Animator)]
pub struct TypingNotice {
    #[source] source: ScriptObjectRef,
    #[deref] view: View,
    #[apply_default] animator: Animator,
    /// How far along we are in appearing, from 0.0 to 1.0.
    #[live] shown: f64,
    /// Whether we're animating out, after which we stop drawing.
    #[rust] is_hiding: bool,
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
        self.view.draw_walk(cx, scope, walk)
    }
}

impl TypingNotice {
    /// Shows or hides the typing notice based on whether there are any typing users.
    fn show_or_hide(&mut self, cx: &mut Cx, typing_users: &[String], animate: Animate) {
        let (names, is_typing) = match typing_users {
            [] => {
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
            [user] => (user.clone(), " is typing"),
            [user1, user2] => (format!("{user1} and {user2}"), " are typing"),
            [user1, user2, user3] => (format!("{user1}, {user2}, and {user3}"), " are typing"),
            [user1, user2, others @ ..] => (format!("{user1}, {user2}, and {} others", others.len()), " are typing"),
        };
        // Set the typing notice text and make its view visible.
        self.view.label(cx, ids!(names_label)).set_text(cx, &names);
        self.view.label(cx, ids!(typing_label)).set_text(cx, is_typing);
        self.view.set_visible(cx, true);
        self.is_hiding = false;
        // Fade in the typing notice view.
        self.animator_toggle(cx, true, animate, ids!(typing_notice_animator.show), ids!(typing_notice_animator.hide));
        self.update_opacity(cx);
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

    /// Returns how much our background hides what's beneath us right now, from 0.0 to 1.0.
    pub fn bg_opacity(&self) -> f64 {
        self.borrow().map_or(0.0, |inner| if inner.view.visible() { inner.bg_opacity() } else { 0.0 })
    }
}
