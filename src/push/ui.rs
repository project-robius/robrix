//! The UI thread's side of push: the status the settings show, and the prefs the pusher manager follows.

use makepad_widgets::*;
use crate::{
    settings::app_preferences::{AppPreferencesAction, AppPreferencesGlobal},
    sliding_sync::{MatrixRequest, submit_async_request},
};
use super::{PushPrefs, PushRequest};

/// A push service the user can pick.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PushProvider {
    pub id: String,
    pub name: String,
}

/// Whether the homeserver pushes new messages to this device.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum PushState {
    /// We don't know yet, e.g., while no account is logged in.
    #[default]
    Unknown,
    /// Push follows the notifications for new messages, which are off.
    Off,
    /// We're registering with the push service, or giving its endpoint to the homeserver.
    SettingUp,
    On,
    /// Push can't work here, and why.
    Unavailable(String),
    /// Setting up push failed, and why. Failures that may go away are retried.
    Failed(String),
}

/// What testing the pusher in use showed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum PushTest {
    #[default]
    Untested,
    /// A test push is on its way.
    Running,
    /// The test push came through.
    Passed,
    /// We couldn't tell whether pushes come through, and why.
    Inconclusive(String),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PushStatus {
    pub state: PushState,
    /// The push services on this device that work with Robrix, the device's default first.
    pub providers: Vec<PushProvider>,
    /// The push service in use, or being set up.
    pub provider: Option<PushProvider>,
    /// Why the push service in use isn't the one the user picked or the device's default, if it isn't.
    pub fallback_reason: Option<String>,
    pub test: PushTest,
}

impl PushStatus {
    /// Returns the push services the user can pick from: the device's, and the one in use if the device doesn't
    /// list it right now, e.g., a distributor that hasn't started yet.
    pub fn get_choices(&self) -> Vec<PushProvider> {
        let mut choices = self.providers.clone();
        if let Some(provider) = &self.provider
            && !choices.iter().any(|choice| choice.id == provider.id)
        {
            choices.push(provider.clone());
        }
        choices
    }
}

/// Posted by the pusher manager.
///
/// This is NOT a widget action.
#[derive(Clone, Debug)]
pub enum PushAction {
    StatusChanged(PushStatus),
    /// A test push that the user asked for came through this push service, and the OS didn't show it.
    ShowTestNotification { provider_name: String },
    /// Whether mentions in encrypted rooms can't be pushed, since the homeserver also emails the user about the messages
    /// they missed.
    EncryptedMentionsBlocked(bool),
}

/// What the pusher manager last posted, kept in a `cx.global`.
#[derive(Default)]
struct PushUiState {
    status: PushStatus,
    are_encrypted_mentions_blocked: bool,
}

/// Handles push-related actions on the UI thread; returns whether `action` was consumed.
pub fn handle_action(cx: &mut Cx, action: &Action) -> bool {
    match action.downcast_ref() {
        Some(PushAction::StatusChanged(status)) => {
            cx.global::<PushUiState>().status = status.clone();
            return true;
        }
        Some(PushAction::ShowTestNotification { provider_name }) => {
            crate::notifications::show_test_notification(cx, provider_name);
            return true;
        }
        Some(PushAction::EncryptedMentionsBlocked(are_blocked)) => {
            cx.global::<PushUiState>().are_encrypted_mentions_blocked = *are_blocked;
            return true;
        }
        None => {}
    }
    if matches!(
        action.downcast_ref(),
        Some(AppPreferencesAction::ShowSystemNotificationsChanged(_) | AppPreferencesAction::PushProviderChanged(_))
    ) {
        let prefs = PushPrefs::from(&cx.global::<AppPreferencesGlobal>().0);
        submit_async_request(MatrixRequest::Push(PushRequest::SetPrefs(prefs)));
    }
    false
}

/// Returns the push status that the pusher manager last posted.
pub fn get_push_status(cx: &mut Cx) -> PushStatus {
    cx.global::<PushUiState>().status.clone()
}

/// Returns whether mentions in encrypted rooms can't be pushed, since the homeserver also emails the user
/// about the messages they missed.
pub fn are_encrypted_mentions_blocked(cx: &mut Cx) -> bool {
    cx.global::<PushUiState>().are_encrypted_mentions_blocked
}

/// Asks the pusher manager to have the homeserver stop emailing the user about the messages they missed,
/// so that mentions in encrypted rooms can be pushed.
pub fn turn_off_emails() {
    submit_async_request(MatrixRequest::Push(PushRequest::TurnOffEmails));
}

/// Asks the pusher manager to post the push status again, after checking which push services the device has now.
pub fn request_push_status() {
    submit_async_request(MatrixRequest::Push(PushRequest::RefreshStatus));
}

/// Asks the pusher manager to set push up again and send a test push, moving to another push service if it fails.
pub fn request_push_test() {
    submit_async_request(MatrixRequest::Push(PushRequest::Test));
}

/// Tells the pusher manager whether the user is using Robrix right now, which test pushes wait for.
pub fn on_app_active_changed(is_app_active: bool) {
    submit_async_request(MatrixRequest::Push(PushRequest::SetAppActive(is_app_active)));
}

/// Tells the pusher manager whether the OS lets Robrix show notifications, as the notifications task found.
pub fn on_notifications_allowed_changed(are_allowed: bool) {
    submit_async_request(MatrixRequest::Push(PushRequest::SetNotificationsAllowed(are_allowed)));
}
