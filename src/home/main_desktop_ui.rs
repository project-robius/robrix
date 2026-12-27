use makepad_widgets::*;
use ruma::{OwnedEventId, OwnedRoomId};
use rustc_hash::FxHashMap;
use tokio::sync::Notify;
use std::{collections::{HashMap, HashSet}, sync::Arc};

use crate::{app::{AppState, AppStateAction, SavedDockState, SelectedRoom}, home::{home_screen::ScreenRestoredAction, nav_history::{GoBackAction, GoForwardAction, NavHistory, can_show}, navigation_tab_bar::{NavigationBarAction, SelectedTab}, rooms_list::RoomsListRef, space_lobby::SpaceLobbyScreenWidgetRefExt}, shared::speech_text_input::cancel_all_dictation, sliding_sync::TimelineKind, space_service_sync::SpaceRoomListAction, utils::RoomNameId};
use super::{invite_modal::InviteModalAction, invite_screen::InviteScreenWidgetRefExt, room_pane_screen::{RoomPaneScreenAction, RoomPaneScreenWidgetRefExt}, room_screen::{NavigateToLinkAction, RoomScreenRef, RoomScreenWidgetRefExt}, rooms_list::{AcceptedInviteKind, RoomsListAction}, rooms_sidebar_toggle::{CollapsibleRoomsSideBar, ToggleRoomsSideBarAction}, spaces_bar::SpacesBarAction};
use crate::{logout::logout_confirm_modal::LogoutAction, room::{pinned_messages_list::PinnedMessagesListAction, room_action_bar::{RoomActionBarAction, RoomActionBarWidgetRefExt}, room_pane, room_tab_hover_card::RoomTabHoverCardWidgetExt, room_tabs::RoomTabs}};

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*


    mod.widgets.MainDesktopUI = #(MainDesktopUI::register_widget(vm)) {
        flow: Overlay
        // For the tab hover card, like our parent `home_page`.
        clip_x: false, clip_y: false

        room_tabs: mod.widgets.RoomTabs {}

        dock := mod.widgets.RobrixDock {
            width: Fill,
            height: Fill,
            padding: 0,
            spacing: 0,
            margin: 0

            tab_bar +: {
                CloseableTab := mod.widgets.RobrixTab { closeable: true }
                PermanentTab := mod.widgets.RobrixTab { closeable: false, width: Fit, padding: 9 }
            }


            root := DockSplitter {
                axis: SplitterAxis.Horizontal
                align: SplitterAlign.FromA(300.0)
                a: @rooms_sidebar_tabs
                b: @main_tabs
            }

            // This is a "fixed" tab with no header that cannot be closed.
            rooms_sidebar_tabs := DockTabs{
                tabs: [@rooms_sidebar_tab]
                selected: 0
                hide_tab_bar: true
            }

            // When the Home tab is the only tab, it's shown without a tab bar as the dock's empty state.
            main_tabs := DockTabs{
                tabs: [@home_tab]
                selected: 0
                hide_tab_bar: true
            }

            rooms_sidebar_tab := DockTab {
                kind: @rooms_sidebar // this template is defined below.
                template: @PermanentTab
            }

            home_tab := DockTab{
                name: "Home"
                kind: @welcome_screen
                template: @CloseableTab
            }

            // Below are the templates of widgets that can be created within dock tabs.
            rooms_sidebar := mod.widgets.RoomsSideBar {}
            welcome_screen := mod.widgets.WelcomeScreen {}
            room_screen := mod.widgets.RoomScreen {}
            invite_screen := mod.widgets.InviteScreen {}
            space_lobby_screen := mod.widgets.SpaceLobbyScreen {}
            room_pane_screen := mod.widgets.RoomPaneScreen {}
        }

        // this is a hover card that appears when the user hovers over a room tab in the dock,
        // showing the full room name and avatar. (inspired by web browser tab hover cards)
        room_tab_hover := mod.widgets.RoomTabHoverCard {}
    }
}

#[derive(Script, Widget)]
pub struct MainDesktopUI {
    #[deref]
    view: View,

    #[live] room_tabs: RoomTabs,

    /// The default layout that should be loaded into the dock
    /// when there is no previously-saved content to restore.
    /// This is a Rust-level instance of the dock content defined in the above live DSL.
    #[rust] default_layout: SavedDockState,

    /// The rooms that are currently open, keyed by the LiveId of their tab.
    #[rust] open_rooms: FxHashMap<LiveId, SelectedRoom>,

    /// The order in which room/thread tabs were last viewed,
    /// from oldest at the front to most recent at the end.
    #[rust] room_order: Vec<SelectedRoom>,

    /// The most recently selected room, used to prevent re-selecting the same room in Dock
    /// which would trigger redraw of whole Widget.
    #[rust] most_recently_selected_room: Option<SelectedRoom>,

    /// The tab that was selected before the current one,
    /// which is shown in the tab bar if the current tab is closed or dragged out.
    #[rust] previously_selected_tab: Option<LiveId>,

    /// The ID of the currently-selected space, if any.
    ///
    /// This determines which set of rooms this dock is currently showing.
    /// If `None`, we're displaying the main home view of all rooms from any space.
    #[rust] selected_space: Option<OwnedRoomId>,

    /// Whether we've loaded (or asked to load) the dock from the saved dock state.
    ///
    /// When switching from mobile view mode to desktop, we restore the saved app state to the UI.
    /// * If false, this widget loads the dock before handling its first event,
    ///   or emits an action to load it upon its first draw, whichever comes first.
    /// * If true, this widget proceeds to draw the desktop UI as normal.
    #[rust] is_dock_loaded: bool,

    /// Lets the go-back gesture go back in the nav history; child overlays take priority.
    #[rust] cancel_scope: Option<CancelScope>,

    #[rust] rooms_sidebar: CollapsibleRoomsSideBar,
}

impl ScriptHook for MainDesktopUI {
    fn on_after_new(&mut self, vm: &mut ScriptVm) {
        vm.with_cx_mut(|cx| {
            self.default_layout = self.save_dock_state(cx);
        });
    }
}
impl Widget for MainDesktopUI {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        // It's possible for this widget to receive events before its first draw,
        // so we load the saved dock first in order for actions/events to apply to
        // the saved dock state instead of applying to a default state
        // that would then overwrite the saved one.
        if !self.is_dock_loaded && cx.has_global::<RoomsListRef>() {
            self.is_dock_loaded = true;
            self.selected_space = cx.get_global::<RoomsListRef>().get_selected_space_id();
            let app_state = scope.data.get_mut::<AppState>().unwrap();
            self.restore_dock(cx, app_state);
        }

        self.rooms_sidebar.handle_event(cx, event);
        self.widget_match_event(cx, event, scope); // invokes `WidgetMatchEvent` impl
        self.room_tabs.handle_event(cx, event, scope, &mut self.view, &self.open_rooms);

        // The back gesture results in navigating back to the previous spot in nav history.
        // The mouse's back button is treated like the go-back gesture, so any overlay view
        // will "own" (consume) the go-back event before this code can do so here.
        if self.cancel_scope.as_ref().is_some_and(|s| cx.owns_cancel(s))
            && (matches!(event, Event::BackPressed { .. }) || matches!(event, Event::MouseUp(e) if e.button.is_back()))
        {
            let app_state = scope.data.get_mut::<AppState>().unwrap();
            if let Some(Some(previous_screen)) = app_state.nav_history.previous_place(self.most_recently_selected_room.as_ref(), 1, can_show(cx))
                && (event.back_pressed() || matches!(event, Event::MouseUp(e) if e.button.is_back()))
            {
                self.go_back_to(cx, &mut app_state.nav_history, 1, previous_screen);
            }
        }
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        if !self.is_dock_loaded && cx.has_global::<RoomsListRef>() {
            // When switching from mobile view mode to desktop, we need to restore the state
            // of this widget, which we get from the `AppState` passed down via `scope`.
            // This includes the currently selected space, which we get from the RoomsList widget.
            // We must set `selected_space` first before the load operation occurs, in order for
            // the proper space-specific instance of the saved dock UI layout/state to be selected.
            self.selected_space = cx.get_global::<RoomsListRef>().get_selected_space_id();
            cx.action(MainDesktopUiAction::LoadDockFromAppState);
            self.is_dock_loaded = true;
        }
        self.room_tabs.draw_walk(cx, scope, walk, &mut self.view, &self.open_rooms)
    }
}

impl MainDesktopUI {
    /// Moves or adds the given room the the end of the `room_order`, the most recent spot.
    fn mark_room_as_recent(&mut self, room: &SelectedRoom) {
        self.room_order.retain(|sr| sr != room);
        self.room_order.push(room.clone());
    }

    /// Selects the tab for the given `room`, or the home tab if `None`.
    ///
    /// If the home tab isn't open, this opens it right after the current tab.
    /// Updates the room order, current selection, and app state.
    fn select_room(&mut self, cx: &mut Cx, room: Option<SelectedRoom>) {
        let dock = self.view.dock(cx, ids!(dock));
        let current_tab_id = self.most_recently_selected_room.as_ref()
            .map_or(id!(home_tab), SelectedRoom::tab_id);
        let new_tab_id = room.as_ref().map_or(id!(home_tab), SelectedRoom::tab_id);
        if new_tab_id != current_tab_id {
            self.previously_selected_tab = Some(current_tab_id);
            cancel_all_dictation();
            dock.item(current_tab_id).as_room_screen().cancel_pending_actions();
            dock.item(new_tab_id).as_room_screen().mark_as_opened(cx);
        }
        if let Some(room) = room {
            dock.select_tab(cx, room.tab_id());
            self.mark_room_as_recent(&room);
            cx.action(AppStateAction::RoomFocused(room.clone()));
            self.most_recently_selected_room = Some(room);
        } else {
            if dock.find_tab_bar_of_tab(id!(home_tab)).is_none()
                && self.create_tab_after_current_tab(cx, &dock, id!(home_tab), id!(welcome_screen), "Home".to_string(), id!(CloseableTab)).is_none()
            {
                error!("BUG: failed to create the Home tab");
            }
            dock.select_tab(cx, id!(home_tab));
            // While the Home tab is the only tab, we hide its tab bar to show it as the dock's empty state.
            if let Some((tab_bar, _)) = dock.find_tab_bar_of_tab(id!(home_tab)) {
                dock.set_tab_bar_hidden(cx, tab_bar, self.open_rooms.is_empty());
            }
            cx.action(AppStateAction::FocusNone);
            self.most_recently_selected_room = None;
        }
    }

    /// Focuses on a room if it is already open, otherwise creates a new tab for the room.
    fn focus_or_create_tab(&mut self, cx: &mut Cx, room: SelectedRoom) {
        // If the room to select is already created and focused, we only need to clear its unread flag.
        if self.most_recently_selected_room.as_ref().is_some_and(|sr| sr == &room) {
            if matches!(room, SelectedRoom::RoomPane { .. }) {
                // A pane that was popped out into a focused dock tab needs to be initialized.
                self.init_tab_if_needed(cx, room.tab_id());
            }
            self.view.dock(cx, ids!(dock)).item(room.tab_id()).as_room_screen().mark_as_opened(cx);
            return;
        }

        let dock = self.view.dock(cx, ids!(dock));

        // If the room is already open, select (jump to) its existing tab
        let room_tab_id = room.tab_id();
        if self.open_rooms.contains_key(&room_tab_id) {
            self.select_room(cx, Some(room));
            // Lazily initialize the tab's widget if it was deferred during dock restoration.
            self.init_tab_if_needed(cx, room_tab_id);
            cx.action(MainDesktopUiAction::SaveDockIntoAppState);
            return;
        }

        // Create a new tab for the room
        let new_tab_widget = self.create_tab_after_current_tab(
            cx,
            &dock,
            room_tab_id,
            room.dock_kind(),
            room.display_name(),
            RoomTabs::tab_template(&room),
        );

        // if the tab was created, set the room screen
        if let Some(new_widget) = new_tab_widget {
            match &room {
                SelectedRoom::JoinedRoom { room_name_id }  => {
                    new_widget.as_room_screen().set_displayed_room(
                        cx,
                        room_name_id,
                        None,
                    );
                }
                SelectedRoom::Thread { room_name_id, thread_root_event_id } => {
                    new_widget.as_room_screen().set_displayed_room(
                        cx,
                        room_name_id,
                        Some(thread_root_event_id.clone()),
                    );
                }
                SelectedRoom::InvitedRoom { room_name_id } => {
                    new_widget.as_invite_screen().set_displayed_invite(
                        cx,
                        room_name_id,
                    );
                }
                SelectedRoom::Space { space_name_id } => {
                    new_widget.as_space_lobby_screen().set_displayed_space(
                        cx,
                        space_name_id,
                    );
                }
                SelectedRoom::RoomPane { room_name_id, kind } => {
                    new_widget.as_room_pane_screen().set_displayed(cx, room_name_id, kind.clone());
                }
            }
            cx.action(MainDesktopUiAction::SaveDockIntoAppState);
            let is_first_room = self.open_rooms.is_empty();
            self.open_rooms.insert(room_tab_id, room.clone());
            self.select_room(cx, Some(room));
            // The first room's tab replaces the Home tab, which was just the dock's empty state.
            if is_first_room {
                dock.close_tab_preserving_item(cx, id!(home_tab));
            }
        } else {
            error!("BUG: failed to create tab for {room:?}");
        }
    }

    /// Creates and selects a new tab right after the current tab,
    /// or at the end of the main tab bar if the current tab isn't in the dock.
    fn create_tab_after_current_tab(
        &self,
        cx: &mut Cx,
        dock: &DockRef,
        tab_id: LiveId,
        kind: LiveId,
        name: String,
        template: LiveId,
    ) -> Option<WidgetRef> {
        let current_tab_id = self.most_recently_selected_room.as_ref()
            .map_or(id!(home_tab), SelectedRoom::tab_id);
        let (tab_bar, insert_after) = dock.find_tab_bar_of_tab(current_tab_id)
            .map_or((id!(main_tabs), None), |(tab_bar, index)| (tab_bar, Some(index)));
        // A lone Home tab has no tab bar, but the new tab needs one.
        dock.set_tab_bar_hidden(cx, tab_bar, false);
        // This reuses the Home tab's body that we kept when we last closed it.
        let new_tab_widget = dock.create_tab(cx, tab_bar, tab_id, kind, name, template, insert_after);
        dock.select_tab(cx, tab_id);
        new_tab_widget
    }

    /// Like [`Self::focus_or_create_tab()`], but if the given screen and the current screen
    /// are popped-out panes that share a spot, the given screen's tab takes the current tab's spot.
    fn focus_or_create_tab_in_place(&mut self, cx: &mut Cx, screen: SelectedRoom) {
        let Some(current_screen) = self.most_recently_selected_room.clone()
            .filter(|current_screen| room_pane::share_spot(current_screen, &screen))
        else {
            self.focus_or_create_tab(cx, screen);
            return;
        };
        let saved = self.view.dock(cx, ids!(dock)).item(current_screen.tab_id()).as_room_pane_screen().save_state();
        // A new tab goes right after the current tab, which we then close.
        self.focus_or_create_tab(cx, screen.clone());
        self.close_tab(cx, current_screen.tab_id());
        room_pane::keep_replaced_state(&current_screen, &screen, saved);
    }

    /// Shows the given screen, such that going back from it will return to the current screen.
    fn navigate_to_screen(&mut self, cx: &mut Cx, nav_history: &mut NavHistory, screen: SelectedRoom) {
        if self.most_recently_selected_room.as_ref() != Some(&screen) {
            nav_history.record_navigation_from(self.most_recently_selected_room.clone());
        }
        self.focus_or_create_tab_in_place(cx, screen);
    }

    /// Goes back N `steps` in the nav history from the current screen to its `previous_screen`.
    fn go_back_to(&mut self, cx: &mut Cx, nav_history: &mut NavHistory, steps: usize, previous_screen: SelectedRoom) {
        let current_screen = self.most_recently_selected_room.clone();
        nav_history.record_going_back_from(current_screen.clone(), steps, can_show(cx));
        // We show the previous place first so that if its tab was closed,
        // its new tab takes the current tab's spot.
        self.focus_or_create_tab_in_place(cx, previous_screen);
        // Going back from a thread closes its tab; going forward to it will reopen it again.
        if let Some(thread @ SelectedRoom::Thread { .. }) = current_screen {
            self.close_tab(cx, thread.tab_id());
        }
        self.redraw(cx);
        cx.action(MainDesktopUiAction::SaveDockIntoAppState);
    }

    /// Focuses or creates the tab for the given timeline, and then jumps to the given event in it.
    fn show_timeline_and_jump_to_event(
        &mut self,
        cx: &mut Cx,
        nav_history: &mut NavHistory,
        room_name_id: &RoomNameId,
        timeline_kind: &TimelineKind,
        event_id: OwnedEventId,
        description: String,
    ) {
        self.show_timeline(cx, nav_history, room_name_id, timeline_kind)
            .jump_to_event_when_shown(cx, timeline_kind, event_id, description);
    }

    /// Focuses or creates the tab for the given timeline, and returns the screen in it.
    fn show_timeline(
        &mut self,
        cx: &mut Cx,
        nav_history: &mut NavHistory,
        room_name_id: &RoomNameId,
        timeline_kind: &TimelineKind,
    ) -> RoomScreenRef {
        let screen = room_pane::timeline_screen(room_name_id, timeline_kind);
        // If the room is open already, use its existing tab (which knows the room name).
        let screen = self.open_rooms.get(&screen.tab_id()).cloned().unwrap_or(screen);
        let tab_id = screen.tab_id();
        self.navigate_to_screen(cx, nav_history, screen);
        self.view.dock(cx, ids!(dock)).item(tab_id).as_room_screen()
    }

    /// Closes a tab in the dock and selects the next most recently viewed tab.
    /// Returns the screen that the closed tab was showing.
    fn close_tab(&mut self, cx: &mut Cx, tab_id: LiveId) -> Option<SelectedRoom> {
        let dock = self.view.dock(cx, ids!(dock));
        // Closing the current Home tab selects the most recent room like any other tab,
        // but the Home tab can't be closed while it's the only tab, since then it's the dock's empty state.
        if tab_id == id!(home_tab) {
            let recent_room = self.room_order.last().cloned()?;
            if self.most_recently_selected_room.is_none() {
                self.select_room(cx, Some(recent_room));
            }
            dock.close_tab_preserving_item(cx, tab_id);
            self.init_all_visible_tabs(cx);
            return None;
        }

        let Some(room_being_closed) = self.open_rooms.remove(&tab_id) else {
            // This shouldn't happen (the tab should always be in the set of open rooms),
            // but we still need to handle it gracefully.
            dock.close_tab(cx, tab_id);
            self.init_all_visible_tabs(cx);
            return None;
        };
        // If we're closing a thread timeline, free up its resources & bkgd async tasks.
        room_being_closed.drop_resources(cx);
        self.room_order.retain(|sr| sr != &room_being_closed);

        let is_active_tab = self.most_recently_selected_room.as_ref() == Some(&room_being_closed);
        let room_to_select = if is_active_tab {
            self.room_order.last().cloned()
        } else {
            self.most_recently_selected_room.clone()
        };

        // Makepad's dock chooses an adjacent tab by itself, so we have to override that.
        // We do so before closing this tab, so if it's the last one, the Home tab takes its spot.
        self.select_room(cx, room_to_select);
        dock.close_tab(cx, tab_id);

        self.init_all_visible_tabs(cx);
        Some(room_being_closed)
    }

    /// Closes all tabs
    pub fn close_all_tabs(&mut self, cx: &mut Cx) {
        let dock = self.view.dock(cx, ids!(dock));
        // Clear tab-related dock UI state.
        let open_rooms = std::mem::take(&mut self.open_rooms);
        self.room_order.clear();
        // Selecting Home before closing the other tabs lets its tab take their place.
        self.select_room(cx, None);
        for (tab_id, room) in open_rooms {
            room.drop_resources(cx);
            dock.close_tab(cx, tab_id);
        }
        cx.action(MainDesktopUiAction::SaveDockIntoAppState);
    }

    /// Replaces an invite with a joined room or space in the dock.
    fn replace_invite_with_joined(
        &mut self,
        cx: &mut Cx,
        room_name_id: &RoomNameId,
        is_space: bool,
    ) {
        let joined = SelectedRoom::to_joined(room_name_id.clone(), is_space);
        let dock = self.view.dock(cx, ids!(dock));
        // A room we left and then got invited back to might still be open in its own room screen.
        if matches!(self.open_rooms.get(&joined.tab_id()), Some(SelectedRoom::InvitedRoom { .. }))
            && let Some((new_widget, _)) = dock.replace_tab(
                cx,
                joined.tab_id(),
                joined.dock_kind(),
                Some(joined.display_name()),
                false,
            )
        {
            match is_space {
                true => new_widget.as_space_lobby_screen()
                    .set_displayed_space(cx, joined.room_name()),
                false => new_widget.as_room_screen()
                    .set_displayed_room(cx, joined.room_name(), None),
            }

            // Note: don't return here. Whether or not this invited room is opened in a tab,
            // we still need to upgrade its SelectedRoom instance, so fall through below.
        }

        self.upgrade_open_invites(cx, room_name_id, is_space);
    }

    /// Replaces all invited `SelectedRoom` instances for this room/space with the
    /// equivalent joined variant for this room/space.
    ///
    /// Also emits an action to instruct AppState to update itself accordingly.
    fn upgrade_open_invites(&mut self, cx: &mut Cx, room_name_id: &RoomNameId, is_space: bool) {
        for selected_room in self.most_recently_selected_room.iter_mut()
            .chain(self.room_order.iter_mut())
            .chain(self.open_rooms.values_mut())
        {
            selected_room.upgrade_invite_to_joined(room_name_id.room_id(), is_space);
        }
        cx.action(AppStateAction::UpgradedInviteToJoinedRoom {
            room_id: room_name_id.room_id().clone(),
            is_space,
        });
    }

    /// Saves the current dock's state and then loads the given space's dock (or the main dock).
    fn switch_dock_to_space(
        &mut self,
        cx: &mut Cx,
        app_state: &mut AppState,
        new_space: Option<OwnedRoomId>,
    ) {
        self.save_dock_state_to(cx, app_state);
        self.selected_space = new_space;
        // The other dock's screens aren't in this dock, so we start a fresh nav history.
        app_state.nav_history.clear();
        self.load_dock_state_from(cx, app_state);
        self.save_visible_rooms_to(cx, app_state);
    }

    /// Saves a copy of the current UI state of the dock into the given app state,
    /// properly accounting for which space is currently selected.
    fn save_dock_state_to(&mut self, cx: &mut Cx, app_state: &mut AppState) {
        let saved_dock_state = self.save_dock_state(cx);
        if let Some(space_id) = self.selected_space.as_ref() {
            app_state.saved_dock_state_per_space.insert(
                space_id.clone(),
                saved_dock_state,
            );
        } else {
            app_state.saved_dock_state_home = saved_dock_state;
        }
        self.save_visible_rooms_to(cx, app_state);
    }

    fn save_visible_rooms_to(&self, cx: &mut Cx, app_state: &mut AppState) {
        let dock = self.view.dock(cx, ids!(dock));
        let Some(mut dock) = dock.borrow_mut() else { return };
        let visible_rooms: Vec<_> = dock.visible_items()
            .filter_map(|(tab_id, _)| self.open_rooms.get(&tab_id).cloned())
            .collect();
        for hidden_room in app_state.visible_dock_rooms.iter().filter(|room| !visible_rooms.contains(room)) {
            if let Some(screen) = dock.item(hidden_room.tab_id()) {
                screen.as_room_screen().on_timeline_left();
            }
        }
        app_state.set_visible_dock_rooms(cx, visible_rooms);
    }

    /// An inner function that creates a `SavedDockState` from the current contents of this widget. 
    fn save_dock_state(&self, cx: &mut Cx) -> SavedDockState {
        let dock = self.view.dock(cx, ids!(dock));
        let mut dock_items = dock.clone_state().unwrap_or_default();
        self.rooms_sidebar.save_state(&mut dock_items);
        SavedDockState {
            dock_items,
            open_rooms: self.open_rooms.clone(),
            room_order: self.room_order.clone(),
            selected_room: self.most_recently_selected_room.clone(),
        }
    }

    /// Loads the saved dock, but keeps showing the current screen within it.
    fn restore_dock(&mut self, cx: &mut Cx, app_state: &mut AppState) {
        // If we just switched from mobile view mode, we want to keep showing
        // the same screen that the mobile view was showing:
        // either a room/thread/etc, or the rooms list (which becomes the home/welcome tab).
        // If there's no nav history at all, we show the saved tab instead.
        let shown_screen = app_state.selected_room.clone();
        let is_home_shown = shown_screen.is_none()
            && !(app_state.nav_history.back.is_empty() && app_state.nav_history.forward.is_empty());
        self.load_dock_state_from(cx, app_state);
        if let Some(shown_screen) = shown_screen {
            self.focus_or_create_tab(cx, shown_screen);
        } else if is_home_shown {
            self.select_room(cx, None);
        }
        app_state.set_selected_room(cx, self.most_recently_selected_room.clone());
        self.save_visible_rooms_to(cx, app_state);
        // We hold this scope for as long as we exist, so modals opened later take precedence.
        if self.cancel_scope.is_none() {
            self.cancel_scope = Some(self.begin_cancel_scope_for(cx, CancelScopeKind::Back));
        }
        cx.action(ScreenRestoredAction);
    }

    /// Loads and populates the dock from the saved dock state for the currently-selected space.
    ///
    /// If the saved state is empty (has no open rooms), we use the default dock layout
    /// defined in the DSL: one splitter with the RoomsList on the left and a Welcome tab on the right.
    fn load_dock_state_from(&mut self, cx: &mut Cx, app_state: &mut AppState) {
        let dock = self.view.dock(cx, ids!(dock));

        let saved_ref: Option<&SavedDockState> = if let Some(ss) = self.selected_space.as_ref() {
            app_state.saved_dock_state_per_space.get(ss)
        } else {
            Some(&app_state.saved_dock_state_home)
        };
        let space_label = self.selected_space.as_ref()
            .map(|s| format!("space {s}"))
            .unwrap_or_else(|| "home".to_string());
        let (to_restore, recreate_from_room_order): (SavedDockState, Option<Vec<SelectedRoom>>) =
            match saved_ref {
                None => (self.default_layout.clone(), None),
                Some(sds) if sds.open_rooms.is_empty()
                    && sds.room_order.is_empty()
                    && sds.selected_room.is_none() => (self.default_layout.clone(), None),
                Some(sds) => {
                    let mut candidate = sds.clone();
                    match dock_state_repair::validate_and_repair_dock_state(&mut candidate) {
                        Ok(false) => (candidate, None),
                        Ok(true) => {
                            log!("Repaired corrupt saved dock state for {space_label}.");
                            // Update the app state with the repaired dock state to ensure that
                            // the next save operation will persist valid state to storage.
                            if let Some(ss) = self.selected_space.as_ref() {
                                app_state.saved_dock_state_per_space.insert(ss.clone(), candidate.clone());
                            } else {
                                app_state.saved_dock_state_home = candidate.clone();
                            }
                            (candidate, None)
                        }
                        Err(reason) => {
                            error!(
                                "Saved dock state for {space_label} is unrepairable ({reason}); \
                                 falling back to default layout and re-adding tabs from saved room_order."
                            );
                            let original_selected = sds.selected_room.clone();
                            let original_order = sds.room_order.clone();
                            let mut fallback = self.default_layout.clone();
                            fallback.selected_room = original_selected;
                            (fallback, Some(original_order))
                        }
                    }
                }
            };

        let SavedDockState { mut dock_items, open_rooms, room_order, selected_room } = to_restore;
        let has_permanent_home_tab = matches!(
            dock_items.get(&id!(home_tab)),
            Some(DockItem::Tab { template, .. }) if *template == id!(PermanentTab)
        );

        self.room_order = room_order;
        self.open_rooms = open_rooms;

        // Saved tab titles can be out of date, so we rebuild them from each tab's room.
        for (tab_id, room) in &self.open_rooms {
            if let Some(DockItem::Tab { name, .. }) = dock_items.get_mut(tab_id) {
                *name = room.display_name();
            }
        }
        dock.load_state(cx, dock_items);
        self.rooms_sidebar.restore_state(cx, &dock, app_state);
        // Loading the dock clears its focused tab, so we clear the previous dock's selection too,
        // since re-adding or re-selecting a room that was also selected there would do nothing below.
        self.most_recently_selected_room = None;
        // Older saved docks always have a permanent Home tab, so we close it if there are other tabs.
        // If it was selected, it's reopened below as a regular tab.
        if has_permanent_home_tab && !self.open_rooms.is_empty() {
            dock.close_tab_preserving_item(cx, id!(home_tab));
        }
        // Lazily populate the dock content to avoid initializing tabs that aren't visible.
        self.init_all_visible_tabs(cx);

        // If using the fallback, we re-add each tab from room_order so the user's opened rooms aren't lost.
        if let Some(orig_room_order) = recreate_from_room_order {
            for room in orig_room_order {
                self.focus_or_create_tab(cx, room);
            }
        }

        // Now that we've loaded the dock content, we can re-select the selected room,
        // or the Home tab if this dock has no selection.
        let selected_room = selected_room.clone();
        match selected_room.clone() {
            Some(selected_room) => self.focus_or_create_tab(cx, selected_room),
            None => self.select_room(cx, None),
        }
        // The previous dock's selection isn't in this dock.
        self.previously_selected_tab = None;
        app_state.set_selected_room(cx, selected_room);
        self.redraw(cx);
    }

    /// Initializes a single dock tab's widget content based on the room it represents.
    ///
    /// This is extracted as a helper so it can be called both during dock restoration
    /// (for the selected tab only) and lazily when the user clicks on an uninitialized tab.
    fn init_tab_widget(
        cx: &mut Cx,
        open_rooms: &FxHashMap<LiveId, SelectedRoom>,
        tab_live_id: &LiveId,
        widget: &WidgetRef,
    ) {
        match open_rooms.get(tab_live_id) {
            Some(SelectedRoom::JoinedRoom { room_name_id }) => {
                widget.as_room_screen().set_displayed_room(
                    cx,
                    room_name_id,
                    None,
                );
            }
            Some(SelectedRoom::InvitedRoom { room_name_id }) => {
                widget.as_invite_screen().set_displayed_invite(
                    cx,
                    room_name_id,
                );
            }
            Some(SelectedRoom::Space { space_name_id }) => {
                widget.as_space_lobby_screen().set_displayed_space(
                    cx,
                    space_name_id,
                );
            }
            Some(SelectedRoom::Thread { room_name_id, thread_root_event_id }) => {
                widget.as_room_screen().set_displayed_room(
                    cx,
                    room_name_id,
                    Some(thread_root_event_id.clone()),
                );
            }
            Some(SelectedRoom::RoomPane { room_name_id, kind }) => {
                widget.as_room_pane_screen().set_displayed(cx, room_name_id, kind.clone());
            }
            None => { }
        }
    }

    /// Lazily initializes a tab's widget if it hasn't been initialized yet.
    ///
    /// This is called when a tab becomes visible (e.g., via user click or sidebar selection)
    /// that was restored from saved state but whose widget content was deferred
    /// to avoid blocking the UI thread.
    ///
    /// It is safe to call this on an already-initialized tab, as the underlying
    /// `set_displayed_*` methods short-circuit when the content is already set.
    fn init_tab_if_needed(&self, cx: &mut Cx, tab_id: LiveId) {
        if !self.open_rooms.contains_key(&tab_id) {
            return;
        }
        let widget = self.view.dock(cx, ids!(dock)).item(tab_id);
        if !widget.is_empty() {
            Self::init_tab_widget(cx, &self.open_rooms, &tab_id, &widget);
        }
    }

    /// Initializes all currently-visible (selected-in-their-pane) tabs that
    /// haven't been initialized yet.
    ///
    /// This is useful after operations that may change which tabs are visible
    /// without going through explicit tab selection (e.g., closing a tab causes
    /// the dock to auto-select an adjacent tab).
    fn init_all_visible_tabs(&self, cx: &mut Cx) {
        let dock = self.view.dock(cx, ids!(dock));
        let Some(mut dock) = dock.borrow_mut() else { return };
        for (tab_id, widget) in dock.visible_items() {
            Self::init_tab_widget(cx, &self.open_rooms, &tab_id, &widget);
        }
    }
}

impl WidgetMatchEvent for MainDesktopUI {
    fn handle_actions(&mut self, cx: &mut Cx, actions: &Actions, scope: &mut Scope) {
        let mut should_save_dock_action: bool = false;
        if let Some(tab_id) = self.room_tabs.expansion_clicked(actions, &self.open_rooms)
            && let Some(room) = self.open_rooms.get(&tab_id).cloned()
        {
            let app_state = scope.data.get_mut::<AppState>().unwrap();
            self.navigate_to_screen(cx, &mut app_state.nav_history, room);
            let action_bar = self.view.dock(cx, ids!(dock)).item(tab_id)
                .room_action_bar(cx, ids!(room_actions));
            action_bar.set_expanded(cx, !action_bar.is_expanded(), true);
            self.redraw(cx);
            should_save_dock_action = true;
        }
        let hover_card = self.view.room_tab_hover_card(cx, ids!(room_tab_hover));
        if let Some((tab_id, bar_action)) = hover_card.button_clicked(cx, actions)
            && let Some(room) = self.open_rooms.get(&tab_id).cloned()
        {
            if let RoomActionBarAction::Invite = bar_action {
                hover_card.hide(cx);
                cx.action(InviteModalAction::Open(room.room_name().clone()));
            } else {
                let was_selected = self.most_recently_selected_room.as_ref() == Some(&room);
                let app_state = scope.data.get_mut::<AppState>().unwrap();
                self.navigate_to_screen(cx, &mut app_state.nav_history, room);
                let room_screen = self.view.dock(cx, ids!(dock)).item(tab_id).as_room_screen();
                room_screen.handle_room_action_bar_action(cx, bar_action);
                // Like when clicking on the tab itself, the key focus moves to the newly-selected room's input bar.
                // That room might still be loading, so until then, nothing typed can go to the previous room.
                if !was_selected {
                    cx.set_key_focus(Area::Empty);
                    room_screen.focus_input_bar_when_shown(cx);
                }
            }
        }
        for action in actions {
            let widget_action = action.as_widget_action();

            if let Some(MainDesktopUiAction::CloseAllTabs { on_close_all }) = action.downcast_ref() {
                self.close_all_tabs(cx);
                on_close_all.notify_one();
                continue;
            }

            if let Some(LogoutAction::ClearAppState { .. }) = action.downcast_ref() {
                self.selected_space = None;
                let dock = self.view.dock(cx, ids!(dock));
                self.rooms_sidebar.expand(cx, &dock);
                continue;
            }

            // A space that the user just left can't stay open in a tab.
            if let Some(SpaceRoomListAction::LeaveSpaceResult { space_name_id, result: Ok(()) }) = action.downcast_ref() {
                let tab_id = LiveId::from_str(space_name_id.room_id().as_str());
                if self.open_rooms.contains_key(&tab_id) {
                    self.close_tab(cx, tab_id);
                    should_save_dock_action = true;
                }
                continue;
            }

            if let Some(GoBackAction { steps }) = action.downcast_ref() {
                let app_state = scope.data.get_mut::<AppState>().unwrap();
                let mut steps = *steps;
                // The first step back from the AddRoom screen just closes it.
                if matches!(app_state.selected_tab, SelectedTab::AddRoom) {
                    cx.action(NavigationBarAction::CloseAddRoom);
                    steps -= 1;
                }
                if let Some(Some(previous_screen)) = app_state.nav_history.previous_place(self.most_recently_selected_room.as_ref(), steps, can_show(cx)) {
                    self.go_back_to(cx, &mut app_state.nav_history, steps, previous_screen);
                }
                continue;
            }

            if let Some(GoForwardAction { steps }) = action.downcast_ref() {
                let app_state = scope.data.get_mut::<AppState>().unwrap();
                if let Some(Some(next_screen)) = app_state.nav_history.next_place(self.most_recently_selected_room.as_ref(), *steps, can_show(cx)) {
                    app_state.nav_history.record_going_forward_from(self.most_recently_selected_room.clone(), *steps, can_show(cx));
                    self.focus_or_create_tab_in_place(cx, next_screen);
                    should_save_dock_action = true;
                }
                continue;
            }

            if let Some(ToggleRoomsSideBarAction) = action.downcast_ref() {
                let dock = self.view.dock(cx, ids!(dock));
                let app_state = scope.data.get_mut::<AppState>().unwrap();
                self.rooms_sidebar.toggle(cx, &dock, app_state);
                continue;
            }

            // An invited space's InviteScreen should be shown in the main home dock.
            // We switch to that dock directly, here, instead of handling it as a `GoToHome` action,
            // because it's instant, and then we can create the new InviteScreen tab immediately.
            if let SpacesBarAction::InvitedSpaceClicked { space_name_id } = widget_action.cast() {
                let app_state = scope.data.get_mut::<AppState>().unwrap();
                if self.selected_space.is_some() {
                    self.switch_dock_to_space(cx, app_state, None);
                }
                cx.action(NavigationBarAction::GoToHome);
                self.navigate_to_screen(cx, &mut app_state.nav_history, SelectedRoom::InvitedRoom { room_name_id: space_name_id });
                continue;
            }

            // If the currently-selected space has been changed, we must handle that
            // by switching the dock to show the layout for another space.
            if let Some(NavigationBarAction::TabSelected(tab)) = action.downcast_ref() {
                let new_space = match (tab, self.selected_space.as_ref()) {
                    (SelectedTab::Space { space_name_id }, space_id_opt)
                        if space_id_opt.is_none_or(|id| id != space_name_id.room_id()) => 
                    {
                        Some(space_name_id.room_id().clone())
                    }
                    (SelectedTab::Home, Some(_)) => None,
                    _ => continue,
                };
                let app_state = scope.data.get_mut::<AppState>().unwrap();
                self.switch_dock_to_space(cx, app_state, new_space);
                self.redraw(cx);
                continue;
            }

            // Handle actions emitted by the dock within the MainDesktopUI
            match widget_action.cast() {
                // Whenever a tab (except for the home_tab) is pressed, notify the app state.
                DockAction::TabWasPressed(tab_id) => {
                    let current_tab_id = self.most_recently_selected_room.as_ref()
                        .map_or(id!(home_tab), SelectedRoom::tab_id);
                    if tab_id != current_tab_id {
                        let app_state = scope.data.get_mut::<AppState>().unwrap();
                        app_state.nav_history.record_navigation_from(self.most_recently_selected_room.clone());
                    }
                    if tab_id == id!(home_tab) {
                        self.select_room(cx, None);
                    }
                    else if let Some(selected_room) = self.open_rooms.get(&tab_id).cloned() {
                        self.select_room(cx, Some(selected_room));
                    }
                    // Lazily initialize this tab's widget if it was deferred during dock restoration.
                    self.init_tab_if_needed(cx, tab_id);
                    should_save_dock_action = true;
                }
                DockAction::TabWasClicked { tab_id, device } => {
                    let room_screen = self.view.dock(cx, ids!(dock)).item(tab_id).as_room_screen();
                    // Clicking on the tab that's already selected clears its room's unread flag too.
                    room_screen.mark_as_opened(cx);
                    // Clicking (not tapping) on a tab focuses its room's input bar.
                    if !device.is_touch() {
                        room_screen.focus_input_bar_when_shown(cx);
                    }
                }
                DockAction::TabCloseWasPressed(tab_id) => {
                    let current_screen = self.most_recently_selected_room.clone();
                    // We show the replaced pane first, so its new tab takes the current tab's spot.
                    if let Some(replaced_pane) = current_screen.as_ref()
                        .filter(|current_screen| current_screen.tab_id() == tab_id)
                        .and_then(room_pane::replaced_pane_to_restore)
                    {
                        self.focus_or_create_tab(cx, replaced_pane);
                    }
                    // Closing the current tab C shows another tab A, so going back from tab A should reopen tab C.
                    if self.close_tab(cx, tab_id).is_some_and(|closed_screen| current_screen.as_ref() == Some(&closed_screen)) {
                        let app_state = scope.data.get_mut::<AppState>().unwrap();
                        app_state.nav_history.record_navigation_from(current_screen);
                    }
                    self.redraw(cx);
                    should_save_dock_action = true;
                }
                // When dragging a tab, allow it to be dragged
                DockAction::ShouldTabStartDrag(tab_id) => {
                    self.view.dock(cx, ids!(dock)).tab_start_drag(
                        cx,
                        tab_id,
                        DragItem::FilePath {
                            path: "".to_string(),
                            internal_id: Some(tab_id),
                        },
                    );
                }
                // When dragging a tab, allow it to be dragged
                DockAction::Drag(drag_event) if drag_event.items.len() == 1 => {
                    self.view.dock(cx, ids!(dock)).accept_drag(cx, drag_event, DragResponse::Move);
                }
                // When dropping a tab, move it to the new position
                DockAction::Drop(drop_event) => {
                    // from inside the dock, otherwise it's an external file
                    if let DragItem::FilePath {
                        internal_id: Some(internal_id),
                        ..
                    } = &drop_event.items[0] {
                        let app_state = scope.data.get_mut::<AppState>().unwrap();
                        let dock = self.view.dock(cx, ids!(dock));
                        let old_tab_bar = dock.clone_state().and_then(|items| items.into_values().find_map(|item| match item {
                            DockItem::Tabs { tabs, selected, .. } if tabs.contains(internal_id) => Some((tabs, selected)),
                            _ => None,
                        }));
                        dock.drop_move(cx, drop_event.abs, *internal_id);
                        // by default, the dock shows the neighboring tab when a tab is dragged out of a tab bar,
                        // but instead we want to show the tab that was previously selected before the dragged-out tab.
                        if let Some((tabs, selected)) = old_tab_bar
                            && let Some(tab_left_behind) = tabs.iter().find(|tab_id| *tab_id != internal_id)
                            && dock.find_tab_bar_of_tab(*tab_left_behind).map(|(bar, _)| bar)
                                != dock.find_tab_bar_of_tab(*internal_id).map(|(bar, _)| bar)
                        {
                            let was_left_behind = |tab_id: &LiveId| tab_id != internal_id && tabs.contains(tab_id);
                            let tab_to_select = tabs.get(selected).copied().filter(was_left_behind)
                                .or_else(|| self.previously_selected_tab.filter(was_left_behind))
                                .or_else(|| app_state.nav_history.back.iter().rev()
                                    .map(|place| place.as_ref().map_or(id!(home_tab), SelectedRoom::tab_id))
                                    .find(was_left_behind)
                                )
                                .or_else(|| self.room_order.iter().rev().map(SelectedRoom::tab_id).find(was_left_behind));
                            if let Some(tab_to_select) = tab_to_select {
                                dock.bring_tab_to_front(cx, tab_to_select);
                            }
                        }
                        // Unlike a mouse press, a touch drag doesn't select the dragged tab,
                        // so we do that now in case it's covering the current tab.
                        let current_tab_id = self.most_recently_selected_room.as_ref().map_or(id!(home_tab), SelectedRoom::tab_id);
                        let dropped_place = if *internal_id == id!(home_tab) {
                            Some(None)
                        } else {
                            self.open_rooms.get(internal_id).cloned().map(Some)
                        };
                        if *internal_id != current_tab_id
                            && let Some(dropped_place) = dropped_place
                        {
                            app_state.nav_history.record_navigation_from(self.most_recently_selected_room.clone());
                            self.select_room(cx, dropped_place);
                        }
                    }

                    // A drag-drop may create a new split pane, revealing an
                    // uninitialized tab that was deferred during dock restoration.
                    self.init_all_visible_tabs(cx);
                    should_save_dock_action = true;
                }
                DockAction::SplitPanelChanged { panel_id, .. } => {
                    let app_state = scope.data.get_mut::<AppState>().unwrap();
                    self.rooms_sidebar.handle_splitter_dragged(panel_id, app_state);
                }
                _ => (),
            }

            // Handle RoomsList actions, which are updates from the rooms list.
            match widget_action.cast_ref() {
                RoomsListAction::Selected(selected_room) => {
                    let app_state = scope.data.get_mut::<AppState>().unwrap();
                    // Note that this cannot be performed within draw_walk() as the draw flow prevents from
                    // performing actions that would trigger a redraw, and the Dock internally performs (and expects)
                    // a redraw to be happening in order to draw the tab content.
                    self.navigate_to_screen(cx, &mut app_state.nav_history, selected_room.clone());
                }
                RoomsListAction::InviteAccepted { room_name_id, kind } => {
                    // A space's SpaceLobbyScreen should be shown in its top-level ancestor space's dock
                    // (assuming the user is still on that space's InviteScreen).
                    let space = SelectedRoom::to_joined(room_name_id.clone(), true);
                    if let AcceptedInviteKind::Space { dock_space: Some(dock_space) } = kind
                        && matches!(self.open_rooms.get(&space.tab_id()), Some(SelectedRoom::InvitedRoom { .. }))
                        && self.most_recently_selected_room.as_ref()
                            .is_some_and(|sr| sr.room_id() == room_name_id.room_id())
                    {
                        self.close_tab(cx, space.tab_id());
                        self.upgrade_open_invites(cx, room_name_id, true);
                        let app_state = scope.data.get_mut::<AppState>().unwrap();
                        self.switch_dock_to_space(cx, app_state, Some(dock_space.room_id().clone()));
                        cx.action(NavigationBarAction::GoToSpace { space_name_id: dock_space.clone() });
                        self.focus_or_create_tab(cx, space);
                    } else {
                        self.replace_invite_with_joined(cx, room_name_id, kind.is_space());
                    }
                }
                RoomsListAction::OpenRoomContextMenu { .. } => {}
                RoomsListAction::None => { }
            }

            // A popped-out room pane wants to be returned to its room screen,
            // show that room screen and dock the pane in it, then close the pane's dedicated tab.
            if let RoomPaneScreenAction::ReturnToRoom { room_name_id, kind } = widget_action.cast() {
                let (screen, timeline_kind) = room_pane::get_return_destination(cx, &room_name_id, &kind);
                let pane_tab_id = SelectedRoom::RoomPane { room_name_id: room_name_id.clone(), kind: kind.clone() }.tab_id();
                let saved = self.view.dock(cx, ids!(dock)).item(pane_tab_id).as_room_pane_screen().save_state();
                room_pane::dock_when_shown(cx, timeline_kind, kind, saved);
                // Use the room's existing tab, which has the room's current name.
                let screen = self.open_rooms.get(&screen.tab_id()).cloned().unwrap_or(screen);
                let app_state = scope.data.get_mut::<AppState>().unwrap();
                self.navigate_to_screen(cx, &mut app_state.nav_history, screen.clone());
                if let Some(pane) = self.close_tab(cx, pane_tab_id) {
                    // The pane is back in its room's screen, so going back or forward to the pane goes there instead.
                    app_state.nav_history.replace(&pane, &screen, Some(&screen));
                }
                self.redraw(cx);
                should_save_dock_action = true;
                continue;
            }

            if let RoomPaneScreenAction::ShowPaneInPlace { room_name_id, kind } = widget_action.cast() {
                let app_state = scope.data.get_mut::<AppState>().unwrap();
                self.navigate_to_screen(cx, &mut app_state.nav_history, SelectedRoom::RoomPane { room_name_id, kind });
                self.redraw(cx);
                should_save_dock_action = true;
                continue;
            }

            // A pinned message was clicked in a popped-out pane,
            // or in a pane that's docked in another timeline,
            // so show the timeline that contains it and then jump to that message there.
            if let PinnedMessagesListAction::MessageClicked { room_name_id, timeline_kind, event_id, description } = widget_action.cast() {
                let app_state = scope.data.get_mut::<AppState>().unwrap();
                self.show_timeline_and_jump_to_event(cx, &mut app_state.nav_history, &room_name_id, &timeline_kind, event_id, description);
                continue;
            }

            // A clicked link leads to another screen, so show it and then jump to the linked event in it.
            match action.downcast_ref() {
                Some(NavigateToLinkAction::Screen(screen)) => {
                    let app_state = scope.data.get_mut::<AppState>().unwrap();
                    self.navigate_to_screen(cx, &mut app_state.nav_history, screen.clone());
                    continue;
                }
                Some(NavigateToLinkAction::Event { room_name_id, timeline_kind, event_id, description }) => {
                    let app_state = scope.data.get_mut::<AppState>().unwrap();
                    self.show_timeline_and_jump_to_event(cx, &mut app_state.nav_history, room_name_id, timeline_kind, event_id.clone(), description.clone());
                    continue;
                }
                Some(NavigateToLinkAction::Mention { room_name_id, mention }) => {
                    let app_state = scope.data.get_mut::<AppState>().unwrap();
                    let timeline_kind = mention.timeline_kind(room_name_id.room_id());
                    self.show_timeline(cx, &mut app_state.nav_history, room_name_id, &timeline_kind)
                        .jump_to_mention_when_shown(cx, &timeline_kind, mention.clone());
                    continue;
                }
                None => {}
            }

            // Handle potential changes to room names.
            if let Some(
                AppStateAction::RoomNameUpdated(new_room_name)
                | AppStateAction::RoomLoadedSuccessfully { room_name_id: new_room_name, .. }
            ) = action.downcast_ref() {
                let dock = self.view.dock(cx, ids!(dock));
                for (tab_id, room) in self.open_rooms.iter_mut() {
                    if room.update_room_name(new_room_name) {
                        dock.set_tab_title(cx, *tab_id, room.display_name());
                    }
                }
                for room in self.most_recently_selected_room
                    .iter_mut()
                    .chain(self.room_order.iter_mut())
                {
                    room.update_room_name(new_room_name);
                }
                continue;
            }

            // Handle our own actions related to dock updates that we have previously emitted.
            match action.downcast_ref() {
                Some(MainDesktopUiAction::LoadDockFromAppState) => {
                    let app_state = scope.data.get_mut::<AppState>().unwrap();
                    self.restore_dock(cx, app_state);
                }
                Some(MainDesktopUiAction::SaveDockIntoAppState) => {
                    let app_state = scope.data.get_mut::<AppState>().unwrap();
                    self.save_dock_state_to(cx, app_state);
                }
                _ => {}
            }
        }

        if should_save_dock_action {
            cx.action(MainDesktopUiAction::SaveDockIntoAppState);
        }
    }
}

/// Actions sent to the MainDesktopUI widget for saving/restoring its dock state.
#[derive(Debug)]
pub enum MainDesktopUiAction {
    /// Save the state of the dock into the AppState.
    SaveDockIntoAppState,
    /// Load the room panel state from the AppState to the dock.
    LoadDockFromAppState,
    /// Close all tabs; see [`MainDesktopUI::close_all_tabs()`]
    CloseAllTabs {
        on_close_all: Arc<Notify>,
    },
}

/// Saved dock state validation, repair, and helpers for translating
/// `SelectedRoom`s into dock items.
mod dock_state_repair {
    use super::*;

    /// Checks the given saved dock state and makes repairs in place.
    ///
    /// Removes orphaned, duplicated, and dangling dock item references while preserving
    /// all open rooms that can still be reconstructed.
    ///
    /// * Returns `Ok` if we successfully repaired the dock state (or it was already good),
    /// * Returns `Err` is the state is unrepairable, meaning we should fall back to the default.
    pub(super) fn validate_and_repair_dock_state(saved: &mut SavedDockState) -> Result<bool, &'static str> {
        let root = id!(root);
        let main_tabs_dsl = id!(main_tabs);
        let rooms_sidebar_tab = id!(rooms_sidebar_tab);
        let rooms_sidebar_tabs = id!(rooms_sidebar_tabs);

        let mut repaired = false;

        match saved.dock_items.get(&rooms_sidebar_tab) {
            Some(DockItem::Tab { .. }) => {}
            None => {
                saved.dock_items.insert(rooms_sidebar_tab, DockItem::Tab {
                    name: "Rooms".to_string(),
                    template: id!(PermanentTab),
                    kind: id!(rooms_sidebar),
                });
                repaired = true;
            }
            Some(_) => return Err("fixed tab id collides with a dock container"),
        }
        match saved.dock_items.get_mut(&rooms_sidebar_tabs) {
            Some(DockItem::Tabs { tabs, selected, .. }) => {
                if !tabs.contains(&rooms_sidebar_tab) {
                    if !tabs.is_empty() {
                        *selected = selected.saturating_add(1);
                    }
                    tabs.insert(0, rooms_sidebar_tab);
                    repaired = true;
                }
            }
            Some(DockItem::Tab { .. }) | Some(DockItem::Splitter { .. }) => {
                return Err("fixed tabs container id collides with another dock item");
            }
            None => {}
        }

        // Rebuild missing bookkeeping from the more redundant fields. Older corrupt
        // snapshots often have a valid room_order but an incomplete open_rooms map.
        let known_rooms: Vec<SelectedRoom> = saved.room_order.iter()
            .chain(saved.selected_room.iter())
            .cloned()
            .collect();
        for room in known_rooms {
            let tab_id = room.tab_id();
            if saved.open_rooms.get(&tab_id) != Some(&room) {
                saved.open_rooms.insert(tab_id, room);
                repaired = true;
            }
        }
        if let Some(sr) = saved.selected_room.clone()
            && !saved.room_order.iter().any(|r| r == &sr)
        {
            saved.room_order.push(sr);
            repaired = true;
        }

        // If an open room is still known semantically but its DockItem::Tab was lost,
        // recreate that tab item so it can be rescued into the main tab bar.
        for (&tab_id, room) in saved.open_rooms.iter() {
            match saved.dock_items.get_mut(&tab_id) {
                Some(DockItem::Tab { template, .. }) => {
                    let expected = RoomTabs::tab_template(room);
                    if *template != expected {
                        *template = expected;
                        repaired = true;
                    }
                }
                None => {
                    saved.dock_items.insert(tab_id, dock_tab_for_selected_room(room));
                    repaired = true;
                }
                Some(_) => return Err("open room tab id collides with a dock container"),
            }
        }

        let (mut tree_order, mut reachable) = walk_dock_tree(&saved.dock_items)?;

        // The main-tabs container is id!(main_tabs) if it holds a tab. Otherwise, it's the first reachable `Tabs`
        // (in DFS order) besides the rooms sidebar's, preferring one that holds a tab so we don't keep an empty pane.
        let main_tabs_candidates: Vec<(LiveId, bool)> = tree_order.iter()
            .filter_map(|id| match saved.dock_items.get(id) {
                Some(DockItem::Tabs { tabs, .. }) if !tabs.contains(&rooms_sidebar_tab) => Some((
                    *id,
                    tabs.iter().any(|tab_id| matches!(saved.dock_items.get(tab_id), Some(DockItem::Tab { .. }))),
                )),
                _ => None,
            })
            .collect();
        let Some(main_tabs_id) = main_tabs_candidates.iter()
            .find(|(id, holds_a_tab)| *id == main_tabs_dsl && *holds_a_tab)
            .or_else(|| main_tabs_candidates.iter().find(|(_, holds_a_tab)| *holds_a_tab))
            .or(main_tabs_candidates.first())
            .map(|(id, _)| *id)
        else {
            return Err("no reachable main-tabs container was found");
        };
        if main_tabs_id == root {
            promote_root_tabs_to_default_split(
                saved,
                main_tabs_dsl,
                rooms_sidebar_tabs,
                rooms_sidebar_tab,
            )?;
            repaired = true;
            (tree_order, _) = walk_dock_tree(&saved.dock_items)?;
        } else if main_tabs_id != main_tabs_dsl {
            // Makepad removes id!(main_tabs) when its last tab is closed, so just renaming another pane isn't a repair.
            repaired |= saved.dock_items.contains_key(&main_tabs_dsl);
            // Normalize the main tab container to id!(main_tabs). If id!(main_tabs)
            // is already a reachable different container, swap the two IDs instead of
            // deleting the reachable container's content.
            normalize_main_tabs_id(saved, main_tabs_id, main_tabs_dsl, &reachable)?;
            (tree_order, _) = walk_dock_tree(&saved.dock_items)?;
        }

        // Dedupe in tree (DFS) order so the root-most reference wins. Otherwise
        // find_tab_bar_of_tab picks an arbitrary HashMap entry and new tabs can
        // land in the wrong container.
        let mut referenced_tabs = HashSet::new();
        repaired |= remove_bad_and_duplicate_tab_refs(saved, &tree_order, &mut referenced_tabs);

        // Rescue open room tabs that are no longer referenced by any reachable Tabs
        // container. Recreated missing DockItem::Tab entries from above are handled here.
        repaired |= append_unreferenced_open_rooms_to_main_tabs(saved, main_tabs_dsl, &mut referenced_tabs);
        (tree_order, reachable) = walk_dock_tree(&saved.dock_items)?;

        // Collapse reachable empty Tabs out of the tree. Dedupe can strip the only
        // tab from a container; if we leave it in place, Makepad renders it as an
        // empty pane. main_tabs and the fixed sidebar tabs container are preserved.
        loop {
            let empty_id = tree_order.iter()
                .find(|id| **id != root
                    && **id != main_tabs_dsl
                    && **id != rooms_sidebar_tabs
                    && matches!(
                        saved.dock_items.get(*id),
                        Some(DockItem::Tabs { tabs, .. }) if tabs.is_empty()
                    )
                )
                .copied();
            let Some(empty_id) = empty_id else { break };
            collapse_tabs_container(saved, empty_id, main_tabs_dsl, rooms_sidebar_tabs)?;
            repaired = true;
            (tree_order, reachable) = walk_dock_tree(&saved.dock_items)?;
        }

        // Drop anything still unreachable, such as orphaned Tabs/Splitter items.
        let len_before = saved.dock_items.len();
        saved.dock_items.retain(|id, _| reachable.contains(id));
        if saved.dock_items.len() != len_before {
            repaired = true;
            (tree_order, _) = walk_dock_tree(&saved.dock_items)?;
        }

        if !tree_order.contains(&main_tabs_dsl) {
            return Err("the main-tabs container is not reachable");
        }
        if !tree_order.contains(&rooms_sidebar_tab) {
            return Err("rooms sidebar tab is not reachable");
        }

        // Room tabs need their tab bar, since only a lone Home tab is shown without one.
        for &id in &tree_order {
            if let Some(DockItem::Tabs { tabs, hide_tab_bar, .. }) = saved.dock_items.get_mut(&id)
                && *hide_tab_bar
                && tabs.iter().any(|tab_id| saved.open_rooms.contains_key(tab_id))
            {
                *hide_tab_bar = false;
                repaired = true;
            }
        }

        // Collect the post-cleanup set of tab IDs reachable from the tree, used to
        // prune open_rooms below. No new dedupe needed; collapse/drop only remove
        // containers, they can't introduce duplicate tab refs.
        referenced_tabs.clear();
        for &id in &tree_order {
            if let Some(DockItem::Tabs { tabs, .. }) = saved.dock_items.get(&id) {
                referenced_tabs.extend(tabs.iter().copied());
            }
        }

        // Adjust the indices for the selected room.
        if let Some(sel_id) = saved.selected_room.as_ref().map(|sr| sr.tab_id())
            && let Some(DockItem::Tabs { tabs, selected, .. }) =
                saved.dock_items.get_mut(&main_tabs_dsl)
            && let Some(idx) = tabs.iter().position(|t| *t == sel_id)
            && *selected != idx
        {
            *selected = idx;
            repaired = true;
        }

        let len_before = saved.open_rooms.len();
        saved.open_rooms.retain(|id, _| referenced_tabs.contains(id));
        repaired |= saved.open_rooms.len() != len_before;

        // Drop room_order entries whose tab is gone or duplicated, then append any
        // open_rooms entries that aren't in the order yet (sorted by tab id for stability).
        let mut seen_room_tabs = HashSet::with_capacity(saved.room_order.len());
        let len_before = saved.room_order.len();
        saved.room_order.retain(|sr| {
            saved.open_rooms.contains_key(&sr.tab_id()) && seen_room_tabs.insert(sr.tab_id())
        });
        let mut missing: Vec<SelectedRoom> = saved.open_rooms.values()
            .filter(|r| !seen_room_tabs.contains(&r.tab_id()))
            .cloned()
            .collect();
        missing.sort_by_key(|r| r.tab_id().0);
        repaired |= saved.room_order.len() != len_before || !missing.is_empty();
        saved.room_order.extend(missing);

        repaired |= saved.selected_room
            .take_if(|sr| !saved.open_rooms.contains_key(&sr.tab_id()))
            .is_some();

        Ok(repaired)
    }

    fn dock_tab_for_selected_room(room: &SelectedRoom) -> DockItem {
        DockItem::Tab {
            name: room.display_name(),
            template: RoomTabs::tab_template(room),
            kind: room.dock_kind(),
        }
    }

    fn promote_root_tabs_to_default_split(
        saved: &mut SavedDockState,
        main_tabs_id: LiveId,
        rooms_sidebar_tabs_id: LiveId,
        rooms_sidebar_tab_id: LiveId,
    ) -> Result<(), &'static str> {
        let root = id!(root);
        let Some(root_tabs) = saved.dock_items.remove(&root) else {
            return Err("root dock item is missing");
        };
        if !matches!(root_tabs, DockItem::Tabs { .. }) {
            saved.dock_items.insert(root, root_tabs);
            return Err("root dock item is not a tabs container");
        }

        saved.dock_items.insert(main_tabs_id, root_tabs);
        saved.dock_items.insert(
            rooms_sidebar_tabs_id,
            DockItem::Tabs {
                tabs: vec![rooms_sidebar_tab_id],
                selected: 0,
                closable: true,
                hide_tab_bar: true,
            },
        );
        saved.dock_items.insert(
            root,
            DockItem::Splitter {
                axis: SplitterAxis::Horizontal,
                align: SplitterAlign::FromA(300.0),
                a: rooms_sidebar_tabs_id,
                b: main_tabs_id,
            },
        );
        Ok(())
    }

    fn walk_dock_tree(
        dock_items: &HashMap<LiveId, DockItem>,
    ) -> Result<(Vec<LiveId>, HashSet<LiveId>), &'static str> {
        fn visit(
            id: LiveId,
            dock_items: &HashMap<LiveId, DockItem>,
            order: &mut Vec<LiveId>,
            reachable: &mut HashSet<LiveId>,
            visiting: &mut HashSet<LiveId>,
        ) -> Result<(), &'static str> {
            let Some(item) = dock_items.get(&id) else {
                return Err("dock item reference is missing");
            };
            if visiting.contains(&id) {
                return Err("dock item graph contains a cycle");
            }
            if reachable.contains(&id) {
                return if matches!(item, DockItem::Tab { .. }) {
                    Ok(())
                } else {
                    Err("dock container is referenced more than once")
                };
            }

            reachable.insert(id);
            visiting.insert(id);
            order.push(id);
            match item {
                DockItem::Splitter { a, b, .. } => {
                    if a == b {
                        return Err("splitter references the same child twice");
                    }
                    visit(*a, dock_items, order, reachable, visiting)?;
                    visit(*b, dock_items, order, reachable, visiting)?;
                }
                DockItem::Tabs { tabs, .. } => {
                    for tab_id in tabs {
                        if matches!(dock_items.get(tab_id), Some(DockItem::Tab { .. })) {
                            visit(*tab_id, dock_items, order, reachable, visiting)?;
                        }
                    }
                }
                DockItem::Tab { .. } => {}
            }
            visiting.remove(&id);
            Ok(())
        }

        if !dock_items.contains_key(&id!(root)) {
            return Err("root dock item is missing");
        }

        let mut order = Vec::with_capacity(dock_items.len());
        let mut reachable = HashSet::with_capacity(dock_items.len());
        let mut visiting = HashSet::with_capacity(dock_items.len());
        visit(id!(root), dock_items, &mut order, &mut reachable, &mut visiting)?;
        Ok((order, reachable))
    }

    fn normalize_main_tabs_id(
        saved: &mut SavedDockState,
        current_main_tabs_id: LiveId,
        main_tabs_dsl: LiveId,
        reachable: &HashSet<LiveId>,
    ) -> Result<(), &'static str> {
        if current_main_tabs_id == id!(root) {
            return Err("main-tabs container is root");
        }
        let Some(current_main_tabs) = saved.dock_items.remove(&current_main_tabs_id) else {
            return Err("main-tabs container is missing");
        };
        let existing_dsl_item = saved.dock_items.remove(&main_tabs_dsl);
        let existing_dsl_was_reachable = existing_dsl_item.as_ref().is_some_and(|item| {
            reachable.contains(&main_tabs_dsl) && !matches!(item, DockItem::Tab { .. })
        });

        saved.dock_items.insert(main_tabs_dsl, current_main_tabs);
        if existing_dsl_was_reachable
            && let Some(existing_dsl_item) = existing_dsl_item
        {
            saved.dock_items.insert(current_main_tabs_id, existing_dsl_item);
        }

        // Rewrite splitter refs: when the existing dsl entry was reachable we swap
        // the two IDs everywhere; otherwise we just point current -> dsl.
        let remap = |id: &mut LiveId| {
            if *id == current_main_tabs_id {
                *id = main_tabs_dsl;
            } else if existing_dsl_was_reachable && *id == main_tabs_dsl {
                *id = current_main_tabs_id;
            }
        };
        for item in saved.dock_items.values_mut() {
            if let DockItem::Splitter { a, b, .. } = item {
                remap(a);
                remap(b);
            }
        }

        Ok(())
    }

    fn remove_bad_and_duplicate_tab_refs(
        saved: &mut SavedDockState,
        tree_order: &[LiveId],
        referenced_tabs: &mut HashSet<LiveId>,
    ) -> bool {
        let valid_tabs: HashSet<LiveId> = saved.dock_items.iter()
            .filter_map(|(id, item)| matches!(item, DockItem::Tab { .. }).then_some(*id))
            .collect();
        let mut seen = HashSet::with_capacity(valid_tabs.len());
        let mut repaired = false;
        for &id in tree_order {
            if let Some(DockItem::Tabs { tabs, selected, .. }) = saved.dock_items.get_mut(&id) {
                let original_len = tabs.len();
                tabs.retain(|tab_id| {
                    valid_tabs.contains(tab_id)
                        && seen.insert(*tab_id)
                        && {
                            referenced_tabs.insert(*tab_id);
                            true
                        }
                });
                if tabs.len() != original_len {
                    repaired = true;
                }
                let new_selected = if tabs.is_empty() {
                    0
                } else if *selected >= tabs.len() {
                    tabs.len() - 1
                } else {
                    *selected
                };
                if *selected != new_selected {
                    *selected = new_selected;
                    repaired = true;
                }
            }
        }
        repaired
    }

    fn append_unreferenced_open_rooms_to_main_tabs(
        saved: &mut SavedDockState,
        main_tabs_id: LiveId,
        referenced_tabs: &mut HashSet<LiveId>,
    ) -> bool {
        let mut repaired = false;
        let mut candidates = Vec::with_capacity(saved.room_order.len() + saved.open_rooms.len());
        let mut candidate_ids = HashSet::with_capacity(saved.room_order.len() + saved.open_rooms.len());
        for room in saved.room_order.iter() {
            let tab_id = room.tab_id();
            if candidate_ids.insert(tab_id) {
                candidates.push(tab_id);
            }
        }
        let mut unordered: Vec<LiveId> = saved.open_rooms.keys()
            .filter(|tab_id| candidate_ids.insert(**tab_id))
            .copied()
            .collect();
        unordered.sort_by_key(|tab_id| tab_id.0);
        candidates.extend(unordered);

        let candidates: Vec<LiveId> = candidates.into_iter()
            .filter(|tab_id| matches!(saved.dock_items.get(tab_id), Some(DockItem::Tab { .. })))
            .collect();
        if let Some(DockItem::Tabs { tabs, selected, .. }) = saved.dock_items.get_mut(&main_tabs_id) {
            for tab_id in candidates {
                if referenced_tabs.contains(&tab_id) {
                    continue;
                }
                tabs.push(tab_id);
                referenced_tabs.insert(tab_id);
                repaired = true;
            }
            if *selected >= tabs.len() && !tabs.is_empty() {
                *selected = tabs.len() - 1;
                repaired = true;
            }
        }
        repaired
    }

    fn collapse_tabs_container(
        saved: &mut SavedDockState,
        tabs_id: LiveId,
        main_tabs_id: LiveId,
        rooms_sidebar_tabs_id: LiveId,
    ) -> Result<(), &'static str> {
        let root = id!(root);
        let Some((parent_split, sibling)) = saved.dock_items.iter().find_map(|(sid, item)| {
            if let DockItem::Splitter { a, b, .. } = item {
                if *a == tabs_id {
                    return Some((*sid, *b));
                }
                if *b == tabs_id {
                    return Some((*sid, *a));
                }
            }
            None
        }) else {
            saved.dock_items.remove(&tabs_id);
            return Ok(());
        };

        if parent_split == root {
            if sibling == main_tabs_id || sibling == rooms_sidebar_tabs_id {
                return Err("empty pane collapse would remove a required dock container id");
            }
            let Some(sibling_content) = saved.dock_items.remove(&sibling) else {
                return Err("empty pane sibling is missing");
            };
            saved.dock_items.insert(root, sibling_content);
        } else {
            if !saved.dock_items.contains_key(&sibling) {
                return Err("empty pane sibling is missing");
            }
            if !replace_splitter_refs(&mut saved.dock_items, parent_split, sibling) {
                return Err("empty pane parent splitter is detached");
            }
            saved.dock_items.remove(&parent_split);
        }
        saved.dock_items.remove(&tabs_id);
        Ok(())
    }

    fn replace_splitter_refs(
        dock_items: &mut HashMap<LiveId, DockItem>,
        from: LiveId,
        to: LiveId,
    ) -> bool {
        let mut replaced = false;
        for item in dock_items.values_mut() {
            if let DockItem::Splitter { a, b, .. } = item {
                if *a == from { *a = to; replaced = true; }
                if *b == from { *b = to; replaced = true; }
            }
        }
        replaced
    }

}
