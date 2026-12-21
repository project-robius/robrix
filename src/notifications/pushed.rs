//! What the notification service extension shows while Robrix isn't active, which Robrix takes over once it is.
//!
//! The extension saves a file for each push it shows, and Robrix imports those files at startup, whenever it comes back,
//! and before it handles anything the user did to a notification, then deletes them once it saved what they brought.
//! While Robrix can show new messages itself, it holds a lock on a marker file, so the extension leaves pushes to it.

use std::{
    fs::{File, TryLockError},
    io::{self, ErrorKind, Read, Seek, Write},
    path::PathBuf,
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use makepad_widgets::{error, warning};
use robius_notifications::MAX_CONVERSATION_MESSAGES;
use ruma::{OwnedEventId, OwnedRoomId, UserId};
use rustc_hash::{FxHashMap, FxHashSet};
use serde::{Deserialize, Serialize};
use tokio::sync::oneshot;
use uuid::Uuid;
use crate::{
    app_data_dir, is_app_data_shared,
    persistence::{
        SavedMessage, SavedMessageContent, SavedNotificationsState, load_notifications_state, persistent_state_dir,
        write_file_atomically_blocking,
    },
    sliding_sync::{TimelineKind, is_listed_joined_room},
};
use super::{
    NotificationKey, ReadTargets,
    pipeline::{UndecryptedEvent, remove_undecrypted_event},
    render::ShownMessage,
    task::{NotificationKind, NotificationsTaskState, TimelineNotification},
};

const PUSHED_EVENTS_DIR_NAME: &str = "pushed_events";
const APP_MARKER_FILE_NAME: &str = "app_marker";
const MAX_MARKER_LOCK_TRIES: usize = 10;
const MARKER_LOCK_RETRY_DELAY: Duration = Duration::from_millis(5);
/// How long we wait for the OS to say which notifications are showing.
const ACTIVE_IDS_TIMEOUT: Duration = Duration::from_secs(2);

/// What the notification service extension showed for one pushed event.
#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct PushedEvent {
    pub room_id: OwnedRoomId,
    pub event_id: OwnedEventId,
    pub shown: PushedShown,
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) enum PushedShown {
    /// The notification of the pushed event's timeline, with all the messages it shows, oldest first,
    /// the pushed event's being the newest.
    Room { messages: Vec<SavedMessage> },
    /// The invites notification, for the invite that the pushed event is.
    Invite,
}

impl PushedEvent {
    /// Returns the timeline whose notification it showed, along with the messages that notification shows,
    /// or `None` if it showed the invites notification.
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
            is_noisy: self.is_noisy,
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
            is_noisy: saved.is_noisy,
            is_new: false,
        };
        Some((message, content.session_id))
    }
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

/// Loads what the notification service extension showed that Robrix hasn't deleted yet, oldest first,
/// along with each file, which is `None` for a file that can't be read.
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
    let mut pushed_events = Vec::with_capacity(paths.len());
    for path in paths {
        let pushed = match tokio::fs::read(&path).await {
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
        pushed_events.push((path, pushed));
    }
    pushed_events
}

/// Deletes the files of pushed events whose state we saved.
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
/// the joined rooms with notifications, along with the pending invites.
pub(crate) struct PushedBadge {
    pub rooms: FxHashSet<OwnedRoomId>,
    pub invites: FxHashSet<OwnedRoomId>,
}

impl PushedBadge {
    pub(crate) fn new(saved: &SavedNotificationsState, pushed_events: &[PushedEvent]) -> Self {
        let mut badge = Self {
            rooms: saved.badge_rooms.clone(),
            invites: saved.invites.iter().map(|(room_id, _)| room_id.clone()).collect(),
        };
        for pushed in pushed_events {
            match pushed.shown {
                PushedShown::Room { .. } => badge.rooms.insert(pushed.room_id.clone()),
                PushedShown::Invite => badge.invites.insert(pushed.room_id.clone()),
            };
        }
        badge
    }

    pub(crate) fn get_count(&self) -> u32 {
        (self.rooms.len() + self.invites.len()) as u32
    }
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
    /// Its files go once we saved what they brought, and until then a later call takes them over again.
    pub(crate) async fn import_pushed_events(&mut self) {
        if !is_app_data_shared() { return }
        let pushed_events = load_pushed_events(&self.own_user_id).await;
        if pushed_events.is_empty() { return }
        // A timeline's newest file has all the messages its notification shows.
        let mut pushed_messages: FxHashMap<TimelineKind, Vec<SavedMessage>> = FxHashMap::default();
        for (_, pushed) in &pushed_events {
            let Some(pushed) = pushed else { continue };
            self.handled.mark_event_as_handled(&pushed.room_id, &pushed.event_id);
            match pushed.get_timeline_messages() {
                Some((timeline, messages)) => {
                    // What the extension showed before threads had notifications of their own can be from other threads too.
                    let messages = messages.iter()
                        .filter(|message| message.thread_root_event_id.as_ref() == timeline.thread_root_event_id())
                        .cloned()
                        .collect();
                    pushed_messages.insert(timeline, messages);
                }
                None => self.invites.add_pushed_invite(&pushed.room_id),
            }
        }
        for (timeline, messages) in pushed_messages {
            self.take_over_pushed_messages(&timeline, messages).await;
        }
        self.pushed_event_files.extend(pushed_events.into_iter().map(|(path, _)| path));
        // Even files that brought nothing new go with the next save.
        self.has_unsaved_posted_events = true;
    }

    /// Adds the messages the notification service extension showed in a timeline to what we show there.
    async fn take_over_pushed_messages(&mut self, timeline: &TimelineKind, pushed_messages: Vec<SavedMessage>) {
        let room_id = timeline.room_id();
        // They join what we last posted there, which is what we save and what a later run shows again.
        let posted_messages = self.posted_messages.entry(timeline.clone()).or_default();
        for pushed in &pushed_messages {
            if !posted_messages.iter().any(|posted| posted.event_id == pushed.event_id) {
                posted_messages.push(pushed.clone());
            }
        }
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
                Some(room) => self.restore_timeline_notification(room, timeline).await,
                None => false,
            };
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
        // The newest messages it showed come after ours.
        let mut num_added = 0;
        for pushed in pushed_messages {
            if state.messages.iter().any(|shown| shown.event_id == pushed.event_id) { continue }
            let Some((message, session_id)) = ShownMessage::from_saved(pushed) else { continue };
            if let Some(session_id) = session_id {
                let undecrypted = UndecryptedEvent { session_id, thread_root_event_id: message.thread_root_event_id.clone(), is_shown: true };
                self.undecrypted.entry(room_id.to_owned()).or_default().insert(message.event_id.clone(), undecrypted);
            }
            state.messages.push(message);
            num_added += 1;
        }
        state.needs_render |= num_added > 0 || lacks_ours || has_both_shown;
        if num_added == 0 { return }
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

/// What Robrix is doing, as its marker file tells the notification service extension.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AppActivity {
    /// The user is using Robrix, so the OS doesn't show pushes.
    Active,
    /// Robrix shows new messages itself, but the OS still shows pushes, like on a desktop while another app is in front.
    Running,
}

impl AppActivity {
    pub(crate) fn new(is_app_active: bool) -> Self {
        if is_app_active { Self::Active } else { Self::Running }
    }

    /// Returns what the marker file holds for it.
    fn to_marker(self) -> &'static [u8; 1] {
        match self {
            Self::Active => b"1",
            Self::Running => b"0",
        }
    }
}

/// Says what Robrix is doing, by holding a lock on a marker file until this is dropped.
/// The OS releases the lock if Robrix ends in any other way, like in a crash.
///
/// The notification service extension then leaves each push to Robrix, which shows what it should itself.
/// The OS may end an app that it suspends while it holds such a lock, so this must go before that.
pub(crate) struct AppMarker {
    file: File,
}

impl AppMarker {
    /// Returns a new marker, or `None` where no extension can see it.
    pub(crate) fn new(activity: AppActivity) -> Option<Self> {
        if !is_app_data_shared() { return None }
        match Self::lock() {
            Ok(marker) => {
                marker.set_activity(activity);
                Some(marker)
            }
            Err(e) => {
                error!("Failed to lock the marker that says what Robrix is doing: {e}");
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
        Ok(Self { file })
    }

    pub(crate) fn set_activity(&self, activity: AppActivity) {
        let mut file = &self.file;
        if let Err(e) = file.rewind().and_then(|()| file.write_all(activity.to_marker())) {
            warning!("Failed to write the marker that says what Robrix is doing: {e}");
        }
    }
}

/// Returns what Robrix is doing right now, going by its marker, or `None` if it can't show new messages itself.
pub(crate) fn get_marked_app_activity() -> Option<AppActivity> {
    let mut file = File::open(app_data_dir().join(APP_MARKER_FILE_NAME)).ok()?;
    if !matches!(file.try_lock_shared(), Err(TryLockError::WouldBlock)) { return None }
    let mut marker = Vec::new();
    file.read_to_end(&mut marker).ok()?;
    Some(AppActivity::new(marker == AppActivity::Active.to_marker()))
}
