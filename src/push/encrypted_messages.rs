//! The account's push rule that has its homeserver push every encrypted message.
//!
//! The homeserver can't read those, so it can't tell which ones mention the user, for example. In a room where only
//! mentions notify the user, it then pushes nothing, so they'd only notify the user while Robrix is running.
//! With this rule, it pushes every encrypted message, except in muted rooms, and each device that gets one decrypts it
//! and goes by the account's other push rules. MSC4028 proposes that homeservers do this for everyone.
//!
//! The account's other apps get these pushes too, so the rule is only there while the other push rules call for it
//! and the homeserver pushes to a device with Robrix.

use makepad_widgets::{Cx, error, log, warning};
use matrix_sdk::{Client, notification_settings::{IsEncrypted, IsOneToOne, NotificationSettings, RoomNotificationMode}};
use ruma::{
    api::client::push::{PusherIds, delete_pushrule, set_pushrule},
    push::{Action, EventMatchConditionData, NewConditionalPushRule, NewPushRule, PushCondition, RuleKind, Ruleset},
};
use tokio::{
    sync::{broadcast::error::RecvError, mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel}},
    task::JoinHandle,
    time::timeout,
};
use crate::{
    notifications::needs_every_encrypted_message,
    shared::popup_list::{PopupKind, enqueue_popup_notification},
};
use super::{
    PushAction,
    pusher::{HOMESERVER_TIMEOUT, PUSHER_APP_NAME, PusherError, homeserver_unreachable, to_pusher_error},
};

const RULE_ID: &str = "rs.robius.robrix.encrypted_messages";

/// The request for the account's pushers, with only what we need of each one.
///
/// Ruma has it too, but can't parse the pushers that Synapse sets up by itself to email its users, which have no language.
mod get_pushers {
    use ruma::{
        api::{
            EmptyBody, IncomingResponse, Metadata, OutgoingRequest, auth_scheme::AccessToken,
            error::{DeserializationError, Error, IntoHttpError}, path_builder::PathBuilder,
        },
        exports::http,
        metadata,
    };
    use serde::Deserialize;

    metadata! {
        method: GET,
        rate_limited: false,
        authentication: AccessToken,
        history: {
            1.0 => "/_matrix/client/r0/pushers",
            1.1 => "/_matrix/client/v3/pushers",
        }
    }

    #[derive(Clone, Debug)]
    pub struct Request;

    #[derive(Debug, Deserialize)]
    pub struct Response {
        pub pushers: Vec<Pusher>,
    }

    #[derive(Debug, Deserialize)]
    pub struct Pusher {
        pub pushkey: String,
        pub app_id: String,
        pub app_display_name: String,
        pub kind: String,
    }

    impl Pusher {
        /// Returns whether it emails the user about the messages they missed.
        pub fn is_for_emails(&self) -> bool {
            self.kind == "email"
        }
    }

    impl OutgoingRequest for Request {
        type Body = EmptyBody;
        type EndpointError = Error;
        type IncomingResponse = Response;

        fn try_into_http_request_inner(
            self,
            base_url: &str,
            path_builder_input: <Self::PathBuilder as PathBuilder>::Input<'_>,
        ) -> Result<http::Request<EmptyBody>, IntoHttpError> {
            let url = Self::make_endpoint_url(path_builder_input, base_url, &[], "")?;
            Ok(http::Request::builder().method(Self::METHOD).uri(url).body(EmptyBody)?)
        }
    }

    impl IncomingResponse for Response {
        type EndpointError = Error;

        fn try_from_http_response_inner(response: http::Response<&[u8]>) -> Result<Self, DeserializationError> {
            Ok(serde_json::from_slice(response.body())?)
        }
    }
}

/// Adds and removes the rule as the account needs it, for as long as this isn't dropped.
pub(super) struct EncryptedMessagesRule {
    requests: UnboundedSender<RuleRequest>,
    task: JoinHandle<()>,
}

/// Why the rule may have to change, other than for the account's other push rules.
enum RuleRequest {
    PusherSet,
    PusherDeleted,
    SettingsShown,
    TurnOffEmails,
}

impl EncryptedMessagesRule {
    pub fn keep_updated(client: Client) -> Self {
        let (requests, receiver) = unbounded_channel();
        Self { requests, task: tokio::spawn(update_rule_when_needed(client, receiver)) }
    }

    /// Checks whether the account needs the rule now that the homeserver pushes to this device.
    pub fn on_pusher_set(&self) {
        let _ = self.requests.send(RuleRequest::PusherSet);
    }

    /// Checks whether the account still needs the rule now that the homeserver doesn't push to this device anymore.
    pub fn on_pusher_deleted(&self) {
        let _ = self.requests.send(RuleRequest::PusherDeleted);
    }

    /// Checks whether the homeserver emails the user, now that they're looking at the settings that say so.
    pub fn on_settings_shown(&self) {
        let _ = self.requests.send(RuleRequest::SettingsShown);
    }

    /// Has the homeserver stop emailing the user about the messages they missed, so that the account can have the rule.
    pub fn turn_off_emails(&self) {
        let _ = self.requests.send(RuleRequest::TurnOffEmails);
    }
}

impl Drop for EncryptedMessagesRule {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Updates the rule whenever the account's other push rules or its pushers change whether it's needed.
async fn update_rule_when_needed(client: Client, mut requests: UnboundedReceiver<RuleRequest>) {
    let settings = client.notification_settings().await;
    let mut rules_changes = settings.subscribe_to_changes();
    let mut was_needed = None;
    let mut was_there = false;
    let mut is_blocked_by_emails = false;
    let mut last_posted = None;
    loop {
        let push_rules = settings.ruleset().await;
        let is_needed = needs_every_encrypted_message(&push_rules);
        let is_there = push_rules.override_.contains(RULE_ID);
        // Another version of Robrix on this account may need the rule when we don't. We only remove it once then,
        // or the two would keep undoing what the other one did.
        if was_needed != Some(is_needed) || (is_needed && was_there && !is_there) {
            was_needed = match update_rule(&client, &push_rules).await {
                Ok(is_blocked) => {
                    is_blocked_by_emails = is_blocked;
                    Some(is_needed)
                }
                // The next change tries this again.
                Err(e) => {
                    warning!("Couldn't update the push rule for encrypted messages: {e}");
                    None
                }
            };
        }
        was_there = is_there;

        let are_mentions_blocked = is_blocked_by_emails && has_encrypted_room_with_only_mentions(&client, &settings).await;
        if last_posted != Some(are_mentions_blocked) {
            last_posted = Some(are_mentions_blocked);
            Cx::post_action(PushAction::EncryptedMentionsBlocked(are_mentions_blocked));
        }

        tokio::select! {
            change = rules_changes.recv() => if matches!(change, Err(RecvError::Closed)) { return },
            Some(request) = requests.recv() => match request {
                RuleRequest::PusherSet => if !is_there { was_needed = None },
                RuleRequest::PusherDeleted => was_needed = None,
                // The user may have turned the emails on or off in another app.
                RuleRequest::SettingsShown => if is_needed { was_needed = None },
                RuleRequest::TurnOffEmails => {
                    match turn_off_emails(&client).await {
                        Ok(()) => {
                            enqueue_popup_notification("Turned off email notifications.", PopupKind::Success, Some(3.0));
                            is_blocked_by_emails = false;
                            was_needed = None;
                        }
                        Err(PusherError::Failed { message, .. } | PusherError::Unavailable(message)) => {
                            error!("Couldn't turn off the account's email notifications: {message}");
                            enqueue_popup_notification(format!("Failed to turn off email notifications: {message}."), PopupKind::Error, Some(5.0));
                        }
                    }
                    // The settings show that we're busy until they hear from us.
                    last_posted = None;
                }
            },
        }
    }
}

/// Removes the rule if the homeserver doesn't push to any device with Robrix anymore, now that this one is logging out.
pub(super) async fn update_rule_before_logout(client: &Client) -> matrix_sdk::Result<()> {
    let push_rules = client.account().push_rules().await?;
    update_rule(client, &push_rules).await?;
    Ok(())
}

/// Adds or removes the rule if the account's `push_rules` and its pushers call for that.
///
/// Returns whether the account needs the rule, but can't have it since its homeserver also emails the user about the
/// messages they missed, which would then include every encrypted one.
async fn update_rule(client: &Client, push_rules: &Ruleset) -> matrix_sdk::Result<bool> {
    let is_needed = needs_every_encrypted_message(push_rules);
    let is_there = push_rules.override_.contains(RULE_ID);
    if !is_needed && !is_there { return Ok(false) }

    let pushers = client.send(get_pushers::Request).await?.pushers;
    let has_emails = pushers.iter().any(|pusher| pusher.is_for_emails());
    let is_robrix_pushed_to = pushers.iter().any(|pusher| pusher.app_display_name == PUSHER_APP_NAME);
    let should_be_there = is_needed && is_robrix_pushed_to && !has_emails;
    if should_be_there && !is_there {
        let condition = PushCondition::EventMatch(EventMatchConditionData::new("type".into(), "m.room.encrypted".into()));
        let rule = NewConditionalPushRule::new(RULE_ID.into(), vec![condition], vec![Action::Notify]);
        let mut request = set_pushrule::v3::Request::new(NewPushRule::Override(rule));
        // The first rule that applies decides, so this has to come after the ones that mute rooms.
        // Those that apps add later come first by themselves.
        request.after = push_rules.override_.iter().rev().find(|rule| !rule.default).map(|rule| rule.rule_id.clone());
        client.send(request).await?;
        log!("The homeserver now pushes every encrypted message, since only a device can tell which ones notify.");
    } else if !should_be_there && is_there {
        client.send(delete_pushrule::v3::Request::new(RuleKind::Override, RULE_ID.into())).await?;
        log!("The homeserver doesn't need to push every encrypted message anymore.");
    }
    Ok(is_needed && is_robrix_pushed_to && has_emails)
}

/// Returns whether the user joined an encrypted room where only mentions and keywords notify them.
async fn has_encrypted_room_with_only_mentions(client: &Client, settings: &NotificationSettings) -> bool {
    for room in client.joined_rooms() {
        if !room.encryption_state().is_encrypted() { continue }
        let mode = match settings.get_user_defined_room_notification_mode(room.room_id()).await {
            Some(mode) => mode,
            None => {
                let is_one_to_one = IsOneToOne::from(room.active_members_count() == 2);
                settings.get_default_room_notification_mode(IsEncrypted::Yes, is_one_to_one).await
            }
        };
        if mode == RoomNotificationMode::MentionsAndKeywordsOnly { return true }
    }
    false
}

/// Has the homeserver stop emailing the user about the messages they missed.
async fn turn_off_emails(client: &Client) -> Result<(), PusherError> {
    let delete_pushers = async {
        let pushers = client.send(get_pushers::Request).await?.pushers;
        for pusher in pushers.into_iter().filter(|pusher| pusher.is_for_emails()) {
            client.pusher().delete(PusherIds::new(pusher.pushkey, pusher.app_id)).await?;
        }
        matrix_sdk::Result::Ok(())
    };
    match timeout(HOMESERVER_TIMEOUT, delete_pushers).await {
        Ok(result) => result.map_err(|e| to_pusher_error(&e)),
        Err(_) => Err(homeserver_unreachable()),
    }
}
