//! What notifies the user at all, and with a sound or without one.
//!
//! The account's push rules hold these choices, so its homeserver and all of its devices go by them.

use std::time::Duration;
use futures_util::StreamExt;
use makepad_widgets::{log, warning};
use matrix_sdk::{
    Client, NotificationSettingsError, Room,
    notification_settings::{NotificationSettings, RoomNotificationMode, is_push_rule_for_encrypted_events},
    room::PushContext,
};
use ruma::{
    events::{AnySyncTimelineEvent, GlobalAccountDataEvent, push_rules::PushRulesEventContent},
    push::{
        Action, AnyPushRuleRef, HighlightTweakValue, PredefinedContentRuleId, PredefinedOverrideRuleId, PredefinedRuleId,
        PredefinedUnderrideRuleId, RuleKind, Ruleset, SoundTweakValue, Tweak,
    },
    serde::Raw,
    uint,
};
use super::render::is_dm;

/// Which push rule it is: its kind and its ID.
type PushRuleKey = (RuleKind, String);

/// Where we save the push rules that the unread messages were last checked against.
const CHECKED_PUSH_RULES_KEY: &[u8] = b"rs.robius.robrix.checked_push_rules";
/// How long the push rules have to stay the same before we check the unread messages, since one setting can change several.
const PUSH_RULES_CHECK_DELAY: Duration = Duration::from_secs(1);

/// How something notifies the user.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotificationLevel {
    Off,
    /// With a notification that makes no sound.
    Silent,
    /// With a notification that makes a sound.
    Sound,
}

impl NotificationLevel {
    pub const ALL: [Self; 3] = [Self::Off, Self::Silent, Self::Sound];

    fn from_rule(rule: AnyPushRuleRef<'_>) -> Self {
        if !rule.enabled() || !rule.triggers_notification() {
            Self::Off
        } else if rule.triggers_sound().is_none() {
            Self::Silent
        } else {
            Self::Sound
        }
    }
}

/// What can notify the user, each with a [`NotificationLevel`] of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotifyAbout {
    /// Messages in a room with only one other person in it.
    DirectMessages,
    /// Messages in all other rooms.
    RoomMessages,
    /// Messages that mention the user, which includes replies to them.
    Mentions,
    /// Messages that mention everyone in the room.
    RoomMentions,
    Invites,
    Calls,
    /// Rooms that get replaced by a new one.
    RoomUpgrades,
    /// Messages with one of the user's keywords in them.
    Keywords,
}

impl NotifyAbout {
    pub const ALL: [Self; 8] = [
        Self::DirectMessages, Self::RoomMessages, Self::Mentions, Self::RoomMentions,
        Self::Invites, Self::Calls, Self::RoomUpgrades, Self::Keywords,
    ];

    /// Returns the account's push rules that decide this level, followed by the ones that only go along with those,
    /// since not every homeserver has them and not every app changes them.
    #[allow(deprecated)]
    fn get_rules(self, ruleset: &Ruleset) -> (Vec<PushRuleKey>, Vec<PushRuleKey>) {
        use PredefinedOverrideRuleId as OverrideId;
        use PredefinedRuleId::{Content, Override, Underride};
        use PredefinedUnderrideRuleId as UnderrideId;
        let (deciding, following) = match self {
            Self::DirectMessages => (
                vec![Underride(UnderrideId::RoomOneToOne), Underride(UnderrideId::EncryptedRoomOneToOne)],
                vec![Underride(UnderrideId::PollStartOneToOne), Underride(UnderrideId::PollEndOneToOne)],
            ),
            Self::RoomMessages => (
                vec![Underride(UnderrideId::Message), Underride(UnderrideId::Encrypted)],
                vec![Underride(UnderrideId::PollStart), Underride(UnderrideId::PollEnd)],
            ),
            Self::Mentions => (
                vec![Override(OverrideId::IsUserMention)],
                vec![Override(OverrideId::ContainsDisplayName), Content(PredefinedContentRuleId::ContainsUserName)],
            ),
            Self::RoomMentions => (vec![Override(OverrideId::IsRoomMention)], vec![Override(OverrideId::RoomNotif)]),
            Self::Invites => (vec![Override(OverrideId::InviteForMe)], vec![]),
            Self::Calls => (vec![Underride(UnderrideId::Call)], vec![]),
            Self::RoomUpgrades => (vec![Override(OverrideId::Tombstone)], vec![]),
            // Every content rule that isn't one of the server's defaults is for a keyword.
            Self::Keywords => {
                let keyword_rules = ruleset.content.iter().filter(|rule| !rule.default);
                return (keyword_rules.map(|rule| (RuleKind::Content, rule.rule_id.clone())).collect(), vec![]);
            }
        };
        let find_rules = |rule_ids: Vec<PredefinedRuleId>| rule_ids.iter()
            .filter(|rule_id| ruleset.get(rule_id.kind(), rule_id).is_some())
            .map(|rule_id| (rule_id.kind(), rule_id.as_str().to_owned()))
            .collect();
        (find_rules(deciding), find_rules(following))
    }

    /// Returns the level that the account's push rules give this, or `None` if they differ from each other.
    pub fn get_level(self, ruleset: &Ruleset) -> Option<NotificationLevel> {
        let (deciding, following) = self.get_rules(ruleset);
        let mut levels = if deciding.is_empty() { following } else { deciding }.into_iter()
            .filter_map(|(kind, rule_id)| ruleset.get(kind, rule_id))
            .map(NotificationLevel::from_rule);
        // Nothing notifies the user without a rule for it.
        let level = levels.next().unwrap_or(NotificationLevel::Off);
        levels.all(|other_level| other_level == level).then_some(level)
    }

    /// Makes the account's push rules give this the given level.
    pub(crate) async fn set_level(self, settings: &NotificationSettings, level: NotificationLevel) -> Result<(), NotificationSettingsError> {
        let (deciding, following) = self.get_rules(&settings.ruleset().await);
        if deciding.is_empty() && following.is_empty() && self != Self::Keywords {
            return Err(NotificationSettingsError::RuleNotFound(format!("{self:?}")));
        }
        for (kind, rule_id) in deciding.into_iter().chain(following) {
            self.set_rule_level(settings, kind, &rule_id, level).await?;
        }
        Ok(())
    }

    /// Makes one of this level's push rules give it the given level.
    pub(crate) async fn set_rule_level(
        self,
        settings: &NotificationSettings,
        kind: RuleKind,
        rule_id: &str,
        level: NotificationLevel,
    ) -> Result<(), NotificationSettingsError> {
        // The SDK changes some rules together, so this one may be different than a moment ago.
        let ruleset = settings.ruleset().await;
        let Some(rule) = ruleset.get(kind.clone(), rule_id) else { return Ok(()) };
        if level == NotificationLevel::Off {
            return match self {
                _ if NotificationLevel::from_rule(rule) == level => Ok(()),
                // Other apps only recognize that these are off if their rules are on but do nothing.
                Self::DirectMessages | Self::RoomMessages => settings.set_push_rule_actions(kind, rule_id, Vec::new()).await,
                _ => settings.set_push_rule_enabled(kind, rule_id, false).await,
            };
        }

        let has_sound = level == NotificationLevel::Sound;
        // A highlight is what makes a message count as a mention.
        let has_highlight = rule.triggers_highlight() || matches!(self, Self::Mentions | Self::RoomMentions | Self::Keywords);
        if !rule.triggers_notification() || rule.triggers_sound().is_some() != has_sound || rule.triggers_highlight() != has_highlight {
            let mut actions = vec![Action::Notify];
            if has_sound {
                let sound = if self == Self::Calls { "ring".into() } else { SoundTweakValue::Default };
                actions.push(Action::SetTweak(Tweak::Sound(sound)));
            }
            if has_highlight {
                actions.push(Action::SetTweak(Tweak::Highlight(HighlightTweakValue::Yes)));
            }
            settings.set_push_rule_actions(kind.clone(), rule_id, actions).await?;
        }
        if !rule.enabled() {
            settings.set_push_rule_enabled(kind, rule_id, true).await?;
        }
        Ok(())
    }
}

/// Returns whether messages from bots notify the user the way that everyone else's do.
pub(crate) fn are_bot_messages_on(ruleset: &Ruleset) -> bool {
    // This rule comes before the ones for messages, and is there to keep bots from notifying.
    ruleset.get(RuleKind::Override, PredefinedOverrideRuleId::SuppressNotices)
        .is_none_or(|rule| !rule.enabled() || rule.triggers_notification())
}

/// Makes messages from bots notify the user the way that everyone else's do, or not at all.
pub(crate) async fn set_bot_messages_on(settings: &NotificationSettings, are_on: bool) -> Result<(), NotificationSettingsError> {
    let (kind, rule_id) = (RuleKind::Override, PredefinedOverrideRuleId::SuppressNotices);
    let ruleset = settings.ruleset().await;
    // Another app may have made this rule notify the user instead.
    if !are_on && ruleset.get(kind.clone(), &rule_id).is_some_and(AnyPushRuleRef::triggers_notification) {
        settings.set_push_rule_actions(kind.clone(), &rule_id, Vec::new()).await?;
    }
    settings.set_push_rule_enabled(kind, &rule_id, !are_on).await
}

/// Returns whether these push rules only work for encrypted messages if the homeserver pushes every one of them,
/// so that this device can check them.
///
/// The homeserver can't read them, so it can't tell which ones mention the user, have a keyword in them, or are calls.
/// Wherever messages don't notify the user otherwise, it pushes none of them.
pub(crate) fn needs_every_encrypted_message(ruleset: &Ruleset) -> bool {
    let depends_on_content = [NotifyAbout::Mentions, NotifyAbout::RoomMentions, NotifyAbout::Calls, NotifyAbout::Keywords].into_iter()
        .any(|about| about.get_level(ruleset) != Some(NotificationLevel::Off));
    let are_messages_off = [PredefinedUnderrideRuleId::EncryptedRoomOneToOne, PredefinedUnderrideRuleId::Encrypted].into_iter()
        .filter_map(|rule_id| ruleset.get(RuleKind::Underride, rule_id))
        .any(|rule| NotificationLevel::from_rule(rule) == NotificationLevel::Off);
    // A room that's set to only mentions and keywords has a rule of its own, which does nothing.
    let has_room_with_only_mentions = ruleset.room.iter().any(|rule| rule.enabled && !rule.actions.iter().any(Action::should_notify));
    // Some homeservers do this by themselves, as MSC4028 proposes.
    let is_done_by_homeserver = ruleset.override_.iter().any(|rule| rule.default && rule.enabled && is_push_rule_for_encrypted_events(rule));
    depends_on_content && (are_messages_off || has_room_with_only_mentions) && !is_done_by_homeserver
}

/// Returns whether room upgrades don't notify the user in any room, not even in one where every message does,
/// since that room's own push rule applies to everything that happens in it.
pub(crate) async fn are_room_upgrades_off(client: &Client) -> bool {
    client.account().push_rules().await
        .is_ok_and(|ruleset| NotifyAbout::RoomUpgrades.get_level(&ruleset) == Some(NotificationLevel::Off))
}

/// Returns whether a new `event` in `room` makes a sound, given the `actions` that the account's push rules have for it.
pub(crate) async fn makes_sound(room: &Room, event: &AnySyncTimelineEvent, raw_event: &Raw<AnySyncTimelineEvent>, actions: &[Action]) -> bool {
    let has_sound = |actions: &[Action]| actions.iter().any(|action| action.sound().is_some());
    // Room upgrades, the only state events that notify, have the same level in every room.
    if matches!(event, AnySyncTimelineEvent::State(_)) { return has_sound(actions) }
    // The user picked this room to hear about every message, so none of them are silent, whichever app they picked it in.
    if room.user_defined_notification_mode().await == Some(RoomNotificationMode::AllMessages) { return true }
    // To push rules, only a room with exactly two members is a DM, but there can be bots in one too, for example.
    if is_dm(room).await
        && let Ok(Some(mut context)) = room.push_condition_room_ctx().await
        && context.member_count != uint!(2)
        && let Ok(ruleset) = room.client().account().push_rules().await
    {
        context.member_count = uint!(2);
        return has_sound(&PushContext::new(context, ruleset).for_event(raw_event).await);
    }
    has_sound(actions)
}

/// Checks which unread messages still notify the user each time their push rules changed, also while Robrix was closed.
///
/// Otherwise, the app badge would keep counting rooms that don't notify the user anymore, and nothing in Robrix shows
/// which ones those are.
pub(super) async fn recheck_unread_messages_on_changes(client: Client) {
    let observer = client.observe_events::<GlobalAccountDataEvent<PushRulesEventContent>, ()>();
    let mut changes = observer.subscribe();
    loop {
        if let Err(e) = recheck_unread_messages(&client).await {
            // The next change or the next start tries this again.
            warning!("Couldn't check which unread messages still notify the user: {e}");
        }
        if changes.next().await.is_none() { return }
        while let Ok(Some(_)) = tokio::time::timeout(PUSH_RULES_CHECK_DELAY, changes.next()).await {}
    }
}

/// Checks which unread messages still notify the user, unless that was already done for their current push rules.
async fn recheck_unread_messages(client: &Client) -> matrix_sdk::Result<()> {
    let Some(event_cache) = client.event_cache() else { return Ok(()) };
    let push_rules = serde_json::to_vec(&client.account().push_rules().await?)?;
    if client.state_store().get_custom_value(CHECKED_PUSH_RULES_KEY).await?.is_some_and(|checked| checked == push_rules) {
        return Ok(());
    }
    event_cache.recheck_notifying_messages().await?;
    client.state_store().set_custom_value_no_read(CHECKED_PUSH_RULES_KEY, push_rules).await?;
    log!("Checked which unread messages still notify the user, since their push rules changed.");
    Ok(())
}
