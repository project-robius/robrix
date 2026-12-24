//! Checking that pushes reach this device: Robrix sends its own pusher's gateway a test push,
//! as the homeserver would send one, and waits for it to come back through the push service.
//!
//! It comes back to Robrix itself, or on Apple platforms to the notification service extension,
//! which leaves a record of it in the data it shares with Robrix.

use std::{
    collections::BTreeMap,
    io::ErrorKind,
    path::PathBuf,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use makepad_widgets::{error, log, warning};
use matrix_sdk::Client;
use ruma::{UserId, serde::JsonObject};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::{
    sync::oneshot,
    task::JoinHandle,
    time::{Instant, sleep, sleep_until},
};
use uuid::Uuid;
use crate::{
    app_data_dir,
    notifications::{TEST_NOTIFICATION_TITLE, get_test_notification_body},
    persistence::{persistent_state_dir, write_file_atomically, write_file_atomically_blocking},
};
use super::{pusher::SavedPusher, ui::PushProvider};

/// Test pushes are about made-up events with IDs like this, so nothing takes them for real ones.
const TEST_EVENT_ID_PREFIX: &str = "$robrix-push-test-";
/// The room of test pushes, which no real room can be, unlike their event IDs, which old room versions let servers pick.
const TEST_ROOM_ID: &str = "!robrix-push-test:robrix.invalid";
/// How long a test push gets to come back.
const TEST_TIMEOUT: Duration = Duration::from_secs(30);
/// How long the gateway gets to take a test push.
const GATEWAY_TIMEOUT: Duration = Duration::from_secs(15);
/// How long a push service may refuse a test push before we take its word for it. Google's, for example, may only accept
/// pushes to a new endpoint a few seconds after it handed it out.
const MAX_REFUSED_TIME: Duration = Duration::from_secs(60);
/// How long we wait before sending a refused test push again.
const RESEND_DELAY: Duration = Duration::from_secs(3);
/// How often we look for the notification service extension's record of a test push.
const ARRIVAL_CHECK_INTERVAL: Duration = Duration::from_millis(100);
/// How late a test can end before we take it that Robrix was paused meanwhile, like in the background,
/// which could have kept its push from coming in.
const MAX_LATENESS: Duration = Duration::from_secs(3);
/// How long a push service that failed is skipped, after which it gets another chance.
const FAILURE_EXPIRY: Duration = Duration::from_secs(24 * 60 * 60);
const ARRIVALS_DIR_NAME: &str = "push_test_arrivals";
/// What the record of a test push holds if the notification service extension showed it as the test notification.
const SHOWN_RECORD: &[u8] = b"shown";
/// What a test push that the user didn't ask for says on Apple platforms if the notification service extension
/// fails to hide it.
const TEST_PUSH_TEXT: &str = "Robrix checked that notifications reach this device.";
const CHECKS_FILE_NAME: &str = "push_checks.json";

/// How a test push went.
#[derive(Debug)]
pub(super) enum TestOutcome {
    Arrived {
        /// Whether the notification service extension showed it as the test notification.
        is_shown: bool,
    },
    NotArrived,
    /// The push service refused the pushkey, so the homeserver's pushes would fail too.
    Rejected,
    /// The gateway couldn't send it, and why, for the log.
    GatewayFailed(String),
    /// We couldn't tell whether pushes come through, and why, in words the settings can show.
    Inconclusive(String),
}

/// A test push on its way.
pub(super) struct RunningTest {
    event_id: String,
    /// The push service whose pusher it tests.
    pub provider: PushProvider,
    pub pusher: SavedPusher,
    /// Whether the user asked for it, so a test notification shows once its push comes back.
    pub is_requested: bool,
    /// Tells the test that its push came to Robrix itself.
    arrived: Option<oneshot::Sender<()>>,
    pub task: JoinHandle<TestOutcome>,
}

impl RunningTest {
    /// Sends a test push to `pusher`'s gateway, and waits for it to come back through `provider`.
    /// With `resends_if_refused`, `provider` gets some time to accept it.
    pub fn start(client: &Client, provider: PushProvider, pusher: SavedPusher, is_requested: bool, resends_if_refused: bool) -> Self {
        let nonce = Uuid::new_v4().simple().to_string();
        let event_id = format!("{TEST_EVENT_ID_PREFIX}{nonce}");
        let mut data = pusher.data.clone();
        if let Some(Value::Object(payload)) = data.get_mut("default_payload") {
            // If the notification service extension shows a test the user asked for, it's the test notification,
            // which makes a sound like Robrix's own.
            if let Some(Value::Object(aps)) = payload.get_mut("aps") {
                let alert = if is_requested {
                    aps.insert("sound".into(), "default".into());
                    json!({"title": TEST_NOTIFICATION_TITLE, "body": get_test_notification_body(&provider.name)})
                } else {
                    json!({"body": TEST_PUSH_TEXT})
                };
                aps.insert("alert".into(), alert);
            }
            payload.insert("robrix_is_requested_test".into(), is_requested.into());
        }
        let (arrived, arrival) = oneshot::channel();
        let task = tokio::spawn(run_test(client.clone(), pusher.clone(), event_id.clone(), data, nonce, arrival, resends_if_refused));
        Self { event_id, provider, pusher, is_requested, arrived: Some(arrived), task }
    }

    /// Ends the test well if the push about `event_id` is its own.
    pub fn on_push_arrived(&mut self, event_id: &str) {
        if event_id == self.event_id && let Some(arrived) = self.arrived.take() {
            let _ = arrived.send(());
        }
    }
}

impl Drop for RunningTest {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Returns whether a push about `event_id` in `room_id` is a test push.
pub(crate) fn is_test_push(room_id: &str, event_id: &str) -> bool {
    room_id == TEST_ROOM_ID && event_id.starts_with(TEST_EVENT_ID_PREFIX)
}

/// Leaves a record that the test push about `event_id` in `room_id` came, and whether it shows as the test
/// notification, for the app's test to find. Returns whether it is a test push.
///
/// The notification service extension calls this, since only it gets Apple's pushes.
pub(crate) fn record_test_push_arrival(room_id: &str, event_id: &str, is_shown: bool) -> bool {
    if room_id != TEST_ROOM_ID { return false }
    let Some(nonce) = event_id.strip_prefix(TEST_EVENT_ID_PREFIX) else { return false };
    // The nonce names a file, so it can't be anything else.
    if !nonce.is_empty() && nonce.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
        log!("A test push came.");
        let record = if is_shown { SHOWN_RECORD } else { b"" };
        if let Err(e) = write_file_atomically_blocking(&get_arrivals_dir().join(nonce), record, false) {
            error!("Failed to record that a test push came: {e}");
        }
    }
    true
}

fn get_arrivals_dir() -> PathBuf {
    app_data_dir().join(ARRIVALS_DIR_NAME)
}

async fn run_test(
    client: Client,
    pusher: SavedPusher,
    event_id: String,
    data: JsonObject,
    nonce: String,
    arrival: oneshot::Receiver<()>,
    resends_if_refused: bool,
) -> TestOutcome {
    // Records of earlier tests' pushes that came too late.
    if let Err(e) = tokio::fs::remove_dir_all(get_arrivals_dir()).await && e.kind() != ErrorKind::NotFound {
        warning!("Failed to delete the records of earlier test pushes: {e}");
    }
    let last_send_time = Instant::now() + if resends_if_refused { MAX_REFUSED_TIME } else { Duration::ZERO };
    loop {
        let is_last_send = Instant::now() >= last_send_time;
        match send_test_push(&client, &pusher, &event_id, data.clone()).await {
            Ok(()) => break,
            Err(TestOutcome::Rejected) if !is_last_send => {
                log!("The push service refused a test push, so we send it again soon.");
                sleep(RESEND_DELAY).await;
            }
            Err(outcome) => return outcome,
        }
    }
    let deadline = Instant::now() + TEST_TIMEOUT;
    let arrival_file = get_arrivals_dir().join(nonce);
    let recorded = async {
        loop {
            if let Ok(record) = tokio::fs::read(&arrival_file).await { return record }
            sleep(ARRIVAL_CHECK_INTERVAL).await;
        }
    };
    let outcome = tokio::select! {
        // A push that came just before the deadline counts.
        biased;
        // A test push that comes to Robrix itself doesn't show.
        Ok(()) = arrival => TestOutcome::Arrived { is_shown: false },
        record = recorded => TestOutcome::Arrived { is_shown: record == SHOWN_RECORD },
        () = sleep_until(deadline) => match tokio::fs::read(&arrival_file).await {
            Ok(record) => TestOutcome::Arrived { is_shown: record == SHOWN_RECORD },
            Err(_) if Instant::now() > deadline + MAX_LATENESS => {
                TestOutcome::Inconclusive("Robrix was paused during the test".into())
            }
            Err(_) => TestOutcome::NotArrived,
        },
    };
    let _ = tokio::fs::remove_file(&arrival_file).await;
    outcome
}

/// Sends `pusher`'s gateway a test push the way the homeserver would send it a notification, with `data`
/// as the pusher's data.
async fn send_test_push(client: &Client, pusher: &SavedPusher, event_id: &str, mut data: JsonObject) -> Result<(), TestOutcome> {
    // The homeserver sends the pusher's data without its URL.
    data.insert("format".into(), "event_id_only".into());
    let notification = json!({
        "notification": {
            "event_id": event_id,
            "room_id": TEST_ROOM_ID,
            "prio": "high",
            "devices": [{ "app_id": pusher.app_id, "pushkey": pusher.pushkey, "data": data }],
        },
    });
    let request = client.http_client().raw()
        .post(&pusher.gateway)
        .header("content-type", "application/json")
        .body(notification.to_string())
        .timeout(GATEWAY_TIMEOUT);
    let response = match request.send().await {
        Ok(response) => response,
        // We may be offline, which says nothing about pushes.
        Err(e) => {
            warning!("Couldn't send a test push to the push gateway: {e}");
            return Err(TestOutcome::Inconclusive("couldn't reach the push gateway".into()));
        }
    };
    let status = response.status();
    // E.g., the gateway is over its limits, or the push service failed for a while. The homeserver sends
    // its notifications again later then, so they still come.
    if status.is_server_error() || status.as_u16() == 429 {
        warning!("The push gateway couldn't take a test push for now: it answered {status}");
        return Err(TestOutcome::Inconclusive("the push gateway is busy".into()));
    }
    if !status.is_success() {
        return Err(TestOutcome::GatewayFailed(format!("it answered {status}")));
    }
    // A gateway rejects a pushkey that can never work, and the homeserver then deletes its pusher.
    let body = response.bytes().await.ok().and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok());
    let rejected = body.as_ref()
        .and_then(|body| body.get("rejected"))
        .and_then(Value::as_array)
        .is_some_and(|rejected| rejected.iter().any(|pushkey| pushkey.as_str() == Some(pusher.pushkey.as_str())));
    if rejected {
        return Err(TestOutcome::Rejected);
    }
    Ok(())
}


/// What the tests found for an account: the pusher that passed, and the push services that failed recently.
///
/// Only the pusher manager uses it.
#[derive(Debug, Default, Serialize, Deserialize)]
pub(super) struct PushChecks {
    /// The pusher that last passed a test.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    passed: Option<SavedPusher>,
    /// The push services that failed, by ID.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    failures: BTreeMap<String, ProviderFailure>,
}

/// How a push service failed.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct ProviderFailure {
    /// When, in seconds since the Unix epoch.
    at: u64,
    /// Why, in words the settings can show.
    pub reason: String,
    /// Whether its test push didn't come, rather than registering with it failing.
    is_test: bool,
}

impl ProviderFailure {
    /// Returns whether it's too recent to give the push service another chance.
    pub fn is_recent(&self) -> bool {
        get_unix_time().saturating_sub(self.at) < FAILURE_EXPIRY.as_secs()
    }
}

impl PushChecks {
    pub fn has_passed(&self, pusher: &SavedPusher) -> bool {
        self.passed.as_ref() == Some(pusher)
    }

    /// Returns how the push service `provider_id` failed, unless it gets another chance: once that's long enough ago,
    /// if `can_test` says that a test can show right away whether it works now.
    pub fn get_failure(&self, provider_id: &str, can_test: bool) -> Option<&ProviderFailure> {
        self.failures.get(provider_id).filter(|failure| !can_test || failure.is_recent())
    }

    pub fn on_passed(&mut self, provider_id: &str, pusher: SavedPusher) {
        self.passed = Some(pusher);
        self.failures.remove(provider_id);
    }

    /// Notes that registering with the push service `provider_id` failed, or with `tested`, that this pusher of it
    /// failed its test.
    pub fn on_failed(&mut self, provider_id: &str, reason: String, tested: Option<&SavedPusher>) {
        if tested.is_some() && self.passed.as_ref() == tested {
            self.passed = None;
        }
        self.failures.insert(provider_id.to_owned(), ProviderFailure { at: get_unix_time(), reason, is_test: tested.is_some() });
    }

    /// Forgets that registering with the push service `provider_id` failed, since it worked since.
    /// Returns whether that changed anything.
    pub fn on_registered(&mut self, provider_id: &str) -> bool {
        let is_registration_failure = self.failures.get(provider_id).is_some_and(|failure| !failure.is_test);
        if is_registration_failure {
            self.failures.remove(provider_id);
        }
        is_registration_failure
    }

    /// Forgets the failures of every push service, or of `provider_id` only, so they get another chance.
    /// Returns whether that changed anything.
    pub fn forget_failures(&mut self, provider_id: Option<&str>) -> bool {
        match provider_id {
            Some(provider_id) => self.failures.remove(provider_id).is_some(),
            None => !std::mem::take(&mut self.failures).is_empty(),
        }
    }

    pub async fn load(user_id: &UserId) -> Self {
        let path = get_checks_file_path(user_id);
        match tokio::fs::read(&path).await {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .inspect_err(|e| error!("Failed to parse the push checks in {}: {e}", path.display()))
                .unwrap_or_default(),
            Err(e) if e.kind() == ErrorKind::NotFound => Self::default(),
            Err(e) => {
                error!("Failed to read the push checks from {}: {e}", path.display());
                Self::default()
            }
        }
    }

    pub async fn save(&self, user_id: &UserId) {
        let path = get_checks_file_path(user_id);
        let result = match serde_json::to_vec(self) {
            Ok(bytes) => write_file_atomically(&path, &bytes, false).await.map_err(anyhow::Error::from),
            Err(e) => Err(e.into()),
        };
        if let Err(e) = result {
            error!("Failed to save the push checks to {}: {e}", path.display());
        }
    }

    pub async fn delete(user_id: &UserId) {
        let path = get_checks_file_path(user_id);
        if let Err(e) = tokio::fs::remove_file(&path).await && e.kind() != ErrorKind::NotFound {
            error!("Failed to delete the push checks at {}: {e}", path.display());
        }
    }
}

fn get_checks_file_path(user_id: &UserId) -> PathBuf {
    persistent_state_dir(user_id).join(CHECKS_FILE_NAME)
}

fn get_unix_time() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
}
