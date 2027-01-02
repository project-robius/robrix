//! A background task that watches a room's info and notification modes
//! while the UI shows its room info pane (or keeps that pane's saved state).

use std::sync::Arc;
use makepad_widgets::{error, warning, Cx};
use matrix_sdk::{
    deserialized_responses::SyncOrStrippedState,
    notification_settings::{IsEncrypted, IsOneToOne, NotificationSettings, RoomNotificationMode},
    room::RoomMemberRole,
    ruma::{
        OwnedRoomId,
        api::{client::state::get_state_event_for_key, error::ErrorKind},
        events::{
            AnySyncStateEvent, MessageLikeEventType, StateEventType, SyncStateEvent,
            room::{
                create::RoomCreateEventContent,
                guest_access::{GuestAccess, RoomGuestAccessEventContent, SyncRoomGuestAccessEvent},
                join_rules::{AllowRule, JoinRule},
            },
            space::child::SpaceChildEventContent,
        },
        serde::Raw,
    },
    Room, RoomState,
};
use tokio::{runtime::Handle, sync::{broadcast::error::RecvError, mpsc::UnboundedReceiver, watch, Notify}, task::JoinHandle};

use crate::{
    profile::user_profile::member_display_name,
    room::{
        PredecessorRoomDetails, RoomAvatar,
        room_info::{NOTIFICATION_MODES, RoomInfoAction, RoomInfoDetails, RoomNotificationModes, StoredRoomDetails},
        room_members_list::role_text,
        room_topic::RoomTopic,
    },
    settings::notification_settings::stringify_notification_rules_error,
    shared::popup_list::{enqueue_popup_notification, PopupKind},
    sliding_sync::wait_to_retry_if_offline,
    utils::{RoomNameId, get_name_or_alias},
};

/// Posts the given room's info and notification modes initially, whenever they change, and whenever
/// `resend_notifier` is notified, and sets the room's notification mode to each one from `new_modes`.
pub async fn room_info_subscriber_handler(
    room: Room,
    resend_notifier: Arc<Notify>,
    mut new_modes: UnboundedReceiver<Option<RoomNotificationMode>>,
) {
    let room_id = room.room_id().to_owned();
    Handle::current().spawn({
        let room = room.clone();
        async move {
            if let Err(error) = room.request_encryption_state().await {
                warning!("Failed to get the encryption state of room {}: {error}", room.room_id());
            }
        }
    });
    // We change notification modes with these same settings, which update themselves right away,
    // whereas other instances only see the change once the server sends it back to us.
    let notification_settings = room.client().notification_settings().await;
    let mut notification_settings_changes = notification_settings.subscribe_to_changes();
    let mut room_info_stream = room.subscribe_info();
    // A space says which rooms are in it, but those rooms don't. We also show its name and avatar.
    let space_handler = room.client().add_event_handler({
        let (room_id, resend_notifier) = (room_id.clone(), resend_notifier.clone());
        // Once a room is taken out of a space, that event is empty, so it can't be deserialized.
        move |event: Raw<AnySyncStateEvent>, space: Room| {
            let has_changed = match event.get_field("type") {
                Ok(Some(StateEventType::SpaceChild)) => matches!(event.get_field::<OwnedRoomId>("state_key"), Ok(Some(child_id)) if child_id == room_id),
                Ok(Some(StateEventType::RoomName | StateEventType::RoomAvatar)) => space.is_space(),
                _ => false,
            };
            if has_changed {
                resend_notifier.notify_one();
            }
            std::future::ready(())
        }
    });
    let _space_handler_guard = room.client().event_handler_drop_guard(space_handler);
    // Our homeserver only tells us by itself whether guests can join once that changes, so we ask for it first.
    let (guest_access_sender, mut guest_access) = watch::channel(None);
    let guest_access_handler = room.add_event_handler({
        let guest_access_sender = guest_access_sender.clone();
        move |event: SyncRoomGuestAccessEvent| {
            let are_guests_allowed = event.as_original().is_some_and(|event| event.content.guest_access == GuestAccess::CanJoin);
            guest_access_sender.send_replace(Some(are_guests_allowed));
            std::future::ready(())
        }
    });
    let _guest_access_handler_guard = room.client().event_handler_drop_guard(guest_access_handler);
    Handle::current().spawn({
        let room = room.clone();
        async move {
            while !guest_access_sender.is_closed() {
                match are_guests_allowed(&room).await {
                    Ok(are_guests_allowed) => {
                        guest_access_sender.send_if_modified(|known| {
                            let is_new = known.is_none();
                            known.get_or_insert(are_guests_allowed);
                            is_new
                        });
                        break;
                    }
                    Err(error) if wait_to_retry_if_offline(&error).await => {}
                    Err(error) => {
                        warning!("Failed to get whether guests can join room {}: {error}", room.room_id());
                        break;
                    }
                }
            }
        }
    });
    let mut stored_details = StoredRoomDetails::default();
    let mut knew_members = false;
    let mut posted_details = None;
    let mut posted_modes = None;
    let mut should_resend = true;
    let mut members_task: Option<JoinHandle<()>> = None;

    loop {
        // The UI asks us to post everything again when the room's members or their roles have changed.
        // A room that we've just joined doesn't have its creation event yet.
        if should_resend || stored_details.created.is_none() || knew_members != room.were_members_synced() {
            knew_members = room.were_members_synced();
            stored_details = look_up_stored_details(&room).await;
        }
        let are_guests_allowed = guest_access.borrow_and_update().unwrap_or(false);
        let details = get_room_info_details(&room, are_guests_allowed, stored_details.clone());
        // Opening the room also fetches its members, but that fails if our homeserver takes too long
        // to get to know them. So we try again whenever something changes, until we know how many there are.
        if details.num_joined_members == 0 && members_task.as_ref().is_none_or(|task| task.is_finished()) {
            members_task = Some(Handle::current().spawn({
                let room = room.clone();
                async move {
                    if let Err(error) = room.sync_members().await {
                        warning!("Failed to get the members of room {}: {error}", room.room_id());
                    }
                }
            }));
        }
        if should_resend || posted_details.as_ref() != Some(&details) {
            Cx::post_action(RoomInfoAction::Updated { room_id: room_id.clone(), details: details.clone() });
            posted_details = Some(details);
        }
        let modes = get_notification_modes(&notification_settings, &room).await;
        if should_resend || posted_modes != Some(modes) {
            Cx::post_action(RoomInfoAction::NotificationModesUpdated { room_id: room_id.clone(), modes });
            posted_modes = Some(modes);
        }

        should_resend = tokio::select! {
            room_info = room_info_stream.next() => {
                if room_info.is_none() { break }
                false
            }
            change = notification_settings_changes.recv() => {
                if matches!(change, Err(RecvError::Closed)) { break }
                false
            }
            Some(mut mode) = new_modes.recv() => {
                while let Ok(newer_mode) = new_modes.try_recv() {
                    mode = newer_mode;
                }
                // This finishes even if we're stopped, but we wait for it so that changes are made in order.
                let _ = Handle::current().spawn({
                    let (room, notification_settings) = (room.clone(), notification_settings.clone());
                    async move { set_notification_mode(&room, &notification_settings, mode).await }
                }).await;
                // Even if that failed, the UI must show the room's actual mode again.
                true
            }
            Ok(()) = guest_access.changed() => false,
            _ = resend_notifier.notified() => true,
        };
    }
}

/// Sets the notification mode of the given room, whose info isn't being watched,
/// or resets it to the default mode if `mode` is `None`.
pub async fn set_room_notification_mode(room: Room, mode: Option<RoomNotificationMode>) {
    let notification_settings = room.client().notification_settings().await;
    set_notification_mode(&room, &notification_settings, mode).await;
    Cx::post_action(RoomInfoAction::NotificationModesUpdated {
        room_id: room.room_id().to_owned(),
        modes: get_notification_modes(&notification_settings, &room).await,
    });
}

async fn set_notification_mode(room: &Room, notification_settings: &NotificationSettings, mode: Option<RoomNotificationMode>) {
    let result = match mode {
        Some(mode) => notification_settings.set_room_notification_mode(room.room_id(), mode).await,
        None => notification_settings.delete_user_defined_room_rules(room.room_id()).await,
    };
    let room_name_id = RoomNameId::from_room(room).await;
    let label = NOTIFICATION_MODES.iter().find(|(m, _)| *m == mode).map_or("", |(_, label)| *label);
    match result {
        Ok(()) => enqueue_popup_notification(
            format!("Successfully set the notifications of \"{room_name_id}\" to \"{label}\"."),
            PopupKind::Success,
            Some(4.0),
        ),
        Err(error) => {
            error!("Failed to set the notification mode of room {room_name_id:?} to {mode:?}: {error}");
            enqueue_popup_notification(
                format!("Failed to set the notifications of \"{room_name_id}\" to \"{label}\": {}", stringify_notification_rules_error()),
                PopupKind::Error,
                None,
            );
        }
    }
}

/// Returns how many people have joined the given room, including us, or 0 if we don't know that yet.
///
/// Right after our homeserver has joined a room on another homeserver, it only knows about us,
/// and it might not tell us the right number later. But we know it once we've fetched all the members.
pub fn num_joined_members(room: &Room) -> u64 {
    match room.joined_members_count() {
        1 if !room.were_members_synced() => 0,
        count => count,
    }
}

/// Returns the given room's join rule, and the spaces whose members can join if that rule says so,
/// with `None` for each one that the user isn't in.
fn get_join_rule(room: &Room) -> (JoinRule, Vec<Option<RoomNameId>>) {
    let join_rule = room.join_rule().unwrap_or(JoinRule::Invite);
    let joinable_from: Vec<_> = match &join_rule {
        JoinRule::Restricted(restricted) | JoinRule::KnockRestricted(restricted) => restricted.allow.iter()
            .filter_map(|rule| match rule {
                AllowRule::RoomMembership(membership) => Some(room.client().get_room(&membership.room_id)),
                _ => None,
            })
            .map(|space| space
                .filter(|space| space.state() == RoomState::Joined)
                .map(|space| RoomNameId::from_cached_name(&space))
            )
            .collect(),
        _ => Vec::new(),
    };
    // Without any spaces, a rule about them is the same as the one that doesn't mention them.
    let join_rule = match join_rule {
        JoinRule::Private => JoinRule::Invite,
        JoinRule::Restricted(_) if joinable_from.is_empty() => JoinRule::Invite,
        JoinRule::KnockRestricted(_) if joinable_from.is_empty() => JoinRule::Knock,
        join_rule => join_rule,
    };
    (join_rule, joinable_from)
}

/// Asks our homeserver whether guests can join the given room.
async fn are_guests_allowed(room: &Room) -> matrix_sdk::Result<bool> {
    let request = get_state_event_for_key::v3::Request::new(
        room.room_id().to_owned(),
        StateEventType::RoomGuestAccess,
        String::new(),
    );
    match room.client().send(request).await {
        Ok(response) => {
            let content = response.into_content().deserialize_as_unchecked::<RoomGuestAccessEventContent>()?;
            Ok(content.guest_access == GuestAccess::CanJoin)
        }
        Err(e) if matches!(e.client_api_error_kind(), Some(ErrorKind::NotFound)) => Ok(false),
        Err(e) => Err(e.into()),
    }
}

fn get_room_info_details(room: &Room, are_guests_allowed: bool, stored: StoredRoomDetails) -> RoomInfoDetails {
    let encryption_state = room.encryption_state();
    let (join_rule, joinable_from) = get_join_rule(room);
    let alias = room.canonical_alias().or_else(|| room.alt_aliases().into_iter().next());
    let mut other_addresses = Vec::new();
    for address in room.alt_aliases() {
        if Some(&address) != alias.as_ref() && !other_addresses.contains(&address) {
            other_addresses.push(address);
        }
    }
    RoomInfoDetails {
        topic: RoomTopic::of_room(room),
        alias,
        is_encrypted: (!encryption_state.is_unknown()).then(|| encryption_state.is_encrypted()),
        num_joined_members: num_joined_members(room),
        predecessor_room: room.predecessor_room()
            .map(|predecessor| PredecessorRoomDetails::new(
                predecessor.room_id,
                Some(get_name_or_alias(room.cached_display_name(), room.canonical_alias().as_deref(), &room.alt_aliases())),
                room.creators().as_deref().and_then(<[_]>::first).map(|creator| &**creator),
            )),
        num_pinned_messages: room.pinned_event_ids().map_or(0, |event_ids| event_ids.len()),
        is_favorite: room.is_favourite(),
        is_low_priority: room.is_low_priority(),
        join_rule,
        joinable_from,
        local_only_server: room.create_content()
            .filter(|content| !content.federate)
            .map(|content| content.creator.server_name().to_owned()),
        history_visibility: room.history_visibility_or_default(),
        are_guests_allowed,
        other_addresses,
        room_version: room.version(),
        stored,
    }
}

async fn look_up_stored_details(room: &Room) -> StoredRoomDetails {
    let mut details = StoredRoomDetails::default();
    if let Ok(Some(raw_event)) = room.get_state_event_static::<RoomCreateEventContent>().await
        && let Ok(SyncOrStrippedState::Sync(event)) = raw_event.deserialize()
    {
        let creator = match room.get_member_no_sync(event.sender()).await {
            Ok(Some(creator)) => Some(member_display_name(&creator).to_owned()),
            _ => room.were_members_synced().then(|| event.sender().to_string()),
        };
        details.created = Some((event.origin_server_ts(), event.sender().to_owned(), creator));
    }
    if let Ok(Some(member)) = room.get_member_no_sync(room.own_user_id()).await {
        details.own_role = Some(role_text(&member));
    }
    if let Ok(power_levels) = room.power_levels().await {
        let message_type = if room.encryption_state().is_encrypted() {
            MessageLikeEventType::RoomEncrypted
        } else {
            MessageLikeEventType::RoomMessage
        };
        let required_level = power_levels.for_message(message_type);
        details.posting_role = (required_level > power_levels.users_default)
            .then(|| RoomMemberRole::suggested_role_for_power_level(required_level.into()));
    }
    for space in room.client().joined_space_rooms() {
        // A room that was removed from a space is still listed in there, but without any servers to join it from.
        if let Ok(Some(raw_event)) = space.get_state_event_static_for_key::<SpaceChildEventContent, _>(room.room_id()).await
            && let Ok(SyncOrStrippedState::Sync(SyncStateEvent::Original(event))) = raw_event.deserialize()
            && !event.content.via.is_empty()
        {
            let space_name_id = RoomNameId::from_room(&space).await;
            let avatar = RoomAvatar::new(&space_name_id, space.avatar_url(), &[]);
            details.spaces.push((space_name_id, avatar));
        }
    }
    details.spaces.sort_by_cached_key(|(space, _)| space.display().to_lowercase());
    details
}

async fn get_notification_modes(notification_settings: &NotificationSettings, room: &Room) -> RoomNotificationModes {
    RoomNotificationModes {
        user_defined: notification_settings.get_user_defined_room_notification_mode(room.room_id()).await,
        default: notification_settings.get_default_room_notification_mode(
            IsEncrypted::from(room.encryption_state().is_encrypted()),
            IsOneToOne::from(room.active_members_count() == 2),
        ).await,
    }
}
