//! Widgets, types, and functions related to a Matrix room.

use makepad_widgets::ScriptVm;
use matrix_sdk::{Client, RoomDisplayName, RoomHeroWithProfile, RoomState, room_preview::RoomPreview};
use ruma::{OwnedMxcUri, OwnedRoomAliasId, OwnedRoomId, OwnedRoomOrAliasId, OwnedServerName, UserId, room::{JoinRuleSummary, RoomType}};

use crate::shared::avatar::{AvatarImage, AvatarKind};
use crate::sliding_sync::is_in_allowed_room;
use crate::utils::{RoomNameId, get_name_or_alias};
use membership::JoinMethod;
use room_topic::RoomTopic;

pub mod attachment_buttons;
pub mod input_bar_glow;
pub mod leave_warning;
pub mod membership;
pub mod message_list;
pub mod pane_dock;
pub mod pinned_messages_list;
pub mod pinned_messages_strip;
pub mod reply_preview;
pub mod room_action_bar;
pub mod room_badges;
pub mod room_info;
pub mod room_info_strip;
pub mod room_members_list;
pub mod room_membership_footer;
pub mod room_pane;
pub mod room_tab_hover_card;
pub mod room_tabs;
pub mod room_topic;
pub mod room_input_bar;
pub mod room_display_filter;
pub mod threads_list;
pub mod typing_notice;

pub fn script_mod(vm: &mut ScriptVm) {
    room_action_bar::script_mod(vm);
    room_tab_hover_card::script_mod(vm);
    room_tabs::script_mod(vm);
    reply_preview::script_mod(vm);
    attachment_buttons::script_mod(vm);
    room_membership_footer::script_mod(vm);
    room_input_bar::script_mod(vm);
    input_bar_glow::script_mod(vm);
    leave_warning::script_mod(vm);
    room_info_strip::script_mod(vm);
    typing_notice::script_mod(vm);
    room_members_list::script_mod(vm);
    message_list::script_mod(vm);
    pinned_messages_list::script_mod(vm);
    pinned_messages_strip::script_mod(vm);
    threads_list::script_mod(vm);
    room_badges::script_mod(vm);
    room_info::script_mod(vm);
    pane_dock::script_mod(vm);
}

/// Info about a room, either partially or completely known.
///
/// This is useful to represent a room that you may want to know more about,
/// but haven't yet fetched the full room preview,
/// such as a room to navigate to, or a room to join.
#[derive(Clone, Debug)]
#[allow(clippy::large_enum_variant)]
pub enum BasicRoomDetails {
    /// We only know the room's ID, so we'll need to fetch the room preview
    /// to get more info about the room.
    // Implementation Note: instead of just a room ID, this variant contains
    // a `RoomNameId` with an `Empty` name so that we can borrow it
    // in the `room_name_id()` method below.
    RoomId(RoomNameId),
    /// We know the room's displayable name, but nothing else.
    Name(RoomNameId),
    /// We know the room's name and the servers to ask about it, but nothing else.
    NameAndVia {
        room_name_id: RoomNameId,
        via: Vec<OwnedServerName>,
    },
    /// We know the room's name and avatar,
    /// but not any auxiliary info like topic, aliases, etc.
    NameAndAvatar {
        room_name_id: RoomNameId,
        room_avatar: RoomAvatar,
    },
    /// We have fetched the full preview for this room,
    /// including its avatar and all other possible info about it.
    FetchedRoomPreview(FetchedRoomPreview),
}
impl From<FetchedRoomPreview> for BasicRoomDetails {
    fn from(frp: FetchedRoomPreview) -> Self {
       BasicRoomDetails::FetchedRoomPreview(frp)
    }
}
impl BasicRoomDetails {
    pub fn room_id(&self) -> &OwnedRoomId {
        match self {
            Self::RoomId(room_name_id)
            | Self::Name(room_name_id)
            | Self::NameAndVia { room_name_id, .. }
            | Self::NameAndAvatar { room_name_id, ..} => room_name_id.room_id(),
            Self::FetchedRoomPreview(frp) => frp.room_name_id.room_id(),
        }
    }

    /// Returns the displayable name of this room.
    ///
    /// If this is the `RoomId` variant, the name will be `Empty`.
    pub fn room_name_id(&self) -> &RoomNameId {
        match self {
            Self::RoomId(room_name_id)
            | Self::Name(room_name_id)
            | Self::NameAndVia { room_name_id, .. }
            | Self::NameAndAvatar { room_name_id, .. } => room_name_id,
            Self::FetchedRoomPreview(frp) => &frp.room_name_id,
        }
    }

    /// Returns the avatar of this room.
    ///
    /// If this is the `RoomId`, `Name`, or `NameAndVia` variants, the avatar will be empty.
    pub fn room_avatar(&self) -> &RoomAvatar {
        match self {
            Self::RoomId(_)
            | Self::Name(_)
            | Self::NameAndVia { .. } => &EMPTY_AVATAR,
            Self::NameAndAvatar { room_avatar, ..} => room_avatar,
            Self::FetchedRoomPreview(frp) => &frp.room_avatar,
        }
    }

    /// Returns the servers to ask about this room when joining it, if any are known.
    pub fn via(&self) -> &[OwnedServerName] {
        match self {
            Self::NameAndVia { via, .. } => via,
            Self::FetchedRoomPreview(frp) => &frp.via,
            _ => &[],
        }
    }

    /// Returns the alias to join this room through, if we found the room by its alias.
    pub fn alias(&self) -> Option<&OwnedRoomAliasId> {
        match self {
            Self::FetchedRoomPreview(frp) => frp.alias.as_ref(),
            _ => None,
        }
    }

    /// Returns whether this is a space, which we only know from its fetched preview.
    pub fn is_space(&self) -> bool {
        matches!(self, Self::FetchedRoomPreview(frp) if frp.room_type == Some(RoomType::Space))
    }

    /// Returns whether this is a space that we've joined, according to its fetched preview.
    pub fn is_joined_space(&self) -> bool {
        matches!(self, Self::FetchedRoomPreview(frp)
            if frp.room_type == Some(RoomType::Space) && frp.state == Some(RoomState::Joined)
        )
    }
}

/// The older room that a room replaced, if that room is the newer version of an upgraded room.
#[derive(Clone, Debug, PartialEq)]
pub struct PredecessorRoomDetails {
    /// The older room's ID, plus the newer room's name, since upgrading a room copies its name over.
    pub room_name_id: RoomNameId,
    /// The servers to ask about the older room when joining it.
    pub via: Vec<OwnedServerName>,
}
impl PredecessorRoomDetails {
    /// Returns the details of the older room with the given ID, which a newer room named `newer_room_name` replaced.
    pub fn new(room_id: OwnedRoomId, newer_room_name: Option<RoomDisplayName>, newer_room_creator: Option<&UserId>) -> Self {
        Self {
            // Upgrading a room copies its name over, so the older room usually has the same name as the newer one.
            room_name_id: RoomNameId::from((newer_room_name, room_id)),
            // Whoever upgraded the older room created the newer one, so their homeserver is in the older room.
            via: newer_room_creator.map(|creator| creator.server_name().to_owned()).into_iter().collect(),
        }
    }
}
impl From<PredecessorRoomDetails> for BasicRoomDetails {
    fn from(predecessor: PredecessorRoomDetails) -> Self {
        BasicRoomDetails::NameAndVia { room_name_id: predecessor.room_name_id, via: predecessor.via }
    }
}


/// Actions related to room previews being fetched.
#[derive(Debug)]
pub enum RoomPreviewAction {
    Fetched {
        /// The room alias/ID that was originally sent with the preview request.
        room_or_alias_id: OwnedRoomOrAliasId,
        result: Result<FetchedRoomPreview, matrix_sdk::Error>,
    },
}

/// A modified [`RoomPreview`], augmented with the room's avatar.
#[derive(Clone, Debug)]
pub struct FetchedRoomPreview {
    /// The room's ID and displayable name.
    pub room_name_id: RoomNameId,
    /// The room's avatar, ready to be displayed.
    pub room_avatar: RoomAvatar,
    /// The servers this preview was fetched through, which can also be asked when joining the room.
    pub via: Vec<OwnedServerName>,
    /// The alias this preview was fetched through, if any, which can also be used to join the room.
    pub alias: Option<OwnedRoomAliasId>,
    /// How we can join this room, as far as we know.
    pub join_method: JoinMethod,

    // Below: copied from the `RoomPreview` struct.

    /// The canonical alias for the room.
    pub canonical_alias: Option<OwnedRoomAliasId>,
    /// The room's topic, if set.
    pub topic: Option<RoomTopic>,
    /// The number of joined members.
    pub num_joined_members: u64,
    /// The number of active members, if known (joined + invited).
    pub num_active_members: Option<u64>,
    /// The room type (space, custom) or nothing, if it's a regular room.
    pub room_type: Option<RoomType>,
    /// What's the join rule for this room?
    pub join_rule: Option<JoinRuleSummary>,
    /// Is the room world-readable (i.e. is its history_visibility set to
    /// world_readable)?
    pub is_world_readable: Option<bool>,
    /// Has the current user been invited/joined/left this room?
    ///
    /// Set to `None` if the room is unknown to the user.
    pub state: Option<RoomState>,
    /// The `m.room.direct` state of the room, if known.
    pub is_direct: Option<bool>,
    /// Room heroes.
    pub heroes: Option<Vec<RoomHeroWithProfile>>,
}
impl FetchedRoomPreview {
    pub fn from(
        client: &Client,
        room_preview: RoomPreview,
        via: Vec<OwnedServerName>,
        alias: Option<OwnedRoomAliasId>,
    ) -> Self {
        // For a room we're in or banned from, the preview's name is the SDK's computed name as a string,
        // so we use the name from our own copy of that room instead.
        let display_name = if matches!(room_preview.state, Some(RoomState::Joined | RoomState::Banned))
            && let Some(room) = client.get_room(&room_preview.room_id)
        {
            let canonical_alias = room.canonical_alias().or_else(|| room_preview.canonical_alias.clone());
            let mut alt_aliases = room.alt_aliases();
            alt_aliases.extend(alias.clone());
            get_name_or_alias(room.cached_display_name(), canonical_alias.as_deref(), &alt_aliases)
        } else {
            get_name_or_alias(
                room_preview.name.filter(|name| !name.is_empty()).map(RoomDisplayName::Named),
                room_preview.canonical_alias.as_deref(),
                alias.as_slice(),
            )
        };
        let join_method = JoinMethod::new(
            room_preview.join_rule.as_ref(),
            is_in_allowed_room(client, room_preview.join_rule.as_ref()),
        );
        let room_name_id = RoomNameId::new(display_name, room_preview.room_id, room_preview.room_type == Some(RoomType::Space));
        Self {
            room_avatar: RoomAvatar::new(&room_name_id, room_preview.avatar_url, room_preview.heroes.as_deref().unwrap_or_default()),
            room_name_id,
            via,
            alias,
            join_method,
            canonical_alias: room_preview.canonical_alias,
            topic: RoomTopic::new(room_preview.topic.as_deref(), room_preview.topic_html.as_deref()),
            num_joined_members: room_preview.num_joined_members,
            num_active_members: room_preview.num_active_members,
            room_type: room_preview.room_type,
            join_rule: room_preview.join_rule,
            is_world_readable: room_preview.is_world_readable,
            state: room_preview.state,
            is_direct: room_preview.is_direct,
            heroes: room_preview.heroes,
        }
    }

    /// Corrects whether this is a space or a room, which we don't always know when we get its preview.
    pub fn set_is_space(&mut self, is_space: bool) {
        self.room_type = is_space.then_some(RoomType::Space);
        self.room_name_id.set_is_space(is_space);
        if let Some(image) = self.room_avatar.image.as_mut() {
            image.kind = if is_space { AvatarKind::Space } else { AvatarKind::Room };
        }
    }
}


static EMPTY_AVATAR: RoomAvatar = RoomAvatar { image: None, first_letter: String::new() };

/// The avatar of a room or space.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RoomAvatar {
    /// The avatar's image, if there is one.
    pub image: Option<AvatarImage>,
    /// The first letter of the room's name, which is shown instead if that image doesn't exist or is hidden.
    pub first_letter: String,
}
impl RoomAvatar {
    /// Returns the avatar of the room or space with the given name and avatar URL.
    ///
    /// A room with no avatar of its own shows the avatar of the one other person in it, if it has only one.
    /// The `heroes`, i.e., a few of the room's other members, tell us who that is.
    pub fn new(room_name_id: &RoomNameId, avatar_url: Option<OwnedMxcUri>, heroes: &[RoomHeroWithProfile]) -> Self {
        let image = match heroes {
            _ if room_name_id.is_space() => avatar_url.map(|uri| AvatarImage { uri, kind: AvatarKind::Space }),
            // Some homeservers already give us that person's avatar as the room's avatar.
            [RoomHeroWithProfile { user_id, avatar_url: Some(hero_avatar_url), .. }]
                if avatar_url.as_ref().is_none_or(|url| url == hero_avatar_url) =>
            {
                Some(AvatarImage::of_user(user_id, hero_avatar_url.clone()))
            }
            _ => avatar_url.map(|uri| AvatarImage { uri, kind: AvatarKind::Room }),
        };
        Self { image, first_letter: room_name_id.first_letter().unwrap_or("?").to_owned() }
    }
}
