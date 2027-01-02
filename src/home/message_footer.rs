//! The reactions, read receipts and send status under a message's content.

use makepad_widgets::*;

use crate::{
    home::{
        event_reaction_list::{ReactionListRef, ReactionListWidgetExt},
        room_read_receipt::{AvatarRowRef, AvatarRowWidgetExt},
        send_status_indicator::{SendStatusIndicatorRef, SendStatusIndicatorWidgetExt},
    },
    shared::{
        html_or_plaintext::{HtmlOrPlaintextRef, HtmlOrPlaintextWidgetExt},
        lazy_view::{LazyViewRef, LazyViewWidgetExt},
    },
    utils,
};

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    mod.widgets.MessageFooter = #(MessageFooter::register_widget(vm)) {
        width: Fill,
        height: Fit
        flow: Right,
        reaction_list := mod.widgets.ReactionList { }
        avatar_row := mod.widgets.AvatarRow {}
        send_status_indicator := mod.widgets.SendStatusIndicator {}
    }
}

/// The least room we leave between the end of a message's text and its read receipts on that line.
const MIN_GAP_AFTER_TEXT: f64 = 8.0;
/// The least room that the reactions get beside the read receipts or the send status,
/// which fits an emoji with a three-digit count.
const MIN_ROOM_FOR_REACTIONS: f64 = 62.0;
/// The same for several reactions in a tiny window, which fits two of them side by side,
/// since there's not enough height for all of them in one column there.
const MIN_ROOM_FOR_TWO_REACTIONS: f64 = 95.0;

/// A message's reactions, read receipts and send status, where the read receipts move up
/// to the end of the text's last line when they're all we show and they fit there.
///
/// On the right side, the read receipts are always at the left edge of the timeline instead.
///
/// In a narrow timeline, the read receipts and the send status go beneath the reactions if there's no room beside them.
#[derive(Script, Widget)]
pub struct MessageFooter {
    #[source] source: ScriptObjectRef,
    #[deref] view: View,
    /// The message right above us.
    #[rust] message_above: Option<MessageAbove>,
    /// Whether our message is on the right side.
    #[rust] is_on_right: bool,
    /// How much room there is between the left edge of the timeline and a message on the right side.
    #[rust] left_gutter: f64,
    #[rust] child_refs: Option<MessageFooterChildRefs>,
}

/// The message above a footer, and its text if it has any.
struct MessageAbove {
    message: WidgetRef,
    text: HtmlOrPlaintextRef,
    /// The download buttons, which go between the message and the footer.
    download_section: LazyViewRef,
}

impl MessageAbove {
    /// Returns whether there's something between this message and the footer, whose top is at `footer_top`,
    /// i.e., link previews or download buttons.
    fn has_something_below(&self, cx: &mut Cx, footer_top: f64) -> bool {
        let rect = self.message.area().rect(cx);
        let bottom = rect.pos.y + rect.size.y + self.message.walk(cx).margin.bottom;
        (bottom - footer_top).abs() > 0.5
    }
}

#[derive(Clone)]
struct MessageFooterChildRefs {
    reaction_list: ReactionListRef,
    avatar_row: AvatarRowRef,
    send_status_indicator: SendStatusIndicatorRef,
}

impl MessageFooterChildRefs {
    /// Returns whether our reactions (if any) fit beside something that's `other_width` wide within the given `width`.
    fn has_room_for_reactions(&self, cx: &Cx, width: f64, other_width: f64) -> bool {
        let min_room = match self.reaction_list.len() {
            0 => return true,
            2.. if utils::is_window_tiny(cx) => MIN_ROOM_FOR_TWO_REACTIONS,
            _ => MIN_ROOM_FOR_REACTIONS,
        };
        width - other_width >= min_room
    }

    /// Draws the send status and the reactions, lined up with the right edge of the given `walk`.
    fn draw_right_aligned(&self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk, reactions_walk: Walk) {
        let width = cx.peek_walk_turtle(walk).size.x;
        let status_width = self.send_status_indicator.one_line_width(cx);
        let is_beneath = !self.has_room_for_reactions(cx, width, status_width);
        let mut status_walk = self.send_status_indicator.walk(cx);
        utils::mirror_inset(&mut status_walk.margin);
        if is_beneath || self.reaction_list.is_empty() {
            status_walk.margin.right = 0.0;
        }

        let flow = if is_beneath { Flow::Down } else { Flow::right() };
        cx.begin_turtle(walk, Layout { flow, align: Align { x: 1.0, y: 0.0 }, ..Layout::default() });
        if is_beneath {
            self.reaction_list.draw_walk_all(cx, scope, reactions_walk);
            self.draw_status_line(cx, scope, status_walk);
        } else {
            // The send status comes first, so that the reactions don't move once it's gone.
            let _ = self.send_status_indicator.draw_walk(cx, scope, status_walk);
            self.reaction_list.draw_walk_all(cx, scope, reactions_walk);
        }
        cx.end_turtle();
    }

    /// Draws the send status on a line of its own, at its right edge.
    fn draw_status_line(&self, cx: &mut Cx2d, scope: &mut Scope, status_walk: Walk) {
        // The send status only takes the width that's unused in the current turtle, so it gets its own.
        cx.begin_turtle(
            Walk::fill_fit(),
            Layout { flow: Flow::right(), align: Align { x: 1.0, y: 0.0 }, ..Layout::default() },
        );
        let _ = self.send_status_indicator.draw_walk(cx, scope, status_walk);
        cx.end_turtle();
    }
}

impl ScriptHook for MessageFooter {
    fn on_after_reload(&mut self, _vm: &mut ScriptVm) {
        self.child_refs = None;
    }
}

impl Widget for MessageFooter {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        self.view.handle_event(cx, event, scope)
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, mut walk: Walk) -> DrawStep {
        if self.is_on_right {
            self.draw_on_right(cx, scope, walk);
            return DrawStep::done();
        }
        let child_refs = self.child_refs(cx);
        if !child_refs.reaction_list.is_empty() {
            let width = cx.peek_walk_turtle(walk).size.x;
            let receipts_width = child_refs.avatar_row.get_one_line_size(cx).map_or(0.0, |size| size.x);
            let status_width = child_refs.send_status_indicator.one_line_width(cx);
            if !child_refs.has_room_for_reactions(cx, width, receipts_width + status_width) {
                self.draw_beneath_reactions(cx, scope, walk);
                return DrawStep::done();
            }
        }
        if let Some((shift_up, height)) = self.get_place_on_last_line(cx) {
            // We sit on a line the text already has, so we don't take up any room of our own.
            walk.margin.top -= shift_up;
            walk.margin.bottom += shift_up - height;
        }
        self.view.draw_walk(cx, scope, walk)
    }
}

impl MessageFooter {
    fn child_refs(&mut self, cx: &mut Cx) -> MessageFooterChildRefs {
        self.child_refs.get_or_insert_with(|| MessageFooterChildRefs {
            reaction_list: self.view.reaction_list(cx, ids!(reaction_list)),
            avatar_row: self.view.avatar_row(cx, ids!(avatar_row)),
            send_status_indicator: self.view.send_status_indicator(cx, ids!(send_status_indicator)),
        }).clone()
    }

    /// Draws our read receipts and our send status at the right edge beneath our reactions, instead of beside them.
    fn draw_beneath_reactions(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) {
        let child_refs = self.child_refs(cx);
        cx.begin_turtle(walk, Layout { flow: Flow::Down, align: Align { x: 1.0, y: 0.0 }, ..Layout::default() });
        child_refs.reaction_list.draw_all(cx, scope);
        child_refs.avatar_row.draw_all(cx, scope);
        let status_walk = child_refs.send_status_indicator.walk(cx);
        child_refs.draw_status_line(cx, scope, status_walk);
        cx.end_turtle();
    }

    /// Draws our read receipts at the left edge of the timeline, where there's room for them unless it's very narrow,
    /// and everything else under the message above us, lined up with its right edge.
    ///
    /// The message thus doesn't get taller when someone reads it.
    fn draw_on_right(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) {
        let child_refs = self.child_refs(cx);
        let has_room_for_receipts = child_refs.avatar_row.get_one_line_size(cx)
            .is_none_or(|size| size.x <= self.left_gutter);
        // The read receipts are outside of our own rect.
        cx.begin_turtle(walk, Layout { flow: Flow::Down, clip_x: false, clip_y: false, ..Layout::default() });
        if has_room_for_receipts {
            let receipts_walk = Walk { abs_pos: self.get_place_at_left_edge(cx), ..Walk::fit() };
            let _ = child_refs.avatar_row.draw_walk(cx, scope, receipts_walk);
        }

        let reactions_walk = child_refs.reaction_list.walk(cx);
        child_refs.draw_right_aligned(cx, scope, Walk::fill_fit(), reactions_walk);
        if !has_room_for_receipts {
            let mut receipts_walk = child_refs.avatar_row.walk(cx);
            receipts_walk.margin.left -= self.left_gutter;
            let _ = child_refs.avatar_row.draw_walk(cx, scope, receipts_walk);
        }
        cx.end_turtle();
    }

    /// Returns where our read receipts go at the left edge of the timeline, if we have any:
    /// on the message's last line of text, or else at its bottom, e.g., if it's an image or it ends in a code block.
    ///
    /// If link previews or download buttons follow the message, the read receipts are level with our reactions instead.
    /// Without any reactions, they're at the bottom of the link previews, but never beside the download buttons,
    /// which can take up that room themselves.
    fn get_place_at_left_edge(&mut self, cx: &mut Cx2d) -> Option<DVec2> {
        let child_refs = self.child_refs(cx);
        let receipts_height = child_refs.avatar_row.get_one_line_size(cx)?.y;
        let message_above = self.message_above.as_ref()?;
        let our_pos = cx.turtle().origin();
        let has_something_below = message_above.has_something_below(cx, our_pos.y);
        let top = if has_something_below && !child_refs.reaction_list.is_empty() {
            our_pos.y + child_refs.avatar_row.walk(cx).margin.top
        } else if has_something_below && !message_above.download_section.visible() {
            our_pos.y - receipts_height
        } else if let Some(last_line) = message_above.text.last_line_free_space(cx) {
            last_line.pos.y + (last_line.size.y - receipts_height) / 2.0
        } else {
            let rect = message_above.message.area().rect(cx);
            rect.pos.y + rect.size.y - receipts_height
        };
        Some(dvec2(our_pos.x - self.left_gutter, top))
    }

    /// Returns how far up we move to put our read receipts at the end of the text's last line,
    /// and how tall we are there, or `None` if they stay on their own line under it.
    fn get_place_on_last_line(&mut self, cx: &mut Cx2d) -> Option<(f64, f64)> {
        let child_refs = self.child_refs(cx);
        if !child_refs.reaction_list.is_empty() || child_refs.send_status_indicator.is_shown() {
            return None;
        }
        let receipts_size = child_refs.avatar_row.get_one_line_size(cx)?;
        let receipts_margin_top = child_refs.avatar_row.walk(cx).margin.top;
        let message_above = self.message_above.as_ref()?;
        let top = cx.turtle().pos().y;
        if message_above.has_something_below(cx, top) {
            return None;
        }
        let free_space = message_above.text.last_line_free_space(cx)?;
        // We're at the right edge of the timeline, even if the text can't be that wide.
        let right_edge = cx.turtle().inner_origin().x + cx.turtle().inner_width();
        if right_edge - free_space.pos.x < receipts_size.x + MIN_GAP_AFTER_TEXT {
            return None;
        }
        let receipts_top = free_space.pos.y + (free_space.size.y - receipts_size.y) / 2.0;
        Some((top - (receipts_top - receipts_margin_top), receipts_margin_top + receipts_size.y))
    }
}

impl MessageFooterRef {
    /// Draws everything in this footer but the read receipts, for a message in a speech bubble,
    /// which places the read receipts itself.
    pub fn draw_under_bubble(&self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk, is_own: bool) {
        let Some(child_refs) = self.borrow_mut().map(|mut inner| inner.child_refs(cx)) else { return };
        let mut reactions_walk = child_refs.reaction_list.walk(cx);
        // They're as close to their bubble as two messages in a row from the same sender,
        // since each reaction already has a bit of space around it.
        reactions_walk.margin.top = 0.0;
        if is_own {
            child_refs.reaction_list.set_on_right(true);
            child_refs.draw_right_aligned(cx, scope, walk, reactions_walk);
            child_refs.reaction_list.set_on_right(false);
        } else {
            child_refs.reaction_list.draw_walk_all(cx, scope, walk.with_add_padding(reactions_walk.margin));
        }
    }

    /// Returns where each of the reactions in this footer was drawn.
    pub fn reaction_rects(&self, cx: &mut Cx) -> Vec<Rect> {
        self.borrow_mut().map_or_else(Vec::new, |mut inner| inner.child_refs(cx).reaction_list.button_rects(cx))
    }

    /// Returns the read receipts in this footer.
    pub fn read_receipts(&self, cx: &mut Cx) -> AvatarRowRef {
        self.borrow_mut().map_or_else(AvatarRowRef::default, |mut inner| inner.child_refs(cx).avatar_row)
    }

    /// Lays out this footer for a message on the right side, or on the left as usual.
    pub fn set_on_right(&self, cx: &mut Cx, is_on_right: bool) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.is_on_right = is_on_right;
        inner.child_refs(cx).reaction_list.set_on_right(is_on_right);
    }

    /// Sets how much room there is to the left of our message on the right side, but doesn't redraw anything.
    pub fn set_left_gutter(&self, width: f64) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.left_gutter = width;
        }
    }
}

/// Finds the footer in the given message view and tells it about the message right above it.
pub fn link_footer_to_message(cx: &mut Cx, message_view: &View) -> MessageFooterRef {
    let footer = message_view.message_footer(cx, ids!(content.message_footer));
    if let Some(mut inner) = footer.borrow_mut() {
        inner.message_above = Some(MessageAbove {
            message: message_view.widget(cx, ids!(content.message)),
            text: message_view.html_or_plaintext(cx, ids!(content.message)),
            download_section: message_view.lazy_view(cx, ids!(content.download_section)),
        });
    }
    footer
}
