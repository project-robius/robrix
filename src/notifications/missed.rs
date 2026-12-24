//! What the device got no push for, which the notification service extension shows along with the next push.
//!
//! While a device is off or offline, Apple only keeps the newest push for each app, and drops the ones before it.
//! So the extension asks the homeserver what else it notified about since Robrix last synced. Homeservers only list that
//! for a day at most, except for mentions and keywords, and some have no such list, so it looks for the rest in the rooms.

use std::{future::ready, pin::pin, time::Duration};
use anyhow::{Context, anyhow};
use futures_util::StreamExt;
use makepad_widgets::warning;
use matrix_sdk::{
    Client, Room, RoomState, SlidingSyncBuilder, SlidingSyncList, SlidingSyncMode,
    cross_process_lock::CrossProcessLockConfig,
    deserialized_responses::{DisplayName, TimelineEvent},
    event_cache::is_implicit_read_receipt,
    notification_settings::is_push_rule_for_encrypted_events,
    serde_helpers::{extract_relation, extract_thread_root, extract_timestamp},
    sync::{JoinedRoomUpdate, RoomUpdates},
};
use matrix_sdk_ui::{notification_client::NotificationClient, room_list_service::DEFAULT_ROOM_SUBSCRIPTION_TIMELINE_LIMIT};
use ruma::{
    EventId, MilliSecondsSinceUnixEpoch, OwnedEventId, OwnedRoomId, RoomId, UInt, UserId,
    api::{
        client::{
            push::get_notifications,
            sync::sync_events::msc4186::request::{AccountData, ExtensionRoomConfig, ListFilters, Receipts, RoomSubscription},
        },
        error::ErrorKind,
    },
    events::{
        AnySyncEphemeralRoomEvent, AnySyncTimelineEvent, StateEventType, TimelineEventType,
        receipt::{Receipt, ReceiptThread, ReceiptType},
        relation::RelationType,
        room::encrypted::OriginalSyncRoomEncryptedEvent,
    },
    push::Action,
    serde::Raw,
};
use rustc_hash::FxHashSet;
use tokio::time::{Instant, timeout_at};
use crate::sliding_sync::{TimelineKind, is_listed_joined_room};
use super::{
    NotificationLevel, NotifyAbout,
    extension::{NewInvite, NewMessages, News, PROCESS_NAME, PushContext, REQUEST_TIMEOUT, has_joined_successor},
    levels::{are_room_upgrades_off, makes_sound},
    pipeline::{build_shown_message, get_newest_edit, get_notifying_event},
    render::get_message_content,
};

/// How many notifications we ask for at a time, going back. Usually, we already know the one before the push's own.
/// Before going back further than this, or for longer than `MAX_LIST_TIME`, we look in the rooms instead.
const PAGE_LENS: [u32; 5] = [8, 50, 100, 100, 100];
const MAX_LIST_TIME: Duration = Duration::from_secs(2);
/// The most missed events that show with one push, since the extension has little time and memory.
const MAX_MISSED_EVENTS: usize = 50;
/// How many rooms we fetch at a time, which limits the memory that their newest events take.
pub(super) const MAX_ROOMS_AT_ONCE: usize = 10;
/// How many DMs, and how many other rooms, we fetch at a time to look for what the homeserver doesn't list.
const MAX_LIST_ROOMS_AT_ONCE: usize = MAX_ROOMS_AT_ONCE / 2;
/// How long homeservers list what they notified about, except for mentions and keywords, which they list for longer.
const LISTED_TIME: Duration = Duration::from_secs(24 * 60 * 60);
/// How many times we fetch more rooms to look for what the homeserver doesn't list.
const MAX_ROOM_PAGES: usize = 10;
/// How far the homeserver's clock can be off from ours before we take new events for ones that Robrix synced,
/// or every push for a late one.
pub(super) const MAX_CLOCK_DIFFERENCE: Duration = Duration::from_secs(2 * 60);
/// After this long without a push or a sync, the device may have been offline, so the next push also checks what the user
/// read on another device meanwhile. It's no shorter since the pushed message has to wait for that.
const MIN_QUIET_TIME: Duration = Duration::from_secs(30 * 60);
/// The most open invites that we fetch, which limits the memory they take. Nearly everyone has far fewer.
pub(super) const MAX_INVITES: u32 = 30;

/// What the homeserver may have notified about without the device getting a push for it.
pub(super) struct MissedEvents {
    /// What it lists, newest first.
    listed: Vec<MissedEvent>,
    /// How many times we fetch more rooms to look for what it doesn't list.
    num_room_pages: usize,
    /// When we last knew about everything it notified about.
    since: MilliSecondsSinceUnixEpoch,
    /// When it got the pushed event, which came after all of them, or now if there's none.
    pub until: MilliSecondsSinceUnixEpoch,
}

impl MissedEvents {
    /// Returns whether there's nothing to get.
    pub fn is_empty(&self) -> bool {
        self.listed.is_empty() && self.num_room_pages == 0
    }

    /// Returns whether the user may have read something on another device without this one getting a push for it.
    pub fn may_include_reads(&self) -> bool {
        !self.is_empty() || get_age(self.since) > MIN_QUIET_TIME
    }
}

/// An event that the homeserver notified about, but the device got no push for.
struct MissedEvent {
    room_id: OwnedRoomId,
    event_id: OwnedEventId,
    raw_event: Raw<AnySyncTimelineEvent>,
    /// How the homeserver notified about it.
    actions: Vec<Action>,
    /// When the homeserver got it, or when it was sent if it isn't listed.
    received_at: MilliSecondsSinceUnixEpoch,
}

impl PushContext {
    /// Asks the homeserver what it notified about before the pushed event, if there is one, that neither Robrix
    /// nor an earlier push took care of, and returns that, or `None` if we can't tell.
    pub(super) async fn find_missed_events(&self, client: &Client, pushed_event_id: Option<&EventId>) -> Option<MissedEvents> {
        if !self.can_show_missed { return None }
        // Without either, anything from before the login could look new.
        let login_history_end = self.saved.login_history.as_ref().and_then(|login_history| login_history.until);
        let last_sync_time = self.saved.last_sync_time.or(login_history_end)?;
        let caught_up_until = self.caught_up.as_ref().map_or(last_sync_time, |caught_up| caught_up.received_at.max(last_sync_time));
        let since = caught_up_until.to_system_time()?.checked_sub(MAX_CLOCK_DIFFERENCE)?;
        let since = MilliSecondsSinceUnixEpoch::from_system_time(since)?;
        self.fetch_missed_events(client, pushed_event_id, since).await
            .inspect_err(|e| warning!("Couldn't check what the device got no push for: {e:#}"))
            .ok()
    }

    /// Returns whether an event sent at this time came before the user logged in.
    fn is_history(&self, sent_at: MilliSecondsSinceUnixEpoch) -> bool {
        self.saved.login_history.as_ref().is_some_and(|login_history| login_history.contains(sent_at))
    }

    /// Goes back from the homeserver's newest notification to the last one that Robrix synced, or that an earlier push
    /// caught up to, and returns the ones in between that neither took care of.
    async fn fetch_missed_events(
        &self,
        client: &Client,
        pushed_event_id: Option<&EventId>,
        since: MilliSecondsSinceUnixEpoch,
    ) -> anyhow::Result<MissedEvents> {
        // If a push rule makes the homeserver list every encrypted message, we only know which ones notify once we decrypt them.
        let lists_every_encrypted_message = client.account().push_rules().await
            .is_ok_and(|push_rules| push_rules.override_.iter().any(|rule| rule.enabled && is_push_rule_for_encrypted_events(rule)));
        // Without a pushed event, this looks for anything that's still unread, which can be older than the newest ones.
        let max_listed = if lists_every_encrypted_message || pushed_event_id.is_none() { usize::MAX } else { MAX_MISSED_EVENTS };
        let mut listed = Vec::new();
        let mut is_list_complete = false;
        let mut pushed_event_time = None;
        let mut from = None;
        let started_at = Instant::now();
        'pages: for limit in PAGE_LENS {
            if started_at.elapsed() > MAX_LIST_TIME { break }
            let mut request = get_notifications::v3::Request::new();
            request.limit = Some(limit.into());
            request.from = from;
            let response = match client.send(request).await {
                Ok(response) => response,
                // Some homeservers have no such list.
                Err(e) if matches!(e.client_api_error_kind(), Some(ErrorKind::Unrecognized)) => break,
                Err(e) => return Err(e.into()),
            };
            for notification in response.notifications {
                let Ok(Some(event_id)) = notification.event.get_field::<OwnedEventId>("event_id") else { continue };
                if pushed_event_id == Some(&event_id) {
                    // Newer ones get pushes of their own.
                    listed.clear();
                    pushed_event_time = Some(notification.ts);
                    continue;
                }
                if notification.ts <= since || self.caught_up.as_ref().is_some_and(|caught_up| caught_up.event_id == event_id) {
                    is_list_complete = true;
                    break 'pages;
                }
                let is_history = extract_timestamp(&notification.event, MilliSecondsSinceUnixEpoch::now())
                    .is_some_and(|sent_at| self.is_history(sent_at));
                if is_history || self.is_handled(&notification.room_id, &event_id) || !can_show(&notification.event) { continue }
                listed.push(MissedEvent {
                    room_id: notification.room_id,
                    event_id,
                    raw_event: notification.event,
                    actions: notification.actions,
                    received_at: notification.ts,
                });
                if listed.len() == max_listed && pushed_event_time.is_some() { break 'pages }
            }
            from = response.next_token;
            if from.is_none() {
                is_list_complete = true;
                break;
            }
        }
        listed.truncate(max_listed);
        let num_room_pages = if listed.len() == max_listed {
            0
        } else if !is_list_complete || get_age(since) > LISTED_TIME {
            // By then, even the newest push may have expired, so this one can be the first after days offline
            // and still have come right away.
            MAX_ROOM_PAGES
        } else if self.has_placeholder() || pushed_event_time.is_none_or(|time| get_age(time) > MAX_CLOCK_DIFFERENCE) {
            // The device was offline, or couldn't get the last push's event. A homeserver can drop the first one after a quiet
            // day right away, but then it's in one of the first rooms.
            1
        } else {
            // A push that came right away says that the device got the ones before it too.
            0
        };
        let until = pushed_event_time.unwrap_or_else(MilliSecondsSinceUnixEpoch::now);
        Ok(MissedEvents { listed, num_room_pages, since, until })
    }

    /// Returns what's still news of the missed events, except for the rooms that we can't get by the deadline.
    pub(super) async fn load_missed_news(
        &self,
        client: &Client,
        notification_client: &NotificationClient,
        pushed_event_id: Option<&EventId>,
        missed_events: &MissedEvents,
        deadline: Instant,
    ) -> News {
        let mut news = News { is_caught_up: true, ..News::default() };
        // The rooms with the newest ones come first.
        let mut room_ids: Vec<&RoomId> = Vec::new();
        for missed in &missed_events.listed {
            if !room_ids.contains(&&*missed.room_id) { room_ids.push(&missed.room_id) }
        }
        for room_ids in room_ids.chunks(MAX_ROOMS_AT_ONCE) {
            let max_messages = MAX_MISSED_EVENTS.saturating_sub(news.get_num_messages());
            if max_messages == 0 { break }
            let events: Vec<&MissedEvent> = missed_events.listed.iter().rev().filter(|missed| room_ids.contains(&&*missed.room_id)).collect();
            let result = timeout_at(deadline, async {
                // The lazy members are only those who sent the newest events, which can leave out who sent the missed ones.
                let senders = events.iter().filter_map(|missed| missed.raw_event.get_field("sender").ok().flatten()).collect();
                let (fetched_client, updates) = fetch_rooms(client, room_ids, senders).await?;
                anyhow::Ok(self.build_missed_news(client, notification_client, &fetched_client, &updates, pushed_event_id, &events, max_messages).await)
            }).await.unwrap_or_else(|_| Err(anyhow!("It took too long")));
            match result {
                Ok(older) => news.prepend(older),
                Err(e) => {
                    warning!("Couldn't get all that the device got no push for: {e:#}");
                    news.is_caught_up = false;
                    break;
                }
            }
        }
        if missed_events.num_room_pages > 0 && news.is_caught_up {
            let add_unlisted_news = self.add_unlisted_news(client, notification_client, pushed_event_id, missed_events, &mut news);
            match timeout_at(deadline, add_unlisted_news).await {
                Ok(Ok(())) => {}
                Ok(Err(e)) => {
                    warning!("Couldn't get what the homeserver doesn't list: {e:#}");
                    news.is_caught_up = false;
                }
                // It's likely the oldest ones that are left out then, so the next push doesn't look for them again.
                Err(_) => warning!("Getting what the homeserver doesn't list took too long."),
            }
        }
        // The timeline with the newest message comes last.
        news.messages.sort_by_key(|new| new.messages.iter().map(|(message, _)| message.timestamp).max());
        news
    }

    /// Goes through the DMs and the other rooms with the newest messages, and adds what's still news of the messages
    /// and invites that the homeserver notified about, but doesn't list.
    async fn add_unlisted_news(
        &self,
        client: &Client,
        notification_client: &NotificationClient,
        pushed_event_id: Option<&EventId>,
        missed_events: &MissedEvents,
        news: &mut News,
    ) -> anyhow::Result<()> {
        let build_list = |name: &str, is_dm: bool| {
            let mut filters = ListFilters::default();
            filters.is_dm = Some(is_dm);
            SlidingSyncList::builder(name)
                .sync_mode(SlidingSyncMode::new_paging(MAX_LIST_ROOMS_AT_ONCE as u32))
                .filters(Some(filters))
                .timeline_limit(DEFAULT_ROOM_SUBSCRIPTION_TIMELINE_LIMIT)
                .required_state(get_required_state())
        };
        let (fetched_client, sync_builder) = build_rooms_sync(client).await?;
        let mut all_updates = fetched_client.subscribe_to_all_room_updates();
        let sliding_sync = sync_builder.add_list(build_list("dms", true)).add_list(build_list("others", false)).build().await?;
        let mut syncs = pin!(sliding_sync.sync());
        let is_new = |sent_at: MilliSecondsSinceUnixEpoch| sent_at > missed_events.since && !self.is_history(sent_at);
        for _ in 0..missed_events.num_room_pages {
            syncs.next().await.context("The sync ended")??;
            let updates = all_updates.try_recv().context("The sync brought no rooms")?;
            let mut num_active_rooms = updates.invited.len();
            let mut unlisted = Vec::new();
            for (room_id, update) in &updates.joined {
                let events = &update.timeline.events;
                if !events.iter().any(|event| event.timestamp().is_some_and(is_new)) { continue }
                num_active_rooms += 1;
                let Some(room) = fetched_client.get_room(room_id) else { continue };
                let Some(push_context) = room.push_context().await? else { continue };
                for event in events {
                    let (Some(event_id), Some(sent_at)) = (event.event_id(), event.timestamp()) else { continue };
                    if !is_new(sent_at) || pushed_event_id == Some(event_id) || self.is_handled(room_id, event_id)
                        || news.has_message(event_id) || !can_show(event.raw())
                    {
                        continue;
                    }
                    let actions = push_context.for_event(event.raw()).await;
                    // One that's still encrypted may mention the user, for example, which shows once we get its room key.
                    if actions.iter().any(Action::should_notify) || is_encrypted(event) {
                        unlisted.push(MissedEvent {
                            room_id: room_id.clone(),
                            event_id: event_id.to_owned(),
                            raw_event: event.raw().clone(),
                            actions,
                            received_at: sent_at,
                        });
                    }
                }
            }
            unlisted.sort_by_key(|missed| missed.received_at);
            let unlisted: Vec<&MissedEvent> = unlisted.iter().collect();
            let max_messages = MAX_MISSED_EVENTS.saturating_sub(news.get_num_messages());
            news.prepend(self.build_missed_news(client, notification_client, &fetched_client, &updates, pushed_event_id, &unlisted, max_messages).await);
            // The homeserver notified about every invite the same way.
            let invites_level = NotifyAbout::Invites.get_level(&fetched_client.account().push_rules().await?);
            if invites_level != Some(NotificationLevel::Off) {
                let has_sound = invites_level == Some(NotificationLevel::Sound);
                let invites = updates.invited.keys()
                    .filter_map(|room_id| Some(NewInvite { room: fetched_client.get_room(room_id)?, event_id: None, has_sound }))
                    .collect();
                news.prepend(News { invites, ..News::default() });
            }
            // Both lists are sorted by the newest messages, so there's only more if all these rooms of one of them have new ones.
            if num_active_rooms < MAX_LIST_ROOMS_AT_ONCE || news.get_num_messages() >= MAX_MISSED_EVENTS { break }
        }
        Ok(())
    }

    /// Returns what's still news of these missed events, which are oldest first, going by their rooms as we just fetched them.
    /// Of the messages, only the newest `max_messages` count.
    #[allow(clippy::too_many_arguments)]
    async fn build_missed_news(
        &self,
        client: &Client,
        notification_client: &NotificationClient,
        fetched_client: &Client,
        updates: &RoomUpdates,
        pushed_event_id: Option<&EventId>,
        missed_events: &[&MissedEvent],
        max_messages: usize,
    ) -> News {
        let mut news = News::default();
        let mut events = Vec::with_capacity(missed_events.len());
        for missed in missed_events {
            let Some(room) = fetched_client.get_room(&missed.room_id) else { continue };
            if room.state() == RoomState::Invited {
                let has_sound = missed.actions.iter().any(|action| action.sound().is_some());
                news.invites.push(NewInvite { room, event_id: Some(missed.event_id.clone()), has_sound });
                continue;
            }
            // It's no news anymore once the user left the room, moved on to the one that replaced it,
            // or read the event on another device.
            let Some(update) = updates.joined.get(&missed.room_id).filter(|_| is_listed_joined_room(&room)) else { continue };
            if has_joined_successor(client, &room).await || missed.is_read(update, room.own_user_id()) { continue }
            // Newer ones than the pushed event in the same room get pushes of their own, which keeps them in order.
            let get_position = |event_id: &EventId| update.timeline.events.iter().position(|event| event.event_id() == Some(event_id));
            if pushed_event_id.and_then(get_position).is_some_and(|pushed| get_position(&missed.event_id) > Some(pushed)) { continue }
            // The sync brought most of them, without what was deleted since. Older ones are as the homeserver notified about them.
            let event = match update.timeline.events.iter().find(|event| event.event_id() == Some(&missed.event_id)) {
                Some(event) => event.clone(),
                None => decrypt(&room, TimelineEvent::from_plaintext(missed.raw_event.clone())).await,
            };
            events.push((room, update, *missed, event));
        }

        // Unless the pushed event was encrypted too, nothing has got the room keys that came in the meantime yet,
        // and getting one brings them all.
        let newest_undecrypted = events.iter().rev().find(|(.., event)| is_encrypted(event));
        if let Some((room, _, missed, _)) = newest_undecrypted {
            if let Err(e) = notification_client.get_notification(room.room_id(), &missed.event_id).await {
                warning!("Couldn't get the room key of a message that the device got no push for: {e}");
            }
            for (room, _, _, event) in &mut events {
                *event = decrypt(room, event.clone()).await;
            }
        }

        let mut notifying = Vec::new();
        for (room, update, missed, event) in events.into_iter().rev() {
            if notifying.len() == max_messages { break }
            let Some(notifying_event) = get_notifying_event(event.raw()) else { continue };
            // Without the room's push rules, all we know is how the homeserver notified about it.
            let actions = room.event_push_actions(event.raw()).await.ok().flatten().unwrap_or_else(|| missed.actions.clone());
            if !actions.iter().any(Action::should_notify)
                || fetched_client.is_user_ignored(notifying_event.sender()).await
                || (matches!(notifying_event, AnySyncTimelineEvent::State(_)) && are_room_upgrades_off(fetched_client).await)
            {
                continue;
            }
            notifying.push((room, update, missed, event, notifying_event, actions));
        }

        for (room, update, missed, event, notifying_event, actions) in notifying.into_iter().rev() {
            let has_sound = makes_sound(&room, &notifying_event, event.raw(), &actions).await;
            let mut edits = Vec::new();
            for edit in &update.timeline.events {
                if extract_relation(edit.raw()) == Some((RelationType::Replacement, missed.event_id.clone())) {
                    edits.push(decrypt(&room, edit.clone()).await);
                }
            }
            let edit = get_newest_edit(&event, &edits);
            let thread_root_event_id = extract_thread_root(event.raw());
            let timeline = TimelineKind::new(room.room_id().to_owned(), thread_root_event_id.clone());
            let shown = build_shown_message(&room, &notifying_event, thread_root_event_id, &actions, has_sound, edit.as_ref()).await;
            let Some((mut shown_message, session_id)) = shown else { continue };
            // The sync only brought the members who wrote something lately, while Robrix saved everyone it knows in the room.
            let name = DisplayName::new(&shown_message.sender_name);
            if client.state_store().get_users_with_display_name(room.room_id(), &name).await
                .is_ok_and(|user_ids| user_ids.iter().any(|user_id| *user_id != shown_message.sender_id))
            {
                shown_message.sender_name = format!("{} ({})", shown_message.sender_name, shown_message.sender_id);
            }
            match news.messages.iter_mut().find(|new| new.timeline == timeline) {
                Some(new) => new.messages.push((shown_message, session_id)),
                None => news.messages.push(NewMessages { room, timeline, messages: vec![(shown_message, session_id)] }),
            }
        }
        news
    }
}

/// Returns the sync to fetch rooms with as they are now, along with the client that gets them.
///
/// That client only has these rooms, in memory, so this changes nothing that Robrix saved.
async fn build_rooms_sync(client: &Client) -> anyhow::Result<(Client, SlidingSyncBuilder)> {
    let client = client.notification_client(CrossProcessLockConfig::multi_process(PROCESS_NAME)).await?;
    let mut account_data = AccountData::default();
    account_data.enabled = Some(true);
    let mut receipts = Receipts::default();
    receipts.enabled = Some(true);
    receipts.rooms = Some(vec![ExtensionRoomConfig::AllSubscribed]);
    let sync_builder = client.sliding_sync("missed")?
        .poll_timeout(Duration::ZERO)
        .network_timeout(REQUEST_TIMEOUT)
        .with_account_data_extension(account_data)
        .with_receipt_extension(receipts);
    Ok((client, sync_builder))
}

/// Returns the state that we need of each room.
fn get_required_state() -> Vec<(StateEventType, String)> {
    [
        (StateEventType::RoomCreate, ""),
        (StateEventType::RoomEncryption, ""),
        (StateEventType::RoomName, ""),
        (StateEventType::RoomCanonicalAlias, ""),
        (StateEventType::RoomAvatar, ""),
        (StateEventType::RoomPowerLevels, ""),
        (StateEventType::RoomTombstone, ""),
        (StateEventType::MemberHints, ""),
        (StateEventType::RoomMember, "$LAZY"),
        (StateEventType::RoomMember, "$ME"),
    ].map(|(event_type, state_key)| (event_type, state_key.to_owned())).to_vec()
}

/// Fetches these rooms, with their newest events and the user's read receipts, along with these users' profiles there.
pub(crate) async fn fetch_rooms(
    client: &Client,
    room_ids: &[impl AsRef<RoomId>],
    user_ids: FxHashSet<String>,
) -> anyhow::Result<(Client, RoomUpdates)> {
    let (client, sync_builder) = build_rooms_sync(client).await?;
    let mut updates = client.subscribe_to_all_room_updates();
    let sliding_sync = sync_builder.build().await?;
    let mut subscription = RoomSubscription::default();
    subscription.timeline_limit = UInt::from(DEFAULT_ROOM_SUBSCRIPTION_TIMELINE_LIMIT);
    subscription.required_state = get_required_state();
    subscription.required_state.extend(user_ids.into_iter().map(|user_id| (StateEventType::RoomMember, user_id)));
    let room_ids: Vec<&RoomId> = room_ids.iter().map(AsRef::as_ref).collect();
    sliding_sync.add_room_subscriptions(&room_ids, Some(subscription), false);
    let mut syncs = pin!(sliding_sync.sync());
    syncs.next().await.context("The sync ended")??;
    let updates = updates.try_recv().context("The sync brought no rooms")?;
    Ok((client, updates))
}

/// Fetches the rooms that the user is invited to, or returns `None` if there are more than `max_invites`.
pub(crate) async fn fetch_invited_rooms(client: &Client, max_invites: u32) -> anyhow::Result<Option<Vec<Room>>> {
    let (client, sync_builder) = build_rooms_sync(client).await?;
    let mut filters = ListFilters::default();
    filters.is_invite = Some(true);
    let invites = SlidingSyncList::builder("invites")
        .sync_mode(SlidingSyncMode::new_paging(max_invites))
        .filters(Some(filters));
    let sliding_sync = sync_builder.add_list(invites).build().await?;
    let mut syncs = pin!(sliding_sync.sync());
    syncs.next().await.context("The sync ended")??;
    let num_invites = sliding_sync.on_list("invites", |list| ready(list.maximum_number_of_rooms())).await.flatten();
    Ok(num_invites.is_some_and(|num_invites| num_invites <= max_invites).then(|| client.invited_rooms()))
}

impl MissedEvent {
    fn is_read(&self, update: &JoinedRoomUpdate, own_user_id: &UserId) -> bool {
        is_read(&self.event_id, extract_thread_root(&self.raw_event).as_deref(), self.received_at, update, own_user_id)
    }
}

/// Returns whether the user already read an event on another device, going by their own receipts and posts in its room.
/// It's in the thread with the given root, if any, and came at `received_at`.
pub(super) fn is_read(
    event_id: &EventId,
    thread_root_event_id: Option<&EventId>,
    received_at: MilliSecondsSinceUnixEpoch,
    update: &JoinedRoomUpdate,
    own_user_id: &UserId,
) -> bool {
    let events = &update.timeline.events;
    let get_position = |event_id: &EventId| events.iter().position(|event| event.event_id() == Some(event_id));
    let position = get_position(event_id);
    // Returns whether the user got that far with a receipt or post of theirs.
    let is_covered_by = |other_event_id: Option<&EventId>, sent_at: Option<MilliSecondsSinceUnixEpoch>| match position {
        Some(position) => other_event_id.and_then(get_position).is_some_and(|other_position| other_position >= position),
        // It's either older than the room's newest events or so new that the sync didn't have it yet, so this goes by the time.
        None => sent_at.is_some_and(|sent_at| sent_at >= received_at),
    };
    get_own_receipts(update, own_user_id).iter().any(|(event_id, receipt)| {
        // Unthreaded receipts cover every timeline, while the others only cover their own.
        let is_for_timeline = match &receipt.thread {
            ReceiptThread::Unthreaded => true,
            ReceiptThread::Main => thread_root_event_id.is_none(),
            ReceiptThread::Thread(root) => thread_root_event_id == Some(root),
            _ => false,
        };
        is_for_timeline && is_covered_by(Some(event_id), receipt.ts)
    }) || events.iter().any(|event| {
        is_covered_by(event.event_id(), event.timestamp())
            && is_implicit_read_receipt(event, own_user_id)
            && extract_thread_root(event.raw()).as_deref() == thread_root_event_id
    })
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

/// Returns `event` decrypted, or as it is if it isn't encrypted or we don't have its room key.
async fn decrypt(room: &Room, event: TimelineEvent) -> TimelineEvent {
    if !is_encrypted(&event) { return event }
    match room.decrypt_event(event.raw().cast_ref_unchecked::<OriginalSyncRoomEncryptedEvent>(), None).await {
        Ok(event) => event,
        Err(e) => {
            warning!("Couldn't decrypt a message that the device got no push for: {e}");
            event
        }
    }
}

/// Returns whether a notification can show such an event. In rooms set to "All messages", homeservers also notify
/// about every deletion and every change to the room.
pub(super) fn can_show(raw_event: &Raw<AnySyncTimelineEvent>) -> bool {
    // The only membership changes that they notify about are invites.
    matches!(raw_event.get_field("type"), Ok(Some(TimelineEventType::RoomMember)))
        || get_notifying_event(raw_event).is_some_and(|event| get_message_content(&event, None, "").is_some())
}

/// Returns how long ago `time` was.
fn get_age(time: MilliSecondsSinceUnixEpoch) -> Duration {
    time.to_system_time().and_then(|time| time.elapsed().ok()).unwrap_or_default()
}

/// Returns whether `event` is still encrypted.
fn is_encrypted(event: &TimelineEvent) -> bool {
    matches!(event.raw().get_field("type"), Ok(Some(TimelineEventType::RoomEncrypted)))
}
