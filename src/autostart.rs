//! Starts Robrix automatically when the user logs in to their computer, which is off until they turn it on in the settings.
//! The system remembers that choice. See `system_tray` for how such a start hides the window.

use std::thread;
use makepad_widgets::{Cx, error};
use robius_autostart::{Autostart, Status};
use crate::notifications::{APP_ID, APP_NAME};

/// Posted to the UI thread. This is NOT a widget action.
#[derive(Debug)]
pub(crate) enum AutostartAction {
    /// The answer to [`check_status()`].
    Checked(Status),
    /// The result of [`set_enabled()`].
    Changed {
        is_enabled: bool,
        result: robius_autostart::Result<Status>,
    },
}

fn autostart() -> Autostart {
    let autostart = Autostart::new(APP_ID, APP_NAME);
    // Our Linux packages name their desktop entry after the program.
    if cfg!(packaging_build) { autostart.set_desktop_entry("robrix") } else { autostart }
}

/// Call once per process, before any UI.
pub fn init_process() {
    autostart().init();
}

/// Returns whether the user logging in to their computer started this process, which macOS only tells us by App's Startup.
pub fn was_started_at_login() -> bool {
    autostart().was_started_at_login()
}

/// Returns whether this system can start Robrix automatically.
pub fn is_supported() -> bool {
    autostart().is_supported()
}

/// Asks the system whether it starts Robrix automatically, which the user can also change in the system's settings.
pub fn check_status() {
    thread::spawn(|| match autostart().get_status() {
        Ok(status) => Cx::post_action(AutostartAction::Checked(status)),
        Err(e) => error!("Failed to check whether Robrix starts automatically: {e}"),
    });
}

/// Sets whether the system starts Robrix automatically.
pub fn set_enabled(is_enabled: bool) {
    thread::spawn(move || {
        let result = autostart().set_enabled(is_enabled);
        Cx::post_action(AutostartAction::Changed { is_enabled, result });
    });
}

/// Opens the page of the system's settings that decides which apps may start automatically.
pub fn open_system_settings() {
    if let Err(e) = robius_autostart::open_settings() {
        error!("Failed to open the system's settings for apps that start automatically: {e}");
    }
}
