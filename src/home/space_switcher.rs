//! `SpaceSwitcher`: the menu that opens below the rooms list's title.
//!
//! It lists "All Rooms" and the same spaces as the `SpacesBar`, in the same order,
//! and tapping one goes there, just like in the `SpacesBar`.

use makepad_widgets::*;

use crate::{
    app::AppState,
    home::{
        home_screen::ScreenRestoredAction,
        navigation_tab_bar::{NavigationBarAction, SelectedTab},
        rooms_list::SIDE_PADDING,
        rooms_list_entry::ICON_AND_NAME_MAX_WIDTH,
        spaces_bar::{ListedSpace, SpacesBarAction, SpacesBarRef, SpacesListUpdate, enqueue_spaces_list_update},
    },
    shared::{
        avatar::AvatarWidgetRefExt,
        context_menu::{ContextMenuClosed, MENU_WIDTH, is_context_menu_cancelled, is_tap_outside},
        helpers::SMALL_MODAL_MAX_WIDTH,
        list_rows::handle_menu_row_actions,
        styles::set_view_bg_color,
        unread_badge::UnreadBadgeWidgetRefExt,
    },
    utils,
};

/// The title of the rooms list while no space is selected, and this menu's first row.
pub const ALL_ROOMS: &str = "All Rooms";

const ROW_HEIGHT: f64 = 46.0;
/// The space on both sides of a row's contents, the same as above and below its picture.
const ROW_PADDING: f64 = 8.0;
const ROW_SPACING: f64 = 11.0;
const PICTURE_SIZE: f64 = 30.0;
/// The space on both sides of a row's contents in a narrow menu.
const NARROW_ROW_PADDING: f64 = 5.0;
/// A menu at or below this width only shows pictures, as even a six-letter word wouldn't fit beside them.
const ONLY_PICTURES_MAX_WIDTH: f64 = 122.0;
/// The width of an invite's badge, which the selected row's checkmark is centered in.
const MARK_WIDTH: f64 = 27.0;
/// The space above the first row and below the last one, including the menu's border.
const MENU_PADDING: f64 = 8.0;
const BORDER_WIDTH: f64 = 2.0;
/// How much of the border isn't blurred at its inner edge, which is where rows get cut off while they scroll.
const SHARP_BORDER_WIDTH: f64 = 1.75;
/// How far the menu stays away from the right and bottom edges of the screen,
/// just like the mobile layout's filter bar.
const EDGE_GAP: f64 = 10.0;

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    let SpaceName = Label {
        width: Fill, height: Fit
        flow: Flow.Right{wrap: true}
        padding: 0
        max_lines: 2
        text_overflow: Ellipsis
        draw_text +: {
            color: (COLOR_TEXT)
            text_style: REGULAR_TEXT { font_size: 11 }
        }
    }

    let SpacePicture = View {
        width: #(PICTURE_SIZE), height: #(PICTURE_SIZE)
        flow: Overlay
        align: Align{x: 0.5, y: 0.5}
        clip_x: false, clip_y: false
        home_icon := View {
            width: Fit, height: Fit
            Icon {
                draw_icon +: { svg: (ICON_HOME), color: (COLOR_NAVIGATION_TAB_FG) }
                icon_walk: Walk{width: 26, height: 26}
            }
        }
        // This has the same colors as in the SpacesBar.
        avatar := Avatar {
            width: Fill, height: Fill
            text_view +: {
                draw_bg.color: (COLOR_FG_DISABLED)
                text +: {
                    draw_text +: {
                        color: (COLOR_TEXT_ON_ACCENT)
                        text_style: theme.font_regular { font_size: 12 }
                    }
                }
            }
        }
    }

    let SpaceRow = RoundedView {
        width: Fill, height: #(ROW_HEIGHT)
        flow: Right, spacing: #(ROW_SPACING)
        align: Align{x: 0.5, y: 0.5}
        padding: Inset{left: #(ROW_PADDING), right: #(ROW_PADDING)}
        cursor: MouseCursor.Hand
        show_bg: true
        draw_bg +: { color: (COLOR_TRANSPARENT), border_radius: 4.0 }
    }

    mod.widgets.SpaceSwitcher = set_type_default() do #(SpaceSwitcher::register_widget(vm)) {
        ..mod.widgets.ContextMenuBackdrop
        // This is more like a dropdown's menu, so it doesn't dim the rest of the app.
        draw_bg +: { color: (COLOR_TRANSPARENT) }

        row_color: (COLOR_TRANSPARENT)
        row_color_hover: (COLOR_FLOATING_ITEM_BG_HOVER)
        row_color_selected: (COLOR_CONTEXT_MENU_ITEM_BG_DOWN)
        name_measure: SpaceName.draw_text

        // Placed and sized whenever it's drawn, in `SpaceSwitcher::place_menu()`.
        main_content := mod.widgets.FloatingPopupContent {
            // The same corners as the filter bar's, which this opens over on mobile.
            draw_bg.border_radius: 4.0
            padding: Inset{top: #(SHARP_BORDER_WIDTH), bottom: #(SHARP_BORDER_WIDTH), left: #(BORDER_WIDTH), right: #(BORDER_WIDTH)}
            list := PortalList {
                width: Fill, height: Fill
                flow: Down
                padding: Inset{top: #(MENU_PADDING - SHARP_BORDER_WIDTH), bottom: #(MENU_PADDING - SHARP_BORDER_WIDTH)}
                scroll_bar: ListScrollBar {}
                emit_scroll_actions: false

                row := SpaceRow {
                    SpacePicture {}
                    name := SpaceName {}
                    mark := View {
                        width: #(MARK_WIDTH), height: Fit
                        flow: Overlay
                        align: Align{x: 0.5, y: 0.5}
                        clip_x: false, clip_y: false
                        checkmark := View {
                            width: Fit, height: Fit
                            Icon {
                                draw_icon +: { svg: (ICON_CHECKMARK), color: (COLOR_NAVIGATION_TAB_FG) }
                                icon_walk: Walk{width: 15, height: 15}
                            }
                        }
                        invite_badge := UnreadBadge {}
                    }
                }

                // This looks like a row of the rooms list at that width.
                narrow_row := SpaceRow {
                    padding: Inset{left: #(NARROW_ROW_PADDING), right: #(NARROW_ROW_PADDING)}
                    SpacePicture {
                        View {
                            width: Fill, height: Fill
                            align: Align{x: 1.0, y: 0.0}
                            clip_x: false, clip_y: false
                            invite_badge := UnreadBadge {
                                margin: Inset{top: -4, right: -8}
                            }
                        }
                    }
                    name := SpaceName {}
                }
            }
        }
    }
}

/// An action that asks the app to show its [`SpaceSwitcher`].
#[derive(Debug)]
pub struct ShowSpaceSwitcherAction {
    /// The view of the title's button, which the menu opens right below.
    pub title_button_view: ViewRef,
}

#[derive(Script, ScriptHook, Widget)]
pub struct SpaceSwitcher {
    #[source] source: ScriptObjectRef,
    #[deref] view: View,
    #[live] row_color: Vec4f,
    #[live] row_color_hover: Vec4f,
    /// This marks the selected space in a narrow menu, which has no room for a checkmark.
    #[live] row_color_selected: Vec4f,
    /// Used to measure the spaces' names, so we know how wide to make this menu.
    #[live] name_measure: DrawText,

    /// The view of the title's button, which this menu stays right below, even if the window's size changes.
    #[rust] title_button_view: ViewRef,
    /// The spaces in this menu, below its "All Rooms" row, as of the last draw.
    #[rust] spaces: Vec<ListedSpace>,
    #[rust] hovered_index: Option<usize>,
    /// Whether this menu was just shown, so its next draw has to scroll to the selected space.
    #[rust] is_opening: bool,
    /// Held while this menu is shown, so it receives Escape/Back cancel events.
    #[rust] cancel_scope: Option<CancelScope>,
    /// The click that opened this menu. If it was a double-click, its second click shouldn't do anything in here.
    #[rust] opening_click: OpeningClick,
}

impl Widget for SpaceSwitcher {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        if !self.visible {
            // A list that was still scrolling when this menu closed has to stop scrolling,
            // otherwise it'd ignore the next tap on it.
            if let Event::NextFrame(_) = event {
                self.view.handle_event(cx, event, scope);
            }
            return;
        }
        if self.opening_click.takes(cx, event, self.view.area()) {
            return;
        }
        self.view.handle_event(cx, event, scope);

        let hit = event.hits_with_capture_overload(cx, self.view.area(), true);
        if is_context_menu_cancelled(cx, event, self.cancel_scope.as_ref())
            || is_tap_outside(cx, &hit, self.view(cx, ids!(main_content)).area())
            // Something else took the user to another tab or screen, e.g., a tapped notification.
            || matches!(event, Event::Actions(actions) if actions.iter().any(|action|
                matches!(action.downcast_ref(), Some(NavigationBarAction::TabSelected(_)))
                    || action.downcast_ref::<ScreenRestoredAction>().is_some()
            ))
        {
            self.close(cx);
            return;
        }

        match event {
            // The spaces might have changed, e.g., upon an invite to another one.
            Event::Signal => self.redraw(cx),
            Event::Actions(actions) => {
                let list = self.view.portal_list(cx, ids!(list));
                let (tapped_index, hover_changed) = handle_menu_row_actions(
                    list.items_with_actions(actions),
                    list.was_scrolling(),
                    actions,
                    &mut self.hovered_index,
                );
                if hover_changed {
                    self.redraw(cx);
                }
                if let Some(index) = tapped_index {
                    self.go_to(cx, index);
                }
            }
            _ => {}
        }
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        // The title is already gone if this is the first draw of the other layout, which then closes this menu.
        if !self.visible || !self.title_button_view.area().is_valid(cx) {
            return DrawStep::done();
        }
        let spaces_bar = cx.get_global_ref::<SpacesBarRef>().cloned().unwrap_or_default();
        self.spaces = spaces_bar.get_all_spaces(cx);
        let selected_index = scope.data.get::<AppState>().and_then(|app_state| match &app_state.selected_tab {
            SelectedTab::Home => Some(0),
            SelectedTab::Space { space_name_id } => self.spaces.iter()
                .position(|space| space.space_name_id.room_id() == space_name_id.room_id())
                .map(|index| index + 1),
            SelectedTab::AddRoom | SelectedTab::Settings => None,
        });
        let menu_width = self.place_menu(cx, walk, selected_index);
        let is_narrow = menu_width <= ICON_AND_NAME_MAX_WIDTH;
        // The scroll bar sits in the middle of the space beside the rows, like in the rooms list.
        // That space only shrinks if the pictures wouldn't fit otherwise.
        let min_row_width = PICTURE_SIZE + 2.0 * NARROW_ROW_PADDING;
        let side_margin = ((menu_width - min_row_width) / 2.0 - BORDER_WIDTH).clamp(0.0, SIDE_PADDING);

        while let Some(widget) = self.view.draw_walk(cx, scope, walk).step() {
            let portal_list = widget.as_portal_list();
            let Some(mut list) = portal_list.borrow_mut() else { continue };
            list.set_item_range(cx, 0, self.spaces.len() + 1);
            while let Some(index) = list.next_visible_item(cx) {
                let space = match index.checked_sub(1) {
                    Some(index) => match self.spaces.get(index) {
                        Some(space) => Some(space),
                        None => continue,
                    },
                    None => None,
                };
                let row = list.item(cx, index, if is_narrow { id!(narrow_row) } else { id!(row) });
                let avatar = row.avatar(cx, ids!(avatar));
                avatar.set_visible(cx, space.is_some());
                row.view(cx, ids!(home_icon)).set_visible(cx, space.is_none());
                let is_selected = selected_index == Some(index);
                let is_invited = space.is_some_and(|space| space.is_invited);
                if let Some(space) = space {
                    avatar.set_is_invite(is_invited);
                    avatar.show_room(cx, &space.avatar, None);
                }
                let name = row.label(cx, ids!(name));
                name.set_text(cx, &space.map_or(ALL_ROOMS.into(), |space| space.space_name_id.display()));
                name.set_visible(cx, menu_width > ONLY_PICTURES_MAX_WIDTH);
                row.view(cx, ids!(mark)).set_visible(cx, is_selected || is_invited);
                row.view(cx, ids!(checkmark)).set_visible(cx, is_selected);
                row.unread_badge(cx, ids!(invite_badge)).update_counts(false, is_invited as u64, 0);
                let color = if is_narrow && is_selected {
                    self.row_color_selected
                } else if self.hovered_index == Some(index) {
                    self.row_color_hover
                } else {
                    self.row_color
                };
                let row_view = row.as_view();
                set_view_bg_color(cx, &row_view, color);
                if let Some(mut row_view) = row_view.borrow_mut() {
                    row_view.walk.margin = Inset { left: side_margin, right: side_margin, ..Inset::default() };
                }
                row.draw_all(cx, scope);
            }
        }
        let main_content_area = self.view(cx, ids!(main_content)).area();
        cx.block_scrolling_except_within(main_content_area);
        DrawStep::done()
    }
}

impl SpaceSwitcher {
    fn show(&mut self, cx: &mut Cx, title_button_view: ViewRef) {
        self.title_button_view = title_button_view;
        self.hovered_index = None;
        self.is_opening = true;
        self.visible = true;
        self.cancel_scope = Some(self.begin_cancel_scope(cx));
        self.opening_click = OpeningClick::new(cx);
        cx.set_key_focus(self.view.area());
        self.redraw(cx);
    }

    /// Places the menu right below the title, large enough to show every row if there's room for that.
    ///
    /// Returns the menu's width.
    fn place_menu(&mut self, cx: &mut Cx2d, walk: Walk, selected_index: Option<usize>) -> f64 {
        let container = cx.peek_walk_turtle(walk);
        let insets = cx.display_context.safe_area_insets;
        let title = self.title_button_view.area().rect(cx);
        let left = title.pos.x - container.pos.x;
        let top = title.pos.y + title.size.y - container.pos.y;

        let name_width = std::iter::once(ALL_ROOMS.into())
            .chain(self.spaces.iter().map(|space| space.space_name_id.display()))
            .map(|name| utils::unwrapped_text_width(cx, &self.name_measure, &name))
            .fold(0.0, f64::max);
        let width = 2.0 * (BORDER_WIDTH + SIDE_PADDING + ROW_PADDING + ROW_SPACING) + PICTURE_SIZE + name_width.ceil() + MARK_WIDTH;
        let max_width = (container.size.x - insets.right - EDGE_GAP - left).min(SMALL_MODAL_MAX_WIDTH);
        let width = width.max(MENU_WIDTH).min(max_width);

        let num_rows = self.spaces.len() + 1;
        let max_rows = (container.size.y - insets.bottom - EDGE_GAP - top - 2.0 * MENU_PADDING) / ROW_HEIGHT;
        let can_scroll = num_rows as f64 > max_rows;
        // If the rows have to scroll, the last one only shows its upper half, which hints that there are more.
        // Some of that half is within the bottom padding.
        let half_row = 0.5 - (MENU_PADDING - SHARP_BORDER_WIDTH) / ROW_HEIGHT;
        let visible_rows = if can_scroll { (max_rows - half_row).floor().max(1.0) + half_row } else { num_rows as f64 };

        if let Some(mut main_content) = self.view(cx, ids!(main_content)).borrow_mut() {
            main_content.walk.margin = Inset { left, top, right: 0.0, bottom: 0.0 };
            main_content.walk.width = Size::Fixed(width);
            main_content.walk.height = Size::Fixed(visible_rows * ROW_HEIGHT + 2.0 * MENU_PADDING);
        }
        let list = self.view.portal_list(cx, ids!(list));
        if let Some(mut list) = list.borrow_mut() {
            list.bounce_at_start = can_scroll;
            list.bounce_at_end = can_scroll;
        }
        if std::mem::take(&mut self.is_opening) {
            // We start at the top, or scrolled just far enough to show the selected space and half of the next row.
            let first_row = (selected_index.unwrap_or(0) as f64 + 1.0 + half_row - visible_rows)
                .min(num_rows as f64 - visible_rows)
                .max(0.0);
            list.set_first_id_and_scroll(first_row as usize, -first_row.fract() * ROW_HEIGHT);
        }
        width
    }

    /// Goes to the space in the row at the given `index`, or to all rooms, and closes this menu.
    fn go_to(&mut self, cx: &mut Cx, index: usize) {
        match index.checked_sub(1).map(|index| self.spaces.get(index)) {
            None => cx.action(NavigationBarAction::GoToHome),
            Some(Some(ListedSpace { space_name_id, is_invited: true, .. })) => {
                cx.widget_action(self.widget_uid(), SpacesBarAction::InvitedSpaceClicked { space_name_id: space_name_id.clone() });
            }
            Some(Some(ListedSpace { space_name_id, .. })) => {
                cx.action(NavigationBarAction::GoToSpace { space_name_id: space_name_id.clone() });
                enqueue_spaces_list_update(SpacesListUpdate::ScrollToSpace(space_name_id.room_id().clone()));
            }
            Some(None) => {}
        }
        self.close(cx);
    }

    fn close(&mut self, cx: &mut Cx) {
        self.visible = false;
        self.spaces.clear();
        self.hovered_index = None;
        self.cancel_scope = None;
        cx.revert_key_focus();
        cx.unblock_scrolling();
        cx.action(ContextMenuClosed);
        cx.clear_all_hovers();
        self.redraw(cx);
    }
}

impl SpaceSwitcherRef {
    pub fn is_currently_shown(&self) -> bool {
        self.borrow().is_some_and(|inner| inner.visible)
    }

    /// Closes this menu if it's shown.
    pub fn close(&self, cx: &mut Cx) {
        let Some(mut inner) = self.borrow_mut() else { return };
        if inner.visible {
            inner.close(cx);
        }
    }
}

/// Shows the app's space switcher for the given action.
pub fn show_space_switcher(cx: &mut Cx, ui: &WidgetRef, action: &ShowSpaceSwitcherAction) {
    ui.callout_tooltip(cx, ids!(app_tooltip)).hide(cx);
    if let Some(mut switcher) = ui.space_switcher(cx, ids!(space_switcher)).borrow_mut() {
        switcher.show(cx, action.title_button_view.clone());
    }
}
