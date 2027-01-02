//! Sends what the user did in their rooms to their homeserver, like reading a room or pinning a message in it,
//! and keeps trying until the homeserver has it, even after Robrix was restarted.

use std::{mem, slice, sync::Arc, time::Duration};
use makepad_widgets::{LiveId, error, live_id, log, warning};
use matrix_sdk::{Client, Room, RoomState, room::{IncludeRelations, RelationsOptions}};
use matrix_sdk_base::{RawStateEventWithKeys, RoomInfoNotableUpdate, RoomInfoNotableUpdateReasons};
use ruma::{
    EventId, MilliSecondsSinceUnixEpoch, OwnedEventId, OwnedRoomId, RoomId, UserId,
    api::{
        client::receipt::create_receipt::v3::{ReceiptType, Request as CreateReceiptRequest},
        error::ErrorKind,
    },
    events::{
        AnyRoomAccountDataEventContent, AnySyncMessageLikeEvent, AnySyncTimelineEvent, StateEventType, SyncMessageLikeEvent,
        fully_read::FullyReadEventContent,
        marked_unread::MarkedUnreadEventContent,
        poll::unstable_response::UnstablePollResponseEventContent,
        receipt::{ReceiptThread, ReceiptType as ReceiptEventType},
        relation::RelationType,
        room::pinned_events::RoomPinnedEventsEventContent,
        tag::{TagEventContent, TagInfo, TagName},
    },
    serde::Raw,
    uint,
};
use rustc_hash::{FxHashMap, FxHashSet};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::json;
use tokio::{
    runtime::Handle,
    sync::{broadcast::{self, error::RecvError}, oneshot, watch},
    task::{JoinError, JoinSet},
    time::{Instant, timeout},
};
use crate::{
    home::{poll::{ChosenPollVote, PollVoteStatus, can_user_end_poll}, send_status_indicator::stringify_send_error},
    shared::popup_list::{PopupItem, PopupKind, enqueue_popup_item, enqueue_popup_notification},
    sliding_sync::{SEND_QUEUE_RETRY_DELAY, get_room_event_cache, get_send_retry_delay, is_offline, update_poll_vote_in_room, vote_action_text},
    utils::{RoomNameId, stringify_matrix_error},
};
use super::{
    SessionState,
    executor::{TaskLink, get_prefs, is_transient_error},
    read_state::load_own_receipts,
    unsent_messages::{MAX_RETRY_DELAY, QUIT_TIMEOUT},
};

const UNSENT_ROOM_ACTIONS_KEY: &[u8] = b"robrix_unsent_room_actions";
/// Where the SDK's store keeps the popups about rejected actions that the user hasn't seen yet.
const WAITING_POPUPS_KEY: &[u8] = b"robrix_waiting_room_action_popups";

/// How long we wait for the homeserver's answer, which is a bit less than the 30 seconds that iOS gives us in the background.
const SEND_TIMEOUT: Duration = Duration::from_secs(25);

/// How long to wait after sending one of the user's votes in a poll before sending another one.
///
/// Clicking through a poll's answers would otherwise send votes as fast as the homeserver takes them,
/// until it rate-limits the user, which holds up their messages too.
const POLL_VOTE_INTERVAL: Duration = Duration::from_secs(1);
/// How old a vote is if it had to wait for a connection, since it'd have been sent within about a second otherwise.
/// By then, the poll may have ended, or the user may have voted on another device.
const DELAYED_VOTE_AGE: Duration = Duration::from_secs(2);

/// Something that the user did in a room. It counts right away in Robrix, but their homeserver has to hear about it too,
/// which then tells their other devices.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum RoomAction {
    /// They read a timeline of the room, or all of them, up to this event.
    Read {
        // `ReceiptThread` can't load what it saves for `Unthreaded`, so we leave that out.
        #[serde(default, skip_serializing_if = "ruma::serde::is_default")]
        thread: ReceiptThread,
        event_id: OwnedEventId,
        /// Another event for the receipt, in case the homeserver rejects that one.
        fallback_event_id: Option<OwnedEventId>,
    },
    MoveReadMarker { event_id: OwnedEventId },
    SetUnreadFlag { is_marked_unread: bool },
    SetTag { tag: TagName, is_set: bool },
    /// They changed which messages are pinned, which everyone in the room can see.
    ChangePins(PinChanges),
    /// They voted in a poll or took back their vote. Only their latest vote counts.
    Vote { poll_start_event_id: OwnedEventId, vote: ChosenPollVote },
}

impl RoomAction {
    /// Returns whether an earlier action doesn't matter anymore after this one, which then takes over what's still needed of it.
    fn replace(&mut self, earlier: &Self) -> bool {
        match (self, earlier) {
            (Self::Read { thread, .. }, Self::Read { thread: earlier_thread, .. }) => thread == earlier_thread,
            (Self::SetTag { tag, .. }, Self::SetTag { tag: earlier_tag, .. }) => tag == earlier_tag,
            (Self::ChangePins(changes), Self::ChangePins(earlier_changes)) => {
                changes.add_earlier(earlier_changes);
                true
            }
            (Self::Vote { poll_start_event_id, .. }, Self::Vote { poll_start_event_id: earlier_poll, .. }) => poll_start_event_id == earlier_poll,
            (this, earlier) => mem::discriminant(this) == mem::discriminant(earlier),
        }
    }

    /// Returns whether the user has already read further than this, e.g., on another device, or `None` if we can't tell.
    ///
    /// If `can_fetch` is set, this asks the homeserver for the events that we don't have.
    async fn is_outdated(&self, room: &Room, can_fetch: bool) -> Option<bool> {
        let (event_id, newest_read) = match self {
            Self::Read { thread, event_id, .. } => {
                let mut receipts = load_own_receipts(room, ReceiptThread::Unthreaded).await;
                if *thread != ReceiptThread::Unthreaded {
                    receipts.extend(load_own_receipts(room, thread.clone()).await);
                }
                (event_id, receipts)
            }
            Self::MoveReadMarker { event_id } => {
                let read_marker = room.account_data_static::<FullyReadEventContent>().await.ok().flatten();
                let newest_read = read_marker.and_then(|marker| marker.deserialize().ok()).map(|marker| marker.content.event_id);
                (event_id, newest_read.into_iter().collect())
            }
            Self::SetUnreadFlag { .. } | Self::SetTag { .. } | Self::ChangePins(_) | Self::Vote { .. } => return Some(false),
        };
        let (event_cache, _drop_handles) = get_room_event_cache(&room.client(), room.room_id()).await?;
        // Going back from the newest event, we come across the newer one of the two first.
        let is_outdated = event_cache.rfind_map_event_in_memory_by(|event| {
            let id = event.event_id()?;
            if id == event_id { Some(false) } else { newest_read.iter().any(|read| read == id).then_some(true) }
        }).await.ok()?;
        if is_outdated.is_some() { return is_outdated }

        // After a burst of new messages, only those are loaded, so we go by when the events were sent.
        let get_timestamp = async |event_id: &EventId| {
            let event = if can_fetch {
                room.load_or_fetch_event(event_id, None).await.ok()
            } else {
                event_cache.find_event(event_id).await.ok().flatten()
            };
            event?.timestamp()
        };
        let timestamp = get_timestamp(event_id).await?;
        for read_event_id in &newest_read {
            if get_timestamp(read_event_id).await? > timestamp { return Some(true) }
        }
        Some(false)
    }

    /// Sends this to the homeserver, unless the user has read further meanwhile.
    async fn send(&self, room: &Room, receipt_type: ReceiptType) -> matrix_sdk::Result<()> {
        if self.is_outdated(room, true).await == Some(true) { return Ok(()) }
        let (receipt_type, thread, event_id) = match self {
            Self::Read { thread, event_id, .. } => (receipt_type, thread.clone(), event_id),
            Self::MoveReadMarker { event_id } => (ReceiptType::FullyRead, ReceiptThread::Unthreaded, event_id),
            Self::SetUnreadFlag { is_marked_unread } => {
                return room.set_account_data(MarkedUnreadEventContent::new(*is_marked_unread)).await.map(drop);
            }
            Self::SetTag { tag, is_set: true } => return room.set_tag(tag.clone(), TagInfo::new()).await.map(drop),
            Self::SetTag { tag, is_set: false } => return room.remove_tag(tag.clone()).await.map(drop),
            Self::ChangePins(changes) => return changes.send(room).await,
            Self::Vote { poll_start_event_id, vote } => return send_vote(room, poll_start_event_id, vote).await,
        };
        // The SDK's own functions for this can also clear the room's unread flag, which is an action of its own here.
        let mut request = CreateReceiptRequest::new(room.room_id().to_owned(), receipt_type, event_id.clone());
        request.thread = thread;
        room.client().send(request).await?;
        Ok(())
    }

    /// Returns the action that undoes this one, if there is one.
    fn get_opposite(&self) -> Option<Self> {
        match self {
            // They've still read it, no matter what the homeserver says.
            Self::Read { .. } | Self::MoveReadMarker { .. } => None,
            // The poll still knows their earlier vote.
            Self::Vote { .. } => None,
            Self::SetUnreadFlag { is_marked_unread } => Some(Self::SetUnreadFlag { is_marked_unread: !is_marked_unread }),
            Self::SetTag { tag, is_set } => Some(Self::SetTag { tag: tag.clone(), is_set: !is_set }),
            Self::ChangePins(PinChanges { pinned, unpinned, .. }) => {
                Some(Self::ChangePins(PinChanges { pinned: unpinned.clone(), unpinned: pinned.clone(), is_awaited: false }))
            }
        }
    }

    /// Tells the user that this takes longer, either due to the given error or because we're offline.
    fn report_delay(&mut self, room_id: &RoomId, error: Option<&matrix_sdk::Error>) {
        match self {
            Self::ChangePins(changes) => changes.report_delay(error),
            Self::Vote { poll_start_event_id, vote } => {
                vote.status = if error.is_some() { PollVoteStatus::Retrying } else { PollVoteStatus::Waiting };
                update_poll_vote_in_room(room_id, poll_start_event_id, vote);
            }
            Self::Read { .. } | Self::MoveReadMarker { .. } | Self::SetUnreadFlag { .. } | Self::SetTag { .. } => {}
        }
    }

    /// Returns what to tell the user if their homeserver rejects this with the given error.
    fn get_rejection_text(&self, room_name: &RoomNameId, error: &matrix_sdk::Error) -> String {
        let reason = match (self, error.client_api_error_kind()) {
            // They can only try these with permission, but they could have lost that since then.
            (Self::ChangePins(_) | Self::Vote { .. }, Some(ErrorKind::Forbidden)) => "you don't have permission to do that anymore.",
            (Self::Vote { .. }, _) => match error {
                matrix_sdk::Error::UnknownError(e) if e.is::<PollEnded>() => "the poll has already ended.",
                _ => stringify_send_error(error),
            },
            _ => stringify_matrix_error(error),
        };
        match self {
            Self::Read { .. } | Self::MoveReadMarker { .. } => format!(
                "Couldn't tell your homeserver that you've read {room_name}: {reason}\n\nYour other devices may still show it as unread."
            ),
            Self::SetUnreadFlag { is_marked_unread } => {
                format!("Couldn't mark {room_name} as {}: {reason}", if *is_marked_unread { "unread" } else { "read" })
            }
            Self::SetTag { tag: TagName::Favorite, is_set } => {
                format!("Couldn't {} {room_name}: {reason}", if *is_set { "favorite" } else { "un-favorite" })
            }
            Self::SetTag { is_set, .. } => {
                format!("Couldn't {} low priority for {room_name}: {reason}", if *is_set { "set" } else { "un-set" })
            }
            Self::ChangePins(changes) => {
                let (messages, changed) = changes.describe();
                format!("The {messages} couldn't be {changed} in {room_name}: {reason}")
            }
            Self::Vote { vote, .. } => format!("Couldn't {} in {room_name}: {reason}", vote_action_text(vote.answers.is_empty())),
        }
    }
}

/// The messages that the user pinned and unpinned in a room.
///
/// Other people can change the room's pinned messages too, so this only has what the user changed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct PinChanges {
    /// In the order in which they were pinned.
    pinned: Vec<OwnedEventId>,
    /// This also has the ones that were pinned again afterwards, which moves them to the end of the room's list.
    unpinned: Vec<OwnedEventId>,
    /// Whether the user is still waiting to hear how this went.
    #[serde(skip)]
    is_awaited: bool,
}

impl PinChanges {
    pub(crate) fn pin(event_id: OwnedEventId) -> Self {
        Self { pinned: vec![event_id], unpinned: Vec::new(), is_awaited: true }
    }

    pub(crate) fn unpin(event_ids: Vec<OwnedEventId>) -> Self {
        Self { pinned: Vec::new(), unpinned: event_ids, is_awaited: true }
    }

    /// Adds what the user changed before this.
    fn add_earlier(&mut self, earlier: &Self) {
        let mut pinned = earlier.pinned.clone();
        pinned.retain(|event_id| !self.pinned.contains(event_id) && !self.unpinned.contains(event_id));
        pinned.append(&mut self.pinned);
        self.pinned = pinned;
        for event_id in &earlier.unpinned {
            if !self.unpinned.contains(event_id) {
                self.unpinned.push(event_id.clone());
            }
        }
    }

    /// Makes these changes to a list of a room's pinned messages, unless it already has them.
    fn apply_to(&self, event_ids: &mut Vec<OwnedEventId>) {
        // What was pinned after a message that moves to the end has to stay behind it.
        let moved = self.pinned.iter().skip_while(|event_id| !self.unpinned.contains(event_id));
        event_ids.retain(|event_id| !self.unpinned.contains(event_id) && !moved.clone().any(|moved| moved == event_id));
        for event_id in &self.pinned {
            if !event_ids.contains(event_id) {
                event_ids.push(event_id.clone());
            }
        }
    }

    /// Returns which messages this changes, and what happens to them.
    fn describe(&self) -> (&'static str, &'static str) {
        let num_unpinned = self.unpinned.iter().filter(|event_id| !self.pinned.contains(event_id)).count();
        match (self.pinned.len(), num_unpinned) {
            (1, 0) => ("message", "pinned"),
            (_, 0) => ("messages", "pinned"),
            (0, 1) => ("message", "unpinned"),
            (0, _) => ("messages", "unpinned"),
            _ => ("pinned messages", "changed"),
        }
    }

    async fn send(&self, room: &Room) -> matrix_sdk::Result<()> {
        // Other people could have changed these since our last sync.
        let old_event_ids = load_pinned_events(room).await?;
        let mut event_ids = old_event_ids.clone();
        self.apply_to(&mut event_ids);
        let is_changed = event_ids != old_event_ids;
        let is_empty = event_ids.is_empty();
        if is_changed {
            room.send_state_event(RoomPinnedEventsEventContent::new(event_ids)).await?;
        }
        if self.is_awaited {
            let is_one = self.pinned.len() + self.unpinned.len() == 1;
            let (messages, changed) = self.describe();
            let (message, kind) = if is_one && !is_changed {
                (format!("Message was already {changed}."), PopupKind::Info)
            } else if is_empty && !is_one {
                (String::from("Unpinned all messages."), PopupKind::Success)
            } else {
                (format!("Successfully {changed} {messages}."), PopupKind::Success)
            };
            enqueue_popup_notification(message, kind, Some(4.0));
        }
        Ok(())
    }

    /// Tells the user that this takes longer, either due to the given error or because we're offline, unless they've already heard that.
    fn report_delay(&mut self, error: Option<&matrix_sdk::Error>) {
        if !mem::take(&mut self.is_awaited) { return }
        let (messages, changed) = self.describe();
        let message = match error {
            Some(e) => format!("The {messages} couldn't be {changed} yet: {} Robrix will keep trying.", stringify_matrix_error(e)),
            None => format!("You're offline. The {messages} will be {changed} automatically when you're back online."),
        };
        enqueue_popup_item(PopupItem {
            message: message.into(),
            kind: PopupKind::Warning,
            auto_dismissal_duration: Some(7.0),
            // The next one is about the earlier messages too.
            id: Some(live_id!(delayed_pins)),
        });
    }
}

/// Asks the homeserver for a room's pinned messages, the most recently pinned one last.
async fn load_pinned_events(room: &Room) -> matrix_sdk::Result<Vec<OwnedEventId>> {
    match room.load_pinned_events().await {
        // Someone deleted the event with the list, which empties it.
        Err(matrix_sdk::Error::SerdeJson(_)) => Ok(Vec::new()),
        result => result.map(Option::unwrap_or_default),
    }
}

/// Changes which messages count as pinned in Robrix, as if a sync had brought that.
async fn change_pinned_events(room: &Room, change: impl FnOnce(&mut Vec<OwnedEventId>)) {
    let result = room.update_and_save_room_info(|mut info| {
        let mut event_ids = info.pinned_event_ids().unwrap_or_default();
        change(&mut event_ids);
        // The SDK only keeps the content of this event.
        let event = Raw::new(&json!({
            "type": StateEventType::RoomPinnedEvents,
            "state_key": "",
            "sender": room.own_user_id(),
            "event_id": "$unsent",
            "origin_server_ts": MilliSecondsSinceUnixEpoch::now(),
            "content": RoomPinnedEventsEventContent::new(event_ids),
        }));
        if let Some(mut event) = event.ok().and_then(|event| RawStateEventWithKeys::try_from_raw_state_event(event.cast_unchecked())) {
            info.handle_state_event(&mut event);
        }
        (info, RoomInfoNotableUpdateReasons::empty())
    }).await;
    if let Err(e) = result {
        error!("Failed to change the pinned messages of room {}: {e}", room.room_id());
    }
}

/// We don't send a vote in a poll that has ended, which the user hears about as if their homeserver had rejected it.
#[derive(Debug, thiserror::Error)]
#[error("the poll has ended")]
struct PollEnded;

/// Why a vote that had to wait doesn't have to be sent anymore.
enum LateVote {
    /// The homeserver already has the same vote, e.g., because an earlier try did work, but we never heard back.
    AlreadySent,
    /// The user has voted again since then, on another device.
    VotedElsewhere,
    PollEnded,
}

/// Sends the user's vote in a poll, unless it comes too late to count, and tells the poll about that.
async fn send_vote(room: &Room, poll_start_event_id: &OwnedEventId, vote: &ChosenPollVote) -> matrix_sdk::Result<()> {
    let age = vote.chosen_at.to_system_time().and_then(|chosen_at| chosen_at.elapsed().ok()).unwrap_or_default();
    let late_vote = if age > DELAYED_VOTE_AGE { check_late_vote(room, poll_start_event_id, vote).await? } else { None };
    let status = match late_vote {
        None => {
            let content = UnstablePollResponseEventContent::new(vote.answers.clone(), poll_start_event_id.clone());
            // Each try has the same ID, so the homeserver doesn't take the vote twice if we never hear back.
            let transaction_id = format!("vote{}", vote.chosen_at.get()).into();
            room.send(content).with_transaction_id(transaction_id).await?;
            PollVoteStatus::Sent
        }
        Some(LateVote::AlreadySent) => PollVoteStatus::Sent,
        Some(LateVote::VotedElsewhere) => PollVoteStatus::Dropped,
        Some(LateVote::PollEnded) => return Err(matrix_sdk::Error::UnknownError(PollEnded.into())),
    };
    update_poll_vote_in_room(room.room_id(), poll_start_event_id, &ChosenPollVote { status, ..vote.clone() });
    Ok(())
}

/// Asks the homeserver what happened in a poll since the user voted in it.
async fn check_late_vote(room: &Room, poll_start_event_id: &OwnedEventId, vote: &ChosenPollVote) -> matrix_sdk::Result<Option<LateVote>> {
    let mut newest_vote = None;
    let mut end_senders = Vec::new();
    let mut from = None;
    loop {
        // These come newest first.
        let options = RelationsOptions {
            from,
            limit: Some(uint!(100)),
            include_relations: IncludeRelations::RelationsOfType(RelationType::Reference),
            ..Default::default()
        };
        let relations = match room.relations(poll_start_event_id.clone(), options).await {
            Ok(relations) => relations,
            Err(e) if is_transient_error(&e) => return Err(e),
            Err(e) => {
                warning!("Couldn't check poll {poll_start_event_id} before voting in it: {e}");
                return Ok(None);
            }
        };
        for event in &relations.chunk {
            match event.raw().deserialize() {
                Ok(AnySyncTimelineEvent::MessageLike(AnySyncMessageLikeEvent::UnstablePollResponse(SyncMessageLikeEvent::Original(response))))
                    if response.sender == room.own_user_id() =>
                {
                    newest_vote.get_or_insert(response);
                }
                Ok(AnySyncTimelineEvent::MessageLike(AnySyncMessageLikeEvent::UnstablePollEnd(SyncMessageLikeEvent::Original(end)))) => end_senders.push(end.sender),
                _ => {}
            }
        }
        from = relations.next_batch_token;
        if from.is_none() { break }
    }
    // An end doesn't count if it's from someone who can't end the poll.
    let has_ended = !end_senders.is_empty() && {
        let poll_creator = room.load_or_fetch_event(poll_start_event_id, None).await?.sender();
        let power_levels = room.power_levels_or_default().await;
        poll_creator.is_some_and(|creator| end_senders.iter().any(|sender| can_user_end_poll(sender, &creator, &power_levels)))
    };
    // The votes from this device have a transaction ID, and we send those in order.
    let voted_elsewhere = newest_vote.as_ref()
        .is_some_and(|newest| newest.origin_server_ts > vote.chosen_at && newest.unsigned.transaction_id.is_none());
    // No vote is the same as one that was taken back.
    let newest_answers = newest_vote.map(|newest| newest.content.poll_response.answers).unwrap_or_default();
    Ok(if newest_answers == vote.answers {
        Some(LateVote::AlreadySent)
    } else if voted_elsewhere {
        Some(LateVote::VotedElsewhere)
    } else {
        has_ended.then_some(LateVote::PollEnded)
    })
}

/// Keeps what the user did in their rooms until their homeserver has it, one per process.
pub(crate) struct UnsentRoomActions {
    session: watch::Receiver<SessionState>,
    link: watch::Receiver<TaskLink>,
    /// The rooms with something left to send, which the SDK's store also keeps for when Robrix gets restarted.
    rooms: FxHashMap<OwnedRoomId, UnsentRoom>,
    /// What's being sent right now, at most one action per room.
    tries: JoinSet<SendTry>,
    /// Tells us when a room changes, since a sync can undo what we haven't sent yet.
    room_updates: Option<broadcast::Receiver<RoomInfoNotableUpdate>>,
    /// The rooms where the user already heard that their homeserver rejects their read receipts.
    rooms_with_rejected_receipts: FxHashSet<OwnedRoomId>,
    /// The popups about rejected actions that wait until the user is back, since nobody would see them before that.
    waiting_popups: Vec<String>,
    /// When the next vote may be sent, see [`POLL_VOTE_INTERVAL`].
    next_vote_at: Instant,
    /// Whether there's a UI in the foreground. Otherwise, the OS decides when to try again.
    is_in_foreground: bool,
    /// Whether the user is using Robrix right now, which is always false on platforms that don't tell us.
    is_app_active: bool,
    /// While Robrix is quitting: how long that waits for what's being sent, and what lets it go on once this drops.
    quit: Option<(Instant, Arc<oneshot::Sender<()>>)>,
}

struct UnsentRoom {
    /// What's left to send, at most one of each kind.
    actions: Vec<RoomAction>,
    is_sending: bool,
    /// When to send the next one, or `None` until we have a connection again.
    send_at: Option<Instant>,
    retry_delay: Duration,
}

/// How sending an action went.
pub(crate) struct SendTry {
    room_id: OwnedRoomId,
    action: RoomAction,
    result: matrix_sdk::Result<()>,
}

/// What [`UnsentRoomActions`] waits for.
pub(crate) enum RoomActionsUpdate {
    /// Something was sent or couldn't be sent.
    Tried(Result<SendTry, JoinError>),
    RoomChanged(Result<RoomInfoNotableUpdate, RecvError>),
}

impl UnsentRoomActions {
    pub(crate) fn new(session: watch::Receiver<SessionState>, link: watch::Receiver<TaskLink>) -> Self {
        Self {
            session,
            link,
            rooms: FxHashMap::default(),
            tries: JoinSet::new(),
            room_updates: None,
            rooms_with_rejected_receipts: FxHashSet::default(),
            waiting_popups: Vec::new(),
            next_vote_at: Instant::now(),
            is_in_foreground: false,
            is_app_active: false,
            quit: None,
        }
    }

    fn get_client(&self) -> Option<Client> {
        match &*self.session.borrow() {
            SessionState::Ready(client) => Some(client.clone()),
            SessionState::Restoring | SessionState::SignedOut { .. } => None,
        }
    }

    /// Starts over with the session that's ready now, if there is one.
    pub(crate) async fn handle_session_change(&mut self) {
        self.rooms.clear();
        self.tries = JoinSet::new();
        self.room_updates = None;
        self.rooms_with_rejected_receipts.clear();
        self.waiting_popups.clear();
        let Some(client) = self.get_client() else { return };
        self.room_updates = Some(client.room_info_notable_update_receiver());
        match load_value::<FxHashMap<OwnedRoomId, Vec<RoomAction>>>(&client, UNSENT_ROOM_ACTIONS_KEY).await {
            Ok(rooms) => self.rooms = rooms.into_iter().map(|(room_id, actions)| (room_id, UnsentRoom::new(actions))).collect(),
            Err(e) => error!("Couldn't load the unsent room actions: {e}"),
        }
        match load_value(&client, WAITING_POPUPS_KEY).await {
            Ok(popups) => self.waiting_popups = popups,
            Err(e) => error!("Couldn't load the popups about rejected room actions: {e}"),
        }
    }

    async fn save(&self, client: &Client) {
        let actions: FxHashMap<_, _> = self.rooms.iter()
            .filter(|(_, unsent_room)| !unsent_room.actions.is_empty())
            .map(|(room_id, unsent_room)| (room_id, &unsent_room.actions))
            .collect();
        save_value(client, UNSENT_ROOM_ACTIONS_KEY, &actions).await;
    }

    /// Has what the user just did in a room count right away, and sends it to their homeserver.
    pub(crate) async fn add(&mut self, user_id: &UserId, room_id: OwnedRoomId, new_actions: Vec<RoomAction>) {
        let Some(client) = self.get_client().filter(|client| client.user_id() == Some(user_id)) else { return };
        let Some(room) = client.get_room(&room_id) else { return };
        let mut actions = Vec::new();
        for action in new_actions {
            // The timeline already checked this, but it can't always tell, e.g., after a burst of new messages.
            if action.is_outdated(&room, false).await == Some(true) { continue }
            match action {
                // Opening or reading a room asks for this whether or not it's marked as unread.
                RoomAction::SetUnreadFlag { is_marked_unread } if is_marked_unread == room.is_marked_unread() => continue,
                // A room can't be both.
                RoomAction::SetTag { tag: TagName::Favorite, is_set: true } if room.is_low_priority() => {
                    actions.push(RoomAction::SetTag { tag: TagName::LowPriority, is_set: false });
                }
                RoomAction::SetTag { tag: TagName::LowPriority, is_set: true } if room.is_favourite() => {
                    actions.push(RoomAction::SetTag { tag: TagName::Favorite, is_set: false });
                }
                _ => {}
            }
            actions.push(action);
        }
        if actions.is_empty() { return }
        let unsent_room = self.rooms.entry(room_id).or_insert_with(|| UnsentRoom::new(Vec::new()));
        unsent_room.actions.retain(|earlier| !actions.iter_mut().any(|action| action.replace(earlier)));
        // These go first, since the earlier ones could keep failing.
        unsent_room.actions.splice(0..0, actions.iter().cloned());
        unsent_room.send_at = Some(Instant::now());
        self.save(&client).await;
        self.apply(&room, &actions).await;
    }

    /// Makes the given actions count in Robrix, as if a sync had brought them.
    async fn apply(&self, room: &Room, actions: &[RoomAction]) {
        let receipt_type = match get_prefs(&self.link, room.own_user_id()).await.receipt_type {
            ReceiptType::ReadPrivate => ReceiptEventType::ReadPrivate,
            _ => ReceiptEventType::Read,
        };
        let mut receipts = Vec::new();
        let mut account_data: Vec<AnyRoomAccountDataEventContent> = Vec::new();
        let mut tags = None;
        for action in actions {
            match action {
                RoomAction::Read { thread, event_id, .. } => receipts.push((receipt_type.clone(), thread.clone(), event_id.clone())),
                RoomAction::MoveReadMarker { event_id } => account_data.push(FullyReadEventContent::new(event_id.clone()).into()),
                RoomAction::SetUnreadFlag { is_marked_unread } => account_data.push(MarkedUnreadEventContent::new(*is_marked_unread).into()),
                RoomAction::SetTag { tag, is_set } => {
                    let tags = match &mut tags {
                        Some(tags) => tags,
                        None => tags.insert(room.tags().await.ok().flatten().unwrap_or_default()),
                    };
                    if *is_set {
                        tags.entry(tag.clone()).or_default();
                    } else {
                        tags.remove(tag);
                    }
                }
                RoomAction::ChangePins(changes) => change_pinned_events(room, |event_ids| changes.apply_to(event_ids)).await,
                RoomAction::Vote { poll_start_event_id, vote } => update_poll_vote_in_room(room.room_id(), poll_start_event_id, vote),
            }
        }
        account_data.extend(tags.map(|tags| TagEventContent::new(tags).into()));
        if receipts.is_empty() && account_data.is_empty() { return }
        if let Err(e) = room.apply_own_changes(receipts, account_data).await {
            error!("Failed to apply {actions:?} to room {}: {e}", room.room_id());
        }
    }

    /// Sends everything that's left, now that we have a connection.
    pub(crate) async fn send_all(&mut self) {
        let Some(client) = self.get_client() else { return };
        // What was being sent could be stuck on the connection that we had before.
        self.tries = JoinSet::new();
        let mut rooms = mem::take(&mut self.rooms);
        for (room_id, unsent_room) in &mut rooms {
            unsent_room.is_sending = false;
            unsent_room.send_at = Some(Instant::now());
            unsent_room.retry_delay = SEND_QUEUE_RETRY_DELAY;
            let Some(room) = client.get_room(room_id) else { continue };
            // Syncing could have brought back what the homeserver had before these, or what the user has read elsewhere since.
            let mut actions = Vec::new();
            for action in &mut unsent_room.actions {
                if let RoomAction::Vote { vote, .. } = action {
                    vote.status = PollVoteStatus::Sending;
                }
                if action.is_outdated(&room, false).await == Some(false) {
                    actions.push(action.clone());
                }
            }
            self.apply(&room, &actions).await;
        }
        self.rooms = rooms;
    }

    /// Has the given room's polls show the votes that we haven't sent yet, now that one of its timelines was loaded.
    pub(crate) fn show_votes(&self, room_id: &RoomId) {
        let Some(unsent_room) = self.rooms.get(room_id) else { return };
        for action in &unsent_room.actions {
            if let RoomAction::Vote { poll_start_event_id, vote } = action {
                update_poll_vote_in_room(room_id, poll_start_event_id, vote);
            }
        }
    }

    /// Returns the user's vote in the given poll if we haven't sent it yet, which is up to the caller from here on.
    pub(crate) async fn take_vote(&mut self, room_id: &RoomId, poll_id: &EventId) -> Option<ChosenPollVote> {
        let client = self.get_client()?;
        let actions = &mut self.rooms.get_mut(room_id)?.actions;
        let index = actions.iter()
            .position(|action| matches!(action, RoomAction::Vote { poll_start_event_id, .. } if poll_start_event_id == poll_id))?;
        let RoomAction::Vote { vote, .. } = actions.remove(index) else { return None };
        self.save(&client).await;
        Some(vote)
    }

    /// Waits for something that [`Self::handle_update`] has to know, which never comes without a session.
    pub(crate) async fn next_update(&mut self) -> RoomActionsUpdate {
        let Some(room_updates) = &mut self.room_updates else { return std::future::pending().await };
        tokio::select! {
            Some(send_try) = self.tries.join_next() => RoomActionsUpdate::Tried(send_try),
            update = room_updates.recv() => RoomActionsUpdate::RoomChanged(update),
        }
    }

    pub(crate) async fn handle_update(&mut self, update: RoomActionsUpdate) {
        match update {
            RoomActionsUpdate::Tried(send_try) => self.handle_try(send_try).await,
            RoomActionsUpdate::RoomChanged(Ok(RoomInfoNotableUpdate { room_id, .. })) => self.keep_pin_changes(&room_id).await,
            // We missed some updates, so any room could have changed.
            RoomActionsUpdate::RoomChanged(Err(RecvError::Lagged(_))) => {
                for room_id in self.rooms.keys() {
                    self.keep_pin_changes(room_id).await;
                }
            }
            RoomActionsUpdate::RoomChanged(Err(RecvError::Closed)) => self.room_updates = None,
        }
    }

    /// Makes the unsent changes to the given room's pinned messages count again, if a sync just undid them,
    /// e.g., by bringing back an earlier change while a later one is still being sent.
    async fn keep_pin_changes(&self, room_id: &RoomId) {
        let Some(unsent_room) = self.rooms.get(room_id) else { return };
        let Some(room) = self.get_client().and_then(|client| client.get_room(room_id)) else { return };
        for action in &unsent_room.actions {
            let RoomAction::ChangePins(changes) = action else { continue };
            let old_event_ids = room.pinned_event_ids().unwrap_or_default();
            let mut event_ids = old_event_ids.clone();
            changes.apply_to(&mut event_ids);
            if event_ids != old_event_ids {
                change_pinned_events(&room, |event_ids| changes.apply_to(event_ids)).await;
            }
        }
    }

    async fn handle_try(&mut self, send_try: Result<SendTry, JoinError>) {
        let SendTry { room_id, action, result } = match send_try {
            Ok(send_try) => send_try,
            Err(e) => return error!("BUG: sending a room action ended unexpectedly: {e}"),
        };
        let Some(client) = self.get_client() else { return };
        let Some(unsent_room) = self.rooms.get_mut(&room_id) else { return };
        unsent_room.is_sending = false;
        // What the user did since then could have replaced it.
        let mut sent_action = unsent_room.actions.iter().position(|unsent| *unsent == action).map(|index| unsent_room.actions.remove(index));
        let error = match result {
            Ok(()) => {
                log!("Done with {action:?} for room {room_id}.");
                None
            }
            Err(e) if is_transient_error(&e) => {
                warning!("Couldn't send {action:?} for room {room_id}, so we'll try again: {e}");
                if let Some(action) = &mut sent_action {
                    action.report_delay(&room_id, Some(&e));
                }
                // The next try is about another action, if there is one, so this one can't hold it up.
                unsent_room.actions.extend(sent_action);
                unsent_room.send_at = self.is_in_foreground.then(|| Instant::now() + unsent_room.retry_delay.max(get_send_retry_delay(&e)));
                unsent_room.retry_delay = (unsent_room.retry_delay * 2).min(MAX_RETRY_DELAY);
                return;
            }
            Err(e) => {
                error!("Failed to send {action:?} for room {room_id}: {e}");
                Some(e)
            }
        };
        unsent_room.send_at = Some(Instant::now());
        unsent_room.retry_delay = SEND_QUEUE_RETRY_DELAY;
        if let Some(e) = error && let Some(action) = sent_action && let Some(room) = client.get_room(&room_id) {
            self.handle_rejection(&room, action, &e).await;
        }
        self.save(&client).await;
    }

    /// Handles the homeserver rejecting an action: falls back to another event for the receipt, if there is one,
    /// or else undoes the action, if that's possible, and tells the user about it.
    async fn handle_rejection(&mut self, room: &Room, action: RoomAction, error: &matrix_sdk::Error) {
        if let RoomAction::Read { thread, fallback_event_id: Some(event_id), .. } = action {
            let fallback = RoomAction::Read { thread, event_id, fallback_event_id: None };
            self.apply(room, slice::from_ref(&fallback)).await;
            if let Some(unsent_room) = self.rooms.get_mut(room.room_id()) {
                unsent_room.actions.push(fallback);
            }
            return;
        }
        if let Some(opposite) = action.get_opposite() {
            self.apply(room, &[opposite]).await;
        }
        match &action {
            RoomAction::ChangePins(_) => {
                // Only the homeserver knows their order, and whether someone else has changed them meanwhile.
                let room = room.clone();
                Handle::current().spawn(async move {
                    match load_pinned_events(&room).await {
                        Ok(loaded_event_ids) => change_pinned_events(&room, |event_ids| *event_ids = loaded_event_ids).await,
                        Err(e) => error!("Failed to load the pinned messages of room {}: {e}", room.room_id()),
                    }
                });
            }
            RoomAction::Vote { poll_start_event_id, vote } => {
                let vote = ChosenPollVote { status: PollVoteStatus::Dropped, ..vote.clone() };
                update_poll_vote_in_room(room.room_id(), poll_start_event_id, &vote);
            }
            _ => {}
        }
        // Just reading a room sends these over and over, unlike what the user picks in its menu.
        let is_from_reading = matches!(&action, RoomAction::Read { thread, .. } if *thread != ReceiptThread::Unthreaded)
            || matches!(&action, RoomAction::MoveReadMarker { .. });
        if is_from_reading && !self.rooms_with_rejected_receipts.insert(room.room_id().to_owned()) { return }
        let message = action.get_rejection_text(&RoomNameId::from_room(room).await, error);
        if self.is_in_foreground && self.quit.is_none() {
            self.show_rejection_popup(message);
        } else {
            // We save it too, since the OS could end Robrix before the user is back.
            self.waiting_popups.push(message);
            save_value(&room.client(), WAITING_POPUPS_KEY, &self.waiting_popups).await;
        }
    }

    /// Shows a popup about a rejected action, which stays until the user closes it if they're not using Robrix right now.
    fn show_rejection_popup(&self, message: String) {
        enqueue_popup_notification(message, PopupKind::Error, self.is_app_active.then_some(8.0));
    }

    /// Records whether the user is using Robrix right now.
    pub(crate) fn set_app_active(&mut self, is_app_active: bool) {
        self.is_app_active = is_app_active;
    }

    /// Records whether Robrix is in the foreground, where the user gets the popups that waited for them.
    pub(crate) async fn set_in_foreground(&mut self, is_in_foreground: bool) {
        self.is_in_foreground = is_in_foreground;
        if !is_in_foreground { return }
        if !self.waiting_popups.is_empty() && let Some(client) = self.get_client() {
            for message in mem::take(&mut self.waiting_popups) {
                self.show_rejection_popup(message);
            }
            save_value(&client, WAITING_POPUPS_KEY, &self.waiting_popups).await;
        }
        // The OS doesn't try again for us anymore, so we do that for what failed before, e.g., while the UI was still starting.
        for unsent_room in self.rooms.values_mut().filter(|unsent_room| unsent_room.retry_delay > SEND_QUEUE_RETRY_DELAY) {
            unsent_room.send_at.get_or_insert_with(Instant::now);
        }
    }

    /// Gives what's being sent a moment to go out before Robrix quits, and drops `ack` once that's done.
    pub(crate) fn prepare_to_quit(&mut self, ack: Arc<oneshot::Sender<()>>) {
        // Where only the UI goes away, Robrix went to the background first, which took care of it already.
        if self.is_in_foreground {
            self.quit = Some((Instant::now() + QUIT_TIMEOUT, ack));
        }
    }

    /// Returns whether we still need the time that the OS gave us in the background.
    pub(crate) fn needs_background_time(&self) -> bool {
        !self.tries.is_empty()
    }

    /// Returns whether there's something that the OS should start Robrix again for.
    pub(crate) fn has_pending_work(&self) -> bool {
        !self.is_in_foreground && !self.rooms.is_empty()
    }

    /// Returns when `do_due_work` has something to do next, if we already know.
    pub(crate) fn get_deadline(&self) -> Option<Instant> {
        self.rooms.values()
            .filter(|unsent_room| !unsent_room.is_sending)
            .filter_map(|unsent_room| unsent_room.send_at)
            .chain(self.quit.as_ref().map(|(deadline, _)| *deadline))
            .min()
    }

    /// Sends the next action of every room that has one due.
    pub(crate) async fn do_due_work(&mut self) {
        let Some(client) = self.get_client() else {
            self.quit = None;
            return;
        };
        let now = Instant::now();
        let mut has_left_room = false;
        self.rooms.retain(|room_id, unsent_room| {
            if unsent_room.is_sending { return true }
            let Some(action) = unsent_room.actions.first() else { return false };
            if unsent_room.send_at.is_none_or(|send_at| send_at > now) { return true }
            // Once there's a connection again, `send_all` tries again. In the background, the OS starts us once there is one.
            if self.is_in_foreground && is_offline() {
                unsent_room.send_at = None;
                for action in &mut unsent_room.actions {
                    action.report_delay(room_id, None);
                }
                return true;
            }
            if let RoomAction::Vote { .. } = action {
                if self.next_vote_at > now {
                    unsent_room.send_at = Some(self.next_vote_at);
                    return true;
                }
                self.next_vote_at = now + POLL_VOTE_INTERVAL;
            }
            let Some(room) = client.get_room(room_id).filter(|room| room.state() == RoomState::Joined) else {
                has_left_room = true;
                return false;
            };
            let (room_id, action, link) = (room_id.clone(), action.clone(), self.link.clone());
            unsent_room.is_sending = true;
            self.tries.spawn(async move {
                let receipt_type = get_prefs(&link, room.own_user_id()).await.receipt_type;
                let result = timeout(SEND_TIMEOUT, action.send(&room, receipt_type)).await.unwrap_or(Err(matrix_sdk::Error::Timeout));
                SendTry { room_id, action, result }
            });
            true
        });
        if has_left_room {
            self.save(&client).await;
        }
        if self.quit.take_if(|(deadline, _)| *deadline <= now || self.tries.is_empty()).is_some() {
            self.is_in_foreground = false;
        }
    }
}

/// Loads what we saved in the SDK's store under the given key, if anything.
async fn load_value<T: Default + DeserializeOwned>(client: &Client, key: &[u8]) -> anyhow::Result<T> {
    let value = client.state_store().get_custom_value(key).await?;
    Ok(value.map(|value| serde_json::from_slice(&value)).transpose()?.unwrap_or_default())
}

async fn save_value(client: &Client, key: &[u8], value: &impl Serialize) {
    let Ok(value) = serde_json::to_vec(value) else { return };
    if let Err(e) = client.state_store().set_custom_value_no_read(key, value).await {
        error!("Couldn't save {}: {e}", String::from_utf8_lossy(key));
    }
}

impl UnsentRoom {
    fn new(actions: Vec<RoomAction>) -> Self {
        Self { actions, is_sending: false, send_at: None, retry_delay: SEND_QUEUE_RETRY_DELAY }
    }
}
