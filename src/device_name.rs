//! What homeservers and other people get to know about the device that Robrix runs on.

use makepad_widgets::warning;
use matrix_sdk::{ruma::api::client::device::get_device, Client};
use robius_device_info::DeviceInfo;

/// How much of a model's name we use, since homeservers can refuse a device name with more than 100 characters.
const MAX_MODEL_CHARS: usize = 60;

/// The word "unknown" in all languages of homeservers with OAuth, like matrix.org.
///
/// Until Robrix told them which device it runs on, they called each of them "Robrix on Unknown device".
const UNKNOWN_TEXTS: [&str; 18] = [
    "Unknown", "Bilinmeyen", "desconhecido", "inconnu", "Ismeretlen", "Neznámé", "Nieznane", "Noma’lum", "Okänd",
    "Onbekend", "Tundmatu", "Tuntematon", "Ukendt", "Ukjent", "Unbekanntes", "Невідомий", "Неизвестное", "未知",
];

/// Returns the name for a new login on this device, e.g., "Robrix on iPhone 17 Pro via password".
///
/// The `login_method` is "password", "SSO", or "OAuth".
pub fn device_name(login_method: &str) -> String {
    let DeviceInfo { model_name, os_name, .. } = robius_device_info::get();
    match model_name.or(os_name) {
        Some(device) => format!("Robrix on {} via {login_method}", shorten(&device)),
        None => format!("Robrix via {login_method}"),
    }
}

/// Returns our `User-Agent` header, e.g., "Robrix/1.0.0 (iPhone 17 Pro; iOS 27.2)".
///
/// With OAuth, the homeserver gets the device's name from it.
pub fn user_agent() -> String {
    let DeviceInfo { model_name, model_code, os_name, os_version, .. } = robius_device_info::get();
    let mut os = os_name.unwrap_or_else(|| "Unknown OS".to_owned());
    // A header can't contain every character, so a model whose name is in Chinese goes by its code.
    let device = [model_name, model_code].into_iter().flatten().find(|name| name.is_ascii()).unwrap_or_else(|| os.clone());
    if let Some(version) = os_version {
        os = format!("{os} {version}");
    }
    // Semicolons separate these parts, so the name can't have any.
    format!("Robrix/{} ({}; {os})", env!("CARGO_PKG_VERSION"), shorten(&device).replace(';', ","))
        .replace(|character: char| !matches!(character, ' '..='~'), "")
}

fn shorten(device: &str) -> String {
    device.chars().take(MAX_MODEL_CHARS).collect()
}

/// Sets the name of the device that `client` is logged in on, or only logs why it couldn't.
pub async fn set_device_name(client: Client, login_method: &'static str) {
    let Some(device_id) = client.device_id() else { return };
    if let Err(e) = client.rename_device(device_id, &device_name(login_method)).await {
        warning!("Failed to set this device's name: {e}");
    }
}

/// Renames the device that `client` is logged in on if it still has a name from an older version of Robrix,
/// which didn't tell people which device that is.
pub async fn replace_old_device_name(client: Client) {
    let Ok(Some(device)) = client.encryption().get_own_device().await else { return };
    if device.display_name().and_then(old_name_login_method).is_none() { return }
    // The user may have picked another name since our last sync, which we don't want to replace.
    match client.send(get_device::v3::Request::new(device.device_id().to_owned())).await {
        Ok(response) => if let Some(login_method) = response.device.display_name.as_deref().and_then(old_name_login_method) {
            set_device_name(client, login_method).await;
        },
        Err(e) => warning!("Failed to get this device's name: {e}"),
    }
}

/// Returns how the user logged in on a device whose name comes from an older version of Robrix.
fn old_name_login_method(device_name: &str) -> Option<&'static str> {
    match device_name {
        "robrix-un-pw" => Some("password"),
        "robrix-sso" => Some("SSO"),
        // This is a new name, even if the device's model is called something like "Unknown Product".
        name if name.contains(" via ") => None,
        name if name.contains("Robrix") && UNKNOWN_TEXTS.iter().any(|text| name.contains(text)) => Some("OAuth"),
        _ => None,
    }
}
