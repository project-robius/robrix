//! Widgets that represent a preview of a message that was (or is being) replied to.
//!
//! * `ReplyPreviewContent` is the main reply content: the avatar, username, and message body.
//! * `CollapsiblePreview` is a wrapper around that to limits tall reply previews
//!   to a fixed height with a fade-out effect at the bottom.
//! * `RepliedToMessage` are collapsible reply previews in the timeline.
//! * `ReplyingPreview` is a non-collapsible reply preview in the RoomInputBar.

use makepad_widgets::*;

use crate::{shared::{html_or_plaintext::{HtmlOrPlaintextRef, HtmlOrPlaintextWidgetExt}, username_label::{UsernameLabelRef, UsernameLabelWidgetExt}}, utils};

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*


    // The sender of a replied-to message: their avatar and name.
    mod.widgets.ReplyPreviewSender = View {
        width: Fill
        height: Fit
        flow: Right
        align: Align{y: 0.5}

        reply_preview_avatar := Avatar {
            width: 19.,
            height: 19.,
            text_view +: {
                text +: {
                    draw_text +: {
                        text_style: theme.font_regular { font_size: 6.0 }
                    }
                }
            }
        }

        reply_preview_username := UsernameLabel {
            margin: Inset{ left: 8.0, top: 5.0, right: 3.0, bottom: 3.0 }
            draw_text +: {
                text_style: USERNAME_TEXT_STYLE { font_size: 10 },
            }
            text: "<Username not available>"
        }
    }

    // We render the reply preview content into a CachedView (an off-screen texture)
    // so that we can apply a fade-to-transparent effect towards the bottom.
    mod.widgets.ReplyPreviewContent = CachedView {
        width: Fill
        height: Fit
        flow: Down
        padding: Inset{left: 16.0, bottom: #(REPLY_PREVIEW_BODY_BOTTOM_PADDING), top: 2.0, right: 11.0}
        cursor: MouseCursor.Hand,
        draw_bg +: {
            fade_start: uniform(1.0)
            fade_end: uniform(1.0)
            fade_enabled: uniform(0.0)
            pixel: fn() {
                let c = self.image.sample(self.pos * self.scale + self.shift)
                let t = clamp((self.pos.y - self.fade_start) / max(self.fade_end - self.fade_start, 0.0001), 0.0, 1.0)
                let f = 1.0 - t * t * (3.0 - 2.0 * t)
                return c * mix(1.0, f, self.fade_enabled)
            }
        }

        reply_preview_sender := mod.widgets.ReplyPreviewSender {
            margin: Inset{ bottom: 10.0, top: 0.0, right: 5.0 }
        }

        reply_preview_body := HtmlOrPlaintext {
            margin: Inset{left: 1.5}
            html_view +: {
                html +: {
                    // A compact preview keeps its paragraphs close together.
                    paragraph_margin: Inset{ top: 0.33, bottom: 0.33 }
                    font_size: (MESSAGE_REPLY_PREVIEW_FONT_SIZE)
                    text_style_normal +: { font_size: (MESSAGE_REPLY_PREVIEW_FONT_SIZE) }
                    text_style_italic +: { font_size: (MESSAGE_REPLY_PREVIEW_FONT_SIZE) }
                    text_style_bold +: { font_size: (MESSAGE_REPLY_PREVIEW_FONT_SIZE) }
                    text_style_bold_italic +: { font_size: (MESSAGE_REPLY_PREVIEW_FONT_SIZE) }
                    text_style_fixed +: { font_size: (MESSAGE_REPLY_PREVIEW_FONT_SIZE) }
                    a +: {
                        matrix_link_view +: {
                            matrix_link +: {
                                pill_bg +: {
                                    draw_bg +: { border_radius: 5.0 }
                                }
                            }
                        }
                    }
                }
            }
            plaintext_view +: {
                pt_label +: {
                    draw_text +: {
                        text_style: MESSAGE_TEXT_STYLE { font_size: (MESSAGE_REPLY_PREVIEW_FONT_SIZE) },
                    }
                }
            }
        }
    }

    // Wraps a reply preview in a collapsible view.
    mod.widgets.CollapsiblePreview = set_type_default() do #(CollapsiblePreview::register_widget(vm)) {
        visible: false
        width: Fill
        height: Fit
        flow: Down

        preview_content := mod.widgets.ReplyPreviewContent { }

        // A vertical bar drawn along the left of a reply preview, which arcs over to point at the avatar.
        // On the right side, it's a mirror image of that.
        reply_left_bar := View {
            visible: false
            show_bg: true
            draw_bg +: {
                bar_color: instance((COLOR_REPLY_PREVIEW_BAR))
                bar_width: uniform(#(REPLY_PREVIEW_BAR_WIDTH))
                arc_radius: instance(8.0)
                is_on_right: instance(0.0)
                pixel: fn() {
                    let x = mix(self.pos.x, 1.0 - self.pos.x, self.is_on_right)
                    let sdf = Sdf2d.viewport(vec2(x, self.pos.y) * self.rect_size)
                    let half = self.bar_width * 0.5
                    let corner = half + self.arc_radius
                    sdf.move_to(half, self.rect_size.y)
                    sdf.line_to(half, corner)
                    sdf.arc_to(corner, corner, self.arc_radius, 180.0 * TORAD, 270.0 * TORAD)
                    sdf.line_to(self.rect_size.x, half)
                    // stroke() blurs its edges inward, which thins the bar, so we pad it by half that blur.
                    return sdf.stroke(self.bar_color, half + 0.5 / sdf.aa)
                }
            }
        }

        reply_expand_button := mod.widgets.ShowMoreLessButton {
            draw_icon +: { svg: (ICON_TRIANGLE_DOWN) }
            draw_text.max_lines: 1
            text: "Show more…"
        }

        reply_collapse_button := mod.widgets.ShowMoreLessButton {
            draw_icon +: { svg: (ICON_TRIANGLE_UP) }
            draw_text.max_lines: 1
            text: "Show less"
        }
    }

    // A reply preview shown in the timeline/RoomScreen.
    mod.widgets.RepliedToMessage = mod.widgets.CollapsiblePreview {
        expandable: true
        show_left_bar: true
        padding: Inset{top: 0, right: 12, bottom: 0, left: 12}
        preview_content +: { reply_preview_body +: { limits_line_width: true } }
    }

    // A reply preview shown in the RoomInputBar above the message text input,
    // which is only collapsed and cannot be expanded.
    mod.widgets.ReplyingPreview = View {
        visible: false
        width: Fill
        height: Fit
        flow: Down
        padding: Inset{ left: 9, right: 9 }
        max_side_padding: "2.9vw"

        // Displays a "Replying to" label, the sender, and a cancel button
        // above the preview of the message being replied to.
        View {
            width: Fill
            height: Fit
            flow: Right
            align: Align{y: 0.5}
            padding: Inset{left: 14, right: 6, top: 10, bottom: 0}
            max_side_padding: "4.4vw"

            // The sender moves to the next line only if they don't fit beside "Replying to:".
            View {
                width: Fill
                height: Fit
                flow: Flow.Right { wrap: true, row_align: RowAlign.Baseline }
                spacing: 8
                wrap_spacing: 4

                Label {
                    width: Fit{max: "100%"},
                    // Start at the row's left edge, like a sender who wrapped to the next line.
                    padding: 0
                    draw_text +: {
                        text_style: REGULAR_TEXT {},
                        color: (COLOR_TEXT_MUTED),
                        shrink_to_fit: true
                    }
                    text: "Replying to:"
                }

                // The avatar and name stay together, so they wrap to the next line as one.
                replying_to_sender := mod.widgets.ReplyPreviewSender {
                    width: Fit
                    reply_preview_username +: {
                        width: Fit{max: FitBound.Rel{base: Base.Line, factor: 1.0}}
                        margin: Inset{ left: 4.0 }
                    }
                }
            }

            cancel_reply_button := RobrixNegativeIconButton {
                width: Fit,
                height: Fit,
                padding: 13,
                spacing: 0,
                margin: Inset{left: 5, right: 0},
                draw_bg.border_radius: 4.0
                draw_icon.svg: (ICON_CLOSE)
                icon_walk: Walk{width: 16, height: 16, margin: 0}
            }
        }

        reply_preview_content := mod.widgets.CollapsiblePreview {
            visible: true
            expandable: false
            // The sender is shown beside "Replying to:" instead.
            preview_content +: { reply_preview_sender +: { visible: false } }
        }

        bottom_line := LineH {
            margin: Inset{top: 4, left: 5, right: 5}
        }
    }
}

/// If a reply preview exceeds this height, it will be dranw in a collapsed wrapper.
const REPLY_PREVIEW_FULL_SHOW_THRESHOLD: f64 = 158.0;

/// The space above the "Show more"/"Show less" button.
const REPLY_PREVIEW_TOGGLE_BUTTON_GAP: f64 = 6.0;

/// The height of the "Show more"/"Show less" button.
const REPLY_PREVIEW_TOGGLE_BUTTON_HEIGHT: f64 = 24.0;

/// The height of a collapsed reply preview, which leaves room for its "Show more" button
/// so that it ends up exactly as tall as the tallest reply preview we show in full.
const REPLY_PREVIEW_COLLAPSED_HEIGHT: f64 = REPLY_PREVIEW_FULL_SHOW_THRESHOLD
    - REPLY_PREVIEW_TOGGLE_BUTTON_GAP
    - REPLY_PREVIEW_TOGGLE_BUTTON_HEIGHT;

/// The height of the fade effect at the bottom of a collapsed preview.
const REPLY_PREVIEW_FADE_HEIGHT: f64 = 50.0;

/// Max height of a reply preview's cachedview texture.
const REPLY_PREVIEW_TEXTURE_MAX_HEIGHT: f64 = 160.0;

/// Padding beneath the bottom of the reply preview's body.
const REPLY_PREVIEW_BODY_BOTTOM_PADDING: f64 = 5.0;

/// The width of the left bar alongside a reply preview.
const REPLY_PREVIEW_BAR_WIDTH: f64 = 2.0;

/// The space between the end of the left bar and the avatar it points to,
/// which matches the space between the avatar and the username.
const REPLY_PREVIEW_BAR_AVATAR_GAP: f64 = 9.0;

#[derive(Script, Widget)]
pub struct CollapsiblePreview {
    #[deref] view: View,
    #[walk] walk: Walk,
    #[redraw] #[area] #[rust] area: Area,
    #[layout] layout: Layout,
    /// Whether this collapsed preview can be expanded.
    #[live] expandable: bool,
    /// Whether to draw the vertical bar to the left of this in-timeline reply preview.
    #[live] show_left_bar: bool,
    /// How far the left bar extends below the bottom of this reply preview.
    #[live] left_bar_overhang: f64,
    /// How much of our parent's max height to leave for the views below us.
    #[rust] reserved_height_below: f64,
    #[rust] is_expanded: bool,
    /// Whether we're on the right side, see [`CollapsiblePreviewRef::set_on_right()`].
    #[rust] is_on_right: bool,
    /// How much room to leave to the left of this preview.
    #[rust] left_gutter: f64,
    /// The padding of the box that this preview is in, only while [`CollapsiblePreviewRef::draw_in_box()`] draws it.
    #[rust] box_padding: Option<Inset>,
    #[rust] collapsible: bool,
    #[rust] last_drawn_height: f64,
    #[rust] toggle_button_rect: Rect,
    #[rust] avatar_rect_in_content: Rect,
    #[rust] next_frame: NextFrame,
    /// The child widgets we use on every draw, looked up once.
    #[rust] child_refs: Option<ChildRefs>,
}

#[derive(Clone)]
struct ChildRefs {
    preview_content: ViewRef,
    reply_preview_sender: ViewRef,
    reply_preview_username: UsernameLabelRef,
    reply_preview_body: HtmlOrPlaintextRef,
    reply_preview_avatar: WidgetRef,
    reply_left_bar: WidgetRef,
    reply_expand_button: WidgetRef,
    reply_collapse_button: WidgetRef,
}

impl ScriptHook for CollapsiblePreview {
    fn on_after_reload(&mut self, _vm: &mut ScriptVm) {
        self.child_refs = None;
    }
}

impl Widget for CollapsiblePreview {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        // Redraw after a first-draw collapse mispredict (see draw_walk).
        if self.next_frame.is_event(event).is_some() {
            self.redraw(cx);
        }
        self.view.handle_event(cx, event, scope);
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, mut walk: Walk) -> DrawStep {
        walk.margin.left += self.left_gutter;
        let ChildRefs {
            preview_content,
            reply_preview_body,
            reply_preview_avatar,
            reply_left_bar: left_bar,
            reply_expand_button: expand_button,
            reply_collapse_button: collapse_button,
            ..
        } = self.child_refs(cx).clone();

        // If our parent has a max height, we also collapse to fit in what's left of it.
        let max_height = cx.current_turtle_max_height().map(|parent_max_height| {
            let parent = cx.turtle();
            parent_max_height - parent.used_height() - parent.padding().bottom
                - walk.margin.height() - self.reserved_height_below
        });
        let full_show_threshold = max_height.map_or(
            REPLY_PREVIEW_FULL_SHOW_THRESHOLD,
            |height| height.min(REPLY_PREVIEW_FULL_SHOW_THRESHOLD),
        );
        let collapsed_height = max_height.map_or(
            REPLY_PREVIEW_COLLAPSED_HEIGHT,
            |height| height.clamp(0.0, REPLY_PREVIEW_COLLAPSED_HEIGHT),
        );

        // We only use the off-screen cachedview for too-tall reply previews that should be collapsed,
        // as they need the fade effect. Normal small reply previews just draw directly.
        let predict_collapsed = self.last_drawn_height > full_show_threshold
            && !(self.expandable && self.is_expanded);
        if let Some(mut inner) = preview_content.borrow_mut() {
            let optimize = if predict_collapsed { ViewOptimize::Texture } else { ViewOptimize::None };
            inner.set_optimize(cx, optimize);
            inner.set_texture_max_height(Some(REPLY_PREVIEW_TEXTURE_MAX_HEIGHT));
        }

        cx.begin_turtle(
            walk,
            Layout { flow: Flow::Down, clip_x: false, clip_y: false, ..self.layout },
        );
        cx.begin_turtle(
            Walk { width: Size::fill(), height: Size::fit(), ..Walk::default() },
            Layout { flow: Flow::Down, clip_y: true, ..Layout::default() },
        );
        preview_content.draw_all(cx, scope);
        let content_rect = preview_content.area().rect(cx);
        let body_rect = reply_preview_body.area().rect(cx);
        let used = cx.turtle().used();
        // Obtain the true height of the reply body to determine if it needs to be collapsed.
        if body_rect.pos.y > content_rect.pos.y {
            self.last_drawn_height = body_rect.pos.y + body_rect.size.y
                + REPLY_PREVIEW_BODY_BOTTOM_PADDING - content_rect.pos.y;
        }
        self.collapsible = self.last_drawn_height > full_show_threshold;
        let collapsed = self.collapsible && !(self.expandable && self.is_expanded);

        // Only apply the fade effect if it was collapsed.
        if predict_collapsed {
            let (fade_start, fade_end, enabled) = if collapsed {
                // Bottom fade band of the collapsed window, as fractions of the texture height.
                // It's shorter for a preview collapsed to fit in less space, so the fade keeps its proportions.
                let fade_height = REPLY_PREVIEW_FADE_HEIGHT * collapsed_height / REPLY_PREVIEW_COLLAPSED_HEIGHT;
                (
                    ((collapsed_height - fade_height) / used.y) as f32,
                    (collapsed_height / used.y) as f32,
                    1.0,
                )
            } else {
                (1.0, 1.0, 0.0)
            };
            if let Some(mut inner) = preview_content.borrow_mut() {
                inner.draw_bg.set_uniform_on_area(cx, live_id!(fade_start), &[fade_start]);
                inner.draw_bg.set_uniform_on_area(cx, live_id!(fade_end), &[fade_end]);
                inner.draw_bg.set_uniform_on_area(cx, live_id!(fade_enabled), &[enabled]);
            }
        }
        if collapsed {
            cx.turtle_mut().set_used(used.x, collapsed_height);
        }
        let inner_rect = cx.end_turtle();
        // We only know the true height after it's first drawn, so use next frame
        // to cause another draw which will ensure a proper collapsed or expanded display.
        if collapsed != predict_collapsed {
            self.next_frame = cx.new_next_frame();
        }

        // The "Show more"/"Show less" button is drawn below the content,
        // with a left indent indented to align with the text.
        // On the right side, the right edges are aligned instead.
        self.toggle_button_rect = Rect::default();
        if self.collapsible && self.expandable {
            let (shown, hidden) = if self.is_expanded {
                (&collapse_button, &expand_button)
            } else {
                (&expand_button, &collapse_button)
            };
            hidden.set_visible(cx, false);
            shown.set_visible(cx, true);
            let (left, right, bottom, align_x) = if let Some(padding) = self.box_padding {
                (padding.left + reply_preview_body.walk(cx).margin.left, 0.0, padding.bottom, 0.0)
            } else if self.is_on_right {
                (0.0, inner_rect.pos.x + inner_rect.size.x - body_rect.pos.x - body_rect.size.x, 0.0, 1.0)
            } else {
                (body_rect.pos.x - inner_rect.pos.x, 0.0, 0.0, 0.0)
            };
            cx.begin_turtle(
                Walk { margin: Inset { left, right, top: REPLY_PREVIEW_TOGGLE_BUTTON_GAP, bottom }, ..Walk::fill_fit() },
                Layout { flow: Flow::right(), align: Align { x: align_x, y: 0.0 }, ..Layout::default() },
            );
            let button_walk = Walk {
                width: Size::Fit { min: None, max: Some(FitBound::Rel { base: Base::Parent, factor: 1.0 }) },
                height: Size::Fixed(REPLY_PREVIEW_TOGGLE_BUTTON_HEIGHT),
                ..Walk::default()
            };
            let _ = shown.draw_walk(cx, scope, button_walk);
            cx.end_turtle();
            self.toggle_button_rect = shown.area().rect(cx);
        } else {
            expand_button.set_visible(cx, false);
            collapse_button.set_visible(cx, false);
        }

        // Draw the left bar from the middle of the avatar to the bottom of the show more button.
        if self.show_left_bar {
            left_bar.set_visible(cx, true);
            // The avatar's rect can be stale for a frame, so we track where it sits within the content.
            let avatar_rect = reply_preview_avatar.area().rect(cx);
            if content_rect.contains(avatar_rect.center()) {
                self.avatar_rect_in_content = avatar_rect.translate(-content_rect.pos);
            }
            let avatar_rect = self.avatar_rect_in_content.translate(content_rect.pos);
            let bar_top = avatar_rect.center().y - REPLY_PREVIEW_BAR_WIDTH / 2.0;
            let (bar_left, bar_right) = if self.is_on_right {
                (
                    avatar_rect.pos.x + avatar_rect.size.x + REPLY_PREVIEW_BAR_AVATAR_GAP,
                    content_rect.pos.x + content_rect.size.x,
                )
            } else {
                (content_rect.pos.x, avatar_rect.pos.x - REPLY_PREVIEW_BAR_AVATAR_GAP)
            };
            let bar_bottom = if self.collapsible && self.expandable {
                self.toggle_button_rect.pos.y + self.toggle_button_rect.size.y
            } else {
                content_rect.pos.y + content_rect.size.y
            } + self.left_bar_overhang;
            let bar_walk = Walk {
                abs_pos: Some(dvec2(bar_left, bar_top)),
                width:   Size::Fixed((bar_right - bar_left).max(0.0)),
                height:  Size::Fixed((bar_bottom - bar_top).max(0.0)),
                ..Walk::default()
            };
            let _ = left_bar.draw_walk(cx, scope, bar_walk);
        } else {
            left_bar.set_visible(cx, false);
        }

        cx.end_turtle_with_area(&mut self.area);
        DrawStep::done()
    }
}

impl CollapsiblePreview {
    fn child_refs(&mut self, cx: &mut Cx) -> &ChildRefs {
        self.child_refs.get_or_insert_with(|| ChildRefs {
            preview_content: self.view.view(cx, ids!(preview_content)),
            reply_preview_sender: self.view.view(cx, ids!(preview_content.reply_preview_sender)),
            reply_preview_username: self.view.username_label(cx, ids!(preview_content.reply_preview_username)),
            reply_preview_body: self.view.html_or_plaintext(cx, ids!(preview_content.reply_preview_body)),
            reply_preview_avatar: self.view.widget(cx, ids!(preview_content.reply_preview_avatar)),
            reply_left_bar: self.view.widget(cx, ids!(reply_left_bar)),
            reply_expand_button: self.view.widget(cx, ids!(reply_expand_button)),
            reply_collapse_button: self.view.widget(cx, ids!(reply_collapse_button)),
        })
    }
}

impl CollapsiblePreviewRef {
    /// Draws this preview in a box of its own, e.g., in a speech bubble, instead of beside a bar that points at the sender.
    ///
    /// The box should have the given `padding`, and be at least as wide as what this returns.
    /// The sender's name is in the given `name_color`.
    pub fn draw_in_box(&self, cx: &mut Cx2d, scope: &mut Scope, padding: Inset, mut name_color: Vec4f) -> f64 {
        /// The space between the sender and the text of the message.
        const SENDER_MARGIN_BOTTOM: f64 = 2.0;

        let Some(mut inner) = self.borrow_mut() else { return 0.0 };
        let ChildRefs {
            preview_content,
            reply_preview_sender,
            reply_preview_username,
            reply_preview_body,
            reply_preview_avatar,
            ..
        } = inner.child_refs(cx).clone();

        // Our template is for how we're usually drawn, so we only change its spacing and color until we've been drawn.
        let mut swap_look = {
            let reply_preview_username = reply_preview_username.clone();
            let mut margin = Inset::default();
            let mut content_padding = padding;
            let mut sender_margin = Inset { bottom: SENDER_MARGIN_BOTTOM, ..Inset::default() };
            let mut layout_padding = Inset::default();
            let mut show_left_bar = false;
            let mut box_padding = Some(padding);
            move |inner: &mut CollapsiblePreview| {
                if let Some(mut content) = preview_content.borrow_mut() {
                    std::mem::swap(&mut content.walk.margin, &mut margin);
                    std::mem::swap(&mut content.layout.padding, &mut content_padding);
                }
                if let Some(mut sender) = reply_preview_sender.borrow_mut() {
                    std::mem::swap(&mut sender.walk.margin, &mut sender_margin);
                }
                if let Some(mut username) = reply_preview_username.borrow_mut() {
                    std::mem::swap(&mut username.draw_text.color, &mut name_color);
                }
                std::mem::swap(&mut inner.layout.padding, &mut layout_padding);
                std::mem::swap(&mut inner.show_left_bar, &mut show_left_bar);
                std::mem::swap(&mut inner.box_padding, &mut box_padding);
            }
        };
        swap_look(&mut inner);
        let text_width = reply_preview_body.draw_fitted(cx, |cx| inner.draw_walk_all(cx, scope, Walk::fill_fit()));
        swap_look(&mut inner);

        let avatar_rect = reply_preview_avatar.area().rect(cx);
        let name_rect = reply_preview_username.area().rect(cx);
        let sender_width = name_rect.pos.x + name_rect.size.x - avatar_rect.pos.x;
        let body_indent = reply_preview_body.walk(cx).margin.left;
        let button_width = inner.toggle_button_rect.size.x;
        padding.left + sender_width.max(body_indent + text_width.max(button_width)) + padding.right
    }

    /// Moves this preview to the right side, as a mirror image of its usual layout, or back to the left.
    pub fn set_on_right(&self, cx: &mut Cx, is_on_right: bool) {
        let Some(mut inner) = self.borrow_mut() else { return };
        if inner.is_on_right == is_on_right {
            return;
        }
        inner.is_on_right = is_on_right;
        let child_refs = inner.child_refs(cx);
        if let Some(mut content) = child_refs.preview_content.borrow_mut() {
            utils::mirror_inset(&mut content.walk.margin);
            utils::mirror_inset(&mut content.layout.padding);
        }
        if let Some(mut sender) = child_refs.reply_preview_sender.borrow_mut() {
            utils::mirror_inset(&mut sender.walk.margin);
            sender.children.reverse();
        }
        child_refs.reply_preview_username.set_on_right(is_on_right);
        child_refs.reply_preview_body.set_on_right(cx, is_on_right);
        if let Some(mut bar) = child_refs.reply_left_bar.borrow_mut::<View>() {
            bar.draw_bg.set_dyn_instance(cx, id!(is_on_right), &[if is_on_right { 1.0 } else { 0.0 }]);
        }
    }

    /// Swaps the space outside and inside of the left bar with the given `margin` and `padding`, but doesn't redraw anything.
    pub fn swap_indent(&self, cx: &mut Cx, margin: &mut f64, padding: &mut f64) {
        fn side(inset: &mut Inset, is_on_right: bool) -> &mut f64 {
            if is_on_right { &mut inset.right } else { &mut inset.left }
        }

        let Some(mut inner) = self.borrow_mut() else { return };
        let is_on_right = inner.is_on_right;
        if let Some(mut content) = inner.child_refs(cx).preview_content.borrow_mut() {
            std::mem::swap(side(&mut content.walk.margin, is_on_right), margin);
            std::mem::swap(side(&mut content.layout.padding, is_on_right), padding);
        }
    }

    /// Sets how much room to leave to the left of this preview, but doesn't redraw anything.
    pub fn set_left_gutter(&self, width: f64) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.left_gutter = width;
        }
    }

    /// Sets whether this preview should be expanded, but doesn't redraw anything.
    pub fn set_expanded(&self, is_expanded: bool) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.is_expanded = is_expanded;
        }
    }

    /// Sets how much of this preview's parent's max height to leave for the views below it.
    pub fn set_reserved_height_below(&self, height: f64) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.reserved_height_below = height;
        }
    }

    /// Clears the previously-calculated height of the reply preview.
    pub fn reset_measured_height(&self) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.last_drawn_height = 0.0;
        }
    }

    /// Whether the preview is currently collapsed.
    pub fn is_collapsed(&self) -> bool {
        self.borrow()
            .map(|inner| inner.collapsible && inner.expandable && !inner.is_expanded)
            .unwrap_or(false)
    }
}
