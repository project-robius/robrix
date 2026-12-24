//! The pusher manager: one task per process that registers this device with a push service for the logged-in
//! account, keeps the account's pusher on its homeserver in step with the push service's endpoint,
//! and hands each push to a task of its own.
//!
//! It tests each new pusher with a test push while the user is using Robrix (see `self_check`).
//! When registering with a push service or its test fails, it moves on to the next one,
//! and skips the failed one for a while.

use std::{mem, time::Duration};
use futures_util::future::OptionFuture;
use makepad_widgets::{Cx, error, log, warning};
use matrix_sdk::Client;
use robius_notifications::ProcessHold;
use robius_push::{Endpoint, Hold, Provider, PushEvent, RegisterOptions, Registration};
use ruma::OwnedUserId;
use tokio::{
    sync::{mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel}, oneshot, watch},
    task::{JoinError, JoinHandle, JoinSet, spawn_blocking},
    time::{Instant, sleep_until, timeout, timeout_at},
};
use crate::{
    notifications::{SessionEnd, SessionState},
    persistence::{self, delete_push_account_key},
    settings::app_preferences::AppPreferences,
    sliding_sync::{BackgroundSyncRequest, MatrixRequest, submit_async_request},
};
use super::{
    encrypted_messages::{EncryptedMessagesRule, update_rule_before_logout},
    init_push, parse_push_payload,
    processing::{ReceivedPush, process_push},
    pusher::{
        HOMESERVER_TIMEOUT, PusherError, SavedPusher, delete_pusher, delete_saved_pusher, forget_saved_pusher,
        get_register_options, get_unusable_reason, set_pusher,
    },
    self_check::{PushChecks, RunningTest, TestOutcome, is_test_push},
    ui::{PushAction, PushProvider, PushState, PushStatus, PushTest},
};

/// How long a logout waits for the pusher to be deleted, since it's only a courtesy to the homeserver.
const LOGOUT_PUSHER_TIMEOUT: Duration = Duration::from_secs(5);
/// How long we wait for the push service to answer a registration with an endpoint or a failure,
/// which is as long as a process that the OS started for the push service waits for it.
const REGISTRATION_TIMEOUT: Duration = Duration::from_secs(30);
/// How long we wait to retry a pusher setup that failed in a way that may go away, e.g., while offline.
/// It doubles with each failure in a row, up to `MAX_RETRY_DELAY`.
const FIRST_RETRY_DELAY: Duration = Duration::from_secs(15);
const MAX_RETRY_DELAY: Duration = Duration::from_secs(15 * 60);
/// Why a pusher isn't tested while the OS doesn't let Robrix show notifications.
const NOTIFICATIONS_NOT_ALLOWED: &str = "notifications aren't allowed";

/// A request for the pusher manager.
pub enum PushRequest {
    /// Something the push service did, with what keeps a process without a UI running until we're done with it.
    /// Pushes come as `Received` instead.
    Event(PushEvent, Option<ProcessHold>),
    /// A push arrived.
    Received(ReceivedPush),
    /// The user's push prefs, which a UI sends whenever they change.
    SetPrefs(PushPrefs),
    /// The settings want the push status, after we check which push services the device has now.
    RefreshStatus,
    /// The user wants to know whether pushes come through, so we set push up again, from the push service
    /// they picked or the device's default, and test it, also those that failed recently.
    Test,
    /// Whether the user is using Robrix right now, which a UI sends whenever that changes. Tests only run then,
    /// since a test push may show as a notification otherwise, e.g., "New message" on Apple platforms,
    /// and a paused Robrix may miss it.
    SetAppActive(bool),
    /// Whether the OS lets Robrix show notifications, which a UI sends whenever that changes. Tests wait for it,
    /// since pushes only bring notifications, and on Apple platforms the notification service extension,
    /// which sees test pushes there, only runs for pushes that the OS may show.
    SetNotificationsAllowed(bool),
    /// The user wants mentions in encrypted rooms to be pushed rather than emails about the messages they missed.
    TurnOffEmails,
    /// The user is logging out, so the pusher goes while the session can still delete it.
    /// `ack` gets an answer once it's gone or we gave up.
    Logout { ack: oneshot::Sender<()> },
    /// The logout failed, so the session goes on with a pusher again.
    LogoutFailed,
}

/// The prefs that push follows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PushPrefs {
    /// Push only brings notifications, so it's on while they are.
    pub is_enabled: bool,
    /// The ID of the push service the user picked, or `None` for the device's default.
    pub provider_id: Option<String>,
}

impl From<&AppPreferences> for PushPrefs {
    fn from(prefs: &AppPreferences) -> Self {
        Self { is_enabled: prefs.show_system_notifications, provider_id: prefs.push_provider.clone() }
    }
}

impl Default for PushPrefs {
    fn default() -> Self {
        Self::from(&AppPreferences::default())
    }
}

impl From<&Provider> for PushProvider {
    fn from(provider: &Provider) -> Self {
        Self { id: provider.id.clone(), name: provider.name.clone() }
    }
}

/// Deletes the account's pusher before a logout ends its session, waiting a few seconds at most.
pub(crate) async fn delete_pusher_before_logout() {
    let (ack, acked) = oneshot::channel();
    submit_async_request(MatrixRequest::Push(PushRequest::Logout { ack }));
    // The manager may still be busy with an earlier request.
    if timeout(LOGOUT_PUSHER_TIMEOUT + Duration::from_secs(1), acked).await.is_err() {
        warning!("Timed out deleting the pusher before logging out.");
    }
}

/// Sets the pusher up again after a logout that failed before its point of no return.
pub(crate) fn on_logout_failed() {
    submit_async_request(MatrixRequest::Push(PushRequest::LogoutFailed));
}

/// Spawns the pusher manager, which follows the session in `session` and has sync run for pushes
/// through `background_syncs`. Returns the sender for its requests.
pub(crate) fn spawn_pusher_manager(
    session: watch::Receiver<SessionState>,
    background_syncs: UnboundedSender<BackgroundSyncRequest>,
) -> UnboundedSender<PushRequest> {
    let (sender, requests) = unbounded_channel();
    let manager = PusherManager {
        session,
        is_session_open: true,
        background_syncs,
        current: None,
        encrypted_messages_rule: None,
        status: PushStatus::default(),
        endpoint: None,
        pusher: None,
        job: None,
        registration_deadline: None,
        register_retry: None,
        job_retry: None,
        retry_delay: FIRST_RETRY_DELAY,
        holds: Vec::new(),
        pushes: JoinSet::new(),
        next_push_id: 0,
        has_background_work: false,
        process_holds: Vec::new(),
        is_logging_out: false,
        setup: Setup::default(),
        checks: PushChecks::default(),
        test: None,
        is_test_requested: false,
        is_app_active: false,
        are_notifications_allowed: None,
    };
    tokio::spawn(manager.run(requests));
    sender
}

/// The logged-in account whose pusher we manage.
struct Session {
    client: Client,
    user_id: OwnedUserId,
    prefs: PushPrefs,
}

/// What a pusher job did.
enum JobOutcome {
    /// Setting the pusher for the endpoint of the push service we were registered with then.
    Set(Option<PushProvider>, Result<SavedPusher, PusherError>),
    /// A failure comes with the pusher we couldn't delete.
    Deleted(Result<(), Box<(SavedPusher, PusherError)>>),
}

/// What a pusher job does.
#[derive(Clone, Debug)]
enum Job {
    /// Sets the pusher for our endpoint.
    Set,
    /// Deletes the given pusher, which deleting failed for before, else the one we last set.
    Delete(Option<SavedPusher>),
}

/// A pusher job that runs.
struct RunningJob {
    /// Whether it sets the pusher for our endpoint, rather than deleting one.
    is_set: bool,
    task: JoinHandle<JobOutcome>,
}

/// The push services we went through since we last set push up from the top, one after another as they failed.
#[derive(Default)]
struct Setup {
    /// The push services we tried or skipped, which we don't try again.
    tried: Vec<String>,
    /// How many of them we registered with.
    num_registered: usize,
    /// Whether every push service had failed recently, so we kept the one we're registered with.
    is_keeping_registration: bool,
    /// Whether we skipped a push service whose failure is old enough to give it another chance, since Robrix
    /// wasn't active, so we couldn't test it. It gets that chance once Robrix is active.
    is_waiting_for_active_app: bool,
    /// Whether we registered again with a push service whose test push didn't come, which we only do once.
    has_registered_again: bool,
    /// Why the push services we tried or skipped didn't work, by ID, in words the settings can show.
    reasons: Vec<(String, String)>,
}

impl Setup {
    fn add_reason(&mut self, provider_id: &str, reason: String) {
        self.reasons.retain(|(id, _)| id != provider_id);
        self.reasons.push((provider_id.to_owned(), reason));
    }

    /// Returns why the push service we'd rather use doesn't work: the first one we tried or skipped.
    fn get_fallback_reason(&self) -> Option<String> {
        self.reasons.first().map(|(_, reason)| reason.clone())
    }

    /// Returns why `provider` doesn't work, else why the last push service we tried or skipped didn't.
    fn get_reason(&self, provider: Option<&PushProvider>) -> Option<String> {
        provider.and_then(|provider| self.reasons.iter().find(|(id, _)| *id == provider.id))
            .or(self.reasons.last())
            .map(|(_, reason)| reason.clone())
    }
}

struct PusherManager {
    session: watch::Receiver<SessionState>,
    /// Whether the login task still runs, which sends every session.
    is_session_open: bool,
    background_syncs: UnboundedSender<BackgroundSyncRequest>,
    current: Option<Session>,
    /// Has the homeserver push every encrypted message while the current account needs that.
    encrypted_messages_rule: Option<EncryptedMessagesRule>,
    /// What we last posted to the UI.
    status: PushStatus,
    /// The endpoint the push service gave the current account, until it drops it.
    endpoint: Option<Endpoint>,
    /// The pusher we set for `endpoint`, once it's set.
    pusher: Option<SavedPusher>,
    /// The job setting or deleting the pusher, while it runs.
    job: Option<RunningJob>,
    /// Until when we wait for the push service to answer our registration with an endpoint or a failure.
    registration_deadline: Option<Instant>,
    /// When we register again, after a failure that may go away.
    register_retry: Option<Instant>,
    /// The job we start again, and when, after it failed in a way that may go away.
    job_retry: Option<(Job, Instant)>,
    retry_delay: Duration,
    /// The time the push service's events came with, which the OS may have started or woken Robrix for.
    /// We keep it until the pusher is as those events want it, also when they came while a session was restoring.
    holds: Vec<Hold>,
    /// The pushes we're handling.
    pushes: JoinSet<()>,
    next_push_id: u64,
    /// Whether the push service had us do something since we were last idle, which a process the OS started
    /// for it waits for.
    has_background_work: bool,
    /// What keeps this process running, even without a UI, until we're done with what the push service brought.
    process_holds: Vec<ProcessHold>,
    is_logging_out: bool,
    setup: Setup,
    /// What the tests found for the current account.
    checks: PushChecks,
    /// The test push on its way, if any.
    test: Option<RunningTest>,
    /// Whether the user asked for a test, so the pushers we set get one until a test passes or can't tell,
    /// or none is left to try.
    is_test_requested: bool,
    /// Whether the user is using Robrix right now, which tests wait for.
    is_app_active: bool,
    /// Whether the OS lets Robrix show notifications, once a UI said, which tests wait for.
    are_notifications_allowed: Option<bool>,
}

impl PusherManager {
    async fn run(mut self, mut requests: UnboundedReceiver<PushRequest>) {
        loop {
            let register_retry_at = self.register_retry;
            let job_retry_at = self.job_retry.as_ref().map(|(_, at)| *at);
            let registration_deadline = self.registration_deadline;
            tokio::select! {
                Some(request) = requests.recv() => self.handle_request(request).await,
                changed = self.session.changed(), if self.is_session_open => match changed {
                    Ok(()) => self.on_session_changed().await,
                    // The login task is gone, and with it every session.
                    Err(_) => self.is_session_open = false,
                },
                Some(outcome) = OptionFuture::from(self.job.as_mut().map(|job| &mut job.task)) => {
                    self.job = None;
                    match outcome {
                        Ok(outcome) => self.on_job_done(outcome).await,
                        Err(e) => error!("The pusher job failed: {e}"),
                    }
                }
                Some(outcome) = OptionFuture::from(self.test.as_mut().map(|test| &mut test.task)) => {
                    if let Some(test) = self.test.take() {
                        self.on_test_done(test.provider.clone(), test.pusher.clone(), test.is_requested, outcome).await;
                    }
                }
                Some(_) = self.pushes.join_next(), if !self.pushes.is_empty() => {}
                _ = sleep_until_some(register_retry_at), if register_retry_at.is_some() => {
                    self.register_retry = None;
                    if self.can_register() {
                        self.register().await;
                    }
                }
                _ = sleep_until_some(job_retry_at), if job_retry_at.is_some() => {
                    if let Some((job, _)) = self.job_retry.take() {
                        self.retry_job(job);
                    }
                }
                _ = sleep_until_some(registration_deadline), if registration_deadline.is_some() => {
                    self.registration_deadline = None;
                    self.on_registration_timeout().await;
                }
            }
            if self.is_pusher_idle() {
                self.holds.clear();
            }
            self.quit_background_launch_if_idle();
        }
    }

    async fn handle_request(&mut self, mut request: PushRequest) {
        match &mut request {
            PushRequest::Event(_, process_hold) | PushRequest::Received(ReceivedPush { process_hold, .. }) => {
                self.has_background_work = true;
                self.process_holds.extend(process_hold.take());
            }
            _ => {}
        }
        match request {
            PushRequest::Event(PushEvent::NewEndpoint { instance, endpoint, hold, .. }, _) => {
                self.holds.push(hold);
                self.on_new_endpoint(instance, endpoint).await;
            }
            PushRequest::Event(PushEvent::RegistrationFailed { instance, error, .. }, _) => {
                self.on_registration_failed(&instance, error).await;
            }
            PushRequest::Event(PushEvent::Unregistered { instance, hold, .. }, _) => {
                self.holds.push(hold);
                self.on_unregistered(&instance).await;
            }
            // The push handler sends pushes as `Received`, so this just keeps them in one place.
            PushRequest::Event(PushEvent::Message(message), _) => {
                let (room_id, event_id) = parse_push_payload(message.data());
                self.on_push_received(ReceivedPush { room_id, event_id, message, process_hold: None }).await;
            }
            PushRequest::Event(event, _) => log!("Ignoring an unknown push event: {event:?}"),
            PushRequest::Received(push) => self.on_push_received(push).await,
            PushRequest::SetPrefs(prefs) => {
                // Logging out resets the UI's prefs to their defaults.
                if self.is_logging_out { return }
                let Some(session) = &mut self.current else { return };
                if session.prefs == prefs { return }
                let old_prefs = mem::replace(&mut session.prefs, prefs.clone());
                if !prefs.is_enabled {
                    self.disable().await;
                } else if !old_prefs.is_enabled || old_prefs.provider_id != prefs.provider_id {
                    // The push service the user just picked gets another chance, even if it failed recently.
                    if old_prefs.provider_id != prefs.provider_id && let Some(provider_id) = &prefs.provider_id {
                        self.forget_failures(Some(provider_id)).await;
                    }
                    self.register().await;
                }
            }
            PushRequest::RefreshStatus => {
                // A push service the device didn't have before may work now.
                if self.can_register() && matches!(self.status.state, PushState::Failed(_) | PushState::Unavailable(_)) {
                    self.register().await;
                } else if self.current.is_some() && let Ok(providers) = get_providers().await {
                    self.status.providers = get_usable_providers(&providers);
                }
                Cx::post_action(PushAction::StatusChanged(self.status.clone()));
                if let Some(rule) = &self.encrypted_messages_rule {
                    rule.on_settings_shown();
                }
            }
            PushRequest::Test => {
                if !self.can_register() { return }
                self.forget_failures(None).await;
                self.is_test_requested = true;
                // A test that's already running counts as the one the user asked for.
                if let Some(test) = &mut self.test {
                    test.is_requested = true;
                }
                self.register().await;
            }
            PushRequest::SetAppActive(is_app_active) => {
                self.is_app_active = is_app_active;
                if is_app_active {
                    self.on_app_active().await;
                }
            }
            PushRequest::SetNotificationsAllowed(are_allowed) => {
                self.are_notifications_allowed = Some(are_allowed);
                if !are_allowed { return }
                // A test that waited for this runs now.
                if self.status.test == PushTest::Inconclusive(NOTIFICATIONS_NOT_ALLOWED.into()) {
                    self.set_test(PushTest::Untested);
                }
                if self.is_app_active {
                    self.on_app_active().await;
                }
            }
            PushRequest::TurnOffEmails => {
                if let Some(rule) = &self.encrypted_messages_rule {
                    rule.turn_off_emails();
                }
            }
            PushRequest::Logout { ack } => {
                self.is_logging_out = true;
                self.stop_pusher_work();
                self.encrypted_messages_rule = None;
                if let Some(Session { client, user_id, .. }) = &self.current {
                    let deadline = Instant::now() + LOGOUT_PUSHER_TIMEOUT;
                    match delete_saved_pusher(client, user_id, LOGOUT_PUSHER_TIMEOUT).await {
                        Ok(()) => match timeout_at(deadline, update_rule_before_logout(client)).await {
                            Ok(Ok(())) => {}
                            Ok(Err(e)) => warning!("Couldn't update the push rule for encrypted messages before logging out: {e}"),
                            Err(_) => warning!("Timed out updating the push rule for encrypted messages before logging out."),
                        }
                        Err(failure) => warning!("Couldn't delete the pusher before logging out: {:?}", failure.1),
                    }
                }
                let _ = ack.send(());
            }
            PushRequest::LogoutFailed => {
                self.is_logging_out = false;
                self.keep_encrypted_messages_rule_updated();
                if self.can_register() {
                    self.register().await;
                }
            }
        }
    }

    async fn on_session_changed(&mut self) {
        let state = self.session.borrow_and_update().clone();
        match state {
            SessionState::Ready(client) => {
                let Some(user_id) = client.user_id().map(ToOwned::to_owned) else { return };
                self.stop_pusher_work();
                self.is_logging_out = false;
                // A UI sends its prefs once it loads them, but there may be no UI.
                let prefs = persistence::load_saved_app_prefs(&user_id).await
                    .map(|prefs| PushPrefs::from(&prefs))
                    .unwrap_or_default();
                let is_enabled = prefs.is_enabled;
                self.checks = PushChecks::load(&user_id).await;
                self.current = Some(Session { client, user_id, prefs });
                self.keep_encrypted_messages_rule_updated();
                self.status = PushStatus::default();
                // Push services can change endpoints while we're not running, so we register on every start.
                if is_enabled {
                    self.register().await;
                } else {
                    self.disable().await;
                }
            }
            SessionState::SignedOut { ended } => {
                self.stop_pusher_work();
                self.encrypted_messages_rule = None;
                self.is_logging_out = false;
                self.checks = PushChecks::default();
                if let Some(session) = self.current.take()
                    && ended == Some(SessionEnd::Logout)
                {
                    // An expired session keeps its registration, since the same account can log in again.
                    unregister(session.user_id.to_string()).await;
                    forget_saved_pusher(&session.user_id).await;
                    PushChecks::delete(&session.user_id).await;
                    // Pushes that still come for this account then show nothing.
                    delete_push_account_key(&session.user_id).await;
                }
                self.set_status(PushStatus::default());
            }
            SessionState::Restoring => {}
        }
    }

    /// From now on, has the homeserver push every encrypted message whenever the current account needs that.
    fn keep_encrypted_messages_rule_updated(&mut self) {
        self.encrypted_messages_rule = self.current.as_ref().map(|session| EncryptedMessagesRule::keep_updated(session.client.clone()));
    }

    /// Sets push up from the top: registers the current account with the push service the user picked,
    /// else the device's default, moving on to the next one whenever one fails.
    async fn register(&mut self) {
        self.setup = Setup::default();
        self.register_next().await;
    }

    /// Registers with the first push service, in the order the user and the device prefer them, that we haven't tried
    /// since we set push up from the top and that didn't fail recently. That one gives us its endpoint next.
    ///
    /// With none left, push stays with the push service we registered with last, and the settings say why it fails.
    async fn register_next(&mut self) {
        let Some(session) = &self.current else { return };
        let (user_id, chosen_id) = (session.user_id.clone(), session.prefs.provider_id.clone());
        // The endpoint we had is the one of a push service that failed, or that we set up again.
        self.forget_endpoint();
        self.register_retry = None;
        self.registration_deadline = None;
        let providers = match get_providers().await {
            Ok(providers) => providers,
            Err(robius_push::Error::Unsupported) => {
                self.set_status(PushStatus { state: PushState::Unavailable(robius_push::Error::Unsupported.to_string()), ..PushStatus::default() });
                return;
            }
            Err(e) => {
                error!("Couldn't get the push services: {e}");
                self.set_status(PushStatus { state: PushState::Failed(e.to_string()), ..PushStatus::default() });
                return;
            }
        };
        let usable = get_usable_providers(&providers);
        let instance = user_id.to_string();
        let registered = get_registration(&instance).await.map(|registration| PushProvider::from(&registration.provider));
        let candidates = get_candidates(chosen_id.as_deref(), &usable, registered.as_ref());
        if candidates.is_empty() {
            let reason = providers.first().and_then(get_unusable_reason)
                .unwrap_or_else(|| robius_push::Error::NoProvider.to_string());
            log!("Push notifications are unavailable: {reason}.");
            self.set_status(PushStatus { state: PushState::Unavailable(reason), providers: usable, ..PushStatus::default() });
            return;
        }

        while let Some(provider) = candidates.iter().find(|candidate| !self.setup.tried.contains(&candidate.id)).cloned() {
            self.setup.tried.push(provider.id.clone());
            // One that failed long enough ago only gets another chance while a test can show right away whether
            // it works now: moving to it would drop the push service we use, which may be the one that works.
            if let Some(failure) = self.checks.get_failure(&provider.id, self.is_app_active) {
                if failure.is_recent() {
                    log!("Skipping {}, which failed recently: {}.", provider.name, failure.reason);
                } else {
                    log!("Skipping {} until Robrix is active, since it failed before: {}.", provider.name, failure.reason);
                    self.setup.is_waiting_for_active_app = true;
                }
                self.setup.add_reason(&provider.id, failure.reason.clone());
                continue;
            }
            let options = get_register_options(&user_id).provider(provider.id.clone());
            match register_instance(&instance, options).await {
                Ok(()) => {
                    log!("Registering {user_id} for pushes through {}.", provider.name);
                    self.setup.num_registered += 1;
                    self.registration_deadline = Some(Instant::now() + REGISTRATION_TIMEOUT);
                    let fallback_reason = self.setup.get_fallback_reason();
                    self.set_status(PushStatus { state: PushState::SettingUp, providers: usable, provider: Some(provider), fallback_reason, test: PushTest::Untested });
                    return;
                }
                // E.g., the one the user picked isn't installed anymore, or hasn't started yet.
                Err(e @ (robius_push::Error::UnknownProvider | robius_push::Error::ProviderUnavailable)) => {
                    warning!("Couldn't register with {}: {e}", provider.name);
                    self.setup.add_reason(&provider.id, get_unavailable_reason(&provider, chosen_id.as_deref()));
                }
                // Another push service wouldn't do better offline, so this one gets another try later.
                Err(e @ robius_push::Error::Network) => {
                    error!("Registering with {} failed: {e}", provider.name);
                    self.schedule_register_retry();
                    self.set_status(PushStatus { state: PushState::Failed(e.to_string()), providers: usable, provider: Some(provider), ..PushStatus::default() });
                    return;
                }
                Err(e) => {
                    error!("Registering with {} failed: {e}", provider.name);
                    self.on_provider_failed(&provider.id, get_registration_failure_reason(&provider, &e), None).await;
                }
            }
        }

        // None is left to try. If they all failed recently, we keep the one we're registered with,
        // whose endpoint may have changed meanwhile, without testing it until they get another chance.
        self.is_test_requested = false;
        let mut provider = registered;
        if self.setup.num_registered == 0 && !self.setup.is_keeping_registration {
            self.setup.is_keeping_registration = true;
            match register_instance(&instance, get_register_options(&user_id)).await {
                Ok(()) => {
                    self.registration_deadline = Some(Instant::now() + REGISTRATION_TIMEOUT);
                    provider = get_registration(&instance).await.map(|registration| PushProvider::from(&registration.provider));
                }
                Err(e) => warning!("Couldn't register again with the push service we used: {e}"),
            }
        } else {
            provider = self.status.provider.clone().or(provider);
        }
        let reason = self.setup.get_reason(provider.as_ref()).unwrap_or_else(|| "no push service works".into());
        warning!("Push notifications don't work: {reason}.");
        self.set_status(PushStatus { state: PushState::Failed(reason), providers: usable, provider, ..PushStatus::default() });
    }

    /// Returns whether `register_next` would find a push service that we haven't tried yet.
    fn has_other_provider(&self) -> bool {
        self.status.providers.iter().any(|provider| {
            !self.setup.tried.contains(&provider.id) && self.checks.get_failure(&provider.id, self.is_app_active).is_none()
        })
    }

    /// Notes that registering with `provider_id` failed, or with `tested`, that this pusher of it failed its test,
    /// so we skip it for a while, and the settings say why.
    async fn on_provider_failed(&mut self, provider_id: &str, reason: String, tested: Option<&SavedPusher>) {
        self.checks.on_failed(provider_id, reason.clone(), tested);
        if let Some(session) = &self.current {
            self.checks.save(&session.user_id).await;
        }
        if !self.setup.tried.iter().any(|tried| tried == provider_id) {
            self.setup.tried.push(provider_id.to_owned());
        }
        self.setup.add_reason(provider_id, reason);
    }

    /// Forgets that `provider_id`, or with `None` every push service, failed, so they get another chance.
    async fn forget_failures(&mut self, provider_id: Option<&str>) {
        if self.checks.forget_failures(provider_id) && let Some(session) = &self.current {
            self.checks.save(&session.user_id).await;
        }
    }

    /// Deletes the current account's pusher and stops its pushes, since notifications are off.
    async fn disable(&mut self) {
        let Some(session) = &self.current else { return };
        let user_id = session.user_id.clone();
        self.stop_pusher_work();
        self.start_job(Job::Delete(None));
        unregister(user_id.to_string()).await;
        let providers = self.status.providers.clone();
        self.set_status(PushStatus { state: PushState::Off, providers, ..PushStatus::default() });
    }

    async fn on_new_endpoint(&mut self, instance: String, endpoint: Endpoint) {
        if !self.is_current_instance(&instance) {
            // Only another account's registration that a logout couldn't remove gets here once a session is ready.
            if self.current.is_some() {
                log!("Unregistering the pushes of an account that isn't logged in anymore.");
                unregister(instance).await;
            }
            return;
        }
        self.registration_deadline = None;
        let Some(session) = &self.current else { return };
        if !session.prefs.is_enabled || self.is_logging_out { return }
        let user_id = session.user_id.clone();
        // Its pusher is set already, and being tested.
        if self.test.is_some() && self.endpoint.as_ref() == Some(&endpoint) { return }
        // Registering works now, so the push service's pusher gets tested.
        if let Some(provider) = &self.status.provider && self.checks.on_registered(&provider.id) {
            self.checks.save(&user_id).await;
        }
        // A test of the old endpoint's pusher says nothing about the new one.
        self.test = None;
        self.pusher = None;
        self.endpoint = Some(endpoint);
        self.start_job(Job::Set);
        self.set_status(PushStatus { state: PushState::SettingUp, test: PushTest::Untested, ..self.status.clone() });
    }

    async fn on_registration_failed(&mut self, instance: &str, error: robius_push::Error) {
        if !self.is_current_instance(instance) { return }
        self.registration_deadline = None;
        let Some(provider) = self.status.provider.clone() else {
            error!("Registering for pushes failed: {error}");
            self.set_state(PushState::Failed(error.to_string()));
            return;
        };
        error!("Registering with {} failed: {error}", provider.name);
        match error {
            robius_push::Error::Network => {
                self.schedule_register_retry();
                self.set_state(PushState::Failed(error.to_string()));
            }
            robius_push::Error::UnknownProvider | robius_push::Error::ProviderUnavailable => {
                let chosen_id = self.current.as_ref().and_then(|session| session.prefs.provider_id.clone());
                if !self.setup.tried.contains(&provider.id) {
                    self.setup.tried.push(provider.id.clone());
                }
                self.setup.add_reason(&provider.id, get_unavailable_reason(&provider, chosen_id.as_deref()));
                self.register_next().await;
            }
            error => {
                self.on_provider_failed(&provider.id, get_registration_failure_reason(&provider, &error), None).await;
                self.register_next().await;
            }
        }
    }

    async fn on_registration_timeout(&mut self) {
        let Some(provider) = self.status.provider.clone() else {
            warning!("The push service didn't answer our registration in time.");
            self.set_state(PushState::Failed("the push service didn't answer".into()));
            return;
        };
        warning!("{} didn't answer our registration in time.", provider.name);
        // If none is left to try, an answer that comes later still sets the pusher.
        self.on_provider_failed(&provider.id, format!("{} didn't answer", provider.name), None).await;
        self.register_next().await;
    }

    async fn on_unregistered(&mut self, instance: &str) {
        if !self.is_current_instance(instance) { return }
        self.registration_deadline = None;
        let was_on = self.status.state == PushState::On;
        warning!("The push service stopped pushing to this device.");
        self.forget_endpoint();
        self.start_job(Job::Delete(None));
        // Another push service can take over, e.g., if the user uninstalled the one we used.
        // One that drops us while we're setting up would drop us again, though.
        if was_on && self.can_register() {
            self.register().await;
        } else {
            self.set_state(PushState::Failed(robius_push::Error::ProviderUnavailable.to_string()));
        }
    }

    async fn on_push_received(&mut self, push: ReceivedPush) {
        // A test push only says that it came.
        if let (Some(room_id), Some(event_id)) = (&push.room_id, &push.event_id)
            && is_test_push(room_id.as_str(), event_id.as_str())
        {
            match &mut self.test {
                Some(test) => test.on_push_arrived(event_id.as_str()),
                None => log!("A test push came after its test ended."),
            }
            return;
        }
        // A push for another account comes from a registration that a logout couldn't remove.
        if let Some(session) = &self.current
            && let Some(instance) = push.message.instance()
            && instance != session.user_id.as_str()
        {
            log!("Unregistering the pushes of an account that isn't logged in anymore.");
            unregister(instance.to_owned()).await;
            return;
        }
        self.next_push_id += 1;
        self.pushes.spawn(process_push(push, self.next_push_id, self.session.clone(), self.background_syncs.clone()));
    }

    /// Starts setting the pusher for our endpoint, or deleting one, replacing the job that's running
    /// and any job we were going to retry.
    fn start_job(&mut self, job: Job) {
        let Some(Session { client, user_id, .. }) = &self.current else { return };
        let (client, user_id) = (client.clone(), user_id.clone());
        let is_set = matches!(job, Job::Set);
        let task = match job {
            Job::Set => {
                // Without an endpoint there's nothing to set, so whatever runs goes on.
                let Some(endpoint) = self.endpoint.clone() else { return };
                let provider = self.status.provider.clone();
                tokio::spawn(async move { JobOutcome::Set(provider, set_pusher(&client, &user_id, &endpoint).await) })
            }
            Job::Delete(None) => tokio::spawn(async move {
                JobOutcome::Deleted(delete_saved_pusher(&client, &user_id, HOMESERVER_TIMEOUT).await)
            }),
            Job::Delete(Some(pusher)) => tokio::spawn(async move {
                let result = delete_pusher(&client, &user_id, &pusher, HOMESERVER_TIMEOUT).await;
                JobOutcome::Deleted(result.map_err(|error| Box::new((pusher, error))))
            }),
        };
        if let Some(running_job) = self.job.replace(RunningJob { is_set, task }) {
            running_job.task.abort();
        }
        // A retry would undo this job, e.g., delete the pusher it sets.
        self.job_retry = None;
    }

    async fn on_job_done(&mut self, outcome: JobOutcome) {
        match outcome {
            JobOutcome::Set(provider, Ok(pusher)) => {
                log!("Set the pusher for pushes through {} via {}.", get_name(provider.as_ref()), pusher.gateway);
                self.retry_delay = FIRST_RETRY_DELAY;
                self.pusher = Some(pusher.clone());
                if let Some(rule) = &self.encrypted_messages_rule {
                    rule.on_pusher_set();
                }
                let failure = provider.as_ref()
                    .and_then(|provider| self.checks.get_failure(&provider.id, self.is_app_active))
                    .cloned();
                if let Some(provider) = provider.as_ref().filter(|provider| self.should_test(provider, &pusher)) {
                    self.start_test(provider.clone(), pusher);
                } else if let Some(failure) = failure {
                    // It failed before, so it isn't tested again until it gets another chance or the user asks for a test.
                    let reason = self.setup.get_reason(provider.as_ref()).unwrap_or(failure.reason);
                    self.set_status(PushStatus { state: PushState::Failed(reason), test: PushTest::Untested, ..self.status.clone() });
                } else {
                    // An untested one gets tested once the user uses Robrix and the OS lets it show notifications.
                    // So does one the user asked to test, which can't run yet here, even if it passed before.
                    let test = if self.is_test_requested && self.are_notifications_allowed != Some(true) {
                        PushTest::Inconclusive(NOTIFICATIONS_NOT_ALLOWED.into())
                    } else if self.checks.has_passed(&pusher) {
                        PushTest::Passed
                    } else if self.are_notifications_allowed == Some(false) {
                        PushTest::Inconclusive(NOTIFICATIONS_NOT_ALLOWED.into())
                    } else {
                        PushTest::Untested
                    };
                    self.set_status(PushStatus { state: PushState::On, test, ..self.status.clone() });
                }
            }
            // E.g., the push service's address is too long, which another push service's may not be.
            JobOutcome::Set(provider, Err(PusherError::Unavailable(reason))) => {
                log!("Push notifications through {} are unavailable: {reason}.", get_name(provider.as_ref()));
                match provider {
                    Some(provider) => {
                        self.on_provider_failed(&provider.id, format!("{} can't be used: {reason}", provider.name), None).await;
                        self.register_next().await;
                    }
                    None => self.set_state(PushState::Unavailable(reason)),
                }
            }
            JobOutcome::Set(_, Err(PusherError::Failed { message, is_retryable })) => {
                error!("Setting the pusher failed: {message}");
                if is_retryable {
                    self.schedule_job_retry(Job::Set);
                }
                self.set_state(PushState::Failed(message));
            }
            JobOutcome::Deleted(Ok(())) => {
                self.retry_delay = FIRST_RETRY_DELAY;
                if let Some(rule) = &self.encrypted_messages_rule {
                    rule.on_pusher_deleted();
                }
            }
            JobOutcome::Deleted(Err(failure)) => {
                let (pusher, error) = *failure;
                error!("Deleting the pusher failed: {error:?}");
                if matches!(error, PusherError::Failed { is_retryable: true, .. }) {
                    self.schedule_job_retry(Job::Delete(Some(pusher)));
                }
            }
        }
    }

    /// Returns whether to test `provider`'s `pusher` now: only while the user is using Robrix and the OS lets it
    /// show notifications, and then if they asked for a test, or if it's new and `provider` didn't fail recently.
    fn should_test(&self, provider: &PushProvider, pusher: &SavedPusher) -> bool {
        self.is_app_active
            && self.are_notifications_allowed == Some(true)
            && (self.is_test_requested
                || (self.checks.get_failure(&provider.id, self.is_app_active).is_none() && !self.checks.has_passed(pusher)))
    }

    /// Returns whether we register with the same push service again if a test push doesn't come through it, which we do
    /// once if there's no other push service.
    fn should_register_again(&self) -> bool {
        !self.setup.has_registered_again && !self.has_other_provider()
    }

    /// Sends a test push to `provider`'s `pusher`.
    fn start_test(&mut self, provider: PushProvider, pusher: SavedPusher) {
        let Some(session) = &self.current else { return };
        log!("Sending a test push through {}.", provider.name);
        let resends_if_refused = !self.should_register_again();
        self.test = Some(RunningTest::start(&session.client, provider, pusher, self.is_test_requested, resends_if_refused));
        self.set_status(PushStatus { state: PushState::On, test: PushTest::Running, ..self.status.clone() });
    }

    /// Does what waits for the user to use Robrix: giving push services another chance,
    /// or testing the pusher we set meanwhile.
    async fn on_app_active(&mut self) {
        if !self.can_register() { return }
        if self.setup.is_waiting_for_active_app {
            self.register().await;
        } else if self.test.is_none()
            && self.status.test == PushTest::Untested
            && let Some(pusher) = self.pusher.clone()
            && let Some(provider) = self.status.provider.clone()
            && self.should_test(&provider, &pusher)
        {
            self.start_test(provider, pusher);
        }
    }

    /// Notes what testing `provider`'s `pusher` showed, and shows the test notification if the user asked for
    /// the test. A push service whose test push didn't come is skipped for a while, and the next one is set up instead.
    async fn on_test_done(
        &mut self,
        provider: PushProvider,
        pusher: SavedPusher,
        is_requested: bool,
        outcome: Result<TestOutcome, JoinError>,
    ) {
        let outcome = match outcome {
            Ok(outcome) => outcome,
            Err(e) => {
                error!("The push test failed: {e}");
                self.is_test_requested = false;
                self.set_test(PushTest::Untested);
                return;
            }
        };
        // It may have dropped the endpoint it gave us, like macOS does with its first one after it first connects to APNs.
        // Registering again gets a working one, which is worth a try before push fails for lack of another push service.
        if matches!(outcome, TestOutcome::NotArrived | TestOutcome::Rejected) && self.should_register_again() {
            warning!("A test push didn't come through {}, so we register with it again.", provider.name);
            self.setup.has_registered_again = true;
            self.setup.tried.retain(|tried| *tried != provider.id);
            self.register_next().await;
            return;
        }
        let reason = match outcome {
            TestOutcome::Arrived { is_shown } => {
                log!("A test push came through {}.", provider.name);
                // Where the OS showed it, that's the test notification.
                if is_requested && !is_shown {
                    Cx::post_action(PushAction::ShowTestNotification { provider_name: provider.name.clone() });
                }
                self.is_test_requested = false;
                self.checks.on_passed(&provider.id, pusher);
                if let Some(session) = &self.current {
                    self.checks.save(&session.user_id).await;
                }
                self.set_test(PushTest::Passed);
                // The homeserver deletes the pusher if the push service refuses one of its pushes, as Google's may
                // for a new endpoint, so we set it again soon, once that's over.
                self.schedule_job_retry(Job::Set);
                return;
            }
            TestOutcome::Inconclusive(reason) => {
                warning!("Couldn't test pushes through {}: {reason}.", provider.name);
                self.is_test_requested = false;
                self.set_test(PushTest::Inconclusive(reason));
                return;
            }
            TestOutcome::NotArrived => format!("the test push didn't come through {}", provider.name),
            TestOutcome::Rejected => format!("{} refused the test push", provider.name),
            TestOutcome::GatewayFailed(error) => {
                warning!("The push gateway couldn't send a test push: {error}");
                format!("the push gateway couldn't send a test push through {}", provider.name)
            }
        };
        warning!("Testing pushes failed: {reason}.");
        self.on_provider_failed(&provider.id, reason, Some(&pusher)).await;
        self.register_next().await;
    }

    fn retry_job(&mut self, job: Job) {
        let Some(session) = &self.current else { return };
        if self.is_logging_out || (matches!(job, Job::Set) && !session.prefs.is_enabled) { return }
        self.start_job(job);
    }

    fn schedule_register_retry(&mut self) {
        self.register_retry = Some(Instant::now() + self.next_retry_delay());
    }

    fn schedule_job_retry(&mut self, job: Job) {
        self.job_retry = Some((job, Instant::now() + self.next_retry_delay()));
    }

    /// Returns how long to wait before the next retry, which doubles with each failure in a row.
    fn next_retry_delay(&mut self) -> Duration {
        let delay = self.retry_delay;
        self.retry_delay = (delay * 2).min(MAX_RETRY_DELAY);
        delay
    }

    /// Forgets our endpoint, which the push service dropped or which we're done with, and stops setting and testing
    /// its pusher. Deleting a pusher goes on.
    fn forget_endpoint(&mut self) {
        self.endpoint = None;
        self.pusher = None;
        self.test = None;
        if self.job.as_ref().is_some_and(|job| job.is_set) && let Some(job) = self.job.take() {
            job.task.abort();
        }
        if matches!(self.job_retry, Some((Job::Set, _))) {
            self.job_retry = None;
        }
    }

    /// Stops the job, the test, the retries, and waiting for the push service to answer a registration,
    /// and forgets our endpoint and that the user asked for a test.
    fn stop_pusher_work(&mut self) {
        if let Some(job) = self.job.take() {
            job.task.abort();
        }
        self.endpoint = None;
        self.pusher = None;
        self.test = None;
        self.is_test_requested = false;
        self.setup = Setup::default();
        self.registration_deadline = None;
        self.register_retry = None;
        self.job_retry = None;
        self.retry_delay = FIRST_RETRY_DELAY;
    }

    /// Returns whether the current account can register for pushes now.
    fn can_register(&self) -> bool {
        self.current.as_ref().is_some_and(|session| session.prefs.is_enabled) && !self.is_logging_out
    }

    /// Returns whether a push service's `instance` is the logged-in account's, which registers under its user ID.
    fn is_current_instance(&self, instance: &str) -> bool {
        self.current.as_ref().is_some_and(|session| session.user_id.as_str() == instance)
    }

    /// Returns whether the pusher is as it should be for now: no job or test runs, the push service answered our
    /// registration, and no session is about to start, which registers.
    fn is_pusher_idle(&self) -> bool {
        let is_session_starting = self.is_session_open
            && (self.session.has_changed().unwrap_or(false) || matches!(*self.session.borrow(), SessionState::Restoring));
        self.job.is_none() && self.test.is_none() && self.registration_deadline.is_none() && !is_session_starting
    }

    fn set_state(&mut self, state: PushState) {
        let status = PushStatus { state, ..self.status.clone() };
        self.set_status(status);
    }

    fn set_test(&mut self, test: PushTest) {
        let status = PushStatus { test, ..self.status.clone() };
        self.set_status(status);
    }

    /// Tells the UI about a new status, if it changed.
    fn set_status(&mut self, status: PushStatus) {
        if self.status == status { return }
        self.status = status;
        Cx::post_action(PushAction::StatusChanged(self.status.clone()));
    }

    /// Once we're done with what the push service brought, lets the notifications crate end a process without a UI
    /// as soon as nothing else needs it, which on Linux includes the notifications it showed.
    /// A process with a UI goes on, and on mobile the OS ends it.
    fn quit_background_launch_if_idle(&mut self) {
        if !self.has_background_work || !self.pushes.is_empty() || !self.is_pusher_idle() { return }
        self.has_background_work = false;
        // Never set back to `false`: the holds of pushes still on their way keep the process running anyway.
        robius_notifications::set_quits_when_idle(true);
        self.process_holds.clear();
    }
}

async fn sleep_until_some(deadline: Option<Instant>) {
    if let Some(deadline) = deadline {
        sleep_until(deadline).await;
    }
}

/// Returns the push services to try, in order: the one the user picked, then the device's, its default first.
fn get_candidates(chosen_id: Option<&str>, usable: &[PushProvider], registered: Option<&PushProvider>) -> Vec<PushProvider> {
    let mut candidates = Vec::with_capacity(usable.len() + 1);
    if let Some(chosen_id) = chosen_id {
        // The device may not list it right now, e.g., a distributor that hasn't started yet, which registering then says.
        let chosen = usable.iter().chain(registered)
            .find(|provider| provider.id == chosen_id)
            .cloned()
            .unwrap_or_else(|| PushProvider { id: chosen_id.to_owned(), name: chosen_id.to_owned() });
        candidates.push(chosen);
    }
    candidates.extend(usable.iter().filter(|provider| Some(provider.id.as_str()) != chosen_id).cloned());
    candidates
}

/// Returns how the settings say that `provider` isn't available.
fn get_unavailable_reason(provider: &PushProvider, chosen_id: Option<&str>) -> String {
    if chosen_id == Some(provider.id.as_str()) {
        "the one you picked isn't available".into()
    } else {
        format!("{} isn't available", provider.name)
    }
}

/// Returns how the settings say that registering with `provider` failed with `error`, whose details are in the log.
fn get_registration_failure_reason(provider: &PushProvider, error: &robius_push::Error) -> String {
    match error {
        // E.g., the user has to log in to the distributor's server.
        robius_push::Error::ActionRequired => format!("{} needs your attention", provider.name),
        _ => format!("{} couldn't register", provider.name),
    }
}

fn get_name(provider: Option<&PushProvider>) -> &str {
    provider.map_or("the push service", |provider| provider.name.as_str())
}

/// Returns the push services on this device, the default first, setting push up again if that failed at startup.
async fn get_providers() -> robius_push::Result<Vec<Provider>> {
    spawn_blocking(|| match robius_push::get_providers() {
        Err(robius_push::Error::NotInitialized) => {
            init_push()?;
            robius_push::get_providers()
        }
        result => result,
    })
    .await
    .unwrap_or_else(|e| Err(robius_push::Error::Platform(e.to_string())))
}

/// Returns the push services that work with this build, the default first.
fn get_usable_providers(providers: &[Provider]) -> Vec<PushProvider> {
    providers.iter()
        .filter(|provider| get_unusable_reason(provider).is_none())
        .map(PushProvider::from)
        .collect()
}

async fn register_instance(instance: &str, options: RegisterOptions) -> robius_push::Result<()> {
    let instance = instance.to_owned();
    spawn_blocking(move || robius_push::register(&instance, options)).await
        .unwrap_or_else(|e| Err(robius_push::Error::Platform(e.to_string())))
}

/// Returns what the push service saved for `instance`, if it's registered.
async fn get_registration(instance: &str) -> Option<Registration> {
    let instance = instance.to_owned();
    spawn_blocking(move || robius_push::get_registration(&instance)).await.ok().flatten()
}

/// Unregisters `instance` from its push service, which then stops pushing to it.
async fn unregister(instance: String) {
    let result = spawn_blocking(move || robius_push::unregister(&instance)).await
        .unwrap_or_else(|e| Err(robius_push::Error::Platform(e.to_string())));
    match result {
        // Without push support here, nothing was ever registered.
        Ok(()) | Err(robius_push::Error::Unsupported | robius_push::Error::NotInitialized) => {}
        Err(e) => error!("Couldn't unregister from the push service: {e}"),
    }
}
