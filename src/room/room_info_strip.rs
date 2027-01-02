//! The room info strip at the bottom of a timeline, which takes turns showing different facts about the room.
//!
//! While someone is typing, the typing notice takes its place.

use std::{collections::{HashMap, HashSet}, sync::Arc, time::Instant};

use chrono::{DateTime, Duration, Local};
use imbl::Vector;
use makepad_widgets::*;
use matrix_sdk::{room::RoomMember, ruma::{
    MilliSecondsSinceUnixEpoch, OwnedEventId, OwnedRoomId, UserId,
    events::room::{member::MembershipState, message::{MessageType, NoticeMessageEventContent, TextMessageEventContent}},
}};
use matrix_sdk_ui::timeline::{EventTimelineItem, MembershipChange, TimelineItem, TimelineItemContent};
use serde::{Deserialize, Serialize};

use crate::{
    app::AppState,
    home::timeline_items::is_timeline_narrow,
    notifications::get_message_type_text,
    room::{input_bar_glow::{INPUT_BAR_GLOW_HEIGHT, MIN_TIMELINE_HEIGHT_FOR_TEXT}, message_list::RoomDataSubscription, room_pane::RoomPaneKind, room_topic::RoomTopic, threads_list::ThreadsListAction},
    room_info_sync::num_joined_members,
    settings::app_preferences::AppPreferencesGlobal,
    shared::text_with_names::{TextWithNames, font_scale_to_fit},
    sliding_sync::{RoomDataKind, TimelineEndpointsRecreated, current_user_id, get_client},
    threads_list_sync::{ThreadListItem, get_latest_activity},
    utils::{distinct_user_labels, keep_key_focus_on_press, time_ago, unix_time_millis_to_datetime, unwrapped_text_width},
};

/// How often the next info takes the place of the current one, which includes fading from one to the other.
const ROTATION_SECS: f64 = 8.0;
/// How long it takes for an info to fade out, and then for the next one to fade in.
const FADE_SECS: f64 = 0.5;
/// The least time between two steps of a fade, which is too subtle to need more than about 30 per second.
const FADE_STEP_SECS: f64 = 0.03;
/// How often we update an info that we keep showing, since it might say how long ago something was.
const PAUSED_UPDATE_SECS: f64 = 30.0;
/// How long the first info in a room waits for us to know who's in that room, since most infos are about people.
const MEMBERS_WAIT_SECS: f64 = 1.0;

/// The space between our sides and the pause button on the left, or the current info on the right.
const SIDE_MARGIN: f64 = 12.0;
/// The same in a narrow timeline, which lines up the pause button's icon with the messages' text.
const NARROW_SIDE_MARGIN: f64 = 0.0;
/// The width of the pause button and the space after it.
const BUTTON_WIDTH: f64 = 28.0;
/// The space between an info's text and the edges of its highlight.
const INFO_PADDING: f64 = 8.0;
/// The space between an info's icon and its text.
const INFO_SPACING: f64 = 5.0;
/// The width and height of an info's icon.
const ICON_SIZE: f64 = 12.0;

/// How recently people must have done something here to be around now.
const AROUND_NOW: Duration = Duration::minutes(5);
/// How long someone counts as a new member.
const NEW_MEMBER: Duration = Duration::days(7);
/// How recently people must have replied in a thread for it to be active.
const ACTIVE_THREAD: Duration = Duration::days(1);
/// How many of the latest timeline items we look at.
const MAX_RECENT_ITEMS: usize = 500;
/// How many people we name, besides "and 3 others".
const MAX_NAMES: usize = 2;
/// How often a reaction must have been used to be a favorite.
const MIN_FAVORITE_REACTIONS: usize = 3;

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*


    // The icon of an info, of which only the current one is visible.
    let InfoIcon = View {
        visible: false
        width: Fit, height: Fit
        // Some icons have lines that reach slightly past their own bounds.
        clip_x: false, clip_y: false
        icon := Icon {
            draw_icon +: {
                color: (SMALL_STATE_TEXT_COLOR)
            }
            icon_walk: Walk{width: #(ICON_SIZE), height: #(ICON_SIZE)}
        }
    }

    let RotationButton = RobrixIconButton {
        grab_key_focus: false
        width: 27, height: Fill
        margin: 0
        padding: 0
        spacing: 0
        align: Align{x: 0.5, y: 0.5}
        draw_bg +: {
            color_hover: (COLOR_BG_NEUTRAL_HOVER)
            color_down: (COLOR_BG_NEUTRAL_DOWN)
            // Lighter than other buttons, like the hover background of an info.
            pixel: fn() {
                let sdf = Sdf2d.viewport(self.pos * self.rect_size)
                sdf.box(0.0, 0.0, self.rect_size.x, self.rect_size.y, self.border_radius)
                sdf.fill(mix(self.color_hover, self.color_down, self.down))
                return sdf.result * max(self.hover, self.down) * 0.6
            }
        }
        draw_icon.color: (SMALL_STATE_TEXT_COLOR)
        icon_walk: Walk{width: Fit, height: 9}
    }

    // Shows some info about a timeline's room in the glow at the bottom of that timeline.
    mod.widgets.RoomInfoStrip = #(RoomInfoStrip::register_widget(vm)) {
        width: Fill
        height: #(INPUT_BAR_GLOW_HEIGHT)
        // In a timeline that's lower than this, its top gets cut off instead of its bottom.
        margin: Inset{top: #(-INPUT_BAR_GLOW_HEIGHT)}
        flow: Overlay
        padding: Inset{top: 11}

        color: (SMALL_STATE_TEXT_COLOR)
        color_hover: (COLOR_TEXT_MUTED)

        // An info is centered on us if there's room for that, and otherwise it starts right after the pause button.
        // `fit_info()` sets how it's aligned, and our side margins.
        info_row := View {
            width: Fill, height: Fill
            align: Align{x: 0.5}
            padding: Inset{left: #(SIDE_MARGIN + BUTTON_WIDTH), right: #(SIDE_MARGIN)}

            // If there's a pane with more about the current info, clicking this opens it.
            info := View {
                width: Fit, height: Fill
                flow: Right
                align: Align{y: 0.5}
                padding: Inset{left: #(INFO_PADDING), right: #(INFO_PADDING)}
                spacing: #(INFO_SPACING)
                show_bg: true
                draw_bg +: {
                    color: (COLOR_BG_NEUTRAL_HOVER)
                    hover: instance(0.0)
                    pixel: fn() {
                        let sdf = Sdf2d.viewport(self.pos * self.rect_size)
                        sdf.box(0.0, 0.0, self.rect_size.x, self.rect_size.y, 4.0)
                        sdf.fill(self.color)
                        // A bit lighter than the hover color usually is.
                        return sdf.result * self.hover * 0.6
                    }
                }

                lock := InfoIcon { icon +: { draw_icon +: { svg: (ICON_LOCK) } } }
                lock_open := InfoIcon { icon +: { draw_icon +: { svg: (ICON_LOCK_OPEN) } } }
                hand_wave := InfoIcon { icon +: { draw_icon +: { svg: (ICON_HAND_WAVE) } } }
                eye := InfoIcon { icon +: { draw_icon +: { svg: (ICON_EYE_OPEN) } } }
                thread := InfoIcon { icon +: { draw_icon +: { svg: (ICON_REPLY_IN_THREAD) } } }
                people := InfoIcon { icon +: { draw_icon +: { svg: (ICON_MEMBERS) } } }
                topic := InfoIcon { icon +: { draw_icon +: { svg: (ICON_INFO) } } }
                pin := InfoIcon { icon +: { draw_icon +: { svg: (ICON_PIN) } } }
                new_member := InfoIcon { icon +: { draw_icon +: { svg: (ICON_ADD_USER) } } }
                smiley := InfoIcon { icon +: { draw_icon +: { svg: (ICON_EMOJI) } } }

                label := Label {
                    width: Fit{max: FitBound.Rel{base: Base.Line, factor: 1.0}}
                    padding: 0
                    max_lines: 1
                    text_overflow: Ellipsis
                    draw_text +: {
                        color: (SMALL_STATE_TEXT_COLOR),
                        text_style: REGULAR_TEXT {font_size: 9}
                        opacity: instance(1.0)
                        // How colorful any emoji in the text are, from gray like everything else to their own colors.
                        emoji_saturation: instance(0.0)
                        pixel: fn() {
                            let color = self.sample_text_pixel()
                            let gray = dot(color.rgb, vec3(0.299, 0.587, 0.114))
                            // Unlike the text's color, this fades emoji too.
                            return vec4(mix(vec3(gray, gray, gray), color.rgb, self.emoji_saturation), color.a) * self.opacity
                        }
                    }
                }
            }
        }

        buttons := View {
            width: Fit, height: Fill
            margin: Inset{left: #(SIDE_MARGIN)}
            pause_button := RotationButton { draw_icon.svg: (ICON_PAUSE) }
            play_button := RotationButton { visible: false, draw_icon.svg: (ICON_PLAY) }
        }
    }
}

/// The kinds of info that a room info strip can show.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RoomInfoKind {
    WhoIsAround,
    WhoIsCaughtUp,
    ActiveThreads,
    Homeservers,
    Topic,
    PinnedMessages,
    NewestMember,
    FavoriteReaction,
    Encryption,
}

impl RoomInfoKind {
    /// All kinds of info, in the order that they're shown, starting with the first one in a room.
    const ALL: [Self; 9] = [
        Self::WhoIsAround,
        Self::WhoIsCaughtUp,
        Self::ActiveThreads,
        Self::Homeservers,
        Self::Topic,
        Self::PinnedMessages,
        Self::NewestMember,
        Self::FavoriteReaction,
        Self::Encryption,
    ];

    /// Returns every kind of info in order, starting with this one.
    fn and_then_all_others(self) -> impl Iterator<Item = Self> {
        let start = Self::ALL.iter().position(|&kind| kind == self).unwrap_or(0);
        Self::ALL.into_iter().cycle().skip(start).take(Self::ALL.len())
    }

    /// Returns the kind of pane that shows more about this info, which clicking it opens, if there is one.
    fn pane(self) -> Option<RoomPaneKind> {
        match self {
            Self::ActiveThreads => Some(RoomPaneKind::Threads),
            Self::PinnedMessages => Some(RoomPaneKind::PinnedMessages),
            _ => None,
        }
    }
}

/// Something worth knowing about a room.
#[derive(Clone, Debug, PartialEq)]
struct RoomInfo {
    kind: RoomInfoKind,
    /// Which of the `RoomInfoStrip`'s icons goes with the text.
    icon: LiveId,
    text: TextWithNames,
}

/// Where the info about a room comes from.
pub struct RoomInfoSource<'a> {
    pub room_id: &'a OwnedRoomId,
    /// The thread that the timeline shows, if it's not the room's main timeline.
    pub thread_root_event_id: Option<&'a OwnedEventId>,
    pub is_encrypted: bool,
    pub items: &'a Vector<Arc<TimelineItem>>,
    /// The room's members, once all of them have been fetched. This might miss a few recent changes.
    pub members: Option<&'a [RoomMember]>,
    pub num_pinned_messages: usize,
    /// Whether we can tell who has read what.
    pub show_read_receipts: bool,
}

/// The threads of a room that have been loaded so far.
struct RoomThreads {
    /// The most recently active ones come first.
    list: Arc<Vec<Arc<ThreadListItem>>>,
    /// Whether these are all of the room's threads.
    is_complete: bool,
}

impl RoomInfoSource<'_> {
    /// Returns the given kind of info, or else the next kind that has something to say about this room.
    fn get(&self, kind: RoomInfoKind, threads: Option<&RoomThreads>) -> Option<RoomInfo> {
        kind.and_then_all_others().find_map(|kind| self.get_only(kind, threads))
    }

    /// Returns the next info after the given kind, or `None` if there are no other ones.
    fn get_after(&self, kind: RoomInfoKind, threads: Option<&RoomThreads>) -> Option<RoomInfo> {
        kind.and_then_all_others().skip(1).find_map(|kind| self.get_only(kind, threads))
    }

    /// Returns the given kind of info, or `None` if it has nothing to say about this room.
    fn get_only(&self, kind: RoomInfoKind, threads: Option<&RoomThreads>) -> Option<RoomInfo> {
        let (icon, text) = match kind {
            RoomInfoKind::Encryption => self.encryption(),
            RoomInfoKind::WhoIsAround => (id!(hand_wave), self.who_is_around()?),
            RoomInfoKind::WhoIsCaughtUp => (id!(eye), self.who_is_caught_up()?),
            RoomInfoKind::ActiveThreads => (id!(thread), self.active_threads(threads?)?),
            RoomInfoKind::Homeservers => (id!(people), self.homeservers()?),
            RoomInfoKind::Topic => (id!(topic), self.topic()?),
            RoomInfoKind::PinnedMessages => (id!(pin), self.pinned_messages()?),
            RoomInfoKind::NewestMember => (id!(new_member), self.newest_member()?),
            RoomInfoKind::FavoriteReaction => (id!(smiley), self.favorite_reaction()?),
        };
        Some(RoomInfo { kind, icon, text })
    }

    fn encryption(&self) -> (LiveId, TextWithNames) {
        if !self.is_encrypted {
            return (id!(lock_open), "Unencrypted".into());
        }
        let readers = match (self.num_members(), self.other_people().as_deref()) {
            (0, _) => "members".into(),
            (1, _) => "you".into(),
            (2, Some([other])) => TextWithNames::from("you and ") + names(&[other]),
            (count, _) => format!("the {count} members").into(),
        };
        (id!(lock), TextWithNames::from("Encrypted: only ") + readers + " can read")
    }

    /// Who has recently sent, reacted to, or read something.
    fn who_is_around(&self) -> Option<TextWithNames> {
        let others = self.other_people()?;
        let mut last_seen: HashMap<&UserId, MilliSecondsSinceUnixEpoch> = HashMap::new();
        let mut saw = |user_id, at: MilliSecondsSinceUnixEpoch| {
            let last = last_seen.entry(user_id).or_insert(at);
            *last = at.max(*last);
        };
        for event in self.recent_events() {
            saw(event.sender(), event.timestamp());
            for (user_id, reaction) in event.reactions().values().flatten() {
                saw(user_id, reaction.timestamp);
            }
            if self.show_read_receipts {
                for (user_id, receipt) in event.read_receipts() {
                    if let Some(at) = receipt.ts {
                        saw(user_id, at);
                    }
                }
            }
        }
        let mut others_seen: Vec<(&RoomMember, MilliSecondsSinceUnixEpoch, DateTime<Local>)> = others.iter()
            .filter_map(|&member| {
                let at = *last_seen.get(member.user_id())?;
                Some((member, at, unix_time_millis_to_datetime(at)?))
            })
            .collect();
        others_seen.sort_by_key(|&(_, at, _)| std::cmp::Reverse(at));
        let &(latest_member, latest, latest_at) = others_seen.first()?;

        let now = Local::now();
        let since = |is_recent: &dyn Fn(DateTime<Local>) -> bool| -> Vec<&RoomMember> {
            others_seen.iter().take_while(|&&(.., at)| is_recent(at)).map(|&(member, ..)| member).collect()
        };
        if now - latest_at < AROUND_NOW {
            let people = since(&|at| now - at < AROUND_NOW);
            return Some(names(&people) + if people.len() == 1 { " is around now" } else { " are around now" });
        }
        if others.len() == 1 {
            return Some(names(&[latest_member]) + format!(" was here {}", time_ago(latest)?));
        }
        if latest_at.date_naive() == now.date_naive() {
            let people = since(&|at| at.date_naive() == now.date_naive());
            return Some(names(&people) + if people.len() == 1 { " was here today" } else { " were here today" });
        }
        Some(match (now.date_naive() - latest_at.date_naive()).num_days() {
            1 => "Quiet since yesterday".into(),
            days => format!("Quiet for {days} days").into(),
        })
    }

    /// Who has read the latest message.
    fn who_is_caught_up(&self) -> Option<TextWithNames> {
        if !self.show_read_receipts {
            return None;
        }
        let others = self.other_people()?;
        let mut readers: HashSet<&UserId> = HashSet::new();
        // Nobody else can have read a message that's still being sent.
        self.recent_events().filter(|event| !event.is_local_echo()).find(|event| {
            // Whoever has read something after the latest message, like a notice that someone joined, has read the message too.
            readers.extend(event.read_receipts().keys().map(|user_id| &**user_id));
            let is_message = matches!(event.content(), TimelineItemContent::MsgLike(_));
            if is_message {
                readers.insert(event.sender());
            }
            is_message
        })?;
        let caught_up: Vec<&RoomMember> = others.iter()
            .filter(|member| readers.contains(member.user_id()))
            .copied()
            .collect();
        Some(match (caught_up.as_slice(), others.as_slice()) {
            (_, []) => return None,
            ([], [other]) => names(&[other]) + " hasn't read the latest message yet",
            ([], _) => "Nobody else has read the latest message yet".into(),
            ([one], _) => names(&[one]) + " is all caught up",
            (caught_up, _) if caught_up.len() + 1 == self.num_members() => "Everyone's all caught up".into(),
            (caught_up, _) => names(caught_up) + " are all caught up",
        })
    }

    /// Which thread people have recently replied in, or how many if there's more than one.
    fn active_threads(&self, threads: &RoomThreads) -> Option<TextWithNames> {
        let now = Local::now();
        let num_active = threads.list.iter()
            .take_while(|thread| unix_time_millis_to_datetime(get_latest_activity(thread)).is_some_and(|at| now - at < ACTIVE_THREAD))
            .count();
        // If all of the loaded ones are active, there might be more.
        let has_more = num_active == threads.list.len() && !threads.is_complete;
        let active: Vec<&ThreadListItem> = threads.list[..num_active].iter()
            .map(|thread| &**thread)
            .filter(|thread| self.thread_root_event_id != Some(&thread.root_event.event_id))
            .collect();
        Some(match active.as_slice() {
            [] => return None,
            [only] if !has_more && let Some(title) = thread_title(only) => format!("Active thread: {title}").into(),
            [latest, ..] => format!(
                "{}{} active {}, last reply {}",
                active.len(),
                if has_more { "+" } else { "" },
                if active.len() == 1 && !has_more { "thread" } else { "threads" },
                time_ago(get_latest_activity(latest))?.to_lowercase(),
            ).into(),
        })
    }

    /// How many people there are, and how many homeservers they're on.
    fn homeservers(&self) -> Option<TextWithNames> {
        let own_user_id = current_user_id()?;
        let others = self.other_people()?;
        let servers: HashSet<_> = others.iter()
            .map(|member| member.user_id().server_name())
            .chain([own_user_id.server_name()])
            .collect();
        Some(match (self.num_members(), others.as_slice(), servers.len()) {
            (_, [], _) => return None,
            (2, [_], 1) => format!("You're both on {}", own_user_id.server_name()).into(),
            (2, [other], _) => TextWithNames::from(format!("You're on {}, and ", own_user_id.server_name()))
                + names(&[other])
                + format!(" is on {}", other.user_id().server_name()),
            // We don't know yet which homeserver someone who just joined is on.
            (count, others, 1) if count > others.len() + 1 => return None,
            (count, _, 1) => format!("{count} people, all on {}", own_user_id.server_name()).into(),
            (count, _, servers) => format!("{count} people across {servers} homeservers").into(),
        })
    }

    fn topic(&self) -> Option<TextWithNames> {
        let topic = RoomTopic::of_room(&get_client()?.get_room(self.room_id)?)?;
        Some(format!("Topic: {}", first_line(topic.text())?).into())
    }

    fn pinned_messages(&self) -> Option<TextWithNames> {
        match self.num_pinned_messages {
            0 => None,
            1 => Some("1 pinned message".into()),
            n => Some(format!("{n} pinned messages").into()),
        }
    }

    /// Who joined last, if that wasn't long ago.
    fn newest_member(&self) -> Option<TextWithNames> {
        let own_user_id = current_user_id()?;
        let mut seen = HashSet::new();
        let (user_id, name, joined_at) = self.recent_events().find_map(|event| {
            let TimelineItemContent::MembershipChange(change) = event.content() else { return None };
            // Only someone's latest change tells whether they're still here.
            let is_latest = seen.insert(change.user_id());
            let has_joined = matches!(change.change(), Some(MembershipChange::Joined | MembershipChange::InvitationAccepted));
            (is_latest && has_joined && change.user_id() != own_user_id)
                .then(|| (change.user_id(), change.display_name(), event.timestamp()))
        })?;
        if unix_time_millis_to_datetime(joined_at).is_none_or(|at| Local::now() - at > NEW_MEMBER) {
            return None;
        }
        // They might have changed their name since they joined.
        let member = self.members.and_then(|members| members.iter().find(|member| member.user_id() == user_id));
        let name = member.map_or(name.as_deref(), |member| member.display_name());
        let label = distinct_user_labels(&[(user_id.as_str(), name)]).concat();
        Some(TextWithNames::name(label) + format!(" joined {}", time_ago(joined_at)?.to_lowercase()))
    }

    fn favorite_reaction(&self) -> Option<TextWithNames> {
        let mut counts: HashMap<&str, usize> = HashMap::new();
        for event in self.recent_events() {
            for (reaction, senders) in event.reactions().iter() {
                // We can't show a custom emoji here, since that's an image.
                if !reaction.starts_with("mxc://") {
                    *counts.entry(reaction).or_default() += senders.len();
                }
            }
        }
        // Settle a tie the same way every time, so we don't go back and forth.
        let (favorite, count) = counts.into_iter().max_by_key(|&(reaction, count)| (count, reaction))?;
        (count >= MIN_FAVORITE_REACTIONS).then(|| format!("Favorite reaction lately: {favorite}").into())
    }

    /// Returns the latest events in the timeline, starting with the newest one.
    fn recent_events(&self) -> impl Iterator<Item = &EventTimelineItem> {
        self.items.iter().rev().take(MAX_RECENT_ITEMS).filter_map(|item| item.as_event())
    }

    /// Returns how many people are in this room, including us, or 0 if we don't know that yet.
    fn num_members(&self) -> usize {
        // The homeserver keeps this number up to date, unlike the list of members.
        match get_client().and_then(|client| client.get_room(self.room_id)).map(|room| num_joined_members(&room)) {
            Some(count) if count > 0 => count as usize,
            _ => self.other_people().map_or(0, |others| others.len() + 1),
        }
    }

    /// Returns everyone else who has joined this room, or `None` if we don't know its members yet.
    fn other_people(&self) -> Option<Vec<&RoomMember>> {
        let own_user_id = current_user_id()?;
        Some(self.members?.iter()
            .filter(|member| *member.membership() == MembershipState::Join && member.user_id() != own_user_id)
            .collect())
    }
}

/// Names the given people, e.g., "Alice, Bob, and 3 others".
fn names(people: &[&RoomMember]) -> TextWithNames {
    let named: Vec<(&str, Option<&str>)> = people.iter()
        .take(MAX_NAMES)
        .map(|member| (member.user_id().as_str(), member.display_name()))
        .collect();
    let mut items: Vec<TextWithNames> = distinct_user_labels(&named).into_iter().map(TextWithNames::name).collect();
    // Everyone else just gets counted.
    match people.len() - items.len() {
        0 => {}
        1 => items.push("1 other".into()),
        num_others => items.push(format!("{num_others} others").into()),
    }
    TextWithNames::join_with_and(items)
}

/// Returns what the message that started the given thread says, or `None` if it isn't just text.
fn thread_title(thread: &ThreadListItem) -> Option<String> {
    let message = thread.root_event.content.as_ref()?.as_message()?;
    let (MessageType::Text(TextMessageEventContent { formatted, .. }) | MessageType::Notice(NoticeMessageEventContent { formatted, .. })) = message.msgtype() else {
        return None;
    };
    // We mustn't give away what a spoiler hides.
    if formatted.as_ref().is_some_and(|formatted| formatted.body.contains("data-mx-spoiler")) {
        return None;
    }
    first_line(&get_message_type_text(message.msgtype(), "")).map(str::to_owned)
}

/// Returns the first line of the given text that isn't blank.
fn first_line(text: &str) -> Option<&str> {
    text.lines().map(str::trim).find(|line| !line.is_empty())
}

/// An info that's fading out, or the next one that's fading in.
struct Fade {
    /// The info that takes the place of the current one once that has faded out.
    next: Option<RoomInfo>,
    /// How much of the current info can be seen, from 0.0 to 1.0.
    visibility: f64,
    last_step_at: Option<f64>,
    next_frame: NextFrame,
}

/// Takes turns showing different facts about a room, with a tiny button to pause or resume that.
/// If there's a pane that shows more about the current one, clicking it opens or closes that pane.
///
/// This belongs to the empty space at the end of a timeline, and scrolls along with it.
/// It isn't an item in the timeline itself because it must always stay right above the input bar,
/// even if the timeline is too short to reach that, or is being pulled up past its end.
#[derive(Script, Widget)]
pub struct RoomInfoStrip {
    #[source] source: ScriptObjectRef,
    #[deref] view: View,
    /// The color of an info that can be clicked.
    #[live] color: Vec4f,
    /// The color of an info that can be clicked while the mouse is over it.
    #[live] color_hover: Vec4f,
    /// The empty space at the end of the timeline, if that's in view.
    #[rust] space: Option<Area>,
    /// How much of us has been scrolled out of view at the bottom of the timeline, from 0.0 to 1.0.
    #[rust(1.0)] offset: f64,
    /// Whether the typing notice covers us, in which case the current info waits until it can be seen again.
    #[rust] is_covered: bool,
    /// Whether we could be seen the last time that the timeline was drawn.
    #[rust] is_drawn: bool,
    /// What's being shown now.
    #[rust] info: Option<RoomInfo>,
    /// When we were first shown for the current room, which may have been before we chose its first info.
    #[rust] first_shown_at: Option<Instant>,
    /// The width that `info` was last fitted into, if it still is.
    #[rust] fitted_width: Option<f64>,
    /// Whether `info` might be out of date.
    #[rust] needs_update: bool,
    /// Whether it's time for the next info.
    #[rust] is_next_due: bool,
    /// The info that all rooms keep showing, as of the last draw.
    #[rust] paused: Option<RoomInfoKind>,
    /// Fires once it's time for the next info, or to update the current one if we're paused.
    #[rust] timer: Timer,
    #[rust] fade: Option<Fade>,
    /// Whether the mouse is over an info that can be clicked, which then stays, so that it can't change right before the click.
    #[rust] is_hovered: bool,
    /// The room's threads, once they've been loaded.
    #[rust] threads: Option<RoomThreads>,
    /// Keeps `threads` up to date.
    #[rust] threads_subscription: Option<RoomDataSubscription>,
}

/// Widget actions emitted by a [`RoomInfoStrip`].
#[derive(Clone, Debug, Default)]
pub enum RoomInfoStripAction {
    /// The user clicked an info that this kind of pane shows more about, so it should open or close.
    TogglePane(RoomPaneKind),
    #[default]
    None,
}

impl ScriptHook for RoomInfoStrip {
    fn on_after_reload(&mut self, vm: &mut ScriptVm) {
        // A reload resets all of our child widgets.
        self.is_hovered = false;
        vm.with_cx_mut(|cx| self.update_child_widgets(cx));
    }
}

impl Widget for RoomInfoStrip {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        // Pausing us shouldn't take the key focus away from the message that the user is writing.
        keep_key_focus_on_press(cx, event, |cx, abs| self.view.view(cx, ids!(buttons)).area().rect(cx).contains(abs));

        self.view.handle_event(cx, event, scope);
        self.handle_info_hits(cx, event);
        if let Event::Actions(actions) = event {
            self.handle_threads_actions(cx, actions);
        }

        if self.timer.is_event(event).is_some() {
            self.timer = Timer::empty();
            // If nobody can see us, we go on once we're drawn again.
            if self.is_drawn {
                if self.paused.is_some() || self.is_hovered {
                    self.needs_update = true;
                } else {
                    self.is_next_due = true;
                }
                self.redraw(cx);
            }
        }
        self.handle_fade_event(cx, event);
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, mut walk: Walk) -> DrawStep {
        let timeline = cx.turtle().rect();
        if let Some(space) = self.space {
            // We go down along with our space in the timeline, but never up past our place right above the input bar.
            let hidden_height = space.rect(cx).pos.y + INPUT_BAR_GLOW_HEIGHT - (timeline.pos.y + timeline.size.y);
            self.offset = (hidden_height / INPUT_BAR_GLOW_HEIGHT).clamp(0.0, 1.0);
        }
        let was_drawn = self.is_drawn;
        self.is_drawn = self.space.is_some() && !self.is_covered && timeline.size.y >= MIN_TIMELINE_HEIGHT_FOR_TEXT;
        if !self.is_drawn {
            if was_drawn {
                self.reset_button_hover(cx);
                self.set_hovered(cx, false);
            }
            return DrawStep::done();
        }
        let is_narrow = is_timeline_narrow(cx);
        self.fit_info(cx, timeline.size.x, is_narrow);
        walk.margin.bottom = -self.offset * INPUT_BAR_GLOW_HEIGHT;
        self.view.draw_walk(cx, scope, walk)
    }
}

impl RoomInfoStrip {
    /// Handles the mouse or a finger on the current info, if there's a pane with more about it.
    fn handle_info_hits(&mut self, cx: &mut Cx, event: &Event) {
        if let Event::ClearHover = event {
            self.set_hovered(cx, false);
        }
        if !self.is_drawn { return }
        let Some(pane) = self.info.as_ref().and_then(|info| info.kind.pane()) else { return };
        let area = self.view.view(cx, ids!(info)).area();
        match event.hits(cx, area) {
            Hit::FingerHoverIn(_) => {
                cx.set_cursor(MouseCursor::Hand);
                self.set_hovered(cx, true);
                self.keep_current_info();
            }
            Hit::FingerHoverOut(_) => self.set_hovered(cx, false),
            Hit::FingerUp(fe) if fe.is_over && fe.is_primary_hit() && fe.was_tap() => {
                cx.widget_action(self.widget_uid(), RoomInfoStripAction::TogglePane(pane));
            }
            _ => {}
        }
    }

    /// Fits the current info into our `width`, shortening the names in it before the rest of it,
    /// and centers it on us if there's room for that, or else has it start right after the pause button.
    fn fit_info(&mut self, cx: &mut Cx, width: f64, is_narrow: bool) {
        if self.fitted_width == Some(width) { return }
        let Some(info) = self.info.as_ref() else { return };
        let side_margin = if is_narrow { NARROW_SIDE_MARGIN } else { SIDE_MARGIN };
        let info_min_left = side_margin + BUTTON_WIDTH;
        let row_width = width - info_min_left - side_margin;
        let max_text_width = row_width - 2.0 * INFO_PADDING - ICON_SIZE - INFO_SPACING;
        let label = self.view.label(cx, ids!(label));
        let Some((text, text_width)) = label.borrow_mut().map(|mut label| {
            label.draw_text.font_scale = 1.0;
            let full_width = unwrapped_text_width(cx, &label.draw_text, &info.text.to_string());
            label.draw_text.font_scale = font_scale_to_fit(full_width, max_text_width, is_narrow);
            let text = info.text.fit(cx, &label.draw_text, max_text_width);
            let text_width = unwrapped_text_width(cx, &label.draw_text, &text).min(max_text_width);
            (text, text_width)
        }) else { return };
        label.set_text(cx, &text);
        let info_width = 2.0 * INFO_PADDING + ICON_SIZE + INFO_SPACING + text_width;
        let free_width = row_width - info_width;
        let align_x = if free_width > 0.0 {
            (((width - info_width) / 2.0 - info_min_left) / free_width).clamp(0.0, 1.0)
        } else {
            0.0
        };
        if let Some(mut row) = self.view.view(cx, ids!(info_row)).borrow_mut() {
            row.layout.align.x = align_x;
            row.layout.padding.left = info_min_left;
            row.layout.padding.right = side_margin;
        }
        if let Some(mut buttons) = self.view.view(cx, ids!(buttons)).borrow_mut() {
            buttons.walk.margin.left = side_margin;
        }
        self.fitted_width = Some(width);
    }

    fn set_hovered(&mut self, cx: &mut Cx, is_hovered: bool) {
        if self.is_hovered == is_hovered { return }
        self.is_hovered = is_hovered;
        if let Some(mut info) = self.view.view(cx, ids!(info)).borrow_mut() {
            info.draw_bg.set_dyn_instance(cx, id!(hover), &[if is_hovered { 1.0 } else { 0.0 }]);
        }
        let color = if is_hovered { self.color_hover } else { self.color };
        let mut label = self.view.label(cx, ids!(label));
        script_apply_eval!(cx, label, {
            draw_text +: { color: #(color) }
        });
        if let Some(icon) = self.info.as_ref().map(|info| info.icon) {
            let mut icon = self.view.icon(cx, &[icon, live_id!(icon)]);
            script_apply_eval!(cx, icon, {
                draw_icon +: { color: #(color) }
            });
        }
        self.redraw(cx);
    }

    /// If the current info was just about to go away, brings it back.
    fn keep_current_info(&mut self) {
        if let Some(fade) = self.fade.as_mut() {
            fade.next = None;
        }
    }

    /// Keeps up with changes to the room's threads.
    fn handle_threads_actions(&mut self, cx: &mut Cx, actions: &Actions) {
        let Some(our_room_id) = self.threads_subscription.as_ref().map(|subscription| subscription.room_id()) else { return };
        let mut new_threads = None;
        let mut was_room_rebuilt = false;
        for action in actions {
            if let Some(ThreadsListAction::Updated { room_id, threads, end_reached }) = action.downcast_ref()
                && room_id == our_room_id
            {
                new_threads = Some(RoomThreads { list: threads.clone(), is_complete: *end_reached });
            }
            else if let Some(TimelineEndpointsRecreated { room_id }) = action.downcast_ref()
                && room_id == our_room_id
            {
                was_room_rebuilt = true;
            }
        }
        if was_room_rebuilt {
            // That ended our subscription, so we need a new one.
            let room_id = our_room_id.clone();
            RoomDataSubscription::subscribe(&mut self.threads_subscription, &room_id, RoomDataKind::Threads);
        }
        if new_threads.is_some() {
            self.threads = new_threads;
            self.needs_update = true;
            self.redraw(cx);
        }
    }

    /// Draws the next step of the current fade, if there is one.
    fn handle_fade_event(&mut self, cx: &mut Cx, event: &Event) {
        let Some(fade) = self.fade.as_mut() else { return };
        let Some(frame) = fade.next_frame.is_event(event) else { return };
        let elapsed = frame.time - *fade.last_step_at.get_or_insert(frame.time);
        fade.next_frame = cx.new_next_frame();
        if elapsed < FADE_STEP_SECS {
            return;
        }
        fade.last_step_at = Some(frame.time);
        if fade.next.is_some() {
            fade.visibility -= elapsed / FADE_SECS;
            if fade.visibility <= 0.0 {
                fade.visibility = 0.0;
                let next = fade.next.take();
                self.set_info(cx, next);
                // It might have already changed while the previous info was fading out.
                self.needs_update = true;
            }
        } else {
            fade.visibility += elapsed / FADE_SECS;
            if fade.visibility >= 1.0 {
                self.fade = None;
            }
        }
        self.update_opacity(cx);
        self.redraw(cx);
    }

    /// Chooses which info to show, which must happen each time before we're drawn.
    fn update_info(&mut self, cx: &mut Cx, source: &RoomInfoSource) {
        let paused = cx.global::<AppPreferencesGlobal>().0.paused_room_info;
        if self.paused != paused {
            self.paused = paused;
            self.needs_update = true;
            self.stop_timer(cx);
            self.update_child_widgets(cx);
            self.reset_button_hover(cx);
        }
        if self.info.is_none() && !self.show_first_info(cx, source, paused) {
            return;
        }
        // We only load the room's threads once the user has stayed here for a bit, or if we keep showing those.
        if self.threads_subscription.is_none() && (self.is_next_due || paused == Some(RoomInfoKind::ActiveThreads)) {
            RoomDataSubscription::subscribe(&mut self.threads_subscription, source.room_id, RoomDataKind::Threads);
        }
        if std::mem::take(&mut self.needs_update) {
            let current = self.info.as_ref().map(|info| info.kind);
            self.set_info(cx, source.get(paused.or(current).unwrap_or(RoomInfoKind::ALL[0]), self.threads.as_ref()));
        }
        if std::mem::take(&mut self.is_next_due) && paused.is_none()
            && let Some(next) = self.info.as_ref().and_then(|info| source.get_after(info.kind, self.threads.as_ref()))
        {
            self.fade = Some(Fade { next: Some(next), visibility: 1.0, last_step_at: None, next_frame: cx.new_next_frame() });
        }
        if self.timer.is_empty() && self.fade.is_none() && !self.is_covered {
            self.timer = cx.start_timeout(if paused.is_some() { PAUSED_UPDATE_SECS } else { ROTATION_SECS - 2.0 * FADE_SECS });
        }
    }

    /// Shows the first info in a room, unless we're still waiting to know who's in that room,
    /// in which case this returns `false`.
    fn show_first_info(&mut self, cx: &mut Cx, source: &RoomInfoSource, paused: Option<RoomInfoKind>) -> bool {
        let was_shown = self.first_shown_at.is_some();
        // Most infos are about people.
        let waited_secs = self.first_shown_at.get_or_insert_with(Instant::now).elapsed().as_secs_f64();
        if source.members.is_none() && waited_secs < MEMBERS_WAIT_SECS {
            if self.timer.is_empty() {
                self.timer = cx.start_timeout(MEMBERS_WAIT_SECS - waited_secs);
            }
            return false;
        }
        // Any timer was only for the wait.
        self.stop_timer(cx);
        self.is_next_due = false;
        self.needs_update = false;
        self.set_info(cx, source.get(paused.unwrap_or(RoomInfoKind::ALL[0]), self.threads.as_ref()));
        if was_shown {
            // The room has already been shown without this, so it fades in.
            self.fade = Some(Fade { next: None, visibility: 0.0, last_step_at: None, next_frame: cx.new_next_frame() });
            self.update_opacity(cx);
        }
        true
    }

    fn set_info(&mut self, cx: &mut Cx, info: Option<RoomInfo>) {
        if self.info == info {
            return;
        }
        if self.info.as_ref().map(|info| info.kind) != info.as_ref().map(|info| info.kind) {
            self.set_hovered(cx, false);
        }
        if let Some(old_info) = self.info.take() {
            self.view.view(cx, &[old_info.icon]).set_visible(cx, false);
        }
        self.info = info;
        self.update_child_widgets(cx);
    }

    /// Has our child widgets show the current info, and the button that goes with it.
    ///
    /// The info's text is only set once we know how much room there is for it, right before we're drawn.
    fn update_child_widgets(&mut self, cx: &mut Cx) {
        self.fitted_width = None;
        self.view.view(cx, ids!(info)).set_visible(cx, self.info.is_some());
        if let Some(info) = &self.info {
            self.view.view(cx, &[info.icon]).set_visible(cx, true);
            let mut label = self.view.label(cx, ids!(label));
            let emoji_saturation = if info.kind == RoomInfoKind::FavoriteReaction { 1.0 } else { 0.0 };
            script_apply_eval!(cx, label, {
                draw_text +: { emoji_saturation: #(emoji_saturation) }
            });
        }
        self.view.button(cx, ids!(pause_button)).set_visible(cx, self.paused.is_none());
        self.view.button(cx, ids!(play_button)).set_visible(cx, self.paused.is_some());
        self.update_opacity(cx);
    }

    /// Has the current info look as visible as the current fade wants it to be.
    fn update_opacity(&mut self, cx: &mut Cx) {
        let Some(icon) = self.info.as_ref().map(|info| info.icon) else { return };
        let visibility = self.fade.as_ref().map_or(1.0, |fade| fade.visibility);
        // Ease in and out, so that a fade starts and ends gently.
        let opacity = visibility * visibility * (3.0 - 2.0 * visibility);
        let mut label = self.view.label(cx, ids!(label));
        script_apply_eval!(cx, label, {
            draw_text +: { opacity: #(opacity) }
        });
        let mut icon = self.view.icon(cx, &[icon, live_id!(icon)]);
        script_apply_eval!(cx, icon, {
            draw_icon +: { opacity: #(opacity) }
        });
    }

    /// Must be called whenever a button disappears, as it might no longer be hovered over by the time it's back.
    fn reset_button_hover(&mut self, cx: &mut Cx) {
        self.view.button(cx, ids!(pause_button)).reset_hover(cx);
        self.view.button(cx, ids!(play_button)).reset_hover(cx);
    }

    fn stop_timer(&mut self, cx: &mut Cx) {
        cx.stop_timer(self.timer);
        self.timer = Timer::empty();
    }
}

impl RoomInfoStripRef {
    /// Hides us until [`Self::show_in_space()`] is called, so this must happen right before the timeline draws its items.
    ///
    /// If only other parts of the room screen are being redrawn, we stay as we are.
    pub fn begin_draw(&self) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.space = None;
        inner.offset = 1.0;
    }

    /// Shows us in the given empty space at the end of the timeline, which must have just been drawn.
    ///
    /// `is_covered` is whether the typing notice currently covers us.
    pub fn show_in_space(&self, cx: &mut Cx, space: Area, source: &RoomInfoSource, is_covered: bool) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.space = Some(space);
        inner.is_covered = is_covered;
        inner.update_info(cx, source);
    }

    /// How much of us has been scrolled out of view at the bottom of the timeline, from 0.0 to 1.0.
    pub fn offset(&self) -> f64 {
        self.borrow().map_or(1.0, |inner| inner.offset)
    }

    /// If our button was clicked, keeps showing the current info in every room, or goes back to showing all of them.
    pub fn handle_button_click(&self, cx: &mut Cx, actions: &Actions, app_state: &mut AppState) {
        let Some(mut inner) = self.borrow_mut() else { return };
        if !inner.view.button(cx, ids!(pause_button)).clicked(actions)
            && !inner.view.button(cx, ids!(play_button)).clicked(actions)
        {
            return;
        }
        let prefs = &mut app_state.app_prefs;
        prefs.paused_room_info = match prefs.paused_room_info {
            Some(_) => None,
            None => inner.info.as_ref().map(|info| info.kind),
        };
        prefs.on_paused_room_info_changed(cx);
        inner.keep_current_info();
    }

    /// Looks up the current info again the next time we're drawn, e.g., because something changed in the room.
    pub fn update(&self) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.needs_update = true;
        }
    }

    /// Forgets everything about the current room, such that we can show another one.
    pub fn reset(&self, cx: &mut Cx) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.stop_timer(cx);
        inner.space = None;
        inner.fade = None;
        inner.is_next_due = false;
        inner.first_shown_at = None;
        inner.threads = None;
        inner.threads_subscription = None;
        inner.set_info(cx, None);
    }
}
