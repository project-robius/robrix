#![recursion_limit = "256"]

use std::{path::Path, sync::OnceLock};

use makepad_widgets::ScriptNew;
use robius_directories::ProjectDirs;

pub use makepad_widgets;

#[macro_export]
macro_rules! live {
    ($($tt:tt)*) => {
        makepad_widgets::script! { $($tt)* }
    };
}

pub type LivePtr = makepad_widgets::ScriptValue;


pub fn widget_ref_from_live_ptr(
    cx: &mut makepad_widgets::Cx,
    ptr: Option<LivePtr>,
) -> makepad_widgets::WidgetRef {
    ptr.map_or_else(makepad_widgets::WidgetRef::empty, |value| {
        cx.with_vm(|vm| makepad_widgets::WidgetRef::script_from_value(vm, value))
    })
}

pub fn view_from_live_ptr(
    cx: &mut makepad_widgets::Cx,
    ptr: Option<LivePtr>,
) -> makepad_widgets::View {
    cx.with_vm(|vm| match ptr {
        Some(value) => makepad_widgets::View::script_from_value(vm, value),
        None => makepad_widgets::View::script_new(vm),
    })
}

/// Builds each template's widget during a collect run (makepad's `scan` module),
/// so a packaged app's precompiled shaders include the ones only those widgets use.
pub fn scan_live_ptrs(
    cx: &mut makepad_widgets::Cx,
    scan: &makepad_widgets::ScanEvent,
    scope: &mut makepad_widgets::Scope,
    ptrs: &[Option<LivePtr>],
) {
    for template in ptrs.iter().flatten().filter_map(|value| value.as_object()) {
        makepad_widgets::scan::scan_spawn(cx, scan, scope, makepad_widgets::LiveId(0), template);
    }
}

/// The top-level main application module.
pub mod app;
/// Function for loading and saving persistent application/session state.
pub mod persistence;
/// The settings screen and settings-related content/widgets.
pub mod settings;

/// Login screen
pub mod login;
/// Logout confirmation and state management
pub mod logout;
/// Core UI content: the main home screen (rooms list), room screen.
pub mod home;
/// User profile info and a user profile sliding pane.
pub mod profile;
/// A modal/dialog popup for interactive verification of users/devices.
mod verification_modal;
/// A modal/dialog popup for joining/leaving rooms, including confirming invite accept/reject.
mod join_leave_room_modal;
/// A modal/dialog popup for confirming that a user should be blocked or unblocked.
pub mod block_user_modal;
/// Moderating a room's members, and reporting messages, rooms, and users.
pub mod moderation;
/// A modal/dialog popup for confirming a moderation action, with an optional reason.
pub mod moderation_modal;
/// A modal/dialog popup for choosing which of a user's messages to remove from a room.
pub mod remove_messages_modal;
/// Shared UI components.
pub mod shared;
/// Generating text previews of timeline events/messages.
mod event_preview;
pub mod room;


/// All content related to TSP (Trust Spanning Protocol) wallets/identities.
#[cfg(feature = "tsp")]
pub mod tsp;
/// Dummy TSP module with placeholder widgets, for builds without TSP.
#[cfg(not(feature = "tsp"))]
pub mod tsp_dummy;


// Matrix stuff
pub mod sliding_sync;
pub mod space_service_sync;
pub mod threads_list_sync;
pub mod room_info_sync;
pub mod directory_search;
pub mod avatar_cache;
pub mod room_preview_cache;
pub mod media_cache;
pub mod verification;

pub mod utils;
pub mod temp_storage;
pub mod location;
pub mod image_utils;
pub mod notifications;

pub const APP_QUALIFIER: &str = "rs";
pub const APP_ORGANIZATION: &str = "robius";
pub const APP_NAME: &str = "robrix";

pub fn project_dir() -> &'static ProjectDirs {
    static ROBRIX_PROJECT_DIRS: OnceLock<ProjectDirs> = OnceLock::new();

    ROBRIX_PROJECT_DIRS.get_or_init(|| {
        ProjectDirs::from(APP_QUALIFIER, APP_ORGANIZATION, APP_NAME)
            .expect("Failed to obtain Robrix project directory")
    })
}

pub fn app_data_dir() -> &'static Path {
    project_dir().data_dir()
}

pub fn cache_dir() -> &'static Path {
    project_dir().cache_dir()
}
