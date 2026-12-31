//! The `NotificationsTask`, which owns every notification a session shows.
//!
//! One runs per session from its first UI on, and each later UI in the same process takes it over.

use std::{fmt::Display, mem, path::PathBuf, pin::pin, sync::Arc, time::{Duration, SystemTime}};
use futures_util::{StreamExt, stream};
use makepad_widgets::{Cx, error, log};
use matrix_sdk::{
    Client, Room, RoomState,
    deserialized_responses::RawAnySyncOrStrippedTimelineEvent,
    event_cache::{RedecryptorReport, RoomEventCacheGenericUpdate},
    event_handler::{EventHandlerDropGuard, SyncEvent},
    serde_helpers::extract_timestamp,
    sync::{Notification as SyncNotification, RoomUpdates},
};
use matrix_sdk_base::{RoomInfoNotableUpdate, RoomInfoNotableUpdateReasons};
use matrix_sdk_ui::{
    RoomListService,
    room_list_service::{ALL_ROOMS_DEFAULT_GROWING_BATCH_SIZE, RoomList, RoomListLoadingState, State as RoomListState},
};
use robius_notifications::{Error as NotificationsError, NotificationSettings, PermissionOptions, SettingsScope};
use ruma::{
    MilliSecondsSinceUnixEpoch, OwnedEventId, OwnedRoomId, OwnedUserId, RoomId,
    events::{
        RoomAccountDataEvent,
        media_preview_config::{MediaPreviewConfigEventContent, UnstableMediaPreviewConfigEventContent},
        receipt::{ReceiptType, SyncReceiptEvent},
        room::{
            encrypted::{EncryptedEventScheme, OriginalSyncRoomEncryptedEvent, Relation as EncryptedRelation},
            join_rules::SyncRoomJoinRulesEvent,
        },
    },
};
use rustc_hash::{FxHashMap, FxHashSet};
use serde::de::DeserializeOwned;
use tokio::{
    sync::{broadcast::{self, error::{RecvError, TryRecvError}}, mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel}, oneshot},
    task::{JoinHandle, JoinSet},
    time::{Instant, sleep_until},
};
use crate::{
    app::AppStateAction,
    is_app_data_shared,
    persistence::{self, SavedMessage, delete_notifications_state, load_notifications_state},
    room::BasicRoomDetails,
    settings::app_preferences::AutoShowMedia,
    sliding_sync::{TimelineKind, has_unread_notifying_messages, is_listed_joined_room},
    system_tray::SystemTrayAction,
    utils::RoomNameId,
};
use super::{
    ExecutorRequest, ExecutorSender, NotificationKey, NotificationPrefs, NotificationsAction, NotificationsRequest,
    NotificationsRequestSender, NotificationsTask, PermissionState, ReadTargets, RoomToOpen, SessionEnd, TappedTimeline,
    VisibleScreens,
    avatars::{AvatarCache, delete_avatar_files, get_avatars_dir},
    gaps::Gaps,
    handled::{HandledEvents, get_login_history},
    images::{ImageCache, delete_image_files},
    levels::recheck_unread_messages_on_changes,
    pipeline::{Candidate, Invites, UndecryptedEvent},
    push_work::PushWork,
    pushed::{ShowMarker, delete_pushed_events},
    read_state::ThreadWatchers,
    render::ShownMessage,
    status::show_reply_update,
    unsent_messages::{get_queued_edits, is_message_deleted},
};

/// How long we can wait for the messages that an earlier run's notifications showed if only the homeserver still has them.
const RESTORE_TIME_LIMIT: Duration = Duration::from_secs(5);
/// How long after we posted a notification, or last asked which ones still show, we ask the OS whether it still does.
const SHOWN_CHECK_INTERVAL: Duration = Duration::from_secs(5);

/// Spawns this session's notifications task, returning once it's ready for the first sync.
pub(crate) async fn spawn_notifications_task(
    client: &Client,
    room_list_service: Arc<RoomListService>,
    executor: &ExecutorSender,
    is_account_switch: bool,
) -> NotificationsTask {
    let (request_sender, request_receiver) = unbounded_channel();
    let requests = NotificationsRequestSender(request_sender);
    let (ready_sender, ready) = oneshot::channel();
    let join_handle = tokio::spawn(run_notifications_task(
        client.clone(),
        room_list_service,
        executor.clone(),
        is_account_switch,
        requests.clone(),
        request_receiver,
        ready_sender,
    ));
    // The task subscribes to everything first, so it can't miss anything in the first sync.
    let _ = ready.await;
    NotificationsTask { join_handle, requests }
}

pub(crate) struct NotificationsTaskState {
    pub client: Client,
    pub own_user_id: OwnedUserId,
    pub executor: ExecutorSender,
    /// Where crate callbacks send their answers back into the loop.
    pub crate_answers: UnboundedSender<CrateAnswer>,
    pub prefs: Option<NotificationPrefs>,
    /// Where the account's media preview config shows others' images right away, if it has that setting.
    pub account_auto_show_media: Option<AutoShowMedia>,
    /// Whether a UI is attached and has told us what it shows.
    pub is_ui_attached: bool,
    pub is_app_active: bool,
    pub visible: VisibleScreens,
    /// The notification of each timeline with new messages: a room's main timeline, or a thread,
    /// which is a conversation of its own.
    pub timelines: FxHashMap<TimelineKind, TimelineNotification>,
    /// What each timeline's notification showed when it was last posted, so a later run can tell once it's read.
    pub posted_events: FxHashMap<TimelineKind, ReadTargets>,
    /// The messages each timeline's notification showed when it was last posted, so a later run can show them again.
    pub posted_messages: FxHashMap<TimelineKind, Vec<SavedMessage>>,
    pub has_unsaved_posted_events: bool,
    /// How many times we posted each notification without an answer yet, since the OS can take a while when there are many.
    /// What an earlier run posted never gets one, so we post that again when we take it over.
    pub unconfirmed_posts: FxHashMap<NotificationKey, usize>,
    pub waiting: FxHashMap<OwnedRoomId, Vec<Candidate>>,
    /// The events we couldn't decrypt yet, in case they notify once their room keys arrive.
    /// The key is a room ID, and the value is that room's undecrypted events, by event ID.
    pub undecrypted: FxHashMap<OwnedRoomId, FxHashMap<OwnedEventId, UndecryptedEvent>>,
    pub invites: Invites,
    pub handled: HandledEvents,
    pub gaps: Gaps,
    pub badge: BadgeCount,
    /// When we last asked the OS which notifications still show.
    last_shown_check: Option<Instant>,
    pub avatars: AvatarCache,
    pub images: ImageCache,
    /// How many of our shows the crate hasn't answered yet, which may still read the image files they name.
    pub num_pending_shows: usize,
    pub thread_watchers: ThreadWatchers,
    pub status_notices: FxHashMap<OwnedRoomId, Vec<NotificationKey>>,
    /// The rooms we've had an update for, since a room's first update can be the user joining it.
    pub updated_rooms: FxHashSet<OwnedRoomId>,
    pub permission: PermissionState,
    pub is_available: bool,
    pub has_seen_first_sync: bool,
    /// The ids of the notifications an earlier run left showing, until the initial sync is done and we take them over.
    pub surviving_ids: Option<Vec<String>>,
    /// The background write of the saved state, while it runs.
    pub state_write: Option<JoinHandle<()>>,
    /// The pushes we're handling, which let us judge and show new messages without a UI.
    pub push_works: Vec<PushWork>,
    /// Until when those wait for the room keys of new messages, if we're missing any.
    pub room_key_deadline: Option<Instant>,
    /// The rooms list's state after each sync response that we haven't handled yet.
    new_sync_responses: UnboundedReceiver<RoomListState>,
    /// How many sync responses we've handled.
    pub num_sync_responses: u64,
    /// How many of those brought us up to date in every room.
    pub num_full_syncs: u64,
    /// The rooms list, which knows how many rooms the homeserver has for us.
    all_rooms: Option<RoomList>,
    /// How many rooms of that list the sync responses covered since syncing last started.
    num_synced_rooms: u32,
    /// Whether a placeholder may be showing, from us, an earlier run or the notification service extension,
    /// which the next sync response takes down.
    pub may_have_placeholder: bool,
    /// When a notification last made a sound for messages from while we were closed or offline.
    pub last_catch_up_time: Option<SystemTime>,
    /// The files of the pushed events we took over, which go once the state they went into is saved.
    pub pushed_event_files: Vec<PathBuf>,
    /// This task's own request sender, which each new UI gets.
    requests: NotificationsRequestSender,
    /// Whether we told a new UI about this task and wait for it to say what it shows.
    is_waiting_for_ui: bool,
    /// Whether the waiting candidates can be judged now, after a UI attached, the first sync came in,
    /// we took over what an earlier run left showing, or a push came.
    pub should_judge_waiting_candidates: bool,
    /// Whether the room list service started running, a sync or more after the first sync (`has_seen_first_sync`).
    pub is_initial_sync_done: bool,
    has_requested_permission: bool,
    has_permission_answer: bool,
    has_session_ended: bool,
}

/// An answer from a crate callback, sent back into the task's loop.
pub(crate) enum CrateAnswer {
    Shown { key: NotificationKey, render: RenderKind, result: robius_notifications::Result<()> },
    /// The notifications an earlier run left showing.
    ActiveIds(robius_notifications::Result<Vec<String>>),
    /// The notifications that still showed when we asked at `asked_at`.
    StillShown { asked_at: Instant, result: robius_notifications::Result<Vec<String>> },
    Permission(robius_notifications::Result<bool>),
    Settings(robius_notifications::Result<NotificationSettings>),
}

/// The notification of a timeline's new messages.
pub(crate) struct TimelineNotification {
    /// Oldest first, in the timeline's order.
    pub messages: Vec<ShownMessage>,
    pub kind: NotificationKind,
    pub needs_render: bool,
    /// Whether it needs a render after the next sync, which says whether the user already read some of it on another device.
    /// Until then, it stays the way the notification service extension left it.
    pub needs_render_after_sync: bool,
    /// Whether its next render shows it again even if it's gone, like after an action took it down.
    pub needs_repost: bool,
    /// When its next render stops waiting for the avatars and images it needs that aren't saved yet.
    pub media_deadline: Option<Instant>,
    /// Whether a message its notification showed went away since, so its next render doesn't wait for avatars or images.
    pub has_removed_posted_messages: bool,
    /// When we last posted it, or found that an earlier run or the notification service extension did.
    pub posted_at: Instant,
    /// Whether the OS says that it doesn't show anymore. Apple's systems don't tell us when the user dismisses one.
    pub is_gone: bool,
}

impl TimelineNotification {
    pub(crate) fn new(kind: NotificationKind) -> Self {
        Self {
            messages: Vec::new(),
            kind,
            needs_render: false,
            needs_render_after_sync: false,
            needs_repost: false,
            media_deadline: None,
            has_removed_posted_messages: false,
            posted_at: Instant::now(),
            is_gone: false,
        }
    }
}

/// Where a timeline's shown notification came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NotificationKind {
    /// Built from messages this task judged, or that an earlier run showed.
    Live,
    /// Left over from an earlier run, with no known messages.
    Legacy,
    /// The user replied from it; it waits for the next message.
    Replied,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RenderKind {
    Alert,
    /// Alerts too, but only makes a sound for a DM, a mention, or a keyword, since we're catching up on many timelines
    /// at once, and one of them just made a sound.
    CatchUp,
    /// Only updates a notification that's still showing, without alerting.
    Quiet,
    /// Updates a notification that's still showing without alerting, or else shows it again silently.
    Repost,
}

/// What the app badge counts: rooms with unread notifications, unread mentions in threads, or a notification up,
/// plus pending invites.
#[derive(Default)]
pub(crate) struct BadgeCount {
    /// The joined rooms it counts.
    pub rooms: FxHashSet<OwnedRoomId>,
    /// The count we last gave the OS.
    shown_count: Option<u32>,
    pub has_unsaved_changes: bool,
}

impl BadgeCount {
    pub(crate) fn new(rooms: FxHashSet<OwnedRoomId>) -> Self {
        Self { rooms, shown_count: None, has_unsaved_changes: false }
    }

    /// Returns the count the OS shows with this many pending invites, which is 0 while notifications are off.
    pub(crate) fn get_count(&self, num_invites: usize, is_enabled: bool) -> u32 {
        if is_enabled { (self.rooms.len() + num_invites) as u32 } else { 0 }
    }

    /// Stops counting the room.
    pub(crate) fn remove_room(&mut self, room_id: &RoomId) {
        self.has_unsaved_changes |= self.rooms.remove(room_id);
    }
}

/// Sets up this session's notifications, tells `spawn_notifications_task` it's ready,
/// and then handles every input until the session ends.
async fn run_notifications_task(
    client: Client,
    room_list_service: Arc<RoomListService>,
    executor: ExecutorSender,
    is_account_switch: bool,
    requests: NotificationsRequestSender,
    mut request_receiver: UnboundedReceiver<NotificationsRequest>,
    ready: oneshot::Sender<()>,
) {
    let Some(own_user_id) = client.user_id().map(ToOwned::to_owned) else {
        error!("BUG: started the notifications task for a client that isn't logged in.");
        return;
    };

    // Both handlers send into this task's own channel, so an older client's handlers can't reach a newer session.
    let (candidate_sender, mut candidates) = unbounded_channel();
    client.register_notification_handler({
        let candidate_sender = candidate_sender.clone();
        move |notification: SyncNotification, room: Room, _client: Client| {
            let _ = candidate_sender.send(Candidate::Notified {
                room,
                event: notification.event,
                actions: notification.actions,
                is_newly_decrypted: false,
            });
            std::future::ready(())
        }
    }).await;
    let undecrypted_handler = client.add_event_handler(move |event: OriginalSyncRoomEncryptedEvent, room: Room| {
        // Edits and reactions never notify on their own.
        if let EncryptedEventScheme::MegolmV1AesSha2(content) = &event.content.scheme
            && !matches!(event.content.relates_to, Some(EncryptedRelation::Replacement(_) | EncryptedRelation::Annotation(_)))
        {
            let thread_root_event_id = match &event.content.relates_to {
                Some(EncryptedRelation::Thread(thread)) => Some(thread.event_id.clone()),
                _ => None,
            };
            let _ = candidate_sender.send(Candidate::Undecrypted {
                room,
                event_id: event.event_id.clone(),
                session_id: content.session_id.clone(),
                thread_root_event_id,
            });
        }
        std::future::ready(())
    });
    let _undecrypted_handler_guard = client.event_handler_drop_guard(undecrypted_handler);
    // Notable updates only come for receipts that change the room's unread state,
    // but any of the user's own receipts can mark shown messages as read, so we re-check on each one.
    let (own_receipt_sender, mut own_receipt_rooms) = unbounded_channel();
    let own_receipt_handler = client.add_event_handler(move |event: SyncReceiptEvent, room: Room| {
        if [ReceiptType::Read, ReceiptType::ReadPrivate].into_iter().any(|receipt_type| event.content.user_receipt(room.own_user_id(), receipt_type).is_some()) {
            let _ = own_receipt_sender.send(room.room_id().to_owned());
        }
        std::future::ready(())
    });
    let _own_receipt_handler_guard = client.event_handler_drop_guard(own_receipt_handler);
    let mut room_updates = client.subscribe_to_all_room_updates();
    // A room's join rule and the user's media preview config for it decide whether its notification shows others' images.
    let (media_rules_sender, mut media_rules_rooms) = unbounded_channel();
    let _media_rules_handler_guards = [
        send_room_ids_of::<SyncRoomJoinRulesEvent>(&client, &media_rules_sender),
        send_room_ids_of::<RoomAccountDataEvent<MediaPreviewConfigEventContent>>(&client, &media_rules_sender),
        send_room_ids_of::<RoomAccountDataEvent<UnstableMediaPreviewConfigEventContent>>(&client, &media_rules_sender),
    ];

    let mut notable_updates = client.room_info_notable_update_receiver();
    let Some(event_cache) = client.event_cache() else {
        error!("BUG: started the notifications task for a client without an event cache.");
        return;
    };
    let mut generic_updates = event_cache.subscribe_to_room_generic_updates();
    let mut decryption_reports = pin!(event_cache.subscribe_to_decryption_reports());
    let mut ignored_users = client.subscribe_to_ignore_user_list_changes();
    let new_sync_responses = watch_sync_responses(&room_list_service);
    // A UI puts the account's media preview config in the prefs only once it loads it, so until then
    // the saved prefs could show images that the user hid on another device.
    let (account_auto_show_media, mut media_preview_configs) = match client.account().observe_media_preview_config().await {
        Ok((config, configs)) => (config.map(|config| config.media_previews.unwrap_or_default().into()), configs.boxed()),
        Err(e) => {
            error!("Couldn't observe the media preview config of {own_user_id}, so notifications show no images: {e}");
            (Some(AutoShowMedia::Never), stream::pending().boxed())
        }
    };

    let mut saved = load_notifications_state(&own_user_id).await;
    let login_history = saved.as_ref().and_then(|saved| get_login_history(&client, saved));
    if login_history.is_none() && let Some(saved) = &mut saved {
        // These are from an earlier login, and what came before the new one isn't news.
        saved.last_sync_time = None;
        saved.gaps.clear();
    }
    let last_sync_time = saved.as_ref().and_then(|saved| saved.last_sync_time);
    let known_until = last_sync_time.or(login_history.as_ref().and_then(|login_history| login_history.until));
    let unconfirmed_posts = saved.iter()
        .flat_map(|saved| &saved.unconfirmed_ids)
        .filter_map(|id| Some((NotificationKey::from_notification_id(id)?, 1)))
        .collect();
    let gaps = Gaps::new(&client, saved.as_mut().map(|saved| mem::take(&mut saved.gaps)).unwrap_or_default(), known_until);
    let (handled_events, badge, invites, posted_events, posted_messages) = match saved {
        Some(saved) => {
            let (posted_events, posted_messages) = (saved.get_posted_events(), saved.get_posted_messages());
            (saved.handled_events, BadgeCount::new(saved.badge_rooms), Invites::new(saved.invites), posted_events, posted_messages)
        }
        None => Default::default(),
    };
    let (crate_answer_sender, mut crate_answers) = unbounded_channel();
    let mut state = NotificationsTaskState {
        client: client.clone(),
        own_user_id,
        executor,
        crate_answers: crate_answer_sender,
        prefs: None,
        account_auto_show_media,
        is_ui_attached: false,
        is_app_active: false,
        visible: VisibleScreens::default(),
        timelines: FxHashMap::default(),
        posted_events,
        posted_messages,
        has_unsaved_posted_events: false,
        unconfirmed_posts,
        waiting: FxHashMap::default(),
        undecrypted: FxHashMap::default(),
        invites,
        handled: HandledEvents::new(handled_events, last_sync_time, login_history),
        gaps,
        badge,
        last_shown_check: None,
        avatars: AvatarCache::default(),
        images: ImageCache::default(),
        num_pending_shows: 0,
        thread_watchers: ThreadWatchers::default(),
        status_notices: FxHashMap::default(),
        updated_rooms: FxHashSet::default(),
        permission: PermissionState::Unknown,
        is_available: true,
        has_seen_first_sync: false,
        surviving_ids: None,
        state_write: None,
        push_works: Vec::new(),
        room_key_deadline: None,
        new_sync_responses,
        num_sync_responses: 0,
        num_full_syncs: 0,
        all_rooms: room_list_service.all_rooms().await.ok(),
        num_synced_rooms: 0,
        may_have_placeholder: true,
        last_catch_up_time: None,
        pushed_event_files: Vec::new(),
        requests,
        is_waiting_for_ui: true,
        should_judge_waiting_candidates: false,
        is_initial_sync_done: false,
        has_requested_permission: false,
        has_permission_answer: false,
        has_session_ended: false,
    };
    // Invites we already knew about never alert. After a fresh login, that's the ones pending at the first sync.
    if !state.handled.is_waiting_for_first_sync() {
        state.invites.add_known_invites(&client).await;
    }
    // What the notification service extension showed while we weren't running joins what we saved.
    state.import_pushed_events().await;
    if is_account_switch {
        // The old account's notifications are still up if its token expired before its notifications task started.
        state.handle_crate_result(robius_notifications::cancel_all());
        state.handle_crate_result(robius_notifications::remove_all_conversations());
        delete_avatar_files().await;
        delete_image_files().await;
    }
    persistence::remove_leftover_temp_files(&get_avatars_dir()).await;
    state.keep_posted_image_files().await;
    let crate_answers_sender = state.crate_answers.clone();
    tokio::spawn(async move {
        ShowMarker::wait_until_gone().await;
        let answer_sender = crate_answers_sender.clone();
        let result = robius_notifications::get_active_notification_ids(move |result| {
            let _ = answer_sender.send(CrateAnswer::ActiveIds(result));
        });
        if let Err(error) = result {
            let _ = crate_answers_sender.send(CrateAnswer::ActiveIds(Err(error)));
        }
    });
    // This stops once the set is dropped.
    let mut background_tasks = JoinSet::new();
    background_tasks.spawn(recheck_unread_messages_on_changes(client));
    let _ = state.executor.send(ExecutorRequest::SetNotificationsTask(Some(state.requests.clone())));
    state.post_task_started();
    let _ = ready.send(());

    loop {
        let media_deadline = state.timelines.values().filter_map(|notification| notification.media_deadline).min();
        let push_deadline = state.get_push_deadline();
        let state_write = &mut state.state_write;
        tokio::select! {
            Some(request) = request_receiver.recv() => state.handle_request(request).await,
            Some(candidate) = candidates.recv() => {
                state.handle_room_updates(&mut room_updates);
                state.judge_candidate(candidate).await;
            }
            updates = room_updates.recv() => {
                if matches!(updates, Err(RecvError::Closed)) { break }
                state.handle_room_update(updates);
            }
            Some(loaded_gap) = state.gaps.next_loaded() => state.on_gap_loaded(loaded_gap).await,
            Some(room_id) = own_receipt_rooms.recv() => state.on_own_receipt_received(&room_id).await,
            Some(room_id) = media_rules_rooms.recv() => state.on_room_media_rules_changed(&room_id).await,
            update = notable_updates.recv() => {
                if matches!(update, Err(RecvError::Closed)) { break }
                state.handle_notable_update(update).await;
            }
            update = generic_updates.recv() => {
                if matches!(update, Err(RecvError::Closed)) { break }
                state.handle_generic_update(update).await;
            }
            Some(report) = decryption_reports.next() => {
                // Missing reports is like the SDK missing room keys, so it's handled the same way.
                state.on_decryption_report(report.unwrap_or(RedecryptorReport::Lagging)).await;
            }
            Some(ignored_user_ids) = ignored_users.next() => state.on_ignored_users_changed(&ignored_user_ids).await,
            Some(list_state) = state.new_sync_responses.recv() => {
                // Each sync sends its candidates before its new state, so they're all here already.
                state.judge_new_candidates(&mut candidates, &mut room_updates).await;
                state.on_sync_response(&list_state);
                state.remove_placeholders();
                if !state.is_initial_sync_done {
                    if matches!(list_state, RoomListState::SettingUp | RoomListState::Running) && !state.has_seen_first_sync {
                        state.on_first_sync().await;
                    }
                    // Taking over what an earlier run left showing waits for this, so startup stays light.
                    if matches!(list_state, RoomListState::Running) {
                        state.is_initial_sync_done = true;
                        state.reconcile_surviving_notifications().await;
                    }
                }
            }
            Some(answer) = crate_answers.recv() => state.handle_crate_answer(answer).await,
            Some(change) = state.thread_watchers.next_change() => state.on_watched_thread_changed(change).await,
            // Saves the avatar, then re-renders the notifications that can show it now.
            Some(fetched_avatar) = state.avatars.next_fetched_avatar() => {
                for room_id in state.avatars.save_fetched_avatar(fetched_avatar).await {
                    state.mark_room_for_render(&room_id);
                }
            }
            // Saves the image if a notification still shows it, then re-renders the notifications that can show it now.
            Some(fetched_image) = state.images.next_fetched_image() => state.on_image_fetched(fetched_image).await,
            // The user may have hidden or shown images on another device.
            Some(config) = media_preview_configs.next() => state.on_media_preview_config_changed(config),
            // A room that waited long enough for its avatars and images shows without the ones that aren't saved yet.
            _ = async { if let Some(deadline) = media_deadline { sleep_until(deadline).await } }, if media_deadline.is_some() => {}
            // A push whose time is up ends at the end of this pass.
            _ = async { if let Some(deadline) = push_deadline { sleep_until(deadline).await } }, if push_deadline.is_some() => {}
            _ = async { if let Some(write) = state_write { let _ = write.await; } }, if state_write.is_some() => {
                state.state_write = None;
            }
        }
        if state.has_session_ended { return }

        // While Robrix isn't active, the notification service extension shows pushes, which we take over
        // before we judge their events, unless the files we took over last are still being deleted.
        if state.is_extension_active() && state.state_write.is_none() {
            state.import_pushed_events().await;
        }
        // Whatever else already arrived goes into this pass too, so a burst renders each room just once.
        while let Ok(request) = request_receiver.try_recv() {
            state.handle_request(request).await;
            if state.has_session_ended { return }
        }
        state.judge_new_candidates(&mut candidates, &mut room_updates).await;
        while let Some(update) = try_recv_ready(&mut generic_updates) {
            state.handle_generic_update(update).await;
        }
        while let Some(update) = try_recv_ready(&mut notable_updates) {
            state.handle_notable_update(update).await;
        }
        while let Ok(room_id) = own_receipt_rooms.try_recv() {
            state.on_own_receipt_received(&room_id).await;
        }
        while let Ok(room_id) = media_rules_rooms.try_recv() {
            state.on_room_media_rules_changed(&room_id).await;
        }

        if mem::take(&mut state.should_judge_waiting_candidates) {
            state.judge_waiting_candidates().await;
        }
        state.check_pushed_events().await;
        state.load_gaps().await;
        state.render_pending_notifications(true).await;
        state.delete_unused_images().await;
        state.check_counted_notifications();
        state.apply_badge();
        // A UI tells us when to save, but without one, or while it's inactive (e.g., its window is closed),
        // the OS can stop us at any time. The notification service extension also goes by what we saved,
        // even after a crash.
        if !state.is_ui_attached || !state.is_app_active || state.is_extension_active() || state.has_unsaved_posted_events {
            state.save_state_if_changed();
        }
        state.update_push_works().await;
    }
    error!("BUG: the notifications task of {} stopped getting its client's updates.", state.own_user_id);
}

/// Returns the state that each sync response puts the rooms list in, also when it's the same as before.
///
/// The SDK only keeps the newest state, so we'd miss some while we're busy if we didn't queue them.
fn watch_sync_responses(room_list_service: &RoomListService) -> UnboundedReceiver<RoomListState> {
    let mut list_states = room_list_service.state();
    let (sender, receiver) = unbounded_channel();
    tokio::spawn(async move {
        while let Some(list_state) = list_states.next().await {
            let is_response = matches!(list_state, RoomListState::SettingUp | RoomListState::Recovering | RoomListState::Running);
            if is_response && sender.send(list_state).is_err() { return }
        }
    });
    receiver
}

impl NotificationsTaskState {
    async fn handle_request(&mut self, request: NotificationsRequest) {
        match request {
            NotificationsRequest::SetPrefs(prefs) => {
                let _ = self.executor.send(ExecutorRequest::SetPrefs(prefs.clone()));
                self.on_prefs_changed(prefs);
                self.request_permission_if_needed();
            }
            NotificationsRequest::UiReady { is_app_active, is_in_foreground, visible } => {
                // A UI that's already gone can still have this on its way to us.
                if !self.is_ui_attached && !self.is_waiting_for_ui { return }
                self.import_pushed_events().await;
                if mem::take(&mut self.is_waiting_for_ui) {
                    self.is_ui_attached = true;
                    self.should_judge_waiting_candidates = true;
                }
                self.on_visible_screens_changed(visible);
                self.handle_app_active_changed(is_app_active).await;
                let _ = self.executor.send(ExecutorRequest::SetInForeground { is_in_foreground, hold: None });
            }
            NotificationsRequest::SetAppActive { is_app_active } => {
                if is_app_active {
                    self.import_pushed_events().await;
                }
                if self.is_ui_attached {
                    self.handle_app_active_changed(is_app_active).await;
                }
            }
            NotificationsRequest::SetInForeground { is_in_foreground, hold } => {
                let _ = self.executor.send(ExecutorRequest::SetInForeground { is_in_foreground, hold });
            }
            NotificationsRequest::SetVisibleScreens(visible) => {
                if self.is_ui_attached {
                    self.on_visible_screens_changed(visible);
                }
            }
            NotificationsRequest::RequestPermission => self.request_permission(),
            NotificationsRequest::CheckPermission => {
                // Until the user answers our request, the system reports the permission as denied.
                if !self.has_permission_answer || !self.is_available { return }
                let crate_answers = self.crate_answers.clone();
                let result = robius_notifications::get_notification_settings(SettingsScope::App, move |result| {
                    let _ = crate_answers.send(CrateAnswer::Settings(result));
                });
                self.handle_crate_result(result);
            }
            NotificationsRequest::ImportPushed => {
                // The notification service extension may have changed the badge meanwhile, even back to the count we last set.
                self.badge.shown_count = None;
                self.import_pushed_events().await;
            }
            NotificationsRequest::OpenRoom(room_to_open) => {
                // A tap can be on what the notification service extension showed.
                self.import_pushed_events().await;
                let is_joined_room = |room: &Room| room.state() == RoomState::Joined && !room.is_space();
                let room = self.client.get_room(&room_to_open.room_id)
                    .filter(|room| is_joined_room(room) || room.state() == RoomState::Invited);
                let Some(room) = room else {
                    Cx::post_action(NotificationsAction::OpenOnceLoaded(room_to_open));
                    return;
                };
                let RoomToOpen { room_id, thread_root_event_id, timeline_event_id, is_notification_tap } = room_to_open;
                let destination_room = BasicRoomDetails::Name(RoomNameId::from_room(&room).await);
                // We post the tap before navigating, so the UI can forget it if that navigation gets dropped.
                if is_joined_room(&room) && is_notification_tap {
                    let timeline_kind = match thread_root_event_id.clone() {
                        Some(thread_root_event_id) => TimelineKind::Thread { room_id, thread_root_event_id },
                        None => TimelineKind::MainRoom { room_id },
                    };
                    Cx::post_action(NotificationsAction::OpenedFromTap(TappedTimeline { timeline_kind, timeline_event_id }));
                }
                Cx::post_action(AppStateAction::NavigateToRoom { room_to_close: None, destination_room, thread_root_event_id });
            }
            NotificationsRequest::UiAttached => {
                self.is_waiting_for_ui = !self.is_ui_attached;
                self.post_task_started();
            }
            NotificationsRequest::UiDetached { ack } => {
                // We can't post once the UI is gone, so whatever's still pending shows now.
                self.render_pending_notifications(false).await;
                self.is_ui_attached = false;
                self.is_waiting_for_ui = false;
                self.is_app_active = false;
                self.visible = VisibleScreens::default();
                self.finish_saving_state().await;
                let _ = self.executor.send(ExecutorRequest::UiDetached { ack });
            }
            NotificationsRequest::SaveState => {
                self.render_pending_notifications(false).await;
                self.finish_saving_state().await;
            }
            NotificationsRequest::ActionSubmitted { action, ack } => {
                // The action can be on what the notification service extension showed, which it then covers too.
                self.import_pushed_events().await;
                let is_handled_here = self.on_action_submitted(&action).await;
                let _ = ack.send(is_handled_here);
            }
            NotificationsRequest::StatusNoticeShown { key } => {
                if key.user_id() == self.own_user_id {
                    self.on_status_notice_shown(key);
                }
            }
            NotificationsRequest::ShowUnsentMessage { key, notification } => {
                let is_on_screen = self.is_app_active && match &key {
                    NotificationKey::UnsentMessage { timeline, .. } => self.visible.timelines_at_bottom.contains(timeline),
                    NotificationKey::UnsentEdit { event_id, .. }
                        | NotificationKey::UnsentDeletion { event_id, .. } => self.visible.unsent_changes.contains(event_id),
                    // A rejected edit only gets one while the user isn't using Robrix.
                    _ => false,
                };
                if is_on_screen || !self.is_available || key.user_id() != self.own_user_id { return }
                self.on_status_notice_shown(key.clone());
                self.show_notification(key, *notification, RenderKind::Alert);
            }
            NotificationsRequest::CancelStatusNotice { key } => {
                self.forget_status_notice(&key);
                self.cancel_notification(&key);
            }
            NotificationsRequest::UpdateAfterReply { key, thread_root_event_id, update, ack } => {
                let NotificationKey::ReplyStatus { room_id, .. } = &key else { return };
                let (is_sent, has_notice) = (update.is_sent, update.notice.is_some());
                let timeline = TimelineKind::new(room_id.clone(), thread_root_event_id.clone());
                let is_reply_shown = self.timelines.get(&timeline).is_some_and(|notification| notification.kind == NotificationKind::Replied);
                let result = show_reply_update(&key, thread_root_event_id.as_deref(), *update, is_reply_shown);
                self.handle_crate_result(result);
                // Opening the room takes down the status notices that are still showing.
                if is_sent {
                    self.forget_status_notice(&key);
                } else if has_notice && key.user_id() == self.own_user_id {
                    self.on_status_notice_shown(key.clone());
                }
                let _ = ack.send(());
            }
            NotificationsRequest::Dismissed { key, completion } => {
                // What the notification service extension showed goes with it.
                self.import_pushed_events().await;
                self.on_dismissed(key);
                // Without a UI, the process can end once the completion drops, so the cleared state is saved first.
                if !self.is_ui_attached {
                    self.finish_saving_state().await;
                }
                drop(completion);
            }
            NotificationsRequest::OwnReceiptAdded { user_id, receipt } => {
                if user_id == self.own_user_id {
                    self.on_own_receipt_added(receipt).await;
                }
            }
            NotificationsRequest::EndSession { end, ack } => {
                self.end_session(end).await;
                let _ = ack.send(());
            }
            NotificationsRequest::PushReceived { id, subject, deadline, done } => self.on_push_received(id, subject, deadline, done),
            NotificationsRequest::FinishPushWork { id, ack } => {
                self.finish_push_work(id).await;
                let _ = ack.send(());
            }
            NotificationsRequest::ShowTestNotification { provider_name } => self.show_test_notification(&provider_name),
        }
    }

    /// Records whether the user is using Robrix, which counts as opening what's on screen once they come back.
    ///
    /// It also asks for the permission once they're using Robrix, and saves our state once they're not.
    async fn handle_app_active_changed(&mut self, is_app_active: bool) {
        let was_app_active = mem::replace(&mut self.is_app_active, is_app_active);
        let _ = self.executor.send(ExecutorRequest::SetAppActive { is_app_active });
        if !is_app_active {
            self.finish_saving_state().await;
            return;
        }
        if !was_app_active {
            self.clear_viewed_screens(&VisibleScreens::default());
            // The notification service extension may have shown a placeholder meanwhile.
            self.may_have_placeholder |= is_app_data_shared();
        }
        self.request_permission_if_needed();
    }

    /// Removes everything this session showed. A logout also drops its conversations and what it saved.
    async fn end_session(&mut self, end: SessionEnd) {
        // Crate calls take effect in order, so these also remove whatever we posted before them.
        self.handle_crate_result(robius_notifications::cancel_all());
        self.set_app_badge(0);
        // Nothing shows these images anymore, and a show that's still on its way just goes without them.
        delete_image_files().await;
        match end {
            SessionEnd::Logout => {
                self.handle_crate_result(robius_notifications::remove_all_conversations());
                // A write that's still running would bring the file back after we delete it.
                if let Some(write) = self.state_write.take() {
                    let _ = write.await;
                }
                delete_notifications_state(&self.own_user_id).await;
                delete_pushed_events(&self.own_user_id).await;
                delete_avatar_files().await;
            }
            // The same account can sign in again, so it keeps the events it handled.
            SessionEnd::TokenExpired => self.finish_saving_state().await,
        }
        let _ = self.executor.send(ExecutorRequest::SetNotificationsTask(None));
        self.has_session_ended = true;
    }

    async fn handle_notable_update(&mut self, update: Result<RoomInfoNotableUpdate, RecvError>) {
        match update {
            Ok(RoomInfoNotableUpdate { room_id, reasons }) => {
                self.on_room_info_updated(&room_id, reasons).await;
                if reasons.intersects(RoomInfoNotableUpdateReasons::READ_RECEIPT | RoomInfoNotableUpdateReasons::MEMBERSHIP) {
                    self.update_badge_for_room(&room_id);
                }
            }
            // We missed some updates, so any room could have changed.
            Err(_) => {
                self.recheck_all_rooms().await;
                self.recount_badge();
            }
        }
    }

    /// Judges the candidates that already arrived, without waiting for more.
    async fn judge_new_candidates(
        &mut self,
        candidates: &mut UnboundedReceiver<Candidate>,
        room_updates: &mut broadcast::Receiver<RoomUpdates>,
    ) {
        loop {
            let candidate = candidates.try_recv();
            self.handle_room_updates(room_updates);
            let Ok(candidate) = candidate else { return };
            self.judge_candidate(candidate).await;
        }
    }

    /// Handles the room updates that already arrived, without waiting for more.
    ///
    /// This must happen before we judge a candidate: each sync sends its room updates first,
    /// and once we judged a candidate, it looks like an event that we already had.
    fn handle_room_updates(&mut self, room_updates: &mut broadcast::Receiver<RoomUpdates>) {
        while let Some(updates) = try_recv_ready(room_updates) {
            self.handle_room_update(updates);
        }
    }

    fn handle_room_update(&mut self, updates: Result<RoomUpdates, RecvError>) {
        match updates {
            Ok(updates) => self.find_gaps(&updates),
            Err(e) => error!("BUG: missed the room updates of some syncs, so new messages may not notify the user: {e}"),
        }
    }

    /// Returns how many sync responses came in so far, including those that we haven't handled yet.
    pub(crate) fn count_sync_responses(&self) -> u64 {
        self.num_sync_responses + self.new_sync_responses.len() as u64
    }

    /// Records that we've handled a sync response.
    fn on_sync_response(&mut self, list_state: &RoomListState) {
        self.num_sync_responses += 1;
        // The first one only covers the rooms at the top of the rooms list, and then each one covers more.
        self.num_synced_rooms = match list_state {
            RoomListState::Running => self.num_synced_rooms.saturating_add(ALL_ROOMS_DEFAULT_GROWING_BATCH_SIZE),
            _ => 0,
        };
        let num_rooms = match self.all_rooms.as_ref().map(|all_rooms| all_rooms.loading_state().get()) {
            Some(RoomListLoadingState::Loaded { maximum_number_of_rooms: Some(num_rooms) }) => num_rooms,
            _ => 0,
        };
        let has_every_room = self.num_synced_rooms > 0 && self.num_synced_rooms >= num_rooms;
        if has_every_room {
            self.num_full_syncs += 1;
            self.gaps.on_full_sync();
        }
        self.handled.record_sync(has_every_room);
        for notification in self.timelines.values_mut() {
            notification.needs_render |= mem::take(&mut notification.needs_render_after_sync);
        }
    }

    async fn handle_generic_update(&mut self, update: Result<RoomEventCacheGenericUpdate, RecvError>) {
        match update {
            Ok(update) => self.on_room_event_cache_updated(&update.room_id).await,
            // We missed some updates, so any room could have changed.
            Err(_) => self.recheck_all_rooms().await,
        }
    }

    /// Runs once the first room list sync is in, when room states, counts and history are known.
    async fn on_first_sync(&mut self) {
        self.has_seen_first_sync = true;
        if self.handled.is_waiting_for_first_sync() {
            let now = MilliSecondsSinceUnixEpoch::now();
            let first_sync_timestamps = self.waiting.values().flatten().filter_map(|candidate| match candidate {
                Candidate::Notified { event: RawAnySyncOrStrippedTimelineEvent::Sync(event), .. } => extract_timestamp(event, now),
                _ => None,
            });
            self.handled.set_login_history(&self.client, first_sync_timestamps);
            self.invites.add_known_invites(&self.client).await;
            self.should_judge_waiting_candidates = true;
            // Robrix may end before the rest of the rooms come in, and then the next run has to know that their events are old.
            self.save_state_if_changed();
        }
        self.recount_badge();
        self.request_permission_if_needed();
    }

    /// Takes over the notifications an earlier run left showing, once we have both their ids and the initial sync.
    async fn reconcile_surviving_notifications(&mut self) {
        if !self.is_initial_sync_done { return }
        let Some(ids) = self.surviving_ids.take() else { return };
        // Until the prefs arrive we keep them, since turning notifications off removes them anyway.
        let is_enabled = self.prefs.as_ref().is_none_or(|prefs| prefs.is_enabled);
        let fetch_deadline = Some(Instant::now() + RESTORE_TIME_LIMIT);
        let mut has_other_account = false;
        // The OS may not have gotten these before that run ended, and we can still show them again.
        let unconfirmed_ids: Vec<String> = self.unconfirmed_posts.keys()
            .filter(|key| matches!(key, NotificationKey::Invites { .. })
                || key.timeline().is_some_and(|timeline| self.posted_messages.contains_key(&timeline)))
            .map(NotificationKey::to_notification_id)
            .collect();
        for id in ids.into_iter().chain(unconfirmed_ids) {
            let Some(key) = NotificationKey::from_notification_id(&id) else { continue };
            if key.user_id() != self.own_user_id {
                has_other_account = true;
                self.cancel_notification(&key);
                continue;
            }
            match key {
                NotificationKey::Room { .. } | NotificationKey::Thread { .. } => {
                    let Some(timeline) = key.timeline() else { continue };
                    if self.timelines.contains_key(&timeline) { continue }
                    let room_id = timeline.room_id();
                    let Some(room) = self.client.get_room(room_id).filter(|room| is_enabled && is_listed_joined_room(room)) else {
                        self.cancel_notification(&key);
                        continue;
                    };
                    // Its saved messages show again if we can load them, or else it stays as it was until it's read.
                    if !self.restore_timeline_notification(&room, &timeline, fetch_deadline).await {
                        if !self.is_legacy_notification_unread(&room, &timeline).await {
                            self.cancel_notification(&key);
                            continue;
                        }
                        self.timelines.insert(timeline.clone(), TimelineNotification::new(NotificationKind::Legacy));
                        self.update_thread_watchers(room_id);
                    }
                    self.update_badge_for_room(room_id);
                }
                // A quiet render brings back the pending invites, or removes the notification if none are unseen.
                NotificationKey::Invites { .. } if is_enabled => {
                    self.invites.needs_render = true;
                    self.invites.needs_repost = self.unconfirmed_posts.contains_key(&key);
                }
                NotificationKey::Invites { .. } => self.cancel_notification(&key),
                // Opening its room clears it from now on.
                NotificationKey::ReplyStatus { .. } => self.on_status_notice_shown(key),
                // It stays until the user has sent the edit again or closed the editor.
                NotificationKey::RejectedEdit { .. } => self.on_status_notice_shown(key),
                // Having that message on screen does too, but nothing would if all of this was over before we got here.
                NotificationKey::UnsentMessage { .. } | NotificationKey::UnsentEdit { .. } | NotificationKey::UnsentDeletion { .. } => {
                    if is_enabled && self.is_still_unsent(&key).await {
                        self.on_status_notice_shown(key);
                    } else {
                        self.cancel_notification(&key);
                    }
                }
                // The first sync response takes it down.
                NotificationKey::Placeholder { .. } => {}
                // It stays until the user dismisses it.
                NotificationKey::Test { .. } => {}
            }
        }
        // Whatever else an earlier run posted isn't showing anymore.
        let num_posted_timelines = self.posted_events.len();
        let num_timelines_with_posted_messages = self.posted_messages.len();
        self.posted_events.retain(|timeline, _| self.timelines.contains_key(timeline));
        self.posted_messages.retain(|timeline, _| self.timelines.contains_key(timeline));
        self.unconfirmed_posts.retain(|key, _| key.timeline().is_some_and(|timeline| self.timelines.contains_key(&timeline)));
        self.has_unsaved_posted_events |= self.posted_events.len() != num_posted_timelines
            || self.posted_messages.len() != num_timelines_with_posted_messages;
        // New messages in the rooms we just took over waited for this, so they join what those showed.
        self.should_judge_waiting_candidates = true;
        // Another account's conversations are still known to the OS, which only removes them all at once.
        if has_other_account {
            self.handle_crate_result(robius_notifications::remove_all_conversations());
        }
    }

    /// Returns whether what a notification says about a message, an edit or a deletion that hasn't been sent is still true.
    async fn is_still_unsent(&self, key: &NotificationKey) -> bool {
        let Some(room) = key.room_id().and_then(|room_id| self.client.get_room(room_id)) else { return false };
        match key {
            NotificationKey::UnsentMessage { transaction_id, .. } => room.send_queue().subscribe().await
                .is_ok_and(|(echoes, _)| echoes.iter().any(|echo| echo.transaction_id == *transaction_id)),
            NotificationKey::UnsentEdit { event_id, .. } => {
                room.send_queue().subscribe().await
                    .is_ok_and(|(echoes, _)| get_queued_edits(&echoes).iter().any(|(edited_event_id, _)| edited_event_id == event_id))
                    && !is_message_deleted(&self.client, room.room_id(), event_id).await
            }
            // This one can also say that the deletion was rejected.
            NotificationKey::UnsentDeletion { event_id, .. } => !is_message_deleted(&self.client, room.room_id(), event_id).await,
            _ => false,
        }
    }

    /// Returns whether the notification service extension shows pushes now, which it does while Robrix isn't active.
    fn is_extension_active(&self) -> bool {
        !self.is_app_active && is_app_data_shared()
    }

    /// Returns whether we took over what an earlier run left showing, or are about to, once we know what that is.
    pub(crate) fn has_reconciled_surviving_notifications(&self) -> bool {
        self.is_initial_sync_done && self.surviving_ids.is_none()
    }

    pub(crate) fn cancel_notification(&mut self, key: &NotificationKey) {
        self.handle_crate_result(robius_notifications::cancel(&key.to_notification_id()));
    }

    /// Returns the notifications of the room's main timeline and its threads.
    pub(crate) fn get_room_notifications<'a>(&'a self, room_id: &'a RoomId) -> impl Iterator<Item = (&'a TimelineKind, &'a TimelineNotification)> {
        self.timelines.iter().filter(move |(timeline, _)| timeline.room_id() == room_id)
    }

    /// Returns the timelines of the room that have a notification.
    pub(crate) fn get_room_timelines(&self, room_id: &RoomId) -> Vec<TimelineKind> {
        self.get_room_notifications(room_id).map(|(timeline, _)| timeline.clone()).collect()
    }

    pub(crate) fn update_badge_for_room(&mut self, room_id: &RoomId) {
        let is_counted = self.client.get_room(room_id).is_some_and(|room| self.is_counted_in_badge(&room));
        let is_changed = if is_counted {
            !self.badge.rooms.contains(room_id) && self.badge.rooms.insert(room_id.to_owned())
        } else {
            self.badge.rooms.remove(room_id)
        };
        self.badge.has_unsaved_changes |= is_changed;
    }

    fn recount_badge(&mut self) {
        let rooms: FxHashSet<OwnedRoomId> = self.client.joined_rooms().into_iter()
            .filter(|room| self.is_counted_in_badge(room))
            .map(|room| room.room_id().to_owned())
            .collect();
        self.badge.has_unsaved_changes |= rooms != self.badge.rooms;
        self.badge.rooms = rooms;
    }

    /// A joined room counts while it has unread messages that notify, unread mentions, or a notification up,
    /// unless the rooms list hides it.
    fn is_counted_in_badge(&self, room: &Room) -> bool {
        let has_notification = self.get_room_notifications(room.room_id()).any(|(_, notification)| match notification.kind {
            NotificationKind::Live => !notification.messages.is_empty() && !notification.is_gone,
            NotificationKind::Legacy => !notification.is_gone,
            NotificationKind::Replied => false,
        });
        is_listed_joined_room(room) && (has_unread_notifying_messages(room) || has_notification)
    }

    /// Asks the OS which notifications still show if the badge counts a room only for its notification,
    /// like one for a thread message without a mention.
    fn check_counted_notifications(&mut self) {
        let asked_at = Instant::now();
        let is_due = |last_time: Instant| last_time + SHOWN_CHECK_INTERVAL <= asked_at;
        let needs_check = self.is_available && self.last_shown_check.is_none_or(is_due)
            && self.timelines.iter().any(|(timeline, notification)| {
                let room_id = timeline.room_id();
                !notification.is_gone && is_due(notification.posted_at) && self.badge.rooms.contains(room_id)
                    && self.client.get_room(room_id).is_some_and(|room| !has_unread_notifying_messages(&room))
            });
        if !needs_check { return }
        self.last_shown_check = Some(asked_at);
        let crate_answers = self.crate_answers.clone();
        let result = robius_notifications::get_active_notification_ids(move |result| {
            let _ = crate_answers.send(CrateAnswer::StillShown { asked_at, result });
        });
        self.handle_crate_result(result);
    }

    /// Stops counting the rooms whose notifications didn't show anymore when we asked the OS at `asked_at`.
    fn on_still_shown(&mut self, asked_at: Instant, ids: &[String]) {
        let mut gone = Vec::new();
        for (timeline, notification) in &mut self.timelines {
            let id = NotificationKey::for_timeline(&self.own_user_id, timeline).to_notification_id();
            // One that we just posted may not show yet.
            if notification.posted_at + SHOWN_CHECK_INTERVAL > asked_at || notification.needs_render || ids.contains(&id) { continue }
            notification.is_gone = true;
            gone.push(timeline.room_id().clone());
        }
        for room_id in gone {
            if self.badge.rooms.contains(&room_id) { self.update_badge_for_room(&room_id) }
        }
    }

    /// Gives the OS the badge count if it changed, which is 0 while notifications are off.
    ///
    /// It waits for the first sync of every room, since the user may have read some of them on another device.
    fn apply_badge(&mut self) {
        if self.num_full_syncs == 0 || !self.is_available { return }
        let Some(prefs) = &self.prefs else { return };
        let count = self.badge.get_count(self.invites.pending.len(), prefs.is_enabled);
        if self.badge.shown_count == Some(count) { return }
        self.badge.shown_count = Some(count);
        self.set_app_badge(count);
    }

    /// Shows the count on the app's badge, and whether it counts anything in the system tray.
    fn set_app_badge(&mut self, count: u32) {
        self.handle_crate_result(robius_notifications::set_app_badge(count));
        Cx::post_action(SystemTrayAction::HasUnreadChanged(count > 0));
    }

    /// Asks the user to allow notifications, where the OS asks; the answer comes back into the loop.
    fn request_permission(&mut self) {
        self.has_requested_permission = true;
        let crate_answers = self.crate_answers.clone();
        let result = robius_notifications::request_permission(
            PermissionOptions::new().set_provides_app_settings(true),
            move |result| {
                let _ = crate_answers.send(CrateAnswer::Permission(result));
            },
        );
        self.handle_crate_result(result);
    }

    /// Asks once the first sync is in, if notifications are on and the user is using Robrix.
    fn request_permission_if_needed(&mut self) {
        if !self.has_requested_permission
            && self.has_seen_first_sync
            && self.is_ui_attached
            && self.is_app_active
            && self.is_available
            && self.prefs.as_ref().is_some_and(|prefs| prefs.is_enabled)
        {
            self.request_permission();
        }
    }

    async fn handle_crate_answer(&mut self, answer: CrateAnswer) {
        if matches!(answer, CrateAnswer::Permission(_)) {
            self.has_permission_answer = true;
        }
        if let CrateAnswer::Shown { key, render, .. } = &answer {
            self.num_pending_shows = self.num_pending_shows.saturating_sub(1);
            if *render != RenderKind::Quiet && let Some(num_posts) = self.unconfirmed_posts.get_mut(key) {
                *num_posts -= 1;
                if *num_posts == 0 {
                    self.unconfirmed_posts.remove(key);
                    self.has_unsaved_posted_events = true;
                }
            }
        }
        match answer {
            CrateAnswer::Shown { render: RenderKind::Alert | RenderKind::CatchUp | RenderKind::Repost, result: Ok(()), .. } => {
                self.set_permission(PermissionState::Granted);
            }
            // A quiet post only replaces what's still showing, so it may have shown nothing at all.
            CrateAnswer::Shown { result: Ok(()), .. } => {}
            CrateAnswer::Shown { key, result: Err(error), .. } => {
                self.on_crate_error(error, format_args!("Showing notification {}", key.to_notification_id()));
            }
            CrateAnswer::ActiveIds(result) => {
                self.surviving_ids = Some(match result {
                    Ok(ids) => ids,
                    Err(error) => {
                        self.on_crate_error(error, "Getting the notifications an earlier run left showing");
                        Vec::new()
                    }
                });
                self.reconcile_surviving_notifications().await;
            }
            CrateAnswer::StillShown { asked_at, result: Ok(ids) } => self.on_still_shown(asked_at, &ids),
            CrateAnswer::StillShown { result: Err(error), .. } => {
                self.on_crate_error(error, "Checking which notifications still show");
            }
            CrateAnswer::Permission(Ok(is_allowed)) => {
                self.set_permission(if is_allowed { PermissionState::Granted } else { PermissionState::Denied });
            }
            CrateAnswer::Settings(Ok(settings)) => {
                self.set_permission(if settings.enabled { PermissionState::Granted } else { PermissionState::Denied });
            }
            CrateAnswer::Permission(Err(error)) | CrateAnswer::Settings(Err(error)) => {
                self.on_crate_error(error, "Checking the notifications permission");
            }
        }
    }

    pub(crate) fn handle_crate_result(&mut self, result: robius_notifications::Result<()>) {
        if let Err(error) = result {
            self.on_crate_error(error, "A system notifications call");
        }
    }

    /// Updates the permission after a failed crate call, and stops posting if notifications can't work here.
    fn on_crate_error(&mut self, error: NotificationsError, failed_call: impl Display) {
        match error {
            NotificationsError::PermissionDenied => self.set_permission(PermissionState::Denied),
            NotificationsError::NoService => self.set_permission(PermissionState::Unavailable),
            error if error.is_unavailable() => {
                self.is_available = false;
                self.set_permission(PermissionState::Unavailable);
            }
            other => error!("{failed_call} failed: {other}"),
        }
    }

    /// Tells the UI about a new permission state, logging it once per change.
    fn set_permission(&mut self, permission: PermissionState) {
        if self.permission == permission { return }
        log!("System notifications permission is now {permission:?}, was {:?}.", self.permission);
        self.permission = permission;
        Cx::post_action(NotificationsAction::PermissionChanged(permission));
    }

    fn post_task_started(&self) {
        Cx::post_action(NotificationsAction::TaskStarted { user_id: self.own_user_id.clone(), requests: self.requests.clone() });
        // A new UI starts out not knowing the permission.
        if self.permission != PermissionState::Unknown {
            Cx::post_action(NotificationsAction::PermissionChanged(self.permission));
        }
    }
}

/// Sends the room ID of every `Ev` event that a sync brings into `sender`, until the returned guard drops.
fn send_room_ids_of<Ev>(client: &Client, sender: &UnboundedSender<OwnedRoomId>) -> EventHandlerDropGuard
where
    Ev: SyncEvent + DeserializeOwned + Send + 'static,
{
    let sender = sender.clone();
    let handler = client.add_event_handler(move |_: Ev, room: Room| {
        let _ = sender.send(room.room_id().to_owned());
        std::future::ready(())
    });
    client.event_handler_drop_guard(handler)
}

/// Takes the next update that already arrived on `receiver`, without waiting for one.
fn try_recv_ready<T: Clone>(receiver: &mut broadcast::Receiver<T>) -> Option<Result<T, RecvError>> {
    match receiver.try_recv() {
        Ok(update) => Some(Ok(update)),
        Err(TryRecvError::Lagged(num_missed)) => Some(Err(RecvError::Lagged(num_missed))),
        Err(TryRecvError::Empty | TryRecvError::Closed) => None,
    }
}
