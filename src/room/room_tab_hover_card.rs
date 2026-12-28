//! The room tab hover card is a little overlay view that shows a room's
//! avatar and full name when the user hovers over that tab in the dock.
//!
//! Beneath those, a room or thread also has a toolbar of quick icon-only buttons that toggle its panes,
//! like the ones in the mobile view's room header.

use makepad_widgets::*;
use makepad_widgets::makepad_platform::event::ScrollPhase;
use rustc_hash::FxHashMap;
use crate::{app::SelectedRoom, home::room_screen::RoomScreenWidgetRefExt, room::RoomAvatar, shared::avatar::AvatarWidgetRefExt};
use super::{room_action_bar::{ACTIONS, RoomActionBarAction, RoomActionTooltip, can_invite_to_room}, room_pane::RoomPaneKind};

/// The width of cards with a long name, which is slightly wider than the widest tab.
const MAX_CARD_WIDTH: f64 = 292.0;
/// The width of cards with a short name, which still leaves enough space between the toolbar's buttons.
const MIN_CARD_WIDTH: f64 = 252.0;
/// Cards get wider in steps of this size, so that the toolbar's four or five buttons always have whole-number widths.
const CARD_WIDTH_STEP: f64 = 20.0;
/// The height of the toolbar, including the line above its buttons and the space around them.
const TOOLBAR_HEIGHT: f64 = 43.0;

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    let ToolbarButton = mod.widgets.RoomActionButton {
        width: Fill, height: 32
        padding: 0
        grab_key_focus: false
        draw_icon.color: (COLOR_TEXT_MUTED)
    }

    mod.widgets.RoomTabHoverCard = #(RoomTabHoverCard::register_widget(vm)) {
        width: Fill, height: Fill
        flow: Overlay
        // The card can extend past us, and a clipped view gets no mouse moves out there.
        clip_x: false, clip_y: false
        tooltip := Tooltip {
            content := RoundedShadowView {
                width: #(MAX_CARD_WIDTH)
                // Note: this height value is set dynamically in `show_for_hovered_tab()`,
                // so this actually is NOT one of thoe "Fill" within a "Fit" makepad bugs.
                height: Fit
                flow: Down
                padding: 2 // the thickness of the card's border
                align: Align{y: 0.5}
                // Clicks on the card shouldn't reach whatever is underneath it, or take key focus.
                cursor: MouseCursor.Default
                grab_key_focus: false
                draw_bg +: {
                    color: (COLOR_BG_FLOATING)
                    border_radius: 10
                    border_size: 1
                    border_color: (COLOR_DIVIDER)
                    shadow_color: (COLOR_SHADOW_SOFT)
                    shadow_radius: 4
                    shadow_offset: vec2(0, 3)
                }

                // rare case, but if a room name is really long, it might need to scroll to fit
                name_scroll := ScrollYView {
                    width: Fill, height: Fill
                    margin: Inset{top: 10, left: 10, bottom: 10}
                    flow: Down
                    align: Align{y: 0.5}
                    padding: Inset{right: 10}

                    name_content := View {
                        width: Fill, height: Fit
                        flow: Right
                        align: Align{y: 0.5}
                        spacing: 12

                        avatar := Avatar {width: 44, height: 44}
                        tooltip_label := Label {
                            width: Fill, height: Fit
                            padding: 0
                            flow: Flow.Right{wrap: true}
                            max_lines: 0
                            draw_text +: {
                                color: ROOM_NAME_TEXT_COLOR
                                text_style: theme.font_bold {font_size: 11}
                            }
                        }
                    }
                }

                toolbar := View {
                    visible: false
                    width: Fill, height: #(TOOLBAR_HEIGHT)
                    flow: Down

                    SolidView {width: Fill, height: 1, draw_bg.color: (COLOR_DIVIDER)}

                    room_action_buttons := View {
                        width: Fill, height: Fit
                        margin: Inset{top: 5, left: 7, right: 7}
                        flow: Right
                        spacing: 6

                        room_info_button            := ToolbarButton {draw_icon.svg: ICON_INFO}
                        room_threads_button         := ToolbarButton {draw_icon.svg: ICON_REPLY_IN_THREAD}
                        room_members_button         := ToolbarButton {draw_icon.svg: ICON_MEMBERS}
                        room_pinned_messages_button := ToolbarButton {draw_icon.svg: ICON_PIN}
                        room_invite_button          := ToolbarButton {draw_icon.svg: ICON_ADD_USER}
                    }
                }
            }
        }
    }
}

/// What the toolbar's buttons look like for a given room or thread.
#[derive(PartialEq)]
struct ButtonsState {
    /// The kinds of room panes that are shown, whose buttons are highlighted.
    shown_panes: Vec<RoomPaneKind>,
    /// Whether the user can invite others to this room, which shows the Invite button.
    can_invite: bool,
}

#[derive(Script, Widget)]
pub struct RoomTabHoverCard {
    #[deref] view: View,
    /// The tab whose hover card is open or waiting for the initial delay.
    #[rust] tab_id: Option<LiveId>,
    /// We impose a delay between hover-in and showing the hover card,
    /// just like canonical native tooltips.
    #[rust] show_timer: Timer,
    /// The latest mouse pointer position, used to check whether the card should stay open.
    #[rust] pointer: Option<Vec2d>,
    #[rust] is_open: bool,
    /// The card was hidden for another tooltip, so it reopens right away instead of waiting.
    #[rust] reopen_without_delay: bool,
    /// The latest drawn tab ID, name, and avatar; avoids re-populating unchanged cards.
    #[rust] drawn_content: Option<(LiveId, String, RoomAvatar)>,
    /// The latest drawn state of the toolbar's buttons, or `None` if it's hidden.
    #[rust] drawn_buttons: Option<ButtonsState>,
    #[rust] button_tooltip: RoomActionTooltip,
    /// Whether a mouse button that was pressed on the card is still being held down.
    #[rust] is_pressed: bool,
    /// The latest rect/bounds of the tab that this hover card is positioned next to,
    /// or where that tab will be once it's fully in view.
    #[rust] anchor_rect: Option<Rect>,
}

impl ScriptHook for RoomTabHoverCard {
    fn on_after_reload(&mut self, _vm: &mut ScriptVm) {
        // A reload resets all of our child widgets.
        self.drawn_content = None;
        self.drawn_buttons = None;
    }
}

impl Widget for RoomTabHoverCard {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        if let Event::Scroll(scroll) = event {
            if self.is_over_card(cx, scroll.abs) {
                self.view.tooltip(cx, ids!(tooltip)).view(cx, ids!(name_scroll))
                    .handle_event(cx, event, scope);
                return;
            }
            // some OSes send a scroll event when the trackpack is touched at all,
            // which shouldn't dismiss the hover card (only a real hover out should).
            if scroll.phase == ScrollPhase::Touched { return; }
        }
        if self.is_open {
            // This must come before the buttons handle the event, else they'd claim the hover first.
            let buttons = self.buttons(cx);
            let labels = ACTIONS.iter().map(|(id, label, _)| (buttons.child(*id), *label));
            self.button_tooltip.handle_event(cx, event, labels, TooltipPosition::Bottom);
            // A tooltip widget hides itself upon any mouse press or release, so its content
            // wouldn't get clicked. Instead, `update_hover()` hides the card if it wasn't pressed on.
            if matches!(event, Event::MouseDown(_) | Event::MouseUp(_)) {
                self.view.tooltip(cx, ids!(tooltip)).view(cx, ids!(content))
                    .handle_event(cx, event, scope);
                return;
            }
        }
        self.view.handle_event(cx, event, scope);
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        self.view.draw_walk(cx, scope, walk)
    }
}

impl RoomTabHoverCard {
    fn buttons(&self, cx: &mut Cx) -> ViewRef {
        self.view.tooltip(cx, ids!(tooltip)).view(cx, ids!(room_action_buttons))
    }

    fn is_over_card(&self, cx: &mut Cx, pos: Vec2d) -> bool {
        self.is_open && self.view.tooltip(cx, ids!(tooltip))
            .view(cx, ids!(content)).area().rect(cx).contains(pos)
    }

    /// Keep the card open while the mouse is moving across the small gap beneath its tab.
    fn contains_pointer(&self, cx: &mut Cx, dock: &DockRef, pos: Vec2d) -> bool {
        if !self.is_open { return false; }
        let card = self.view.tooltip(cx, ids!(tooltip))
            .view(cx, ids!(content)).area().rect(cx);
        if card.contains(pos) { return true; }
        let Some(tab_id) = self.tab_id else { return false; };
        let tab = dock.tab_widget(tab_id).area().clipped_rect(cx);
        let left = tab.pos.x.max(card.pos.x);
        let right = (tab.pos.x + tab.size.x).min(card.pos.x + card.size.x);
        let (top, bottom) = if card.pos.y >= tab.pos.y + tab.size.y {
            (tab.pos.y + tab.size.y, card.pos.y)
        } else if tab.pos.y >= card.pos.y + card.size.y {
            (card.pos.y + card.size.y, tab.pos.y)
        } else {
            return false;
        };
        right >= left && Rect{pos: dvec2(left, top), size: dvec2(right - left, bottom - top)}.contains(pos)
    }

    fn hide(&mut self, cx: &mut Cx) {
        self.reopen_without_delay = false;
        cx.stop_timer(self.show_timer);
        self.show_timer = Timer::empty();
        self.tab_id = None;
        self.pointer = None;
        self.is_pressed = false;
        if self.is_open {
            self.view.tooltip(cx, ids!(tooltip)).hide(cx);
            self.is_open = false;
            // A hidden button never gets its hover-out, so we clear its hover and tooltip as we hide it.
            self.button_tooltip.hide(cx);
            let buttons = self.buttons(cx);
            for (id, ..) in ACTIONS {
                buttons.button(cx, &[id]).reset_hover(cx);
            }
        }
    }

    /// Shows the toolbar with its buttons in the given state, or hides it if `None`.
    fn update_toolbar(&mut self, cx: &mut Cx, state: Option<ButtonsState>) {
        self.view.tooltip(cx, ids!(tooltip)).view(cx, ids!(toolbar)).set_visible(cx, state.is_some());
        if let Some(ButtonsState { shown_panes, can_invite }) = &state {
            let buttons = self.buttons(cx);
            for (id, _, action) in ACTIONS {
                let mut button = buttons.button(cx, &[id]);
                match action {
                    RoomActionBarAction::TogglePane(kind) => highlight_button(cx, &mut button, shown_panes.contains(&kind)),
                    RoomActionBarAction::Invite => button.set_visible(cx, *can_invite),
                    _ => {}
                }
            }
        }
        self.drawn_buttons = state;
    }

    fn update_hover(&mut self, cx: &mut Cx, event: &Event, hover_available: bool, dock: &DockRef, rooms: &FxHashMap<LiveId, SelectedRoom>) {
        if self.tab_id.is_some_and(|id| !rooms.contains_key(&id)) {
            self.hide(cx);
        }
        match event {
            // Pressing on the card keeps it open, so the user can click its buttons,
            // and doesn't take the key focus away from the message that the user is writing.
            Event::MouseDown(mouse) if self.is_over_card(cx, mouse.abs) => {
                self.is_pressed = true;
                cx.fingers.mark_press_as_keeping_key_focus(live_id!(mouse).into());
            }
            Event::MouseUp(_) => self.is_pressed = false,
            Event::MouseMove(_) if self.is_pressed => {}
            Event::MouseMove(mouse) => {
                let is_over_current_tab = self.tab_id.is_some_and(|tab_id| {
                    let rect = dock.tab_widget(tab_id).area().clipped_rect(cx);
                    if rect.size.x > 0.0 && rect.size.y > 0.0 {
                        rect.contains(mouse.abs)
                    } else {
                        self.is_open
                            && self.drawn_content.as_ref().is_some_and(|(id, _, _)| *id == tab_id)
                            && self.anchor_rect.is_some_and(|rect| rect.contains(mouse.abs))
                    }
                });
                if cx.fingers.first_mouse_button.is_none()
                    && (is_over_current_tab || self.contains_pointer(cx, dock, mouse.abs))
                {
                    self.pointer = Some(mouse.abs);
                    // Mouse pointer motion within this tab/card must not restart or
                    // redraw the tooltip; it is already open (or waiting).
                    return;
                }
                if !hover_available || cx.fingers.first_mouse_button.is_some() {
                    self.hide(cx);
                    return;
                }
                let hovered = rooms.keys().copied().find(|id| {
                    // Only do hit-testing after drawing, when the native tab's final area rect
                    // is available, including the overlaid action buttons.
                    let rect = dock.tab_widget(*id).area().clipped_rect(cx);
                    rect.size.x > 0.0 && rect.size.y > 0.0 && rect.contains(mouse.abs)
                });
                let changed = hovered != self.tab_id;
                self.tab_id = hovered;
                self.pointer = Some(mouse.abs);
                if hovered.is_none() {
                    self.hide(cx);
                } else if changed {
                    cx.stop_timer(self.show_timer);
                    self.show_timer = Timer::empty();
                    if self.is_open || std::mem::take(&mut self.reopen_without_delay) {
                        // Replace an open card immediately, without hiding it.
                        self.show_for_hovered_tab(cx, dock, rooms);
                    } else {
                        self.show_timer = cx.start_timeout(0.4);
                    }
                }
            }
            Event::MouseDown(_) | Event::MouseLeave(_) | Event::Scroll(_)
            | Event::TouchUpdate(_) | Event::KeyDown(_) | Event::BackPressed { .. }
            | Event::WindowLostFocus(_) | Event::WindowGeomChange(_) | Event::ClearHover => {
                self.hide(cx);
            }
            _ => {}
        }
        if self.show_timer.is_event(event).is_some() {
            self.show_timer = Timer::empty();
            self.show_for_hovered_tab(cx, dock, rooms);
        } else if self.is_open && matches!(event, Event::Signal | Event::Actions(_) | Event::NextFrame(_)) {
            self.show_for_hovered_tab(cx, dock, rooms);
        }
    }

    fn show_for_hovered_tab(&mut self, cx: &mut Cx, dock: &DockRef, rooms: &FxHashMap<LiveId, SelectedRoom>) {
        let Some(tab_id) = self.tab_id else { return };
        let Some(room) = rooms.get(&tab_id) else { return };
        let name = room.display_name();
        let room_avatar = room.get_or_fetch_avatar(cx);
        let content_changed = self.drawn_content.as_ref() != Some(&(tab_id, name.clone(), room_avatar.clone()));
        let buttons = room.timeline_kind()
            .and_then(|timeline_kind| dock.item(tab_id).as_room_screen().shown_panes(cx, &timeline_kind))
            .map(|shown_panes| ButtonsState { shown_panes, can_invite: can_invite_to_room(cx, room.room_id()) });
        let buttons_changed = self.drawn_buttons != buttons;
        let tab_rect = dock.tab_widget(tab_id).area().clipped_rect(cx);

        // A redraw can temporarily invalidate a tab's area.
        // That doesn't mean the mouse hovered-out, so just wait for the next redraw.
        if tab_rect.size.x <= 0.0 || tab_rect.size.y <= 0.0 {
            return;
        }

        // Clicking on one of the card's buttons scrolls its tab fully into view, so we already center the card
        // on where the tab will be then. Otherwise, the buttons would move away from the mouse.
        let Some(anchor_rect) = tab_rect_in_view(cx, dock, tab_id) else { return };

        // Actions, sync signals, and animation frames must not rebuild a card
        // whose contents and anchor are unchanged.
        if self.is_open && !content_changed && !buttons_changed && self.anchor_rect == Some(anchor_rect) {
            return;
        }
        if !self.pointer.is_some_and(|pos| {
            tab_rect.contains(pos) || self.contains_pointer(cx, dock, pos)
        }) {
            self.hide(cx);
            return;
        }

        let tooltip = self.view.tooltip(cx, ids!(tooltip));
        let avatar_ref = tooltip.avatar(cx, ids!(avatar));
        avatar_ref.set_is_invite(matches!(room, SelectedRoom::InvitedRoom { .. }));
        if content_changed {
            tooltip.view(cx, ids!(name_scroll)).set_scroll_pos(cx, Vec2d::default());
            avatar_ref.show_room(cx, &room_avatar, None);
            self.drawn_content = Some((tab_id, name.clone(), room_avatar));
        }
        let toolbar_height = if buttons.is_some() { TOOLBAR_HEIGHT } else { 0.0 };
        if buttons_changed {
            self.update_toolbar(cx, buttons);
        }

        // set up all the layout parameters, width and height (w/ padding/margin spacing).
        let bounds = cx.get_window_id_of(&self.view.area()).map_or_else(
            || self.view.area().rect(cx),
            |window_id| Rect{pos: Vec2d::default(), size: cx.windows[window_id].get_inner_size()},
        );
        // Use the same gap value as the margin below the tab and for the left/right edge of the app window.
        // The shadow border also fits inside this margin.
        let gap = 4.0;
        let max_width = (bounds.size.x - 2.0 * gap).clamp(1.0, MAX_CARD_WIDTH);
        let (width, unused_width, text_height) = tooltip.label(cx, ids!(tooltip_label)).borrow().map_or((max_width, 0.0, 44.0), |label| {
            let avatar_and_margins = 12.0 + 44.0 + 12.0 + 12.0;
            let max_text_width = (max_width - avatar_and_margins).max(1.0);
            let scale = (label.draw_text.font_scale as f64).max(0.0001);
            let text = label.draw_text.layout(
                cx, 0.0, 0.0, Some((max_text_width / scale) as f32), true, label.align, &name,
            );
            let text_height = text.size_in_lpxs.height as f64 * scale;
            if text.rows.len() > 1 {
                return (max_width, 0.0, text_height);
            }
            // The name fits on one line, so the card only gets as wide as it needs to be.
            let needed_width = avatar_and_margins + text.size_in_lpxs.width as f64 * scale;
            let steps = ((needed_width - MIN_CARD_WIDTH) / CARD_WIDTH_STEP).ceil().max(0.0);
            let width = (MIN_CARD_WIDTH + steps * CARD_WIDTH_STEP).min(max_width);
            (width, width - needed_width, text_height)
        });
        let available_height = (bounds.size.y - 2.0 * gap).max(1.0);
        let height = (24.0 + text_height.ceil().max(44.0) + toolbar_height).min(available_height);
        let content = tooltip.view(cx, ids!(content));
        if let Some(mut content) = content.borrow_mut() {
            content.walk.width = Size::Fixed(width);
            content.walk.height = Size::Fixed(height);
        }
        // A name that fits on one line is centered together with the avatar.
        if let Some(mut name_content) = tooltip.view(cx, ids!(name_content)).borrow_mut() {
            name_content.walk.margin.left = unused_width / 2.0;
        }
        tooltip.label(cx, ids!(tooltip_label)).set_text(cx, &name);
        tooltip.show_anchored(cx, TooltipAnchor {
            rect: anchor_rect,
            side: TooltipPosition::Bottom,
            gap,
            natural_width: None,
        });
        self.is_open = true;
        self.anchor_rect = Some(anchor_rect);
    }

}

/// Returns the bounds of the given tab, or if it's partly scrolled out of view, where it'll be once it's fully in view.
fn tab_rect_in_view(cx: &mut Cx, dock: &DockRef, tab_id: LiveId) -> Option<Rect> {
    let bar_rect = dock.tab_bar_rect(cx, tab_id)?;
    let tab_rect = dock.tab_widget(tab_id).borrow::<Tab>()?.area().rect(cx);
    let width = tab_rect.size.x.min(bar_rect.size.x);
    let x = tab_rect.pos.x.min(bar_rect.pos.x + bar_rect.size.x - width).max(bar_rect.pos.x);
    // A tab's visible shape starts 1 point after its area does.
    Some(Rect {
        pos: dvec2(x + 1.0, tab_rect.pos.y),
        size: dvec2(width - 1.0, tab_rect.size.y),
    })
}

/// Highlights the given toolbar button if the room pane that it toggles is shown.
fn highlight_button(cx: &mut Cx, button: &mut ButtonRef, is_shown: bool) {
    if is_shown {
        script_apply_eval!(cx, button, {
            draw_bg +: {
                color: (mod.widgets.COLOR_BG_LAVENDER_DOWN)
                color_hover: (mod.widgets.COLOR_BG_LAVENDER)
                color_down: (mod.widgets.COLOR_BG_LAVENDER_HOVER)
            }
            draw_icon +: { color: (mod.widgets.COLOR_TEXT_PURPLE) }
        });
    } else {
        script_apply_eval!(cx, button, {
            draw_bg +: {
                color: (mod.widgets.COLOR_TRANSPARENT)
                color_hover: (mod.widgets.COLOR_ROOM_ACTION_BUTTON_BG_HOVER)
                color_down: (mod.widgets.COLOR_ROOM_ACTION_BUTTON_BG_DOWN)
            }
            draw_icon +: { color: (mod.widgets.COLOR_TEXT_MUTED) }
        });
    }
}

impl RoomTabHoverCardRef {
    /// If one of the card's buttons was clicked, returns the tab that the card is shown for and that button's action.
    pub fn button_clicked(&self, cx: &mut Cx, actions: &Actions) -> Option<(LiveId, RoomActionBarAction)> {
        let inner = self.borrow()?;
        let tab_id = inner.tab_id?;
        let buttons = inner.buttons(cx);
        let (.., action) = ACTIONS.into_iter().find(|(id, ..)| buttons.button(cx, &[*id]).clicked(actions))?;
        Some((tab_id, action))
    }

    pub fn hide(&self, cx: &mut Cx) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.hide(cx);
        }
    }

    /// Hides the card while another tooltip covers its spot, so it comes right back once that's gone.
    pub fn hide_for_tooltip(&self, cx: &mut Cx) {
        if let Some(mut inner) = self.borrow_mut() {
            let reopen = inner.is_open || inner.reopen_without_delay;
            inner.hide(cx);
            inner.reopen_without_delay = reopen;
        }
    }

    /// Handle scrolls over the card, and keep a trackpad touch from dismissing it.
    /// Returns true if the rest of the desktop view should skip this event.
    pub fn handle_scroll(&self, cx: &mut Cx, event: &Event, scope: &mut Scope, dock: &DockRef) -> bool {
        let Event::Scroll(scroll) = event else { return false };
        if self.borrow().is_some_and(|inner| inner.is_over_card(cx, scroll.abs)) {
            self.handle_event(cx, event, scope);
            return true;
        }
        if scroll.phase == ScrollPhase::Touched {
            dock.handle_event(cx, event, scope);
            return true;
        }
        false
    }

    /// Call this after the dock's tab & button event handling has completed.
    pub fn update_hover(
        &self,
        cx: &mut Cx,
        event: &Event,
        hover_available: bool,
        dock: &DockRef,
        rooms: &FxHashMap<LiveId, SelectedRoom>,
    ) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.update_hover(cx, event, hover_available, dock, rooms);
        }
    }
}
