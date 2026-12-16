//! Turning a room's shown messages, or the pending invites, into a `Notification`.

use std::{iter, mem, time::{Duration, SystemTime}};
use matrix_sdk::{Room, RoomState};
use robius_notifications::{Action, Conversation, Message, MessageLayout, Notification, Person, SemanticAction, Sound, Urgency};
use ruma::{
    MilliSecondsSinceUnixEpoch, OwnedEventId, OwnedMxcUri, OwnedRoomId, OwnedUserId, RoomId, UserId,
    events::{AnySyncMessageLikeEvent, SyncMessageLikeEvent, room::message::{MessageFormat, MessageType, sanitize::remove_plain_reply_fallback}},
    html::{ElementData, Html, NodeRef},
    matrix_uri::MatrixId,
};
use tokio::time::Instant;
use crate::{
    persistence::SavedMessage, room::RoomAvatar, settings::media_preview_config::get_room_media_rules,
    shared::avatar::AvatarKind, utils::{self, RoomNameId},
};
use super::{
    INVITES_CHANNEL, MARK_AS_READ_ACTION_ID, MENTIONS_CHANNEL, MESSAGES_CHANNEL, META_READ_TARGETS, META_ROOM_ID, META_THREAD_ROOT_EVENT_ID,
    NotificationKey, NotificationPrefs, REPLY_ACTION_ID, ReadTargets,
    actions::get_quick_reply_power_levels,
    images::MessageImage,
    task::{CrateAnswer, NotificationsTaskState, RenderKind, RoomNotification},
};

/// How long a room's notification waits for the avatars and images it needs that aren't saved yet.
const MEDIA_WAIT_TIMEOUT: Duration = Duration::from_secs(3);

/// A message a room's notification shows.
pub(crate) struct ShownMessage {
    pub event_id: OwnedEventId,
    pub thread_root_event_id: Option<OwnedEventId>,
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
    /// Whether its push rules ask for a sound.
    pub is_noisy: bool,
    /// Whether the next post of its room's notification alerts for it.
    pub is_new: bool,
    /// What Reply and Mark as read on it cover, which only changes when an older message comes in late.
    pub read_targets: ReadTargets,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum MessageBody {
    Text(String),
    Undecrypted,
}

impl NotificationsTaskState {
    /// Returns whether we can post notifications: not until we know the user's prefs, nor while no UI is attached.
    pub(crate) fn can_render(&self) -> bool {
        self.prefs.is_some() && self.is_ui_attached
    }

    /// Posts or cancels every notification that changed since the last call, each one once.
    ///
    /// A room's notification can wait a few seconds for avatars and images that aren't saved yet,
    /// but not when the OS may stop us next, or when it takes down a message it showed.
    pub(crate) async fn render_pending_notifications(&mut self, can_wait_for_media: bool) {
        if !self.can_render() { return }

        let room_ids: Vec<OwnedRoomId> = self.rooms.iter()
            .filter(|(_, room)| room.needs_render)
            .map(|(room_id, _)| room_id.clone())
            .collect();
        let now = Instant::now();
        for room_id in &room_ids {
            if can_wait_for_media
                && let Some(prefs) = &self.prefs
                && let Some(room) = self.client.get_room(room_id)
                && let Some(state) = self.rooms.get(room_id).filter(|state| !state.messages.is_empty() && !state.has_removed_posted_messages)
            {
                let (_, avatar_uris) = get_avatar_uris(&room, state, prefs).await;
                let shown_images = self.get_shown_images(&room, state, prefs).await;
                let images: Vec<&MessageImage> = shown_images.iter().flatten().collect();
                self.avatars.fetch_avatars(&self.client, &avatar_uris, room_id).await;
                self.images.fetch_images(&self.client, &images, room_id);
                if (self.avatars.should_wait_for_any(&avatar_uris) || self.images.should_wait_for_any(&images))
                    && let Some(state) = self.rooms.get_mut(room_id)
                {
                    // Rooms that start waiting in one pass share a deadline, which later passes never push back,
                    // and once it's up, no notification waits for those avatars and images again.
                    if *state.media_deadline.get_or_insert(now + MEDIA_WAIT_TIMEOUT) > now { continue }
                    self.avatars.stop_waiting_for(&avatar_uris);
                    self.images.stop_waiting_for(&images);
                }
            }
            self.render_room_notification(room_id).await;
        }

        if mem::take(&mut self.invites.needs_render) {
            let has_new_invites = self.invites.get_unseen_invites().any(|invite| invite.is_new);
            let render = if has_new_invites { RenderKind::Alert } else { RenderKind::Quiet };
            let key = NotificationKey::Invites { user_id: self.own_user_id.clone() };
            match self.render_invites(render).await {
                Some(notification) => self.show_notification(key, notification, render),
                None => self.cancel_notification(&key),
            }
            if render == RenderKind::Alert {
                self.invites.pending.iter_mut().for_each(|invite| invite.is_new = false);
            }
        }
    }

    /// Posts a room's notification, or cancels it if there's nothing left to show.
    ///
    /// It alerts if it has new messages, and otherwise only updates what's still showing unless it needs a repost.
    pub(crate) async fn render_room_notification(&mut self, room_id: &RoomId) {
        let Some(state) = self.rooms.get_mut(room_id) else { return };
        state.needs_render = false;
        state.media_deadline = None;
        state.has_removed_posted_messages = false;
        let needs_repost = mem::take(&mut state.needs_repost);
        let render = if state.messages.iter().any(|message| message.is_new) {
            RenderKind::Alert
        } else if needs_repost {
            RenderKind::Repost
        } else {
            RenderKind::Quiet
        };
        let key = NotificationKey::Room { user_id: self.own_user_id.clone(), room_id: room_id.to_owned() };
        let rendered = match (self.client.get_room(room_id), self.rooms.get(room_id)) {
            (Some(room), Some(state)) => self.render_room(&room, state, render).await,
            _ => None,
        };
        if let Some((notification, read_targets, image_files)) = rendered {
            self.show_notification(key, notification, render);
            if render == RenderKind::Alert && let Some(state) = self.rooms.get_mut(room_id) {
                state.messages.iter_mut().for_each(|message| message.is_new = false);
            }
            if self.posted_events.get(room_id) != Some(&read_targets) {
                self.posted_events.insert(room_id.to_owned(), read_targets);
                self.has_unsaved_posted_events = true;
            }
            let posted_messages: Vec<SavedMessage> = self.rooms.get(room_id).into_iter()
                .flat_map(|state| &state.messages)
                .zip(image_files)
                .map(|(message, image_file)| SavedMessage {
                    event_id: message.event_id.clone(),
                    thread_root_event_id: message.thread_root_event_id.clone(),
                    is_mention: message.is_mention,
                    is_noisy: message.is_noisy,
                    read_targets: Some(message.read_targets.clone()),
                    image_file,
                })
                .collect();
            if self.posted_messages.get(room_id) != Some(&posted_messages) {
                self.posted_messages.insert(room_id.to_owned(), posted_messages);
                self.has_unsaved_posted_events = true;
            }
        } else {
            self.cancel_notification(&key);
            self.has_unsaved_posted_events |= self.posted_events.remove(room_id).is_some();
            self.has_unsaved_posted_events |= self.posted_messages.remove(room_id).is_some();
            self.clear_shown_messages(room_id);
            self.rooms.remove(room_id);
        }
        self.update_badge_for_room(room_id);
    }

    /// Builds a room's notification from its shown messages, along with the read targets it carries
    /// and the name of the image file it shows with each message, or returns `None` if it should go away.
    pub(crate) async fn render_room(
        &self,
        room: &Room,
        state: &RoomNotification,
        render: RenderKind,
    ) -> Option<(Notification, ReadTargets, Vec<Option<String>>)> {
        let prefs = self.prefs.as_ref().filter(|prefs| prefs.is_enabled && self.is_available)?;
        let newest_message = state.messages.last()?;
        let room_id = room.room_id();

        // A DM with one other person is a one-to-one chat, and anything else is a group.
        let is_direct = room.is_direct().await.unwrap_or(false);
        let num_people = room.active_members_count().saturating_sub(room.active_service_members_count().unwrap_or(0));
        let mut conversation = Conversation::new(room_id.as_str(), get_room_name(room).await)
            .set_group_conversation(!(is_direct && num_people <= 2));
        let (room_avatar_uri, avatar_uris) = get_avatar_uris(room, state, prefs).await;
        let avatar_files = self.avatars.get_avatar_files(&self.client, &avatar_uris, room_id).await;
        if let Some(path) = room_avatar_uri.as_ref().and_then(|uri| avatar_files.get(uri)) {
            conversation = conversation.set_icon(path);
        }
        let shown_images = self.get_shown_images(room, state, prefs).await;
        let images: Vec<&MessageImage> = shown_images.iter().flatten().collect();
        let image_files = self.images.get_image_files(&self.client, &images, room_id);

        // The crate can't take an event ID with a NUL or U+001F as a message's ID, and only a hostile server
        // sends those, so then the room gets one notification for all its messages instead.
        let has_valid_message_ids = state.messages.iter().all(|message| !message.event_id.as_str().contains(['\0', '\u{1F}']));
        let has_mention = state.messages.iter().any(|message| message.is_mention);
        let channel = if has_mention { MENTIONS_CHANNEL } else { MESSAGES_CHANNEL };
        let mut notification = Notification::new()
            .set_id(NotificationKey::Room { user_id: self.own_user_id.clone(), room_id: room_id.to_owned() }.to_notification_id())
            .set_conversation(conversation)
            .set_message_layout(if has_valid_message_ids { MessageLayout::Native } else { MessageLayout::Combined })
            .set_channel(channel.into())
            .set_timestamp(newest_message.timestamp.to_system_time().unwrap_or_else(SystemTime::now))
            .set_reports_dismissal(true);
        let mut shown_image_files = Vec::with_capacity(state.messages.len());
        for (message, image) in state.messages.iter().zip(&shown_images) {
            let mut sender = Person::new(message.sender_id.as_str(), message.sender_name.as_str());
            if !prefs.are_user_avatars_hidden
                && let Some(path) = message.sender_avatar_uri.as_deref().and_then(|uri| avatar_files.get(uri))
            {
                sender = sender.set_icon(path);
            }
            let text = match &message.body {
                _ if !prefs.is_content_shown => if message.is_mention { "Mentioned you" } else { "New message" },
                MessageBody::Text(text) => text.as_str(),
                MessageBody::Undecrypted => "Encrypted message",
            };
            let timestamp = message.timestamp.to_system_time().unwrap_or_else(SystemTime::now);
            // Taps and quick replies on a message go to its thread, and its read targets cover it and the ones before it.
            let thread_root_event_id = message.thread_root_event_id.as_deref();
            let mut notification_message = Message::new(sender, text, timestamp)
                .add_metadata(META_READ_TARGETS, message.read_targets.to_metadata(thread_root_event_id));
            if has_valid_message_ids {
                notification_message = notification_message.set_id(message.event_id.as_str());
            }
            if let Some(root) = thread_root_event_id {
                notification_message = notification_message.add_metadata(META_THREAD_ROOT_EVENT_ID, root.as_str());
            }
            // The OS shows its image along with its text where it can.
            let image_file = image.as_ref().and_then(|image| image_files.get(&image.file_stem));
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
            RenderKind::Alert => {
                let is_noisy = state.messages.iter().any(|message| message.is_new && message.is_noisy);
                let is_mention = state.messages.iter().any(|message| message.is_new && message.is_mention);
                let notification = notification.set_sound(if is_noisy { Sound::Default } else { Sound::Silent });
                if is_mention { notification.set_urgency(Urgency::High) } else { notification }
            }
            RenderKind::Quiet => notification.set_only_alert_once(true).set_replace_only(true),
            RenderKind::Repost => notification.set_only_alert_once(true).set_sound(Sound::Silent),
        };
        Some((notification, newest_message.read_targets.clone(), shown_image_files))
    }

    /// Builds the notification that lists the invites the user hasn't seen, or returns `None` if there are none.
    async fn render_invites(&self, render: RenderKind) -> Option<Notification> {
        self.prefs.as_ref().filter(|prefs| prefs.is_enabled && self.is_available)?;
        let mut invites = Vec::new();
        let mut is_noisy = false;
        for invite in self.invites.get_unseen_invites() {
            let Some(room) = self.client.get_room(&invite.room_id).filter(|room| room.state() == RoomState::Invited) else { continue };
            let details = room.invite_details().await.ok();
            if let Some(details) = &details && self.client.is_user_ignored(&details.inviter_id).await { continue }
            // The inviter picks their own name in an invite, so we always show their user ID too.
            let inviter = details.map(|details| match details.inviter.as_ref().and_then(|inviter| inviter.display_name()) {
                Some(name) => format!("{name} ({})", details.inviter_id),
                None => details.inviter_id.to_string(),
            });
            let room_name = get_room_name(&room).await;
            let is_direct = room.is_direct().await.unwrap_or(false);
            is_noisy |= invite.is_new && invite.is_noisy;
            invites.push((&invite.room_id, room_name, inviter, is_direct));
        }

        let (newest_room_id, room_name, inviter, is_direct) = invites.last()?;
        // With one invite the title is the room's name, so its line doesn't repeat it.
        let room_suffix = if invites.len() == 1 { String::new() } else { format!(" {room_name}") };
        let newest_line = match (inviter, is_direct) {
            (Some(inviter), true) => format!("{inviter} wants to chat with you"),
            (Some(inviter), false) => format!("{inviter} invited you to join{room_suffix}"),
            (None, _) => format!("You were invited to join{room_suffix}"),
        };
        let (title, body) = match invites.len() {
            1 => (room_name.clone(), newest_line),
            num_invites => (format!("{num_invites} invitations"), format!("{newest_line}\nand {} more", num_invites - 1)),
        };
        let notification = Notification::new()
            .set_id(NotificationKey::Invites { user_id: self.own_user_id.clone() }.to_notification_id())
            .set_title(title)
            .set_body(body)
            .set_channel(INVITES_CHANNEL.into())
            .set_reports_dismissal(true)
            .add_metadata(META_ROOM_ID, newest_room_id.as_str());
        Some(match render {
            RenderKind::Alert => notification.set_sound(if is_noisy { Sound::Default } else { Sound::Silent }),
            RenderKind::Quiet => notification.set_only_alert_once(true).set_replace_only(true),
            RenderKind::Repost => notification.set_only_alert_once(true).set_sound(Sound::Silent),
        })
    }

    /// Shows a notification, and sends the OS's answer back into the task's loop.
    fn show_notification(&mut self, key: NotificationKey, notification: Notification, render: RenderKind) {
        // Each show gets exactly one answer, which says the crate is done with the images it named.
        self.num_pending_shows += 1;
        let crate_answers = self.crate_answers.clone();
        let shown_key = key.clone();
        let result = notification.show_then(move |result| {
            let _ = crate_answers.send(CrateAnswer::Shown { key: shown_key, render, result });
        });
        if let Err(error) = result {
            let _ = self.crate_answers.send(CrateAnswer::Shown { key, render, result: Err(error) });
        }
    }

    /// Returns the image that each of the room's shown messages shows, if any, in the order of its messages.
    ///
    /// It leaves out every image while notifications hide what messages say, along with the images
    /// that the room's timeline wouldn't show right away, so we never fetch those.
    pub(crate) async fn get_shown_images(&self, room: &Room, state: &RoomNotification, prefs: &NotificationPrefs) -> Vec<Option<MessageImage>> {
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

/// Returns the room's avatar, if it has one, along with every avatar its notification shows.
///
/// Both leave out the avatars that the user chose to hide, so we never fetch those.
async fn get_avatar_uris(room: &Room, state: &RoomNotification, prefs: &NotificationPrefs) -> (Option<OwnedMxcUri>, Vec<OwnedMxcUri>) {
    let room_avatar = RoomAvatar::new(&RoomNameId::from_room(room).await, room.avatar_url(), &room.heroes().await);
    let room_avatar_uri = room_avatar.image
        .filter(|image| match image.kind {
            AvatarKind::OwnUser => true,
            AvatarKind::OtherUser => !prefs.are_user_avatars_hidden,
            AvatarKind::Room | AvatarKind::Space => !prefs.are_room_avatars_hidden,
        })
        .map(|image| image.uri);
    let sender_avatar_uris = state.messages.iter()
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

/// Returns what a notification says and shows for this message, or `None` if it was redacted.
///
/// The `edit` is the new content of the message's newest valid edit, if it has one.
pub(crate) fn get_message_content(
    event: &AnySyncMessageLikeEvent,
    edit: Option<&MessageType>,
    sender_name: &str,
) -> Option<(MessageBody, Option<MessageImage>)> {
    let body = get_message_body(event, edit, sender_name)?;
    Some((body, MessageImage::from_message(event, edit)))
}

/// Returns what a notification says for this message, or `None` if it was redacted.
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
        _ => "Sent a message".to_owned(),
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
    // A spoiler's plain body has the hidden text in it.
    if formatted.as_ref().is_some_and(|formatted| formatted.body.contains("data-mx-spoiler")) {
        return "Sent a spoiler".to_owned();
    }
    // We show what the timeline shows, since a plain body can have a mention's user ID or link
    // where the timeline shows a name, and Android offers to open those as web links.
    let html_text = formatted.as_ref()
        .filter(|formatted| formatted.format == MessageFormat::Html)
        .map(|formatted| get_html_text(&formatted.body));
    let text = match &html_text {
        Some(text) if !is_blank(text) => text.as_str(),
        _ => remove_plain_reply_fallback(body).trim(),
    };
    match text {
        text if is_blank(text) => "Sent a message".to_owned(),
        text if is_emote => format!("* {sender_name} {text}"),
        text => text.to_owned(),
    }
}

/// Returns the text that an HTML message body shows in the timeline, without its formatting.
///
/// A link shows only its text, so a user mention shows `@` and a name rather than a user ID or link.
fn get_html_text(html: &str) -> String {
    // The timeline shows what this leaves, which has no reply fallback and no deeply nested elements.
    let html = Html::parse(html);
    html.sanitize();
    let mut text = HtmlText::default();
    for node in html.children() {
        text.push_node(&node, false);
    }
    text.text
}

/// The plain text of some HTML, on the lines that the HTML shows it on.
#[derive(Default)]
struct HtmlText {
    text: String,
    /// What goes between the text so far and the next text.
    separator: Separator,
    /// The marker of the list item whose text comes next.
    list_marker: Option<String>,
    /// Whether the next text is a user mention's, which gets an `@` before it unless it has one.
    is_mention_next: bool,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
enum Separator {
    #[default]
    None,
    Space,
    LineBreak,
}

impl HtmlText {
    /// Adds the text that the given node shows, keeping its whitespace if it's `preformatted`.
    fn push_node(&mut self, node: &NodeRef, is_preformatted: bool) {
        if let Some(text) = node.as_text() {
            let text = text.borrow();
            if is_preformatted {
                for (i, line) in text.split('\n').enumerate() {
                    if i > 0 { self.separate(Separator::LineBreak) }
                    self.push_str(line);
                }
            } else {
                // HTML shows each run of whitespace as one space.
                for (i, word) in text.split(|c: char| c.is_ascii_whitespace()).enumerate() {
                    if i > 0 { self.separate(Separator::Space) }
                    self.push_str(word);
                }
            }
            return;
        }
        let Some(element) = node.as_element() else { return };
        let name = &*element.name.local;
        match name {
            "br" => return self.separate(Separator::LineBreak),
            // A custom emoji is an image whose alt text is its shortcode.
            "img" => return self.push_str(&get_attribute(element, "alt").unwrap_or_default()),
            _ => {}
        }
        let is_block = matches!(name,
            "p" | "div" | "pre" | "blockquote" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "ul" | "ol" | "li"
            | "hr" | "table" | "caption" | "tr" | "details" | "summary"
        );
        let is_mention = name == "a" && get_attribute(element, "href")
            .and_then(|href| utils::parse_matrix_link(&href))
            .is_some_and(|(id, _)| matches!(id, MatrixId::User(_)));
        if is_block { self.separate(Separator::LineBreak) }
        if name == "li" { self.list_marker = Some(get_list_marker(node)) }
        if is_mention { self.is_mention_next = true }
        for child in node.children() {
            self.push_node(&child, is_preformatted || name == "pre");
        }
        if name == "li" { self.list_marker = None }
        if is_mention { self.is_mention_next = false }
        if is_block {
            self.separate(Separator::LineBreak);
        } else if matches!(name, "td" | "th") {
            self.separate(Separator::Space);
        }
    }

    /// Puts at least the given separator before the next text.
    fn separate(&mut self, separator: Separator) {
        self.separator = self.separator.max(separator);
    }

    fn push_str(&mut self, s: &str) {
        if s.is_empty() { return }
        match mem::take(&mut self.separator) {
            _ if self.text.is_empty() => {}
            Separator::None => {}
            Separator::Space => self.text.push(' '),
            Separator::LineBreak => self.text.push('\n'),
        }
        if let Some(marker) = self.list_marker.take() {
            self.text.push_str(&marker);
        }
        if mem::take(&mut self.is_mention_next) && !s.starts_with('@') {
            self.text.push('@');
        }
        self.text.push_str(s);
    }
}

/// Returns what goes before a list item's text: its number in an ordered list, or else a bullet.
fn get_list_marker(item: &NodeRef) -> String {
    let parent = item.parent();
    let Some(list) = parent.as_ref().and_then(NodeRef::as_element).filter(|list| &*list.name.local == "ol") else {
        return "• ".to_owned();
    };
    let start = get_attribute(list, "start").and_then(|start| start.trim().parse::<i64>().ok()).unwrap_or(1);
    let num_items_before = iter::successors(item.prev_sibling(), NodeRef::prev_sibling)
        .filter(|node| node.as_element().is_some_and(|element| &*element.name.local == "li"))
        .count();
    format!("{}. ", start.saturating_add(num_items_before as i64))
}

fn get_attribute(element: &ElementData, name: &str) -> Option<String> {
    element.attrs.borrow().iter()
        .find(|attribute| &*attribute.name.local == name)
        .map(|attribute| attribute.value.to_string())
}

/// Returns whether `text` is blank the way the crate sees it, since it shows NULs as spaces.
fn is_blank(text: &str) -> bool {
    text.trim_matches(|c: char| c.is_whitespace() || c == '\0').is_empty()
}
