use std::borrow::Cow;
use makepad_widgets::*;
use matrix_sdk::ruma::{OwnedRoomId, RoomId};

use crate::{
    room::RoomAvatar,
    settings::app_preferences::{AppPreferencesGlobal, ShowLatestMessagePreview},
    shared::{
    avatar::{AvatarRef, AvatarWidgetExt},
        context_menu::ContextMenuClosed,
        hover_highlight::handle_hover_hit,
        html_or_plaintext::{HtmlOrPlaintextRef, HtmlOrPlaintextWidgetExt}, unread_badge::{UnreadBadgeRef, UnreadBadgeWidgetExt as _},
    },
    utils::{self, relative_format}
};

use super::rooms_list::{InvitedRoomInfo, InviterInfo, JoinedRoomInfo};

/// Rooms list rows at or below this width only show the room's avatar.
pub(crate) const ONLY_ICON_MAX_WIDTH: f64 = 90.0;
/// Rooms list rows at or below this width show the avatar and name, but no message preview,
/// unless the user wants something else, see [`ShowLatestMessagePreview`].
pub(crate) const ICON_AND_NAME_MAX_WIDTH: f64 = 200.0;

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*


    mod.widgets.RoomName = Label {
        width: Fill, height: Fit
        flow: Flow.Right{wrap: false},
        padding: 0,
        max_lines: 1
        text_overflow: Ellipsis
        draw_text +: {
            color: (ROOM_NAME_TEXT_COLOR),
            text_style: USERNAME_TEXT_STYLE { font_size: 10. }
        }
        text: "[Room name unknown]"
    }

    mod.widgets.RoomsListEntryTimestamp = Label {
        padding: Inset{top: 1},
        width: Fit, height: Fit
        flow: Flow.Right{wrap: false},
        draw_text +: {
            color: (TIMESTAMP_TEXT_COLOR)
            text_style: TIMESTAMP_TEXT_STYLE { font_size: 7.5 }
        }
    }

    mod.widgets.RoomsListEntryContent = set_type_default() do #(RoomsListEntryContent::register_widget(vm)) {

        flow: Right,
        spacing: 10,
        padding: 10,
        width: Fill, height: Fit
        cursor: MouseCursor.Default,

        room_name_color: (ROOM_NAME_TEXT_COLOR)
        timestamp_color: (TIMESTAMP_TEXT_COLOR)
        preview_text_color: (COLOR_ROOM_PREVIEW_TEXT)
        preview_code_bg_color: (COLOR_ROOM_PREVIEW_CODE_BG)
        preview_link_color: (COLOR_LINK)
        selected_text_color: (COLOR_TEXT_ON_ACCENT)
        selected_code_bg_color: (COLOR_ROOM_PREVIEW_CODE_BG_SELECTED)
        tombstone_color: (COLOR_FG_DANGER_RED)

        show_bg: true
        draw_bg +: {
            active: instance(0.0)
            hover: instance(0.0)
            color: instance(COLOR_TRANSPARENT)
            color_hover: instance(COLOR_LIST_ITEM_BG_HOVER)
            color_selected: instance(COLOR_ACTIVE_PRIMARY)
            color_selected_hover: instance(COLOR_ACTIVE_PRIMARY_HOVER)
            border_color: instance(COLOR_TRANSPARENT)
            border_size: uniform(0.0)
            border_radius: uniform(4.0)
            border_inset: uniform(vec4(0.0))

            get_color: fn() -> vec4 {
                return mix(
                    mix(self.color, self.color_hover, self.hover),
                    mix(self.color_selected, self.color_selected_hover, self.hover),
                    self.active
                )
            }

            pixel: fn() {
                let sdf = Sdf2d.viewport(self.pos * self.rect_size)
                sdf.box(
                    self.border_inset.x + self.border_size,
                    self.border_inset.y + self.border_size,
                    self.rect_size.x - (self.border_inset.x + self.border_inset.z + self.border_size * 2.0),
                    self.rect_size.y - (self.border_inset.y + self.border_inset.w + self.border_size * 2.0),
                    max(1.0, self.border_radius)
                )
                sdf.fill_keep(self.get_color())
                if self.border_size > 0.0 {
                    sdf.stroke(self.border_color, self.border_size)
                }
                return sdf.result;
            }
        }
        animator: Animator{
            selected: {
                default: @off
                off: AnimatorState{
                    from: {all: Snap}
                    apply: {
                        draw_bg: {active: 0.0}
                    }
                }
                on: AnimatorState{
                    from: {all: Snap}
                    apply: {
                        draw_bg: {active: 1.0}
                    }
                }
            }
            bg_hover: {
                default: @off
                off: AnimatorState{
                    from: {all: Snap}
                    apply: {
                        draw_bg: {hover: 0.0}
                    }
                }
                on: AnimatorState{
                    from: {all: Snap}
                    apply: {
                        draw_bg: {hover: 1.0}
                    }
                }
            }
        }
    }

    // A room's avatar with its unread badge and tombstone icon on the avatar's top-right corner.
    mod.widgets.RoomsListEntryAvatar = View {
        width: 36, height: 36
        flow: Overlay
        // Don't clip (cut-off) the unread badge's glow
        clip_x: false, clip_y: false

        avatar := Avatar { width: Fill, height: Fill }
        View {
            width: Fill, height: Fill
            align: Align{x: 1.0, y: 0.0}
            clip_x: false, clip_y: false
            tombstone_icon := mod.widgets.TombstoneIcon {
                margin: Inset{top: -3, right: -4}
                show_bg: true
                draw_bg +: {
                    color: (COLOR_PRIMARY_DARKER)
                    // The icon is just a thin ring, so we put a solid circle behind it to stand out on the avatar.
                    pixel: fn() {
                        let sdf = Sdf2d.viewport(self.pos * self.rect_size)
                        sdf.circle(self.rect_size.x * 0.5, self.rect_size.y * 0.5, self.rect_size.x * 0.5 - 1.0)
                        sdf.fill(self.color)
                        return sdf.result
                    }
                }
            }
            unread_badge := UnreadBadge {
                margin: Inset{top: -4, right: -8}
            }
        }
    }

    mod.widgets.RoomsListEntry = #(RoomsListEntry::register_widget(vm)) {
        flow: Down, height: Fit

        // Wrap the RoomsListEntryContent in an AdaptiveView to change the displayed content
        // (and its layout) based on the available space in the sidebar,
        // and on when the user wants a preview of each room's latest message.
        adaptive_preview := AdaptiveView {
            height: Fit

            OnlyIcon := mod.widgets.RoomsListEntryContent {
                padding: Inset{top: 6, bottom: 6}
                align: Align{x: 0.5}
                has_name_tooltip: true
                mod.widgets.RoomsListEntryAvatar {}
            }
            IconAndName := mod.widgets.RoomsListEntryContent {
                padding: Inset{top: 6, bottom: 6, left: 5, right: 5}
                align: Align{y: 0.5}
                has_name_tooltip: true
                mod.widgets.RoomsListEntryAvatar {}
                room_name := mod.widgets.RoomName {}
            }
            // There's no timestamp here, since it would leave too little room for the name.
            NarrowPreview := mod.widgets.RoomsListEntryContent {
                padding: Inset{top: 10, bottom: 10, left: 5, right: 5}
                has_name_tooltip: true
                mod.widgets.RoomsListEntryAvatar {}
                View {
                    flow: Down
                    width: Fill, height: 56
                    spacing: 3
                    room_name := mod.widgets.RoomName {}
                    preview := mod.widgets.MessagePreview {
                        margin: Inset{ top: 2.5 }
                    }
                }
            }
            FullPreview := mod.widgets.RoomsListEntryContent {
                padding: 10
                avatar := Avatar {}
                View {
                    flow: Down
                    width: Fill, height: 56
                    align: Align{ x: 0.0, y: 0.0 }
                    // Don't clip (cut-off) the unread badge's glow
                    clip_x: false, clip_y: false
                    spacing: 3

                    top := View {
                        width: Fill, height: Fit,
                        spacing: 3,
                        flow: Right,
                        room_name := mod.widgets.RoomName {}
                        timestamp := mod.widgets.RoomsListEntryTimestamp { }
                    }

                    bottom := View {
                        width: Fill, height: Fill,
                        spacing: 2,
                        flow: Right,
                        // Don't clip (cut-off) the unread badge's glow
                        clip_x: false, clip_y: false
                        preview := mod.widgets.MessagePreview {
                            margin: Inset{ top: 2.5 }
                        }
                        View {
                            width: Fit, height: Fit
                            align: Align{ x: 1.0 }
                            // Don't clip the unread badge's glow off the top/bottom.
                            clip_x: false, clip_y: false
                            unread_badge := UnreadBadge {}
                            tombstone_icon := mod.widgets.TombstoneIcon {}
                        }
                    }
                }
            }
        }
    }
}

/// An entry in the rooms list.
#[derive(Script, Widget)]
pub struct RoomsListEntry {
    #[deref] view: View,

    /// The most recently applied app preference for showing a preview of the latest message.
    #[rust] applied_show_latest_message_preview: ShowLatestMessagePreview,
}

impl ScriptHook for RoomsListEntry {
    fn on_after_new(&mut self, vm: &mut ScriptVm) {
        vm.with_cx_mut(|cx| {
            let show_latest_message_preview = cx.global::<AppPreferencesGlobal>().0.show_latest_message_preview;
            self.set_adaptive_variant_selector(cx, show_latest_message_preview);
        })
    }
}

/// Widget actions that are emitted by a RoomsListEntry.
#[derive(Clone, Default, Debug)]
pub enum RoomsListEntryAction {
    /// This RoomsListEntry was primary-clicked or tapped.
    PrimaryClicked { room_id: OwnedRoomId, is_touch: bool },
    /// This RoomsListEntry was right-clicked or long-pressed.
    SecondaryClicked(OwnedRoomId, DVec2),
    #[default]
    None,
}

impl RoomsListEntry {
    fn set_adaptive_variant_selector(&mut self, cx: &mut Cx, show_latest_message_preview: ShowLatestMessagePreview) {
        self.view
            .adaptive_view(cx, ids!(adaptive_preview))
            .set_variant_selector(move |_cx, parent_size| match (parent_size.x, show_latest_message_preview) {
                (width, _) if width <= ONLY_ICON_MAX_WIDTH => id!(OnlyIcon),
                (_, ShowLatestMessagePreview::Never) => id!(IconAndName),
                (width, _) if width > ICON_AND_NAME_MAX_WIDTH => id!(FullPreview),
                (_, ShowLatestMessagePreview::Always) => id!(NarrowPreview),
                (_, ShowLatestMessagePreview::Automatic) => id!(IconAndName),
            });
        self.applied_show_latest_message_preview = show_latest_message_preview;
    }
}

impl Widget for RoomsListEntry {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        self.view.handle_event(cx, event, scope);
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        // The AdaptiveView only picks a layout again once its size changes or it gets a new selector.
        let show_latest_message_preview = cx.global::<AppPreferencesGlobal>().0.show_latest_message_preview;
        if show_latest_message_preview != self.applied_show_latest_message_preview {
            self.set_adaptive_variant_selector(cx, show_latest_message_preview);
        }
        self.view.draw_walk(cx, scope, walk)
    }
}

#[derive(Script, Widget, Animator)]
pub struct RoomsListEntryContent {
    #[source] source: ScriptObjectRef,
    #[deref] view: View,
    #[apply_default] animator: Animator,

    #[live] room_name_color: Vec4f,
    #[live] timestamp_color: Vec4f,
    #[live] preview_text_color: Vec4f,
    #[live] preview_code_bg_color: Vec4f,
    #[live] preview_link_color: Vec4f,
    #[live] selected_text_color: Vec4f,
    #[live] selected_code_bg_color: Vec4f,
    #[live] tombstone_color: Vec4f,
    /// Whether hovering over us shows the room's name in a tooltip, if we don't show all of it.
    #[live] has_name_tooltip: bool,

    #[rust] room_id: Option<OwnedRoomId>,
    #[rust] room_name: String,
    #[rust] is_name_tooltip_shown: bool,

    /// `true` while a context menu that we opened is being shown, which keeps us highlighted.
    #[rust] is_context_menu_open: bool,
    /// Whether this entry currently shows an invited (not joined) room.
    #[rust] is_invited: bool,

    /// The preview colors that were last drawn for this entry.
    /// * Some(true): this entry was last drawn as selected.
    /// * Some(false): this entry was last drawn as not selected.
    /// * None: this entry hasn't been drawn yet.
    #[rust] last_selection_drawn: Option<bool>,

    /// The avatar content that was last drawn for this room.
    #[rust] last_avatar: Option<RoomAvatar>,

    /// The child widgets we set on every draw, looked up once since the whole list redraws while it scrolls.
    #[rust] child_refs: Option<EntryChildRefs>,
}

struct EntryChildRefs {
    avatar: AvatarRef,
    room_name: LabelRef,
    timestamp: LabelRef,
    latest_message: HtmlOrPlaintextRef,
    unread_badge: UnreadBadgeRef,
    tombstone_icon: ViewRef,
}

impl ScriptHook for RoomsListEntryContent {
    fn on_after_apply(&mut self, _vm: &mut ScriptVm, apply: &Apply, _scope: &mut Scope, _value: ScriptValue) {
        // A reapply resets the preview colors to their DSL defaults, so we must set them again.
        if apply.is_reload() {
            self.last_selection_drawn = None;
            self.child_refs = None;
        }
    }
}

impl Widget for RoomsListEntryContent {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        if self.animator_handle_event(cx, event).must_redraw() {
            self.redraw(cx);
        }

        if self.is_context_menu_open
            && let Event::Actions(actions) = event
            && actions.iter().any(|a| a.downcast_ref::<ContextMenuClosed>().is_some())
        {
            self.is_context_menu_open = false;
        }

        // We handle hits on this widget first to ensure that any clicks on it
        // will just select the room, rather than resulting in a click on any child view
        // within the RoomsListEntry content itself, such as links or avatars.
        if let Some(room_id) = self.room_id.clone() {
            let uid = self.widget_uid();
            let area = self.view.area();
            let claim_before = event.pointer_claimed_area();
            let hit = handle_hover_hit(self, cx, event, area, claim_before, self.is_context_menu_open);
            // TODO: Invited rooms have no context menu, so don't emit secondary clicks.
            //       We should add a context menu for invited rooms.
            match hit {
                Hit::FingerHoverIn(_) if self.has_name_tooltip && !self.room_name.is_empty() => {
                    // The icon-only layout has no name label, and the other one might have cut the name off.
                    let name_label = self.child_refs(cx).room_name.clone();
                    let is_name_cut_off = name_label.borrow().is_none_or(|label| {
                        let row = area.rect(cx);
                        let max_width = row.pos.x + row.size.x - self.view.layout.padding.right - label.area().rect(cx).pos.x;
                        utils::unwrapped_text_width(cx, &label.draw_text, &self.room_name) > max_width + 1.0
                    });
                    if is_name_cut_off {
                        cx.widget_action(uid, TooltipAction::HoverIn {
                            text: self.room_name.clone(),
                            widget_rect: area.rect(cx),
                            options: CalloutTooltipOptions {
                                position: TooltipPosition::Right,
                                ..Default::default()
                            },
                        });
                        self.is_name_tooltip_shown = true;
                    }
                }
                Hit::FingerHoverOut(_) => self.hide_name_tooltip(cx),
                Hit::FingerDown(fe) => {
                    self.hide_name_tooltip(cx);
                    if !fe.device.is_touch() {
                        cx.set_key_focus(area);
                    }
                    if !self.is_invited && fe.device.mouse_button().is_some_and(|b| b.is_secondary()) {
                        self.is_context_menu_open = true;
                        self.animator_play(cx, ids!(bg_hover.on));
                        cx.widget_action(
                            uid,
                            RoomsListEntryAction::SecondaryClicked(room_id, fe.abs),
                        );
                    }
                }
                Hit::FingerLongPress(fe) if !self.is_invited => {
                    // A long press can't be a scroll, so we take the key focus now,
                    // and closing the menu gives it back to us instead of to the rooms filter.
                    cx.set_key_focus(area);
                    self.is_context_menu_open = true;
                    self.animator_play(cx, ids!(bg_hover.on));
                    utils::long_press_feedback(cx);
                    cx.widget_action(
                        uid,
                        RoomsListEntryAction::SecondaryClicked(room_id, fe.abs),
                    );
                }
                Hit::FingerUp(fe) if fe.is_over && fe.is_primary_hit() && fe.was_tap() => {
                    cx.widget_action(
                        uid,
                        RoomsListEntryAction::PrimaryClicked { room_id, is_touch: fe.is_touch() },
                    );
                }
                _ => { }
            }
        }

        self.view.handle_event(cx, event, scope);
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        if let Some(joined_room_info) = scope.props.get::<JoinedRoomInfo>() {
            self.set_room(cx, joined_room_info.room_name_id.room_id(), false);
            self.draw_joined_room(cx, joined_room_info);
        } else if let Some(invited_room_info) = scope.props.get::<InvitedRoomInfo>() {
            self.set_room(cx, invited_room_info.room_name_id.room_id(), true);
            self.draw_invited_room(cx, invited_room_info);
        }

        self.view.draw_walk(cx, scope, walk)
    }
}

impl RoomsListEntryContent {
    fn set_room(&mut self, cx: &mut Cx, room_id: &RoomId, is_invited: bool) {
        // If the room ID changed, reset any UI state that belongs to the previous room.
        if self.room_id.as_deref() != Some(room_id) {
            self.is_context_menu_open = false;
            self.animator_cut(cx, ids!(bg_hover.off));
            self.hide_name_tooltip(cx);
            self.room_id = Some(room_id.to_owned());
        }
        self.is_invited = is_invited;
    }

    /// Shows the given room name, and keeps it for our name tooltip.
    fn set_room_name(&mut self, cx: &mut Cx, name: &str) {
        self.child_refs(cx).room_name.set_text(cx, name);
        if self.room_name != name {
            self.room_name.clear();
            self.room_name.push_str(name);
        }
    }

    fn hide_name_tooltip(&mut self, cx: &mut Cx) {
        if self.is_name_tooltip_shown {
            self.is_name_tooltip_shown = false;
            cx.widget_action(self.widget_uid(), TooltipAction::HoverOut);
        }
    }

    fn child_refs(&mut self, cx: &mut Cx) -> &EntryChildRefs {
        self.child_refs.get_or_insert_with(|| EntryChildRefs {
            avatar: self.view.avatar(cx, ids!(avatar)),
            room_name: self.view.label(cx, ids!(room_name)),
            timestamp: self.view.label(cx, ids!(timestamp)),
            latest_message: self.view.html_or_plaintext(cx, ids!(latest_message)),
            unread_badge: self.view.unread_badge(cx, ids!(unread_badge)),
            tombstone_icon: self.view.view(cx, ids!(tombstone_icon)),
        })
    }

    /// Populates this RoomsListEntry with info about a joined room.
    pub fn draw_joined_room(
        &mut self,
        cx: &mut Cx,
        room_info: &JoinedRoomInfo,
    ) {
        // Note: in general, we must always set all fields in case a rooms list entry widget
        // was re-used by the portal list, to avoid showing any old content for a different entry.
        self.set_room_name(cx, &room_info.room_name_id.display());
        let child_refs = self.child_refs(cx);
        if let Some(latest) = room_info.latest.as_ref() {
            child_refs.timestamp.set_text(cx, latest.timestamp.and_then(relative_format).as_deref().unwrap_or(""));
            let should_show_media = match &latest.sender {
                Some(sender) => room_info.media_rules.should_show_media_from(cx, sender),
                None => room_info.media_rules.should_show_others_media(cx),
            };
            child_refs.latest_message.show_message_html(cx, &latest.text, should_show_media);
        } else {
            child_refs.timestamp.set_text(cx, "");
            child_refs.latest_message.show_plaintext(cx, "[No recent messages]");
        }

        child_refs.unread_badge.update_counts(
            room_info.is_marked_unread,
            room_info.num_unread_mentions,
            room_info.num_unread_messages,
        );
        self.draw_common(cx, &room_info.room_avatar, room_info.is_selected);
        // Show tombstone icon if the room is tombstoned
        self.child_refs(cx).tombstone_icon.set_visible(cx, room_info.is_tombstoned);
    }

    /// Populates this RoomsListEntry with info about an invited room.
    pub fn draw_invited_room(
        &mut self,
        cx: &mut Cx,
        room_info: &InvitedRoomInfo,
    ) {
        let name = room_info.room_name_id.display();
        let name = match room_info.is_space {
            true => Cow::Owned(format!("[Space] {name}")),
            false => name,
        };
        self.set_room_name(cx, &name);
        let child_refs = self.child_refs(cx);
        // Hide the timestamp field, and use the latest message field to show the inviter.
        child_refs.timestamp.set_text(cx, "");
        let inviter_string = match &room_info.inviter_info {
            Some(InviterInfo { user_id, display_name: Some(dn), .. }) => format!("Invited by <b>{}</b> ({})", htmlize::escape_text(dn), htmlize::escape_text(user_id.as_str())),
            Some(InviterInfo { user_id, .. }) => format!("Invited by {}", htmlize::escape_text(user_id.as_str())),
            None => String::from("You were invited"),
        };
        child_refs.latest_message.show_html(cx, &inviter_string);
        // an invite cannot ever be tombstoned
        child_refs.tombstone_icon.set_visible(cx, false);
        child_refs.unread_badge.update_counts(false, 1, 0);

        self.draw_common(cx, &room_info.room_avatar, room_info.is_selected);
    }

    /// Populates the widgets common to both invited and joined rooms list entries.
    pub fn draw_common(
        &mut self,
        cx: &mut Cx,
        room_avatar: &RoomAvatar,
        is_selected: bool,
    ) {
        let avatar_ref = self.child_refs(cx).avatar.clone();
        avatar_ref.set_is_invite(self.is_invited);
        // Only redraw the avatar if it changed
        if self.last_avatar.as_ref() != Some(room_avatar) {
            // Avatars in a RoomsListEntry shouldn't be clickable.
            avatar_ref.show_room(cx, room_avatar, None);
            self.last_avatar = Some(room_avatar.clone());
        }

        self.update_latest_event_colors(cx, is_selected);
    }

    /// Updates styling of the latest event preview based on whether the room is selected or not.
    pub fn update_latest_event_colors(&mut self, cx: &mut Cx, is_selected: bool) {
        // Link colors must be re-applied on every draw because the HTML's link widgets
        // get created dynamically during the draw walk.
        //
        // * If selected, set link color to None so links inherit the font_color (white)
        //   for better contrast against the selected background（blue).
        // * If not selected, restore the default blue link color.
        let link_color = if is_selected { None } else { Some(self.preview_link_color) };
        self.child_refs(cx).latest_message.set_link_color(cx, link_color);

        // Skip redrawing if nothing changed.
        if self.last_selection_drawn == Some(is_selected) {
            return;
        }
        self.last_selection_drawn = Some(is_selected);

        let message_text_color;
        let room_name_color;
        let timestamp_color;
        let code_bg_color;
        let tombstone_color;

        if is_selected {
            message_text_color = self.selected_text_color;
            room_name_color = self.selected_text_color;
            timestamp_color = self.selected_text_color;
            code_bg_color = self.selected_code_bg_color;
            // Red doesn't stand out against the selected blue, so the icon takes the text color instead.
            tombstone_color = self.selected_text_color;
        } else {
            message_text_color = self.preview_text_color;
            room_name_color = self.room_name_color;
            timestamp_color = self.timestamp_color;
            code_bg_color = self.preview_code_bg_color;
            tombstone_color = self.tombstone_color;
        }

        // Toggle the background color via the animator (handles selected/deselected bg).
        self.animator_toggle(cx, is_selected, Animate::No, ids!(selected.on), ids!(selected.off));

        // Update the text colors for the room name and timestamp.
        let child_refs = self.child_refs(cx);
        child_refs.room_name.set_text_color(cx, room_name_color);
        child_refs.timestamp.set_text_color(cx, timestamp_color);
        let mut tombstone_icon = child_refs.tombstone_icon.widget(cx, ids!(icon));
        script_apply_eval!(cx, tombstone_icon, { draw_icon +: { color: #(tombstone_color) } });

        // Update text colors for the latest message preview (both HTML and plaintext variants).
        if let Some(mut html) = self.view.html(cx, ids!(latest_message.html_view.html)).borrow_mut() {
            html.set_font_color(cx, message_text_color);
            html.set_code_color(cx, code_bg_color);
            html.set_quote_bg_color(cx, code_bg_color);
        }
        self.view.label(cx, ids!(latest_message.plaintext_view.pt_label))
            .set_text_color(cx, message_text_color);
    }
}
