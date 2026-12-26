//! What the notification service extension shows while Robrix isn't active, which Robrix takes over once it is.
//!
//! The extension saves a file for each push it shows, and Robrix imports those files at startup, whenever it comes back,
//! and before it handles anything the user did to a notification, then deletes them once it saved what they brought.
//! While Robrix can show new messages itself, it holds a lock on a marker file, so the extension leaves pushes to it.
//! If Robrix starts while the extension is showing something, it waits until that shows before it takes it over.

use std::{
    fs::{File, TryLockError},
    io::{self, ErrorKind},
    mem,
    path::{Path, PathBuf},
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use makepad_widgets::{error, warning};
use matrix_sdk_base::read_receipts::ReadReceipts;
use robius_notifications::{MAX_CONVERSATION_MESSAGES, PushedNotification};
use ruma::{EventId, MilliSecondsSinceUnixEpoch, OwnedEventId, OwnedRoomId, RoomId, UserId};
use rustc_hash::{FxHashMap, FxHashSet};
use serde::{Deserialize, Serialize};
use tokio::{sync::oneshot, time::{Instant, sleep}};
use uuid::Uuid;
use crate::{
    app_data_dir, is_app_data_shared,
    persistence::{
        HandledEvent, SavedMessage, SavedMessageContent, SavedNotificationsState, load_notifications_state,
        persistent_state_dir, write_file_atomically_blocking,
    },
    sliding_sync::{TimelineKind, is_listed_joined_room},
};
use super::{
    NotificationKey, ReadTargets,
    pipeline::{UndecryptedEvent, remove_undecrypted_event},
    render::{ShownMessage, build_placeholder_notification},
    task::{NotificationKind, NotificationsTaskState, TimelineNotification},
};

const PUSHED_EVENTS_DIR_NAME: &str = "pushed_events";
const CAUGHT_UP_FILE_NAME: &str = "caught_up";
const APP_MARKER_FILE_NAME: &str = "app_marker";
const PUSH_MARKER_FILE_NAME: &str = "push_marker";
const SHOW_MARKER_FILE_NAME: &str = "show_marker";
const MAX_MARKER_LOCK_TRIES: usize = 10;
const MARKER_LOCK_RETRY_DELAY: Duration = Duration::from_millis(5);
/// How long after a push came its placeholder shows if the extension crashed on it, which is past the 30 seconds or so
/// that the OS gives it.
const CRASH_PLACEHOLDER_DELAY: Duration = Duration::from_secs(35);
/// How long the notification service extension can take to show a push along with what the device got no push for.
const MAX_SHOW_TIME: Duration = Duration::from_secs(15);
const SHOW_CHECK_INTERVAL: Duration = Duration::from_millis(100);
/// How long we wait for the OS to say which notifications are showing.
const ACTIVE_IDS_TIMEOUT: Duration = Duration::from_secs(2);

/// What the notification service extension showed for one pushed event, or for one that the device got no push for.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct PushedEvent {
    pub room_id: OwnedRoomId,
    /// The event, unless it's an invite that the homeserver no longer lists.
    pub event_id: Option<OwnedEventId>,
    pub shown: PushedShown,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) enum PushedShown {
    /// The notification of the event's timeline, with all the messages it shows, oldest first,
    /// the event's being the newest.
    Room { messages: Vec<SavedMessage> },
    /// The invites notification, for the invite that the event is.
    Invite,
    /// Nothing: the user read everything in the room on another device, or left it or declined its invite there,
    /// so the app badge no longer counts what came before this, and no notification shows it.
    ReadElsewhere,
    /// Nothing: the user accepted the room's invite on another device, but still has something unread there.
    InviteAccepted,
    /// Nothing: these messages, oldest first, came without a push, and the extension can only show the push itself.
    /// The app badge counts them, but Robrix still has to show them.
    Missed { messages: Vec<UnreadMessage> },
    /// Nothing: like `Missed`, but for an invite.
    MissedInvite,
}

/// A message that makes the app badge count its room until the user reads it.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct UnreadMessage {
    pub event_id: OwnedEventId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_root_event_id: Option<OwnedEventId>,
    #[serde(default)]
    pub is_mention: bool,
}

impl From<&SavedMessage> for UnreadMessage {
    fn from(message: &SavedMessage) -> Self {
        Self {
            event_id: message.event_id.clone(),
            thread_root_event_id: message.thread_root_event_id.clone(),
            is_mention: message.is_mention,
        }
    }
}

impl From<&ShownMessage> for UnreadMessage {
    fn from(message: &ShownMessage) -> Self {
        Self {
            event_id: message.event_id.clone(),
            thread_root_event_id: message.thread_root_event_id.clone(),
            is_mention: message.is_mention,
        }
    }
}

impl UnreadMessage {
    /// Returns whether the app badge counts it even after its notification is gone.
    /// Of the messages in threads, that's only the ones that mention the user.
    pub(crate) fn counts_without_notification(&self) -> bool {
        self.is_mention || self.thread_root_event_id.is_none()
    }
}

impl PushedEvent {
    /// Returns what we save once the app badge no longer counts a room or its invite, for the reason in `shown`.
    pub(crate) fn new_uncounted(room_id: &RoomId, shown: PushedShown) -> Self {
        Self { room_id: room_id.to_owned(), event_id: None, shown }
    }

    /// Returns whether it showed the given event, on its own or among a notification's messages.
    pub(crate) fn has_shown(&self, event_id: &EventId) -> bool {
        match &self.shown {
            PushedShown::Room { messages } => {
                self.event_id.as_deref() == Some(event_id) || messages.iter().any(|message| message.event_id == event_id)
            }
            PushedShown::Invite => self.event_id.as_deref() == Some(event_id),
            _ => false,
        }
    }

    /// Returns whether it's about the given event, but didn't show it, since the extension could only show the push itself.
    pub(crate) fn has_missed(&self, event_id: &EventId) -> bool {
        match &self.shown {
            PushedShown::Missed { messages } => messages.iter().any(|message| message.event_id == event_id),
            PushedShown::MissedInvite => self.event_id.as_deref() == Some(event_id),
            _ => false,
        }
    }

    /// Returns the messages that make the app badge count its room, even after its notification is gone, oldest first.
    pub(crate) fn get_counted_messages(&self) -> Vec<UnreadMessage> {
        let messages: Vec<UnreadMessage> = match &self.shown {
            PushedShown::Room { messages } => messages.iter().map(UnreadMessage::from).collect(),
            PushedShown::Missed { messages } => messages.clone(),
            _ => Vec::new(),
        };
        messages.into_iter().filter(UnreadMessage::counts_without_notification).collect()
    }

    /// Returns the timeline whose notification it showed, along with the messages that notification shows,
    /// or `None` if it showed something else.
    pub(crate) fn get_timeline_messages(&self) -> Option<(TimelineKind, &[SavedMessage])> {
        let PushedShown::Room { messages } = &self.shown else { return None };
        let thread_root_event_id = messages.last().and_then(|newest| newest.thread_root_event_id.clone());
        Some((TimelineKind::new(self.room_id.clone(), thread_root_event_id), messages))
    }
}

impl ShownMessage {
    /// Returns what we save for this message, which its notification showed with `image_file`,
    /// along with its session while we can't decrypt it.
    ///
    /// What it says is only saved where the notification service extension can read it, which needs that.
    pub(crate) fn to_saved(&self, image_file: Option<String>, session_id: Option<String>) -> SavedMessage {
        SavedMessage {
            event_id: self.event_id.clone(),
            thread_root_event_id: self.thread_root_event_id.clone(),
            is_mention: self.is_mention,
            image_file,
            content: is_app_data_shared().then(|| SavedMessageContent {
                tap_event_id: self.tap_event_id.clone(),
                sender_id: self.sender_id.clone(),
                sender_name: self.sender_name.clone(),
                sender_avatar_uri: self.sender_avatar_uri.clone(),
                body: self.body.clone(),
                image: self.image.clone(),
                timestamp: self.timestamp,
                session_id,
            }),
        }
    }

    /// Returns the message that a saved one shows again, which doesn't alert, along with its session while we can't
    /// decrypt it, or `None` if what it said wasn't saved.
    pub(crate) fn from_saved(saved: SavedMessage) -> Option<(Self, Option<String>)> {
        let content = saved.content?;
        let message = Self {
            event_id: saved.event_id,
            thread_root_event_id: saved.thread_root_event_id,
            tap_event_id: content.tap_event_id,
            sender_id: content.sender_id,
            sender_name: content.sender_name,
            sender_avatar_uri: content.sender_avatar_uri,
            body: content.body,
            image: content.image,
            timestamp: content.timestamp,
            is_mention: saved.is_mention,
            has_sound: false,
            is_new: false,
        };
        Some((message, content.session_id))
    }
}

/// An event in one of our lists, which are oldest first.
pub(crate) trait SentEvent {
    fn event_id(&self) -> &EventId;
    /// When it was sent, if we know that.
    fn sent_at(&self) -> Option<MilliSecondsSinceUnixEpoch>;
}

impl SentEvent for HandledEvent {
    fn event_id(&self) -> &EventId { &self.event_id }
    fn sent_at(&self) -> Option<MilliSecondsSinceUnixEpoch> { self.sent_at }
}

impl SentEvent for SavedMessage {
    fn event_id(&self) -> &EventId { &self.event_id }
    fn sent_at(&self) -> Option<MilliSecondsSinceUnixEpoch> { self.content.as_ref().map(|content| content.timestamp) }
}

impl SentEvent for ShownMessage {
    fn event_id(&self) -> &EventId { &self.event_id }
    fn sent_at(&self) -> Option<MilliSecondsSinceUnixEpoch> { Some(self.timestamp) }
}

/// Adds the events that we don't have yet to ours, going by when they were sent, and returns whether there were any.
///
/// They stay in the order they came in, even if a homeserver's clock is wrong.
pub(crate) fn merge_by_time<T: SentEvent>(ours: &mut Vec<T>, events: impl IntoIterator<Item = T>) -> bool {
    let num_ours = ours.len();
    let mut min_index = 0;
    for event in events {
        let index = ours.iter().position(|our_event| our_event.event_id() == event.event_id()).unwrap_or_else(|| {
            let num_newer = event.sent_at().map_or(0, |sent_at| ours.iter().filter(|our_event| our_event.sent_at() > Some(sent_at)).count());
            let index = min_index.max(ours.len() - num_newer);
            ours.insert(index, event);
            index
        });
        min_index = min_index.max(index + 1);
    }
    ours.len() > num_ours
}

fn get_pushed_events_dir(user_id: &UserId) -> PathBuf {
    persistent_state_dir(user_id).join(PUSHED_EVENTS_DIR_NAME)
}

/// Saves what the notification service extension showed for a pushed event, for Robrix to take over,
/// and returns its file.
///
/// It blocks, so nothing can stop it between saving this and showing it.
pub(crate) fn save_pushed_event(user_id: &UserId, pushed: &PushedEvent) -> anyhow::Result<PathBuf> {
    // The names sort in the order they were saved.
    let millis = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis();
    let path = get_pushed_events_dir(user_id).join(format!("{millis:020}-{}.json", Uuid::new_v4()));
    // It's synced to disk, since the OS can end the extension right after it shows a notification.
    write_file_atomically_blocking(&path, &serde_json::to_vec(pushed)?, true)?;
    Ok(path)
}

/// Returns when [`save_pushed_event`] saved this file.
fn get_saved_at(path: &Path) -> Option<MilliSecondsSinceUnixEpoch> {
    let millis: u64 = path.file_name()?.to_str()?.split('-').next()?.parse().ok()?;
    Some(MilliSecondsSinceUnixEpoch(millis.try_into().ok()?))
}

/// Loads what the notification service extension showed that Robrix hasn't deleted yet, oldest first,
/// along with each file, which is `None` for a file that can't be read.
///
/// This deletes the files that a newer one replaced, so about one for each notification stays,
/// however many pushes came since Robrix last ran.
pub(crate) async fn load_pushed_events(user_id: &UserId) -> Vec<(PathBuf, Option<PushedEvent>)> {
    let dir = get_pushed_events_dir(user_id);
    let mut entries = match tokio::fs::read_dir(&dir).await {
        Ok(entries) => entries,
        Err(e) if e.kind() == ErrorKind::NotFound => return Vec::new(),
        Err(e) => {
            error!("Failed to read the pushed events in {}: {e}", dir.display());
            return Vec::new();
        }
    };
    let mut paths = Vec::new();
    while let Ok(Some(entry)) = entries.next_entry().await {
        let path = entry.path();
        // Files still being written end in `.tmp`.
        if path.extension().is_some_and(|extension| extension == "json") {
            paths.push(path);
        }
    }
    paths.sort();
    let mut pushed_events: Vec<(PathBuf, Option<PushedEvent>)> = Vec::new();
    let mut replaced_files = Vec::new();
    // The newest come first, so what they replaced takes up no memory.
    for path in paths.into_iter().rev() {
        let pushed: Option<PushedEvent> = match tokio::fs::read(&path).await {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .inspect_err(|e| error!("Failed to parse the pushed event in {}: {e}", path.display()))
                .ok(),
            // Robrix in another process may have just taken it over.
            Err(e) if e.kind() == ErrorKind::NotFound => continue,
            Err(e) => {
                error!("Failed to read the pushed event in {}: {e}", path.display());
                None
            }
        };
        let is_replaced = pushed.as_ref().is_some_and(|pushed| {
            let mut newer_events = pushed_events.iter().filter_map(|(_, newer)| newer.as_ref());
            match &pushed.shown {
                // A timeline's newer file also has the older messages if its notification still showed them then.
                PushedShown::Room { .. } | PushedShown::Invite => {
                    pushed.event_id.as_ref().is_some_and(|event_id| newer_events.any(|newer| newer.has_shown(event_id)))
                }
                PushedShown::ReadElsewhere | PushedShown::InviteAccepted | PushedShown::Missed { .. } | PushedShown::MissedInvite => {
                    newer_events.any(|newer| matches!(newer.shown, PushedShown::ReadElsewhere) && newer.room_id == pushed.room_id)
                }
            }
        });
        if is_replaced {
            replaced_files.push(path);
        } else {
            pushed_events.push((path, pushed));
        }
    }
    delete_pushed_event_files(replaced_files).await;
    pushed_events.reverse();
    pushed_events
}

/// How far the notification service extension got everything that the device got no push for.
#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct CaughtUp {
    /// The event that the push was about, unless it only said that the user read something on another device.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event_id: Option<OwnedEventId>,
    /// When the homeserver got that event, or the last one before the push.
    pub received_at: MilliSecondsSinceUnixEpoch,
    /// When we last checked what the user read on another device in every room that the app badge counts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked_reads_at: Option<MilliSecondsSinceUnixEpoch>,
}

/// Remembers how far the notification service extension caught up, also after Robrix ran, and returns the file.
pub(crate) fn save_caught_up(user_id: &UserId, caught_up: &CaughtUp) -> anyhow::Result<PathBuf> {
    let path = get_pushed_events_dir(user_id).join(CAUGHT_UP_FILE_NAME);
    // It isn't synced to disk, since the next push just looks further back without it.
    write_file_atomically_blocking(&path, &serde_json::to_vec(caught_up)?, false)?;
    Ok(path)
}

/// Returns how far the notification service extension caught up, if it ever did since the login.
pub(crate) async fn load_caught_up(user_id: &UserId) -> Option<CaughtUp> {
    let bytes = tokio::fs::read(get_pushed_events_dir(user_id).join(CAUGHT_UP_FILE_NAME)).await.ok()?;
    serde_json::from_slice(&bytes).inspect_err(|e| error!("Failed to parse how far we caught up: {e}")).ok()
}

/// Deletes files of pushed events that we no longer need.
pub(crate) async fn delete_pushed_event_files(paths: Vec<PathBuf>) {
    for path in paths {
        if let Err(e) = tokio::fs::remove_file(&path).await && e.kind() != ErrorKind::NotFound {
            error!("Failed to delete the pushed event in {}: {e}", path.display());
        }
    }
}

/// Returns the read targets of the newest message that the timeline's notification showed, going by what the
/// notification service extension showed there since Robrix saved what it showed, for when no Robrix task runs.
pub(crate) async fn load_posted_read_targets(user_id: &UserId, timeline: &TimelineKind) -> Option<ReadTargets> {
    let pushed_events = load_pushed_events(user_id).await;
    let pushed_read_targets = pushed_events.iter().rev()
        .filter_map(|(_, pushed)| pushed.as_ref()?.get_timeline_messages())
        .find_map(|(pushed_timeline, messages)| (pushed_timeline == *timeline).then(|| messages.last()).flatten())
        .map(|newest| ReadTargets::for_message(newest.thread_root_event_id.as_deref(), &newest.event_id));
    match pushed_read_targets {
        Some(read_targets) => Some(read_targets),
        None => load_notifications_state(user_id).await?.get_posted_events().remove(timeline),
    }
}

/// What the app badge counts, going by what Robrix saved and what the notification service extension showed since:
/// the joined rooms with messages that notified the user and are still unread, along with the pending invites.
///
/// A room also counts while one of its notifications shows, which this doesn't include.
pub(crate) struct PushedBadge {
    pub rooms: FxHashSet<OwnedRoomId>,
    pub invites: FxHashSet<OwnedRoomId>,
}

impl PushedBadge {
    pub(crate) fn new<'a>(saved: &SavedNotificationsState, pushed_events: impl IntoIterator<Item = &'a PushedEvent>) -> Self {
        let mut badge = Self {
            rooms: saved.badge_rooms.clone(),
            invites: saved.invites.iter().map(|(room_id, _)| room_id.clone()).collect(),
        };
        pushed_events.into_iter().for_each(|pushed| badge.add(pushed));
        badge
    }

    fn add(&mut self, pushed: &PushedEvent) {
        match &pushed.shown {
            PushedShown::Room { .. } | PushedShown::Missed { .. } => {
                if !pushed.get_counted_messages().is_empty() { self.rooms.insert(pushed.room_id.clone()); }
            }
            PushedShown::Invite | PushedShown::MissedInvite => { self.invites.insert(pushed.room_id.clone()); }
            PushedShown::ReadElsewhere => {
                self.rooms.remove(&pushed.room_id);
                self.invites.remove(&pushed.room_id);
            }
            PushedShown::InviteAccepted => { self.invites.remove(&pushed.room_id); }
        }
    }

    /// Also counts the given room.
    pub(crate) fn with_room(mut self, room_id: &RoomId) -> Self {
        self.rooms.insert(room_id.to_owned());
        self
    }

    pub(crate) fn get_count(&self) -> u32 {
        (self.rooms.len() + self.invites.len()) as u32
    }
}

/// Returns the messages that make the app badge count this joined room, newest first, going by what Robrix saved and what
/// the notification service extension showed since, or `None` if Robrix counted it for a reason that we don't know.
///
/// The `read_receipts` are the ones that Robrix saved for the room. Of the messages that Robrix's own notifications showed,
/// some only count while those show. This includes these too if `includes_posted`.
pub(crate) fn get_counted_messages(
    saved: &SavedNotificationsState,
    pushed_events: &[PushedEvent],
    read_receipts: Option<&ReadReceipts>,
    room_id: &RoomId,
    includes_posted: bool,
) -> Option<Vec<UnreadMessage>> {
    let mut counted: Vec<UnreadMessage> = Vec::new();
    let mut add = |message: UnreadMessage| {
        if !counted.iter().any(|other| other.event_id == message.event_id) { counted.push(message) }
    };
    for pushed in pushed_events.iter().rev().filter(|pushed| pushed.room_id == *room_id) {
        // The user read everything before this.
        if matches!(pushed.shown, PushedShown::ReadElsewhere) { return Some(counted) }
        pushed.get_counted_messages().into_iter().rev().for_each(&mut add);
    }
    if !saved.badge_rooms.contains(room_id) { return Some(counted) }
    let posted_messages = saved.posted_messages.get(room_id).filter(|messages| !messages.is_empty());
    let mut is_known = posted_messages.is_some();
    if let Some(ReadReceipts { notifying_messages, mentions, thread_mentions, .. }) = read_receipts {
        is_known |= !notifying_messages.is_empty() || !mentions.is_empty() || !thread_mentions.is_empty();
        for event_id in notifying_messages.iter().chain(mentions) {
            add(UnreadMessage { event_id: event_id.clone(), thread_root_event_id: None, is_mention: mentions.contains(event_id) });
        }
        for mention in thread_mentions {
            add(UnreadMessage {
                event_id: mention.event_id.clone(),
                thread_root_event_id: Some(mention.thread_root.clone()),
                is_mention: true,
            });
        }
    }
    if includes_posted {
        posted_messages.into_iter().flatten().rev().map(UnreadMessage::from).for_each(&mut add);
    }
    is_known.then_some(counted)
}

/// Returns the ids of the notifications showing now, or none if the OS doesn't say.
pub(crate) async fn get_active_notification_ids() -> FxHashSet<String> {
    let (sender, receiver) = oneshot::channel();
    let result = robius_notifications::get_active_notification_ids(move |result| { let _ = sender.send(result); });
    if let Err(e) = result {
        warning!("Couldn't ask which notifications are showing: {e}");
        return FxHashSet::default();
    }
    match tokio::time::timeout(ACTIVE_IDS_TIMEOUT, receiver).await {
        Ok(Ok(Ok(ids))) => ids.into_iter().collect(),
        Ok(Ok(Err(e))) => {
            warning!("Couldn't get the notifications showing: {e}");
            FxHashSet::default()
        }
        Ok(Err(_)) | Err(_) => {
            warning!("The OS didn't say which notifications are showing in time.");
            FxHashSet::default()
        }
    }
}

/// Returns the timelines whose notifications these ids of notifications are for, for the given account.
pub(crate) fn get_shown_timelines(active_ids: &FxHashSet<String>, user_id: &UserId) -> Vec<TimelineKind> {
    active_ids.iter()
        .filter_map(|id| NotificationKey::from_notification_id(id))
        .filter(|key| key.user_id() == user_id)
        .filter_map(|key| key.timeline())
        .collect()
}

/// Deletes every pushed event of the given account, like at logout.
pub(crate) async fn delete_pushed_events(user_id: &UserId) {
    let dir = get_pushed_events_dir(user_id);
    if let Err(e) = tokio::fs::remove_dir_all(&dir).await && e.kind() != ErrorKind::NotFound {
        error!("Failed to delete the pushed events in {}: {e}", dir.display());
    }
}

impl NotificationsTaskState {
    /// Takes over what the notification service extension showed since we last looked,
    /// so nothing it showed alerts again and our later posts keep showing it.
    ///
    /// Its files go once we saved what they brought.
    pub(crate) async fn import_pushed_events(&mut self) {
        if !is_app_data_shared() { return }
        let mut pushed_events = load_pushed_events(&self.own_user_id).await;
        // We leave out those that we already took over, since the user may have dismissed what they showed.
        let files = pushed_events.iter().map(|(path, _)| path.clone()).collect();
        let imported_files = mem::replace(&mut self.pushed_event_files, files);
        pushed_events.retain(|(path, _)| !imported_files.contains(path));
        if pushed_events.is_empty() { return }
        // A timeline's newest file has all the messages its notification shows.
        let mut pushed_messages: FxHashMap<TimelineKind, Vec<SavedMessage>> = FxHashMap::default();
        for (path, pushed) in &pushed_events {
            let Some(pushed) = pushed else { continue };
            let Some((timeline, messages)) = pushed.get_timeline_messages() else {
                match pushed.shown {
                    PushedShown::Invite => {
                        let invite = pushed.event_id.iter().map(|event_id| HandledEvent { event_id: event_id.clone(), sent_at: None, was_shown: true });
                        self.handled.mark_events_as_handled(&pushed.room_id, invite);
                        self.invites.add_pushed_invite(&pushed.room_id);
                    }
                    PushedShown::ReadElsewhere => {
                        pushed_messages.retain(|timeline, _| *timeline.room_id() != pushed.room_id);
                        // Our own sync brings what the user read, but not always which invites they answered.
                        self.invites.remove_invite(&pushed.room_id);
                        if get_saved_at(path) > self.handled.last_sync_time {
                            self.badge.remove_room(&pushed.room_id);
                        }
                    }
                    PushedShown::InviteAccepted => self.invites.remove_invite(&pushed.room_id),
                    // Nothing showed these, so they notify the user like any other new ones.
                    PushedShown::Missed { .. } | PushedShown::MissedInvite | PushedShown::Room { .. } => {}
                }
                continue;
            };
            self.add_gap_before_pushed_messages(&pushed.room_id);
            let shown_events = messages.iter()
                .map(|message| HandledEvent { event_id: message.event_id.clone(), sent_at: message.sent_at(), was_shown: true });
            self.handled.mark_events_as_handled(&pushed.room_id, shown_events);
            // What the extension showed before threads had notifications of their own can be from other threads too.
            let messages = messages.iter()
                .filter(|message| message.thread_root_event_id.as_ref() == timeline.thread_root_event_id())
                .cloned()
                .collect();
            pushed_messages.insert(timeline, messages);
        }
        for (timeline, messages) in pushed_messages {
            self.take_over_pushed_messages(&timeline, messages).await;
        }
        // Even files that brought nothing new go with the next save.
        self.has_unsaved_posted_events = true;
    }

    /// Adds the messages the notification service extension showed in a timeline to what we show there.
    async fn take_over_pushed_messages(&mut self, timeline: &TimelineKind, pushed_messages: Vec<SavedMessage>) {
        let room_id = timeline.room_id();
        // They join what we last posted there, which is what we save and what a later run shows again.
        let posted_messages = self.posted_messages.entry(timeline.clone()).or_default();
        merge_by_time(posted_messages, pushed_messages.iter().cloned());
        let num_dropped = posted_messages.len().saturating_sub(MAX_CONVERSATION_MESSAGES);
        posted_messages.drain(..num_dropped);
        if let Some(newest) = posted_messages.last() {
            let read_targets = ReadTargets::for_message(newest.thread_root_event_id.as_deref(), &newest.event_id);
            self.posted_events.insert(timeline.clone(), read_targets);
        }

        let key = NotificationKey::for_timeline(&self.own_user_id, timeline);
        let Some(state) = self.timelines.get_mut(timeline) else {
            // Until the initial sync, it waits to be taken over with whatever else an earlier run left showing,
            // which we may have asked about before the extension showed it.
            if !self.has_reconciled_surviving_notifications() {
                let id = key.to_notification_id();
                if let Some(surviving_ids) = &mut self.surviving_ids && !surviving_ids.contains(&id) {
                    surviving_ids.push(id);
                }
                return;
            }
            let room = self.client.get_room(room_id).filter(is_listed_joined_room);
            let is_restored = match &room {
                Some(room) => self.restore_timeline_notification(room, timeline, None).await,
                None => false,
            };
            if let Some(state) = self.timelines.get_mut(timeline) {
                state.needs_render_after_sync |= mem::take(&mut state.needs_render);
            }
            // We can't show its messages again, so it stays as it is until it's read.
            if !is_restored && room.is_some() {
                self.timelines.insert(timeline.clone(), TimelineNotification::new(NotificationKind::Legacy));
                self.update_thread_watchers(room_id);
            } else if !is_restored {
                self.cancel_notification(&key);
                self.posted_messages.remove(timeline);
                self.posted_events.remove(timeline);
            }
            self.update_badge_for_room(room_id);
            return;
        };
        // What the extension showed may lack some of ours, like ones we showed while it ran,
        // and showing it took those down, so a quiet post brings them back.
        let lacks_ours = state.messages.iter().any(|shown| !pushed_messages.iter().any(|pushed| pushed.event_id == shown.event_id));
        // If we showed its newest message at the same time, that one shows twice, and a quiet post leaves just one.
        let has_both_shown = pushed_messages.last().is_some_and(|pushed| state.messages.iter().any(|shown| shown.event_id == pushed.event_id));
        let mut messages = Vec::with_capacity(pushed_messages.len());
        for pushed in pushed_messages {
            let is_shown = state.messages.iter().any(|shown| shown.event_id == pushed.event_id);
            let Some((message, session_id)) = ShownMessage::from_saved(pushed) else { continue };
            if !is_shown && let Some(session_id) = session_id {
                let undecrypted = UndecryptedEvent { session_id, thread_root_event_id: message.thread_root_event_id.clone(), is_shown: true };
                self.undecrypted.entry(room_id.to_owned()).or_default().insert(message.event_id.clone(), undecrypted);
            }
            messages.push(message);
        }
        let has_added_any = merge_by_time(&mut state.messages, messages);
        state.needs_render |= has_both_shown;
        state.needs_render_after_sync |= has_added_any || lacks_ours;
        if !has_added_any { return }
        state.is_gone = false;
        state.posted_at = Instant::now();
        let num_dropped = state.messages.len().saturating_sub(MAX_CONVERSATION_MESSAGES);
        let dropped: Vec<OwnedEventId> = state.messages.drain(..num_dropped).map(|message| message.event_id).collect();
        // A replied or leftover notification gets the extension's messages, like it would get a new one.
        state.kind = NotificationKind::Live;
        for event_id in dropped {
            remove_undecrypted_event(&mut self.undecrypted, room_id, &event_id);
        }
        self.update_thread_watchers(room_id);
        self.update_badge_for_room(room_id);
    }
}

/// Says that Robrix shows new messages itself, by holding a lock on a marker file until this is dropped.
/// The OS releases the lock if Robrix ends in any other way, like in a crash.
///
/// The notification service extension then leaves each push to Robrix, which shows what it should itself.
/// The OS may end an app that it suspends while it holds such a lock, so this must go before that.
pub(crate) struct AppMarker {
    _file: File,
}

impl AppMarker {
    /// Returns a new marker, or `None` where no extension can see it.
    pub(crate) fn new() -> Option<Self> {
        if !is_app_data_shared() { return None }
        match Self::lock() {
            Ok(marker) => {
                // Robrix gets what the device got no push for itself now.
                PushMarker::delete_left_over();
                Some(marker)
            }
            Err(e) => {
                error!("Failed to lock the marker that says that Robrix is running: {e}");
                None
            }
        }
    }

    fn lock() -> io::Result<Self> {
        // Nothing else may have made it yet on the first start.
        std::fs::create_dir_all(app_data_dir())?;
        let file = File::options().read(true).write(true).create(true).truncate(false).open(app_data_dir().join(APP_MARKER_FILE_NAME))?;
        // An extension that checks the marker holds a lock on it for a moment.
        let mut num_tries = 0;
        while let Err(e) = file.try_lock() {
            num_tries += 1;
            if num_tries == MAX_MARKER_LOCK_TRIES { return Err(e.into()) }
            thread::sleep(MARKER_LOCK_RETRY_DELAY);
        }
        Ok(Self { _file: file })
    }
}

/// Returns whether Robrix shows new messages itself right now, going by its marker.
pub(crate) fn is_app_running() -> bool {
    File::open(app_data_dir().join(APP_MARKER_FILE_NAME))
        .is_ok_and(|file| matches!(file.try_lock_shared(), Err(TryLockError::WouldBlock)))
}

/// Says that the notification service extension is working on a push, by a file that's there until this is dropped.
///
/// If the extension crashes meanwhile, or the OS ends it for taking too much memory, the file stays, and the pushes
/// after that only show their own events until Robrix runs. Otherwise the same could happen to each of them.
/// An extension that may hide pushes shows nothing for the one it crashed on, so a placeholder shows a while later.
pub(crate) struct PushMarker {
    placeholder_id: String,
    /// Whether the extension crashed on an earlier push, and Robrix hasn't run since.
    pub has_crashed_before: bool,
}

impl PushMarker {
    pub(crate) fn new(pushed: &PushedNotification, room_id: &RoomId, event_id: &EventId) -> Self {
        let marker = Self { placeholder_id: format!("crash {event_id}"), has_crashed_before: Self::has_crashed() };
        if marker.has_crashed_before {
            warning!("The extension crashed on an earlier push, so this one only shows its own event.");
        } else if let Err(e) = std::fs::write(Self::get_path(), &marker.placeholder_id) {
            warning!("Failed to mark that we're working on a push: {e}");
        }
        if pushed.can_hide() {
            let result = build_placeholder_notification(None, room_id)
                .set_id(&marker.placeholder_id)
                .set_scheduled_time(SystemTime::now() + CRASH_PLACEHOLDER_DELAY)
                .show();
            if let Err(e) = result { warning!("Couldn't schedule the placeholder for a push: {e}") }
        }
        marker
    }

    /// Returns whether the extension crashed on an earlier push, and Robrix hasn't run since.
    pub(crate) fn has_crashed() -> bool {
        Self::get_path().exists()
    }

    /// Deletes the file that a crash left, along with that push's placeholder.
    fn delete_left_over() {
        if let Ok(placeholder_id) = std::fs::read_to_string(Self::get_path()) {
            drop(Self { placeholder_id, has_crashed_before: false });
        }
    }

    fn get_path() -> PathBuf {
        app_data_dir().join(PUSH_MARKER_FILE_NAME)
    }
}

impl Drop for PushMarker {
    fn drop(&mut self) {
        if let Err(e) = robius_notifications::cancel(&self.placeholder_id) {
            warning!("Couldn't take back the placeholder for a push: {e}");
        }
        if self.has_crashed_before || thread::panicking() { return }
        if let Err(e) = std::fs::remove_file(Self::get_path()) && e.kind() != ErrorKind::NotFound {
            warning!("Failed to delete the marker for working on a push: {e}");
        }
    }
}

/// Says that the notification service extension is showing what it saved, by a file that's there until this is dropped.
///
/// That can take seconds, and until then, the OS doesn't list all of it.
pub(crate) struct ShowMarker {
    path: PathBuf,
}

impl ShowMarker {
    pub(crate) fn new() -> Self {
        let path = Self::get_path();
        if let Err(e) = File::create(&path) {
            warning!("Failed to mark that we're showing a push: {e}");
        }
        Self { path }
    }

    fn get_path() -> PathBuf {
        app_data_dir().join(SHOW_MARKER_FILE_NAME)
    }

    /// Waits until the extension isn't showing anything. If the OS ended it meanwhile, an old file is still there.
    pub(crate) async fn wait_until_gone() {
        let path = Self::get_path();
        while tokio::fs::metadata(&path).await
            .and_then(|metadata| metadata.modified())
            .is_ok_and(|created_at| created_at.elapsed().is_ok_and(|age| age < MAX_SHOW_TIME))
        {
            sleep(SHOW_CHECK_INTERVAL).await;
        }
    }
}

impl Drop for ShowMarker {
    fn drop(&mut self) {
        if let Err(e) = std::fs::remove_file(&self.path) {
            warning!("Failed to mark that we've shown a push: {e}");
        }
    }
}
