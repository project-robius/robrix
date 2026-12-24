//! A background task that removes rooms and invites that are gone, but that the sync didn't mention.
//!
//! If the user leaves a room or declines an invite on another device while Robrix isn't syncing, or the homeserver's admins
//! delete a room, the homeserver may never tell us. For example, once the user forgets a room, which most clients do
//! right after declining an invite to it, Synapse only mentions it if few other rooms have something new.

use std::time::Duration;
use eyeball::Subscriber;
use makepad_widgets::{log, warning};
use matrix_sdk::{Client, RoomState, config::RequestConfig};
use matrix_sdk_ui::room_list_service;
use ruma::{OwnedRoomId, RoomId, api::client::membership::joined_rooms};
use rustc_hash::FxHashSet;

use crate::notifications::{fetch_invited_rooms, fetch_rooms};

/// How long the sync gets to mention these rooms by itself, since it also says who removed the user from a room.
const SYNC_GRACE_PERIOD: Duration = Duration::from_secs(5);

/// The most open invites that we fetch. If the user has more, we can't tell which ones are gone.
const MAX_INVITES: u32 = 1000;

/// Removes the rooms and invites that are gone whenever syncing has caught up again.
pub async fn leftover_rooms_handler(client: Client, mut sync_state: Subscriber<room_list_service::State>) {
    loop {
        while !matches!(sync_state.get(), room_list_service::State::Running) {
            if sync_state.next().await.is_none() { return }
        }
        tokio::time::sleep(SYNC_GRACE_PERIOD).await;
        if let Err(e) = remove_leftover_rooms(&client).await {
            warning!("Couldn't check for leftover rooms: {e:#}");
        }
        while matches!(sync_state.get(), room_list_service::State::Running) {
            if sync_state.next().await.is_none() { return }
        }
    }
}

/// Asks the homeserver which rooms the user is in or invited to, and removes the others that we know.
async fn remove_leftover_rooms(client: &Client) -> anyhow::Result<()> {
    let known_rooms = [client.joined_rooms(), client.invited_rooms()].concat();
    let joined_room_ids: FxHashSet<OwnedRoomId> = client.send(joined_rooms::v3::Request::new())
        .with_request_config(RequestConfig::short_retry())
        .await?
        .joined_rooms.into_iter().collect();
    let mut rooms = Vec::new();
    for room in known_rooms {
        if joined_room_ids.contains(room.room_id()) { continue }
        // The homeserver leaves out invites from blocked users too, but those come back once the user unblocks them.
        if let Ok(invite) = room.invite_details().await && client.is_user_ignored(&invite.inviter_id).await { continue }
        rooms.push(room);
    }
    if rooms.is_empty() { return Ok(()) }

    let Some(invited_rooms) = fetch_invited_rooms(client, MAX_INVITES).await? else { return Ok(()) };
    rooms.retain(|room| !invited_rooms.iter().any(|invited_room| invited_room.room_id() == room.room_id()));
    if rooms.is_empty() { return Ok(()) }

    // In case the user just joined one of them, or got invited to it, we also ask about each of them.
    let room_ids: Vec<&RoomId> = rooms.iter().map(|room| room.room_id()).collect();
    let (fetched_client, _) = fetch_rooms(client, &room_ids, FxHashSet::default()).await?;
    for room in &rooms {
        let is_gone = match fetched_client.get_room(room.room_id()) {
            Some(fetched_room) => match fetched_room.state() {
                RoomState::Left | RoomState::Banned => true,
                // The SDK assumes this if the homeserver says nothing about the user.
                RoomState::Joined => fetched_room.get_member_no_sync(room.own_user_id()).await?.is_none(),
                RoomState::Invited | RoomState::Knocked => false,
            },
            None => true,
        };
        if is_gone {
            log!("Removing room {}, which the user is no longer in or invited to.", room.room_id());
            room.mark_as_left().await?;
        }
    }
    Ok(())
}
