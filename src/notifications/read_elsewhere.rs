//! What the notification service extension does once the user read messages on another device: it takes down
//! their notifications here, and no longer counts them in the app badge.
//!
//! The homeserver only tells the push gateway that the number of rooms with unread messages changed, but not which ones.
//! So this asks it about every room that has a notification up, or that the app badge counts.

use anyhow::anyhow;
use makepad_widgets::warning;
use matrix_sdk::{Client, Room, serde_helpers::extract_thread_root, store::RoomLoadSettings, sync::{JoinedRoomUpdate, RoomUpdates}};
use ruma::{MilliSecondsSinceUnixEpoch, OwnedRoomId, RoomId, api::client::membership::joined_rooms, push::Action};
use rustc_hash::FxHashSet;
use tokio::time::{Instant, timeout_at};
use crate::sliding_sync::{TimelineKind, is_listed_joined_room};
use super::{
    NotificationKey,
    extension::{NewNotification, News, PushContext, build_notification_client},
    missed::{MAX_INVITES, MAX_ROOMS_AT_ONCE, can_show, fetch_invited_rooms, fetch_rooms, is_read},
    pushed::{PushedEvent, PushedShown, save_pushed_event},
    render::{InviteDetails, build_invites_notification, get_invite_details},
    task::RenderKind,
};

impl PushContext {
    /// Takes down the notifications of what the user read on another device, along with those of rooms they left
    /// and invites they answered there. This leaves out the rooms that we can't get by the deadline.
    ///
    /// Returns the ones that still have something unread, without what was read.
    pub(super) async fn take_down_read_notifications(&mut self, client: &Client, deadline: Instant) -> Vec<NewNotification> {
        let shown_timelines = self.get_shown_timelines();
        let known_invites = self.get_badge().invites;
        let unseen_invites = self.get_unseen_invites();
        let get_invite_index = |room_id: &RoomId| unseen_invites.iter().position(|unseen_room_id| unseen_room_id == room_id);
        let mut newest_invite: Option<InviteDetails> = None;
        let mut notifications = Vec::new();
        for room_ids in self.get_rooms_to_check().chunks(MAX_ROOMS_AT_ONCE) {
            let fetched = timeout_at(deadline, fetch_rooms_and_membership(client, room_ids)).await;
            let FetchedRooms { client: fetched_client, updates, invited, left } = match fetched.unwrap_or_else(|_| Err(anyhow!("It took too long"))) {
                Ok(fetched) => fetched,
                Err(e) => {
                    warning!("Couldn't check what was read on another device: {e:#}");
                    break;
                }
            };
            for room in &invited {
                if get_invite_index(room.room_id()) > newest_invite.as_ref().and_then(|newest| get_invite_index(&newest.room_id)) {
                    newest_invite = get_invite_details(room).await.or(newest_invite);
                }
            }
            for room_id in room_ids {
                let update = updates.joined.get(room_id);
                if update.is_none() && !left.contains(room_id) { continue }
                let joined = fetched_client.get_room(room_id).filter(is_listed_joined_room).zip(update);
                let mut has_unread = match &joined {
                    Some((room, update)) => has_unread_events(room, update).await || has_unread_thread_mentions(client, room, update).await,
                    None => false,
                };
                for timeline in shown_timelines.iter().filter(|timeline| timeline.room_id() == room_id) {
                    let mut messages = self.get_shown_messages(timeline);
                    if let Some((room, update)) = &joined {
                        let num_shown = messages.len();
                        messages.retain(|message| message.content.as_ref().is_none_or(|content|
                            !is_read(&message.event_id, message.thread_root_event_id.as_deref(), content.timestamp, update, room.own_user_id())
                        ));
                        has_unread |= !messages.is_empty();
                        if messages.len() == num_shown { continue }
                        if !messages.is_empty() {
                            let messages = self.get_messages_to_show_again(client, messages).await;
                            // If fetching avatars takes too long, the notification stays as it is.
                            let unread = self.build_shown_messages(client, room, timeline, messages, false, RenderKind::Quiet);
                            notifications.extend(timeout_at(deadline, unread).await.ok().flatten());
                            continue;
                        }
                    }
                    self.take_down(&NotificationKey::for_timeline(&self.user_id, timeline).to_notification_id());
                }
                // An accepted invite no longer counts. The room still does while one of its notifications shows.
                if !has_unread || known_invites.contains(room_id) { self.stop_counting(room_id) }
            }
        }
        if self.get_unseen_invites().len() < unseen_invites.len() {
            notifications.extend(self.update_invites_notification(newest_invite));
        }
        for new in &notifications {
            self.pushed_events.extend(new.pushed_events.iter().cloned());
        }
        notifications
    }

    /// Takes down the placeholders of earlier pushes whose events we couldn't get, if the user read all of those on another device.
    pub(super) async fn take_down_read_placeholders(&mut self, client: &Client, deadline: Instant) {
        if !self.has_placeholder() { return }
        let has_read_all = timeout_at(deadline, self.has_read_all_missed_events(client, deadline)).await;
        match has_read_all.unwrap_or_else(|_| Err(anyhow!("It took too long"))) {
            Ok(true) => {
                let ids: Vec<String> = self.get_active_placeholder_ids().map(ToOwned::to_owned).collect();
                ids.iter().for_each(|id| self.take_down(id));
            }
            Ok(false) => {}
            Err(e) => warning!("Couldn't check whether the user read what a placeholder stands for: {e:#}"),
        }
    }

    /// Returns whether the user read everything that the device got no push for, or couldn't show, on another device.
    async fn has_read_all_missed_events(&self, client: &Client, deadline: Instant) -> anyhow::Result<bool> {
        let Some(missed_events) = self.find_missed_events(client, None).await else { return Ok(false) };
        let notification_client = build_notification_client(client).await?;
        let news = self.load_missed_news(client, &notification_client, None, &missed_events, deadline).await;
        let known_invites = self.get_badge().invites;
        let is_all_read = news.messages.is_empty() && news.invites.iter().all(|invite| known_invites.contains(invite.room.room_id()));
        // Past the deadline, it may have left out some.
        Ok(is_all_read && news.is_caught_up && Instant::now() < deadline)
    }

    /// Removes the pushed message, which came at `received_at`, if the user already read it on another device,
    /// since its push can take longer to come.
    pub(super) fn remove_read_messages(&self, news: &mut News, received_at: MilliSecondsSinceUnixEpoch, room: &JoinedRoomUpdate) {
        news.messages.retain_mut(|new| {
            new.messages.retain(|(message, _)|
                !is_read(&message.event_id, message.thread_root_event_id.as_deref(), received_at, room, &self.user_id)
            );
            !new.messages.is_empty()
        });
    }

    /// Returns the rooms that the user may have read, left, or joined on another device. The ones with notifications come first,
    /// in case there isn't enough time for all of them.
    pub(super) fn get_rooms_to_check(&self) -> Vec<OwnedRoomId> {
        let badge = self.get_badge();
        let mut room_ids = Vec::new();
        for room_id in self.get_shown_timelines().iter().map(TimelineKind::room_id).chain(&badge.rooms).chain(&badge.invites) {
            if !room_ids.contains(room_id) { room_ids.push(room_id.clone()) }
        }
        room_ids
    }

    fn take_down(&mut self, notification_id: &str) {
        match robius_notifications::cancel(notification_id) {
            Ok(()) => { self.active_ids.remove(notification_id); }
            Err(e) => warning!("Couldn't take down the notification of something that was read on another device: {e}"),
        }
    }

    /// Takes the room out of the app badge, also for later pushes, and for Robrix until it syncs.
    fn stop_counting(&mut self, room_id: &RoomId) {
        let badge = self.get_badge();
        if !badge.rooms.contains(room_id) && !badge.invites.contains(room_id) { return }
        let read = PushedEvent { room_id: room_id.to_owned(), event_id: None, shown: PushedShown::ReadElsewhere };
        if let Err(e) = save_pushed_event(&self.user_id, &read) {
            warning!("Couldn't save that a room was read on another device: {e:#}");
        }
        self.pushed_events.push(read);
    }

    /// Takes down the invites notification once the user answered all of its invites, or else returns it without the answered ones.
    fn update_invites_notification(&mut self, newest_invite: Option<InviteDetails>) -> Option<NewNotification> {
        let id = NotificationKey::Invites { user_id: self.user_id.clone() }.to_notification_id();
        if !self.active_ids.contains(&id) { return None }
        let num_unseen_invites = self.get_unseen_invites().len();
        if num_unseen_invites == 0 {
            self.take_down(&id);
            return None;
        }
        let notification = build_invites_notification(&self.user_id, num_unseen_invites, &newest_invite?, false, RenderKind::Quiet);
        Some(self.new_notification(notification, Vec::new(), false))
    }
}

/// Fetches the pushed event's room, which says whether the user already read the event on another device.
pub(super) async fn fetch_pushed_room(client: &Client, room_id: &RoomId) -> Option<JoinedRoomUpdate> {
    match fetch_rooms(client, &[room_id], FxHashSet::default()).await {
        Ok((_, mut updates)) => updates.joined.remove(room_id),
        Err(e) => {
            warning!("Couldn't check whether a message was read on another device: {e:#}");
            None
        }
    }
}

/// Returns whether the homeserver says that the user is neither in the room nor invited to it.
pub(super) async fn has_left(client: &Client, room_id: &RoomId) -> bool {
    fetch_rooms_and_membership(client, &[room_id.to_owned()]).await.is_ok_and(|fetched| !fetched.left.is_empty())
}

/// Rooms as the homeserver has them now, with their newest events and the user's read receipts.
struct FetchedRooms {
    /// Only has these rooms.
    client: Client,
    updates: RoomUpdates,
    /// The ones that the user is invited to.
    invited: Vec<Room>,
    /// The ones that the user is neither in nor invited to.
    left: Vec<OwnedRoomId>,
}

async fn fetch_rooms_and_membership(client: &Client, room_ids: &[OwnedRoomId]) -> anyhow::Result<FetchedRooms> {
    let (fetched_client, updates) = fetch_rooms(client, room_ids, FxHashSet::default()).await?;
    let mut invited = fetched_client.invited_rooms();
    let mut left: Vec<OwnedRoomId> = room_ids.iter()
        .filter(|room_id| !updates.joined.contains_key(*room_id) && !updates.invited.contains_key(*room_id))
        .cloned()
        .collect();
    // Nothing may go away just because the homeserver left out a room for another reason.
    if !left.is_empty() {
        let joined_rooms = client.send(joined_rooms::v3::Request::new()).await?.joined_rooms;
        left.retain(|room_id| !joined_rooms.contains(room_id));
    }
    // For example, some homeservers leave out invites to rooms on other homeservers unless we ask for the list of invites.
    if !left.is_empty() {
        match fetch_invited_rooms(client, MAX_INVITES).await? {
            Some(rooms) => invited.extend(rooms.into_iter().filter(|room| left.iter().any(|room_id| room_id == room.room_id()))),
            None => left.clear(),
        }
        left.retain(|room_id| !invited.iter().any(|room| room.room_id() == room_id));
    }
    Ok(FetchedRooms { client: fetched_client, updates, invited, left })
}

/// Returns whether the user still hasn't read all the messages in the room that notify them, going by its newest events.
async fn has_unread_events(room: &Room, update: &JoinedRoomUpdate) -> bool {
    let Ok(Some(push_context)) = room.push_context().await else { return true };
    let mut has_read_some = false;
    for event in update.timeline.events.iter().rev() {
        let (Some(event_id), Some(sent_at)) = (event.event_id(), event.timestamp()) else { continue };
        if is_read(event_id, extract_thread_root(event.raw()).as_deref(), sent_at, update, room.own_user_id()) {
            has_read_some = true;
        } else if can_show(event.raw()) && push_context.for_event(event.raw()).await.iter().any(Action::should_notify) {
            return true;
        }
    }
    // Otherwise, the user last read something older, and what's unread can be right after that.
    !has_read_some
}

/// Returns whether the user still hasn't read a mention in one of the room's threads that Robrix knows of,
/// which can be much older than the room's newest events.
async fn has_unread_thread_mentions(client: &Client, room: &Room, update: &JoinedRoomUpdate) -> bool {
    let room_infos = client.state_store().get_room_infos(&RoomLoadSettings::One(room.room_id().to_owned())).await.unwrap_or_default();
    room_infos.iter().flat_map(|room_info| &room_info.read_receipts().thread_mentions).any(|mention| {
        let unread_at = mention.unread_at.unwrap_or_else(MilliSecondsSinceUnixEpoch::now);
        !is_read(&mention.event_id, Some(&mention.thread_root), unread_at, update, room.own_user_id())
    })
}
