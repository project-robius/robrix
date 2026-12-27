#![recursion_limit = "256"]

use std::{path::{Path, PathBuf}, sync::OnceLock};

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
pub mod leftover_rooms_sync;
pub mod unreads_sync;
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
pub mod push;
/// Opening the links that the OS passes to Robrix, e.g., Matrix links and the browser login's redirect.
pub mod deep_links;
/// The notification service extension, a process of its own that shows pushed notifications.
pub mod push_extension;

pub const APP_QUALIFIER: &str = "rs";
pub const APP_ORGANIZATION: &str = "robius";
pub const APP_NAME: &str = "robrix";
/// The app group through which Robrix shares its data with its notification service extension,
/// where the OS has app groups and Robrix is entitled to this one.
pub const APP_GROUP_ID: &str = "group.rs.robius.robrix";

pub fn project_dir() -> &'static ProjectDirs {
    static ROBRIX_PROJECT_DIRS: OnceLock<ProjectDirs> = OnceLock::new();

    ROBRIX_PROJECT_DIRS.get_or_init(|| {
        ProjectDirs::from(APP_QUALIFIER, APP_ORGANIZATION, APP_NAME)
            .expect("Failed to obtain Robrix project directory")
    })
}

/// Where Robrix keeps its data and caches, decided once per process.
struct AppDirs {
    data_dir: PathBuf,
    cache_dir: PathBuf,
    /// Whether the data dir is in the app group's directory, where the notification service extension can use it.
    is_data_shared: bool,
}

static APP_DIRS: OnceLock<AppDirs> = OnceLock::new();

fn app_dirs() -> &'static AppDirs {
    APP_DIRS.get_or_init(|| AppDirs::new(true))
}

/// Makes this process use Robrix's directories wherever the app keeps them, without moving anything,
/// which only the app does. An app extension calls this before it touches any of them.
pub(crate) fn use_app_dirs_without_moving() {
    let _ = APP_DIRS.set(AppDirs::new(false));
}

impl AppDirs {
    /// With an app group, our directories live in its directory, laid out like our own Library.
    /// The first run with one moves our existing directories there, if `may_move`.
    fn new(may_move: bool) -> Self {
        let project_dirs = project_dir();
        let (own_data_dir, own_cache_dir) = (project_dirs.data_dir(), project_dirs.cache_dir());
        let Some(group_dir) = robius_directories::app_group_dir(APP_GROUP_ID) else {
            return Self { data_dir: own_data_dir.to_owned(), cache_dir: own_cache_dir.to_owned(), is_data_shared: false };
        };
        let shared_data_dir = group_dir.join("Library/Application Support").join(project_dirs.project_path());
        let shared_cache_dir = group_dir.join("Library/Caches").join(project_dirs.project_path());
        if !may_move {
            return Self { data_dir: shared_data_dir, cache_dir: shared_cache_dir, is_data_shared: true };
        }
        if shared_data_dir.exists() && own_data_dir.exists() {
            makepad_widgets::warning!(
                "Using {} and ignoring {}, which an older Robrix may have made.", shared_data_dir.display(), own_data_dir.display(),
            );
        }
        // The data moves first, and the caches only follow it, since a session's caches go with its data.
        if !move_dir(own_data_dir, &shared_data_dir) {
            return Self { data_dir: own_data_dir.to_owned(), cache_dir: own_cache_dir.to_owned(), is_data_shared: false };
        }
        // Apple's frameworks keep their caches in a dir named after our bundle id, which is our own cache dir,
        // so it comes back after we moved it, which is fine.
        let cache_dir = if move_dir(own_cache_dir, &shared_cache_dir) { shared_cache_dir } else { own_cache_dir.to_owned() };
        Self { data_dir: shared_data_dir, cache_dir, is_data_shared: true }
    }
}

/// Moves the directory `from` to `to` in one step unless `to` already exists,
/// returning whether we can use `to`, i.e., `false` only if `from` couldn't be moved.
fn move_dir(from: &Path, to: &Path) -> bool {
    if to.exists() || !from.exists() { return true }
    let result = to.parent().map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::rename(from, to));
    match result {
        Ok(()) => {
            makepad_widgets::log!("Moved {} to {}, which Robrix shares with its extensions.", from.display(), to.display());
            true
        }
        // We keep using it, and try again next time.
        Err(e) => {
            makepad_widgets::error!("Couldn't move {} to {}, so Robrix keeps using it: {e}", from.display(), to.display());
            false
        }
    }
}

pub fn app_data_dir() -> &'static Path {
    &app_dirs().data_dir
}

pub fn cache_dir() -> &'static Path {
    &app_dirs().cache_dir
}

/// Returns whether Robrix keeps its data where its notification service extension can use it too.
pub fn is_app_data_shared() -> bool {
    app_dirs().is_data_shared
}
