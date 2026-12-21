//! Notification ids, metadata keys, channels, and the `ReadTargets` that Reply and Mark as read act on.

use robius_notifications::{MAX_PORTABLE_METADATA_LEN, NotificationChannel, Urgency};
use ruma::{EventId, OwnedEventId, OwnedRoomId, OwnedUserId, RoomId, UserId};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub(crate) const REPLY_ACTION_ID: &str = "reply";
pub(crate) const MARK_AS_READ_ACTION_ID: &str = "mark_as_read";

/// The thread root that taps and quick replies go to, when a notification is about a thread.
pub(crate) const META_THREAD_ROOT_EVENT_ID: &str = "root";
/// The message that a tap goes to: the one whose notification it is, or the earliest one
/// where all of a room's messages share one notification.
pub(crate) const META_EVENT_ID: &str = "event";
/// The longest event ID that `META_EVENT_ID` can hold, which every ID is since room version 3.
const MAX_META_EVENT_ID_LEN: usize = 44;
/// The `ReadTargets` of a message in a room notification.
pub(crate) const META_READ_TARGETS: &str = "read";
/// The room that a tap opens, when the notification's id doesn't say: that of the newest unseen invite
/// in the invites notification, or of the message that a placeholder stands in for.
pub(crate) const META_ROOM_ID: &str = "room";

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

/// One of Robrix's notifications, along with the account it belongs to.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum NotificationKey {
    Room { user_id: OwnedUserId, room_id: OwnedRoomId },
    Invites { user_id: OwnedUserId },
    /// One per journaled reply, so two replies in one room never share a notice.
    ReplyStatus { user_id: OwnedUserId, room_id: OwnedRoomId, entry_id: Uuid },
    /// Stands in for new messages that we couldn't get when their pushes came, until a sync brings them in.
    Placeholder { user_id: OwnedUserId },
    /// Shows that a test push the user asked for came through.
    Test { user_id: OwnedUserId },
}

impl NotificationKey {
    /// Returns `m <user> <room>`, `i <user>`, `r <user> <room> <entry>`, `p <user>` or `t <user>`.
    ///
    /// The crate keeps U+001F for its message ids, so an id with one (only a hostile server makes such ids)
    /// gets its U+001F and `%` escaped behind an `e`, which no unescaped id starts with.
    pub fn to_notification_id(&self) -> String {
        let id = match self {
            Self::Room { user_id, room_id } => format!("m {user_id} {room_id}"),
            Self::Invites { user_id } => format!("i {user_id}"),
            Self::ReplyStatus { user_id, room_id, entry_id } => format!("r {user_id} {room_id} {entry_id}"),
            Self::Placeholder { user_id } => format!("p {user_id}"),
            Self::Test { user_id } => format!("t {user_id}"),
        };
        if id.contains('\u{1F}') { format!("e{}", id.replace('%', "%25").replace('\u{1F}', "%1F")) } else { id }
    }

    /// Parses an id made by `to_notification_id`, or returns `None` for any other id.
    ///
    /// User ids can't contain spaces, so we split those off first and let the room id keep the rest.
    pub fn from_notification_id(id: &str) -> Option<Self> {
        if let Some(escaped_id) = id.strip_prefix('e') {
            return Self::from_notification_id(&escaped_id.replace("%1F", "\u{1F}").replace("%25", "%"));
        }
        let (kind, rest) = id.split_once(' ')?;
        let (user_id, rest) = rest.split_once(' ').unwrap_or((rest, ""));
        let user_id = UserId::parse(user_id).ok()?;
        match kind {
            "m" => Some(Self::Room { user_id, room_id: RoomId::parse(rest).ok()? }),
            "i" if rest.is_empty() => Some(Self::Invites { user_id }),
            "r" => {
                let (room_id, entry_id) = rest.rsplit_once(' ')?;
                Some(Self::ReplyStatus {
                    user_id,
                    room_id: RoomId::parse(room_id).ok()?,
                    entry_id: Uuid::parse_str(entry_id).ok()?,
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
                | Self::Invites { user_id }
                | Self::ReplyStatus { user_id, .. }
                | Self::Placeholder { user_id }
                | Self::Test { user_id } => user_id,
        }
    }

    pub fn room_id(&self) -> Option<&RoomId> {
        match self {
            Self::Room { room_id, .. } | Self::ReplyStatus { room_id, .. } => Some(room_id),
            Self::Invites { .. } | Self::Placeholder { .. } | Self::Test { .. } => None,
        }
    }
}

/// Returns the value of `META_EVENT_ID` for the given event, if it fits there.
pub(crate) fn get_event_id_metadata(event_id: &EventId) -> Option<&str> {
    Some(event_id.as_str()).filter(|id| id.len() <= MAX_META_EVENT_ID_LEN && !id.contains('\0'))
}

/// What a room notification showed, up to and including one of its messages,
/// so Mark as read and Reply on that message act on exactly that.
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

    /// Returns whether these came from the newest message of a room notification that carried `posted`.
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
