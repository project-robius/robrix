//! Support for Robrix's custom dock tabs: extra buttons, layout, and input handling.

use makepad_widgets::*;
use makepad_widgets::makepad_platform::event::{ScrollPhase, finger::TAP_COUNT_DISTANCE};
use rustc_hash::{FxHashMap, FxHashSet};
use crate::{
    app::SelectedRoom,
    home::{room_screen::RoomScreenWidgetRefExt, rooms_list::{RoomTombstoned, RoomsListRef}},
    profile::user_verification_cache::{UserVerificationState, UserVerificationStatesUpdated, get_or_fetch_dm_user_verification_state},
    shared::verification_badge::UserVerificationBadgeWidgetRefExt,
    utils,
};
use super::{membership::RoomMembershipChanged, room_action_bar::{RoomActionBarRef, RoomActionBarWidgetRefExt, RoomActionTooltip}, room_tab_hover_card::RoomTabHoverCardWidgetExt};

script_mod! {
    use mod.prelude.widgets.*

    mod.widgets.RoomTabsBase = #(RoomTabs::script_component(vm))
}

/// Handles dock tab buttons and tab mgmt for the main desktop UI.
#[derive(Script)]
pub struct RoomTabs {
    #[source] source: ScriptObjectRef,
    /// The template for each room tab's expand/collapse buttons.
    #[live] room_tab_actions: ScriptObjectRef,
    /// The template for the badge shown after a direct room's name, for its other user's verification state.
    #[live] dm_verification_badge: ScriptObjectRef,
    /// The template for the icon shown before a tombstoned room's name.
    #[live] tombstone_icon: ScriptObjectRef,
    #[live] tooltip_bg_color_tombstoned: Vec4f,
    /// Used to measure the room name so we know how wide to make its tab.
    #[live] tab_title_measure: DrawText,
    /// The badge that each tab of a direct room shows after its name.
    /// The key is a tab's ID, and the value is the verification state of that room's other user.
    #[rust] dm_badge_states: FxHashMap<LiveId, UserVerificationState>,
    #[rust] tombstoned_tabs: FxHashSet<LiveId>,
    /// The tabs that have an expand/collapse button, i.e., those in which room panes can be opened.
    #[rust] expandable_tabs: FxHashSet<LiveId>,
    #[rust] tombstone_tooltip: RoomActionTooltip,
    /// The set of each tab's buttons, so we don't recreate them on every draw,
    /// and whether they were last drawn for an active tab and for the focused tab (`None` if not yet drawn).
    #[rust] controls: FxHashMap<LiveId, TabControls>,
    /// Tabs that have visible buttons, which need to receive events.
    #[rust] visible_tabs: Vec<LiveId>,
    /// State that tracks what a user is doing with a click/press on a tab button
    /// (basically are they clicking a button or just doing a drag that starts over a button).
    #[rust] interaction: TabButtonInteraction,
    #[rust] layout_redraw: NextFrame,
}

impl ScriptHook for RoomTabs {
    fn on_after_reload(&mut self, _vm: &mut ScriptVm) {
        // A reload never reaches the tab buttons we built, so we rebuild them from the new template,
        // dropping any pending press on one of the old ones.
        self.controls.clear();
        self.interaction.pressed = None;
    }
}

impl RoomTabs {
    pub fn tab_template(room: &SelectedRoom) -> LiveId {
        match room {
            SelectedRoom::JoinedRoom { .. } | SelectedRoom::Thread { .. } => id!(RoomTab),
            _ => id!(CloseableTab),
        }
    }

    /// Forward events to the dock, with the tab buttons and hover card layered over it.
    pub fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope, view: &mut View, rooms: &FxHashMap<LiveId, SelectedRoom>) {
        let dock = view.dock(cx, ids!(dock));
        let hover_card = view.room_tab_hover_card(cx, ids!(room_tab_hover));
        let hover_available = event.pointer_claimed_area().is_empty();
        let tombstone_icons = self.visible_tabs.iter()
            .filter(|tab_id| self.tombstoned_tabs.contains(*tab_id))
            .filter_map(|tab_id| self.controls.get(tab_id))
            .map(|controls| controls.tombstone_icon.clone());
        let is_tombstone_tooltip_shown = self.tombstone_tooltip.handle_tombstone_icons_event(cx, event, tombstone_icons, self.tooltip_bg_color_tombstoned);
        // Just touching the trackpad shouldn't cancel a button press or hide its hover card.
        if !matches!(event, Event::Scroll(scroll) if scroll.phase == ScrollPhase::Touched) {
            self.interaction.update_pending_button_press(cx, event);
        }
        if hover_card.handle_scroll(cx, event, scope, &dock) {
            return;
        }
        if self.layout_redraw.is_event(event).is_some() {
            view.redraw(cx);
        }
        if let Event::Actions(actions) = event
            && actions.iter().any(|a| a.downcast_ref::<UserVerificationStatesUpdated>().is_some()
                || a.downcast_ref::<RoomTombstoned>().is_some()
                || a.downcast_ref::<RoomMembershipChanged>().is_some())
        {
            view.redraw(cx);
        }
        let mut tab_buttons = Vec::new();
        for tab_id in &self.visible_tabs {
            if !rooms.contains_key(tab_id) { continue; }
            if let Some(controls) = self.controls.get(tab_id) {
                tab_buttons.push((*tab_id, controls.expand_button.clone()));
                tab_buttons.push((*tab_id, controls.collapse_button.clone()));
            }
        }
        let actions = cx.capture_actions(|cx| {
            for tab_id in &self.visible_tabs {
                if !rooms.contains_key(tab_id) { continue; }
                if let Some(controls) = self.controls.get(tab_id) {
                    controls.widget.handle_event(cx, event, scope);
                }
            }
            view.handle_event(cx, event, scope);
        });
        self.interaction.process_tab_button_actions(cx, event, &dock, &tab_buttons, actions);
        // A long press lets the touch drag the tab it's on, but the dock doesn't tell anybody,
        // so we ask each tab whether it got that long press, just like the tab itself does.
        if matches!(event, Event::LongPress(_))
            && dock.clone_state().is_some_and(|items| items.iter().any(|(tab_id, item)|
                matches!(item, DockItem::Tab { .. })
                    && matches!(event.hits(cx, dock.tab_widget(*tab_id).area()), Hit::FingerLongPress(_))
            ))
        {
            utils::long_press_feedback(cx);
        }
        // The tombstone icon's tooltip would overlap the hover card, so we only show one of them.
        if is_tombstone_tooltip_shown {
            hover_card.hide_for_tooltip(cx);
        } else {
            hover_card.update_hover(cx, event, hover_available, &dock, rooms);
        }
    }

    /// Draws the dock first and then places the tab buttons over the dock's drawn tabs. 
    pub fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk, view: &mut View, rooms: &FxHashMap<LiveId, SelectedRoom>) -> DrawStep {
        let dock = view.dock(cx, ids!(dock));
        self.dm_badge_states.clear();
        self.expandable_tabs.clear();
        for (tab_id, room) in rooms {
            if !matches!(room, SelectedRoom::JoinedRoom { .. } | SelectedRoom::Thread { .. }) {
                continue;
            }
            if let Some(state) = get_or_fetch_dm_user_verification_state(cx, room.room_id())
                && state != UserVerificationState::Unverified
            {
                self.dm_badge_states.insert(*tab_id, state);
            }
            if dock.item(*tab_id).as_room_screen().can_open_panes(cx, room.room_id()) {
                self.expandable_tabs.insert(*tab_id);
            } else if let Some((_, action_bar)) = self.controls.get(tab_id).and_then(|controls| controls.action_bar.as_ref())
                && action_bar.is_expanded()
            {
                // It was expanded before we knew that we aren't in this room anymore.
                action_bar.set_expanded(cx, false, false);
            }
        }
        self.tombstoned_tabs.clear();
        if cx.has_global::<RoomsListRef>() {
            let rooms_list = cx.get_global::<RoomsListRef>();
            self.tombstoned_tabs.extend(rooms.iter()
                .filter(|(_, room)| matches!(room, SelectedRoom::JoinedRoom { .. } | SelectedRoom::Thread { .. })
                    && rooms_list.is_room_tombstoned(room.room_id())
                )
                .map(|(tab_id, _)| *tab_id)
            );
        }
        let tab_sizes_changed = self.update_room_tab_sizes(cx, &dock, rooms);
        let step = view.draw_walk(cx, scope, walk);
        if step.is_done() {
            self.draw_tab_controls(cx, scope, &dock, rooms);
            // If any tab changed size, update its hover card with that tab's new area rect.
            if self.update_room_tab_sizes(cx, &dock, rooms) || tab_sizes_changed {
                self.layout_redraw = cx.new_next_frame();
            }
        }
        step
    }

    /// Returns the ID of the tab whose expand/collapse button was clicked, if any.
    pub fn expansion_clicked(&self, actions: &Actions, rooms: &FxHashMap<LiveId, SelectedRoom>) -> Option<LiveId> {
        let mut clicked = None;
        for tab_id in &self.visible_tabs {
            if !rooms.contains_key(tab_id) { continue; }
            let Some(controls) = self.controls.get(tab_id) else { continue };
            if controls.expand_button.clicked(actions) || controls.collapse_button.clicked(actions) {
                clicked = Some(*tab_id);
            }
        }
        clicked
    }

    /// Recalculates and updates each tab's width and padding.
    ///
    /// Each tab is resized to fit its room name and buttons, up to a max of 275px wide,
    /// and requests a redraw for any tabs that actually changed.
    ///
    /// Returns `true` if any tab's width or padding changed, or `false` otherwise.
    fn update_room_tab_sizes(&mut self, cx: &mut Cx2d, dock: &DockRef, rooms: &FxHashMap<LiveId, SelectedRoom>) -> bool {
        let mut changed = false;
        for (tab_id, room) in rooms {
            let tab = dock.tab_widget(*tab_id);
            if let Some(mut tab) = tab.borrow_mut::<Tab>() {
                let right = if self.dm_badge_states.contains_key(tab_id) {
                    // A direct room's verification badge goes between its name and the expansion control.
                    37.0 + DM_BADGE_GAP + DM_BADGE_SIZE
                } else if self.expandable_tabs.contains(tab_id) {
                    // Include a 4px gap before the expansion control.
                    37.0
                } else {
                    9.0
                };
                // A tombstoned room's icon goes between the close button and the name, so the spacing moves the name over.
                // The name gets cut off to fit between the paddings, ignoring that spacing, so the right padding adds it too.
                let name_offset = if self.tombstoned_tabs.contains(tab_id) { TOMBSTONE_NAME_OFFSET } else { 0.0 };
                let title_width = utils::unwrapped_text_width(cx, &self.tab_title_measure, &room.display_name());
                let width = (38.0 + name_offset + title_width.ceil() + right).min(275.0);
                if !matches!(tab.walk.width, Size::Fixed(value) if value == width)
                    || tab.layout.padding.left != 38.0
                    || tab.layout.padding.right != right + name_offset
                    || tab.layout.spacing != name_offset
                {
                    tab.walk.width = Size::Fixed(width);
                    tab.layout.padding.left = 38.0;
                    tab.layout.padding.right = right + name_offset;
                    tab.layout.spacing = name_offset;
                    tab.redraw(cx);
                    changed = true;
                }
            }
        }
        changed
    }

    /// Draws the expand/collapse button (if the tab is expandable), plus a direct room's verification badge,
    /// on each visible joined room or thread tab.
    ///
    /// Call this after the dock is drawn (when each tab's position is known),
    /// so it can properly place each button in the right spot.
    /// Also restyles the overlaid buttons whenever their tab becomes active or inactive, or focused or unfocused.
    fn draw_tab_controls(
        &mut self,
        cx: &mut Cx2d,
        scope: &mut Scope,
        dock: &DockRef,
        rooms: &FxHashMap<LiveId, SelectedRoom>,
    ) {
        let previously_visible_tabs = std::mem::take(&mut self.visible_tabs);
        self.controls.retain(|tab_id, _| rooms.contains_key(tab_id));
        let Some(geometry) = dock.borrow().map(|dock| dock.compact_dump(cx)) else { return };
        let tab_bar_rects: FxHashMap<_, _> = geometry.tab_headers.iter().filter_map(|tab| {
            geometry.tabs.iter().find(|bar| bar.tabs_id == tab.tabs_id)
                .map(|bar| (tab.tab_id, bar.rect))
        }).collect();
        for (tab_id, room) in rooms {
            if !matches!(room, SelectedRoom::JoinedRoom { .. } | SelectedRoom::Thread { .. }) {
                continue;
            }
            let tab_widget = dock.tab_widget(*tab_id);
            let Some(tab) = tab_widget.borrow::<Tab>() else { continue };
            let Some(bar_rect) = tab_bar_rects.get(tab_id) else { continue };
            let rect = tab.area().rect(cx);
            let clip = rect.clip((bar_rect.pos, bar_rect.pos + bar_rect.size));
            if clip.size.x <= 0.0 || clip.size.y <= 0.0 {
                continue;
            }
            let is_active = tab.is_active();
            let is_focused = tab.is_current();
            let controls = self.controls.entry(*tab_id).or_insert_with(|| {
                let widget = cx.with_vm(|vm| WidgetRef::script_from_value(vm, self.room_tab_actions.as_object().into()));
                TabControls {
                    expand_button: widget.button(cx, ids!(expand_room_actions_button)),
                    collapse_button: widget.button(cx, ids!(collapse_room_actions_button)),
                    widget,
                    action_bar: None,
                    drawn_as: None,
                    dm_verification_badge: cx.with_vm(|vm| WidgetRef::script_from_value(vm, self.dm_verification_badge.as_object().into())),
                    dm_badge_drawn_as: None,
                    tombstone_icon: cx.with_vm(|vm| WidgetRef::script_from_value(vm, self.tombstone_icon.as_object().into())),
                }
            });
            let body = dock.item(*tab_id);
            let body_uid = body.widget_uid();
            if controls.action_bar.as_ref().is_none_or(|(uid, _)| *uid != body_uid) {
                controls.action_bar = Some((body_uid, body.room_action_bar(cx, ids!(room_actions))));
            }
            let expandable = self.expandable_tabs.contains(tab_id);
            let expanded = controls.action_bar.as_ref().is_some_and(|(_, action_bar)| action_bar.is_expanded());
            for (button, visible) in [(&controls.expand_button, expandable && !expanded), (&controls.collapse_button, expandable && expanded)] {
                // A hidden button never gets its hover-out, so we clear its hover as we hide it.
                if !visible && button.visible() {
                    button.reset_hover(cx);
                }
                button.set_visible(cx, visible);
            }
            if controls.drawn_as != Some((is_active, is_focused)) {
                controls.drawn_as = Some((is_active, is_focused));
                for mut button in [controls.expand_button.clone(), controls.collapse_button.clone()] {
                    if is_focused {
                        script_apply_eval!(cx, button, {
                            draw_icon +: {color: mod.widgets.COLOR_TEXT_ON_ACCENT}
                            draw_bg +: {color_hover: mod.widgets.COLOR_ROOM_TAB_BUTTON_BG_ACTIVE_HOVER, color_down: mod.widgets.COLOR_ROOM_TAB_BUTTON_BG_ACTIVE_DOWN}
                        });
                    } else if is_active {
                        script_apply_eval!(cx, button, {
                            draw_icon +: {color: mod.widgets.COLOR_DOCK_TAB_FG_ACTIVE_UNFOCUSED}
                            draw_bg +: {color_hover: mod.widgets.COLOR_ROOM_TAB_BUTTON_BG_HOVER, color_down: mod.widgets.COLOR_ROOM_TAB_BUTTON_BG_DOWN}
                        });
                    } else {
                        script_apply_eval!(cx, button, {
                            draw_icon +: {color: mod.widgets.ROOM_NAME_TEXT_COLOR}
                            draw_bg +: {color_hover: mod.widgets.COLOR_ROOM_TAB_BUTTON_BG_HOVER, color_down: mod.widgets.COLOR_ROOM_TAB_BUTTON_BG_DOWN}
                        });
                    }
                }
                // Red doesn't stand out against the focused tab's blue, so there it takes the tab's text color instead.
                let mut tombstone_icon = controls.tombstone_icon.widget(cx, ids!(icon));
                if is_focused {
                    script_apply_eval!(cx, tombstone_icon, { draw_icon +: {color: mod.widgets.COLOR_TEXT_ON_ACCENT} });
                } else {
                    script_apply_eval!(cx, tombstone_icon, { draw_icon +: {color: mod.widgets.COLOR_FG_DANGER_RED} });
                }
                controls.dm_verification_badge.as_user_verification_badge().set_on_accent(cx, is_focused);
            }
            let controls_rect = Rect {
                pos: dvec2(rect.pos.x + rect.size.x - 33.0, rect.pos.y),
                size: dvec2(30.0, rect.size.y),
            };
            cx.push_clip_rect(clip);
            controls.widget.draw_walk_all(cx, scope, Walk::abs_rect(controls_rect));
            if let Some(state) = self.dm_badge_states.get(tab_id) {
                if controls.dm_badge_drawn_as != Some(*state) {
                    controls.dm_badge_drawn_as = Some(*state);
                    controls.dm_verification_badge.as_user_verification_badge().show_state(cx, Some(*state));
                }
                let badge_rect = Rect {
                    pos: dvec2(rect.pos.x + rect.size.x - 37.0 - DM_BADGE_SIZE, rect.pos.y + (rect.size.y - DM_BADGE_SIZE) * 0.5),
                    size: dvec2(DM_BADGE_SIZE, DM_BADGE_SIZE),
                };
                controls.dm_verification_badge.draw_walk_all(cx, scope, Walk::abs_rect(badge_rect));
            }
            // A new tab's first frame doesn't have room for the icon yet.
            if self.tombstoned_tabs.contains(tab_id) && tab.layout.spacing == TOMBSTONE_NAME_OFFSET {
                let icon_rect = Rect {
                    // The close button ends 4px before the left padding does.
                    pos: dvec2(rect.pos.x + tab.layout.padding.left - 4.0, rect.pos.y + (rect.size.y - TOMBSTONE_ICON_SIZE) * 0.5),
                    size: dvec2(TOMBSTONE_ICON_SIZE, TOMBSTONE_ICON_SIZE),
                };
                controls.tombstone_icon.draw_walk_all(cx, scope, Walk::abs_rect(icon_rect));
            }
            cx.pop_clip_rect();
            self.visible_tabs.push(*tab_id);
        }
        // A tab that scrolled out of the tab bar never gets its buttons' hover-outs either.
        for tab_id in previously_visible_tabs.iter().filter(|tab_id| !self.visible_tabs.contains(*tab_id)) {
            if let Some(controls) = self.controls.get(tab_id) {
                controls.expand_button.reset_hover(cx);
                controls.collapse_button.reset_hover(cx);
            }
        }
    }

}

/// A tab's expand/collapse buttons and the widgets we check on every draw,
/// all found once so we don't have to look them up again.
struct TabControls {
    widget: WidgetRef,
    expand_button: ButtonRef,
    collapse_button: ButtonRef,
    /// The room's action bar, and the uid of the tab body we found it in.
    action_bar: Option<(WidgetUid, RoomActionBarRef)>,
    drawn_as: Option<(bool, bool)>,
    dm_verification_badge: WidgetRef,
    dm_badge_drawn_as: Option<UserVerificationState>,
    tombstone_icon: WidgetRef,
}

/// The size of a direct room tab's verification badge, and the gap between it and the room name.
const DM_BADGE_SIZE: f64 = 15.0;
const DM_BADGE_GAP: f64 = 5.0;
/// The size of a tombstoned room tab's icon, which goes right after the close button,
/// and how far it moves the room name over, which gives the icon the same space on both sides.
const TOMBSTONE_ICON_SIZE: f64 = 15.0;
const TOMBSTONE_NAME_OFFSET: f64 = 20.5;

/// State that allows dock tabs to "own" FingerDown drag hits that start on their buttons,
/// while still only activating those buttons upon FingerUp.
#[derive(Default)]
struct TabButtonInteraction {
    pressed: Option<PressedTabButton>,
    hovered_button_tab: Option<WidgetRef>,
}

struct PressedTabButton {
    tab: WidgetRef,
    button: Option<ButtonRef>,
    close_action: Option<Action>,
    original_area: Area,
    original_rect: Rect,
}

impl PressedTabButton {
    fn reset(&self, cx: &mut Cx) {
        if let Some(button) = &self.button {
            button.reset_hover(cx);
        }
    }
}

impl TabButtonInteraction {
    fn sync_button_hover(&mut self, cx: &mut Cx, event: &Event, dock: &DockRef, buttons: &[(LiveId, ButtonRef)]) {
        let hovered = match event {
            Event::MouseMove(_) => buttons.iter().find_map(|(tab_id, b)| {
                (b.visible() && !b.area().is_empty() && event.pointer_claimed_area() == b.area())
                    .then(|| dock.tab_widget(*tab_id))
            }),
            Event::MouseLeave(_) | Event::WindowLostFocus(_) | Event::WindowGeomChange(_)
            | Event::ClearHover => None,
            _ => return,
        };
        if let Some(previous) = self.hovered_button_tab.take() {
            let still_inside = matches!(event, Event::MouseMove(mouse)
                if previous.area().clipped_rect(cx).contains(mouse.abs));
            if !still_inside && let Some(mut tab) = previous.borrow_mut::<Tab>() {
                tab.animator_play(cx, ids!(hover.off));
            }
        }
        if let Some(widget) = &hovered && let Some(mut tab) = widget.borrow_mut::<Tab>() {
            // Buttons overlaid atop the tab will handle the hover before the tab gets to handle it,
            // so we have to watch for that and ensure that the tab doesn't hover out when that button hovers in.
            tab.animator_play(cx, ids!(hover.on));
        }
        self.hovered_button_tab = hovered;
    }

    /// Updates the button press we're waiting to release.
    ///
    /// Call this before the dock and buttons handle the given event, so that
    /// we have the opportunity to cancel the button click if the mouse/finger moved too far,
    /// or if a long press occurred or the button press was otherwise interrupted.
    ///
    /// If a proper button click occurred (and was released) over the button,
    /// this will give the pointer capture back to the button so it receives FingerUp
    /// and emits a click event as normal.
    ///
    /// For a tab close request, this also emits the saved close action.
    pub fn update_pending_button_press(&mut self, cx: &mut Cx, event: &Event) {
        let Some(mut pressed) = self.pressed.take() else { return };
        let tab_area = pressed.tab.area();
        if !cx.fingers.is_area_captured(tab_area)
            || matches!(event, Event::Scroll(_) | Event::KeyDown(_) | Event::MouseLeave(_)
                | Event::WindowLostFocus(_) | Event::WindowClosed(_) | Event::WindowGeomChange(_)
                | Event::Drag(_) | Event::Drop(_) | Event::DragEnd)
        {
            pressed.reset(cx);
            return;
        }
        match event.hits(cx, tab_area) {
            Hit::FingerMove(e) if e.move_distance() >= TAP_COUNT_DISTANCE => {
                // Cancel upon finger/mouse mvmt, even if it doesn't actually result in a tab drag-n-drop.
                pressed.reset(cx);
            }
            Hit::FingerLongPress(_) => pressed.reset(cx),
            Hit::FingerUp(e) => {
                let button_area = pressed.button.as_ref().map_or(pressed.original_area, |b| b.area());
                let button_rect = pressed.button.as_ref().map_or(pressed.original_rect, |b| b.area().clipped_rect(cx));
                // This is similar to `was_tap()` but doesn't check TAP_COUNT_TIME, so we don't use it.
                if !e.is_sweep && !e.has_long_press_occurred
                    && (e.abs - e.abs_start).length() < TAP_COUNT_DISTANCE
                    && button_rect.contains(e.abs)
                    && cx.switch_finger_capture(tab_area, button_area, Area::Empty)
                {
                    // The native tab-close button doesn't work like regular buttons unfortunately,
                    // so we capture the "tab close" action it emits and re-add it to the actions here.
                    if let Some(action) = pressed.close_action.take() {
                        cx.extend_actions(vec![action]);
                    }
                } else {
                    pressed.reset(cx);
                }
            }
            _ => self.pressed = Some(pressed),
        }
    }

    /// Handles new button presses and saves tab close requests until mouse/finger up (release).
    ///
    /// Call this after the dock and buttons have handled the given event,
    /// and also pass in the actions they emitted.
    /// This also keeps the tab hovered while any of its buttons are hovered.
    pub fn process_tab_button_actions(
        &mut self,
        cx: &mut Cx,
        event: &Event,
        dock: &DockRef,
        buttons: &[(LiveId, ButtonRef)],
        actions: ActionsBuf,
    ) {
        self.sync_button_hover(cx, event, dock, buttons);
        for (tab_id, button) in buttons {
            // Buttons will gobble up a middle mouse button click without emitting any actions,
            // so we have to specifically check for those here.
            // Should prob just fix that in Makepad's button widget...
            let was_middle_clicked = || {
                matches!(event, Event::MouseDown(e) if e.button.is_middle())
                    && button.visible()
                    && !button.area().is_empty()
                    && event.pointer_claimed_area() == button.area()
            };
            if button.pressed(&actions) || was_middle_clicked() {
                let tab = dock.tab_widget(*tab_id);
                let original_area = button.area();
                if cx.switch_finger_capture(original_area, tab.area(), Area::Empty) {
                    if let Some(old) = self.pressed.take() {
                        old.reset(cx);
                    }
                    self.pressed = Some(PressedTabButton {
                        tab,
                        button: Some(button.clone()),
                        close_action: if was_middle_clicked() {
                            Some(Box::new(WidgetAction {
                                widget_uid: dock.widget_uid(),
                                data: None,
                                action: Box::new(DockAction::TabCloseWasPressed(*tab_id)),
                                group: None,
                            }))
                        } else { None },
                        original_area,
                        original_rect: original_area.clipped_rect(cx),
                    });
                }
            }
        }
        for action in actions {
            let widget_action = action.as_widget_action();
            if widget_action.is_some_and(|a| a.widget_uid == dock.widget_uid())
                && let DockAction::TabCloseWasPressed(tab_id) = widget_action.cast()
                && let original_area = event.pointer_claimed_area()
                && !original_area.is_empty()
                && matches!(event.hits(cx, original_area), Hit::FingerDown(_))
            {
                let tab = dock.tab_widget(tab_id);
                if cx.switch_finger_capture(original_area, tab.area(), Area::Empty) {
                    if let Some(old) = self.pressed.take() { old.reset(cx); }
                    self.pressed = Some(PressedTabButton {
                        tab,
                        button: None,
                        close_action: Some(action),
                        original_area,
                        original_rect: original_area.clipped_rect(cx),
                    });
                    continue;
                }
            }
            cx.extend_actions(vec![action]);
        }
    }
}
