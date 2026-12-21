//! The pushes the notifications task is handling: while one is outstanding, the task judges and shows
//! new messages even without a UI, until what the push is about is handled or its time is up.

use std::mem;
use matrix_sdk::Client;
use ruma::{EventId, OwnedEventId, OwnedRoomId, RoomId, push::Action};
use tokio::{sync::oneshot, time::Instant};
use crate::sliding_sync::get_room_event_cache;
use super::task::NotificationsTaskState;

/// A push the task is handling.
pub(crate) struct PushWork {
    id: u64,
    room_id: Option<OwnedRoomId>,
    event_id: Option<OwnedEventId>,
    deadline: Instant,
    /// How many sync responses had come in when it arrived, since only later ones can bring what it's about.
    num_sync_responses_at_start: u64,
    /// How many sync responses had come in when we first found its event in the event cache,
    /// if it could still become a candidate then.
    num_sync_responses_when_cached: Option<u64>,
    done: oneshot::Sender<()>,
}

impl NotificationsTaskState {
    /// Returns whether a push is outstanding, which lets us judge and show new messages without a UI.
    pub(crate) fn has_push_work(&self) -> bool {
        !self.push_works.is_empty()
    }

    /// Returns when the first outstanding push runs out of time.
    pub(crate) fn get_push_deadline(&self) -> Option<Instant> {
        self.push_works.iter().map(|work| work.deadline).min()
    }

    pub(crate) fn on_push_received(
        &mut self,
        id: u64,
        room_id: Option<OwnedRoomId>,
        event_id: Option<OwnedEventId>,
        deadline: Instant,
        done: oneshot::Sender<()>,
    ) {
        if self.push_works.is_empty() {
            // Without a UI nothing was judged since the last push, so what came in since then can show now.
            self.should_judge_waiting_candidates = true;
            // We stopped watching sync responses once the initial sync was done, so the last one we saw is old.
            self.is_sync_watch_stale = self.is_initial_sync_done;
        }
        self.push_works.push(PushWork {
            id,
            room_id,
            event_id,
            deadline,
            num_sync_responses_at_start: self.num_sync_responses,
            num_sync_responses_when_cached: None,
            done,
        });
    }

    /// Ends the pushes whose events are handled or whose time is up.
    pub(crate) async fn update_push_works(&mut self) {
        let now = Instant::now();
        let mut finished_indices = Vec::new();
        for index in 0..self.push_works.len() {
            if self.push_works[index].deadline <= now || self.is_push_work_done(index).await {
                finished_indices.push(index);
            }
        }
        if finished_indices.is_empty() { return }
        // Without a UI or another push, nothing shows what's still pending, like a room waiting for its avatars.
        if !self.is_ui_attached && finished_indices.len() == self.push_works.len() {
            self.render_pending_notifications(false).await;
        }
        let mut index = 0;
        let (finished, remaining): (Vec<PushWork>, Vec<PushWork>) = mem::take(&mut self.push_works)
            .into_iter()
            .partition(|_| {
                let is_finished = finished_indices.contains(&index);
                index += 1;
                is_finished
            });
        self.push_works = remaining;
        self.end_push_works(finished).await;
    }

    /// Shows what's pending and ends the push `id`, since the OS is taking back the time it gave us for it.
    pub(crate) async fn finish_push_work(&mut self, id: u64) {
        let Some(index) = self.push_works.iter().position(|work| work.id == id) else { return };
        self.render_pending_notifications(false).await;
        let work = self.push_works.remove(index);
        self.end_push_works(vec![work]).await;
    }

    /// Saves our state and tells each push it's done, since the OS can stop us any time after that.
    ///
    /// One placeholder stands in for the messages they're about that we couldn't get.
    async fn end_push_works(&mut self, finished: Vec<PushWork>) {
        for work in finished.iter().rev() {
            if let Some(room_id) = self.get_missed_message_room(work).await {
                self.show_placeholder(room_id);
                break;
            }
        }
        self.finish_saving_state().await;
        for work in finished {
            let _ = work.done.send(());
        }
    }

    /// Returns the room of the push's event if we couldn't get that event, since no sync got through in time.
    ///
    /// While the user is using Robrix, it returns `None`, since they can see there that we're offline.
    async fn get_missed_message_room<'a>(&self, work: &'a PushWork) -> Option<&'a RoomId> {
        let (Some(room_id), Some(event_id)) = (&work.room_id, &work.event_id) else { return None };
        let has_synced = self.num_sync_responses > work.num_sync_responses_at_start;
        if has_synced || self.is_app_active || self.handled.is_handled(room_id, event_id) || self.invites.contains(room_id) { return None }
        let is_missing = matches!(get_cached_event(&self.client, room_id, event_id).await, CachedEvent::Missing);
        is_missing.then_some(room_id)
    }

    /// Returns whether we're done with what the push at `index` is about: its event was shown or skipped,
    /// or for a push without one, a sync brought the new unread counts.
    async fn is_push_work_done(&mut self, index: usize) -> bool {
        // A notification isn't up until the OS has it, and one can still wait for its avatars and images.
        if self.num_pending_shows > 0 || self.invites.needs_render { return false }
        let work = &self.push_works[index];
        let (Some(room_id), Some(event_id)) = (work.room_id.clone(), work.event_id.clone()) else {
            return self.num_sync_responses > work.num_sync_responses_at_start
                && self.is_initial_sync_done
                && !self.timelines.values().any(|notification| notification.needs_render);
        };
        if self.get_room_notifications(&room_id).any(|(_, notification)| notification.needs_render) { return false }
        if self.handled.is_handled(&room_id, &event_id) || self.invites.contains(&room_id) { return true }
        let is_waiting = self.waiting.get(&room_id).is_some_and(|candidates|
            candidates.iter().any(|candidate| candidate.event_id().as_deref() == Some(&*event_id))
        );
        let is_undecrypted = self.undecrypted.get(&room_id).is_some_and(|events| events.get(&event_id).is_some_and(|event| !event.is_shown));
        if is_waiting || is_undecrypted { return false }
        match get_cached_event(&self.client, &room_id, &event_id).await {
            CachedEvent::Missing => false,
            CachedEvent::WontNotify => true,
            // A sync response stores its events in the event cache before it sends their candidates.
            // So once one that came after we found the event there sent none for it, there's nothing left to do.
            CachedEvent::MayNotify => match self.push_works[index].num_sync_responses_when_cached {
                Some(num_sync_responses) => self.num_sync_responses > num_sync_responses,
                None => {
                    self.push_works[index].num_sync_responses_when_cached = Some(self.num_sync_responses);
                    // A sync response we haven't seen yet may be older than the one that brought the event.
                    self.is_sync_watch_stale = true;
                    false
                }
            },
        }
    }
}

/// What the event cache says about a push's event.
enum CachedEvent {
    Missing,
    /// It can still become a candidate: its push rules notify here, or we couldn't decrypt it yet.
    MayNotify,
    /// Its push rules don't notify here, so it never becomes a candidate.
    WontNotify,
}

async fn get_cached_event(client: &Client, room_id: &RoomId, event_id: &EventId) -> CachedEvent {
    let Some((event_cache, _drop_handles)) = get_room_event_cache(client, room_id).await else { return CachedEvent::Missing };
    match event_cache.find_event(event_id).await {
        // The event cache gets an event with its push actions, which also decide whether it becomes a candidate.
        Ok(Some(event)) if !event.kind.is_utd() && !event.push_actions().is_some_and(|actions| actions.iter().any(Action::should_notify)) => {
            CachedEvent::WontNotify
        }
        Ok(Some(_)) => CachedEvent::MayNotify,
        _ => CachedEvent::Missing,
    }
}
