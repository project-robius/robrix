//! Remembers where the user's downloaded attachments were saved, so they can open or share them later.

use std::{collections::BTreeMap, io::ErrorKind, path::{Path, PathBuf}};
use makepad_widgets::{Cx, error};
use matrix_sdk::ruma::{MxcUri, OwnedMxcUri};
use robius_file_picker::PickedFile;
use serde::{Deserialize, Serialize};
use crate::{
    shared::{
        attachment_download::{
            AttachmentFile, DownloadableAttachment, enqueue_share_failed_notification,
            media_source_mxc, share_attachment_file,
        },
        popup_list::{PopupKind, enqueue_popup_notification},
    },
    utils::{UNKNOWN_ERROR_TEXT, open_uri},
};

/// Where each downloaded attachment was saved, keyed by the mxc URI of its media.
///
/// This is part of the `AppState`.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct DownloadedFiles(BTreeMap<OwnedMxcUri, DownloadedFile>);

impl DownloadedFiles {
    /// Returns whether the attachment with the given mxc URI was downloaded (as far as we know).
    pub fn contains(&self, mxc: &MxcUri) -> bool {
        self.0.contains_key(mxc)
    }

    /// Remembers where the attachment in the given action was saved,
    /// and opens that file if the attachment was downloaded in order to open it.
    pub fn remember(&mut self, saved: &AttachmentSavedAction) {
        self.0.insert(saved.mxc.clone(), saved.file.clone());
        if saved.open
            && let Err(e) = open_file(&saved.file, &saved.filename)
        {
            enqueue_open_error(&saved.filename, &e);
        }
    }

    /// Adds the given downloads to these, replacing any of these for the same attachments.
    pub fn append(&mut self, newer: Self) {
        self.0.extend(newer.0);
    }

    /// Opens the file that the given attachment was downloaded to, in the default app for its type.
    ///
    /// Returns false if the attachment must be downloaded (again) to open it: if it wasn't
    /// downloaded, or if that file was moved or deleted, in which case this forgets about it.
    pub fn open(&mut self, info: &DownloadableAttachment) -> bool {
        let mxc = media_source_mxc(&info.media_source);
        let Some(file) = self.0.get(mxc) else { return false };
        match open_file(file, &info.filename) {
            Ok(()) => true,
            Err(robius_open::Error::NotFound) => {
                self.0.remove(mxc);
                false
            }
            Err(e) => {
                enqueue_open_error(&info.filename, &e);
                true
            }
        }
    }

    /// Presents the native share sheet for the file that the given attachment was downloaded to.
    ///
    /// Returns false if the attachment must be downloaded (again) to share it: if it wasn't
    /// downloaded, or if that file was moved or deleted, in which case this forgets about it.
    pub fn share(&mut self, info: &DownloadableAttachment) -> bool {
        let mxc = media_source_mxc(&info.media_source);
        let Some(file) = self.0.get(mxc) else { return false };
        let filename = &info.filename;
        let result = match file.location() {
            Some(location) => share_attachment_file(filename, info.kind, location),
            // A file that we can't find a path for is as good as gone.
            None => Err(robius_share::Error::Io(ErrorKind::NotFound.into())),
        };
        match result {
            Ok(()) => true,
            Err(robius_share::Error::Io(e)) if e.kind() == ErrorKind::NotFound => {
                self.0.remove(mxc);
                false
            }
            Err(e) => {
                enqueue_share_failed_notification(filename, &e);
                true
            }
        }
    }
}

/// Opens the given file of the attachment with the given name, in the default app for its type.
fn open_file(file: &DownloadedFile, filename: &str) -> robius_open::Result<()> {
    // A file that we can't make a URI for is as good as gone.
    let Some(uri) = file.uri() else { return Err(robius_open::Error::NotFound) };
    let on_late_failure = {
        let (uri, filename) = (uri.clone(), filename.to_owned());
        move || enqueue_open_failed_notification(&uri, &filename)
    };
    open_uri(&uri, on_late_failure)
}

/// Shows an error for a file that couldn't be opened.
fn enqueue_open_error(filename: &str, error: &robius_open::Error) {
    error!("Failed to open {filename:?}: {error:?}");
    let message = match error {
        robius_open::Error::NoHandler => format!("None of your apps can open \"{filename}\"."),
        robius_open::Error::NotFound => format!("Couldn't open \"{filename}\": it couldn't be found."),
        _ => format!("Couldn't open \"{filename}\": {UNKNOWN_ERROR_TEXT}"),
    };
    enqueue_popup_notification(message, PopupKind::Error, None);
}

/// Shows an error for a file that couldn't be opened, for a reason that the platform didn't tell us.
fn enqueue_open_failed_notification(uri: &str, filename: &str) {
    error!("Failed to open downloaded file {uri}");
    enqueue_popup_notification(
        format!("Couldn't open \"{filename}\". You may not have an app that can open that file type."),
        PopupKind::Error,
        None,
    );
}

/// Where a downloaded attachment was saved.
#[derive(Clone, Debug, Serialize, Deserialize)]
enum DownloadedFile {
    /// The file's path. If the file is in the home directory, this is relative to it,
    /// since the home directory can move, e.g., whenever an iOS app is updated.
    Path(String),
    /// The file's URI, e.g., a `content://` URI on Android.
    Uri(String),
}

impl DownloadedFile {
    /// Returns where the given file was saved, if we can find it again later.
    fn new(file: &PickedFile) -> Option<Self> {
        let Some(path) = file.path() else {
            return file.uri().map(|uri| Self::Uri(uri.to_owned()));
        };
        let relative_path = path_in_home_dir(path);
        let path = relative_path.as_deref().unwrap_or(path);
        // We couldn't save a path that isn't valid UTF-8 as part of the `AppState`.
        path.to_str().map(|path| Self::Path(path.to_owned()))
    }

    /// Returns where this file is, unless we can't find its path anymore.
    fn location(&self) -> Option<AttachmentFile> {
        match self {
            Self::Path(path) => {
                let path = Path::new(path);
                let path = if path.is_relative() { std::env::home_dir()?.join(path) } else { path.to_owned() };
                Some(AttachmentFile::Path(path))
            }
            Self::Uri(uri) => Some(AttachmentFile::Uri(uri.clone())),
        }
    }

    /// Returns the URI for opening this file.
    fn uri(&self) -> Option<String> {
        match self.location()? {
            AttachmentFile::Path(path) => url::Url::from_file_path(path).ok().map(String::from),
            AttachmentFile::Uri(uri) => Some(uri),
        }
    }
}

/// Returns the given path relative to the home directory, if it's in there.
fn path_in_home_dir(path: &Path) -> Option<PathBuf> {
    // Either path could go through a symlink, e.g., `/var` is a link to `/private/var` on iOS.
    let home = std::env::home_dir()?.canonicalize().ok()?;
    let path = path.canonicalize().ok()?;
    path.strip_prefix(home).ok().map(Path::to_owned)
}

/// Posted by `remember_downloaded_file()`, so that the app can remember where an attachment was saved.
#[derive(Debug)]
pub struct AttachmentSavedAction {
    mxc: OwnedMxcUri,
    file: DownloadedFile,
    /// The attachment's name, which is shown if opening the file fails.
    filename: String,
    /// Whether to open the file now, since the attachment was downloaded in order to open it.
    open: bool,
}

/// Remembers that the attachment with the given mxc URI and name was saved to the given file,
/// so the user can open it later, and opens that file now if `open` is true.
///
/// This can be called from any thread, since it posts an action that the app handles
/// by saving this in its `AppState` (and opening the file on the main thread, as it must be).
/// Call this before telling the timeline that the download finished,
/// so the app has saved this by the time the timeline redraws.
///
/// This does nothing if the platform didn't tell us where that file is.
pub fn remember_downloaded_file(mxc: &OwnedMxcUri, file: &PickedFile, filename: &str, open: bool) {
    if let Some(file) = DownloadedFile::new(file) {
        Cx::post_action(AttachmentSavedAction {
            mxc: mxc.clone(),
            file,
            filename: filename.to_owned(),
            open,
        });
    }
}
