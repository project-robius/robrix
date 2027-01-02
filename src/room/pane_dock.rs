//! A dock around a room's timeline (or a space's lobby) that shows that room's panes, e.g., its member list.
//!
//! Each pane is docked to one of the four edges around the timeline,
//! can be resized via the grab handles on its inner border and between it and its edge's other panes,
//! moved to the next edge, popped out into its own tab or view, or closed.
//! A pane opened from the room info pane takes that pane's spot, and closing it or going back shows the room info pane again.
//! A dock's panes belong to its current timeline, and are saved and restored along with it.

use std::{cell::OnceCell, sync::Arc};

use makepad_widgets::{*, makepad_platform::event::DigitId};
use matrix_sdk::room::RoomMember;

use crate::{
    app::{AppStateAction, SelectedRoom},
    sliding_sync::{MatrixRequest, TimelineKind, submit_async_request},
    utils::{self, RoomNameId},
    LivePtr, widget_ref_from_live_ptr,
};
use super::{
    room_action_bar::RoomActionTooltip,
    pinned_messages_list::{PinnedMessagesListWidgetRefExt, SavedPinnedMessagesList},
    room_members_list::{LISTED_MEMBERSHIPS, MembersUpdate, RoomMembersListRef, RoomMembersListWidgetRefExt, SavedRoomMembersList, get_members_update},
    room_info::{RoomInfoViewAction, RoomInfoViewWidgetRefExt, SavedRoomInfoView},
    room_pane::{self, DEFAULT_EDGE_SIZE, PaneLayout, PaneSide, RoomPaneKind, RoomPanesPending},
    threads_list::{SavedThreadsList, ThreadsListWidgetRefExt},
};

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    // A small icon-only button in a pane's header.
    mod.widgets.RoomPaneHeaderButton = RobrixIconButton {
        width: #(HEADER_BUTTON_SIZE), height: #(HEADER_BUTTON_SIZE)
        padding: 0, spacing: 0, margin: 0
        align: Align{x: 0.5, y: 0.5}
        icon_walk: Walk{width: 16, height: 16, margin: 0}
        draw_icon.color: (COLOR_TEXT_MUTED)
        draw_bg +: {
            border_size: 0
            color: (COLOR_TRANSPARENT)
            color_hover: (COLOR_FLAT_ICON_BUTTON_BG_HOVER)
            color_down: (COLOR_FLAT_ICON_BUTTON_BG_DOWN)
        }
    }

    // A pane's icon and title, and the name of its room beneath the title.
    // The icon and title are as tall as a header button, so they line up with the top row of buttons.
    mod.widgets.RoomPaneTitle = View {
        width: Fill, height: Fit
        flow: Right
        spacing: #(HEADER_SPACING)
        pane_icon := Icon {
            height: #(HEADER_BUTTON_SIZE)
            align: Align{y: 0.5}
            icon_walk: Walk{width: 16, height: 16, margin: Inset{left: 2, right: 2}}
            draw_icon +: { color: (COLOR_TEXT) }
        }
        titles := View {
            width: Fill, height: Fit
            flow: Down
            // Its top padding is set by `set_pane_header()`, so that the title's first line
            // stays centered on the top row of buttons even when it wraps.
            title_line := View {
                width: Fill, height: Fit{min: FitBound.Abs(#(HEADER_BUTTON_SIZE))}
                pane_title := Label {
                    width: Fill, height: Fit
                    flow: Flow.Right{wrap: true}
                    max_lines: 3, text_overflow: Ellipsis
                    padding: 0, margin: 0
                    draw_text +: {
                        text_style: theme.font_bold {font_size: 11},
                        color: (COLOR_TEXT)
                    }
                }
            }
            // The name of the pane's room, which is only needed once the pane is popped out of it.
            pane_room := Label {
                width: Fill, height: Fit
                flow: Flow.Right{wrap: true}
                padding: 0, margin: 0
                draw_text +: {
                    text_style: REGULAR_TEXT {font_size: 8.5},
                    color: (MESSAGE_TEXT_COLOR)
                }
            }
        }
    }

    // The frame around a pane's content: a header bar with the pane's title and buttons.
    // Its edge draws the dividers around it, and its content spaces itself vertically.
    mod.widgets.RoomPaneFrame = SolidView {
        width: Fill, height: Fill
        flow: Down
        show_bg: true
        draw_bg +: { color: (COLOR_PRIMARY) }

        header := SolidView {
            width: Fill, height: Fit
            flow: Right
            spacing: #(HEADER_SPACING)
            padding: Inset{top: #(HEADER_PADDING), right: #(HEADER_PADDING), bottom: #(HEADER_PADDING), left: #(FRAME_PADDING)}
            show_bg: true
            draw_bg +: { color: (COLOR_BG_LAVENDER) }

            // This stays at the top when the buttons are stacked beside it.
            // A docked pane is shown within its room, so it doesn't show the room's name.
            title_row := mod.widgets.RoomPaneTitle {
                titles +: { pane_room +: { visible: false } }
            }

            // The close button stays in the top-right corner, and the other buttons
            // are placed around it by `layout_headers()`: leftwards, then below it.
            header_buttons := View {
                width: Fit, height: Fit
                flow: Overlay

                pane_edge_button := mod.widgets.RoomPaneHeaderButton {
                    draw_icon.svg: (ICON_PANE_TO_BOTTOM)
                }
                pane_pop_out_button := mod.widgets.RoomPaneHeaderButton {
                    margin: Inset{left: #(HEADER_BUTTON_STEP)}
                    draw_icon.svg: (ICON_EXTERNAL_LINK)
                }
                pane_close_button := mod.widgets.RoomPaneHeaderButton {
                    margin: Inset{left: #(2.0 * HEADER_BUTTON_STEP)}
                    icon_walk: Walk{width: 15, height: 15, margin: 0}
                    draw_icon.svg: (ICON_CLOSE)
                }
            }
        }

        content := View {
            width: Fill, height: Fill
            flow: Down
            padding: Inset{top: #(CONTENT_TOP_PADDING), right: 0, bottom: #(FRAME_PADDING), left: #(FRAME_PADDING)}
        }
    }

    // One edge of the dock. Its panes are owned by the RoomPaneDock and drawn here manually.
    mod.widgets.RoomPaneEdge = set_type_default() do #(RoomPaneEdge::register_widget(vm)) {
        ..mod.widgets.RoundedView
        width: Fit, height: Fit
        draw_bg +: { color: (COLOR_TRANSPARENT) }
        draw_handle +: {
            color: (COLOR_PANE_DIVIDER)
            color_dot: uniform((COLOR_PANE_GRAB_HANDLE_DOTS))
            // The grab handle: a soft capsule with dots that is quiet until you get near it.
            pixel: fn() {
                let sdf = Sdf2d.viewport(self.pos * self.rect_size)
                let w = self.rect_size.x
                let h = self.rect_size.y
                if h > w {
                    sdf.box(0.0, 0.0, w, h, w * 0.5)
                    sdf.fill(self.color)
                    let gap = w * 0.52
                    let cy = h * 0.5
                    sdf.circle(w * 0.5, cy - gap * 2.0, 1.15)
                    sdf.circle(w * 0.5, cy - gap, 1.15)
                    sdf.circle(w * 0.5, cy, 1.15)
                    sdf.circle(w * 0.5, cy + gap, 1.15)
                    sdf.circle(w * 0.5, cy + gap * 2.0, 1.15)
                    return sdf.fill(self.color_dot)
                }
                sdf.box(0.0, 0.0, w, h, h * 0.5)
                sdf.fill(self.color)
                let gap = h * 0.52
                let cx = w * 0.5
                sdf.circle(cx - gap * 2.0, h * 0.5, 1.15)
                sdf.circle(cx - gap, h * 0.5, 1.15)
                sdf.circle(cx, h * 0.5, 1.15)
                sdf.circle(cx + gap, h * 0.5, 1.15)
                sdf.circle(cx + gap * 2.0, h * 0.5, 1.15)
                return sdf.fill(self.color_dot)
            }
        }
        draw_grab +: { color: #00000001 }
        draw_divider +: {
            color: (COLOR_PANE_DIVIDER)
            // Rounded end caps, like a dock splitter's.
            pixel: fn() {
                let sdf = Sdf2d.viewport(self.pos * self.rect_size)
                sdf.box(0.0, 0.0, self.rect_size.x, self.rect_size.y, min(self.rect_size.x, self.rect_size.y) * 0.5)
                return sdf.fill(self.color)
            }
        }

        // Panes slide in and out from this edge's side of the dock.
        slide: 1.0
        swap_fraction: 1.0
        // Like a dock splitter, the dividers and grab handles turn purple when hovered or dragged.
        color_divider: (COLOR_PANE_DIVIDER)
        color_divider_hover: (COLOR_ROBRIX_PURPLE)
        hover: 0.0
        split_hover: 0.0
        animator: Animator {
            hover: {
                default: @off
                off: AnimatorState{
                    redraw: true
                    from: {all: Forward {duration: 0.1}}
                    apply: { hover: 0.0 }
                }
                on: AnimatorState{
                    redraw: true
                    from: {all: Snap}
                    apply: { hover: 1.0 }
                }
            }
            split_hover: {
                default: @off
                off: AnimatorState{
                    redraw: true
                    from: {all: Forward {duration: 0.1}}
                    apply: { split_hover: 0.0 }
                }
                on: AnimatorState{
                    redraw: true
                    from: {all: Snap}
                    apply: { split_hover: 1.0 }
                }
            }
            panel: {
                default: @hide
                show: AnimatorState{
                    redraw: true
                    from: {all: Forward {duration: 0.35}}
                    ease: Ease.ExpDecay {d1: 0.80, d2: 0.97}
                    apply: { slide: 0.0 }
                }
                hide: AnimatorState{
                    redraw: true
                    from: {all: Forward {duration: 0.35}}
                    ease: Ease.ExpDecay {d1: 0.80, d2: 0.97}
                    apply: { slide: 1.0 }
                }
            }
            swap: {
                default: @on
                off: AnimatorState{
                    redraw: true
                    from: {all: Snap}
                    apply: { swap_fraction: 0.0 }
                }
                on: AnimatorState{
                    redraw: true
                    from: {all: Forward {duration: 0.35}}
                    ease: Ease.ExpDecay {d1: 0.80, d2: 0.97}
                    apply: { swap_fraction: 1.0 }
                }
            }
        }
    }

    // Docked panes are real flow children around the center, so they reflow the timeline.
    mod.widgets.RoomPaneDock = set_type_default() do #(RoomPaneDock::register_widget(vm)) {
        ..mod.widgets.View
        width: Fill, height: Fill
        flow: Overlay

        body := View {
            width: Fill, height: Fill
            flow: Down
            edge_top := mod.widgets.RoomPaneEdge {}
            mid := View {
                width: Fill, height: Fill
                flow: Right
                edge_left := mod.widgets.RoomPaneEdge {}
                center := View { width: Fill, height: Fill, flow: Down }
                edge_right := mod.widgets.RoomPaneEdge {}
            }
            edge_bottom := mod.widgets.RoomPaneEdge {}
        }

        // The templates for each kind of pane.
        members_pane: mod.widgets.RoomPaneFrame {
            content +: { room_members := mod.widgets.RoomMembersList {} }
        }
        pinned_messages_pane: mod.widgets.RoomPaneFrame {
            content +: { pinned_messages := mod.widgets.PinnedMessagesList {} }
        }
        threads_pane: mod.widgets.RoomPaneFrame {
            content +: { threads := mod.widgets.ThreadsList {} }
        }
        room_info_pane: mod.widgets.RoomPaneFrame {
            content +: { room_info := mod.widgets.RoomInfoView {} }
        }

        // The edge button's icon for each side that it can move its pane to.
        edge_icon_top: (ICON_PANE_TO_TOP)
        edge_icon_bottom: (ICON_PANE_TO_BOTTOM)
        edge_icon_left: (ICON_PANE_TO_LEFT)
        edge_icon_right: (ICON_PANE_TO_RIGHT)
    }
}

/// The padding on either side of a pane's frame, and beneath its content.
pub(crate) const FRAME_PADDING: f64 = 10.0;
/// The space above a pane's content, which is a bit more for a tall pane on the left or right side.
const CONTENT_TOP_PADDING: f64 = 6.0;
const VERTICAL_CONTENT_TOP_PADDING: f64 = 12.0;
/// The spacing between the header's icon, titles, and buttons.
const HEADER_SPACING: f64 = 4.0;
/// The space above, below and to the right of the header's contents.
const HEADER_PADDING: f64 = 5.5;
const HEADER_BUTTON_SIZE: f64 = 28.0;
const HEADER_BUTTON_SPACING: f64 = 2.0;
/// The distance between the starts of adjacent header buttons.
const HEADER_BUTTON_STEP: f64 = HEADER_BUTTON_SIZE + HEADER_BUTTON_SPACING;
/// The header's buttons, starting from the close button in its top-right corner.
const HEADER_BUTTONS: [&[LiveId]; 3] = [
    ids!(pane_close_button),
    ids!(pane_pop_out_button),
    ids!(pane_edge_button),
];
/// The width of the header's icon, including its margins.
const HEADER_ICON_WIDTH: f64 = 20.0;
/// The narrowest a top or bottom pane can be while its header still fits its icon and one row of buttons.
const MIN_HEADER_WIDTH: f64 = FRAME_PADDING + HEADER_PADDING + HEADER_ICON_WIDTH + HEADER_SPACING * 2.0
    + HEADER_BUTTON_STEP * HEADER_BUTTONS.len() as f64 - HEADER_BUTTON_SPACING;
/// The dock always leaves at least this much space for the timeline in the center.
const MIN_CENTER_SIZE: f64 = 150.0;
/// A dock that's narrower than this has no room for both the timeline and a pane beside it,
/// so its panes open in their own tab or view instead.
pub const MIN_WIDTH_FOR_PANES: f64 = 2.0 * MIN_CENTER_SIZE;
/// The most of its room that an opening pane takes up, unless the user chose a size for panes.
const MAX_OPENING_SHARE: f64 = 0.5;

/// A timeline's room members: `None` until they're fetched, or the error if that failed.
type TimelineMembers = Option<Result<Arc<Vec<RoomMember>>, String>>;

/// Shows the given room's info in the content of the given pane (or popped-out pane screen).
pub fn populate_content(
    cx: &mut Cx,
    kind: &RoomPaneKind,
    frame: &WidgetRef,
    room_name_id: &RoomNameId,
    room_members: &TimelineMembers,
) {
    match kind {
        RoomPaneKind::Members => {
            let list = frame.child_by_path(ids!(content.room_members)).as_room_members_list();
            show_members(cx, &list, room_name_id, room_members);
        }
        RoomPaneKind::PinnedMessages => {
            frame.child_by_path(ids!(content.pinned_messages)).as_pinned_messages_list().set_room(cx, room_name_id);
        }
        RoomPaneKind::Threads => {
            frame.child_by_path(ids!(content.threads)).as_threads_list().set_room(cx, room_name_id);
        }
        RoomPaneKind::RoomInfo => {
            frame.child_by_path(ids!(content.room_info)).as_room_info_view().set_room(cx, room_name_id);
        }
    }
}

fn show_members(cx: &mut Cx, list: &RoomMembersListRef, room_name_id: &RoomNameId, room_members: &TimelineMembers) {
    match room_members {
        Some(Ok(members)) => list.set_members(cx, room_name_id, Some(members.clone())),
        Some(Err(error)) => {
            list.set_members(cx, room_name_id, None);
            list.set_error(cx, error.clone());
        }
        None => list.set_members(cx, room_name_id, None),
    }
}

/// The saved state of a pane's content.
///
/// This is saved and then restored when the pane is hidden and then shown,
/// popped-out and then returned, or docked elsewhere, or its timeline is hidden/shown.
#[allow(clippy::large_enum_variant)]
pub enum SavedPaneContent {
    Members(SavedRoomMembersList),
    PinnedMessages(SavedPinnedMessagesList),
    Threads(SavedThreadsList),
    RoomInfo(SavedRoomInfoView),
}

impl SavedPaneContent {
    pub fn kind(&self) -> RoomPaneKind {
        match self {
            SavedPaneContent::Members(_) => RoomPaneKind::Members,
            SavedPaneContent::PinnedMessages(_) => RoomPaneKind::PinnedMessages,
            SavedPaneContent::Threads(_) => RoomPaneKind::Threads,
            SavedPaneContent::RoomInfo(_) => RoomPaneKind::RoomInfo,
        }
    }

    fn drop_data(&mut self) {
        match self {
            SavedPaneContent::Members(saved) => saved.members = None,
            SavedPaneContent::PinnedMessages(saved) => {
                saved.messages = None;
                saved.list.subscription = None;
            }
            SavedPaneContent::Threads(saved) => {
                saved.threads = None;
                saved.list.subscription = None;
            }
            SavedPaneContent::RoomInfo(saved) => {
                saved.details = None;
                saved.subscription = None;
            }
        }
    }
}

/// Returns the state of the content in the given pane (or popped-out pane screen).
pub fn save_content(kind: &RoomPaneKind, frame: &WidgetRef) -> SavedPaneContent {
    match kind {
        RoomPaneKind::Members => SavedPaneContent::Members(
            frame.child_by_path(ids!(content.room_members)).as_room_members_list().save_state()
        ),
        RoomPaneKind::PinnedMessages => SavedPaneContent::PinnedMessages(
            frame.child_by_path(ids!(content.pinned_messages)).as_pinned_messages_list().save_state()
        ),
        RoomPaneKind::Threads => SavedPaneContent::Threads(
            frame.child_by_path(ids!(content.threads)).as_threads_list().save_state()
        ),
        RoomPaneKind::RoomInfo => SavedPaneContent::RoomInfo(
            frame.child_by_path(ids!(content.room_info)).as_room_info_view().save_state()
        ),
    }
}

/// Restores the given saved state into the content of the given pane (or popped-out pane screen).
///
/// The containing room's members list must also be provided since certain panes don't have that.
pub fn restore_content(
    cx: &mut Cx,
    frame: &WidgetRef,
    room_name_id: &RoomNameId,
    content: SavedPaneContent,
    room_members: &TimelineMembers,
) {
    match content {
        SavedPaneContent::Members(saved) => {
            let list = frame.child_by_path(ids!(content.room_members)).as_room_members_list();
            list.restore_state(cx, room_name_id, saved);
            show_members(cx, &list, room_name_id, room_members);
        }
        SavedPaneContent::PinnedMessages(saved) => {
            frame.child_by_path(ids!(content.pinned_messages)).as_pinned_messages_list()
                .restore_state(cx, room_name_id, saved);
        }
        SavedPaneContent::Threads(saved) => {
            frame.child_by_path(ids!(content.threads)).as_threads_list()
                .restore_state(cx, room_name_id, saved);
        }
        SavedPaneContent::RoomInfo(saved) => {
            frame.child_by_path(ids!(content.room_info)).as_room_info_view()
                .restore_state(cx, room_name_id, saved);
        }
    }
}

/// The state of a docked pane that is saved and restored along with its timeline.
pub struct SavedRoomPane {
    kind: RoomPaneKind,
    layout: PaneLayout,
    weight: Option<f64>,
    content: SavedPaneContent,
    opened_from: Option<SavedPaneContent>,
}

impl SavedRoomPane {
    pub fn kind(&self) -> &RoomPaneKind {
        &self.kind
    }

    /// Drops this pane's loaded data and stops its data subscription.
    pub fn drop_data(&mut self) {
        self.content.drop_data();
        if let Some(opened_from) = self.opened_from.as_mut() {
            opened_from.drop_data();
        }
    }
}

/// Sets the icon and title of the given pane (or popped-out pane) based on the given `kind`.
///
/// The title's first line is aligned with the top row of header buttons.
pub fn set_pane_header(cx: &mut Cx, pane: &WidgetRef, kind: &RoomPaneKind) {
    let mut icon = pane.widget(cx, ids!(pane_icon));
    match kind {
        RoomPaneKind::Members => script_apply_eval!(cx, icon, { draw_icon +: { svg: (mod.widgets.ICON_MEMBERS) } }),
        RoomPaneKind::PinnedMessages => script_apply_eval!(cx, icon, { draw_icon +: { svg: (mod.widgets.ICON_PIN) } }),
        RoomPaneKind::Threads => script_apply_eval!(cx, icon, { draw_icon +: { svg: (mod.widgets.ICON_REPLY_IN_THREAD) } }),
        RoomPaneKind::RoomInfo => script_apply_eval!(cx, icon, { draw_icon +: { svg: (mod.widgets.ICON_INFO) } }),
    }
    let lowered = if matches!(kind, RoomPaneKind::Threads) { 0.75 } else { 0.0 };
    script_apply_eval!(cx, icon, { icon_walk +: { margin +: { top: #(lowered), bottom: #(-lowered) } } });
    let label = pane.label(cx, ids!(pane_title));
    label.set_text(cx, &kind.title());
    let line_height = label.borrow()
        .map_or(0.0, |label| utils::text_line_height(cx, &label.draw_text));
    let top = ((HEADER_BUTTON_SIZE - line_height) * 0.5).max(0.0);
    if let Some(mut title_line) = pane.view(cx, ids!(title_line)).borrow_mut() {
        title_line.layout.padding.top = top;
    }
}

/// Returns the width of the given pane's title laid out on one line,
/// and the narrowest it can be when it wraps onto two lines between its words.
fn measure_title_widths(cx: &mut Cx, frame: &WidgetRef) -> (f64, f64) {
    let title = frame.label(cx, ids!(pane_title));
    let text = title.text();
    let Some(label) = title.borrow() else { return (0.0, 0.0) };
    let mut width = |text: &str| utils::unwrapped_text_width(cx, &label.draw_text, text);
    let one_line = width(&text);
    let two_lines = text.match_indices(' ')
        .map(|(i, _)| width(text[..i].trim_end()).max(width(text[i..].trim_start())))
        .fold(one_line, f64::min);
    (one_line, two_lines)
}

struct DockedPane {
    kind: RoomPaneKind,
    frame: WidgetRef,
    layout: PaneLayout,
    /// This pane's weight, which sets its length along its edge relative to the other panes there,
    /// or `None` for the average weight until the user resizes the panes on that edge.
    weight: Option<f64>,
    /// The edge this pane is on, or `None` while it waits to slide out of its previous edge.
    placed: Option<PaneSide>,
    /// How many columns the header's buttons were last placed in, or 0 if not yet placed,
    /// so they're only moved (which redraws them) when this changes.
    button_cols: usize,
    /// The width of the title on one line, which the buttons must leave room for.
    title_width: f64,
    /// Likewise when the title wraps onto two lines, which it can beside two or more rows of buttons.
    title_two_line_width: f64,
    /// The saved state of the pane that this one replaced, which closing this pane goes back to.
    opened_from: Option<SavedPaneContent>,
    /// Whether this pane just opened without a size that the user chose,
    /// so it gets one once we know how big our room is.
    needs_size: bool,
}

#[derive(Script, Widget)]
pub struct RoomPaneDock {
    #[deref] view: View,
    #[live] members_pane: Option<LivePtr>,
    #[live] pinned_messages_pane: Option<LivePtr>,
    #[live] threads_pane: Option<LivePtr>,
    #[live] room_info_pane: Option<LivePtr>,
    #[live] edge_icon_top: Option<ScriptHandleRef>,
    #[live] edge_icon_bottom: Option<ScriptHandleRef>,
    #[live] edge_icon_left: Option<ScriptHandleRef>,
    #[live] edge_icon_right: Option<ScriptHandleRef>,
    #[rust] room_name_id: Option<RoomNameId>,
    /// The timeline that this dock's panes belong to.
    #[rust] timeline_kind: Option<TimelineKind>,
    /// Whether this dock is in a space's lobby, which has no timeline to get the space's members from.
    #[rust] is_space: bool,
    /// Our timeline's room members, shared with its RoomScreen and given to any members pane.
    #[rust] room_members: TimelineMembers,
    #[rust] panes: Vec<DockedPane>,
    /// Held while a pane that was opened from another pane is shown, so going back shows that pane again.
    #[rust] cancel_scope: Option<CancelScope>,
    /// Whether our timeline is the focused one, since desktop can show several side by side.
    #[rust(true)] is_timeline_focused: bool,
    #[rust] sides_assigned: bool,
    /// Whether our panes are hidden because we're narrower than `MIN_WIDTH_FOR_PANES`.
    #[rust] is_narrow: bool,
    /// The pane that the user asked for before our timeline was shown,
    /// when we don't know yet whether there's room for it.
    #[rust] requested_pane: Option<RoomPaneKind>,
    /// Whether we're in the middle of drawing (across multiple draw steps).
    #[rust] is_drawing: bool,
    #[rust] tooltip: RoomActionTooltip,
    /// Our four edges, in `ALL_SIDES` order, looked up once since we check them all on every event.
    #[rust] edges: OnceCell<PaneEdges>,
}

impl ScriptHook for RoomPaneDock {
    fn on_after_apply(&mut self, vm: &mut ScriptVm, apply: &Apply, scope: &mut Scope, _value: ScriptValue) {
        vm.cx_mut().widget_tree_mark_dirty(self.widget_uid());
        if !apply.is_reload() {
            return;
        }
        self.edges = Default::default();
        // A reload never reaches our panes' frames, since we build them from templates,
        // so we re-apply their templates ourselves and then redo the styling we set on them.
        for index in 0..self.panes.len() {
            if let Some(template) = self.frame_template(&self.panes[index].kind) {
                self.panes[index].frame.script_apply(vm, apply, scope, template);
            }
            self.panes[index].button_cols = 0;
        }
        vm.with_cx_mut(|cx| {
            for index in 0..self.panes.len() {
                set_pane_header(cx, &self.panes[index].frame, &self.panes[index].kind);
                self.apply_side(cx, index);
                let (title_width, title_two_line_width) = measure_title_widths(cx, &self.panes[index].frame);
                self.panes[index].title_width = title_width;
                self.panes[index].title_two_line_width = title_two_line_width;
            }
        });
    }
}

impl Widget for RoomPaneDock {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        if !self.sides_assigned {
            self.sides_assigned = true;
            for side in ALL_SIDES {
                self.edge(cx, side).set_side(side);
            }
        }
        // We check ownership first because `back_pressed()` consumes the press, so only the owner may call it.
        if self.cancel_scope.as_ref().is_some_and(|s| cx.owns_cancel(s))
            && (event.back_pressed() || matches!(event, Event::MouseUp(e) if e.button.is_back()))
            && let Some(kind) = self.panes.iter().find(|pane| pane.opened_from.is_some()).map(|pane| pane.kind.clone())
        {
            self.close_pane(cx, &kind);
            return;
        }
        // This is lazy, as the tooltip only looks at the buttons for the few events that can show it.
        let buttons = self.panes.iter().flat_map(|pane| {
            let header_buttons = pane.frame.child(id!(header)).child(id!(header_buttons));
            [
                (header_buttons.child(id!(pane_edge_button)), pane.layout.side.next().move_tooltip()),
                (header_buttons.child(id!(pane_pop_out_button)), "Pop out"),
                (header_buttons.child(id!(pane_close_button)), "Close"),
            ]
        });
        self.tooltip.handle_event(cx, event, buttons, TooltipPosition::Bottom);

        // Makepad resolves overlapping hits by dispatch order, not draw order:
        // the grab handles overlap both the panes and the timeline, and the panes are drawn manually.
        let mut grab_handle_pressed = false;
        for side in ALL_SIDES {
            grab_handle_pressed |= self.edge(cx, side).handle_grab_handle_event(cx, event);
        }
        // A press on a grab handle is handled only by it, not by anything beneath it.
        if !grab_handle_pressed {
            // Hidden panes still follow what happens in their room.
            if !self.is_narrow || !utils::is_interactive_hit_event(event) {
                for pane in &self.panes {
                    pane.frame.handle_event(cx, event, scope);
                }
            }
            self.view.handle_event(cx, event, scope);
        }

        // An edge can't redraw itself (it doesn't draw its own view), and its size affects our layout.
        if ALL_SIDES.iter().any(|side| self.edge(cx, *side).take_redraw_request()) {
            self.view.redraw(cx);
        }

        let Event::Actions(actions) = event else { return };
        let Some(room_name_id) = self.room_name_id.clone() else { return };
        let room_id = room_name_id.room_id();

        for action in actions {
            if let Some(RoomPanesPending { timeline_kind }) = action.downcast_ref()
                && self.timeline_kind.as_ref() == Some(timeline_kind)
            {
                self.dock_pending(cx);
                continue;
            }
            if let Some(AppStateAction::RoomNameUpdated(new_name)) = action.downcast_ref()
                && new_name.room_id() == room_id
            {
                self.set_room_name(cx, new_name);
                continue;
            }
            if let Some(AppStateAction::RoomFocused(selected_room)) = action.downcast_ref() {
                self.is_timeline_focused = self.timeline_kind.as_ref().is_some_and(|timeline_kind|
                    selected_room.room_id() == timeline_kind.room_id() && match selected_room {
                        SelectedRoom::JoinedRoom { .. } => timeline_kind.thread_root_event_id().is_none(),
                        SelectedRoom::Thread { thread_root_event_id, .. } => timeline_kind.thread_root_event_id() == Some(thread_root_event_id),
                        SelectedRoom::Space { .. } => self.is_space,
                        _ => false,
                    }
                );
                self.update_cancel_scope(cx);
                continue;
            }
            if self.is_space {
                match get_members_update(action, room_id) {
                    Some(MembersUpdate::Fetched(members)) => self.set_room_members(cx, Some(Ok(members))),
                    Some(MembersUpdate::Failed(error)) => {
                        error!("Failed to fetch members of space {room_id}: {error}");
                        self.set_room_members(cx, Some(Err(error)));
                    }
                    Some(MembersUpdate::Outdated) if self.has_pane(&RoomPaneKind::Members) => self.fetch_members(),
                    _ => {}
                }
            }
            if let Some(widget_action) = action.as_widget_action() {
                match widget_action.cast() {
                    // The user let go of the grab handle on an edge's border, so all panes on that edge keep the new size.
                    RoomPaneEdgeAction::Resized { side, size }
                        if widget_action.widget_uid == self.edge(cx, side).widget_uid() =>
                    {
                        for pane in self.panes.iter_mut().filter(|pane| pane.layout.side == side) {
                            pane.layout.set_chosen_size(size);
                            pane.needs_size = false;
                            room_pane::set_last_layout(pane.layout);
                        }
                        self.place_panes(cx, true);
                    }
                    // The user let go of a grab handle between an edge's panes, so they keep their new weights.
                    RoomPaneEdgeAction::SplitMoved { side, weights }
                        if widget_action.widget_uid == self.edge(cx, side).widget_uid() =>
                    {
                        for (kind, weight) in weights {
                            if let Some(pane) = self.panes.iter_mut().find(|pane| pane.kind == kind) {
                                pane.weight = Some(weight);
                            }
                        }
                    }
                    _ => {}
                }
            }
        }

        if let Some(room_info) = self.panes.iter().find(|pane| pane.kind == RoomPaneKind::RoomInfo)
            && let RoomInfoViewAction::ShowPane(kind) = actions
                .find_widget_action(room_info.frame.child(id!(content)).child(id!(room_info)).widget_uid())
                .cast()
        {
            let content = self.panes.iter().position(|pane| pane.kind == kind).map(|index| {
                let pane = self.panes.remove(index);
                if let Some(side) = pane.placed {
                    self.edge(cx, side).remove_pane(cx, &kind, false);
                }
                save_content(&kind, &pane.frame)
            });
            if let Some(index) = self.panes.iter().position(|pane| pane.kind == RoomPaneKind::RoomInfo) {
                let room_info = save_content(&RoomPaneKind::RoomInfo, &self.panes[index].frame);
                self.replace_pane(cx, index, kind, content, Some(room_info), false);
            }
        }

        // Press-based: a manual redraw between down and up can lose the finger capture,
        // so these manually-drawn frames never reliably see a click. A press always arrives.
        // A button's tooltip may emit an action before its press, so check all of its actions.
        let pressed: Vec<(RoomPaneKind, PaneButton)> = self.panes.iter().filter_map(|pane| {
            let hit = |id: &[LiveId]| actions
                .filter_widget_actions(pane.frame.button(cx, id).widget_uid())
                .any(|action| matches!(action.cast(), ButtonAction::Pressed(_)));
            let button = if hit(ids!(pane_close_button)) {
                PaneButton::Close
            } else if hit(ids!(pane_edge_button)) {
                PaneButton::MoveToNextEdge
            } else if hit(ids!(pane_pop_out_button)) {
                PaneButton::PopOut
            } else {
                return None;
            };
            Some((pane.kind.clone(), button))
        }).collect();
        for (kind, button) in pressed {
            self.tooltip.hide(cx);
            match button {
                PaneButton::Close => self.close_pane(cx, &kind),
                PaneButton::MoveToNextEdge => {
                    // The pane goes last on its new edge with the average weight there, and last in our list too,
                    // so that restoring our panes keeps each edge's order.
                    if let Some(index) = self.panes.iter().position(|pane| pane.kind == kind) {
                        let mut pane = self.panes.remove(index);
                        pane.layout.side = pane.layout.side.next();
                        pane.weight = None;
                        room_pane::set_last_layout(pane.layout);
                        self.panes.push(pane);
                    }
                    self.place_panes(cx, true);
                }
                PaneButton::PopOut => self.pop_out(cx, kind),
            }
        }
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        // Only upon the first draw step, before our own turtle has begun.
        if !self.is_drawing {
            self.is_drawing = true;
            let rect = cx.peek_walk_turtle(walk);
            self.hide_panes_if_narrow(cx, rect.size.x);
            if !self.is_narrow {
                self.size_opened_panes(cx, rect.size);
                self.clamp_edges(cx, rect.size);
                self.layout_headers(cx);
            }
        }
        // This yields the timeline's PortalList to our parent RoomScreen.
        let step = self.view.draw_walk(cx, scope, walk);
        if step.is_done() {
            self.is_drawing = false;
            // The grab handles straddle the panes' borders, so they're drawn over the timeline.
            for side in ALL_SIDES {
                self.edge(cx, side).draw_dividers(cx);
            }
        }
        step
    }
}

enum PaneButton {
    Close,
    MoveToNextEdge,
    PopOut,
}

const ALL_SIDES: [PaneSide; 4] = [PaneSide::Top, PaneSide::Bottom, PaneSide::Left, PaneSide::Right];

type PaneEdges = [RoomPaneEdgeRef; 4];

impl RoomPaneDock {
    fn edge(&self, cx: &mut Cx, side: PaneSide) -> RoomPaneEdgeRef {
        let edges = self.edges.get_or_init(|| ALL_SIDES.map(|side| {
            let id = match side {
                PaneSide::Top => ids!(edge_top),
                PaneSide::Bottom => ids!(edge_bottom),
                PaneSide::Left => ids!(edge_left),
                PaneSide::Right => ids!(edge_right),
            };
            self.view.room_pane_edge(cx, id)
        }));
        edges[ALL_SIDES.iter().position(|s| *s == side).unwrap()].clone()
    }

    fn has_pane(&self, kind: &RoomPaneKind) -> bool {
        self.panes.iter().any(|pane| &pane.kind == kind)
    }

    fn shown_panes(&self) -> Vec<RoomPaneKind> {
        if self.is_narrow {
            return Vec::new();
        }
        self.panes.iter().map(|pane| pane.kind.clone()).collect()
    }

    /// Updates the room name used by each pane's content, e.g., when showing a member's profile.
    fn set_room_name(&mut self, cx: &mut Cx, room_name_id: &RoomNameId) {
        if self.room_name_id.as_ref().is_none_or(|r| r.room_id() != room_name_id.room_id()) {
            return;
        }
        for pane in &self.panes {
            populate_content(cx, &pane.kind, &pane.frame, room_name_id, &self.room_members);
        }
        self.room_name_id = Some(room_name_id.clone());
    }

    /// Shows the given members of our timeline's room in any members pane.
    fn set_room_members(&mut self, cx: &mut Cx, room_members: TimelineMembers) {
        self.room_members = room_members;
        let Some(room_name_id) = self.room_name_id.as_ref() else { return };
        for pane in self.panes.iter().filter(|pane| pane.kind == RoomPaneKind::Members) {
            populate_content(cx, &pane.kind, &pane.frame, room_name_id, &self.room_members);
        }
    }

    /// Removes all panes right away, e.g., before this dock shows another timeline.
    fn clear(&mut self, cx: &mut Cx) {
        let kinds: Vec<_> = self.panes.iter().map(|pane| pane.kind.clone()).collect();
        for kind in kinds {
            self.remove_pane(cx, &kind, false);
        }
        // Also drop any closed pane that's still sliding out.
        for side in ALL_SIDES {
            self.edge(cx, side).clear(cx);
        }
        self.room_name_id = None;
        self.timeline_kind = None;
        self.is_space = false;
        self.room_members = None;
        self.requested_pane = None;
    }

    /// Shows the given timeline's saved panes right away, and then slides in any pending panes.
    ///
    /// A space has no timeline, so its lobby's panes belong to the main timeline of the space's room ID.
    fn show_panes(
        &mut self,
        cx: &mut Cx,
        room_name_id: &RoomNameId,
        timeline_kind: TimelineKind,
        is_space: bool,
        room_members: Option<Arc<Vec<RoomMember>>>,
        saved_panes: Vec<SavedRoomPane>,
    ) {
        self.clear(cx);
        self.room_name_id = Some(room_name_id.clone());
        self.timeline_kind = Some(timeline_kind);
        self.is_space = is_space;
        self.room_members = room_members.map(Ok);
        for saved in saved_panes {
            self.create_pane(cx, saved.kind, saved.layout, saved.weight, Some(saved.content), saved.opened_from);
        }
        self.place_panes(cx, false);
        self.dock_pending(cx);
    }

    /// Docks any panes waiting to be docked in our timeline.
    fn dock_pending(&mut self, cx: &mut Cx) {
        let Some(timeline_kind) = self.timeline_kind.as_ref() else { return };
        for (kind, saved) in room_pane::take_pending(timeline_kind) {
            // The user asked for this pane, unlike one that returns to us with its saved state.
            if saved.is_none() {
                self.requested_pane = Some(kind.clone());
                if self.is_narrow {
                    continue;
                }
            }
            if !self.has_pane(&kind) {
                self.open_pane(cx, kind, saved);
            }
        }
        self.place_panes(cx, true);
    }

    /// Opens the given kind of pane at the last-chosen layout, or closes it if it's open.
    /// If there's no room for it here, it's shown in its own tab or view instead.
    ///
    /// If that kind of pane is hidden behind a pane that was opened from it, we go back to it instead.
    fn toggle(&mut self, cx: &mut Cx, kind: RoomPaneKind) {
        if self.is_narrow {
            self.pop_out(cx, kind);
        } else if self.has_pane(&kind) {
            self.close_pane(cx, &kind);
        } else if let Some(pane) = self.panes.iter()
            .find(|pane| pane.opened_from.as_ref().is_some_and(|opened_from| opened_from.kind() == kind))
        {
            let opened_kind = pane.kind.clone();
            self.close_pane(cx, &opened_kind);
        } else if self.room_name_id.is_some() {
            self.open_pane(cx, kind, None);
            self.place_panes(cx, true);
        }
    }

    /// Shows the given kind of pane in its own tab or view, with the state of our docked one (if any).
    fn pop_out(&mut self, cx: &mut Cx, kind: RoomPaneKind) {
        let (Some(room_name_id), Some(timeline_kind)) = (self.room_name_id.clone(), self.timeline_kind.clone()) else { return };
        let saved = self.panes.iter()
            .find(|pane| pane.kind == kind)
            .map(|pane| save_content(&kind, &pane.frame));
        self.close_pane(cx, &kind);
        room_pane::pop_out(cx, self.widget_uid(), &room_name_id, kind, timeline_kind, saved);
    }

    /// Closes the given pane, going back to the pane it was opened from (if any) in the same spot.
    fn close_pane(&mut self, cx: &mut Cx, kind: &RoomPaneKind) {
        let Some(index) = self.panes.iter().position(|pane| &pane.kind == kind) else { return };
        // The pane it was opened from may have been opened again elsewhere since then.
        let opened_from = self.panes[index].opened_from.take()
            .filter(|opened_from| !self.has_pane(&opened_from.kind()));
        match opened_from {
            Some(opened_from) => self.replace_pane(cx, index, opened_from.kind(), Some(opened_from), None, true),
            None => self.remove_pane(cx, kind, true),
        }
    }

    fn replace_pane(
        &mut self,
        cx: &mut Cx,
        index: usize,
        kind: RoomPaneKind,
        content: Option<SavedPaneContent>,
        opened_from: Option<SavedPaneContent>,
        is_going_back: bool,
    ) {
        let Some(frame) = self.create_frame(cx, &kind, content) else { return };
        if let Some(side) = self.panes[index].placed {
            self.edge(cx, side).replace_pane(cx, &self.panes[index].kind, kind.clone(), frame.clone(), is_going_back);
        }
        let (title_width, title_two_line_width) = measure_title_widths(cx, &frame);
        let pane = &mut self.panes[index];
        pane.kind = kind;
        pane.frame = frame;
        pane.button_cols = 0;
        pane.title_width = title_width;
        pane.title_two_line_width = title_two_line_width;
        pane.opened_from = opened_from;
        self.apply_side(cx, index);
        self.update_cancel_scope(cx);
        self.notify_shown_panes(cx);
        self.view.redraw(cx);
    }

    /// Returns the state of our panes, to be restored when our timeline is shown again.
    /// This takes their data subscriptions, so only call this right before clearing our panes.
    fn save_state(&mut self) -> Vec<SavedRoomPane> {
        self.cancel_scope = None;
        self.panes.iter_mut()
            .map(|pane| SavedRoomPane {
                kind: pane.kind.clone(),
                layout: pane.layout,
                weight: pane.weight,
                content: save_content(&pane.kind, &pane.frame),
                opened_from: pane.opened_from.take(),
            })
            .collect()
    }

    /// Places each pane on the edge of its layout's side,
    /// optionally sliding panes into edges that had no other panes.
    fn place_panes(&mut self, cx: &mut Cx, animate: bool) {
        for index in 0..self.panes.len() {
            let pane = &self.panes[index];
            let (kind, frame, layout, weight, placed) = (pane.kind.clone(), pane.frame.clone(), pane.layout, pane.weight, pane.placed);
            match placed {
                Some(side) if side == layout.side => {
                    self.edge(cx, side).set_size(layout.edge_size);
                    continue;
                }
                // A moving pane vanishes from its old edge, then slides into its new one.
                Some(old_side) => {
                    self.edge(cx, old_side).remove_pane(cx, &kind, false);
                    self.panes[index].placed = None;
                }
                None => {}
            }
            self.apply_side(cx, index);
            // A pane that was closed and then reopened may still be sliding out of an edge:
            // it reverses course if that's its new edge, and otherwise vanishes from the old one.
            for side in ALL_SIDES.into_iter().filter(|side| *side != layout.side) {
                self.edge(cx, side).remove_pane(cx, &kind, false);
            }
            // A pane joining other panes on an edge takes on that edge's size.
            let other_pane = self.panes.iter().find(|pane| pane.placed == Some(layout.side));
            let edge_size = other_pane.map_or(layout.edge_size, |pane| pane.layout.edge_size);
            let needs_size = other_pane.map_or(self.panes[index].needs_size, |pane| pane.needs_size);
            self.panes[index].layout.edge_size = edge_size;
            self.panes[index].needs_size = needs_size;
            let edge = self.edge(cx, layout.side);
            edge.set_size(edge_size);
            edge.add_pane(cx, kind, frame, weight, animate);
            self.panes[index].placed = Some(layout.side);
        }
        self.view.redraw(cx);
    }

    /// Returns the DSL template of the given kind of pane.
    fn frame_template(&self, kind: &RoomPaneKind) -> Option<LivePtr> {
        match kind {
            RoomPaneKind::Members => self.members_pane,
            RoomPaneKind::PinnedMessages => self.pinned_messages_pane,
            RoomPaneKind::Threads => self.threads_pane,
            RoomPaneKind::RoomInfo => self.room_info_pane,
        }
    }

    fn create_frame(&self, cx: &mut Cx, kind: &RoomPaneKind, content: Option<SavedPaneContent>) -> Option<WidgetRef> {
        let room_name_id = self.room_name_id.as_ref()?;
        let frame = widget_ref_from_live_ptr(cx, self.frame_template(kind));
        if frame.is_empty() {
            error!("BUG: missing the room pane template for {kind:?}");
            return None;
        }
        // Link the manually-drawn frame into the widget tree so its children can be found.
        cx.widget_tree_insert_child_deep(
            self.widget_uid(),
            LiveId::from_str(&format!("room_pane_{}", kind.as_str())),
            frame.clone(),
        );
        set_pane_header(cx, &frame, kind);
        match content {
            Some(content) => restore_content(cx, &frame, room_name_id, content, &self.room_members),
            None => populate_content(cx, kind, &frame, room_name_id, &self.room_members),
        }
        // Our timeline only keeps its members up to date while a members pane is open,
        // so refresh them when one is opened (and fetch any that are missing).
        if *kind == RoomPaneKind::Members {
            self.fetch_members();
        }
        Some(frame)
    }

    /// Fetches our room's members for our members pane, from our timeline,
    /// or for a space, from the space's room itself.
    fn fetch_members(&self) {
        let Some(timeline_kind) = self.timeline_kind.clone() else { return };
        submit_async_request(if self.is_space {
            MatrixRequest::GetRoomMembersList { room_id: timeline_kind.room_id().clone(), local_only: false }
        } else {
            MatrixRequest::GetRoomMembers { timeline_kind, memberships: LISTED_MEMBERSHIPS, local_only: false }
        });
    }

    /// Creates a pane that wasn't shown in our timeline, at the layout that the user last chose.
    fn open_pane(&mut self, cx: &mut Cx, kind: RoomPaneKind, content: Option<SavedPaneContent>) {
        let layout = room_pane::last_layout();
        let num_panes = self.panes.len();
        self.create_pane(cx, kind, layout, None, content, None);
        if let Some(pane) = self.panes.get_mut(num_panes) {
            pane.needs_size = !layout.is_size_chosen();
        }
    }

    /// Hides our panes while we're too narrow for them, and shows them again once we're wide enough.
    fn hide_panes_if_narrow(&mut self, cx: &mut Cx, width: f64) {
        // We don't know how wide we are yet.
        if width <= 0.0 {
            return;
        }
        let is_narrow = width < MIN_WIDTH_FOR_PANES;
        if self.is_narrow != is_narrow {
            self.is_narrow = is_narrow;
            for side in ALL_SIDES {
                self.edge(cx, side).set_hidden(is_narrow);
            }
            self.update_cancel_scope(cx);
            self.notify_shown_panes(cx);
        }
        if let Some(kind) = self.requested_pane.take()
            && is_narrow
        {
            self.pop_out(cx, kind);
        }
    }

    /// Gives each edge with a pane that just opened without a size that the user chose
    /// the default size, or half of our room along that edge's axis if that's less.
    fn size_opened_panes(&mut self, cx: &mut Cx, dock_size: Vec2d) {
        for side in ALL_SIDES {
            if !self.panes.iter().any(|pane| pane.needs_size && pane.layout.side == side) {
                continue;
            }
            let room_size = if side.is_vertical() { dock_size.x } else { dock_size.y };
            if room_size <= 0.0 {
                continue;
            }
            let size = DEFAULT_EDGE_SIZE.min(room_size * MAX_OPENING_SHARE);
            for pane in self.panes.iter_mut().filter(|pane| pane.layout.side == side) {
                pane.layout.edge_size = size;
                pane.needs_size = false;
            }
            self.edge(cx, side).set_size(size);
        }
    }

    /// Creates a new pane, which is placed on an edge by `place_panes()`.
    fn create_pane(
        &mut self,
        cx: &mut Cx,
        kind: RoomPaneKind,
        layout: PaneLayout,
        weight: Option<f64>,
        content: Option<SavedPaneContent>,
        opened_from: Option<SavedPaneContent>,
    ) {
        let Some(frame) = self.create_frame(cx, &kind, content) else { return };
        let (title_width, title_two_line_width) = measure_title_widths(cx, &frame);
        self.panes.push(DockedPane {
            kind,
            frame,
            layout,
            weight,
            placed: None,
            button_cols: 0,
            title_width,
            title_two_line_width,
            opened_from,
            needs_size: false,
        });
        self.update_cancel_scope(cx);
        self.notify_shown_panes(cx);
    }

    fn notify_shown_panes(&self, cx: &mut Cx) {
        cx.widget_action(
            self.widget_uid(),
            RoomPaneDockAction::ShownPanesChanged(self.shown_panes()),
        );
    }

    fn update_cancel_scope(&mut self, cx: &mut Cx) {
        if self.is_narrow || !self.is_timeline_focused || !self.panes.iter().any(|pane| pane.opened_from.is_some()) {
            self.cancel_scope = None;
        } else if self.cancel_scope.is_none() {
            self.cancel_scope = Some(self.begin_cancel_scope_for(cx, CancelScopeKind::Back));
        }
    }

    fn remove_pane(&mut self, cx: &mut Cx, kind: &RoomPaneKind, animate: bool) {
        let Some(index) = self.panes.iter().position(|pane| &pane.kind == kind) else { return };
        let pane = self.panes.remove(index);
        self.update_cancel_scope(cx);
        self.notify_shown_panes(cx);
        if let Some(side) = pane.placed {
            // The edge keeps drawing the pane until it has slid out.
            self.edge(cx, side).remove_pane(cx, kind, animate);
        }
        self.view.redraw(cx);
    }

    /// Points the edge button at wherever the next click would move the pane,
    /// and gives a tall pane on the left or right side a bit more room above its content.
    fn apply_side(&self, cx: &mut Cx, index: usize) {
        let Some(pane) = self.panes.get(index) else { return };
        let icon = match pane.layout.side.next() {
            PaneSide::Top => &self.edge_icon_top,
            PaneSide::Bottom => &self.edge_icon_bottom,
            PaneSide::Left => &self.edge_icon_left,
            PaneSide::Right => &self.edge_icon_right,
        };
        if let Some(mut button) = pane.frame.button(cx, ids!(pane_edge_button)).borrow_mut() {
            button.draw_icon.svg = icon.clone();
        }
        let top = if pane.layout.side.is_vertical() { VERTICAL_CONTENT_TOP_PADDING } else { CONTENT_TOP_PADDING };
        // Add enough right padding for the content to not interfere with the scroll bar.
        let right = match pane.layout.side {
            PaneSide::Left => DIVIDER_THICKNESS,
            PaneSide::Top | PaneSide::Bottom => DIVIDER_THICKNESS * 0.5,
            PaneSide::Right => 0.0,
        };
        if let Some(mut content) = pane.frame.view(cx, ids!(content)).borrow_mut() {
            content.layout.padding = Inset { top, right, bottom: FRAME_PADDING, left: FRAME_PADDING };
        }
        // The edge's divider covers the top of a bottom pane's header, so we move its contents down by that much.
        if let Some(mut header) = pane.frame.view(cx, ids!(header)).borrow_mut() {
            header.layout.padding.top = HEADER_PADDING + if pane.layout.side == PaneSide::Bottom { EDGE_DIVIDER_COVERAGE } else { 0.0 };
            header.layout.padding.right = get_header_right_padding(pane.layout.side);
        }
    }

    /// Limits each pair of opposite edges such that the center keeps at least `MIN_CENTER_SIZE`.
    fn clamp_edges(&mut self, cx: &mut Cx, dock_size: Vec2d) {
        for (a, b, available) in [
            (PaneSide::Left, PaneSide::Right, dock_size.x),
            (PaneSide::Top, PaneSide::Bottom, dock_size.y),
        ] {
            let (edge_a, edge_b) = (self.edge(cx, a), self.edge(cx, b));
            let (wanted_a, wanted_b) = (edge_a.wanted_extent(), edge_b.wanted_extent());
            let max_total = (available - MIN_CENTER_SIZE).max(0.0);
            let scale = if wanted_a + wanted_b > max_total && available > 0.0 {
                Some(max_total / (wanted_a + wanted_b))
            } else {
                None
            };
            edge_a.set_max_extent(scale.map(|s| wanted_a * s));
            edge_b.set_max_extent(scale.map(|s| wanted_b * s));
        }
    }

    /// Lays out each pane's header buttons in a single column, taking more columns
    /// (leftwards) only while the pane's title still fits beside them.
    /// Places each pane's header buttons for the width its edge gives it, before it's drawn.
    fn layout_headers(&mut self, cx: &mut Cx) {
        // From the top-right corner: the close button never moves, and the others
        // go to its left while the title still fits beside them, otherwise below it.
        for index in 0..self.panes.len() {
            let side = self.panes[index].layout.side;
            let edge = self.edge(cx, side);
            let pane = &mut self.panes[index];
            let cols = if side.is_vertical() {
                let pane_width = edge.pane_size();
                // The icon hasn't been measured before its first draw.
                let icon_width = pane.frame.widget(cx, ids!(pane_icon)).area().rect(cx).size.x;
                let icon_width = if icon_width > 0.0 { icon_width } else { HEADER_ICON_WIDTH };
                let title_area = |cols: usize| pane_width - FRAME_PADDING - get_header_right_padding(side) - icon_width - HEADER_SPACING * 2.0
                    - (HEADER_BUTTON_STEP * cols as f64 - HEADER_BUTTON_SPACING);
                // Beside two or more rows of buttons, the title can wrap onto a second line.
                (1..=HEADER_BUTTONS.len()).rev()
                    .find(|&cols| title_area(cols) >= if HEADER_BUTTONS.len().div_ceil(cols) > 1 {
                        pane.title_two_line_width
                    } else {
                        pane.title_width
                    })
                    .unwrap_or(1)
            } else {
                // Top and bottom panes are short, so their buttons stay in one row.
                HEADER_BUTTONS.len()
            };
            // The panes on an edge can't be split so finely that a header's buttons don't fit.
            let min_length = if side.is_vertical() {
                let rows = HEADER_BUTTONS.len().div_ceil(cols);
                EDGE_MIN_SIZE.max(HEADER_PADDING * 2.0 + HEADER_BUTTON_STEP * rows as f64 - HEADER_BUTTON_SPACING)
            } else {
                MIN_HEADER_WIDTH
            };
            edge.set_min_length(&pane.kind, min_length);
            if cols == pane.button_cols {
                continue;
            }
            pane.button_cols = cols;
            for (i, id) in HEADER_BUTTONS.iter().enumerate() {
                let x = (cols - 1 - i % cols) as f64 * HEADER_BUTTON_STEP;
                let y = (i / cols) as f64 * HEADER_BUTTON_STEP;
                let mut button = pane.frame.widget(cx, id);
                script_apply_eval!(cx, button, {
                    margin: mod.prelude.widgets.Inset{left: #(x), top: #(y), right: 0, bottom: 0}
                });
            }
        }
    }
}

impl RoomPaneDockRef {
    /// Shows the panes of the given timeline. See [`RoomPaneDock::show_panes()`].
    pub fn show_timeline(
        &self,
        cx: &mut Cx,
        room_name_id: &RoomNameId,
        timeline_kind: TimelineKind,
        room_members: Option<Arc<Vec<RoomMember>>>,
        saved_panes: Vec<SavedRoomPane>,
    ) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.show_panes(cx, room_name_id, timeline_kind, false, room_members, saved_panes);
        }
    }

    /// Shows the panes of the given space's lobby. See [`RoomPaneDock::show_panes()`].
    pub fn show_space(&self, cx: &mut Cx, space_name_id: &RoomNameId, saved_panes: Vec<SavedRoomPane>) {
        if let Some(mut inner) = self.borrow_mut() {
            let timeline_kind = TimelineKind::MainRoom { room_id: space_name_id.room_id().clone() };
            inner.show_panes(cx, space_name_id, timeline_kind, true, None, saved_panes);
        }
    }

    /// Shows the given members of our timeline's room in any members pane.
    pub fn set_room_members(&self, cx: &mut Cx, room_members: Option<Arc<Vec<RoomMember>>>) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.set_room_members(cx, room_members.map(Ok));
        }
    }

    /// Shows the given error in any members pane, as our timeline's members couldn't be fetched.
    pub fn set_room_members_error(&self, cx: &mut Cx, error: String) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.set_room_members(cx, Some(Err(error)));
        }
    }

    /// Returns whether the given kind of pane is docked here.
    pub fn has_pane(&self, kind: &RoomPaneKind) -> bool {
        self.borrow().is_some_and(|inner| inner.has_pane(kind))
    }

    /// Returns the kinds of panes that are docked here.
    pub fn shown_panes(&self) -> Vec<RoomPaneKind> {
        self.borrow().map(|inner| inner.shown_panes()).unwrap_or_default()
    }

    /// See [`RoomPaneDock::save_state()`].
    pub fn save_state(&self) -> Vec<SavedRoomPane> {
        self.borrow_mut().map(|mut inner| inner.save_state()).unwrap_or_default()
    }

    /// See [`RoomPaneDock::clear()`].
    pub fn clear(&self, cx: &mut Cx) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.clear(cx);
        }
    }

    /// See [`RoomPaneDock::set_room_name()`].
    pub fn set_room_name(&self, cx: &mut Cx, room_name_id: &RoomNameId) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.set_room_name(cx, room_name_id);
        }
    }

    /// See [`RoomPaneDock::toggle()`].
    pub fn toggle(&self, cx: &mut Cx, kind: RoomPaneKind) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.toggle(cx, kind);
        }
    }
}


/// The visible grab handle: a small grip rectangle centered on a divider.
const GRAB_LEN: f64 = 38.0;
const GRAB_THICKNESS: f64 = 8.0;
/// How far beside a grab strip the cursor still grabs it, which is further for a blunt finger.
const GRAB_SLOP: f64 = 3.0;
const GRAB_TOUCH_SLOP: f64 = 8.0;
/// A small floor for a pane's size in either direction, so that its grab handles stay usable.
const EDGE_MIN_SIZE: f64 = 60.0;
/// The thickness of the dividers beside and between panes.
const DIVIDER_THICKNESS: f64 = 2.0;
/// How much of a pane its edge's divider visibly covers, since its rounded shape draws a bit smaller than its rect.
const EDGE_DIVIDER_COVERAGE: f64 = DIVIDER_THICKNESS - 0.33;

/// Returns the padding to the right of a pane's header buttons, which clears the divider on a left pane's right edge.
fn get_header_right_padding(side: PaneSide) -> f64 {
    HEADER_PADDING + if side == PaneSide::Left { EDGE_DIVIDER_COVERAGE } else { 0.0 }
}

/// Widget actions emitted by a [`RoomPaneDock`].
#[derive(Clone, Debug, Default)]
pub enum RoomPaneDockAction {
    /// The panes shown in this dock have changed.
    ///
    /// This is used to inform the room action bar to highlight the buttons
    /// corresponding to the panes that are currently shown.
    ShownPanesChanged(Vec<RoomPaneKind>),
    #[default]
    None,
}

/// Widget actions emitted by a [`RoomPaneEdge`].
#[derive(Clone, Debug, Default)]
pub enum RoomPaneEdgeAction {
    /// The user finished dragging the grab handle on the edge's inner border.
    Resized {
        side: PaneSide,
        /// The size of the pane (either its width or height), from its docked edge to its draggable edge.
        size: f64,
    },
    /// The user finished dragging a grab handle between two of the edge's panes,
    /// after which its panes have the given weights.
    SplitMoved {
        side: PaneSide,
        /// An edge holds at most one pane of each kind, and it's unusual to show more than two per edge.
        weights: SmallVec<[(RoomPaneKind, f64); 2]>,
    },
    #[default]
    None,
}

/// A pane drawn by a [`RoomPaneEdge`].
struct EdgePane {
    kind: RoomPaneKind,
    frame: WidgetRef,
    /// This pane's weight, which sets its length relative to other panes' lengths
    /// that are also docked to the same side/edge.
    weight: f64,
    min_length: f64,
}

/// A pane that took another pane's spot on a [`RoomPaneEdge`], and pushes that pane out of view as it slides in.
struct PaneSwap {
    new_kind: RoomPaneKind,
    old_frame: WidgetRef,
    is_going_back: bool,
}

/// Returns the length of each of the given panes along their edge's given length, divided up by their weights,
/// except that a pane whose weight would make it shorter than its minimum length gets that minimum instead.
fn pane_lengths(panes: &[EdgePane], length: f64) -> impl Iterator<Item = f64> + '_ {
    let total_min: f64 = panes.iter().map(|pane| pane.min_length).sum();
    // When the edge can't fit every pane's minimum, those minimums all shrink to fit.
    let min_scale = if total_min > length { length / total_min } else { 1.0 };
    let total_weight: f64 = panes.iter().map(|pane| pane.weight).sum();
    let is_short = move |pane: &EdgePane| length * pane.weight / total_weight < pane.min_length * min_scale;
    let (short_length, long_weight) = panes.iter().fold((0.0, 0.0), |(len, weight), pane| {
        if is_short(pane) { (len + pane.min_length * min_scale, weight) } else { (len, weight + pane.weight) }
    });
    panes.iter().map(move |pane| if is_short(pane) {
        pane.min_length * min_scale
    } else {
        (length - short_length) * pane.weight / long_weight
    })
}

/// Returns the grab strip of each split between the given panes, which runs across their edge's `rect`.
fn split_strips(panes: &[EdgePane], side: PaneSide, rect: Rect) -> impl Iterator<Item = Rect> + '_ {
    let vertical = side.is_vertical();
    let mut end = if vertical { rect.pos.y } else { rect.pos.x };
    pane_lengths(panes, if vertical { rect.size.y } else { rect.size.x })
        .take(panes.len().saturating_sub(1))
        .map(move |len| {
            end += len;
            if vertical {
                Rect { pos: dvec2(rect.pos.x, end - GRAB_THICKNESS * 0.5), size: dvec2(rect.size.x, GRAB_THICKNESS) }
            } else {
                Rect { pos: dvec2(end - GRAB_THICKNESS * 0.5, rect.pos.y), size: dvec2(GRAB_THICKNESS, rect.size.y) }
            }
        })
}

/// One of the dividers drawn by a [`RoomPaneEdge`].
#[derive(Clone, Copy)]
enum Divider {
    /// The one along the edge's inner border, which resizes the whole edge.
    Border,
    /// The one after the pane at this index, which resizes that pane and the next one.
    Split(usize),
}

/// A drag of one of a [`RoomPaneEdge`]'s dividers, which started at `start` along the axis it resizes.
#[derive(Clone, Copy)]
enum Drag {
    /// The edge was `start_size` when the drag started.
    Border {
        start: f64,
        start_size: f64,
    },
    /// The pane at `index` was `start_len` long when the drag started and can span `min_len..=max_len`,
    /// while it and the next pane together are `pair_len` long and weigh `pair_weight`.
    Split {
        index: usize,
        start: f64,
        start_len: f64,
        min_len: f64,
        max_len: f64,
        pair_len: f64,
        pair_weight: f64,
    },
}

/// One edge of a [`RoomPaneDock`], which draws its panes side by side
/// plus grab handles on its inner border and between its panes for resizing them.
#[derive(Script, Widget, Animator)]
pub struct RoomPaneEdge {
    #[source] source: ScriptObjectRef,
    #[deref] view: View,
    #[apply_default] animator: Animator,
    /// How far this edge's panes have slid out of view: 0 when fully shown, 1 when hidden.
    #[live] slide: f32,
    /// How far the animation of `pane_swap` has run: 0 when it starts, 1 when it's done.
    #[live] swap_fraction: f32,
    /// How hovered (or dragged) the divider on our inner border is, from 0 to 1.
    #[live] hover: f32,
    /// Likewise for the split after the pane at `hovered_split`.
    #[live] split_hover: f32,
    #[live] draw_handle: DrawColor,
    /// The (invisible) hit zone along our whole inner border; its pills are just the visuals.
    #[live] draw_grab: DrawColor,
    /// The lines along our inner border and between our panes.
    #[live] draw_divider: DrawColor,
    #[live] color_divider: Vec4,
    #[live] color_divider_hover: Vec4,
    #[rust] side: PaneSide,
    #[rust] panes: Vec<EdgePane>,
    #[rust(300.0)] size: f64,
    /// The most that this edge may extend, if limited.
    #[rust] max_extent: Option<f64>,
    /// Whether our dock has no room for our panes, so they aren't drawn.
    #[rust] is_hidden: bool,
    /// The finger dragging one of our dividers, and that drag.
    #[rust] drag: Option<(DigitId, Drag)>,
    #[rust] border_area: Area,
    /// Our panes' header buttons as of our last draw, which our grab strips mustn't take presses on.
    #[rust] button_rects: Vec<Rect>,
    #[rust] hovered_split: usize,
    /// Our rect as of our last draw, if we drew any panes, which our dock then draws our dividers along.
    /// It's also the hit area of our splits' grab strips.
    #[rust] area: Area,
    #[rust] has_panes_drawn: bool,
    /// Whether this edge's last pane is sliding out, after which it's removed.
    #[rust] is_sliding_out: bool,
    #[rust] pane_swap: Option<PaneSwap>,
    /// How far the new pane in `pane_swap` had already slid in when its animation started,
    /// which is more than 0 when it reverses a swap that was still running.
    #[rust] initial_swap_progress: f64,
    /// Whether our size changed such that our dock must redraw.
    #[rust] needs_dock_redraw: bool,
}

impl ScriptHook for RoomPaneEdge {
    fn on_after_apply(&mut self, _vm: &mut ScriptVm, apply: &Apply, _scope: &mut Scope, _value: ScriptValue) {
        if apply.is_reload() {
            self.apply_walk();
        }
    }
}

impl RoomPaneEdge {
    /// The dark gray of a dock splitter, which turns purple when hovered or dragged.
    fn divider_color(&self, divider: Divider) -> Vec4 {
        let t = match divider {
            Divider::Border => self.hover,
            Divider::Split(index) if index == self.hovered_split => self.split_hover,
            Divider::Split(_) => 0.0,
        }.clamp(0.0, 1.0);
        Vec4::from_lerp(self.color_divider, self.color_divider_hover, t)
    }

    /// Handles resizing via the grab handles, which our dock calls before any other widget handles the event.
    ///
    /// Returns whether a grab handle was pressed, in which case no other widget should handle the event.
    fn handle_grab_handle_event(&mut self, cx: &mut Cx, event: &Event) -> bool {
        if self.panes.is_empty()
            || self.is_sliding_out
            || !matches!(event, Event::MouseDown(_) | Event::MouseMove(_) | Event::MouseUp(_) | Event::MouseLeave(_) | Event::TouchUpdate(_))
        {
            return false;
        }

        // Fingers are larger than a mouse cursor, so the divider gets a wider slop/margin on touch.
        let hit = event.hits_with_options_and_test(
            cx,
            self.border_area,
            HitOptions::new()
                .with_margin(self.grab_inset(GRAB_SLOP))
                .with_touch_margin(self.grab_inset(GRAB_TOUCH_SLOP)),
            |abs, rect, margin| Inset::rect_contains_with_inset(abs, rect, margin) && !self.is_on_header_button(abs),
        );
        if self.handle_divider_hit(cx, Divider::Border, hit) {
            return true;
        }

        let rect = self.area.rect(cx);
        let hit = event.hits_with_options_and_test(
            cx,
            self.area,
            HitOptions::new()
                .with_margin(self.split_inset(GRAB_SLOP))
                .with_touch_margin(self.split_inset(GRAB_TOUCH_SLOP)),
            |abs, _, margin| !self.is_on_header_button(abs)
                && split_strips(&self.panes, self.side, rect).any(|strip| Inset::rect_contains_with_inset(abs, &strip, margin)),
        );
        let abs = match &hit {
            Hit::FingerHoverIn(he) => Some(he.abs),
            Hit::FingerDown(fe) => Some(fe.abs),
            _ => None,
        };
        let margin = Some(self.split_inset(GRAB_TOUCH_SLOP));
        let index = abs.and_then(|abs| split_strips(&self.panes, self.side, rect)
            .position(|strip| Inset::rect_contains_with_inset(abs, &strip, &margin))
        );
        self.handle_divider_hit(cx, Divider::Split(index.unwrap_or(self.hovered_split)), hit)
    }

    /// Whether the given point is on one of our panes' header buttons, as the grab strips reach a little into our panes.
    fn is_on_header_button(&self, abs: Vec2d) -> bool {
        self.button_rects.iter().any(|button| button.contains(abs))
    }

    /// Hovers, drags, or releases the given divider.
    ///
    /// Returns whether its grab handle was pressed, in which case no other widget should handle the event.
    fn handle_divider_hit(&mut self, cx: &mut Cx, divider: Divider, hit: Hit) -> bool {
        let track = match divider {
            Divider::Border => id!(hover),
            Divider::Split(_) => id!(split_hover),
        };
        let vertical = self.side.is_vertical();
        match hit {
            Hit::FingerHoverIn(_) => {
                if let Divider::Split(index) = divider {
                    self.hovered_split = index;
                }
                cx.set_cursor(self.resize_cursor(divider));
                self.animator_play(cx, &[track, id!(on)]);
                // Snapping to the hover state doesn't animate, so it doesn't request a redraw.
                self.needs_dock_redraw = true;
            }
            Hit::FingerHoverOut(_) => {
                if self.drag.is_none() {
                    self.animator_play(cx, &[track, id!(off)]);
                }
            }
            // A drag belongs to the finger that started it, so another finger can't restart or move it.
            Hit::FingerDown(fe) if self.drag.is_none() && fe.is_primary_hit() => {
                // This drag is for resizing the pane, so don't treat it like a swipe backwards gesture.
                cx.claim_finger_drag(fe.digit_id);
                let drag = match divider {
                    Divider::Border => Drag::Border {
                        start: if vertical { fe.abs.x } else { fe.abs.y },
                        start_size: self.effective_size(),
                    },
                    Divider::Split(index) => {
                        let rect = self.area.rect(cx);
                        let mut lengths = pane_lengths(&self.panes, if vertical { rect.size.y } else { rect.size.x })
                            .skip(index);
                        let (Some(start_len), Some(next_len)) = (lengths.next(), lengths.next()) else { return false };
                        let pair_len = start_len + next_len;
                        if pair_len <= 0.0 {
                            return false;
                        }
                        let (pane, next) = (&self.panes[index], &self.panes[index + 1]);
                        // If both panes' minimums don't fit, they shrink to fit.
                        let min_scale = (pair_len / (pane.min_length + next.min_length)).min(1.0);
                        self.hovered_split = index;
                        Drag::Split {
                            index,
                            start: if vertical { fe.abs.y } else { fe.abs.x },
                            start_len,
                            min_len: pane.min_length * min_scale,
                            max_len: pair_len - next.min_length * min_scale,
                            pair_len,
                            pair_weight: pane.weight + next.weight,
                        }
                    }
                };
                self.drag = Some((fe.digit_id, drag));
                cx.set_cursor(self.resize_cursor(divider));
                self.animator_play(cx, &[track, id!(on)]);
                self.needs_dock_redraw = true;
                return true;
            }
            Hit::FingerMove(fe) => match self.drag {
                Some((digit, Drag::Border { start, start_size })) if digit == fe.digit_id => {
                    cx.set_cursor(self.resize_cursor(Divider::Border));
                    let now = if vertical { fe.abs.x } else { fe.abs.y };
                    let delta = match self.side {
                        // Dragging the inner handle away from its edge grows it.
                        PaneSide::Left | PaneSide::Top => now - start,
                        PaneSide::Right | PaneSide::Bottom => start - now,
                    };
                    let max_size = self.max_extent.unwrap_or(f64::INFINITY);
                    self.size = (start_size + delta).min(max_size).max(EDGE_MIN_SIZE);
                    self.apply_walk();
                    // Only the parent's layout reads our walk; redrawing just ourselves would keep the old rect.
                    cx.redraw_all();
                }
                Some((digit, Drag::Split { index, start, start_len, min_len, max_len, pair_len, pair_weight }))
                    if digit == fe.digit_id =>
                {
                    cx.set_cursor(self.resize_cursor(Divider::Split(index)));
                    let now = if vertical { fe.abs.y } else { fe.abs.x };
                    let len = (start_len + now - start).max(min_len).min(max_len);
                    if let Some([pane, next]) = self.panes.get_mut(index..index + 2) {
                        pane.weight = pair_weight * len / pair_len;
                        next.weight = pair_weight - pane.weight;
                    }
                    self.needs_dock_redraw = true;
                }
                _ => {}
            },
            Hit::FingerUp(fe) => {
                let Some((_, drag)) = self.drag.filter(|(digit, _)| *digit == fe.digit_id) else { return false };
                self.drag = None;
                let track = match drag {
                    Drag::Border { start, .. } => {
                        // Only moving the border chooses a size for the panes, not just pressing on it.
                        if start != if vertical { fe.abs.x } else { fe.abs.y } {
                            cx.widget_action(self.widget_uid(), RoomPaneEdgeAction::Resized { side: self.side, size: self.size });
                        }
                        id!(hover)
                    }
                    Drag::Split { .. } => {
                        let weights = self.panes.iter().map(|pane| (pane.kind.clone(), pane.weight)).collect();
                        cx.widget_action(self.widget_uid(), RoomPaneEdgeAction::SplitMoved { side: self.side, weights });
                        id!(split_hover)
                    }
                };
                if !(fe.is_over && fe.device.has_hovers()) {
                    self.animator_play(cx, &[track, id!(off)]);
                }
            }
            _ => {}
        }
        false
    }

    /// Draws the dividers along our inner border and between our panes (plus their grab handles),
    /// all from our final rect, so they always line up with each other and with our panes.
    fn draw_dividers(&mut self, cx: &mut Cx2d) {
        if !self.has_panes_drawn {
            return;
        }
        let rect = self.area.rect(cx);
        let t = DIVIDER_THICKNESS;
        let vertical = self.side.is_vertical();
        let border = match self.side {
            PaneSide::Left => Rect { pos: dvec2(rect.pos.x + rect.size.x - t, rect.pos.y), size: dvec2(t, rect.size.y) },
            PaneSide::Right => Rect { pos: rect.pos, size: dvec2(t, rect.size.y) },
            PaneSide::Top => Rect { pos: dvec2(rect.pos.x, rect.pos.y + rect.size.y - t), size: dvec2(rect.size.x, t) },
            PaneSide::Bottom => Rect { pos: rect.pos, size: dvec2(rect.size.x, t) },
        };
        // Each split runs from the dock's edge to our border, which is drawn over its end.
        for (index, strip) in split_strips(&self.panes, self.side, rect).enumerate() {
            let line = if vertical {
                Rect { pos: dvec2(strip.pos.x, strip.pos.y + (GRAB_THICKNESS - t) * 0.5), size: dvec2(strip.size.x, t) }
            } else {
                Rect { pos: dvec2(strip.pos.x + (GRAB_THICKNESS - t) * 0.5, strip.pos.y), size: dvec2(t, strip.size.y) }
            };
            self.draw_divider.color = self.divider_color(Divider::Split(index));
            self.draw_divider.draw_abs(cx, line);
        }
        self.draw_divider.color = self.divider_color(Divider::Border);
        self.draw_divider.draw_abs(cx, border);

        // The border can be grabbed anywhere along it, within a grab handle's thickness (plus `grab_inset()`).
        let center = border.pos + border.size * 0.5;
        let hit_rect = if vertical {
            Rect { pos: dvec2(center.x - GRAB_THICKNESS * 0.5, border.pos.y), size: dvec2(GRAB_THICKNESS, border.size.y) }
        } else {
            Rect { pos: dvec2(border.pos.x, center.y - GRAB_THICKNESS * 0.5), size: dvec2(border.size.x, GRAB_THICKNESS) }
        };
        self.draw_grab.draw_abs(cx, hit_rect);
        self.border_area = self.draw_grab.area();
        self.button_rects.clear();
        self.button_rects.extend(self.panes.iter().map(|pane| pane.frame.view(cx, ids!(header_buttons)).area().rect(cx)));

        // Each pane gets its own grab handle on the border, so none of them sits where a split meets it.
        self.draw_handle.color = self.divider_color(Divider::Border);
        let mut start = if vertical { border.pos.y } else { border.pos.x };
        for len in pane_lengths(&self.panes, if vertical { border.size.y } else { border.size.x }) {
            let grab_len = GRAB_LEN.min(len * 0.5);
            let mid = start + len * 0.5;
            let grab = if vertical {
                Rect { pos: dvec2(center.x - GRAB_THICKNESS * 0.5, mid - grab_len * 0.5), size: dvec2(GRAB_THICKNESS, grab_len) }
            } else {
                Rect { pos: dvec2(mid - grab_len * 0.5, center.y - GRAB_THICKNESS * 0.5), size: dvec2(grab_len, GRAB_THICKNESS) }
            };
            self.draw_handle.draw_abs(cx, grab);
            start += len;
        }
        for (index, strip) in split_strips(&self.panes, self.side, rect).enumerate() {
            let mid = strip.pos + strip.size * 0.5;
            let grab = if vertical {
                let grab_len = GRAB_LEN.min(strip.size.x * 0.5);
                Rect { pos: dvec2(mid.x - grab_len * 0.5, strip.pos.y), size: dvec2(grab_len, GRAB_THICKNESS) }
            } else {
                let grab_len = GRAB_LEN.min(strip.size.y * 0.5);
                Rect { pos: dvec2(strip.pos.x, mid.y - grab_len * 0.5), size: dvec2(GRAB_THICKNESS, grab_len) }
            };
            self.draw_handle.color = self.divider_color(Divider::Split(index));
            self.draw_handle.draw_abs(cx, grab);
        }
    }

    /// The cursor for dragging the given divider, which runs along our edge or across it.
    fn resize_cursor(&self, divider: Divider) -> MouseCursor {
        if self.side.is_vertical() == matches!(divider, Divider::Border) {
            MouseCursor::ColResize
        } else {
            MouseCursor::RowResize
        }
    }

    /// Extra grab room beside the border, on whichever side has no scroll bar next to it.
    fn grab_inset(&self, slop: f64) -> Inset {
        let mut inset = Inset::default();
        match self.side {
            PaneSide::Left | PaneSide::Right => inset.right = slop,
            PaneSide::Top => inset.top = slop,
            PaneSide::Bottom => inset.bottom = slop,
        }
        inset
    }

    /// Extra grab room beside a split, but not on the left of a vertical split, where the pane's scroll bar is.
    fn split_inset(&self, slop: f64) -> Inset {
        if self.side.is_vertical() {
            Inset::default().with_top(slop).with_bottom(slop)
        } else {
            Inset::default().with_right(slop)
        }
    }

    /// The size of this edge's panes as drawn, which may be less than the size the user chose.
    fn effective_size(&self) -> f64 {
        if self.is_hidden {
            return 0.0;
        }
        self.max_extent.map_or(self.size, |max| self.size.min(max.max(EDGE_MIN_SIZE)))
    }

    /// How far the new pane in `pane_swap` has slid into view, from 0 to 1.
    fn get_swap_progress(&self) -> f64 {
        let fraction = (self.swap_fraction as f64).clamp(0.0, 1.0);
        self.initial_swap_progress + (1.0 - self.initial_swap_progress) * fraction
    }

    /// Writes this edge's size into its own walk, which the parent's flow reads upon its next layout.
    fn apply_walk(&mut self) {
        let shown = 1.0 - (self.slide as f64).clamp(0.0, 1.0);
        let extent = if self.panes.is_empty() { 0.0 } else { self.effective_size() * shown };
        let (width, height) = if self.side.is_vertical() {
            (Size::Fixed(extent), Size::fill())
        } else {
            (Size::fill(), Size::Fixed(extent))
        };
        self.view.walk.width = width;
        self.view.walk.height = height;
    }
}

impl Widget for RoomPaneEdge {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        self.view.handle_event(cx, event, scope);

        // Our dock redraws itself while we're animating.
        if self.animator_handle_event(cx, event).must_redraw() {
            self.apply_walk();
            self.needs_dock_redraw = true;
        }
        if self.is_sliding_out && !self.animator.is_track_animating(id!(panel)) {
            self.is_sliding_out = false;
            self.panes.clear();
            self.pane_swap = None;
            self.apply_walk();
        }
        if self.pane_swap.is_some() && !self.animator.is_track_animating(id!(swap)) {
            self.pane_swap = None;
        }
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, _scope: &mut Scope, walk: Walk) -> DrawStep {
        self.has_panes_drawn = false;
        if self.panes.is_empty() || self.is_hidden {
            return DrawStep::done();
        }
        // The dock hands us our exact rect via our walk.
        cx.begin_turtle(walk, Layout::flow_overlay());
        let rect = cx.turtle().rect();
        let size = self.effective_size();

        // While sliding, the panes stay attached to our inner border (facing the timeline).
        let pane_rect = match self.side {
            PaneSide::Left => Rect { pos: dvec2(rect.pos.x + rect.size.x - size, rect.pos.y), size: dvec2(size, rect.size.y) },
            PaneSide::Right => Rect { pos: rect.pos, size: dvec2(size, rect.size.y) },
            PaneSide::Top => Rect { pos: dvec2(rect.pos.x, rect.pos.y + rect.size.y - size), size: dvec2(rect.size.x, size) },
            PaneSide::Bottom => Rect { pos: rect.pos, size: dvec2(rect.size.x, size) },
        };
        // While sliding, the panes' outer part is clipped at the edge.
        cx.push_clip_rect(rect);

        // The edge's length is divided among its panes by their weights.
        let vertical = self.side.is_vertical();
        let mut start = 0.0;
        for (pane, len) in self.panes.iter().zip(pane_lengths(&self.panes, if vertical { pane_rect.size.y } else { pane_rect.size.x })) {
            let sub = if vertical {
                Rect { pos: dvec2(pane_rect.pos.x, pane_rect.pos.y + start), size: dvec2(pane_rect.size.x, len) }
            } else {
                Rect { pos: dvec2(pane_rect.pos.x + start, pane_rect.pos.y), size: dvec2(len, pane_rect.size.y) }
            };
            start += len;
            let draw_frame = |cx: &mut Cx2d, frame: &WidgetRef, pos: Vec2d| frame.draw_walk_all(cx, &mut Scope::empty(), Walk {
                abs_pos: Some(pos),
                width: Size::Fixed(sub.size.x),
                height: Size::Fixed(sub.size.y),
                ..Walk::default()
            });
            let Some(swap) = self.pane_swap.as_ref().filter(|swap| swap.new_kind == pane.kind) else {
                draw_frame(cx, &pane.frame, sub.pos);
                continue;
            };
            // The new pane slides in from the dock's edge, pushing the old pane towards the timeline,
            // or the other way around when going back.
            let outward = match self.side {
                PaneSide::Left => dvec2(-1.0, 0.0),
                PaneSide::Right => dvec2(1.0, 0.0),
                PaneSide::Top => dvec2(0.0, -1.0),
                PaneSide::Bottom => dvec2(0.0, 1.0),
            };
            let push = outward * if swap.is_going_back { -size } else { size };
            let progress = self.get_swap_progress();
            cx.push_clip_rect(sub);
            draw_frame(cx, &swap.old_frame, sub.pos - push * progress);
            draw_frame(cx, &pane.frame, sub.pos + push * (1.0 - progress));
            cx.pop_clip_rect();
        }

        cx.pop_clip_rect();
        cx.end_turtle_with_area(&mut self.area);
        // The dividers' grab handles stick out over the timeline, so our dock draws them after the timeline.
        self.has_panes_drawn = true;
        DrawStep::done()
    }
}

impl RoomPaneEdgeRef {
    /// See [`RoomPaneEdge::handle_grab_handle_event()`].
    fn handle_grab_handle_event(&self, cx: &mut Cx, event: &Event) -> bool {
        self.borrow_mut().is_some_and(|mut inner| inner.handle_grab_handle_event(cx, event))
    }

    /// The size of this edge's panes across its thin axis.
    fn pane_size(&self) -> f64 {
        self.borrow().map_or(0.0, |inner| inner.effective_size())
    }

    /// Sets the shortest that the given pane can be along this edge.
    fn set_min_length(&self, kind: &RoomPaneKind, min_length: f64) {
        let Some(mut inner) = self.borrow_mut() else { return };
        if let Some(pane) = inner.panes.iter_mut().find(|pane| &pane.kind == kind) {
            pane.min_length = min_length;
        }
    }

    /// See [`RoomPaneEdge::draw_dividers()`].
    fn draw_dividers(&self, cx: &mut Cx2d) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.draw_dividers(cx);
        }
    }

    /// How much of the dock's cross axis this edge wants, ignoring any limit.
    fn wanted_extent(&self) -> f64 {
        self.borrow().map_or(0.0, |inner| if inner.panes.is_empty() { 0.0 } else { inner.size })
    }

    fn set_hidden(&self, is_hidden: bool) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.is_hidden = is_hidden;
        inner.apply_walk();
    }

    fn set_max_extent(&self, max_extent: Option<f64>) {
        let Some(mut inner) = self.borrow_mut() else { return };
        if inner.max_extent != max_extent {
            inner.max_extent = max_extent;
            inner.apply_walk();
        }
    }

    /// Returns whether this edge's size changed such that its dock must redraw, and resets it.
    fn take_redraw_request(&self) -> bool {
        self.borrow_mut().is_some_and(|mut inner| std::mem::take(&mut inner.needs_dock_redraw))
    }

    /// Adds the given pane, sliding it in if this edge had no other panes.
    /// Without a weight of its own, it gets the average weight of this edge's other panes.
    fn add_pane(&self, cx: &mut Cx, kind: RoomPaneKind, frame: WidgetRef, weight: Option<f64>, animate: bool) {
        let Some(mut inner) = self.borrow_mut() else { return };
        let was_empty = inner.panes.is_empty();
        // A sliding-out pane is replaced, and the slide reverses from where it is.
        let was_sliding_out = std::mem::take(&mut inner.is_sliding_out);
        if was_sliding_out {
            inner.panes.clear();
            inner.pane_swap = None;
        }
        inner.panes.retain(|pane| pane.kind != kind);
        let weight = weight.unwrap_or_else(|| match inner.panes.len() {
            0 => 1.0,
            count => inner.panes.iter().map(|pane| pane.weight).sum::<f64>() / count as f64,
        });
        inner.panes.push(EdgePane { kind, frame, weight, min_length: EDGE_MIN_SIZE });
        if was_empty || was_sliding_out {
            if animate {
                if was_empty {
                    inner.animator_cut(cx, ids!(panel.hide));
                }
                inner.animator_play(cx, ids!(panel.show));
            } else {
                inner.animator_cut(cx, ids!(panel.show));
            }
        }
        inner.apply_walk();
    }

    /// Replaces the given old pane with the given new pane in its spot, see [`PaneSwap`].
    fn replace_pane(&self, cx: &mut Cx, old_kind: &RoomPaneKind, kind: RoomPaneKind, frame: WidgetRef, is_going_back: bool) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.initial_swap_progress = match inner.pane_swap.as_ref() {
            Some(swap) if &swap.new_kind == old_kind => 1.0 - inner.get_swap_progress(),
            _ => 0.0,
        };
        let Some(pane) = inner.panes.iter_mut().find(|pane| &pane.kind == old_kind) else { return };
        pane.kind = kind.clone();
        let old_frame = std::mem::replace(&mut pane.frame, frame);
        inner.pane_swap = Some(PaneSwap { new_kind: kind, old_frame, is_going_back });
        inner.animator_cut(cx, ids!(swap.off));
        inner.animator_play(cx, ids!(swap.on));
    }

    /// Removes all panes right away, including one that's sliding out.
    fn clear(&self, cx: &mut Cx) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.panes.clear();
        inner.is_sliding_out = false;
        inner.pane_swap = None;
        inner.drag = None;
        inner.animator_cut(cx, ids!(panel.hide));
        inner.animator_cut(cx, ids!(swap.on));
        inner.apply_walk();
    }

    /// Removes the given pane, sliding it out first if it's this edge's last pane.
    fn remove_pane(&self, cx: &mut Cx, kind: &RoomPaneKind, animate: bool) {
        let Some(mut inner) = self.borrow_mut() else { return };
        if !inner.panes.iter().any(|pane| &pane.kind == kind) {
            return;
        }
        if animate && inner.panes.len() == 1 {
            if !inner.is_sliding_out {
                inner.is_sliding_out = true;
                inner.drag = None;
                inner.animator_play(cx, ids!(panel.hide));
            }
        } else {
            inner.panes.retain(|pane| &pane.kind != kind);
            inner.pane_swap.take_if(|swap| &swap.new_kind == kind);
            if inner.panes.is_empty() {
                inner.is_sliding_out = false;
                inner.animator_cut(cx, ids!(panel.hide));
            }
        }
        inner.apply_walk();
    }

    fn set_side(&self, side: PaneSide) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.side = side;
        inner.apply_walk();
    }

    fn set_size(&self, size: f64) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.size = size.max(EDGE_MIN_SIZE);
        inner.apply_walk();
    }
}

#[cfg(test)]
mod tests_pane_lengths {
    use super::*;

    fn lengths(weights_and_mins: &[(f64, f64)], length: f64) -> Vec<f64> {
        let panes: Vec<EdgePane> = weights_and_mins.iter()
            .map(|&(weight, min_length)| EdgePane { kind: RoomPaneKind::Members, frame: WidgetRef::default(), weight, min_length })
            .collect();
        pane_lengths(&panes, length).collect()
    }

    #[test]
    fn panes_divide_their_edge_by_weight() {
        assert_eq!(lengths(&[(1.0, 60.0), (1.0, 60.0)], 400.0), [200.0, 200.0]);
        assert_eq!(lengths(&[(3.0, 60.0), (1.0, 60.0)], 400.0), [300.0, 100.0]);
    }

    #[test]
    fn a_pane_never_gets_less_than_its_minimum() {
        // Its weight alone would make the first pane 40 long.
        assert_eq!(lengths(&[(1.0, 127.0), (9.0, 127.0)], 400.0), [127.0, 273.0]);
    }

    #[test]
    fn minimums_shrink_to_fit_a_short_edge() {
        assert_eq!(lengths(&[(1.0, 100.0), (9.0, 300.0)], 200.0), [50.0, 150.0]);
    }
}
