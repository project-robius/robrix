//! What the notification service extension shows for each push: the notification Robrix would show for its event.
//!
//! It runs in a process of its own, with little time and memory, so it fetches just the one event with the SDK's
//! `NotificationClient`, plus any that the device got no push for, and builds their notifications from what Robrix saved
//! and the same code Robrix builds its own with.

use std::{mem, num::NonZeroUsize, path::PathBuf, pin::pin, time::Duration};
use anyhow::{Context, anyhow, bail};
use futures_util::future::{Either, join, join_all, select};
use makepad_widgets::{error, warning};
use matrix_sdk::{
    Client, Room, RoomState, config::RequestConfig, encryption::EncryptionSettings, serde_helpers::extract_thread_root,
    store::RoomLoadSettings,
};
use matrix_sdk_ui::notification_client::{
    NotificationClient, NotificationClientTimeouts, NotificationProcessSetup, NotificationStatus, RawNotificationEvent,
};
use robius_notifications::{MAX_CONVERSATION_MESSAGES, Notification, PushedNotification, Sound, Urgency};
use ruma::{
    EventId, MilliSecondsSinceUnixEpoch, OwnedEventId, OwnedRoomId, OwnedUserId, RoomId, UserId,
    events::{AnySyncStateEvent, AnySyncTimelineEvent, SyncStateEvent},
    presence::PresenceState,
    push::Action,
    room_id,
};
use rustc_hash::FxHashSet;
use serde::Deserialize;
use tokio::{sync::oneshot, time::{Instant, sleep, timeout_at}};
use crate::{
    persistence::{
        self, FullSessionPersisted, SavedMessage, SavedNotificationsState, find_user_id_by_push_account_key,
        load_notifications_state, load_saved_app_prefs, most_recent_user_id,
    },
    push::record_test_push_arrival,
    sliding_sync::{TimelineKind, is_listed_joined_room},
};
use super::{
    LOCKED_PLACEHOLDER_ID, NotificationKey, NotificationPrefs,
    avatars::get_or_fetch_avatar_files,
    images::get_images_dir,
    levels::{are_room_upgrades_off, makes_sound},
    pipeline::{build_shown_message, get_notifying_event},
    pushed::{
        CaughtUp, PushMarker, PushedBadge, PushedEvent, PushedShown, ShowMarker, delete_pushed_event_files,
        get_active_notification_ids, is_app_running, load_caught_up, load_pushed_events, save_caught_up, save_pushed_event,
    },
    read_elsewhere::{fetch_pushed_room, has_left},
    render::{
        NotificationFiles, ShownMessage, build_invites_notification, build_placeholder_notification, build_timeline_notification,
        get_avatar_uris, get_invite_details, has_new_sound,
    },
    task::RenderKind,
};

/// The name the extension gives itself in the SDK's cross-process locks.
pub(super) const PROCESS_NAME: &str = "nse";
/// How long a push can take before its placeholder shows, since the OS shows it as it came after about 30 seconds.
const PUSH_TIME_LIMIT: Duration = Duration::from_secs(24);
/// How long the first push after a restart waits for the user to unlock the device, since nobody can read our files before.
/// Someone who just switched it on is likely about to do that.
const UNLOCK_TIMEOUT: Duration = Duration::from_secs(10);
const UNLOCK_CHECK_INTERVAL: Duration = Duration::from_millis(250);
/// How much longer than its own event a push waits to hear what else the homeserver notified about, and what the user already read.
const CHECKS_TIMEOUT: Duration = Duration::from_secs(3);
/// How long a push can take before it shows without what the device got no push for, which leaves it enough time to show.
const MISSED_NEWS_TIME_LIMIT: Duration = Duration::from_secs(15);
/// How long a push can take to check what the user read on another device, which holds up the pushes after it.
const READ_ELSEWHERE_TIME_LIMIT: Duration = Duration::from_secs(8);
/// How many notifications for what the device got no push for can pop up, since an unlocked device shows pop-ups
/// one after another, for a few seconds each.
const MAX_MISSED_POP_UPS: usize = 3;
/// How long one request to the homeserver can take, since a push has little time.
pub(super) const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
/// How long the homeserver waits for a pushed event that isn't among the room's newest ones, before we ask for just that one.
/// It's short since the OS shows one push at a time, so a burst of messages would hold up the ones after it.
const PUSHED_EVENT_POLL_TIMEOUT: Duration = Duration::from_millis(100);
/// How many requests to the homeserver run at once, which limits the memory that fetching many avatars takes.
const MAX_REQUESTS_AT_ONCE: Option<NonZeroUsize> = NonZeroUsize::new(8);
/// How long a notification waits for the avatars that aren't saved yet.
const AVATAR_FETCH_TIMEOUT: Duration = Duration::from_secs(3);

/// What we use of a push from a Matrix push gateway: the event it's about, and the account it's for.
///
/// Without an event, it says that the number of rooms with unread messages changed, like when the user read some on another device.
#[derive(Deserialize)]
struct PushPayload {
    room_id: Option<OwnedRoomId>,
    event_id: Option<OwnedEventId>,
    /// The key of the account it's for, which Robrix puts into its APNs pushers' payload.
    robrix_account: Option<String>,
    /// Whether it's a test push that the user asked for.
    #[serde(default)]
    robrix_is_requested_test: bool,
}

/// What a push shows.
#[derive(Default)]
struct Answer {
    /// The notifications it shows, oldest first, or none if it shows nothing.
    notifications: Vec<NewNotification>,
    /// The app badge, if it changes.
    badge: Option<u32>,
    /// How far the account has caught up with it, if we could check that.
    caught_up: Option<(OwnedUserId, CaughtUp)>,
    /// Whether it shows what was pushed instead.
    is_original: bool,
}

/// What a push shows if that takes too long or fails.
enum Fallback {
    /// What was pushed.
    Original,
    Placeholder(Box<Notification>),
    Nothing,
}

/// A notification to show, along with what Robrix takes over from it.
pub(super) struct NewNotification {
    notification: Box<Notification>,
    user_id: OwnedUserId,
    pub pushed_events: Vec<PushedEvent>,
    has_sound: bool,
}

impl NewNotification {
    /// Makes it only show in the list of notifications, without popping up or making a sound.
    fn show_only_in_list(&mut self) {
        let notification = mem::take(&mut *self.notification);
        *self.notification = notification.set_urgency(Urgency::Low).set_sound(Sound::Silent);
    }
}

/// What a push is about, or what the device got no push for.
#[derive(Default)]
pub(super) struct News {
    /// The new messages of each timeline that has some.
    pub messages: Vec<NewMessages>,
    /// The new invites, oldest first.
    pub invites: Vec<NewInvite>,
    /// Whether it includes everything that the device got no push for.
    pub is_caught_up: bool,
}

/// New messages in a timeline.
pub(super) struct NewMessages {
    pub room: Room,
    pub timeline: TimelineKind,
    /// Oldest first, each one along with its session while we can't decrypt it.
    pub messages: Vec<(ShownMessage, Option<String>)>,
}

/// A new invite to a room.
pub(super) struct NewInvite {
    pub room: Room,
    /// Its event, if we know it.
    pub event_id: Option<OwnedEventId>,
    pub has_sound: bool,
}

impl News {
    /// Adds news that came after this.
    fn append(&mut self, newer: News) {
        for mut new in newer.messages {
            if let Some(index) = self.messages.iter().position(|old| old.timeline == new.timeline) {
                new.messages.splice(..0, self.messages.remove(index).messages);
            }
            self.messages.push(new);
        }
        self.invites.retain(|old| !newer.invites.iter().any(|new| new.room.room_id() == old.room.room_id()));
        self.invites.extend(newer.invites);
    }

    /// Adds news that came before this.
    pub fn prepend(&mut self, mut older: News) {
        older.is_caught_up = self.is_caught_up;
        older.append(mem::take(self));
        *self = older;
    }

    pub fn has_message(&self, event_id: &EventId) -> bool {
        self.messages.iter().flat_map(|new| &new.messages).any(|(message, _)| message.event_id == event_id)
    }

    pub fn get_num_messages(&self) -> usize {
        self.messages.iter().map(|new| new.messages.len()).sum()
    }
}

/// A message to show, along with its session while we can't decrypt it, and its image's file.
type MessageToShow = (ShownMessage, Option<String>, Option<PathBuf>);

/// Shows what a push from the homeserver is about the way Robrix would, within the time the OS gives it,
/// which runs from `received_at`, along with what the device got no push for.
///
/// It shows a placeholder if it can't get the event in time, which goes once Robrix syncs.
pub(crate) async fn handle_pushed_notification(mut pushed: PushedNotification, received_at: Instant) {
    let (expiring_sender, expiring) = oneshot::channel();
    pushed.on_expiring(move || { let _ = expiring_sender.send(()); });
    let mut fallback = Fallback::Original;
    let answer = tokio::select! {
        answer = get_answer(&pushed, received_at, &mut fallback) => answer,
        () = tokio::time::sleep_until(received_at + PUSH_TIME_LIMIT) => Err(anyhow!("It took too long")),
        Ok(()) = expiring => Err(anyhow!("The OS is giving up on it")),
    };
    // It goes right before the push is answered, once everything else shows.
    let show_marker = ShowMarker::new();
    pushed.on_expiring(move || drop(show_marker));
    let mut saved_files = Vec::new();
    let answer = answer.and_then(|mut answer| {
        // If the user opened Robrix in the meantime, it shows what the device got no push for itself.
        if is_app_running() {
            answer.notifications.drain(..answer.notifications.len().saturating_sub(1));
            answer.caught_up = None;
        }
        // This has to happen before they show, so Robrix knows about everything that does.
        for new in &answer.notifications {
            for pushed_event in &new.pushed_events {
                saved_files.push(save_pushed_event(&new.user_id, pushed_event).context("Couldn't save what it shows")?);
            }
        }
        if let Some((user_id, caught_up)) = &answer.caught_up {
            match save_caught_up(user_id, caught_up) {
                Ok(file) => saved_files.push(file),
                Err(e) => warning!("Couldn't save how far we caught up: {e:#}"),
            }
        }
        Ok(answer)
    });
    let result = match answer {
        Ok(answer) if answer.is_original => return pushed.show_original(),
        Ok(answer) => {
            pushed.set_badge(answer.badge);
            pushed.show_all(answer.notifications.iter().map(|new| &*new.notification))
        }
        Err(e) => {
            error!("Couldn't show a push the way Robrix would: {e:#}");
            delete_pushed_event_files(mem::take(&mut saved_files)).await;
            match fallback {
                Fallback::Original => return pushed.show_original(),
                Fallback::Placeholder(placeholder) => pushed.show(&placeholder),
                Fallback::Nothing => return pushed.hide(),
            }
        }
    };
    if let Err(e) = result {
        // What was pushed shows instead, which Robrix has nothing to take over from.
        error!("Couldn't show a push's notifications: {e}");
        delete_pushed_event_files(saved_files).await;
    }
}

/// Returns what a push shows, and sets `fallback` to what it shows if that takes too long or fails.
async fn get_answer(
    pushed: &PushedNotification,
    received_at: Instant,
    fallback: &mut Fallback,
) -> anyhow::Result<Answer> {
    let PushPayload { room_id, event_id, robrix_account, robrix_is_requested_test } =
        serde_json::from_slice(pushed.payload()).context("Couldn't parse the push")?;
    let is_app_running = is_app_running();
    // Pushers that Robrix set before pushes said which account they're for are the most recent account's.
    let find_user_id = async || match &robrix_account {
        Some(key) => find_user_id_by_push_account_key(key).await,
        None => Ok(most_recent_user_id().await),
    };
    let (Some(room_id), Some(event_id)) = (room_id, event_id) else {
        *fallback = Fallback::Nothing;
        // While Robrix runs, its own sync says what was read.
        if is_app_running { return Ok(Answer::default()) }
        let Some(user_id) = find_user_id().await.context("Couldn't tell which account it's for")? else { return Ok(Answer::default()) };
        let can_show_missed = pushed.can_show_several() && !PushMarker::has_crashed();
        let Some(mut context) = PushContext::load(user_id, can_show_missed).await else { return Ok(Answer::default()) };
        if context.get_rooms_to_check().is_empty() && !context.has_placeholder() { return Ok(Answer::default()) }
        // This fetches every room it needs, so none of the ones that Robrix saved have to be loaded.
        let client = build_client(&context.user_id, room_id!("!none")).await?;
        let deadline = received_at + READ_ELSEWHERE_TIME_LIMIT;
        let notifications = context.take_down_read_notifications(&client, deadline).await;
        context.take_down_read_placeholders(&client, deadline).await;
        return Ok(Answer { notifications, badge: Some(context.get_badge().get_count()), ..Answer::default() });
    };
    // Robrix's test push only has to say that it came. One that the user asked for is also the test notification
    // if Robrix can't show that itself right now.
    let is_shown = robrix_is_requested_test && !is_app_running;
    if record_test_push_arrival(room_id.as_str(), event_id.as_str(), is_shown) {
        return Ok(Answer { is_original: is_shown, ..Answer::default() });
    }
    // While Robrix runs, it shows what it should itself.
    if is_app_running { return Ok(Answer::default()) }
    let mut user_id = find_user_id().await;
    if user_id.is_err() {
        // Until the user first unlocks an iPhone that was restarted, we can't read whose push it is.
        *fallback = Fallback::Placeholder(Box::new(build_placeholder_notification(None, &room_id)));
        // Only the first push waits for that, since the placeholder already shows for the others.
        let is_first = !get_active_notification_ids().await.contains(LOCKED_PLACEHOLDER_ID);
        while is_first && user_id.is_err() && received_at.elapsed() < UNLOCK_TIMEOUT {
            sleep(UNLOCK_CHECK_INTERVAL).await;
            user_id = find_user_id().await;
        }
    }
    // Without an account, it's a leftover push for one that logged out.
    let Some(user_id) = user_id.context("Couldn't tell which account it's for")? else { return Ok(Answer::default()) };
    *fallback = Fallback::Placeholder(Box::new(build_placeholder_notification(Some(&user_id), &room_id)));
    // Where the extension can only show the push itself, the OS shows it as it came after a crash.
    let marker = pushed.can_show_several().then(|| PushMarker::new(pushed, &room_id, &event_id));
    let can_show_missed = marker.as_ref().is_some_and(|marker| !marker.has_crashed_before);
    let Some(mut context) = PushContext::load(user_id, can_show_missed).await else { return Ok(Answer::default()) };
    context.get_answer(room_id, event_id, received_at).await
}

/// What Robrix and earlier pushes left for a push to go by.
pub(super) struct PushContext {
    pub user_id: OwnedUserId,
    pub prefs: NotificationPrefs,
    /// What Robrix saved last.
    pub saved: SavedNotificationsState,
    /// What earlier pushes showed that Robrix hasn't taken over yet, oldest first.
    pub pushed_events: Vec<PushedEvent>,
    /// How far an earlier push caught up, if one did since the login.
    pub caught_up: Option<CaughtUp>,
    /// The ids of the notifications showing now.
    pub active_ids: FxHashSet<String>,
    /// Whether we can also show what the device got no push for: not where the extension can only show
    /// the push itself, and not if the extension ended while it tried.
    pub can_show_missed: bool,
}

impl PushContext {
    /// Returns `None` if the account's notifications are off.
    async fn load(user_id: OwnedUserId, can_show_missed: bool) -> Option<Self> {
        let prefs = load_saved_app_prefs(&user_id).await.map_or_else(NotificationPrefs::default, |prefs| NotificationPrefs::from(&prefs));
        if !prefs.is_enabled { return None }
        Some(Self {
            saved: load_notifications_state(&user_id).await.unwrap_or_default(),
            pushed_events: load_pushed_events(&user_id).await.into_iter().filter_map(|(_, pushed)| pushed).collect(),
            caught_up: load_caught_up(&user_id).await,
            active_ids: get_active_notification_ids().await,
            user_id,
            prefs,
            can_show_missed,
        })
    }

    async fn get_answer(
        &mut self,
        room_id: OwnedRoomId,
        event_id: OwnedEventId,
        received_at: Instant,
    ) -> anyhow::Result<Answer> {
        if self.is_handled(&room_id, &event_id) { return Ok(Answer::default()) }
        let client = build_client(&self.user_id, &room_id).await?;
        let notification_client = build_notification_client(&client).await?;
        let (mut missed_events, mut pushed_room) = (None, None);
        let (pushed_news, checks_deadline) = {
            let pushed_news = pin!(self.get_pushed_news(&client, &notification_client, &room_id, &event_id));
            let checks = pin!(join(
                async { missed_events = self.find_missed_events(&client, Some(&event_id)).await },
                async { pushed_room = fetch_pushed_room(&client, &room_id).await },
            ));
            match select(pushed_news, checks).await {
                Either::Left((pushed_news, checks)) => {
                    let checks_deadline = Instant::now() + CHECKS_TIMEOUT;
                    if timeout_at(checks_deadline, checks).await.is_err() {
                        warning!("Checking what the device got no push for, or what the user already read, took too long.");
                    }
                    (pushed_news, checks_deadline)
                }
                Either::Right((_, pushed_news)) => (pushed_news.await, Instant::now() + CHECKS_TIMEOUT),
            }
        };
        let mut pushed_news = pushed_news.inspect_err(|e| error!("Couldn't get a push's event: {e:#}")).ok();
        let has_pushed_news = pushed_news.is_some();
        if let (Some(pushed_news), Some(pushed_room)) = (&mut pushed_news, &pushed_room) {
            // Whoever sent the message may have the wrong time, so this goes by when the homeserver got it.
            let received_at = missed_events.as_ref().map_or_else(MilliSecondsSinceUnixEpoch::now, |missed_events| missed_events.until);
            self.remove_read_messages(pushed_news, received_at, pushed_room);
        }
        let mut notifications = Vec::new();
        let mut badge = None;
        let mut news = match &missed_events {
            Some(missed_events) => {
                if missed_events.may_include_reads() {
                    // If the device got every message so far, the new one shouldn't have to wait long for this.
                    let deadline = if missed_events.is_empty() { checks_deadline } else { received_at + READ_ELSEWHERE_TIME_LIMIT };
                    notifications.extend(self.take_down_read_notifications(&client, deadline).await);
                    badge = Some(self.get_badge().get_count());
                }
                let deadline = received_at + MISSED_NEWS_TIME_LIMIT;
                self.load_missed_news(&client, &notification_client, Some(&event_id), missed_events, deadline).await
            }
            None => News::default(),
        };
        // If we couldn't get the push's own event, the next push still has to.
        let caught_up = missed_events
            .filter(|_| news.is_caught_up && has_pushed_news)
            .map(|missed_events| (self.user_id.clone(), CaughtUp { event_id: event_id.clone(), received_at: missed_events.until }));
        news.append(pushed_news.unwrap_or_default());
        let new_notifications = self.build_notifications(&client, news, &event_id).await;
        if !new_notifications.is_empty() {
            let mut new_badge = self.get_badge();
            new_notifications.iter().flat_map(|new| &new.pushed_events).for_each(|pushed| new_badge.add(pushed));
            badge = Some(new_badge.get_count());
        }
        notifications.extend(new_notifications);
        if !has_pushed_news {
            let placeholder = build_placeholder_notification(Some(&self.user_id), &room_id);
            notifications.push(self.new_notification(placeholder, Vec::new(), true));
        } else if caught_up.is_some() {
            // They stood for something that we have now.
            for id in self.get_active_placeholder_ids() {
                if let Err(e) = robius_notifications::cancel(id) {
                    warning!("Couldn't take down an earlier push's placeholder: {e}");
                }
            }
        }
        Ok(Answer { notifications, badge, caught_up, is_original: false })
    }

    /// Returns the ids of the placeholders that show for earlier pushes, since we couldn't get their events.
    pub(super) fn get_active_placeholder_ids(&self) -> impl Iterator<Item = &str> {
        let own_id = NotificationKey::Placeholder { user_id: self.user_id.clone() }.to_notification_id();
        self.active_ids.iter().map(|id| &**id).filter(move |id| *id == own_id || *id == LOCKED_PLACEHOLDER_ID)
    }

    /// Returns whether an earlier push's placeholder shows.
    pub(super) fn has_placeholder(&self) -> bool {
        self.get_active_placeholder_ids().next().is_some()
    }

    /// Returns whether Robrix or an earlier push already showed the event or chose not to.
    pub(super) fn is_handled(&self, room_id: &RoomId, event_id: &EventId) -> bool {
        self.saved.handled_events.get(room_id).is_some_and(|events| events.iter().any(|handled| handled.event_id == event_id))
            || self.pushed_events.iter().any(|pushed| pushed.has_shown(event_id))
    }

    /// Gets what the pushed event is news of, which is nothing if it doesn't notify.
    async fn get_pushed_news(
        &self,
        client: &Client,
        notification_client: &NotificationClient,
        room_id: &RoomId,
        event_id: &EventId,
    ) -> anyhow::Result<News> {
        if let Some(room) = client.get_room(room_id) && has_joined_successor(client, &room).await { return Ok(News::default()) }
        let item = match notification_client.get_notification(room_id, event_id).await {
            Ok(NotificationStatus::Event(item)) => *item,
            Ok(NotificationStatus::EventFilteredOut | NotificationStatus::EventRedacted) => return Ok(News::default()),
            // It doesn't return it anymore if the user declined the invite on another device in the meantime, for example.
            Ok(NotificationStatus::EventNotFound) | Err(_) if has_left(client, room_id).await => return Ok(News::default()),
            Ok(NotificationStatus::EventNotFound) => bail!("The homeserver didn't return it"),
            Err(e) => return Err(e.into()),
        };
        // The room as Robrix last synced it knows the most about it, while one it hasn't synced since
        // the user joined it, or was invited to it, is only in what the notification client just fetched.
        let saved_room = client.get_room(room_id);
        let fetched_room = notification_client.get_room(room_id);
        let raw_event = match item.raw_event {
            RawNotificationEvent::Timeline(raw_event) => raw_event,
            RawNotificationEvent::Invite(_) => {
                let room = fetched_room.or(saved_room).context("The homeserver didn't return the room")?;
                let has_sound = item.actions.iter().flatten().any(|action| action.sound().is_some());
                let invite = NewInvite { room, event_id: Some(event_id.to_owned()), has_sound };
                return Ok(News { invites: vec![invite], ..News::default() });
            }
        };
        let room = match (saved_room, &fetched_room) {
            (Some(saved_room), _) if is_listed_joined_room(&saved_room) => saved_room,
            (_, Some(fetched_room)) if is_listed_joined_room(fetched_room) => fetched_room.clone(),
            _ => return Ok(News::default()),
        };
        let Some(event) = get_notifying_event(&raw_event) else { return Ok(News::default()) };
        // The user may have changed their push rules on another device since Robrix last synced.
        let push_rules_room = fetched_room.as_ref().unwrap_or(&room);
        // Without its push actions, all we know is that the homeserver says it notifies.
        let actions = item.actions.unwrap_or_else(|| vec![Action::Notify]);
        if !actions.iter().any(Action::should_notify) || client.is_user_ignored(event.sender()).await {
            return Ok(News::default());
        }
        // The room that Robrix saved doesn't know yet which one replaces it, so this goes by the event.
        if let AnySyncTimelineEvent::State(AnySyncStateEvent::RoomTombstone(SyncStateEvent::Original(upgrade))) = &event
            && (are_room_upgrades_off(&push_rules_room.client()).await || has_joined(client, &upgrade.content.replacement_room).await)
        {
            return Ok(News::default());
        }
        let has_sound = makes_sound(push_rules_room, &event, &raw_event, &actions).await;
        // The sender may have joined since Robrix last synced the room.
        let profile_room = match &fetched_room {
            Some(fetched_room) if !matches!(room.get_member_no_sync(event.sender()).await, Ok(Some(_))) => fetched_room,
            _ => &room,
        };
        let thread_root_event_id = extract_thread_root(&raw_event);
        let timeline = TimelineKind::new(room_id.to_owned(), thread_root_event_id.clone());
        let message = build_shown_message(profile_room, &event, thread_root_event_id, &actions, has_sound, None).await;
        let messages = message.into_iter()
            .map(|message| NewMessages { room: room.clone(), timeline: timeline.clone(), messages: vec![message] })
            .collect();
        Ok(News { messages, ..News::default() })
    }

    /// Builds the notification of each timeline that has news, along with the invites notification if there are
    /// new invites, in the order they show. The one that the pushed event is in comes last.
    async fn build_notifications(
        &self,
        client: &Client,
        news: News,
        pushed_event_id: &EventId,
    ) -> Vec<NewNotification> {
        let is_invite_pushed = news.invites.last().is_some_and(|invite| invite.event_id.as_deref() == Some(pushed_event_id));
        // Like when Robrix catches up on many timelines, only one of them makes a sound, apart from DMs, mentions, and keywords.
        let mut render = RenderKind::Alert;
        let mut timelines = Vec::with_capacity(news.messages.len());
        for new in news.messages.into_iter().rev() {
            let has_sound = has_new_sound(&new.room, new.messages.iter().map(|(message, _)| message), render).await;
            timelines.push(self.build_new_messages(client, new, pushed_event_id, has_sound, render));
            if has_sound { render = RenderKind::CatchUp }
        }
        let mut notifications: Vec<NewNotification> = join_all(timelines).await.into_iter().rev().flatten().collect();
        if let Some(invites) = self.build_new_invites(news.invites).await {
            let index = if is_invite_pushed { notifications.len() } else { notifications.len().saturating_sub(1) };
            notifications.insert(index, invites);
        }
        // The last one always pops up, and of the others, the ones with a sound come first, and then the newest.
        if let Some((_, others)) = notifications.split_last_mut() {
            let mut others: Vec<&mut NewNotification> = others.iter_mut().rev().collect();
            others.sort_by_key(|new| !new.has_sound);
            others.into_iter().skip(MAX_MISSED_POP_UPS).for_each(NewNotification::show_only_in_list);
        }
        notifications
    }

    /// Builds a timeline's notification, with its new messages among the ones it shows now.
    async fn build_new_messages(
        &self,
        client: &Client,
        new: NewMessages,
        pushed_event_id: &EventId,
        has_sound: bool,
        render: RenderKind,
    ) -> Option<NewNotification> {
        let NewMessages { room, timeline, messages: new_messages } = new;
        let mut messages = self.get_messages_to_show_again(client, self.get_shown_messages(&timeline)).await;
        messages.extend(new_messages.into_iter().map(|(message, session_id)| (message, session_id, None)));
        // What the device got no push for can be older than what shows already, but the pushed event is always the newest.
        messages.sort_by_key(|(message, ..)| (message.event_id == pushed_event_id, message.timestamp));
        self.build_shown_messages(client, &room, &timeline, messages, has_sound, render).await
    }

    /// Builds a timeline's notification with exactly these messages, which are oldest first, or returns `None` if there are none.
    pub(super) async fn build_shown_messages(
        &self,
        client: &Client,
        room: &Room,
        timeline: &TimelineKind,
        messages: Vec<MessageToShow>,
        has_sound: bool,
        render: RenderKind,
    ) -> Option<NewNotification> {
        let (notification, saved_messages) = self.build_timeline(client, room, timeline, messages, render).await?;
        let pushed_event = PushedEvent {
            room_id: room.room_id().to_owned(),
            event_id: Some(saved_messages.last()?.event_id.clone()),
            shown: PushedShown::Room { messages: saved_messages },
        };
        Some(self.new_notification(notification, vec![pushed_event], has_sound))
    }

    /// Returns what a notification that shows now says, except for the messages of users that are ignored now.
    pub(super) async fn get_messages_to_show_again(&self, client: &Client, shown_messages: Vec<SavedMessage>) -> Vec<MessageToShow> {
        let mut messages = Vec::with_capacity(shown_messages.len());
        for saved in shown_messages {
            // An image Robrix saved still shows, but we don't fetch any, which would take too much memory.
            let image_file = saved.image_file.as_ref()
                .map(|file_name| get_images_dir().join(file_name))
                .filter(|path| self.prefs.is_content_shown && path.exists());
            let Some((message, session_id)) = ShownMessage::from_saved(saved) else { continue };
            if client.is_user_ignored(&message.sender_id).await { continue }
            messages.push((message, session_id, image_file));
        }
        messages
    }

    /// Builds the timeline's notification with the newest of these messages, along with what we save of those,
    /// or returns `None` if there are none.
    async fn build_timeline(
        &self,
        client: &Client,
        room: &Room,
        timeline: &TimelineKind,
        messages: Vec<MessageToShow>,
        render: RenderKind,
    ) -> Option<(Notification, Vec<SavedMessage>)> {
        let num_dropped = messages.len().saturating_sub(MAX_CONVERSATION_MESSAGES);
        let (messages, session_ids, image_files): (Vec<_>, Vec<_>, Vec<_>) = messages.into_iter().skip(num_dropped).collect();
        let (room_avatar_uri, avatar_uris) = get_avatar_uris(room, &messages, &self.prefs).await;
        let avatar_files = get_or_fetch_avatar_files(client, &avatar_uris, AVATAR_FETCH_TIMEOUT).await;
        let files = NotificationFiles { room_avatar_uri: room_avatar_uri.as_ref(), avatar_files: &avatar_files, image_files: &image_files };
        let thread_root_event_id = timeline.thread_root_event_id().map(|root| &**root);
        let (notification, _, shown_image_files) =
            build_timeline_notification(room, thread_root_event_id, &messages, &self.prefs, &files, render).await?;
        let saved_messages = messages.iter()
            .zip(shown_image_files)
            .zip(session_ids)
            .map(|((message, image_file), session_id)| message.to_saved(image_file, session_id))
            .collect();
        Some((notification, saved_messages))
    }

    /// Builds the invites notification for the invites that Robrix doesn't know of yet, or returns `None` if there are none.
    async fn build_new_invites(&self, invites: Vec<NewInvite>) -> Option<NewNotification> {
        let known_invites = self.get_badge().invites;
        let mut newest = None;
        let mut has_sound = false;
        let mut new_invites = Vec::new();
        for invite in invites {
            let room_id = invite.room.room_id();
            if invite.room.state() != RoomState::Invited || known_invites.contains(room_id) { continue }
            // Someone the user ignores sent it.
            let Some(details) = get_invite_details(&invite.room).await else { continue };
            newest = Some(details);
            has_sound |= invite.has_sound;
            new_invites.push(PushedEvent { room_id: room_id.to_owned(), event_id: invite.event_id, shown: PushedShown::Invite });
        }
        let num_unseen_invites = self.get_unseen_invites().len() + new_invites.len();
        let notification = build_invites_notification(&self.user_id, num_unseen_invites, &newest?, has_sound, RenderKind::Alert);
        Some(self.new_notification(notification, new_invites, has_sound))
    }

    /// Returns the rooms of the invites that the user hasn't seen, which the invites notification lists. The newest ones come last.
    pub(super) fn get_unseen_invites(&self) -> Vec<OwnedRoomId> {
        let mut room_ids: Vec<OwnedRoomId> = self.saved.invites.iter()
            .filter(|(_, is_seen)| !is_seen)
            .map(|(room_id, _)| room_id.clone())
            .collect();
        for pushed in &self.pushed_events {
            if matches!(pushed.shown, PushedShown::Invite | PushedShown::ReadElsewhere) {
                room_ids.retain(|room_id| *room_id != pushed.room_id);
            }
            if matches!(pushed.shown, PushedShown::Invite) { room_ids.push(pushed.room_id.clone()) }
        }
        room_ids
    }

    pub(super) fn new_notification(&self, notification: Notification, pushed_events: Vec<PushedEvent>, has_sound: bool) -> NewNotification {
        NewNotification { notification: Box::new(notification), user_id: self.user_id.clone(), pushed_events, has_sound }
    }

    /// Returns what the app badge counts now. A room counts while one of its notifications shows. Without one, a room that
    /// only an earlier push showed doesn't count, since the user may have marked it as read from there.
    pub(super) fn get_badge(&self) -> PushedBadge {
        let mut badge = PushedBadge::new(&self.saved, &self.pushed_events);
        badge.rooms.retain(|room_id| self.saved.badge_rooms.contains(room_id));
        badge.rooms.extend(self.get_shown_timelines().iter().map(|timeline| timeline.room_id().clone()));
        badge
    }

    /// Returns the timelines whose notifications show now.
    pub(super) fn get_shown_timelines(&self) -> Vec<TimelineKind> {
        self.active_ids.iter()
            .filter_map(|id| NotificationKey::from_notification_id(id))
            .filter(|key| key.user_id() == self.user_id)
            .filter_map(|key| key.timeline())
            .collect()
    }

    /// Returns the messages the timeline's notification shows now, oldest first: what the newest push showed there,
    /// or else what Robrix last showed there, or none if it isn't showing.
    pub(super) fn get_shown_messages(&self, timeline: &TimelineKind) -> Vec<SavedMessage> {
        let key = NotificationKey::for_timeline(&self.user_id, timeline);
        if !self.active_ids.contains(&key.to_notification_id()) { return Vec::new() }
        let messages = self.pushed_events.iter().rev()
            .filter_map(PushedEvent::get_timeline_messages)
            .find_map(|(pushed_timeline, messages)| (pushed_timeline == *timeline).then(|| messages.to_vec()))
            .or_else(|| self.saved.get_posted_messages().remove(timeline))
            .unwrap_or_default();
        // A room's notification from before threads had their own also showed its threads' messages, which go now.
        messages.into_iter()
            .filter(|message| message.thread_root_event_id.as_ref() == timeline.thread_root_event_id())
            .collect()
    }
}

/// Returns whether the user joined the room that replaced this one, or left that since, so Robrix hides this one.
pub(super) async fn has_joined_successor(client: &Client, room: &Room) -> bool {
    match room.successor_room() {
        Some(successor) => has_joined(client, &successor.room_id).await,
        None => false,
    }
}

/// Returns whether the user joined this room, even if they left it since.
///
/// The client may not have loaded it, so this goes by what Robrix saved.
async fn has_joined(client: &Client, room_id: &RoomId) -> bool {
    client.state_store().get_room_infos(&RoomLoadSettings::One(room_id.to_owned())).await
        .is_ok_and(|rooms| rooms.iter().any(|room| matches!(room.state(), RoomState::Joined | RoomState::Left | RoomState::Banned)))
}

/// Builds the client that gets pushed events, along with the room keys that came for them in the meantime.
pub(super) async fn build_notification_client(client: &Client) -> anyhow::Result<NotificationClient> {
    let timeouts = NotificationClientTimeouts { sync_poll_timeout: PUSHED_EVENT_POLL_TIMEOUT, ..Default::default() };
    Ok(NotificationClient::new(client.clone(), NotificationProcessSetup::MultipleProcesses).await?.with_timeouts(timeouts))
}

/// Builds a client for the saved session of `user_id`, with only `room_id` loaded from what Robrix saved.
async fn build_client(user_id: &UserId, room_id: &RoomId) -> anyhow::Result<Client> {
    let FullSessionPersisted { client_session, user_session, oauth_client_id, sliding_sync_version, .. } =
        persistence::load_session(user_id).await.context("Couldn't load the session")?;
    let client = persistence::build_session_client(&client_session, sliding_sync_version, PROCESS_NAME, |builder| {
        // It fetches just one event, so it needs no event cache, and it leaves setting up encryption to Robrix.
        builder
            .with_event_cache(false)
            .with_encryption_settings(EncryptionSettings::default())
            .request_config(RequestConfig::new()
                .timeout(REQUEST_TIMEOUT)
                .retry_limit(2)
                .max_retry_time(REQUEST_TIMEOUT)
                .max_concurrent_requests(MAX_REQUESTS_AT_ONCE))
    }).await.context("Couldn't build the client")?;
    let auth_session = persistence::to_auth_session(user_session, oauth_client_id);
    client.restore_session_with(auth_session, RoomLoadSettings::One(room_id.to_owned())).await
        .context("Couldn't restore the session")?;
    // Fetching a notification shouldn't make the user look online.
    if let Err(e) = client.set_presence(PresenceState::Offline, None, false).await {
        warning!("Couldn't keep the notification's sync from changing the user's presence: {e}");
    }
    Ok(client)
}
