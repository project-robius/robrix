//! The avatar files that notifications show, saved once per mxc URI and kept until logout.

use std::{io::ErrorKind, path::PathBuf, sync::Mutex, time::Duration};
use futures_util::future::join_all;
use makepad_widgets::warning;
use matrix_sdk::{Client, media::MediaRequestParameters};
use ruma::{MxcUri, OwnedMxcUri, OwnedRoomId, RoomId, events::room::MediaSource};
use rustc_hash::{FxHashMap, FxHashSet};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use uuid::Uuid;
use crate::{cache_dir, persistence::write_file_atomically, utils::AVATAR_THUMBNAIL_FORMAT};

const AVATARS_DIR_NAME: &str = "notification_avatars";

pub(crate) struct AvatarCache {
    // The key is an avatar's mxc URI, and the value is how far along its file is.
    // Rendering only reads the task's state, so this sits behind a mutex to let it start fetches.
    files: Mutex<FxHashMap<OwnedMxcUri, AvatarFile>>,
    fetched_sender: UnboundedSender<FetchedAvatar>,
    fetched_receiver: UnboundedReceiver<FetchedAvatar>,
}

enum AvatarFile {
    /// Being fetched for the notifications of these rooms.
    Fetching {
        room_ids: FxHashSet<OwnedRoomId>,
        /// Whether notifications wait for it, which they stop doing once it fails or takes too long.
        should_wait: bool,
    },
    /// Its last fetch failed, so renders fetch it again but don't wait for it anymore.
    Failed,
    Saved(PathBuf),
}

/// An avatar that finished fetching, with its image or `None` if that failed.
pub(crate) struct FetchedAvatar {
    uri: OwnedMxcUri,
    image: Option<Vec<u8>>,
}

impl Default for AvatarCache {
    fn default() -> Self {
        let (fetched_sender, fetched_receiver) = unbounded_channel();
        Self { files: Mutex::default(), fetched_sender, fetched_receiver }
    }
}

impl AvatarCache {
    /// Starts fetching the avatars of these that aren't saved yet, for the given room's notification,
    /// which re-renders once they're saved.
    pub(crate) async fn fetch_avatars(&self, client: &Client, uris: &[OwnedMxcUri], room_id: &RoomId) {
        for uri in uris {
            let has_failed = match self.files.lock().unwrap().get_mut(uri) {
                Some(AvatarFile::Saved(_)) => continue,
                Some(AvatarFile::Fetching { room_ids, .. }) => {
                    room_ids.insert(room_id.to_owned());
                    continue;
                }
                Some(AvatarFile::Failed) => true,
                None => false,
            };
            // An mxc URI's content never changes, so a file an earlier run saved is still good.
            let path = get_avatar_file_path(uri);
            if !has_failed && tokio::fs::try_exists(&path).await.is_ok_and(|exists| exists) {
                self.files.lock().unwrap().insert(uri.clone(), AvatarFile::Saved(path));
                continue;
            }
            self.files.lock().unwrap().insert(uri.clone(), AvatarFile::Fetching {
                room_ids: FxHashSet::from_iter([room_id.to_owned()]),
                should_wait: !has_failed,
            });
            let (client, uri, fetched_sender) = (client.clone(), uri.clone(), self.fetched_sender.clone());
            tokio::spawn(async move {
                let request = MediaRequestParameters { source: MediaSource::Plain(uri.clone()), format: AVATAR_THUMBNAIL_FORMAT.into() };
                let image = client.media().get_media_content(&request, true).await
                    .inspect_err(|e| warning!("Couldn't fetch avatar {uri} for a notification: {e}"))
                    .ok();
                let _ = fetched_sender.send(FetchedAvatar { uri, image });
            });
        }
    }

    /// Returns the files of these avatars that are saved, and starts fetching the others for the given room's notification.
    pub(crate) async fn get_avatar_files(
        &self,
        client: &Client,
        uris: &[OwnedMxcUri],
        room_id: &RoomId,
    ) -> FxHashMap<OwnedMxcUri, PathBuf> {
        self.fetch_avatars(client, uris, room_id).await;
        let files = self.files.lock().unwrap();
        uris.iter()
            .filter_map(|uri| match files.get(uri) {
                Some(AvatarFile::Saved(path)) => Some((uri.clone(), path.clone())),
                _ => None,
            })
            .collect()
    }

    /// Returns whether a notification with these avatars waits for one that's still being fetched.
    pub(crate) fn should_wait_for_any(&self, uris: &[OwnedMxcUri]) -> bool {
        let files = self.files.lock().unwrap();
        uris.iter().any(|uri| matches!(files.get(uri), Some(AvatarFile::Fetching { should_wait: true, .. })))
    }

    /// Makes notifications show without these avatars until they're saved, instead of waiting for them.
    pub(crate) fn stop_waiting_for(&mut self, uris: &[OwnedMxcUri]) {
        let files = self.files.get_mut().unwrap();
        for uri in uris {
            if let Some(AvatarFile::Fetching { should_wait, .. }) = files.get_mut(uri) {
                *should_wait = false;
            }
        }
    }

    pub(crate) async fn next_fetched_avatar(&mut self) -> Option<FetchedAvatar> {
        self.fetched_receiver.recv().await
    }

    /// Saves a fetched avatar to its file, returning the rooms whose notifications can show it now.
    ///
    /// One that couldn't be fetched or saved gets fetched again the next time a notification needs it.
    pub(crate) async fn save_fetched_avatar(&mut self, fetched: FetchedAvatar) -> FxHashSet<OwnedRoomId> {
        let FetchedAvatar { uri, image } = fetched;
        let path = get_avatar_file_path(&uri);
        let is_saved = match image {
            // It's synced to disk, since later runs use it without checking what's in it.
            Some(image) => write_file_atomically(&path, &image, true).await
                .inspect_err(|e| warning!("Couldn't save avatar {uri} for notifications: {e}"))
                .is_ok(),
            None => false,
        };
        let file = if is_saved { AvatarFile::Saved(path) } else { AvatarFile::Failed };
        match self.files.get_mut().unwrap().insert(uri, file) {
            Some(AvatarFile::Fetching { room_ids, .. }) if is_saved => room_ids,
            _ => FxHashSet::default(),
        }
    }
}

/// Returns the saved files of these avatars, after fetching and saving the ones that aren't saved yet,
/// for up to `timeout`, for a process that shows one notification and ends, like the notification service extension.
pub(crate) async fn get_or_fetch_avatar_files(client: &Client, uris: &[OwnedMxcUri], timeout: Duration) -> FxHashMap<OwnedMxcUri, PathBuf> {
    let mut files = FxHashMap::default();
    let mut unsaved_uris = FxHashSet::default();
    for uri in uris {
        let path = get_avatar_file_path(uri);
        if tokio::fs::try_exists(&path).await.is_ok_and(|exists| exists) {
            files.insert(uri.clone(), path);
        } else {
            unsaved_uris.insert(uri.clone());
        }
    }
    let fetches = unsaved_uris.into_iter().map(|uri| async move {
        let request = MediaRequestParameters { source: MediaSource::Plain(uri.clone()), format: AVATAR_THUMBNAIL_FORMAT.into() };
        // The SDK's media cache would only take more time and memory here.
        let image = client.media().get_media_content(&request, false).await
            .inspect_err(|e| warning!("Couldn't fetch avatar {uri} for a notification: {e}"))
            .ok()?;
        let path = get_avatar_file_path(&uri);
        // It's synced to disk, since later runs use it without checking what's in it.
        write_file_atomically(&path, &image, true).await
            .inspect_err(|e| warning!("Couldn't save avatar {uri} for notifications: {e}"))
            .ok()?;
        Some((uri, path))
    });
    match tokio::time::timeout(timeout, join_all(fetches)).await {
        Ok(fetched) => files.extend(fetched.into_iter().flatten()),
        Err(_) => warning!("Fetching the avatars for a notification took too long, so it shows without them."),
    }
    files
}

pub(crate) fn get_avatars_dir() -> PathBuf {
    cache_dir().join(AVATARS_DIR_NAME)
}

fn get_avatar_file_path(uri: &MxcUri) -> PathBuf {
    get_avatars_dir().join(Uuid::new_v5(&Uuid::NAMESPACE_URL, uri.as_bytes()).to_string())
}

pub(crate) async fn delete_avatar_files() {
    let dir = get_avatars_dir();
    if let Err(e) = tokio::fs::remove_dir_all(&dir).await && e.kind() != ErrorKind::NotFound {
        warning!("Couldn't delete the notification avatars in {}: {e}", dir.display());
    }
}
