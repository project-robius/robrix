use makepad_widgets::*;
use matrix_sdk::{RoomState, ruma::{OwnedEventId, OwnedRoomId}};

use crate::{
    app::{AppState, AppStateAction, SelectedRoom},
    directory_search::SearchQuery,
    home::{
        nav_history::{GoBackAction, GoForwardAction, can_show, is_same_place},
        nav_history_menu::{LongPressWatcher, NavHistoryDirection, request_nav_history_menu},
        add_room::AddRoomScreenWidgetRefExt,
        invite_screen::{InviteScreenWidgetRefExt, JoinRoomResultAction},
        navigation_tab_bar::{NavigationBarAction, SelectedTab},
        room_pane_screen::{RoomPaneScreenAction, RoomPaneScreenWidgetRefExt},
        room_screen::{NavigateToLinkAction, RoomScreenRef, RoomScreenWidgetRefExt},
        rooms_list::{AcceptedInviteKind, RoomsListAction, RoomsListRef, RoomsListUpdate, enqueue_rooms_list_update},
        rooms_list_header::RoomsListHeaderAction,
        space_lobby::SpaceLobbyScreenWidgetRefExt,
        spaces_bar::{SpacesBarAction, SpacesListUpdate, enqueue_spaces_list_update},
        sync_indicator_bar::SyncIndicatorBarWidgetRefExt,
    },
    join_leave_room_modal::{JoinLeaveModalKind, JoinLeaveRoomModalAction},
    logout::logout_confirm_modal::LogoutAction,
    room::{BasicRoomDetails, pane_dock::{RoomPaneDockAction, SavedPaneContent}, pinned_messages_list::PinnedMessagesListAction, room_action_bar::{RoomActionBarAction, RoomActionBarWidgetRefExt}, room_pane::{self, RoomPaneKind}},
    settings::{
        app_preferences::{AppPreferencesGlobal, AppPreferencesAction, ViewModeOverride},
        settings_screen::SettingsScreenWidgetRefExt,
    },
    shared::mention_popup::MentionablePopupRef,
    shared::speech_text_input::cancel_all_dictation,
    sliding_sync::{MatrixRequest, OutdatedRoomNotLoaded, TimelineKind, submit_async_request},
    space_service_sync::{SpaceRequest, SpaceRoomListAction},
    utils::{self, RoomNameId},
};

/// How far the spaces bar's shadow reaches around it.
pub(crate) const SPACES_BAR_SHADOW_RADIUS: f64 = 15.0;

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*


    // Defines the height of the StackNavigationView's header, not counting the status bar area above it.
    // This has to be set in multiple places because of how StackNavigation
    // uses an Overlay view internally.
    mod.widgets.STACK_VIEW_HEADER_HEIGHT = 45

    // A reusable base for StackNavigationView children in the mobile layout.
    // Each specific screen view (room, invite, space lobby) extends this
    // and places its own screen widget inside the body.
    mod.widgets.RobrixStackNavigationView = StackNavigationView {
        width: Fill, height: Fill
        draw_bg.color: (COLOR_PRIMARY)
        header +: {
            // The header's background extends up through the status bar area.
            height: (mod.widgets.STACK_VIEW_HEADER_HEIGHT + mod.widgets.SAFE_INSET_PAD_TOP),
            padding: Inset{top: (mod.widgets.SAFE_INSET_PAD_TOP)}
            align: Align{y: 0.5}

            // Below is a shader to draw a shadow under the bottom half of the header
            clip_x: false,
            clip_y: false,
            show_bg: true,
            draw_bg: mod.widgets.RobrixHeaderBackground {}

            content +: {
                height: (mod.widgets.STACK_VIEW_HEADER_HEIGHT)
                align: Align{y: 0.5}
                padding: Inset{
                    left: (mod.widgets.SAFE_INSET_PAD_LEFT),
                    right: (mod.widgets.SAFE_INSET_PAD_RIGHT),
                }
                button_container +: {
                    padding: 0,
                    margin: 0
                    height: (mod.widgets.STACK_VIEW_HEADER_HEIGHT)
                    align: Align{y: 0.5}
                    left_button +: {
                        width: 56, height: 40,
                        // Long-pressing shows the nav history popup menu
                        enable_long_press: true
                        padding: 8
                        margin: Inset{left: 3}
                        align: Align{x: 0.5, y: 0.5}
                        draw_icon +: { color: (ROOM_NAME_TEXT_COLOR) }
                        icon_walk: Walk{width: 12, height: 18}
                        spacing: 0
                        text: ""
                    }
                }
                title_container +: {
                    // Reserve matching space on both sides to keep the title centered.
                    padding: Inset{left: 63, right: 63}
                    title +: {
                        width: Fill
                        align: Align{x: 0.5, y: 0.5}
                        max_lines: 1
                        text_overflow: TextOverflow.Ellipsis
                        draw_text +: {
                            color: (ROOM_NAME_TEXT_COLOR)
                        }
                    }
                }
            }
        }
        body +: {
            // The top margin leaves room for the stack nav header.
            // The other padding is for safe inset areas.
            margin: Inset{top: (mod.widgets.STACK_VIEW_HEADER_HEIGHT + mod.widgets.SAFE_INSET_PAD_TOP)}
            padding: Inset{
                left: (mod.widgets.SAFE_INSET_PAD_LEFT),
                right: (mod.widgets.SAFE_INSET_PAD_RIGHT),
                bottom: (mod.widgets.SAFE_INSET_PAD_BOTTOM),
            }
        }
    }

    // A wrapper view around the SpacesBar that lets us show/hide it via animation.
    mod.widgets.SpacesBarWrapper = set_type_default() do #(SpacesBarWrapper::register_widget(vm)) {
        ..mod.widgets.RoundedShadowView

        width: Fill,
        height: (NAVIGATION_TAB_BAR_SIZE)
        margin: Inset{
            left: (4.0 + mod.widgets.SAFE_INSET_PAD_LEFT),
            right: (4.0 + mod.widgets.SAFE_INSET_PAD_RIGHT),
        }
        show_bg: true
        draw_bg +: {
            color: (COLOR_PRIMARY_DARKER)
            border_radius: 4.0
            border_size: 0.0
            shadow_color: (COLOR_SHADOW)
            shadow_radius: #(SPACES_BAR_SHADOW_RADIUS)
            shadow_offset: vec2(1.0, 0.0)

            pixel: fn() {
                let sdf = Sdf2d.viewport(self.pos * self.rect_size3)
                // The box reaches one anti-aliasing ramp below the bar, so its bottom row stays solid
                // where it meets the nav bar, and the content beneath can't show through that seam.
                sdf.box(
                    self.sdf_rect_pos.x
                    self.sdf_rect_pos.y
                    self.sdf_rect_size.x
                    self.sdf_rect_size.y + 1.0 / sdf.aa
                    max(1.0 self.border_radius)
                )
                if sdf.shape > -1.0 {
                    let m = self.shadow_radius
                    let o = self.shadow_offset + self.rect_shift
                    let v = GaussShadow.rounded_box_shadow(vec2(m) + o self.rect_size2+o self.pos * (self.rect_size3+vec2(m)) self.shadow_radius*0.5 self.border_radius*2.0)
                    sdf.clear(self.shadow_color * v)
                }
                sdf.fill_keep(self.color)
                return sdf.result
            }
        }

        CachedWidget {
            root_spaces_bar := mod.widgets.SpacesBar {}
        }

        animator: Animator{
            spaces_bar_animator: {
                default: @hide
                show: AnimatorState{
                    redraw: true
                    from: { all: Forward { duration: (mod.widgets.SPACES_BAR_ANIMATION_DURATION_SECS) } }
                    apply: { height: (NAVIGATION_TAB_BAR_SIZE),  shown_fraction: 1.0,  draw_bg: { shadow_color: (COLOR_SHADOW) } }
                }
                hide: AnimatorState{
                    redraw: true
                    from: { all: Forward { duration: (mod.widgets.SPACES_BAR_ANIMATION_DURATION_SECS) } }
                    apply: { height: 0,  shown_fraction: 0.0,  draw_bg: { shadow_color: (COLOR_TRANSPARENT) } }
                }
            }
        }
    }

    // The home screen widget contains the main content:
    // rooms list, room screens, and the settings screen as an overlay.
    // It adapts to both desktop and mobile layouts.
    mod.widgets.HomeScreen = #(HomeScreen::register_widget(vm)) {
        main_adaptive_view := AdaptiveView {
            // NOTE: within each of these sub views, we used `CachedWidget` wrappers
            //       to ensure that there is only a single global instance of each
            //       of those widgets, which means they maintain their state
            //       across transitions between the Desktop and Mobile variant.
            Desktop := SolidView {
                width: Fill, height: Fill
                flow: Right
                align: Align{x: 0.0, y: 0.0}
                padding: 0,
                // This keeps the desktop layout out of a tablet's status bar area.
                margin: Inset{top: (mod.widgets.SAFE_INSET_PAD_TOP)},

                show_bg: true
                draw_bg +: {
                    color: (COLOR_SECONDARY)
                }

                // On the left, show the navigation tab bar vertically.
                CachedWidget {
                    navigation_tab_bar := mod.widgets.NavigationTabBar {}
                }

                // To the right of that, we use the PageFlip widget to show either
                // the main desktop UI or the settings screen.
                home_screen_page_flip := PageFlip {
                    width: Fill, height: Fill
                    // We only need bottom and right-side padding,
                    // as the others are handled by the parent widget
                    // or by the navigation bar.
                    padding: Inset{
                        bottom: (mod.widgets.SAFE_INSET_PAD_BOTTOM),
                        right: (mod.widgets.SAFE_INSET_PAD_RIGHT),
                    }

                    lazy_init: true,
                    active_page: @home_page

                    home_page := View {
                        width: Fill, height: Fill
                        flow: Down

                        View {
                            width: Fill,
                            height: 39,
                            flow: Right
                            padding: Inset{top: 2, bottom: 2}
                            spacing: 2
                            align: Align{y: 0.5}

                            // These are only shown if there's no window caption bar to show them, like on Android or KDE.
                            title_bar_buttons := LargeTitleBarButtons { visible: false, margin: Inset{left: -0.3} }

                            CachedWidget {
                                room_filter_input_bar := RoomFilterInputBar { is_main_filter: true }
                            }

                            // Hide this until it's implemented.
                            // search_messages_button := SearchMessagesButton {
                            //     // make this button match/align with the RoomFilterInputBar
                            //     height: 32.5,
                            //     margin: Inset{right: 2}
                            // }
                        }

                        mod.widgets.MainDesktopUI {}
                    }

                    settings_page := RoundedView {
                        width: Fill, height: Fill
                        // This weird margin is just to make it line up with the home_page content.
                        margin: Inset{top: 3, left: 1, right: 0, bottom: 0}
                        show_bg: true,
                        draw_bg +: {
                            color: (COLOR_PRIMARY)
                            border_radius: 4.0
                        }

                        CachedWidget {
                            settings_screen := mod.widgets.SettingsScreen {}
                        }
                    }

                    add_room_page := RoundedView {
                        width: Fill, height: Fill
                        // This weird margin is just to make it line up with the home_page content.
                        margin: Inset{top: 3, left: 1, right: 0, bottom: 0}
                        show_bg: true,
                        draw_bg +: {
                            color: (COLOR_PRIMARY)
                            border_radius: 4.0
                        }

                        CachedWidget {
                            add_room_screen := mod.widgets.AddRoomScreen {}
                        }
                    }
                }
            }

            Mobile := SolidView {
                width: Fill, height: Fill
                flow: Down

                show_bg: true
                draw_bg.color: (COLOR_PRIMARY)

                view_stack := StackNavigation {
                    root_view +: {
                        flow: Down
                        width: Fill, height: Fill

                        // Scrolling down a page slides the bottom bars (and the rooms list's header) out of view.
                        mod.widgets.HideOnScrollView {
                            content +: {
                                // At the top of the root view, we use the PageFlip widget to show either
                                // the main list of rooms or the settings screen.
                                home_screen_page_flip := PageFlip {
                                    width: Fill, height: Fill
                                    padding: Inset{
                                        left: (mod.widgets.SAFE_INSET_PAD_LEFT),
                                        right: (mod.widgets.SAFE_INSET_PAD_RIGHT),
                                    }

                                    lazy_init: true,
                                    active_page: @home_page

                                    home_page := View {
                                        width: Fill, height: Fill
                                        // Note: while the other page views have top padding, we do NOT add that here
                                        // because it is added in the header that the `HideOnScrollView` draws over this page.
                                        flow: Down

                                        mod.widgets.RoomsSideBar {}
                                    }

                                    settings_page := View {
                                        width: Fill, height: Fill

                                        CachedWidget {
                                            settings_screen := mod.widgets.SettingsScreen {}
                                        }
                                    }

                                    add_room_page := View {
                                        width: Fill, height: Fill

                                        CachedWidget {
                                            add_room_screen := mod.widgets.AddRoomScreen {}
                                        }
                                    }
                                }
                            }

                            bottom_bars +: {
                                // Show the SpacesBar right above the navigation tab bar.
                                // We wrap it in the SpacesBarWrapper in order to animate it in or out,
                                // and wrap *that* in a CachedWidget in order to maintain its shown/hidden state
                                // across AdaptiveView transitions between Mobile view mode and Desktop view mode.
                                //
                                // ... Then we wrap *that* in a ... <https://www.youtube.com/watch?v=evUWersr7pc>
                                CachedWidget {
                                    spaces_bar_wrapper := mod.widgets.SpacesBarWrapper {}
                                }

                                // At the bottom of the root view, show the navigation tab bar horizontally.
                                CachedWidget {
                                    navigation_tab_bar := mod.widgets.NavigationTabBar {}
                                }
                            }
                        }
                    }

                    stack_templates: {
                        RoomScreenStackNavigationView := mod.widgets.RobrixStackNavigationView {
                            header +: {
                                height: Fit
                                flow: Down
                                content := mod.widgets.RoomActionBarHeader {
                                    padding: Inset{
                                        left: (mod.widgets.SAFE_INSET_PAD_LEFT),
                                        right: (mod.widgets.SAFE_INSET_PAD_RIGHT),
                                    }
                                }
                                // The sync indicator bar overlaps the header's bottom edge, so only its taller
                                // offline bar makes the header grow, and `set_mobile_stack_sync_bar_height()` moves the room down for it.
                                sync_indicator_bar := mod.widgets.SyncIndicatorBar {
                                    margin: Inset{top: -3}
                                }
                            }
                            body +: {
                                // The RoomInputBar fills the bottom safe area itself, with its bottom view's own color.
                                padding: Inset{
                                    left: (mod.widgets.SAFE_INSET_PAD_LEFT),
                                    right: (mod.widgets.SAFE_INSET_PAD_RIGHT),
                                }
                                room_screen := mod.widgets.RoomScreen {
                                    room_actions +: {visible: false}
                                    // Its panel's background fills the bottom safe area too, but its content stays above it.
                                    keyboard_view +: { room_screen_wrapper +: { user_profile_sliding_pane +: { main_content +: {
                                        padding: Inset{bottom: (mod.widgets.SAFE_INSET_PAD_BOTTOM)}
                                    }}}}
                                }
                            }
                        }

                        InviteScreenStackNavigationView := mod.widgets.RobrixStackNavigationView {
                            body +: {
                                invite_screen := mod.widgets.InviteScreen {}
                            }
                        }

                        SpaceLobbyScreenStackNavigationView := mod.widgets.RobrixStackNavigationView {
                            body +: {
                                space_lobby_screen := mod.widgets.SpaceLobbyScreen {}
                            }
                        }

                        RoomPaneStackNavigationView := mod.widgets.RobrixStackNavigationView {
                            body +: {
                                room_pane_screen := mod.widgets.RoomPaneScreen {}
                            }
                        }
                    }
                }
            }
        }
    }
}


/// A simple wrapper around the SpacesBar that allows us to animate showing or hiding it.
#[derive(Script, ScriptHook, Widget, Animator)]
pub struct SpacesBarWrapper {
    #[source] source: ScriptObjectRef,
    #[deref] view: View,
    #[apply_default] animator: Animator,
    /// How far the spaces bar has been animated in, from 0 (hidden) to 1.
    #[live] shown_fraction: f64,
    /// Whether we drew the spaces bar last time (it's not drawn while hidden).
    #[rust] was_drawn: bool,
    /// The tab that was selected when the spaces bar was last shown, once it has been drawn.
    #[rust] shown_in_tab: Option<SelectedTab>,
    /// The room that the spaces bar keeps taking up while it replays its show animation.
    #[rust] held_height: f64,
}

impl Widget for SpacesBarWrapper {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        if self.animator_handle_event(cx, event).must_redraw() {
            self.redraw(cx);
        }
        // If we didn't draw the spaces bar last time, its areas are stale,
        // so hit-testing them would be totally wrong.
        if !self.was_drawn && utils::is_interactive_hit_event(event) {
            return;
        }
        self.view.handle_event(cx, event, scope);
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        // If the user went to another tab in the Desktop view mode, we only find out now, and hide.
        if self.animator_in_state(cx, ids!(spaces_bar_animator.show))
            && let Some(app_state) = scope.data.get::<AppState>()
            && *self.shown_in_tab.get_or_insert_with(|| app_state.selected_tab.clone()) != app_state.selected_tab
        {
            self.animator_cut(cx, ids!(spaces_bar_animator.hide));
        }
        // don't draw anything if we're hidden (and also not animating in)
        if self.animator_in_state(cx, ids!(spaces_bar_animator.hide))
            && !self.animator.is_track_animating(live_id!(spaces_bar_animator))
        {
            self.was_drawn = false;
            return DrawStep::done();
        }
        self.was_drawn = true;
        // While it replays its show animation, it grows within the room it already took up,
        // so the content beneath it doesn't jump.
        let mut walk = walk;
        if self.animator_in_state(cx, ids!(spaces_bar_animator.show))
            && let Size::Fixed(height) = walk.height
            && height < self.held_height
        {
            walk.margin.top += self.held_height - height;
        } else {
            self.held_height = 0.0;
        }
        self.view.draw_walk(cx, scope, walk)
    }
}

impl SpacesBarWrapperRef {
    /// Moves the spaces bar down by `offset`, without changing how much room it takes up.
    pub fn set_slide_offset(&self, offset: f64) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.view.walk.margin.top = offset;
            inner.view.walk.margin.bottom = -offset;
        }
    }

    /// Whether the spaces bar is shown or animating in, even if it's out of view.
    pub fn is_shown(&self, cx: &Cx) -> bool {
        self.borrow().is_some_and(|inner| inner.animator_in_state(cx, ids!(spaces_bar_animator.show)))
    }

    /// How far the spaces bar has been animated in, from 0 (hidden) to 1, even if it's out of view.
    pub fn shown_fraction(&self) -> f64 {
        self.borrow().map_or(0.0, |inner| inner.shown_fraction)
    }

    /// Hides the spaces bar if it's shown, optionally by animating it out.
    pub fn hide(&self, cx: &mut Cx, animate: Animate) {
        if self.is_shown(cx) && let Some(mut inner) = self.borrow_mut() {
            inner.animator_toggle(cx, false, animate, ids!(spaces_bar_animator.show), ids!(spaces_bar_animator.hide));
            inner.redraw(cx);
        }
    }

    /// Shows the spaces bar by animating it in from fully hidden, even if it was already shown but out of view.
    pub fn show_from_hidden(&self, cx: &mut Cx) {
        if let Some(mut inner) = self.borrow_mut() {
            if let Size::Fixed(height) = inner.view.walk.height {
                inner.held_height = height;
            }
            inner.animator_cut(cx, ids!(spaces_bar_animator.hide));
        }
        self.show_or_hide(cx, true);
    }

    /// Shows or hides the spaces bar by animating it in or out.
    fn show_or_hide(&self, cx: &mut Cx, show: bool) {
        let Some(mut inner) = self.borrow_mut() else { return };
        if show {
            inner.shown_in_tab = None;
            inner.animator_play(cx, ids!(spaces_bar_animator.show));
        } else {
            inner.animator_play(cx, ids!(spaces_bar_animator.hide));
        }
        if show && inner.area().is_empty() {
            // We don't draw anything while the spaces bar is hidden.
            // Thus, before we show anything for the first time, we have to redraw
            // the whole spaces bar and everything within it.
            cx.redraw_all();
        } else {
            inner.redraw(cx);
        }
    }
}


/// The variant that the main `AdaptiveView` last selected,
/// or `None` if it hasn't made its first selection yet.
///
/// Don't query this directly, instead call [`effective_is_desktop()`].
///
/// The inner value should only be modified by [`HomeScreen::apply_view_mode()`].
#[derive(Default)]
pub struct MainViewIsDesktop(Option<bool>);

/// An action emitted when the main `AdaptiveView` switches between Desktop and Mobile.
#[derive(Debug)]
pub struct MainViewVariantChangedAction;

/// An action emitted after we show a screen or reload the dock,
/// which may have take over the back gesture (cancel scope).
///
/// This is used to restore that modal's cancel scope, if it's still open.
#[derive(Debug)]
pub struct ScreenRestoredAction;

/// Returns whether the UI is currently showing the wide layout, i.e., desktop view mode.
pub fn effective_is_desktop(cx: &mut Cx) -> bool {
    cx.global::<MainViewIsDesktop>().0
        .unwrap_or(true) // Before the first selection, default to desktop view mode
}

/// Returns a copy of the given action if it navigates to a room, a space, or what a link leads to.
fn clone_navigation(action: &Action) -> Option<Action> {
    match action.downcast_ref() {
        Some(navigation @ (AppStateAction::NavigateToRoom { .. } | AppStateAction::NavigateToSpace { .. })) => Some(Box::new(navigation.clone())),
        _ => action.downcast_ref::<NavigateToLinkAction>().map(|navigation| Box::new(navigation.clone()) as Action),
    }
}

/// Returns the id of the page that shows the given navigation tab.
fn page_for_tab(tab: &SelectedTab) -> LiveId {
    match tab {
        SelectedTab::Space { .. }
        | SelectedTab::Home => id!(home_page),
        SelectedTab::Settings => id!(settings_page),
        SelectedTab::AddRoom => id!(add_room_page),
    }
}

/// A room that we'll navigate to once it has been loaded.
struct WaitingNavigation {
    destination_room: BasicRoomDetails,
    room_to_close: Option<OwnedRoomId>,
    thread_root_event_id: Option<OwnedEventId>,
}


#[derive(Script, Widget)]
pub struct HomeScreen {
    #[deref] view: View,

    /// The previously-selected navigation tab, used to determine which tab
    /// and top-level view we return to after closing the settings screen.
    ///
    /// Note that the current selected tap is stored in `AppState` so that
    /// other widgets can easily access it.
    #[rust] previous_selection: SelectedTab,

    /// The Home or Space tab that was previously selected before the transition
    /// to mobile view mode or before another transition (like going to AddRoom).
    #[rust] tab_to_restore_on_mobile: Option<SelectedTab>,

    /// The most recently applied view-mode override, used to avoid redundant
    /// calls to install a redundant `AdaptiveView` selector fn.
    #[rust] applied_view_mode: ViewModeOverride,

    /// The last effective AdaptiveView mode we observed. `Some(true)` means desktop mode.
    #[rust] last_effective_is_desktop: Option<bool>,

    /// Used to handle the go-back gesture by navigating backwards through nav history.
    #[rust] cancel_scope: Option<CancelScope>,

    #[rust] backwards_nav_button_long_press: LongPressWatcher,

    /// The place revealed behind the current screen when a swipe or back gesture starts.
    ///
    /// `Some(None)` means the root view (the rooms list).
    #[rust] interactive_pop_place: Option<Option<SelectedRoom>>,

    /// The screen that a trackpad swipe is pushing in over the current screen (or the rooms list).
    #[rust] interactive_push_place: Option<SelectedRoom>,

    /// The details of a room we're waiting on to be loaded so that we can navigate to it.
    /// This can be either a room we're waiting to join, or one we're waiting to be invited to.
    /// Also includes an optional room ID to be closed once the awaited room has been loaded.
    #[rust] waiting_to_navigate_to_room: Option<WaitingNavigation>,

    /// A navigation request that came before the rooms list existed, which we post again once that list has its rooms.
    #[rust] parked_navigation: Option<Action>,
}

impl ScriptHook for HomeScreen {
    fn on_after_new(&mut self, vm: &mut ScriptVm) {
        self.reapply_view_mode(vm);
    }

    fn on_after_reload(&mut self, vm: &mut ScriptVm) {
        self.reapply_view_mode(vm);
    }
}

impl Widget for HomeScreen {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        // Begin a cancel scope ASAP so that any modal that opens later can take precedence.
        if self.cancel_scope.is_none() {
            self.cancel_scope = Some(self.begin_cancel_scope_for(cx, CancelScopeKind::Back));
        }
        if let Event::Actions(actions) = event {
            let app_state = scope.data.get_mut::<AppState>().unwrap();

            // If a view mode change happened while drawing, we must handle it before
            // the new MainDesktopUI handles these actions, which includes loading its dock.
            self.sync_effective_view_mode(cx, app_state);

            for action in actions {
                match action.downcast_ref() {
                    Some(NavigationBarAction::GoToHome) => {
                        self.switch_to_tab(cx, app_state, SelectedTab::Home);
                    }
                    // Tapping AddRoom while it's already shown scrolls it back up to its top.
                    Some(NavigationBarAction::GoToAddRoom { search_for: None }) if app_state.selected_tab == SelectedTab::AddRoom => {
                        if let Some(page) = self.view.page_flip(cx, ids!(home_screen_page_flip))
                            .page(cx, page_for_tab(&SelectedTab::AddRoom))
                        {
                            page.add_room_screen(cx, ids!(add_room_screen)).scroll_to_top(cx);
                        }
                    }
                    Some(NavigationBarAction::GoToAddRoom { search_for }) => {
                        let stack_navigation = self.view.stack_navigation(cx, ids!(view_stack));
                        // Skip searching for a clicked link (room/space) if the user has already left
                        // the screen they initially clicked it in. On desktop, that's the Home or Space tab's dock.
                        if search_for.is_some() && (
                            stack_navigation.is_transitioning()
                            || (
                                effective_is_desktop(cx)
                                && !matches!(app_state.selected_tab, SelectedTab::Home | SelectedTab::Space { .. })
                            )
                        ) {
                            continue;
                        }
                        // TODO: we should probably change this to allow the AddRoom page to be pushed onto the stack
                        //       in addition to also being accessible from the root.
                        self.reveal_root_page_on_mobile(cx, app_state);
                        self.switch_to_tab(cx, app_state, SelectedTab::AddRoom);
                        if let Some(address) = search_for
                            && let Some(page) = self.view.page_flip(cx, ids!(home_screen_page_flip))
                                .page(cx, page_for_tab(&SelectedTab::AddRoom))
                        {
                            let add_room_screen = page.add_room_screen(cx, ids!(add_room_screen));
                            if matches!(SearchQuery::parse(address), Some(SearchQuery::UserLink(_))) {
                                add_room_screen.search_for_person(cx, address);
                            } else {
                                add_room_screen.search_for_room(cx, address);
                            }
                        }
                    }
                    Some(NavigationBarAction::CloseAddRoom) => {
                        if matches!(app_state.selected_tab, SelectedTab::AddRoom) {
                            self.close_add_room(cx, app_state);
                        }
                    }
                    Some(NavigationBarAction::GoToSpace { space_name_id }) => {
                        self.switch_to_tab(cx, app_state, SelectedTab::Space { space_name_id: space_name_id.clone() });
                    }
                    // Only open the settings screen if it is not currently open.
                    Some(NavigationBarAction::OpenSettings) => {
                        if !matches!(app_state.selected_tab, SelectedTab::Settings) {
                            cancel_all_dictation();
                            self.reveal_root_page_on_mobile(cx, app_state);
                            self.previous_selection = std::mem::replace(&mut app_state.selected_tab, SelectedTab::Settings);
                            cx.action(NavigationBarAction::TabSelected(app_state.selected_tab.clone()));
                            if let Some(settings_page) = self.update_active_page_from_selection(cx, app_state) {
                                settings_page
                                    .settings_screen(cx, ids!(settings_screen))
                                    .populate(cx, None, app_state);
                                self.view.redraw(cx);
                            } else {
                                error!("BUG: failed to set active page to show settings screen.");
                            }
                        }
                        // Tapping Settings while it's already open goes back up to its top.
                        else if let Some(settings_page) = self.view.page_flip(cx, ids!(home_screen_page_flip))
                            .page(cx, page_for_tab(&SelectedTab::Settings))
                        {
                            settings_page.settings_screen(cx, ids!(settings_screen)).return_to_top(cx);
                        }
                    }
                    Some(NavigationBarAction::CloseSettings) => {
                        if matches!(app_state.selected_tab, SelectedTab::Settings) {
                            app_state.selected_tab = self.previous_selection.clone();
                            cx.action(NavigationBarAction::TabSelected(app_state.selected_tab.clone()));
                            self.update_active_page_from_selection(cx, app_state);
                            self.view.redraw(cx);
                        }
                    }
                    Some(NavigationBarAction::ToggleSpacesBar) => {
                        let spaces_bar_wrapper = self.view.spaces_bar_wrapper(cx, ids!(spaces_bar_wrapper));
                        spaces_bar_wrapper.show_or_hide(cx, !spaces_bar_wrapper.is_shown(cx));
                    }
                    Some(NavigationBarAction::PrepareSettings) => {
                        // Calling `page()` instantiates the settings page (if needed) but doesn't show it.
                        self.view.page_flip(cx, ids!(home_screen_page_flip))
                            .page(cx, page_for_tab(&SelectedTab::Settings));
                    }
                    // We're the ones who emitted this action, so we don't need to handle it again.
                    Some(NavigationBarAction::TabSelected(_))
                    | None => { }
                }

                // React to App Settings changes that affect the HomeScreen layout.
                if let Some(AppPreferencesAction::ViewModeChanged(new_mode)) = action.downcast_ref() {
                    if *new_mode != self.applied_view_mode {
                        self.apply_view_mode(cx, *new_mode);
                        // Set & broadcast the new variant now so that the mobile cleanup in
                        // `sync_effective_view_mode()` can run before the dock reloads.
                        if !matches!(new_mode, ViewModeOverride::Automatic)
                            || cx.display_context.is_screen_size_known()
                        {
                            // this dummy parent size is only read when the screen size is unknown
                            let variant = (new_mode.variant_selector())(cx, &Vec2d::default());
                            cx.global::<MainViewIsDesktop>().0 = Some(variant == live_id!(Desktop));
                        }
                        self.view.redraw(cx);
                    }
                }

                // An invited space's InviteScreen should be shown on the main home screen's dock,
                // so navigate to that first (un-select any selected space).
                //
                // This is to ensure that we don't show a new space invite within an existing
                // unrelated space's separate dock / rooms list.
                if let SpacesBarAction::InvitedSpaceClicked { space_name_id } = action.as_widget_action().cast()
                    && !effective_is_desktop(cx)
                {
                    self.switch_to_tab(cx, app_state, SelectedTab::Home);
                    self.navigate_to_screen(cx, app_state, SelectedRoom::InvitedRoom { room_name_id: space_name_id });
                    continue;
                }

                // Handle room selections. Desktop owns tab creation in MainDesktopUI,
                // while mobile owns StackNavigation screen pushes here.
                match action.as_widget_action().cast() {
                    RoomsListAction::Selected(selected_room) if !effective_is_desktop(cx) => {
                        let is_shown = self.navigate_to_screen(cx, app_state, selected_room.clone());
                        // A pane that couldn't be popped out (e.g., mid-transition) is returned its timeline.
                        if let SelectedRoom::RoomPane { room_name_id, kind } = &selected_room
                            && !is_shown
                        {
                            let timeline_kind = room_pane::popped_out_from(room_name_id.room_id(), kind);
                            let saved = room_pane::take_popped_out_state(room_name_id.room_id(), kind);
                            room_pane::dock_when_shown(cx, timeline_kind, kind.clone(), saved);
                        }
                    }
                    // On desktop, `MainDesktopUI` handles this, so we only need to update this in mobile view mode.
                    RoomsListAction::InviteAccepted { room_name_id, kind } if !effective_is_desktop(cx) => {
                        let is_space = kind.is_space();
                        self.upgrade_mobile_invite_to_joined(cx, app_state, &room_name_id, kind);
                        cx.action(AppStateAction::UpgradedInviteToJoinedRoom {
                            room_id: room_name_id.room_id().clone(),
                            is_space,
                        });
                    }
                    _ => {}
                }

                match action.as_widget_action().cast() {
                    StackNavigationTransitionAction::ViewReleased(view_id) => {
                        let stack_navigation = self.view.stack_navigation(cx, ids!(view_stack));
                        self.hide_screen_in_released_stack_view(cx, &stack_navigation, view_id);
                    }
                    // A swipe or back gesture started dragging the current screen away,
                    // so we reveal the place that going backwards one step would show.
                    StackNavigationTransitionAction::InteractivePopStarted => {
                        let stack_navigation = self.view.stack_navigation(cx, ids!(view_stack));
                        match self.populate_previous_screen_view(cx, &stack_navigation, app_state, 1, true) {
                            Some((previous_place, view_id)) => {
                                stack_navigation.set_interactive_pop_view(cx, view_id);
                                self.interactive_pop_place = Some(previous_place);
                            }
                            None => stack_navigation.cancel_interactive_pop(cx),
                        }
                    }
                    StackNavigationTransitionAction::InteractivePopCommitted => {
                        let stack_navigation = self.view.stack_navigation(cx, ids!(view_stack));
                        let previous_place = app_state.nav_history.previous_place(app_state.selected_room.as_ref(), 1, can_show(cx));
                        // Going back may lead elsewhere at this point. For ex, if the revealed room was left.
                        if let Some(previous_place) = previous_place
                            && self.interactive_pop_place.take_if(
                                |revealed_place| is_same_place(revealed_place.as_ref(), previous_place.as_ref())
                            ).is_some()
                        {
                            self.record_going_back_to(cx, app_state, previous_place, 1);
                            if let Some(view_id) = stack_navigation.destination_view() {
                                if let Some(place) = app_state.selected_room.as_ref() {
                                    stack_navigation.set_title(cx, view_id, &place.display_name());
                                }
                                stack_navigation.view_by_id(cx, view_id).room_screen(cx, ids!(room_screen)).mark_as_opened(cx);
                            }
                        } else {
                            stack_navigation.cancel_interactive_pop(cx);
                        }
                    }
                    StackNavigationTransitionAction::InteractivePopCancelled => {
                        if let Some(revealed_place) = self.interactive_pop_place.take() {
                            Self::drop_resources_left_behind(cx, app_state, [revealed_place, None]);
                        }
                    }
                    // A trackpad swipe started dragging a screen in over the current one,
                    // so we show the place that going forwards one step would show.
                    StackNavigationTransitionAction::InteractivePushStarted => {
                        let stack_navigation = self.view.stack_navigation(cx, ids!(view_stack));
                        let current_screen = app_state.selected_room.as_ref().filter(|_| stack_navigation.current_view().is_some());
                        // Going forwards to the rooms list pops the current screen, so a swipe can't do that.
                        if matches!(app_state.selected_tab, SelectedTab::Home | SelectedTab::Space { .. })
                            && let Some(Some(next_screen)) = app_state.nav_history.next_place(current_screen, 1, can_show(cx))
                            && let Some(view_id) = self.populate_mobile_stack_view(cx, &stack_navigation, &next_screen, true)
                        {
                            stack_navigation.set_interactive_push_view(cx, view_id);
                            self.interactive_push_place = Some(next_screen);
                        } else {
                            stack_navigation.cancel_interactive_push(cx);
                        }
                    }
                    StackNavigationTransitionAction::InteractivePushCommitted => {
                        let stack_navigation = self.view.stack_navigation(cx, ids!(view_stack));
                        let current_screen = app_state.selected_room.clone().filter(|_| stack_navigation.current_view().is_some());
                        let next_place = app_state.nav_history.next_place(current_screen.as_ref(), 1, can_show(cx));
                        // Going forwards may lead elsewhere at this point. For ex, if the pushed room was left.
                        if let Some(Some(next_screen)) = next_place
                            && self.interactive_push_place.take_if(
                                |pushed_screen| is_same_place(Some(pushed_screen), Some(&next_screen))
                            ).is_some()
                        {
                            cancel_all_dictation();
                            let old_screens = Self::screens_with_resources(app_state);
                            app_state.set_selected_room(cx, Some(next_screen));
                            app_state.nav_history.record_going_forward_from(current_screen, 1, can_show(cx));
                            Self::drop_resources_left_behind(cx, app_state, old_screens);
                            if let Some(view_id) = stack_navigation.destination_view() {
                                stack_navigation.view_by_id(cx, view_id).room_screen(cx, ids!(room_screen)).mark_as_opened(cx);
                            }
                        } else {
                            stack_navigation.cancel_interactive_push(cx);
                        }
                    }
                    StackNavigationTransitionAction::InteractivePushCancelled => {
                        if let Some(pushed_screen) = self.interactive_push_place.take() {
                            Self::drop_resources_left_behind(cx, app_state, [Some(pushed_screen), None]);
                        }
                    }
                    _ => {}
                }

                // In mobile view mode, the room action bar is in the stack nav header (outside the RoomScreen),
                // so we have to forward a button click to its RoomScreen in the same stack view.
                match action.as_widget_action().cast() {
                    RoomActionBarAction::LayoutChanged { .. } | RoomActionBarAction::None => {}
                    bar_action => {
                        let stack_navigation = self.view.stack_navigation(cx, ids!(view_stack));
                        for view_id in stack_navigation.dynamic_stack_view_ids() {
                            let stack_view = stack_navigation.view_by_id(cx, view_id);
                            let header = stack_view.room_action_bar(cx, ids!(header.content));
                            if action.as_widget_action().widget_uid_eq(header.widget_uid()).is_some() {
                                stack_view.room_screen(cx, ids!(room_screen)).handle_room_action_bar_action(cx, bar_action);
                                break;
                            }
                        }
                    }
                }

                // Likewise, we highlight the buttons in that action bar of the panes shown in its RoomScreen.
                if let RoomPaneDockAction::ShownPanesChanged(kinds) = action.as_widget_action().cast() {
                    let stack_navigation = self.view.stack_navigation(cx, ids!(view_stack));
                    for view_id in stack_navigation.dynamic_stack_view_ids() {
                        let stack_view = stack_navigation.view_by_id(cx, view_id);
                        let dock_uid = stack_view.widget(cx, ids!(room_pane_dock)).widget_uid();
                        if action.as_widget_action().widget_uid_eq(dock_uid).is_some() {
                            stack_view.room_action_bar(cx, ids!(header.content)).set_shown_panes(cx, kinds);
                            break;
                        }
                    }
                }

                // Handle a popped-out room pane being returned to its room: we must show that room.
                if let RoomPaneScreenAction::ReturnToRoom { room_name_id, kind } = action.as_widget_action().cast()
                    && !effective_is_desktop(cx)
                {
                    self.return_to_room_from_pane(cx, app_state, room_name_id, kind);
                }
                if let RoomPaneScreenAction::ShowPaneInPlace { room_name_id, kind } = action.as_widget_action().cast()
                    && !effective_is_desktop(cx)
                {
                    self.navigate_to_screen(cx, app_state, SelectedRoom::RoomPane { room_name_id, kind });
                }

                // A pinned message was clicked in a popped-out pane, or in a pane docked in another timeline,
                // so show the timeline that contains it, and then jump to it there.
                if !effective_is_desktop(cx)
                    && let PinnedMessagesListAction::MessageClicked { room_name_id, timeline_kind, event_id, description } = action.as_widget_action().cast()
                    && self.return_pane_to_screen(cx, app_state, room_pane::timeline_screen(&room_name_id, &timeline_kind))
                {
                    self.jump_to_event_when_shown(cx, &timeline_kind, event_id, description);
                    // Navigating away hid the pinned messages pane, so we show it again here.
                    let saved = self.save_pane_screen_state(cx);
                    room_pane::dock_when_shown(cx, timeline_kind, RoomPaneKind::PinnedMessages, saved);
                }

                // The rooms list is built on the home page's first draw, so wait for that and for the signal after it.
                // The same goes for the desktop UI, which goes to linked messages itself.
                if !cx.has_global::<RoomsListRef>() && let Some(navigation) = clone_navigation(action) {
                    self.parked_navigation = Some(navigation);
                    continue;
                }

                // A clicked room/space link leads to another screen, so show that screen
                // and then jump to the linked event in it.
                // If that screen is already open somewhere, we just go to it directly.
                if !effective_is_desktop(cx) {
                    match action.downcast_ref() {
                        Some(NavigateToLinkAction::Screen(screen)) => {
                            self.navigate_to_screen(cx, app_state, screen.clone());
                        }
                        Some(NavigateToLinkAction::Event { room_name_id, timeline_kind, event_id, description }) => {
                            let timeline_screen = room_pane::timeline_screen(room_name_id, timeline_kind);
                            if self.navigate_to_screen(cx, app_state, timeline_screen) {
                                self.jump_to_event_when_shown(cx, timeline_kind, event_id.clone(), description.clone());
                            }
                        }
                        Some(NavigateToLinkAction::Mention { room_name_id, mention }) => {
                            let timeline_kind = mention.timeline_kind(room_name_id.room_id());
                            if self.navigate_to_screen(cx, app_state, room_pane::timeline_screen(room_name_id, &timeline_kind))
                                && let Some(room_screen) = self.destination_room_screen(cx)
                            {
                                room_screen.jump_to_mention_when_shown(cx, &timeline_kind, mention.clone());
                            }
                        }
                        None => {}
                    }
                }

                if let RoomActionBarAction::LayoutChanged { new_height } = action.as_widget_action().cast() {
                    let stack_navigation = self.view.stack_navigation(cx, ids!(view_stack));
                    // Both the root view and other stacked views can co-exist during an animation,
                    // so we need to make sure we know which header is being shown
                    // (the rooms list or a room screen) so we can adjust for its height.
                    for view_id in stack_navigation.dynamic_stack_view_ids() {
                        let stack_view = stack_navigation.view_by_id(cx, view_id);
                        let header = stack_view.room_action_bar(cx, ids!(header.content));
                        if action.as_widget_action().widget_uid_eq(header.widget_uid()).is_some() {
                            Self::set_mobile_stack_header_height(cx, &stack_view, new_height);
                            break;
                        }
                    }
                }

                // A sync status change can show or hide the offline bar in each room's header.
                if action.downcast_ref::<RoomsListHeaderAction>().is_some() {
                    let stack_navigation = self.view.stack_navigation(cx, ids!(view_stack));
                    for view_id in stack_navigation.dynamic_stack_view_ids() {
                        let stack_view = stack_navigation.view_by_id(cx, view_id);
                        Self::set_mobile_stack_sync_bar_height(cx, &stack_view);
                    }
                }

                // When a stack navigation pop is requested (back button pressed),
                // reveal the previous screen from the nav history.
                if let StackNavigationAction::Pop = action.as_widget_action().cast() {
                    self.pop_selected_screen_view(cx, app_state, 1);
                }

                // Going back pops the shown screen, or shows the previous screen atop the rooms list.
                if let Some(GoBackAction { steps }) = action.downcast_ref() && !effective_is_desktop(cx) {
                    let mut steps = *steps;
                    // The first step back from the AddRoom screen just closes it.
                    if matches!(app_state.selected_tab, SelectedTab::AddRoom) {
                        self.close_add_room(cx, app_state);
                        steps -= 1;
                    }
                    if self.view.stack_navigation(cx, ids!(view_stack)).destination_view().is_some() {
                        self.pop_selected_screen_view(cx, app_state, steps);
                    } else {
                        self.go_back_from_rooms_list(cx, app_state, steps, || true);
                    }
                }

                if let Some(GoForwardAction { steps }) = action.downcast_ref() && !effective_is_desktop(cx) {
                    let stack_navigation = self.view.stack_navigation(cx, ids!(view_stack));
                    let current_screen = app_state.selected_room.clone().filter(|_| stack_navigation.current_view().is_some());
                    if let Some(next_place) = app_state.nav_history.next_place(current_screen.as_ref(), *steps, can_show(cx)) {
                        let old_screens = Self::screens_with_resources(app_state);
                        let is_shown = match next_place {
                            Some(next_screen) => self.push_selected_screen_view(cx, app_state, next_screen, Animate::Yes),
                            // In mobile view mode, the rooms list *is* the root/home view.
                            None if !stack_navigation.is_transitioning() => {
                                app_state.set_selected_room(cx, None);
                                self.pop_to_rooms_list(cx);
                                true
                            }
                            None => false,
                        };
                        if is_shown {
                            app_state.nav_history.record_going_forward_from(current_screen, *steps, can_show(cx));
                            Self::drop_resources_left_behind(cx, app_state, old_screens);
                        }
                    }
                }

                if let Some(
                    AppStateAction::RoomNameUpdated(new_room_name)
                    | AppStateAction::RoomLoadedSuccessfully { room_name_id: new_room_name, .. }
                ) = action.downcast_ref() {
                    self.previous_selection.update_space_name(new_room_name);
                    let stack_navigation = self.view.stack_navigation(cx, ids!(view_stack));
                    if let Some(view_id) = stack_navigation.destination_view()
                        && let Some(room) = app_state.selected_room.as_ref()
                        && room.room_id() == new_room_name.room_id()
                    {
                        stack_navigation.set_title(cx, view_id, &room.display_name());
                    }
                }

                if let Some(LogoutAction::ClearAppState { .. }) = action.downcast_ref() {
                    self.tab_to_restore_on_mobile = None;
                    // The login screen hides this view, so stop any in-progress backwards swipes.
                    self.view.stack_navigation(cx, ids!(view_stack)).end_interactive_transition_without_animation(cx);
                    self.interactive_pop_place = None;
                    self.interactive_push_place = None;
                    // The next login starts from the rooms list, not from the last account's open room.
                    self.view.stack_navigation(cx, ids!(view_stack)).pop_to_root(cx);
                    self.waiting_to_navigate_to_room = None;
                    self.parked_navigation = None;
                }

                match action.downcast_ref() {
                    Some(AppStateAction::NavigateToRoom { room_to_close, destination_room, thread_root_event_id }) => {
                        let rooms_list = cx.get_global::<RoomsListRef>();
                        let room_state = rooms_list.get_room_state(destination_room.room_id());
                        // We use the rooms list's name for this room, since the given name may be outdated.
                        let current_room = rooms_list.get_room_name(destination_room.room_id()).map(BasicRoomDetails::Name);
                        self.navigate_to_room(
                            cx,
                            app_state,
                            room_to_close.as_ref(),
                            current_room.as_ref().unwrap_or(destination_room),
                            room_state,
                            thread_root_event_id.as_ref(),
                        );
                    }
                    Some(AppStateAction::NavigateToSpace { space_name_id }) => {
                        self.navigate_to_space(cx, app_state, BasicRoomDetails::Name(space_name_id.clone()), None);
                    }
                    // If we successfully loaded a room that we were waiting on,
                    // we can now navigate to it and optionally close a previous room.
                    Some(AppStateAction::RoomLoadedSuccessfully { room_name_id, is_invite }) if
                        self.waiting_to_navigate_to_room.as_ref()
                            .is_some_and(|waiting| waiting.destination_room.room_id() == room_name_id.room_id()) =>
                    {
                        log!("Loaded awaited room {room_name_id:?}, navigating to it now...");
                        if let Some(waiting) = self.waiting_to_navigate_to_room.take() {
                            // The rooms list might not have added this room yet, so we don't ask it for the room's state.
                            let room_state = if *is_invite { RoomState::Invited } else { RoomState::Joined };
                            self.navigate_to_room(
                                cx,
                                app_state,
                                waiting.room_to_close.as_ref(),
                                &BasicRoomDetails::Name(room_name_id.clone()),
                                Some(room_state),
                                waiting.thread_root_event_id.as_ref(),
                            );
                        }
                    }
                    _ => {}
                }

                // The room we're waiting to navigate to still isn't loaded, so we offer to join it.
                if let Some(OutdatedRoomNotLoaded { room_id }) = action.downcast_ref()
                    && let Some(WaitingNavigation { destination_room, .. }) = self.waiting_to_navigate_to_room.as_ref()
                        .filter(|waiting| waiting.destination_room.room_id() == room_id)
                {
                    log!("Destination room {:?} not loaded, showing join modal...", destination_room.room_name_id());
                    cx.action(JoinLeaveRoomModalAction::Open {
                        kind: JoinLeaveModalKind::JoinRoom {
                            details: destination_room.clone(),
                            is_space: destination_room.is_space(),
                            via: destination_room.via().to_vec(),
                        },
                        show_tip: false,
                    });
                }

                // If we couldn't join that room, we no longer wait for it, or else we'd go there upon a later invite.
                if let Some(JoinRoomResultAction::Failed { room_id, .. }) = action.downcast_ref() {
                    self.waiting_to_navigate_to_room.take_if(|waiting| waiting.destination_room.room_id() == room_id);
                }

                // Unlike a room, a space never gets loaded into the rooms list,
                // so we navigate to a space as soon as we've joined it.
                if let Some(JoinRoomResultAction::Joined { room_id, is_space: true }) = action.downcast_ref()
                    && let Some(WaitingNavigation { destination_room: space, room_to_close, .. }) = self.waiting_to_navigate_to_room
                        .take_if(|waiting| waiting.destination_room.room_id() == room_id)
                {
                    self.navigate_to_space(cx, app_state, space, room_to_close);
                }
                // We now know where to show the joined space that we're navigating to.
                if let Some(SpaceRoomListAction::JoinedSpaceAncestor { space_name_id, dock_space, .. }) = action.downcast_ref()
                    && let Some(WaitingNavigation { room_to_close, .. }) = self.waiting_to_navigate_to_room
                        .take_if(|waiting| waiting.destination_room.room_id() == space_name_id.room_id())
                {
                    self.show_joined_space(cx, app_state, space_name_id, dock_space.as_ref(), room_to_close.as_ref());
                }

                // A space that the user just left can't stay on the mobile screen stack or in the nav history.
                if let Some(SpaceRoomListAction::LeaveSpaceResult { space_name_id, result: Ok(()) }) = action.downcast_ref() {
                    let left_space = SelectedRoom::Space { space_name_id: space_name_id.clone() };
                    if !effective_is_desktop(cx) && app_state.selected_room.as_ref() == Some(&left_space) {
                        self.pop_selected_screen_view(cx, app_state, 1);
                    }
                    app_state.nav_history.remove(&left_space, app_state.selected_room.as_ref());
                }
            }

            // Once the rooms list is shown again and stack nav finished its transition animation,
            // we show the selected screen atop it.
            // We do this after handling all actions, such that a screen opened as a result of one
            // of those actions (e.g., joining or going to a room via AddRoom) is shown on the top.
            let is_transitioning = self.view.stack_navigation(cx, ids!(view_stack)).is_transitioning();
            if let Some(tab) = self.tab_to_restore_on_mobile
                .take_if(|_| page_for_tab(&app_state.selected_tab) == id!(home_page) && !is_transitioning)
            {
                if tab == app_state.selected_tab {
                    self.restore_selected_screen_view(cx, app_state);
                } else if self.view.stack_navigation(cx, ids!(view_stack)).destination_view().is_none() {
                    // Another rooms list is shown now instead of the selected screen.
                    let old_screens = Self::screens_with_resources(app_state);
                    let old_screen = app_state.set_selected_room(cx, None);
                    app_state.nav_history.record_navigation_from(old_screen);
                    Self::drop_resources_left_behind(cx, app_state, old_screens);
                }
            }
        }

        self.view.handle_event(cx, event, scope);

        // With this signal, the rooms list took in the rooms that were loaded before it existed.
        // If we continued a parked navigation any earlier, we'd wait forever for its room to be loaded.
        if matches!(event, Event::Signal)
            && let Some(navigation) = self.parked_navigation.take_if(|_| cx.has_global::<RoomsListRef>())
        {
            cx.extend_actions(vec![navigation]);
        }

        // Now that we've forwarded the event (above) to our children, the AdaptiveView instance
        // has properly updated its view mode, so we can now query and sync it across robrix.
        if let Event::Actions(_) = event {
            let app_state = scope.data.get_mut::<AppState>().unwrap();
            self.sync_effective_view_mode(cx, app_state);
        }

        // The go-back gesture closes the AddRoom screen,
        // and on the mobile rooms list, it returns to the previous place in the nav history.
        if self.cancel_scope.as_ref().is_some_and(|s| cx.owns_cancel(s))
            && (matches!(event, Event::BackPressed { .. }) || matches!(event, Event::MouseUp(e) if e.button.is_back()))
        {
            let app_state = scope.data.get_mut::<AppState>().unwrap();
            let should_go_back = || event.back_pressed() || matches!(event, Event::MouseUp(e) if e.button.is_back());
            if matches!(app_state.selected_tab, SelectedTab::AddRoom) {
                if should_go_back() {
                    self.close_add_room(cx, app_state);
                }
            } else if !effective_is_desktop(cx) {
                self.go_back_from_rooms_list(cx, app_state, 1, should_go_back);
            }
        }

        // A long click/press on the stack nav header's back button also shows the nav history popup menu.
        let back_button_with_uid = |cx: &mut Cx, uid: WidgetUid| {
            let stack_navigation = self.view.stack_navigation(cx, ids!(view_stack));
            stack_navigation.dynamic_stack_view_ids().into_iter()
                .map(|view_id| stack_navigation.view_by_id(cx, view_id).button(cx, ids!(left_button)))
                .find(|button| button.widget_uid() == uid)
        };

        if let Some((uid, held_pointer)) = self.backwards_nav_button_long_press.handle_event(cx, event, |cx, uid| back_button_with_uid(cx, uid).is_some())
            && let Some(back_button) = back_button_with_uid(cx, uid)
        {
            request_nav_history_menu(cx, NavHistoryDirection::Back, &back_button, held_pointer);
        }
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        let app_state = scope.data.get_mut::<AppState>().unwrap();
        // Note: We need to update the active page before drawing,
        // because if we switched between Desktop and Mobile views,
        // the PageFlip widget will have been reset to its default,
        // so we must re-set it to the correct page based on `app_state.selected_tab`.
        self.update_active_page_from_selection(cx, app_state);
        // That built the home page and its rooms list, so a navigation we parked can go ahead upon the next signal.
        if self.parked_navigation.is_some() && cx.has_global::<RoomsListRef>() {
            SignalToUI::set_ui_signal();
        }

        self.view.draw_walk(cx, scope, walk)
    }
}

impl HomeScreen {
    /// Installs a variant selector on the main `AdaptiveView` that honors the
    /// current [`ViewModeOverride`] preference, and publishes each choice so
    /// that `effective_is_desktop()` always matches that same view mode.
    fn apply_view_mode(&mut self, cx: &mut Cx, mode: ViewModeOverride) {
        let mut select_variant = mode.variant_selector();
        self.view
            .adaptive_view(cx, ids!(main_adaptive_view))
            .set_variant_selector(move |cx, parent_size| {
                let variant = select_variant(cx, parent_size);
                let is_desktop = variant == live_id!(Desktop);
                if cx.global::<MainViewIsDesktop>().0.replace(is_desktop) != Some(is_desktop) {
                    cx.action(MainViewVariantChangedAction);
                }
                variant
            });
        self.applied_view_mode = mode;
    }

    /// Reinstalls the AdaptiveView variant selector based on the current user preference.
    fn reapply_view_mode(&mut self, vm: &mut ScriptVm) {
        vm.with_cx_mut(|cx| {
            let mode = cx.global::<AppPreferencesGlobal>().0.view_mode;
            self.apply_view_mode(cx, mode);
        });
    }

    fn sync_effective_view_mode(&mut self, cx: &mut Cx, app_state: &mut AppState) {
        // Do nothing until the AdaptiveView instance has actually selected a variant
        let Some(is_desktop) = cx.global::<MainViewIsDesktop>().0 else { return };
        let Some(was_desktop) = self.last_effective_is_desktop.replace(is_desktop) else {
            return;
        };
        if was_desktop == is_desktop {
            return;
        }

        // If we transitioned from mobile to desktop view mode, the dock will only show
        // the current screen plus the screens in its saved dock state,
        // so free the resources from any other screens that won't be shown anymore.
        if is_desktop {
            for screen in app_state.nav_history.back.iter().flatten() {
                if app_state.selected_room.as_ref() != Some(screen) {
                    screen.drop_resources_unless_in_saved_dock(cx, app_state);
                }
            }
        }
        self.tab_to_restore_on_mobile = None;

        // If the mentionable popup was shown, close it because the whole UI has changed/moved.
        if cx.has_global::<MentionablePopupRef>() {
            cx.get_global::<MentionablePopupRef>().clone().cancel(cx);
        }

        self.clear_mobile_navigation_state(cx);

        // Transitioning to mobile view mode shows the current screen atop the rooms list.
        if !is_desktop && app_state.selected_room.is_some() {
            if page_for_tab(&app_state.selected_tab) == id!(home_page)
                && !self.view.stack_navigation(cx, ids!(view_stack)).is_empty()
            {
                self.restore_selected_screen_view(cx, app_state);
            } else {
                // Settings or AddRoom may be hiding the rooms list that the current screen goes atop of. If not, the mobile
                // view doesn't exist yet (e.g., a restored view mode was applied upon login), so we start on the rooms list.
                self.tab_to_restore_on_mobile = match &app_state.selected_tab {
                    SelectedTab::AddRoom | SelectedTab::Settings => matches!(self.previous_selection, SelectedTab::Home | SelectedTab::Space { .. })
                        .then(|| self.previous_selection.clone()),
                    SelectedTab::Home | SelectedTab::Space { .. } => None,
                };
                if self.tab_to_restore_on_mobile.is_none() {
                    let old_screens = Self::screens_with_resources(app_state);
                    let old_screen = app_state.set_selected_room(cx, None);
                    app_state.nav_history.record_navigation_from(old_screen);
                    Self::drop_resources_left_behind(cx, app_state, old_screens);
                    // This overrides any focus that a dock loaded in this batch has yet to apply.
                    cx.action(AppStateAction::FocusNone);
                }
            }
        }
    }

    /// Shows the selected screen atop the mobile rooms list without animating it in.
    ///
    /// This is useful for showing the screen that was last selected in the desktop view mode
    /// (before we switched to mobile view mode)..
    fn restore_selected_screen_view(&mut self, cx: &mut Cx, app_state: &mut AppState) {
        let stack_navigation = self.view.stack_navigation(cx, ids!(view_stack));
        // If another screen was just opened atop the rooms list, don't put this one in front of it.
        if stack_navigation.current_view().is_some() || stack_navigation.is_transitioning() {
            return;
        }
        let Some(screen) = app_state.selected_room.clone() else { return };
        // Skip any screens for rooms that the user has left.
        let can_show = can_show(cx);
        if can_show(Some(&screen)) {
            self.push_selected_screen_view(cx, app_state, screen, Animate::No);
        } else {
            app_state.set_selected_room(cx, None);
        }
    }

    fn update_active_page_from_selection(
        &mut self,
        cx: &mut Cx,
        app_state: &mut AppState,
    ) -> Option<WidgetRef> {
        let page_flip = self.view.page_flip(cx, ids!(home_screen_page_flip));
        // The home page must exist even behind AddRoom or Settings, in order for its
        // rooms list and desktop dock to keep handling events like room updates or logout.
        page_flip.page(cx, id!(home_page));
        page_flip.set_active_page(cx, page_for_tab(&app_state.selected_tab))
    }

    fn set_mobile_stack_header_height(cx: &mut Cx, stack_view: &WidgetRef, height: f64) {
        if let Some(mut body) = stack_view.view(cx, ids!(body)).borrow_mut() {
            // The header also covers the status bar area above its content.
            body.walk.margin.top = height + cx.display_context.safe_area_insets.top;
        }
        stack_view.redraw(cx);
    }

    /// Moves a room down to below its header's sync indicator bar, which makes the header taller while we're offline.
    fn set_mobile_stack_sync_bar_height(cx: &mut Cx, stack_view: &WidgetRef) {
        let height = stack_view.sync_indicator_bar(cx, ids!(header.sync_indicator_bar)).extra_height(cx);
        if let Some(mut body) = stack_view.view(cx, ids!(body)).borrow_mut()
            && body.layout.padding.top != height
        {
            body.layout.padding.top = height;
            body.redraw(cx);
        }
    }

    /// Populates a `StackNavigationView` with the given room/screen's info.
    ///
    /// Returns the LiveId of the view that should be pushed onto or revealed by
    /// the stack navigation widget.
    fn populate_mobile_stack_view(
        &mut self,
        cx: &mut Cx,
        stack_navigation: &StackNavigationRef,
        selected_screen: &SelectedRoom,
        is_revealed_by_swipe: bool,
    ) -> Option<LiveId> {
        let view_id = match selected_screen {
            SelectedRoom::JoinedRoom { room_name_id }
            | SelectedRoom::Thread { room_name_id, .. } => {
                let Some((view_id, stack_navigation_view)) =
                    stack_navigation.create_view_from_template(cx, id!(RoomScreenStackNavigationView))
                else {
                    error!("BUG: failed to create mobile RoomScreen StackNavigationView");
                    return None;
                };
                Self::hide_displayed_stack_screen(cx, &stack_navigation_view);
                let room_action_bar = stack_navigation_view.room_action_bar(cx, ids!(header.content));
                room_action_bar.set_expanded(cx, false, false);
                room_action_bar.set_room_id(cx, Some(room_name_id.room_id().clone()));
                Self::set_mobile_stack_header_height(cx, &stack_navigation_view, 45.0);
                Self::set_mobile_stack_sync_bar_height(cx, &stack_navigation_view);
                let thread_root = if let SelectedRoom::Thread { thread_root_event_id, .. } = selected_screen {
                    Some(thread_root_event_id.clone())
                } else {
                    None
                };
                let room_screen = stack_navigation_view.room_screen(cx, ids!(room_screen));
                if is_revealed_by_swipe {
                    room_screen.mark_as_revealed_by_swipe();
                }
                room_screen.set_displayed_room(cx, room_name_id, thread_root);
                view_id
            }
            SelectedRoom::InvitedRoom { room_name_id } => {
                let Some((view_id, stack_navigation_view)) =
                    stack_navigation.create_view_from_template(cx, id!(InviteScreenStackNavigationView))
                else {
                    error!("BUG: failed to create mobile InviteScreen StackNavigationView");
                    return None;
                };
                Self::hide_displayed_stack_screen(cx, &stack_navigation_view);
                stack_navigation_view
                    .invite_screen(cx, ids!(invite_screen))
                    .set_displayed_invite(cx, room_name_id);
                view_id
            }
            SelectedRoom::Space { space_name_id } => {
                let Some((view_id, stack_navigation_view)) =
                    stack_navigation.create_view_from_template(cx, id!(SpaceLobbyScreenStackNavigationView))
                else {
                    error!("BUG: failed to create mobile SpaceLobbyScreen StackNavigationView");
                    return None;
                };
                Self::hide_displayed_stack_screen(cx, &stack_navigation_view);
                stack_navigation_view
                    .space_lobby_screen(cx, ids!(space_lobby_screen))
                    .set_displayed_space(cx, space_name_id);
                view_id
            }
            SelectedRoom::RoomPane { room_name_id, kind } => {
                let Some((view_id, stack_navigation_view)) =
                    stack_navigation.create_view_from_template(cx, id!(RoomPaneStackNavigationView))
                else {
                    error!("BUG: failed to create mobile RoomPaneScreen StackNavigationView");
                    return None;
                };
                Self::hide_displayed_stack_screen(cx, &stack_navigation_view);
                stack_navigation_view
                    .room_pane_screen(cx, ids!(room_pane_screen))
                    .set_displayed(cx, room_name_id, kind.clone());
                view_id
            }
        };

        stack_navigation.set_title(cx, view_id, &selected_screen.display_name());
        Some(view_id)
    }

    /// Hides the screen within a stack view that was released by the StackNavigation widget.
    fn hide_screen_in_released_stack_view(
        &mut self,
        cx: &mut Cx,
        stack_navigation: &StackNavigationRef,
        view_id: LiveId,
    ) {
        if stack_navigation.stack_view_ids().contains(&view_id) {
            return;
        }
        let stack_navigation_view = stack_navigation.view_by_id(cx, view_id);
        Self::hide_displayed_stack_screen(cx, &stack_navigation_view);
    }

    fn clear_mobile_navigation_state(&mut self, cx: &mut Cx) {
        let stack_navigation = self.view.stack_navigation(cx, ids!(view_stack));
        stack_navigation.end_interactive_transition_without_animation(cx);
        for view_id in stack_navigation.dynamic_stack_view_ids() {
            let stack_navigation_view = stack_navigation.view_by_id(cx, view_id);
            Self::hide_displayed_stack_screen(cx, &stack_navigation_view);
        }
        // Also go back to the root stack view to ensure no old roomscreens persist.
        stack_navigation.pop_to_root(cx);
    }

    fn hide_displayed_stack_screen(cx: &mut Cx, stack_navigation_view: &WidgetRef) {
        stack_navigation_view
            .room_screen(cx, ids!(room_screen))
            .hide_displayed_room(cx);
        stack_navigation_view
            .invite_screen(cx, ids!(invite_screen))
            .hide_displayed_invite(cx);
        stack_navigation_view
            .space_lobby_screen(cx, ids!(space_lobby_screen))
            .hide_displayed_space(cx);
        stack_navigation_view
            .room_pane_screen(cx, ids!(room_pane_screen))
            .hide_displayed(cx);
    }

    /// Pushes the given screen onto the mobile nav stack without touching the nav history,
    /// animating it in unless `animate` is `No`. Returns whether it was pushed (not mid-transition).
    fn push_selected_screen_view(
        &mut self,
        cx: &mut Cx,
        app_state: &mut AppState,
        sr: SelectedRoom,
        animate: Animate,
    ) -> bool {
        let stack_navigation = self.view.stack_navigation(cx, ids!(view_stack));
        if stack_navigation.is_transitioning() {
            return false;
        }
        let Some(view_id) = self.populate_mobile_stack_view(cx, &stack_navigation, &sr, false) else {
            return false;
        };
        app_state.set_selected_room(cx, Some(sr));
        // The pushed screen covers whatever the user was dictating into.
        cancel_all_dictation();
        match animate {
            Animate::Yes => stack_navigation.push(cx, view_id),
            Animate::No => stack_navigation.push_without_animation(cx, view_id),
        }
        cx.action(ScreenRestoredAction);
        self.view.redraw(cx);
        true
    }

    /// Switches to (selects) the given navigation tab, if it isn't already the selected one.
    fn switch_to_tab(&mut self, cx: &mut Cx, app_state: &mut AppState, new_tab: SelectedTab) {
        if app_state.selected_tab == new_tab { return }
        cancel_all_dictation();
        self.previous_selection = std::mem::replace(&mut app_state.selected_tab, new_tab);
        cx.action(NavigationBarAction::TabSelected(app_state.selected_tab.clone()));
        self.update_active_page_from_selection(cx, app_state);
        self.view.redraw(cx);
    }

    /// On mobile, the AddRoom and Settings pages are at the root view (beneath any screens pushed onto the stack),
    /// so we have to pop all of them off to show either page.
    fn reveal_root_page_on_mobile(&mut self, cx: &mut Cx, app_state: &AppState) {
        let stack_navigation = self.view.stack_navigation(cx, ids!(view_stack));
        if !effective_is_desktop(cx)
            && stack_navigation.current_view().is_some()
            && !stack_navigation.is_transitioning()
        {
            // As with the desktop dock, the current screen in mobile view mode stays selected
            // such that once that page is closed, we can go back to that current screen.
            self.tab_to_restore_on_mobile = Some(app_state.selected_tab.clone());
            self.pop_to_rooms_list(cx);
        }
    }

    /// Closes the AddRoom screen by showing the Home or Space tab that it covered.
    fn close_add_room(&mut self, cx: &mut Cx, app_state: &mut AppState) {
        // AddRoom doesn't affect which space is selected, so we go back to that space (or Home).
        let tab = cx.get_global::<RoomsListRef>().get_selected_space()
            .map_or(SelectedTab::Home, |space_name_id| SelectedTab::Space { space_name_id });
        self.switch_to_tab(cx, app_state, tab);
        // In mobile view mode, the screen waiting behind AddRoom is shown again right away.
        let is_transitioning = self.view.stack_navigation(cx, ids!(view_stack)).is_transitioning();
        if self.tab_to_restore_on_mobile
            .take_if(|tab| *tab == app_state.selected_tab && !is_transitioning)
            .is_some()
        {
            self.restore_selected_screen_view(cx, app_state);
        }
    }

    /// Upgrades a room's or space's InviteScreen that is being shown in mobile view mode
    /// to that newly-joined RoomScreen or SpaceLobbyScreen.
    fn upgrade_mobile_invite_to_joined(
        &mut self,
        cx: &mut Cx,
        app_state: &mut AppState,
        room_name_id: &RoomNameId,
        kind: AcceptedInviteKind,
    ) {
        let is_space = kind.is_space();
        let room_id = room_name_id.room_id();
        let is_this_invite = |sr: &SelectedRoom| matches!(
            sr, SelectedRoom::InvitedRoom { room_name_id: r } if r.room_id() == room_id
        );
        if app_state.selected_room.as_ref().is_some_and(is_this_invite) {
            // The new SpaceLobbyScreen should be shown within its top-level ancestor space's tab/dock,
            // so navigate to that, which also sets the rooms list into that space's mode.
            if let AcceptedInviteKind::Space { dock_space: Some(dock_space) } = &kind {
                self.switch_to_tab(cx, app_state, SelectedTab::Space { space_name_id: dock_space.clone() });
            }
            self.view.stack_navigation(cx, ids!(view_stack)).end_interactive_transition_without_animation(cx);
            // The joined screen takes the invite screen's place, so going back won't show the invite.
            self.push_selected_screen_view(
                cx,
                app_state,
                SelectedRoom::to_joined(room_name_id.clone(), is_space),
                Animate::Yes,
            );
        }
    }

    /// Returns the current popped-out room pane screen to its parent room's screen,
    /// and docks that pane in that room screen.
    fn return_to_room_from_pane(&mut self, cx: &mut Cx, app_state: &mut AppState, room_name_id: RoomNameId, kind: RoomPaneKind) {
        if !matches!(app_state.selected_room, Some(SelectedRoom::RoomPane { .. })) {
            return;
        }
        let (screen, timeline_kind) = room_pane::get_return_destination(cx, &room_name_id, &kind);
        if self.return_pane_to_screen(cx, app_state, screen) {
            let saved = self.save_pane_screen_state(cx);
            room_pane::dock_when_shown(cx, timeline_kind, kind, saved);
        }
    }

    /// Returns the state of the pane in the popped-out pane screen that we just
    /// navigated away from, such that the pane can be docked again into its parent roomscreen.
    fn save_pane_screen_state(&self, cx: &mut Cx) -> Option<SavedPaneContent> {
        let stack_navigation = self.view.stack_navigation(cx, ids!(view_stack));
        stack_navigation.dynamic_stack_view_ids().into_iter().find_map(|view_id|
            stack_navigation.view_by_id(cx, view_id).room_pane_screen(cx, ids!(room_pane_screen)).save_state()
        )
    }

    /// Shows the given screen, such that going back from it returns to the current screen.
    /// Returns whether the given screen is now shown (or being transitioned to).
    fn navigate_to_screen(&mut self, cx: &mut Cx, app_state: &mut AppState, screen: SelectedRoom) -> bool {
        let stack_navigation = self.view.stack_navigation(cx, ids!(view_stack));
        // We can't navigate during a transition, so just don't do anything,
        // and let the user just try again.
        if stack_navigation.is_transitioning() {
            crate::notifications::clear_tapped_timeline(cx);
            return false;
        }

        // A screen with the same room ID but another type (e.g., a joined room vs. an invite) is a different screen.
        let is_screen = |sr: &SelectedRoom| is_same_place(Some(sr), Some(&screen));
        let is_shown = stack_navigation.current_view().is_some();
        // Without a shown screen, we're on the rooms list (home) even if a room is still selected,
        // unless that room is waiting behind AddRoom or Settings to be shown again.
        let current_screen = app_state.selected_room.clone()
            .filter(|_| is_shown || self.tab_to_restore_on_mobile.is_some());
        let is_current = current_screen.as_ref().is_some_and(is_screen);
        if is_current && is_shown {
            return true;
        }
        let old_screens = Self::screens_with_resources(app_state);
        let animate = if current_screen.as_ref().is_some_and(|current| room_pane::share_spot(current, &screen)) {
            Animate::No
        } else {
            Animate::Yes
        };
        let is_pushed = self.push_selected_screen_view(cx, app_state, screen, animate);
        if is_pushed {
            self.tab_to_restore_on_mobile = None;
            // If we just re-showed the current screen (it was hidden behind AddRoom or Settings),
            // we don't record it in the history, or else going back from it would return to itself.
            if !is_current {
                app_state.nav_history.record_navigation_from(current_screen);
                Self::drop_resources_left_behind(cx, app_state, old_screens);
            }
        }
        is_pushed
    }

    /// Selects the given screen, which `MainDesktopUI` shows in desktop view mode.
    /// In mobile view mode, we push it right away so we don't restore the screen that was behind AddRoom instead.
    fn select_screen(&mut self, cx: &mut Cx, app_state: &mut AppState, screen: SelectedRoom) {
        if effective_is_desktop(cx) {
            cx.widget_action(self.widget_uid(), RoomsListAction::Selected(screen));
        } else {
            self.navigate_to_screen(cx, app_state, screen);
        }
    }

    /// Navigates to the given `destination_room`, optionally closing the `room_to_close`.
    ///
    /// The `room_state` is `None` if the room isn't loaded yet.
    fn navigate_to_room(
        &mut self,
        cx: &mut Cx,
        app_state: &mut AppState,
        room_to_close: Option<&OwnedRoomId>,
        destination_room: &BasicRoomDetails,
        room_state: Option<RoomState>,
        thread_root_event_id: Option<&OwnedEventId>,
    ) {
        let destination_room_id = destination_room.room_id();
        let new_selected_room = match room_state {
            Some(RoomState::Joined) => match thread_root_event_id {
                Some(thread_root_event_id) => SelectedRoom::Thread {
                    room_name_id: destination_room.room_name_id().clone(),
                    thread_root_event_id: thread_root_event_id.clone(),
                },
                None => SelectedRoom::JoinedRoom {
                    room_name_id: destination_room.room_name_id().clone(),
                },
            },
            Some(RoomState::Invited) => SelectedRoom::InvitedRoom {
                room_name_id: destination_room.room_name_id().clone(),
            },
            // Joined spaces aren't in the rooms list.
            _ if destination_room.is_joined_space() => {
                self.navigate_to_space(cx, app_state, destination_room.clone(), room_to_close.cloned());
                return;
            }
            // The rooms list never loads an outdated room (one that a newer room replaced), so we ask for this
            // room to be loaded in case it's one of those. If it isn't, and we haven't joined it, we offer to join it.
            _ => {
                log!("Destination room {:?} not loaded, checking if it's an outdated room...", destination_room.room_name_id());
                self.waiting_to_navigate_to_room = Some(WaitingNavigation {
                    destination_room: destination_room.clone(),
                    room_to_close: room_to_close.cloned(),
                    thread_root_event_id: thread_root_event_id.cloned(),
                });
                submit_async_request(MatrixRequest::LoadOutdatedRoom { room_id: destination_room_id.clone() });
                return;
            }
        };


        log!("Navigating to destination room {:?}, closing room {:?}",
            destination_room.room_name_id(),
            room_to_close,
        );

        // Before we navigate to the room, if the AddRoom tab is currently shown,
        // then we programmatically navigate to the Home tab to show the actual room.
        // The Settings tab would hide that room too.
        if matches!(app_state.selected_tab, SelectedTab::AddRoom | SelectedTab::Settings) {
            self.switch_to_tab(cx, app_state, SelectedTab::Home);
        }
        self.select_screen(cx, app_state, new_selected_room);
        // Select and scroll to the destination room in the rooms list.
        enqueue_rooms_list_update(RoomsListUpdate::ScrollToRoom(destination_room_id.clone()));

        // Close a previously/currently-open room if specified.
        if let Some(room_to_close) = room_to_close {
            self.close_room(cx, room_to_close);
        }
    }

    /// Navigates to the given joined space, optionally closing the `room_to_close`.
    ///
    /// We first have to find out which top-level space it's in, since we show it there.
    fn navigate_to_space(
        &mut self,
        cx: &mut Cx,
        app_state: &mut AppState,
        space: BasicRoomDetails,
        room_to_close: Option<OwnedRoomId>,
    ) {
        let space_name_id = space.room_name_id().clone();
        let was_sent = cx.get_global::<RoomsListRef>().get_space_request_sender().is_some_and(|sender|
            sender.send(SpaceRequest::ResolveJoinedSpaceAncestor {
                space_name_id: space_name_id.clone(),
                was_invite: false,
            }).is_ok()
        );
        if was_sent {
            self.waiting_to_navigate_to_room = Some(WaitingNavigation {
                destination_room: space,
                room_to_close,
                thread_root_event_id: None,
            });
        } else {
            error!("Couldn't determine where joined space {space_name_id:?} should be shown; opening it here.");
            self.show_joined_space(cx, app_state, &space_name_id, None, room_to_close.as_ref());
        }
    }

    /// Shows the given joined space's lobby within its top-level space, `dock_space`,
    /// or within the current dock if that's unknown.
    fn show_joined_space(
        &mut self,
        cx: &mut Cx,
        app_state: &mut AppState,
        space_name_id: &RoomNameId,
        dock_space: Option<&RoomNameId>,
        room_to_close: Option<&OwnedRoomId>,
    ) {
        log!("Navigating to joined space {space_name_id:?} within space {dock_space:?}");
        match dock_space {
            Some(dock_space) => {
                self.switch_to_tab(cx, app_state, SelectedTab::Space { space_name_id: dock_space.clone() });
                enqueue_spaces_list_update(SpacesListUpdate::ScrollToSpace(dock_space.room_id().clone()));
            }
            None if matches!(app_state.selected_tab, SelectedTab::AddRoom | SelectedTab::Settings) => {
                self.switch_to_tab(cx, app_state, SelectedTab::Home);
            }
            None => {}
        }
        self.select_screen(cx, app_state, SelectedRoom::to_joined(space_name_id.clone(), true));
        if let Some(room_to_close) = room_to_close {
            self.close_room(cx, room_to_close);
        }
    }

    /// Closes the given room's tab, if it's open, and hides it from the rooms list.
    fn close_room(&self, cx: &mut Cx, room_id: &OwnedRoomId) {
        cx.widget_action(
            self.widget_uid(),
            DockAction::TabCloseWasPressed(LiveId::from_str(room_id.as_str())),
        );
        enqueue_rooms_list_update(RoomsListUpdate::HideRoom { room_id: room_id.clone() });
    }

    /// Returns the screens that keep their resources when in mobile view mode,
    /// which is currently just the active screen and the one right before it in history.
    fn screens_with_resources(app_state: &AppState) -> [Option<SelectedRoom>; 2] {
        [app_state.selected_room.clone(), app_state.nav_history.back.last().cloned().flatten()]
    }

    /// Frees the resources of the given screens.
    fn drop_resources_left_behind(cx: &mut Cx, app_state: &AppState, old_screens: [Option<SelectedRoom>; 2]) {
        let screens = Self::screens_with_resources(app_state);
        for screen in old_screens.into_iter().flatten() {
            if !screens.iter().flatten().any(|kept_screen| kept_screen == &screen) {
                screen.drop_resources_unless_in_saved_dock(cx, app_state);
            }
        }
    }

    /// Shows the given timeline screen that the current popped-out pane (if any) goes back into.
    /// Returns whether that screen is now shown (or being transitioned to).
    fn return_pane_to_screen(&mut self, cx: &mut Cx, app_state: &mut AppState, screen: SelectedRoom) -> bool {
        let Some(pane_screen @ SelectedRoom::RoomPane { .. }) = app_state.selected_room.clone() else {
            return self.navigate_to_screen(cx, app_state, screen);
        };

        // If going back from the pane would show that screen anyway, we just go back to it.
        let is_shown = if app_state.nav_history.previous_place(Some(&pane_screen), 1, can_show(cx)).flatten().as_ref() == Some(&screen) {
            self.pop_selected_screen_view(cx, app_state, 1)
        }
        else {
            // The pane becomes that screen, so that screen takes the pane's place in the nav history
            // (see `replace()` below) instead of adding a new place.
            let is_pushed = self.push_selected_screen_view(cx, app_state, screen.clone(), Animate::Yes);
            if is_pushed {
                app_state.nav_history.forward.clear();
            }
            is_pushed
        };
        if is_shown {
            app_state.nav_history.replace(&pane_screen, &screen, app_state.selected_room.as_ref());
            // A saved desktop dock would otherwise show the pane in its own tab again.
            let pane_tab_id = pane_screen.tab_id();
            for saved in std::iter::once(&mut app_state.saved_dock_state_home)
                .chain(app_state.saved_dock_state_per_space.values_mut())
            {
                if saved.dock_items.remove(&pane_tab_id).is_none() {
                    continue;
                }
                let mut tab_shown_instead = None;
                for item in saved.dock_items.values_mut() {
                    if let DockItem::Tabs { tabs, selected, .. } = item
                        && let Some(pos) = tabs.iter().position(|tab_id| *tab_id == pane_tab_id)
                    {
                        tabs.remove(pos);
                        if pos < *selected || *selected >= tabs.len() {
                            *selected = selected.saturating_sub(1);
                        }
                        tab_shown_instead = tabs.get(*selected).copied();
                    }
                }
                saved.open_rooms.remove(&pane_tab_id);
                saved.room_order.retain(|sr| sr.tab_id() != pane_tab_id);
                if saved.selected_room.as_ref().is_some_and(|sr| sr.tab_id() == pane_tab_id) {
                    saved.selected_room = tab_shown_instead.and_then(|tab_id| saved.open_rooms.get(&tab_id).cloned());
                }
            }
            pane_screen.drop_resources(cx);
        }
        is_shown
    }

    /// Jumps to the given event in the timeline screen that's shown (or being transitioned to).
    fn jump_to_event_when_shown(&self, cx: &mut Cx, timeline_kind: &TimelineKind, event_id: OwnedEventId, description: String) {
        if let Some(room_screen) = self.destination_room_screen(cx) {
            room_screen.jump_to_event_when_shown(cx, timeline_kind, event_id, description);
        }
    }

    /// Returns the timeline screen that's shown (or being transitioned to).
    fn destination_room_screen(&self, cx: &mut Cx) -> Option<RoomScreenRef> {
        let stack_navigation = self.view.stack_navigation(cx, ids!(view_stack));
        let view_id = stack_navigation.destination_view()?;
        Some(stack_navigation.view_by_id(cx, view_id).room_screen(cx, ids!(room_screen)))
    }

    /// Goes back N `steps` in the nav history, if there are that many.
    ///
    /// We check `should_go_back` only once we know that we can go back, since it may consume the go-back gesture.
    fn go_back_from_rooms_list(
        &mut self,
        cx: &mut Cx,
        app_state: &mut AppState,
        steps: usize,
        should_go_back: impl FnOnce() -> bool,
    ) {
        let stack_navigation = self.view.stack_navigation(cx, ids!(view_stack));
        if page_for_tab(&app_state.selected_tab) == id!(home_page)
            && stack_navigation.current_view().is_none()
            && !stack_navigation.is_transitioning()
            && let Some(Some(previous_screen)) = app_state.nav_history.previous_place(None, steps, can_show(cx))
            && should_go_back()
        {
            let old_screens = Self::screens_with_resources(app_state);
            if self.push_selected_screen_view(cx, app_state, previous_screen, Animate::Yes) {
                app_state.nav_history.record_going_back_from(None, steps, can_show(cx));
                Self::drop_resources_left_behind(cx, app_state, old_screens);
            }
        }
    }

    /// Pops every screen off the mobile nav stack, revealing the rooms list.
    fn pop_to_rooms_list(&self, cx: &mut Cx) {
        cancel_all_dictation();
        self.view.stack_navigation(cx, ids!(view_stack)).pop_to_root(cx);
    }

    /// Pops the current mobile screen, revealing the screen N `steps` back in the nav history,
    /// or the root view (rooms list) if none.
    ///
    /// Returns whether we actually went back, which can't happen during a transition.
    fn pop_selected_screen_view(&mut self, cx: &mut Cx, app_state: &mut AppState, steps: usize) -> bool {
        let stack_nav = self.view.stack_navigation(cx, ids!(view_stack));
        if stack_nav.is_transitioning() {
            return false;
        }
        if app_state.selected_room.is_none() {
            // If we didn't have a current screen, something's buggy,
            // so the safest option is to clear the nav history and start over. nbd.
            app_state.nav_history.clear();
            return false;
        }
        let Some((previous_screen, previous_view_id)) = self.populate_previous_screen_view(cx, &stack_nav, app_state, steps, false) else {
            return false;
        };
        self.record_going_back_to(cx, app_state, previous_screen, steps);
        match previous_view_id {
            Some(view_id) => stack_nav.pop_to_view(cx, view_id),
            None => stack_nav.pop_to_root(cx),
        }
        true
    }

    /// Finds where going back N `steps` from the current screen would lead to
    /// and populates that stack view.
    ///
    /// Returns that place and its view.
    fn populate_previous_screen_view(
        &mut self,
        cx: &mut Cx,
        stack_navigation: &StackNavigationRef,
        app_state: &AppState,
        steps: usize,
        is_revealed_by_swipe: bool,
    ) -> Option<(Option<SelectedRoom>, Option<LiveId>)> {
        let current_screen = app_state.selected_room.as_ref()?;
        let previous_place = app_state.nav_history.previous_place(Some(current_screen), steps, can_show(cx))?;
        let view_id = match &previous_place {
            Some(previous) => Some(self.populate_mobile_stack_view(cx, stack_navigation, previous, is_revealed_by_swipe)?),
            None => None,
        };
        Some((previous_place, view_id))
    }

    /// Records that we went back N `steps` from the current screen to `previous_place`,
    /// whose stack view is now shown (or is about to be).
    fn record_going_back_to(
        &mut self,
        cx: &mut Cx,
        app_state: &mut AppState,
        previous_place: Option<SelectedRoom>,
        steps: usize,
    ) {
        cancel_all_dictation();
        let old_screens = Self::screens_with_resources(app_state);
        let current_screen = app_state.set_selected_room(cx, previous_place);
        app_state.nav_history.record_going_back_from(current_screen, steps, can_show(cx));
        // Going forward will re-create the popped screen, so we free its resources now
        // if it's not in use anywhere else (like in a saved dock state that we may soon restore).
        Self::drop_resources_left_behind(cx, app_state, old_screens);
        self.view.redraw(cx);
    }
}
