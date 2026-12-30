//! Finds out when a user joined a room.
//!
//! A room's state only has each user's latest member event, and a new name or avatar replaces that event too.
//! So if it's not the one of them joining, we have to go back through the events that were replaced.

use makepad_widgets::{Cx, log};
use matrix_sdk::{
    Client, Room,
    config::RequestConfig,
    ruma::{
        MilliSecondsSinceUnixEpoch, OwnedEventId, OwnedRoomId,
        events::room::member::{MembershipState, SyncRoomMemberEvent},
    },
};

use crate::sliding_sync::get_room_event_cache;

/// The most replaced events to go back through, since each one is a separate request to the homeserver
/// and some users change their name all the time.
const MAX_REPLACED_EVENTS: usize = 50;

/// The result of a [`crate::sliding_sync::MatrixRequest::GetUserJoinDate`] request.
///
/// This is NOT a widget action.
#[derive(Debug)]
pub struct UserJoinDateFetched {
    /// The ID of the member event that was given in the request.
    pub event_id: OwnedEventId,
    /// `None` if we couldn't find out, e.g., because we're not allowed to see that far back.
    pub joined_at: Option<MilliSecondsSinceUnixEpoch>,
}

/// What a user's member event says about when they joined the room.
pub enum UserJoinDate {
    /// This is the event of them joining.
    Known(MilliSecondsSinceUnixEpoch),
    /// They were probably in the room already, so the event that this one replaced knows more.
    SeeReplacedEvent(OwnedEventId),
    /// They're not in the room, or the homeserver doesn't tell us enough.
    Unknown,
}
impl From<&SyncRoomMemberEvent> for UserJoinDate {
    fn from(event: &SyncRoomMemberEvent) -> Self {
        let Some(event) = event.as_original().filter(|event| event.content.membership == MembershipState::Join) else {
            return Self::Unknown;
        };
        let previous_membership = event.unsigned.prev_content.as_ref().map(|content| &content.membership);
        match (previous_membership, &event.unsigned.replaces_state) {
            (Some(MembershipState::Join) | None, Some(replaced_event_id)) => Self::SeeReplacedEvent(replaced_event_id.clone()),
            (Some(MembershipState::Join), None) => Self::Unknown,
            // They had left or were invited, or this is their first event in the room.
            (Some(_), _) | (None, None) => Self::Known(event.origin_server_ts),
        }
    }
}

/// Finds out when the user of the given member event joined the given room,
/// which gets posted as a [`UserJoinDateFetched`] action.
pub async fn fetch_user_join_date(client: Client, room_id: OwnedRoomId, member_event: SyncRoomMemberEvent) {
    let event_id = member_event.event_id().to_owned();
    let joined_at = match client.get_room(&room_id) {
        Some(room) => find_join_date(&room, member_event).await,
        None => None,
    };
    Cx::post_action(UserJoinDateFetched { event_id, joined_at });
}

async fn find_join_date(room: &Room, mut event: SyncRoomMemberEvent) -> Option<MilliSecondsSinceUnixEpoch> {
    // Unlike the list of members, the room's history says whether the user was in the room before this event.
    if let Some((event_cache, _drop_handles)) = get_room_event_cache(&room.client(), room.room_id()).await
        && let Ok(Some(event_in_history)) = event_cache.find_event(event.event_id()).await
        && let Ok(event_in_history) = event_in_history.raw().deserialize_as_unchecked()
    {
        event = event_in_history;
    }

    for _ in 0..MAX_REPLACED_EVENTS {
        let replaced_event_id = match UserJoinDate::from(&event) {
            UserJoinDate::Known(joined_at) => return Some(joined_at),
            UserJoinDate::SeeReplacedEvent(replaced_event_id) => replaced_event_id,
            UserJoinDate::Unknown => return None,
        };
        let replaced_event = room.load_or_fetch_event(&replaced_event_id, Some(RequestConfig::short_retry())).await
            .inspect_err(|e| log!("Couldn't find out when {} joined {}: {e}", event.state_key(), room.room_id()))
            .ok()?;
        let replaced_event: SyncRoomMemberEvent = replaced_event.raw().deserialize_as_unchecked().ok()?;
        if *replaced_event.membership() != MembershipState::Join {
            return Some(event.origin_server_ts());
        }
        event = replaced_event;
    }
    None
}
