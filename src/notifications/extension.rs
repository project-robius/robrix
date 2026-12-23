//! What the notification service extension shows for each push: the notification Robrix would show for its event.
//!
//! It runs in a process of its own, with little time and memory, so it fetches just the one event with the SDK's
//! `NotificationClient`, and builds its notification from what Robrix saved and the same code Robrix builds its own with.

use std::time::Duration;
use anyhow::Context;
use makepad_widgets::{error, warning};
use matrix_sdk::{
    Client, Room, RoomState, config::RequestConfig, encryption::EncryptionSettings, serde_helpers::extract_thread_root,
    store::RoomLoadSettings,
};
use matrix_sdk_ui::notification_client::{NotificationClient, NotificationProcessSetup, NotificationStatus, RawNotificationEvent};
use robius_notifications::{MAX_CONVERSATION_MESSAGES, Notification, PushedNotification};
use ruma::{EventId, OwnedEventId, OwnedRoomId, OwnedUserId, RoomId, UserId, presence::PresenceState, push::Action};
use rustc_hash::FxHashSet;
use serde::Deserialize;
use tokio::{sync::oneshot, time::Instant};
use crate::{
    persistence::{
        self, FullSessionPersisted, SavedMessage, SavedNotificationsState, find_user_id_by_push_account_key,
        load_notifications_state, load_saved_app_prefs, most_recent_user_id,
    },
    push::record_test_push_arrival,
    sliding_sync::{TimelineKind, is_listed_joined_room},
};
use super::{
    NotificationKey, NotificationPrefs,
    avatars::get_or_fetch_avatar_files,
    images::get_images_dir,
    pipeline::{build_shown_message, get_notifying_message},
    pushed::{
        AppActivity, PushedBadge, PushedEvent, PushedShown, delete_pushed_event_files, get_active_notification_ids,
        get_marked_app_activity, load_pushed_events, save_pushed_event,
    },
    render::{
        NotificationFiles, ShownMessage, build_invites_notification, build_placeholder_notification, build_timeline_notification,
        get_avatar_uris, get_invite_details, is_room_noisy,
    },
    task::RenderKind,
};

/// The name the extension gives itself in the SDK's cross-process locks.
const PROCESS_NAME: &str = "nse";
/// How long a push can take before its placeholder shows, since the OS shows it as it came after about 30 seconds.
const PUSH_TIME_LIMIT: Duration = Duration::from_secs(24);
/// How long one request to the homeserver can take, since a push has little time.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
/// How long a notification waits for the avatars that aren't saved yet.
const AVATAR_FETCH_TIMEOUT: Duration = Duration::from_secs(3);

/// What we use of a push from a Matrix push gateway: the event it's about, and the account it's for.
#[derive(Deserialize)]
struct PushPayload {
    room_id: Option<OwnedRoomId>,
    event_id: Option<OwnedEventId>,
    /// The key of the account it's for, which Robrix puts into its APNs pushers' payload.
    robrix_account: Option<String>,
}

/// What a push shows.
enum Answer {
    /// This notification, along with the app badge, if it changes, and what Robrix takes over from it.
    Show { notification: Box<Notification>, badge: Option<u32>, pushed: Option<(OwnedUserId, PushedEvent)> },
    /// Nothing, since its event doesn't notify, or Robrix takes care of it.
    Hide,
    /// The placeholder, since we couldn't get its event, or what was pushed if there's no placeholder.
    Placeholder,
}

/// Shows what a push from the homeserver is about the way Robrix would, within the time the OS gives it,
/// which runs from `received_at`.
///
/// It shows a placeholder if it can't get the event in time, which goes once Robrix syncs.
pub(crate) async fn handle_pushed_notification(mut pushed: PushedNotification, received_at: Instant) {
    let (expiring_sender, expiring) = oneshot::channel();
    pushed.on_expiring(move || { let _ = expiring_sender.send(()); });
    let mut placeholder = None;
    let answer = tokio::select! {
        answer = get_answer(pushed.payload(), pushed.can_hide(), &mut placeholder) => answer.unwrap_or_else(|e| {
            error!("Couldn't show a push the way Robrix would: {e:#}");
            Answer::Placeholder
        }),
        () = tokio::time::sleep_until(received_at + PUSH_TIME_LIMIT) => {
            warning!("A push took too long.");
            Answer::Placeholder
        }
        Ok(()) = expiring => {
            warning!("The OS is giving up on a push.");
            Answer::Placeholder
        }
    };
    let show_placeholder = |pushed: PushedNotification| match placeholder {
        // If it can't show, what was pushed shows instead.
        Some(placeholder) => if let Err(e) = pushed.show(&placeholder) {
            error!("Couldn't show a push's placeholder: {e}");
        },
        None => pushed.show_original(),
    };
    match answer {
        Answer::Show { notification, badge, pushed: pushed_event } => {
            // Robrix takes over what we show, so it has to know before we show it.
            let saved_file = match pushed_event.map(|(user_id, pushed_event)| save_pushed_event(&user_id, &pushed_event)).transpose() {
                Ok(saved_file) => saved_file,
                Err(e) => {
                    error!("Couldn't save what a push shows, so its placeholder shows: {e:#}");
                    return show_placeholder(pushed);
                }
            };
            pushed.set_badge(badge);
            if let Err(e) = pushed.show(&notification) {
                // What was pushed shows instead, which Robrix has nothing to take over from.
                error!("Couldn't show a push's notification: {e}");
                if let Some(saved_file) = saved_file {
                    delete_pushed_event_files(vec![saved_file]).await;
                }
            }
        }
        Answer::Hide => pushed.hide(),
        Answer::Placeholder => show_placeholder(pushed),
    }
}

/// Returns what a push shows, and sets `placeholder` to what it shows if that takes too long or fails.
async fn get_answer(payload: &[u8], can_hide: bool, placeholder: &mut Option<Notification>) -> anyhow::Result<Answer> {
    let PushPayload { room_id, event_id, robrix_account } = serde_json::from_slice(payload).context("Couldn't parse the push")?;
    // Gateways only push events to us, so anything else has nothing more to show.
    let (Some(room_id), Some(event_id)) = (room_id, event_id) else { return Ok(Answer::Placeholder) };
    let app_activity = get_marked_app_activity();
    // Robrix's test push only has to say that it came, and whether the OS shows it anyway, so Robrix doesn't
    // show the test notification too.
    let is_shown = !can_hide && app_activity != Some(AppActivity::Active);
    if record_test_push_arrival(room_id.as_str(), event_id.as_str(), is_shown) { return Ok(Answer::Hide) }
    // While Robrix runs, it shows what it should itself. A push that we can't hide shows its message anyway,
    // which Robrix takes over.
    match app_activity {
        Some(AppActivity::Active) => return Ok(Answer::Hide),
        Some(AppActivity::Running) if can_hide => return Ok(Answer::Hide),
        Some(AppActivity::Running) | None => {}
    }
    // Pushers that Robrix set before pushes said which account they're for are the most recent account's.
    let user_id = match robrix_account {
        Some(key) => find_user_id_by_push_account_key(&key).await,
        None => most_recent_user_id().await,
    };
    // Without an account, it's a leftover push for one that logged out.
    let Some(user_id) = user_id else { return Ok(Answer::Hide) };
    let prefs = load_saved_app_prefs(&user_id).await.map_or_else(NotificationPrefs::default, |prefs| NotificationPrefs::from(&prefs));
    if !prefs.is_enabled { return Ok(Answer::Hide) }
    *placeholder = Some(build_placeholder_notification(&user_id, &room_id));
    let context = PushContext {
        saved: load_notifications_state(&user_id).await.unwrap_or_default(),
        pushed_events: load_pushed_events(&user_id).await.into_iter().filter_map(|(_, pushed)| pushed).collect(),
        active_ids: get_active_notification_ids().await,
        user_id,
        prefs,
    };
    context.get_answer(room_id, event_id, can_hide).await
}

/// What Robrix and earlier pushes left for a push to go by.
struct PushContext {
    user_id: OwnedUserId,
    prefs: NotificationPrefs,
    /// What Robrix saved last.
    saved: SavedNotificationsState,
    /// What earlier pushes showed that Robrix hasn't taken over yet, oldest first.
    pushed_events: Vec<PushedEvent>,
    /// The ids of the notifications showing now.
    active_ids: FxHashSet<String>,
}

impl PushContext {
    async fn get_answer(&self, room_id: OwnedRoomId, event_id: OwnedEventId, can_hide: bool) -> anyhow::Result<Answer> {
        let is_handled = self.saved.handled_events.get(&room_id).is_some_and(|events| events.contains(&event_id))
            || self.pushed_events.iter().any(|pushed| pushed.event_id == event_id);
        if is_handled {
            // Robrix or an earlier push already showed it or chose not to.
            if can_hide { return Ok(Answer::Hide) }
            let Some((timeline, shown_messages)) = self.get_notification_to_show_again(&room_id, &event_id) else { return Ok(Answer::Hide) };
            // The push has to show something, so it quietly takes the place of the newest message.
            let client = build_client(&self.user_id, &room_id).await?;
            let room = client.get_room(&room_id).filter(is_listed_joined_room).context("Robrix doesn't know the room")?;
            return self.answer_room(&client, &room, &timeline, shown_messages, None, false).await;
        }

        let client = build_client(&self.user_id, &room_id).await?;
        if let Some(room) = client.get_room(&room_id) && has_joined_successor(&client, &room).await { return Ok(Answer::Hide) }
        let notification_client = NotificationClient::new(client.clone(), NotificationProcessSetup::MultipleProcesses).await?;
        let item = match notification_client.get_notification(&room_id, &event_id).await? {
            NotificationStatus::Event(item) => *item,
            NotificationStatus::EventFilteredOut | NotificationStatus::EventRedacted => return Ok(Answer::Hide),
            NotificationStatus::EventNotFound => return Ok(Answer::Placeholder),
        };
        // The room as Robrix last synced it knows the most about it, while one it hasn't synced since
        // the user joined it, or was invited to it, is only in what the notification client just fetched.
        let saved_room = client.get_room(&room_id);
        let fetched_room = notification_client.get_room(&room_id);
        let raw_event = match item.raw_event {
            RawNotificationEvent::Timeline(raw_event) => raw_event,
            RawNotificationEvent::Invite(_) => {
                let Some(room) = fetched_room.or(saved_room) else { return Ok(Answer::Placeholder) };
                return self.answer_invite(&room, event_id).await;
            }
        };
        let room = match (saved_room, &fetched_room) {
            (Some(saved_room), _) if is_listed_joined_room(&saved_room) => saved_room,
            (_, Some(fetched_room)) if is_listed_joined_room(fetched_room) => fetched_room.clone(),
            _ => return Ok(Answer::Hide),
        };
        let Some(event) = get_notifying_message(&raw_event) else { return Ok(Answer::Hide) };
        // Without its push actions, all we know is that the homeserver says it notifies.
        let actions = item.actions.unwrap_or_else(|| vec![Action::Notify]);
        if !actions.iter().any(Action::should_notify) || client.is_user_ignored(event.sender()).await {
            return Ok(Answer::Hide);
        }
        // The sender may have joined since Robrix last synced the room.
        let profile_room = match &fetched_room {
            Some(fetched_room) if !matches!(room.get_member_no_sync(event.sender()).await, Ok(Some(_))) => fetched_room,
            _ => &room,
        };
        // The user may have changed the room's notification mode on another device since Robrix last synced.
        let is_room_noisy = is_room_noisy(fetched_room.as_ref().unwrap_or(&room), &self.prefs).await;
        let thread_root_event_id = extract_thread_root(&raw_event);
        let timeline = TimelineKind::new(room_id, thread_root_event_id.clone());
        let new_message = build_shown_message(profile_room, &event, thread_root_event_id, &actions, None).await;
        let Some(new_message) = new_message else { return Ok(Answer::Hide) };
        let shown_messages = self.get_shown_messages(&timeline);
        self.answer_room(&client, &room, &timeline, shown_messages, Some(new_message), is_room_noisy).await
    }

    /// Answers with the timeline's notification, with `new_message` after the messages it shows now if there's one,
    /// or else quietly with just those.
    async fn answer_room(
        &self,
        client: &Client,
        room: &Room,
        timeline: &TimelineKind,
        shown_messages: Vec<SavedMessage>,
        new_message: Option<(ShownMessage, Option<String>)>,
        is_room_noisy: bool,
    ) -> anyhow::Result<Answer> {
        let mut messages = Vec::with_capacity(shown_messages.len() + 1);
        let mut session_ids = Vec::with_capacity(shown_messages.len() + 1);
        let mut image_files = Vec::with_capacity(shown_messages.len() + 1);
        for saved in shown_messages {
            // An image Robrix saved still shows, but we don't fetch any, which would take too much memory.
            let image_file = saved.image_file.as_ref()
                .map(|file_name| get_images_dir().join(file_name))
                .filter(|path| self.prefs.is_content_shown && path.exists());
            let Some((message, session_id)) = ShownMessage::from_saved(saved) else { continue };
            if client.is_user_ignored(&message.sender_id).await { continue }
            messages.push(message);
            session_ids.push(session_id);
            image_files.push(image_file);
        }
        let render = if let Some((message, session_id)) = new_message {
            messages.push(message);
            session_ids.push(session_id);
            image_files.push(None);
            RenderKind::Alert
        } else {
            RenderKind::Quiet
        };
        let num_dropped = messages.len().saturating_sub(MAX_CONVERSATION_MESSAGES);
        messages.drain(..num_dropped);
        session_ids.drain(..num_dropped);
        image_files.drain(..num_dropped);

        let (room_avatar_uri, avatar_uris) = get_avatar_uris(room, &messages, &self.prefs).await;
        let avatar_files = get_or_fetch_avatar_files(client, &avatar_uris, AVATAR_FETCH_TIMEOUT).await;
        let files = NotificationFiles { room_avatar_uri: room_avatar_uri.as_ref(), avatar_files: &avatar_files, image_files: &image_files };
        let thread_root_event_id = timeline.thread_root_event_id().map(|root| &**root);
        let built = build_timeline_notification(room, thread_root_event_id, &messages, is_room_noisy, &self.prefs, &files, render).await;
        let Some((notification, _, shown_image_files)) = built else { return Ok(Answer::Hide) };
        // A quiet answer changes nothing that Robrix has to take over.
        if render == RenderKind::Quiet {
            return Ok(Answer::Show { notification: Box::new(notification), badge: None, pushed: None });
        }
        let Some(newest) = messages.last() else { return Ok(Answer::Hide) };
        let saved_messages = messages.iter()
            .zip(shown_image_files)
            .zip(session_ids)
            .map(|((message, image_file), session_id)| message.to_saved(image_file, session_id))
            .collect();
        let room_id = room.room_id();
        let pushed = PushedEvent {
            room_id: room_id.to_owned(),
            event_id: newest.event_id.clone(),
            shown: PushedShown::Room { messages: saved_messages },
        };
        let mut badge = self.get_badge();
        badge.rooms.insert(room_id.to_owned());
        Ok(Answer::Show { notification: Box::new(notification), badge: Some(badge.get_count()), pushed: Some((self.user_id.clone(), pushed)) })
    }

    /// Answers with the invites notification, for an invite to `room` that Robrix doesn't know of yet.
    async fn answer_invite(&self, room: &Room, event_id: OwnedEventId) -> anyhow::Result<Answer> {
        let room_id = room.room_id();
        let mut badge = self.get_badge();
        if room.state() != RoomState::Invited || badge.invites.contains(room_id) { return Ok(Answer::Hide) }
        // Someone the user ignores sent it.
        let Some(details) = get_invite_details(room).await else { return Ok(Answer::Hide) };
        let pushed_invites = self.pushed_events.iter().filter(|pushed| matches!(pushed.shown, PushedShown::Invite));
        // The invites notification lists the ones the user hasn't seen.
        let unseen_invites: FxHashSet<&RoomId> = self.saved.invites.iter()
            .filter(|(_, is_seen)| !is_seen)
            .map(|(invited_room_id, _)| &**invited_room_id)
            .chain(pushed_invites.map(|pushed| &*pushed.room_id))
            .chain([room_id])
            .collect();
        let notification = build_invites_notification(&self.user_id, unseen_invites.len(), &details, RenderKind::Alert);
        let pushed = PushedEvent { room_id: room_id.to_owned(), event_id, shown: PushedShown::Invite };
        badge.invites.insert(room_id.to_owned());
        Ok(Answer::Show { notification: Box::new(notification), badge: Some(badge.get_count()), pushed: Some((self.user_id.clone(), pushed)) })
    }

    /// Returns what the app badge counts now, where a room that only an earlier push showed counts
    /// while one of its notifications shows, since the user may have marked it as read from there.
    fn get_badge(&self) -> PushedBadge {
        let mut badge = PushedBadge::new(&self.saved, &self.pushed_events);
        badge.rooms.retain(|room_id| self.saved.badge_rooms.contains(room_id) || !self.get_shown_timelines(room_id).is_empty());
        badge
    }

    /// Returns the timelines of the room whose notifications show now.
    fn get_shown_timelines(&self, room_id: &RoomId) -> Vec<TimelineKind> {
        self.active_ids.iter()
            .filter_map(|id| NotificationKey::from_notification_id(id))
            .filter(|key| key.user_id() == self.user_id && key.room_id() == Some(room_id))
            .filter_map(|key| key.timeline())
            .collect()
    }

    /// Returns the timeline and messages of the notification that a push about the room's handled event `event_id`
    /// shows again, which is the one that shows that event, or else another of the room's that shows now.
    fn get_notification_to_show_again(&self, room_id: &RoomId, event_id: &EventId) -> Option<(TimelineKind, Vec<SavedMessage>)> {
        let shown_notifications: Vec<(TimelineKind, Vec<SavedMessage>)> = self.get_shown_timelines(room_id).into_iter()
            .map(|timeline| {
                let messages = self.get_shown_messages(&timeline);
                (timeline, messages)
            })
            .filter(|(_, messages)| !messages.is_empty())
            .collect();
        let index = shown_notifications.iter()
            .position(|(_, messages)| messages.iter().any(|message| message.event_id == event_id))
            .unwrap_or(0);
        shown_notifications.into_iter().nth(index)
    }

    /// Returns the messages the timeline's notification shows now, oldest first: what the newest push showed there,
    /// or else what Robrix last showed there, or none if it isn't showing.
    fn get_shown_messages(&self, timeline: &TimelineKind) -> Vec<SavedMessage> {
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
///
/// The client may not have loaded the newer one, so this goes by what Robrix saved.
async fn has_joined_successor(client: &Client, room: &Room) -> bool {
    let Some(successor) = room.successor_room() else { return false };
    client.state_store().get_room_infos(&RoomLoadSettings::One(successor.room_id)).await
        .is_ok_and(|rooms| rooms.iter().any(|room| matches!(room.state(), RoomState::Joined | RoomState::Left | RoomState::Banned)))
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
            .request_config(RequestConfig::new().timeout(REQUEST_TIMEOUT).retry_limit(2).max_retry_time(REQUEST_TIMEOUT))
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
