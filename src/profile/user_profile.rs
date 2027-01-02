//! Widgets and types related to displaying info about a user profile.

use std::{borrow::Cow, collections::hash_map::Entry, ops::{Deref, DerefMut}};
use makepad_widgets::*;
use matrix_sdk::{room::{RoomMember, RoomMemberRole}, ruma::{events::room::member::{MembershipState, SyncRoomMemberEvent}, MilliSecondsSinceUnixEpoch, OwnedEventId, OwnedRoomId, OwnedUserId}};
use rustc_hash::FxHashMap;
use crate::{
    block_user_modal::{BlockUserModalAction, BlockUserRequest}, moderation::{MemberAbilities, MemberAbilitiesFetched, MemberAction, MemberModeration, ReportTarget}, moderation_modal::{ModerationModalAction, ModerationRequest}, remove_messages_modal::{RemoveMessagesModalAction, RemoveMessagesRequest}, room::room_members_list::RoomMembersChanged, shared::{avatar::{AvatarState, AvatarWidgetExt}, popup_list::{PopupKind, enqueue_popup_notification}, styles::set_view_bg_color, verification_badge::UserVerificationBadgeWidgetExt}, sliding_sync::{MatrixRequest, current_user_id, is_user_blocked, submit_async_request}, utils, verification::UserVerificationRequestAction
};
use super::{
    user_devices::UserDevicesSectionWidgetExt,
    user_join_date::{UserJoinDate, UserJoinDateFetched},
    user_profile_cache::{self, UserProfilesUpdated},
    user_verification_cache::{UserVerificationState, UserVerificationStatesUpdated, get_or_fetch_user_verification_state},
};


/// Information retrieved about a user: their displayable name, ID, and known avatar state.
#[derive(Clone, Debug)]
pub struct UserProfile {
    pub user_id: OwnedUserId,
    /// The user's default display name, if set.
    /// Note that a user may have per-room display names,
    /// so this should be considered a fallback.
    pub username: Option<String>,
    pub avatar_state: AvatarState,
}
impl UserProfile {
    /// Returns the user's displayable name, using the user ID as a fallback.
    pub fn displayable_name(&self) -> &str {
        if let Some(un) = self.username.as_ref() {
            if !un.is_empty() {
                return un.as_str();
            }
        }
        self.user_id.as_str()
    }

    /// Returns the first "letter" (Unicode grapheme) of the user's name or user ID,
    /// skipping any leading "@" characters.
    #[allow(unused)]
    pub fn first_letter(&self) -> &str {
        self.username.as_deref()
            .and_then(|un| utils::user_name_first_letter(un))
            .or_else(|| utils::user_name_first_letter(self.user_id.as_str()))
            .unwrap_or_default()
    }
}


/// Basic info needed to populate the contents of an avatar widget.
#[derive(Clone, Debug)]
pub struct UserProfileAndRoomId {
    pub user_profile: UserProfile,
    pub room_id: OwnedRoomId,
}
impl Deref for UserProfileAndRoomId {
    type Target = UserProfile;
    fn deref(&self) -> &Self::Target {
        &self.user_profile
    }
}
impl DerefMut for UserProfileAndRoomId {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.user_profile
    }
}

/// The maximum width of the panel that shows the user's profile, which is narrower if there's less space.
const MAX_PANEL_WIDTH: f64 = 300.0;

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*



    mod.widgets.ICON_DOUBLE_CHAT = crate_resource("self://resources/icons/double_chat.svg")

    let ActionsTitle = Label {
        width: Fill, height: Fit
        flow: Flow.Right{wrap: true}
        draw_text +: {
            text_style: USERNAME_TEXT_STYLE { font_size: 11.5 },
            color: (COLOR_TEXT_TITLE)
        }
    }

    let UserProfileView = ScrollXYView {
        width: Fill,
        height: Fill,
        align: Align{x: 0.5, y: 0},
        padding: Inset{left: 15, right: 15, top: 15, bottom: 50}
        max_side_padding: "5%"
        spacing: 20,
        flow: Down,
        cursor: MouseCursor.Default,

        personal_info := View {
            width: Fill, height: Fit
            align: Align{x: 0.5, y: 0.0}
            padding: Inset{left: 10, right: 10}
            max_side_padding: "5%"
            spacing: 3
            flow: Down

            avatar_box := View {
                // The space on both sides keeps it and its badge out from under the close button in a narrow pane.
                width: "min(150px, 100% - min(58px, 28vw))", height: Fit
                aspect: 1.0
                margin: Inset{top: 10, bottom: 10}
                flow: Overlay,
                align: Align{x: 1.0, y: 0.0}
                // The badge sticks out a bit above the avatar, so don't clip it.
                clip_x: false, clip_y: false

                avatar := mod.widgets.ClickToShowAvatar {
                    width: Fill, height: Fill
                    text_view +: {
                        text +: {
                            draw_text +: {
                                text_style: theme.font_regular { font_size: 40.0 }
                            }
                        }
                        show_image_label +: {
                            template: mod.widgets.ShowImageLabel {
                                icon +: { draw_icon +: { color: (COLOR_TEXT_ON_ACCENT) } }
                                label +: { draw_text +: { color: (COLOR_TEXT_ON_ACCENT) } }
                            }
                        }
                    }
                }

                // Sized and placed like the nav bar's `ProfileIcon` badge, scaled up to this avatar.
                verification_badge := UserVerificationBadge {
                    width: "min(56.7px, 60%)", height: "min(56.7px, 60%)"
                    margin: Inset{top: -3.75}
                }
            }

            user_name := Label {
                width: Fill, height: Fit
                align: Align{x: 0.5}
                flow: Flow.Right{wrap: true}
                draw_text +: {
                    color: (COLOR_TEXT_TITLE),
                    text_style: USERNAME_TEXT_STYLE { font_size: 12 },
                }
                text: "User Name"
            }

            user_id := Label {
                width: Fill, height: Fit
                align: Align{x: 0.5}
                flow: Flow.Right{wrap: true}
                draw_text +: {
                    color: (MESSAGE_TEXT_COLOR),
                    text_style: MESSAGE_TEXT_STYLE { font_size: 11 },
                }
                text: "User ID"
            }

            verified_label := RoundedView {
                visible: false
                width: Fit, height: Fit
                margin: Inset{top: 8}
                padding: Inset{top: 4, bottom: 4, left: 7, right: 9}
                spacing: 5
                align: Align{y: 0.5}
                show_bg: true
                draw_bg +: {
                    color: (COLOR_BG_ACCEPT_GREEN)
                    border_radius: 4.0
                }
                Icon {
                    icon_walk: Walk{width: 14, height: 14}
                    draw_icon +: {
                        svg: (VERIFICATION_YES)
                        color: (COLOR_FG_ACCEPT_GREEN)
                    }
                }
                Label {
                    draw_text +: {
                        color: (COLOR_FG_ACCEPT_GREEN),
                        text_style: MESSAGE_TEXT_STYLE { font_size: 10.5 },
                    }
                    text: "Verified"
                }
            }

            identity_reset_view := View {
                visible: false
                width: Fill, height: Fit
                margin: Inset{top: 10}
                flow: Down
                spacing: 10
                align: Align{x: 0.5}

                Label {
                    width: Fill, height: Fit
                    align: Align{x: 0.5}
                    flow: Flow.Right{wrap: true}
                    draw_text +: {
                        color: (COLOR_FG_DANGER_RED),
                        text_style: MESSAGE_TEXT_STYLE { font_size: 11 },
                    }
                    text: "This user's identity was reset, so they're no longer verified."
                }

                withdraw_verification_button := RobrixNegativeIconButton {
                    padding: Inset{top: 10, bottom: 10, left: 12, right: 15}
                    margin: 0,
                    draw_icon.svg: (VERIFICATION_NO)
                    icon_walk: Walk{width: 16, height: 16, margin: Inset{left: -1, right: -1} }
                    text: "Withdraw Verification"
                }
            }
        }

        LineH { padding: 15 }
        
        membership := View {
            width: Fill,
            height: Fit,
            flow: Down,
            spacing: 3,
            align: Align{x: 0.0, y: 0.0}
            padding: Inset{left: 10, right: 10}
            max_side_padding: "5%"

            membership_title_label := Label {
                width: Fill, height: Fit
                flow: Flow.Right{wrap: true}
                draw_text +: {
                    text_style: USERNAME_TEXT_STYLE { font_size: 11.5 },
                    color: (COLOR_TEXT_TITLE)
                }
                text: "Membership in this room"
            }

            membership_status_label := Label {
                margin: Inset{ left: 7 }
                width: Fill, height: Fit
                flow: Flow.Right{wrap: true}
                draw_text +: {
                    color: (MESSAGE_TEXT_COLOR),
                    text_style: MESSAGE_TEXT_STYLE { font_size: 11 },
                }
                text: "Unknown"
            }

            role_info_label := Label {
                margin: Inset{ left: 7 }
                width: Fill, height: Fit
                flow: Flow.Right{wrap: true}
                draw_text +: {
                    color: (MESSAGE_TEXT_COLOR),
                    text_style: MESSAGE_TEXT_STYLE { font_size: 11 },
                }
                text: "Unknown"
            }
        }

        membership_divider := LineH { padding: 15 }

        action_buttons := View {
            width: Fill, height: Fit
            flow: Down,
            spacing: 10,
            padding: Inset{left: 10., right: 10, bottom: 10}
            max_side_padding: "5%"

            ActionsTitle { text: "Actions" }

            direct_message_button := RobrixIconButton {
                margin: 0,
                padding: Inset{top: 10, bottom: 10, left: 12, right: 15}
                draw_icon.svg: (mod.widgets.ICON_DOUBLE_CHAT)
                icon_walk: Walk{width: 22, height: 16, margin: Inset{left: -5, right: -3, top: 1.375, bottom: -1.375} }
                text: "Direct Message"
            }

            verify_this_user_view := View {
                width: Fit, height: Fit
                flow: Right,
                align: Align{y: 0.5}
                spacing: 10

                verify_this_user_button := RobrixPositiveIconButton {
                    padding: Inset{top: 10, bottom: 10, left: 12, right: 15}
                    margin: 0,
                    draw_icon.svg: (VERIFICATION_YES)
                    icon_walk: Walk{width: 16, height: 16, margin: Inset{left: -1, right: -1} }
                    text: "Verify this User"
                }

                verify_this_user_spinner := LoadingSpinner {
                    width: 16, height: 16
                    visible: false
                    draw_bg.color: (COLOR_ACTIVE_PRIMARY)
                }
            }

            copy_link_to_user_button := RobrixNeutralIconButton {
                padding: Inset{top: 10, bottom: 10, left: 12, right: 15}
                margin: 0,
                draw_icon.svg: (ICON_COPY)
                icon_walk: Walk{width: 16, height: 16, margin: Inset{left: -1, right: -1} }
                text: "Copy Link to User"
            }

            jump_to_read_receipt_button := RobrixNeutralIconButton {
                padding: Inset{top: 10, bottom: 10, left: 12, right: 15}
                margin: 0,
                draw_icon.svg: (ICON_JUMP)
                icon_walk: Walk{width: 14, height: 16, margin: Inset{left: -1, right: 1.5}}
                text: "Jump to Read Receipt"
            }

            block_user_button := RobrixNegativeIconButton {
                padding: Inset{top: 10, bottom: 10, left: 12, right: 15}
                margin: 0,
                draw_icon.svg: (ICON_FORBIDDEN)
                icon_walk: Walk{width: 16, height: 16, margin: Inset{left: -2, right: -0.5} }
                text: "Block User"
            }

            report_user_button := RobrixNegativeIconButton {
                padding: Inset{top: 10, bottom: 10, left: 12, right: 15}
                margin: 0,
                draw_icon.svg: (ICON_FLAG)
                icon_walk: Walk{width: 16, height: 16, margin: Inset{left: -2, right: -0.5} }
                text: "Report User"
            }
        }

        moderation_divider := LineH { padding: 15 }

        moderation_actions := View {
            width: Fill, height: Fit
            flow: Down,
            spacing: 10,
            padding: Inset{left: 10., right: 10, bottom: 10}

            ActionsTitle { text: "Moderation" }

            mute_user_button := RobrixNegativeIconButton {
                padding: Inset{top: 10, bottom: 10, left: 12, right: 15}
                margin: 0,
                draw_icon.svg: (ICON_MUTE)
                icon_walk: Walk{width: 16, height: 16, margin: Inset{left: -2, right: -0.5} }
                text: "Mute User"
            }

            unmute_user_button := RobrixPositiveIconButton {
                padding: Inset{top: 10, bottom: 10, left: 12, right: 15}
                margin: 0,
                draw_icon.svg: (ICON_CHECKMARK)
                icon_walk: Walk{width: 16, height: 16, margin: Inset{left: -2, right: -0.5} }
                text: "Unmute User"
            }

            kick_user_button := RobrixNegativeIconButton {
                padding: Inset{top: 10, bottom: 10, left: 12, right: 15}
                margin: 0,
                draw_icon.svg: (ICON_LOGOUT)
                icon_walk: Walk{width: 16, height: 16, margin: Inset{left: -2, right: -0.5} }
                text: "Kick User"
            }

            ban_user_button := RobrixNegativeIconButton {
                padding: Inset{top: 10, bottom: 10, left: 12, right: 15}
                margin: 0,
                draw_icon.svg: (ICON_FORBIDDEN)
                icon_walk: Walk{width: 16, height: 16, margin: Inset{left: -2, right: -0.5} }
                text: "Ban User"
            }

            unban_user_button := RobrixPositiveIconButton {
                padding: Inset{top: 10, bottom: 10, left: 12, right: 15}
                margin: 0,
                draw_icon.svg: (ICON_CHECKMARK)
                icon_walk: Walk{width: 16, height: 16, margin: Inset{left: -2, right: -0.5} }
                text: "Unban User"
            }

            remove_messages_button := RobrixNegativeIconButton {
                padding: Inset{top: 10, bottom: 10, left: 12, right: 15}
                margin: 0,
                draw_icon.svg: (ICON_TRASH)
                icon_walk: Walk{width: 16, height: 16, margin: Inset{left: -2, right: -0.5} }
                text: "Remove Messages"
            }
        }

        // A view that allows the user to verify a new DID and associate it
        // with a particular Matrix User ID.
        tsp_verify_user := TspVerifyUser { }

        // The devices that this user is logged in on, and whether each one is verified.
        devices_section := UserDevicesSection { }
    }


    mod.widgets.UserProfileSlidingPane = #(UserProfileSlidingPane::register_widget(vm)) {
        visible: false,
        flow: Overlay,
        width: Fill,
        height: Fill,
        align: Align{x: 1.0, y: 0}

        bg_view := SolidView {
            width: Fill
            height: Fill
            visible: false,
            show_bg: true
            draw_bg.color: (COLOR_OVERLAY_BG)
        }

        main_content := SolidView {
            width: Fill{max: #(MAX_PANEL_WIDTH)},
            height: Fill
            flow: Overlay,
            align: Align{x: 1.0}

            show_bg: true,
            draw_bg.color: (COLOR_BG_FLOATING)

            user_profile_view := UserProfileView { }

            // The "X" close button on the top right
            close_button := RobrixNeutralIconButton {
                width: "min(44px, 16vw)",
                height: "min(46px, 16.7vw)",
                align: Align{x: 0.5, y: 0.5}
                spacing: 0,
                margin: 10,
                padding: 0,
                draw_icon.svg: (ICON_CLOSE)
                icon_walk: Walk{width: "min(14px, 5.09vw)", height: "min(14px, 5.09vw)"}
            }
        }

        slide: 1.0,
        overlay_bg_color: (COLOR_OVERLAY_BG)

        animator: Animator {
            panel: {
                default: @hide
                show: AnimatorState{
                    redraw: true,
                    from: {all: Forward {duration: 0.5}}
                    ease: Ease.ExpDecay {d1: 0.80, d2: 0.97}
                    apply: {
                        slide: 0.0
                    }
                }
                hide: AnimatorState{
                    redraw: true,
                    from: {all: Forward {duration: 0.5}}
                    ease: Ease.ExpDecay {d1: 0.80, d2: 0.97}
                    apply: {
                        slide: 1.0
                    }
                }
            }
        }
    }
}


#[derive(Clone, Default, Debug)]
pub enum ShowUserProfileAction {
    ShowUserProfile(UserProfileAndRoomId),
    #[default]
    None,
}

/// Actions emitted by the user profile sliding pane, handled by its parent RoomScreen.
#[derive(Clone, Default, Debug)]
pub enum UserProfilePaneAction {
    /// A request to scroll the timeline to this user's latest read receipt.
    JumpToReadReceipt(OwnedUserId),
    #[default]
    None,
}

/// Information needed to populate/display the user profile sliding pane.
#[derive(Clone, Debug)]
pub struct UserProfilePaneInfo {
    pub user_profile: UserProfile,
    /// This is `None` if the user was found outside of a room, e.g., by a search.
    pub room: Option<RoomMembershipInfo>,
}
impl Deref for UserProfilePaneInfo {
    type Target = UserProfile;
    fn deref(&self) -> &Self::Target {
        &self.user_profile
    }
}
impl DerefMut for UserProfilePaneInfo {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.user_profile
    }
}

/// The room that the user profile sliding pane shows a user's membership in.
#[derive(Clone, Debug)]
pub struct RoomMembershipInfo {
    pub room_id: OwnedRoomId,
    pub room_name: String,
    pub room_member: Option<RoomMember>,
}
impl RoomMembershipInfo {
    fn membership_title(&self) -> String {
        if self.room_name.is_empty() {
            format!("Membership in Room {}", self.room_id.as_str())
        } else {
            format!("Membership in {}", self.room_name)
        }
    }

    /// Returns the user's latest member event in this room.
    fn member_event(&self) -> Option<&SyncRoomMemberEvent> {
        self.room_member.as_ref()?.event().as_sync()
    }

    /// Returns the user's membership in this room, and the date they joined if that's given.
    fn membership_status(&self, joined_at: Option<MilliSecondsSinceUnixEpoch>) -> Cow<'_, str> {
        self.room_member.as_ref().map_or(
            "Not a Member".into(),
            |member| match member.membership() {
                MembershipState::Join => match joined_at.and_then(utils::unix_time_millis_to_datetime) {
                    Some(joined_at) => format!("Status: Joined on {}", joined_at.format("%b %-d, %Y")).into(),
                    None => "Status: Joined".into(),
                },
                MembershipState::Leave => "Status: Left".into(),
                MembershipState::Ban => "Status: Banned".into(),
                MembershipState::Invite => "Status: Invited".into(),
                MembershipState::Knock => "Status: Knocking".into(),
                _ => "Status: Unknown".into(),
            }
        )
    }

    fn role_in_room(&self) -> Cow<'_, str> {
        self.room_member.as_ref().map_or(
            "Role: Unknown".into(),
            |member| format!("Role: {}", role_name(member.suggested_role_for_power_level())).into(),
        )
    }
}

impl From<&RoomMember> for UserProfile {
    fn from(member: &RoomMember) -> Self {
        UserProfile {
            user_id: member.user_id().to_owned(),
            username: member.display_name().map(|n| n.to_owned()),
            avatar_state: AvatarState::Known(member.avatar_url().map(|u| u.to_owned())),
        }
    }
}

/// Returns the displayable name of the given role of a room member.
pub fn role_name(role: RoomMemberRole) -> &'static str {
    match role {
        RoomMemberRole::Creator => "Creator",
        RoomMemberRole::Administrator => "Admin",
        RoomMemberRole::Moderator => "Moderator",
        RoomMemberRole::User => "Regular Member",
    }
}

/// Returns the given room member's display name, or their user ID if they have none.
pub fn member_display_name(member: &RoomMember) -> &str {
    member.display_name().unwrap_or_else(|| member.user_id().as_str())
}

#[derive(Script, ScriptHook, Widget, Animator)]
pub struct UserProfileSlidingPane {
    #[source] source: ScriptObjectRef,
    #[deref] view: View,
    #[apply_default] animator: Animator,
    #[live] slide: f32,
    #[live] overlay_bg_color: Vec4f,

    #[rust] info: Option<UserProfilePaneInfo>,
    #[rust] is_showing_current_account: bool,
    #[rust] is_animating_out: bool,
    #[rust] sending_verification_request_to: Option<OwnedUserId>,
    /// What the current user can do to the shown user in the shown room, which is empty until it's fetched.
    #[rust] member_abilities: MemberAbilities,
    /// When users joined the room, for those whose latest member event isn't the one of them joining.
    ///
    /// The key is the ID of that latest event, and the value is `None` until we've found out.
    #[rust] join_dates: FxHashMap<OwnedEventId, Option<MilliSecondsSinceUnixEpoch>>,
    /// Held while this pane is shown such that `Escape` closes this pane.
    /// This scope is dropped when the pane starts animating out or is reset.
    #[rust] cancel_scope: Option<CancelScope>,
    /// The click that opened this pane. If it was a double-click, its second click shouldn't do anything in here.
    #[rust] opening_click: OpeningClick,
}

impl Widget for UserProfileSlidingPane {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        if self.cancel_scope.is_some() && self.opening_click.takes(cx, event, self.view.area()) {
            return;
        }
        if self.is_animating_out && utils::is_interactive_hit_event(event) {
            // Our view covers the whole room and would take its input, so only the panel that's sliding out gets this.
            self.view(cx, ids!(main_content)).handle_event(cx, event, scope);
        } else {
            self.view.handle_event(cx, event, scope);
        }

        // We check this even while hidden, so the spinner isn't still going when we're shown again.
        if let Event::Actions(actions) = event
            && let Some(user_id) = self.sending_verification_request_to.as_ref()
            && actions.iter().any(|a| matches!(a.downcast_ref(), Some(UserVerificationRequestAction::Done(done_user_id)) if done_user_id == user_id))
        {
            self.sending_verification_request_to = None;
            self.redraw(cx);
        }
        if let Event::Actions(actions) = event {
            for fetched in actions.iter().filter_map(|a| a.downcast_ref::<UserJoinDateFetched>()) {
                if let Some(joined_at) = self.join_dates.get_mut(&fetched.event_id) {
                    *joined_at = fetched.joined_at;
                    self.redraw(cx);
                }
            }
        }

        if !self.visible {
            self.cancel_scope = None;
            return;
        }

        let animator_action = self.animator_handle_event(cx, event);
        if animator_action.must_redraw() {
            self.redraw(cx);
        }

        // If we're animating the pane closed and the animation track has finished
        // (the Animator removes ended tracks on the same frame it returns the last
        // Animating action), hide everything and mark the pane as invisible.
        if self.is_animating_out && !self.animator.is_track_animating(id!(panel)) {
            self.visible = false;
            self.is_animating_out = false;
            self.cancel_scope = None;
            self.view(cx, ids!(bg_view)).set_visible(cx, false);
            self.redraw(cx);
            return;
        }
        // While the pane is sliding out, don't handle any events/hits,
        // as those hits are likely intended for a different widget.
        if self.is_animating_out {
            self.cancel_scope = None;
            return;
        }

        let area = self.view.area();

        // Close the pane if:
        // 1. The close button is clicked,
        // 2. The back navigational gesture/action occurs (e.g., Back on Android),
        // 3. The escape key is pressed while this pane owns the gesture,
        // 4. The back mouse button is clicked within this view,
        // 5. The user clicks/touches outside the main_content view area.
        //
        // Note that we only handle the mouse's back button if it's clicked within this pane
        // (which covers the whole room screen), so we can differentiate between the back button
        // being clicked while over this room's pane vs over a different room's pane. 
        let close_pane = {
            matches!(
                event,
                Event::Actions(actions) if self.button(cx, ids!(close_button)).clicked(actions)
            )
            || (self.cancel_scope.as_ref().is_some_and(|s| cx.owns_cancel(s))
                && (event.back_pressed() || matches!(event, Event::KeyUp(key) if key.key_code == KeyCode::Escape))
            )
            || match event.hits_with_capture_overload(cx, area, true) {
                Hit::FingerDown(fde) if !fde.device.is_touch() => {
                    cx.set_key_focus(area);
                    false
                }
                Hit::FingerUp(fue) if fue.is_over => {
                    fue.mouse_button().is_some_and(|b| b.is_back())
                    || !self.view(cx, ids!(main_content)).area().rect(cx).contains(fue.abs)
                }
                _ => false,
            }
        };
        if close_pane {
            self.animate_out(cx);
            return;
        }

        // Re-fetch the currently-displayed user profile info from the cache when it was updated.
        if let Event::Actions(actions) = event
            && let Some(our_info) = self.info.as_mut()
            && actions.iter().any(|a| a.downcast_ref::<UserProfilesUpdated>().is_some_and(|u| u.user_ids.contains(&our_info.user_id)))
            && let Some((new_profile, room_member)) = user_profile_cache::with_user_profile(
                cx,
                our_info.user_id.clone(),
                our_info.room.as_ref().map(|room| &room.room_id),
                false,
                |profile, rooms| (
                    profile.clone(),
                    our_info.room.as_ref().and_then(|room| rooms.get(&room.room_id)).and_then(|entry| entry.loaded()).cloned(),
                )
            )
        {
            our_info.user_profile = new_profile;
            // Use the name and avatar URI from the `room_member`, as they will be the most up-to-date
            // and specific to the room that this user profile sliding pane is currently being shown for.
            if let Some(name) = room_member.as_ref().and_then(|rm| rm.display_name()) {
                our_info.username = Some(name.to_owned());
            }
            if let Some(avatar_uri) = room_member.as_ref()
                .and_then(|rm| rm.avatar_url().map(|u| u.to_owned()))
            {
                our_info.avatar_state = AvatarState::Known(Some(avatar_uri));
            }
            if let Some(room) = our_info.room.as_mut() {
                room.room_member = room_member;
            }
            self.request_join_date();
            self.redraw(cx);
        }

        if let Event::Actions(actions) = event
            && actions.iter().any(|a| a.downcast_ref::<UserVerificationStatesUpdated>().is_some())
        {
            self.redraw(cx);
        }

        if let Event::Actions(actions) = event
            && let Some(info) = self.info.as_ref()
            && let Some(room) = info.room.as_ref()
        {
            if actions.iter().any(|a| a.downcast_ref::<RoomMembersChanged>().is_some_and(|c| c.room_id == room.room_id)) {
                self.request_member_abilities();
            }
            if let Some(fetched) = actions.iter()
                .filter_map(|a| a.downcast_ref::<MemberAbilitiesFetched>())
                .rfind(|f| f.room_id == room.room_id && f.user_id == info.user_id)
            {
                self.member_abilities = fetched.abilities;
                if let Some(room_member) = fetched.room_member.clone() {
                    user_profile_cache::insert_room_member(cx, room.room_id.clone(), room_member);
                }
                self.redraw(cx);
            }
        }

        let Some(info) = self.info.as_ref() else { return };

        if let Event::Actions(actions) = event {
            if self.button(cx, ids!(direct_message_button)).clicked(actions) {
                submit_async_request(MatrixRequest::OpenOrCreateDirectMessage {
                    user_profile: info.user_profile.clone(),
                    // Don't just create a new DM room; we want to first get confirmation from the user.
                    allow_create: false,
                });
            }

            if self.button(cx, ids!(verify_this_user_button)).clicked(actions)
                && self.sending_verification_request_to.as_ref() != Some(&info.user_id)
            {
                self.sending_verification_request_to = Some(info.user_id.clone());
                submit_async_request(MatrixRequest::RequestUserVerification { user_id: info.user_id.clone() });
                self.view.redraw(cx);
            }

            if self.button(cx, ids!(withdraw_verification_button)).clicked(actions) {
                submit_async_request(MatrixRequest::AcknowledgeIdentityReset { user_id: info.user_id.clone() });
            }

            if self.button(cx, ids!(copy_link_to_user_button)).clicked(actions) {
                let matrix_to_uri = info.user_id.matrix_to_uri().to_string();
                cx.copy_to_clipboard(&matrix_to_uri);
                enqueue_popup_notification(
                    "Copied User ID to the clipboard.",
                    PopupKind::Success,
                    Some(3.0),
                );
            }

            // Handle the jump to read receipt button being clicked, which is mostly handled by the room screen.
            if !self.is_animating_out && self.button(cx, ids!(jump_to_read_receipt_button)).clicked(actions) {
                cx.widget_action(
                    self.widget_uid(),
                    UserProfilePaneAction::JumpToReadReceipt(info.user_id.clone()),
                );
                // Close the sliding pane so it doesn't cover the event we're jumping to.
                self.animate_out(cx);
                return;
            }

            if !self.is_animating_out && self.button(cx, ids!(block_user_button)).clicked(actions) {
                let request = BlockUserRequest {
                    user_id: info.user_id.clone(),
                    display_name: info.username.clone(),
                    block: !is_user_blocked(&info.user_id),
                    reject_invite_to: None,
                };
                cx.action(BlockUserModalAction::Open(request));
                // Hide the pane immediately to make room for the confirmation modal
                self.animate_out(cx);
                return;
            }

            if self.button(cx, ids!(report_user_button)).clicked(actions) {
                cx.action(ModerationModalAction::Open(ModerationRequest::Report(ReportTarget::User {
                    user_id: info.user_id.clone(),
                    user_name: info.displayable_name().to_owned(),
                })));
                self.animate_out(cx);
                return;
            }

            let clicked_member_action = [
                (ids!(mute_user_button), MemberAction::Mute),
                (ids!(unmute_user_button), MemberAction::Unmute),
                (ids!(kick_user_button), MemberAction::Kick),
                (ids!(ban_user_button), MemberAction::Ban),
                (ids!(unban_user_button), MemberAction::Unban),
            ].into_iter().find_map(|(button, action)| self.button(cx, button).clicked(actions).then_some(action));
            if let Some(action) = clicked_member_action
                && let Some(room) = info.room.as_ref()
            {
                cx.action(ModerationModalAction::Open(ModerationRequest::Member {
                    moderation: MemberModeration {
                        room_id: room.room_id.clone(),
                        room_name: room.room_name.clone(),
                        user_id: info.user_id.clone(),
                        user_name: info.displayable_name().to_owned(),
                        action,
                    },
                    initial_reason: None,
                    can_remove_messages: self.member_abilities.contains(MemberAbilities::CanRemoveMessages),
                }));
                self.animate_out(cx);
                return;
            }

            if self.button(cx, ids!(remove_messages_button)).clicked(actions)
                && let Some(room) = info.room.as_ref()
            {
                cx.action(RemoveMessagesModalAction::Open(RemoveMessagesRequest {
                    room_id: room.room_id.clone(),
                    room_name: room.room_name.clone(),
                    user_id: info.user_id.clone(),
                    user_name: info.displayable_name().to_owned(),
                    initial_reason: None,
                }));
                self.animate_out(cx);
            }
        }
    }


    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        let Some(info) = self.info.as_ref() else {
            self.cancel_scope = None;
            self.visible = false;
            return self.view.draw_walk(cx, scope, walk);
        };

        // Use the `slide` value to position main_content.
        // slide=0.0 means fully shown; slide=1.0 means fully hidden (off-screen right).
        // We change both margins, since changing only the right one would also change the width while sliding.
        let offset = self.slide as f64 * MAX_PANEL_WIDTH;
        if let Some(mut main_content) = self.view(cx, ids!(main_content)).borrow_mut() {
            main_content.walk.margin.left = offset;
            main_content.walk.margin.right = -offset;
        }
        // Also derive the bg_view overlay alpha from `slide`.
        // The animator can only interpolate struct fields, not child view properties,
        // so we compute the bg color here from the smoothly-animated `slide` value.
        let mut bg_color = self.overlay_bg_color;
        bg_color.w *= 1.0 - self.slide;
        let bg_view = self.view(cx, ids!(bg_view));
        set_view_bg_color(cx, &bg_view, bg_color);

        // Set the user name, using the user ID as a fallback.
        self.label(cx, ids!(user_name)).set_text(cx, info.displayable_name());
        self.label(cx, ids!(user_id)).set_text(cx, info.user_id.as_str());

        // Set the avatar image, using the user name as a fallback.
        self.avatar(cx, ids!(avatar)).show_user(
            cx,
            &info.user_id,
            info.avatar_state.uri(),
            info.displayable_name(),
            None,
        );

        let verification_state = get_or_fetch_user_verification_state(cx, &info.user_id);
        let is_verified = verification_state == Some(UserVerificationState::Verified);
        self.user_verification_badge(cx, ids!(verification_badge)).show_state(cx, verification_state);
        self.view(cx, ids!(verified_label)).set_visible(cx, is_verified);
        self.view(cx, ids!(identity_reset_view)).set_visible(
            cx,
            !self.is_showing_current_account && verification_state == Some(UserVerificationState::VerificationViolation),
        );

        // Set the membership status and role in the room.
        self.view(cx, ids!(membership)).set_visible(cx, info.room.is_some());
        self.view(cx, ids!(membership_divider)).set_visible(cx, info.room.is_some());
        if let Some(room) = info.room.as_ref() {
            self.label(cx, ids!(membership_title_label)).set_text(cx, &room.membership_title());
            self.label(cx, ids!(membership_status_label)).set_text(cx, &room.membership_status(self.joined_at(room)));
            self.label(cx, ids!(role_info_label)).set_text(cx, room.role_in_room().as_ref());
        }

        // Draw and show/hide the buttons according to user and room membership info:
        // * `direct_message_button` is hidden if the user is the same as the account user,
        //    since you cannot direct message yourself.
        // * `verify_this_user_button` is hidden for the account user and for already-verified users.
        //    * A spinner shows next to it while we're sending this user a verification request.
        // * `copy_link_to_user_button` is always enabled with the same text.
        // * `jump_to_read_receipt_button` is hidden if there's no room, since there's no timeline to jump in.
        // * `block_user_button` is hidden if the user is the same as the account user,
        //    since you cannot block yourself.
        //    * The button text changes to "Unblock" if the user is already blocked.
        // * `report_user_button` is hidden if the user is the same as the account user.
        // * The moderation buttons are only shown if the account user can perform them on this user.
        self.button(cx, ids!(direct_message_button)).set_visible(cx, !self.is_showing_current_account);
        self.view(cx, ids!(verify_this_user_view)).set_visible(cx, !self.is_showing_current_account && !is_verified);
        self.view(cx, ids!(verify_this_user_spinner)).set_visible(
            cx,
            self.sending_verification_request_to.as_ref() == Some(&info.user_id),
        );
        if info.room.is_none() {
            self.button(cx, ids!(jump_to_read_receipt_button)).set_visible(cx, false);
        }

        let block_user_button = self.button(cx, ids!(block_user_button));
        block_user_button.set_visible(cx, !self.is_showing_current_account);
        // Unfortunately the Matrix SDK's RoomMember type does not properly track
        // the blocked state of a user, so we have to maintain it separately.
        let is_blocked = is_user_blocked(&info.user_id);
        block_user_button.set_text(
            cx,
            if is_blocked { "Unblock User" } else { "Block User" }
        );

        self.button(cx, ids!(report_user_button)).set_visible(cx, !self.is_showing_current_account);
        let abilities = self.member_abilities;
        self.view(cx, ids!(moderation_divider)).set_visible(cx, !abilities.is_empty());
        self.view(cx, ids!(moderation_actions)).set_visible(cx, !abilities.is_empty());
        self.button(cx, ids!(mute_user_button)).set_visible(cx, abilities.contains(MemberAbilities::CanMute));
        self.button(cx, ids!(unmute_user_button)).set_visible(cx, abilities.contains(MemberAbilities::CanUnmute));
        self.button(cx, ids!(kick_user_button)).set_visible(cx, abilities.contains(MemberAbilities::CanKick));
        self.button(cx, ids!(ban_user_button)).set_visible(cx, abilities.contains(MemberAbilities::CanBan));
        self.button(cx, ids!(unban_user_button)).set_visible(cx, abilities.contains(MemberAbilities::CanUnban));
        self.button(cx, ids!(remove_messages_button)).set_visible(cx, abilities.contains(MemberAbilities::CanRemoveMessages));

        self.view.draw_walk(cx, scope, walk)
    }
}


impl UserProfileSlidingPane {
    /// Returns `true` if this pane is currently being shown and isn't sliding out.
    pub fn is_currently_shown(&self, _cx: &mut Cx) -> bool {
        self.visible && !self.is_animating_out
    }

    /// Sets the info to be displayed in this user profile sliding pane.
    ///
    /// If there's no `room_member` (or no `room` at all), this function will attempt to
    /// retrieve the user's profile and room membership info from the local cache,
    /// and then submit a request to asynchronously fetch it from the server
    /// if it's not found in the cache.
    pub fn set_info(&mut self, cx: &mut Cx, mut info: UserProfilePaneInfo) {
        if info.room.as_ref().is_none_or(|room| room.room_member.is_none()) {
            let room_id = info.room.as_ref().map(|room| &room.room_id);
            match user_profile_cache::with_user_profile(
                cx,
                info.user_id.clone(),
                room_id,
                true,
                |profile, rooms| (profile.clone(), room_id.and_then(|id| rooms.get(id)).and_then(|entry| entry.loaded()).cloned())
            ) {
                Some((new_profile, Some(room_member))) => {
                    log!("Found user {} room member info in cache", info.user_id);
                    // Update avatar state, preferring that of the room member info.
                    if let Some(uri) = room_member.avatar_url() {
                        info.avatar_state = AvatarState::Known(Some(uri.to_owned()));
                    } else if new_profile.avatar_state.has_avatar() {
                        info.avatar_state = new_profile.avatar_state.clone();
                    }
                    // Update displayable username.
                    if info.username.is_none() {
                        info.username = room_member.display_name()
                            .map(|dn| dn.to_owned())
                            .or_else(|| new_profile.username.clone());
                    }
                    if let Some(room) = info.room.as_mut() {
                        room.room_member = Some(room_member);
                    }
                }
                // We don't have their room member info, so fill in what we can from their profile.
                Some((new_profile, None)) => {
                    if info.username.is_none() {
                        info.username = new_profile.username;
                    }
                    if !info.avatar_state.has_avatar() {
                        info.avatar_state = new_profile.avatar_state;
                    }
                }
                None => {}
            }
        }

        // If TSP is enabled, populate the TSP verification info for this user.
        #[cfg(feature = "tsp")] {
            use crate::tsp::verify_user::TspVerifyUserWidgetExt;
            self.view.tsp_verify_user(cx, ids!(tsp_verify_user))
                .show(cx, info.user_id.clone());
        }

        self.view.user_devices_section(cx, ids!(devices_section)).show_user(cx, info.user_id.clone());

        self.is_showing_current_account = current_user_id().is_some_and(|uid| uid == info.user_id);
        self.info = Some(info);
        self.member_abilities = MemberAbilities::empty();
        self.request_member_abilities();
        // If we couldn't find someone's join date the last time, try again.
        self.join_dates.retain(|_, joined_at| joined_at.is_some());
        self.request_join_date();
    }

    /// Requests what the current user can do to the shown user in the shown room, if there is one,
    /// along with the shown user's latest member info.
    fn request_member_abilities(&self) {
        if let Some(info) = self.info.as_ref()
            && let Some(room) = info.room.as_ref()
        {
            submit_async_request(MatrixRequest::GetMemberAbilities {
                room_id: room.room_id.clone(),
                user_id: info.user_id.clone(),
            });
        }
    }

    /// Returns when the shown user joined the given room, if we know.
    fn joined_at(&self, room: &RoomMembershipInfo) -> Option<MilliSecondsSinceUnixEpoch> {
        let member_event = room.member_event()?;
        match UserJoinDate::from(member_event) {
            UserJoinDate::Known(joined_at) => Some(joined_at),
            UserJoinDate::SeeReplacedEvent(_) => self.join_dates.get(member_event.event_id()).copied().flatten(),
            UserJoinDate::Unknown => None,
        }
    }

    /// Requests when the shown user joined the shown room, unless their latest member event already says so.
    fn request_join_date(&mut self) {
        if let Some(room) = self.info.as_ref().and_then(|info| info.room.as_ref())
            && let Some(member_event) = room.member_event()
            && matches!(UserJoinDate::from(member_event), UserJoinDate::SeeReplacedEvent(_))
            && let Entry::Vacant(entry) = self.join_dates.entry(member_event.event_id().to_owned())
        {
            entry.insert(None);
            submit_async_request(MatrixRequest::GetUserJoinDate {
                room_id: room.room_id.clone(),
                member_event: member_event.clone(),
            });
        }
    }

    /// Starts sliding this pane out right away, e.g., to make room for a modal.
    fn animate_out(&mut self, cx: &mut Cx) {
        self.cancel_scope = None;
        self.is_animating_out = true;
        // give up key focus if we still had it
        if cx.has_key_focus(self.view.area()) {
            cx.revert_key_focus();
        }
        self.animator_play(cx, ids!(panel.hide));
        self.redraw(cx);
    }

    pub fn show(&mut self, cx: &mut Cx) {
        self.visible = true;
        self.cancel_scope = Some(self.begin_cancel_scope(cx));
        self.opening_click = OpeningClick::new(cx);
        self.is_animating_out = false;
        cx.set_key_focus(self.view.area());
        self.animator_play(cx, ids!(panel.show));
        self.view(cx, ids!(bg_view)).set_visible(cx, true);
        // We cover what the user clicked to open us, so it never gets the hover-out event.
        cx.clear_all_hovers();

        self.view.button(cx, ids!(close_button)).reset_hover(cx);
        self.view.button(cx, ids!(direct_message_button)).reset_hover(cx);
        self.view.button(cx, ids!(verify_this_user_button)).reset_hover(cx);
        self.view.button(cx, ids!(withdraw_verification_button)).reset_hover(cx);
        self.view.button(cx, ids!(copy_link_to_user_button)).reset_hover(cx);
        self.view.button(cx, ids!(jump_to_read_receipt_button)).reset_hover(cx);
        self.view.button(cx, ids!(block_user_button)).reset_hover(cx);
        self.view.button(cx, ids!(report_user_button)).reset_hover(cx);
        self.view.button(cx, ids!(mute_user_button)).reset_hover(cx);
        self.view.button(cx, ids!(unmute_user_button)).reset_hover(cx);
        self.view.button(cx, ids!(kick_user_button)).reset_hover(cx);
        self.view.button(cx, ids!(ban_user_button)).reset_hover(cx);
        self.view.button(cx, ids!(unban_user_button)).reset_hover(cx);
        self.view.button(cx, ids!(remove_messages_button)).reset_hover(cx);
        self.redraw(cx);
    }
}

impl UserProfileSlidingPaneRef {
    /// See [`UserProfileSlidingPane::is_currently_shown()`]
    pub fn is_currently_shown(&self, cx: &mut Cx) -> bool {
        let Some(inner) = self.borrow() else { return false };
        inner.is_currently_shown(cx)
    }

    /// See [`UserProfileSlidingPane::set_info()`]
    pub fn set_info(&self, cx: &mut Cx, info: UserProfilePaneInfo) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.set_info(cx, info);
    }

    /// See [`UserProfileSlidingPane::show()`]
    pub fn show(&self, cx: &mut Cx) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.show(cx);
    }

    /// Hides the pane immediately and clears its state without animating it out.
    pub fn reset(&self, cx: &mut Cx) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.visible = false;
        inner.cancel_scope = None;
        inner.animator_cut(cx, ids!(panel.hide));
        inner.is_animating_out = false;
        inner.info = None;
        inner.view.user_devices_section(cx, ids!(devices_section)).reset(cx);
        inner.view(cx, ids!(bg_view)).set_visible(cx, false);
        // If this pane was never drawn, its area is empty, just like the key focus when nothing has it.
        let area = inner.view.area();
        if !area.is_empty() && cx.has_key_focus(area) {
            cx.revert_key_focus();
        }
        inner.redraw(cx);
    }
}
