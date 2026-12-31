//! The NavigationTabBar shows a bar of icon buttons that allow the user to
//! navigate or switch between various top-level views in Robrix.
//!
//! The bar is positioned either within the left side bar (in the wide "Desktop" view mode)
//! or along the bottom of the app window (in the narrow "Mobile" view mode).
//!
//! All the buttons in this bar — including the `ProfileIcon` and the entries
//! in the embedded `SpacesBar` — are instances of the unified
//! [`NavigationBarButton`](crate::shared::navigation_bar_button::NavigationBarButton)
//! base widget, which provides hover and "selected" background animations.
//!
//! Their order in Mobile view (horizontally from left to right) is:
//! 1. Home (house icon): the main view that shows all rooms across all spaces.
//! 2. Add Room (plus sign icon): a separate view that allows adding (joining) existing rooms,
//!    exploring public rooms, or creating new rooms/spaces.
//! 3. Spaces: a button that toggles the `SpacesBar` (shows/hides it).
//!    * Its icon is badged with the avatar of the currently selected space. The caret next to it
//!      points up or down, depending on whether tapping it shows or hides the `SpacesBar`.
//!    * In any other tab, it still shows the previously selected space. While the `SpacesBar` is hidden there,
//!      it has no caret, because tapping it then goes back to that space instead.
//!      Tapping Home again once its rooms list is at the top forgets that space.
//!    * Double-tapping it always shows or hides the `SpacesBar`.
//!    * The `SpacesBar` hides again once the user goes anywhere, e.g., to another tab or space.
//!    * This is only shown in Mobile view mode, because the `SpacesBar` is always shown
//!      within the NavigationTabBar itself in Desktop view mode.
//! 4. Profile/Settings (user profile avatar): the `ProfileIcon` with a
//!    verification badge. This single button serves as both the user-avatar
//!    indicator and the entry point to the SettingsScreen.
//!    * Upon click, this shows the SettingsScreen as normal, and is visually
//!      marked as the selected tab.
//!
//! The order in Desktop view (vertically from top to bottom) is:
//! 1. Profile/Settings
//! 2. Home
//! 3. Add/Join
//! 4. ----- separator -----
//!      SpacesBar content
//!

use makepad_widgets::{makepad_platform::event::finger::TouchState, *};
use serde::{Deserialize, Serialize};
use crate::{
    app::{AppState, AppStateAction},
    login::login_screen::LoginAction,
    logout::logout_confirm_modal::LogoutAction,
    profile::{
        user_profile::UserProfile,
        user_profile_cache::{self, UserProfileUpdate},
    },
    home::{hide_on_scroll::is_navigation, home_screen::effective_is_desktop, nav_bar_pill::{NavBarPill, PillState, ShowSpacesBarFromPillAction}, rooms_list::{RoomAvatarUpdated, RoomsListRef}, spaces_bar::{SpacesBarRef, SpacesBarWidgetExt}},
    room::RoomAvatar,
    settings::app_preferences::{AppPreferencesAction, ViewModeOverride},
    shared::{
        avatar::{AvatarState, TextAvatarBgColor, AvatarWidgetExt},
        double_tap::Tap,
        navigation_bar_button::{DoubleClickMode, NavigationBarButton, NavigationBarButtonWidgetExt},
        verification_badge::VerificationBadgeWidgetExt
    },
    sliding_sync::{current_user_id, AccountDataAction},
    utils::RoomNameId,
};

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*


    // The base style definition for icon buttons in the NavigationTabBar.
    mod.widgets.NavigationTabButton = mod.widgets.NavigationBarButton {
        width: Fill,
        height: (NAVIGATION_TAB_BAR_SIZE - 4),
        padding: 5,
        margin: 2,
        align: Align{x: 0.5, y: 0.5}
        flow: Down,
    }

    mod.widgets.ProfileIcon = #(ProfileIcon::register_widget(vm)) {
        ..mod.widgets.NavigationBarButton

        // ProfileIcon emits its own dynamic tooltip (with verification badge info)
        // from Rust, so leave the built-in tooltip text empty.
        tooltip_text: ""

        // Use the same size/shape bounds as other buttons in the NavigationTabBar
        width: Fill,
        height: (NAVIGATION_TAB_BAR_SIZE - 4)
        padding: 0,
        margin: 2,
        align: Align{ x: 0.5, y: 0.5 }

        avatar_with_badge := View {
            width: (NAVIGATION_TAB_BAR_SIZE - 4)
            height: (NAVIGATION_TAB_BAR_SIZE - 4)
            flow: Overlay
            align: Align { x: 0.5, y: 0.5 }

            // The avatar's size is on this box rather than on the avatar itself,
            // so that the mobile nav bar can shrink it into its floating pill.
            avatar_box := View {
                width: (mod.widgets.NAVIGATION_TAB_BAR_AVATAR_SIZE)
                height: (mod.widgets.NAVIGATION_TAB_BAR_AVATAR_SIZE)
                our_own_avatar := Avatar {
                    width: Fill, height: Fill
                    // If no avatar picture, use white text on a dark background.
                    text_view +: {
                        draw_bg.color: (COLOR_FG_DISABLED),
                        text +: {
                            draw_text +: {
                                text_style: theme.font_regular { font_size: mod.widgets.NAVIGATION_TAB_BAR_AVATAR_FONT_SIZE },
                                color: (COLOR_TEXT_ON_ACCENT),
                            }
                        }
                    }
                }
            }

            // A Fill-sized View that aligns the badge (which is Fit-sized)
            // to the top-right corner of the wrapper. Since the wrapper is
            // larger than the avatar, the badge ends up sitting near the
            // avatar's outer top-right corner, half-overlapping the avatar.
            // The right/top margin nudges the badge a few pixels south-west
            // so it sits visually centered on the avatar's corner.
            badge_box := View {
                width: Fill,
                height: Fill,
                align: Align { x: 1.0, y: 0.0 }
                margin: Inset { left: 0, bottom: 0, top: 2, right: 2 }
                verification_badge := VerificationBadge {}
            }
        }
    }

    // A nav bar button's icon. Its size is on this box rather than on the icon itself,
    // so that the mobile nav bar can shrink it into its floating pill.
    mod.widgets.NavigationTabIcon = View {
        width: 30, height: 30
        // Like an Icon, this doesn't clip, which would cut off the icon's anti-aliased edges.
        clip_x: false, clip_y: false
        icon := Icon {
            width: Fill, height: Fill
            margin: 0,
            icon_walk: Walk {
                margin: 0,
                width: Fill,
                height: Fill
            }
            draw_icon +: {
                color: (COLOR_NAVIGATION_TAB_FG)
            }
        }
    }

    mod.widgets.HomeButton = mod.widgets.NavigationTabButton {
        tooltip_text: "All Rooms"
        icon_box := mod.widgets.NavigationTabIcon {
            icon +: { draw_icon +: { svg: (ICON_HOME) } }
        }
    }

    mod.widgets.AddRoomButton = mod.widgets.NavigationTabButton {
        tooltip_text: "Add/Join Room"
        icon_box := mod.widgets.NavigationTabIcon {
            width: 27, height: 27
            icon +: { draw_icon +: { svg: (ICON_ADD) } }
        }
    }

    // An icon that's badged with the selected space's avatar, next to a caret that shows whether the SpacesBar is open.
    mod.widgets.ToggleSpacesBarButton = #(ToggleSpacesBarButton::register_widget(vm)) {
        ..mod.widgets.NavigationBarButton

        // Use the same size/shape bounds as other buttons in the NavigationTabBar
        width: Fill,
        height: (NAVIGATION_TAB_BAR_SIZE - 4)
        margin: 2,
        flow: Right

        icon_with_badge := View {
            width: 30, height: 30
            flow: Overlay
            // The badge reaches past the icon's bottom right corner.
            clip_x: false, clip_y: false

            icon_box := mod.widgets.NavigationTabIcon {
                width: Fill, height: Fill
                icon +: { draw_icon +: { svg: (ICON_SQUARES) } }
            }
            // Shown instead while a space is selected. This icon has a round gap for the badge.
            badged_icon_box := mod.widgets.NavigationTabIcon {
                width: Fill, height: Fill
                visible: false
                icon +: { draw_icon +: { svg: (ICON_SQUARES_BADGED) } }
            }
            badge_box := View {
                width: 24, height: 24
                margin: Inset{left: 12, top: 12}
                space_avatar := Avatar {
                    width: Fill, height: Fill
                    visible: false
                    // This has the same colors as in the SpacesBar.
                    text_view +: {
                        draw_bg.color: (COLOR_FG_DISABLED),
                        text +: {
                            draw_text +: {
                                text_style: theme.font_regular { font_size: 9.6 },
                                color: (COLOR_TEXT_ON_ACCENT),
                            }
                        }
                    }
                }
            }
        }

        caret := View {
            width: 11, height: 7
            // This is level with the icon's top right square.
            margin: Inset{left: 4, bottom: 16.4}
            show_bg: true
            draw_bg +: {
                color: (COLOR_NAVIGATION_TAB_FG)
                // How much of the SpacesBar is in view. The caret points up at 0 and down at 1.
                shown_fraction: uniform(0.0)
                pixel: fn() {
                    let sdf = Sdf2d.viewport(self.pos * self.rect_size)
                    // This scales along with the caret when the nav bar shrinks into its pill.
                    let half_line = self.rect_size.x * 0.12
                    let top = half_line
                    let bottom = self.rect_size.y - half_line
                    let ends_y = mix(bottom, top, self.shown_fraction)
                    sdf.move_to(half_line, ends_y)
                    sdf.line_to(self.rect_size.x * 0.5, mix(top, bottom, self.shown_fraction))
                    sdf.line_to(self.rect_size.x - half_line, ends_y)
                    sdf.stroke(self.color, half_line)
                    return sdf.result
                }
            }
        }
    }

    mod.widgets.Separator = LineH { margin: 8 }

    mod.widgets.NavigationTabBar = #(NavigationTabBar::register_widget(vm)) {
        Desktop := RoundedView {
            new_batch: true,
            flow: Down,
            align: Align{x: 0.5}
            padding: Inset{
                top: 8.,
                bottom: (8.0 + mod.widgets.SAFE_INSET_PAD_BOTTOM),
                left: (mod.widgets.SAFE_INSET_PAD_LEFT),
            }
            width: (mod.widgets.NAVIGATION_TAB_BAR_SIZE + mod.widgets.SAFE_INSET_PAD_LEFT),
            height: Fill

            draw_bg +: {
                color: (COLOR_SECONDARY)
                border_radius: 4.0
            }

            CachedWidget {
                profile_icon := mod.widgets.ProfileIcon {}
            }
            CachedWidget {
                home_button := mod.widgets.HomeButton {}
            }
            CachedWidget {
                add_room_button := mod.widgets.AddRoomButton {}
            }

            mod.widgets.Separator {}

            CachedWidget {
                root_spaces_bar := mod.widgets.SpacesBar {}
            }
        }

        Mobile := View {
            new_batch: true,
            width: Fill,
            // On mobile, the nav bar is at the bottom, so we let it fill the entire space
            // *including* drawing within the safe inset areas,
            // and the bottom-pad its content so the buttons aren't drawn in the safe areas.
            height: (mod.widgets.NAVIGATION_TAB_BAR_SIZE + mod.widgets.SAFE_INSET_PAD_BOTTOM),
            align: Align{x: 0.5, y: 1.0}
            // This doesn't clip, so the pill's shadow still shows.
            clip_x: false, clip_y: false

            // The bar itself, which can shrink into a floating pill inside this view's unchanging space.
            pill := mod.widgets.NavigationBarPill {
                width: Fill, height: Fill
                flow: Right
                align: Align{x: 0.5, y: 0.5}
                padding: Inset{
                    bottom: (mod.widgets.SAFE_INSET_PAD_BOTTOM),
                    left: (mod.widgets.SAFE_INSET_PAD_LEFT),
                    right: (mod.widgets.SAFE_INSET_PAD_RIGHT),
                }

                CachedWidget {
                    home_button := mod.widgets.HomeButton {}
                }
                CachedWidget {
                    add_room_button := mod.widgets.AddRoomButton {}
                }
                CachedWidget {
                    toggle_spaces_bar_button := mod.widgets.ToggleSpacesBarButton {}
                }
                CachedWidget {
                    profile_icon := mod.widgets.ProfileIcon {}
                }
            }
        }
    }
}

/// The icon in the NavigationTabBar that shows the user's avatar.
///
/// This widget serves as both the visual user-avatar indicator AND the
/// entry point to the SettingsScreen — clicking it opens settings and
/// marks this button as the currently-selected navigation tab.
///
/// `ProfileIcon` derefs into [`NavigationBarButton`], so it inherits the
/// hover/selected background animations and emits
/// `NavigationBarButtonAction::Clicked` on tap (handled by `NavigationTabBar`
/// to navigate to the Settings screen). Its dynamic tooltip (which includes
/// verification badge state) is emitted by this widget itself rather than
/// using `NavigationBarButton`'s built-in `tooltip_text`.
#[derive(Script, Widget)]
pub struct ProfileIcon {
    #[deref] pub inner: NavigationBarButton,
    #[rust] own_profile: Option<UserProfile>,
    #[rust] has_prepared_settings: bool,
}

impl ScriptHook for ProfileIcon {
    fn on_after_reload(&mut self, vm: &mut ScriptVm) {
        vm.with_cx_mut(|cx| {
            if self.own_profile.is_none() {
                self.own_profile = get_own_profile(cx);
            }
        });
    }
}

impl Widget for ProfileIcon {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        // A Signal means that our own profile might've been fetched.
        if let Event::Signal = event
            && self.own_profile.is_none()
        {
            self.own_profile = get_own_profile(cx);
            if self.own_profile.is_some() {
                self.inner.redraw(cx);
            }
        }

        // Handle actions related to the currently-logged-in user account,
        // such as changing their avatar, display name, etc.
        if let Event::Actions(actions) = event {
            for action in actions {
                if let Some(LoginAction::LoginSuccess) = action.downcast_ref() {
                    self.own_profile = get_own_profile(cx);
                    self.inner.redraw(cx);
                    continue;
                }

                if let Some(LogoutAction::ClearAppState { .. }) = action.downcast_ref() {
                    self.own_profile = None;
                    self.inner.redraw(cx);
                    continue;
                }

                // Handle account data changes (e.g., avatar updated/removed)
                match action.downcast_ref() {
                    Some(AccountDataAction::AvatarChanged(new_uri)) => {
                        // Update both this widget's local profile info and the user profile cache.
                        if let Some(p) = self.own_profile.as_mut() {
                            p.avatar_state = AvatarState::Known(new_uri.clone());
                            user_profile_cache::enqueue_user_profile_update(
                                UserProfileUpdate::UserProfileOnly(p.clone())
                            );
                            self.inner.redraw(cx);
                        }
                        continue;
                    }
                    Some(AccountDataAction::AvatarChangeFailed(_)) => {
                        // this is only handled in the account settings screen
                        continue;
                    }
                    Some(AccountDataAction::DisplayNameChanged(new_display_name)) => {
                        if let Some(p) = self.own_profile.as_mut() {
                            p.username = new_display_name.clone();
                            user_profile_cache::enqueue_user_profile_update(
                                UserProfileUpdate::UserProfileOnly(p.clone())
                            );
                            self.inner.redraw(cx);
                        }
                        continue;
                    }
                    Some(AccountDataAction::DisplayNameChangeFailed(_)) => {
                        // this is only handled in the account settings screen
                        continue;
                    }
                    _ => {}
                }
            }
        }

        // Forward to the inner NavigationBarButton, which handles hover/selected
        // animations and emits `NavigationBarButtonAction::Clicked` on tap.
        self.inner.handle_event(cx, event, scope);

        // Emit ProfileIcon's own dynamic tooltip (which includes verification
        // badge state). This is in addition to (not instead of) the inner
        // button's hit handling: calling `event.hits()` twice on the same area
        // is safe in Makepad — both calls return the same hit.
        let area = self.inner.view.area();
        let hit = event.hits(cx, area);
        match hit {
            Hit::FingerLongPress(_) | Hit::FingerHoverIn(_) => {
                let (verification_str, bg_color) = self.inner.view
                    .verification_badge(cx, ids!(verification_badge))
                    .tooltip_content();
                let text = self.own_profile.as_ref().map_or_else(
                    || String::from("Not logged in (or disconnected).\n\nClick/tap to access all settings."),
                    |p| format!("Logged in {verification_str}as \"{}\".\n\nClick/tap to access all settings.", p.displayable_name()),
                );
                let options = CalloutTooltipOptions {
                    position: if effective_is_desktop(cx) { TooltipPosition::Right } else { TooltipPosition::Top },
                    bg_color,
                    ..Default::default()
                };
                cx.widget_action(
                    self.widget_uid(),
                    TooltipAction::HoverIn {
                        text,
                        widget_rect: area.rect(cx),
                        options,
                    },
                );
            }
            Hit::FingerHoverOut(_) => {
                cx.widget_action(self.widget_uid(),  TooltipAction::HoverOut);
            }
            _ => { }
        };

        // The settings page takes some time to instantiate, so we do it eagerly
        // upon a hover or press, since that implies it will soon be selected.
        if !self.has_prepared_settings && (
            matches!(&hit, Hit::FingerHoverIn(_))
            || matches!(&hit, Hit::FingerDown(fe) if fe.is_primary_hit())
        ) {
            self.has_prepared_settings = true;
            cx.action(NavigationBarAction::PrepareSettings);
        }
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        let our_own_avatar = self.inner.view.avatar(cx, ids!(our_own_avatar));
        let Some(own_profile) = self.own_profile.as_ref() else {
            // If we don't have a profile, default to an unknown avatar.
            our_own_avatar.show_text(
                cx,
                Some(TextAvatarBgColor::Disabled),
                None, // don't make this avatar clickable; we handle clicks on this ProfileIcon widget directly.
                "",
            );
            return self.inner.draw_walk(cx, scope, walk);
        };

        // This avatar isn't clickable, since we handle clicks on this ProfileIcon widget directly.
        our_own_avatar.show_user(
            cx,
            &own_profile.user_id,
            own_profile.avatar_state.uri(),
            own_profile.displayable_name(),
            Some(TextAvatarBgColor::Accent),
        );

        self.inner.draw_walk(cx, scope, walk)
    }
}

impl ProfileIconRef {
    /// Visually marks this `ProfileIcon` as selected (or not).
    /// Forwards to [`NavigationBarButton::set_selected`].
    pub fn set_selected(&self, cx: &mut Cx, is_selected: bool) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.inner.set_selected(cx, is_selected);
    }
}


/// The mobile nav bar's button that shows or hides the `SpacesBar`.
///
/// Its icon is badged with the selected space's avatar, if a space is selected.
/// The caret next to it points up if tapping this button shows the `SpacesBar`, or down if that hides it.
///
/// In any other tab, it shows the previously selected space instead (if any).
/// It has no caret there while the `SpacesBar` is hidden, because tapping it goes back to that space.
/// A double tap still shows the `SpacesBar`.
#[derive(Script, ScriptHook, Widget)]
pub struct ToggleSpacesBarButton {
    #[deref] pub inner: NavigationBarButton,
    #[rust] is_spaces_bar_open: bool,
}

impl Widget for ToggleSpacesBarButton {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        // Another space might be selected now, or the selected space might have a new name or avatar.
        if let Event::Actions(actions) = event
            && actions.iter().any(|action|
                matches!(action.downcast_ref(), Some(NavigationBarAction::TabSelected(_)))
                    || matches!(action.downcast_ref(), Some(AppStateAction::RoomNameUpdated(_)))
                    || action.downcast_ref::<RoomAvatarUpdated>().is_some()
            )
        {
            self.redraw(cx);
        }
        // The next tap on this button isn't the second tap of a double tap if the user went somewhere in between.
        if let Event::Actions(actions) = event && actions.iter().any(is_navigation) {
            self.inner.forget_last_click(cx);
        }
        self.inner.handle_event(cx, event, scope);
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        let selected_space = scope.data.get::<AppState>().and_then(|app_state| match &app_state.selected_tab {
            SelectedTab::Space { space_name_id } => Some(space_name_id.clone()),
            _ => None,
        });
        let is_selected = selected_space.is_some();
        self.inner.set_selected(cx, is_selected);

        let shown_space = selected_space.or_else(|| get_previously_selected_space(cx));
        let goes_back_to_space = !is_selected && !self.is_spaces_bar_open && shown_space.is_some();
        self.inner.set_double_click_mode(if goes_back_to_space { DoubleClickMode::DoubleClick } else { DoubleClickMode::OneClick });
        let space_avatar = self.inner.view.avatar(cx, ids!(space_avatar));
        space_avatar.set_visible(cx, shown_space.is_some());
        self.inner.view.view(cx, ids!(badged_icon_box)).set_visible(cx, shown_space.is_some());
        self.inner.view.view(cx, ids!(icon_box)).set_visible(cx, shown_space.is_none());
        if let Some(space) = shown_space {
            let avatar = cx.get_global_ref::<SpacesBarRef>()
                .and_then(|spaces_bar| spaces_bar.get_space_avatar(space.room_id()))
                .unwrap_or_else(|| RoomAvatar::new(&space, None, &[]));
            space_avatar.show_room(cx, &avatar, None);
            self.inner.set_tooltip_text(if goes_back_to_space {
                format!("Go back to \"{}\".\n\nDouble-click/tap to show all spaces.", space.display())
            } else {
                let label = if is_selected { "Selected" } else { "Last" };
                format!("{label} space: \"{}\".\n\nClick/tap to show or hide all spaces.", space.display())
            });
        } else {
            self.inner.set_tooltip_text("Toggle Spaces");
        }

        // There's no caret if a tap goes back to a space instead of showing the SpacesBar,
        // or if a very narrow screen only has room for the icon. The icon is centered then.
        let icon = self.inner.view.view(cx, ids!(icon_with_badge));
        let caret = self.inner.view.view(cx, ids!(caret));
        let width_of = |walk: Walk| walk.margin.left + walk.width.to_fixed().unwrap_or_default();
        let content_width = width_of(icon.walk(cx)) + width_of(caret.walk(cx));
        let has_room_for_caret = content_width <= cx.peek_walk_turtle(walk).size.x;
        caret.set_visible(cx, has_room_for_caret && !goes_back_to_space);

        self.inner.draw_walk(cx, scope, walk)
    }
}

impl ToggleSpacesBarButtonRef {
    /// See [`NavigationBarButton::clicked`].
    pub fn clicked(&self, actions: &Actions) -> bool {
        self.borrow().is_some_and(|inner| inner.inner.clicked(actions))
    }

    /// See [`NavigationBarButton::double_clicked`].
    pub fn double_clicked(&self, actions: &Actions) -> bool {
        self.borrow().is_some_and(|inner| inner.inner.double_clicked(actions))
    }

    /// See [`NavigationBarButton::is_click_waiting`].
    fn is_click_waiting(&self) -> bool {
        self.borrow().is_some_and(|inner| inner.inner.is_click_waiting())
    }

    /// Whether the `SpacesBar` is shown and in view.
    fn is_spaces_bar_open(&self) -> bool {
        self.borrow().is_some_and(|inner| inner.is_spaces_bar_open)
    }
}


/// The tab bar with buttons that navigate through top-level app pages.
///
/// * In the "desktop" (wide) layout, this is a vertical bar on the left.
/// * In the "mobile" (narrow) layout, this is a horizontal bar on the bottom.
#[derive(Script, Widget)]
pub struct NavigationTabBar {
    #[deref] view: AdaptiveView,

    /// The most recently applied view-mode override,
    #[rust] applied_view_mode: ViewModeOverride,

    /// The tab currently visually marked as selected.
    #[rust] selected_tab: SelectedTab,

    /// The floating pill that the mobile bar shrinks into while scrolling a page.
    #[rust] pill: NavBarPill,
    /// The last press on one of the pill's buttons, with that button and where it was.
    #[rust] last_pill_press: Option<(Tap, LiveId, Rect)>,
}

impl ScriptHook for NavigationTabBar {
    fn on_after_new(&mut self, vm: &mut ScriptVm) {
        vm.with_cx_mut(|cx| {
            self.apply_selected_tab(cx, None);
            cx.set_global(self.view.spaces_bar(cx, ids!(root_spaces_bar)));
        });
    }

    fn on_after_reload(&mut self, _vm: &mut ScriptVm) {
        self.pill.drop_widgets();
    }
}

impl NavigationTabBar {
    /// Installs a variant selector on our root `AdaptiveView` that honors the
    /// given [`ViewModeOverride`] preference. `Automatic` falls back to the
    /// default width-based selector.
    fn apply_view_mode(&mut self, mode: ViewModeOverride) {
        self.view.set_variant_selector(mode.variant_selector());
        self.applied_view_mode = mode;
    }

    /// Updates which navigation tab button is visually marked as selected,
    /// enforcing mutual exclusion across all buttons (like a radio button group).
    ///
    /// If `tab` is `None`, the existing selection is re-applied without changing it.
    fn apply_selected_tab(&mut self, cx: &mut Cx, tab: Option<SelectedTab>) {
        if let Some(t) = tab {
            self.selected_tab = t;
        }
        let home    = self.view.navigation_bar_button(cx, ids!(home_button));
        let add     = self.view.navigation_bar_button(cx, ids!(add_room_button));
        let profile = self.view.profile_icon(cx, ids!(profile_icon));
        match &self.selected_tab {
            SelectedTab::Home => {
                home.set_selected(cx, true);
                add.set_selected(cx, false);
                profile.set_selected(cx, false);
            }
            SelectedTab::AddRoom => {
                home.set_selected(cx, false);
                add.set_selected(cx, true);
                profile.set_selected(cx, false);
            }
            SelectedTab::Settings => {
                home.set_selected(cx, false);
                add.set_selected(cx, false);
                profile.set_selected(cx, true);
            }
            SelectedTab::Space { .. } => {
                home.set_selected(cx, false);
                add.set_selected(cx, false);
                profile.set_selected(cx, false);
            }
        }
    }

    /// Handles a click on the Home button.
    ///
    /// If Home is already selected, this scrolls the rooms list back up to its top,
    /// or if it's already there, forgets the previously selected space.
    fn go_home(&mut self, cx: &mut Cx) {
        if self.selected_tab == SelectedTab::Home && cx.has_global::<RoomsListRef>() {
            let rooms_list = cx.get_global::<RoomsListRef>().clone();
            let toggle_spaces_bar_button = self.view.toggle_spaces_bar_button(cx, ids!(toggle_spaces_bar_button));
            if !rooms_list.is_at_top(cx) {
                rooms_list.scroll_to_top(cx);
            }
            // We keep that space if this click only hides the open SpacesBar,
            // or if the user was just about to go back to that space.
            else if !toggle_spaces_bar_button.is_spaces_bar_open()
                && !toggle_spaces_bar_button.is_click_waiting()
                && cx.has_global::<SpacesBarRef>()
            {
                cx.get_global::<SpacesBarRef>().forget_previously_selected_space();
                toggle_spaces_bar_button.redraw(cx);
            }
        }
        self.apply_selected_tab(cx, Some(SelectedTab::Home));
        cx.action(NavigationBarAction::GoToHome);
    }

    /// See [`NavigationTabBarRef::handle_second_tap_after_pill`].
    fn handle_second_tap_after_pill(&mut self, cx: &mut Cx, event: &Event) -> bool {
        let (abs, time, is_mouse) = match event {
            Event::MouseDown(e) if e.button.is_primary() => (e.abs, e.time, true),
            Event::TouchUpdate(e) => match e.touches.iter().find(|touch| touch.state == TouchState::Start) {
                Some(touch) => (touch.abs, e.time, false),
                None => return false,
            },
            _ => return false,
        };
        let last_press = self.last_pill_press.take();
        if self.pill.state.is_shrunk {
            let press = Tap { down_abs: abs, down_time: time, up_time: time };
            self.last_pill_press = [id!(home_button), id!(add_room_button), id!(toggle_spaces_bar_button), id!(profile_icon)]
                .into_iter()
                .map(|button| (press, button, self.view.widget(cx, &[button]).area().rect(cx)))
                .find(|(_, _, rect)| rect.contains(abs));
            return false;
        }
        let Some((press, button, rect)) = last_press else { return false };
        if !rect.contains(abs) || !press.is_followed_by(abs, time, is_mouse) {
            return false;
        }
        if button == id!(home_button) {
            self.go_home(cx);
        }
        true
    }
}

impl Widget for NavigationTabBar {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        self.view.handle_event(cx, event, scope);

        if let Event::Actions(actions) = event {
            // Handle clicks on each of the navigation tab buttons.
            // Each click both updates the visual selection and emits the
            // corresponding `NavigationBarAction` for downstream handling.
            if self.view.navigation_bar_button(cx, ids!(home_button)).clicked(actions) {
                self.go_home(cx);
            }
            else if self.view.navigation_bar_button(cx, ids!(add_room_button)).clicked(actions) {
                self.apply_selected_tab(cx, Some(SelectedTab::AddRoom));
                cx.action(NavigationBarAction::GoToAddRoom { search_for: None });
            }
            else {
                // ProfileIcon's inner NavigationBarButton emits the click action,
                // and ProfileIcon derefs into it, so the same `clicked()` check works.
                let profile_icon_ref = self.view.profile_icon(cx, ids!(profile_icon));
                let profile_clicked = profile_icon_ref
                    .borrow()
                    .is_some_and(|p| p.inner.clicked(actions));
                if profile_clicked {
                    self.apply_selected_tab(cx, Some(SelectedTab::Settings));
                    cx.action(NavigationBarAction::OpenSettings);
                }
            }

            let toggle_spaces_bar_button = self.view.toggle_spaces_bar_button(cx, ids!(toggle_spaces_bar_button));
            let is_clicked = toggle_spaces_bar_button.clicked(actions);
            // From any other tab, this button goes back to the previously selected space, as if it was that space's tab.
            if is_clicked
                && !matches!(self.selected_tab, SelectedTab::Space { .. })
                && !toggle_spaces_bar_button.is_spaces_bar_open()
                && let Some(space_name_id) = get_previously_selected_space(cx)
            {
                self.apply_selected_tab(cx, Some(SelectedTab::Space { space_name_id: space_name_id.clone() }));
                cx.action(NavigationBarAction::GoToSpace { space_name_id });
            }
            else if is_clicked || toggle_spaces_bar_button.double_clicked(actions) {
                if self.pill.state.is_shrunk {
                    cx.action(ShowSpacesBarFromPillAction);
                } else {
                    cx.action(NavigationBarAction::ToggleSpacesBar);
                }
            }

            for action in actions {
                // If another widget programmatically selected a new tab,
                // update our buttons' visual selection state accordingly.
                if let Some(NavigationBarAction::TabSelected(tab)) = action.downcast_ref() {
                    self.apply_selected_tab(cx, Some(tab.clone()));
                    continue;
                }

                // Upon login (mostly re-login), go back to the home tab
                // because the profile/settings tab will have been selected upon logout.
                if let Some(LoginAction::LoginSuccess) = action.downcast_ref() {
                    self.apply_selected_tab(cx, Some(SelectedTab::Home));
                    cx.action(NavigationBarAction::GoToHome);
                    continue;
                }

                if let Some(AppPreferencesAction::ViewModeChanged(new_mode)) = action.downcast_ref() {
                    if *new_mode != self.applied_view_mode {
                        self.apply_view_mode(*new_mode);
                        self.view.redraw(cx);
                    }
                }
            }
        }
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        self.pill.draw_nav_bar(cx, &mut self.view, scope, walk)
    }
}

impl NavigationTabBarRef {
    pub fn set_pill_state(&self, state: PillState) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.pill.state = state;
        }
    }

    /// Handles the second tap of a double tap whose first tap expanded the pill, and returns whether `event` was one.
    ///
    /// Something else is beneath the user's finger by then, e.g., another button or a room,
    /// but that tap still only counts for the button that got the first one, so nothing else may get it.
    pub fn handle_second_tap_after_pill(&self, cx: &mut Cx, event: &Event) -> bool {
        self.borrow_mut().is_some_and(|mut inner| inner.handle_second_tap_after_pill(cx, event))
    }

    /// Tells the `ToggleSpacesBarButton` whether the `SpacesBar` is open,
    /// and flips its caret as far as the `SpacesBar` is in view, from 0 to 1.
    ///
    /// This only has an effect once the mobile bar has been drawn.
    pub fn set_spaces_bar_shown(&self, cx: &mut Cx, is_open: bool, fraction: f64) {
        let Some(inner) = self.borrow() else { return };
        if let Some(mut button) = inner.view.toggle_spaces_bar_button(cx, ids!(toggle_spaces_bar_button)).borrow_mut()
            && button.is_spaces_bar_open != is_open
        {
            button.is_spaces_bar_open = is_open;
            cx.redraw_area_in_draw(button.area());
        }
        if let Some(mut caret) = inner.view.view(cx, ids!(toggle_spaces_bar_button.caret)).borrow_mut() {
            caret.draw_bg.set_uniform_on_area(cx, id!(shown_fraction), &[fraction as f32]);
        }
    }

    /// The area of the mobile bar's pill, which is empty until the mobile bar has been drawn.
    pub fn pill_area(&self) -> Area {
        self.borrow().map_or(Area::Empty, |inner| inner.pill.area())
    }
}


/// Which top-level view is currently shown, and which navigation tab is selected.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SelectedTab {
    #[default]
    Home,
    AddRoom,
    Settings,
    // AlertsInbox,
    Space {
        #[serde(deserialize_with = "RoomNameId::deserialize_space")]
        space_name_id: RoomNameId,
    },
}
impl SelectedTab {
    /// Updates this tab's space name if it refers to the same space.
    ///
    /// Returns `true` if the name was changed.
    pub fn update_space_name(&mut self, new_space_name: &RoomNameId) -> bool {
        let SelectedTab::Space { space_name_id } = self else { return false };
        if space_name_id.room_id() != new_space_name.room_id()
            || space_name_id.display_name() == new_space_name.display_name()
        {
            return false;
        }
        *space_name_id = new_space_name.clone();
        true
    }
}


/// Actions for navigating through the top-level views of the app,
/// e.g., when the user clicks/taps on a button in the NavigationTabBar.
///
/// ## Tip: you only want to handle `TabSelected`
/// The most important variant is `TabSelected`, which is most likely the action
/// that you want to handle in other widgets, if you care about which
/// top-level navigation tab is currently selected.
/// This is because the `TabSelected` variant will always occur even if the
/// other actions do not occur --- for example, if the user chooses to jump
/// to a different view (or back to a previous view) without explicitly clicking
/// a navigation tab button, e.g., via a keyboard shortcut, or programmatically.
///
/// Only one widget, the `HomeScreen`, should emit the `TabSelected` action.
/// All other widgets should handle only that action in order to ensure
/// consistent behavior.
///
/// ## More details
/// There are 3 kinds of actions within this one enum:
/// 1. "Leading-edge" ("request") actions emitted by the NavigationTabBar
///    when the user selects a particular button/space.
///    * Includes `GoToHome`, `GoToAddRoom`, `CloseAddRoom`, `GoToSpace`, `OpenSettings`, `CloseSettings`.
/// 2. "Trailing-edge" ("response") actions that are emitted by the `HomeScreen` widget
///    in response to a leading-edge action.
///    * This includes only the `TabSelected` variant.
///    * This is what all other widgets should handle if they want/need to respond
///      to changes in the top-level app-wide navigation selection.
/// 3. Other actions that aren't requests/responses to navigate to a different view.
///    * This only includes the `ToggleSpacesBar` and `PrepareSettings` variants.
#[derive(Debug, PartialEq, Eq)]
pub enum NavigationBarAction {
    /// Go to the main rooms content view.
    GoToHome,
    /// Go the add/join/explore room view.
    GoToAddRoom {
        /// A room address (alias, ID, or Matrix link) to fill in and search for,
        /// or a link to a person, whose profile it opens.
        search_for: Option<String>,
    },
    /// Close the add/join/explore room view, returning to the previous Home or Space view.
    CloseAddRoom,
    /// Go to the Settings view (open the `SettingsScreen`).
    OpenSettings,
    /// Close the Settings view (`SettingsScreen`), returning to the previous view.
    CloseSettings,
    /// Go the space screen for the given space.
    GoToSpace { space_name_id: RoomNameId },

    // TODO: add GoToAlertsInbox, once we add that button/screen

    /// The given tab was selected as the active top-level view.
    /// This is needed to ensure that the proper tab is marked as selected. 
    TabSelected(SelectedTab),
    /// Toggle whether the SpacesBar is shown, i.e., show/hide it.
    /// This is only applicable in the Mobile view mode, because the SpacesBar
    /// is always shown in Desktop view mode.
    ToggleSpacesBar,
    /// The user is probably about to open the Settings view,
    /// so instantiate the `SettingsScreen` eagerly, but don't actually show it.
    PrepareSettings,
}


/// Returns the space that the user can go back to from another tab, if any.
fn get_previously_selected_space(cx: &Cx) -> Option<RoomNameId> {
    cx.get_global_ref::<SpacesBarRef>()?.get_previously_selected_space()
}

/// Returns the current user's profile, if available, and otherwise fetches it.
pub fn get_own_profile(cx: &mut Cx) -> Option<UserProfile> {
    user_profile_cache::with_user_profile(cx, current_user_id()?, None, true, |profile, _rooms| profile.clone())
}
