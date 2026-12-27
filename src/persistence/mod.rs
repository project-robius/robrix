//! Modules for saving/restoring  application data to persistent storage.

use std::{io::{self, Write}, path::{Path, PathBuf}, time::Duration};
use tokio::io::AsyncWriteExt;
use uuid::Uuid;

/// For persisting the state of a user's logged-in Matrix session.
pub mod matrix_state;
pub use matrix_state::*;

/// For persisting application state not related to Matrix.
pub mod app_state;
pub use app_state::*;

/// Serde for the saved dock state, which makepad's dock types don't derive.
pub mod saved_dock;

/// For caching the graph of each space's rooms and subspaces.
pub mod space_graph;
pub use space_graph::*;

/// For persisting the state of system notifications across runs.
pub mod notifications_state;
pub use notifications_state::*;

/// For persisting state related to TSP wallets and identities.
#[cfg(feature = "tsp")]
pub mod tsp_state;
#[cfg(feature = "tsp")]
pub use tsp_state::*;


/// Replaces the file at `path` with `bytes` all at once, so no reader ever sees half of it.
///
/// With `sync`, the new contents also survive a power loss once this returns.
pub async fn write_file_atomically(path: &Path, bytes: &[u8], sync: bool) -> io::Result<()> {
    let Some(dir) = path.parent() else { return Err(io::ErrorKind::InvalidInput.into()) };
    tokio::fs::create_dir_all(dir).await?;
    let temp_path = get_temp_path(path);
    let result = async {
        let mut file = tokio::fs::File::create(&temp_path).await?;
        file.write_all(bytes).await?;
        file.flush().await?;
        if sync {
            file.sync_all().await?;
        }
        drop(file);
        tokio::fs::rename(&temp_path, path).await
    }.await;
    if result.is_err() {
        let _ = tokio::fs::remove_file(&temp_path).await;
        return result;
    }
    // Some platforms can't open a directory as a file, and the file itself is already synced.
    if sync && let Ok(dir) = tokio::fs::File::open(dir).await {
        let _ = dir.sync_all().await;
    }
    Ok(())
}

/// Like `write_file_atomically`, but blocking, for callers that may not run on a tokio runtime.
pub fn write_file_atomically_blocking(path: &Path, bytes: &[u8], sync: bool) -> io::Result<()> {
    let Some(dir) = path.parent() else { return Err(io::ErrorKind::InvalidInput.into()) };
    std::fs::create_dir_all(dir)?;
    let temp_path = get_temp_path(path);
    let result = (|| {
        let mut file = std::fs::File::create(&temp_path)?;
        file.write_all(bytes)?;
        if sync {
            file.sync_all()?;
        }
        drop(file);
        std::fs::rename(&temp_path, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temp_path);
        return result;
    }
    if sync && let Ok(dir) = std::fs::File::open(dir) {
        let _ = dir.sync_all();
    }
    Ok(())
}

/// Returns a new temp file path next to `path`.
fn get_temp_path(path: &Path) -> PathBuf {
    // Our process ID lets `remove_leftover_temp_files` tell our temp files apart from an earlier run's.
    let mut temp_path = path.as_os_str().to_owned();
    temp_path.push(format!(".{}.{}.tmp", Uuid::new_v4(), std::process::id()));
    PathBuf::from(temp_path)
}

/// How old another process's temp file must be before we take it for a leftover.
/// Writes take far less, and the notification service extension may be writing to our dirs right now.
const MIN_LEFTOVER_TEMP_FILE_AGE: Duration = Duration::from_secs(10 * 60);

/// Removes the temp files in `dir` that an earlier run's `write_file_atomically` left when it ended mid-write.
pub async fn remove_leftover_temp_files(dir: &Path) {
    let own_suffix = format!(".{}.tmp", std::process::id());
    let Ok(mut entries) = tokio::fs::read_dir(dir).await else { return };
    while let Ok(Some(entry)) = entries.next_entry().await {
        let file_name = entry.file_name();
        if file_name.to_str().is_some_and(|name| name.ends_with(".tmp") && !name.ends_with(&own_suffix))
            && let Ok(modified) = entry.metadata().await.and_then(|metadata| metadata.modified())
            && modified.elapsed().is_ok_and(|age| age >= MIN_LEFTOVER_TEMP_FILE_AGE)
        {
            let _ = tokio::fs::remove_file(entry.path()).await;
        }
    }
}
