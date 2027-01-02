//! A popup that lists everyone who has seen a timeline event, along with when they saw it.
//!
//! It's shown beside an event's read receipts (an `AvatarRow`) when the user clicks/taps them.
//! Like a context menu, it dims the rest of the app and closes upon any tap outside of it.
//! Clicking a user's row shows their profile in the room screen that the read receipts are in.

use indexmap::IndexMap;
use makepad_widgets::*;
use matrix_sdk::ruma::{MilliSecondsSinceUnixEpoch, OwnedUserId, events::receipt::Receipt};

use crate::{
    profile::{
        user_profile::{ShowUserProfileAction, UserProfile, UserProfileAndRoomId},
        user_profile_cache::{UserProfilesUpdated, get_user_display_name_for_room},
    },
    shared::{
        avatar::{AvatarState, AvatarWidgetRefExt},
        context_menu::{is_context_menu_cancelled, is_tap_outside},
        list_rows::{LIST_ROW_HEIGHT, handle_row_actions},
        styles::set_view_bg_color,
    },
    sliding_sync::TimelineKind,
    utils::{self, distinct_user_labels},
};

/// The widest that the popup gets.
const MAX_WIDTH: f64 = 280.0;
/// The height of the header that says how many people have seen the event.
const HEADER_HEIGHT: f64 = 40.0;
/// The space above and below the list of users.
const LIST_PADDING: f64 = 6.0;
/// The most rows that are shown at once; the rest scroll.
/// The half row shows that there's more to scroll to.
const MAX_VISIBLE_ROWS: f64 = 6.5;
/// How far the popup stays away from the edges of the window.
const EDGE_GAP: f64 = 8.0;
/// The space between the popup and the read receipts that it's for.
const ANCHOR_GAP: f64 = 4.0;

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    mod.widgets.ReadReceiptsPopup = set_type_default() do #(ReadReceiptsPopup::register_widget(vm)) {
        ..mod.widgets.ContextMenuBackdrop
        color: (COLOR_TRANSPARENT)
        color_hover: (COLOR_FLOATING_ITEM_BG_HOVER)

        // Placed and sized when it's shown, in `ReadReceiptsPopup::show()`.
        main_content := mod.widgets.FloatingPopupContent {
            header_view := RoundedView {
                width: Fill, height: #(HEADER_HEIGHT)
                flow: Right
                align: Align{y: 0.5}
                padding: Inset{left: 14, right: 14}
                max_side_padding: "4.4vw"
                show_bg: true
                draw_bg +: {
                    color: (COLOR_ROBRIX_PURPLE)
                    border_radius: 5.0
                }
                header_label := Label {
                    width: Fill, height: Fit, max_lines: 1, text_overflow: Ellipsis, padding: 0
                    draw_text +: {
                        color: (COLOR_TEXT_ON_ACCENT)
                        text_style: theme.font_bold {font_size: 11.5, line_spacing: 1.0}
                        shrink_to_fit: true
                    }
                }
            }

            list := PortalList {
                width: Fill, height: Fill
                flow: Down
                padding: Inset{top: #(LIST_PADDING), bottom: #(LIST_PADDING), left: #(LIST_PADDING), right: #(LIST_PADDING)}
                scroll_bar: ScrollBar { bar_size: 6.5, draw_bg +: { size: 4.0 } }
                emit_scroll_actions: false
                row := mod.widgets.AvatarListRow {}
            }
        }
    }
}

/// An action that asks the app to show its [`ReadReceiptsPopup`] beside the given read receipts.
#[derive(Debug)]
pub struct ShowReadReceiptsAction {
    /// The RoomScreen whose timeline shows these read receipts,
    /// which shows the profile of any user clicked in the popup.
    pub room_screen_widget_uid: WidgetUid,
    pub timeline_kind: TimelineKind,
    /// The window-absolute rect of the read receipts that were clicked.
    pub anchor: Rect,
    pub read_receipts: IndexMap<OwnedUserId, Receipt>,
}

/// A user who has seen the event, shown in one row of the popup.
struct ReceiptEntry {
    user_id: OwnedUserId,
    /// When they saw the event, if their read receipt says so.
    timestamp: Option<MilliSecondsSinceUnixEpoch>,
    /// Their name, which also has their user ID if someone else in this list has the same name.
    label: String,
    /// Whether this entry's row shows its current label and avatar.
    is_populated: bool,
}

#[derive(Script, Widget)]
pub struct ReadReceiptsPopup {
    #[source] source: ScriptObjectRef,
    #[deref] view: View,
    #[live] color: Vec4f,
    #[live] color_hover: Vec4f,

    /// The RoomScreen whose read receipts we're showing.
    #[rust] room_screen_widget_uid: Option<WidgetUid>,
    #[rust] timeline_kind: Option<TimelineKind>,
    /// Everyone who has seen the event, most recent first.
    #[rust] entries: Vec<ReceiptEntry>,
    #[rust] hovered_index: Option<usize>,
    /// Held while this popup is shown, so it receives Escape/Back cancel events.
    #[rust] cancel_scope: Option<CancelScope>,
    /// The click that opened this popup. If it was a double-click, its second click shouldn't do anything in here.
    #[rust] opening_click: OpeningClick,
}

impl ScriptHook for ReadReceiptsPopup {
    fn on_after_reload(&mut self, _vm: &mut ScriptVm) {
        // A reload resets the rows to their template, so we populate every row again.
        for entry in &mut self.entries {
            entry.is_populated = false;
        }
    }
}

impl Widget for ReadReceiptsPopup {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        if !self.visible {
            // A list that was still scrolling when this popup closed has to stop scrolling,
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
        let close_popup = is_context_menu_cancelled(cx, event, self.cancel_scope.as_ref())
            || is_tap_outside(cx, &hit, self.view(cx, ids!(main_content)).area())
            // A reapply resets this popup's size, and a resized window may no longer fit the popup where it was.
            || matches!(event, Event::ScriptReapply)
            || matches!(event, Event::Actions(actions) if actions.iter().any(|action|
                matches!(action.as_widget_action().cast(), WindowAction::WindowGeomChange(_))
            ));
        if close_popup {
            self.close(cx);
            return;
        }

        let Event::Actions(actions) = event else { return };
        // Names and avatars that were still being fetched may have arrived.
        if actions.iter().any(|action| action.downcast_ref::<UserProfilesUpdated>()
            .is_some_and(|update| self.entries.iter().any(|entry| update.user_ids.contains(&entry.user_id)))
        ) {
            self.update_labels(cx);
            self.redraw(cx);
        }

        let list = self.view.portal_list(cx, ids!(list));
        let (clicked_index, hover_changed) = handle_row_actions(
            cx,
            list.items_with_actions(actions),
            list.was_scrolling(),
            actions,
            &mut self.hovered_index,
        );
        if hover_changed {
            self.redraw(cx);
        }
        if let Some(index) = clicked_index {
            self.show_user_profile(cx, index);
        }
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        if self.entries.is_empty() {
            self.visible = false;
        }
        while let Some(widget) = self.view.draw_walk(cx, scope, walk).step() {
            let portal_list = widget.as_portal_list();
            let Some(mut list) = portal_list.borrow_mut() else { continue };
            list.set_item_range(cx, 0, self.entries.len());
            while let Some(index) = list.next_visible_item(cx) {
                let Some(entry) = self.entries.get_mut(index) else { continue };
                let (row, existed) = list.item_with_existed(cx, index, id!(row));
                if !existed || !entry.is_populated {
                    row.child_by_path(ids!(info.title)).set_text(cx, &entry.label);
                    let timestamp = entry.timestamp.and_then(utils::relative_format);
                    let subtitle = row.child_by_path(ids!(info.subtitle));
                    subtitle.set_text(cx, timestamp.as_deref().unwrap_or_default());
                    subtitle.set_visible(cx, timestamp.is_some());
                    if let Some(timeline_kind) = self.timeline_kind.as_ref() {
                        // The row handles clicks, so the avatar itself isn't clickable.
                        row.avatar(cx, ids!(avatar)).set_avatar_and_get_username(cx, timeline_kind, &entry.user_id, None, None, false);
                    }
                    entry.is_populated = true;
                }
                let color = if self.hovered_index == Some(index) { self.color_hover } else { self.color };
                set_view_bg_color(cx, &row.as_view(), color);
                row.draw_all(cx, scope);
            }
        }
        if self.visible {
            let main_content_area = self.view(cx, ids!(main_content)).area();
            cx.block_scrolling_except_within(main_content_area);
        }
        DrawStep::done()
    }
}

impl ReadReceiptsPopup {
    /// Shows this popup beside the read receipts in the given `action`, within the given `container_rect`.
    fn show(&mut self, cx: &mut Cx, action: &ShowReadReceiptsAction, container_rect: Rect) {
        if action.read_receipts.is_empty() {
            return;
        }
        // The most recent receipts come last, and the most recently seen go first in our list.
        let mut entries: Vec<ReceiptEntry> = action.read_receipts.iter().rev()
            .map(|(user_id, receipt)| ReceiptEntry {
                user_id: user_id.clone(),
                timestamp: receipt.ts,
                label: String::new(),
                is_populated: false,
            })
            .collect();
        entries.sort_by_key(|entry| std::cmp::Reverse(entry.timestamp));
        let num_people = entries.len();
        self.entries = entries;
        self.room_screen_widget_uid = Some(action.room_screen_widget_uid);
        self.timeline_kind = Some(action.timeline_kind.clone());
        self.hovered_index = None;
        self.update_labels(cx);
        let header = if num_people == 1 { String::from("Seen by 1 person") } else { format!("Seen by {num_people} people") };
        self.view.label(cx, ids!(header_label)).set_text(cx, &header);

        let rect = popup_rect(cx, container_rect, action.anchor, num_people);
        if let Some(mut main_content) = self.view(cx, ids!(main_content)).borrow_mut() {
            main_content.walk.margin = Inset {
                left: rect.pos.x - container_rect.pos.x,
                top: rect.pos.y - container_rect.pos.y,
                right: 0.0,
                bottom: 0.0,
            };
            main_content.walk.width = Size::Fixed(rect.size.x);
            main_content.walk.height = Size::Fixed(rect.size.y);
        }
        // If every row fits, the list doesn't need to scroll nor bounce.
        let can_scroll = rect.size.y < popup_height(num_people as f64);
        let list = self.view.portal_list(cx, ids!(list));
        if let Some(mut list) = list.borrow_mut() {
            list.bounce_at_start = can_scroll;
            list.bounce_at_end = can_scroll;
        }
        list.set_first_id_and_scroll(0, 0.0);

        self.visible = true;
        self.cancel_scope = Some(self.begin_cancel_scope(cx));
        self.opening_click = OpeningClick::new(cx);
        cx.set_key_focus(self.view.area());
        self.redraw(cx);
    }

    /// Updates each entry's label from the names we know, without fetching any.
    ///
    /// Each row fetches the profile of its user when it's drawn,
    /// and we get here again once that profile arrives.
    fn update_labels(&mut self, cx: &mut Cx) {
        let room_id = self.timeline_kind.as_ref().map(|kind| kind.room_id().clone());
        let names: Vec<Option<String>> = self.entries.iter()
            .map(|entry| get_user_display_name_for_room(cx, entry.user_id.clone(), room_id.as_ref(), false).into_option())
            .collect();
        let people: Vec<(&str, Option<&str>)> = self.entries.iter().zip(&names)
            .map(|(entry, name)| (entry.user_id.as_str(), name.as_deref()))
            .collect();
        let labels = distinct_user_labels(&people);
        for (entry, label) in self.entries.iter_mut().zip(labels) {
            entry.label = label;
            // Their avatar may have changed too, so we set it again as well.
            entry.is_populated = false;
        }
    }

    /// Closes this popup and shows the profile of the user at the given `index`
    /// in the room screen that this popup was shown for.
    fn show_user_profile(&mut self, cx: &mut Cx, index: usize) {
        let Some(user_id) = self.entries.get(index).map(|entry| entry.user_id.clone()) else { return };
        let room_screen_widget_uid = self.room_screen_widget_uid;
        let room_id = self.timeline_kind.as_ref().map(|kind| kind.room_id().clone());
        self.close(cx);
        let (Some(room_screen_widget_uid), Some(room_id)) = (room_screen_widget_uid, room_id) else { return };
        // The user profile pane fills in their name and avatar itself.
        cx.widget_action(
            room_screen_widget_uid,
            ShowUserProfileAction::ShowUserProfile(UserProfileAndRoomId {
                user_profile: UserProfile { user_id, username: None, avatar_state: AvatarState::Unknown },
                room_id,
            }),
        );
    }

    fn close(&mut self, cx: &mut Cx) {
        self.visible = false;
        self.entries.clear();
        self.room_screen_widget_uid = None;
        self.timeline_kind = None;
        self.hovered_index = None;
        self.cancel_scope = None;
        cx.revert_key_focus();
        cx.unblock_scrolling();
        cx.clear_all_hovers();
        self.redraw(cx);
    }
}

/// Returns the height of a popup that shows the given number of rows.
fn popup_height(num_rows: f64) -> f64 {
    HEADER_HEIGHT + num_rows * LIST_ROW_HEIGHT + 2.0 * LIST_PADDING
}

/// Returns where the popup for `num_people` goes, beside the given `anchor` and within the given `container_rect`.
///
/// It goes above the anchor if it fits there, else below it if it fits there,
/// else on whichever side has more room, where it gets shorter to fit.
/// It lines up with the anchor's side that's nearer to the container's horizontal middle.
fn popup_rect(cx: &Cx, container_rect: Rect, anchor: Rect, num_people: usize) -> Rect {
    let insets = cx.display_context.safe_area_insets;
    let left = container_rect.pos.x + insets.left + EDGE_GAP;
    let right = container_rect.pos.x + container_rect.size.x - insets.right - EDGE_GAP;
    // The soft keyboard can pan the container up past the top of the window.
    let top = container_rect.pos.y.max(0.0) + insets.top + EDGE_GAP;
    let bottom = container_rect.pos.y + container_rect.size.y - insets.bottom - EDGE_GAP;

    let width = MAX_WIDTH.min(right - left).max(0.0);
    let full_height = popup_height((num_people as f64).min(MAX_VISIBLE_ROWS));
    let anchor_bottom = anchor.pos.y + anchor.size.y;
    let space_above = (anchor.pos.y - ANCHOR_GAP) - top;
    let space_below = bottom - (anchor_bottom + ANCHOR_GAP);
    let is_above = space_above >= full_height || (space_below < full_height && space_above >= space_below);
    let space = if is_above { space_above } else { space_below };
    // It always has room for at least one row, even if that covers the anchor.
    let height = full_height.min(space.max(popup_height(1.0))).min(bottom - top).max(0.0);
    let y = if is_above { anchor.pos.y - ANCHOR_GAP - height } else { anchor_bottom + ANCHOR_GAP };
    let x = if anchor.center().x > container_rect.center().x { anchor.pos.x + anchor.size.x - width } else { anchor.pos.x };
    Rect {
        pos: dvec2(
            x.clamp(left, (right - width).max(left)),
            y.clamp(top, (bottom - height).max(top)),
        ),
        size: dvec2(width, height),
    }
}

impl ReadReceiptsPopupRef {
    pub fn is_currently_shown(&self) -> bool {
        self.borrow().is_some_and(|inner| inner.visible)
    }

    /// Closes this popup if it's shown.
    pub fn close(&self, cx: &mut Cx) {
        let Some(mut inner) = self.borrow_mut() else { return };
        if inner.visible {
            inner.close(cx);
        }
    }
}

/// Shows the app's read receipts popup for the given action.
pub fn show_read_receipts_popup(cx: &mut Cx, ui: &WidgetRef, action: &ShowReadReceiptsAction) {
    ui.callout_tooltip(cx, ids!(app_tooltip)).hide(cx);
    let container_rect = ui.view(cx, ids!(overlay_container)).area().rect(cx);
    if let Some(mut popup) = ui.read_receipts_popup(cx, ids!(read_receipts_popup)).borrow_mut() {
        popup.show(cx, action, container_rect);
    }
}
