//! The top-level settings screen, which shows every category of settings one after another on one long page.
//!
//! A sidebar lists the categories like a table of contents, below a search bar whose results take the list's place
//! while the user searches. Picking a category smoothly scrolls to it,
//! and as the user scrolls, the sidebar marks the category that they're viewing.
//! On wide screens, the sidebar sits beside the settings, pushing them over. On narrow screens, it slides over them.
//! Either way, the button in the header shows and hides it.

use makepad_widgets::{
    animator::Ease,
    makepad_platform::event::finger::TouchState,
    scroll_motion::{FrameClock, critically_damped_spring},
    *,
};

use crate::{
    app::AppState,
    home::{
        navigation_tab_bar::{NavigationBarAction, get_own_profile},
        rooms_sidebar_toggle::{ANIMATION_DURATION_SECS, SPRING_DECAY_RATE},
    },
    profile::user_profile::UserProfile,
    settings::{
        PopulateMode, is_settings_screen_shown,
        account_settings::AccountSettingsWidgetExt,
        app_behavior_settings::AppBehaviorSettingsWidgetExt,
        appearance_settings::AppearanceSettingsWidgetExt,
        encryption_settings::EncryptionSettingsWidgetExt,
        media_settings::MediaSettingsWidgetExt,
        message_settings::MessageSettingsWidgetExt,
        notification_settings::NotificationSettingsWidgetExt,
        privacy_settings::PrivacySettingsWidgetExt,
        room_directory_settings::RoomDirectorySettingsWidgetExt,
        rooms_settings::RoomsSettingsWidgetExt,
        settings_catalog::{SearchResult, SettingId, SettingsCategory, SettingsTarget, search},
        settings_widgets::SettingsItemWidgetExt,
    },
    shared::{
        navigation_bar_button::{NavigationBarButtonWidgetExt, NavigationBarButtonWidgetRefExt},
        page_header::PAGE_SIDE_PADDING,
        room_filter_input_bar::RoomFilterInputBarWidgetExt,
        styles::set_view_bg_color,
    },
    utils,
};

/// The sidebar's width, including the line along its right edge:
/// enough for many settings' names to fit on one line in the search results.
/// On a screen that's even narrower, the sidebar fills it.
const SIDEBAR_WIDTH: f64 = 224.0;
/// The narrowest that the settings get beside the sidebar: about a phone's width, which they're laid out to fit.
const MIN_SETTINGS_WIDTH_BESIDE_SIDEBAR: f64 = 400.0;
/// The narrowest width at which the sidebar sits beside the settings, pushing them over.
/// On narrower screens, it slides over the settings instead.
const DOCKED_SIDEBAR_MIN_WIDTH: f64 = SIDEBAR_WIDTH + MIN_SETTINGS_WIDTH_BESIDE_SIDEBAR;
/// How far below the top of the settings a category's title ends up when the user goes to that category,
/// which is also how far down the first category's title starts out.
const CATEGORY_TITLE_TOP_MARGIN: f64 = 16.0;
/// How far below the top of the settings a revealed setting ends up.
const REVEAL_TOP_MARGIN: f64 = 12.0;
/// How long the settings take to scroll to a category or setting that the user went to,
/// as long as Makepad's own smooth scrolls take.
const SCROLL_DURATION_SECS: f64 = 0.4;
/// How far down the shown settings, as a fraction of their height, a category must have scrolled up to
/// for the sidebar to mark it as the category being viewed.
const VIEWED_CATEGORY_LINE: f64 = 1.0 / 3.0;

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    // One category of settings below its title, set apart from the category above it.
    // Its top padding is where its title ends up when the user goes to it.
    let SettingsCategoryView = View {
        width: Fill, height: Fit
        flow: Down
        // With the bottom margin of the last card above it, this sets categories apart.
        margin: Inset{top: 30}
        padding: Inset{top: #(CATEGORY_TITLE_TOP_MARGIN)}
    }

    // The main, top-level settings screen widget.
    mod.widgets.SettingsScreen = #(SettingsScreen::register_widget(vm)) {
        width: Fill, height: Fill,
        flow: Overlay
        scrim_color: (COLOR_OVERLAY_BG)

        View {
            flow: Down

            page_header := PageHeader {
                title_row +: {
                    // Shows and hides the sidebar.
                    leading_button +: {
                        visible: true
                        draw_icon.svg: (ICON_SIDEBAR_HIDE)
                    }
                    title +: { text: "All Settings" }
                }
            }

            View {
                width: Fill, height: Fill
                flow: Overlay

                View {
                    width: Fill, height: Fill
                    flow: Right

                    // Makes room for as much of the sidebar as is shown beside the settings, on wide screens.
                    sidebar_space := View { width: #(SIDEBAR_WIDTH), height: Fill }

                    scroll_view := ScrollYView {
                        width: Fill, height: Fill
                        flow: Down
                        padding: Inset{left: #(PAGE_SIDE_PADDING), right: #(PAGE_SIDE_PADDING)}
                        max_side_padding: (MAX_PAGE_SIDE_PADDING)

                        // The mobile root view makes this as tall as how far the header has slid up,
                        // so the settings stay put while the header slides out of view.
                        header_space := View { width: Fill, height: 0 }

                        View {
                            width: Fill{max: 760}, height: Fit
                            flow: Down

                            account_category := SettingsCategoryView {
                                margin: 0
                                category_title := mod.widgets.SettingsCategoryTitle { icon +: { draw_icon +: { svg: (ICON_USER) } } title +: { text: "Your Matrix Account" } }
                                account_settings := AccountSettings {}
                            }
                            appearance_category := SettingsCategoryView {
                                category_title := mod.widgets.SettingsCategoryTitle { icon +: { draw_icon +: { svg: (ICON_SWITCH_APPEARANCE) } } title +: { text: "Appearance Settings" } }
                                appearance_settings := AppearanceSettings {}
                            }
                            app_behavior_category := SettingsCategoryView {
                                category_title := mod.widgets.SettingsCategoryTitle { icon +: { draw_icon +: { svg: (ICON_SETTINGS) } } title +: { text: "App Behavior Settings" } }
                                app_behavior_settings := AppBehaviorSettings {}
                            }
                            messaging_category := SettingsCategoryView {
                                category_title := mod.widgets.SettingsCategoryTitle { icon +: { draw_icon +: { svg: (ICON_CHAT) } } title +: { text: "Messaging Settings" } }
                                message_settings := MessageSettings {}
                            }
                            media_category := SettingsCategoryView {
                                category_title := mod.widgets.SettingsCategoryTitle { icon +: { draw_icon +: { svg: (ICON_ADD_PHOTO) } } title +: { text: "Media Settings" } }
                                media_settings := MediaSettings {}
                            }
                            notifications_category := SettingsCategoryView {
                                category_title := mod.widgets.SettingsCategoryTitle { icon +: { draw_icon +: { svg: (ICON_NOTIFICATIONS) } } title +: { text: "Notification Settings" } }
                                notification_settings := NotificationSettings {}
                            }
                            privacy_category := SettingsCategoryView {
                                category_title := mod.widgets.SettingsCategoryTitle { icon +: { draw_icon +: { svg: (ICON_EYE_CLOSED) } } title +: { text: "Privacy Settings" } }
                                privacy_settings := PrivacySettings {}
                            }
                            rooms_category := SettingsCategoryView {
                                category_title := mod.widgets.SettingsCategoryTitle { icon +: { draw_icon +: { svg: (ICON_HOME) } } title +: { text: "Room Settings" } }
                                rooms_settings := RoomsSettings {}
                                room_directory_settings := RoomDirectorySettings {}
                            }
                            encryption_category := SettingsCategoryView {
                                category_title := mod.widgets.SettingsCategoryTitle { icon +: { draw_icon +: { svg: (ICON_LOCK) } } title +: { text: "Encryption Settings" } }
                                encryption_settings := EncryptionSettings {}
                            }
                            wallet_category := SettingsCategoryView {
                                category_title := mod.widgets.SettingsCategoryTitle { icon +: { draw_icon +: { svg: (ICON_ADD_WALLET) } } title +: { text: "TSP Wallet Settings" } }
                                tsp_settings_screen := TspSettingsScreen {}
                            }
                            about_category := SettingsCategoryView {
                                category_title := mod.widgets.SettingsCategoryTitle { icon +: { draw_icon +: { svg: (ICON_INFO) } } title +: { text: "Help & About Robrix" } }
                                about_settings := AboutSettings {}
                            }
                        }

                        View {
                            width: Fill
                            height: 24
                        }

                        // The mobile root view makes this as tall as its bottom bars, so the settings can scroll out from under them.
                        bottom_bars_space := View { width: Fill, height: 0 }
                    }
                }

                // Dims the settings while the sidebar is over them, and hides the sidebar when clicked.
                sidebar_scrim := SolidView {
                    visible: false
                    width: Fill, height: Fill
                    cursor: MouseCursor.Default
                    draw_bg +: { color: #x00000000 }
                }

                sidebar := SolidView {
                    width: #(SIDEBAR_WIDTH), height: Fill
                    flow: Right
                    draw_bg +: { color: (COLOR_PRIMARY) }

                    View {
                        width: Fill, height: Fill
                        flow: Down

                        // Like the settings' `header_space`, so the sidebar stays put while the header slides out of view.
                        // Its bottom shows the left part of the header in the header's place: the sidebar's toggle and the title.
                        sidebar_header_space := View {
                            width: Fill, height: 0
                            flow: Down
                            align: Align{y: 1.0}

                            sidebar_title := PageHeader {
                                visible: false
                                title_row +: {
                                    leading_button +: {
                                        visible: true
                                        draw_icon.svg: (ICON_SIDEBAR_HIDE)
                                    }
                                    title +: { text: "All Settings" }
                                    close_button +: { visible: false }
                                }
                            }
                        }

                        View {
                            width: Fill, height: Fit
                            padding: Inset{left: #(PAGE_SIDE_PADDING), right: #(PAGE_SIDE_PADDING), top: 14, bottom: 6}
                            max_side_padding: (MAX_PAGE_SIDE_PADDING)

                            search_bar := mod.widgets.SettingsSearchBar {}
                        }

                        sidebar_list := ScrollYView {
                            width: Fill, height: Fill
                            flow: Down
                            padding: Inset{left: #(PAGE_SIDE_PADDING), right: #(PAGE_SIDE_PADDING), top: 6, bottom: 12}
                            max_side_padding: (MAX_PAGE_SIDE_PADDING)

                            // The list of categories, which the search results replace while the user searches.
                            category_buttons := View {
                                width: Fill, height: Fit
                                flow: Down
                                spacing: 2

                                account_button := mod.widgets.SettingsCategoryButton {
                                    icon +: { draw_icon +: { svg: (ICON_USER) } }
                                    label +: { text: "Account" }
                                }
                                appearance_button := mod.widgets.SettingsCategoryButton {
                                    icon +: { draw_icon +: { svg: (ICON_SWITCH_APPEARANCE) } }
                                    label +: { text: "Appearance" }
                                }
                                app_behavior_button := mod.widgets.SettingsCategoryButton {
                                    icon +: { draw_icon +: { svg: (ICON_SETTINGS) } }
                                    label +: { text: "App Behavior" }
                                }
                                messaging_button := mod.widgets.SettingsCategoryButton {
                                    icon +: { draw_icon +: { svg: (ICON_CHAT) } }
                                    label +: { text: "Messaging" }
                                }
                                media_button := mod.widgets.SettingsCategoryButton {
                                    icon +: { draw_icon +: { svg: (ICON_ADD_PHOTO) } }
                                    label +: { text: "Media" }
                                }
                                notifications_button := mod.widgets.SettingsCategoryButton {
                                    icon +: { draw_icon +: { svg: (ICON_NOTIFICATIONS) } }
                                    label +: { text: "Notifications" }
                                }
                                privacy_button := mod.widgets.SettingsCategoryButton {
                                    icon +: { draw_icon +: { svg: (ICON_EYE_CLOSED) } }
                                    label +: { text: "Privacy" }
                                }
                                rooms_button := mod.widgets.SettingsCategoryButton {
                                    icon +: { draw_icon +: { svg: (ICON_HOME) } }
                                    label +: { text: "Rooms" }
                                }
                                encryption_button := mod.widgets.SettingsCategoryButton {
                                    icon +: { draw_icon +: { svg: (ICON_LOCK) } }
                                    label +: { text: "Encryption" }
                                }
                                wallet_button := mod.widgets.SettingsCategoryButton {
                                    icon +: { draw_icon +: { svg: (ICON_ADD_WALLET) } }
                                    label +: { text: "TSP Wallet" }
                                }
                                about_button := mod.widgets.SettingsCategoryButton {
                                    icon +: { draw_icon +: { svg: (ICON_INFO) } }
                                    label +: { text: "Help & About" }
                                }
                            }

                            search_results := View {
                                visible: false
                                width: Fill, height: Fit
                                flow: Down

                                no_search_results_label := mod.widgets.SettingsEmptyListLabel {
                                    visible: false
                                    label +: { margin: Inset{top: 4, left: 4, right: 4} }
                                }

                                search_results_list := FlatList {
                                    width: Fill, height: Fit
                                    flow: Down
                                    spacing: 2
                                    scroll_bars: ScrollBars { show_scroll_x: false, show_scroll_y: false },

                                    search_result := mod.widgets.SettingsSearchResult {}
                                }
                            }

                            // As tall as the mobile root view's bottom bars, so the list can scroll out from under them.
                            sidebar_bottom_space := View { width: Fill, height: 0 }
                        }
                    }

                    // The line between the sidebar and the settings.
                    SolidView {
                        width: 1, height: Fill
                        draw_bg +: { color: (COLOR_SETTINGS_CARD_BORDER) }
                    }
                }
            }
        }

        // We want all modals to appear in front of the settings screen.
        create_wallet_modal := Modal {
            content := CreateWalletModal {}
        }

        create_did_modal := Modal {
            content := CreateDidModal {}
        }
    }
}


/// The sidebar sliding into or out of view.
struct SidebarSlide {
    /// When the sidebar started sliding, from [`Cx::monotonic_now()`].
    started_at: f64,
    /// How much of the sidebar was in view when it started sliding.
    from_fraction: f64,
    next_frame: NextFrame,
}

/// The settings scrolling by themselves to a category or setting that the user went to.
struct SettingsScroll {
    target: SettingsTarget,
    /// How far the settings were from their target when they started scrolling, which shrinks to nothing as they scroll.
    ///
    /// The target itself can move while they scroll, e.g., as the header slides back into view above them.
    from_offset: Option<f64>,
    clock: FrameClock,
    /// Whether the settings reached their target on the last frame, so this scroll ends on the next one.
    has_arrived: bool,
    next_frame: NextFrame,
}

/// Where the top of the shown settings is within one category, as a fraction of that category's height.
///
/// We keep it there while the settings reflow to a new width, like while the sidebar beside them slides in or out,
/// so that the settings the user is looking at don't jump away.
#[derive(Clone, Copy)]
struct ScrollAnchor {
    category: SettingsCategory,
    fraction: f64,
}

/// The top-level widget showing all app and user settings/preferences, grouped into categories on one long page.
#[derive(Script, Widget)]
pub struct SettingsScreen {
    #[deref] view: View,
    /// The color that dims the settings while the sidebar has fully slid over them.
    #[live] scrim_color: Vec4f,
    /// Held after this widget is populated.
    ///
    /// Note that it's never cleared because Makepad itself prevents any widget from
    /// consuming a cancel gesture while it's hidden (not visible).
    #[rust] cancel_scope: Option<CancelScope>,
    /// The category that the user is viewing, whose button the sidebar marks.
    #[rust] viewed_category: SettingsCategory,
    /// The category that the user last went to, which stays the viewed category until they scroll by hand,
    /// even if the settings can't scroll far enough to bring it up to the top.
    #[rust] picked_category: Option<SettingsCategory>,
    /// The settings' scroll to a category or setting that the user went to, while they're scrolling.
    #[rust] settings_scroll: Option<SettingsScroll>,
    /// How far down the settings each category of this build starts, as of our last draw.
    #[rust] category_tops: Vec<(SettingsCategory, f64)>,
    /// How far down the settings the setting that they're scrolling to starts, as of our last draw.
    #[rust] target_setting_top: Option<f64>,
    /// The size of the part of the settings that's shown, as of our last draw.
    #[rust] viewport_size: Vec2d,
    /// How far the settings can scroll down, as of our last draw.
    #[rust] max_scroll_y: f64,
    /// Whether the sidebar sits beside the settings, which it does on wide screens.
    /// Otherwise, it slides over the settings.
    #[rust(true)] is_sidebar_docked: bool,
    /// Whether the user hid the sidebar while it sat beside the settings, so it stays hidden whenever it does.
    #[rust] is_docked_sidebar_hidden: bool,
    /// Whether the sidebar is shown, or sliding into view.
    #[rust(true)] is_sidebar_shown: bool,
    /// How tall the header's close button was when it was last drawn, which the sidebar's copy of the header needs.
    #[rust] header_close_button_height: f64,
    /// How wide the header's title was then, which its copy needs as well.
    #[rust] header_title_width: f64,
    /// How much of the sidebar is in view, from 0 (none) to 1 (all of it).
    #[rust(1.0)] sidebar_shown_fraction: f64,
    /// The sidebar's slide into or out of view, while it's sliding.
    #[rust] sidebar_slide: Option<SidebarSlide>,
    /// The text that the user is searching the settings for, or empty if they aren't searching.
    #[rust] search_query: String,
    /// The categories and settings that match `search_query`, from the best to the worst match.
    #[rust] search_results: Vec<SearchResult>,
    /// The search result that the user picked last, which stays marked while the results are shown.
    #[rust] picked_result: Option<SettingsTarget>,
    /// Whether the search results must be marked again before our next draw, to show which one was picked.
    #[rust] are_search_results_stale: bool,
    /// The category or setting to start scrolling to (and highlight) after our next draw.
    #[rust] pending_reveal: Option<SettingsTarget>,
    /// Whether the sidebar and its buttons must be restyled before our next draw,
    /// to show which category is being viewed, or which way the sidebar's toggle will slide it.
    #[rust] is_sidebar_stale: bool,
}

impl ScriptHook for SettingsScreen {
    fn on_after_apply(
        &mut self,
        _vm: &mut ScriptVm,
        _apply: &Apply,
        _scope: &mut Scope,
        _value: ScriptValue,
    ) {
        // Applying the DSL resets the sidebar's buttons to look unselected, and its toggle's icon.
        self.is_sidebar_stale = true;
        self.are_search_results_stale = true;
    }
}

impl Widget for SettingsScreen {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        // The top-level PageFlip widget still sends events while settings is hidden,
        // so we have to ignore those non-interactive events.
        let is_shown = is_settings_screen_shown(scope);
        if !is_shown && (utils::is_interactive_hit_event(event) || matches!(event, Event::Signal)) {
            return;
        }

        if let Some(slide) = &mut self.sidebar_slide
            && slide.next_frame.is_event(event).is_some()
        {
            let elapsed = Cx::monotonic_now() - slide.started_at;
            let to_fraction = if self.is_sidebar_shown { 1.0 } else { 0.0 };
            if elapsed < ANIMATION_DURATION_SECS {
                self.sidebar_shown_fraction = to_fraction
                    + critically_damped_spring(slide.from_fraction - to_fraction, 0.0, SPRING_DECAY_RATE, elapsed);
                slide.next_frame = cx.new_next_frame();
            } else {
                self.sidebar_shown_fraction = to_fraction;
                self.sidebar_slide = None;
            }
            self.view.redraw(cx);
        }

        if let Some(time) = self.settings_scroll.as_ref().and_then(|scroll| scroll.next_frame.is_event(event)).map(|e| e.time) {
            self.step_settings_scroll(cx, time);
        }
        let scroll_view = self.view.view(cx, ids!(scroll_view));
        // A press on the settings stops them scrolling by themselves, like it stops a fling.
        let scroll_rect = scroll_view.area().rect(cx);
        let is_scroll_view_pressed = match event {
            Event::MouseDown(e) => scroll_rect.contains(e.abs),
            Event::TouchUpdate(e) => e.touches.iter().any(|touch| touch.state == TouchState::Start && scroll_rect.contains(touch.abs)),
            _ => false,
        };
        if is_scroll_view_pressed {
            self.settings_scroll = None;
        }
        let scroll_y = scroll_view.scroll_pos().y;

        self.view.handle_event(cx, event, scope);

        // Only the user scrolls the settings here, since ours scroll them above and the mobile root view does so around us.
        if scroll_view.scroll_pos().y != scroll_y {
            // The user takes over from our own scrolling, and they've left the category they went to.
            self.settings_scroll = None;
            self.picked_category = None;
            self.update_viewed_category(cx);
        }

        // ScriptReapply preserves text fields (String / ArcStringMut bail out),
        // but still resets `script_apply_eval`-driven bits (avatar, button colors).
        // Re-apply just those.
        // Never re-`set_text` user-editable inputs here, that would wipe in-progress edits.
        if matches!(event, Event::ScriptReapply | Event::LiveEdit) {
            if let Some(app_state) = scope.data.get::<AppState>() {
                self.populate_subwidgets(cx, PopulateMode::AfterReapply, None, app_state);
            }
        }

        // Close the pane if the close button is clicked.
        // Go back (hiding the sidebar shown over the settings, out of a search, or else close the pane) if:
        // 1. The back navigational gesture/action occurs (e.g., Back on Android),
        // 2. The escape key is pressed while this pane owns the gesture,
        // 3. The back mouse button is clicked while this pane owns the gesture.
        let area = self.view.area();
        let close_clicked = is_shown && matches!(
            event,
            Event::Actions(actions) if self.button(cx, ids!(page_header.close_button)).clicked(actions)
                || self.button(cx, ids!(sidebar_title.close_button)).clicked(actions)
        );
        // Ownership decides for every gesture, not key focus. Checked before
        // `back_pressed()` because that call consumes: only the owner may make it.
        let go_back = is_shown
            && self.cancel_scope.as_ref().is_some_and(|s| cx.owns_cancel(s))
            && (event.back_pressed()
                || matches!(event, Event::KeyUp(key) if key.key_code == KeyCode::Escape)
                // we must match on the raw event instead of hits, because the back button
                // needs to work regardless of what widget captured its initial MouseDown event.
                || matches!(event, Event::MouseUp(e) if e.button.is_back())
            );
        if let Hit::FingerDown(fde) = event.hits(cx, area)
            && !fde.device.is_touch()
        {
            cx.set_key_focus(area);
        }
        if close_clicked {
            self.close(cx);
        } else if go_back {
            self.go_back(cx);
        }

        if let Event::Actions(actions) = event {
            self.handle_actions(cx, actions, is_shown);
        }
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        let width = cx.peek_walk_turtle(walk).size.x;
        let is_sidebar_docked = width >= DOCKED_SIDEBAR_MIN_WIDTH;
        if is_sidebar_docked != self.is_sidebar_docked {
            self.is_sidebar_docked = is_sidebar_docked;
            // Beside the settings, the sidebar is shown unless the user hid it there. Over them, it starts out hidden.
            self.show_sidebar_now(is_sidebar_docked && !self.is_docked_sidebar_hidden);
            self.is_sidebar_stale = true;
        }
        if std::mem::take(&mut self.is_sidebar_stale) {
            self.restyle_sidebar(cx);
        }
        self.show_current_view(cx);
        self.lay_out_sidebar(cx, width);

        // Note where the user is in the settings, in case they reflow to a new width.
        let scroll_anchor = self.scroll_anchor(cx);
        let old_viewport_width = self.viewport_size.x;

        let are_search_results_stale = std::mem::take(&mut self.are_search_results_stale);
        while let Some(step) = self.view.draw_walk(cx, scope, walk).step() {
            // The search results are the only list that our own settings don't draw themselves.
            let flat_list = step.as_flat_list();
            let Some(mut list) = flat_list.borrow_mut() else { continue };
            for result in &self.search_results {
                let Some(item) = list.item(cx, search_result_item_id(result.target), live_id!(search_result)) else { continue };
                let (title, location) = search_result_text(result.target);
                item.label(cx, ids!(title)).set_text(cx, title);
                item.label(cx, ids!(location)).set_text(cx, &location);
                if are_search_results_stale {
                    item.as_navigation_bar_button().set_selected(cx, self.picked_result == Some(result.target));
                }
                item.draw_all(cx, scope);
            }
            list.items.retain_visible();
        }

        // Only now that it's drawn again can we measure the header's close button and title, see `lay_out_sidebar()`.
        let close_button = self.view.button(cx, ids!(page_header.close_button)).area().rect(cx);
        if close_button.size.y > 0.0 {
            self.header_close_button_height = close_button.size.y;
            let toggle = self.view.button(cx, ids!(page_header.leading_button)).area().rect(cx);
            let spacing = self.view.view(cx, ids!(page_header.title_row)).borrow().map_or(0.0, |row| row.layout.spacing);
            self.header_title_width = close_button.pos.x - toggle.pos.x - toggle.size.x - 2.0 * spacing;
        }

        if let Some(target) = self.pending_reveal.take() {
            self.start_scrolling_to(cx, target);
        }
        self.measure_categories(cx);
        if (self.viewport_size.x - old_viewport_width).abs() >= 0.5
            && let Some(anchor) = scroll_anchor
        {
            self.keep_scroll_anchored(cx, anchor);
        }
        self.update_viewed_category(cx);
        DrawStep::done()
    }
}

impl SettingsScreen {
    fn handle_actions(&mut self, cx: &mut Cx, actions: &Actions, is_shown: bool) {
        #[cfg(feature = "tsp")] {
            use crate::tsp::{
                create_did_modal::CreateDidModalAction,
                create_wallet_modal::CreateWalletModalAction,
            };

            for action in actions {
                // Handle the create wallet modal being opened or closed.
                match action.downcast_ref() {
                    Some(CreateWalletModalAction::Open) => {
                        use crate::tsp::create_wallet_modal::CreateWalletModalWidgetExt;
                        self.view.create_wallet_modal(cx, ids!(create_wallet_modal.content)).show(cx);
                        self.view.modal(cx, ids!(create_wallet_modal)).open(cx);
                    }
                    Some(CreateWalletModalAction::Close) => {
                        self.view.modal(cx, ids!(create_wallet_modal)).close(cx);
                    }
                    None => { }
                }

                // Handle the create DID modal being opened or closed.
                match action.downcast_ref() {
                    Some(CreateDidModalAction::Open) => {
                        use crate::tsp::create_did_modal::CreateDidModalWidgetExt;
                        self.view.create_did_modal(cx, ids!(create_did_modal.content)).show(cx);
                        self.view.modal(cx, ids!(create_did_modal)).open(cx);
                    }
                    Some(CreateDidModalAction::Close) => {
                        self.view.modal(cx, ids!(create_did_modal)).close(cx);
                    }
                    None => { }
                }
            }
        }

        if !is_shown {
            return;
        }

        for action in actions {
            if let Some(SettingsScreenAction::Reveal(target)) = action.downcast_ref() {
                self.reveal(cx, *target);
            }
        }

        if self.view.button(cx, ids!(page_header.leading_button)).clicked(actions)
            || self.view.button(cx, ids!(sidebar_title.leading_button)).clicked(actions)
        {
            let is_shown = !self.is_sidebar_shown;
            self.set_sidebar_shown(cx, is_shown);
        }
        // A click beside the sidebar shown over the settings hides it.
        if let Some(finger_up) = self.view.view(cx, ids!(sidebar_scrim)).finger_up(actions)
            && !self.view.view(cx, ids!(sidebar)).area().rect(cx).contains(finger_up.abs)
        {
            self.set_sidebar_shown(cx, false);
        }

        if let Some(query) = self.view.room_filter_input_bar(cx, ids!(search_bar)).changed(actions) {
            self.set_search_query(cx, query);
        }
        // Pressing Enter in the search bar goes to the best result.
        if self.view.text_input(cx, ids!(search_bar.input.text_input)).returned(actions).is_some()
            && let Some(best) = self.search_results.first()
        {
            let target = best.target;
            self.pick_search_result(cx, target);
        }

        for category in SettingsCategory::available() {
            if self.view.navigation_bar_button(cx, &[live_id!(category_buttons), category.sidebar_button_id()]).clicked(actions) {
                self.reveal(cx, SettingsTarget::Category(category));
            }
        }

        for (item_id, item) in self.view.flat_list(cx, ids!(search_results_list)).items_with_actions(actions) {
            if item.as_navigation_bar_button().clicked(actions)
                && let Some(result) = self.search_results.iter().find(|result| search_result_item_id(result.target) == item_id)
            {
                let target = result.target;
                self.pick_search_result(cx, target);
            }
        }
    }

    /// Goes to the category or setting of the given search result, which stays marked while the results are shown.
    fn pick_search_result(&mut self, cx: &mut Cx, target: SettingsTarget) {
        self.picked_result = Some(target);
        self.are_search_results_stale = true;
        self.reveal(cx, target);
    }

    /// Goes to the given category or setting: smoothly scrolls to it, highlighting a setting,
    /// and marks its category as the one being viewed.
    fn reveal(&mut self, cx: &mut Cx, target: SettingsTarget) {
        let category = target.category();
        if !category.is_available() {
            return;
        }
        self.picked_category = Some(category);
        self.update_viewed_category(cx);
        if !self.is_sidebar_docked {
            self.set_sidebar_shown(cx, false);
        }
        // The user is done with the search bar, and on a phone, its soft keyboard would cover the setting.
        cx.set_key_focus(self.view.area());
        self.pending_reveal = Some(target);
        self.redraw(cx);
    }

    /// Starts smoothly scrolling to the given category, or to the given setting, which it highlights.
    fn start_scrolling_to(&mut self, cx: &mut Cx, target: SettingsTarget) {
        if let SettingsTarget::Setting(setting) = target {
            let info = setting.info();
            let item = self.view.settings_item(cx, &[info.category.view_id(), info.item_id]);
            if item.visible() {
                item.highlight(cx);
            }
        }
        self.settings_scroll = Some(SettingsScroll {
            target,
            from_offset: None,
            clock: FrameClock::default(),
            has_arrived: false,
            next_frame: cx.new_next_frame(),
        });
    }

    /// Moves the settings one frame further along their scroll to a category or setting.
    fn step_settings_scroll(&mut self, cx: &mut Cx, time: f64) {
        let Some(target) = self.settings_scroll.as_ref().map(|scroll| scroll.target) else { return };
        let target_y = self.target_scroll_y(target);
        let scroll_view = self.view.view(cx, ids!(scroll_view));
        let Some(scroll) = &mut self.settings_scroll else { return };
        if scroll.has_arrived {
            self.settings_scroll = None;
            return;
        }
        let from_offset = *scroll.from_offset.get_or_insert(scroll_view.scroll_pos().y - target_y);
        let progress = (scroll.clock.advance(time) / SCROLL_DURATION_SECS).min(1.0);
        scroll.has_arrived = progress >= 1.0;
        scroll.next_frame = cx.new_next_frame();
        cx.boost_frame_rate();
        scroll_view.set_scroll_pos(cx, dvec2(0.0, target_y + from_offset * (1.0 - Ease::OutCubic.map(progress))));
        scroll_view.redraw(cx);
        self.update_viewed_category(cx);
    }

    /// Returns how far down the settings must scroll to show the given category or setting, as of our last draw.
    fn target_scroll_y(&self, target: SettingsTarget) -> f64 {
        let y = match (target, self.target_setting_top) {
            (SettingsTarget::Setting(_), Some(setting_top)) => setting_top - REVEAL_TOP_MARGIN,
            // A setting that's hidden right now (e.g., on this platform) leaves us at the top of its category.
            _ => self.category_top(target.category()).unwrap_or(0.0),
        };
        y.clamp(0.0, self.max_scroll_y.max(0.0))
    }

    /// Notes how far down the settings each category (and any setting they're scrolling to) starts,
    /// and how far they scroll, now that they're drawn.
    fn measure_categories(&mut self, cx: &mut Cx) {
        let scroll_view = self.view.view(cx, ids!(scroll_view));
        let viewport = scroll_view.area().rect(cx);
        // Drawn positions already have the current scroll subtracted, so we add it back.
        let content_top = viewport.pos.y - scroll_view.scroll_pos().y;
        self.category_tops = SettingsCategory::available()
            .map(|category| (category, self.view.view(cx, &[category.view_id()]).area().rect(cx).pos.y - content_top))
            .collect();
        self.target_setting_top = match self.settings_scroll.as_ref().map(|scroll| scroll.target) {
            Some(SettingsTarget::Setting(setting)) => {
                let info = setting.info();
                let item = self.view.settings_item(cx, &[info.category.view_id(), info.item_id]);
                item.visible().then(|| item.area().rect(cx).pos.y - content_top)
            }
            _ => None,
        };
        self.viewport_size = viewport.size;
        self.max_scroll_y = scroll_view.max_scroll_pos().y;
    }

    /// Returns how far down the settings the given category starts, as of our last draw.
    fn category_top(&self, category: SettingsCategory) -> Option<f64> {
        self.category_tops.iter().find(|(c, _)| *c == category).map(|(_, top)| *top)
    }

    /// Returns how far down the settings the category at the given index of `category_tops` ends, as of our last draw.
    fn category_bottom(&self, index: usize) -> f64 {
        self.category_tops.get(index + 1)
            .map_or(self.max_scroll_y + self.viewport_size.y, |(_, top)| *top)
    }

    /// Returns where the top of the shown settings is, within the category that it's in.
    fn scroll_anchor(&self, cx: &mut Cx) -> Option<ScrollAnchor> {
        let scroll_y = self.view.view(cx, ids!(scroll_view)).scroll_pos().y;
        let index = self.category_tops.iter().rposition(|(_, top)| *top <= scroll_y)?;
        let (category, top) = self.category_tops[index];
        let height = (self.category_bottom(index) - top).max(1.0);
        Some(ScrollAnchor { category, fraction: ((scroll_y - top) / height).clamp(0.0, 1.0) })
    }

    /// Scrolls the settings back to the given anchor, after they reflowed to a new width.
    fn keep_scroll_anchored(&mut self, cx: &mut Cx, anchor: ScrollAnchor) {
        let Some(index) = self.category_tops.iter().position(|(category, _)| *category == anchor.category) else { return };
        let top = self.category_tops[index].1;
        let y = top + anchor.fraction * (self.category_bottom(index) - top);
        let scroll_view = self.view.view(cx, ids!(scroll_view));
        if (scroll_view.scroll_pos().y - y).abs() >= 0.5 {
            scroll_view.set_scroll_pos(cx, dvec2(0.0, y));
            self.redraw(cx);
        }
    }

    /// Marks the category that the user is viewing in the sidebar:
    /// the one they went to, until they scroll by hand, or else the one that's scrolled up to the top.
    fn update_viewed_category(&mut self, cx: &mut Cx) {
        let Some(viewed) = self.picked_category.or_else(|| self.category_in_view(cx)) else { return };
        if viewed != self.viewed_category {
            self.viewed_category = viewed;
            self.is_sidebar_stale = true;
            self.redraw(cx);
        }
    }

    /// Returns the last category that starts above the line partway down the shown settings,
    /// or the last category of all once the settings are scrolled to the bottom, even if it's too short to reach the line.
    fn category_in_view(&self, cx: &mut Cx) -> Option<SettingsCategory> {
        let scroll_y = self.view.view(cx, ids!(scroll_view)).scroll_pos().y;
        if self.max_scroll_y > 0.0 && scroll_y >= self.max_scroll_y - 0.5 {
            return self.category_tops.last().map(|(category, _)| *category);
        }
        let line = scroll_y + self.viewport_size.y * VIEWED_CATEGORY_LINE;
        self.category_tops.iter().rev()
            .find(|(_, top)| *top <= line)
            .or(self.category_tops.first())
            .map(|(category, _)| *category)
    }

    /// Updates the search results for the given (trimmed) query, which is empty if the user stopped searching.
    fn set_search_query(&mut self, cx: &mut Cx, query: String) {
        if query == self.search_query {
            return;
        }
        if query.is_empty() {
            self.end_search(cx);
            return;
        }
        self.search_query = query;

        // Settings hidden on this platform or in this state, like the device verification banner, can't be found.
        let hidden_settings: Vec<SettingId> = SettingId::ALL.iter().copied()
            .filter(|setting| {
                let info = setting.info();
                !self.view.widget(cx, &[info.category.view_id(), info.item_id]).visible()
            })
            .collect();
        self.search_results = search(&self.search_query, |setting| !hidden_settings.contains(&setting));
        self.picked_result = None;
        self.are_search_results_stale = true;

        let has_results = !self.search_results.is_empty();
        self.view.view(cx, ids!(no_search_results_label)).set_visible(cx, !has_results);
        self.view.label(cx, ids!(no_search_results_label.label))
            .set_text(cx, &format!("No settings match \"{}\".", self.search_query));
        self.view.widget(cx, ids!(search_results_list)).set_visible(cx, has_results);
        // Each new search starts at the top of its results.
        self.view.view(cx, ids!(sidebar_list)).set_scroll_pos(cx, Vec2d::default());
        self.redraw(cx);
    }

    /// Stops searching and clears the search bar, so the sidebar lists the categories again.
    fn end_search(&mut self, cx: &mut Cx) {
        if self.search_query.is_empty() {
            return;
        }
        self.search_query.clear();
        self.search_results.clear();
        self.picked_result = None;
        self.view.room_filter_input_bar(cx, ids!(search_bar)).clear(cx);
        self.view.view(cx, ids!(sidebar_list)).set_scroll_pos(cx, Vec2d::default());
        self.redraw(cx);
    }

    /// Starts sliding the sidebar into or out of view.
    fn set_sidebar_shown(&mut self, cx: &mut Cx, is_shown: bool) {
        if is_shown == self.is_sidebar_shown {
            return;
        }
        self.is_sidebar_shown = is_shown;
        if self.is_sidebar_docked {
            self.is_docked_sidebar_hidden = !is_shown;
        }
        self.sidebar_slide = Some(SidebarSlide {
            started_at: Cx::monotonic_now(),
            from_fraction: self.sidebar_shown_fraction,
            next_frame: cx.new_next_frame(),
        });
        if !is_shown {
            self.reset_sidebar_hover(cx);
            // Typing shouldn't go into the search bar once it's out of view.
            cx.set_key_focus(self.view.area());
        }
        // The sidebar's toggle shows which way it'll slide the sidebar next.
        self.is_sidebar_stale = true;
        self.redraw(cx);
    }

    /// Shows or hides the sidebar right away, without sliding it.
    fn show_sidebar_now(&mut self, is_shown: bool) {
        self.is_sidebar_shown = is_shown;
        self.sidebar_shown_fraction = if is_shown { 1.0 } else { 0.0 };
        self.sidebar_slide = None;
    }

    /// Shows the sidebar's buttons as not hovered, as the sidebar slid out from under the pointer.
    fn reset_sidebar_hover(&mut self, cx: &mut Cx) {
        for category in SettingsCategory::ALL {
            self.view.navigation_bar_button(cx, &[live_id!(category_buttons), category.sidebar_button_id()]).reset_hover(cx);
        }
        let list = self.view.flat_list(cx, ids!(search_results_list));
        if let Some(list) = list.borrow() {
            for item in list.items.values() {
                item.widget.as_navigation_bar_button().reset_hover(cx);
            }
        }
    }

    /// Goes back one step: hides the sidebar shown over the settings, stops searching, or else closes the settings screen.
    fn go_back(&mut self, cx: &mut Cx) {
        if self.is_sidebar_shown && !self.is_sidebar_docked {
            self.set_sidebar_shown(cx, false);
        } else if !self.search_query.is_empty() {
            self.end_search(cx);
        } else {
            self.close(cx);
        }
    }

    fn close(&mut self, cx: &mut Cx) {
        // Make sure nothing in the settings screen still has key focus when it's hidden.
        cx.set_key_focus(Area::Empty);
        cx.action(NavigationBarAction::CloseSettings);
    }

    /// Shows the categories that this build of Robrix has,
    /// and either the list of categories or the search results in the sidebar.
    fn show_current_view(&mut self, cx: &mut Cx) {
        let is_searching = !self.search_query.is_empty();
        self.view.view(cx, ids!(category_buttons)).set_visible(cx, !is_searching);
        self.view.view(cx, ids!(search_results)).set_visible(cx, is_searching);
        for category in SettingsCategory::ALL {
            self.view.view(cx, &[category.view_id()]).set_visible(cx, category.is_available());
        }
    }

    /// Puts the sidebar beside the settings on a wide screen, or over them on a narrow screen,
    /// as far into view as it has slid.
    fn lay_out_sidebar(&mut self, cx: &mut Cx, page_width: f64) {
        let sidebar_width = SIDEBAR_WIDTH.min(page_width);
        let shown_fraction = self.sidebar_shown_fraction;
        if let Some(mut space) = self.view.view(cx, ids!(sidebar_space)).borrow_mut() {
            space.walk.width = Size::Fixed(if self.is_sidebar_docked { shown_fraction * sidebar_width } else { 0.0 });
        }
        let sidebar = self.view.view(cx, ids!(sidebar));
        sidebar.set_visible(cx, shown_fraction > 0.0);
        if let Some(mut sidebar) = sidebar.borrow_mut() {
            sidebar.walk.width = Size::Fixed(sidebar_width);
            sidebar.walk.margin.left = -(1.0 - shown_fraction) * sidebar_width;
        }

        let scrim = self.view.view(cx, ids!(sidebar_scrim));
        let is_over_settings = !self.is_sidebar_docked && shown_fraction > 0.0;
        scrim.set_visible(cx, is_over_settings);
        if is_over_settings {
            let mut color = self.scrim_color;
            color.w *= shown_fraction as f32;
            set_view_bg_color(cx, &scrim, color);
        }

        // The sidebar shows its copy of the header's left part once the mobile root view has slid the header up a bit,
        // which it does only while it draws us.
        let header_offset = self.view.view(cx, ids!(sidebar_header_space)).borrow()
            .map_or(0.0, |space| match space.walk.height { Size::Fixed(height) => height, _ => 0.0 });
        self.view.view(cx, ids!(sidebar_title)).set_visible(cx, header_offset > 0.0);
        // Unless the sidebar fills the page, the copy leaves out the header's close button, which is a bit taller than
        // the header's other buttons. So its row is at least as tall as that button, like the header's row,
        // and its title is as wide as the header's. That puts its toggle and title right where the header's were.
        self.view.button(cx, ids!(sidebar_title.close_button)).set_visible(cx, page_width <= SIDEBAR_WIDTH);
        if let Some(mut row) = self.view.view(cx, ids!(sidebar_title.title_row)).borrow_mut() {
            row.walk.height = Size::Fit { min: Some(FitBound::Abs(self.header_close_button_height)), max: None };
        }
        if let Some(mut title) = self.view.label(cx, ids!(sidebar_title.title)).borrow_mut() {
            title.walk.width = Size::Fixed(self.header_title_width);
        }

        // The mobile root view only sets this while it draws us, so we copy it into the sidebar's list each time.
        let bottom_bars_height = self.view.view(cx, ids!(bottom_bars_space)).borrow()
            .map_or(0.0, |space| match space.walk.height { Size::Fixed(height) => height, _ => 0.0 });
        if let Some(mut space) = self.view.view(cx, ids!(sidebar_bottom_space)).borrow_mut() {
            space.walk.height = Size::Fixed(bottom_bars_height);
        }
    }

    /// Marks the button of the category being viewed, hides the buttons of categories that this build doesn't have,
    /// and shows which way the sidebar's toggle will slide the sidebar.
    fn restyle_sidebar(&mut self, cx: &mut Cx) {
        for category in SettingsCategory::ALL {
            let button = self.view.navigation_bar_button(cx, &[live_id!(category_buttons), category.sidebar_button_id()]);
            button.set_visible(cx, category.is_available());
            if !category.is_available() {
                continue;
            }
            let is_viewed = category == self.viewed_category;
            button.set_selected(cx, is_viewed);
            let mut label = button.label(cx, ids!(label));
            let mut icon = button.widget(cx, ids!(icon));
            if is_viewed {
                script_apply_eval!(cx, icon, { draw_icon +: { color: mod.widgets.COLOR_ACTIVE_PRIMARY_DARKER } });
                script_apply_eval!(cx, label, { draw_text +: { color: mod.widgets.COLOR_ACTIVE_PRIMARY_DARKER } });
            } else {
                script_apply_eval!(cx, icon, { draw_icon +: { color: mod.widgets.MESSAGE_TEXT_COLOR } });
                script_apply_eval!(cx, label, { draw_text +: { color: mod.widgets.MESSAGE_TEXT_COLOR } });
            }
        }

        // The sidebar's own copy of the toggle, which it shows while the header is out of view, looks the same.
        for toggle in [ids!(page_header.leading_button), ids!(sidebar_title.leading_button)] {
            let mut sidebar_toggle = self.view.button(cx, toggle);
            if self.is_sidebar_shown {
                script_apply_eval!(cx, sidebar_toggle, { draw_icon.svg: mod.widgets.ICON_SIDEBAR_HIDE });
            } else {
                script_apply_eval!(cx, sidebar_toggle, { draw_icon.svg: mod.widgets.ICON_SIDEBAR_SHOW });
            }
        }
    }

    /// Populates the settings screen, from the given profile of the current user if it's known.
    pub fn populate(&mut self, cx: &mut Cx, own_profile: Option<UserProfile>, app_state: &AppState) {
        if self.cancel_scope.is_none() {
            self.cancel_scope = Some(self.begin_cancel_scope(cx));
        }
        // If our own profile isn't available yet, the account settings fill it in once it arrives.
        let own_profile = own_profile.or_else(|| get_own_profile(cx));
        self.populate_subwidgets(cx, PopulateMode::Initial, own_profile, app_state);
        // Each time the settings are opened, they start without a search, and with the sidebar hidden on narrow screens.
        self.end_search(cx);
        if self.is_sidebar_shown && !self.is_sidebar_docked {
            self.show_sidebar_now(false);
            self.reset_sidebar_hover(cx);
            self.is_sidebar_stale = true;
        }
        for header in [id!(page_header), id!(sidebar_title)] {
            self.view.button(cx, &[header, id!(close_button)]).reset_hover(cx);
            self.view.button(cx, &[header, id!(leading_button)]).reset_hover(cx);
        }
        cx.set_key_focus(self.view.area());
        self.redraw(cx);
    }

    /// Single place deciding which sub-widgets get (re)synced and how.
    /// Both the initial-open and `Event::ScriptReapply`/`Event::LiveEdit` paths route here.
    ///
    /// The categories of app preferences are missing from `AfterReapply` on purpose,
    /// since they restore themselves inline from `on_after_apply` to avoid the flicker
    /// the late path used to produce. `AccountSettings` still needs the
    /// late path for its `script_apply_eval`-driven bits (button colors,
    /// avatar), cuz those can't run from inside `on_after_apply`.
    fn populate_subwidgets(
        &mut self,
        cx: &mut Cx,
        mode: PopulateMode,
        profile: Option<UserProfile>,
        app_state: &AppState,
    ) {
        match mode {
            PopulateMode::Initial => {
                let prefs = &app_state.app_prefs;
                self.view.account_settings(cx, ids!(account_settings)).populate(cx, profile);
                self.view.appearance_settings(cx, ids!(appearance_settings)).populate(cx, prefs);
                self.view.app_behavior_settings(cx, ids!(app_behavior_settings)).populate(cx, prefs);
                self.view.message_settings(cx, ids!(message_settings)).populate(cx, prefs);
                self.view.media_settings(cx, ids!(media_settings)).populate(cx, prefs);
                self.view.notification_settings(cx, ids!(notification_settings)).populate(cx, prefs);
                self.view.privacy_settings(cx, ids!(privacy_settings)).populate(cx, prefs);
                self.view.encryption_settings(cx, ids!(encryption_settings)).populate(cx, app_state.recovery_state);
                self.view.rooms_settings(cx, ids!(rooms_settings)).populate(cx, prefs);
                self.view.room_directory_settings(cx, ids!(room_directory_settings)).populate(cx);
            }
            PopulateMode::AfterReapply => {
                self.view.account_settings(cx, ids!(account_settings)).restore_after_reapply(cx);
            }
        }
    }
}

impl SettingsScreenRef {
    /// See [`SettingsScreen::populate()`].
    pub fn populate(&self, cx: &mut Cx, own_profile: Option<UserProfile>, app_state: &AppState) {
        let Some(mut inner) = self.borrow_mut() else { return; };
        inner.populate(cx, own_profile, app_state);
    }

    /// Handles the user picking the Settings tab again while the settings are already shown.
    ///
    /// This ends any search, hides the sidebar shown over the settings,
    /// and smoothly scrolls the settings back up to their top.
    pub fn return_to_top(&self, cx: &mut Cx) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.end_search(cx);
        if !inner.is_sidebar_docked {
            inner.set_sidebar_shown(cx, false);
        }
        inner.picked_category = None;
        if let Some(first) = SettingsCategory::available().next() {
            inner.start_scrolling_to(cx, SettingsTarget::Category(first));
        }
    }

    /// Whether the settings are scrolling by themselves to a category or setting that the user went to.
    pub fn is_scrolling_by_itself(&self) -> bool {
        self.borrow().is_some_and(|inner| inner.settings_scroll.is_some())
    }
}

/// The ID of the search result item that shows the given category or setting.
fn search_result_item_id(target: SettingsTarget) -> LiveId {
    LiveId::from_str(&target.link())
}

/// Returns the name of the given category or setting, and where it is, as shown in its search result.
fn search_result_text(target: SettingsTarget) -> (&'static str, String) {
    match target {
        SettingsTarget::Category(category) => (category.title(), String::from("Category")),
        SettingsTarget::Setting(setting) => {
            let info = setting.info();
            let category_title = info.category.title();
            let location = if info.group.is_empty() || info.group == category_title {
                category_title.to_string()
            } else {
                format!("{category_title} › {}", info.group)
            };
            (info.title, location)
        }
    }
}

/// Opens the settings screen, and then goes to the given category or setting, if any.
///
/// This works from any thread, and the settings screen shows up once it handles the actions it posts.
pub fn open_settings(target: Option<SettingsTarget>) {
    Cx::post_action(NavigationBarAction::OpenSettings);
    if let Some(target) = target {
        Cx::post_action(SettingsScreenAction::Reveal(target));
    }
}

/// Actions that are handled by the SettingsScreen widget.
///
/// This is NOT a widget action.
#[derive(Debug)]
pub enum SettingsScreenAction {
    /// Scrolls to the given category, or scrolls to and highlights the given setting.
    Reveal(SettingsTarget),
}
