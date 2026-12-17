//! Modules for saving/restoring  application data to persistent storage.

use std::{io, path::{Path, PathBuf}};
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
    // Our process ID lets `remove_leftover_temp_files` tell our temp files apart from an earlier run's.
    let mut temp_path = path.as_os_str().to_owned();
    temp_path.push(format!(".{}.{}.tmp", Uuid::new_v4(), std::process::id()));
    let temp_path = PathBuf::from(temp_path);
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

/// Removes the temp files in `dir` that an earlier run's `write_file_atomically` left when it ended mid-write.
pub async fn remove_leftover_temp_files(dir: &Path) {
    let own_suffix = format!(".{}.tmp", std::process::id());
    let Ok(mut entries) = tokio::fs::read_dir(dir).await else { return };
    while let Ok(Some(entry)) = entries.next_entry().await {
        let file_name = entry.file_name();
        if file_name.to_str().is_some_and(|name| name.ends_with(".tmp") && !name.ends_with(&own_suffix)) {
            let _ = tokio::fs::remove_file(entry.path()).await;
        }
    }
}
