//! A `HtmlOrPlaintext` view can display either plaintext or rich HTML content.

use std::rc::Rc;

use makepad_widgets::{makepad_draw::text::layouter::LaidoutText, *};
use matrix_sdk::{ruma::{matrix_uri::MatrixId, RoomOrAliasId}, OwnedServerName};

use crate::{profile::user_profile_cache, room_preview_cache::{self, CachedRoomPreview}, settings::app_preferences::MaxTextWidth, sliding_sync::current_user_id, utils};

use super::{avatar::{AvatarState, AvatarWidgetExt}, inline_image::hide_inline_images, styles::set_view_bg_color};

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*


    // A pill-shaped widget that displays a Matrix link,
    // either a link to a user, a room, or a message in a room.
    //
    // The outer widget derefs to View (not RoundedView), so we nest a
    // RoundedView child to get the rounded background + border_radius shader.
    mod.widgets.MatrixLinkPill = #(MatrixLinkPill::register_widget(vm)) {
        width: Fit, height: Fit,
        cursor: MouseCursor.Hand,
        bg_color: (COLOR_LINK_PILL_BG)
        bg_color_mention: (COLOR_LINK_PILL_BG_MENTION)
        text_color: (COLOR_LINK_PILL_TEXT)

        pill_bg := RoundedView {
            width: Fit, height: Fit,
            flow: Right,
            align: Align{ y: 0.5 }
            padding: Inset{ left: 6, right: 4, bottom: -3, top: -3 }
            margin: Inset{ right: 1 }
            spacing: 1,

            show_bg: true,
            draw_bg +: {
                color: (COLOR_LINK_PILL_BG)
                border_radius: 6.0
            }

            avatar := Avatar {
                height: (MESSAGE_FONT_SIZE + 5), width: (MESSAGE_FONT_SIZE + 5),
                baseline: Baseline.None,
                // White bg so transparent avatar images are visible on the
                // pill's black background.
                img_view +: {
                    show_bg: true,
                    draw_bg +: { color: (COLOR_LINK_PILL_AVATAR_BG) }
                }
                text_view +: {
                    text +: {
                        draw_text +: {
                            text_style: TITLE_TEXT { font_size: (MESSAGE_FONT_SIZE - 2) }
                        }
                    }
                }
            }

            title := Label {
                flow: Flow.Right { wrap: false },
                width: Fit{max: FitBound.Rel{base: Base.Line, factor: 1.0}},
                max_lines: 1,
                text_overflow: Ellipsis,
                draw_text +: {
                    color: (COLOR_LINK_PILL_TEXT),
                    text_style: MESSAGE_TEXT_STYLE { font_size: (MESSAGE_FONT_SIZE), line_spacing: 1.0 },
                }
                text: "Unknown",
            }
        }
    }

    // A RobrixHtmlLink is either a regular Html link (default) or a Matrix link.
    // The Matrix link is a pill-shaped widget with an avatar and a title.
    mod.widgets.RobrixHtmlLink = #(RobrixHtmlLink::register_widget(vm)) {
        width: Fit, height: Fit,
        align: Align{ y: 0.5 },

        html_link := HtmlLink {
            color: (COLOR_LINK)
            hover_color: (COLOR_LINK_HOVER)
            pressed_color: (COLOR_LINK_PRESSED)
            // On a notification keyword's mark (see `mark_text_color` below).
            color_in_mark: (COLOR_KEYWORD_HIGHLIGHT_LINK)
            hover_color_in_mark: (COLOR_KEYWORD_HIGHLIGHT_LINK_HOVER)
            pressed_color_in_mark: (COLOR_KEYWORD_HIGHLIGHT_LINK_PRESSED)
            grab_key_focus: false,
            padding: Inset{left: 1.0, right: 1.5},
        }

        // The template for the pill, since only a Matrix link creates one.
        matrix_link_view: View {
            width: Fit, height: Fit,

            matrix_link := mod.widgets.MatrixLinkPill { }
        }
    }

    // This is an HTML subwidget used to handle `<font>` and `<span>` tags,
    // specifically: foreground text color, background color, and spoilers.
    mod.widgets.MatrixHtmlSpan = #(MatrixHtmlSpan::register_widget(vm)) {
        width: Fit, height: Fit,
        align: Align{x: 0., y: 0.}
        spoiler_reason_color: (COLOR_SPOILER_REASON_TEXT)
    }


    // A centralized widget where we define styles and custom elements for HTML
    // message content. This is a wrapper around Makepad's built-in `Html` widget.
    mod.widgets.MessageHtml = Html {
        padding: 0.0,
        width: Fill, height: Fit, // see comment in `HtmlOrPlaintext`
        // Don't cut off the box behind a spoiler or code, which is a bit taller than its text.
        clip_y: false,
        // Baseline rows put every walk's text baseline on one line per visual row, pills included.
        flow: Flow.Right{wrap: true, row_align: RowAlign.Baseline},
        align: Align{ y: 0.5 }
        font_size: (MESSAGE_FONT_SIZE),
        font_color: (MESSAGE_TEXT_COLOR),
        draw_text +: { color: (MESSAGE_TEXT_COLOR) }
        text_style_normal: mod.widgets.MESSAGE_TEXT_STYLE {
            font_size: (MESSAGE_FONT_SIZE)
            line_spacing: (MESSAGE_TEXT_LINE_SPACING)
        }
        text_style_italic: theme.font_italic {
            font_size: (MESSAGE_FONT_SIZE)
            line_spacing: (MESSAGE_TEXT_LINE_SPACING)
        }
        text_style_bold: theme.font_bold {
            font_size: (MESSAGE_FONT_SIZE)
            line_spacing: (MESSAGE_TEXT_LINE_SPACING)
        }
        text_style_bold_italic: theme.font_bold_italic {
            font_size: (MESSAGE_FONT_SIZE)
            line_spacing: (MESSAGE_TEXT_LINE_SPACING)
        }
        text_style_fixed: theme.font_code {
            font_size: (MESSAGE_FONT_SIZE)
            line_spacing: (MESSAGE_TEXT_LINE_SPACING)
        }
        draw_block +: {
            line_color: (MESSAGE_TEXT_COLOR)
            sep_color: (MESSAGE_TEXT_COLOR)
            // #EDEDED atop white, but translucent so it also stands out on a hovered or highlighted message.
            code_color: (COLOR_MESSAGE_CODE_BG)
            quote_bg_color: (COLOR_MESSAGE_QUOTE_BG)
            quote_fg_color: (MESSAGE_TEXT_COLOR)
            table_header_bg_color: (COLOR_MESSAGE_TABLE_HEADER_BG)
            table_border_color: (COLOR_MESSAGE_TABLE_BORDER)
            // The mark behind a notification keyword (see `mark_padding` below).
            mark_color: (COLOR_KEYWORD_HIGHLIGHT)
            mark_radius: 2.0
        }

        // Specific all the parts of these sizes/flows/layouts, since they get reset to default upon a reload apply.
        // A box like a quote or a code block can be wider than its own text (see `draw_html_fitted()`), so it isn't clipped to that.
        quote_layout: Layout{ flow: Flow.Right{wrap: true, row_align: RowAlign.Baseline}, spacing: 0, padding: Inset{left: 15, top: 10.0, bottom: 10.0}, clip_x: false }
        quote_walk: Walk{ width: Fill, height: Fit, margin: Inset{ top: 5, bottom: 5, left: 0 } }

        sep_walk: Walk{ width: Fill, height: 4.0, margin: Inset{ top: 10, bottom: 10 } }

        list_item_layout: Layout{ flow: Flow.Right{wrap: true, row_align: RowAlign.Baseline}, padding: Inset{left: 5.0, top: 1.0, bottom: 1.0}, clip_x: false, clip_y: false }
        list_item_marker_pad: 8.0
        list_item_walk: Walk{ width: Fill, height: Fit, margin: Inset{ left: 0, right: 0, top: 7, bottom: 7 } }
        table_walk: Walk{ width: Fill, height: Fit }
        table_layout: Layout{ flow: Flow.Down }
        table_row_walk: Walk{ width: Fill, height: Fit }
        table_row_layout: Layout{ flow: Flow.Right{row_align: RowAlign.Center} }
        table_cell_layout: Layout{ flow: Flow.Right{wrap: true, row_align: RowAlign.Baseline}, padding: Inset{left: 6, right: 6, top: 4, bottom: 4} }
        code_layout: Layout{ flow: Flow.Right{wrap: true, row_align: RowAlign.Baseline}, padding: Inset{top: 15.0, bottom: 15.0, left: 15, right: 5 }, clip_x: false }
        code_walk: Walk{ width: Fill, height: Fit, margin: Inset{ top: 10, bottom: 10, left: 0, right: 0 } }

        heading_margin: Inset{ top: 1.0, bottom: 0.1 }
        paragraph_margin: Inset{ top: 1.8, bottom: 1.8 }

        inline_code_padding: Inset{top: 2.5, bottom: 1.5, left: 5, right: 5 }
        inline_code_margin: Inset{ left: 0, right: 0, bottom: 2, top: 2 }
        fixed_font_size_scale: 0.9 // 90% of the normal font size (slightly smaller)

        // A `<mark>` is a notification keyword, marked as if with a highlighter (see `keyword_highlights`).
        // The mark spans its text's full height and no more, so a line with a keyword is no taller than others.
        mark_padding: Inset{ left: 4.5, right: 4.5, top: 0, bottom: 0 }
        // Marked text with a color of its own, like a link, keeps it.
        mark_text_color: (COLOR_KEYWORD_HIGHLIGHT_TEXT)

        font := mod.widgets.MatrixHtmlSpan { }
        span := mod.widgets.MatrixHtmlSpan { }
        a := mod.widgets.RobrixHtmlLink { }
        img := mod.widgets.InlineImage { }

        body: "[<i>HTML message placeholder</i>]",
    }

    // A view container that displays either plaintext (a simple `Label`)
    // or rich HTML content (an instance of `MessageHtml`).
    //
    // Key Usage Notes:
    // * Labels need their width to be Fill *and* all of their parent views
    //   also need to have their width set to Fill. Otherwise, the label
    //   won't wrap text properly.
    // * They also need their height to be Fit along with all of their parent views,
    //   otherwise their total height will be zero (when a Fit is inside of a Fill),
    //   resulting in nothing being displayed.
    mod.widgets.HtmlOrPlaintext = #(HtmlOrPlaintext::register_widget(vm)) {
        width: Fill, height: Fit, // see above comment
        flow: Overlay
        clip_y: false // see `html_view` below

        plaintext_view := View {
            visible: true,
            width: Fill, height: Fit, // see above comment
            pt_label := Label {
                width: Fill, height: Fit, // see above comment
                flow: Flow.Right{wrap: true},
                padding: 0,
                draw_text +: {
                    // Keeps plaintext on the same baseline as Html, which doesn't ink-center its text.
                    ink_centered: false
                    color: (MESSAGE_TEXT_COLOR),
                    text_style: mod.widgets.MESSAGE_TEXT_STYLE { font_size: (MESSAGE_FONT_SIZE) },
                }
            }
        }

        html_view := View {
            visible: false,
            width: Fill, height: Fit, // see above comment
            // The box behind a spoiler or code sticks out of the text by its `inline_code_padding`.
            // This makes room for that above the first line and below the last one, without moving the text.
            margin: Inset{top: -2.5, bottom: -1.5}
            padding: Inset{top: 2.5, bottom: 1.5}
            html := mod.widgets.MessageHtml {}
        }
    }

    // A compact, two-line preview of a message, e.g., a room's latest message in the rooms list.
    mod.widgets.MessagePreview = View {
        width: Fill, height: Fit
        clip_y: false // see `html_view` in `HtmlOrPlaintext`
        latest_message := mod.widgets.HtmlOrPlaintext {
            html_view +: {
                html +: {
                    font_size: 9.3
                    max_lines: 2
                    text_overflow: Ellipsis
                    // A two-line preview keeps its paragraphs close together.
                    paragraph_margin: Inset{ top: 0.33, bottom: 0.33 }
                    text_style_normal +: { font_size: 9.3, line_spacing: 1.32 }
                    text_style_italic +: { font_size: 9.3, line_spacing: 1.32 }
                    text_style_bold +: { font_size: 9.3, line_spacing: 1.32 }
                    text_style_bold_italic +: { font_size: 9.3, line_spacing: 1.32 }
                    text_style_fixed +: { font_size: 9.3, line_spacing: 1.32 }
                    // Shrink the pill shape a bit for smaller text previews
                    a +: {
                        matrix_link_view +: {
                            matrix_link +: {
                                pill_bg +: {
                                    margin: 0
                                    padding: Inset{ left: 4.5, right: 3.0, bottom: -4.0, top: -4.0 }
                                    draw_bg +: { border_radius: 4.5 }
                                }
                            }
                        }
                    }
                }
            }
            plaintext_view +: {
                pt_label +: {
                    max_lines: 2
                    text_overflow: Ellipsis
                    draw_text +: {
                        text_style: theme.font_regular { font_size: 9.3, line_spacing: 1.32 },
                    }
                    text: "[No recent messages]"
                }
            }
        }
    }
}

#[derive(Debug, Clone, Default)]
pub enum RobrixHtmlLinkAction {
    ClickedMatrixLink {
        /// The URL of the link, which is only temporarily needed here
        /// because we don't fully handle MatrixId links directly in-app yet.
        url: String,
        matrix_id: MatrixId,
        via: Vec<OwnedServerName>,
        key_modifiers: KeyModifiers,
    },
    #[default]
    None,
}

/// A RobrixHtmlLink is either a regular `HtmlLink` (default) or a Matrix link.
///
/// Matrix links are displayed using the [`MatrixLinkPill`] widget.
#[derive(Script, Widget)]
struct RobrixHtmlLink {
    #[deref] view: View,

    /// The template for the pill of a Matrix link.
    #[live] matrix_link_view: ScriptObjectRef,
    /// The displayable text of the link.
    /// This should be set automatically by the Html widget
    /// when it parses and draws an Html `<a>` tag.
    #[live] pub text: ArcStringMut,
    /// The URL of the link.
    /// This is set by the `on_after_new_scoped()` hook below.
    #[live] pub url: String,

    // Matrix link details parsed from `url` one time (in `on_after_new_scoped`).
    #[rust] matrix_id: Option<MatrixId>,
    #[rust] via: Vec<OwnedServerName>,
    /// Whether the `Html` widget is drawing the text of this link, which has no `url`.
    #[rust] is_drawing_label: bool,
}

impl ScriptHook for RobrixHtmlLink {
    fn on_after_new_scoped(&mut self, vm: &mut ScriptVm, scope: &mut Scope) {
        if let Some(doc) = scope.props.get::<makepad_html::HtmlDoc>() {
            let mut walker = doc.new_walker_with_index(scope.index + 1);
            while let Some((lc, attr)) = walker.while_attr_lc() {
                match lc {
                    live_id!(href) => {
                        self.url = attr.into();
                        break;
                    }
                    _ => { }
                }
            }
        }

        (self.matrix_id, self.via) = utils::parse_matrix_link(&self.url)
            .map_or((None, Vec::new()), |(matrix_id, via)| (Some(matrix_id), via));
        self.create_pill(vm);
    }

    fn on_after_reload(&mut self, vm: &mut ScriptVm) {
        // A reload leaves the view with only the children from the DSL.
        self.create_pill(vm);
    }
}

impl Widget for RobrixHtmlLink {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        self.view.handle_event(cx, event, scope)
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        // A Matrix link renders as a pill; anything else as regular inline Html link.
        if self.matrix_id.is_some() {
            self.draw_matrix_pill(cx, scope, walk)
        } else if self.url.is_empty() {
            self.draw_plain_text(cx, scope)
        } else {
            self.draw_html_link(cx, scope, walk)
        }
    }

    fn text(&self) -> String {
        self.text.as_ref().to_string()
    }

    fn set_text(&mut self, cx: &mut Cx, v: &str) {
        self.text.as_mut_empty().push_str(v);
        self.redraw(cx);
    }
}

impl RobrixHtmlLink {
    /// Creates the pill if this is a Matrix link.
    ///
    /// Other links do without one, which makes them much faster to create and saves a lot of memory.
    fn create_pill(&mut self, vm: &mut ScriptVm) {
        if self.matrix_id.is_some() {
            let pill_view = WidgetRef::script_from_value(vm, self.matrix_link_view.as_object().into());
            self.view.children.retain(|(id, _)| *id != live_id!(matrix_link_view));
            self.view.children.push((live_id!(matrix_link_view), pill_view));
        }
    }

    /// Draws the Matrix link pill as an atomic inline block in its parent TextFlow.
    fn draw_matrix_pill(
        &mut self,
        cx: &mut Cx2d,
        scope: &mut Scope,
        walk: Walk,
    ) -> DrawStep {
        let text_flow = scope.data.get_mut::<TextFlow>().map(|tf| (tf.line_font_size(), tf.max_lines > 0));
        if let Some(matrix_id) = self.matrix_id.as_ref() {
            if let Some(mut pill) = self.matrix_link_pill(cx, ids!(matrix_link)).borrow_mut() {
                pill.populate_pill(cx, self.url.clone(), matrix_id, &self.via, self.text.as_ref());
                if let Some((line_pt, has_max_lines)) = text_flow {
                    pill.scale_to_line(cx, line_pt);
                    pill.set_max_title_width(cx, has_max_lines);
                }
            }
        }

        let matrix_link_view_ref = self.view(cx, ids!(matrix_link_view));
        let Some(mut matrix_link_view) = matrix_link_view_ref.borrow_mut() else {
            return DrawStep::done();
        };
        matrix_link_view.draw_walk(cx, scope, walk)
    }

    /// Draws the inner `HtmlLink` as inline wrapping text.
    ///
    /// We invoke `HtmlLink::draw_walk` directly rather than going through
    /// `self.view.draw_walk`. Going through the outer View would open a new
    /// turtle, which in turn would become the turtle that `tf.draw_text()`
    /// reads inside `HtmlLink::draw_walk` — that turtle has `width: Fit` and
    /// therefore no wrap bound, so the link text would refuse to break across
    /// lines. By calling `draw_walk` directly on the `HtmlLink`, the current
    /// turtle remains the parent Html widget's `TextFlow` turtle, which has
    /// the full message width and wraps correctly.
    fn draw_html_link(
        &mut self,
        cx: &mut Cx2d,
        scope: &mut Scope,
        walk: Walk,
    ) -> DrawStep {
        let mut html_link_ref = self.html_link(cx, ids!(html_link));
        html_link_ref.set_url(&self.url);
        html_link_ref.set_text(cx, self.text.as_ref());

        let Some(mut html_link) = html_link_ref.borrow_mut() else {
            return DrawStep::done();
        };
        html_link.draw_walk(cx, scope, walk)
    }

    /// Draws our text like the text around it, since a link without a `url` can't be opened.
    fn draw_plain_text(&mut self, cx: &mut Cx2d, scope: &mut Scope) -> DrawStep {
        let Some(tf) = scope.data.get_mut::<TextFlow>() else {
            return DrawStep::done();
        };
        // The `Html` widget draws our text if it's more than plain text, and then draws us again.
        if !self.is_drawing_label {
            self.is_drawing_label = true;
            tf.draw_label(cx, self.text.as_ref())?;
        }
        self.is_drawing_label = false;
        DrawStep::done()
    }
}

/// The colors of a pill and of the text on it.
#[derive(Clone, Copy, Debug)]
pub struct PillColors {
    pub background: Vec4f,
    pub text: Vec4f,
}

/// The colors that pills have instead of their usual ones, only while [`draw_with_pill_colors()`] is drawing.
#[derive(Default)]
struct PillColorsOverride(Option<PillColors>);

/// Calls `draw`, which draws all pills in the given colors instead of their usual ones, e.g., on a background
/// with a color of its own. Only pills that mention the user stay red.
///
/// Makepad's `Html` doesn't pass our scope on to the pills in it, so they look these colors up when they're drawn.
pub fn draw_with_pill_colors(cx: &mut Cx2d, colors: PillColors, draw: impl FnOnce(&mut Cx2d)) {
    cx.global::<PillColorsOverride>().0 = Some(colors);
    draw(cx);
    cx.global::<PillColorsOverride>().0 = None;
}

/// A pill-shaped widget that shows a Matrix link as an avatar and a title.
///
/// This can be a link to a user, a room, or an event in a room.
#[derive(Script, Widget)]
struct MatrixLinkPill {
    #[deref] view: View,

    #[live] bg_color: Vec4f,
    #[live] bg_color_mention: Vec4f,
    #[live] text_color: Vec4f,
    /// Whether this pill is part of an invite, so that the user can choose to hide its avatar.
    #[live] is_invite: bool,

    #[rust] matrix_id: Option<MatrixId>,
    #[rust] via: Vec<OwnedServerName>,
    #[rust] url: String,
    /// Whether this pill is still waiting for its user's profile or its room's preview to arrive.
    #[rust] is_waiting_for_data: bool,
    /// The DSL's sizes, which are the pill's shape for the base message font size.
    #[rust] base: Option<PillBase>,
    /// The line size the pill was last scaled to (0 until scaled, or after a reapply).
    #[rust] scaled_to: f32,
}

#[derive(Clone, Copy)]
struct PillBase {
    title_pt: f32,
    avatar: Option<f64>,
    avatar_text_pt: f32,
}

impl ScriptHook for MatrixLinkPill {
    // A reapply or reload puts the DSL sizes back (a reload may even change them),
    // so the next draw has to capture and scale them again.
    fn on_after_reload(&mut self, _vm: &mut ScriptVm) {
        self.base = None;
        self.scaled_to = 0.0;
    }
}

impl Widget for MatrixLinkPill {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        // Our avatar only gets actions, which tell it when its image has loaded.
        if let Event::Actions(_) = event {
            self.avatar(cx, ids!(avatar)).handle_event(cx, event, scope);
        }

        if matches!(event, Event::Signal)
            && self.is_waiting_for_data
            && !matches!(self.matrix_id, None | Some(MatrixId::User(_)))
        {
            self.redraw(cx);
        }

        // If this user's profile is now in the cache, redraw so we can pick up that new info.
        if let Event::Actions(actions) = event
            && self.is_waiting_for_data
            && let Some(MatrixId::User(user_id)) = self.matrix_id.as_ref()
            && actions.iter().any(|a| a.downcast_ref::<user_profile_cache::UserProfilesUpdated>().is_some_and(|u| u.user_ids.contains(user_id)))
        {
            self.redraw(cx);
        }

        // Handle hover (to set the cursor) and click in a single hit-test,
        // avoiding the overhead of event-propagation to all child widgets.
        match event.hits(cx, self.area()) {
            Hit::FingerHoverIn(_) | Hit::FingerHoverOver(_) => {
                if let Some(cursor) = self.cursor {
                    cx.set_cursor(cursor);
                }
            }
            Hit::FingerUp(fe) if fe.is_over && fe.is_primary_hit() && fe.was_tap() => {
                if let Some(matrix_id) = self.matrix_id.clone() {
                    cx.widget_action(
                        self.widget_uid(),
                        RobrixHtmlLinkAction::ClickedMatrixLink {
                            matrix_id,
                            via: self.via.clone(),
                            key_modifiers: fe.modifiers,
                            url: self.url.clone(),
                        }
                    );
                }
            }
            _ => (),
        }
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        self.view.draw_walk(cx, scope, walk)
    }

    fn set_text(&mut self, cx: &mut Cx, v: &str) {
        self.label(cx, ids!(title)).set_text(cx, v);
    }
}

impl MatrixLinkPill {
    /// Sizes the title, avatar and avatar initial for a text line of `line_pt` points,
    /// scaling the DSL's sizes (declared for the base message font size) proportionally.
    fn scale_to_line(&mut self, cx: &mut Cx, line_pt: f32) {
        if self.scaled_to == line_pt {
            return;
        }
        let title_ref = self.label(cx, ids!(title));
        let avatar_ref = self.avatar(cx, ids!(avatar));
        let avatar_text_ref = avatar_ref.label(cx, ids!(text_view.text));
        let Some(mut title) = title_ref.borrow_mut() else { return };
        let base = *self.base.get_or_insert_with(|| PillBase {
            title_pt: title.draw_text.text_style.font_size,
            avatar: avatar_ref.borrow().and_then(|a| match a.walk.height {
                Size::Fixed(h) => Some(h),
                _ => None,
            }),
            avatar_text_pt: avatar_text_ref.borrow().map_or(0.0, |t| t.draw_text.text_style.font_size),
        });
        self.scaled_to = line_pt;
        let scale = line_pt / base.title_pt;
        title.draw_text.text_style.font_size = line_pt;
        if let Some(avatar_size) = base.avatar
            && let Some(mut avatar) = avatar_ref.borrow_mut()
        {
            avatar.walk.width = Size::Fixed(avatar_size * scale as f64);
            avatar.walk.height = avatar.walk.width;
        }
        if let Some(mut avatar_text) = avatar_text_ref.borrow_mut() {
            avatar_text.draw_text.text_style.font_size = base.avatar_text_pt * scale;
        }
    }

    /// Lets the title take up a whole line, or a bit less in a text with a limited number of lines.
    fn set_max_title_width(&mut self, cx: &mut Cx, has_max_lines: bool) {
        // When such a text is cut off after a pill that takes up the whole last line, there's no room for the "…",
        // which then replaces the whole pill. This leaves enough room for it, even in a narrow rooms list.
        let factor = if has_max_lines { 0.88 } else { 1.0 };
        if let Some(mut title) = self.label(cx, ids!(title)).borrow_mut() {
            title.walk.width = Size::Fit { min: None, max: Some(FitBound::Rel { base: Base::Line, factor }) };
        }
    }

    /// Populates this pill's info based on the given Matrix ID and via servers.
    fn populate_pill(&mut self, cx: &mut Cx, url: String, matrix_id: &MatrixId, via: &[OwnedServerName], link_text: &str) {
        self.url = url;
        self.matrix_id = Some(matrix_id.clone());
        self.via = via.to_vec();
        self.avatar(cx, ids!(avatar)).set_is_invite(self.is_invite);

        let is_room_mention = link_text == "@room";
        let is_self_mention = matches!(matrix_id, MatrixId::User(uid) if current_user_id().is_some_and(|u| &u == uid));

        // Always set both colors, since this pill may have been drawn in another layout before,
        // or for a different link, e.g., before the message was edited.
        let usual_colors = PillColors { background: self.bg_color, text: self.text_color };
        let colors = if is_room_mention || is_self_mention {
            PillColors { background: self.bg_color_mention, ..usual_colors }
        } else {
            cx.global::<PillColorsOverride>().0.unwrap_or(usual_colors)
        };
        let pill_bg = self.view(cx, ids!(pill_bg));
        set_view_bg_color(cx, &pill_bg, colors.background);
        if let Some(mut title) = self.label(cx, ids!(title)).borrow_mut() {
            title.draw_text.color = colors.text;
        }

        // Handle a user ID link by querying the user profile cache.
        if let MatrixId::User(user_id) = matrix_id {
            let profile_pair = user_profile_cache::with_user_profile(
                cx,
                user_id.clone(),
                None,
                true,
                |profile, _| { (profile.displayable_name().to_owned(), profile.avatar_state.clone()) }
            );
            let (name, avatar_state) = profile_pair
                .unwrap_or_else(|| (user_id.to_string(), AvatarState::Unknown));
            self.set_text(cx, &name);
            self.avatar(cx, ids!(avatar)).show_user(cx, user_id, avatar_state.uri(), &name, None);
            self.is_waiting_for_data = matches!(avatar_state, AvatarState::Unknown);
            return;
        }

        // Handle a room ID, alias, or event link by querying the room preview cache.
        let room_or_alias_id: Option<&RoomOrAliasId> = match matrix_id {
            MatrixId::Room(room_id) => Some((&**room_id).into()),
            MatrixId::RoomAlias(alias) => Some((&**alias).into()),
            MatrixId::Event(room_or_alias, _) => Some(room_or_alias),
            _ => None,
        };
        if let Some(room_or_alias_id) = room_or_alias_id {
            if let CachedRoomPreview::Loaded(preview) =
                room_preview_cache::get_or_fetch_room_preview(cx, room_or_alias_id, via)
            {
                let resolved_name = preview.room_name_id.to_string();
                // For @room mentions, show "@room" as the title, not the room name.
                let display_name = if is_room_mention { "@room" } else { resolved_name.as_str() };
                if matches!(matrix_id, MatrixId::Event(..)) {
                    self.label(cx, ids!(title)).set_text(cx, &format!("{display_name} → 💬"));
                } else {
                    self.label(cx, ids!(title)).set_text(cx, display_name);
                }
                let mut room_avatar = preview.room_avatar.clone();
                if is_room_mention {
                    room_avatar.first_letter = "R".to_owned();
                }
                self.avatar(cx, ids!(avatar)).show_room(cx, &room_avatar, None);
                self.is_waiting_for_data = false;
                return;
            }
        }
        // While waiting for the async request to complete, show "@room" or the room ID/alias.
        let fallback_name = if is_room_mention {
            "@room"
        } else {
            match matrix_id {
                MatrixId::Room(room_id) => room_id.as_str(),
                MatrixId::RoomAlias(alias) => alias.as_str(),
                MatrixId::Event(room_or_alias, _) => room_or_alias.as_str(),
                _ => "",
            }
        };
        if matches!(matrix_id, MatrixId::Event(..)) {
            self.set_text(cx, &format!("{fallback_name} → 💬"));
        } else {
            self.set_text(cx, fallback_name);
        }
        self.avatar(cx, ids!(avatar)).show_text(cx, None, None, fallback_name);
        self.is_waiting_for_data = true;
    }
}


/// A widget used to display a single HTML `<span>` tag or a `<font>` tag.
#[derive(Script, Widget)]
struct MatrixHtmlSpan {
    #[uid] uid: WidgetUid,
    // TODO: this is unused; just here to invalidly satisfy the area provider.
    //       I'm not sure how to implement `fn area()` given that it has multiple area rects.
    #[redraw] #[area] area: Area,

    // TODO: remove these if they're unneeded
    #[walk] walk: Walk,
    #[layout] layout: Layout,

    /// Where we've drawn a spoiler, except for what handles clicks itself, like a link in it.
    #[rust] drawn_areas: SmallVec<[Area; 2]>,

    /// Whether to grab key focus when pressed.
    #[live(true)] grab_key_focus: bool,

    /// The text content within the `<span>` tag.
    #[live] text: ArcStringMut,
    /// The current display state of the spoiler.
    #[rust] spoiler: SpoilerDisplay,
    /// The color of the text used to print the spoiler reason before the hidden text.
    #[live] spoiler_reason_color: Vec4,
    /// The style and size of the spoiler reason, if it shouldn't look like the italic text around it.
    #[live] spoiler_reason_text_style: Option<TextStyle>,
    /// Foreground (text) color: the `data-mx-color` or `color` attributes.
    #[rust] fg_color: Option<Vec4>,
    /// Background color: the `data-mx-bg-color` attribute.
    #[rust] bg_color: Option<Vec4>,
    /// Whether our text is being drawn by the `Html` widget, since there's more in it than plain text.
    #[rust] is_drawing_label: bool,
    /// The color of inline code boxes from before we set it to our background color.
    #[rust] old_code_color: Vec4,
}

impl ScriptHook for MatrixHtmlSpan {
    // After an MatrixHtmlSpan instance has been instantiated, we must
    // populate its struct fields from the `<span>` or `<font>` tag's attributes.
    fn on_after_new_scoped(&mut self, _vm: &mut ScriptVm, scope: &mut Scope) {
        // The attributes we care about (we allow all attributes in both tags):
        // * in `<font>` tags: `color`
        // * in `<span>` tags: `data-mx-color`, `data-mx-bg-color`, `data-mx-spoiler`
        if let Some(doc) = scope.props.get::<makepad_html::HtmlDoc>() {
            let mut walker = doc.new_walker_with_index(scope.index + 1);
            while let Some((lc, attr)) = walker.while_attr_lc() {
                match lc {
                    id!(color)
                    | id!(data-mx-color) => self.fg_color = utils::vec4_from_hex_str(attr),
                    id!(data-mx-bg-color) => self.bg_color = utils::vec4_from_hex_str(attr),
                    id!(data-mx-spoiler) => self.spoiler = SpoilerDisplay::Hidden { reason: attr.into() },
                    _ => ()
                }
            }
        }
    }
}




/// The possible states that a spoiler can be in: hidden or revealed.
///
/// The enclosed `reason` string is an optional reason given for why
/// the text is hidden; if empty, then no reason was given.
#[derive(Default, Debug)]
enum SpoilerDisplay {
    /// There is no spoiler at all.
    #[default]
    None,
    /// The spoiler text is hidden, with an optional reason given.
    Hidden { reason: String },
    /// The spoiler text is revealed, with an optional reason given.
    Revealed { reason: String },
}
impl SpoilerDisplay {
    /// Toggles the spoiler's display state.
    fn toggle(&mut self) {
        match self {
            SpoilerDisplay::Hidden { reason } => {
                let s = std::mem::take(reason);
                *self = SpoilerDisplay::Revealed { reason: s };
            }
            SpoilerDisplay::Revealed { reason } => {
                let s = std::mem::take(reason);
                *self = SpoilerDisplay::Hidden { reason: s };
            }
            SpoilerDisplay::None => { }
        }
    }

    /// Returns `true` if this spoiler is not `None`, i.e., if it's `Hidden` or `Revealed`.
    fn is_some(&self) -> bool {
        !matches!(self, SpoilerDisplay::None)
    }
}

impl Widget for MatrixHtmlSpan {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, _scope: &mut Scope) {
        let mut needs_redraw = false;
        for area in &self.drawn_areas {
            match event.hits(cx, *area) {
                Hit::FingerDown(fe) if self.grab_key_focus && !fe.device.is_touch() => {
                    cx.set_key_focus(self.area);
                }
                Hit::FingerHoverIn(..) if self.spoiler.is_some() => {
                    cx.set_cursor(MouseCursor::Hand);
                }
                Hit::FingerUp(fe) if fe.is_over && fe.is_primary_hit() && fe.was_tap() => {
                    self.spoiler.toggle();
                    needs_redraw = true;
                }
                _ => (),
            }
        }
        if needs_redraw {
            for area in &self.drawn_areas {
                cx.redraw_area(*area);
            }
        }
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, _walk: Walk) -> DrawStep {
        let Some(tf) = scope.data.get_mut::<TextFlow>() else {
            return DrawStep::done();
        };

        let is_hidden_spoiler = matches!(self.spoiler, SpoilerDisplay::Hidden {..});
        if !self.is_drawing_label {
            // Here: the text flow has already began drawing,
            // so we just need to tweak the formatting and draw the text.
            if self.spoiler.is_some() {
                tf.areas_tracker.push_tracker();
            }
            if let Some(fg_color) = self.fg_color {
                tf.push_fixed_font_color(fg_color);
            }
            if let Some(bg_color) = self.bg_color {
                // Reuse the inline code drawblock to set the background color.
                tf.inline_code.push();
                self.old_code_color = std::mem::replace(&mut tf.draw_block.code_color, bg_color);
                // Text gets a readable color on it, unless the sender picked that one, too.
                tf.text_backgrounds.push(bg_color);
            }

            if let SpoilerDisplay::Hidden { reason }
                | SpoilerDisplay::Revealed { reason } = &self.spoiler
            {
                // Draw the spoiler reason text in an italic gray font.
                tf.font_colors.push(self.spoiler_reason_color);
                tf.italic.push();
                // If the reason has its own style, no other formatting around it may change that.
                let old_style = self.spoiler_reason_text_style.clone().map(|text_style| {
                    tf.font_sizes.push(text_style.font_size);
                    (
                        std::mem::replace(&mut tf.text_style_italic, text_style),
                        std::mem::take(&mut tf.bold),
                        std::mem::take(&mut tf.fixed),
                    )
                });
                if reason.is_empty() {
                    tf.draw_text(cx, " [Spoiler]  ");
                } else {
                    tf.draw_text(cx, &format!(" [Spoiler: {}]  ", reason));
                }
                if let Some(old_style) = old_style {
                    (tf.text_style_italic, tf.bold, tf.fixed) = old_style;
                    tf.font_sizes.pop();
                }
                tf.italic.pop();
                tf.font_colors.pop();
            }

            // Now, draw the text itself.
            if is_hidden_spoiler {
                // Only draw a box in the text's color, so that nothing in the text can show through, not even emoji.
                // In the future, we should use a proper blur effect.
                let box_color = tf.font_colors.last().copied().unwrap_or(tf.font_color);
                tf.draw_hidden_text(cx, self.text.as_ref(), box_color);
            } else {
                // The `Html` widget draws our text if there's more in it than plain text, like formatting, a link,
                // or a keyword to mark (see `keyword_highlights`), and draws us again once it has.
                self.is_drawing_label = true;
                tf.draw_label(cx, self.text.as_ref())?;
            }
        }
        self.is_drawing_label = false;

        if self.fg_color.is_some() {
            tf.pop_fixed_font_color();
        }
        if self.bg_color.is_some() {
            tf.inline_code.pop();
            tf.draw_block.code_color = self.old_code_color;
            tf.text_backgrounds.pop();
        }
        if self.spoiler.is_some() {
            let tracked_range = tf.areas_tracker.pop_tracker();
            let areas = if is_hidden_spoiler {
                // Clicking on a hidden spoiler only reveals it, even if it's in a link.
                tf.areas_tracker.claim(tracked_range)
            } else {
                tf.areas_tracker.get_unclaimed(tracked_range)
            };
            update_drawn_areas(cx, &mut self.drawn_areas, areas);
        }

        DrawStep::done()
    }

    fn text(&self) -> String {
        self.text.as_ref().to_string()
    }

    fn set_text(&mut self, cx: &mut Cx, v: &str) {
        self.text.as_mut_empty().push_str(v);
        self.area.redraw(cx);
    }
}


#[derive(Script, Widget)]
pub struct HtmlOrPlaintext {
    #[source] source: ScriptObjectRef,
    #[deref] view: View,
    /// Whether we're in the timeline, where the user can choose how wide the lines of text get.
    #[live] limits_line_width: bool,
    /// Whether the text is on the right side, see [`Self::set_on_right()`].
    #[rust] is_on_right: bool,
    /// How much room a code block has after its code on the left side.
    #[rust] code_padding_right_on_left: f64,
    /// The child widgets we set content on, looked up once since rooms list rows set it on every draw.
    #[rust] child_refs: Option<HtmlOrPlaintextChildRefs>,
}

struct HtmlOrPlaintextChildRefs {
    html_view: ViewRef,
    plaintext_view: ViewRef,
    html: HtmlRef,
    pt_label: LabelRef,
}

impl ScriptHook for HtmlOrPlaintext {
    fn on_after_apply(&mut self, _vm: &mut ScriptVm, apply: &Apply, _scope: &mut Scope, _value: ScriptValue) {
        if apply.is_reload() {
            self.child_refs = None;
        }
    }
}

impl Widget for HtmlOrPlaintext {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        self.view.handle_event(cx, event, scope)
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, mut walk: Walk) -> DrawStep {
        if self.limits_line_width {
            let width = cx.turtle().next_walk_width(walk.width, walk.margin);
            let max_width = MaxTextWidth::current(cx);
            if width > max_width {
                // We still take up the rest of our width, which keeps the text on its side.
                walk.width = Size::Fixed(max_width);
                let unused_side = if self.is_on_right { &mut walk.margin.left } else { &mut walk.margin.right };
                *unused_side += width - max_width;
            }
        }
        self.view.draw_walk(cx, scope, walk)
    }
}

impl HtmlOrPlaintext {
    fn child_refs(&mut self, cx: &mut Cx) -> &mut HtmlOrPlaintextChildRefs {
        self.child_refs.get_or_insert_with(|| HtmlOrPlaintextChildRefs {
            html_view: self.view.view(cx, ids!(html_view)),
            plaintext_view: self.view.view(cx, ids!(plaintext_view)),
            html: self.view.html(cx, ids!(html_view.html)),
            pt_label: self.view.label(cx, ids!(plaintext_view.pt_label)),
        })
    }

    /// Sets the plaintext content and makes it visible, hiding the rich HTML content.
    pub fn show_plaintext<T: AsRef<str>>(&mut self, cx: &mut Cx, text: T) {
        let child_refs = self.child_refs(cx);
        child_refs.html_view.set_visible(cx, false);
        child_refs.plaintext_view.set_visible(cx, true);
        child_refs.pt_label.set_text(cx, text.as_ref());
    }

    /// Sets the HTML content, making the HTML visible and the plaintext invisible.
    pub fn show_html<T: AsRef<str>>(&mut self, cx: &mut Cx, html_body: T) {
        let child_refs = self.child_refs(cx);
        child_refs.html.set_text(cx, html_body.as_ref());
        child_refs.html_view.set_visible(cx, true);
        child_refs.plaintext_view.set_visible(cx, false);
    }
}

impl HtmlOrPlaintext {
    /// Sets the color of all links in the HTML content.
    ///
    /// This modifies the cached `HtmlLink` widget instances inside the inner
    /// `Html` widget's `TextFlow` items.
    /// This does nothing on the very first draw (before items are created),
    /// but future draws will have the given color.
    pub fn set_link_color(&mut self, cx: &mut Cx, color: Option<Vec4>) {
        let html_ref = self.child_refs(cx).html.clone();
        let Some(html) = html_ref.borrow() else { return };
        // Visit all of the TextFlow's cached items to see if any are RobrixHtmlLinks.
        html.text_flow.children(&mut |_id, item| {
            if let Some(link) = item.borrow_mut::<RobrixHtmlLink>() {
                link.html_link(cx, ids!(html_link)).set_color(cx, color);
            }
        });
    }

    /// Moves the text to the right side of our width, as a mirror image of our usual layout, or back to the left.
    ///
    /// Its lines still start below each other, so its longest line ends at our right edge.
    /// They're also about as long as each other, so there's no large gap after a short last line.
    pub fn set_on_right(&mut self, cx: &mut Cx, is_on_right: bool) {
        if self.is_on_right == is_on_right {
            return;
        }
        self.is_on_right = is_on_right;
        utils::mirror_inset(&mut self.view.walk.margin);
        let align_x = if is_on_right { 1.0 } else { 0.0 };
        // Only as wide as its longest line, or else there'd be nothing to move.
        let text_width = if is_on_right {
            Size::Fit { min: None, max: Some(FitBound::Rel { base: Base::Parent, factor: 1.0 }) }
        } else {
            Size::fill()
        };
        let child_refs = self.child_refs(cx);
        for view in [&child_refs.html_view, &child_refs.plaintext_view] {
            if let Some(mut view) = view.borrow_mut() {
                view.layout.align.x = align_x;
            }
        }
        if let Some(mut label) = child_refs.pt_label.borrow_mut() {
            label.walk.width = text_width;
            label.balance_lines = is_on_right;
        }
        let html = child_refs.html.clone();
        if let Some(mut html) = html.borrow_mut() {
            html.text_flow.walk.width = text_width;
            html.balance_lines = is_on_right;
            // A code block then ends right after its longest line, which needs as much room there as on its left.
            let code_padding = &mut html.text_flow.code_layout.padding;
            if is_on_right {
                self.code_padding_right_on_left = std::mem::replace(&mut code_padding.right, code_padding.left);
            } else {
                code_padding.right = self.code_padding_right_on_left;
            }
        }
    }

    /// Returns how the plaintext is laid out within the given `width`, and how much its font is scaled.
    fn plaintext_layout(&mut self, cx: &mut Cx, width: f64) -> Option<(Rc<LaidoutText>, f64)> {
        let label = self.child_refs(cx).pt_label.borrow()?;
        let font_scale = label.draw_text.font_scale as f64;
        let max_width_in_lpxs = (width / font_scale.max(0.0001)) as f32;
        let laidout = label.draw_text.layout(cx, 0.0, 0.0, Some(max_width_in_lpxs), true, label.align, &label.text());
        Some((laidout, font_scale))
    }

    /// Returns where the text is if it's on the right side, where it's only as wide as its longest line.
    pub fn text_rect(&mut self, cx: &mut Cx) -> Rect {
        let child_refs = self.child_refs(cx);
        if child_refs.html_view.visible() {
            return child_refs.html.area().rect(cx);
        }
        // A label's area is its first letter's, which is at the label's left edge.
        let left = child_refs.pt_label.area().rect(cx).pos.x;
        let rect = child_refs.plaintext_view.area().rect(cx);
        Rect {
            pos: dvec2(left, rect.pos.y),
            size: dvec2(rect.pos.x + rect.size.x - left, rect.size.y),
        }
    }

    /// Returns the empty space after the text on its last line,
    /// or `None` if the text ends in a box like a quote or a code block.
    pub fn last_line_free_space(&mut self, cx: &mut Cx) -> Option<Rect> {
        let child_refs = self.child_refs(cx);
        if child_refs.html_view.visible() {
            let html = child_refs.html.borrow()?;
            let free_space = html.last_line_free_space()?;
            return Some(Rect { pos: html.area().rect(cx).pos + free_space.pos, size: free_space.size });
        }
        // A label's area is its text's, so we take its view's rect, which is the label's whole box.
        let rect = child_refs.plaintext_view.area().rect(cx);
        let (laidout, font_scale) = self.plaintext_layout(cx, rect.size.x)?;
        let last_row = laidout.rows.last()?;
        let end_x = rect.pos.x + (last_row.origin_in_lpxs.x + last_row.width_in_lpxs - last_row.hanging_width_in_lpxs) as f64 * font_scale;
        // The last line is at the bottom of the label, without the spacing that's between the lines.
        let row_height = (last_row.ascender_in_lpxs - last_row.descender_in_lpxs) as f64 * font_scale;
        Some(Rect {
            pos: dvec2(end_x, rect.pos.y + rect.size.y - row_height),
            size: dvec2(rect.pos.x + rect.size.x - end_x, row_height),
        })
    }
}

impl HtmlOrPlaintextRef {
    /// See [`HtmlOrPlaintext::show_plaintext()`].
    pub fn show_plaintext<T: AsRef<str>>(&self, cx: &mut Cx, text: T) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.show_plaintext(cx, text);
        }
    }

    /// See [`HtmlOrPlaintext::show_html()`].
    pub fn show_html<T: AsRef<str>>(&self, cx: &mut Cx, html_body: T) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.show_html(cx, html_body);
        }
    }

    /// Shows the HTML of a message or of its preview, with any images in it hidden unless `should_show_media` is true.
    pub fn show_message_html(&self, cx: &mut Cx, html: &str, should_show_media: bool) {
        if should_show_media {
            self.show_html(cx, html);
        } else {
            self.show_html(cx, hide_inline_images(html));
        }
    }

    /// Cuts off the HTML content after the given number of lines.
    pub fn set_max_lines(&self, cx: &mut Cx, max_lines: usize) {
        if let Some(mut inner) = self.borrow_mut()
            && let Some(mut html) = inner.child_refs(cx).html.borrow_mut()
        {
            html.max_lines = max_lines;
        }
    }

    /// Returns whether some of the HTML content was cut off when it was last drawn.
    pub fn is_cut_off(&self, cx: &mut Cx) -> bool {
        self.borrow_mut().is_some_and(|mut inner|
            inner.child_refs(cx).html.borrow().is_some_and(|html| html.is_content_truncated())
        )
    }

    /// See [`HtmlOrPlaintext::set_link_color()`].
    pub fn set_link_color(&self, cx: &mut Cx, color: Option<Vec4>) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.set_link_color(cx, color);
        }
    }

    /// See [`HtmlOrPlaintext::set_on_right()`].
    pub fn set_on_right(&self, cx: &mut Cx, is_on_right: bool) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.set_on_right(cx, is_on_right);
        }
    }

    /// Calls `draw`, which should draw this text (or something with it), such that the text is only as wide
    /// as its longest line, and returns how wide that is.
    pub fn draw_fitted(&self, cx: &mut Cx2d, draw: impl FnOnce(&mut Cx2d)) -> f64 {
        let Some((is_html, html)) = self.borrow_mut().map(|mut inner| {
            let child_refs = inner.child_refs(cx);
            (child_refs.html_view.visible(), child_refs.html.clone())
        }) else {
            draw(cx);
            return 0.0;
        };
        if !is_html {
            draw(cx);
            // The label itself can be as wide as it wants, since it's left-aligned and there's nothing around it.
            let Some(mut inner) = self.borrow_mut() else { return 0.0 };
            let max_width = inner.child_refs(cx).plaintext_view.area().rect(cx).size.x;
            return inner.plaintext_layout(cx, max_width).map_or(0.0, |(laidout, font_scale)| laidout.size_in_lpxs.width as f64 * font_scale);
        }

        draw_html_fitted(cx, &html, draw)
    }

    /// Draws this text with the given color behind its quotes and code instead of their usual one,
    /// e.g., on a background with a color of its own.
    pub fn draw_with_box_color(&self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk, color: Vec4f) {
        let html = self.borrow_mut().map(|mut inner| inner.child_refs(cx).html.clone()).unwrap_or_default();
        let usual_colors = html.borrow_mut().map(|mut html| {
            let draw_block = &mut html.text_flow.draw_block;
            (std::mem::replace(&mut draw_block.code_color, color), std::mem::replace(&mut draw_block.quote_bg_color, color))
        });
        self.draw_walk_all(cx, scope, walk);
        if let Some(mut html) = html.borrow_mut() && let Some((code_color, quote_bg_color)) = usual_colors {
            html.text_flow.draw_block.code_color = code_color;
            html.text_flow.draw_block.quote_bg_color = quote_bg_color;
        }
    }

    /// See [`HtmlOrPlaintext::text_rect()`].
    pub fn text_rect(&self, cx: &mut Cx) -> Rect {
        self.borrow_mut().map_or(Rect::default(), |mut inner| inner.text_rect(cx))
    }

    /// See [`HtmlOrPlaintext::last_line_free_space()`].
    pub fn last_line_free_space(&self, cx: &mut Cx) -> Option<Rect> {
        self.borrow_mut()?.last_line_free_space(cx)
    }
}

/// Calls `draw`, which should draw the given `html` (or something with it), such that it's only as wide
/// as its longest line, and returns how wide that is.
pub fn draw_html_fitted(cx: &mut Cx2d, html: &HtmlRef, draw: impl FnOnce(&mut Cx2d)) -> f64 {
    // Boxes like quotes and code blocks have to end where the longest line does.
    let fitted_width = Size::Fit { min: None, max: Some(FitBound::Rel { base: Base::Parent, factor: 1.0 }) };
    let old_layout = html.borrow_mut().map(|mut html| {
        let code_padding = &mut html.text_flow.code_layout.padding;
        // A code block then ends right after its longest line, which needs as much room there as on its left.
        let old_code_padding_right = std::mem::replace(&mut code_padding.right, code_padding.left);
        (std::mem::replace(&mut html.text_flow.walk.width, fitted_width), old_code_padding_right)
    });
    draw(cx);
    if let Some(mut html) = html.borrow_mut() && let Some((old_width, old_code_padding_right)) = old_layout {
        html.text_flow.walk.width = old_width;
        html.text_flow.code_layout.padding.right = old_code_padding_right;
    }
    html.area().rect(cx).size.x
}
