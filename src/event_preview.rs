//! Functions for generating text previews of timeline events.
//!
//! These text previews are used for:
//! * inline replies within the timeline
//! * preview of a message being replied to above the message input box
//! * previews of each room's latest message in the rooms list

use std::{borrow::Cow, collections::{BTreeMap, BTreeSet}};

use matrix_sdk::{ruma::{Int, OwnedRoomAliasId, OwnedUserId, RoomAliasId, events::{room::{canonical_alias::RoomCanonicalAliasEventContent, guest_access::GuestAccess, history_visibility::HistoryVisibility, join_rules::JoinRule, member::{MembershipState, RoomMemberEventContent}, message::{MessageFormat, MessageType}, power_levels::{PossiblyRedactedRoomPowerLevelsEventContent, RoomPowerLevelsEventContent}}, AnyRedactionEvent, AnySyncMessageLikeEvent, AnySyncTimelineEvent, StateEventContentChange, SyncMessageLikeEvent, TimelineEventType}, int, serde::Raw, UserId}};
use matrix_sdk_base::crypto::types::events::UtdCause;
use matrix_sdk_ui::timeline::{self, AnyOtherStateEventContentChange, EncryptedMessage, EventTimelineItem, MemberProfileChange, MembershipChange, MsgLikeKind, OtherMessageLike, RoomMembershipChange, TimelineItemContent};

use crate::{home::{poll::PollData, state_event_summary::{Membership, MembershipTransition, membership_transition}}, utils};
use matrix_sdk::ruma::events::room::third_party_invite::RoomThirdPartyInviteEventContent;

/// What should be displayed before the text preview of an event.
pub enum BeforeText {
    /// Nothing should be displayed before the text preview.
    Nothing,
    /// The sender's username with a colon should be displayed before the text preview.
    UsernameWithColon,
    /// The sender's username (without a colon) should be displayed before the text preview.
    UsernameWithoutColon,
}

/// A text preview of a timeline event, plus how a username should be displayed before it.
///
/// Call [`TextPreview::format_with()`] to generate displayable text
/// with the appropriately-formatted preceding username.
pub struct TextPreview {
    text: String,
    before_text: BeforeText,
}
impl From<(String, BeforeText)> for TextPreview {
    fn from((text, before_text): (String, BeforeText)) -> Self {
        Self { text, before_text }
    }
}
impl TextPreview {
    /// Formats the text preview with the appropriate preceding username.
    pub fn format_with(
        self,
        username: &str,
        as_html: bool,
    ) -> String {
        let Self { text, before_text } = self;
        match before_text {
            BeforeText::Nothing => text,
            BeforeText::UsernameWithColon => if as_html {
                format!("<b>{}</b>: {}", htmlize::escape_text(username), text)
            } else {
                format!("{}: {}", username, text)
            },
            BeforeText::UsernameWithoutColon => format!(
                "{} {}",
                if as_html { htmlize::escape_text(username) } else { username.into() },
                text,
            ),
        }
    }

    /// Like [`Self::format_with()`], but without the "username: " before a message,
    /// e.g., for a preview shown right beneath its sender's name.
    pub fn format_under_username(self, username: &str, as_html: bool) -> String {
        match self.before_text {
            BeforeText::UsernameWithColon => self.text,
            _ => self.format_with(username, as_html),
        }
    }
}

/// The preview of a message whose content couldn't be parsed.
pub const UNSUPPORTED_MESSAGE_PREVIEW: &str = "[Unsupported message]";

/// Returns an HTML preview of a reply in a thread, beginning with the given name of its sender.
///
/// The `content` is `None` if the reply couldn't be parsed.
pub fn text_preview_of_thread_reply(
    sender: &UserId,
    sender_name: &str,
    content: Option<&TimelineItemContent>,
) -> String {
    let preview = content.map_or_else(
        || TextPreview::from((String::from(UNSUPPORTED_MESSAGE_PREVIEW), BeforeText::UsernameWithColon)),
        |content| text_preview_of_timeline_item(content, sender, sender_name),
    ).format_with(sender_name, true);
    match utils::replace_linebreaks_separators(&preview, true) {
        Cow::Borrowed(_) => preview,
        Cow::Owned(replaced) => replaced,
    }
}

/// Returns a text preview of the given timeline event as an Html-formatted string.
pub fn text_preview_of_timeline_item(
    content: &TimelineItemContent,
    sender_user_id: &UserId,
    sender_username: &str,
) -> TextPreview {
    match content {
        TimelineItemContent::MsgLike(msg_like_content) => {
            match &msg_like_content.kind {
                MsgLikeKind::Message(msg) => text_preview_of_message(msg.msgtype(), sender_username),
                MsgLikeKind::Sticker(sticker) => TextPreview::from((
                    format!("[Sticker]: <i>{}</i>", utils::escape_text_and_line_breaks(&sticker.content().body)),
                    BeforeText::UsernameWithColon,
                )),
                MsgLikeKind::Poll(poll_state) => text_preview_of_poll(&poll_state.results().question),
                MsgLikeKind::Redacted => {
                    let mut preview = text_preview_of_redacted_message(
                        None,
                        sender_user_id,
                        sender_username,
                    );
                    preview.text = htmlize::escape_text(&preview.text).into();
                    preview
                }
                MsgLikeKind::UnableToDecrypt(em) => text_preview_of_encrypted_message(em),
                MsgLikeKind::LiveLocation(_) => TextPreview::from((
                    String::from("[Live Location]"),
                    BeforeText::UsernameWithColon,
                )),
                MsgLikeKind::Other(oml) => text_preview_of_other_message_like(oml),
            }
        }
        TimelineItemContent::MembershipChange(membership_change) =>
            text_preview_of_room_membership_change(membership_change, sender_user_id, true),
        TimelineItemContent::ProfileChange(profile_change) =>
            text_preview_of_member_profile_change(profile_change, sender_username, true),
        TimelineItemContent::OtherState(other_state) =>
            text_preview_of_other_state(other_state, sender_user_id, |_| None, true),
        TimelineItemContent::FailedToParseMessageLike { event_type, .. } => TextPreview::from((
            format!("[Failed to parse <i>{}</i> message]", htmlize::escape_text(event_type.to_string())),
            BeforeText::UsernameWithColon,
        )),
        TimelineItemContent::FailedToParseState { event_type, .. } => TextPreview::from((
            format!("[Failed to parse <i>{}</i> state]", htmlize::escape_text(event_type.to_string())),
            BeforeText::UsernameWithColon,
        )),
        TimelineItemContent::CallInvite => TextPreview::from((
            String::from("[Call Invitation]"),
            BeforeText::UsernameWithColon,
        )),
        TimelineItemContent::RtcNotification { .. } => TextPreview::from((
            String::from("[RTC Call Notification]"),
            BeforeText::UsernameWithColon,
        )),
    }
}



/// Returns the plaintext `body` of the given timeline event.
pub fn plaintext_body_of_timeline_item(
    event_tl_item: &EventTimelineItem,
) -> String {
    match event_tl_item.content() {
        TimelineItemContent::MsgLike(msg_likecontent) => {
            match &msg_likecontent.kind {
                MsgLikeKind::Message(msg) => {
                    msg.body().into()
                }
                MsgLikeKind::Sticker(sticker) => {
                    sticker.content().body.clone()
                }
                MsgLikeKind::Poll(poll_state) => {
                    let results = poll_state.results();
                    crate::home::poll_editor_modal::poll_fallback_text(
                        &results.question,
                        results.answers.iter().map(|answer| answer.text.as_str()),
                    )
                }
                MsgLikeKind::Redacted => {
                    let sender_username = utils::get_or_fetch_event_sender(event_tl_item, None);
                    text_preview_of_redacted_message(
                        event_tl_item.redacted_by().map(|redactor| (redactor, event_tl_item.redaction_reason())),
                        event_tl_item.sender(),
                        &sender_username,
                    ).format_with(&sender_username, false)
                }
                MsgLikeKind::UnableToDecrypt(em) => {
                    text_preview_of_encrypted_message(em)
                        .format_with(&utils::get_or_fetch_event_sender(event_tl_item, None), false)
                }
                MsgLikeKind::LiveLocation(_) => {
                    String::from("[Live Location]")
                }
                MsgLikeKind::Other(other_msg_like) => {
                    text_preview_of_other_message_like(other_msg_like)
                        .format_with(&utils::get_or_fetch_event_sender(event_tl_item, None), false)}
            }
        }
        TimelineItemContent::MembershipChange(membership_change) => {
            text_preview_of_room_membership_change(membership_change, event_tl_item.sender(), false)
                .format_with(&utils::get_or_fetch_event_sender(event_tl_item, None), false)
        }
        TimelineItemContent::ProfileChange(profile_change) => {
            let sender = utils::get_or_fetch_event_sender(event_tl_item, None);
            text_preview_of_member_profile_change(profile_change, &sender, false)
                .format_with(&sender, false)
        }
        TimelineItemContent::OtherState(other_state) => {
            text_preview_of_other_state(other_state, event_tl_item.sender(), |_| None, false)
                .format_with(&utils::get_or_fetch_event_sender(event_tl_item, None), false)
        }
        TimelineItemContent::FailedToParseMessageLike { event_type, error } => {
            format!("Failed to parse {} message. Error: {}", event_type, error)
        }
        TimelineItemContent::FailedToParseState { event_type, error, state_key } => {
            format!("Failed to parse {} state; key: {}. Error: {}", event_type, state_key, error)
        }
        TimelineItemContent::CallInvite => String::from("[Call Invitation]"),
        TimelineItemContent::RtcNotification { .. } => String::from("[RTC Call Notification]"),
    }
}


/// Returns a text preview of the given message as an Html-formatted string.
pub fn text_preview_of_message(
    msg: &MessageType,
    sender_username: &str,
) -> TextPreview {
    let text = match msg {
        MessageType::Audio(audio) => format!(
            "[Audio]: <i>{}</i>",
            if let Some(formatted_body) = audio.formatted.as_ref() {
                Cow::Borrowed(formatted_body.body.as_str())
            } else {
                utils::escape_text_and_line_breaks(audio.body.as_str())
            }
        ),
        MessageType::Emote(emote) => format!(
            "* {} {}",
            sender_username,
            if let Some(formatted_body) = emote.formatted.as_ref() {
                Cow::Borrowed(formatted_body.body.as_str())
            } else {
                utils::escape_text_and_line_breaks(emote.body.as_str())
            }
        ),
        MessageType::File(file) => format!(
            "[File]: <i>{}</i>",
            if let Some(formatted_body) = file.formatted.as_ref() {
                Cow::Borrowed(formatted_body.body.as_str())
            } else {
                utils::escape_text_and_line_breaks(file.body.as_str())
            }
        ),
        MessageType::Image(image) => format!(
            "[Image]: <i>{}</i>",
            if let Some(formatted_body) = image.formatted.as_ref() {
                Cow::Borrowed(formatted_body.body.as_str())
            } else {
                utils::escape_text_and_line_breaks(image.body.as_str())
            }
        ),
        MessageType::Location(location) => format!(
            "[Location]: <i>{}</i>",
            utils::escape_text_and_line_breaks(&location.body),
        ),
        MessageType::Notice(notice) => format!("<i>{}</i>",
            if let Some(formatted_body) = notice.formatted.as_ref() {
                utils::trim_start_html_whitespace(&formatted_body.body).into()
            } else {
                utils::escape_text_and_line_breaks(notice.body.as_str())
            }
        ),
        MessageType::ServerNotice(notice) => format!(
            "[Server Notice]: <i>{} -- {}</i>",
            notice.server_notice_type.as_str(),
            utils::escape_text_and_line_breaks(&notice.body),
        ),
        MessageType::Text(text) => {
            text.formatted
                .as_ref()
                .and_then(|fb|
                    (fb.format == MessageFormat::Html).then(|| {
                        let filtered_and_trimmed = utils::trim_start_html_whitespace(
                            utils::remove_mx_reply(&fb.body)
                        );
                        utils::linkify(filtered_and_trimmed, true).to_string()
                    })
                )
                .unwrap_or_else(|| match utils::linkify(&text.body, false) {
                    Cow::Borrowed(plaintext) => utils::escape_text_and_line_breaks(plaintext).into_owned(),
                    Cow::Owned(linkified) => linkified.replace('\n', "<br>"),
                })
        }
        MessageType::VerificationRequest(verification) => format!(
            "[Verification Request] <i>to user {}</i>",
            verification.to,
        ),
        MessageType::Video(video) => format!(
            "[Video]: <i>{}</i>",
            if let Some(formatted_body) = video.formatted.as_ref() {
               Cow::Borrowed(formatted_body.body.as_str())
            } else {
                utils::escape_text_and_line_breaks(&video.body)
            }
        ),
        MessageType::_Custom(custom) => format!(
            "[Custom message]: {:?}",
            custom,
        ),
        other => format!(
            "[Unknown message type]: {}",
            utils::escape_text_and_line_breaks(other.body()),
        ),
    };
    TextPreview::from((text, BeforeText::UsernameWithColon))
}

/// Returns an HTML preview of a poll with the given question.
///
/// Only the question is shown, on a single line, as the answers would make the preview too long.
fn text_preview_of_poll(question: &str) -> TextPreview {
    TextPreview::from((
        format!("[Poll]: {}", escape_single_line(question)),
        BeforeText::UsernameWithColon,
    ))
}

/// Returns an HTML preview of a poll that also shows how many people voted, or which answers won once it has ended.
///
/// The given poll must come from a timeline, since the SDK doesn't know a poll's votes anywhere else.
pub fn text_preview_of_poll_with_votes(poll: &PollData) -> TextPreview {
    let label = if poll.has_ended { "[Poll ended]" } else { "[Poll]" };
    let mut text = format!("{label}: {}", escape_single_line(&poll.question));
    if let Some(votes) = poll.votes_summary() {
        text.push_str(" · ");
        text.push_str(&escape_single_line(&votes));
    }
    TextPreview::from((text, BeforeText::UsernameWithColon))
}

/// Escapes the given plaintext for use in HTML, and puts it all on a single line.
fn escape_single_line(text: &str) -> String {
    htmlize::escape_text(text.split_whitespace().collect::<Vec<_>>().join(" ")).into_owned()
}

/// Returns a preview of the given raw timeline event.
pub fn text_preview_of_raw_timeline_event(
    raw_event: &Raw<AnySyncTimelineEvent>,
    sender_username: &str,
) -> Option<TextPreview> {
    match raw_event.deserialize().ok()? {
        AnySyncTimelineEvent::MessageLike(
            AnySyncMessageLikeEvent::RoomMessage(
                SyncMessageLikeEvent::Original(ev)
            )
        ) => Some(text_preview_of_message(
            &ev.content.msgtype,
            sender_username,
        )),
        AnySyncTimelineEvent::MessageLike(
            AnySyncMessageLikeEvent::RoomMessage(
                SyncMessageLikeEvent::Redacted(_)
            )
        ) => {
            let sender_user_id = raw_event.get_field::<OwnedUserId>("sender").ok().flatten()?;
            Some(text_preview_of_redacted_message(
                redactor_and_reason(raw_event).as_ref().map(|(redactor, reason)| (&**redactor, reason.as_deref())),
                sender_user_id.as_ref(),
                sender_username,
            ))
        }
        AnySyncTimelineEvent::MessageLike(
            AnySyncMessageLikeEvent::UnstablePollStart(
                SyncMessageLikeEvent::Original(ev)
            )
        ) => Some(text_preview_of_poll(&ev.content.poll_start().question.text)),
        _ => None,
    }
}


/// Returns a plaintext preview of the given redacted message.
///
/// Note: this function accepts the component parts of an [`EventTimelineItem`]
/// instead of an `EventTimelineItem` itself, in order to also accommodate
/// being invoked with the content/details of an [`EmbeddedEvent`].
///
/// The `redactor_and_reason` are who deleted the message and the reason they gave, if known.
///
/// [`EmbeddedEvent`]: matrix_sdk_ui::timeline::EmbeddedEvent
pub fn text_preview_of_redacted_message(
    redactor_and_reason: Option<(&UserId, Option<&str>)>,
    sender_user_id: &UserId,
    original_sender_username: &str,
) -> TextPreview {
    let text = match redactor_and_reason {
        Some((redactor, Some(reason))) => {
            if redactor == sender_user_id {
                format!("{} deleted their own message: \"{}\".", original_sender_username, reason)
            } else {
                format!("{} deleted {}'s message: \"{}\".", redactor, original_sender_username, reason)
            }
        }
        Some((redactor, None)) => {
            if redactor == sender_user_id {
                format!("{} deleted their own message.", original_sender_username)
            } else {
                format!("{} deleted {}'s message.", redactor, original_sender_username)
            }
        }
        None => {
            format!("{}'s message was deleted.", original_sender_username)
        }
    };
    TextPreview::from((text, BeforeText::Nothing))
}

/// Returns who deleted the given redacted message and the reason they gave, if its JSON says.
fn redactor_and_reason(redacted_msg: &Raw<AnySyncTimelineEvent>) -> Option<(OwnedUserId, Option<String>)> {
    let Ok(AnySyncTimelineEvent::MessageLike(
        AnySyncMessageLikeEvent::RoomMessage(SyncMessageLikeEvent::Redacted(redaction))
    )) = redacted_msg.deserialize() else {
        return None;
    };
    let redacted_because = redaction.unsigned.redacted_because.deserialize().ok()?;
    let reason = match &redacted_because {
        AnyRedactionEvent::RoomRedaction(e) => e.content.reason.clone(),
        _ => None,
    };
    Some((redacted_because.sender().to_owned(), reason))
}


/// Returns a plaintext preview of the given encrypted message that could not be decrypted.
///
/// This is used for "Unable to decrypt" messages, which may have a known cause
/// for why they could not be decrypted.
pub fn text_preview_of_encrypted_message(
    encrypted_message: &EncryptedMessage,
) -> TextPreview {
    let cause_str = match encrypted_message {
        EncryptedMessage::MegolmV1AesSha2 { cause, .. } => match cause {
            UtdCause::Unknown => None,
            UtdCause::SentBeforeWeJoined => Some(
                "this message was sent before you joined the room."
            ),
            UtdCause::VerificationViolation => Some(
                "this message was sent by an unverified user."
            ),
            UtdCause::UnsignedDevice => Some(
                "the sending device wasn't signed by its owner."
            ),
            UtdCause::UnknownDevice => Some(
                "the sending device's signature was not found."
            ),
            UtdCause::HistoricalMessageAndBackupIsDisabled => Some(
                "historical messages are not available on this device because server-side key backup was disabled."
            ),
            UtdCause::WithheldForUnverifiedOrInsecureDevice => Some(
                "your device doesn't meet the sender's security requirements."
            ),
            UtdCause::WithheldBySender => Some(
                "the sender withheld this message from you."
            ),
            UtdCause::HistoricalMessageAndDeviceIsUnverified => Some(
                "historical messages are not available; you must verify this device."
            ),
            UtdCause::Malformed => Some(
                "this message is malformed."
            ),
        }
        _ => None,
    };
    let text = if let Some(cause) = cause_str {
        format!("Unable to decrypt: {cause}")
    } else {
        String::from("Unable to decrypt this message.")
    };
    TextPreview::from((text, BeforeText::UsernameWithColon))
}

/// Returns a plaintext preview of the given other message-like event.
pub fn text_preview_of_other_message_like(
    other_msg_like: &OtherMessageLike,
) -> TextPreview {
    TextPreview::from((
        format!("[Other message type: {}]", other_msg_like.event_type()),
        BeforeText::UsernameWithColon,
    ))
}

/// Returns a text preview of the given other state event as a plaintext or HTML-formatted string.
///
/// `name_of` returns the display name of a user that the event is about, if known,
/// e.g., someone whose power level it changed.
pub fn text_preview_of_other_state(
    other_state: &timeline::OtherState,
    sender: &UserId,
    name_of: impl FnMut(&UserId) -> Option<String>,
    format_as_html: bool,
) -> TextPreview {
    let text = match other_state.content() {
        AnyOtherStateEventContentChange::RoomAvatar(StateEventContentChange::Original { content, prev_content }) => {
            let had_avatar = prev_content.as_ref().is_some_and(|prev| prev.url.is_some());
            String::from(match (had_avatar, content.url.is_some()) {
                (_, false) => "removed this room's avatar.",
                (false, true) => "set this room's avatar.",
                (true, true) => "changed this room's avatar.",
            })
        }
        AnyOtherStateEventContentChange::RoomAvatar(StateEventContentChange::Redacted(_)) => {
            String::from("changed this room's avatar.")
        }
        AnyOtherStateEventContentChange::RoomCanonicalAlias(StateEventContentChange::Original { content, prev_content }) => {
            text_of_addresses_change(content, prev_content.as_ref(), format_as_html)
        }
        AnyOtherStateEventContentChange::RoomCanonicalAlias(StateEventContentChange::Redacted(_)) => {
            String::from("changed the addresses of this room.")
        }
        AnyOtherStateEventContentChange::RoomCreate(StateEventContentChange::Original { content, .. }) => {
            format!("created this room (v{}).", content.room_version.as_str())
        }
        // Older room versions don't keep the room version through a redaction.
        AnyOtherStateEventContentChange::RoomCreate(StateEventContentChange::Redacted(_)) => {
            String::from("created this room.")
        }
        AnyOtherStateEventContentChange::RoomEncryption(_) => {
            String::from("enabled encryption in this room.")
        }
        AnyOtherStateEventContentChange::RoomGuestAccess(StateEventContentChange::Original { content, .. }) => {
            match &content.guest_access {
                GuestAccess::CanJoin => String::from("allowed guests to join this room."),
                GuestAccess::Forbidden => String::from("prevented guests from joining this room."),
                custom => format!("set custom guest access rules for this room: {}.", escaped(custom.as_str(), format_as_html)),
            }
        }
        AnyOtherStateEventContentChange::RoomGuestAccess(StateEventContentChange::Redacted(_)) => {
            String::from("changed this room's guest access.")
        }
        AnyOtherStateEventContentChange::RoomHistoryVisibility(change) => {
            // A redaction keeps the history visibility.
            let history_visibility = match change {
                StateEventContentChange::Original { content, .. } => &content.history_visibility,
                StateEventContentChange::Redacted(content) => &content.history_visibility,
            };
            format!("set this room's history to be visible to {}.",
                match history_visibility {
                    HistoryVisibility::Invited => Cow::Borrowed("invited users, since they were invited"),
                    HistoryVisibility::Joined => Cow::Borrowed("joined users, since they joined"),
                    HistoryVisibility::Shared => Cow::Borrowed("joined users, for all of time"),
                    HistoryVisibility::WorldReadable => Cow::Borrowed("anyone for all time"),
                    custom => escaped(custom.as_str(), format_as_html),
                },
            )
        }
        AnyOtherStateEventContentChange::RoomJoinRules(change) => {
            // A redaction keeps the join rule.
            let join_rule = match change {
                StateEventContentChange::Original { content, .. } => &content.join_rule,
                StateEventContentChange::Redacted(content) => &content.join_rule,
            };
            match join_rule {
                JoinRule::Public => String::from("set this room to be joinable by anyone."),
                JoinRule::Knock => String::from("set this room to be joinable by invite only or by request."),
                JoinRule::Private => String::from("set this room to be private."),
                JoinRule::Restricted(_) => String::from("set this room to be joinable by invite only or with restrictions."),
                JoinRule::KnockRestricted(_) => String::from("set this room to be joinable by invite only or requestable with restrictions."),
                JoinRule::Invite  => String::from("set this room to be joinable by invite only."),
                custom => format!("set custom join rules for this room: {}.", escaped(custom.as_str(), format_as_html)),
            }
        }
        AnyOtherStateEventContentChange::RoomPinnedEvents(StateEventContentChange::Original { content, prev_content }) => {
            let messages = |n: usize| if n == 1 { "message" } else { "messages" };
            let now_pinned = || -> Cow<'static, str> {
                match content.pinned.len() {
                    1 => "1 is now pinned".into(),
                    n => format!("{n} are now pinned").into(),
                }
            };
            match prev_content.as_ref().map(|prev| prev.pinned.as_deref()) {
                // We can't tell what changed if the previously pinned messages are unknown.
                Some(None) if content.pinned.is_empty() => String::from("unpinned all messages."),
                Some(None) => format!("changed the pinned messages, {}.", now_pinned()),
                // Without any previously pinned messages, all of them were just pinned.
                prev => {
                    let prev = prev.flatten().unwrap_or_default();
                    let pinned = content.pinned.iter().filter(|id| !prev.contains(id)).count();
                    let unpinned = prev.iter().filter(|id| !content.pinned.contains(id)).count();
                    match (pinned, unpinned) {
                        (0, 0) if prev == content.pinned.as_slice() => String::from("made no changes to the pinned messages."),
                        (0, 0) => String::from("reordered the pinned messages."),
                        (0, 1) if content.pinned.is_empty() => String::from("unpinned the last pinned message."),
                        (0, u) if content.pinned.is_empty() => format!("unpinned all {u} messages."),
                        // When nothing was pinned before, the new total would just repeat `p`.
                        (p, 0) if prev.is_empty() => format!("pinned {p} {}.", messages(p)),
                        (p, 0) => format!("pinned {p} {}, {}.", messages(p), now_pinned()),
                        (0, u) => format!("unpinned {u} {}, {}.", messages(u), now_pinned()),
                        (p, u) => format!("pinned {p} {} and unpinned {u} {}, {}.", messages(p), messages(u), now_pinned()),
                    }
                }
            }
        }
        AnyOtherStateEventContentChange::RoomPinnedEvents(StateEventContentChange::Redacted(_)) => {
            String::from("changed the pinned messages.")
        }
        // An empty name removes it.
        AnyOtherStateEventContentChange::RoomName(StateEventContentChange::Original { content, .. })
            if content.name.trim().is_empty() => String::from("removed this room's name."),
        AnyOtherStateEventContentChange::RoomName(StateEventContentChange::Original { content, prev_content }) => {
            let had_name = prev_content.as_ref().and_then(|prev| prev.name.as_deref()).is_some_and(|name| !name.trim().is_empty());
            format!("{} this room's name to \"{}\".",
                if had_name { "changed" } else { "set" },
                escaped(&content.name, format_as_html),
            )
        }
        AnyOtherStateEventContentChange::RoomName(StateEventContentChange::Redacted(_)) => {
            String::from("changed this room's name.")
        }
        AnyOtherStateEventContentChange::RoomPowerLevels(StateEventContentChange::Original { content, prev_content: Some(prev) }) => {
            text_of_power_levels_change(content, prev, sender, name_of, format_as_html)
        }
        // Without the earlier levels, e.g., for a new room, we can't tell what changed.
        AnyOtherStateEventContentChange::RoomPowerLevels(StateEventContentChange::Original { prev_content: None, .. }) => {
            String::from("set the power levels for this room.")
        }
        AnyOtherStateEventContentChange::RoomPowerLevels(StateEventContentChange::Redacted(_)) => {
            String::from("changed the power levels for this room.")
        }
        AnyOtherStateEventContentChange::RoomServerAcl(_) => {
            String::from("set the server access control list for this room.")
        }
        AnyOtherStateEventContentChange::RoomThirdPartyInvite(StateEventContentChange::Original { content, prev_content }) => {
            if is_email_invite_revocation(content) {
                // The invitation it revokes usually says who it was for.
                match prev_content.as_ref().map(|prev| prev.display_name.trim()).filter(|name| !name.is_empty()) {
                    Some(invitee) => format!("revoked {}'s invitation to this room.", escaped(invitee, format_as_html)),
                    None => String::from("revoked an email invitation."),
                }
            } else if content.display_name.trim().is_empty() {
                String::from("invited someone to this room by email.")
            } else {
                format!("invited {} to this room.", escaped(&content.display_name, format_as_html))
            }
        }
        AnyOtherStateEventContentChange::RoomThirdPartyInvite(StateEventContentChange::Redacted(_)) => {
            String::from("updated an email invitation.")
        }
        AnyOtherStateEventContentChange::RoomTombstone(StateEventContentChange::Original { .. }) => {
            String::from("closed this room and upgraded it to a new one.")
        }
        AnyOtherStateEventContentChange::RoomTombstone(StateEventContentChange::Redacted(_)) => {
            String::from("closed this room.")
        }
        // An empty topic removes it.
        AnyOtherStateEventContentChange::RoomTopic(StateEventContentChange::Original { content, .. })
            if content.topic.trim().is_empty() => String::from("removed this room's topic."),
        AnyOtherStateEventContentChange::RoomTopic(StateEventContentChange::Original { content, prev_content }) => {
            let had_topic = prev_content.as_ref().and_then(|prev| prev.topic.as_deref()).is_some_and(|topic| !topic.trim().is_empty());
            format!("{} this room's topic to \"{}\".",
                if had_topic { "changed" } else { "set" },
                escaped(&content.topic, format_as_html),
            )
        }
        AnyOtherStateEventContentChange::RoomTopic(StateEventContentChange::Redacted(_)) => {
            String::from("changed this room's topic.")
        }
        AnyOtherStateEventContentChange::SpaceParent(_) => {
            let state_key  = if format_as_html {
                htmlize::escape_text(other_state.state_key())
            } else {
                Cow::Borrowed(other_state.state_key())
            };
            format!("set this room's parent space to \"{state_key}\".")
        }
        AnyOtherStateEventContentChange::SpaceChild(_) => {
            let state_key  = if format_as_html {
                htmlize::escape_text(other_state.state_key())
            } else {
                Cow::Borrowed(other_state.state_key())
            };
            format!("added a new child to this space: \"{state_key}\".")
        }
        other => {
            let event_type = other.event_type().to_string();
            format!("changed this room's {} state.",
                if format_as_html { htmlize::escape_text(event_type) } else { event_type.into() },
            )
        }
    };
    TextPreview::from((text, BeforeText::UsernameWithoutColon))
}

/// Returns what a change to the room's main and alt addresses did, e.g.,
/// "changed the main address of this room to #a:b.c and added the alt address #d:b.c."
///
/// `prev` is `None` if we don't know the room's earlier addresses, e.g., because it had none.
fn text_of_addresses_change(
    content: &RoomCanonicalAliasEventContent,
    prev: Option<&RoomCanonicalAliasEventContent>,
    format_as_html: bool,
) -> String {
    let addresses = |n: usize| if n == 1 { "address" } else { "addresses" };
    let esc = |alias: &RoomAliasId| escaped(alias.as_str(), format_as_html).into_owned();
    let list = |aliases: &[&RoomAliasId]| utils::join_with_and(&aliases.iter().map(|alias| esc(alias)).collect::<Vec<_>>());
    let main = content.alias.as_deref();
    // The main address can also be one of the alt addresses.
    let alts = without_duplicates(&content.alt_aliases);

    // Without the earlier addresses, we can only say what the addresses are now.
    let Some(prev) = prev else {
        return match (main, alts.as_slice()) {
            (None, []) => String::from("removed the addresses of this room."),
            (None, alts) => format!("set the alt {} of this room to {}.", addresses(alts.len()), list(alts)),
            (Some(main), []) => format!("set the main address of this room to {}.", esc(main)),
            (Some(main), alts) => format!(
                "set the main address of this room to {} and its alt {} to {}.",
                esc(main), addresses(alts.len()), list(alts),
            ),
        };
    };

    let prev_main = prev.alias.as_deref();
    let prev_alts = without_duplicates(&prev.alt_aliases);
    let added: Vec<_> = alts.iter().copied().filter(|alias| !prev_alts.contains(alias)).collect();
    let removed: Vec<_> = prev_alts.iter().copied().filter(|alias| !alts.contains(alias)).collect();

    let mut changes = Vec::new();
    let mut removals = Vec::new();
    match (prev_main, main) {
        _ if prev_main == main => {}
        (None, Some(main)) => changes.push(format!("set the main address of this room to {}", esc(main))),
        (Some(_), Some(main)) => changes.push(format!("changed the main address of this room to {}", esc(main))),
        (_, None) => removals.push(String::from("the main address of this room")),
    }
    if !removed.is_empty() {
        removals.push(format!("the alt {} {}", addresses(removed.len()), list(&removed)));
    }
    if !removals.is_empty() {
        changes.push(format!("removed {}", utils::join_with_and(&removals)));
    }
    if !added.is_empty() {
        changes.push(format!("added the alt {} {}", addresses(added.len()), list(&added)));
    }

    if !changes.is_empty() {
        format!("{}.", utils::join_with_and(&changes))
    } else if content.alt_aliases == prev.alt_aliases {
        String::from("made no changes to the addresses of this room.")
    } else if alts != prev_alts {
        String::from("reordered the alt addresses of this room.")
    } else {
        // Only a repeat of an alt address was added or removed.
        String::from("changed the alt addresses of this room.")
    }
}

/// Returns the given addresses without any repeats, in their original order.
fn without_duplicates(aliases: &[OwnedRoomAliasId]) -> Vec<&RoomAliasId> {
    let mut unique = Vec::with_capacity(aliases.len());
    for alias in aliases.iter().map(|alias| &**alias) {
        if !unique.contains(&alias) {
            unique.push(alias);
        }
    }
    unique
}

/// How many people or actions a power levels change names before it just counts the rest.
const MAX_NAMED_IN_POWER_LEVELS_CHANGE: usize = 3;

/// A room member's role, going by their power level like the members list does.
#[derive(Clone, Copy, PartialEq, PartialOrd)]
enum Role {
    Member,
    Moderator,
    Admin,
}

impl Role {
    fn of(level: Int) -> Self {
        if level >= int!(100) {
            Self::Admin
        } else if level >= int!(50) {
            Self::Moderator
        } else {
            Self::Member
        }
    }

    /// Returns this role's name, e.g., "a moderator" or "moderators",
    /// plus the given level if it isn't the role's usual one, e.g., "a moderator (75)".
    fn name(self, plural: bool, level: Option<Int>) -> String {
        let (one, many, usual_level) = match self {
            Self::Admin => ("an admin", "admins", int!(100)),
            Self::Moderator => ("a moderator", "moderators", int!(50)),
            Self::Member => ("a regular member", "regular members", int!(0)),
        };
        let name = if plural { many } else { one };
        match level {
            Some(level) if level != usual_level => format!("{name} ({level})"),
            _ => name.to_owned(),
        }
    }
}

/// What a power levels change did to a member.
///
/// Members with the same change get named together, e.g., "made Bob and Carol moderators".
#[derive(PartialEq)]
enum MemberLevelChange {
    Muted,
    Unmuted,
    /// Gave them a higher role, at the given level.
    Promoted(Role, Int),
    /// Took away their role, so they're a regular member now.
    RoleRemoved(Role),
    /// Gave them a lower role than the one they had, at the given level.
    Demoted(Role, Role, Int),
    /// Changed their level without changing their role.
    LevelChanged(Int, Int),
}

impl MemberLevelChange {
    /// Returns what changing a member's level `from` one `to` another did,
    /// given whether they were (or are now) too low to send messages.
    fn new(from: Int, to: Int, was_muted: bool, is_muted: bool) -> Self {
        let (old_role, new_role) = (Role::of(from), Role::of(to));
        if is_muted && !was_muted {
            Self::Muted
        } else if new_role > old_role {
            Self::Promoted(new_role, to)
        } else if was_muted && !is_muted {
            Self::Unmuted
        } else if new_role == old_role {
            Self::LevelChanged(from, to)
        } else if new_role == Role::Member {
            Self::RoleRemoved(old_role)
        } else {
            Self::Demoted(old_role, new_role, to)
        }
    }
}

/// Returns what a change to the room's power levels did, e.g., "made Bob a moderator and muted Carol."
///
/// `name_of` returns the display name of a member whose level changed, if known.
fn text_of_power_levels_change(
    content: &RoomPowerLevelsEventContent,
    prev: &PossiblyRedactedRoomPowerLevelsEventContent,
    sender: &UserId,
    mut name_of: impl FnMut(&UserId) -> Option<String>,
    format_as_html: bool,
) -> String {
    // Members can only be muted in a room where regular members can send messages.
    let mute_level = |events: &BTreeMap<TimelineEventType, Int>, events_default: Int, users_default: Int| {
        let send_level = level_to_send_messages(events, events_default);
        (users_default >= send_level).then_some(send_level)
    };
    let mute_level_before = mute_level(&prev.events, prev.events_default, prev.users_default);
    let mute_level_now = mute_level(&content.events, content.events_default, content.users_default);

    let mut member_changes: Vec<(MemberLevelChange, Vec<&UserId>)> = Vec::new();
    let user_ids: BTreeSet<&UserId> = prev.users.keys().chain(content.users.keys()).map(|id| &**id).collect();
    for user_id in user_ids {
        let from = prev.users.get(user_id).copied().unwrap_or(prev.users_default);
        let to = content.users.get(user_id).copied().unwrap_or(content.users_default);
        // Members who stay at the default level are covered by the change to that default.
        if from == to || (from == prev.users_default && to == content.users_default) {
            continue;
        }
        let change = MemberLevelChange::new(
            from,
            to,
            mute_level_before.is_some_and(|level| from < level),
            mute_level_now.is_some_and(|level| to < level),
        );
        match member_changes.iter_mut().find(|(c, _)| *c == change) {
            Some((_, user_ids)) => user_ids.push(user_id),
            None => member_changes.push((change, vec![user_id])),
        }
    }

    let mut clauses = Vec::new();
    for (change, user_ids) in &member_changes {
        let mut names: Vec<String> = user_ids.iter().take(MAX_NAMED_IN_POWER_LEVELS_CHANGE).map(|&user_id| {
            if user_id == sender {
                return String::from("themselves");
            }
            let name = name_of(user_id).filter(|name| !name.trim().is_empty());
            escaped(name.as_deref().unwrap_or(user_id.as_str()), format_as_html).into_owned()
        }).collect();
        match user_ids.len().saturating_sub(MAX_NAMED_IN_POWER_LEVELS_CHANGE) {
            0 => {}
            1 => names.push(String::from("1 other")),
            n => names.push(format!("{n} others")),
        }
        let names = utils::join_with_and(&names);
        let plural = user_ids.len() > 1;
        clauses.push(match *change {
            MemberLevelChange::Muted => format!("muted {names}"),
            MemberLevelChange::Unmuted => format!("unmuted {names}"),
            MemberLevelChange::Promoted(role, level) => format!("made {names} {}", role.name(plural, Some(level))),
            MemberLevelChange::RoleRemoved(role) => format!("removed {names} as {}", role.name(plural, None)),
            MemberLevelChange::Demoted(from, to, level) => format!(
                "changed {names} from {} to {}",
                from.name(plural, None), to.name(plural, Some(level)),
            ),
            MemberLevelChange::LevelChanged(from, to) if user_ids.as_slice() == [sender] => {
                format!("changed their own power level from {from} to {to}")
            }
            MemberLevelChange::LevelChanged(from, to) => format!(
                "changed the power level{} of {names} from {from} to {to}",
                if plural { "s" } else { "" },
            ),
        });
    }

    if prev.users_default != content.users_default {
        clauses.push(format!("changed the default power level from {} to {}", prev.users_default, content.users_default));
    }

    // Each action whose level changed, with its level before and after.
    let mut actions: Vec<(Cow<'static, str>, Int, Int)> = Vec::new();
    let mut add_action = |action: Cow<'static, str>, from: Int, to: Int| {
        if from != to && !actions.iter().any(|(a, ..)| *a == action) {
            actions.push((action, from, to));
        }
    };
    add_action("ban people".into(), prev.ban, content.ban);
    add_action("kick people".into(), prev.kick, content.kick);
    add_action("invite people".into(), prev.invite, content.invite);
    add_action("remove others' messages".into(), prev.redact, content.redact);
    add_action("mention @room".into(), prev.notifications.room, content.notifications.room);
    add_action("change settings".into(), prev.state_default, content.state_default);
    // The default doesn't apply to messages if both kinds of them have their own level.
    let messages_have_own_levels = [TimelineEventType::RoomMessage, TimelineEventType::RoomEncrypted].iter()
        .all(|event_type| content.events.contains_key(event_type));
    add_action(
        if messages_have_own_levels { "send other events" } else { "send messages" }.into(),
        prev.events_default,
        content.events_default,
    );
    let event_types: BTreeSet<&TimelineEventType> = prev.events.keys().chain(content.events.keys()).collect();
    for event_type in event_types {
        let (action, is_state) = action_of_event_type(event_type, format_as_html);
        let level_in = |events: &BTreeMap<TimelineEventType, Int>, events_default: Int, state_default: Int| {
            events.get(event_type).copied().unwrap_or(if is_state { state_default } else { events_default })
        };
        add_action(
            action,
            level_in(&prev.events, prev.events_default, prev.state_default),
            level_in(&content.events, content.events_default, content.state_default),
        );
    }
    match actions.as_slice() {
        [] => {}
        [(action, from, to)] => clauses.push(format!("changed the power level needed to {action} from {from} to {to}")),
        actions => {
            let actions: Vec<&str> = actions.iter().map(|(action, ..)| action.as_ref()).collect();
            clauses.push(format!(
                "changed the power levels needed to {}",
                utils::human_readable_list(&actions, MAX_NAMED_IN_POWER_LEVELS_CHANGE),
            ));
        }
    }

    if clauses.is_empty() {
        String::from("made no changes to the power levels for this room.")
    } else {
        format!("{}.", utils::join_with_and(&clauses))
    }
}

/// Returns the power level needed to send messages, given the levels for each event type and their default.
///
/// An encrypted room's messages are `m.room.encrypted` events, so this is the lower of the two levels.
fn level_to_send_messages(events: &BTreeMap<TimelineEventType, Int>, events_default: Int) -> Int {
    let level = |event_type| events.get(&event_type).copied().unwrap_or(events_default);
    level(TimelineEventType::RoomMessage).min(level(TimelineEventType::RoomEncrypted))
}

/// Returns what sending the given type of event lets someone do, e.g., "change the topic",
/// and whether it's a type of state event.
fn action_of_event_type(event_type: &TimelineEventType, format_as_html: bool) -> (Cow<'static, str>, bool) {
    let event_type = event_type.to_string();
    let (action, is_state) = match event_type.as_str() {
        "m.room.name" => ("change the room name", true),
        "m.room.topic" => ("change the topic", true),
        "m.room.avatar" => ("change the room avatar", true),
        "m.room.canonical_alias" => ("change the room addresses", true),
        "m.room.history_visibility" => ("change who can read the history", true),
        "m.room.join_rules" => ("change who can join", true),
        "m.room.guest_access" => ("change guest access", true),
        "m.room.power_levels" => ("change the power levels", true),
        "m.room.encryption" => ("enable encryption", true),
        "m.room.tombstone" => ("upgrade the room", true),
        "m.room.server_acl" => ("change the server access control list", true),
        "m.room.pinned_events" => ("pin messages", true),
        "m.room.third_party_invite" => ("invite people by email", true),
        "m.space.child" => ("change the rooms in this space", true),
        "m.space.parent" => ("change the spaces this room is in", true),
        "im.vector.modular.widgets" | "m.widget" => ("change widgets", true),
        "m.room.message" | "m.room.encrypted" => ("send messages", false),
        "m.reaction" => ("send reactions", false),
        "m.sticker" => ("send stickers", false),
        "m.room.redaction" => ("remove messages", false),
        "m.poll.start" | "org.matrix.msc3381.poll.start" => ("start polls", false),
        "m.call.invite" => ("start calls", false),
        // Custom types are rarely given their own level, so this just assumes they're not state events.
        _ => return (format!("send {} events", escaped(&event_type, format_as_html)).into(), false),
    };
    (action.into(), is_state)
}


/// Returns a text preview of the given member profile change
/// as a plaintext or HTML-formatted string.
pub fn text_preview_of_member_profile_change(
    change: &MemberProfileChange,
    username: &str,
    format_as_html: bool,
) -> TextPreview {
    let name_text = if let Some(name_change) = change.displayname_change() {
        // Setting an empty name is the same as removing it.
        let old = name_change.old.as_deref().filter(|name| !name.trim().is_empty());
        let new = name_change.new.as_deref().filter(|name| !name.trim().is_empty());
        // Without a name, they were shown by their user ID, not by the name they have now.
        let old_or_id = escaped(old.unwrap_or(change.user_id().as_str()), format_as_html);
        match (old, new) {
            (None, Some(new)) => format!("{old_or_id} set their display name to \"{}\"", escaped(new, format_as_html)),
            (Some(_), Some(new)) => format!("{old_or_id} changed their display name to \"{}\"", escaped(new, format_as_html)),
            (_, None) => format!("{old_or_id} removed their display name"),
        }
    } else {
        String::new()
    };
    let avatar_text = if let Some(avatar_change) = change.avatar_url_change() {
        let verb = match (&avatar_change.old, &avatar_change.new) {
            (_, None) => "removed",
            (None, Some(_)) => "set",
            (Some(_), Some(_)) => "changed",
        };
        if name_text.is_empty() {
            let un = if format_as_html {
                htmlize::escape_text(username)
            } else {
                username.into()
            };
            format!("{un} {verb} their profile picture")
        } else {
            format!(" and {verb} their profile picture")
        }
    } else {
        String::new()
    };

    if name_text.is_empty() && avatar_text.is_empty() {
        // When a profile change is redacted, both these fields are cleared,
        // so just fall back to a generic message.
        return TextPreview::from((
            String::from("changed their profile."),
            BeforeText::UsernameWithoutColon,
        ));
    }

    TextPreview::from((
        format!("{}{}.", name_text, avatar_text),
        BeforeText::Nothing,
    ))
}


/// HTML-escapes the given text, if `as_html` is true. Otherwise returns it as-is.
fn escaped(text: &str, as_html: bool) -> Cow<'_, str> {
    if as_html { htmlize::escape_text(text) } else { Cow::Borrowed(text) }
}

/// Returns whether the given content is the empty invitation that revokes an earlier email invitation.
pub fn is_email_invite_revocation(content: &RoomThirdPartyInviteEventContent) -> bool {
    content.display_name.is_empty() && content.key_validity_url.is_empty()
}

/// Returns the membership that the given change results in, plus the reason for it the change.
pub fn membership_and_reason(change: &RoomMembershipChange) -> (&MembershipState, Option<&str>) {
    match change.content() {
        StateEventContentChange::Original { content, .. } => (&content.membership, content.reason.as_deref()),
        StateEventContentChange::Redacted(content) => (&content.membership, None),
    }
}

/// Returns the given membership state as a [`Membership`].
pub fn membership_of(state: &MembershipState) -> Membership {
    match state {
        MembershipState::Join => Membership::Join,
        MembershipState::Leave => Membership::Leave,
        MembershipState::Invite => Membership::Invite,
        MembershipState::Ban => Membership::Ban,
        MembershipState::Knock => Membership::Knock,
        _ => Membership::Custom,
    }
}

/// Determines what the given membership change actually resulted in.
///
/// This uses the given `previous` callback to help determine what kind of
/// membership transition actually happened, which is needed in common cases
/// where the SDK doesn't tell us what happened, e.g., because the event
/// arrived redacted or without its previous content.
pub fn membership_transition_of(
    change: &RoomMembershipChange,
    sender: &UserId,
    previous: impl FnOnce() -> Option<Membership>,
) -> MembershipTransition {
    membership_transition_from(change.change(), change.content(), sender == change.user_id(), previous)
}

/// An inner function for [`membership_transition_of()`] that operates on separate parts of a `RoomMembershipChange`.
fn membership_transition_from(
    change: Option<MembershipChange>,
    content: &StateEventContentChange<RoomMemberEventContent>,
    by_self: bool,
    previous: impl FnOnce() -> Option<Membership>,
) -> MembershipTransition {
    use MembershipTransition as MT;
    // `prev_membership` is `None` if the event was redacted, and `Some(None)` if it had no `prev_content`.
    let (now, prev_membership) = match content {
        StateEventContentChange::Original { content, prev_content } => (
            membership_of(&content.membership),
            Some(prev_content.as_ref().map(|prev| membership_of(&prev.membership))),
        ),
        StateEventContentChange::Redacted(content) => (membership_of(&content.membership), None),
    };
    match change {
        Some(MembershipChange::Joined)             => MT::Joined,
        Some(MembershipChange::Left)               => MT::Left,
        Some(MembershipChange::Banned)             => MT::Banned,
        Some(MembershipChange::Unbanned)           => MT::Unbanned,
        Some(MembershipChange::Kicked)             => MT::Kicked,
        Some(MembershipChange::KickedAndBanned)    => MT::KickedAndBanned,
        Some(MembershipChange::Invited)            => MT::Invited,
        Some(MembershipChange::InvitationAccepted) => MT::InvitationAccepted,
        Some(MembershipChange::InvitationRejected) => MT::InvitationRejected,
        Some(MembershipChange::InvitationRevoked)  => MT::InvitationRevoked,
        Some(MembershipChange::Knocked)            => MT::Knocked,
        Some(MembershipChange::KnockAccepted)      => MT::KnockAccepted,
        Some(MembershipChange::KnockRetracted)     => MT::KnockRetracted,
        Some(MembershipChange::KnockDenied)        => MT::KnockDenied,
        // The SDK reads a missing `prev_content` as an earlier "leave", so it sees no change here,
        // but this could actually be a kick, unban, etc.
        Some(MembershipChange::None) if now == Membership::Leave && prev_membership.flatten().is_none() => {
            membership_transition(previous(), now, by_self)
        }
        Some(MembershipChange::None) if now == Membership::Leave && by_self => MT::Left,
        Some(MembershipChange::None)               => MT::Unchanged(now),
        None | Some(MembershipChange::NotImplemented | MembershipChange::Error) => {
            let before = match prev_membership {
                Some(Some(prev)) => Some(prev),
                _ => previous(),
            };
            membership_transition(before, now, by_self)
        }
    }
}

/// Returns a text preview of the given room membership change
/// as a plaintext or HTML-formatted string.
pub fn text_preview_of_room_membership_change(
    change: &RoomMembershipChange,
    sender: &UserId,
    format_as_html: bool,
) -> TextPreview {
    let transition = membership_transition_of(change, sender, || None);
    text_preview_of_membership_transition(change, sender, transition, format_as_html)
}

/// Returns a plaintext or HTML-formatted text preview of what the given membership change did (its `transition`).
pub fn text_preview_of_membership_transition(
    change: &RoomMembershipChange,
    sender: &UserId,
    transition: MembershipTransition,
    format_as_html: bool,
) -> TextPreview {
    use MembershipTransition as MT;
    let dn = change.display_name().filter(|name| !name.trim().is_empty());
    let target = dn.as_deref().unwrap_or_else(|| change.user_id().as_str());
    let target = if format_as_html {
        htmlize::escape_text(target)
    } else {
        target.into()
    };
    let (membership, reason) = membership_and_reason(change);
    let end = match reason.map(|r| r.trim().trim_end_matches('.')).filter(|r| !r.is_empty()) {
        Some(r) if format_as_html => format!(": {}.", htmlize::escape_text(r)),
        Some(r) => format!(": {r}."),
        None => String::from("."),
    };
    let whose = if sender == change.user_id() {
        Cow::Borrowed("their")
    } else {
        Cow::Owned(format!("{target}'s"))
    };
    let text = match transition {
        MT::Joined => String::from("joined this room."),
        MT::Left => format!("left this room{end}"),
        MT::Banned => format!("banned {target} from this room{end}"),
        MT::Unbanned => format!("unbanned {target} from this room{end}"),
        MT::Kicked => format!("kicked {target} from this room{end}"),
        MT::Invited => format!("invited {target} to this room{end}"),
        MT::KickedAndBanned => format!("kicked and banned {target} from this room{end}"),
        MT::InvitationAccepted => String::from("accepted an invitation to this room."),
        MT::InvitationRejected => format!("rejected an invitation to this room{end}"),
        MT::InvitationRevoked => format!("revoked {target}'s invitation to this room{end}"),
        MT::Knocked => format!("requested to join this room{end}"),
        // Accepting a request to join is an invite, and retracting it is a leave, so both can have a reason too.
        MT::KnockAccepted => format!("accepted {target}'s request to join this room{end}"),
        MT::KnockRetracted => format!("retracted their request to join this room{end}"),
        MT::KnockDenied => format!("denied {target}'s request to join this room{end}"),
        MT::Unchanged(Membership::Ban) => format!("updated {target}'s ban{end}"),
        MT::Unchanged(Membership::Invite) => format!("invited {target} to this room again{end}"),
        MT::Unchanged(Membership::Knock) => format!("requested to join this room again{end}"),
        MT::Unchanged(Membership::Join) => String::from("made no changes to their membership."),
        MT::Unchanged(_) => format!("updated {whose} membership{end}"),
        MT::Removed => format!("removed {target}{end}"),
        MT::ProfileChanged => String::from("changed their profile."),
        MT::JoinedOrChangedProfile => String::from("joined this room or changed their profile."),
        MT::Custom => {
            let custom = if format_as_html {
                htmlize::escape_text(membership.as_str())
            } else {
                membership.as_str().into()
            };
            format!("set {whose} membership to \"{custom}\".")
        }
    };
    TextPreview::from((text, BeforeText::UsernameWithoutColon))
}

#[cfg(test)]
mod tests {
    use matrix_sdk::ruma::events::room::member::{MembershipState as St, PossiblyRedactedRoomMemberEventContent, RedactedRoomMemberEventContent};
    use super::*;
    use MembershipTransition as T;

    fn original(now: St, prev: Option<St>) -> StateEventContentChange<RoomMemberEventContent> {
        StateEventContentChange::Original { content: RoomMemberEventContent::new(now), prev_content: prev.map(PossiblyRedactedRoomMemberEventContent::new) }
    }

    fn redacted(now: St) -> StateEventContentChange<RoomMemberEventContent> {
        StateEventContentChange::Redacted(RedactedRoomMemberEventContent::new(now))
    }

    /// Panics if called, for events that shouldn't need an earlier membership to work out what they did.
    fn history_not_needed() -> Option<Membership> {
        panic!("shouldn't need to look back")
    }

    #[test]
    fn the_sdks_reading_wins_when_it_has_one() {
        let kick = original(St::Leave, Some(St::Join));
        assert_eq!(membership_transition_from(Some(MembershipChange::Kicked), &kick, false, history_not_needed), T::Kicked);
    }

    #[test]
    fn a_leave_without_prev_content_goes_by_what_came_before() {
        // ruma reads a missing `prev_content` as an earlier "leave", so it calls this leave no change.
        let none = Some(MembershipChange::None);
        let leave = original(St::Leave, None);
        assert_eq!(membership_transition_from(none, &leave, false, || Some(Membership::Join)), T::Kicked);
        assert_eq!(membership_transition_from(none, &leave, false, || Some(Membership::Ban)), T::Unbanned);
        assert_eq!(membership_transition_from(none, &leave, false, || Some(Membership::Invite)), T::InvitationRevoked);
        assert_eq!(membership_transition_from(none, &leave, false, || None), T::Removed);
        assert_eq!(membership_transition_from(none, &leave, true, || Some(Membership::Invite)), T::InvitationRejected);
        // Same once it's been redacted (the SDK keeps what it read before that).
        assert_eq!(membership_transition_from(none, &redacted(St::Leave), false, || Some(Membership::Knock)), T::KnockDenied);
    }

    #[test]
    fn prev_content_settles_it_without_looking_back() {
        let none = Some(MembershipChange::None);
        assert_eq!(membership_transition_from(none, &original(St::Leave, Some(St::Leave)), true, history_not_needed), T::Left);
        assert_eq!(membership_transition_from(none, &original(St::Leave, Some(St::Leave)), false, history_not_needed), T::Unchanged(Membership::Leave));
        assert_eq!(membership_transition_from(none, &original(St::Ban, Some(St::Ban)), false, history_not_needed), T::Unchanged(Membership::Ban));
        let accepted = original(St::Invite, Some(St::Knock));
        assert_eq!(membership_transition_from(Some(MembershipChange::NotImplemented), &accepted, false, history_not_needed), T::KnockAccepted);
        let invited = original(St::Invite, Some(St::Join));
        assert_eq!(membership_transition_from(Some(MembershipChange::Error), &invited, false, history_not_needed), T::Invited);
    }

    #[test]
    fn events_that_arrived_redacted_go_by_what_came_before() {
        assert_eq!(membership_transition_from(None, &redacted(St::Join), true, || Some(Membership::Join)), T::ProfileChanged);
        assert_eq!(membership_transition_from(None, &redacted(St::Join), true, || None), T::JoinedOrChangedProfile);
        assert_eq!(membership_transition_from(None, &redacted(St::Leave), false, || Some(Membership::Join)), T::Kicked);
    }
}
