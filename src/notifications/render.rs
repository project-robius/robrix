//! Turning a timeline's shown messages, or the pending invites, into a `Notification`.

use std::{mem, path::PathBuf, time::{Duration, SystemTime}};
use makepad_widgets::warning;
use matrix_sdk::{Room, RoomState, config::RequestConfig, serde_helpers::extract_thread_root};
use matrix_sdk_ui::timeline::default_event_filter;
use robius_notifications::{Action, Conversation, Message, MessageLayout, Notification, Person, SemanticAction, Sound, Urgency};
use ruma::{
    EventId, MilliSecondsSinceUnixEpoch, OwnedEventId, OwnedMxcUri, OwnedRoomId, OwnedUserId, RoomId, UserId,
    events::{
        AnySyncMessageLikeEvent, AnySyncStateEvent, AnySyncTimelineEvent, SyncMessageLikeEvent,
        room::message::{FormattedBody, MessageFormat, MessageType, sanitize::remove_plain_reply_fallback},
    },
};
use rustc_hash::FxHashMap;
use serde::{Deserialize, Serialize};
use tokio::time::Instant;
use crate::{
    is_app_data_shared, persistence::SavedMessage, room::RoomAvatar, settings::media_preview_config::get_room_media_rules,
    shared::avatar::AvatarKind, sliding_sync::TimelineKind, utils::{self, RoomNameId},
};
use super::{
    INVITES_CHANNEL, LOCKED_PLACEHOLDER_ID, MARK_AS_READ_ACTION_ID, MENTIONS_CHANNEL, MESSAGES_CHANNEL, META_EVENT_ID, META_READ_TARGETS, META_ROOM_ID, META_THREAD_ROOT_EVENT_ID,
    NotificationKey, NotificationPrefs, REPLY_ACTION_ID, ReadTargets,
    actions::get_quick_reply_power_levels, get_conversation_id, get_event_id_metadata,
    images::MessageImage,
    task::{CrateAnswer, NotificationsTaskState, RenderKind, TimelineNotification},
};

/// How long a timeline's notification waits for the avatars and images it needs that aren't saved yet.
const MEDIA_WAIT_TIMEOUT: Duration = Duration::from_secs(3);
/// How long the notification for the end of a poll can wait to learn which timeline the poll is in, if it's not cached.
const POLL_FETCH_TIMEOUT: Duration = Duration::from_secs(3);
/// How old a new message has to be for us to call it catching up, since we were probably closed or offline until now.
const CATCH_UP_AGE: Duration = Duration::from_secs(60);
/// The longest time between two timelines that we catch up on in one go: more than they can wait for avatars and images.
const CATCH_UP_GAP: Duration = Duration::from_secs(5);

/// A message a timeline's notification shows.
pub(crate) struct ShownMessage {
    pub event_id: OwnedEventId,
    pub thread_root_event_id: Option<OwnedEventId>,
    /// The event that a tap on it goes to, if its timeline shows one (see `get_tap_event_id`).
    pub tap_event_id: Option<OwnedEventId>,
    pub sender_id: OwnedUserId,
    pub sender_name: String,
    pub sender_avatar_uri: Option<OwnedMxcUri>,
    pub body: MessageBody,
    /// The image it carries, like an image message's photo or a sticker, which shows unless the prefs or the room's
    /// media rules hide it.
    pub image: Option<MessageImage>,
    /// When it was sent, capped at the time we got it.
    pub timestamp: MilliSecondsSinceUnixEpoch,
    pub is_mention: bool,
    /// Whether it makes a sound when its timeline's notification alerts for it.
    pub has_sound: bool,
    /// Whether the next post of its timeline's notification alerts for it.
    pub is_new: bool,
}

impl ShownMessage {
    /// Returns what Reply and Mark as read on it cover: its timeline, up to and including it.
    pub(crate) fn get_read_targets(&self) -> ReadTargets {
        ReadTargets::for_message(self.thread_root_event_id.as_deref(), &self.event_id)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum MessageBody {
    Text(String),
    Undecrypted,
    /// Not a message: its sender replaced the room with a new one.
    RoomUpgraded,
}

impl NotificationsTaskState {
    /// Returns whether we can post notifications: not until we know the user's prefs,
    /// nor while no UI is attached, unless we're handling a push.
    pub(crate) fn can_render(&self) -> bool {
        self.prefs.is_some() && (self.is_ui_attached || self.has_push_work())
    }

    /// Posts or cancels every notification that changed since the last call, each one once.
    ///
    /// A timeline's notification can wait a few seconds for avatars and images that aren't saved yet,
    /// but not when the OS may stop us next, or when it takes down a message it showed.
    pub(crate) async fn render_pending_notifications(&mut self, can_wait_for_media: bool) {
        if !self.can_render() { return }

        let timelines: Vec<TimelineKind> = self.timelines.iter()
            .filter(|(_, notification)| notification.needs_render)
            .map(|(timeline, _)| timeline.clone())
            .collect();
        let now = Instant::now();
        for timeline in &timelines {
            let room_id = timeline.room_id();
            if can_wait_for_media
                && let Some(prefs) = &self.prefs
                && let Some(room) = self.client.get_room(room_id)
                && let Some(state) = self.timelines.get(timeline).filter(|state| !state.messages.is_empty() && !state.has_removed_posted_messages)
            {
                let (_, avatar_uris) = get_avatar_uris(&room, &state.messages, prefs).await;
                let shown_images = self.get_shown_images(&room, state, prefs).await;
                let images: Vec<&MessageImage> = shown_images.iter().flatten().collect();
                self.avatars.fetch_avatars(&self.client, &avatar_uris, room_id).await;
                self.images.fetch_images(&self.client, &images, room_id);
                if (self.avatars.should_wait_for_any(&avatar_uris) || self.images.should_wait_for_any(&images))
                    && let Some(state) = self.timelines.get_mut(timeline)
                {
                    // Notifications that start waiting in one pass share a deadline, which later passes never push back,
                    // and once it's up, no notification waits for those avatars and images again.
                    if *state.media_deadline.get_or_insert(now + MEDIA_WAIT_TIMEOUT) > now { continue }
                    self.avatars.stop_waiting_for(&avatar_uris);
                    self.images.stop_waiting_for(&images);
                }
            }
            self.render_timeline_notification(timeline).await;
        }

        if mem::take(&mut self.invites.needs_render) {
            let needs_repost = mem::take(&mut self.invites.needs_repost);
            let has_new_invites = self.invites.get_unseen_invites().any(|invite| invite.is_new);
            let has_sound = self.invites.get_unseen_invites().any(|invite| invite.is_new && invite.has_sound);
            let render = if has_new_invites {
                RenderKind::Alert
            } else if needs_repost {
                RenderKind::Repost
            } else {
                RenderKind::Quiet
            };
            let key = NotificationKey::Invites { user_id: self.own_user_id.clone() };
            match self.render_invites(has_sound, render).await {
                Some(notification) => self.show_notification(key, notification, render),
                None => self.cancel_notification(&key),
            }
            if render == RenderKind::Alert {
                self.invites.pending.iter_mut().for_each(|invite| invite.is_new = false);
            }
        }
    }

    /// Posts a timeline's notification, or cancels it if there's nothing left to show.
    ///
    /// It alerts if it has new messages, and otherwise only updates what's still showing unless it needs a repost.
    pub(crate) async fn render_timeline_notification(&mut self, timeline: &TimelineKind) {
        let Some(state) = self.timelines.get_mut(timeline) else { return };
        state.needs_render = false;
        state.needs_render_after_sync = false;
        state.media_deadline = None;
        state.has_removed_posted_messages = false;
        let needs_repost = mem::take(&mut state.needs_repost);
        let has_new_messages = state.messages.iter().any(|message| message.is_new);
        let has_sound = state.messages.iter().any(|message| message.is_new && message.has_sound);
        let is_catching_up = has_new_messages && state.messages.iter().filter(|message| message.is_new).all(|message| {
            message.timestamp.to_system_time().and_then(|time| time.elapsed().ok()).is_some_and(|age| age > CATCH_UP_AGE)
        });
        // When we catch up on many timelines in one go, like when we start, only the first one makes a sound.
        let was_just_catching_up = self.last_catch_up_time
            .is_some_and(|time| time.elapsed().is_ok_and(|elapsed| elapsed < CATCH_UP_GAP));
        let render = if is_catching_up && was_just_catching_up {
            RenderKind::CatchUp
        } else if has_new_messages {
            RenderKind::Alert
        } else if needs_repost {
            RenderKind::Repost
        } else {
            RenderKind::Quiet
        };
        let key = NotificationKey::for_timeline(&self.own_user_id, timeline);
        let room_id = timeline.room_id();
        let room = self.client.get_room(room_id);
        let rendered = match (&room, self.timelines.get(timeline)) {
            (Some(room), Some(state)) => self.render_timeline(room, timeline, state, render).await,
            _ => None,
        };
        if let Some((notification, read_targets, image_files)) = rendered {
            self.show_notification(key, notification, render);
            if let Some(state) = self.timelines.get_mut(timeline) {
                state.messages.iter_mut().for_each(|message| message.is_new = false);
                state.posted_at = Instant::now();
                // A quiet one doesn't bring it back.
                state.is_gone &= render == RenderKind::Quiet;
            }
            // Only the ones that make a sound count, so the first one of those still does.
            if is_catching_up && has_sound {
                self.last_catch_up_time = Some(SystemTime::now());
            }
            if self.posted_events.get(timeline) != Some(&read_targets) {
                self.posted_events.insert(timeline.clone(), read_targets);
                self.has_unsaved_posted_events = true;
            }
            let undecrypted = self.undecrypted.get(room_id);
            let posted_messages: Vec<SavedMessage> = self.timelines.get(timeline).into_iter()
                .flat_map(|state| &state.messages)
                .zip(image_files)
                .map(|(message, image_file)| {
                    let session_id = undecrypted.and_then(|events| Some(events.get(&message.event_id)?.session_id.clone()));
                    message.to_saved(image_file, session_id)
                })
                .collect();
            if self.posted_messages.get(timeline) != Some(&posted_messages) {
                self.posted_messages.insert(timeline.clone(), posted_messages);
                self.has_unsaved_posted_events = true;
            }
        } else {
            self.cancel_notification(&key);
            self.has_unsaved_posted_events |= self.posted_events.remove(timeline).is_some();
            self.has_unsaved_posted_events |= self.posted_messages.remove(timeline).is_some();
            self.clear_shown_messages(timeline);
            self.timelines.remove(timeline);
        }
        self.update_badge_for_room(room_id);
    }

    /// Builds a timeline's notification from its shown messages, along with the read targets it carries
    /// and the name of the image file it shows with each message, or returns `None` if it should go away.
    pub(crate) async fn render_timeline(
        &self,
        room: &Room,
        timeline: &TimelineKind,
        state: &TimelineNotification,
        render: RenderKind,
    ) -> Option<(Notification, ReadTargets, Vec<Option<String>>)> {
        let prefs = self.prefs.as_ref().filter(|prefs| prefs.is_enabled && self.is_available)?;
        let room_id = room.room_id();
        let (room_avatar_uri, avatar_uris) = get_avatar_uris(room, &state.messages, prefs).await;
        let avatar_files = self.avatars.get_avatar_files(&self.client, &avatar_uris, room_id).await;
        let shown_images = self.get_shown_images(room, state, prefs).await;
        let images: Vec<&MessageImage> = shown_images.iter().flatten().collect();
        let image_files = self.images.get_image_files(&self.client, &images, room_id);
        let image_files: Vec<Option<PathBuf>> = shown_images.iter()
            .map(|image| image.as_ref().and_then(|image| image_files.get(&image.file_stem)).cloned())
            .collect();
        let files = NotificationFiles { room_avatar_uri: room_avatar_uri.as_ref(), avatar_files: &avatar_files, image_files: &image_files };
        let thread_root_event_id = timeline.thread_root_event_id().map(|root| &**root);
        build_timeline_notification(room, thread_root_event_id, &state.messages, prefs, &files, render).await
    }

    /// Builds the notification that lists the invites the user hasn't seen, or returns `None` if there are none.
    async fn render_invites(&self, has_sound: bool, render: RenderKind) -> Option<Notification> {
        self.prefs.as_ref().filter(|prefs| prefs.is_enabled && self.is_available)?;
        let mut invites = Vec::new();
        for invite in self.invites.get_unseen_invites() {
            let Some(room) = self.client.get_room(&invite.room_id).filter(|room| room.state() == RoomState::Invited) else { continue };
            let Some(details) = get_invite_details(&room).await else { continue };
            invites.push(details);
        }
        let newest = invites.last()?;
        Some(build_invites_notification(&self.own_user_id, invites.len(), newest, has_sound, render))
    }

    /// Shows a placeholder for a new message in `room_id` that we couldn't get, which the next sync takes down.
    pub(crate) fn show_placeholder(&mut self, room_id: &RoomId) {
        if !self.is_available || !self.prefs.as_ref().is_some_and(|prefs| prefs.is_enabled) { return }
        let key = NotificationKey::Placeholder { user_id: self.own_user_id.clone() };
        let notification = build_placeholder_notification(Some(&self.own_user_id), room_id);
        self.show_notification(key, notification, RenderKind::Alert);
        self.may_have_placeholder = true;
    }

    /// Shows the test notification for a test push that the user asked for, which came through `provider_name`.
    pub(crate) fn show_test_notification(&mut self, provider_name: &str) {
        if !self.is_available || !self.prefs.as_ref().is_some_and(|prefs| prefs.is_enabled) { return }
        let key = NotificationKey::Test { user_id: self.own_user_id.clone() };
        let notification = build_test_notification(&self.own_user_id, provider_name);
        self.show_notification(key, notification, RenderKind::Alert);
    }

    /// Takes down what stands in for the messages that a sync just brought in.
    pub(crate) fn remove_placeholders(&mut self) {
        if !mem::take(&mut self.may_have_placeholder) { return }
        self.cancel_notification(&NotificationKey::Placeholder { user_id: self.own_user_id.clone() });
        if !is_app_data_shared() { return }
        // The notification service extension may also have left some whose ids don't name an account: the one from before
        // the first unlock, and any push that the OS showed as it came, since the extension didn't answer it.
        let result = robius_notifications::get_active_notification_ids(|ids| {
            let ids = ids.inspect_err(|e| warning!("Couldn't check what the notification service extension left: {e}"));
            for id in ids.unwrap_or_default() {
                if NotificationKey::from_notification_id(&id).is_none() && let Err(e) = robius_notifications::cancel(&id) {
                    warning!("Couldn't take down a push that the notification service extension left: {e}");
                }
            }
        });
        self.handle_crate_result(result);
    }

    /// Shows a notification, and sends the OS's answer back into the task's loop.
    pub(crate) fn show_notification(&mut self, key: NotificationKey, notification: Notification, render: RenderKind) {
        // Each show gets exactly one answer, which says the crate is done with the images it named.
        self.num_pending_shows += 1;
        // A quiet one only updates what the OS already has.
        if render != RenderKind::Quiet {
            *self.unconfirmed_posts.entry(key.clone()).or_default() += 1;
            self.has_unsaved_posted_events = true;
        }
        let crate_answers = self.crate_answers.clone();
        let shown_key = key.clone();
        let result = notification.show_then(move |result| {
            let _ = crate_answers.send(CrateAnswer::Shown { key: shown_key, render, result });
        });
        if let Err(error) = result {
            let _ = self.crate_answers.send(CrateAnswer::Shown { key, render, result: Err(error) });
        }
    }

    /// Returns the image that each of the timeline's shown messages shows, if any, in the order of its messages.
    ///
    /// It leaves out every image while notifications hide what messages say, along with the images
    /// that the room's timeline wouldn't show right away, so we never fetch those.
    pub(crate) async fn get_shown_images(&self, room: &Room, state: &TimelineNotification, prefs: &NotificationPrefs) -> Vec<Option<MessageImage>> {
        let has_images = prefs.is_content_shown && state.messages.iter().any(|message| message.image.is_some());
        let are_others_images_shown = has_images
            && get_room_media_rules(room).await.should_show_others_media_with(self.get_auto_show_media(prefs));
        state.messages.iter()
            .map(|message| message.image.clone().filter(|_|
                // Our own images are never hidden, since we already know what's in them.
                has_images && (are_others_images_shown || message.sender_id == self.own_user_id)
            ))
            .collect()
    }
}

/// What the invites notification says about an invite.
pub(crate) struct InviteDetails {
    pub room_id: OwnedRoomId,
    pub room_name: String,
    pub inviter: Option<String>,
    pub is_direct: bool,
}

/// Returns what the invites notification says about the invite to `room`, or `None` if someone the user ignores sent it.
pub(crate) async fn get_invite_details(room: &Room) -> Option<InviteDetails> {
    let details = room.invite_details().await.ok();
    if let Some(details) = &details && room.client().is_user_ignored(&details.inviter_id).await { return None }
    // The inviter picks their own name in an invite, so we always show their user ID too.
    let inviter = details.map(|details| match details.inviter.as_ref().and_then(|inviter| inviter.display_name()) {
        Some(name) => format!("{name} ({})", details.inviter_id),
        None => details.inviter_id.to_string(),
    });
    Some(InviteDetails {
        room_id: room.room_id().to_owned(),
        room_name: get_room_name(room).await,
        inviter,
        is_direct: room.is_direct().await.unwrap_or(false),
    })
}

/// Builds the notification for `num_invites` unseen invites, which tells about the `newest` one.
///
/// It only makes a sound if it alerts and `has_sound` is true.
pub(crate) fn build_invites_notification(
    own_user_id: &UserId,
    num_invites: usize,
    newest: &InviteDetails,
    has_sound: bool,
    render: RenderKind,
) -> Notification {
    let InviteDetails { room_id, room_name, inviter, is_direct } = newest;
    // With one invite the title is the room's name, so its line doesn't repeat it.
    let room_suffix = if num_invites == 1 { String::new() } else { format!(" {room_name}") };
    let newest_line = match (inviter, is_direct) {
        (Some(inviter), true) => format!("{inviter} wants to chat with you"),
        (Some(inviter), false) => format!("{inviter} invited you to join{room_suffix}"),
        (None, _) => format!("You were invited to join{room_suffix}"),
    };
    let (title, body) = match num_invites {
        0 | 1 => (room_name.clone(), newest_line),
        num_invites => (format!("{num_invites} invitations"), format!("{newest_line}\nand {} more", num_invites - 1)),
    };
    let notification = Notification::new()
        .set_id(NotificationKey::Invites { user_id: own_user_id.to_owned() }.to_notification_id())
        .set_title(title)
        .set_body(body)
        .set_channel(INVITES_CHANNEL.into())
        .set_reports_dismissal(true)
        .add_metadata(META_ROOM_ID, room_id.as_str());
    match render {
        RenderKind::Alert | RenderKind::CatchUp => notification.set_sound(if has_sound { Sound::Default } else { Sound::Silent }),
        RenderKind::Quiet => notification.set_only_alert_once(true).set_replace_only(true),
        RenderKind::Repost => notification.set_only_alert_once(true).set_sound(Sound::Silent),
    }
}

/// Builds the notification that stands in for a new message in `room_id` that we couldn't get in time.
///
/// Without `own_user_id`, it's the one for when we can't tell which account it's for. That one only alerts once,
/// since we don't know then which messages the user wants to hear either.
pub(crate) fn build_placeholder_notification(own_user_id: Option<&UserId>, room_id: &RoomId) -> Notification {
    let id = match own_user_id {
        Some(user_id) => NotificationKey::Placeholder { user_id: user_id.to_owned() }.to_notification_id(),
        None => LOCKED_PLACEHOLDER_ID.to_owned(),
    };
    Notification::new()
        .set_id(id)
        .set_body("New message")
        .set_channel(MESSAGES_CHANNEL.into())
        .set_only_alert_once(own_user_id.is_none())
        .add_metadata(META_ROOM_ID, room_id.as_str())
}

/// The title of the test notification.
pub(crate) const TEST_NOTIFICATION_TITLE: &str = "Test notification";

/// Returns what the test notification says for a test push that came through `provider_name`.
pub(crate) fn get_test_notification_body(provider_name: &str) -> String {
    format!("Notifications reach this device through {provider_name}.")
}

/// Builds the test notification for a test push that came through `provider_name`. It goes through the
/// Messages channel, so it alerts the way new messages do.
fn build_test_notification(own_user_id: &UserId, provider_name: &str) -> Notification {
    Notification::new()
        .set_id(NotificationKey::Test { user_id: own_user_id.to_owned() }.to_notification_id())
        .set_title(TEST_NOTIFICATION_TITLE)
        .set_body(get_test_notification_body(provider_name))
        .set_channel(MESSAGES_CHANNEL.into())
}

/// The files of the pictures a timeline's notification can show, which it shows without the ones it doesn't have yet.
pub(crate) struct NotificationFiles<'a> {
    /// The room's avatar, if the notification shows one.
    pub room_avatar_uri: Option<&'a OwnedMxcUri>,
    /// The saved file of each avatar it can show, by mxc URI.
    pub avatar_files: &'a FxHashMap<OwnedMxcUri, PathBuf>,
    /// The image file each message shows, if any, in the order of the messages.
    pub image_files: &'a [Option<PathBuf>],
}

/// Returns whether `room` is a DM: the user marked it as one, or there's only one other person in it.
pub(crate) async fn is_dm(room: &Room) -> bool {
    get_num_people(room) <= 2 || room.is_direct().await.unwrap_or(false)
}

/// Returns how many people are in the room, leaving out its service members, like bridge bots.
fn get_num_people(room: &Room) -> u64 {
    room.active_members_count().saturating_sub(room.active_service_members_count().unwrap_or(0))
}

/// Returns whether any new message among `messages` makes a sound in its timeline's notification.
///
/// While we catch up on many timelines, only DMs, mentions, and keywords do, apart from one timeline that gets an alert.
pub(crate) async fn has_new_sound(room: &Room, mut messages: impl Iterator<Item = &ShownMessage>, render: RenderKind) -> bool {
    let has_every_sound = render != RenderKind::CatchUp || is_dm(room).await;
    messages.any(|message| message.is_new && message.has_sound && (has_every_sound || message.is_mention))
}

/// Builds the notification for the shown messages of a room's main timeline, or of the thread with the given root,
/// along with the read targets it carries and the name of the image file it shows with each message,
/// or returns `None` if it has no messages.
///
/// The notification service extension builds its notifications with this too, so they look the same as ours.
pub(crate) async fn build_timeline_notification(
    room: &Room,
    thread_root_event_id: Option<&EventId>,
    messages: &[ShownMessage],
    prefs: &NotificationPrefs,
    files: &NotificationFiles<'_>,
    render: RenderKind,
) -> Option<(Notification, ReadTargets, Vec<Option<String>>)> {
    let newest_message = messages.last()?;
    let timeline = TimelineKind::new(room.room_id().to_owned(), thread_root_event_id.map(ToOwned::to_owned));

    // Each thread is a conversation of its own, which is a group so its name always shows.
    // Otherwise a DM with one other person is a one-to-one chat, and anything else is a group.
    let room_name = get_room_name(room).await;
    let is_direct = room.is_direct().await.unwrap_or(false);
    let (name, is_group) = if thread_root_event_id.is_some() {
        (format!("Thread in {room_name}"), true)
    } else {
        (room_name, !(is_direct && get_num_people(room) <= 2))
    };
    let mut conversation = Conversation::new(get_conversation_id(&timeline), name).set_group_conversation(is_group);
    if let Some(path) = files.room_avatar_uri.and_then(|uri| files.avatar_files.get(uri)) {
        conversation = conversation.set_icon(path);
    }

    // The crate can't take an event ID with a NUL or U+001F as a message's ID, and only a hostile server
    // sends those, so then the timeline gets one notification for all its messages instead.
    let has_valid_message_ids = messages.iter().all(|message| !message.event_id.as_str().contains(['\0', '\u{1F}']));
    let has_mention = messages.iter().any(|message| message.is_mention);
    let channel = if has_mention { MENTIONS_CHANNEL } else { MESSAGES_CHANNEL };
    // Android suggests buttons from the newest message's text, like "Open link" for anything that looks like
    // a web address, even a room alias like `#robrix:matrix.org`, so it may only when that text has a real link.
    let has_link = prefs.is_content_shown
        && matches!(&newest_message.body, MessageBody::Text(text) if utils::has_link(text));
    let mut notification = Notification::new()
        .set_id(NotificationKey::for_timeline(room.own_user_id(), &timeline).to_notification_id())
        .set_conversation(conversation)
        .set_message_layout(if has_valid_message_ids { MessageLayout::Native } else { MessageLayout::Combined })
        .set_channel(channel.into())
        .set_timestamp(newest_message.timestamp.to_system_time().unwrap_or_else(SystemTime::now))
        .set_reports_dismissal(true)
        .set_suggested_actions(has_link);
    // Where the messages share one notification, a tap goes to the earliest one.
    let earliest_event_id = messages.iter().find_map(|message| message.tap_event_id.as_deref());
    if let Some(event_id) = earliest_event_id.and_then(get_event_id_metadata) {
        notification = notification.add_combined_metadata(META_EVENT_ID, event_id);
    }
    let mut shown_image_files = Vec::with_capacity(messages.len());
    for (index, message) in messages.iter().enumerate() {
        let mut sender = Person::new(message.sender_id.as_str(), message.sender_name.as_str());
        if !prefs.are_user_avatars_hidden
            && let Some(path) = message.sender_avatar_uri.as_ref().and_then(|uri| files.avatar_files.get(uri))
        {
            sender = sender.set_icon(path);
        }
        let text = match &message.body {
            MessageBody::RoomUpgraded => "Upgraded this room to a new one",
            _ if !prefs.is_content_shown => if message.is_mention { "Mentioned you" } else { "New message" },
            MessageBody::Text(text) => text.as_str(),
            MessageBody::Undecrypted => "Encrypted message",
        };
        let timestamp = message.timestamp.to_system_time().unwrap_or_else(SystemTime::now);
        // Taps and quick replies on a message go to its thread, and its read targets cover it and the ones before it.
        let thread_root_event_id = message.thread_root_event_id.as_deref();
        let mut notification_message = Message::new(sender, text, timestamp)
            .add_metadata(META_READ_TARGETS, message.get_read_targets().to_metadata(thread_root_event_id));
        if has_valid_message_ids {
            notification_message = notification_message.set_id(message.event_id.as_str());
        }
        if let Some(root) = thread_root_event_id {
            notification_message = notification_message.add_metadata(META_THREAD_ROOT_EVENT_ID, root.as_str());
        }
        if let Some(event_id) = message.tap_event_id.as_deref().and_then(get_event_id_metadata) {
            notification_message = notification_message.add_metadata(META_EVENT_ID, event_id);
        }
        // The OS shows its image along with its text where it can.
        let image_file = files.image_files.get(index).and_then(Option::as_ref);
        if let Some(path) = image_file {
            notification_message = notification_message.set_image(path);
        }
        shown_image_files.push(image_file.and_then(|path| path.file_name()?.to_str()).map(ToOwned::to_owned));
        notification = notification.add_message(notification_message);
    }

    if get_quick_reply_power_levels(room).await.is_some() {
        notification = notification.add_action(Action::reply(REPLY_ACTION_ID, "Reply").set_authentication_required(true));
    }
    notification = notification.add_action(
        Action::button(MARK_AS_READ_ACTION_ID, "Mark as read")
            .set_semantic_action(SemanticAction::MarkAsRead)
            .set_authentication_required(true)
    );
    notification = match render {
        RenderKind::Alert | RenderKind::CatchUp => {
            let is_mention = messages.iter().any(|message| message.is_new && message.is_mention);
            let has_sound = has_new_sound(room, messages.iter(), render).await;
            let notification = notification.set_sound(if has_sound { Sound::Default } else { Sound::Silent });
            if is_mention { notification.set_urgency(Urgency::High) } else { notification }
        }
        RenderKind::Quiet => notification.set_only_alert_once(true).set_replace_only(true),
        RenderKind::Repost => notification.set_only_alert_once(true).set_sound(Sound::Silent),
    };
    Some((notification, newest_message.get_read_targets(), shown_image_files))
}

/// Returns the room's avatar, if it has one, along with every avatar its notification shows.
///
/// Both leave out the avatars that the user chose to hide, so we never fetch those.
pub(crate) async fn get_avatar_uris(room: &Room, messages: &[ShownMessage], prefs: &NotificationPrefs) -> (Option<OwnedMxcUri>, Vec<OwnedMxcUri>) {
    let room_avatar = RoomAvatar::new(&RoomNameId::from_room(room).await, room.avatar_url(), &room.heroes().await);
    let room_avatar_uri = room_avatar.image
        .filter(|image| match image.kind {
            AvatarKind::OwnUser => true,
            AvatarKind::OtherUser => !prefs.are_user_avatars_hidden,
            AvatarKind::Room | AvatarKind::Space => !prefs.are_room_avatars_hidden,
        })
        .map(|image| image.uri);
    let sender_avatar_uris = messages.iter()
        .filter(|_| !prefs.are_user_avatars_hidden)
        .filter_map(|message| message.sender_avatar_uri.clone());
    let avatar_uris = room_avatar_uri.iter().cloned().chain(sender_avatar_uris).collect();
    (room_avatar_uri, avatar_uris)
}

/// Returns how notifications name a room, which is never blank and never its room ID.
pub(crate) async fn get_room_name(room: &Room) -> String {
    let room_name = RoomNameId::from_room(room).await;
    match room_name.display() {
        name if !room_name.is_empty() && !is_blank(&name) => name.into_owned(),
        _ => room.canonical_alias().map_or_else(|| "Unnamed Room".to_owned(), |alias| alias.to_string()),
    }
}

/// Returns how notifications name a sender, along with their avatar.
///
/// A name that another member also uses gets the user ID after it, so members can't pass as each other.
pub(crate) async fn get_sender_profile(room: &Room, sender: &UserId) -> (String, Option<OwnedMxcUri>) {
    let Ok(Some(member)) = room.get_member_no_sync(sender).await else { return (sender.to_string(), None) };
    let name = match member.name() {
        name if is_blank(name) => sender.to_string(),
        name if member.name_ambiguous() => format!("{name} ({sender})"),
        name => name.to_owned(),
    };
    (name, member.avatar_url().map(ToOwned::to_owned))
}

/// Returns the event that a tap on the notification for `event` goes to, or `None` if its timeline doesn't show one.
///
/// That's `event` itself, except that a timeline only shows the end of a poll as part of that poll.
pub(crate) async fn get_tap_event_id(room: &Room, event: &AnySyncTimelineEvent) -> Option<OwnedEventId> {
    if let AnySyncTimelineEvent::MessageLike(AnySyncMessageLikeEvent::UnstablePollEnd(SyncMessageLikeEvent::Original(poll_end))) = event {
        let poll_event_id = &poll_end.content.relates_to.event_id;
        // A poll in a thread ends outside of it, so a tap opens the room, which doesn't show that poll.
        let request_config = RequestConfig::new().timeout(POLL_FETCH_TIMEOUT).disable_retry();
        let poll = room.load_or_fetch_event(poll_event_id, Some(request_config)).await.ok()?;
        return extract_thread_root(poll.raw()).is_none().then(|| poll_event_id.clone());
    }
    let room_version_rules = room.clone_info().room_version_rules_or_default();
    default_event_filter(event, &room_version_rules).then(|| event.event_id().to_owned())
}

/// Returns what a notification says and shows for this event, or `None` if it was redacted
/// or is neither a message nor a room upgrade.
///
/// The `edit` is the new content of the message's newest valid edit, if it has one.
pub(crate) fn get_message_content(
    event: &AnySyncTimelineEvent,
    edit: Option<&MessageType>,
    sender_name: &str,
) -> Option<(MessageBody, Option<MessageImage>)> {
    match event {
        AnySyncTimelineEvent::MessageLike(event) => {
            let body = get_message_body(event, edit, sender_name)?;
            Some((body, MessageImage::from_message(event, edit)))
        }
        AnySyncTimelineEvent::State(AnySyncStateEvent::RoomTombstone(_)) if !event.is_redacted() => Some((MessageBody::RoomUpgraded, None)),
        AnySyncTimelineEvent::State(_) => None,
    }
}

/// Returns what a notification says for this message, or `None` if it was redacted or isn't a message.
///
/// The `edit` is the new content of the message's newest valid edit, if it has one.
fn get_message_body(event: &AnySyncMessageLikeEvent, edit: Option<&MessageType>, sender_name: &str) -> Option<MessageBody> {
    if event.is_redacted() { return None }
    if let Some(edit) = edit {
        return Some(MessageBody::Text(get_message_type_text(edit, sender_name)));
    }
    let text = match event {
        AnySyncMessageLikeEvent::RoomEncrypted(_) => return Some(MessageBody::Undecrypted),
        AnySyncMessageLikeEvent::RoomMessage(SyncMessageLikeEvent::Original(message)) => get_message_type_text(&message.content.msgtype, sender_name),
        AnySyncMessageLikeEvent::Sticker(_) => "Sent a sticker".to_owned(),
        AnySyncMessageLikeEvent::UnstablePollStart(SyncMessageLikeEvent::Original(poll)) => match poll.content.poll_start().question.text.trim() {
            question if is_blank(question) => "Started a poll".to_owned(),
            question => format!("Started a poll: {question}"),
        },
        AnySyncMessageLikeEvent::PollStart(_) | AnySyncMessageLikeEvent::UnstablePollStart(_) => "Started a poll".to_owned(),
        AnySyncMessageLikeEvent::PollEnd(_) | AnySyncMessageLikeEvent::UnstablePollEnd(_) => "Ended a poll".to_owned(),
        AnySyncMessageLikeEvent::CallInvite(_)
        | AnySyncMessageLikeEvent::CallNotify(_)
        | AnySyncMessageLikeEvent::RtcNotification(_) => "Started a call".to_owned(),
        // In a room set to "All messages", the homeserver notifies about every event, even deletions and votes in polls.
        _ => return None,
    };
    Some(MessageBody::Text(text))
}

/// Returns the plain text a notification shows for a message of this type.
pub(crate) fn get_message_type_text(msgtype: &MessageType, sender_name: &str) -> String {
    let (body, formatted, is_emote) = match msgtype {
        MessageType::Text(content) => (&content.body, &content.formatted, false),
        MessageType::Notice(content) => (&content.body, &content.formatted, false),
        MessageType::Emote(content) => (&content.body, &content.formatted, true),
        MessageType::Image(_) => return "Sent an image".to_owned(),
        MessageType::Video(_) => return "Sent a video".to_owned(),
        MessageType::Audio(_) => return "Sent an audio message".to_owned(),
        MessageType::File(_) => return "Sent a file".to_owned(),
        MessageType::Location(_) => return "Shared a location".to_owned(),
        _ => return "Sent a message".to_owned(),
    };
    match get_shown_text(body, formatted.as_ref()) {
        None => "Sent a spoiler".to_owned(),
        Some(text) if is_blank(&text) => "Sent a message".to_owned(),
        Some(text) if is_emote => format!("* {sender_name} {text}"),
        Some(text) => text,
    }
}

/// Returns the text that a notification shows for the given body of a message, or `None` if it has a spoiler in it.
pub(crate) fn get_shown_text(body: &str, formatted: Option<&FormattedBody>) -> Option<String> {
    // A spoiler's plain body has the hidden text in it.
    if formatted.is_some_and(|formatted| formatted.body.contains("data-mx-spoiler")) {
        return None;
    }
    // We show what the timeline shows, since a plain body can have a mention's user ID or link
    // where the timeline shows a name, and Android offers to open those as web links.
    let html_text = formatted
        .filter(|formatted| formatted.format == MessageFormat::Html)
        .map(|formatted| utils::get_html_text(&formatted.body, true));
    match html_text {
        Some(text) if !is_blank(&text) => Some(text),
        _ => Some(remove_plain_reply_fallback(body).trim().to_owned()),
    }
}

/// Returns whether `text` is blank the way the crate sees it, since it shows NULs as spaces.
fn is_blank(text: &str) -> bool {
    text.trim_matches(|c: char| c.is_whitespace() || c == '\0').is_empty()
}
