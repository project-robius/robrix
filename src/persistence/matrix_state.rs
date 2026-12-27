//! Handles app persistence by saving and restoring client session data to/from the filesystem.

use std::{io::ErrorKind, path::PathBuf};
use anyhow::bail;
use makepad_widgets::{error, log, warning, Cx};
use matrix_sdk::{
    authentication::{matrix::MatrixSession, oauth::{ClientId, OAuthSession, UserSession}},
    cross_process_lock::CrossProcessLockConfig,
    ruma::{OwnedUserId, UserId},
    sliding_sync,
    AuthSession, Client, ClientBuilder,
};
use serde::{Deserialize, Serialize};

use crate::{
    app_data_dir,
    cache_dir,
    login::login_screen::LoginAction,
    persistence::{delete_space_graph, write_file_atomically, write_file_atomically_blocking},
};

/// The data needed to re-build a client.
#[derive(Clone, Serialize, Deserialize)]
pub struct ClientSessionPersisted {
    /// The URL of the homeserver of the user.
    pub homeserver: String,

    /// The database path. New sessions store this as a relative subfolder
    /// (joined with `app_data_dir()` at restore time); legacy sessions
    /// may have an absolute path. `restore_session` handles both.
    pub db_path: PathBuf,

    /// The passphrase of the database.
    pub passphrase: String,
}

impl std::fmt::Debug for ClientSessionPersisted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClientSessionPersisted")
            .field("homeserver", &self.homeserver)
            .field("db_path", &self.db_path)
            .field("passphrase", &"<REDACTED>")
            .finish()
    }
}

/// The full session to persist.
#[derive(Debug, Serialize, Deserialize)]
pub struct FullSessionPersisted {
    /// The data to re-build the client.
    pub client_session: ClientSessionPersisted,

    /// The user session. Note that for OAuth 2.0 logins,
    /// the `oauth_client_id` field below is also set.
    pub user_session: MatrixSession,

    /// The OAuth 2.0 client ID this session was obtained with, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oauth_client_id: Option<ClientId>,

    /// The latest sync token.
    ///
    /// This is only persisted when using `Client::sync_once()`, to avoid
    /// receiving the full initial sync again.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sync_token: Option<String>,

    /// The sliding sync version to use for this client session.
    /// 
    /// This determines the sync protocol used by the Matrix client:
    /// - `Native`: Uses the server's native sliding sync implementation for efficient syncing
    /// - `None`: Falls back to standard Matrix sync (without sliding sync optimizations)
    /// 
    /// The value is restored and applied to the client via `client.set_sliding_sync_version()`
    /// when rebuilding the session from persistent storage.
    #[serde(default)]
    pub sliding_sync_version: SlidingSyncVersion,
}

/// A serializable duplicate of [`sliding_sync::Version`].
#[derive(Debug, Default, Serialize, Deserialize)]
pub enum SlidingSyncVersion {
    #[default]
    Native,
    None,
    Stable,
}
impl From<SlidingSyncVersion> for sliding_sync::Version {
    fn from(version: SlidingSyncVersion) -> Self {
        match version {
            SlidingSyncVersion::None => sliding_sync::Version::None,
            SlidingSyncVersion::Native => sliding_sync::Version::Unstable,
            SlidingSyncVersion::Stable => sliding_sync::Version::Stable,
        }
    }
}
impl From<sliding_sync::Version> for SlidingSyncVersion {
    fn from(version: sliding_sync::Version) -> Self {
        match version {
            sliding_sync::Version::None => SlidingSyncVersion::None,
            sliding_sync::Version::Unstable => SlidingSyncVersion::Native,
            sliding_sync::Version::Stable => SlidingSyncVersion::Stable,
        }
    }
}

fn user_id_to_file_name(user_id: &UserId) -> String {
    user_id.as_str()
        .replace(":", "_")
        .replace("@", "")
}

/// Returns the path to the persistent state directory for the given user.
pub fn persistent_state_dir(user_id: &UserId) -> PathBuf {
    app_data_dir()
        .join(user_id_to_file_name(user_id))
        .join("persistent_state")
}

/// Returns the path to the cache directory for the given user.
pub fn user_cache_dir(user_id: &UserId) -> PathBuf {
    cache_dir().join(user_id_to_file_name(user_id))
}

/// Returns the path to the session file for the given user.
pub fn session_file_path(user_id: &UserId) -> PathBuf {
    persistent_state_dir(user_id).join("session")
}

const LATEST_USER_ID_FILE_NAME: &str = "latest_user_id.txt";

/// Returns the user ID of the most recently-logged in user session.
pub async fn most_recent_user_id() -> Option<OwnedUserId> {
    tokio::fs::read_to_string(
        app_data_dir().join(LATEST_USER_ID_FILE_NAME)
    )
    .await
    .ok()?
    .trim()
    .try_into()
    .ok()
}

const PUSH_ACCOUNT_KEY_FILE_NAME: &str = "push_account_key";

/// Returns the random key of the given user's account, made the first time.
///
/// Pushes carry it instead of the user ID, which Apple and the push gateway would see,
/// so that the notification service extension knows which account a push is for.
pub async fn get_or_create_push_account_key(user_id: &UserId) -> std::io::Result<String> {
    let path = persistent_state_dir(user_id).join(PUSH_ACCOUNT_KEY_FILE_NAME);
    match tokio::fs::read_to_string(&path).await {
        Ok(key) if !key.trim().is_empty() => return Ok(key.trim().to_owned()),
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let key = uuid::Uuid::new_v4().simple().to_string();
    write_file_atomically(&path, key.as_bytes(), true).await?;
    Ok(key)
}

/// Returns the user ID of the saved account whose push key is `key`, if there is one.
///
/// Fails if we can't tell since a file can't be read, like on an iPhone from a restart until the user first unlocks it.
pub async fn find_user_id_by_push_account_key(key: &str) -> anyhow::Result<Option<OwnedUserId>> {
    let mut entries = match tokio::fs::read_dir(app_data_dir()).await {
        Ok(entries) => entries,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    while let Some(entry) = entries.next_entry().await? {
        let state_dir = entry.path().join("persistent_state");
        let read_file = async |file_name: &str| match tokio::fs::read(state_dir.join(file_name)).await {
            Ok(bytes) => Ok(Some(bytes)),
            // Not every entry is the folder of an account that's logged in.
            Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => Ok(None),
            Err(e) => Err(e),
        };
        let Some(saved_key) = read_file(PUSH_ACCOUNT_KEY_FILE_NAME).await? else { continue };
        if saved_key.trim_ascii() != key.as_bytes() { continue }
        let Some(session) = read_file("session").await? else { continue };
        let session: FullSessionPersisted = serde_json::from_slice(&session)?;
        return Ok(Some(session.user_session.meta.user_id));
    }
    Ok(None)
}

/// Deletes the push key of the given user's account once it logged out, so pushes that still come for it show nothing.
pub async fn delete_push_account_key(user_id: &UserId) {
    let path = persistent_state_dir(user_id).join(PUSH_ACCOUNT_KEY_FILE_NAME);
    if let Err(e) = tokio::fs::remove_file(&path).await && e.kind() != std::io::ErrorKind::NotFound {
        error!("Failed to delete the push key at {}: {e}", path.display());
    }
}

/// Resolves the path that `restore_session()` would actually open.
fn resolve_db_path(stored: PathBuf) -> PathBuf {
    if !stored.is_absolute() {
        return app_data_dir().join(stored);
    }
    if stored.exists() {
        return stored;
    }
    let Some(name) = stored.file_name() else {
        return stored;
    };
    // iOS sandbox UUID changes across reinstalls; the absolute path
    // baked into the session is now stale. Use the basename instead.
    app_data_dir().join(name)
}

/// Returns the set of `db` paths referenced by any saved session file.
///
/// This basically scans every saved user session dir, not just the most recent one,
/// to help ensure that db dirs don't get orphaned on the filesystem forever.
///
/// Returns `None` if the app data directory can't be accessed,
/// which means that nothing should be considered as eligible for deletion.
async fn collect_referenced_db_paths() -> Option<std::collections::HashSet<PathBuf>> {
    use std::collections::HashSet;
    let mut paths = HashSet::new();
    let data_dir = app_data_dir();

    let mut entries = match tokio::fs::read_dir(data_dir).await {
        Ok(entries) => entries,
        Err(e) => {
            log!("collect_referenced_db_paths: could not read data dir {}: {e}", data_dir.display());
            return None;
        }
    };

    while let Ok(Some(entry)) = entries.next_entry().await {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if name.starts_with("db_") {
            continue;
        }
        let session_file = path.join("persistent_state").join("session");
        let Ok(bytes) = tokio::fs::read(&session_file).await else {
            continue;
        };
        let session: FullSessionPersisted = match serde_json::from_slice(&bytes) {
            Ok(s) => s,
            Err(e) => {
                log!("collect_referenced_db_paths: skipping unparsable session file {}: {e}",
                    session_file.display(),
                );
                continue;
            }
        };
        paths.insert(resolve_db_path(session.client_session.db_path));
    }

    Some(paths)
}

/// Deletes old database files that start with `"db_"` within the given `dir` and its subdirectories.
///
/// Only deletes database files that are inactive, i.e., where `is_active` returns false.
async fn prune_orphan_db_dirs(dir: &std::path::Path, is_active: impl Fn(&std::ffi::OsStr) -> bool) {
    let mut entries = match tokio::fs::read_dir(dir).await {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
        Err(e) => {
            log!("prune_orphan_db_dirs: could not read {}: {e}", dir.display());
            return;
        }
    };

    let mut deleted: usize = 0;
    let mut bytes_freed: u64 = 0;
    let mut kept: usize = 0;

    while let Ok(Some(entry)) = entries.next_entry().await {
        let path = entry.path();
        let Some(name) = path.file_name() else {
            continue;
        };
        let Some(name_str) = name.to_str() else {
            continue;
        };
        if !name_str.starts_with("db_") {
            continue;
        }
        if is_active(name) {
            kept += 1;
            continue;
        }
        let size = dir_size_bytes(&path).await.unwrap_or(0);
        match tokio::fs::remove_dir_all(&path).await {
            Ok(()) => {
                deleted += 1;
                bytes_freed += size;
                // log!(
                //     "prune_orphan_db_dirs: deleted orphaned dir ({size} bytes): {}",
                //     path.display(),
                // );
            }
            Err(e) => {
                log!("prune_orphan_db_dirs: failed to delete {}: {e}", path.display());
            }
        }
    }

    if deleted > 0 || kept > 0 {
        log!("prune_orphan_db_dirs ({}): deleted {deleted} orphan(s), freed {bytes_freed} bytes; kept {kept} active", dir.display());
    }
}

/// Deletes orphaned (no longer used) database and cache directories.
pub async fn cleanup_orphan_db_dirs() {
    use std::collections::HashSet;
    use std::ffi::OsString;

    // If we couldn't read the data directory, we can't know which ones are active, so skip pruning.
    let Some(active) = collect_referenced_db_paths().await else {
        return;
    };
    let active_names: HashSet<OsString> = active
        .iter()
        .filter_map(|p| p.file_name().map(ToOwned::to_owned))
        .collect();

    let data_dir = app_data_dir();
    prune_orphan_db_dirs(data_dir, |name| active.contains(&data_dir.join(name))).await;
    prune_orphan_db_dirs(cache_dir(), |name| active_names.contains(name)).await;
}

/// Recursive size sum, best-effort. Just for the cleanup log line.
async fn dir_size_bytes(path: &std::path::Path) -> Option<u64> {
    let mut total = 0u64;
    let mut entries = tokio::fs::read_dir(path).await.ok()?;
    while let Ok(Some(entry)) = entries.next_entry().await {
        let Ok(md) = entry.metadata().await else {
            continue;
        };
        if md.is_file() {
            total = total.saturating_add(md.len());
        } else if md.is_dir() {
            // matrix-sdk-sqlite doesn't nest subdirectories, but be safe.
            if let Some(sub) = Box::pin(dir_size_bytes(&entry.path())).await {
                total = total.saturating_add(sub);
            }
        }
    }
    Some(total)
}

/// Save which user was the most recently logged in.
async fn save_latest_user_id(user_id: &UserId) -> anyhow::Result<()> {
    tokio::fs::write(
        app_data_dir().join(LATEST_USER_ID_FILE_NAME),
        user_id.as_str(),
    ).await?;
    Ok(())
}


/// Restores the given user's previous session from the filesystem.
///
/// If no User ID is specified, the ID of the most recently-logged in user
/// is retrieved from the filesystem.
pub async fn restore_session(
    user_id: Option<OwnedUserId>
) -> anyhow::Result<(Client, Option<String>)> {
    let user_id = if let Some(user_id) = user_id {
        Some(user_id)
    } else {
        most_recent_user_id().await
    };

    let Some(user_id) = user_id else {
        log!("Could not find previous latest User ID");
        bail!("Could not find previous latest User ID");
    };
    let session_file = session_file_path(&user_id);
    if !session_file.exists() {
        log!("Could not find previous session file for user {user_id}");
        bail!("Could not find previous session file");
    }
    let status_str = format!("Loading previous session file for {user_id}...");
    log!("{status_str}: '{}'", session_file.display());
    Cx::post_action(LoginAction::Status {
        title: "Restoring session".into(),
        status: status_str,
    });

    // The session was serialized as JSON in a file.
    let serialized_session = tokio::fs::read_to_string(session_file).await?;
    let FullSessionPersisted {
        client_session,
        user_session,
        oauth_client_id,
        sync_token,
        sliding_sync_version,
    } = serde_json::from_str(&serialized_session)?;

    let status_str = format!(
        "Loaded session file for:\n{user_id}\n\nTrying to connect to homeserver...\n{}",
        client_session.homeserver,
    );
    log!("{status_str}");
    Cx::post_action(LoginAction::Status {
        title: "Connecting to homeserver".into(),
        status: status_str,
    });
    let original_stored = &client_session.db_path;
    let db_path = resolve_db_path(original_stored.clone());
    if db_path != *original_stored {
        log!(
            "Stored db_path '{}' relocated to '{}'",
            original_stored.display(),
            db_path.display(),
        );
    }
    log!(
        "Restoring session for {user_id} with db at: {} (stored as: {})",
        db_path.display(),
        original_stored.display(),
    );
    let client = build_session_client(&client_session, sliding_sync_version, MAIN_PROCESS_NAME, |builder| builder).await?;
    let status_str = format!("Authenticating previous login session for {}...", user_session.meta.user_id);
    log!("{status_str}");
    Cx::post_action(LoginAction::Status {
        title: "Authenticating session".into(),
        status: status_str,
    });

    client.restore_session(to_auth_session(user_session, oauth_client_id)).await?;
    save_latest_user_id(&user_id).await?;

    Ok((client, sync_token))
}

/// The name this process gives the SDK's cross-process locks.
///
/// Every process that opens the same session needs a name of its own, like the notification service extension's.
pub const MAIN_PROCESS_NAME: &str = "main";

/// Loads the given user's saved session, without touching the UI.
pub(crate) async fn load_session(user_id: &UserId) -> anyhow::Result<FullSessionPersisted> {
    let serialized_session = tokio::fs::read_to_string(session_file_path(user_id)).await?;
    Ok(serde_json::from_str(&serialized_session)?)
}

/// Builds a client for a saved session, ready for that session to be restored into it.
///
/// `process_name` names this process in the SDK's cross-process locks,
/// and `customize` can change how the client is built.
pub(crate) async fn build_session_client(
    client_session: &ClientSessionPersisted,
    sliding_sync_version: SlidingSyncVersion,
    process_name: &str,
    customize: impl FnOnce(ClientBuilder) -> ClientBuilder,
) -> anyhow::Result<Client> {
    let db_path = resolve_db_path(client_session.db_path.clone());
    let builder = crate::sliding_sync::base_client_builder(&db_path, &client_session.passphrase)
        .homeserver_url(&client_session.homeserver)
        .cross_process_store_config(CrossProcessLockConfig::multi_process(process_name));
    let client = customize(builder).build().await?;
    prepare_session_client(&client, process_name).await;
    client.set_sliding_sync_version(sliding_sync_version.into());
    Ok(client)
}

/// Returns the session to restore for what we saved.
pub(crate) fn to_auth_session(user_session: MatrixSession, oauth_client_id: Option<ClientId>) -> AuthSession {
    match oauth_client_id {
        Some(client_id) => AuthSession::OAuth(Box::new(OAuthSession {
            client_id,
            user: UserSession { meta: user_session.meta, tokens: user_session.tokens },
        })),
        None => AuthSession::Matrix(user_session),
    }
}

/// Gets a newly built client ready to log in or restore a session, in the process named `process_name`.
///
/// Another process with the same session, like the notification service extension, can refresh its tokens too,
/// so an OAuth session coordinates refreshes with it through the SDK's cross-process lock.
pub(crate) async fn prepare_session_client(client: &Client, process_name: &str) {
    if let Err(e) = client.oauth().enable_cross_process_refresh_lock(process_name.to_owned()).await {
        error!("Failed to enable the cross-process token refresh lock: {e}");
    }
    set_session_callbacks(client);
}

/// Persist a logged-in client session to the filesystem for later use.
///
/// TODO: This is not very secure, for simplicity. We should use robius-keychain
///       or `keyring-rs` to storing secrets securely.
///
/// Note that we could also build the user session from the login response.
pub async fn save_session(
    client: &Client,
    client_session: ClientSessionPersisted,
) -> anyhow::Result<()> {
    let (user_session, oauth_client_id) = match client.session() {
        Some(AuthSession::Matrix(session)) => (session, None),
        Some(AuthSession::OAuth(session)) => (
            MatrixSession { meta: session.user.meta, tokens: session.user.tokens },
            Some(session.client_id),
        ),
        _ => bail!("A logged-in client should have a session"),
    };

    save_latest_user_id(&user_session.meta.user_id).await?;
    // A new session gets a new store, which never learns about the spaces we left before it,
    // so we couldn't prune those from our old space graph.
    delete_space_graph(&user_session.meta.user_id).await;
    let sliding_sync_version = client.sliding_sync_version().into();
    // Save that user's session.
    let session_file = session_file_path(&user_session.meta.user_id);
    let serialized_session = serde_json::to_string(&FullSessionPersisted {
        client_session,
        user_session,
        oauth_client_id,
        sync_token: None,
        sliding_sync_version
    })?;
    write_file_atomically(&session_file, serialized_session.as_bytes(), true).await?;

    log!("Session persisted to: {}", session_file.display());
    Ok(())
}

/// Makes the client save its tokens every time a refresh rotates them, before it uses the new ones,
/// and load the ones another process saved after it refreshed them.
///
/// That way, no exit or kill in between can lose a refresh token that the server already rotated.
/// Both callbacks block briefly on the session file, since the SDK calls them synchronously on any runtime.
pub fn set_session_callbacks(client: &Client) {
    let result = client.set_session_callbacks(
        // The cross-process refresh lock calls this once another process, like the notification
        // service extension, refreshed the tokens, which it saved to the same session file.
        Box::new(|client| {
            let user_id = client.user_id().ok_or("the client has no user ID")?;
            let session: FullSessionPersisted = serde_json::from_str(&std::fs::read_to_string(session_file_path(user_id))?)?;
            Ok(session.user_session.tokens)
        }),
        Box::new(|client| {
            let user_id = client.user_id().ok_or("A logged-in client should have a user ID")?;
            let tokens = client.session_tokens().ok_or("A logged-in client should have session tokens")?;
            let session_file = session_file_path(user_id);
            let mut session: FullSessionPersisted = serde_json::from_str(&std::fs::read_to_string(&session_file)?)?;
            session.user_session.tokens = tokens;
            // We sync this to disk, since losing a refresh token that was just rotated would sign the user out.
            write_file_atomically_blocking(&session_file, serde_json::to_string(&session)?.as_bytes(), true)?;
            Ok(())
        }),
    );
    if let Err(e) = result {
        error!("Failed to set the client's session callbacks: {e}");
    }
}

/// Deletes everything stored on this device for the given user's account, once that account was deleted.
///
/// Windows can't delete a database that's still open. Without a session file that uses it,
/// `cleanup_orphan_db_dirs()` deletes it when Robrix next starts.
pub async fn delete_account_data(user_id: &UserId) {
    let db_path = load_session(user_id).await.ok()
        .map(|session| resolve_db_path(session.client_session.db_path));
    let cache_db_path = db_path.as_ref()
        .and_then(|path| path.file_name())
        .map(|name| cache_dir().join(name));
    let account_dir = app_data_dir().join(user_id_to_file_name(user_id));
    for dir in [Some(account_dir), Some(user_cache_dir(user_id)), db_path, cache_db_path].into_iter().flatten() {
        if let Err(e) = tokio::fs::remove_dir_all(&dir).await && e.kind() != std::io::ErrorKind::NotFound {
            warning!("Failed to delete {} of the deleted account: {e}", dir.display());
        }
    }
}

/// Remove the LATEST_USER_ID_FILE_NAME file if it exists
/// 
/// Returns:
/// - Ok(true) if file was found and deleted
/// - Ok(false) if file didn't exist
/// - Err if deletion failed
pub async fn delete_latest_user_id() -> anyhow::Result<bool> {
    let last_login_path = app_data_dir().join(LATEST_USER_ID_FILE_NAME);
    
    if last_login_path.exists() {
        tokio::fs::remove_file(&last_login_path).await
            .map_err(|e| anyhow::anyhow!("Failed to remove latest user file: {e}"))
            .map(|_| true)
    } else {
        Ok(false)
    }
}
