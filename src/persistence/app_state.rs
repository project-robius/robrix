use std::{fmt::Debug, io::Write};

use makepad_widgets::*;
use serde::{self, Deserialize, Serialize, de::DeserializeOwned};
use matrix_sdk::ruma::{OwnedUserId, UserId, events::media_preview_config::MediaPreviewConfigEventContent};
use crate::{
    app::AppState, app_data_dir, notifications::NotificationPrefs, persistence::persistent_state_dir,
    settings::app_preferences::{AppPreferences, Appearance},
};

const LATEST_APP_STATE_FILE_NAME: &str = "latest_app_state.json";

const WINDOW_GEOM_STATE_FILE_NAME: &str = "window_geom_state.json";

const APPEARANCE_FILE_NAME: &str = "appearance.json";

const SIMPLER_TEXT_RENDERING_FILE_NAME: &str = "simpler_text_rendering.json";

const AUTOMATIC_BACK_PAGINATION_FILE_NAME: &str = "automatic_back_pagination.json";

const KEEP_RUNNING_WHEN_CLOSED_FILE_NAME: &str = "keep_running_when_closed.json";

const SINGLE_COLOR_TRAY_ICON_FILE_NAME: &str = "single_color_tray_icon.json";

const FIRST_CLOSE_NOTICE_SHOWN_FILE_NAME: &str = "first_close_notice_shown.json";

const CAN_RUN_WITHOUT_WINDOW_FILE_NAME: &str = "can_run_without_window.json";

const HIDE_WINDOW_ON_LOGIN_FILE_NAME: &str = "hide_window_on_login.json";

/// Persistable state of the window's size, position, and fullscreen status.
#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WindowGeomState {
    /// The window's size when it is *not* maximized or fullscreen. Every backend
    /// treats this as the size to un-maximize back to, so persisting the maximized
    /// size instead would leave the window screen-filling with no way back down.
    pub inner_size: (f64, f64),
    /// A tuple containing the x and y position of the window's top-left corner
    /// when it is *not* maximized or fullscreen, like `inner_size`.
    pub position: (f64, f64),
    /// Whether the window was maximized or fullscreen. This is makepad's legacy
    /// maximize-or-fullscreen flag; restoring it maximizes everywhere but macOS.
    pub is_fullscreen: bool,
}

/// Loads, tracks and saves [`WindowGeomState`].
///
/// The tracking exists because a window restored maximized never reports a floating
/// size or position of its own until the user un-maximizes it, so there would be nothing
/// but the maximized ones left to save.
#[derive(Default, Debug)]
pub struct WindowGeomTracker {
    floating_size: Option<Vec2d>,
    floating_position: Option<Vec2d>,
}

impl WindowGeomTracker {
    /// Restores the saved geometry onto the given `window_ref`.
    ///
    /// This should be used only after app startup.
    pub fn restore(&mut self, cx: &mut Cx, window_ref: WindowRef) -> anyhow::Result<()> {
        let path = app_data_dir().join(WINDOW_GEOM_STATE_FILE_NAME);
        let file = match std::fs::File::open(path) {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e.into()),
        };
        let geom: WindowGeomState = serde_json::from_reader(file).map_err(|e| anyhow::anyhow!(e))?;
        log!("Restoring window geometry: {geom:?}");
        let inner_size = dvec2(geom.inner_size.0, geom.inner_size.1);
        let position = dvec2(geom.position.0, geom.position.1);
        self.floating_size = Some(inner_size);
        self.floating_position = Some(position);
        window_ref.configure_window(
            cx,
            inner_size,
            position,
            geom.is_fullscreen,
            "Robrix".to_string(),
        );
        Ok(())
    }

    /// Updates the latest known window geometry based on the given new geom.
    pub fn observe(&mut self, geom: &WindowGeom) {
        if !geom.is_fullscreen && geom.inner_size.x > 0.0 && geom.inner_size.y > 0.0 {
            self.floating_size = Some(geom.inner_size);
            self.floating_position = Some(geom.position);
        }
    }

    /// Saves the window's geometry to persistent storage.
    pub fn save(&self, cx: &Cx, window_ref: WindowRef) -> anyhow::Result<()> {
        // Undo any UI-zoom override, since `configure_window` takes native points.
        let (layout_to_native, layout_to_pixels) = window_ref.window_id()
            .map(|id| {
                let window = &cx.windows[id];
                let dpi_factor = window.effective_dpi_factor();
                (dpi_factor / window.native_dpi_factor(), dpi_factor)
            })
            .unwrap_or((1.0, 1.0));
        let is_fullscreen = window_ref.is_fullscreen(cx);
        let current_size = window_ref.get_inner_size(cx);
        // If Robrix started without its window and nobody opened it, there's nothing new to save.
        if current_size.x <= 0.0 || current_size.y <= 0.0 {
            return Ok(());
        }
        // While maximized/fullscreen, the current size IS the maximized size,
        // so we need to keep the previous floating (non-maximized) window size
        // so that we'll have something to go back to upon de-maximizing the window.
        let inner_size = match self.floating_size {
            Some(size) if is_fullscreen => size,
            _ => current_size,
        } * layout_to_native;
        // `get_position` is already in the units `configure_window` expects (physical
        // screen pixels on Windows/X11, points on macOS), so no DPI adjustment here.
        let current_position = window_ref.get_position(cx);
        let current_area = Rect { pos: current_position, size: current_size * layout_to_pixels };
        let position = match self.floating_position {
            // If a maximized window was moved to another monitor, its floating position
            // is still on the old one, where the window shouldn't open again.
            Some(position) if is_fullscreen && current_area.contains(position) => position,
            _ => current_position,
        };
        let geom = WindowGeomState {
            inner_size: (inner_size.x, inner_size.y),
            position: (position.x, position.y),
            is_fullscreen,
        };
        std::fs::write(
            app_data_dir().join(WINDOW_GEOM_STATE_FILE_NAME),
            serde_json::to_string(&geom)?,
        )?;
        log!("Successfully saved window geometry: {geom:?}");
        Ok(())
    }
}

/// Loads the saved [`Appearance`], or the default if there isn't a valid one.
pub fn load_appearance() -> Appearance {
    load_device_setting(APPEARANCE_FILE_NAME)
}

/// Saves the given [`Appearance`] to persistent storage.
pub fn save_appearance(appearance: Appearance) -> anyhow::Result<()> {
    save_device_setting(APPEARANCE_FILE_NAME, appearance)
}

/// Loads whether text uses simpler rendering on this device, which is off by default.
pub fn load_simpler_text_rendering() -> bool {
    load_device_setting(SIMPLER_TEXT_RENDERING_FILE_NAME)
}

/// Saves whether text uses simpler rendering on this device.
pub fn save_simpler_text_rendering(enabled: bool) -> anyhow::Result<()> {
    save_device_setting(SIMPLER_TEXT_RENDERING_FILE_NAME, enabled)
}

/// Loads whether the SDK back-paginates rooms in the background on this device, which is on by default.
pub fn load_automatic_back_pagination() -> bool {
    load_device_setting::<Option<bool>>(AUTOMATIC_BACK_PAGINATION_FILE_NAME).unwrap_or(true)
}

/// Saves whether the SDK back-paginates rooms in the background on this device.
pub fn save_automatic_back_pagination(enabled: bool) -> anyhow::Result<()> {
    save_device_setting(AUTOMATIC_BACK_PAGINATION_FILE_NAME, enabled)
}

/// Loads whether Robrix keeps running on this device after its window closes, which is on by default.
pub fn load_keep_running_when_closed() -> bool {
    load_device_setting::<Option<bool>>(KEEP_RUNNING_WHEN_CLOSED_FILE_NAME).unwrap_or(true)
}

/// Saves whether Robrix keeps running on this device after its window closes.
pub fn save_keep_running_when_closed(enabled: bool) -> anyhow::Result<()> {
    save_device_setting(KEEP_RUNNING_WHEN_CLOSED_FILE_NAME, enabled)
}

/// Loads whether the tray icon has a single color on this device, which is off by default.
pub fn load_single_color_tray_icon() -> bool {
    load_device_setting(SINGLE_COLOR_TRAY_ICON_FILE_NAME)
}

/// Saves whether the tray icon has a single color on this device.
pub fn save_single_color_tray_icon(enabled: bool) -> anyhow::Result<()> {
    save_device_setting(SINGLE_COLOR_TRAY_ICON_FILE_NAME, enabled)
}

/// Loads whether we already told the user on this device that Robrix keeps running after its window closes.
pub fn load_is_first_close_notice_shown() -> bool {
    load_device_setting(FIRST_CLOSE_NOTICE_SHOWN_FILE_NAME)
}

/// Saves that we told the user on this device that Robrix keeps running after its window closes.
pub fn save_is_first_close_notice_shown() -> anyhow::Result<()> {
    save_device_setting(FIRST_CLOSE_NOTICE_SHOWN_FILE_NAME, true)
}

/// Loads whether the user could get back to Robrix without its window when we last checked on this device.
pub fn load_can_run_without_window() -> bool {
    load_device_setting(CAN_RUN_WITHOUT_WINDOW_FILE_NAME)
}

/// Saves whether the user can get back to Robrix without its window on this device.
pub fn save_can_run_without_window(can_run: bool) -> anyhow::Result<()> {
    save_device_setting(CAN_RUN_WITHOUT_WINDOW_FILE_NAME, can_run)
}

/// Loads whether Robrix hides its window on this device if it starts as the user logs in to their computer,
/// which is on by default.
pub fn load_hide_window_on_login() -> bool {
    load_device_setting::<Option<bool>>(HIDE_WINDOW_ON_LOGIN_FILE_NAME).unwrap_or(true)
}

/// Saves whether Robrix hides its window on this device if it starts as the user logs in to their computer.
pub fn save_hide_window_on_login(enabled: bool) -> anyhow::Result<()> {
    save_device_setting(HIDE_WINDOW_ON_LOGIN_FILE_NAME, enabled)
}

/// Save the current app state to persistent storage.
pub fn save_app_state(app_state: AppState, user_id: OwnedUserId) -> anyhow::Result<()> {
    let bytes = serialize_app_state(&app_state)?;
    save_app_state_bytes(&bytes, &user_id)
}

/// Serializes the current app state into the same format used by [`save_app_state`].
pub fn serialize_app_state(app_state: &AppState) -> anyhow::Result<Vec<u8>> {
    Ok(serde_json::to_vec(app_state)?)
}

/// Save pre-serialized app state bytes to persistent storage.
pub fn save_app_state_bytes(app_state_json: &[u8], user_id: &UserId) -> anyhow::Result<()> {
    let state_dir = persistent_state_dir(user_id);
    std::fs::create_dir_all(&state_dir)?;
    let file = std::fs::File::create(state_dir.join(LATEST_APP_STATE_FILE_NAME))?;
    let mut writer = std::io::BufWriter::new(file);
    writer.write_all(app_state_json)?;
    writer.flush()?;
    log!("Successfully saved app state to persistent storage.");
    Ok(())
}


/// Loads the App state from persistent storage.
///
/// Return values:
/// * `Ok(Some(app_state))` if a saved state file was found and parsed.
/// * `Ok(None)` if no saved file exists, or if the file existed but wasn't valid.
/// * `Err` if there was a functional error in trying to read the saved state file.
pub async fn load_app_state(user_id: &UserId) -> anyhow::Result<Option<AppState>> {
    let state_path = persistent_state_dir(user_id).join(LATEST_APP_STATE_FILE_NAME);
    let file_bytes = match tokio::fs::read(&state_path).await {
        Ok(fb) => fb,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            log!("No saved app state found, using default.");
            return Ok(None);
        }
        Err(e) => return Err(e.into()),
    };
    match serde_json::from_slice(&file_bytes) {
        Ok(app_state) => {
            log!("Successfully loaded app state from persistent storage.");
            Ok(Some(app_state))
        }
        Err(e) => {
            error!(
                "Failed to deserialize app state: {e}. This may be due to an incompatible format from a previous version."
            );

            // Backup the old file to preserve user's data
            let backup_path = state_path.with_extension("json.bak");
            if let Err(backup_err) = tokio::fs::rename(&state_path, &backup_path).await {
                error!("Failed to backup old app state file: {}", backup_err);
            } else {
                log!("Old app state backed up to: {:?}", backup_path);
            }

            log!("Using default app state. Your previous tabs and selections will be reset.");
            Ok(None)
        }
    }
}

/// The parts of the saved app state that code without a UI needs.
#[derive(Deserialize)]
struct SavedAppPrefs {
    #[serde(default, deserialize_with = "crate::utils::deserialize_or_default")]
    app_prefs: AppPreferences,
    #[serde(default, deserialize_with = "crate::utils::deserialize_or_default")]
    unsaved_media_preview_config: MediaPreviewConfigEventContent,
}

/// Loads just the preferences from the saved app state, for code that runs without a UI.
///
/// Unlike [`load_app_state`], this never moves a file it can't read.
pub async fn load_saved_app_prefs(user_id: &UserId) -> Option<AppPreferences> {
    load_saved_app_prefs_and_media_config(user_id).await.map(|saved| saved.app_prefs)
}

/// Loads the notification prefs that a UI would give the notifications task, from the saved app state,
/// or the defaults if there isn't one.
pub(crate) async fn load_saved_notification_prefs(user_id: &UserId) -> NotificationPrefs {
    match load_saved_app_prefs_and_media_config(user_id).await {
        Some(saved) => NotificationPrefs {
            is_auto_show_media_unsaved: saved.unsaved_media_preview_config.media_previews.is_some(),
            ..NotificationPrefs::from(&saved.app_prefs)
        },
        None => NotificationPrefs::default(),
    }
}

async fn load_saved_app_prefs_and_media_config(user_id: &UserId) -> Option<SavedAppPrefs> {
    let state_path = persistent_state_dir(user_id).join(LATEST_APP_STATE_FILE_NAME);
    let Ok(bytes) = tokio::fs::read(state_path).await else { return None };
    serde_json::from_slice::<SavedAppPrefs>(&bytes)
        .inspect_err(|e| warning!("Failed to read the preferences in the saved app state: {e}"))
        .ok()
}

/// Loads a setting we save per device rather than per account, or its default if there isn't a valid one.
fn load_device_setting<T: DeserializeOwned + Default>(file_name: &str) -> T {
    let path = app_data_dir().join(file_name);
    let Ok(bytes) = std::fs::read(path) else { return T::default() };
    serde_json::from_slice(&bytes).unwrap_or_else(|e| {
        error!("Failed to parse the saved {file_name}: {e}");
        T::default()
    })
}

fn save_device_setting<T: Serialize + Debug>(file_name: &str, setting: T) -> anyhow::Result<()> {
    // Nothing else may have made it yet on the first start.
    std::fs::create_dir_all(app_data_dir())?;
    std::fs::write(
        app_data_dir().join(file_name),
        serde_json::to_string(&setting)?,
    )?;
    log!("Successfully saved {file_name}: {setting:?}");
    Ok(())
}

