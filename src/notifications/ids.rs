//! Notification ids, metadata keys, channels, and the `ReadTargets` that Reply and Mark as read act on.

use std::borrow::Cow;
use robius_notifications::{MAX_PORTABLE_METADATA_LEN, NotificationChannel, Urgency};
use ruma::{EventId, OwnedEventId, OwnedRoomId, OwnedTransactionId, OwnedUserId, RoomId, UserId};
use serde::{Deserialize, Serialize};
use uuid::Uuid;
use crate::sliding_sync::TimelineKind;

pub(crate) const REPLY_ACTION_ID: &str = "reply";
pub(crate) const MARK_AS_READ_ACTION_ID: &str = "mark_as_read";

/// The thread root that taps and quick replies go to, when a notification is about a thread.
pub(crate) const META_THREAD_ROOT_EVENT_ID: &str = "root";
/// The message that a tap goes to: the one whose notification it is, or the earliest one
/// where all of a timeline's messages share one notification.
pub(crate) const META_EVENT_ID: &str = "event";
/// The longest event ID that `META_EVENT_ID` can hold, which every ID is since room version 3.
const MAX_META_EVENT_ID_LEN: usize = 44;
/// The transaction ID of the unsent quick reply that a tap on its status notice goes to.
pub(crate) const META_TRANSACTION_ID: &str = "transaction";
/// The `ReadTargets` of a message in a timeline's notification.
pub(crate) const META_READ_TARGETS: &str = "read";
/// The room that a tap opens, when the notification's id doesn't say: that of the newest unseen invite
/// in the invites notification, or of the message that a placeholder stands in for.
pub(crate) const META_ROOM_ID: &str = "room";

/// The id of the placeholder for new messages when we can't tell which account they're for, since the user hasn't unlocked
/// the device since it was restarted, so the OS doesn't let anyone read our files yet.
pub(crate) const LOCKED_PLACEHOLDER_ID: &str = "p";

/// A const-compatible version of [`NotificationChannel`].
pub(crate) struct NotificationChannelConst {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub importance: Urgency,
}

impl From<NotificationChannelConst> for NotificationChannel {
    fn from(constant: NotificationChannelConst) -> Self {
        Self::new(constant.id, constant.name)
            .set_description(constant.description)
            .set_importance(constant.importance)
    }
}

pub(crate) const MESSAGES_CHANNEL: NotificationChannelConst = NotificationChannelConst {
    id: "messages",
    name: "Messages",
    description: "New messages in your rooms",
    importance: Urgency::High,
};
pub(crate) const MENTIONS_CHANNEL: NotificationChannelConst = NotificationChannelConst {
    id: "mentions",
    name: "Mentions & keywords",
    description: "Messages that mention you or contain one of your keywords",
    importance: Urgency::High,
};
pub(crate) const INVITES_CHANNEL: NotificationChannelConst = NotificationChannelConst {
    id: "invites",
    name: "Invites",
    description: "Invitations to join rooms and spaces",
    importance: Urgency::Normal,
};
pub(crate) const UNSENT_CHANNEL: NotificationChannelConst = NotificationChannelConst {
    id: "unsent",
    name: "Unsent messages",
    description: "Your messages, edits and deletions that couldn't be sent",
    importance: Urgency::High,
};

/// One of Robrix's notifications, along with the account it belongs to.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum NotificationKey {
    /// Shows new messages in a room's main timeline.
    Room { user_id: OwnedUserId, room_id: OwnedRoomId },
    /// Shows new messages in a thread, which is a conversation of its own.
    Thread { user_id: OwnedUserId, room_id: OwnedRoomId, thread_root_event_id: OwnedEventId },
    Invites { user_id: OwnedUserId },
    /// One per journaled reply, so two replies in one room never share a notice.
    ReplyStatus { user_id: OwnedUserId, room_id: OwnedRoomId, entry_id: Uuid },
    /// Says that one of the user's messages in a timeline hasn't been sent.
    UnsentMessage { user_id: OwnedUserId, timeline: TimelineKind, transaction_id: OwnedTransactionId },
    /// Says that one of the user's edits in a timeline was rejected.
    RejectedEdit { user_id: OwnedUserId, timeline: TimelineKind, transaction_id: OwnedTransactionId },
    /// Says that a message in a timeline that the user edited still has its old text for others, since that edit hasn't been sent.
    UnsentEdit { user_id: OwnedUserId, timeline: TimelineKind, event_id: OwnedEventId },
    /// Says that a message in a timeline that the user deleted is still there, since that deletion hasn't been sent or was rejected.
    UnsentDeletion { user_id: OwnedUserId, timeline: TimelineKind, event_id: OwnedEventId },
    /// Stands in for new messages that we couldn't get when their pushes came, until a sync brings them in.
    Placeholder { user_id: OwnedUserId },
    /// Shows that a test push the user asked for came through.
    Test { user_id: OwnedUserId },
}

impl NotificationKey {
    /// Returns the key of the notification that shows new messages in `timeline`.
    pub fn for_timeline(user_id: &UserId, timeline: &TimelineKind) -> Self {
        match timeline {
            TimelineKind::MainRoom { room_id } => Self::Room { user_id: user_id.to_owned(), room_id: room_id.clone() },
            TimelineKind::Thread { room_id, thread_root_event_id } => Self::Thread {
                user_id: user_id.to_owned(),
                room_id: room_id.clone(),
                thread_root_event_id: thread_root_event_id.clone(),
            },
        }
    }

    /// Returns the timeline whose new messages this notification shows, if it shows any.
    pub fn timeline(&self) -> Option<TimelineKind> {
        match self {
            Self::Room { room_id, .. } => Some(TimelineKind::MainRoom { room_id: room_id.clone() }),
            Self::Thread { room_id, thread_root_event_id, .. } => Some(TimelineKind::Thread {
                room_id: room_id.clone(),
                thread_root_event_id: thread_root_event_id.clone(),
            }),
            Self::Invites { .. }
                | Self::ReplyStatus { .. }
                | Self::UnsentMessage { .. }
                | Self::RejectedEdit { .. }
                | Self::UnsentEdit { .. }
                | Self::UnsentDeletion { .. }
                | Self::Placeholder { .. }
                | Self::Test { .. } => None,
        }
    }

    /// Returns `m <user> <room>`, `h <user> <thread root> <room>`, `i <user>`, `r <user> <room> <entry>`,
    /// `u <user> <transaction> <conversation>` (see `get_conversation_id`), `d` with the same for a rejected edit,
    /// `c <user> <event> <conversation>` for an unsent edit, `x` with the same for a deletion, `p <user>` or `t <user>`.
    ///
    /// The crate keeps U+001F for its message ids, so an id with one (only a hostile server makes such ids)
    /// gets its U+001F and `%` escaped behind an `e`, which no unescaped id starts with.
    pub fn to_notification_id(&self) -> String {
        let id = match self {
            Self::Room { user_id, room_id } => format!("m {user_id} {room_id}"),
            Self::Thread { user_id, room_id, thread_root_event_id } => {
                format!("h {user_id} {} {room_id}", escape_spaces(thread_root_event_id.as_str()))
            }
            Self::Invites { user_id } => format!("i {user_id}"),
            Self::ReplyStatus { user_id, room_id, entry_id } => format!("r {user_id} {room_id} {entry_id}"),
            Self::UnsentMessage { user_id, timeline, transaction_id } => {
                format!("u {user_id} {} {}", escape_spaces(transaction_id.as_str()), get_conversation_id(timeline))
            }
            Self::RejectedEdit { user_id, timeline, transaction_id } => {
                format!("d {user_id} {} {}", escape_spaces(transaction_id.as_str()), get_conversation_id(timeline))
            }
            Self::UnsentEdit { user_id, timeline, event_id } => {
                format!("c {user_id} {} {}", escape_spaces(event_id.as_str()), get_conversation_id(timeline))
            }
            Self::UnsentDeletion { user_id, timeline, event_id } => {
                format!("x {user_id} {} {}", escape_spaces(event_id.as_str()), get_conversation_id(timeline))
            }
            Self::Placeholder { user_id } => format!("p {user_id}"),
            Self::Test { user_id } => format!("t {user_id}"),
        };
        if id.contains('\u{1F}') { format!("e{}", id.replace('%', "%25").replace('\u{1F}', "%1F")) } else { id }
    }

    /// Parses an id made by `to_notification_id`, or returns `None` for any other id.
    ///
    /// User ids can't contain spaces, and event and transaction IDs have theirs escaped, so we split those off first
    /// and let the room id keep the rest.
    pub fn from_notification_id(id: &str) -> Option<Self> {
        if let Some(escaped_id) = id.strip_prefix('e') {
            return Self::from_notification_id(&escaped_id.replace("%1F", "\u{1F}").replace("%25", "%"));
        }
        let (kind, rest) = id.split_once(' ')?;
        let (user_id, rest) = rest.split_once(' ').unwrap_or((rest, ""));
        let user_id = UserId::parse(user_id).ok()?;
        match kind {
            "m" => Some(Self::Room { user_id, room_id: RoomId::parse(rest).ok()? }),
            "h" => {
                let (thread_root_event_id, room_id) = rest.split_once(' ')?;
                Some(Self::Thread {
                    user_id,
                    room_id: RoomId::parse(room_id).ok()?,
                    thread_root_event_id: EventId::parse(unescape_spaces(thread_root_event_id)).ok()?,
                })
            }
            "i" if rest.is_empty() => Some(Self::Invites { user_id }),
            "r" => {
                let (room_id, entry_id) = rest.rsplit_once(' ')?;
                Some(Self::ReplyStatus {
                    user_id,
                    room_id: RoomId::parse(room_id).ok()?,
                    entry_id: Uuid::parse_str(entry_id).ok()?,
                })
            }
            "u" | "d" => {
                let (transaction_id, conversation_id) = rest.split_once(' ')?;
                let timeline = parse_conversation_id(conversation_id)?;
                let transaction_id = unescape_spaces(transaction_id).into();
                Some(match kind {
                    "u" => Self::UnsentMessage { user_id, timeline, transaction_id },
                    _ => Self::RejectedEdit { user_id, timeline, transaction_id },
                })
            }
            "c" | "x" => {
                let (event_id, conversation_id) = rest.split_once(' ')?;
                let timeline = parse_conversation_id(conversation_id)?;
                let event_id = EventId::parse(unescape_spaces(event_id)).ok()?;
                Some(match kind {
                    "c" => Self::UnsentEdit { user_id, timeline, event_id },
                    _ => Self::UnsentDeletion { user_id, timeline, event_id },
                })
            }
            "p" if rest.is_empty() => Some(Self::Placeholder { user_id }),
            "t" if rest.is_empty() => Some(Self::Test { user_id }),
            _ => None,
        }
    }

    pub fn user_id(&self) -> &UserId {
        match self {
            Self::Room { user_id, .. }
                | Self::Thread { user_id, .. }
                | Self::Invites { user_id }
                | Self::ReplyStatus { user_id, .. }
                | Self::UnsentMessage { user_id, .. }
                | Self::RejectedEdit { user_id, .. }
                | Self::UnsentEdit { user_id, .. }
                | Self::UnsentDeletion { user_id, .. }
                | Self::Placeholder { user_id }
                | Self::Test { user_id } => user_id,
        }
    }

    /// Returns the thread that this notification is about, if its id says so.
    pub fn thread_root_event_id(&self) -> Option<&EventId> {
        match self {
            Self::Thread { thread_root_event_id, .. } => Some(thread_root_event_id),
            Self::UnsentMessage { timeline, .. }
                | Self::RejectedEdit { timeline, .. }
                | Self::UnsentEdit { timeline, .. }
                | Self::UnsentDeletion { timeline, .. } => timeline.thread_root_event_id().map(|id| &**id),
            _ => None,
        }
    }

    pub fn room_id(&self) -> Option<&RoomId> {
        match self {
            Self::Room { room_id, .. } | Self::Thread { room_id, .. } | Self::ReplyStatus { room_id, .. } => Some(room_id),
            Self::UnsentMessage { timeline, .. }
                | Self::RejectedEdit { timeline, .. }
                | Self::UnsentEdit { timeline, .. }
                | Self::UnsentDeletion { timeline, .. } => Some(timeline.room_id()),
            Self::Invites { .. } | Self::Placeholder { .. } | Self::Test { .. } => None,
        }
    }
}

/// Returns the id of the conversation that a timeline's notification belongs to: the room's ID for its main timeline,
/// or else the thread root's ID followed by the room's, which can't be mistaken for a room ID as it starts with `$`.
pub(crate) fn get_conversation_id(timeline: &TimelineKind) -> String {
    match timeline {
        TimelineKind::MainRoom { room_id } => room_id.to_string(),
        TimelineKind::Thread { room_id, thread_root_event_id } => {
            format!("{} {room_id}", escape_spaces(thread_root_event_id.as_str()))
        }
    }
}

/// Parses an id made by `get_conversation_id`, or returns `None` for any other id.
pub(crate) fn parse_conversation_id(id: &str) -> Option<TimelineKind> {
    if !id.starts_with('$') {
        return Some(TimelineKind::MainRoom { room_id: RoomId::parse(id).ok()? });
    }
    let (thread_root_event_id, room_id) = id.split_once(' ')?;
    Some(TimelineKind::Thread {
        room_id: RoomId::parse(room_id).ok()?,
        thread_root_event_id: EventId::parse(unescape_spaces(thread_root_event_id)).ok()?,
    })
}

/// Escapes the spaces in an ID, along with `%`, so the ID ends at the next space.
///
/// Only a hostile server makes IDs with spaces, so other IDs stay as they are.
fn escape_spaces(id: &str) -> Cow<'_, str> {
    if id.contains([' ', '%']) { Cow::Owned(id.replace('%', "%25").replace(' ', "%20")) } else { Cow::Borrowed(id) }
}

/// Undoes `escape_spaces`.
fn unescape_spaces(id: &str) -> Cow<'_, str> {
    if id.contains('%') { Cow::Owned(id.replace("%20", " ").replace("%25", "%")) } else { Cow::Borrowed(id) }
}

/// Returns the value of `META_EVENT_ID` for the given event, if it fits there.
pub(crate) fn get_event_id_metadata(event_id: &EventId) -> Option<&str> {
    Some(event_id.as_str()).filter(|id| id.len() <= MAX_META_EVENT_ID_LEN && !id.contains('\0'))
}

/// What a timeline's notification showed, up to and including one of its messages,
/// so Mark as read and Reply on that message act on exactly that.
///
/// Before each thread had a notification of its own, a room's notification also showed its threads' messages,
/// so one of its messages could cover several timelines.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadTargets {
    /// The newest main-timeline message it showed.
    #[serde(rename = "m", default, skip_serializing_if = "Option::is_none")]
    pub main: Option<OwnedEventId>,
    /// The newest message it showed in each thread, newest thread first.
    #[serde(rename = "t", default, skip_serializing_if = "Vec::is_empty")]
    pub threads: Vec<ThreadReadTarget>,
}

/// Serialized as `[root, event]` to keep the metadata small.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "(OwnedEventId, OwnedEventId)", into = "(OwnedEventId, OwnedEventId)")]
pub struct ThreadReadTarget {
    pub root_event_id: OwnedEventId,
    pub event_id: OwnedEventId,
}

impl From<(OwnedEventId, OwnedEventId)> for ThreadReadTarget {
    fn from((root_event_id, event_id): (OwnedEventId, OwnedEventId)) -> Self {
        Self { root_event_id, event_id }
    }
}

impl From<ThreadReadTarget> for (OwnedEventId, OwnedEventId) {
    fn from(target: ThreadReadTarget) -> Self {
        (target.root_event_id, target.event_id)
    }
}

impl ReadTargets {
    pub fn get_thread(&self, root_event_id: &EventId) -> Option<&ThreadReadTarget> {
        self.threads.iter().find(|thread| thread.root_event_id == root_event_id)
    }

    /// Returns the targets of a message in a timeline's notification, which cover its timeline up to and including it.
    pub fn for_message(thread_root_event_id: Option<&EventId>, event_id: &EventId) -> ReadTargets {
        ReadTargets::default().with_newest_event(thread_root_event_id, event_id.to_owned())
    }

    /// Returns just the given timeline's target, which is what that timeline's notification carries.
    pub fn for_timeline(&self, thread_root_event_id: Option<&EventId>) -> ReadTargets {
        match thread_root_event_id {
            Some(root_event_id) => ReadTargets { main: None, threads: self.get_thread(root_event_id).cloned().into_iter().collect() },
            None => ReadTargets { main: self.main.clone(), threads: Vec::new() },
        }
    }

    /// Returns these targets with the given timeline's entry moved to `event_id`, its newest message.
    pub fn with_newest_event(&self, thread_root_event_id: Option<&EventId>, event_id: OwnedEventId) -> ReadTargets {
        let mut targets = self.clone();
        match thread_root_event_id {
            Some(root_event_id) => {
                targets.threads.retain(|thread| thread.root_event_id != root_event_id);
                targets.threads.insert(0, ThreadReadTarget { root_event_id: root_event_id.to_owned(), event_id });
            }
            None => targets.main = Some(event_id),
        }
        targets
    }

    /// Returns each target along with its thread's root, or `None` for the main timeline.
    pub fn iter(&self) -> impl Iterator<Item = (&EventId, Option<&EventId>)> {
        self.main.iter()
            .map(|event_id| (&**event_id, None))
            .chain(self.threads.iter().map(|thread| (&*thread.event_id, Some(&*thread.root_event_id))))
    }

    /// Encodes these targets for a notification whose taps and quick replies go to the given thread,
    /// dropping the oldest threads that don't fit in the metadata that thread's root and `META_EVENT_ID` leave.
    pub fn to_metadata(&self, thread_root_event_id: Option<&EventId>) -> String {
        let thread_root_len = thread_root_event_id.map_or(0, |root| META_THREAD_ROOT_EVENT_ID.len() + root.as_str().len());
        let event_id_len = META_EVENT_ID.len() + MAX_META_EVENT_ID_LEN;
        let max_len = MAX_PORTABLE_METADATA_LEN.saturating_sub(META_READ_TARGETS.len() + thread_root_len + event_id_len);
        let mut targets = self.clone();
        loop {
            let value = serde_json::to_string(&targets).unwrap_or_default();
            if value.len() <= max_len {
                return value;
            }
            // Main gets dropped before the newest thread, since a quick reply into that thread needs it.
            match (targets.threads.len(), targets.main.is_some()) {
                (0, false) => return String::new(),
                (0 | 1, true) => targets.main = None,
                _ => { targets.threads.pop(); }
            }
        }
    }

    pub fn from_metadata(value: &str) -> Option<Self> {
        serde_json::from_str(value).ok()
    }

    /// Returns whether these came from the newest message of a notification that carried `posted`.
    ///
    /// Without `posted` we can't tell, so we say they did.
    pub fn is_from_newest_message(&self, posted: Option<&ReadTargets>) -> bool {
        posted.is_none_or(|posted| {
            // The newest message's targets were encoded for the main timeline or for the newest thread.
            let thread_root_event_ids = [None, posted.threads.first().map(|thread| &*thread.root_event_id)];
            thread_root_event_ids.into_iter().any(|root| posted.to_metadata(root) == self.to_metadata(root))
        })
    }
}
