//! Room actions shared by the mobile stack header, desktop room tabs, and the hover cards of those tabs.

use makepad_widgets::{makepad_platform::event::finger::TouchState, *};

use matrix_sdk::{RoomState, ruma::OwnedRoomId};
use crate::{
    home::rooms_list::{RoomTombstoned, RoomsListRef},
    profile::user_verification_cache::{UserVerificationStatesUpdated, get_or_fetch_dm_user_verification_state},
    shared::{page_header::{MIN_WIDTH_FOR_FULL_SIZE_TITLE, fit_title}, popup_list::{enqueue_popup_notification, PopupKind}, styles::apply_lavender_button_style, verification_badge::UserVerificationBadgeWidgetExt},
    sliding_sync::{UserPowerLevels, UserPowerLevelsUpdated},
    utils,
};
use super::{membership::{RoomMembershipChanged, get_room_membership}, pane_dock::MIN_WIDTH_FOR_PANES, room_input_bar::min_room_height, room_pane::RoomPaneKind};

// currently there's a fixed number of action buttons,
// but later we'll do that dynamically once we have more features implemented.
const ACTION_COUNT: usize = 5;
const HEADER_HEIGHT: f64 = 45.0;
const BUTTON_SIZE: f64 = 40.0;
const HEADER_BUTTON_GAP: f64 = 2.0;
const HEADER_BUTTON_INSET: f64 = (HEADER_HEIGHT - BUTTON_SIZE) * 0.5;
const BACK_BUTTON_WIDTH: f64 = 56.0;
const BACK_BUTTON_INSET: f64 = 3.0;
const GAP: f64 = 4.0;
/// The space beside the room's name.
const NAME_MARGIN: f64 = 4.0;
/// The widest that the buttons beside the room's name can be in a narrow header, compared to that header.
const MAX_BUTTON_FRACTION: f64 = 0.27;
/// The least height for the expanded buttons, which is enough for three of them above each other.
const MIN_EXPANDED_HEIGHT: f64 = 150.0;

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    // A widget with a shadow effect shared by the mobile stack header and expanded desktop room actions.
    // This is shown right under the stack nav bar or the dock tabs, it should kinda blend it with them
    // on the top, but have a shadow beneath it to look like it's floating over the room timeline below it.
    mod.widgets.RobrixHeaderBackground = mod.draw.DrawQuad {
        color: instance((COLOR_PRIMARY_DARKER))
        color_dither: uniform(1.0)
        gradient_border_horizontal: uniform(0.0)
        gradient_fill_horizontal: uniform(0.0)
        color_2: instance(vec4(-1))

        border_radius: uniform(4.0)
        border_size: uniform(0.0)
        border_color: instance((COLOR_TRANSPARENT))
        border_color_2: instance(vec4(-1))

        shadow_color: instance((COLOR_HEADER_SHADOW))
        shadow_radius: uniform(12.0)
        shadow_offset: uniform(vec2(0.0, 0.0))

        rect_size2: varying(vec2(0))
        rect_size3: varying(vec2(0))
        rect_pos2: varying(vec2(0))
        rect_shift: varying(vec2(0))
        sdf_rect_pos: varying(vec2(0))
        sdf_rect_size: varying(vec2(0))

        vertex: fn() {
            let min_offset = min(self.shadow_offset vec2(0))
            self.rect_size2 = self.rect_size + 2.0*vec2(self.shadow_radius)
            self.rect_size3 = self.rect_size2 + abs(self.shadow_offset)
            self.rect_pos2 = self.rect_pos - vec2(self.shadow_radius) + min_offset
            self.sdf_rect_size = self.rect_size2 - vec2(self.shadow_radius * 2.0 + self.border_size * 2.0)
            self.sdf_rect_pos = -min_offset + vec2(self.border_size + self.shadow_radius)
            self.rect_shift = -min_offset

            return self.clip_and_transform_vertex(self.rect_pos2 self.rect_size3)
        }

        pixel: fn() {
            let sdf = Sdf2d.viewport(self.pos * self.rect_size3)

            let mut fill_color = self.color
            if self.color_2.x > -0.5 {
                let dither = Math.random_2d(self.pos.xy) * 0.04 * self.color_dither
                let dir = if self.gradient_fill_horizontal > 0.5 self.pos.x else self.pos.y
                fill_color = mix(self.color self.color_2 dir + dither)
            }

            let mut stroke_color = self.border_color
            if self.border_color_2.x > -0.5 {
                let dither = Math.random_2d(self.pos.xy) * 0.04 * self.color_dither
                let dir = if self.gradient_border_horizontal > 0.5 self.pos.x else self.pos.y
                stroke_color = mix(self.border_color self.border_color_2 dir + dither)
            }

            // The box reaches one anti-aliasing ramp past each side, so the shadow can't show through its side edges.
            sdf.box(
                self.sdf_rect_pos.x - 1.0 / sdf.aa
                self.sdf_rect_pos.y
                self.sdf_rect_size.x + 2.0 / sdf.aa
                self.sdf_rect_size.y
                max(1.0 self.border_radius)
            )
            if sdf.shape > -1.0 {
                let m = self.shadow_radius
                let o = self.shadow_offset + self.rect_shift
                let v = GaussShadow.rounded_box_shadow(vec2(m) + o self.rect_size2+o self.pos * (self.rect_size3+vec2(m)) self.shadow_radius*0.5 self.border_radius*2.0)
                // Only draw shadow on the bottom half of the view
                let pixel_y = self.pos.y * self.rect_size3.y
                let mid_y = self.sdf_rect_pos.y + self.sdf_rect_size.y * 0.5
                let bottom_mask = smoothstep(mid_y - m * 0.3 mid_y + m * 0.3 pixel_y)
                sdf.clear(self.shadow_color * v * bottom_mask)
            }

            sdf.fill_keep(fill_color)

            if self.border_size > 0.0 {
                sdf.stroke(stroke_color self.border_size)
            }
            return sdf.result
        }
    }

    // An icon-only button that's shown in the room action bar when collapsed in mobile view mode.
    mod.widgets.RoomActionButton = RobrixNeutralIconButton {
        width: 40, height: 40
        padding: 8
        margin: 0
        spacing: 0
        text: ""
        align: Align{x: 0.5, y: 0.5}
        icon_walk: Walk{width: 18, height: 18}
        draw_icon.color: ROOM_NAME_TEXT_COLOR
        draw_bg +: {
            color: (COLOR_TRANSPARENT)
            color_hover: (COLOR_ROOM_ACTION_BUTTON_BG_HOVER)
            color_down: (COLOR_ROOM_ACTION_BUTTON_BG_DOWN)
        }
        draw_text +: {
            color: ROOM_NAME_TEXT_COLOR
            color_hover: ROOM_NAME_TEXT_COLOR
            color_down: ROOM_NAME_TEXT_COLOR
        }
    }

    // the same as above, but for the expanded room action bar, where text is shown next to the button icon.
    let RoomActionTextButton = mod.widgets.RoomActionButton {
        width: Fit{max: "100%"}
        height: Fit, min_height: #(BUTTON_SIZE)
        spacing: 8
        draw_bg +: {
            color: (COLOR_BG_LAVENDER)
            color_hover: (COLOR_BG_LAVENDER_HOVER)
            color_down: (COLOR_BG_LAVENDER_DOWN)
        }
    }

    mod.widgets.RoomActionBar = #(RoomActionBar::register_widget(vm)) {
        width: Fill, height: Fit
        flow: Overlay
        show_bg: true
        draw_bg: mod.widgets.RobrixHeaderBackground {shadow_color: (COLOR_TRANSPARENT)}
        draw_shadow: mod.widgets.RobrixHeaderBackground {
            color: (COLOR_TRANSPARENT)
        }
        shadow_color: (COLOR_HEADER_SHADOW)
        tooltip_bg_color_tombstoned: (COLOR_BG_DANGER_RED_SOLID)

        // A long press on one of these shows its tooltip.
        room_info_button            := mod.widgets.RoomActionButton {enable_long_press: true, draw_icon.svg: ICON_INFO}
        room_threads_button         := mod.widgets.RoomActionButton {enable_long_press: true, draw_icon.svg: ICON_REPLY_IN_THREAD}
        room_pinned_messages_button := mod.widgets.RoomActionButton {enable_long_press: true, draw_icon.svg: ICON_PIN}
        room_members_button         := mod.widgets.RoomActionButton {enable_long_press: true, draw_icon.svg: ICON_MEMBERS}
        // room_settings_button        := mod.widgets.RoomActionButton {enable_long_press: true, draw_icon.svg: ICON_SETTINGS}
        room_invite_button          := mod.widgets.RoomActionButton {enable_long_press: true, draw_icon.svg: ICON_ADD_USER}
        expand_room_actions_button  := mod.widgets.RoomActionButton {
            draw_icon.svg: ICON_CHEVRON_DOWN
            icon_walk: Walk{width: 17, height: 17}
        }
        collapse_room_actions_button := mod.widgets.RoomActionButton {
            draw_icon.svg: ICON_CHEVRON_UP
            icon_walk: Walk{width: 17, height: 17}
        }
        // Clips the expanded buttons as they slide down into view and back up out of it.
        expanded_clip := View {
            width: Fill, height: Fit
            visible: false
            expanded_room_actions := View {
                // In a low window, the buttons scroll. See `max_expanded_height()`.
                width: Fill, height: Fit
                scroll_bars: ScrollBars {
                    show_scroll_x: false
                    show_scroll_y: true
                    scroll_bar_y.drag_scrolling: true
                }
                flow: Flow.Right{wrap: true}
                // Keep the space between buttons (and rows of them) as even as the padding around them.
                spacing: 8
                wrap_spacing: 8
                padding: 8
                room_info_button := RoomActionTextButton {draw_icon.svg: ICON_INFO}
                // room_settings_button := RoomActionTextButton {draw_icon.svg: ICON_SETTINGS}
                room_threads_button := RoomActionTextButton {
                    draw_icon.svg: ICON_REPLY_IN_THREAD
                    icon_walk +: { margin: Inset{top: 1.375, bottom: -1.375} }
                }
                room_members_button := RoomActionTextButton {draw_icon.svg: ICON_MEMBERS}
                room_pinned_messages_button := RoomActionTextButton {draw_icon.svg: ICON_PIN}
                // Invite isn't a toggle, so it's always green like our other invite buttons.
                room_invite_button := RoomActionTextButton {
                    draw_icon.svg: ICON_ADD_USER
                    draw_icon.color: (COLOR_FG_ACCEPT_GREEN)
                    draw_bg +: {
                        color: (COLOR_BG_ACCEPT_GREEN)
                        color_hover: (COLOR_BG_ACCEPT_GREEN_HOVER)
                        color_down: (COLOR_BG_ACCEPT_GREEN_DOWN)
                    }
                    draw_text +: {
                        color: (COLOR_FG_ACCEPT_GREEN)
                        color_hover: (COLOR_FG_ACCEPT_GREEN)
                        color_down: (COLOR_FG_ACCEPT_GREEN)
                    }
                }
            }
        }

        expand: 0.0
        animator: Animator {
            expand: {
                default: @off
                off: AnimatorState{
                    redraw: true
                    from: {all: Forward {duration: 0.25}}
                    ease: Ease.ExpDecay {d1: 0.80, d2: 0.97}
                    apply: { expand: 0.0 }
                }
                on: AnimatorState{
                    redraw: true
                    from: {all: Forward {duration: 0.25}}
                    ease: Ease.ExpDecay {d1: 0.80, d2: 0.97}
                    apply: { expand: 1.0 }
                }
            }
        }
    }

    mod.widgets.RoomActionBarHeader = mod.widgets.RoomActionBar {
        is_desktop_mode: false
        // The stack nav header itself draws the background, not us.
        show_bg: false

        // the `button_container.left_button`` is what StackNavigation uses to find the button by path ID,
        // so we must maintain that exact path name here (we're just overriding its style).
        button_container := View {
            width: 56, height: 45
            align: Align{y: 0.5}
            left_button := mod.widgets.RoomActionButton {
                width: Fill
                enable_long_press: true
                draw_icon.svg: crate_resource("self://resources/icons/back.svg")
                icon_walk: Walk{width: 12, height: 18}
            }
        }
        title_container := View {
            width: Fill, height: 45
            align: Align{y: 0.5}
            cursor: MouseCursor.Hand
            grab_key_focus: false
            dm_verification_badge := UserVerificationBadge { margin: Inset{left: 4} }
            tombstone_icon := mod.widgets.TombstoneIcon { margin: Inset{left: 2} }
            title := Label {
                width: Fill, height: Fit
                margin: Inset{left: #(NAME_MARGIN), right: #(NAME_MARGIN)}
                padding: 0
                align: Align{x: 0.0, y: 0.5}
                text: ""
                text_overflow: TextOverflow.Ellipsis
                max_lines: 1
                draw_text +: {
                    text_style: theme.font_bold {font_size: 12}
                    color: ROOM_NAME_TEXT_COLOR
                }
            }
        }
    }
}

/// Each button's ID, label, and the action it emits when clicked (if any).
///
/// This also defines the ordering of the buttons, from right to left
/// so that buttons don't move around when the bar's width changes.
pub(super) const ACTIONS: [(LiveId, &str, RoomActionBarAction); ACTION_COUNT] = [
    (id!(room_info_button), "Room info", RoomActionBarAction::TogglePane(RoomPaneKind::RoomInfo)),
    // (id!(room_settings_button), "Room settings", RoomActionBarAction::None),
    (id!(room_threads_button), "Threads", RoomActionBarAction::TogglePane(RoomPaneKind::Threads)),
    (id!(room_members_button), "Members", RoomActionBarAction::TogglePane(RoomPaneKind::Members)),
    (id!(room_pinned_messages_button), "Pinned messages", RoomActionBarAction::TogglePane(RoomPaneKind::PinnedMessages)),
    (id!(room_invite_button), "Invite", RoomActionBarAction::Invite),
];

/// Returns whether the user can invite others to the given room.
pub(super) fn can_invite_to_room(cx: &mut Cx, room_id: &OwnedRoomId) -> bool {
    cx.has_global::<RoomsListRef>()
        && cx.get_global::<RoomsListRef>().get_user_power_levels(room_id).is_some_and(UserPowerLevels::can_invite)
}

pub fn show_room_action_placeholder(label: &'static str) {
    // TODO: implement the features for these buttons
    enqueue_popup_notification(
        format!("{label}: not yet implemented."),
        PopupKind::Warning,
        Some(4.0),
    );
}

/// Actions emitted by [`RoomActionBar`].
#[derive(Clone, Debug, Default)]
pub enum RoomActionBarAction {
    /// Emitted after the header is first drawn and whenever its height changes.
    LayoutChanged {
        /// The action bar's height in logical pixels, including any expanded rows.
        new_height: f64,
    },
    /// The user asked to show or hide the given kind of room pane.
    TogglePane(RoomPaneKind),
    /// The user clicked the Invite button.
    Invite,
    #[default]
    None,
}

#[derive(Script, Widget, Animator)]
pub struct RoomActionBar {
    #[source] source: ScriptObjectRef,
    #[deref] view: View,
    #[apply_default] animator: Animator,
    #[live] draw_shadow: DrawQuad,
    #[live] shadow_color: Vec4f,
    #[live] tooltip_bg_color_tombstoned: Vec4f,
    /// Whether we're in desktop view mode (`true`) or mobile view mode (`false`).
    #[live(true)] is_desktop_mode: bool,
    /// Whether the full list of buttons is expanded (or is sliding into view).
    #[rust] is_expanded: bool,
    /// How far the expanded buttons have slid into view: 0 when hidden, 1 when fully shown.
    #[live] expand: f32,
    /// The full height of the expanded buttons, as of when they were last drawn.
    #[rust] expanded_height: f64,
    /// The layout we last drew, so we know when it needs to be redrawn.
    ///
    /// This is: `(width, is_desktop_mode, whether expanded buttons are shown, num buttons in header)`.
    #[rust] latest_layout: Option<(f64, bool, bool, usize)>,
    /// The header height we last broadcast.
    #[rust] latest_header_height: Option<f64>,
    #[rust] redraw_next_frame: NextFrame,
    #[rust] icon_tooltip: RoomActionTooltip,
    #[rust] tombstone_tooltip: RoomActionTooltip,
    /// The kinds of room panes that are shown, whose buttons are highlighted.
    #[rust] shown_panes: Vec<RoomPaneKind>,
    /// The shown panes whose buttons were last highlighted, or `None` if they must be highlighted again.
    #[rust] highlighted_panes: Option<Vec<RoomPaneKind>>,
    /// The room beneath this header, whose DM user's verification state we show before its name.
    #[rust] room_id: Option<OwnedRoomId>,
    /// Whether the user can invite others to `room_id`, which shows the Invite button.
    #[rust] can_invite: bool,
}

impl ScriptHook for RoomActionBar {
    fn on_after_apply(&mut self, _vm: &mut ScriptVm, apply: &Apply, _scope: &mut Scope, _value: ScriptValue) {
        // Our animator applies every frame of a slide, which doesn't change our layout.
        if apply.is_animate() || apply.as_default().is_some() {
            return;
        }
        self.latest_layout = None;
        self.highlighted_panes = None;
        if apply.is_reload() {
            self.latest_header_height = None;
        }
    }
}

impl Widget for RoomActionBar {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        if self.redraw_next_frame.is_event(event).is_some() {
            self.redraw(cx);
        }
        if !self.is_desktop_mode
            && let Event::Actions(actions) = event
            && actions.iter().any(|a| a.downcast_ref::<UserVerificationStatesUpdated>().is_some()
                || a.downcast_ref::<RoomTombstoned>().is_some())
        {
            self.redraw(cx);
        }
        if self.animator_handle_event(cx, event).must_redraw() {
            self.redraw(cx);
            // Report our height for this frame before we're drawn,
            // so that the content beneath us moves along with us in the same frame.
            if !self.is_desktop_mode && self.expanded_height > 0.0 {
                let height = self.header_height(cx);
                self.emit_height_change(cx, height);
            }
        }
        if !self.is_desktop_mode && matches!(event, Event::VirtualKeyboard(_)) {
            let height = self.header_height(cx);
            if self.emit_height_change(cx, height) {
                self.redraw(cx);
            }
        }
        if !self.is_desktop_mode {
            // This is lazy, as the tooltip only looks at the buttons for the few events that can show it.
            // A long press on the back button shows the nav history menu instead of a tooltip,
            // and the tooltip only looks at actions for a long press.
            let is_actions = matches!(event, Event::Actions(_));
            let buttons = ACTIONS.iter()
                .map(|(id, label, _)| (self.view.child(*id), *label))
                .chain(std::iter::once_with(|| (self.view.child(id!(button_container)).child(id!(left_button)), "Back"))
                    .filter(|_| !is_actions)
                );
            self.icon_tooltip.handle_event(cx, event, buttons, TooltipPosition::Bottom);
            let tombstone_icon = std::iter::once_with(|| self.view.child(id!(title_container)).child(id!(tombstone_icon)));
            self.tombstone_tooltip.handle_tombstone_icons_event(cx, event, tombstone_icon, self.tooltip_bg_color_tombstoned);
        }
        self.view.handle_event(cx, event, scope);
        if let Event::Actions(actions) = event {
            if !self.is_desktop_mode && (self.view.button(cx, ids!(expand_room_actions_button)).clicked(actions)
                || self.view.button(cx, ids!(collapse_room_actions_button)).clicked(actions))
            {
                self.set_expanded(cx, !self.is_expanded, true);
            }
            if !self.is_desktop_mode {
                let title_container = self.view.child(id!(title_container));
                let tombstone_icon = title_container.child(id!(tombstone_icon));
                // A touchscreen can't hover over the tombstone icon, so a tap or long press on it shows its tooltip.
                let is_on_tombstone_icon = |abs| tombstone_icon.visible() && tombstone_icon.area().clipped_rect(cx).contains(abs);
                match actions.find_widget_action(title_container.widget_uid()).map(|action| action.cast::<ViewAction>()) {
                    Some(ViewAction::FingerUp(fe)) if fe.is_over && fe.is_primary_hit() && fe.was_tap() => {
                        if is_on_tombstone_icon(fe.abs) {
                            self.tombstone_tooltip.show_tombstone_icon_tooltip(cx, &tombstone_icon, self.tooltip_bg_color_tombstoned);
                        } else {
                            cx.widget_action(self.widget_uid(), RoomActionBarAction::TogglePane(RoomPaneKind::RoomInfo));
                        }
                    }
                    Some(ViewAction::FingerLongPress(fe)) if is_on_tombstone_icon(fe.abs) => {
                        utils::long_press_feedback(cx);
                        self.tombstone_tooltip.show_tombstone_icon_tooltip(cx, &tombstone_icon, self.tooltip_bg_color_tombstoned);
                    }
                    _ => {}
                }
            }
            for (id, label, action) in ACTIONS {
                if self.view.button(cx, &[id]).clicked(actions)
                    || self.view.button(cx, &[id!(expanded_room_actions), id]).clicked(actions)
                {
                    // A pane covers a narrow room, so the buttons would only be in the way after going back from it.
                    if matches!(action, RoomActionBarAction::TogglePane(_))
                        && self.latest_layout.is_some_and(|(width, ..)| width < MIN_WIDTH_FOR_PANES)
                    {
                        self.set_expanded(cx, false, false);
                    }
                    match action {
                        RoomActionBarAction::None => show_room_action_placeholder(label),
                        action => cx.widget_action(self.widget_uid(), action),
                    }
                }
            }
            for action in actions {
                if let Some(UserPowerLevelsUpdated { room_id, user_power_levels }) = action.downcast_ref()
                    && self.room_id.as_ref() == Some(room_id)
                {
                    self.set_can_invite(cx, user_power_levels.can_invite());
                }
                // We can't invite anyone to a room that we aren't in anymore.
                if let Some(RoomMembershipChanged { room_id }) = action.downcast_ref()
                    && self.room_id.as_ref() == Some(room_id)
                    && get_room_membership(cx, room_id).is_some_and(|m| m.state != RoomState::Joined)
                {
                    self.set_can_invite(cx, false);
                }
            }
        }
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, mut walk: Walk) -> DrawStep {
        if !self.is_desktop_mode && self.header_height(cx) == 0.0 {
            if self.emit_height_change(cx, 0.0) {
                self.redraw_next_frame = cx.new_next_frame();
            }
            return DrawStep::done();
        }
        if self.highlighted_panes.as_ref() != Some(&self.shown_panes) {
            self.highlight_shown_panes(cx);
        }
        let bar_rect = cx.peek_walk_turtle(walk);
        let width = (bar_rect.size.x - self.view.layout.padding.left - self.view.layout.padding.right).max(0.0);
        let inline = if !self.is_desktop_mode {
            let shown_width = |view: &View| if view.visible { view.walk.width.to_fixed().unwrap_or(0.0) + view.walk.margin.width() } else { 0.0 };
            let dm_verification_state = self.room_id.as_ref()
                .and_then(|room_id| get_or_fetch_dm_user_verification_state(cx, room_id));
            let badge = self.view.user_verification_badge(cx, ids!(title_container.dm_verification_badge));
            badge.show_state(cx, dm_verification_state);
            let badge_width = badge.borrow().map_or(0.0, |badge| shown_width(&badge));
            let is_tombstoned = self.room_id.as_ref().is_some_and(|room_id|
                cx.has_global::<RoomsListRef>() && cx.get_global::<RoomsListRef>().is_room_tombstoned(room_id)
            );
            let tombstone_icon = self.view.child(id!(title_container)).child(id!(tombstone_icon));
            tombstone_icon.set_visible(cx, is_tombstoned);
            let tombstone_width = tombstone_icon.as_view().borrow().map_or(0.0, |icon| shown_width(&icon));
            let title = self.view.label(cx, ids!(title_container.title));
            let title_width = title.borrow().map(|title| {
                utils::unwrapped_text_width(cx, &title.draw_text, &title.text()) + 2.0 * NAME_MARGIN
            }).unwrap_or(width);
            let num_actions = ACTIONS.iter().filter(|(_, _, action)| self.shows_action(action)).count();
            inline_count(width, badge_width + tombstone_width + title_width, num_actions)
        } else {
            // in desktop view mode, the dock tabs only show the expand/collapse button.
            0
        };
        let show_expanded = self.shows_expanded();
        let state = (width, self.is_desktop_mode, show_expanded, inline);
        if self.latest_layout != Some(state) {
            self.update_layout(cx, width, inline, show_expanded);
            self.latest_layout = Some(state);
        }
        if show_expanded {
            let max_height = self.max_expanded_height(cx, bar_rect.pos.y, width);
            self.apply_expand(cx, max_height);
        }
        walk.height = self.view.walk.height;
        let step = self.view.draw_walk(cx, scope, walk);
        if step.is_done() {
            if show_expanded {
                let height = self.view.view(cx, ids!(expanded_room_actions)).area().rect(cx).size.y;
                // Buttons drawn before their height was known were hidden, so show them now.
                if height > 0.0 && self.expanded_height <= 0.0 {
                    self.redraw_next_frame = cx.new_next_frame();
                }
                self.expanded_height = height;
            }
            let height = self.view.area().rect(cx).size.y;
            if !self.is_desktop_mode && self.emit_height_change(cx, height) {
                // Issue another redraw for the whole stack nav widget so the room content
                // (in the stack nav body) is properly drawn below the header.
                self.redraw_next_frame = cx.new_next_frame();
            }
        }
        step
    }
}

impl RoomActionBar {
    /// Expands or collapses the full list of buttons, optionally sliding them in or out.
    ///
    /// Any button whose room pane is shown will be colored-in/highlighted.
    fn highlight_shown_panes(&mut self, cx: &mut Cx) {
        for (id, _, action) in ACTIONS {
            let RoomActionBarAction::TogglePane(kind) = action else { continue };
            let mut button = self.view.button(cx, &[id]);
            let mut expanded_button = self.view.button(cx, &[id!(expanded_room_actions), id]);
            let is_shown = self.shown_panes.contains(&kind);
            apply_lavender_button_style(cx, &mut expanded_button, is_shown);
            if is_shown {
                apply_lavender_button_style(cx, &mut button, true);
            } else {
                script_apply_eval!(cx, button, {
                    draw_bg +: {
                        color: (mod.widgets.COLOR_TRANSPARENT)
                        color_hover: (mod.widgets.COLOR_ROOM_ACTION_BUTTON_BG_HOVER)
                        color_down: (mod.widgets.COLOR_ROOM_ACTION_BUTTON_BG_DOWN)
                    }
                    draw_icon +: { color: (mod.widgets.ROOM_NAME_TEXT_COLOR) }
                });
            }
        }
        self.highlighted_panes = Some(self.shown_panes.clone());
    }

    fn set_expanded(&mut self, cx: &mut Cx, expanded: bool, animate: bool) {
        self.is_expanded = expanded;
        if expanded {
            self.view(cx, ids!(expanded_room_actions)).set_scroll_pos(cx, Vec2d::default());
        }
        match (animate, expanded) {
            (true, true) => self.animator_play(cx, ids!(expand.on)),
            (true, false) => self.animator_play(cx, ids!(expand.off)),
            (false, true) => self.animator_cut(cx, ids!(expand.on)),
            (false, false) => self.animator_cut(cx, ids!(expand.off)),
        }
        self.latest_layout = None;
        self.redraw_next_frame = cx.new_next_frame();
        self.redraw(cx);
    }

    fn set_can_invite(&mut self, cx: &mut Cx, can_invite: bool) {
        if self.can_invite != can_invite {
            self.can_invite = can_invite;
            self.latest_layout = None;
            self.redraw(cx);
        }
    }

    /// Every action's button is shown, except for Invite if the user can't invite others.
    fn shows_action(&self, action: &RoomActionBarAction) -> bool {
        self.can_invite || !matches!(action, RoomActionBarAction::Invite)
    }

    /// Returns our height in mobile view mode, or 0 while the soft keyboard leaves too little room for both us
    /// and the message input below us, e.g., on a phone that's held sideways.
    fn header_height(&self, cx: &Cx) -> f64 {
        let height = HEADER_HEIGHT + self.expanded_height * self.expand as f64;
        let keyboard_height = cx.keyboard.virtual_keyboard_height();
        let screen_size = cx.display_context.screen_size;
        let room_height = screen_size.y - cx.display_context.safe_area_insets.top - height - keyboard_height;
        if keyboard_height > 0.0 && room_height < min_room_height(screen_size.x) { 0.0 } else { height }
    }

    /// Emits a `LayoutChanged` action if our height changed, which the mobile `HomeScreen`
    /// handles by moving the content beneath this header (e.g., the room screen) to below it.
    ///
    /// Returns whether it was emitted.
    fn emit_height_change(&mut self, cx: &mut Cx, height: f64) -> bool {
        if self.latest_header_height.is_some_and(|h| (h - height).abs() <= 0.5) {
            return false;
        }
        self.latest_header_height = Some(height);
        cx.widget_action(self.widget_uid(), RoomActionBarAction::LayoutChanged { new_height: height });
        true
    }

    /// Whether the expanded buttons are shown, including while they slide out of view.
    fn shows_expanded(&self) -> bool {
        self.is_expanded || self.expand > 0.001
    }

    /// Slides the expanded buttons down from under the top of their clip, which grows to fit them.
    fn apply_expand(&mut self, cx: &mut Cx, max_height: f64) {
        let is_sliding = self.expand < 1.0;
        // Until we know how tall the buttons are, hide them rather than show them all at once.
        let visible = if is_sliding { self.expanded_height * self.expand as f64 } else { 0.0 };
        if let Some(mut clip) = self.view.view(cx, ids!(expanded_clip)).borrow_mut() {
            clip.walk.height = if is_sliding { Size::Fixed(visible) } else { Size::fit() };
        }
        if let Some(mut buttons) = self.view.view(cx, ids!(expanded_room_actions)).borrow_mut() {
            buttons.walk.margin.top = if is_sliding { visible - self.expanded_height } else { 0.0 };
            buttons.walk.height = Size::Fit { min: None, max: Some(FitBound::Abs(max_height)) };
        }
    }

    /// Returns how tall the expanded buttons can get before they scroll, if we're at the given `y` position.
    ///
    /// The message input stays in view below them, unless the window is too low for that.
    fn max_expanded_height(&self, cx: &Cx, y: f64, width: f64) -> f64 {
        let header_height = if self.is_desktop_mode { 0.0 } else { HEADER_HEIGHT };
        let height = cx.display_context.screen_size.y - cx.display_context.safe_area_insets.bottom - y - header_height;
        let height_above_input = height - min_room_height(width);
        if height_above_input >= MIN_EXPANDED_HEIGHT { height_above_input } else { height.max(0.0) }
    }

    fn update_layout(&mut self, cx: &mut Cx, width: f64, inline: usize, show_overflow: bool) {
        self.icon_tooltip.hide(cx);
        self.tombstone_tooltip.hide(cx);
        self.view.show_bg = self.is_desktop_mode && show_overflow;
        self.view.walk.height = if show_overflow {
            Size::Fit { min: None, max: None }
        } else {
            Size::Fixed(if self.is_desktop_mode { 0.0 } else { HEADER_HEIGHT })
        };
        let expanded_clip = self.view.view(cx, ids!(expanded_clip));
        expanded_clip.set_visible(cx, show_overflow);
        let overflow_y = if self.is_desktop_mode { 0.0 } else { HEADER_HEIGHT };
        if let Some(mut clip) = expanded_clip.borrow_mut() {
            clip.walk.width = Size::Fixed(width);
            clip.walk.margin.top = overflow_y;
        }
        let expanded_room_actions = self.view.view(cx, ids!(expanded_room_actions));
        self.view.view(cx, ids!(button_container)).set_visible(cx, !self.is_desktop_mode);
        self.view.view(cx, ids!(title_container)).set_visible(cx, !self.is_desktop_mode);
        self.view.button(cx, ids!(expand_room_actions_button)).set_visible(cx, !self.is_desktop_mode && !self.is_expanded);
        self.view.button(cx, ids!(collapse_room_actions_button)).set_visible(cx, !self.is_desktop_mode && self.is_expanded);

        if !self.is_desktop_mode {
            let is_narrow = width < MIN_WIDTH_FOR_FULL_SIZE_TITLE;
            let button_size = BUTTON_SIZE.min(width * MAX_BUTTON_FRACTION);
            if let Some(mut title) = self.view.label(cx, ids!(title_container.title)).borrow_mut() {
                fit_title(&mut title, width);
                let margin = if is_narrow { 0.0 } else { NAME_MARGIN };
                title.walk.margin.left = margin;
                title.walk.margin.right = margin;
            }
            // Inline action buttons can only use any space that's leftover after the room name.
            let (back_button_width, gap) = if is_narrow { (button_size, 0.0) } else { (BACK_BUTTON_WIDTH, GAP) };
            let title_x = BACK_BUTTON_INSET + back_button_width + gap;
            let toggle_x = (width - HEADER_BUTTON_INSET - button_size).max(0.0);
            let title_width = (toggle_x - HEADER_BUTTON_GAP - title_x - inline as f64 * (BUTTON_SIZE + HEADER_BUTTON_GAP)).max(0.0);
            place(cx, &self.view.widget(cx, ids!(button_container)), BACK_BUTTON_INSET, 0.0, back_button_width, HEADER_HEIGHT);
            place(cx, &self.view.widget(cx, ids!(title_container)), title_x, 0.0, title_width, HEADER_HEIGHT);
            for toggle in [id!(expand_room_actions_button), id!(collapse_room_actions_button)] {
                place(cx, &self.view.widget(cx, &[toggle]), toggle_x, (HEADER_HEIGHT - button_size) * 0.5, button_size, button_size);
            }
        }

        // The index of each shown button, which skips over any hidden ones.
        let mut index = 0;
        for (id, label, action) in ACTIONS.iter() {
            let is_shown = self.shows_action(action);
            let button = self.view.widget(cx, &[*id]);
            let in_header_row = is_shown && !self.is_desktop_mode && index < inline;
            button.set_visible(cx, in_header_row);
            let expanded_button = expanded_room_actions.widget(cx, &[*id]);
            expanded_button.set_visible(cx, is_shown && show_overflow);
            expanded_button.set_text(cx, label);
            if in_header_row {
                let slots_after = index + 2;
                let x = width - HEADER_BUTTON_INSET - slots_after as f64 * (BUTTON_SIZE + HEADER_BUTTON_GAP) + HEADER_BUTTON_GAP;
                place(cx, &button, x, HEADER_BUTTON_INSET, BUTTON_SIZE, BUTTON_SIZE);
            }
            index += is_shown as usize;
        }
    }
}

/// Reserve space for the full room name and the always-visible expand/collapse button.
fn inline_count(width: f64, title_width: f64, num_actions: usize) -> usize {
    let available = width - BACK_BUTTON_INSET - HEADER_BUTTON_INSET - BACK_BUTTON_WIDTH - GAP;
    let action_width = BUTTON_SIZE + HEADER_BUTTON_GAP;
    (((available - action_width - title_width.ceil()).max(0.0) / action_width) as usize).min(num_actions)
}

fn place(cx: &mut Cx, widget: &WidgetRef, x: f64, y: f64, width: f64, height: f64) {
    // A button's walk is private, so only a view's walk can be set directly.
    if let Some(mut view) = widget.as_view().borrow_mut() {
        view.walk.width = Size::Fixed(width);
        view.walk.height = Size::Fixed(height);
        view.walk.margin.left = x;
        view.walk.margin.top = y;
        return;
    }
    let mut widget = widget.clone();
    script_apply_eval!(cx, widget, {
        width: #(width), height: #(height)
        margin: mod.prelude.widgets.Inset{left: #(x), top: #(y)}
    });
}

impl RoomActionBarRef {
    /// Sets the room beneath this header, so it can show the verification state of that room's DM user
    /// and only show the Invite button if the user can invite others to that room.
    pub fn set_room_id(&self, cx: &mut Cx, room_id: Option<OwnedRoomId>) {
        let Some(mut inner) = self.borrow_mut() else { return };
        let can_invite = room_id.as_ref().is_some_and(|room_id| can_invite_to_room(cx, room_id));
        inner.room_id = room_id;
        inner.set_can_invite(cx, can_invite);
        inner.redraw(cx);
    }

    pub fn set_shown_panes(&self, cx: &mut Cx, shown_panes: Vec<RoomPaneKind>) {
        let Some(mut inner) = self.borrow_mut() else { return };
        if inner.shown_panes != shown_panes {
            inner.shown_panes = shown_panes;
            inner.redraw(cx);
        }
    }

    pub fn draw_shadow(&self, cx: &mut Cx2d, room_rect: Rect) {
        if let Some(mut inner) = self.borrow_mut()
            && inner.view.visible && inner.is_desktop_mode && inner.shows_expanded()
        {
            let rect = inner.view.area().rect(cx);
            // Fade the shadow in and out along with the slide.
            let color = inner.shadow_color;
            let alpha = color.w * inner.expand.clamp(0.0, 1.0);
            inner.draw_shadow.set_dyn_instance(cx, id!(shadow_color), &[color.x, color.y, color.z, alpha]);
            cx.push_clip_rect(room_rect);
            inner.draw_shadow.draw_abs(cx, rect);
            cx.pop_clip_rect();
        }
    }

    /// See [`RoomActionBar::set_expanded()`].
    pub fn set_expanded(&self, cx: &mut Cx, expanded: bool, animate: bool) {
        if let Some(mut inner) = self.borrow_mut() { inner.set_expanded(cx, expanded, animate); }
    }

    pub fn is_expanded(&self) -> bool {
        self.borrow().is_some_and(|inner| inner.is_expanded)
    }
}

const TOMBSTONED_ROOM_TOOLTIP: &str = "This room has been replaced by a newer one.";
/// The icons that mark tombstoned rooms are small, so their tooltip's callout stays a few pixels away from them.
const TOMBSTONED_ROOM_TOOLTIP_GAP: f64 = 4.0;

/// This uses the main top-level app's tooltip but doesn't consume hits.
#[derive(Default)]
pub(crate) struct RoomActionTooltip {
    hovered: Option<WidgetUid>,
}

impl RoomActionTooltip {
    pub fn hide(&mut self, cx: &mut Cx) {
        if let Some(uid) = self.hovered.take() {
            cx.widget_action(uid, TooltipAction::HoverOut);
        }
    }

    pub fn handle_event(
        &mut self,
        cx: &mut Cx,
        event: &Event,
        buttons: impl IntoIterator<Item = (WidgetRef, &'static str)>,
        position: TooltipPosition,
    ) -> bool {
        // A button with a text label doesn't need a tooltip.
        let icon_buttons = buttons.into_iter().filter(|(button, _)| button.text().is_empty());
        self.handle_event_with_text_buttons(cx, event, icon_buttons, position)
    }

    /// Like [`Self::handle_event()`], but also for buttons whose text isn't a label, like an emoji that acts as their icon.
    pub fn handle_event_with_text_buttons(
        &mut self,
        cx: &mut Cx,
        event: &Event,
        buttons: impl IntoIterator<Item = (WidgetRef, &'static str)>,
        position: TooltipPosition,
    ) -> bool {
        self.handle_event_with_options(cx, event, buttons, CalloutTooltipOptions { position, ..Default::default() }, 0.0)
    }

    /// Like [`Self::handle_event()`], but for the icons that mark tombstoned rooms, with the given tooltip background.
    pub fn handle_tombstone_icons_event(
        &mut self,
        cx: &mut Cx,
        event: &Event,
        icons: impl IntoIterator<Item = WidgetRef>,
        bg_color: Vec4,
    ) -> bool {
        // An icon can't be long-pressed like a button, so its owner shows this for a tap or long press instead.
        if let Event::Actions(_) = event {
            return self.hovered.is_some();
        }
        let icons = icons.into_iter().map(|icon| (icon, TOMBSTONED_ROOM_TOOLTIP));
        self.handle_event_with_options(cx, event, icons, tombstone_tooltip_options(bg_color), TOMBSTONED_ROOM_TOOLTIP_GAP)
    }

    /// Shows the tooltip of the given icon that marks a tombstoned room, e.g., when it's tapped or long-pressed.
    pub fn show_tombstone_icon_tooltip(&mut self, cx: &mut Cx, icon: &WidgetRef, bg_color: Vec4) {
        let rect = icon.area().clipped_rect(cx);
        self.show(cx, icon.widget_uid(), TOMBSTONED_ROOM_TOOLTIP, rect, tombstone_tooltip_options(bg_color), TOMBSTONED_ROOM_TOOLTIP_GAP);
    }

    /// Like [`Self::handle_event()`], but shows the tooltip with the given options, `gap` pixels away from its target.
    fn handle_event_with_options(
        &mut self,
        cx: &mut Cx,
        event: &Event,
        buttons: impl IntoIterator<Item = (WidgetRef, &'static str)>,
        options: CalloutTooltipOptions,
        gap: f64,
    ) -> bool {
        // determine which tab is being hovered over, and get its target info:
        // `(tab widget uid, tab text, tab area's rect)`.
        let target = match event {
            Event::Actions(actions) => {
                let target = buttons.into_iter().find_map(|(button, text)| {
                    let rect = button.area().clipped_rect(cx);
                    // Unlike `as_button()`, this also works for widgets that wrap a button.
                    let action = actions.find_widget_action(button.widget_uid());
                    (button.visible()
                        && matches!(action.cast(), ButtonAction::LongPressed)
                        && rect.size.x > 0.0 && rect.size.y > 0.0
                    )
                    .then_some((button.widget_uid(), text, rect))
                });
                if target.is_none() { return self.hovered.is_some(); }
                // A long press shows the tooltip.
                utils::long_press_feedback(cx);
                target
            }
            Event::MouseMove(mouse) if event.pointer_claimed_area().is_empty()
                && cx.fingers.first_mouse_button.is_none() => {
                buttons.into_iter().find_map(|(button, text)| {
                    let rect = button.area().clipped_rect(cx);
                    (button.visible()
                        && rect.size.x > 0.0 && rect.size.y > 0.0 && rect.contains(mouse.abs))
                        .then_some((button.widget_uid(), text, rect))
                })
            }
            // A finger being lifted right after a long press shouldn't dismiss the tooltip
            // that was just opened by that same long press. Only a NEW touch should dismiss it.
            Event::TouchUpdate(touch)
                if !touch.touches.iter().any(|t| matches!(t.state, TouchState::Start)) =>
            {
                return self.hovered.is_some();
            }
            Event::MouseMove(_) | Event::MouseLeave(_) | Event::MouseDown(_) | Event::MouseUp(_)
            | Event::Scroll(_) | Event::TouchUpdate(_) | Event::KeyDown(_) | Event::BackPressed { .. }
            | Event::WindowLostFocus(_) | Event::WindowGeomChange(_) | Event::ClearHover => None,
            _ => return self.hovered.is_some(),
        };
        match target {
            Some((uid, text, rect)) => self.show(cx, uid, text, rect, options, gap),
            None => self.hide(cx),
        }
        self.hovered.is_some()
    }

    /// Shows the tooltip for the widget with the given uid, `gap` pixels away from its `rect`, unless it's already shown.
    fn show(&mut self, cx: &mut Cx, uid: WidgetUid, text: &str, rect: Rect, options: CalloutTooltipOptions, gap: f64) {
        if self.hovered == Some(uid) {
            return;
        }
        self.hide(cx);
        self.hovered = Some(uid);
        cx.widget_action(uid, TooltipAction::HoverIn {
            text: text.into(),
            widget_rect: rect.add_margin(dvec2(gap, gap)),
            options,
        });
    }
}

fn tombstone_tooltip_options(bg_color: Vec4) -> CalloutTooltipOptions {
    CalloutTooltipOptions { bg_color: Some(bg_color), position: TooltipPosition::Bottom, ..Default::default() }
}
