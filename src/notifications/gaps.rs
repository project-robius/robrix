//! The gaps that syncs leave in rooms, which we load so that the new messages in them notify the user too.
//!
//! A sync only brings a room's newest events, so it skips the ones before them if there were many at once,
//! or while we were offline or not running.

use std::cmp::Reverse;
use makepad_widgets::{error, warning};
use matrix_sdk::{
    Client, Room,
    deserialized_responses::{RawAnySyncOrStrippedTimelineEvent, TimelineEvent, TimelineEventKind},
    event_cache::{EventCacheError, RoomEventCache, RoomEventCacheUpdate, Subscriber, is_implicit_read_receipt},
    notification_settings::RoomNotificationMode,
    serde_helpers::{extract_relation, extract_thread_root},
    sync::RoomUpdates,
};
use robius_notifications::MAX_CONVERSATION_MESSAGES;
use ruma::{
    EventId, MilliSecondsSinceUnixEpoch, OwnedEventId, OwnedRoomId, RoomId,
    events::{StateEventType, relation::RelationType},
    push::Action,
};
use rustc_hash::FxHashMap;
use serde::{Deserialize, Serialize};
use tokio::task::{JoinError, JoinSet};
use crate::sliding_sync::{get_room_event_cache, is_listed_joined_room};
use super::{
    executor::is_transient_error,
    missed::MAX_CLOCK_DIFFERENCE,
    pipeline::{Candidate, get_notifying_event},
    render::is_dm,
    task::NotificationsTaskState,
};

/// How many events we load at a time, and how many times in a row. The SDK loads as many by itself to count unread messages.
const LOAD_BATCH_SIZE: u16 = 30;
const MAX_LOAD_BATCHES: usize = 20;
/// How many rooms we load gaps in at a time, which leaves room for whatever else Robrix is loading.
const MAX_LOADS_AT_ONCE: usize = 4;

/// Where the gap before a room's newest events starts, which is after all of these.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Gap {
    /// Events that we already had, including the last ones we handled.
    pub after: Vec<OwnedEventId>,
    /// When the newest one that we handled was sent. We only go by that if none of those events turn up,
    /// since the homeserver doesn't return the messages of users that the user blocked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_handled_time: Option<MilliSecondsSinceUnixEpoch>,
    /// When we last had every event in the room, unless we know which one was the newest then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<MilliSecondsSinceUnixEpoch>,
}

impl Gap {
    /// Returns whether this is one of the events that we already had.
    fn is_known(&self, event: &TimelineEvent) -> bool {
        event.event_id().is_some_and(|event_id| self.after.iter().any(|known| known == event_id))
    }
}

/// The gaps that may have messages the user should be notified about.
#[derive(Default)]
pub(crate) struct Gaps {
    rooms: FxHashMap<OwnedRoomId, PendingGap>,
    /// The newest event that a sync brought in each room since we started.
    newest_events: FxHashMap<OwnedRoomId, OwnedEventId>,
    /// When an earlier run last got every room's events, or when the user logged in, so what came before that isn't new.
    known_until: Option<MilliSecondsSinceUnixEpoch>,
    /// Whether we load every gap. The user can turn off loading older messages in the background,
    /// and then we only load those that the outstanding pushes are about.
    is_loading_all: bool,
    loads: JoinSet<LoadedGap>,
    pub has_unsaved_changes: bool,
}

struct PendingGap {
    gap: Gap,
    /// Whether a sync still has to bring the room's newest events, unless there are none.
    needs_sync: bool,
    is_loading: bool,
    /// Whether a sync left another gap after this one started loading.
    has_newer_gap: bool,
    /// How many sync responses there were when loading it last failed, since it's worth another try after the next one.
    num_sync_responses_at_failure: Option<u64>,
}

impl PendingGap {
    fn new(gap: Gap, needs_sync: bool) -> Self {
        Self { gap, needs_sync, is_loading: false, has_newer_gap: false, num_sync_responses_at_failure: None }
    }
}

/// How loading a room's gap went.
pub(crate) struct LoadedGap {
    room_id: OwnedRoomId,
    /// The events in it that may notify, oldest first.
    candidates: Vec<Candidate>,
    /// The room's newest event when we were done.
    newest_event_id: Option<OwnedEventId>,
    result: Result<(), EventCacheError>,
    /// Keeps the loaded events in memory until we've judged them. Without a subscriber, the SDK soon unloads them.
    _subscriber: Option<Subscriber<RoomEventCacheUpdate>>,
}

impl Gaps {
    /// Starts with the gaps that an earlier run didn't get to, and with when we last knew of every event.
    pub(crate) fn new(client: &Client, saved: FxHashMap<OwnedRoomId, Gap>, known_until: Option<MilliSecondsSinceUnixEpoch>) -> Self {
        Self {
            // The SDK has this queue if the user hasn't turned that off.
            is_loading_all: client.event_cache().is_some_and(|event_cache| event_cache.back_pagination_queue().is_some()),
            rooms: saved.into_iter().map(|(room_id, gap)| (room_id, PendingGap::new(gap, true))).collect(),
            known_until,
            ..Self::default()
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.rooms.is_empty()
    }

    pub(crate) fn contains(&self, room_id: &RoomId) -> bool {
        self.rooms.contains_key(room_id)
    }

    /// Returns whether we're loading a gap or about to, unlike one that we couldn't load just now.
    pub(crate) fn is_loading_any(&self) -> bool {
        !self.loads.is_empty()
            || self.is_loading_all && self.rooms.values().any(|pending| pending.num_sync_responses_at_failure.is_none())
    }

    /// Returns the gaps that a later run should load if this one doesn't get to them.
    pub(crate) fn to_saved(&self) -> FxHashMap<OwnedRoomId, Gap> {
        // The others could stay around until what's in them is old news.
        if !self.is_loading_all { return FxHashMap::default() }
        self.rooms.iter().map(|(room_id, pending)| (room_id.clone(), pending.gap.clone())).collect()
    }

    pub(crate) fn remove_room(&mut self, room_id: &RoomId) {
        self.newest_events.remove(room_id);
        self.has_unsaved_changes |= self.rooms.remove(room_id).is_some();
    }

    /// Notes that a sync brought us up to date in every room.
    pub(crate) fn on_full_sync(&mut self) {
        self.rooms.values_mut().for_each(|pending| pending.needs_sync = false);
    }

    fn clear(&mut self) {
        self.has_unsaved_changes |= !self.rooms.is_empty();
        self.rooms.clear();
    }

    /// Waits until a gap is loaded or couldn't be, or returns `None` if none is loading.
    pub(crate) async fn next_loaded(&mut self) -> Option<Result<LoadedGap, JoinError>> {
        self.loads.join_next().await
    }
}

impl NotificationsTaskState {
    /// Finds the gaps that a sync left, which must happen before we judge what that sync brought.
    pub(crate) fn find_gaps(&mut self, updates: &RoomUpdates) {
        for (room_id, update) in &updates.joined {
            let events = &update.timeline.events;
            let Some(newest_event_id) = events.iter().rev().find_map(TimelineEvent::event_id) else { continue };
            let known_event_id = self.gaps.newest_events.insert(room_id.clone(), newest_event_id.to_owned());
            if let Some(pending) = self.gaps.rooms.get_mut(room_id) {
                pending.needs_sync = false;
            }
            // After a login, everything is history until the first sync is in.
            if !update.timeline.limited || self.handled.is_waiting_for_first_sync() { continue }
            if !self.client.get_room(room_id).is_some_and(|room| is_listed_joined_room(&room)) { continue }
            let Some(gap) = self.build_gap(room_id, known_event_id) else { continue };
            // There's no gap if the sync goes back to events that we already had.
            if events.iter().any(|event| gap.is_known(event)) || events.first().is_some_and(|oldest| is_older_than(oldest, gap.since)) { continue }
            // An older gap that's still there covers this one too, unless we're already loading it.
            self.gaps.rooms.entry(room_id.clone())
                .and_modify(|pending| pending.has_newer_gap = pending.is_loading)
                .or_insert_with(|| PendingGap::new(gap, false));
            self.gaps.has_unsaved_changes = true;
        }
        // No sync finds these gaps again, so we save them right away in case the OS stops us before we load them.
        if self.gaps.has_unsaved_changes {
            self.save_state_if_changed();
        }
    }

    /// Adds a gap for the messages that the notification service extension showed in a room, before we mark them as handled.
    ///
    /// It has little time and memory, so it may have left out older ones.
    pub(crate) fn add_gap_before_pushed_messages(&mut self, room_id: &RoomId) {
        if self.gaps.contains(room_id) { return }
        let known_event_id = self.gaps.newest_events.get(room_id).cloned();
        let Some(gap) = self.build_gap(room_id, known_event_id) else { return };
        self.gaps.rooms.insert(room_id.to_owned(), PendingGap::new(gap, true));
        self.gaps.has_unsaved_changes = true;
    }

    /// Returns a gap that starts after the newest events we had in the room, or `None` if we can't tell what's new there.
    /// `known_event_id` is the newest one that a sync brought since we started.
    fn build_gap(&self, room_id: &RoomId, known_event_id: Option<OwnedEventId>) -> Option<Gap> {
        let since = match &known_event_id {
            Some(_) => None,
            None => {
                let last_sync_time = self.gaps.known_until.or(self.handled.last_sync_time)?;
                let since = last_sync_time.to_system_time()?.checked_sub(MAX_CLOCK_DIFFERENCE)?;
                Some(MilliSecondsSinceUnixEpoch::from_system_time(since)?)
            }
        };
        let mut after = self.handled.get_handled_events(room_id);
        after.extend(known_event_id);
        Some(Gap { after, last_handled_time: self.handled.get_last_handled_time(room_id), since })
    }

    /// Starts loading the gaps that may have messages the user should be notified about,
    /// first in DMs and then in the rooms with the newest messages.
    pub(crate) async fn load_gaps(&mut self) {
        if self.gaps.is_empty() || !self.can_judge() || self.num_sync_responses == 0 { return }
        // Turning notifications on later doesn't show what came before that.
        if !self.is_available || self.prefs.as_ref().is_some_and(|prefs| !prefs.is_enabled) {
            self.gaps.clear();
            return;
        }
        if self.gaps.loads.len() >= MAX_LOADS_AT_ONCE { return }
        let is_loading_all = self.gaps.is_loading_all || self.has_dropped_pushes();
        let mut rooms = Vec::new();
        for (room_id, pending) in &self.gaps.rooms {
            if pending.is_loading
                || pending.needs_sync
                || pending.num_sync_responses_at_failure == Some(self.num_sync_responses)
                || !(is_loading_all || self.has_push_in_room(room_id))
                // Its new messages would have to wait until we take over what an earlier run showed.
                || self.has_unrestored_notifications(room_id)
            {
                continue;
            }
            let room = self.client.get_room(room_id).filter(is_listed_joined_room);
            let priority = match &room {
                Some(room) => (is_dm(room).await, room.recency_stamp()),
                None => Default::default(),
            };
            rooms.push((priority, room_id.clone(), room));
        }
        rooms.sort_by_key(|(priority, ..)| Reverse(*priority));
        for (_, room_id, room) in rooms {
            if self.gaps.loads.len() >= MAX_LOADS_AT_ONCE { return }
            // Nothing notifies in a muted room, nor in one that the user has left.
            let room = match room {
                Some(room) if room.user_defined_notification_mode().await != Some(RoomNotificationMode::Mute) => room,
                _ => {
                    self.gaps.rooms.remove(&room_id);
                    self.gaps.has_unsaved_changes = true;
                    continue;
                }
            };
            let Some(pending) = self.gaps.rooms.get_mut(&room_id) else { continue };
            pending.is_loading = true;
            pending.has_newer_gap = false;
            self.gaps.loads.spawn(load_gap(self.client.clone(), room, pending.gap.clone()));
        }
    }

    /// Judges what was in a gap.
    pub(crate) async fn on_gap_loaded(&mut self, loaded: Result<LoadedGap, JoinError>) {
        let LoadedGap { room_id, candidates, newest_event_id, result, _subscriber } = match loaded {
            Ok(loaded) => loaded,
            Err(e) => return error!("BUG: loading a gap ended unexpectedly: {e}"),
        };
        let can_judge = self.can_judge();
        // The user may have left the room, or turned notifications off.
        let Some(pending) = self.gaps.rooms.get_mut(&room_id) else { return };
        pending.is_loading = false;
        if let Err(e) = result {
            warning!("Couldn't load what a sync skipped in room {room_id}: {e}");
            if matches!(&e, EventCacheError::PaginationError(e) if is_transient_error(e)) {
                pending.num_sync_responses_at_failure = Some(self.num_sync_responses);
                return;
            }
        }
        // It loads again once we can judge what's in it.
        if !can_judge { return }
        match newest_event_id {
            // What a sync skipped meanwhile comes after that event.
            Some(newest_event_id) if pending.has_newer_gap => {
                let gap = Gap { after: vec![newest_event_id], last_handled_time: pending.gap.last_handled_time, since: None };
                *pending = PendingGap::new(gap, false);
            }
            _ => { self.gaps.rooms.remove(&room_id); }
        }
        self.gaps.has_unsaved_changes = true;
        for candidate in candidates {
            self.judge_candidate(candidate).await;
        }
    }
}

/// Loads the room's events back to where the gap starts, as far as we go back, and returns those that may notify.
async fn load_gap(client: Client, room: Room, gap: Gap) -> LoadedGap {
    let mut loaded = LoadedGap {
        room_id: room.room_id().to_owned(),
        candidates: Vec::new(),
        newest_event_id: None,
        result: Ok(()),
        _subscriber: None,
    };
    let Some((event_cache, _drop_handles)) = get_room_event_cache(&client, room.room_id()).await else { return loaded };
    match event_cache.subscribe().await {
        Ok((_, subscriber)) => loaded._subscriber = Some(subscriber),
        Err(e) => {
            loaded.result = Err(e);
            return loaded;
        }
    }
    let mut num_batches = 0;
    let mut is_at_start = false;
    loop {
        // The events in memory have no gaps between them.
        match loaded.collect_candidates(&event_cache, &room, &gap).await {
            Ok(is_complete) if is_complete || is_at_start || num_batches == MAX_LOAD_BATCHES => return loaded,
            Ok(_) => {}
            Err(e) => {
                loaded.result = Err(e);
                return loaded;
            }
        }
        match event_cache.pagination().run_backwards_once(LOAD_BATCH_SIZE).await {
            Ok(outcome) => is_at_start = outcome.reached_start,
            Err(e) => {
                loaded.result = Err(e);
                return loaded;
            }
        }
        num_batches += 1;
    }
}

impl LoadedGap {
    /// Sets the candidates to the events in memory that came after the start of the gap,
    /// and returns whether we have all of them.
    async fn collect_candidates(&mut self, event_cache: &RoomEventCache, room: &Room, gap: &Gap) -> Result<bool, EventCacheError> {
        self.candidates.clear();
        self.newest_event_id = None;
        let has_start = event_cache.rfind_map_event_in_memory_by(|event| gap.is_known(event).then_some(())).await?.is_some();
        let since = if has_start { gap.since } else { gap.since.max(gap.last_handled_time) };
        // The key is the root of the thread that they're in, or `None` for the main timeline.
        let mut num_candidates: FxHashMap<Option<OwnedEventId>, usize> = FxHashMap::default();
        let mut is_oldest_too_old = false;
        let start = event_cache.rfind_map_event_in_memory_by(|event| {
            let event_id = event.event_id()?;
            if self.newest_event_id.is_none() {
                self.newest_event_id = Some(event_id.to_owned());
            }
            // What came before the user joined isn't new either.
            if gap.is_known(event) || is_own_join(event, room) { return Some(()) }
            // Some homeservers' clocks are wrong, so a single old event doesn't mean that we've gone back far enough.
            is_oldest_too_old = is_older_than(event, gap.since);
            if is_older_than(event, since) { return None }
            let candidate = Candidate::from_timeline_event(room, event, event_id)?;
            // A notification can't show more messages than this.
            let num_candidates = num_candidates.entry(extract_thread_root(event.raw())).or_default();
            if *num_candidates < MAX_CONVERSATION_MESSAGES {
                *num_candidates += 1;
                self.candidates.push(candidate);
            }
            None
        }).await?;
        self.candidates.reverse();
        Ok(start.is_some() || is_oldest_too_old)
    }
}

impl Candidate {
    /// Returns a candidate for an event that may notify, like the ones that the SDK gives us for the events of a sync.
    pub(crate) fn from_timeline_event(room: &Room, event: &TimelineEvent, event_id: &EventId) -> Option<Self> {
        if let TimelineEventKind::UnableToDecrypt { utd_info, .. } = &event.kind {
            // Edits and reactions never notify on their own.
            if matches!(extract_relation(event.raw()), Some((RelationType::Replacement | RelationType::Annotation, _))) { return None }
            return Some(Self::Undecrypted {
                room: room.clone(),
                event_id: event_id.to_owned(),
                session_id: utd_info.session_id.clone()?,
                thread_root_event_id: extract_thread_root(event.raw()),
            });
        }
        let actions = event.push_actions().filter(|actions| actions.iter().any(Action::should_notify))?;
        get_notifying_event(event.raw())?;
        Some(Self::Notified {
            room: room.clone(),
            event: RawAnySyncOrStrippedTimelineEvent::Sync(event.raw().clone()),
            actions: actions.to_vec(),
            is_newly_decrypted: false,
        })
    }
}

/// Returns whether the event was sent before `since`.
pub(crate) fn is_older_than(event: &TimelineEvent, since: Option<MilliSecondsSinceUnixEpoch>) -> bool {
    since.is_some_and(|since| event.timestamp().is_some_and(|timestamp| timestamp < since))
}

/// Returns whether the event is the user joining the room, rather than changing their profile there.
fn is_own_join(event: &TimelineEvent, room: &Room) -> bool {
    event.raw().get_field::<StateEventType>("type").ok().flatten() == Some(StateEventType::RoomMember)
        && is_implicit_read_receipt(event, room.own_user_id())
}
