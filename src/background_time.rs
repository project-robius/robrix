//! The time that the OS gives Robrix to finish its work in the background, and what that means for its databases.
//!
//! Where Robrix shares its databases with its notification service extension, the OS kills an app that's still writing
//! to one when it gets suspended. So while nothing in the background has any of that time, all writes wait
//! until Robrix gets to run again.

use std::{ops::Deref, sync::{Arc, Mutex, atomic::{AtomicBool, Ordering}, mpsc}, time::Duration};
use makepad_widgets::{error, log};
use matrix_sdk::{PausedSqliteWrites, pause_sqlite_writes};
use robius_notifications::Completion;
use crate::{
    is_app_data_shared,
    sliding_sync::{apply_sync_service_desired_state, get_or_create_tokio_runtime, is_foreground_sync_desired},
};

/// How long we wait for writes to finish once the OS takes its time back. iOS kills an app that takes over 5 seconds for that.
const EXPIRY_TIMEOUT: Duration = Duration::from_secs(3);

/// A static since the OS suspends the whole process, whichever part of it still writes to the databases.
static DATABASES: Mutex<Databases> = Mutex::new(Databases { num_background_times: 0, paused_writes: None });

struct Databases {
    /// How many [`BackgroundTime`]s there are, except for those that the OS took back.
    num_background_times: usize,
    /// Keeps everything that wants to write to a database waiting.
    paused_writes: Option<PausedSqliteWrites>,
}

impl Databases {
    /// Returns whether we have to stop writing, since no UI is in the foreground and the OS can suspend us at any time.
    fn should_pause_writes(&self) -> bool {
        self.num_background_times == 0 && !is_foreground_sync_desired() && is_app_data_shared()
    }

    fn resume_writes(&mut self) {
        if self.paused_writes.take().is_some() {
            log!("Writing to the databases again.");
        }
    }
}

/// Lets everything write to the databases again, now that a UI is in the foreground.
pub fn resume_database_writes() {
    DATABASES.lock().unwrap().resume_writes();
}

/// Waits until nothing writes to the databases anymore, and keeps new writes waiting,
/// unless something needs the databases again by then.
async fn pause_database_writes() {
    /// Pausing them twice would wait until they're resumed.
    static PAUSING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    let _pausing = PAUSING.lock().await;
    {
        let databases = DATABASES.lock().unwrap();
        if databases.paused_writes.is_some() || !databases.should_pause_writes() { return }
    }
    let paused_writes = pause_sqlite_writes().await;
    let mut databases = DATABASES.lock().unwrap();
    if databases.should_pause_writes() {
        databases.paused_writes = Some(paused_writes);
        log!("Not writing to the databases until Robrix gets to run again.");
    }
}

/// Time that the OS gives Robrix to finish something in the background, during which it can write to its databases.
///
/// Dropping the last one gives the OS its time back once sync has stopped and everything is saved.
pub struct BackgroundTime {
    completion: Arc<Completion>,
    /// Whether it's not counted anymore, since it was dropped or the OS took it back.
    has_ended: Arc<AtomicBool>,
}

impl BackgroundTime {
    /// Asks the OS for time.
    pub fn begin() -> Self {
        robius_notifications::begin_work().into()
    }

    /// Asks the OS for time only where we can't write to the databases without it.
    pub fn begin_for_databases() -> Option<Self> {
        is_app_data_shared().then(Self::begin)
    }

    fn end(has_ended: &AtomicBool) {
        if !has_ended.swap(true, Ordering::AcqRel) {
            DATABASES.lock().unwrap().num_background_times -= 1;
        }
    }
}

impl From<Completion> for BackgroundTime {
    fn from(completion: Completion) -> Self {
        let has_expired = completion.has_expired();
        if !has_expired {
            let mut databases = DATABASES.lock().unwrap();
            databases.num_background_times += 1;
            databases.resume_writes();
        }
        let has_ended = Arc::new(AtomicBool::new(has_expired));
        completion.on_expiring({
            let has_ended = has_ended.clone();
            move || {
                Self::end(&has_ended);
                let (sender, paused) = mpsc::channel();
                get_or_create_tokio_runtime().spawn(async move {
                    pause_database_writes().await;
                    let _ = sender.send(());
                });
                // The OS suspends us once this returns.
                if paused.recv_timeout(EXPIRY_TIMEOUT).is_err() {
                    error!("The OS took its time back before everything was written to the databases.");
                }
            }
        });
        Self { completion: Arc::new(completion), has_ended }
    }
}

impl Deref for BackgroundTime {
    type Target = Completion;
    fn deref(&self) -> &Self::Target {
        &self.completion
    }
}

impl Drop for BackgroundTime {
    fn drop(&mut self) {
        Self::end(&self.has_ended);
        if !DATABASES.lock().unwrap().should_pause_writes() { return }
        let completion = self.completion.clone();
        get_or_create_tokio_runtime().spawn(async move {
            // This saves the last thing that sync got from the homeserver, so nothing is left half done.
            apply_sync_service_desired_state("nothing left to do in the background").await;
            pause_database_writes().await;
            drop(completion);
        });
    }
}
