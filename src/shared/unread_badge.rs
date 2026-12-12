//! This module defines a badge that shows the count of unread mentions (in red)
//! or unread messages (in gray).

use makepad_widgets::*;


script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    mod.widgets.UnreadBadge = #(UnreadBadge::register_widget(vm)) {

        width: 27, height: 18,
        align: Align{ x: 0.5, y: 0.5 }
        flow: Overlay,
        // Let the badge's fade-out/glow effect render beyond its bounding rect
        clip_x: false,
        clip_y: false,
        badge_color_mentions: (COLOR_UNREAD_BADGE_MENTIONS)
        badge_color_marked: (COLOR_UNREAD_BADGE_MARKED)
        badge_color_messages: (COLOR_UNREAD_BADGE_MESSAGES)

        rounded_view := View {
            width: Fill,
            height: Fill,
            show_bg: true,
            clip_x: false,
            clip_y: false,

            draw_bg +: {
                badge_color: instance((COLOR_UNREAD_BADGE_MESSAGES)),
                border_radius: instance(4.0)
                // A larger border size results in a smaller oval
                border_size: instance(2.0)
                // For unread mention badges only, we fade through a lighter color to reduce aliasing effects
                // on lower-res screens, since red on purple looks blocky/pixellated otherwise.
                fade_color: instance((COLOR_UNREAD_BADGE_MENTIONS_FADE))
                fade_radius: uniform(5.0)
                // Controls the transition of the outer border. 
                // 0.0 is a crisp solid badge, 1.0 is a soft fading/dissolve transition.
                soft: instance(0.0)

                vertex: fn() {
                    let m = self.fade_radius
                    return self.clip_and_transform_vertex(
                        self.rect_pos - vec2(m),
                        self.rect_size + vec2(m * 2.0)
                    )
                }

                pixel: fn() {
                    let m = self.fade_radius
                    let rs3 = self.rect_size + vec2(m * 2.0)
                    let sdf = Sdf2d.viewport(self.pos * rs3)
                    let bw = self.rect_size.x - (self.border_size * 2.0)
                    let bh = self.rect_size.y - 2.0
                    let bx = m + self.border_size
                    let by = m + 1.0
                    let rad = max(1.0, self.border_radius)
                    sdf.box(bx, by, bw, bh, rad)
                    let dist = sdf.shape
                    // Note: this must NOT be named `half`, as that is a reserved
                    // type keyword in MSL and HLSL (shader compilation fails).
                    let half_bh = bh * 0.5
                    let aa = clamp(0.5 - dist, 0.0, 1.0)
                    let band_start = -half_bh * 0.45
                    let t = clamp((dist - band_start) / (m - band_start), 0.0, 1.0)
                    let s = t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
                    let warm = mix(self.badge_color.rgb, self.fade_color.rgb, s)
                    let dissolve = 1.0 - s
                    let color = mix(self.badge_color.rgb, warm, self.soft)
                    let alpha = mix(aa, dissolve, self.soft)
                    sdf.clear(vec4(color, alpha))
                    return sdf.result;
                }
            }
        }
        // Label that displays the unread message count
        label_count := Label {
            padding: 0,
            width: Fit,
            height: Fit,
            flow: Flow.Right { wrap: false },
            text: "",
            draw_text +: {
                color: (COLOR_TEXT_ON_ACCENT),
                text_style: theme.font_regular {font_size: 8.0},
            }
        }
    }
}


#[derive(Script, Widget)]
pub struct UnreadBadge {
    #[source] source: ScriptObjectRef,
    #[deref] view: View,
    #[live] badge_color_mentions: Vec4f,
    #[live] badge_color_marked: Vec4f,
    #[live] badge_color_messages: Vec4f,
    #[live] is_marked_unread: bool,
    #[live] unread_mentions: u64,
    #[live] unread_messages: u64,
    /// Whether there are unread messages, but we don't know how many.
    #[rust] has_unknown_count: bool,
    /// The above 4 values that were last drawn (to avoid re-applying their styling).
    #[rust] last_drawn: Option<(bool, u64, u64, bool)>,
}

impl ScriptHook for UnreadBadge {
    fn on_after_apply(&mut self, _vm: &mut ScriptVm, apply: &Apply, _scope: &mut Scope, _value: ScriptValue) {
        if apply.is_reload() {
            self.last_drawn = None;
        }
    }
}

impl Widget for UnreadBadge {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        self.view.handle_event(cx, event, scope);
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {

        /// Helper function to format the badge's rounded rectangle.
        ///
        /// The rounded rectangle needs to be wider for longer text.
        /// It also adds a plus sign at the end if the unread count is greater than 99. 
        fn format_border_and_truncation(count: u64) -> (f32, &'static str) {
            let (border_size, plus_sign) = if count > 99 {
                (0.0, "+")
            } else if count > 9 {
                (2.0, "")
            } else {
                (5.0, "")
            };
            (border_size, plus_sign)
        }

        // Styling and label depend only on these counts, so skip them when they haven't changed.
        let now = (self.is_marked_unread, self.unread_mentions, self.unread_messages, self.has_unknown_count);
        if self.last_drawn == Some(now) {
            return self.view.draw_walk(cx, scope, walk);
        }
        self.last_drawn = Some(now);

        // If there are unread mentions, show red badge and the number of unread mentions
        let style = if self.unread_mentions > 0 {
            let (border_size, plus_sign) = format_border_and_truncation(self.unread_mentions);
            self.label(cx, ids!(label_count))
                .set_text(cx, &format!("{}{plus_sign}", std::cmp::min(self.unread_mentions, 99)));
            // Solid red core fading out through a lighter warm color.
            Some((border_size, self.badge_color_mentions, 1.0))
        }
        // If there are no unread mentions but there are unread messages, show the number
        // of unread messages, in the marked-unread color if the room is also marked unread.
        else if self.unread_messages > 0 {
            let (border_size, plus_sign) = format_border_and_truncation(self.unread_messages);
            self.label(cx, ids!(label_count))
                .set_text(cx, &format!("{}{plus_sign}", std::cmp::min(self.unread_messages, 99)));
            let badge_color = if self.is_marked_unread { self.badge_color_marked } else { self.badge_color_messages };
            Some((border_size, badge_color, 0.0))
        }
        // If this room is only marked as unread, or there are unread messages but we don't know
        // how many, show the badge as a dot.
        else if self.is_marked_unread || self.has_unknown_count {
            self.label(cx, ids!(label_count)).set_text(cx, "");
            Some((6.0, self.badge_color_marked, 0.0)) // larger border size = smaller badge size
        }
        // If there are no unreads of any kind, hide the badge
        else {
            None
        };

        if let Some((border_size, badge_color, soft)) = style
            && let Some(mut rounded_view) = self.view(cx, ids!(rounded_view)).borrow_mut()
        {
            rounded_view.draw_bg.set_dyn_instance(cx, id!(border_size), &[border_size]);
            rounded_view.draw_bg.set_dyn_instance(cx, id!(badge_color), &[badge_color.x, badge_color.y, badge_color.z, badge_color.w]);
            rounded_view.draw_bg.set_dyn_instance(cx, id!(soft), &[soft]);
        }
        self.visible = style.is_some();

        self.view.draw_walk(cx, scope, walk)
    }
}

impl UnreadBadgeRef {
    /// Sets the unread mentions and messages counts without explicitly redrawing the badge.
    pub fn update_counts(&self, is_marked_unread: bool, num_unread_mentions: u64, num_unread_messages: u64) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.is_marked_unread = is_marked_unread;
            inner.unread_mentions = num_unread_mentions;
            inner.unread_messages = num_unread_messages;
            inner.has_unknown_count = false;
            inner.visible = is_marked_unread || num_unread_mentions > 0 || num_unread_messages > 0;
        }
    }

    /// Shows the badge as a dot without a count, for when there are unread messages
    /// but we don't know how many. This doesn't explicitly redraw the badge.
    pub fn show_unknown_count(&self) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.is_marked_unread = false;
            inner.unread_mentions = 0;
            inner.unread_messages = 0;
            inner.has_unknown_count = true;
            inner.visible = true;
        }
    }
}
