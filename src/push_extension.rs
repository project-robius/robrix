//! Robrix's notification service extension, which the OS starts in a process of its own
//! to show each push from the homeserver the way Robrix would.

use std::{sync::mpsc, thread, time::Instant};
use makepad_widgets::error;
use robius_notifications::PushedNotification;

/// How many threads each push's runtime gets: more than one, so the SDK keeps renewing its
/// cross-process lock leases while one thread is busy, but few, to stay within the extension's memory.
const NUM_WORKER_THREADS: usize = 2;

/// Runs this process as Robrix's notification service extension.
///
/// It only returns where it can't run, like outside an app extension bundle or on platforms without one,
/// and then exits with an error.
pub fn run() {
    crate::use_app_dirs_without_moving();
    // The extension handles one push at a time, so it never has more than one client in memory.
    let (pushes, received_pushes) = mpsc::channel::<(PushedNotification, Instant)>();
    let worker = thread::Builder::new().name("robrix-push".into()).spawn(move || {
        for (pushed, received_at) in received_pushes {
            // Dropping a push without answering it shows what was pushed.
            let runtime = match tokio::runtime::Builder::new_multi_thread().worker_threads(NUM_WORKER_THREADS).enable_all().build() {
                Ok(runtime) => runtime,
                Err(e) => {
                    error!("Couldn't start a runtime for a push, so it shows as it came: {e}");
                    continue;
                }
            };
            let received_at = tokio::time::Instant::from_std(received_at);
            runtime.block_on(crate::notifications::handle_pushed_notification(pushed, received_at));
            // Whatever the SDK still runs for this push stops with it.
            runtime.shutdown_background();
        }
    });
    if let Err(e) = worker {
        error!("Couldn't start the thread that handles pushes: {e}");
        std::process::exit(1);
    }
    let result = robius_notifications::run_service_extension(move |pushed| {
        let _ = pushes.send((pushed, Instant::now()));
    });
    if let Err(e) = result {
        error!("Couldn't run as a notification service extension: {e}");
    }
    std::process::exit(1);
}
