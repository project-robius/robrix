//! Sends what the user did in their rooms to their homeserver, like reading a room or making it a favorite,
//! and keeps trying until the homeserver has it, even after Robrix was restarted.

use std::{mem, slice, sync::Arc, time::Duration};
use makepad_widgets::{error, log, warning};
use matrix_sdk::{Client, Room, RoomState};
use ruma::{
    EventId, OwnedEventId, OwnedRoomId, UserId,
    api::client::receipt::create_receipt::v3::{ReceiptType, Request as CreateReceiptRequest},
    events::{
        AnyRoomAccountDataEventContent,
        fully_read::FullyReadEventContent,
        marked_unread::MarkedUnreadEventContent,
        receipt::{ReceiptThread, ReceiptType as ReceiptEventType},
        tag::{TagEventContent, TagInfo, TagName},
    },
};
use rustc_hash::{FxHashMap, FxHashSet};
use serde::{Deserialize, Serialize};
use tokio::{sync::{oneshot, watch}, task::{JoinError, JoinSet}, time::{Instant, timeout}};
use crate::{
    shared::popup_list::{PopupItem, PopupKind, enqueue_popup_item},
    sliding_sync::{SEND_QUEUE_RETRY_DELAY, get_room_event_cache, get_send_retry_delay, is_offline},
    utils::{RoomNameId, stringify_matrix_error},
};
use super::{
    SessionState,
    executor::{TaskLink, get_prefs, is_transient_error},
    read_state::load_own_receipts,
    unsent_messages::{MAX_RETRY_DELAY, QUIT_TIMEOUT},
};

const UNSENT_ROOM_ACTIONS_KEY: &[u8] = b"robrix_unsent_room_actions";
/// How long we wait for the homeserver's answer, which is a bit less than the 30 seconds that iOS gives us in the background.
const SEND_TIMEOUT: Duration = Duration::from_secs(25);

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
}

impl RoomAction {
    /// Returns whether an earlier action doesn't matter anymore after this one.
    fn replaces(&self, earlier: &Self) -> bool {
        match (self, earlier) {
            (Self::Read { thread, .. }, Self::Read { thread: earlier_thread, .. }) => thread == earlier_thread,
            (Self::SetTag { tag, .. }, Self::SetTag { tag: earlier_tag, .. }) => tag == earlier_tag,
            _ => mem::discriminant(self) == mem::discriminant(earlier),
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
            Self::SetUnreadFlag { .. } | Self::SetTag { .. } => return Some(false),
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
            Self::SetUnreadFlag { is_marked_unread } => Some(Self::SetUnreadFlag { is_marked_unread: !is_marked_unread }),
            Self::SetTag { tag, is_set } => Some(Self::SetTag { tag: tag.clone(), is_set: !is_set }),
        }
    }

    /// Returns what to tell the user if their homeserver rejects this.
    fn get_rejection_text(&self, room_name: &RoomNameId, reason: &str) -> String {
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
        }
    }
}

/// Keeps what the user did in their rooms until their homeserver has it, one per process.
pub(crate) struct UnsentRoomActions {
    session: watch::Receiver<SessionState>,
    link: watch::Receiver<TaskLink>,
    /// The rooms with something left to send, which the SDK's store also keeps for when Robrix gets restarted.
    rooms: FxHashMap<OwnedRoomId, UnsentRoom>,
    /// What's being sent right now, at most one action per room.
    tries: JoinSet<SendTry>,
    /// The rooms where the user already heard that their homeserver rejects their read receipts.
    rooms_with_rejected_receipts: FxHashSet<OwnedRoomId>,
    /// Whether there's a UI in the foreground. Otherwise, the OS decides when to try again.
    is_in_foreground: bool,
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

impl UnsentRoomActions {
    pub(crate) fn new(session: watch::Receiver<SessionState>, link: watch::Receiver<TaskLink>) -> Self {
        Self {
            session,
            link,
            rooms: FxHashMap::default(),
            tries: JoinSet::new(),
            rooms_with_rejected_receipts: FxHashSet::default(),
            is_in_foreground: false,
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
        self.rooms_with_rejected_receipts.clear();
        let Some(client) = self.get_client() else { return };
        match load_unsent_room_actions(&client).await {
            Ok(rooms) => self.rooms = rooms.into_iter().map(|(room_id, actions)| (room_id, UnsentRoom::new(actions))).collect(),
            Err(e) => error!("Couldn't load the unsent room actions: {e}"),
        }
    }

    async fn save(&self, client: &Client) {
        let actions: FxHashMap<_, _> = self.rooms.iter()
            .filter(|(_, unsent_room)| !unsent_room.actions.is_empty())
            .map(|(room_id, unsent_room)| (room_id, &unsent_room.actions))
            .collect();
        let Ok(value) = serde_json::to_vec(&actions) else { return };
        if let Err(e) = client.state_store().set_custom_value_no_read(UNSENT_ROOM_ACTIONS_KEY, value).await {
            error!("Couldn't save the unsent room actions: {e}");
        }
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
        unsent_room.actions.retain(|earlier| !actions.iter().any(|action| action.replaces(earlier)));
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
            }
        }
        account_data.extend(tags.map(|tags| TagEventContent::new(tags).into()));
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
            for action in &unsent_room.actions {
                if action.is_outdated(&room, false).await == Some(false) {
                    actions.push(action.clone());
                }
            }
            self.apply(&room, &actions).await;
        }
        self.rooms = rooms;
    }

    /// Waits until something was sent or couldn't be sent, which never comes while there's nothing being sent.
    pub(crate) async fn next_try(&mut self) -> Result<SendTry, JoinError> {
        match self.tries.join_next().await {
            Some(result) => result,
            None => std::future::pending().await,
        }
    }

    pub(crate) async fn handle_try(&mut self, send_try: Result<SendTry, JoinError>) {
        let SendTry { room_id, action, result } = match send_try {
            Ok(send_try) => send_try,
            Err(e) => return error!("BUG: sending a room action ended unexpectedly: {e}"),
        };
        let Some(client) = self.get_client() else { return };
        let Some(unsent_room) = self.rooms.get_mut(&room_id) else { return };
        unsent_room.is_sending = false;
        // What the user did since then could have replaced it.
        let sent_action = unsent_room.actions.iter().position(|unsent| *unsent == action).map(|index| unsent_room.actions.remove(index));
        let error = match result {
            Ok(()) => {
                log!("Done with {action:?} for room {room_id}.");
                None
            }
            Err(e) if is_transient_error(&e) => {
                warning!("Couldn't send {action:?} for room {room_id}, so we'll try again: {e}");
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
        // Just reading a room sends these over and over, unlike what the user picks in its menu.
        let is_from_reading = matches!(&action, RoomAction::Read { thread, .. } if *thread != ReceiptThread::Unthreaded)
            || matches!(&action, RoomAction::MoveReadMarker { .. });
        if is_from_reading && !self.rooms_with_rejected_receipts.insert(room.room_id().to_owned()) { return }
        enqueue_popup_item(PopupItem {
            message: action.get_rejection_text(&RoomNameId::from_room(room).await, stringify_matrix_error(error)).into(),
            kind: PopupKind::Error,
            auto_dismissal_duration: Some(8.0),
            id: None,
        });
    }

    /// Records whether Robrix is in the foreground.
    pub(crate) fn set_in_foreground(&mut self, is_in_foreground: bool) {
        self.is_in_foreground = is_in_foreground;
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
                return true;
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

async fn load_unsent_room_actions(client: &Client) -> anyhow::Result<FxHashMap<OwnedRoomId, Vec<RoomAction>>> {
    let actions = client.state_store().get_custom_value(UNSENT_ROOM_ACTIONS_KEY).await?;
    Ok(actions.map(|actions| serde_json::from_slice(&actions)).transpose()?.unwrap_or_default())
}

impl UnsentRoom {
    fn new(actions: Vec<RoomAction>) -> Self {
        Self { actions, is_sending: false, send_at: None, retry_delay: SEND_QUEUE_RETRY_DELAY }
    }
}
