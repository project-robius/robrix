//! The action bar that floats over the top right corner of a message while the mouse hovers over it.
//!
//! It offers quick actions like reacting, replying, and editing,
//! plus a "more" button that opens the message's full context menu.
//! Only a mouse can hover, so touchscreens never show it.

use makepad_widgets::*;

use crate::{
    home::{new_message_context_menu::MessageAbilities, speech_bubble::DrawSpeechBubble},
    room::room_action_bar::RoomActionTooltip,
    shared::{attachment_download::DownloadDisplayState, icon_button::set_icon_button_enabled},
};

/// The width and height of each button in the action bar.
const BUTTON_SIZE: f64 = 28.0;
/// The most space between the action bar's buttons, which shrinks when there isn't room for all of it.
const BUTTON_SPACING: f64 = 3.0;
/// The space around the action bar's buttons.
const BAR_PADDING: f64 = 3.0;
/// The action bar's height.
pub const BAR_HEIGHT: f64 = BUTTON_SIZE + 2.0 * BAR_PADDING;
/// How far the action bar is from the top (or bottom) edge of its message.
const MESSAGE_EDGE_INSET: f64 = 4.0;
/// How far the action bar is from the right edge of its message, which keeps it clear of the timeline's scroll bar.
pub const MESSAGE_RIGHT_INSET: f64 = 12.0;
/// The space between a button in the action bar and the menu or emoji picker that it opens beneath itself.
const POPUP_GAP: f64 = 4.0;
/// The least space between the action bar and something that it moves aside for.
pub const AVOID_GAP: f64 = 4.0;

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    mod.widgets.MessageActionBarLayer = #(MessageActionBarLayer::register_widget(vm)) {
        width: Fill, height: Fill
        draw_highlight: mod.widgets.DrawMessageHighlight {}
    }

    // An icon-only button in a message's action bar, whose tooltip says what it does.
    mod.widgets.MessageActionBarButton = RobrixIconButton {
        width: #(BUTTON_SIZE), height: #(BUTTON_SIZE)
        padding: 0
        margin: 0
        spacing: 0
        align: Align{x: 0.5, y: 0.5}
        icon_walk: Walk{width: 16, height: 16}
        draw_icon.color: (COLOR_TEXT_BODY)
        draw_bg +: {
            border_radius: 3.0
            color: (COLOR_TRANSPARENT)
            color_hover: (COLOR_FLOATING_ITEM_BG_HOVER)
            color_down: (COLOR_CONTEXT_MENU_ITEM_BG_DOWN)
            color_disabled: (COLOR_TRANSPARENT)
        }
    }

    mod.widgets.MessageActionBar = set_type_default() do #(MessageActionBar::register_widget(vm)) {
        ..mod.widgets.RoundedShadowView
        width: Fit, height: Fit
        flow: Right
        padding: #(BAR_PADDING)
        spacing: #(BUTTON_SPACING)
        align: Align{y: 0.5}
        // Draw over the text of the message beneath us.
        new_batch: true
        // Claim presses and hovers in the gaps between our buttons too,
        // so they don't fall through to the message beneath us.
        cursor: MouseCursor.Default
        grab_key_focus: false

        draw_bg +: {
            color: (COLOR_BG_FLOATING)
            border_radius: 4.0
            border_size: 1.0
            border_color: (COLOR_MENTION_POPUP_BORDER)
            shadow_color: (COLOR_SHADOW_SOFT)
            shadow_radius: 6.0
            shadow_offset: vec2(0.0, 1.0)
        }
        icon_color: (COLOR_TEXT_BODY)
        icon_color_disabled: (COLOR_FG_DISABLED)

        react_button := mod.widgets.MessageActionBarButton {
            draw_icon.svg: (ICON_ADD_REACTION)
        }
        reply_button := mod.widgets.MessageActionBarButton {
            draw_icon.svg: (ICON_REPLY)
        }
        reply_in_thread_button := mod.widgets.MessageActionBarButton {
            draw_icon.svg: (ICON_REPLY_IN_THREAD)
        }
        edit_button := mod.widgets.MessageActionBarButton {
            draw_icon.svg: (ICON_EDIT)
        }
        // The download and open buttons take turns in the same place, like the ones beneath the message.
        download_button := mod.widgets.MessageActionBarButton {
            draw_icon.svg: (ICON_DOWNLOAD)
        }
        open_button := mod.widgets.MessageActionBarButton {
            draw_icon.svg: (ICON_EXTERNAL_LINK)
        }
        share_button := mod.widgets.MessageActionBarButton {
            draw_icon.svg: (ICON_SHARE)
        }
        more_button := mod.widgets.MessageActionBarButton {
            draw_icon.svg: (ICON_MORE)
        }
    }
}

/// A button in a message's action bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActionBarButton {
    React,
    Reply,
    ReplyInThread,
    Edit,
    Download,
    Open,
    Share,
    More,
}

/// Each button's ID, tooltip, and kind, in the order that they're shown.
///
/// This is also the order of their importance: if there isn't room for all of them,
/// the action bar hides the right-most ones first. It always shows the "more" button, though,
/// since that opens the menu with the reaction, reply, and edit actions.
const BUTTONS: [(LiveId, &str, ActionBarButton); 8] = [
    (id!(react_button), "Add reaction", ActionBarButton::React),
    (id!(reply_button), "Reply", ActionBarButton::Reply),
    (id!(reply_in_thread_button), "Reply in thread", ActionBarButton::ReplyInThread),
    (id!(edit_button), "Edit", ActionBarButton::Edit),
    (id!(download_button), "Download", ActionBarButton::Download),
    (id!(open_button), "Open", ActionBarButton::Open),
    (id!(share_button), "Share", ActionBarButton::Share),
    (id!(more_button), "More options", ActionBarButton::More),
];

/// The quick actions that float over a message while the mouse hovers over it.
///
/// The message shows and places this bar, and turns its button clicks into [`MessageAction`]s.
/// The [`MessageActionBarLayer`] that it's drawn within gives it events.
///
/// [`MessageAction`]: crate::home::room_screen::MessageAction
#[derive(Script, ScriptHook, Widget)]
pub struct MessageActionBar {
    #[source] source: ScriptObjectRef,
    #[deref] view: View,
    /// The color of a button's icon when it can be clicked, and when it can't.
    #[live] icon_color: Vec4f,
    #[live] icon_color_disabled: Vec4f,
    /// Shows the tooltip of whichever button the mouse is over.
    #[rust] tooltip: RoomActionTooltip,
    /// The buttons for the actions that can be taken on our message, besides the "more" button,
    /// in the order that they're shown. Those that don't fit are hidden.
    #[rust] actions: Vec<ActionBarButton>,
}

impl Widget for MessageActionBar {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        // We may still get events after our message hid us, until the timeline is drawn again.
        if !self.view.visible() {
            return;
        }
        // This must come before our buttons handle the event, else they'd claim the hover first.
        let buttons = BUTTONS.iter().map(|(id, tooltip, _)| (self.view.child(*id), *tooltip));
        self.tooltip.handle_event(cx, event, buttons, TooltipPosition::Top);
        self.view.handle_event(cx, event, scope);
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        self.view.draw_walk(cx, scope, walk)
    }
}

impl MessageActionBar {
    /// Shows the buttons for only the actions that the user can take on a message with the given `abilities`,
    /// once this bar is next drawn.
    ///
    /// Messages with an attachment also get buttons to download (or open) and share it,
    /// which are greyed out while the attachment is being downloaded or shared, like the ones beneath the message.
    fn show_buttons(&mut self, cx: &mut Cx, abilities: MessageAbilities, attachment: Option<&DownloadDisplayState>) {
        let is_transferring = attachment.is_some_and(|state| state.in_progress().is_some());
        let is_downloaded = attachment.is_some_and(|state| state.is_downloaded);
        let actions: Vec<_> = BUTTONS.iter()
            .map(|(_, _, kind)| *kind)
            .filter(|kind| match kind {
                ActionBarButton::React => abilities.contains(MessageAbilities::CanReact),
                ActionBarButton::Reply => abilities.contains(MessageAbilities::CanReplyTo),
                ActionBarButton::ReplyInThread => abilities.contains(MessageAbilities::CanReplyInThread),
                ActionBarButton::Edit => abilities.contains(MessageAbilities::CanEdit),
                ActionBarButton::Download => attachment.is_some() && !is_downloaded,
                ActionBarButton::Open => is_downloaded,
                ActionBarButton::Share => attachment.is_some(),
                // This is always shown, so it isn't one of the `actions`.
                ActionBarButton::More => false,
            })
            .collect();
        if actions != self.actions {
            self.actions = actions;
            self.view.redraw(cx);
        }
        for (id, _, kind) in BUTTONS {
            let button = self.view.button(cx, &[id]);
            if matches!(kind, ActionBarButton::Download | ActionBarButton::Open | ActionBarButton::Share)
                && button.borrow().is_some_and(|inner| inner.enabled() == is_transferring)
            {
                set_icon_button_enabled(cx, &button, !is_transferring, self.icon_color, self.icon_color_disabled);
            }
        }
    }

    /// Returns how wide this bar is if there's room for all of its buttons.
    fn full_width(&self) -> f64 {
        let num_actions = self.actions.len() as f64;
        (num_actions + 1.0) * BUTTON_SIZE + num_actions * BUTTON_SPACING + 2.0 * BAR_PADDING
    }

    /// Shows as many of our `actions` as fit within the given `max_width`, along with the "more" button.
    ///
    /// Any room to spare spreads the buttons apart, by up to `BUTTON_SPACING`.
    /// This must happen while we're being drawn, which is the only time that we know how much room we have.
    fn fit_buttons(&mut self, cx: &mut Cx, max_width: f64) {
        let bar_width = |button_count: usize| button_count as f64 * BUTTON_SIZE + 2.0 * BAR_PADDING;
        // The number of `actions` to show, besides the "more" button.
        let mut shown_count = self.actions.len();
        while shown_count > 0 && bar_width(shown_count + 1) > max_width {
            shown_count -= 1;
        }
        // There's a gap after each of the shown `actions`, before the next button.
        self.view.layout.spacing = if shown_count == 0 {
            0.0
        } else {
            ((max_width - bar_width(shown_count + 1)) / shown_count as f64).clamp(0.0, BUTTON_SPACING)
        };
        let shown_actions = &self.actions[..shown_count];
        for (id, _, kind) in BUTTONS {
            let is_shown = kind == ActionBarButton::More || shown_actions.contains(&kind);
            let button = self.view.button(cx, &[id]);
            if is_shown != button.visible() {
                button.set_visible(cx, is_shown);
            }
        }
    }
}

impl MessageActionBarRef {
    /// See [`MessageActionBar::full_width()`].
    pub fn full_width(&self) -> f64 {
        self.borrow().map_or(0.0, |inner| inner.full_width())
    }

    /// See [`MessageActionBar::show_buttons()`].
    pub fn show_buttons(&self, cx: &mut Cx, abilities: MessageAbilities, attachment: Option<&DownloadDisplayState>) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.show_buttons(cx, abilities, attachment);
    }

    /// Clears the hover state of every button and hides the tooltip,
    /// e.g., when this bar is hidden while the mouse is still over one of its buttons.
    pub fn reset_hover(&self, cx: &mut Cx) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.tooltip.hide(cx);
        for (id, _, _) in BUTTONS {
            inner.view.button(cx, &[id]).reset_hover(cx);
        }
    }

    /// Returns whether the given `area` is this bar or one of its buttons,
    /// e.g., to tell whether this bar is what took a hover.
    pub fn owns_area(&self, cx: &mut Cx, area: Area) -> bool {
        let Some(inner) = self.borrow() else { return false };
        !area.is_empty() && (
            inner.view.area() == area
            || BUTTONS.iter().any(|(id, ..)| inner.view.button(cx, &[*id]).area() == area)
        )
    }

    /// Returns which of this bar's buttons was clicked in the given `actions`, if any, along with the modifier keys held during the click
    /// and the window-absolute rect just beneath that button, where a menu or emoji picker that it opens should go.
    pub fn clicked(&self, cx: &mut Cx, actions: &Actions) -> Option<(ActionBarButton, KeyModifiers, Rect)> {
        let inner = self.borrow()?;
        BUTTONS.iter().find_map(|(id, _, kind)| {
            let button = inner.view.button(cx, &[*id]);
            button.clicked_modifiers(actions).map(|modifiers| {
                let rect = button.area().clipped_rect(cx);
                (*kind, modifiers, Rect { pos: dvec2(rect.pos.x, rect.pos.y + rect.size.y + POPUP_GAP), size: dvec2(rect.size.x, 0.0) })
            })
        })
    }

    /// Draws this bar over the top right corner of the message at `message_rect`,
    /// or over its bottom right corner if its top is scrolled out of the timeline's `viewport`.
    /// If the message is too short for this bar to fit within it (e.g., a single line of text),
    /// this bar is vertically centered over the message instead.
    ///
    /// This bar always stays within the `viewport`, even if most of the message isn't.
    /// It moves to the left of any of the `avoid` rects that it would otherwise cover, which must go from right to left,
    /// e.g., the jump to bottom button or the message's read receipts, so that they can still be clicked.
    /// If that leaves too little room for all of its buttons, it hides the least important ones.
    pub fn draw_over_message(&self, cx: &mut Cx2d, scope: &mut Scope, message_rect: Rect, viewport: Rect, avoid: &[Rect]) {
        let inset = MESSAGE_EDGE_INSET.min((message_rect.size.y - BAR_HEIGHT) * 0.5);
        let top = message_rect.pos.y + inset;
        let y = if top >= viewport.pos.y {
            top
        } else {
            message_rect.pos.y + message_rect.size.y - inset - BAR_HEIGHT
        };
        let y = y.min(viewport.pos.y + viewport.size.y - BAR_HEIGHT).max(viewport.pos.y);
        let left = message_rect.pos.x + MESSAGE_EDGE_INSET;
        let mut right = message_rect.pos.x + message_rect.size.x - MESSAGE_RIGHT_INSET;
        let full_width = self.full_width();
        for rect in avoid {
            if y < rect.pos.y + rect.size.y && y + BAR_HEIGHT > rect.pos.y
                && right - full_width < rect.pos.x + rect.size.x + AVOID_GAP
            {
                right = right.min(rect.pos.x - AVOID_GAP);
            }
        }
        let max_width = (right - left).max(0.0);
        if let Some(mut inner) = self.borrow_mut() {
            inner.fit_buttons(cx, max_width);
        }

        // We're right-aligned within this, so we don't need to know our own width.
        cx.begin_turtle(
            Walk {
                width: Size::Fixed(max_width),
                height: Size::fit(),
                ..Walk::default()
            }.with_abs_pos(dvec2(left, y)),
            Layout {
                flow: Flow::right(),
                align: Align { x: 1.0, y: 0.0 },
                // Our shadow is drawn outside of our rect.
                clip_x: false,
                clip_y: false,
                ..Layout::default()
            },
        );
        self.draw_all(cx, scope);
        cx.end_turtle();
    }
}

/// The place in the timeline where the room screen draws the action bar of the message that the mouse hovers over,
/// the icon beside a message that a finger is swiping (see `MessageSwipe`), and the highlight around a message
/// that the user jumped to (see `MessageHighlight`).
///
/// This comes right after the timeline's list, so the room screen draws the action bar
/// only once the list has placed all of its messages, and beneath the timeline's other overlays.
///
/// An action bar can stick out over the messages next to its own, so it handles events
/// before any message does, just like it's drawn over them. Thus, we give it events
/// rather than its message.
#[derive(Script, ScriptHook, Widget)]
pub struct MessageActionBarLayer {
    #[uid] uid: WidgetUid,
    #[source] source: ScriptObjectRef,
    #[walk] walk: Walk,
    #[layout] layout: Layout,
    #[redraw] #[rust] area: Area,
    #[live] pub draw_highlight: DrawSpeechBubble,
    #[rust] draw_state: DrawStateWrap<()>,
    /// The action bars that were drawn within us the last time that we were drawn.
    #[rust] drawn_bars: Vec<MessageActionBarRef>,
}

impl MessageActionBarLayer {
    /// Remembers which action bars were just drawn within us, so that we can give them events.
    pub fn set_drawn_bars(&mut self, bars: Vec<MessageActionBarRef>) {
        self.drawn_bars = bars;
    }
}

impl Widget for MessageActionBarLayer {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        for bar in &self.drawn_bars {
            bar.handle_event(cx, event, scope);
        }
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, _scope: &mut Scope, walk: Walk) -> DrawStep {
        // We return a step so that the room screen can draw the action bar within us.
        if self.draw_state.begin(cx, ()) {
            cx.begin_turtle(walk, self.layout);
            return DrawStep::make_step();
        }
        cx.end_turtle_with_area(&mut self.area);
        self.draw_state.end();
        DrawStep::done()
    }
}
