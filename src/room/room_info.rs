//! A view of a room's details, e.g., its avatar, topic, and member count, with buttons for common actions.
//! It subscribes to its room's info itself, so it can be docked within a RoomScreen or popped out.

use std::borrow::Cow;

use makepad_widgets::*;
use matrix_sdk::{
    notification_settings::RoomNotificationMode,
    room::RoomMemberRole,
    ruma::{
        MilliSecondsSinceUnixEpoch, OwnedRoomAliasId, OwnedRoomId, OwnedServerName, OwnedUserId, RoomVersionId,
        events::room::{guest_access::GuestAccess, history_visibility::HistoryVisibility, join_rules::JoinRule},
    },
};

use crate::{
    app::AppStateAction,
    home::{
        invite_modal::InviteModalAction,
        rooms_list::{RoomAvatarUpdated, RoomsListRef},
    },
    moderation::ReportTarget,
    moderation_modal::{ModerationModalAction, ModerationRequest},
    profile::{
        user_profile::{ShowUserProfileAction, UserProfile, UserProfileAndRoomId},
        user_verification_cache::{UserVerificationStatesUpdated, get_or_fetch_dm_user_verification_state},
    },
    room::{pane_dock::FRAME_PADDING, room_badges::{RoomSettings, show_badge}},
    settings::app_preferences::AppPreferencesGlobal,
    shared::{
        avatar::{AvatarState, AvatarWidgetExt, AvatarWidgetRefExt},
        collapsible_html::CollapsibleHtmlWidgetExt,
        context_menu::BUTTON_HEIGHT,
        popup_list::{PopupKind, enqueue_popup_notification},
        underlined_button::UnderlinedButtonWidgetRefExt,
        verification_badge::UserVerificationBadgeWidgetExt,
    },
    sliding_sync::{MatrixRequest, RoomDataKind, TimelineEndpointsRecreated, UserPowerLevels, UserPowerLevelsUpdated, current_user_id, submit_async_request},
    utils::{RoomNameId, unix_time_millis_to_datetime},
};
use super::{
    BasicRoomDetails, PredecessorRoomDetails, RoomAvatar,
    message_list::RoomDataSubscription, room_action_bar::RoomActionTooltip, room_members_list::RoomMembersChanged, room_pane::RoomPaneKind, room_topic::RoomTopic,
};

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    let RoomInfoButton = mod.widgets.ContextMenuButton {
        height: Fit, min_height: #(BUTTON_HEIGHT)
        padding: Inset{left: 10, right: 27, top: 9, bottom: 9}
        // Our arrow is within the right padding.
        max_side_padding: 27
        draw_text +: { max_lines: 2 }
        draw_bg +: {
            // This is 0.0 if the user turned off highlighting items on hover.
            highlight_on_hover: instance(1.0)
            // We fade the hover color by its own alpha, since mix()ing it with a transparent
            // background pulls it toward black, which flashes darker as it fades out.
            pixel: fn() {
                let sdf = Sdf2d.viewport(self.pos * self.rect_size)
                sdf.box(0.0, 0.0, self.rect_size.x, self.rect_size.y, self.border_radius)
                let hover_color = vec4(self.color_hover.xyz, self.color_hover.w * self.hover * self.highlight_on_hover)
                sdf.fill(mix(hover_color, self.color_down, self.down))
                return sdf.result
            }
        }
    }

    let RoomInfoPaneButton = View {
        width: Fill, height: Fit
        flow: Overlay
        align: Align{x: 1.0, y: 0.5}
    }

    let RoomInfoPaneArrow = Icon {
        margin: Inset{right: 12}
        icon_walk: Walk{width: 7, height: 12}
        draw_icon +: {
            svg: crate_resource("self://resources/icons/forward.svg")
            color: (COLOR_TEXT_SUBTLE)
        }
    }

    // A row like the ones above, but with a toggle at its end, which a click anywhere on the row flips.
    let RoomInfoToggle = mod.widgets.RobrixSettingsToggle {
        width: Fill, height: Fit, min_height: #(BUTTON_HEIGHT)
        flow: Flow.Right{wrap: true, row_align: RowAlign.Center}
        align: Align{x: 0, y: 0.5}
        margin: 0
        padding: Inset{left: 5, right: 51, top: 9, bottom: 9}
        spacing: 0
        // The icon is in the middle of this space, which goes to the text instead if the row is very narrow.
        icon_walk: Walk{width: "clamp(0px, (100% - 83px) * 10000, 28px)", height: 18, margin: Inset{right: 5}}
        label_walk: Walk{width: Fill, height: Fit}
        draw_icon +: { color: (COLOR_TEXT_BODY) }
        draw_text +: {
            max_lines: 2, text_overflow: TextOverflow.Ellipsis
            text_style: REGULAR_TEXT {font_size: 11}
            color: (COLOR_TEXT_BODY)
            color_hover: (COLOR_TEXT_BODY)
            color_down: (COLOR_TEXT_BODY)
            color_focus: (COLOR_TEXT_BODY)
            color_active: (COLOR_TEXT_BODY)
        }
        draw_bg +: {
            // As high as the icon.
            size: 18.0
            row_color_hover: uniform((COLOR_FLOATING_ITEM_BG_HOVER))
            row_color_down: uniform((COLOR_CONTEXT_MENU_ITEM_BG_DOWN))
            highlight_on_hover: instance(1.0)
            pixel: fn() {
                let sdf = Sdf2d.viewport(self.pos * self.rect_size)
                sdf.box(0.0, 0.0, self.rect_size.x, self.rect_size.y, 4.0)
                let hover_color = vec4(self.row_color_hover.xyz, self.row_color_hover.w * self.hover * self.highlight_on_hover)
                sdf.fill(mix(hover_color, self.row_color_down, self.down))
                // The toggle ends where the arrows of the rows above do.
                let toggle = self.draw_toggle(self.rect_size.x - self.size * 1.6 - 12.0)
                return toggle + sdf.result * (1.0 - toggle.w)
            }
        }
    }

    // Makes an outlined badge in the given color, which does something once it's clicked.
    let make_clickable_badge = |tone| UnderlinedButton {
        margin: 0
        padding: Inset{top: 9, bottom: 9, left: 14, right: 14}
        spacing: 0
        enable_long_press: true
        draw_bg +: {
            border_size: 1.0
            border_radius: 9.0
            color: (COLOR_PRIMARY)
            color_hover: (COLOR_FLOATING_ITEM_BG_HOVER)
            color_down: (COLOR_CONTEXT_MENU_ITEM_BG_DOWN)
            border_color: tone
            border_color_hover: tone
            border_color_down: tone
        }
        draw_text +: {
            text_style: REGULAR_TEXT {font_size: 9}
            // The longest possible address (255 bytes) takes up to 16 lines on a phone.
            max_lines: 16, text_overflow: TextOverflow.Ellipsis
            color: tone
            color_hover: tone
            color_down: tone
        }
        // The icon goes in the left padding, where the other badges have an emoji, so there's always room for it.
        icon_walk: Walk{width: 13, height: 13, margin: Inset{left: -17.25, right: 4.25, top: 0.6}}
        wrap_label: false
        flow: Flow.Right{wrap: true}
        draw_icon.color: tone
    }

    // Opens the older room that a room replaced, from the top of its timeline or from its Room Info pane.
    mod.widgets.OlderRoomButton = RobrixIconButton {
        visible: false
        width: Fit{max: FitBound.Rel{base: Base.Parent, factor: 1.0}}
        margin: 0
        flow: Flow.Right{wrap: true}
        // The text wraps to fit between the paddings without counting the icon, so the icon goes in the left padding.
        padding: Inset{top: 10, bottom: 10, left: 36, right: 15}
        draw_icon.svg: (ICON_JUMP)
        icon_walk: Walk{width: 16, height: 16, margin: Inset{left: -25, right: -1}}
        // A fit-width label only wraps once it has a max number of lines.
        draw_text +: { max_lines: 3, text_overflow: TextOverflow.Ellipsis }
        text: "View messages in older room"
    }

    mod.widgets.RoomInfoView = #(RoomInfoView::register_widget(vm)) {
        width: Fill, height: Fill
        flow: Down

        room_info_scroll := ScrollYView {
            width: Fill, height: Fill
            flow: Down, spacing: 2
            // This has the right padding instead of the pane, so its scroll bar sits at the pane's edge.
            padding: Inset{right: #(FRAME_PADDING)}

            room_header := View {
                width: Fill, height: Fit
                flow: Down, spacing: 8
                align: Align{x: 0.5, y: 0}
                padding: Inset{top: 4, bottom: 10}

                room_avatar_box := View {
                    width: 56, height: 56
                    flow: Overlay
                    align: Align{x: 1.0, y: 0.0}
                    room_avatar := mod.widgets.ClickToShowAvatar {
                        width: Fill, height: Fill
                        text_view +: {
                            text +: {
                                draw_text +: { text_style: TITLE_TEXT {font_size: 18} }
                            }
                        }
                    }
                    dm_verification_badge := UserVerificationBadge { width: 18, height: 18 }
                }

                room_name := Label {
                    width: Fill, height: Fit
                    align: Align{x: 0.5, y: 0}
                    flow: Flow.Right{wrap: true}
                    draw_text +: {
                        text_style: TITLE_TEXT {font_size: 14}
                        color: (ROOM_NAME_TEXT_COLOR)
                    }
                    text: ""
                }

                // Copies the address once it's clicked.
                room_alias := UnderlinedButton {
                    width: Fill, height: Fit
                    margin: Inset{top: -6, bottom: 5}
                    padding: Inset{top: 4, bottom: 4, left: 0, right: 0}, spacing: 0
                    flow: Flow.Right{wrap: true}
                    icon_walk: Walk{width: 0, height: 0}
                    label_walk: Walk{width: Fill, height: Fit}
                    label_align: Align{x: 0.5, y: 0}
                    enable_long_press: true
                    draw_bg +: {
                        color: (COLOR_TRANSPARENT)
                        color_hover: (COLOR_FLOATING_ITEM_BG_HOVER)
                        color_down: (COLOR_CONTEXT_MENU_ITEM_BG_DOWN)
                    }
                    draw_text +: {
                        text_style: TITLE_TEXT {font_size: 10}
                        shrink_to_fit: false
                        color: (COLOR_TEXT_BODY)
                        color_hover: (COLOR_TEXT_BODY)
                        color_down: (COLOR_TEXT_BODY)
                    }
                }

                room_topic := CollapsibleHtml {
                    margin: Inset{top: 4}
                    align: Align{x: 0.5, y: 0}
                    html +: {
                        align: Align{x: 0.5, y: 0.5}
                        font_size: 10.5
                        font_color: (MESSAGE_TEXT_COLOR)
                    }
                }

                older_room_button := mod.widgets.OlderRoomButton {}
            }

            mod.widgets.PaneItemDivider { margin: Inset{right: 6, bottom: 6, left: 6} }

            members := RoomInfoPaneButton {
                button := RoomInfoButton {
                    draw_icon.svg: (ICON_MEMBERS)
                    text: "Members"
                }
                RoomInfoPaneArrow {}
            }
            pinned_messages := RoomInfoPaneButton {
                button := RoomInfoButton {
                    draw_icon.svg: (ICON_PIN)
                    text: "Pinned messages"
                }
                RoomInfoPaneArrow {}
            }
            threads := RoomInfoPaneButton {
                button := RoomInfoButton {
                    draw_icon.svg: (ICON_REPLY_IN_THREAD)
                    icon_walk +: { margin: Inset{top: 1.125, bottom: -1.125} }
                    text: "Threads"
                }
                RoomInfoPaneArrow {}
            }

            mod.widgets.PaneItemDivider { margin: 6 }

            favorite := RoomInfoToggle {
                draw_icon.svg: (ICON_STAR)
                text: "Favorite"
            }
            low_priority := RoomInfoToggle {
                draw_icon.svg: (ICON_ARROW_DOWN)
                text: "Low priority"
            }

            notifications_label := Label {
                width: Fill, height: Fit
                // A Label's padding counts twice, so this lines its text up with the dropdown's text.
                padding: Inset{left: 9, top: 4}
                draw_text +: {
                    text_style: REGULAR_TEXT {font_size: 10}
                    color: (COLOR_TEXT_SUBTLE)
                }
                text: "Notifications"
            }
            notification_mode_dropdown := mod.widgets.RobrixSettingsDropDown {
                width: Fill {max: 320}
                margin: Inset{left: 6, top: 4, right: 6, bottom: 12}
                popup_min_width: 220
            }

            room_actions := View {
                width: Fill, height: Fit
                flow: Down, spacing: 10
                padding: Inset{left: 6, top: 4, bottom: 10}
                copy_link_button := RobrixIconButton {
                    padding: Inset{top: 10, bottom: 10, left: 12, right: 15}
                    margin: 0
                    draw_icon.svg: (ICON_LINK)
                    icon_walk: Walk{width: 16, height: 16, margin: Inset{left: -1, right: -1}}
                    text: "Copy Link to Room"
                }
                invite_button := RobrixPositiveIconButton {
                    padding: Inset{top: 10, bottom: 10, left: 12, right: 15}
                    margin: 0
                    draw_icon.svg: (ICON_ADD_USER)
                    icon_walk: Walk{width: 16, height: 16, margin: Inset{left: -2, right: -1}}
                    text: "Invite"
                }
                report_button := RobrixNegativeIconButton {
                    padding: Inset{top: 10, bottom: 10, left: 12, right: 15}
                    margin: 0
                    draw_icon.svg: (ICON_FLAG)
                    icon_walk: Walk{width: 16, height: 16, margin: Inset{left: -1, right: -1}}
                    text: "Report Room"
                }
                leave_button := RobrixNegativeIconButton {
                    padding: Inset{top: 10, bottom: 10, left: 12, right: 15}
                    margin: 0
                    draw_icon.svg: (ICON_LOGOUT)
                    icon_walk: Walk{width: 16, height: 16, margin: Inset{left: -1, right: -1}}
                    text: "Leave Room"
                }
            }

            more_details := View {
                visible: false
                width: Fill, height: Fit
                flow: Down, spacing: 6
                padding: Inset{left: 6, right: 6, bottom: 12}

                mod.widgets.PaneItemDivider { margin: Inset{bottom: 6} }
                badges := mod.widgets.RoomBadges {}
                // The user's own role, the room's creator, the spaces that it's in,
                // and its other addresses besides the one at the top.
                clickable_badges := FlatList {
                    width: Fill, height: Fit
                    flow: Flow.Right{wrap: true}, spacing: 6, wrap_spacing: 6
                    scroll_bars: ScrollBars { show_scroll_x: false, show_scroll_y: false }
                    own_role := make_clickable_badge(COLOR_TEXT_PURPLE)
                    created := make_clickable_badge(COLOR_ACTIVE_PRIMARY_DARKER)
                    space := View {
                        width: Fit, height: Fit
                        flow: Overlay
                        button := make_clickable_badge(COLOR_ACTIVE_PRIMARY_DARKER) {
                            // The view around it is only as wide as this, so the list limits its width instead.
                            width: Fit{max: FitBound.Rel{base: Base.Full, factor: 1.0}}
                            padding.left: 32
                        }
                        avatar := Avatar {
                            width: 17, height: 17
                            margin: Inset{left: 10, top: 7.6}
                            text_view +: { text +: { draw_text +: { text_style: REGULAR_TEXT {font_size: 7} } } }
                        }
                    }
                    address := make_clickable_badge(COLOR_TEXT_BODY) {
                        padding: Inset{top: 7.8, bottom: 10.2, left: 32, right: 14}
                        icon_walk +: { margin +: {top: 1.8, bottom: -1.8} }
                        draw_icon.svg: (ICON_COPY)
                        // An address can be one very long word, which is easier to read if it breaks.
                        draw_text.shrink_to_fit: false
                    }
                }
            }
        }
    }
}

pub(crate) const NOTIFICATION_MODES: [(Option<RoomNotificationMode>, &str); 4] = [
    (None, "Default"),
    (Some(RoomNotificationMode::AllMessages), "All messages"),
    (Some(RoomNotificationMode::MentionsAndKeywordsOnly), "Mentions and keywords"),
    (Some(RoomNotificationMode::Mute), "Mute"),
];

#[derive(Clone, Debug, PartialEq)]
pub struct RoomInfoDetails {
    pub topic: Option<RoomTopic>,
    /// The room's canonical alias, or else its first alternative alias.
    pub alias: Option<OwnedRoomAliasId>,
    pub is_encrypted: Option<bool>,
    /// This is 0 if we don't know the number yet.
    pub num_joined_members: u64,
    /// The older room that this room replaced, if this room is the newer version of an upgraded room.
    pub predecessor_room: Option<PredecessorRoomDetails>,
    pub num_pinned_messages: usize,
    pub is_favorite: bool,
    pub is_low_priority: bool,
    pub join_rule: JoinRule,
    /// The spaces whose members can join, if the join rule says so, or `None` for each one that the user isn't in.
    pub joinable_from: Vec<Option<RoomNameId>>,
    /// The server whose users are the only ones who can join, if the room doesn't federate.
    pub local_only_server: Option<OwnedServerName>,
    pub history_visibility: HistoryVisibility,
    /// This is `false` if we don't know it yet.
    pub are_guests_allowed: bool,
    /// The room's addresses besides the one in `alias`.
    pub other_addresses: Vec<OwnedRoomAliasId>,
    pub room_version: Option<RoomVersionId>,
    pub stored: StoredRoomDetails,
}

/// The details of a room that we have to look up in the local store.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StoredRoomDetails {
    /// When the room was created, who created it, and their name if we know it yet.
    pub created: Option<(MilliSecondsSinceUnixEpoch, OwnedUserId, Option<String>)>,
    pub own_role: Option<Cow<'static, str>>,
    /// The lowest role that can send messages, or `None` if everyone can.
    pub posting_role: Option<RoomMemberRole>,
    /// The user's spaces that the room is in, and their avatars.
    pub spaces: Vec<(RoomNameId, RoomAvatar)>,
}

/// Describes the people who can join a room because they're in one of the given spaces,
/// with `None` for each space that the user isn't in.
fn space_members(joinable_from: &[Option<RoomNameId>]) -> String {
    let mut spaces: Vec<_> = joinable_from.iter().flatten().map(RoomNameId::display).collect();
    if spaces.is_empty() {
        return "Space members".into();
    }
    if joinable_from.contains(&None) {
        spaces.push("another space".into());
    }
    format!("Members of {}", spaces.join(" or "))
}

/// Describes who can send messages in a room where that takes the given role.
fn who_can_post(lowest_role: &RoomMemberRole) -> &'static str {
    match lowest_role {
        RoomMemberRole::Creator | RoomMemberRole::Administrator => "Only admins",
        RoomMemberRole::Moderator => "Only moderators",
        RoomMemberRole::User => "Only some members",
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RoomNotificationModes {
    pub user_defined: Option<RoomNotificationMode>,
    pub default: RoomNotificationMode,
}

/// A room's info, as posted by the worker whenever it changes, see [`RoomDataKind::RoomInfo`].
///
/// This is NOT a widget action.
#[derive(Debug)]
#[allow(clippy::large_enum_variant)]
pub enum RoomInfoAction {
    Updated {
        room_id: OwnedRoomId,
        details: RoomInfoDetails,
    },
    NotificationModesUpdated {
        room_id: OwnedRoomId,
        modes: RoomNotificationModes,
    },
}

/// Widget actions emitted by a [`RoomInfoView`].
#[derive(Clone, Debug, Default)]
pub enum RoomInfoViewAction {
    /// The user clicked the button for the given kind of pane,
    /// which should be shown in place of this room info pane.
    ShowPane(RoomPaneKind),
    #[default]
    None,
}

/// The state of a [`RoomInfoView`] that is saved and restored.
#[derive(Default)]
pub struct SavedRoomInfoView {
    pub(super) subscription: Option<RoomDataSubscription>,
    pub(super) details: Option<RoomInfoDetails>,
    notification_modes: Option<RoomNotificationModes>,
}

#[derive(Script, Widget)]
pub struct RoomInfoView {
    #[deref] view: View,

    #[rust] room_name_id: Option<RoomNameId>,
    #[rust] subscription: Option<RoomDataSubscription>,
    #[rust] details: Option<RoomInfoDetails>,
    #[rust] notification_modes: Option<RoomNotificationModes>,
    /// Whether our buttons were last told to highlight on hover, or `None` if they weren't since our last reload.
    #[rust] highlight_on_hover: Option<bool>,
    /// Shows the tooltips of the room's spaces and addresses.
    #[rust] tooltip: RoomActionTooltip,
}

impl ScriptHook for RoomInfoView {
    fn on_after_apply(&mut self, vm: &mut ScriptVm, apply: &Apply, _scope: &mut Scope, _value: ScriptValue) {
        // A reload resets everything we set on our children back to its DSL default, so we set it all again.
        if apply.is_reload() {
            self.highlight_on_hover = None;
            vm.with_cx_mut(|cx| {
                if let Some(details) = self.details.take() {
                    self.set_details(cx, details);
                }
                self.show_notification_modes(cx);
                self.show_room_name(cx);
                self.show_avatar(cx);
            });
        }
    }
}

impl Widget for RoomInfoView {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        if self.room_name_id.is_none() { return }

        // This must come before our children handle the event, else they'd claim the hover first.
        let scroll = self.view.child(id!(room_info_scroll));
        let room_alias = scroll.child(id!(room_header)).child(id!(room_alias));
        let clickable_badges = scroll.child(id!(more_details)).child(id!(clickable_badges)).as_flat_list();
        let badge = |id: &str| clickable_badges.borrow()
            .and_then(|list| list.items.get(&LiveId::from_str(id)).map(|item| item.widget.clone()))
            .unwrap_or_default();
        let space_badge = |space: &RoomNameId| badge(space.room_id().as_str()).child(id!(button));
        let (spaces, addresses) = self.details.as_ref()
            .map_or((&[][..], &[][..]), |details| (&details.stored.spaces, &details.other_addresses));
        self.tooltip.handle_event_with_text_buttons(
            cx,
            event,
            spaces.iter().map(|(space, _)| (space_badge(space), "Open this space"))
                .chain(addresses.iter().map(|address| (badge(address.as_str()), "Copy this address")))
                .chain([(room_alias.clone(), "Copy this address")]),
            TooltipPosition::Top,
        );

        self.view.handle_event(cx, event, scope);

        let Event::Actions(actions) = event else { return };
        for action in actions {
            match action.downcast_ref() {
                Some(RoomInfoAction::Updated { room_id, details }) if self.is_showing_room(room_id) => {
                    self.set_details(cx, details.clone());
                }
                Some(RoomInfoAction::NotificationModesUpdated { room_id, modes }) if self.is_showing_room(room_id) => {
                    self.notification_modes = Some(*modes);
                    self.show_notification_modes(cx);
                }
                _ => {}
            }
            if let Some(TimelineEndpointsRecreated { room_id }) = action.downcast_ref()
                && self.is_showing_room(room_id)
            {
                self.subscribe();
            }
            if let Some(RoomAvatarUpdated { room_id }) = action.downcast_ref()
                && self.is_showing_room(room_id)
            {
                self.show_avatar(cx);
            }
            if let Some(UserPowerLevelsUpdated { room_id, user_power_levels }) = action.downcast_ref()
                && self.is_showing_room(room_id)
            {
                self.view.button(cx, ids!(invite_button)).set_visible(cx, user_power_levels.can_invite());
            }
            if action.downcast_ref::<UserVerificationStatesUpdated>().is_some() {
                self.view.redraw(cx);
            }
            // This also says that the room's power levels changed.
            if let Some(RoomMembersChanged { room_id }) = action.downcast_ref()
                && self.is_showing_room(room_id)
            {
                self.subscribe();
            }
        }

        let Some(room_name_id) = self.room_name_id.as_ref() else { return };
        for (id, kind) in [
            (id!(members), RoomPaneKind::Members),
            (id!(pinned_messages), RoomPaneKind::PinnedMessages),
            (id!(threads), RoomPaneKind::Threads),
        ] {
            if scroll.child(id).child(id!(button)).as_button().clicked(actions) {
                cx.widget_action(self.widget_uid(), RoomInfoViewAction::ShowPane(kind));
            }
        }
        if let Some(is_favorite) = scroll.child(id!(favorite)).as_check_box().changed(actions) {
            submit_async_request(MatrixRequest::SetIsFavorite { room_id: room_name_id.room_id().clone(), is_favorite });
        }
        if let Some(is_low_priority) = scroll.child(id!(low_priority)).as_check_box().changed(actions) {
            submit_async_request(MatrixRequest::SetIsLowPriority { room_id: room_name_id.room_id().clone(), is_low_priority });
        }
        if let Some(index) = scroll.child(id!(notification_mode_dropdown)).as_drop_down2().changed(actions)
            && let Some((mode, _)) = NOTIFICATION_MODES.get(index)
        {
            submit_async_request(MatrixRequest::SetRoomNotificationMode {
                room_id: room_name_id.room_id().clone(),
                mode: *mode,
            });
        }
        if scroll.child(id!(room_header)).child(id!(older_room_button)).as_button().clicked(actions)
            && let Some(predecessor_room) = self.details.as_ref().and_then(|details| details.predecessor_room.clone())
        {
            cx.action(AppStateAction::NavigateToRoom {
                room_to_close: None,
                destination_room: predecessor_room.into(),
                thread_root_event_id: None,
            });
        }
        if let Some(details) = self.details.as_ref() {
            let was_clicked = |badge: WidgetRef| badge.as_underlined_button().clicked(actions);
            if let Some((space, _)) = details.stored.spaces.iter().find(|(space, _)| was_clicked(space_badge(space))) {
                self.tooltip.hide(cx);
                cx.action(AppStateAction::NavigateToSpace { space_name_id: space.clone() });
            }
            let clicked_address = details.other_addresses.iter().find(|address| was_clicked(badge(address.as_str())))
                .or_else(|| details.alias.as_ref().filter(|_| was_clicked(room_alias)));
            if let Some(address) = clicked_address {
                self.tooltip.hide(cx);
                cx.copy_to_clipboard(address.as_str());
                enqueue_popup_notification("Copied the address to the clipboard.", PopupKind::Success, Some(3.0));
            }
            let clicked_user = if was_clicked(badge("own_role")) {
                current_user_id()
            } else if was_clicked(badge("created")) {
                details.stored.created.as_ref().map(|(_, creator, _)| creator.clone())
            } else {
                None
            };
            if let Some(user_id) = clicked_user {
                // The user profile pane fills in their name and avatar itself.
                cx.widget_action(self.widget_uid(), ShowUserProfileAction::ShowUserProfile(UserProfileAndRoomId {
                    user_profile: UserProfile { user_id, username: None, avatar_state: AvatarState::Unknown },
                    room_id: room_name_id.room_id().clone(),
                }));
            }
        }
        let room_actions = scroll.child(id!(room_actions));
        if room_actions.child(id!(copy_link_button)).as_button().clicked(actions) {
            submit_async_request(MatrixRequest::GenerateMatrixLink {
                room_id: room_name_id.room_id().clone(),
                event_id: None,
                use_matrix_scheme: false,
                join_on_click: false,
                copy_to_clipboard: true,
            });
        }
        if room_actions.child(id!(invite_button)).as_button().clicked(actions) {
            cx.action(InviteModalAction::Open(room_name_id.clone()));
        }
        if room_actions.child(id!(report_button)).as_button().clicked(actions) {
            cx.action(ModerationModalAction::Open(ModerationRequest::Report(ReportTarget::Room(room_name_id.clone()))));
        }
        if room_actions.child(id!(leave_button)).as_button().clicked(actions) {
            submit_async_request(MatrixRequest::ConfirmLeavingRoom {
                details: BasicRoomDetails::Name(room_name_id.clone()),
            });
        }
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        let dm_verification_state = self.room_name_id.as_ref()
            .and_then(|room_name_id| get_or_fetch_dm_user_verification_state(cx, room_name_id.room_id()));
        self.view.user_verification_badge(cx, ids!(dm_verification_badge)).show_state(cx, dm_verification_state);

        let highlight_on_hover = cx.global::<AppPreferencesGlobal>().0.highlight_on_hover;
        if self.highlight_on_hover != Some(highlight_on_hover) {
            self.highlight_on_hover = Some(highlight_on_hover);
            let scroll = self.view.child(id!(room_info_scroll));
            let pane_button = |id: LiveId| scroll.child(id).child(id!(button));
            for mut row in [
                pane_button(id!(members)),
                pane_button(id!(pinned_messages)),
                pane_button(id!(threads)),
                scroll.child(id!(favorite)),
                scroll.child(id!(low_priority)),
            ] {
                script_apply_eval!(cx, row, {
                    draw_bg +: { highlight_on_hover: #(if highlight_on_hover { 1.0 } else { 0.0 }) }
                });
            }
        }

        while let Some(step) = self.view.draw_walk(cx, scope, walk).step() {
            let list_ref = step.as_flat_list();
            let (Some(mut list), Some(details)) = (list_ref.borrow_mut(), self.details.as_ref()) else { continue };
            let StoredRoomDetails { own_role, created, spaces, .. } = &details.stored;
            if let Some(role) = own_role
                && let Some(badge) = list.item(cx, id!(own_role), id!(own_role))
            {
                badge.as_underlined_button().show_text(cx, "👤 Your role: ", role);
                badge.draw_all(cx, scope);
            }
            if let Some((created_at, _, creator)) = created
                && let Some(date) = unix_time_millis_to_datetime(*created_at)
                && let Some(badge) = list.item(cx, id!(created), id!(created))
            {
                let created = format!("Created {}", date.format("%b %-d, %Y"));
                let badge_button = badge.as_underlined_button();
                match creator {
                    Some(creator) => badge_button.show_text(cx, &format!("📅 {created} by "), creator),
                    None => badge_button.show_text(cx, "📅 ", &created),
                }
                badge.draw_all(cx, scope);
            }
            for (space, avatar) in spaces {
                let Some(badge) = list.item(cx, LiveId::from_str(space.room_id().as_str()), id!(space)) else { continue };
                badge.child(id!(button)).as_underlined_button().show_text(cx, "Space: ", &space.display());
                badge.child(id!(avatar)).as_avatar().show_room(cx, avatar, None);
                badge.draw_all(cx, scope);
            }
            for address in &details.other_addresses {
                let Some(badge) = list.item(cx, LiveId::from_str(address.as_str()), id!(address)) else { continue };
                badge.set_text(cx, address.as_str());
                badge.draw_all(cx, scope);
            }
        }
        DrawStep::done()
    }
}

impl RoomInfoView {
    fn is_showing_room(&self, room_id: &OwnedRoomId) -> bool {
        self.room_name_id.as_ref().is_some_and(|r| r.room_id() == room_id)
    }

    fn subscribe(&mut self) {
        let Some(room_name_id) = self.room_name_id.as_ref() else { return };
        RoomDataSubscription::subscribe(&mut self.subscription, room_name_id.room_id(), RoomDataKind::RoomInfo);
    }

    /// Shows the info of the given room.
    ///
    /// Call this again with the same room whenever its name changes.
    fn set_room(&mut self, cx: &mut Cx, room_name_id: &RoomNameId) {
        if !self.is_showing_room(room_name_id.room_id()) {
            self.reset(cx);
        }
        self.show_room(cx, room_name_id);
    }

    fn show_room(&mut self, cx: &mut Cx, room_name_id: &RoomNameId) {
        self.room_name_id = Some(room_name_id.clone());
        self.subscribe();
        self.show_room_name(cx);
        self.show_avatar(cx);
        let user_power_levels = cx.has_global::<RoomsListRef>()
            .then(|| cx.get_global::<RoomsListRef>().get_user_power_levels(room_name_id.room_id()))
            .flatten();
        if user_power_levels.is_none() {
            submit_async_request(MatrixRequest::GetRoomPowerLevels { room_id: room_name_id.room_id().clone() });
        }
        self.view.button(cx, ids!(invite_button)).set_visible(cx, user_power_levels.is_some_and(UserPowerLevels::can_invite));
    }

    fn set_details(&mut self, cx: &mut Cx, details: RoomInfoDetails) {
        self.view.collapsible_html(cx, ids!(room_topic)).show_topic(cx, details.topic.as_ref());
        self.view.button(cx, ids!(older_room_button)).set_visible(cx, details.predecessor_room.is_some());

        let scroll = self.view.child(id!(room_info_scroll));
        let is_first_time = self.details.is_none();
        for (id, is_on) in [(id!(favorite), details.is_favorite), (id!(low_priority), details.is_low_priority)] {
            let toggle = scroll.child(id).as_check_box();
            if is_first_time || toggle.active(cx) != is_on {
                toggle.set_active(cx, is_on, if is_first_time { Animate::No } else { Animate::Yes });
            }
        }
        let more_details = scroll.child(id!(more_details));
        show_badges(cx, &more_details.child(id!(badges)), &details);
        more_details.set_visible(cx, true);

        self.details = Some(details);
        self.show_counts(cx);
        self.show_room_name(cx);
        self.redraw(cx);
    }

    /// Shows how many members and pinned messages there are after the names of their buttons.
    fn show_counts(&self, cx: &mut Cx) {
        let details = self.details.as_ref();
        let num_members = details.map(|details| details.num_joined_members).filter(|num_members| *num_members > 0);
        let num_pinned_messages = details.map(|details| details.num_pinned_messages as u64);
        let scroll = self.view.child(id!(room_info_scroll));
        for (id, name, count) in [
            (id!(members), "Members", num_members),
            (id!(pinned_messages), "Pinned messages", num_pinned_messages),
        ] {
            let text = count.map_or_else(|| name.into(), |count| format!("{name} ({count})"));
            scroll.child(id).child(id!(button)).set_text(cx, &text);
        }
    }

    fn show_notification_modes(&mut self, cx: &mut Cx) {
        let default_label = self.notification_modes.and_then(|modes|
            NOTIFICATION_MODES.iter().find(|(mode, _)| *mode == Some(modes.default)).map(|(_, label)| *label)
        );
        let labels = NOTIFICATION_MODES.iter()
            .map(|(mode, label)| match (mode, default_label) {
                (None, Some(default_label)) => format!("{label} ({default_label})"),
                _ => label.to_string(),
            })
            .collect();
        let index = self.notification_modes
            .and_then(|modes| NOTIFICATION_MODES.iter().position(|(mode, _)| *mode == modes.user_defined))
            .unwrap_or(0);
        let dropdown = self.view.child(id!(room_info_scroll)).child(id!(notification_mode_dropdown)).as_drop_down2();
        dropdown.set_labels(cx, labels);
        dropdown.set_selected_item(cx, index);
    }

    fn show_room_name(&mut self, cx: &mut Cx) {
        let Some(room_name_id) = self.room_name_id.as_ref() else { return };
        let alias = self.details.as_ref()
            .and_then(|details| details.alias.as_ref())
            .map(|alias| alias.as_str());
        let name = match alias {
            Some(alias) if room_name_id.is_empty() => alias.into(),
            _ => room_name_id.display(),
        };
        self.view.label(cx, ids!(room_name)).set_text(cx, &name);
        let alias = alias.filter(|alias| *alias != name);
        let room_alias = self.view.widget(cx, ids!(room_alias));
        room_alias.set_text(cx, alias.unwrap_or_default());
        room_alias.set_visible(cx, alias.is_some());
    }

    fn show_avatar(&mut self, cx: &mut Cx) {
        let Some(room_name_id) = self.room_name_id.as_ref() else { return };
        let room_avatar = get_rooms_list_avatar(cx, room_name_id);
        self.view.avatar(cx, ids!(room_avatar)).show_room(cx, &room_avatar, None);
    }

    /// Clears this view and unsubscribes from its room's info,
    /// such that it shows nothing until `set_room()` is called.
    fn reset(&mut self, cx: &mut Cx) {
        self.room_name_id = None;
        self.subscription = None;
        self.details = None;
        self.notification_modes = None;
        for id in [ids!(room_name), ids!(room_alias)] {
            self.view.widget(cx, id).set_text(cx, "");
        }
        self.view.collapsible_html(cx, ids!(room_topic)).show_topic(cx, None);
        self.view.button(cx, ids!(older_room_button)).set_visible(cx, false);
        let scroll = self.view.child(id!(room_info_scroll));
        for id in [id!(favorite), id!(low_priority)] {
            scroll.child(id).as_check_box().set_active(cx, false, Animate::No);
        }
        scroll.child(id!(more_details)).set_visible(cx, false);
        self.show_counts(cx);
        self.show_notification_modes(cx);
        self.view.view(cx, ids!(room_info_scroll)).set_scroll_pos(cx, Vec2d::default());
        self.redraw(cx);
    }
}

impl RoomInfoViewRef {
    /// See [`RoomInfoView::set_room()`].
    pub fn set_room(&self, cx: &mut Cx, room_name_id: &RoomNameId) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.set_room(cx, room_name_id);
        }
    }

    /// See [`RoomInfoView::reset()`].
    pub fn reset(&self, cx: &mut Cx) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.reset(cx);
        }
    }

    /// Saves and returns this view's state, which takes its subscription with it.
    pub fn save_state(&self) -> SavedRoomInfoView {
        let Some(mut inner) = self.borrow_mut() else { return SavedRoomInfoView::default() };
        SavedRoomInfoView {
            subscription: inner.subscription.take(),
            details: inner.details.clone(),
            notification_modes: inner.notification_modes,
        }
    }

    /// Restores the given room's info from a saved snapshot, until the worker posts it again.
    pub fn restore_state(&self, cx: &mut Cx, room_name_id: &RoomNameId, saved: SavedRoomInfoView) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.reset(cx);
        inner.subscription = saved.subscription;
        inner.show_room(cx, room_name_id);
        if let Some(details) = saved.details {
            inner.set_details(cx, details);
        }
        inner.notification_modes = saved.notification_modes;
        inner.show_notification_modes(cx);
    }
}

/// Shows the given room's settings as badges.
fn show_badges(cx: &mut Cx, badges: &WidgetRef, details: &RoomInfoDetails) {
    let stored = &details.stored;
    RoomSettings {
        is_encrypted: details.is_encrypted,
        join_rule: Some(details.join_rule.clone()),
        history_visibility: Some(details.history_visibility.clone()),
        guest_access: details.are_guests_allowed.then_some(GuestAccess::CanJoin),
        is_posting_limited: stored.posting_role.is_some(),
        is_in_room_directory: false,
        local_only_server: details.local_only_server.clone(),
        room_version: details.room_version.clone(),
    }.show(cx, badges);
    // We know more about these two than the badges say by default.
    if !details.joinable_from.is_empty() {
        show_badge(cx, badges, id!(space_members_can_join), Some(format!("🧩 {} can join", space_members(&details.joinable_from))));
    }
    if let Some(posting_role) = &stored.posting_role {
        show_badge(cx, badges, id!(limited_posting), Some(format!("📣 {} can post", who_can_post(posting_role))));
    }
}

/// Returns the given room's avatar from the rooms list, or just the first letter of its name if it's not in there.
pub(crate) fn get_rooms_list_avatar(cx: &mut Cx, room_name_id: &RoomNameId) -> RoomAvatar {
    cx.has_global::<RoomsListRef>()
        .then(|| cx.get_global::<RoomsListRef>().get_room_avatar(room_name_id.room_id()))
        .flatten()
        .unwrap_or_else(|| RoomAvatar::new(room_name_id, None, &[]))
}
