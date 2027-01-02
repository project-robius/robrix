//! The pieces shared by lists of a room's messages, e.g., its pinned messages or its threads.
//!
//! Each list shows its messages in a [`MessageListRow`], and keeps a [`MessageListState`].

use std::{borrow::Cow, sync::Arc};

use makepad_widgets::{turtle::RowAlign, *};
use matrix_sdk::ruma::{MilliSecondsSinceUnixEpoch, OwnedRoomId, RoomId, UserId};
use matrix_sdk_ui::timeline::{Profile, TimelineDetails, TimelineItemContent};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::{
    event_preview::{UNSUPPORTED_MESSAGE_PREVIEW, text_preview_of_timeline_item},
    home::rooms_list::RoomsListRef,
    profile::user_profile_cache::UserProfilesUpdated,
    room::pane_dock::FRAME_PADDING,
    settings::media_preview_config::RoomMediaRules,
    shared::{avatar::AvatarWidgetRefExt, hover_highlight::handle_hover_hit_with_test, html_or_plaintext::{HtmlOrPlaintextRef, HtmlOrPlaintextWidgetRefExt}},
    sliding_sync::{MatrixRequest, RoomDataKind, TimelineEndpointsRecreated, TimelineKind, submit_async_request},
    utils::{self, RoomNameId},
};

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    mod.widgets.MessageListTimestamp = Label {
        width: Fit, height: Fit
        padding: 0
        draw_text +: { color: (TIMESTAMP_TEXT_COLOR), text_style: TIMESTAMP_TEXT_STYLE { font_size: 7.5 } }
    }

    // A message: its sender's avatar and name, when it was sent, and a preview of it that's cut off after three lines,
    // or after more if the list has room for them (see `MessageListState::fit_rows()`).
    // A list can add more beneath the message, e.g., a thread's latest reply.
    mod.widgets.MessageListRow = #(MessageListRow::register_widget(vm)) {
        ..mod.widgets.RoundedView
        width: Fill, height: Fit
        flow: Down
        padding: Inset{top: #(ROW_PADDING), right: #(ROW_PADDING), bottom: 8, left: #(ROW_PADDING)}
        // Tapping a row shouldn't take key focus away from a text input.
        grab_key_focus: false
        show_bg: true
        draw_bg +: { color: (COLOR_TRANSPARENT), border_radius: 5.0 }

        // Between this row and the one above it, which the first row doesn't have.
        // It's at the row's top edge, with as much space below it as above it.
        divider := mod.widgets.PaneItemDivider {
            margin: Inset{top: #(-ROW_PADDING), bottom: #(ROW_PADDING - 0.5)}
        }
        message := View {
            width: Fill, height: Fit
            flow: Right, spacing: #(ROW_SPACING)
            avatar_column := View {
                width: Fit, height: Fit
                margin: Inset{top: 2}
                flow: Down, spacing: 6
                avatar := Avatar {
                    width: #(AVATAR_SIZE), height: #(AVATAR_SIZE)
                    text_view +: { text +: { draw_text +: { text_style: TITLE_TEXT { font_size: 12.5 } } } }
                }
                // An optional button that's as wide as the avatar above it, e.g., to unpin the message.
                button_view := View {
                    visible: false
                    width: Fit, height: Fit
                }
            }
            info := View {
                width: Fill, height: Fit
                margin: Inset{top: 2}
                flow: Down
                title_row := View {
                    width: Fill, height: Fit
                    flow: Right, spacing: #(TITLE_SPACING)
                    sender := Label {
                        width: Fill, height: Fit
                        padding: 0
                        max_lines: 1, text_overflow: Ellipsis
                        draw_text +: { color: (COLOR_TEXT), text_style: USERNAME_TEXT_STYLE {} }
                    }
                    timestamp := mod.widgets.MessageListTimestamp { padding: Inset{top: 1} }
                }
                preview := mod.widgets.MessagePreview {
                    margin: Inset{top: 2.5}
                    latest_message +: {
                        // Sized like the timeline's messages.
                        html_view +: { html +: {
                            font_size: (MESSAGE_FONT_SIZE)
                            // Paragraphs are about half a line apart, which is less than messages are.
                            paragraph_margin: Inset{ top: 0.9, bottom: 0.9 }
                            text_style_normal +: { font_size: (MESSAGE_FONT_SIZE), line_spacing: (MESSAGE_TEXT_LINE_SPACING) }
                            text_style_italic +: { font_size: (MESSAGE_FONT_SIZE), line_spacing: (MESSAGE_TEXT_LINE_SPACING) }
                            text_style_bold +: { font_size: (MESSAGE_FONT_SIZE), line_spacing: (MESSAGE_TEXT_LINE_SPACING) }
                            text_style_bold_italic +: { font_size: (MESSAGE_FONT_SIZE), line_spacing: (MESSAGE_TEXT_LINE_SPACING) }
                            text_style_fixed +: { font_size: (MESSAGE_FONT_SIZE), line_spacing: (MESSAGE_TEXT_LINE_SPACING) }
                        } }
                    }
                }
                // Shown instead of the timestamp above when that would cut off the sender's name, or if the list is narrow.
                bottom_timestamp := mod.widgets.MessageListTimestamp {
                    visible: false
                    margin: Inset{top: 2}
                }
            }
        }

        animator: Animator {
            bg_hover: {
                default: @off
                off: AnimatorState{
                    redraw: true
                    from: {all: Snap}
                    apply: { draw_bg: { color: (COLOR_TRANSPARENT) } }
                }
                on: AnimatorState{
                    redraw: true
                    from: {all: Snap}
                    apply: { draw_bg: { color: (COLOR_LIST_ITEM_BG_HOVER) } }
                }
            }
        }
    }

    // How many messages a list has, shown above them.
    mod.widgets.MessageListCountLabel = Label {
        width: Fill, height: Fit
        margin: Inset{right: #(FRAME_PADDING)}
        padding: Inset{left: 3, right: 3}
        max_lines: 1, text_overflow: Ellipsis
        draw_text +: { color: (COLOR_TEXT_SUBTLE), text_style: REGULAR_TEXT {font_size: 8.5}, shrink_to_fit: true }
        text: ""
    }

    mod.widgets.MessageListPortalList = PortalList {
        width: Fill, height: Fill
        flow: Down
        // The list has the right padding instead of the pane, so its scroll bar sits at the pane's edge.
        padding: Inset{right: #(FRAME_PADDING)}
        scroll_bar: ListScrollBar {}
        auto_tail: false
        keep_invisible: false
        emit_scroll_actions: false
    }
}

/// The layout of a row, which it uses to tell whether its sender's name fits beside its timestamp,
/// and its text beside the avatar.
const ROW_PADDING: f64 = 6.0;
pub const ROW_SPACING: f64 = 9.0;
pub const AVATAR_SIZE: f64 = 30.0;
const TITLE_SPACING: f64 = 3.0;
/// The least room for text beside a row's avatar, which is enough for about ten letters per line.
const MIN_TEXT_WIDTH: f64 = 60.0;

/// How many lines of its message a row shows at most, unless its list has room for more.
const PREVIEW_LINES: usize = 3;
/// As many more lines as a message needs. No list is tall enough for this many.
const ALL_LINES: usize = 1000;

/// No row is less tall than this.
const MIN_ROW_HEIGHT: f64 = AVATAR_SIZE + ROW_PADDING * 2.0;

/// How often (in seconds) to refresh the relative timestamps of a list's rows,
/// which change at most once per minute, e.g., "Just now" to "1 min ago".
const TIMESTAMP_REFRESH_INTERVAL: f64 = 60.0;

/// Widget actions emitted by a [`MessageListRow`].
#[derive(Clone, Debug, Default)]
pub enum MessageListRowAction {
    Clicked,
    #[default]
    None,
}

/// A row in a list of messages, which handles clicks and hovers on the whole row
/// before its children, so that a click on a link in its preview still counts as a click on the row.
#[derive(Script, ScriptHook, Widget, Animator)]
pub struct MessageListRow {
    #[source] source: ScriptObjectRef,
    #[deref] view: View,
    #[apply_default] animator: Animator,
    /// When the message was sent, which is shown relative to now.
    #[rust] timestamp: Option<MilliSecondsSinceUnixEpoch>,
    /// The widths of the sender's name and the timestamp on one line.
    #[rust] sender_width: f64,
    #[rust] timestamp_width: f64,
    /// Whether the timestamp is shown beneath the preview, as it'd cut off the sender's name beside it.
    #[rust] is_timestamp_below: bool,
    /// The texts that show more of their message when the list has room for that.
    #[rust] texts: Vec<RowText>,
    /// How many lines our texts have in total in addition to their usual ones.
    #[rust] num_extra_lines: usize,
}

/// A text in a [`MessageListRow`] that shows a message, or as much of it as there's room for.
struct RowText {
    view: HtmlOrPlaintextRef,
    /// The whole message as written.
    html: String,
    should_show_media: bool,
    /// How many lines it has at most, unless there's room for more.
    num_usual_lines: usize,
}

impl Widget for MessageListRow {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        if self.animator_handle_event(cx, event).must_redraw() {
            self.redraw(cx);
        }
        let area = self.view.area();
        let claim_before = event.pointer_claimed_area();
        // Presses on the row's button are left for it to handle.
        let button_rect = utils::is_interactive_hit_event(event)
            .then(|| self.button_view())
            .filter(|button_view| button_view.visible())
            .map_or_else(Rect::default, |button_view| button_view.area().rect(cx));
        let (hit, _) = handle_hover_hit_with_test(self, cx, event, area, claim_before, false, |abs, rect, inset|
            Inset::rect_contains_with_inset(abs, rect, inset) && !button_rect.contains(abs)
        );
        match hit {
            Hit::FingerHoverIn(_) => cx.set_cursor(MouseCursor::Hand),
            Hit::FingerUp(fe) if fe.is_over && fe.is_primary_hit() && fe.was_tap() => {
                cx.widget_action(self.widget_uid(), MessageListRowAction::Clicked);
            }
            _ => {}
        }
        self.view.handle_event(cx, event, scope);
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        let text_width = cx.peek_walk_turtle(walk).size.x - ROW_PADDING * 2.0 - AVATAR_SIZE - ROW_SPACING;
        let is_narrow = text_width < MIN_TEXT_WIDTH;
        // We move the timestamp to beneath the message preview if it wouldn't fit
        // on one line after the sender's full name.
        let is_timestamp_below = is_narrow || self.sender_width + TITLE_SPACING + self.timestamp_width > text_width;
        if is_timestamp_below != self.is_timestamp_below {
            self.is_timestamp_below = is_timestamp_below;
            self.view.child_by_path(ids!(title_row.timestamp)).set_visible(cx, !is_timestamp_below);
            self.view.child_by_path(ids!(bottom_timestamp)).set_visible(cx, is_timestamp_below);
        }
        if is_narrow {
            self.draw_narrow(cx, scope, walk)
        } else {
            self.view.draw_walk(cx, scope, walk)
        }
    }
}

impl MessageListRow {
    fn button_view(&self) -> WidgetRef {
        self.view.child(id!(message)).child(id!(avatar_column)).child(id!(button_view))
    }

    /// Shows the given HTML of a message in the text at `path`, on up to `num_usual_lines` lines
    /// or on more if our list has room for them.
    fn add_text(&mut self, cx: &mut Cx, path: &[LiveId], mut html: String, should_show_media: bool, num_usual_lines: usize) {
        // A preview lacks the start tag of a message's first paragraph, which would then run into what follows it.
        if html.find("</p>").is_some_and(|end| !html[..end].contains("<p>") && !html[..end].contains("<p ")) {
            html.insert_str(0, "<p>");
        }
        let view = self.view.child_by_path(path).as_html_or_plaintext();
        self.texts.push(RowText { view, html, should_show_media, num_usual_lines });
        self.show_texts(cx);
    }

    fn show_texts(&self, cx: &mut Cx) {
        let num_texts = self.texts.len();
        for (index, text) in self.texts.iter().enumerate() {
            let html = if self.num_extra_lines > 0 {
                Cow::Borrowed(text.html.as_str())
            } else {
                // Line breaks become spaces, so that those few lines hold as much text as they can.
                utils::replace_linebreaks_separators(&text.html, true)
            };
            text.view.show_message_html(cx, html.trim_start(), text.should_show_media);
            // The texts take turns to get one of the extra lines each.
            text.view.set_max_lines(cx, text.num_usual_lines + (self.num_extra_lines + num_texts - 1 - index) / num_texts);
        }
    }

    fn set_num_extra_lines(&mut self, cx: &mut Cx, num_extra_lines: usize) {
        if self.num_extra_lines != num_extra_lines {
            self.num_extra_lines = num_extra_lines;
            self.show_texts(cx);
        }
    }

    /// Finds out how we fit in a list of the given width if our texts have that many extra lines.
    fn measure(&mut self, cx: &mut Cx2d, scope: &mut Scope, width: f64, num_extra_lines: usize) -> FittedRow {
        self.set_num_extra_lines(cx, num_extra_lines);
        let height = cx.measure(dvec2(width, f64::NAN), |cx| {
            self.draw_all(cx, scope);
            self.area().rect(cx).size.y
        });
        let next_num_extra_lines = if self.texts.iter().any(|text| text.view.is_cut_off(cx)) {
            Some(num_extra_lines + 1)
        } else {
            // A message that's completely visible without its line breaks only gets those if it stays that way.
            (num_extra_lines == 0).then_some(ALL_LINES)
        };
        FittedRow { num_extra_lines, height, next_num_extra_lines }
    }

    /// Draws our view for a narrow list, with the preview beneath the avatar instead of beside it.
    fn draw_narrow(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        let message = self.view.view(cx, ids!(message));
        let info = self.view.view(cx, ids!(message.info));
        let mut flow = Flow::Right { row_align: RowAlign::Top, wrap: true };
        let move_preview = |from: &ViewRef, to: &ViewRef, index: usize, new_index: usize| {
            let (Some(mut from), Some(mut to)) = (from.borrow_mut(), to.borrow_mut()) else { return };
            let preview = from.children.remove(index);
            to.children.insert(new_index, preview);
        };
        let swap_flow = |flow: &mut Flow| if let Some(mut message) = message.borrow_mut() {
            std::mem::swap(&mut message.layout.flow, flow);
        };
        // Our template is for how we're usually drawn, so we only change our layout until we've been drawn.
        swap_flow(&mut flow);
        move_preview(&info, &message, 1, 2);
        let step = self.view.draw_walk(cx, scope, walk);
        move_preview(&message, &info, 2, 1);
        swap_flow(&mut flow);
        step
    }

    /// Updates the timestamp showing how long ago the message was sent.
    fn refresh_timestamp(&mut self, cx: &mut Cx) {
        let text = self.timestamp.and_then(utils::relative_format);
        let text = text.as_deref().unwrap_or("");
        let label = self.view.child_by_path(ids!(title_row.timestamp)).as_label();
        label.set_text(cx, text);
        self.timestamp_width = label.borrow().map_or(0.0, |label| utils::unwrapped_text_width(cx, &label.draw_text, text));
        self.view.child_by_path(ids!(bottom_timestamp)).set_text(cx, text);
        self.redraw(cx);
    }
}

impl MessageListRowRef {
    /// Returns the view beneath the row's avatar that can hold a button.
    pub fn button_view(&self) -> WidgetRef {
        self.borrow().map_or_else(WidgetRef::empty, |inner| inner.button_view())
    }

    /// See [`MessageListRow::add_text()`].
    pub fn add_text(&self, cx: &mut Cx, path: &[LiveId], html: String, should_show_media: bool, num_usual_lines: usize) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.add_text(cx, path, html, should_show_media, num_usual_lines);
        }
    }
}

/// A message to show in a [`MessageListRow`].
pub struct RowMessage<'a> {
    pub sender: &'a UserId,
    pub sender_profile: &'a TimelineDetails<Profile>,
    pub timestamp: MilliSecondsSinceUnixEpoch,
    /// The message's content, or `None` if it couldn't be parsed.
    pub content: Option<&'a TimelineItemContent>,
}

/// The state of a list of messages that is saved/restored.
#[derive(Default)]
pub struct SavedMessageList {
    first_id_and_scroll: (usize, f64),
    pub(super) subscription: Option<RoomDataSubscription>,
}

/// A widget's subscription to some of its room's data, which auto-unsubscribes when dropped.
pub(super) struct RoomDataSubscription {
    room_id: OwnedRoomId,
    kind: RoomDataKind,
    id: WidgetUid,
}

impl RoomDataSubscription {
    fn new(room_id: OwnedRoomId, kind: RoomDataKind) -> Self {
        // Each subscription needs its own ID; a saved subscription can outlive the widget itself.
        let subscription = Self { room_id, kind, id: WidgetUid::new() };
        subscription.set_subscribed(true);
        subscription
    }

    pub(super) fn room_id(&self) -> &OwnedRoomId {
        &self.room_id
    }

    /// Subscribes to the given room's data, or asks the worker to post it again if already subscribed.
    pub(super) fn subscribe(subscription: &mut Option<Self>, room_id: &OwnedRoomId, kind: RoomDataKind) {
        match subscription {
            Some(subscription) if subscription.room_id == *room_id => subscription.set_subscribed(true),
            _ => *subscription = Some(Self::new(room_id.clone(), kind)),
        }
    }

    /// Subscribes to or unsubscribes from the room's data.
    ///
    /// Subscribing again is harmless, and makes the worker post the data again.
    fn set_subscribed(&self, subscribe: bool) {
        submit_async_request(MatrixRequest::SubscribeToRoomData {
            room_id: self.room_id.clone(),
            kind: self.kind,
            subscriber: self.id,
            subscribe,
        });
    }
}

impl Drop for RoomDataSubscription {
    fn drop(&mut self) {
        self.set_subscribed(false);
    }
}

/// The state that each list of a room's messages keeps about its room, its subscription, and its rows.
///
/// The list subscribes to its room's messages itself, so it can be docked within a RoomScreen or popped out.
pub struct MessageListState {
    /// The kind of room data that this message list is showing and subscribing to.
    kind: RoomDataKind,
    room_name_id: Option<RoomNameId>,
    subscription: Option<RoomDataSubscription>,
    /// The room's main timeline, which avatars use to look up senders' room profiles.
    main_timeline_kind: Option<TimelineKind>,
    /// The scroll position to restore once enough messages have arrived to reach it.
    pending_scroll: Option<(usize, f64)>,
    /// Whether we've scrolled the list to the `pending_scroll` yet.
    ///
    /// If we can't reach it until we load more messages, the list will wait
    /// at its last row until we get more messages loaded.
    has_scrolled_to_pending: bool,
    /// The indices of the rows whose message is set.
    rows_with_content: FxHashSet<usize>,
    /// The indices of the rows that are completely populated, including their sender's profile.
    populated_rows: FxHashSet<usize>,
    /// Whether all rows were fully drawn, i.e., no senders' profiles are still being fetched.
    is_fully_drawn: bool,
    /// The rules for showing the images in our room's messages, as of when our rows were last drawn.
    pub(super) media_rules: RoomMediaRules,
    /// Whether our rows show the images in others' messages.
    is_showing_others_media: bool,
    /// How our rows share the list's height, or `None` if that has to be worked out again.
    fit: Option<RowsFit>,
    /// How our rows fit in a list as wide as `fit`'s, by their index and their number of extra lines.
    measured_rows: FxHashMap<(usize, usize), FittedRow>,
    /// Triggers every [`TIMESTAMP_REFRESH_INTERVAL`] to keep relative timestamps correct.
    timestamp_refresh_timer: Timer,
}

/// How the rows of a list share its height, see [`MessageListState::fit_rows()`].
struct RowsFit {
    list_size: DVec2,
    /// What each row got, or nothing if they don't all fit.
    rows: Vec<FittedRow>,
    /// Whether this was worked out in the current draw.
    is_new: bool,
    /// Whether a row changed since, so that this has to be worked out again in the next draw.
    is_outdated: bool,
}

/// How a row fits in its list.
#[derive(Clone, Copy, Default)]
struct FittedRow {
    /// How many lines its texts have in total in addition to their usual ones.
    num_extra_lines: usize,
    height: f64,
    /// How many of those it needs to show more, or `None` if it already shows everything with its line breaks.
    next_num_extra_lines: Option<usize>,
}

impl MessageListState {
    pub fn new(kind: RoomDataKind) -> Self {
        Self {
            kind,
            room_name_id: None,
            subscription: None,
            main_timeline_kind: None,
            pending_scroll: None,
            has_scrolled_to_pending: false,
            rows_with_content: FxHashSet::default(),
            populated_rows: FxHashSet::default(),
            is_fully_drawn: true,
            media_rules: RoomMediaRules::default(),
            is_showing_others_media: false,
            fit: None,
            measured_rows: FxHashMap::default(),
            timestamp_refresh_timer: Timer::empty(),
        }
    }

    pub fn room_name_id(&self) -> Option<&RoomNameId> {
        self.room_name_id.as_ref()
    }

    pub fn is_showing_room(&self, room_id: &RoomId) -> bool {
        self.room_name_id.as_ref().is_some_and(|r| r.room_id() == room_id)
    }

    /// Subscribes to our room's messages, or asks the worker to post them again if already subscribed.
    pub fn subscribe(&mut self) {
        let Some(room_name_id) = self.room_name_id.as_ref() else { return };
        RoomDataSubscription::subscribe(&mut self.subscription, room_name_id.room_id(), self.kind);
    }

    /// Shows the messages of the given room, which must be reset first if it's a different room.
    ///
    /// Call this again with the same room whenever its name changes.
    pub fn set_room(&mut self, room_name_id: &RoomNameId) {
        self.main_timeline_kind = Some(TimelineKind::MainRoom { room_id: room_name_id.room_id().clone() });
        self.room_name_id = Some(room_name_id.clone());
        // Also re-subscribe so we get the latest datat feed.
        self.subscribe();
    }

    /// Unsubscribes from the room and resets the widget to its clean default state.
    pub fn reset(&mut self, cx: &mut Cx, list: &PortalListRef) {
        cx.stop_timer(self.timestamp_refresh_timer);
        *self = Self::new(self.kind);
        list.set_first_id_and_scroll(0, 0.0);
    }

    /// Refreshes the rows' relative timestamps once a minute, e.g., from "Just now" to "1 min ago",
    /// and subscribes again when the worker rebuilds the room's state, e.g., after a sync that skipped some events.
    ///
    /// Returns whether the list must be redrawn.
    pub fn handle_event(&mut self, cx: &mut Cx, event: &Event, list: &PortalListRef) -> bool {
        if self.timestamp_refresh_timer.is_event(event).is_some() {
            // Only the rows drawn last time need this, as they don't set their timestamps again when redrawn.
            if let Some(list) = list.borrow() {
                for item in list.items().values() {
                    if let Some(mut row) = item.widget.as_message_list_row().borrow_mut() {
                        row.refresh_timestamp(cx);
                    }
                }
            }
            self.timestamp_refresh_timer = cx.start_timeout(TIMESTAMP_REFRESH_INTERVAL);
        }
        let Event::Actions(actions) = event else { return false };
        let mut must_redraw = false;
        for action in actions {
            if let Some(TimelineEndpointsRecreated { room_id }) = action.downcast_ref()
                && self.is_showing_room(room_id)
            {
                self.subscribe();
            } else if !self.is_fully_drawn && action.downcast_ref::<UserProfilesUpdated>().is_some() {
                must_redraw = true;
            }
        }
        must_redraw
    }

    /// Call this whenever the worker posts a new list of messages, so the rows whose message changed
    /// (or all rows, if `old` is `None`) get populated again when they're next drawn.
    ///
    /// This also scrolls the list to any pending restored position once enough messages have loaded
    /// to reach it (or all of them have, if `is_complete`).
    pub fn handle_new_messages<T>(
        &mut self,
        cx: &mut Cx,
        list: &PortalListRef,
        old: Option<&Vec<Arc<T>>>,
        new: &[Arc<T>],
        is_complete: bool,
    ) {
        let is_row_unchanged = |index: &usize| {
            old.and_then(|old| old.get(*index)).zip(new.get(*index)).is_some_and(|(old, new)| Arc::ptr_eq(old, new))
        };
        self.rows_with_content.retain(is_row_unchanged);
        self.populated_rows.retain(is_row_unchanged);
        self.forget_fit();
        if new.is_empty() {
            cx.stop_timer(self.timestamp_refresh_timer);
            self.timestamp_refresh_timer = Timer::empty();
        } else if self.timestamp_refresh_timer.is_empty() {
            self.timestamp_refresh_timer = cx.start_timeout(TIMESTAMP_REFRESH_INTERVAL);
        }
        let Some((first_id, scroll)) = self.pending_scroll else { return };
        // While the restored position is beyond the loaded messages, the list sits at its last row,
        // so the user scrolling up from there means they don't want the position anymore.
        if self.has_scrolled_to_pending && !list.is_at_end() {
            self.pending_scroll = None;
            return;
        }
        list.set_first_id_and_scroll(first_id, scroll);
        self.has_scrolled_to_pending = true;
        if first_id < new.len() || is_complete {
            self.pending_scroll = None;
        }
    }

    /// Sets how many rows the given list has, right before we draw them.
    pub fn prepare_list_for_draw(&mut self, cx: &mut Cx, list: &mut PortalList, count: usize) {
        self.is_fully_drawn = true;
        self.media_rules = self.room_name_id.as_ref()
            .and_then(|r| cx.get_global::<RoomsListRef>().get_room_media_rules(r.room_id()))
            .unwrap_or_default();
        let should_show_others_media = self.media_rules.should_show_others_media(cx);
        if self.is_showing_others_media != should_show_others_media {
            self.is_showing_others_media = should_show_others_media;
            // This makes us set the content of every row again, which shows or hides the images in it.
            self.rows_with_content.clear();
            self.populated_rows.clear();
            self.forget_fit();
        }
        list.set_item_range(cx, 0, count);
        // The list can shrink past its top row, e.g., when a restored position is beyond the messages loaded so far.
        // Its last row is then shown, which asks for more messages if there are any.
        if count > 0 && list.first_id() >= count {
            list.set_first_id_and_scroll(count - 1, 0.0);
        }
    }

    fn forget_fit(&mut self) {
        self.fit = None;
        self.measured_rows.clear();
    }

    /// Returns whether all `count` rows must be passed to [`Self::fit_rows()`] before we draw them in the current turtle.
    pub fn must_fit_rows(&mut self, cx: &mut Cx2d, count: usize) -> bool {
        let list_size = cx.turtle().inner_rect().size;
        if let Some(fit) = &mut self.fit {
            fit.is_new = false;
            if fit.list_size == list_size && !fit.is_outdated { return false }
            if fit.list_size.x != list_size.x || fit.is_outdated {
                self.measured_rows.clear();
            }
        }
        self.fit = Some(RowsFit { list_size, rows: Vec::new(), is_new: true, is_outdated: false });
        count as f64 * MIN_ROW_HEIGHT <= list_size.y
    }

    /// Splits the list's height equally between the given rows, which must be all of its rows,
    /// so that they show as much of their messages as they can. Does nothing if they don't all fit in the list.
    ///
    /// What a row doesn't need of its share goes to the others. The `num_loading` rows that are yet to come
    /// get a share too, so the given rows only ever get taller once those arrive.
    pub fn fit_rows(&mut self, cx: &mut Cx2d, scope: &mut Scope, rows: &[WidgetRef], num_loading: usize) {
        let Some(fit) = &mut self.fit else { return };
        let mut measure = |index: usize, num_extra_lines: usize| {
            *self.measured_rows.entry((index, num_extra_lines)).or_insert_with(|| {
                rows[index].borrow_mut::<MessageListRow>()
                    .map_or_else(FittedRow::default, |mut row| row.measure(cx, scope, fit.list_size.x, num_extra_lines))
            })
        };
        let mut fitted_rows: Vec<_> = (0..rows.len()).map(|index| measure(index, 0)).collect();
        let mut unused_height = fit.list_size.y - fitted_rows.iter().map(|row| row.height).sum::<f64>();
        if unused_height < num_loading as f64 * MIN_ROW_HEIGHT {
            // The rows out of view aren't drawn now, and the last one we measured would still react to the mouse
            // in the place where we measured it, unless we measure something else there.
            cx.measure(DVec2::default(), |_| {});
            return;
        }

        // We always pick the row that stays the smallest with more lines, which keeps the rows equally tall.
        let mut taller_rows: Vec<_> = fitted_rows.iter().enumerate()
            .map(|(index, row)| row.next_num_extra_lines.map(|num_extra_lines| measure(index, num_extra_lines)))
            .collect();
        // Each step adds a line or so, which means there are always fewer of them than the list's height.
        for _ in 0..fit.list_size.y as usize {
            let Some((index, taller_row)) = taller_rows.iter().enumerate()
                .filter_map(|(index, row)| Some((index, (*row)?)))
                .min_by(|(_, a), (_, b)| a.height.total_cmp(&b.height))
            else { break };
            let added_height = taller_row.height - fitted_rows[index].height;
            if added_height + num_loading as f64 * taller_row.height.max(MIN_ROW_HEIGHT) <= unused_height {
                unused_height -= added_height;
                fitted_rows[index] = taller_row;
                taller_rows[index] = taller_row.next_num_extra_lines.map(|num_extra_lines| measure(index, num_extra_lines));
            } else {
                taller_rows[index] = None;
            }
        }
        fit.rows = fitted_rows;
    }

    /// Draws the given row with as much of its message as [`Self::fit_rows()`] found room for.
    pub fn draw_row(&mut self, cx: &mut Cx2d, scope: &mut Scope, index: usize, row: &WidgetRef) {
        let fitted = self.fit.as_ref().and_then(|fit| fit.rows.get(index)).copied();
        if let Some(mut row) = row.borrow_mut::<MessageListRow>() {
            row.set_num_extra_lines(cx, fitted.map_or(0, |fitted| fitted.num_extra_lines));
        }
        row.draw_all(cx, scope);
        if let Some(fitted) = fitted && let Some(fit) = &mut self.fit {
            // Something in a row can change its size later on, like an image that arrives.
            fit.is_outdated |= !fit.is_new && (row.area().rect(cx).size.y - fitted.height).abs() > 1.0;
            if fit.is_outdated {
                cx.redraw_area_in_draw(row.area());
            }
        }
    }

    /// Marks the given row as waiting on a sender's profile, so we populate it again once that profile arrives.
    pub fn mark_row_as_waiting_on_profile(&mut self, index: usize) {
        self.populated_rows.remove(&index);
        self.is_fully_drawn = false;
    }

    /// Gets or creates the row at `index` of the given list, and shows the given message in it if the row is new
    /// or its message changed. Also returns whether the message was just set, so the caller can set the rest of the row.
    pub fn populate_message_row(
        &mut self,
        cx: &mut Cx,
        list: &mut PortalList,
        index: usize,
        template: LiveId,
        message: RowMessage,
    ) -> (WidgetRef, bool) {
        let (row, existed) = list.item_with_existed(cx, index, template);
        if !existed {
            self.rows_with_content.remove(&index);
            self.populated_rows.remove(&index);
            row.child(id!(divider)).set_visible(cx, index > 0);
        }
        // Like the timeline, only set a row's content when it's new or has changed.
        if self.populated_rows.contains(&index) { return (row, false) }
        let Some(main_timeline_kind) = self.main_timeline_kind.as_ref() else { return (row, false) };
        let (username, is_profile_drawn) = row.avatar(cx, ids!(avatar)).set_avatar_and_get_username(
            cx,
            main_timeline_kind,
            message.sender,
            Some(message.sender_profile),
            None,
            false,
        );
        if is_profile_drawn {
            self.populated_rows.insert(index);
        } else {
            self.is_fully_drawn = false;
        }
        // The preview may include the sender's name, so we set it again once their profile is known.
        if !self.rows_with_content.insert(index) && !is_profile_drawn { return (row, false) }

        let row_ref = row.as_message_list_row();
        let Some(mut inner) = row_ref.borrow_mut() else { return (row, false) };
        let label = inner.view.child_by_path(ids!(sender)).as_label();
        label.set_text(cx, &username);
        inner.sender_width = label.borrow().map_or(0.0, |label| utils::unwrapped_text_width(cx, &label.draw_text, &username));
        let preview = message.content.map_or_else(
            || String::from(UNSUPPORTED_MESSAGE_PREVIEW),
            |content| text_preview_of_timeline_item(content, message.sender, &username).format_under_username(&username, true),
        );
        // This row has to be measured again, and if it was already there, the rows have to share the list's height again.
        self.measured_rows.retain(|(row_index, _), _| *row_index != index);
        if let Some(fit) = self.fit.as_mut().filter(|fit| !fit.rows.is_empty()) {
            fit.is_outdated = true;
        }
        let should_show_media = self.media_rules.should_show_media_from(cx, message.sender);
        inner.texts.clear();
        inner.add_text(cx, ids!(preview.latest_message), preview, should_show_media, PREVIEW_LINES);
        inner.timestamp = Some(message.timestamp);
        inner.refresh_timestamp(cx);
        (row, true)
    }

    pub fn save_state(&mut self, list: &PortalListRef) -> SavedMessageList {
        SavedMessageList {
            first_id_and_scroll: self.pending_scroll.unwrap_or((list.first_id(), list.scroll_position())),
            subscription: self.subscription.take(),
        }
    }

    /// Restores the given room's messages and data subscription from the given saved state.
    pub fn restore_state(&mut self, room_name_id: &RoomNameId, saved: SavedMessageList) {
        self.pending_scroll = Some(saved.first_id_and_scroll);
        self.has_scrolled_to_pending = false;
        self.subscription = saved.subscription;
        self.set_room(room_name_id);
    }
}
