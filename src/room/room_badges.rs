//! The pill-like badges that describe a room, e.g., who can join it and who can read its history.
//!
//! They're shown at the very beginning of a room's timeline and in its Room Info pane.

use makepad_widgets::*;
use matrix_sdk::ruma::{
    OwnedServerName, RoomVersionId,
    events::room::{guest_access::GuestAccess, history_visibility::HistoryVisibility, join_rules::JoinRule},
};

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    // A small outlined badge, which is colored by how open the setting is that it shows.
    let RoomBadge = RoundedView {
        visible: false
        width: Fit, height: Fit
        padding: Inset{top: 9, bottom: 9, left: 14, right: 14}
        show_bg: true
        draw_bg +: {
            color: (COLOR_PRIMARY)
            border_size: 1.0
            border_radius: 9.0
        }
        label := Label {
            width: Fit{max: FitBound.Rel{base: Base.Line, factor: 1.0}}
            padding: 0
            flow: Flow.Right{wrap: true}
            // A fit-width label only wraps once it has a max number of lines.
            // The longest possible address (255 bytes) takes up to 16 lines on a phone.
            max_lines: 16
            text_overflow: Ellipsis
            draw_text +: { text_style: REGULAR_TEXT {font_size: 9} }
            text: ""
        }
    }
    let GreenBadge = RoomBadge {
        draw_bg +: { border_color: (COLOR_FG_ACCEPT_GREEN) }
        label +: { draw_text +: { color: (COLOR_FG_ACCEPT_GREEN) } }
    }
    let BlueBadge = RoomBadge {
        draw_bg +: { border_color: (COLOR_ACTIVE_PRIMARY_DARKER) }
        label +: { draw_text +: { color: (COLOR_ACTIVE_PRIMARY_DARKER) } }
    }
    let OrangeBadge = RoomBadge {
        draw_bg +: { border_color: (COLOR_TEXT_WARNING_NOT_FOUND) }
        label +: { draw_text +: { color: (COLOR_TEXT_WARNING_NOT_FOUND) } }
    }
    let PurpleBadge = RoomBadge {
        draw_bg +: { border_color: (COLOR_TEXT_PURPLE) }
        label +: { draw_text +: { color: (COLOR_TEXT_PURPLE) } }
    }
    let GrayBadge = RoomBadge {
        draw_bg +: { border_color: (COLOR_TEXT_SUBTLE) }
        label +: { draw_text +: { color: (COLOR_TEXT_SUBTLE) } }
    }

    // A badge for each of a room's settings, see `RoomSettings::show()`.
    mod.widgets.RoomBadges = View {
        width: Fill, height: Fit
        flow: Flow.Right{wrap: true}
        spacing: 6
        wrap_spacing: 6

        encrypted := GreenBadge { label +: { text: "🔒 End-to-end encrypted" } }
        not_encrypted := OrangeBadge { label +: { text: "🔓 Not encrypted" } }
        invite_only := GreenBadge { label +: { text: "📩 Invite only" } }
        space_members_can_join := BlueBadge { label +: { text: "🧩 Space members can join" } }
        ask_to_join := BlueBadge { label +: { text: "🙋 Ask to join" } }
        anyone_can_join := BlueBadge { label +: { text: "🌐 Anyone can join" } }
        in_room_directory := BlueBadge { label +: { text: "🔎 In room directory" } }
        anyone_can_read := OrangeBadge { label +: { text: "👀 Anyone can read" } }
        full_history := BlueBadge { label +: { text: "📜 Members see all history" } }
        history_since_invite := GreenBadge { label +: { text: "📜 History since invite" } }
        history_since_joining := GreenBadge { label +: { text: "📜 History since joining" } }
        guests_allowed := OrangeBadge { label +: { text: "🧳 Guests allowed" } }
        limited_posting := PurpleBadge { label +: { text: "📣 Limited posting" } }
        local_only := GrayBadge {}
        room_version := GrayBadge {}
    }
}

/// The settings of a room that are shown as badges.
#[derive(Clone, Debug)]
pub struct RoomSettings {
    /// This is `None` if we don't know it yet.
    pub is_encrypted: Option<bool>,
    /// A room without a join rule is invite only.
    pub join_rule: Option<JoinRule>,
    /// A room without a history visibility shares all of its history with its members.
    pub history_visibility: Option<HistoryVisibility>,
    pub guest_access: Option<GuestAccess>,
    /// Whether only some of its members can send messages, e.g., just its moderators.
    pub is_posting_limited: bool,
    /// Whether it's listed in its server's room directory, which we only know for a room that we're creating.
    pub is_in_room_directory: bool,
    /// The server whose users are the only ones who can join it, if it doesn't federate.
    pub local_only_server: Option<OwnedServerName>,
    pub room_version: Option<RoomVersionId>,
}

impl RoomSettings {
    /// Shows these settings in the given `RoomBadges`.
    pub fn show(&self, cx: &mut Cx, badges: &WidgetRef) {
        let Self {
            is_encrypted,
            join_rule,
            history_visibility,
            guest_access,
            is_posting_limited,
            is_in_room_directory,
            local_only_server,
            room_version,
        } = self;
        // A room without these settings uses the defaults, which are invite-only with shared history.
        for (badge, is_shown) in [
            (id!(encrypted), *is_encrypted == Some(true)),
            (id!(not_encrypted), *is_encrypted == Some(false)),
            (id!(invite_only), matches!(join_rule, None | Some(JoinRule::Invite | JoinRule::Private))),
            (id!(space_members_can_join), matches!(join_rule, Some(JoinRule::Restricted(_) | JoinRule::KnockRestricted(_)))),
            (id!(ask_to_join), matches!(join_rule, Some(JoinRule::Knock | JoinRule::KnockRestricted(_)))),
            (id!(anyone_can_join), matches!(join_rule, Some(JoinRule::Public))),
            (id!(in_room_directory), *is_in_room_directory),
            (id!(anyone_can_read), matches!(history_visibility, Some(HistoryVisibility::WorldReadable))),
            (id!(full_history), matches!(history_visibility, None | Some(HistoryVisibility::Shared))),
            (id!(history_since_invite), matches!(history_visibility, Some(HistoryVisibility::Invited))),
            (id!(history_since_joining), matches!(history_visibility, Some(HistoryVisibility::Joined))),
            (id!(guests_allowed), matches!(guest_access, Some(GuestAccess::CanJoin))),
            (id!(limited_posting), *is_posting_limited),
        ] {
            badges.child(badge).set_visible(cx, is_shown);
        }
        show_badge(cx, badges, id!(local_only), local_only_server.as_ref().map(|server| format!("🏠 {server} users only")));
        show_badge(cx, badges, id!(room_version), room_version.as_ref().map(|version| format!("🔢 Room {}", format_room_version(version))));
    }
}

/// Shows one of the given badges with the given text, or hides it if there is none.
pub fn show_badge(cx: &mut Cx, badges: &WidgetRef, badge: LiveId, text: Option<String>) {
    let badge = badges.child(badge);
    badge.set_visible(cx, text.is_some());
    if let Some(text) = text {
        badge.child(id!(label)).set_text(cx, &text);
    }
}

/// Returns a room version as we show it, e.g., "v11", or the whole ID of an unstable version.
pub fn format_room_version(room_version: &RoomVersionId) -> String {
    match room_version.as_str().parse::<u32>() {
        Ok(number) => format!("v{number}"),
        Err(_) => room_version.to_string(),
    }
}
