//! Setting and deleting the account's pusher on its homeserver, and the saved record of it.

use std::{io::ErrorKind, path::PathBuf, time::Duration};
use makepad_widgets::{error, log, warning};
use matrix_sdk::Client;
use robius_push::{ApnsEnvironment, Endpoint, FcmGateway, Provider, ProviderKind, RegisterOptions};
use ruma::{
    UserId,
    api::client::push::{PusherIds, PusherInit, PusherKind},
    push::{HttpPusherData, PushFormat},
    serde::{Base64, JsonObject},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::time::timeout;
use url::Url;
use crate::{
    notifications::APP_ID,
    persistence::{get_or_create_push_account_key, persistent_state_dir, write_file_atomically},
    utils::explain_matrix_error,
};

/// The app name of every pusher that Robrix sets, on all of the account's devices and in all builds.
pub(super) const PUSHER_APP_NAME: &str = "Robrix";
const PUSHER_FILE_NAME: &str = "pusher.json";
/// The Matrix push gateway that UnifiedPush runs for any Web Push endpoint, for push servers without their own.
const UNIFIEDPUSH_MATRIX_GATEWAY: &str = "https://matrix.gateway.unifiedpush.org/_matrix/push/v1/notify";
/// Where a push gateway takes the homeserver's notifications.
const PUSH_GATEWAY_PATH: &str = "/_matrix/push/v1/notify";
/// The push gateway that builds without `ROBRIX_PUSH_GATEWAY` use: robius-push-gateway as GOSIM deploys it
/// (see `packaging/push-notifications.md`).
const DEFAULT_PUSH_GATEWAY: Option<&str> = Some("https://push.robius.rs/_matrix/push/v1/notify");
/// The Matrix push gateway that sends this build's pushes to APNs and to Google Play services, set at build time.
/// An empty value, like an unset GitHub variable gives, means the default.
const PUSH_GATEWAY: Option<&str> = match option_env!("ROBRIX_PUSH_GATEWAY") {
    Some(gateway) if !gateway.is_empty() => Some(gateway),
    _ => DEFAULT_PUSH_GATEWAY,
};
/// The Matrix push gateway for APNs, if it isn't `PUSH_GATEWAY`: e.g., Sygnal, if that one can't reach APNs.
const APNS_PUSH_GATEWAY: Option<&str> = match option_env!("ROBRIX_APNS_PUSH_GATEWAY") {
    Some(gateway) if !gateway.is_empty() => Some(gateway),
    _ => PUSH_GATEWAY,
};
/// The VAPID public key of Robrix's push gateway. Google Play services registers with it,
/// so that FCM takes the pushes that the gateway signs with its private key.
const PUSH_GATEWAY_VAPID_KEY: &str = "BPJk2uuKRooJE1JaqtCmixoJUNcf2Oivz9PRk3mbJ31c92m96hLUafyqtVC1VB17WdF7FZOqtxdk3eWbSiG8ths";
/// FCM's own Web Push endpoint for a token, which Google Play services gives for the gateway's VAPID key.
const FCM_ENDPOINT_TEMPLATE: &str = "https://fcm.googleapis.com/fcm/send/{token}";
const FCM_ENDPOINT_PREFIX: &str = "https://fcm.googleapis.com/fcm/send/";
const NO_PUSH_GATEWAY: &str = "this build of Robrix has no push gateway";
/// How long the homeserver gets to set or delete a pusher.
pub(super) const HOMESERVER_TIMEOUT: Duration = Duration::from_secs(30);
/// How long a push server gets to say whether it has its own Matrix gateway.
const GATEWAY_DISCOVERY_TIMEOUT: Duration = Duration::from_secs(10);

/// The pusher we last set for an account, so we can delete it once its endpoint changes or the account logs out.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct SavedPusher {
    pub pushkey: String,
    pub app_id: String,
    pub gateway: String,
    /// What the gateway gets along with each notification, besides the format: e.g., the keys to encrypt it with.
    #[serde(default, skip_serializing_if = "JsonObject::is_empty")]
    pub data: JsonObject,
}

impl SavedPusher {
    fn ids(&self) -> PusherIds {
        PusherIds::new(self.pushkey.clone(), self.app_id.clone())
    }
}

/// Why push can't work, or why setting or deleting a pusher failed, in words the settings can show.
#[derive(Clone, Debug)]
pub(super) enum PusherError {
    /// Push can't work with this endpoint or provider, so there's nothing to retry.
    Unavailable(String),
    Failed { message: String, is_retryable: bool },
}

/// Returns why push can't work with `provider` in this build, if it can't.
pub(super) fn get_unusable_reason(provider: &Provider) -> Option<String> {
    match provider.kind {
        ProviderKind::Apns if APNS_PUSH_GATEWAY.is_none() => Some(NO_PUSH_GATEWAY.into()),
        // No Matrix push gateway sends to WNS.
        ProviderKind::Wns => Some("Windows isn't supported yet".into()),
        _ => None,
    }
}

/// Returns the options that the account `user_id` registers with, whichever push service it uses.
pub(super) fn get_register_options(user_id: &UserId) -> RegisterOptions {
    // Some push services show the description, so the user can tell which account it's for.
    let options = RegisterOptions::new().description(user_id.as_str());
    match PUSH_GATEWAY {
        // Google Play services then registers with our gateway's key, and gives endpoints that only it can push to.
        Some(_) => options.fcm_gateway(FcmGateway {
            vapid_public_key: PUSH_GATEWAY_VAPID_KEY.into(),
            endpoint_template: FCM_ENDPOINT_TEMPLATE.into(),
        }),
        // Google Play services goes through UnifiedPush's public FCM gateway.
        None => options,
    }
}

/// Sets the account's pusher for `endpoint`, replacing the one we set for an older endpoint.
pub(super) async fn set_pusher(client: &Client, user_id: &UserId, endpoint: &Endpoint) -> Result<SavedPusher, PusherError> {
    let pusher = get_pusher_for_endpoint(client, user_id, endpoint).await?;
    // A pusher for an older endpoint would keep pushing to it.
    if let Some(old_pusher) = load_saved_pusher(user_id).await
        && (&old_pusher.pushkey, &old_pusher.app_id) != (&pusher.pushkey, &pusher.app_id)
    {
        match timeout(HOMESERVER_TIMEOUT, client.pusher().delete(old_pusher.ids())).await {
            Ok(Ok(())) => log!("Deleted the pusher for the old push endpoint of {user_id}."),
            Ok(Err(e)) => warning!("Couldn't delete the pusher for the old push endpoint of {user_id}: {e}"),
            Err(_) => warning!("Timed out deleting the pusher for the old push endpoint of {user_id}."),
        }
    }
    let mut data = HttpPusherData::new(pusher.gateway.clone());
    // The notifications task gets the message from sync, so the push only needs to say which one it's about.
    data.format = Some(PushFormat::EventIdOnly);
    data.data = pusher.data.clone();
    let device_display_name = match client.encryption().get_own_device().await {
        Ok(Some(device)) => device.display_name().map(ToOwned::to_owned),
        _ => None,
    };
    let init = PusherInit {
        ids: pusher.ids(),
        kind: PusherKind::Http(data),
        app_display_name: PUSHER_APP_NAME.into(),
        device_display_name: device_display_name.unwrap_or_else(|| "Robrix".into()),
        profile_tag: None,
        lang: "en".into(),
    };
    match timeout(HOMESERVER_TIMEOUT, client.pusher().set(init.into(), false)).await {
        Ok(Ok(())) => {}
        Ok(Err(e)) => return Err(to_pusher_error(&e)),
        Err(_) => return Err(homeserver_unreachable()),
    }
    save_pusher(user_id, &pusher).await;
    Ok(pusher)
}

/// Deletes the account's pusher that we last set, if there is one, waiting at most `max_wait`.
/// A failure comes with that pusher, so it can be deleted again later.
pub(super) async fn delete_saved_pusher(client: &Client, user_id: &UserId, max_wait: Duration) -> Result<(), Box<(SavedPusher, PusherError)>> {
    let Some(pusher) = load_saved_pusher(user_id).await else { return Ok(()) };
    delete_pusher(client, user_id, &pusher, max_wait).await.map_err(|error| Box::new((pusher, error)))
}

/// Deletes `pusher` from the account, waiting at most `max_wait`.
pub(super) async fn delete_pusher(client: &Client, user_id: &UserId, pusher: &SavedPusher, max_wait: Duration) -> Result<(), PusherError> {
    let result = match timeout(max_wait, client.pusher().delete(pusher.ids())).await {
        Ok(Ok(())) => Ok(()),
        Ok(Err(e)) => Err(to_pusher_error(&e)),
        Err(_) => Err(homeserver_unreachable()),
    };
    // We keep the saved pusher only to try again, which won't change the homeserver's mind after a refusal.
    // A newer pusher may have replaced it meanwhile, which stays.
    if !matches!(result, Err(PusherError::Failed { is_retryable: true, .. }))
        && load_saved_pusher(user_id).await.as_ref() == Some(pusher)
    {
        forget_saved_pusher(user_id).await;
    }
    result
}

/// Returns the pusher for `endpoint` of the account `user_id`.
async fn get_pusher_for_endpoint(client: &Client, user_id: &UserId, endpoint: &Endpoint) -> Result<SavedPusher, PusherError> {
    match endpoint {
        Endpoint::WebPush { url, public_key, auth } => {
            // The spec limits pushkeys to 512 bytes.
            if url.len() > 512 {
                return Err(PusherError::Unavailable("the push service's address is too long".into()));
            }
            let app_id = format!("{APP_ID}.webpush");
            // FCM only takes pushes that our gateway signs for the key we registered with Google Play services.
            if url.starts_with(FCM_ENDPOINT_PREFIX) {
                let Some(gateway) = PUSH_GATEWAY else {
                    return Err(PusherError::Unavailable(NO_PUSH_GATEWAY.into()));
                };
                let mut data = JsonObject::new();
                // The gateway encrypts each push for this device with these, so Google can't read it.
                data.insert("p256dh".into(), public_key.clone().into());
                data.insert("auth".into(), auth.clone().into());
                return Ok(SavedPusher { pushkey: url.clone(), app_id, gateway: gateway.to_owned(), data });
            }
            let gateway = discover_matrix_gateway(client, url).await?;
            Ok(SavedPusher { pushkey: url.clone(), app_id, gateway, data: JsonObject::new() })
        }
        Endpoint::Apns { token, environment, topic } => {
            let Some(gateway) = APNS_PUSH_GATEWAY else {
                return Err(PusherError::Unavailable(NO_PUSH_GATEWAY.into()));
            };
            let Some(pushkey) = get_apns_pushkey(token) else {
                return Err(PusherError::Failed { message: "the push service gave an invalid token".into(), is_retryable: false });
            };
            // The gateway sends to APNs's sandbox or production servers by app ID.
            let app_id = match environment {
                ApnsEnvironment::Development => format!("{topic}.apns.dev"),
                ApnsEnvironment::Production => format!("{topic}.apns"),
            };
            // What the push shows if the notification service extension can't show the message itself.
            let mut default_payload = json!({"aps": {"mutable-content": 1, "alert": {"body": "New message"}}});
            // Tells the extension which account the push is for, without telling Apple or the gateway.
            // Without it, the extension takes the push for the most recent account's.
            match get_or_create_push_account_key(user_id).await {
                Ok(key) => default_payload["robrix_account"] = key.into(),
                Err(e) => error!("Failed to save the key that tells which account a push is for: {e}"),
            }
            // The homeserver also says when the number of rooms with unread messages changes, like when the user reads some
            // on another device. With this, the gateway passes that on, so the extension takes down their notifications.
            let mut badge_payload = default_payload.clone();
            badge_payload["aps"]["alert"]["body"] = "You read messages on another device.".into();
            badge_payload["aps"]["interruption-level"] = "passive".into();
            let mut data = JsonObject::new();
            data.insert("default_payload".into(), default_payload);
            data.insert("badge_payload".into(), badge_payload);
            // It also comes if the device was offline, even though it can take the place of the push for the newest message,
            // since the extension then gets that message itself.
            data.insert("keep_badge_updates".into(), true.into());
            Ok(SavedPusher { pushkey, app_id, gateway: gateway.to_owned(), data })
        }
        Endpoint::Wns { .. } => Err(PusherError::Unavailable("Windows isn't supported yet".into())),
        _ => Err(PusherError::Unavailable("Robrix doesn't support this push service".into())),
    }
}

/// Returns the Matrix gateway of the push server at `endpoint_url` if it has one, else UnifiedPush's.
async fn discover_matrix_gateway(client: &Client, endpoint_url: &str) -> Result<String, PusherError> {
    let Ok(url) = Url::parse(endpoint_url) else {
        return Err(PusherError::Failed { message: "the push service gave an invalid address".into(), is_retryable: false });
    };
    if !url.origin().is_tuple() {
        return Ok(UNIFIEDPUSH_MATRIX_GATEWAY.into());
    }
    let gateway = format!("{}{PUSH_GATEWAY_PATH}", url.origin().ascii_serialization());
    let request = client.http_client().raw().get(&gateway).timeout(GATEWAY_DISCOVERY_TIMEOUT);
    match request.send().await {
        Ok(response) if response.status().is_success() => {
            let body = response.bytes().await.ok().and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok());
            if body.as_ref().and_then(|body| body.pointer("/unifiedpush/gateway")).and_then(Value::as_str) == Some("matrix") {
                return Ok(gateway);
            }
            Ok(UNIFIEDPUSH_MATRIX_GATEWAY.into())
        }
        Ok(_) => Ok(UNIFIEDPUSH_MATRIX_GATEWAY.into()),
        // We may be offline, and then UnifiedPush's gateway could be the wrong one.
        Err(e) => {
            warning!("Couldn't ask the push server whether it has a Matrix gateway: {e}");
            Err(PusherError::Failed { message: "couldn't reach the push server".into(), is_retryable: true })
        }
    }
}

/// Returns the pushkey for an APNs device token: its bytes in padded base64, which gateways like Sygnal expect.
fn get_apns_pushkey(token: &str) -> Option<String> {
    if token.is_empty() || !token.len().is_multiple_of(2) { return None }
    let bytes = (0..token.len()).step_by(2)
        .map(|index| token.get(index..index + 2).and_then(|byte| u8::from_str_radix(byte, 16).ok()))
        .collect::<Option<Vec<u8>>>()?;
    let mut pushkey: String = Base64::<ruma::serde::base64::Standard, _>::new(bytes).encode();
    while !pushkey.len().is_multiple_of(4) {
        pushkey.push('=');
    }
    Some(pushkey)
}

pub(super) fn to_pusher_error(error: &matrix_sdk::Error) -> PusherError {
    match error.as_client_api_error() {
        Some(api_error) => {
            error!("The homeserver refused a request about our pusher: {error:?}");
            PusherError::Failed {
                message: format!("your homeserver refused it: {}", explain_matrix_error(error).trim_end_matches('.')),
                is_retryable: api_error.status_code.is_server_error() || api_error.status_code.as_u16() == 429,
            }
        }
        None => homeserver_unreachable(),
    }
}

pub(super) fn homeserver_unreachable() -> PusherError {
    PusherError::Failed { message: "couldn't reach your homeserver".into(), is_retryable: true }
}

fn get_pusher_file_path(user_id: &UserId) -> PathBuf {
    persistent_state_dir(user_id).join(PUSHER_FILE_NAME)
}

pub(super) async fn load_saved_pusher(user_id: &UserId) -> Option<SavedPusher> {
    let path = get_pusher_file_path(user_id);
    let bytes = match tokio::fs::read(&path).await {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == ErrorKind::NotFound => return None,
        Err(e) => {
            error!("Failed to read the saved pusher from {}: {e}", path.display());
            return None;
        }
    };
    serde_json::from_slice(&bytes)
        .inspect_err(|e| error!("Failed to parse the saved pusher in {}: {e}", path.display()))
        .ok()
}

async fn save_pusher(user_id: &UserId, pusher: &SavedPusher) {
    let path = get_pusher_file_path(user_id);
    let result = match serde_json::to_vec(pusher) {
        Ok(bytes) => write_file_atomically(&path, &bytes, true).await.map_err(anyhow::Error::from),
        Err(e) => Err(e.into()),
    };
    if let Err(e) = result {
        error!("Failed to save the pusher to {}: {e}", path.display());
    }
}

pub(super) async fn forget_saved_pusher(user_id: &UserId) {
    let path = get_pusher_file_path(user_id);
    if let Err(e) = tokio::fs::remove_file(&path).await && e.kind() != ErrorKind::NotFound {
        error!("Failed to delete the saved pusher at {}: {e}", path.display());
    }
}
