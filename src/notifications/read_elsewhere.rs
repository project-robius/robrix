//! What the notification service extension does once the user read messages on another device: it takes down
//! their notifications here, and no longer counts them in the app badge.
//!
//! The homeserver only tells the push gateway that the number of rooms with unread messages changed, but not which ones.
//! So this asks it about every room that has a notification up, or that the app badge counts. The device can miss that push
//! while it's asleep or offline, so the pushes for new messages check this too.

use std::collections::VecDeque;
use anyhow::anyhow;
use futures_util::future::join_all;
use makepad_widgets::warning;
use matrix_sdk::{
    Client, Room, deserialized_responses::TimelineEvent, event_cache::{is_implicit_read_receipt, marks_as_unread},
    room::PushContext as PushRulesContext, serde_helpers::extract_thread_root, store::RoomLoadSettings,
    sync::{JoinedRoomUpdate, RoomUpdates},
};
use matrix_sdk_base::read_receipts::ReadReceipts;
use ruma::{
    EventId, MilliSecondsSinceUnixEpoch, OwnedEventId, OwnedRoomId, OwnedUserId, RoomId, UserId,
    api::client::membership::joined_rooms,
    events::{AnySyncEphemeralRoomEvent, receipt::{Receipt, ReceiptThread, ReceiptType}},
    push::Action,
    uint,
};
use rustc_hash::FxHashSet;
use tokio::{sync::OnceCell, time::{Instant, timeout_at}};
use crate::{persistence::SavedMessage, sliding_sync::{TimelineKind, is_listed_joined_room}};
use super::{
    NotificationKey,
    extension::{NewNotification, News, PushContext, has_joined_successor},
    missed::{MAX_CLOCK_DIFFERENCE, MAX_INVITES, fetch_invited_rooms, fetch_rooms, is_encrypted},
    pushed::{PushedEvent, PushedShown, UnreadMessage, save_pushed_event},
    read_state::is_unavailable,
    render::{InviteDetails, build_invites_notification, get_invite_details},
    task::RenderKind,
};

/// How many rooms we check at a time. It's not many, since their newest events take memory while we also get the pushed one.
pub(super) const MAX_CHECKED_ROOMS_AT_ONCE: usize = 5;
/// How many of a room's older messages we ask the homeserver about at once.
const MAX_OLDER_MESSAGES_AT_ONCE: usize = 8;

/// What we found out so far about the rooms that the user may have read on another device.
struct ReadCheck {
    /// The invites that the user hasn't seen, before the check.
    unseen_invites: Vec<OwnedRoomId>,
    /// The newest one of them that's still open.
    newest_invite: Option<InviteDetails>,
    /// The notifications that still have something unread, without what was read.
    notifications: Vec<NewNotification>,
    /// Whether we could check every room that we tried to.
    is_complete: bool,
}

/// What's still unread in a room.
struct CheckedRoom {
    room_id: OwnedRoomId,
    /// The room as we just fetched it, or `None` if the user left it, or joined the one that replaced it.
    room: Option<Room>,
    /// Whether the app badge still counts it.
    has_unread: bool,
    /// The timelines whose notifications show something that no longer counts, along with what's still unread of that.
    read_timelines: Vec<(TimelineKind, Vec<SavedMessage>)>,
}

impl PushContext {
    /// Takes down the notifications of what the user read on another device, along with those of deleted messages,
    /// and of users they ignored, rooms they left, and invites they answered there, and no longer counts these in the app badge.
    ///
    /// It goes by `fetched_rooms`, and if `should_check_all`, it also fetches the other rooms with something unread,
    /// except for those that we can't get by the deadline.
    ///
    /// Returns the ones that still have something unread, without what was read.
    pub(super) async fn take_down_read_notifications(
        &mut self,
        client: &Client,
        fetched_rooms: Option<FetchedRooms>,
        should_check_all: bool,
        deadline: Instant,
    ) -> Vec<NewNotification> {
        let mut check = ReadCheck {
            unseen_invites: self.get_unseen_invites(),
            newest_invite: None,
            notifications: Vec::new(),
            is_complete: true,
        };
        let mut other_room_ids = self.get_rooms_to_check();
        // Each batch of rooms goes before we fetch the next, which limits the memory they take.
        if let Some(fetched) = fetched_rooms {
            other_room_ids.retain(|room_id| !fetched.room_ids.contains(room_id));
            self.check_rooms(client, &fetched, &mut check, deadline).await;
        }
        if should_check_all {
            for room_ids in other_room_ids.chunks(MAX_CHECKED_ROOMS_AT_ONCE) {
                let fetched = timeout_at(deadline, fetch_rooms_and_membership(client, room_ids.to_vec())).await;
                match fetched.unwrap_or_else(|_| Err(anyhow!("It took too long"))) {
                    Ok(fetched) => self.check_rooms(client, &fetched, &mut check, deadline).await,
                    Err(e) => {
                        warning!("Couldn't check what was read on another device: {e:#}");
                        check.is_complete = false;
                        break;
                    }
                }
            }
            if check.is_complete { self.checked_reads_at = Some(MilliSecondsSinceUnixEpoch::now()) }
        }
        let ReadCheck { unseen_invites, newest_invite, mut notifications, .. } = check;
        if self.get_unseen_invites().len() < unseen_invites.len() {
            notifications.extend(self.update_invites_notification(newest_invite));
        }
        for new in &notifications {
            self.pushed_events.extend(new.pushed_events.iter().cloned());
        }
        notifications
    }

    /// Checks the rooms that we just fetched for [`Self::take_down_read_notifications`].
    async fn check_rooms(&mut self, client: &Client, fetched: &FetchedRooms, check: &mut ReadCheck, deadline: Instant) {
        let get_invite_index = |room_id: &RoomId| check.unseen_invites.iter().position(|unseen_room_id| unseen_room_id == room_id);
        for room in &fetched.invited {
            if get_invite_index(room.room_id()) > check.newest_invite.as_ref().and_then(|newest| get_invite_index(&newest.room_id)) {
                check.newest_invite = get_invite_details(room).await.or(check.newest_invite.take());
            }
        }
        let known_invites = self.get_badge().invites;
        let room_ids = self.get_rooms_to_check().into_iter().filter(|room_id| fetched.room_ids.contains(room_id));
        let checked_rooms = join_all(room_ids.map(|room_id| timeout_at(deadline, self.check_room(client, fetched, room_id)))).await;
        for checked in checked_rooms {
            let CheckedRoom { room_id, room, has_unread, read_timelines } = match checked {
                Ok(Some(checked)) => checked,
                Ok(None) => continue,
                Err(_) => {
                    warning!("Checking what was read in a room on another device took too long.");
                    check.is_complete = false;
                    continue;
                }
            };
            for (timeline, unread_messages) in read_timelines {
                match &room {
                    Some(room) if !unread_messages.is_empty() => {
                        let messages = self.get_messages_to_show_again(client, unread_messages).await;
                        // If fetching avatars takes too long, the notification stays as it is.
                        let unread = self.build_shown_messages(client, room, &timeline, messages, false, RenderKind::Quiet);
                        check.notifications.extend(timeout_at(deadline, unread).await.ok().flatten());
                    }
                    _ => self.take_down(&NotificationKey::for_timeline(&self.user_id, &timeline).to_notification_id()),
                }
            }
            if !has_unread {
                self.stop_counting(&room_id, PushedShown::ReadElsewhere);
            } else if known_invites.contains(&room_id) {
                self.stop_counting(&room_id, PushedShown::InviteAccepted);
            }
        }
    }

    /// Returns what's still unread in the room, or `None` if we can't tell.
    async fn check_room(&self, client: &Client, fetched: &FetchedRooms, room_id: OwnedRoomId) -> Option<CheckedRoom> {
        let update = fetched.updates.joined.get(&room_id);
        if update.is_none() && !fetched.left.contains(&room_id) { return None }
        let shown_timelines = self.get_shown_timelines().into_iter().filter(|timeline| *timeline.room_id() == room_id);
        let mut joined = fetched.client.get_room(&room_id).filter(is_listed_joined_room).zip(update);
        if let Some((room, _)) = &joined && has_joined_successor(client, room).await { joined = None }
        let Some((room, update)) = joined else {
            let read_timelines = shown_timelines.map(|timeline| (timeline, Vec::new())).collect();
            return Some(CheckedRoom { room_id, room: None, has_unread: false, read_timelines });
        };
        let progress = ReadProgress::load(client, room.clone(), update).await;
        let mut has_unread = self.has_unread_messages(&progress).await;
        let mut read_timelines = Vec::new();
        for timeline in shown_timelines {
            let shown_messages = self.get_shown_messages(&timeline);
            let num_shown = shown_messages.len();
            let mut unread_messages = Vec::with_capacity(num_shown);
            for message in shown_messages {
                let sent_at = message.content.as_ref().map(|content| content.timestamp);
                let is_gone = progress.is_deleted(&message.event_id)
                    || is_ignored(&room, message.content.as_ref().map(|content| content.sender_id.clone())).await
                    || progress.has_read(&message.event_id, message.thread_root_event_id.as_deref(), sent_at).await;
                if !is_gone { unread_messages.push(message) }
            }
            has_unread |= !unread_messages.is_empty();
            if unread_messages.len() < num_shown { read_timelines.push((timeline, unread_messages)) }
        }
        Some(CheckedRoom { room_id, room: Some(room), has_unread, read_timelines })
    }

    /// Returns whether the room has an unread message that the app badge counts, even without a notification.
    async fn has_unread_messages(&self, progress: &ReadProgress<'_>) -> bool {
        let room = &progress.room;
        let messages = self.get_counted_messages(room.room_id(), progress.saved.as_ref());
        let has_seen = |event_id: &EventId| progress.saved.as_ref().is_some_and(|saved| saved.has_seen_mentions_in(event_id));
        let push_rules = get_push_rules(room).await;
        // Mentions always count. Of what else notified the user, calls and room upgrades don't, and the rest does
        // if it still notifies them, or if we can't tell because we can't decrypt it or don't know the push rules.
        let still_counts = async |message: &UnreadMessage, event: &TimelineEvent| match &push_rules {
            _ if is_redacted(event) || is_ignored(room, event.sender()).await => false,
            _ if message.is_mention => true,
            _ if !marks_as_unread(event.raw(), &self.user_id) => false,
            Some(push_rules) if !is_encrypted(event) => push_rules.for_event(event.raw()).await.iter().any(Action::should_notify),
            _ => true,
        };
        for event in progress.newest_events.iter().rev() {
            let Some(event_id) = event.event_id() else { continue };
            let thread_root_event_id = extract_thread_root(event.raw());
            if progress.has_read_newest(event_id, thread_root_event_id.as_deref()) { continue }
            let message = messages.iter().flatten().find(|message| message.event_id == event_id);
            let is_unread = match message {
                Some(message) => still_counts(message, event).await,
                // Robrix already decided about it, unless it came since then without a push.
                None if messages.is_some() && !self.is_new(event) => false,
                None if !marks_as_unread(event.raw(), &self.user_id) || has_seen(event_id) || is_ignored(room, event.sender()).await => false,
                None => match &push_rules {
                    Some(push_rules) => {
                        let actions = push_rules.for_event(event.raw()).await;
                        let is_mention = actions.iter().any(Action::is_highlight);
                        actions.iter().any(Action::should_notify) && (is_mention || thread_root_event_id.is_none())
                    }
                    None => true,
                },
            };
            if is_unread { return true }
        }
        // If we don't know why the room counts, that may be for an older message, unless the user read a newer one.
        let Some(messages) = messages else { return !progress.has_read_any_newest(None) };

        // The newest of the older ones usually settles it. If the user read that, they read the ones before it too.
        let mut older: VecDeque<UnreadMessage> = messages.into_iter()
            .filter(|message| get_index(progress.newest_events, &message.event_id).is_none())
            .filter(|message| !progress.has_read_any_newest(message.thread_root_event_id.as_deref()))
            .collect();
        let mut num_at_once = 1;
        while !older.is_empty() {
            let batch: Vec<UnreadMessage> = older.drain(..num_at_once.min(older.len())).collect();
            let states = join_all(batch.iter().map(async |message| {
                let event = match room.event(&message.event_id, None).await {
                    Ok(event) => event,
                    Err(e) if is_unavailable(&e) => return OlderMessage::NoLongerCounts,
                    Err(e) => {
                        warning!("Couldn't check whether an older message is still unread: {e}");
                        return OlderMessage::Unread;
                    }
                };
                if progress.has_read(&message.event_id, message.thread_root_event_id.as_deref(), event.timestamp()).await {
                    OlderMessage::Read
                } else if still_counts(message, &event).await {
                    OlderMessage::Unread
                } else {
                    OlderMessage::NoLongerCounts
                }
            })).await;
            if states.contains(&OlderMessage::Unread) { return true }
            for (message, state) in batch.iter().zip(states) {
                if state == OlderMessage::Read {
                    older.retain(|other| other.thread_root_event_id != message.thread_root_event_id);
                }
            }
            num_at_once = MAX_OLDER_MESSAGES_AT_ONCE;
        }
        false
    }

    /// Returns whether the event may have come since Robrix last synced.
    fn is_new(&self, event: &TimelineEvent) -> bool {
        let last_sync_time = self.saved.last_sync_time
            .and_then(|last_sync_time| last_sync_time.to_system_time()?.checked_sub(MAX_CLOCK_DIFFERENCE))
            .and_then(MilliSecondsSinceUnixEpoch::from_system_time);
        event.timestamp().is_none_or(|sent_at| Some(sent_at) > last_sync_time && !self.is_history(sent_at))
    }

    /// Removes the pushed message, which came at `received_at`, if the user already read it on another device,
    /// since its push can take longer to come.
    pub(super) async fn remove_read_messages(
        &self,
        client: &Client,
        news: &mut News,
        received_at: MilliSecondsSinceUnixEpoch,
        fetched: &FetchedRooms,
    ) {
        for new in &mut news.messages {
            let room_id = new.timeline.room_id();
            let Some((room, update)) = fetched.client.get_room(room_id).zip(fetched.updates.joined.get(room_id)) else { continue };
            let progress = ReadProgress::load(client, room, update).await;
            let mut read_events = FxHashSet::default();
            for (message, _) in &new.messages {
                // If it isn't among the room's newest events, it usually came after we fetched those.
                let is_newest = get_index(progress.newest_events, &message.event_id).is_none()
                    && progress.newest_events.first().is_none_or(|oldest| oldest.timestamp() < Some(received_at));
                if !is_newest && progress.has_read(&message.event_id, message.thread_root_event_id.as_deref(), Some(received_at)).await {
                    read_events.insert(message.event_id.clone());
                }
            }
            // Nothing is lost if this gets stopped before here.
            new.messages.retain(|(message, _)| !read_events.contains(&message.event_id));
        }
        news.messages.retain(|new| !new.messages.is_empty());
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

    pub(super) fn take_down(&mut self, notification_id: &str) {
        match robius_notifications::cancel(notification_id) {
            Ok(()) => { self.active_ids.remove(notification_id); }
            Err(e) => warning!("Couldn't take down the notification of something that was read on another device: {e}"),
        }
    }

    /// Takes the room or its invite out of the app badge for the reason in `shown`, also for later pushes,
    /// and for Robrix until it syncs.
    fn stop_counting(&mut self, room_id: &RoomId, shown: PushedShown) {
        let badge = self.get_badge();
        if !badge.rooms.contains(room_id) && !badge.invites.contains(room_id) { return }
        let uncounted = PushedEvent::new_uncounted(room_id, shown);
        if let Err(e) = save_pushed_event(&self.user_id, &uncounted) {
            warning!("Couldn't save that a room was read on another device: {e:#}");
        }
        self.pushed_events.push(uncounted);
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

/// What we found out about a message that's older than its room's newest events.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OlderMessage {
    Unread,
    Read,
    /// It was deleted, or it wouldn't notify the user anymore.
    NoLongerCounts,
}

/// How far the user read a room on any device, going by their own receipts and posts in it.
pub(super) struct ReadProgress<'a> {
    room: Room,
    /// What Robrix last saved about the room, if it had it.
    saved: Option<ReadReceipts>,
    /// The room's newest events, oldest first.
    newest_events: &'a [TimelineEvent],
    last_read_events: Vec<LastReadEvent>,
}

/// The last event that the user read in a timeline, going by one of their receipts or posts.
struct LastReadEvent {
    event_id: OwnedEventId,
    /// The timeline, which is all of them for `Unthreaded`.
    thread: ReceiptThread,
    /// Where it is among the room's newest events, or `None` if it's older than those.
    index: Option<usize>,
    read_at: Option<MilliSecondsSinceUnixEpoch>,
    /// When it was sent, once we asked the homeserver for it.
    sent_at: OnceCell<Option<MilliSecondsSinceUnixEpoch>>,
}

impl LastReadEvent {
    fn is_in_timeline(&self, thread_root_event_id: Option<&EventId>) -> bool {
        match &self.thread {
            ReceiptThread::Unthreaded => true,
            ReceiptThread::Main => thread_root_event_id.is_none(),
            ReceiptThread::Thread(root) => thread_root_event_id == Some(root),
            _ => false,
        }
    }

    /// Returns when it was sent, or if the homeserver doesn't have it, when the user read it, or `None` if we can't tell.
    async fn get_sent_at(&self, room: &Room) -> Option<MilliSecondsSinceUnixEpoch> {
        *self.sent_at.get_or_init(async || match room.event(&self.event_id, None).await {
            Ok(event) => event.timestamp(),
            Err(e) if is_unavailable(&e) => self.read_at,
            Err(e) => {
                warning!("Couldn't check how far the user read a room on another device: {e}");
                None
            }
        }).await
    }
}

impl<'a> ReadProgress<'a> {
    /// The `room` and its `update` are as we just fetched them, while `client` has what Robrix saved.
    pub async fn load(client: &Client, room: Room, update: &'a JoinedRoomUpdate) -> Self {
        let room_infos = client.state_store().get_room_infos(&RoomLoadSettings::One(room.room_id().to_owned())).await.unwrap_or_default();
        let saved = room_infos.first().map(|room_info| room_info.read_receipts().clone());
        let newest_events = &*update.timeline.events;
        let receipts = get_own_receipts(update, room.own_user_id()).into_iter()
            .map(|(event_id, receipt)| (event_id, receipt.thread, receipt.ts));
        let posts = newest_events.iter()
            .filter(|event| is_implicit_read_receipt(event, room.own_user_id()))
            .filter_map(|event| {
                let thread = extract_thread_root(event.raw()).map_or(ReceiptThread::Main, ReceiptThread::Thread);
                Some((event.event_id()?.to_owned(), thread, event.timestamp()))
            });
        let last_read_events = receipts.chain(posts)
            .map(|(event_id, thread, read_at)| {
                let index = get_index(newest_events, &event_id);
                LastReadEvent { event_id, thread, index, read_at, sent_at: OnceCell::new() }
            })
            .collect();
        Self { room, saved, newest_events, last_read_events }
    }

    /// Returns whether the user read this event, which came at `sent_at`, going by the order of the room's newest events.
    /// If it isn't one of those, it has to be older.
    ///
    /// If what the user last read is older than those too, this asks the homeserver when that was sent.
    pub async fn has_read(
        &self,
        event_id: &EventId,
        thread_root_event_id: Option<&EventId>,
        sent_at: Option<MilliSecondsSinceUnixEpoch>,
    ) -> bool {
        if get_index(self.newest_events, event_id).is_some() { return self.has_read_newest(event_id, thread_root_event_id) }
        if self.has_read_any_newest(thread_root_event_id) { return true }
        for last_read in &self.last_read_events {
            if !last_read.is_in_timeline(thread_root_event_id) { continue }
            if last_read.event_id == event_id { return true }
            // If the user hasn't read anything since Robrix last synced, what was unread back then still is.
            if self.is_known(last_read) { continue }
            if sent_at.is_some() && last_read.get_sent_at(&self.room).await >= sent_at { return true }
        }
        false
    }

    /// Returns whether the user read this event, which is one of the room's newest ones.
    fn has_read_newest(&self, event_id: &EventId, thread_root_event_id: Option<&EventId>) -> bool {
        let index = get_index(self.newest_events, event_id);
        self.last_read_events.iter().any(|last_read| {
            last_read.is_in_timeline(thread_root_event_id) && index.is_some() && last_read.index >= index
        })
    }

    /// Returns whether the user read any of the room's newest events, and so everything before those too.
    fn has_read_any_newest(&self, thread_root_event_id: Option<&EventId>) -> bool {
        self.last_read_events.iter().any(|last_read| last_read.is_in_timeline(thread_root_event_id) && last_read.index.is_some())
    }

    /// Returns whether this is one of the room's newest events, and was deleted.
    fn is_deleted(&self, event_id: &EventId) -> bool {
        self.newest_events.iter().any(|event| event.event_id() == Some(event_id) && is_redacted(event))
    }

    /// Returns whether Robrix already knew that the user read this when it last synced.
    fn is_known(&self, last_read: &LastReadEvent) -> bool {
        self.saved.as_ref().is_some_and(|saved| {
            saved.latest_active.iter().chain(&saved.latest_pending).any(|receipt| receipt.event_id == last_read.event_id)
                || saved.pending.iter().any(|event_id| *event_id == last_read.event_id)
        })
    }
}

fn get_index(events: &[TimelineEvent], event_id: &EventId) -> Option<usize> {
    events.iter().position(|event| event.event_id() == Some(event_id))
}

fn is_redacted(event: &TimelineEvent) -> bool {
    event.raw().deserialize().is_ok_and(|event| event.is_redacted())
}

/// Returns whether the user ignores the sender, as of when we fetched the room.
async fn is_ignored(room: &Room, sender: Option<OwnedUserId>) -> bool {
    match sender {
        Some(sender) => room.client().is_user_ignored(&sender).await,
        None => false,
    }
}

/// Returns the push rules for the room's messages, or `None` if we don't know enough about the room.
async fn get_push_rules(room: &Room) -> Option<PushRulesContext> {
    let mut context = room.push_condition_room_ctx().await.ok().flatten()?;
    // If the other person in a direct message room left since, it still was one when they wrote to the user.
    context.member_count = context.member_count.max(uint!(2));
    Some(PushRulesContext::new(context, room.client().account().push_rules().await.ok()?))
}

/// Returns the user's own read receipts that the sync brought for a room, along with the events they point to.
fn get_own_receipts(update: &JoinedRoomUpdate, own_user_id: &UserId) -> Vec<(OwnedEventId, Receipt)> {
    update.ephemeral.iter()
        .filter_map(|event| match event.deserialize() {
            Ok(AnySyncEphemeralRoomEvent::Receipt(event)) => Some(event.content.0),
            _ => None,
        })
        .flatten()
        .flat_map(|(event_id, receipts)| {
            receipts.into_iter()
                .filter(|(receipt_type, _)| matches!(receipt_type, ReceiptType::Read | ReceiptType::ReadPrivate))
                .filter_map(move |(_, mut users)| Some((event_id.clone(), users.remove(own_user_id)?)))
        })
        .collect()
}

/// Returns whether the homeserver says that the user is neither in the room nor invited to it.
pub(super) async fn has_left(client: &Client, room_id: &RoomId) -> bool {
    fetch_rooms_and_membership(client, vec![room_id.to_owned()]).await.is_ok_and(|fetched| !fetched.left.is_empty())
}

/// Rooms as the homeserver has them now, with their newest events and the user's read receipts.
pub(super) struct FetchedRooms {
    /// The ones that we asked for.
    room_ids: Vec<OwnedRoomId>,
    /// Only has these rooms.
    client: Client,
    updates: RoomUpdates,
    /// The ones that the user is invited to.
    invited: Vec<Room>,
    /// The ones that the user is neither in nor invited to.
    left: Vec<OwnedRoomId>,
}

pub(super) async fn fetch_rooms_and_membership(client: &Client, room_ids: Vec<OwnedRoomId>) -> anyhow::Result<FetchedRooms> {
    let (fetched_client, updates) = fetch_rooms(client, &room_ids, FxHashSet::default()).await?;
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
    Ok(FetchedRooms { room_ids, client: fetched_client, updates, invited, left })
}
