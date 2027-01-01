use crate::home::room_screen::RoomScreenTooltipActions;
use crate::profile::user_profile_cache::get_user_display_name_for_room;
use crate::settings::app_preferences::{AppPreferencesGlobal, MaxTextLineWidth};
use crate::shared::avatar::{AvatarRef, AvatarWidgetRefExt, draw_stacked_avatars, get_stacked_avatars_size};
use crate::sliding_sync::TimelineKind;
use crate::utils::{self, distinct_user_labels, human_readable_list};
use indexmap::IndexMap;
use makepad_widgets::*;
use crate::{LivePtr, widget_ref_from_live_ptr};
use matrix_sdk::ruma::{events::receipt::Receipt, OwnedUserId, OwnedRoomId};
use matrix_sdk_ui::timeline::EventTimelineItem;

use std::cmp;


/// The maximum number of items to display in the read receipts AvatarRow
/// and its accompanying tooltip.
pub const MAX_VISIBLE_AVATARS_IN_READ_RECEIPT: usize = 3;

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*


    mod.widgets.AvatarRow = #(AvatarRow::register_widget(vm)) {
        align: Align{y: 0.5},
        avatar_template: Avatar {
            width: 15.0,
            height: 15.0,
            text_view +: {
                text +: {
                    draw_text +: {
                        text_style: theme.font_regular { font_size: 6.0 }
                    }
                }
            }
        }
        margin: Inset{top: 5, right: 0},
        width: Fit,
        height: Fit,
        draw_text +: {
            color: (COLOR_TEXT_BODY),
            text_style: TITLE_TEXT { font_size: 10}
            ink_centered: true
        }
        plus_walk: Walk{width: Fit, height: Fit, margin: Inset{left: 3}}
    }
}

/// Actions emitted by an [`AvatarRow`].
#[derive(Clone, Debug, Default)]
pub enum AvatarRowAction {
    /// The row was clicked/tapped, to show everyone who has seen its event.
    Clicked {
        /// The window-absolute rect of the row.
        widget_rect: Rect,
        read_receipts: IndexMap<OwnedUserId, Receipt>,
    },
    #[default]
    None,
}

/// The widget that displays a list of read receipts.
#[derive(Script, WidgetRef, WidgetSet, WidgetRegister)]
pub struct AvatarRow {
    /// Draws the "+N" for everyone who doesn't get an avatar.
    #[live]
    draw_text: DrawText,
    #[deref]
    deref: View,
    #[walk]
    walk: Walk,
    /// The template for the avatars
    #[live]
    avatar_template: Option<LivePtr>,
    #[layout]
    layout: Layout,
    #[live]
    plus_walk: Walk,
    /// A vector containing its avatarRef, its drawn status and username
    ///
    /// Storing the drawn status helps prevent unnecessary set avatar in the draw_walk function
    #[rust]
    buttons: Vec<(AvatarRef, bool)>,
    /// The "+N", which is empty if everyone gets an avatar.
    #[rust]
    plus_text: String,
    /// The area of the widget
    #[rust]
    area: Area,
    /// The read receipts for this row, keyed by user id.
    #[rust]
    read_receipts: Option<indexmap::IndexMap<matrix_sdk::ruma::OwnedUserId, Receipt>>,
    /// The timeline these read receipts belong to.
    #[rust]
    timeline_kind: Option<TimelineKind>,
    /// The width of the "+N" text.
    #[rust]
    plus_width: f64,
    #[rust]
    plus_line_height: f64,
    /// The one-line width of the text beside this row, which is infinite if it has line breaks.
    /// It's `None` in rows without such text, like a message's, which thus don't wrap their "+N" by themselves.
    #[rust]
    text_beside_width: Option<f64>,
    /// The distance between the baselines of the lines of text beside this row.
    #[rust]
    text_beside_line_spacing: f64,
}

impl ScriptHook for AvatarRow {
    fn on_after_reload(&mut self, _vm: &mut ScriptVm) {
        // A reload never reaches the avatars we built from the template,
        // so we forget the receipts to make the next `set_avatar_row()` rebuild them.
        self.read_receipts = None;
    }
}

impl WidgetNode for AvatarRow {
    fn widget_uid(&self) -> WidgetUid { self.deref.widget_uid() }
    fn walk(&mut self, _cx: &mut Cx) -> Walk { self.walk }
    fn area(&self) -> Area { self.area }
    fn redraw(&mut self, cx: &mut Cx) {
        self.draw_text.redraw(cx);
        self.area.redraw(cx);
    }
    fn layer_areas(&self) -> Vec<(&'static str, Area)> { vec![("draw_text", self.draw_text.area())] }
    fn visible(&self) -> bool { self.deref.visible() }
    fn set_visible(&mut self, cx: &mut Cx, visible: bool) { self.deref.set_visible(cx, visible) }
    fn set_scroll_pos(&mut self, cx: &mut Cx, v: Vec2d) { self.deref.set_scroll_pos(cx, v) }

    /// Visits the view's children plus the avatars.
    ///
    /// The avatars come from a template, so the view doesn't know about them.
    /// Listing them here lets Makepad's widget tree track them and drop them when needed.
    fn children(&self, visit: &mut dyn FnMut(LiveId, WidgetRef)) {
        self.deref.children(visit);
        for (i, (avatar, _)) in self.buttons.iter().enumerate() {
            visit(live_id_num!(avatar, i as u64), WidgetRef::clone(avatar));
        }
    }
    fn skip_widget_tree_search(&self) -> bool { true }
    fn cancel_children_impl(&self, visit: &mut dyn FnMut(LiveId, WidgetRef)) -> bool {
        self.visible() && self.deref.visit_cancel(visit)
    }
    fn find_widgets_from_point(&self, cx: &Cx, point: DVec2, found: &mut dyn FnMut(&WidgetRef)) {
        self.deref.find_widgets_from_point(cx, point, found)
    }
    fn selection_text_len(&self) -> usize { self.deref.selection_text_len() }
    fn selection_point_to_char_index(&self, cx: &Cx, abs: DVec2) -> Option<usize> { self.deref.selection_point_to_char_index(cx, abs) }
    fn selection_set(&mut self, anchor: usize, cursor: usize) { self.deref.selection_set(anchor, cursor) }
    fn selection_clear(&mut self) { self.deref.selection_clear() }
    fn selection_select_all(&mut self) { self.deref.selection_select_all() }
    fn selection_get_text_for_range(&self, start: usize, end: usize) -> String { self.deref.selection_get_text_for_range(start, end) }
    fn selection_get_full_text(&self) -> String { self.deref.selection_get_full_text() }
}

impl Widget for AvatarRow {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        // The avatars come from a template, so nothing else passes events to them;
        // we forward actions to them directly, since they need those for async image loads.
        if let Event::Actions(_) = event {
            for (avatar_ref, _) in self.buttons.iter() {
                avatar_ref.handle_event(cx, event, scope);
            }
        }

        let Some(read_receipts) = &self.read_receipts else {
            return;
        };
        if read_receipts.is_empty() {
            return;
        }
        let uid: WidgetUid = self.widget_uid();
        let widget_rect = self.area.rect(cx);

        let should_hover_in = match event.hits(cx, self.area) {
            Hit::FingerHoverIn(_) => {
                cx.set_cursor(MouseCursor::Hand);
                true
            }
            Hit::FingerLongPress(_) => {
                utils::long_press_feedback(cx);
                true
            }
            // A click/tap shows everyone who has seen the event.
            Hit::FingerUp(fue) if fue.is_over && fue.is_primary_hit() && fue.was_tap() => {
                cx.widget_action(uid, AvatarRowAction::Clicked {
                    widget_rect,
                    read_receipts: read_receipts.clone(),
                });
                false
            }
            Hit::FingerUp(fue) if fue.is_over && fue.is_primary_hit() => true,
            Hit::FingerHoverOut(_) => {
                cx.widget_action(uid,  RoomScreenTooltipActions::HoverOut);
                false
            }
            _ => false,
        };
        if should_hover_in {
            if let Some(read_receipts) = &self.read_receipts {
                cx.widget_action(
                    uid, 
                    RoomScreenTooltipActions::HoverInReadReceipt {
                        widget_rect,
                        read_receipts: read_receipts.clone(),
                    },
                );
            }
        }
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        if !cx.global::<AppPreferencesGlobal>().0.show_read_receipts {
            self.area = Area::Empty;
            return DrawStep::done();
        }
        if self.read_receipts.as_ref().is_none_or(|r| r.is_empty()) {
            // If we drew nothing, clear the widget's area
            self.area = Area::Empty;
            return DrawStep::done();
        }
        // Keep retrying the avatars whose users' profiles are still being fetched.
        self.update_undrawn_avatars(cx);
        // The text beside us is a Fill that gets drawn after us, so it gets whatever width we leave.
        let width_left = cx.turtle().unused_inner_width() - cx.turtle_next_walk_offset().x - walk.margin.width();
        cx.begin_turtle(walk, Layout::default());
        draw_stacked_avatars(cx, scope, self.buttons.iter().map(|(avatar_ref, _)| avatar_ref));
        if !self.plus_text.is_empty() {
            let mut plus_walk = self.plus_walk;
            // We center the "+N" on our avatars without making their line any taller.
            let avatars_height = cx.turtle().used_height();
            plus_walk.margin.top = (avatars_height - self.plus_line_height) / 2.0;
            plus_walk.margin.bottom = plus_walk.margin.top;
            // If the text beside us would wrap anyway, the "+N" wraps under our avatars to give it more room.
            let avatars_width = cx.turtle().used_width();
            let width_for_text = width_left - avatars_width - self.plus_walk.margin.width() - self.plus_width;
            let max_text_width = MaxTextLineWidth::current(cx);
            if self.text_beside_width.is_some_and(|width| width.min(max_text_width) > width_for_text) {
                cx.turtle_new_line();
                // Centered under our avatars.
                plus_walk.margin.left = ((avatars_width - self.plus_width) / 2.0).max(0.0);
                // It moves down by one line of the text beside us, so it lines up with that text's next line.
                plus_walk.margin.top += self.text_beside_line_spacing - avatars_height;
            }
            self.draw_text.draw_walk(cx, plus_walk, Align::default(), &self.plus_text);
        }
        cx.end_turtle_with_area(&mut self.area);
        DrawStep::done()
    }
}
impl AvatarRow {
    /// Sets the avatar row with the given receipts map.
    ///
    /// If the length of the receipts map changes, the number of avatar buttons is updated.
    /// Each avatar button is then updated with the correct username and drawn status by calling
    /// `set_avatar_and_get_username` on it.
    /// Finally, the `read_receipts` field is updated to contain a clone of the given receipts map.
    ///
    /// This function is called by the `RoomScreen` widget when it needs to update the read receipts list.
    pub fn set_avatar_row(
        &mut self,
        cx: &mut Cx,
        timeline_kind: &TimelineKind,
        receipts_map: &IndexMap<OwnedUserId, Receipt>,
    ) {
        // Rebuild the list of avatars if anything visible changes.
        let receipts_changed = self.read_receipts.as_ref().is_none_or(|existing| {
            existing.len() != receipts_map.len() ||
                !existing.keys().rev().take(MAX_VISIBLE_AVATARS_IN_READ_RECEIPT).eq(
                    receipts_map.keys().rev().take(MAX_VISIBLE_AVATARS_IN_READ_RECEIPT)
                )
        });
        if receipts_changed {
            self.buttons.clear();
            for _ in 0..cmp::min(MAX_VISIBLE_AVATARS_IN_READ_RECEIPT, receipts_map.len()) {
                self.buttons.push((
                    widget_ref_from_live_ptr(cx, self.avatar_template).as_avatar(),
                    false,
                ));
            }
            self.plus_text.clear();
            if receipts_map.len() > MAX_VISIBLE_AVATARS_IN_READ_RECEIPT {
                self.plus_text = format!("+{}", receipts_map.len() - MAX_VISIBLE_AVATARS_IN_READ_RECEIPT);
                self.plus_width = utils::unwrapped_text_width(cx, &self.draw_text, &self.plus_text);
                self.plus_line_height = utils::text_line_height(cx, &self.draw_text);
            }
            self.read_receipts = Some(receipts_map.clone());
            // Tell the widget tree to pick up the list of new avatars
            cx.widget_tree_mark_dirty(self.widget_uid());
        }
        self.timeline_kind = Some(timeline_kind.clone());
        self.update_undrawn_avatars(cx);
    }

    /// Returns how big this row is with its "+N" beside its avatars, or `None` if it shows nothing.
    fn get_one_line_size(&self, cx: &mut Cx) -> Option<DVec2> {
        if !cx.global::<AppPreferencesGlobal>().0.show_read_receipts || self.read_receipts.as_ref().is_none_or(|r| r.is_empty()) {
            return None;
        }
        let mut size = get_stacked_avatars_size(cx, self.buttons.iter().map(|(avatar_ref, _)| avatar_ref));
        if !self.plus_text.is_empty() {
            size.x += self.plus_walk.margin.width() + self.plus_width;
        }
        Some(size)
    }

    /// Draws this row with its "+N" centered beneath its avatars instead of beside them,
    /// at the walk that `get_walk` returns for the size of both.
    fn draw_with_plus_beneath(&mut self, cx: &mut Cx2d, scope: &mut Scope, get_walk: impl FnOnce(DVec2) -> Walk) {
        // Keep retrying the avatars whose users' profiles are still being fetched.
        self.update_undrawn_avatars(cx);
        let mut size = get_stacked_avatars_size(cx, self.buttons.iter().map(|(avatar_ref, _)| avatar_ref));
        if !self.plus_text.is_empty() {
            size = dvec2(size.x.max(self.plus_width), size.y + self.plus_line_height);
        }
        cx.begin_turtle(
            Walk { width: Size::Fixed(size.x), height: Size::Fixed(size.y), ..get_walk(size) },
            Layout { flow: Flow::Down, align: Align { x: 0.5, y: 0.0 }, ..Layout::default() },
        );
        cx.begin_turtle(Walk::fit(), Layout::default());
        draw_stacked_avatars(cx, scope, self.buttons.iter().map(|(avatar_ref, _)| avatar_ref));
        cx.end_turtle();
        if !self.plus_text.is_empty() {
            self.draw_text.draw_walk(cx, Walk::fit(), Align::default(), &self.plus_text);
        }
        cx.end_turtle_with_area(&mut self.area);
    }

    /// Populates avatars that haven't been drawn.
    ///
    /// An avatar stays marked un-drawn while its user's profile is being fetched
    /// (showing a text placeholder), so this gets retried on each draw.
    fn update_undrawn_avatars(&mut self, cx: &mut Cx) {
        let Some(read_receipts) = self.read_receipts.as_ref() else { return };
        let Some(timeline_kind) = self.timeline_kind.as_ref() else { return };
        for ((avatar_ref, drawn), (user_id, _)) in
            self.buttons.iter_mut().zip(read_receipts.iter().rev())
        {
            if !*drawn {
                let (_, drawn_status) = avatar_ref.set_avatar_and_get_username(
                    cx,
                    timeline_kind,
                    user_id,
                    None,
                    None,
                    true,
                );
                *drawn = drawn_status;
            }
        }
    }
}
impl AvatarRowRef {
    /// Handles hover in action
    pub fn hover_in(&self, actions: &Actions) -> RoomScreenTooltipActions {
        if let Some(item) = actions.find_widget_action(self.widget_uid()) {
            item.cast()
        } else {
            RoomScreenTooltipActions::None
        }
    }
    /// Returns true if the action is a hover out
    pub fn hover_out(&self, actions: &Actions) -> bool {
        if let Some(item) = actions.find_widget_action(self.widget_uid()) {
            matches!(item.cast(), RoomScreenTooltipActions::HoverOut)
        } else {
            false
        }
    }
    /// Returns the rect and read receipts of this row if it was just clicked/tapped.
    pub fn clicked(&self, actions: &Actions) -> Option<(Rect, IndexMap<OwnedUserId, Receipt>)> {
        actions.filter_widget_actions(self.widget_uid()).find_map(|action| match action.cast() {
            AvatarRowAction::Clicked { widget_rect, read_receipts } => Some((widget_rect, read_receipts)),
            AvatarRowAction::None => None,
        })
    }
    /// See [`AvatarRow::set_avatar_row()`].
    pub fn set_avatar_row(
        &mut self,
        cx: &mut Cx,
        timeline_kind: &TimelineKind,
        receipts_map: &IndexMap<OwnedUserId, Receipt>,
    ) {
        if let Some(ref mut inner) = self.borrow_mut() {
            inner.set_avatar_row(cx, timeline_kind, receipts_map);
        }
    }

    /// See [`AvatarRow::get_one_line_size()`].
    pub fn get_one_line_size(&self, cx: &mut Cx) -> Option<DVec2> {
        self.borrow()?.get_one_line_size(cx)
    }

    /// See [`AvatarRow::draw_with_plus_beneath()`].
    pub fn draw_with_plus_beneath(&self, cx: &mut Cx2d, scope: &mut Scope, get_walk: impl FnOnce(DVec2) -> Walk) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.draw_with_plus_beneath(cx, scope, get_walk);
        }
    }

    /// Tells this row about the text the given label shows beside it.
    ///
    /// If that text would wrap, this row's "+N" wraps under its avatars to give the text more room.
    pub fn set_text_beside(&self, cx: &mut Cx, label: &LabelRef, text: &str) {
        let Some(mut inner) = self.borrow_mut() else { return };
        let Some(label) = label.borrow() else { return };
        let laidout = label.draw_text.layout(cx, 0.0, 0.0, None, false, Align::default(), text);
        let font_scale = label.draw_text.font_scale as f64;
        inner.text_beside_width = Some(if laidout.rows.len() > 1 {
            f64::INFINITY
        } else {
            laidout.size_in_lpxs.width as f64 * font_scale
        });
        let first_row = &laidout.rows[0];
        inner.text_beside_line_spacing = first_row.line_spacing_in_lpxs(first_row) as f64 * font_scale;
    }
}

/// Populate the read receipts avatar row in a message item
///
/// Given a reference to item widget (typically a MessageEventMarker), a Cx2d, a
/// room ID, and an EventTimelineItem, this will populate the avatar
/// row of the item with the read receipts of the event.
///
pub fn populate_read_receipts(
    item: &WidgetRef,
    cx: &mut Cx,
    timeline_kind: &TimelineKind,
    event_tl_item: &EventTimelineItem,
) {
    item.avatar_row(cx, ids!(avatar_row)).set_avatar_row(
        cx,
        timeline_kind,
        event_tl_item.read_receipts(),
    );
}

/// Populate the tooltip text for a read receipts avatar row.
///
/// Given a Cx2d, an IndexMap of read receipts, and a room ID, this
/// will populate the tooltip text for the read receipts avatar row.
///
/// The tooltip will contain up to the first `MAX_VISIBLE_AVATARS_IN_READ_RECEIPT` displayable names of the users
/// who have seen this event. If there are more than `MAX_VISIBLE_AVATARS_IN_READ_RECEIPT` users, the tooltip
/// will contain the string "and N others".
pub fn populate_tooltip(
    cx: &mut Cx,
    read_receipts: IndexMap<OwnedUserId, Receipt>,
    room_id: &OwnedRoomId,
) -> String {
    format!(
        "Seen by {}:\n{}",
        read_receipts.len(),
        tooltip_list_of_users(cx, read_receipts.keys().rev(), room_id),
    )
}

/// Returns a string list of the given users for display in a tooltip.
pub fn tooltip_list_of_users<'a>(
    cx: &mut Cx,
    user_ids: impl ExactSizeIterator<Item = &'a OwnedUserId>,
    room_id: &OwnedRoomId,
) -> String {
    let count = user_ids.len();
    let ids_and_names: Vec<(&OwnedUserId, Option<String>)> = user_ids
        .take(MAX_VISIBLE_AVATARS_IN_READ_RECEIPT)
        .map(|user_id| (
            user_id,
            get_user_display_name_for_room(cx, user_id.clone(), Some(room_id), true).into_option(),
        ))
        .collect();
    let people: Vec<(&str, Option<&str>)> = ids_and_names.iter()
        .map(|(user_id, name)| (user_id.as_str(), name.as_deref()))
        .collect();
    let mut labels = distinct_user_labels(&people);
    // Everyone else just gets counted.
    labels.resize(count, String::new());
    human_readable_list(&labels, MAX_VISIBLE_AVATARS_IN_READ_RECEIPT)
}
