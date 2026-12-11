//! The journal of Reply and Mark as read actions that haven't finished yet.
//!
//! Each entry is its own file, so an action outlives its process and a reply keeps its transaction ID.

use std::{io, path::PathBuf};
use makepad_widgets::{error, warning};
use ruma::{MilliSecondsSinceUnixEpoch, OwnedTransactionId, UserId};
use serde::{Deserialize, Serialize};
use uuid::Uuid;
use crate::{app_data_dir, persistence::write_file_atomically};
use super::{PendingAction, ReadTargets};

const JOURNAL_DIR_NAME: &str = "pending_notification_actions";

#[derive(Serialize, Deserialize)]
pub(crate) struct JournalEntry {
    pub id: Uuid,
    pub created_at: MilliSecondsSinceUnixEpoch,
    pub action: PendingAction,
    /// Replies only: the id the send queue gets, so a replay finds the reply if it's still queued,
    /// and otherwise the homeserver matches a resend from the same session while it remembers the id.
    pub transaction_id: Option<OwnedTransactionId>,
    /// A sent reply's receipts only: the read targets of the message it replied to,
    /// since the receipts' own targets have the reply in that message's place.
    #[serde(default)]
    pub replied_read_targets: Option<ReadTargets>,
}

/// Saves `entry`, or replaces the one with its ID, so that it survives a crash or power loss.
pub(crate) async fn save_entry(entry: &JournalEntry) -> io::Result<()> {
    write_file_atomically(&get_entry_path(entry.id), &serde_json::to_vec(entry)?, true).await
}

pub(crate) async fn remove_entry(id: Uuid) {
    if let Err(e) = tokio::fs::remove_file(get_entry_path(id)).await
        && e.kind() != io::ErrorKind::NotFound
    {
        error!("Failed to remove notification action {id} from the journal: {e}");
    }
}

/// Loads the entries for `user_id`, oldest first.
pub(crate) async fn load_entries_for(user_id: &UserId) -> Vec<JournalEntry> {
    let mut entries = Vec::new();
    let Ok(mut dir) = tokio::fs::read_dir(get_journal_dir()).await else { return entries };
    while let Ok(Some(dir_entry)) = dir.next_entry().await {
        let path = dir_entry.path();
        if path.extension().is_none_or(|extension| extension != "json") { continue }
        let Ok(bytes) = tokio::fs::read(&path).await else { continue };
        match serde_json::from_slice::<JournalEntry>(&bytes) {
            Ok(entry) if entry.action.user_id() == user_id => entries.push(entry),
            Ok(_) => {}
            // An entry we can't read can never run, so it would just sit there forever.
            Err(e) => {
                warning!("Removing unreadable notification action {}: {e}", path.display());
                let _ = tokio::fs::remove_file(&path).await;
            }
        }
    }
    entries.sort_by_key(|entry| entry.created_at);
    entries
}

pub(crate) fn get_journal_dir() -> PathBuf {
    app_data_dir().join(JOURNAL_DIR_NAME)
}

fn get_entry_path(id: Uuid) -> PathBuf {
    get_journal_dir().join(format!("{id}.json"))
}
