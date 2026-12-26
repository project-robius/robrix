//! How a candidate event becomes a shown message, and how reads, dismissals and replies change notifications.

use std::{collections::BTreeSet, mem};
use futures_util::future::join_all;
use matrix_sdk::{
    Client, Room, RoomRecencyStamp, RoomState, check_validity_of_replacement_events,
    deserialized_responses::{RawAnySyncOrStrippedTimelineEvent, TimelineEvent},
    event_cache::{DecryptionRetryRequest, RedecryptorReport, RoomEventCache},
    notification_settings::RoomNotificationMode,
    serde_helpers::{extract_relation, extract_thread_root, extract_timestamp},
};
use matrix_sdk_base::RoomInfoNotableUpdateReasons;
use robius_notifications::MAX_CONVERSATION_MESSAGES;
use ruma::{
    EventId, MilliSecondsSinceUnixEpoch, OwnedEventId, OwnedRoomId, OwnedUserId, RoomId,
    events::{
        AnyStrippedStateEvent, AnySyncMessageLikeEvent, AnySyncStateEvent, AnySyncTimelineEvent, SyncMessageLikeEvent, SyncStateEvent,
        media_preview_config::MediaPreviewConfigEventContent,
        relation::RelationType,
        room::{encrypted::EncryptedEventScheme, message::{MessageType, Relation}},
    },
    push::Action,
    serde::Raw,
};
use rustc_hash::{FxHashMap, FxHashSet};
use tokio::time::{Instant, timeout_at};
use crate::{
    persistence::{HandledEvent, SavedMessage},
    settings::{app_preferences::AutoShowMedia, media_preview_config::get_room_media_rules},
    sliding_sync::{TimelineKind, get_room_event_cache, has_unread_notifying_messages, is_listed_joined_room, is_outdated_room},
};
use super::{
    NotificationKey, NotificationPrefs, OwnReceipt, PendingAction, VisibleScreens, get_conversation_id,
    images::{MessageImage, get_strictness},
    levels::{are_room_upgrades_off, makes_sound},
    push_work::ROOM_KEY_TIMEOUT,
    read_state::{ReadCheck, ThreadChange, get_read_events, is_unavailable},
    render::{MessageBody, ShownMessage, get_invite_details, get_message_content, get_message_type_text, get_sender_profile, get_tap_event_id},
    task::{NotificationKind, NotificationsTaskState, TimelineNotification},
    unsent_messages::is_message_deleted,
};

/// An event that may notify.
pub(crate) enum Candidate {
    /// An event whose push rules say to notify.
    Notified {
        room: Room,
        event: RawAnySyncOrStrippedTimelineEvent,
        actions: Vec<Action>,
        /// Whether we already had it, but couldn't decrypt it until now.
        is_newly_decrypted: bool,
    },
    /// An event the SDK couldn't decrypt yet, which may notify once its room key arrives.
    Undecrypted { room: Room, event_id: OwnedEventId, session_id: String, thread_root_event_id: Option<OwnedEventId> },
}

impl Candidate {
    fn room(&self) -> &Room {
        match self {
            Self::Notified { room, .. } | Self::Undecrypted { room, .. } => room,
        }
    }

    /// Returns the ID of its event, which an invite's stripped state event doesn't have.
    pub(crate) fn event_id(&self) -> Option<OwnedEventId> {
        match self {
            Self::Notified { event: RawAnySyncOrStrippedTimelineEvent::Sync(event), .. } => event.get_field("event_id").ok().flatten(),
            Self::Notified { .. } => None,
            Self::Undecrypted { event_id, .. } => Some(event_id.clone()),
        }
    }

    /// Returns the root of the thread that its event is in.
    fn thread_root_event_id(&self) -> Option<OwnedEventId> {
        match self {
            Self::Notified { event: RawAnySyncOrStrippedTimelineEvent::Sync(event), .. } => extract_thread_root(event),
            Self::Notified { .. } => None,
            Self::Undecrypted { thread_root_event_id, .. } => thread_root_event_id.clone(),
        }
    }

    /// Returns when its event was sent, if we know that.
    fn sent_at(&self) -> Option<MilliSecondsSinceUnixEpoch> {
        match self {
            Self::Notified { event: RawAnySyncOrStrippedTimelineEvent::Sync(event), .. } => extract_timestamp(event, MilliSecondsSinceUnixEpoch::now()),
            _ => None,
        }
    }
}

/// An event we couldn't decrypt yet, kept until its room key arrives.
pub(crate) struct UndecryptedEvent {
    pub session_id: String,
    pub thread_root_event_id: Option<OwnedEventId>,
    pub is_shown: bool,
}

/// The invites the user hasn't accepted or declined yet, which all show in one notification.
#[derive(Default)]
pub(crate) struct Invites {
    /// The ones pending before we started come first, then the rest in the order they arrived.
    pub pending: Vec<PendingInvite>,
    /// The ones from users the user ignores, which stay hidden until the user stops ignoring them.
    ignored: Vec<PendingInvite>,
    pub needs_render: bool,
    /// Whether the next render shows the notification again even if it isn't showing.
    pub needs_repost: bool,
    pub has_unsaved_changes: bool,
    /// The invites an earlier run saved, along with whether the user had seen each one.
    saved: Vec<(OwnedRoomId, bool)>,
    /// The newest recency stamp of the rooms we knew of at the start. The rooms list loads the newest rooms
    /// first, so an invite it loads later to a room that isn't newer than that was already pending then.
    known_recency_stamp: Option<RoomRecencyStamp>,
}

pub(crate) struct PendingInvite {
    pub room_id: OwnedRoomId,
    pub is_seen: bool,
    /// Whether it makes a sound when the invites notification alerts for it.
    pub has_sound: bool,
    /// Whether the next post of the invites notification alerts for it.
    pub is_new: bool,
}

impl Invites {
    pub(crate) fn new(saved: Vec<(OwnedRoomId, bool)>) -> Self {
        Self { saved, ..Self::default() }
    }

    /// Adds the invites that were already pending when this task started, which never alert,
    /// in the order an earlier run saved them and seen if the user had seen them.
    pub(crate) async fn add_known_invites(&mut self, client: &Client) {
        let invited_room_ids: Vec<OwnedRoomId> = client.invited_rooms().iter().map(|room| room.room_id().to_owned()).collect();
        let still_pending = self.saved.iter().filter(|(room_id, _)| invited_room_ids.contains(room_id)).cloned();
        let known_invites: Vec<_> = still_pending.chain(invited_room_ids.iter().map(|room_id| (room_id.clone(), false))).collect();
        for (room_id, is_seen) in known_invites {
            if !self.contains(&room_id) {
                self.pending.push(PendingInvite { room_id, is_seen, has_sound: false, is_new: false });
            }
        }
        self.update_ignored_invites(client).await;
        self.has_unsaved_changes |= self.pending.iter()
            .map(|invite| (&invite.room_id, invite.is_seen))
            .ne(self.saved.iter().map(|(room_id, is_seen)| (room_id, *is_seen)));
        self.known_recency_stamp = client.rooms().iter().filter_map(|room| room.recency_stamp()).max();
    }

    /// Hides the invites from users the user ignores, and brings back the ones from users they don't ignore anymore.
    async fn update_ignored_invites(&mut self, client: &Client) {
        let mut invites = mem::take(&mut self.ignored);
        // We don't keep track of what happened to these.
        invites.retain(|invite| client.get_room(&invite.room_id).is_some_and(|room| room.state() == RoomState::Invited));
        invites.append(&mut self.pending);
        for invite in invites {
            let is_ignored = match client.get_room(&invite.room_id) {
                Some(room) => get_invite_details(&room).await.is_none(),
                None => false,
            };
            if is_ignored {
                self.ignored.push(PendingInvite { is_new: false, ..invite });
            } else if !self.contains(&invite.room_id) {
                self.pending.push(invite);
            }
        }
    }

    /// Adds an invite that the notification service extension showed, which doesn't alert again.
    pub(crate) fn add_pushed_invite(&mut self, room_id: &RoomId) {
        if self.contains(room_id) { return }
        self.pending.push(PendingInvite { room_id: room_id.to_owned(), is_seen: false, has_sound: false, is_new: false });
        self.has_unsaved_changes = true;
    }

    /// Returns the invites the user hasn't seen, in the order we keep them.
    pub(crate) fn get_unseen_invites(&self) -> impl Iterator<Item = &PendingInvite> {
        self.pending.iter().filter(|invite| !invite.is_seen)
    }

    pub(crate) fn contains(&self, room_id: &RoomId) -> bool {
        self.pending.iter().any(|invite| invite.room_id == room_id)
    }

    fn mark_invite_as_seen(&mut self, room_id: &RoomId) {
        if let Some(invite) = self.pending.iter_mut().find(|invite| invite.room_id == room_id && !invite.is_seen) {
            invite.is_seen = true;
            self.needs_render = true;
            self.has_unsaved_changes = true;
        }
    }

    fn mark_all_invites_as_seen(&mut self) {
        if self.pending.iter().any(|invite| !invite.is_seen) {
            self.pending.iter_mut().for_each(|invite| invite.is_seen = true);
            self.needs_render = true;
            self.has_unsaved_changes = true;
        }
    }

    pub(crate) fn remove_invite(&mut self, room_id: &RoomId) {
        let Some(index) = self.pending.iter().position(|invite| invite.room_id == room_id) else { return };
        if !self.pending.remove(index).is_seen {
            self.needs_render = true;
        }
        self.has_unsaved_changes = true;
    }
}

impl NotificationsTaskState {
    /// Judges an event that may notify, or has it wait until candidates in its room can be judged.
    pub(crate) async fn judge_candidate(&mut self, candidate: Candidate) {
        let room_id = candidate.room().room_id().to_owned();
        self.waiting.entry(room_id.clone()).or_default().push(candidate);
        self.judge_waiting_candidates_in_room(&room_id).await;
    }

    /// Judges every waiting candidate.
    ///
    /// Call it once candidates can be judged again: after a UI attaches, after a fresh login's first sync,
    /// or after we take over what an earlier run left showing.
    pub(crate) async fn judge_waiting_candidates(&mut self) {
        let room_ids: Vec<OwnedRoomId> = self.waiting.keys().cloned().collect();
        for room_id in room_ids {
            self.judge_waiting_candidates_in_room(&room_id).await;
        }
    }

    pub(crate) async fn on_room_event_cache_updated(&mut self, room_id: &RoomId) {
        self.cancel_notices_about_deleted_messages(room_id).await;
        if self.get_room_notifications(room_id).next().is_some() && let Some(room) = self.client.get_room(room_id) {
            self.apply_redactions_and_edits(&room).await;
            // The user posting from another device counts as reading.
            self.remove_read_messages(&room).await;
        }
        self.judge_waiting_candidates_in_room(room_id).await;
    }

    /// Handles a change to the user's read receipts or membership in a room.
    pub(crate) async fn on_room_info_updated(&mut self, room_id: &RoomId, reasons: RoomInfoNotableUpdateReasons) {
        let room = self.client.get_room(room_id);
        let is_membership_changed = reasons.contains(RoomInfoNotableUpdateReasons::MEMBERSHIP);
        let state = room.as_ref().map(|room| room.state());
        // Accepting, declining or losing an invite is the only thing that removes it. If a push showed one that the user accepted
        // on another device before we got its room, that's no change to us.
        if state == Some(RoomState::Joined) || is_membership_changed && state != Some(RoomState::Invited) {
            self.invites.remove_invite(room_id);
        }
        if is_membership_changed {
            // The user left the room, or was kicked or banned from it.
            if !matches!(state, Some(RoomState::Joined | RoomState::Invited | RoomState::Knocked)) {
                // Its threads that we know of are conversations of their own.
                let thread_conversation_ids: FxHashSet<String> = self.timelines.keys()
                    .chain(self.posted_messages.keys())
                    .filter(|timeline| timeline.room_id() == room_id && timeline.thread_root_event_id().is_some())
                    .map(get_conversation_id)
                    .collect();
                self.remove_room_notifications(room_id);
                self.cancel_status_notices(room_id, |_| true);
                self.waiting.remove(room_id);
                self.undecrypted.remove(room_id);
                self.handled.remove_room(room_id);
                self.gaps.remove_room(room_id);
                self.handle_crate_result(robius_notifications::remove_conversation(room_id.as_str()));
                for conversation_id in thread_conversation_ids {
                    self.handle_crate_result(robius_notifications::remove_conversation(&conversation_id));
                }
            }
        }
        let Some(room) = room else { return };
        let is_first_update = !self.updated_rooms.contains(room_id) && self.updated_rooms.insert(room_id.to_owned());
        // Joining a room outdates the room it replaced, but the first update for a newly joined room
        // has no membership change, so we check on that first update too.
        if (is_membership_changed || is_first_update)
            && let Some(predecessor) = room.predecessor_room()
            && self.client.get_room(&predecessor.room_id).is_some_and(|old_room| is_outdated_room(&old_room))
        {
            self.remove_room_notifications(&predecessor.room_id);
            self.update_badge_for_room(&predecessor.room_id);
        }
        // Once the user joins a room's successor, the old room is hidden,
        // so its notifications and badge count go too.
        if (self.get_room_notifications(room_id).next().is_some() || self.badge.rooms.contains(room_id)) && is_outdated_room(&room) {
            self.remove_room_notifications(room_id);
            self.update_badge_for_room(room_id);
        }
        if reasons.contains(RoomInfoNotableUpdateReasons::READ_RECEIPT) {
            self.remove_read_messages(&room).await;
        }
    }

    /// Handles a sync bringing one of the user's own read receipts, e.g. from another device.
    pub(crate) async fn on_own_receipt_received(&mut self, room_id: &RoomId) {
        let Some(room) = self.client.get_room(room_id) else { return };
        self.remove_read_messages(&room).await;
        self.thread_watchers.start_receipt_checks(room_id);
        self.update_thread_watchers(room_id);
    }

    /// Removes the shown messages of a thread that the user read, here or on another device.
    pub(crate) async fn on_watched_thread_changed(&mut self, change: ThreadChange) {
        match change {
            ThreadChange::Receipts { room_id } => {
                if let Some(room) = self.client.get_room(&room_id) {
                    self.remove_read_messages(&room).await;
                }
            }
            ThreadChange::ReadUntil { room_id, thread_root_event_id, time } => {
                self.remove_shown_messages(&room_id, |message| {
                    message.thread_root_event_id.as_ref() == Some(&thread_root_event_id) && message.timestamp <= time
                });
            }
        }
    }

    /// Checks every room again, after an update stream lagged and may have dropped updates.
    pub(crate) async fn recheck_all_rooms(&mut self) {
        let room_ids: FxHashSet<OwnedRoomId> = self.timelines.keys()
            .map(TimelineKind::room_id)
            .chain(self.waiting.keys())
            .chain(self.invites.pending.iter().map(|invite| &invite.room_id))
            .cloned()
            .collect();
        for room_id in room_ids {
            self.on_room_info_updated(&room_id, RoomInfoNotableUpdateReasons::MEMBERSHIP | RoomInfoNotableUpdateReasons::READ_RECEIPT).await;
            self.on_room_event_cache_updated(&room_id).await;
        }
    }

    /// Handles the SDK decrypting events it couldn't before, or saying it may have missed some keys.
    pub(crate) async fn on_decryption_report(&mut self, report: RedecryptorReport) {
        match report {
            RedecryptorReport::ResolvedUtds { room_id, events } => {
                let Some(room) = self.client.get_room(&room_id) else { return };
                let Some((event_cache, _drop_handles)) = get_room_event_cache(&self.client, &room_id).await else { return };
                for event_id in events {
                    let Some(undecrypted) = remove_undecrypted_event(&mut self.undecrypted, &room_id, &event_id) else { continue };
                    let Ok(Some((event, edits))) = event_cache.find_event_with_relations(&event_id, Some(vec![RelationType::Replacement])).await else { continue };
                    if event.kind.is_utd() {
                        self.undecrypted.entry(room_id.clone()).or_default().insert(event_id, undecrypted);
                        continue;
                    }
                    let actions = event.push_actions().map(<[Action]>::to_vec).unwrap_or_default();
                    if !undecrypted.is_shown {
                        // It didn't notify as ciphertext, so now it's a new candidate.
                        if actions.iter().any(Action::should_notify) {
                            let event = RawAnySyncOrStrippedTimelineEvent::Sync(event.into_raw());
                            self.judge_candidate(Candidate::Notified { room: room.clone(), event, actions, is_newly_decrypted: true }).await;
                        }
                        continue;
                    }
                    // Its text and image replace "Encrypted message" quietly, or it goes if it turns out not to notify.
                    let decrypted = match event.raw().deserialize() {
                        Ok(decrypted @ AnySyncTimelineEvent::MessageLike(_))
                            if actions.iter().any(Action::should_notify)
                            && !matches!(extract_relation(event.raw()), Some((RelationType::Replacement, _))) => Some(decrypted),
                        _ => None,
                    };
                    let edit = get_newest_edit(&event, &edits);
                    let (tap_event_id, has_sound) = match &decrypted {
                        Some(decrypted) => (
                            get_tap_event_id(&room, decrypted).await,
                            makes_sound(&room, decrypted, event.raw(), &actions).await,
                        ),
                        None => (None, false),
                    };
                    let timeline = self.find_shown_message(&room_id, &event_id);
                    let is_updated = timeline.as_ref()
                        .and_then(|timeline| self.timelines.get_mut(timeline))
                        .and_then(|state| state.messages.iter_mut().find(|message| message.event_id == event_id))
                        .and_then(|message| {
                            (message.body, message.image) = get_message_content(decrypted.as_ref()?, edit.as_ref(), &message.sender_name)?;
                            message.tap_event_id = tap_event_id;
                            message.is_mention = actions.iter().any(Action::is_highlight);
                            message.has_sound = has_sound;
                            Some(())
                        })
                        .is_some();
                    match timeline {
                        Some(timeline) if is_updated => self.mark_for_render(&timeline),
                        _ => self.remove_shown_messages(&room_id, |message| message.event_id == event_id),
                    }
                }
            }
            RedecryptorReport::Lagging | RedecryptorReport::BackupAvailable => {
                let Some(event_cache) = self.client.event_cache() else { return };
                for (room_id, events) in &self.undecrypted {
                    event_cache.request_decryption(DecryptionRetryRequest {
                        room_id: room_id.clone(),
                        utd_session_ids: events.values().map(|undecrypted| undecrypted.session_id.clone()).collect(),
                        refresh_info_session_ids: BTreeSet::new(),
                    });
                }
            }
        }
    }

    /// Removes the shown messages of users the user now ignores, and hides their invites.
    pub(crate) async fn on_ignored_users_changed(&mut self, ignored_user_ids: &[OwnedUserId]) {
        let room_ids: FxHashSet<OwnedRoomId> = self.timelines.keys().map(|timeline| timeline.room_id().clone()).collect();
        for room_id in room_ids {
            self.remove_shown_messages(&room_id, |message| ignored_user_ids.contains(&message.sender_id));
        }
        self.invites.update_ignored_invites(&self.client).await;
        self.invites.needs_render = true;
        self.invites.has_unsaved_changes = true;
    }

    /// Records what's on screen now, and clears what the user just opened that doesn't need to stay up.
    pub(crate) fn on_visible_screens_changed(&mut self, visible: VisibleScreens) {
        let previously_visible = mem::replace(&mut self.visible, visible);
        if self.is_app_active {
            self.clear_viewed_screens(&previously_visible);
        }
    }

    /// Stores new notification prefs, and takes down or re-renders what's shown to match them.
    pub(crate) fn on_prefs_changed(&mut self, prefs: NotificationPrefs) {
        let old_prefs = self.prefs.replace(prefs.clone());
        if old_prefs.as_ref() == Some(&prefs) { return }
        if !prefs.is_enabled {
            // Nothing shown before comes back once they're turned on again.
            let timelines: Vec<TimelineKind> = self.timelines.keys().cloned().collect();
            for timeline in timelines {
                self.remove_timeline_notification(&timeline);
            }
            self.invites.mark_all_invites_as_seen();
            self.invites.needs_render = true;
        } else if let Some(old_prefs) = old_prefs {
            let is_hiding_content = old_prefs.is_content_shown && !prefs.is_content_shown;
            let has_look_changed = old_prefs.is_content_shown != prefs.is_content_shown
                || old_prefs.are_user_avatars_hidden != prefs.are_user_avatars_hidden
                || old_prefs.are_room_avatars_hidden != prefs.are_room_avatars_hidden;
            for notification in self.timelines.values_mut() {
                // A replied or leftover notification has no messages to re-render, so hiding content takes it down.
                notification.needs_render |= is_hiding_content || (has_look_changed && !notification.messages.is_empty());
            }
            self.on_auto_show_media_changed(self.get_auto_show_media(&old_prefs));
        }
    }

    /// Follows the account's media preview config, which a UI only puts in the prefs once it loads it.
    pub(crate) fn on_media_preview_config_changed(&mut self, config: MediaPreviewConfigEventContent) {
        let old_auto_show_media = self.prefs.as_ref().map(|prefs| self.get_auto_show_media(prefs));
        self.account_auto_show_media = Some(config.media_previews.unwrap_or_default().into());
        if let Some(old_auto_show_media) = old_auto_show_media {
            self.on_auto_show_media_changed(old_auto_show_media);
        }
    }

    /// Re-renders the notifications whose images show or hide now that others' images show right away
    /// somewhere else than `old_auto_show_media` said.
    fn on_auto_show_media_changed(&mut self, old_auto_show_media: AutoShowMedia) {
        let Some(prefs) = &self.prefs else { return };
        let auto_show_media = self.get_auto_show_media(prefs);
        // While notifications hide what messages say, they show no images either way.
        if auto_show_media == old_auto_show_media || !prefs.is_content_shown { return }
        let is_hiding_images = get_strictness(auto_show_media) > get_strictness(old_auto_show_media);
        for (timeline, notification) in &mut self.timelines {
            notification.needs_render |= if notification.messages.is_empty() {
                // A replied or leftover notification has no messages to re-render, so hiding its images takes it down.
                is_hiding_images && self.posted_messages.get(timeline).is_some_and(|posted|
                    posted.iter().any(|message| message.image_file.is_some())
                )
            } else {
                notification.messages.iter().any(|message| message.image.is_some())
            };
        }
    }

    /// Re-renders the room's notifications whose images may show or hide now, after a sync brought
    /// the room's join rule or the user's media preview config for it.
    pub(crate) async fn on_room_media_rules_changed(&mut self, room_id: &RoomId) {
        // While notifications hide what messages say, they show no images either way.
        let Some(prefs) = self.prefs.as_ref().filter(|prefs| prefs.is_content_shown) else { return };
        let auto_show_media = self.get_auto_show_media(prefs);
        let mut are_others_images_hidden = None;
        for timeline in self.get_room_timelines(room_id) {
            let Some(state) = self.timelines.get(&timeline) else { continue };
            let has_posted_images = self.posted_messages.get(&timeline).is_some_and(|posted|
                posted.iter().any(|message| message.image_file.is_some())
            );
            let needs_render = if !state.messages.is_empty() {
                state.messages.iter().any(|message| message.image.is_some())
            } else if has_posted_images && let Some(room) = self.client.get_room(room_id) {
                // A replied or leftover notification has no messages to re-render, so hiding its images takes it down.
                // A sync can also bring rules that didn't change, so it only goes if they hide others' images now.
                match are_others_images_hidden {
                    Some(are_hidden) => are_hidden,
                    None => *are_others_images_hidden.insert(
                        !get_room_media_rules(&room).await.should_show_others_media_with(auto_show_media)
                    ),
                }
            } else {
                false
            };
            if needs_render {
                self.mark_for_render(&timeline);
            }
        }
    }

    /// Updates a timeline's notification for a Reply or Mark as read that the executor took on.
    ///
    /// Returns whether we took care of that notification ourselves.
    pub(crate) async fn on_action_submitted(&mut self, action: &PendingAction) -> bool {
        let (PendingAction::Reply { user_id, room_id, read_targets, .. }
            | PendingAction::MarkAsRead { user_id, room_id, read_targets, .. }) = action;
        if *user_id != self.own_user_id { return false }
        let timeline = action.timeline();
        self.take_over_room_notifications(room_id).await;
        // The action's receipts cover each timeline up to the newest message it showed there.
        self.remove_covered_messages(room_id, read_targets.iter()).await;
        // A reply on the newest message covers all of its own timeline, while one on an older message
        // leaves the newer ones up until the sent reply covers them.
        if let PendingAction::Reply { thread_root_event_id, .. } = action
            && action.is_from_newest_message(self.posted_events.get(&timeline))
        {
            self.remove_shown_messages(room_id, |message| message.thread_root_event_id == *thread_root_event_id);
        }

        if let Some(notification) = self.timelines.get_mut(&timeline).filter(|notification| !notification.messages.is_empty()) {
            // What's left shows again, even where the action took the notification down.
            notification.needs_render = true;
            notification.needs_repost = true;
            if self.can_render() {
                self.render_timeline_notification(&timeline).await;
            }
            // An older message's action leaves the newer ones up, and the next render takes down just what it covered.
            else if action.is_from_newest_message(self.posted_events.get(&timeline)) {
                // That waits for the next render, but the notification the user acted on has to go now.
                self.cancel_notification(&action.to_notification_key());
            }
            return true;
        }
        match action {
            // It keeps no messages, so the next message starts a fresh history, and so nothing
            // re-renders over the reply's status. It waits for its timeline to be opened.
            PendingAction::Reply { .. } => {
                self.timelines.insert(timeline, TimelineNotification::new(NotificationKind::Replied));
                false
            }
            PendingAction::MarkAsRead { .. } => {
                // A leftover notification may still show newer messages we don't know, so an older message's action leaves it up.
                if self.timelines.get(&timeline).is_some_and(|notification| notification.kind != NotificationKind::Legacy)
                    || action.is_from_newest_message(self.posted_events.get(&timeline))
                {
                    self.remove_timeline_notification(&timeline);
                    // That waits for the next render, but the notification the user acted on has to go now.
                    self.cancel_notification(&action.to_notification_key());
                }
                true
            }
        }
    }

    /// Removes what one of the user's own receipts covers right away, before sync brings it back.
    pub(crate) async fn on_own_receipt_added(&mut self, receipt: OwnReceipt) {
        match receipt {
            OwnReceipt::Timeline { timeline, event_id } => {
                self.take_over_room_notifications(timeline.room_id()).await;
                let thread_root_event_id = timeline.thread_root_event_id().map(|root| &**root);
                self.remove_covered_messages(timeline.room_id(), [(&*event_id, thread_root_event_id)]).await;
            }
            OwnReceipt::Room { room_id } => {
                self.take_over_room_notifications(&room_id).await;
                // That covers everything, even the notifications we took over from an earlier run.
                self.remove_room_notifications(&room_id);
            }
        }
    }

    /// Remembers the status notice of a reply, or of a message, an edit or a deletion that hasn't been sent, so it goes
    /// once the user opens that reply's room or has that message on screen, or once they leave the room.
    pub(crate) fn on_status_notice_shown(&mut self, key: NotificationKey) {
        let (NotificationKey::ReplyStatus { .. }
            | NotificationKey::UnsentMessage { .. }
            | NotificationKey::RejectedEdit { .. }
            | NotificationKey::UnsentEdit { .. }
            | NotificationKey::UnsentDeletion { .. }) = &key else { return };
        let Some(room_id) = key.room_id() else { return };
        let notices = self.status_notices.entry(room_id.to_owned()).or_default();
        if !notices.contains(&key) {
            notices.push(key);
        }
    }

    pub(crate) fn forget_status_notice(&mut self, key: &NotificationKey) {
        if let Some(notices) = key.room_id().and_then(|room_id| self.status_notices.get_mut(room_id)) {
            notices.retain(|notice| notice != key);
        }
    }

    /// Handles the user dismissing a notification.
    ///
    /// Its events stay handled, so nothing in it alerts again.
    pub(crate) fn on_dismissed(&mut self, key: NotificationKey) {
        if self.own_user_id != key.user_id() { return }
        match &key {
            // Dismissing a timeline's notification also clears its history.
            NotificationKey::Room { .. } | NotificationKey::Thread { .. } => {
                let Some(timeline) = key.timeline() else { return };
                // If an earlier run left it and we haven't taken it over yet, we drop what it saved so the takeover can't bring it back.
                if !self.timelines.contains_key(&timeline) {
                    let id = key.to_notification_id();
                    if let Some(surviving_ids) = &mut self.surviving_ids {
                        surviving_ids.retain(|surviving_id| *surviving_id != id);
                    }
                    self.has_unsaved_posted_events |= self.posted_events.remove(&timeline).is_some();
                    self.has_unsaved_posted_events |= self.posted_messages.remove(&timeline).is_some();
                }
                self.remove_timeline_notification(&timeline);
            }
            NotificationKey::Invites { .. } => self.invites.mark_all_invites_as_seen(),
            // These don't ask to report dismissals.
            NotificationKey::ReplyStatus { .. }
            | NotificationKey::UnsentMessage { .. }
            | NotificationKey::RejectedEdit { .. }
            | NotificationKey::UnsentEdit { .. }
            | NotificationKey::UnsentDeletion { .. }
            | NotificationKey::Placeholder { .. }
            | NotificationKey::Test { .. } => {}
        }
    }

    /// Takes down a timeline's notification at the next render, dropping whatever it showed.
    pub(crate) fn remove_timeline_notification(&mut self, timeline: &TimelineKind) {
        self.clear_shown_messages(timeline);
        self.mark_for_render(timeline);
    }

    /// Takes down the notifications of the room's main timeline and threads at the next render.
    pub(crate) fn remove_room_notifications(&mut self, room_id: &RoomId) {
        for timeline in self.get_room_timelines(room_id) {
            self.remove_timeline_notification(&timeline);
        }
    }

    /// Drops all of a timeline's shown messages and what we track for them, keeping its entry.
    pub(crate) fn clear_shown_messages(&mut self, timeline: &TimelineKind) {
        let room_id = timeline.room_id();
        let Some(notification) = self.timelines.get_mut(timeline) else { return };
        for message in notification.messages.drain(..) {
            remove_undecrypted_event(&mut self.undecrypted, room_id, &message.event_id);
        }
        self.update_thread_watchers(room_id);
    }

    /// Returns whether the notification of `timeline` that an earlier run left still shows something the user hasn't read.
    ///
    /// We only know the newest event it showed in each timeline, and without those the room's count decides.
    pub(crate) async fn is_legacy_notification_unread(&self, room: &Room, timeline: &TimelineKind) -> bool {
        let Some(posted_events) = self.posted_events.get(timeline) else {
            return has_unread_notifying_messages(room);
        };
        let posted = posted_events.iter().map(|(event_id, thread_root_event_id)| (event_id, thread_root_event_id, None));
        let read_events = get_read_events(room, posted, ReadCheck::ShownMessage).await;
        posted_events.iter().any(|(event_id, _)| !read_events.contains(event_id))
    }

    /// Brings back the messages that an earlier run's notification of `timeline` showed, minus the ones read since.
    ///
    /// A room's notification from before threads had their own also showed its threads' messages,
    /// which go back into their threads' notifications, and those show again.
    ///
    /// Until the `fetch_deadline`, it fetches the ones that aren't in the event cache anymore.
    /// Returns `false` without changing anything if none were saved or an unread one can't be loaded.
    pub(crate) async fn restore_timeline_notification(&mut self, room: &Room, timeline: &TimelineKind, fetch_deadline: Option<Instant>) -> bool {
        let room_id = room.room_id();
        let Some(saved_messages) = self.posted_messages.get(timeline).cloned() else { return false };
        let Some((event_cache, _drop_handles)) = get_room_event_cache(&self.client, room_id).await else { return false };
        let mut fetched_events = match fetch_deadline {
            Some(deadline) => fetch_uncached_events(room, &event_cache, &saved_messages, deadline).await,
            None => FxHashMap::default(),
        };
        let saved_events = saved_messages.iter().map(|saved| {
            let timestamp = saved.content.as_ref().map(|content| content.timestamp)
                .or_else(|| fetched_events.get(&saved.event_id)?.as_ref()?.0.timestamp());
            (&*saved.event_id, saved.thread_root_event_id.as_deref(), timestamp)
        });
        let read_events = get_read_events(room, saved_events, ReadCheck::ShownMessage).await;
        let mut messages = Vec::new();
        let mut undecrypted_events = FxHashMap::default();
        for saved in saved_messages {
            if read_events.contains(&saved.event_id) { continue }
            let found = match fetched_events.remove(&saved.event_id) {
                Some(None) => continue,
                Some(fetched) => Ok(fetched),
                None => event_cache.find_event_with_relations(&saved.event_id, Some(vec![RelationType::Replacement])).await,
            };
            let Ok(Some((event, edits))) = found else {
                // What the notification service extension showed may not be in our event cache yet, but it's saved.
                let Some((message, session_id)) = ShownMessage::from_saved(saved) else { return false };
                if self.client.is_user_ignored(&message.sender_id).await { continue }
                if let Some(session_id) = session_id {
                    let thread_root_event_id = message.thread_root_event_id.clone();
                    undecrypted_events.insert(message.event_id.clone(), UndecryptedEvent { session_id, thread_root_event_id, is_shown: true });
                }
                messages.push(message);
                continue;
            };
            let Ok(message) = event.raw().deserialize() else { return false };
            if self.client.is_user_ignored(message.sender()).await { continue }
            let (sender_name, sender_avatar_uri) = get_sender_profile(room, message.sender()).await;
            // One that was redacted since stays gone.
            let Some((body, image)) = get_message_content(&message, get_newest_edit(&event, &edits).as_ref(), &sender_name) else { continue };
            if let Some(session_id) = get_session_id(&message) {
                let thread_root_event_id = saved.thread_root_event_id.clone();
                undecrypted_events.insert(saved.event_id.clone(), UndecryptedEvent { session_id, thread_root_event_id, is_shown: true });
            }
            let actions = event.push_actions();
            messages.push(ShownMessage {
                event_id: saved.event_id,
                thread_root_event_id: saved.thread_root_event_id,
                tap_event_id: get_tap_event_id(room, &message).await,
                sender_id: message.sender().to_owned(),
                sender_name,
                sender_avatar_uri,
                is_mention: body != MessageBody::RoomUpgraded
                    && actions.map_or(saved.is_mention, |actions| actions.iter().any(Action::is_highlight)),
                body,
                image,
                timestamp: message.origin_server_ts().min(MilliSecondsSinceUnixEpoch::now()),
                has_sound: false,
                is_new: false,
            });
        }
        if !undecrypted_events.is_empty() {
            self.undecrypted.entry(room_id.to_owned()).or_default().extend(undecrypted_events);
        }
        // Each message goes back into the notification of its own timeline, which shows again
        // unless it's the notification that showed it and we know that the OS got that.
        let is_unconfirmed = self.unconfirmed_posts.remove(&NotificationKey::for_timeline(&self.own_user_id, timeline)).is_some();
        let mut restored = FxHashMap::default();
        restored.insert(timeline.clone(), Vec::new());
        for message in messages {
            let message_timeline = TimelineKind::new(room_id.to_owned(), message.thread_root_event_id.clone());
            restored.entry(message_timeline).or_insert_with(Vec::new).push(message);
        }
        for (restored_timeline, messages) in restored {
            let needs_repost = is_unconfirmed || restored_timeline != *timeline;
            let notification = self.timelines.entry(restored_timeline)
                .or_insert_with(|| TimelineNotification::new(NotificationKind::Live));
            // A thread's own notification may be up already, with newer messages.
            let messages: Vec<ShownMessage> = messages.into_iter()
                .filter(|message| !notification.messages.iter().any(|shown| shown.event_id == message.event_id))
                .collect();
            notification.messages.splice(0..0, messages);
            let num_dropped = notification.messages.len().saturating_sub(MAX_CONVERSATION_MESSAGES);
            for dropped in notification.messages.drain(..num_dropped) {
                remove_undecrypted_event(&mut self.undecrypted, room_id, &dropped.event_id);
            }
            notification.kind = NotificationKind::Live;
            notification.needs_render = true;
            notification.needs_repost |= needs_repost;
        }
        // The user may have read them since that run.
        self.thread_watchers.start_receipt_checks(room_id);
        self.update_thread_watchers(room_id);
        true
    }

    /// Takes over an earlier run's notifications in this room without waiting for the initial sync,
    /// so what the user just did covers their messages.
    async fn take_over_room_notifications(&mut self, room_id: &RoomId) {
        let Some(room) = self.client.get_room(room_id).filter(is_listed_joined_room) else { return };
        let timelines: Vec<TimelineKind> = self.posted_messages.keys()
            .filter(|timeline| timeline.room_id() == room_id)
            .cloned()
            .collect();
        for timeline in timelines {
            // Restoring a room's notification from before threads had their own can bring back a thread's.
            if !self.timelines.contains_key(&timeline) {
                self.restore_timeline_notification(&room, &timeline, None).await;
            }
        }
    }

    /// Returns whether an earlier run's notification in this room still waits to be taken over.
    pub(crate) fn has_unrestored_notifications(&self, room_id: &RoomId) -> bool {
        self.posted_messages.keys().any(|timeline| timeline.room_id() == room_id && !self.timelines.contains_key(timeline))
    }

    /// Returns whether we can judge candidates now: not without a UI or a push we're handling,
    /// nor before a fresh login's first sync, since we don't know what's history until then.
    pub(crate) fn can_judge(&self) -> bool {
        (self.is_ui_attached || self.has_push_work()) && !self.handled.is_waiting_for_first_sync()
    }

    async fn judge_waiting_candidates_in_room(&mut self, room_id: &RoomId) {
        if !self.can_judge() { return }
        // A room an earlier run showed waits until we take its notifications over, so its new messages join the old ones.
        if self.has_unrestored_notifications(room_id) { return }
        let Some(candidates) = self.waiting.remove(room_id) else { return };
        for candidate in candidates {
            self.judge_candidate_now(candidate).await;
        }
    }

    /// Judges a candidate as its room's event cache has it, or as it came if it's not there.
    async fn judge_candidate_now(&mut self, candidate: Candidate) {
        // Invites aren't in an event cache.
        if let Candidate::Notified { room, event: RawAnySyncOrStrippedTimelineEvent::Stripped(event), actions, .. } = &candidate {
            self.judge_invite(room, event, actions).await;
            return;
        }
        let Some(event_id) = candidate.event_id() else { return };
        let room = candidate.room().clone();
        if self.handled.is_handled(room.room_id(), &event_id) { return }
        if self.is_older_than_dismissed_message(&candidate, &event_id).await {
            let event = HandledEvent { event_id, sent_at: candidate.sent_at(), was_shown: false };
            self.mark_event_as_handled(room.room_id(), event).await;
            return;
        }
        // The event cache's copy is the freshest one, since it's decrypted or redacted in place.
        // It gets a sync's events before we get their candidates, so there's no use in waiting for a missing one:
        // someone was blocked meanwhile, which empties the event cache.
        let cached_event = match get_room_event_cache(&self.client, room.room_id()).await {
            Some((event_cache, _drop_handles)) =>
                event_cache.find_event_with_relations(&event_id, Some(vec![RelationType::Replacement])).await.ok().flatten(),
            None => None,
        };
        match candidate {
            Candidate::Notified { event: RawAnySyncOrStrippedTimelineEvent::Sync(event), actions, .. } => {
                let (event, actions, edit) = match cached_event {
                    // We judge a reference like a poll response by its real push rules, so only once it's decrypted.
                    Some((cached_event, _)) if cached_event.kind.is_utd()
                        && matches!(extract_relation(cached_event.raw()), Some((RelationType::Reference, _))) => return,
                    Some((cached_event, edits)) => {
                        let actions = cached_event.push_actions().map_or(actions, <[Action]>::to_vec);
                        let edit = get_newest_edit(&cached_event, &edits);
                        (cached_event.into_raw(), actions, edit)
                    }
                    None => (event, actions, None),
                };
                self.judge_timeline_event(&room, &event_id, &event, &actions, edit).await;
            }
            Candidate::Undecrypted { session_id, thread_root_event_id, .. } => {
                let Some((cached_event, edits)) = cached_event else { return };
                if !cached_event.kind.is_utd() {
                    // It was decrypted before we got to it, so it's judged like any other event.
                    let actions = cached_event.push_actions().map(<[Action]>::to_vec).unwrap_or_default();
                    if actions.iter().any(Action::should_notify) {
                        let edit = get_newest_edit(&cached_event, &edits);
                        self.judge_timeline_event(&room, &event_id, cached_event.raw(), &actions, edit).await;
                    }
                    return;
                }
                let room_id = room.room_id();
                let sent_at = extract_timestamp(cached_event.raw(), MilliSecondsSinceUnixEpoch::now());
                if sent_at.is_none_or(|sent_at| self.handled.is_history(sent_at)) {
                    self.mark_event_as_handled(room_id, HandledEvent { event_id, sent_at, was_shown: false }).await;
                    return;
                }
                // We keep it in case it notifies once its room key arrives, which never happens in a muted room.
                let is_new = !self.undecrypted.get(room_id).is_some_and(|events| events.contains_key(&event_id))
                    && cached_event.sender().is_some_and(|sender| sender != room.own_user_id());
                if is_new && room.user_defined_notification_mode().await != Some(RoomNotificationMode::Mute) {
                    let undecrypted = UndecryptedEvent { session_id, thread_root_event_id, is_shown: false };
                    self.undecrypted.entry(room_id.to_owned()).or_default().insert(event_id, undecrypted);
                    self.room_key_deadline = Some(Instant::now() + ROOM_KEY_TIMEOUT);
                }
            }
            Candidate::Notified { .. } => {}
        }
    }

    /// Returns whether the event came before a message in its timeline that we already showed, and that the user then
    /// dismissed or read, so it doesn't show anymore either.
    ///
    /// We get such an event late if a sync skipped it, or if the notification service extension left it out.
    async fn is_older_than_dismissed_message(&self, candidate: &Candidate, event_id: &EventId) -> bool {
        // Whether this one notifies wasn't clear before.
        if matches!(candidate, Candidate::Notified { is_newly_decrypted: true, .. }) { return false }
        let room_id = candidate.room().room_id();
        let thread_root_event_id = candidate.thread_root_event_id();
        // It joins what's still showing. A notification without messages goes with the next render, unless an earlier run
        // or a quick reply left it.
        let timeline = TimelineKind::new(room_id.to_owned(), thread_root_event_id.clone());
        if self.timelines.get(&timeline).is_some_and(|shown| shown.kind != NotificationKind::Live || !shown.messages.is_empty()) { return false }
        let Some((event_cache, _drop_handles)) = get_room_event_cache(&self.client, room_id).await else { return false };
        let was_newer_one_shown = event_cache.rfind_map_event_in_memory_by(|event| {
            let cached_event_id = event.event_id()?;
            if cached_event_id == event_id { return Some(false) }
            let was_shown = self.handled.was_shown(room_id, cached_event_id)
                && extract_thread_root(event.raw()) == thread_root_event_id
                // One that got deleted since doesn't count.
                && get_notifying_event(event.raw()).is_some();
            was_shown.then_some(true)
        }).await;
        matches!(was_newer_one_shown, Ok(Some(true)))
    }

    /// Judges a timeline event whose push rules say to notify, adding it to its timeline's notification if it should show.
    async fn judge_timeline_event(
        &mut self,
        room: &Room,
        event_id: &EventId,
        event: &Raw<AnySyncTimelineEvent>,
        actions: &[Action],
        edit: Option<MessageType>,
    ) {
        let room_id = room.room_id();
        if self.find_shown_message(room_id, event_id).is_some() { return }
        let message = self.get_message_to_show(room, event, actions, edit.as_ref()).await;
        let sent_at = extract_timestamp(event, MilliSecondsSinceUnixEpoch::now());
        self.mark_event_as_handled(room_id, HandledEvent { event_id: event_id.to_owned(), sent_at, was_shown: message.is_some() }).await;
        match message {
            Some((message, session_id)) => self.add_shown_message(room_id, message, session_id).await,
            None => { remove_undecrypted_event(&mut self.undecrypted, room_id, event_id); }
        }
    }

    /// Remembers that we handled an event, at its place among the others that we handled in the room.
    pub(crate) async fn mark_event_as_handled(&mut self, room_id: &RoomId, event: HandledEvent) {
        match self.count_newer_events(room_id, &event.event_id, |id| self.handled.is_handled(room_id, id)).await {
            (num_newer_events, true) => self.handled.mark_event_as_handled(room_id, event, num_newer_events),
            // The SDK may have unloaded it, and then only the timestamps can tell.
            (_, false) => self.handled.mark_events_as_handled(room_id, [event]),
        }
    }

    /// Returns the message to show for an event, or `None` if it shouldn't notify.
    ///
    /// Alongside it comes the event's session ID while we can't decrypt it.
    async fn get_message_to_show(
        &self,
        room: &Room,
        raw_event: &Raw<AnySyncTimelineEvent>,
        actions: &[Action],
        edit: Option<&MessageType>,
    ) -> Option<(ShownMessage, Option<String>)> {
        let event = get_notifying_event(raw_event)?;
        if !is_listed_joined_room(room) { return None }
        let timestamp = event.origin_server_ts().min(MilliSecondsSinceUnixEpoch::now());
        if self.handled.is_history(timestamp)
            || self.prefs.as_ref().is_some_and(|prefs| !prefs.is_enabled)
            || !self.is_available
            || !actions.iter().any(Action::should_notify)
            || self.client.is_user_ignored(event.sender()).await
            || (matches!(event, AnySyncTimelineEvent::State(_)) && are_room_upgrades_off(&self.client).await)
        {
            return None;
        }

        let thread_root_event_id = extract_thread_root(raw_event);
        if !get_read_events(room, [(event.event_id(), thread_root_event_id.as_deref(), None)], ReadCheck::Candidate).await.is_empty() {
            return None;
        }
        let timeline = TimelineKind::new(room.room_id().to_owned(), thread_root_event_id.clone());
        if self.is_app_active && self.visible.timelines.contains(&timeline) { return None }

        let has_sound = makes_sound(room, &event, raw_event, actions).await;
        build_shown_message(room, &event, thread_root_event_id, actions, has_sound, edit).await
    }

    /// Adds a new invite to the invites notification.
    async fn judge_invite(&mut self, room: &Room, event: &Raw<AnyStrippedStateEvent>, actions: &[Action]) {
        let room_id = room.room_id();
        if room.state() != RoomState::Invited || self.invites.contains(room_id) { return }
        if let Ok(Some(inviter_id)) = event.get_field::<OwnedUserId>("sender")
            && self.client.is_user_ignored(&inviter_id).await
        {
            return;
        }
        self.invites.has_unsaved_changes = true;
        // It was already pending when we started, so it never alerts.
        if let Some(recency_stamp) = room.recency_stamp()
            && self.invites.known_recency_stamp.is_some_and(|known_recency_stamp| recency_stamp <= known_recency_stamp)
        {
            let is_seen = self.invites.saved.iter().any(|(saved_room_id, is_seen)| saved_room_id == room_id && *is_seen);
            self.invites.pending.insert(0, PendingInvite { room_id: room_id.to_owned(), is_seen, has_sound: false, is_new: false });
            return;
        }
        // With notifications off it counts as seen, so turning them on doesn't show it.
        let is_seen = self.prefs.as_ref().is_some_and(|prefs| !prefs.is_enabled) || !self.is_available;
        self.invites.pending.push(PendingInvite {
            room_id: room_id.to_owned(),
            is_seen,
            has_sound: actions.iter().any(|action| action.sound().is_some()),
            is_new: !is_seen,
        });
        if !is_seen {
            self.invites.needs_render = true;
        }
    }

    /// Adds a message to its timeline's notification, in timeline order.
    ///
    /// It alerts if it's the newest, while an older one the server sent late only alerts if it's the first mention.
    async fn add_shown_message(&mut self, room_id: &RoomId, mut message: ShownMessage, session_id: Option<String>) {
        let timeline = TimelineKind::new(room_id.to_owned(), message.thread_root_event_id.clone());
        let (mut num_newer_messages, is_in_memory) = self.count_newer_messages(&timeline, &message.event_id).await;
        let state = self.timelines.entry(timeline).or_insert_with(|| TimelineNotification::new(NotificationKind::Live));
        // The SDK may have unloaded it, and then only the timestamps can tell.
        if !is_in_memory {
            num_newer_messages = state.messages.iter().filter(|shown| shown.timestamp > message.timestamp).count();
        }
        let index = state.messages.len().saturating_sub(num_newer_messages);
        // It would be the first message the cap drops.
        if index == 0 && state.messages.len() >= MAX_CONVERSATION_MESSAGES {
            remove_undecrypted_event(&mut self.undecrypted, room_id, &message.event_id);
            return;
        }
        let is_first_mention = message.is_mention && !state.messages.iter().any(|shown| shown.is_mention);
        message.is_new = num_newer_messages == 0 || is_first_mention;
        if let Some(session_id) = session_id {
            let undecrypted = UndecryptedEvent {
                session_id,
                thread_root_event_id: message.thread_root_event_id.clone(),
                is_shown: true,
            };
            self.undecrypted.entry(room_id.to_owned()).or_default().insert(message.event_id.clone(), undecrypted);
            self.room_key_deadline = Some(Instant::now() + ROOM_KEY_TIMEOUT);
        }
        // A new message replaces what a quick reply or an earlier run left.
        state.kind = NotificationKind::Live;
        state.needs_render = true;
        state.messages.insert(index, message);
        let num_dropped = state.messages.len().saturating_sub(MAX_CONVERSATION_MESSAGES);
        for dropped in state.messages.drain(..num_dropped) {
            remove_undecrypted_event(&mut self.undecrypted, room_id, &dropped.event_id);
        }
        self.update_thread_watchers(room_id);
    }

    /// Returns how many of the timeline's shown messages come after `event_id` in its room's event cache,
    /// and whether `event_id` is in memory at all.
    ///
    /// A shown message that isn't in memory is older than any that is, so it doesn't count.
    async fn count_newer_messages(&self, timeline: &TimelineKind, event_id: &EventId) -> (usize, bool) {
        let Some(state) = self.timelines.get(timeline).filter(|state| !state.messages.is_empty()) else { return (0, false) };
        let shown_event_ids: FxHashSet<&EventId> = state.messages.iter().map(|shown| &*shown.event_id).collect();
        self.count_newer_events(timeline.room_id(), event_id, |id| shown_event_ids.contains(id)).await
    }

    /// Returns how many of the events that `should_count` picks come after `event_id` in the room's event cache,
    /// and whether `event_id` is in memory at all.
    pub(crate) async fn count_newer_events(&self, room_id: &RoomId, event_id: &EventId, should_count: impl Fn(&EventId) -> bool) -> (usize, bool) {
        let Some((event_cache, _drop_handles)) = get_room_event_cache(&self.client, room_id).await else { return (0, false) };
        let mut num_newer_events = 0;
        let found = event_cache.rfind_map_event_in_memory_by(|event| {
            let cached_event_id = event.event_id()?;
            if cached_event_id == event_id { return Some(()) }
            if should_count(cached_event_id) {
                num_newer_events += 1;
            }
            None
        }).await;
        (num_newer_events, matches!(found, Ok(Some(()))))
    }

    /// Returns the timeline whose notification shows the room's message `event_id`, if one does.
    fn find_shown_message(&self, room_id: &RoomId, event_id: &EventId) -> Option<TimelineKind> {
        self.get_room_notifications(room_id)
            .find(|(_, notification)| notification.messages.iter().any(|message| message.event_id == event_id))
            .map(|(timeline, _)| timeline.clone())
    }

    /// Removes the shown messages in the room's notifications that `should_remove` picks,
    /// and re-renders those that any went from.
    fn remove_shown_messages(&mut self, room_id: &RoomId, mut should_remove: impl FnMut(&mut ShownMessage) -> bool) {
        let mut is_any_removed = false;
        for (timeline, notification) in self.timelines.iter_mut().filter(|(timeline, _)| timeline.room_id() == room_id) {
            let removed: Vec<ShownMessage> = notification.messages.extract_if(.., &mut should_remove).collect();
            if removed.is_empty() { continue }
            let posted_messages = self.posted_messages.get(timeline).map_or(&[][..], Vec::as_slice);
            notification.has_removed_posted_messages |= removed.iter()
                .any(|message| posted_messages.iter().any(|posted| posted.event_id == message.event_id));
            notification.needs_render = true;
            for message in removed {
                remove_undecrypted_event(&mut self.undecrypted, room_id, &message.event_id);
            }
            is_any_removed = true;
        }
        if is_any_removed {
            self.update_thread_watchers(room_id);
        }
    }

    /// Removes the room's shown messages that come up to one of `targets` in that target's timeline.
    ///
    /// Each target comes with its thread's root, or `None` if it's in the main timeline.
    async fn remove_covered_messages<'a>(
        &mut self,
        room_id: &RoomId,
        targets: impl IntoIterator<Item = (&'a EventId, Option<&'a EventId>)>,
    ) {
        let mut read_event_ids: FxHashSet<OwnedEventId> = FxHashSet::default();
        for (event_id, thread_root_event_id) in targets {
            let timeline = TimelineKind::new(room_id.to_owned(), thread_root_event_id.map(ToOwned::to_owned));
            let messages = self.timelines.get(&timeline).map_or(&[][..], |notification| notification.messages.as_slice());
            let num_covered = match messages.iter().position(|message| message.event_id == event_id) {
                Some(index) => index + 1,
                // It isn't a shown message, like one that was read or redacted, so the event cache says where it is,
                // and if it can't, the receipt's echo from the server removes what it covers.
                None => match self.count_newer_messages(&timeline, event_id).await {
                    (num_newer_messages, true) => messages.len().saturating_sub(num_newer_messages),
                    (_, false) => continue,
                },
            };
            read_event_ids.extend(messages[..num_covered].iter().map(|message| message.event_id.clone()));
        }
        self.remove_shown_messages(room_id, |message| read_event_ids.contains(&message.event_id));
    }

    /// Removes the room's shown messages the user read, here or on another device.
    pub(crate) async fn remove_read_messages(&mut self, room: &Room) {
        let room_id = room.room_id();
        for timeline in self.get_room_timelines(room_id) {
            let is_legacy = self.timelines.get(&timeline).is_some_and(|notification| notification.kind == NotificationKind::Legacy);
            if is_legacy && !self.is_legacy_notification_unread(room, &timeline).await {
                self.remove_timeline_notification(&timeline);
            }
        }
        // A replied timeline has no messages, which keeps the reply's own receipt from taking it down.
        let shown_messages = self.get_room_notifications(room_id)
            .filter(|(_, notification)| notification.kind == NotificationKind::Live)
            .flat_map(|(_, notification)| &notification.messages)
            .map(|message| (&*message.event_id, message.thread_root_event_id.as_deref(), Some(message.timestamp)));
        let unshown_events = self.undecrypted.get(room_id)
            .into_iter()
            .flatten()
            .filter(|(_, undecrypted)| !undecrypted.is_shown)
            .map(|(event_id, undecrypted)| (&**event_id, undecrypted.thread_root_event_id.as_deref(), None));
        let read_events = get_read_events(room, shown_messages.chain(unshown_events), ReadCheck::ShownMessage).await;
        if read_events.is_empty() { return }
        for event_id in &read_events {
            remove_undecrypted_event(&mut self.undecrypted, room_id, event_id);
        }
        self.remove_shown_messages(room_id, |message| read_events.contains(&message.event_id));
    }

    /// Removes the room's shown messages that were redacted, and updates the text and image of edited ones.
    async fn apply_redactions_and_edits(&mut self, room: &Room) {
        let room_id = room.room_id();
        let Some((event_cache, _drop_handles)) = get_room_event_cache(&self.client, room_id).await else { return };
        let mut redacted_event_ids = FxHashSet::default();
        // The key is an edited message's event ID, and the value is its new body and image.
        let mut edited_contents = FxHashMap::default();
        for message in self.get_room_notifications(room_id).flat_map(|(_, notification)| &notification.messages) {
            let Ok(Some((event, edits))) = event_cache.find_event_with_relations(&message.event_id, Some(vec![RelationType::Replacement])).await else { continue };
            if event.raw().deserialize().is_ok_and(|event| event.is_redacted()) {
                redacted_event_ids.insert(message.event_id.clone());
                continue;
            }
            let new_content = get_newest_edit(&event, &edits)
                .map(|edit| (MessageBody::Text(get_message_type_text(&edit, &message.sender_name)), MessageImage::from_message_type(&edit)));
            if let Some((body, image)) = new_content && (body != message.body || image != message.image) {
                edited_contents.insert(message.event_id.clone(), (body, image));
            }
        }
        for (timeline, notification) in &mut self.timelines {
            if edited_contents.is_empty() { break }
            if timeline.room_id() != room_id { continue }
            for message in &mut notification.messages {
                if let Some((body, image)) = edited_contents.remove(&message.event_id) {
                    message.body = body;
                    message.image = image;
                    notification.needs_render = true;
                }
            }
        }
        self.remove_shown_messages(room_id, |message| redacted_event_ids.contains(&message.event_id));
    }

    /// Clears the replied notifications, status notices and invites on screen now that the user wasn't already looking at,
    /// along with the new messages there that haven't alerted yet.
    pub(crate) fn clear_viewed_screens(&mut self, already_viewed: &VisibleScreens) {
        let timelines: Vec<TimelineKind> = self.visible.timelines.iter()
            .filter(|timeline| !already_viewed.timelines.contains(timeline))
            .cloned()
            .collect();
        for timeline in timelines {
            let room_id = timeline.room_id();
            // Replying already read what a replied notification shows, but other notifications stay until they're read.
            if self.timelines.get(&timeline).is_some_and(|state| state.kind == NotificationKind::Replied) {
                self.remove_timeline_notification(&timeline);
            }
            // A new message that hasn't alerted yet, like one waiting for avatars or images, goes like it would if it came in now.
            self.remove_shown_messages(room_id, |message|
                message.is_new && message.thread_root_event_id.as_ref() == timeline.thread_root_event_id()
            );
            self.cancel_status_notices(room_id, |key| matches!(key, NotificationKey::ReplyStatus { .. }));
        }
        let timelines_at_bottom: Vec<TimelineKind> = self.visible.timelines_at_bottom.iter()
            .filter(|timeline| !already_viewed.timelines_at_bottom.contains(timeline))
            .cloned()
            .collect();
        for timeline in timelines_at_bottom {
            self.cancel_status_notices(timeline.room_id(), |key|
                matches!(key, NotificationKey::UnsentMessage { timeline: unsent_timeline, .. } if *unsent_timeline == timeline)
            );
        }
        let VisibleScreens { timelines, unsent_changes, .. } = self.visible.clone();
        for timeline in timelines {
            self.cancel_status_notices(timeline.room_id(), |key|
                matches!(key, NotificationKey::UnsentEdit { event_id, .. } | NotificationKey::UnsentDeletion { event_id, .. }
                    if unsent_changes.contains(event_id))
            );
        }
        let invites: Vec<OwnedRoomId> = self.visible.invites.iter()
            .filter(|room_id| !already_viewed.invites.contains(room_id))
            .cloned()
            .collect();
        for room_id in invites {
            self.invites.mark_invite_as_seen(&room_id);
        }
    }

    /// Takes down the room's notices about messages that couldn't be edited or deleted but are gone now, whoever deleted them.
    async fn cancel_notices_about_deleted_messages(&mut self, room_id: &RoomId) {
        let mut deleted_event_ids = Vec::new();
        for key in self.status_notices.get(room_id).into_iter().flatten() {
            if let NotificationKey::UnsentEdit { event_id, .. } | NotificationKey::UnsentDeletion { event_id, .. } = key
                && is_message_deleted(&self.client, room_id, event_id).await
            {
                deleted_event_ids.push(event_id.clone());
            }
        }
        if deleted_event_ids.is_empty() { return }
        self.cancel_status_notices(room_id, |key|
            matches!(key, NotificationKey::UnsentEdit { event_id, .. } | NotificationKey::UnsentDeletion { event_id, .. }
                if deleted_event_ids.contains(event_id))
        );
    }

    /// Takes down those of the room's status notices that `should_cancel` returns `true` for.
    fn cancel_status_notices(&mut self, room_id: &RoomId, should_cancel: impl Fn(&NotificationKey) -> bool) {
        let Some(notices) = self.status_notices.remove(room_id) else { return };
        let (cancelled, kept): (Vec<_>, Vec<_>) = notices.into_iter().partition(should_cancel);
        for key in cancelled {
            self.cancel_notification(&key);
        }
        if !kept.is_empty() {
            self.status_notices.insert(room_id.to_owned(), kept);
        }
    }

    pub(crate) fn mark_for_render(&mut self, timeline: &TimelineKind) {
        if let Some(notification) = self.timelines.get_mut(timeline) {
            notification.needs_render = true;
        }
    }

    /// Re-renders the room's notifications that show messages, like once an avatar or image they can show is saved.
    pub(crate) fn mark_room_for_render(&mut self, room_id: &RoomId) {
        for (timeline, notification) in &mut self.timelines {
            if timeline.room_id() == room_id && !notification.messages.is_empty() {
                notification.needs_render = true;
            }
        }
    }

    /// Watches the threads that the room's notifications show, and only those.
    pub(crate) fn update_thread_watchers(&mut self, room_id: &RoomId) {
        let mut thread_roots: FxHashSet<&EventId> = FxHashSet::default();
        for (timeline, notification) in self.timelines.iter().filter(|(timeline, _)| timeline.room_id() == room_id) {
            match notification.kind {
                NotificationKind::Legacy => thread_roots.extend(self.posted_events.get(timeline)
                    .into_iter()
                    .flat_map(|posted_events| &posted_events.threads)
                    .map(|thread| &*thread.root_event_id)
                ),
                NotificationKind::Live | NotificationKind::Replied => thread_roots.extend(
                    notification.messages.iter().filter_map(|message| message.thread_root_event_id.as_deref())
                ),
            }
        }
        self.thread_watchers.set_watched_threads(&self.client, room_id, &thread_roots);
    }
}

/// Returns a timeline event if it can notify, which only messages and room upgrades do.
pub(crate) fn get_notifying_event(raw_event: &Raw<AnySyncTimelineEvent>) -> Option<AnySyncTimelineEvent> {
    let event = raw_event.deserialize().ok()?;
    match &event {
        // An edit updates the message it replaces instead, and reactions never notify.
        AnySyncTimelineEvent::MessageLike(message) if !message.is_redacted()
            && !matches!(extract_relation(raw_event), Some((RelationType::Replacement | RelationType::Annotation, _))) => Some(event),
        AnySyncTimelineEvent::State(AnySyncStateEvent::RoomTombstone(SyncStateEvent::Original(_))) => Some(event),
        _ => None,
    }
}

/// Returns the message a notification shows for `event`, along with its session while we can't decrypt it,
/// or `None` if it was redacted or is neither a message nor a room upgrade.
///
/// The `actions` are its push actions, `has_sound` is whether it [`makes_sound`],
/// and the `edit` is the new content of its newest valid edit, if it has one.
pub(crate) async fn build_shown_message(
    room: &Room,
    event: &AnySyncTimelineEvent,
    thread_root_event_id: Option<OwnedEventId>,
    actions: &[Action],
    has_sound: bool,
    edit: Option<&MessageType>,
) -> Option<(ShownMessage, Option<String>)> {
    let (sender_name, sender_avatar_uri) = get_sender_profile(room, event.sender()).await;
    let (body, image) = get_message_content(event, edit, &sender_name)?;
    let message = ShownMessage {
        event_id: event.event_id().to_owned(),
        thread_root_event_id,
        tap_event_id: get_tap_event_id(room, event).await,
        sender_id: event.sender().to_owned(),
        sender_name,
        sender_avatar_uri,
        // By default, the push rule for room upgrades highlights them the way that mentions are.
        is_mention: body != MessageBody::RoomUpgraded && actions.iter().any(Action::is_highlight),
        body,
        image,
        timestamp: event.origin_server_ts().min(MilliSecondsSinceUnixEpoch::now()),
        has_sound,
        is_new: true,
    };
    Some((message, get_session_id(event)))
}

/// Fetches the events of saved messages that aren't in the event cache anymore, along with their edits.
/// Blocking someone empties it, for example.
///
/// An event is `None` if the homeserver doesn't return it, and it's left out if we couldn't fetch it before the deadline.
async fn fetch_uncached_events(
    room: &Room,
    event_cache: &RoomEventCache,
    saved_messages: &[SavedMessage],
    deadline: Instant,
) -> FxHashMap<OwnedEventId, Option<(TimelineEvent, Vec<TimelineEvent>)>> {
    join_all(saved_messages.iter().map(async |saved| {
        // One can show again without its event if what it says was saved.
        if saved.content.is_some() || event_cache.find_event(&saved.event_id).await.is_ok_and(|event| event.is_some()) { return None }
        let fetch = room.load_or_fetch_event_with_relations(&saved.event_id, Some(vec![RelationType::Replacement]), None);
        match timeout_at(deadline, fetch).await.ok()? {
            Ok(event_and_edits) => Some((saved.event_id.clone(), Some(event_and_edits))),
            Err(e) if is_unavailable(&e) => Some((saved.event_id.clone(), None)),
            Err(_) => None,
        }
    })).await.into_iter().flatten().collect()
}

/// Returns the new content of the newest valid edit among `edits` of `event`, if it has one.
pub(crate) fn get_newest_edit(event: &TimelineEvent, edits: &[TimelineEvent]) -> Option<MessageType> {
    edits.iter().rev()
        .filter(|edit| check_validity_of_replacement_events(
            event.raw(),
            event.encryption_info().map(|info| &**info),
            edit.raw(),
            edit.encryption_info().map(|info| &**info),
        ).is_ok())
        .find_map(|edit| match edit.raw().deserialize() {
            Ok(AnySyncTimelineEvent::MessageLike(AnySyncMessageLikeEvent::RoomMessage(SyncMessageLikeEvent::Original(edit_event)))) => {
                match edit_event.content.relates_to {
                    Some(Relation::Replacement(replacement)) => Some(replacement.new_content.msgtype),
                    _ => None,
                }
            }
            _ => None,
        })
}

/// Returns the session of an event we couldn't decrypt yet, or `None` for any other event.
fn get_session_id(event: &AnySyncTimelineEvent) -> Option<String> {
    match event {
        AnySyncTimelineEvent::MessageLike(AnySyncMessageLikeEvent::RoomEncrypted(SyncMessageLikeEvent::Original(encrypted))) => {
            match &encrypted.content.scheme {
                EncryptedEventScheme::MegolmV1AesSha2(content) => Some(content.session_id.clone()),
                _ => None,
            }
        }
        _ => None,
    }
}

/// Stops tracking an undecrypted event, dropping its room's entry once that's empty.
pub(crate) fn remove_undecrypted_event(
    undecrypted: &mut FxHashMap<OwnedRoomId, FxHashMap<OwnedEventId, UndecryptedEvent>>,
    room_id: &RoomId,
    event_id: &EventId,
) -> Option<UndecryptedEvent> {
    let events = undecrypted.get_mut(room_id)?;
    let removed = events.remove(event_id);
    if events.is_empty() {
        undecrypted.remove(room_id);
    }
    removed
}
