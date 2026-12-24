//! The pushes the notifications task is handling: while one is outstanding, the task judges and shows
//! new messages even without a UI, until what the push is about is handled or its time is up.

use std::time::Duration;
use matrix_sdk::{deserialized_responses::TimelineEvent, event_cache::RoomEventCache};
use ruma::{EventId, RoomId};
use tokio::{sync::oneshot, time::Instant};
use crate::{push::PushSubject, sliding_sync::get_room_event_cache};
use super::{gaps::is_older_than, pipeline::Candidate, task::NotificationsTaskState};

/// How long pushes wait for the room key of a new message that we can't decrypt. It comes in a sync of its own,
/// which can take a little longer than the one that brings the message.
pub(crate) const ROOM_KEY_TIMEOUT: Duration = Duration::from_secs(5);

/// A push the task is handling.
pub(crate) struct PushWork {
    id: u64,
    subject: PushSubject,
    event: PushedEvent,
    deadline: Instant,
    /// How many sync responses had come in when it arrived, since only later ones can bring what it's about.
    num_sync_responses_at_start: u64,
    /// How many times syncing had covered every room when it arrived.
    num_full_syncs_at_start: u64,
    done: oneshot::Sender<()>,
}

/// How far we are with the event that a push is about.
enum PushedEvent {
    /// We don't have it yet.
    Missing,
    /// It's in the event cache and may notify. A sync response stores its events there before it sends their candidates,
    /// so its candidate only never comes if it isn't here after more than this many sync responses.
    Cached { num_sync_responses: u64 },
    /// It became a candidate, or it never notifies.
    Settled,
}

impl NotificationsTaskState {
    /// Returns whether a push is outstanding, which lets us judge and show new messages without a UI.
    pub(crate) fn has_push_work(&self) -> bool {
        !self.push_works.is_empty()
    }

    /// Returns when the first outstanding push runs out of time, or when they stop waiting for room keys.
    pub(crate) fn get_push_deadline(&self) -> Option<Instant> {
        self.push_works.iter().map(|work| work.deadline).chain(self.room_key_deadline).min()
    }

    /// Returns whether a push is outstanding that's about an event in the given room.
    pub(crate) fn has_push_in_room(&self, room_id: &RoomId) -> bool {
        self.push_works.iter().any(|work| matches!(&work.subject, PushSubject::Event { room_id: pushed_room_id, .. } if pushed_room_id == room_id))
    }

    /// Returns whether we're still getting what the push service threw away while the device was offline.
    pub(crate) fn has_dropped_pushes(&self) -> bool {
        self.push_works.iter().any(|work| work.subject == PushSubject::DroppedPushes)
    }

    pub(crate) fn on_push_received(&mut self, id: u64, subject: PushSubject, deadline: Instant, done: oneshot::Sender<()>) {
        if self.push_works.is_empty() {
            // Without a UI nothing was judged since the last push, so what came in since then can show now.
            self.should_judge_waiting_candidates = true;
        }
        self.push_works.push(PushWork {
            id,
            subject,
            event: PushedEvent::Missing,
            deadline,
            num_sync_responses_at_start: self.count_sync_responses(),
            num_full_syncs_at_start: self.num_full_syncs,
            done,
        });
    }

    /// Checks on the events that the outstanding pushes are about, and judges those that no sync gives us a candidate for,
    /// like when an earlier run got them but ended before it could judge them.
    pub(crate) async fn check_pushed_events(&mut self) {
        for index in 0..self.push_works.len() {
            let work = &self.push_works[index];
            let PushSubject::Event { room_id, event_id } = &work.subject else { continue };
            let should_judge = match work.event {
                PushedEvent::Settled => continue,
                _ if self.is_known_candidate(room_id, event_id) => {
                    self.push_works[index].event = PushedEvent::Settled;
                    continue;
                }
                _ if work.deadline <= Instant::now() => true,
                // One in a gap is judged with the rest of that gap.
                _ if self.gaps.contains(room_id) => continue,
                PushedEvent::Missing => false,
                PushedEvent::Cached { num_sync_responses } if self.num_sync_responses > num_sync_responses => true,
                PushedEvent::Cached { .. } => continue,
            };
            let (room_id, event_id) = (room_id.clone(), event_id.clone());
            let Some(room) = self.client.get_room(&room_id) else { continue };
            let Some((event_cache, _drop_handles)) = get_room_event_cache(&self.client, &room_id).await else { continue };
            let Ok(Some(event)) = event_cache.find_event(&event_id).await else { continue };
            self.push_works[index].event = match Candidate::from_timeline_event(&room, &event, &event_id) {
                Some(_) if self.is_older_than_handled_events(&event_cache, &event_id, &event).await => PushedEvent::Settled,
                Some(candidate) if should_judge => {
                    self.judge_candidate(candidate).await;
                    PushedEvent::Settled
                }
                Some(_) => PushedEvent::Cached { num_sync_responses: self.count_sync_responses() },
                None => PushedEvent::Settled,
            };
        }
    }

    /// Returns whether an event is older than all those that we remember handling in its room, though there were more.
    /// So it either notified or was skipped before, or there were too many newer messages for one notification.
    async fn is_older_than_handled_events(&self, event_cache: &RoomEventCache, event_id: &EventId, event: &TimelineEvent) -> bool {
        let room_id = event_cache.room_id();
        let Some(oldest_event_id) = self.handled.get_oldest_remembered_event(room_id) else { return false };
        match self.count_newer_events(room_id, event_id, |id| id == oldest_event_id).await {
            (0, true) => false,
            // Neither is in memory. Only then their timestamps decide, since a homeserver may send us an old message late.
            (0, false) => {
                let Ok(Some(oldest_event)) = event_cache.find_event(oldest_event_id).await else { return false };
                is_older_than(event, oldest_event.timestamp())
            }
            _ => true,
        }
    }

    /// Returns whether an event became a candidate, whether or not we could judge it already.
    fn is_known_candidate(&self, room_id: &RoomId, event_id: &EventId) -> bool {
        self.handled.is_handled(room_id, event_id)
            || self.invites.contains(room_id)
            || self.is_candidate_waiting(room_id, event_id)
    }

    /// Returns whether an event is a candidate that we can't judge yet, or not without its room key.
    fn is_candidate_waiting(&self, room_id: &RoomId, event_id: &EventId) -> bool {
        self.waiting.get(room_id).is_some_and(|candidates| candidates.iter().any(|candidate| candidate.event_id().as_deref() == Some(event_id)))
            || self.undecrypted.get(room_id).is_some_and(|events| events.get(event_id).is_some_and(|event| !event.is_shown))
    }

    /// Ends the pushes whose events are handled or whose time is up.
    pub(crate) async fn update_push_works(&mut self) {
        let now = Instant::now();
        if self.undecrypted.is_empty() || self.room_key_deadline.is_some_and(|deadline| deadline <= now) {
            self.room_key_deadline = None;
        }
        let finished_ids: Vec<u64> = self.push_works.iter()
            .filter(|work| work.deadline <= now || self.is_push_work_done(work))
            .map(|work| work.id)
            .collect();
        if finished_ids.is_empty() { return }
        // Without a UI or another push, nothing shows what's still pending, like a room waiting for its avatars.
        if !self.is_ui_attached && finished_ids.len() == self.push_works.len() {
            self.render_pending_notifications(false).await;
        }
        let finished = self.push_works.extract_if(.., |work| finished_ids.contains(&work.id)).collect();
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
            if let Some(room_id) = self.get_missed_message_room(work) {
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
    fn get_missed_message_room<'a>(&self, work: &'a PushWork) -> Option<&'a RoomId> {
        let PushSubject::Event { room_id, event_id } = &work.subject else { return None };
        let has_synced = self.num_sync_responses > work.num_sync_responses_at_start;
        let is_missing = matches!(work.event, PushedEvent::Missing) && !self.is_known_candidate(room_id, event_id);
        (is_missing && !has_synced && !self.is_app_active).then_some(room_id)
    }

    /// Returns whether we're done with what a push is about: its event was shown or skipped,
    /// or for a push without one, a sync brought the new unread counts.
    /// For those that the push service threw away, it's all that we didn't get while the device was offline.
    fn is_push_work_done(&self, work: &PushWork) -> bool {
        // A notification isn't up until the OS has it, and one can still wait for its avatars and images.
        if self.num_pending_shows > 0 || self.invites.needs_render { return false }
        // The messages that a sync skipped may not get another push, whichever room they're in,
        // and one without its room key only says that it's encrypted.
        if self.gaps.is_loading_any() || self.room_key_deadline.is_some() { return false }
        let has_nothing_to_render = || !self.timelines.values().any(|notification| notification.needs_render);
        match &work.subject {
            PushSubject::Event { room_id, event_id } => matches!(work.event, PushedEvent::Settled)
                && !self.gaps.contains(room_id)
                && !self.is_candidate_waiting(room_id, event_id)
                && !self.get_room_notifications(room_id).any(|(_, notification)| notification.needs_render),
            PushSubject::UnreadCounts => self.num_sync_responses > work.num_sync_responses_at_start
                && self.is_initial_sync_done
                && has_nothing_to_render(),
            PushSubject::DroppedPushes => self.num_full_syncs > work.num_full_syncs_at_start
                && self.gaps.is_empty()
                && self.waiting.is_empty()
                && has_nothing_to_render(),
        }
    }
}
