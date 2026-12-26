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
use matrix_sdk_base::read_receipts::ReadReceipts;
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
    missed::get_age,
    pipeline::{build_shown_message, get_notifying_event},
    pushed::{
        CaughtUp, PushMarker, PushedBadge, PushedEvent, PushedShown, ShowMarker, UnreadMessage, delete_pushed_event_files,
        get_active_notification_ids, get_counted_messages, get_shown_timelines, is_app_running, load_caught_up,
        load_pushed_events, save_caught_up, save_pushed_event,
    },
    read_elsewhere::{MAX_CHECKED_ROOMS_AT_ONCE, fetch_rooms_and_membership, has_left},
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
/// How long after we last checked that in every room the next push for a message does so again. It's no shorter
/// since many messages can come at once.
const READS_CHECK_INTERVAL: Duration = Duration::from_secs(60);
/// How long a push takes at most to get to a device that's awake and online.
const MAX_PUSH_DELAY: Duration = Duration::from_secs(10);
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
    /// When the gateway sent it, if it says so.
    sent_at: Option<MilliSecondsSinceUnixEpoch>,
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
    /// Where the extension can only show the push itself, the ones before the last just lose what was read.
    notifications: Vec<NewNotification>,
    /// What the app badge counts, if it changes.
    badge: Option<PushedBadge>,
    /// The part of that which the push doesn't show, since the extension can only show the push itself.
    unshown_events: Vec<(OwnedUserId, PushedEvent)>,
    /// How far the account has caught up with it, if we could check that.
    caught_up: Option<(OwnedUserId, CaughtUp)>,
    /// Whether it shows what was pushed instead.
    is_original: bool,
}

/// What a push shows if that takes too long or fails.
enum Fallback {
    /// What was pushed.
    Original,
    /// A placeholder, along with what the app badge counts, if we know that.
    Placeholder(Box<Notification>, Option<PushedBadge>),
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

    fn is_empty(&self) -> bool {
        self.messages.is_empty() && self.invites.is_empty()
    }

    /// Takes out what a single notification can show: the timeline with the newest message, or else the invites.
    fn take_newest(&mut self) -> News {
        match self.messages.pop() {
            Some(newest) => News { messages: vec![newest], ..News::default() },
            None => News { invites: mem::take(&mut self.invites), ..News::default() },
        }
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
        // If the user opened Robrix in the meantime, it sets the app badge, and shows what the device got no push for, itself.
        if is_app_running() {
            answer.notifications.drain(..answer.notifications.len().saturating_sub(1));
            answer.badge = None;
            answer.unshown_events.clear();
            answer.caught_up = None;
        }
        // This has to happen before they show, so Robrix knows about everything that does.
        for new in &answer.notifications {
            for pushed_event in &new.pushed_events {
                saved_files.push(save_pushed_event(&new.user_id, pushed_event).context("Couldn't save what it shows")?);
            }
        }
        for (user_id, unshown_event) in &answer.unshown_events {
            saved_files.push(save_pushed_event(user_id, unshown_event).context("Couldn't save what the app badge counts")?);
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
            pushed.set_badge(answer.badge.map(|badge| badge.get_count()));
            pushed.show_all(answer.notifications.iter().map(|new| &*new.notification))
        }
        Err(e) => {
            error!("Couldn't show a push the way Robrix would: {e:#}");
            delete_pushed_event_files(mem::take(&mut saved_files)).await;
            match fallback {
                Fallback::Original => return pushed.show_original(),
                Fallback::Placeholder(placeholder, badge) => {
                    pushed.set_badge(badge.filter(|_| !is_app_running()).map(|badge| badge.get_count()));
                    pushed.show(&placeholder)
                }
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
    let PushPayload { room_id, event_id, sent_at, robrix_account, robrix_is_requested_test } =
        serde_json::from_slice(pushed.payload()).context("Couldn't parse the push")?;
    let event = room_id.zip(event_id);
    let is_app_running = is_app_running();
    match &event {
        // Robrix's test push only has to say that it came. One that the user asked for is also the test notification
        // if Robrix can't show that itself right now.
        Some((room_id, event_id)) => {
            let is_shown = robrix_is_requested_test && !is_app_running;
            if record_test_push_arrival(room_id.as_str(), event_id.as_str(), is_shown) {
                return Ok(Answer { is_original: is_shown, ..Answer::default() });
            }
        }
        None => *fallback = Fallback::Nothing,
    }
    // While Robrix runs, it shows what it should itself, and its own sync says what was read.
    if is_app_running { return Ok(Answer::default()) }
    // Pushers that Robrix set before pushes said which account they're for are the most recent account's.
    let find_user_id = async || match &robrix_account {
        Some(key) => find_user_id_by_push_account_key(key).await,
        None => Ok(most_recent_user_id().await),
    };
    let mut user_id = find_user_id().await;
    if user_id.is_err() {
        // Until the user first unlocks an iPhone that was restarted, we can't read whose push it is.
        if let Some((room_id, _)) = &event {
            *fallback = Fallback::Placeholder(Box::new(build_placeholder_notification(None, room_id)), None);
        }
        // Only the first push waits for that, since the placeholder already shows for the others.
        let is_first = !get_active_notification_ids().await.contains(LOCKED_PLACEHOLDER_ID);
        while is_first && user_id.is_err() && received_at.elapsed() < UNLOCK_TIMEOUT {
            sleep(UNLOCK_CHECK_INTERVAL).await;
            user_id = find_user_id().await;
        }
    }
    // Without an account, it's a leftover push for one that logged out.
    let Some(user_id) = user_id.context("Couldn't tell which account it's for")? else { return Ok(Answer::default()) };
    let Some((room_id, event_id)) = event else {
        let context = PushContext::load(user_id, pushed.can_show_several(), !PushMarker::has_crashed()).await;
        let Some(mut context) = context else { return Ok(Answer::default()) };
        return context.get_answer_without_event(sent_at, received_at).await;
    };
    *fallback = Fallback::Placeholder(Box::new(build_placeholder_notification(Some(&user_id), &room_id)), None);
    // Where the extension can only show the push itself, the OS shows it as it came after a crash.
    let marker = pushed.can_show_several().then(|| PushMarker::new(pushed, &room_id, &event_id));
    let can_catch_up = marker.as_ref().is_none_or(|marker| !marker.has_crashed_before);
    let Some(mut context) = PushContext::load(user_id, pushed.can_show_several(), can_catch_up).await else {
        return Ok(Answer::default());
    };
    if let Fallback::Placeholder(_, badge) = fallback { *badge = Some(context.get_badge().with_room(&room_id)) }
    context.get_answer(room_id, event_id, sent_at, received_at).await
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
    /// When we last checked what the user read on another device in every room that the app badge counts.
    pub checked_reads_at: Option<MilliSecondsSinceUnixEpoch>,
    /// The ids of the notifications showing now, without Robrix's own unless we `can_show_several`.
    pub active_ids: FxHashSet<String>,
    /// Whether we can show more than the push itself, and see Robrix's own notifications.
    pub can_show_several: bool,
    /// Whether we also look for what the device got no push for, and check every room that the app badge counts:
    /// not if the extension crashed on an earlier push, which may have been due to that.
    pub can_catch_up: bool,
}

impl PushContext {
    /// Returns `None` if the account's notifications are off.
    async fn load(user_id: OwnedUserId, can_show_several: bool, can_catch_up: bool) -> Option<Self> {
        let prefs = load_saved_app_prefs(&user_id).await.map_or_else(NotificationPrefs::default, |prefs| NotificationPrefs::from(&prefs));
        if !prefs.is_enabled { return None }
        let saved = load_notifications_state(&user_id).await.unwrap_or_default();
        let caught_up = load_caught_up(&user_id).await;
        Some(Self {
            // Robrix's own sync says what was read too.
            checked_reads_at: caught_up.as_ref().and_then(|caught_up| caught_up.checked_reads_at).max(saved.last_sync_time),
            saved,
            pushed_events: load_pushed_events(&user_id).await.into_iter().filter_map(|(_, pushed)| pushed).collect(),
            caught_up,
            active_ids: get_active_notification_ids().await,
            user_id,
            prefs,
            can_show_several,
            can_catch_up,
        })
    }

    /// Returns what a push shows for its event.
    async fn get_answer(
        &mut self,
        room_id: OwnedRoomId,
        event_id: OwnedEventId,
        sent_at: Option<MilliSecondsSinceUnixEpoch>,
        received_at: Instant,
    ) -> anyhow::Result<Answer> {
        if self.is_handled(&room_id, &event_id) { return Ok(Answer::default()) }
        let client = build_client(&self.user_id, &room_id).await?;
        let notification_client = build_notification_client(&client).await?;
        let mut should_check_all = self.can_catch_up && self.may_have_missed_reads(sent_at);
        let mut room_ids = vec![room_id.clone()];
        if should_check_all {
            room_ids.extend(self.get_rooms_to_check().into_iter().filter(|other_room_id| *other_room_id != room_id));
            room_ids.truncate(MAX_CHECKED_ROOMS_AT_ONCE);
        }
        let (mut missed_events, mut fetched_rooms) = (None, None);
        let (pushed_news, checks_deadline) = {
            let pushed_news = pin!(self.get_pushed_news(&client, &notification_client, &room_id, &event_id));
            let checks = pin!(join(
                async { missed_events = self.find_missed_events(&client, Some(&event_id)).await },
                async {
                    fetched_rooms = fetch_rooms_and_membership(&client, room_ids).await
                        .inspect_err(|e| warning!("Couldn't check what was read on another device: {e:#}"))
                        .ok();
                },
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
        if let (Some(pushed_news), Some(fetched_rooms)) = (&mut pushed_news, &fetched_rooms) {
            // Whoever sent the message may have the wrong time, so this goes by when the homeserver got it.
            let received_at = missed_events.as_ref().map_or_else(MilliSecondsSinceUnixEpoch::now, |missed_events| missed_events.until);
            let remove_read_messages = self.remove_read_messages(&client, pushed_news, received_at, fetched_rooms);
            if timeout_at(checks_deadline, remove_read_messages).await.is_err() {
                warning!("Checking whether the user already read a pushed message took too long.");
            }
        }
        // If the device got every message so far, the new one shouldn't have to wait long for this.
        let has_missed_any = missed_events.as_ref().is_some_and(|missed_events| !missed_events.is_empty());
        let deadline = if has_missed_any { received_at + READ_ELSEWHERE_TIME_LIMIT } else { checks_deadline };
        should_check_all |= has_missed_any;
        let had_unread = !self.get_rooms_to_check().is_empty();
        let notifications = self.take_down_read_notifications(&client, fetched_rooms, should_check_all, deadline).await;
        let missed_news = match &missed_events {
            Some(missed_events) => {
                // Where we can't show it, the new message shouldn't have to wait long for it.
                let time_limit = if self.can_show_several { MISSED_NEWS_TIME_LIMIT } else { READ_ELSEWHERE_TIME_LIMIT };
                self.load_missed_news(&client, &notification_client, Some(&event_id), missed_events, received_at + time_limit).await
            }
            None => News::default(),
        };
        // If we couldn't get the push's own event, the next push still has to.
        let caught_up = missed_events
            .filter(|_| missed_news.is_caught_up && has_pushed_news)
            .map(|missed_events| (Some(event_id.clone()), missed_events.until));
        let pushed_news = pushed_news.unwrap_or_default();
        let mut answer = self.show_news(&client, notifications, missed_news, pushed_news, Some(&event_id), caught_up, had_unread).await;
        if !has_pushed_news {
            let placeholder = build_placeholder_notification(Some(&self.user_id), &room_id);
            answer.notifications.push(self.new_notification(placeholder, Vec::new(), true));
            // The app badge counts its room too, until we or Robrix can get the event.
            answer.badge = Some(answer.badge.unwrap_or_else(|| self.get_badge()).with_room(&room_id));
        }
        Ok(answer)
    }

    /// Returns what a push shows that only says that the number of rooms with unread messages changed,
    /// since the user read some on another device.
    async fn get_answer_without_event(
        &mut self,
        sent_at: Option<MilliSecondsSinceUnixEpoch>,
        received_at: Instant,
    ) -> anyhow::Result<Answer> {
        let had_unread = !self.get_rooms_to_check().is_empty();
        // If the device was offline, this may have taken the place of a push for a new message.
        // A placeholder stands for one that we couldn't get.
        let should_catch_up = self.has_placeholder() || is_late(sent_at);
        if !had_unread && !should_catch_up { return Ok(Answer::default()) }
        // This fetches every room it needs, so none of the ones that Robrix saved have to be loaded.
        let client = build_client(&self.user_id, room_id!("!none")).await?;
        let deadline = received_at + READ_ELSEWHERE_TIME_LIMIT;
        let notifications = self.take_down_read_notifications(&client, None, true, deadline).await;
        let missed_events = if should_catch_up { self.find_missed_events(&client, None).await } else { None };
        let mut missed_news = News::default();
        if let Some(missed_events) = &missed_events {
            let notification_client = build_notification_client(&client).await?;
            let deadline = received_at + MISSED_NEWS_TIME_LIMIT;
            missed_news = self.load_missed_news(&client, &notification_client, None, missed_events, deadline).await;
        }
        let caught_up = missed_events.filter(|_| missed_news.is_caught_up).map(|missed_events| (None, missed_events.until));
        Ok(self.show_news(&client, notifications, missed_news, News::default(), None, caught_up, had_unread).await)
    }

    /// Returns what a push shows for the news that we got, along with these `notifications`, which lost what the user
    /// already read on another device.
    ///
    /// If it includes everything up to an event, `caught_up` has that event, if we know it, and when the homeserver got it.
    #[allow(clippy::too_many_arguments)]
    async fn show_news(
        &mut self,
        client: &Client,
        mut notifications: Vec<NewNotification>,
        mut missed_news: News,
        pushed_news: News,
        pushed_event_id: Option<&EventId>,
        caught_up: Option<(Option<OwnedEventId>, MilliSecondsSinceUnixEpoch)>,
        had_unread: bool,
    ) -> Answer {
        let mut unshown_events = Vec::new();
        if !self.can_show_several {
            // The push only shows the newest of it.
            let shown_news = if pushed_news.is_empty() { missed_news.take_newest() } else { News::default() };
            unshown_events = self.get_unshown_events(missed_news).await;
            missed_news = shown_news;
        }
        missed_news.append(pushed_news);
        let new_notifications = self.build_notifications(client, missed_news, pushed_event_id).await;
        self.pushed_events.extend(unshown_events.iter().cloned());
        let mut badge = self.get_badge();
        for pushed in new_notifications.iter().flat_map(|new| &new.pushed_events) {
            let counted = if matches!(pushed.shown, PushedShown::Invite) { &mut badge.invites } else { &mut badge.rooms };
            counted.insert(pushed.room_id.clone());
        }
        notifications.extend(new_notifications);
        if caught_up.is_some() {
            // They stood for something that we have now.
            let ids: Vec<String> = self.get_active_placeholder_ids().map(ToOwned::to_owned).collect();
            ids.iter().for_each(|id| self.take_down(id));
        }
        let caught_up = caught_up.map(|(event_id, received_at)| CaughtUp { event_id, received_at, checked_reads_at: self.checked_reads_at });
        Answer {
            notifications,
            // Without anything unread, macOS also removes all of Robrix's notifications, so this only says so once.
            badge: Some(badge).filter(|badge| badge.get_count() > 0 || had_unread),
            unshown_events: unshown_events.into_iter().map(|unshown_event| (self.user_id.clone(), unshown_event)).collect(),
            caught_up: caught_up.map(|caught_up| (self.user_id.clone(), caught_up)),
            is_original: false,
        }
    }

    /// Returns what the app badge counts of the news that we can't show.
    async fn get_unshown_events(&self, news: News) -> Vec<PushedEvent> {
        let mut unshown_events = Vec::new();
        for new in news.messages {
            let messages: Vec<UnreadMessage> = new.messages.iter()
                .map(|(message, _)| UnreadMessage::from(message))
                .filter(UnreadMessage::counts_without_notification)
                .collect();
            let Some(newest) = messages.last() else { continue };
            unshown_events.push(PushedEvent {
                room_id: new.timeline.room_id().clone(),
                event_id: Some(newest.event_id.clone()),
                shown: PushedShown::Missed { messages },
            });
        }
        let counted_invites = self.get_badge().invites;
        for invite in news.invites {
            let room_id = invite.room.room_id();
            // Someone the user ignores may have sent it.
            if counted_invites.contains(room_id) || get_invite_details(&invite.room).await.is_none() { continue }
            unshown_events.push(PushedEvent { room_id: room_id.to_owned(), event_id: invite.event_id, shown: PushedShown::MissedInvite });
        }
        unshown_events
    }

    /// Returns whether the user may have read something on another device without this one getting a push for it,
    /// since it may have been asleep or offline until it got the push that was sent at `sent_at`.
    fn may_have_missed_reads(&self, sent_at: Option<MilliSecondsSinceUnixEpoch>) -> bool {
        self.checked_reads_at.is_none_or(|checked_at| {
            get_age(checked_at) > READS_CHECK_INTERVAL || (is_late(sent_at) && Some(checked_at) < sent_at)
        })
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
    fn is_handled(&self, room_id: &RoomId, event_id: &EventId) -> bool {
        self.saved.handled_events.get(room_id).is_some_and(|events| events.iter().any(|handled| handled.event_id == event_id))
            || self.pushed_events.iter().any(|pushed| pushed.has_shown(event_id))
    }

    /// Returns whether Robrix or an earlier push already took care of the event, even if it couldn't show it.
    pub(super) fn is_old_news(&self, room_id: &RoomId, event_id: &EventId) -> bool {
        self.is_handled(room_id, event_id) || self.pushed_events.iter().any(|pushed| pushed.has_missed(event_id))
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
        pushed_event_id: Option<&EventId>,
    ) -> Vec<NewNotification> {
        let is_invite_pushed = news.invites.last().is_some_and(|invite| invite.event_id.is_some() && invite.event_id.as_deref() == pushed_event_id);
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
        pushed_event_id: Option<&EventId>,
        has_sound: bool,
        render: RenderKind,
    ) -> Option<NewNotification> {
        let NewMessages { room, timeline, messages: new_messages } = new;
        let mut messages = self.get_messages_to_show_again(client, self.get_shown_messages(&timeline)).await;
        messages.extend(new_messages.into_iter().map(|(message, session_id)| (message, session_id, None)));
        // What the device got no push for can be older than what shows already, but the pushed event is always the newest.
        messages.sort_by_key(|(message, ..)| (Some(&*message.event_id) == pushed_event_id, message.timestamp));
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
        let shown_events = self.pushed_events.iter().filter(|pushed| !matches!(pushed.shown, PushedShown::MissedInvite));
        let known_invites = PushedBadge::new(&self.saved, shown_events).invites;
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
        let mut unseen_invites = self.get_unseen_invites();
        unseen_invites.retain(|room_id| !new_invites.iter().any(|new| new.room_id == *room_id));
        let num_unseen_invites = unseen_invites.len() + new_invites.len();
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
            let is_invite = matches!(pushed.shown, PushedShown::Invite | PushedShown::MissedInvite);
            if is_invite || matches!(pushed.shown, PushedShown::ReadElsewhere | PushedShown::InviteAccepted) {
                room_ids.retain(|room_id| *room_id != pushed.room_id);
            }
            if is_invite { room_ids.push(pushed.room_id.clone()) }
        }
        room_ids
    }

    pub(super) fn new_notification(&self, notification: Notification, pushed_events: Vec<PushedEvent>, has_sound: bool) -> NewNotification {
        NewNotification { notification: Box::new(notification), user_id: self.user_id.clone(), pushed_events, has_sound }
    }

    /// Returns what the app badge counts now, including the rooms whose notifications show.
    pub(super) fn get_badge(&self) -> PushedBadge {
        let mut badge = PushedBadge::new(&self.saved, &self.pushed_events);
        badge.rooms.extend(self.get_shown_timelines().iter().map(|timeline| timeline.room_id().clone()));
        badge
    }

    /// Returns the messages that make the app badge count the room, newest first, going by the `read_receipts` that Robrix saved
    /// for it, or `None` if Robrix counted it for a reason that we don't know.
    pub(super) fn get_counted_messages(&self, room_id: &RoomId, read_receipts: Option<&ReadReceipts>) -> Option<Vec<UnreadMessage>> {
        // Where we can't see whether Robrix's own notifications still show, we count what they showed until it's read.
        get_counted_messages(&self.saved, &self.pushed_events, read_receipts, room_id, !self.can_show_several)
    }

    /// Returns the timelines whose notifications show now.
    pub(super) fn get_shown_timelines(&self) -> Vec<TimelineKind> {
        get_shown_timelines(&self.active_ids, &self.user_id)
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

/// Returns whether the device was likely asleep or offline when the gateway sent a push, so that this one
/// may have taken the place of others.
fn is_late(sent_at: Option<MilliSecondsSinceUnixEpoch>) -> bool {
    sent_at.is_some_and(|sent_at| get_age(sent_at) > MAX_PUSH_DELAY)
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
