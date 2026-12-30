//! Download a Matrix media attachment and save it to storage.

use std::{borrow::Cow, ffi::OsStr, io, path::{Path, PathBuf}, sync::{Arc, mpsc}, time::Duration};
use makepad_widgets::{Actions, ButtonRef, Cx, Event, SignalToUI, error, event::TouchState};
use matrix_sdk::ruma::{MxcUri, OwnedMxcUri, api::error::ErrorKind, events::room::MediaSource};
use robius_file_picker::{FileDialog, PickedFile, PickedFolder, StartLocation};
use robius_share::ShareSheet;
use serde::{Deserialize, Serialize};
use crate::{
    home::room_screen::TimelineUpdate,
    settings::app_preferences::{AppPreferences, AppPreferencesGlobal},
    shared::{
        downloaded_files::{DownloadedFiles, remember_downloaded_file},
        popup_list::{PopupKind, enqueue_popup_notification},
    },
    sliding_sync::{MatrixRequest, submit_async_request},
    temp_storage::get_temp_dir_path,
    utils::{UNKNOWN_ERROR_TEXT, explain_matrix_error, long_press_feedback, stringify_file_picker_error, stringify_io_error},
};

pub type TimelineUpdateSenderOption = Option<crossbeam_channel::Sender<TimelineUpdate>>;

/// The result of a download request.
pub enum MediaDownloadResult {
    Downloaded(Vec<u8>),
    /// Holds the latter half of an error message, see [`stringify_download_error()`].
    Failed(Cow<'static, str>),
    Cancelled,
}

/// Returns the latter half of an error message explaining why an attachment couldn't be downloaded.
pub fn stringify_download_error(error: &matrix_sdk::Error) -> Cow<'static, str> {
    match error {
        matrix_sdk::Error::DecryptorError(_) | matrix_sdk::Error::Io(_) => "it couldn't be decrypted.".into(),
        e if matches!(e.client_api_error_kind(), Some(ErrorKind::NotFound)) => "the server couldn't find it.".into(),
        e => explain_matrix_error(e),
    }
}

pub fn enqueue_already_downloading_notification() {
    const ALREADY_DOWNLOADING_MESSAGE: &str = "This media is already being downloaded.";
    enqueue_popup_notification(ALREADY_DOWNLOADING_MESSAGE, PopupKind::Warning, Some(4.0));
}

/// The mxc URI inside any media source, whether plain or encrypted.
pub fn media_source_mxc(source: &MediaSource) -> &OwnedMxcUri {
    match source {
        MediaSource::Plain(uri) => uri,
        MediaSource::Encrypted(file) => &file.url,
    }
}

/// Whether a pending transfer is a plain download or a share.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum TransferKind {
    Download,
    Share,
}

/// Info about a download or share that has begun or recently completed.
pub struct PendingDownload {
    pub mxc: OwnedMxcUri,
    pub state: PendingDownloadState,
    pub kind: TransferKind,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum PendingDownloadState {
    /// The request has been submitted to and is being handled by the backend worker task.
    InProgress,
    /// It succeeded, and will show a success indicator for a few seconds.
    JustSucceeded,
    /// It failed, and will show an error indicator for a few seconds.
    JustFailed,
}

/// What the download section below a message should show.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct DownloadDisplayState {
    /// Whether the attachment was saved to a file that can be opened,
    /// in which case the open button replaces the download button.
    pub is_downloaded: bool,
    /// The attachment's download or share that is in progress or that just finished, if any.
    pub transfer: Option<(TransferKind, PendingDownloadState)>,
}
impl DownloadDisplayState {
    /// Returns the kind of transfer that is in progress, if any.
    pub fn in_progress(&self) -> Option<TransferKind> {
        match self.transfer {
            Some((kind, PendingDownloadState::InProgress)) => Some(kind),
            _ => None,
        }
    }

    /// Returns the status to show after the download section's buttons, if any.
    pub fn status(&self) -> Option<DownloadStatus> {
        match self.transfer {
            Some((_, PendingDownloadState::InProgress)) => Some(DownloadStatus::InProgress),
            // Sharing an attachment downloads it first, so a share shows the same statuses as a download.
            Some((_, PendingDownloadState::JustSucceeded)) => Some(DownloadStatus::Downloaded),
            Some((_, PendingDownloadState::JustFailed)) => Some(DownloadStatus::Failed),
            None => self.is_downloaded.then_some(DownloadStatus::Downloaded),
        }
    }
}

/// The status shown after the buttons in the download section below a message.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum DownloadStatus {
    /// A download, or the download that a share begins with, is in progress.
    InProgress,
    /// The attachment was downloaded. This stays for as long as we know where it was saved,
    /// or for a few seconds after it was downloaded to share it.
    Downloaded,
    /// The attachment just failed to download.
    Failed,
}

/// How long (in seconds) the result of a download or share stays visible.
pub const DOWNLOAD_RESULT_DURATION_SECS: f64 = 5.0;

/// Returns what the download section below the message with the attachment
/// that has the given mxc URI should show.
///
/// `downloaded_files` comes from the `AppState`, if it's available.
pub fn download_display_state(
    mxc: &OwnedMxcUri,
    pending_downloads: &[PendingDownload],
    downloaded_files: Option<&DownloadedFiles>,
) -> DownloadDisplayState {
    DownloadDisplayState {
        is_downloaded: downloaded_files.is_some_and(|files| files.contains(mxc)),
        transfer: pending_downloads.iter()
            .find(|p| &p.mxc == mxc)
            .map(|p| (p.kind, p.state)),
    }
}

/// Metadata describing an attachment/media file to be downloaded.
#[derive(Clone, Debug)]
pub struct DownloadableAttachment {
    pub media_source: MediaSource,
    pub filename: String,
    pub size: Option<u64>,
    pub kind: DownloadKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DownloadKind {
    File,
    Audio,
    Video,
    Image,
}
impl DownloadKind {
    /// Returns the top-level MIME type for this kind of download.
    fn basic_mime_type(&self) -> Option<&'static str> {
        match self {
            Self::Image => Some("image/*"),
            Self::Audio => Some("audio/*"),
            Self::Video => Some("video/*"),
            Self::File => None,
        }
    }
}

/// A folder that the user chose for their downloads, instead of their Downloads folder.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DownloadsFolder {
    /// What it takes to access the folder again, see [`PickedFolder::to_bookmark()`].
    bookmark: String,
    /// The folder's full path on desktop, or just its name on mobile.
    name: String,
}

impl DownloadsFolder {
    fn new(folder: &PickedFolder) -> robius_file_picker::Result<Self> {
        Ok(Self { bookmark: folder.to_bookmark()?, name: folder.to_string() })
    }

    /// Returns the folder's full path on desktop, or just its name on mobile.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Gets access to the folder again. This can be slow, so don't call it on the main UI thread.
    ///
    /// Some platforms still find the folder after the user moved or renamed it, in which case this updates `self`.
    fn restore(&mut self) -> robius_file_picker::Result<PickedFolder> {
        let folder = PickedFolder::from_bookmark(&self.bookmark)?;
        if let Ok(new) = Self::new(&folder) && new != *self {
            let old = std::mem::replace(self, new.clone());
            Cx::post_action(DownloadsFolderAction::Moved { old, new });
        }
        Ok(folder)
    }
}

/// Posted from another thread when the folder for the user's downloads should change.
#[derive(Debug)]
pub enum DownloadsFolderAction {
    /// The user chose this folder in the settings.
    Chosen(DownloadsFolder),
    /// The user moved or renamed the `old` folder, which is now the `new` one.
    Moved { old: DownloadsFolder, new: DownloadsFolder },
}

/// Applies the given action to the user's preferences.
pub fn handle_downloads_folder_action(cx: &mut Cx, prefs: &mut AppPreferences, action: &DownloadsFolderAction) {
    let new_folder = match action {
        DownloadsFolderAction::Chosen(folder) => {
            enqueue_popup_notification("Updated downloads folder.", PopupKind::Success, Some(3.0));
            folder
        }
        DownloadsFolderAction::Moved { old, new } if prefs.downloads_folder.as_ref() == Some(old) => new,
        // The user chose another folder in the meantime.
        DownloadsFolderAction::Moved { .. } => return,
    };
    prefs.downloads_folder = Some(new_folder.clone());
    prefs.on_downloads_folder_changed(cx);
}

/// Shows the native dialog for choosing a folder for the user's downloads, starting in the `current` one.
pub fn choose_downloads_folder(current: Option<DownloadsFolder>) {
    fn on_error(e: robius_file_picker::Error) {
        error!("Failed to choose a downloads folder: {e:?}");
        enqueue_popup_notification(
            format!("Couldn't choose that folder: {}", stringify_file_picker_error(&e)),
            PopupKind::Error,
            None,
        );
    }
    std::thread::spawn(move || {
        let result = new_file_dialog(current).pick_folder(|result| {
            // This is `None` if the user dismissed the dialog.
            match result.and_then(|folder| folder.as_ref().map(DownloadsFolder::new).transpose()) {
                Ok(folder) => if let Some(folder) = folder {
                    Cx::post_action(DownloadsFolderAction::Chosen(folder));
                }
                Err(e) => on_error(e),
            }
        });
        if let Err(e) = result {
            on_error(e);
        }
    });
}

/// Returns a new native dialog that starts in the given folder, or else in the user's Downloads folder.
///
/// This can be slow, so don't call it on the main UI thread.
fn new_file_dialog(mut start_folder: Option<DownloadsFolder>) -> FileDialog {
    let dialog = FileDialog::new().set_start_location(StartLocation::Downloads);
    match start_folder.as_mut().map(DownloadsFolder::restore) {
        Some(Ok(folder)) => dialog.set_start_folder(&folder),
        _ => dialog,
    }
}

/// Where to save an attachment.
#[derive(Clone, Debug)]
pub struct SaveTo {
    /// The folder that the user chose for their downloads, or `None` for their Downloads folder.
    folder: Option<DownloadsFolder>,
    /// Whether to ask the user where to save it, starting in that folder, instead of saving it straight there.
    ask: bool,
}

impl SaveTo {
    /// Returns what the user's settings say, or the opposite of whether they say to ask the user.
    pub fn new(cx: &mut Cx, do_opposite: bool) -> Self {
        let prefs = &cx.global::<AppPreferencesGlobal>().0;
        Self {
            folder: prefs.downloads_folder.clone(),
            ask: prefs.ask_where_to_save_downloads != do_opposite,
        }
    }

    /// Returns where to save an attachment if the user just clicked (or tapped) its `download_button`.
    ///
    /// Alt/Option + click or a long press does the opposite of the user's settings for just this one download.
    /// For a long press, the button's events must also go through [`track_long_press()`].
    pub fn from_clicked(cx: &mut Cx, download_button: &ButtonRef, actions: &Actions) -> Option<Self> {
        if let Some(modifiers) = download_button.clicked_modifiers(actions) {
            Some(Self::new(cx, modifiers.alt))
        } else if download_button.long_pressed(actions) {
            long_press_feedback(cx);
            Some(Self::new(cx, true))
        } else {
            None
        }
    }
}

/// Lets the user long-press a download button, see [`SaveTo::from_clicked()`].
///
/// Call this for every event before the button handles it.
pub fn track_long_press(event: &Event, get_download_button: impl FnOnce() -> ButtonRef) {
    // A button that takes long presses ignores slow clicks and taps that move a little,
    // so ours only takes them from the moment of a long press until the next press.
    let is_long_press = match event {
        Event::LongPress(_) => true,
        Event::MouseDown(_) => false,
        Event::TouchUpdate(e) if e.touches.iter().all(|touch| touch.state == TouchState::Start) => false,
        _ => return,
    };
    if let Some(mut button) = get_download_button().borrow_mut() {
        button.enable_long_press = is_long_press;
    }
}

/// Fetches the attachment via the media cache and then calls `on_downloaded`.
fn download_media(
    info: DownloadableAttachment,
    update_sender: TimelineUpdateSenderOption,
    on_downloaded: impl FnOnce(String, OwnedMxcUri, Vec<u8>, TimelineUpdateSenderOption) + Send + 'static,
) {
    let mxc = media_source_mxc(&info.media_source).clone();
    let filename = info.filename.clone();
    submit_async_request(MatrixRequest::DownloadMedia {
        media_source: info.media_source,
        filename: info.filename,
        on_download_result: Box::new(move |result| match result {
            MediaDownloadResult::Downloaded(bytes) => on_downloaded(filename, mxc, bytes, update_sender),
            MediaDownloadResult::Failed(e) => {
                enqueue_popup_notification(
                    format!("Failed to download \"{filename}\": {e}"),
                    PopupKind::Error,
                    None,
                );
                finish_download_indicator(&update_sender, Some(&mxc), DownloadOutcome::Failed);
            }
            MediaDownloadResult::Cancelled => {
                finish_download_indicator(&update_sender, Some(&mxc), DownloadOutcome::Cancelled)
            }
        }),
    });
}

/// Saves the attachment, downloading it first unless an earlier share already did.
pub fn start_attachment_download(
    info: DownloadableAttachment,
    save_to: SaveTo,
    update_sender: TimelineUpdateSenderOption,
) {
    save_attachment(info, save_to, update_sender, false);
}

/// Like [`start_attachment_download()`], and then opens the file that the attachment was saved to.
pub fn start_attachment_download_and_open(
    info: DownloadableAttachment,
    save_to: SaveTo,
    update_sender: TimelineUpdateSenderOption,
) {
    save_attachment(info, save_to, update_sender, true);
}

/// Saves the attachment, downloading it first unless an earlier share already did,
/// and then opens the saved file if `open` is true.
fn save_attachment(info: DownloadableAttachment, save_to: SaveTo, update_sender: TimelineUpdateSenderOption, open: bool) {
    let SaveTo { folder, ask } = save_to;
    if ask {
        let mxc = media_source_mxc(&info.media_source).clone();
        let file_name = sanitize_file_name(&info.filename);
        let sender = update_sender.clone();
        // The user can already choose where to save it before we have it.
        let get_data = || get_attachment(info, sender).map_err(io::Error::other);
        show_save_dialog(file_name, get_data, folder, Some(mxc), update_sender, open);
        return;
    }
    let Some(path) = existing_share_file(&info) else {
        download_and_save(info, folder, update_sender, open);
        return;
    };
    // Don't read a large attachment file on the main UI thread.
    std::thread::spawn(move || match std::fs::read(&path) {
        Ok(bytes) => {
            let mxc = media_source_mxc(&info.media_source).clone();
            save_to_folder(info.filename, bytes.into(), folder, Some(mxc), update_sender, open);
        }
        Err(_) => download_and_save(info, folder, update_sender, open),
    });
}

/// Downloads the attachment and saves it straight to the given folder, or else to the user's Downloads folder,
/// and then opens the saved file if `open` is true.
fn download_and_save(
    info: DownloadableAttachment,
    folder: Option<DownloadsFolder>,
    update_sender: TimelineUpdateSenderOption,
    open: bool,
) {
    download_media(info, update_sender, move |filename, mxc, bytes, sender| {
        std::thread::spawn(move || save_to_folder(filename, bytes.into(), folder, Some(mxc), sender, open));
    });
}

/// Returns the attachment's contents, downloading it first unless an earlier share already did.
///
/// This blocks until the download is done, so don't call it on the main UI thread.
/// It only fails if the download did or if it was cancelled, which [`download_media()`] already dealt with.
fn get_attachment(info: DownloadableAttachment, update_sender: TimelineUpdateSenderOption) -> Result<Vec<u8>, mpsc::RecvError> {
    if let Some(path) = existing_share_file(&info)
        && let Ok(bytes) = std::fs::read(path)
    {
        return Ok(bytes);
    }
    let (sender, receiver) = mpsc::channel();
    download_media(info, update_sender, move |_, _, bytes, _| {
        let _ = sender.send(bytes);
    });
    receiver.recv()
}

/// Saves an attachment that's already in memory.
pub fn save_loaded_attachment(info: &DownloadableAttachment, save_to: SaveTo, bytes: Arc<[u8]>) {
    let mxc = media_source_mxc(&info.media_source).clone();
    let SaveTo { folder, ask } = save_to;
    if ask {
        show_save_dialog(sanitize_file_name(&info.filename), || Ok(bytes), folder, Some(mxc), None, false);
    } else {
        let filename = info.filename.clone();
        std::thread::spawn(move || save_to_folder(filename, bytes, folder, Some(mxc), None, false));
    }
}

/// Opens the native share sheet for the attachment, downloading it first
/// unless an earlier share already did.
pub fn start_attachment_share(
    info: DownloadableAttachment,
    update_sender: TimelineUpdateSenderOption,
) {
    if let Some(path) = existing_share_file(&info) {
        // Sharing a file can mean copying it, so don't do that on the main UI thread.
        std::thread::spawn(move || {
            let shared = share_file(&info.filename, info.kind, path);
            finish_share_indicator(&update_sender, media_source_mxc(&info.media_source), shared);
        });
        return;
    }
    let kind = info.kind;
    download_media(info, update_sender, move |filename, mxc, bytes, sender| {
        let shared = share_bytes(&filename, &mxc, kind, &bytes);
        finish_share_indicator(&sender, &mxc, shared);
    });
}

/// Opens the native share sheet for an attachment already in memory.
pub fn share_loaded_attachment(info: &DownloadableAttachment, bytes: Arc<[u8]>) {
    let info = info.clone();
    // Don't write a large attachment file to disk on the main UI thread.
    std::thread::spawn(move || match existing_share_file(&info) {
        Some(path) => share_file(&info.filename, info.kind, path),
        None => share_bytes(&info.filename, media_source_mxc(&info.media_source), info.kind, &bytes),
    });
}

/// Ends the download indicator of a share, given whether its share sheet was shown.
fn finish_share_indicator(update_sender: &TimelineUpdateSenderOption, mxc: &OwnedMxcUri, shared: bool) {
    // A share-step failure (already shown as a popup) just resets the indicator,
    // since the download itself did succeed.
    let outcome = if shared { DownloadOutcome::Succeeded } else { DownloadOutcome::Cancelled };
    finish_download_indicator(update_sender, Some(mxc), outcome);
}

/// Where an attachment's file is on this device.
pub enum AttachmentFile {
    Path(PathBuf),
    /// A platform URI, e.g., a `content://` URI on Android.
    Uri(String),
}

/// Presents the native share sheet for the file of an attachment with the given name and kind.
pub fn share_attachment_file(
    filename: &str,
    kind: DownloadKind,
    file: AttachmentFile,
) -> robius_share::Result<()> {
    let sheet = ShareSheet::new().set_title(format!("Share {filename}"));
    let sheet = match (file, kind.basic_mime_type()) {
        (AttachmentFile::Path(path), Some(mime)) => sheet.add_file_with_mime_type(path, mime),
        (AttachmentFile::Path(path), None) => sheet.add_file(path),
        (AttachmentFile::Uri(uri), Some(mime)) => sheet.add_file_uri_with_mime_type(uri, mime),
        (AttachmentFile::Uri(uri), None) => sheet.add_file_uri(uri),
    };
    sheet.share()
}

/// Shows an error for an attachment that couldn't be shared.
pub fn enqueue_share_failed_notification(filename: &str, error: &robius_share::Error) {
    error!("Failed to share {filename:?}: {error:?}");
    let reason = match error {
        robius_share::Error::Io(e) => stringify_io_error(e),
        robius_share::Error::NoHandler => "none of your apps can receive it.",
        robius_share::Error::AlreadyOpen => "another share sheet is already open.",
        robius_share::Error::UnsupportedItem | robius_share::Error::Unsupported => "this device doesn't support sharing it.",
        _ => UNKNOWN_ERROR_TEXT,
    };
    enqueue_popup_notification(
        format!("Couldn't open the share sheet for \"{filename}\": {reason}"),
        PopupKind::Error,
        None,
    );
}

/// Writes the given attachment `bytes` to a temp file and presents the native share sheet for it,
/// since sharing a file requires a real path.
///
/// Returns true if the share sheet was shown. Enqueues a popup error upon any failure.
fn share_bytes(filename: &str, mxc: &MxcUri, kind: DownloadKind, bytes: &[u8]) -> bool {
    let path = share_file_path(filename, mxc);
    if let Err(e) = write_share_file(&path, bytes) {
        error!("Failed to write the share file {path:?}: {e:?}");
        enqueue_popup_notification(
            format!("Failed to prepare \"{filename}\" for sharing: {}", stringify_io_error(&e)),
            PopupKind::Error,
            None,
        );
        return false;
    }
    share_file(filename, kind, path)
}

/// Presents the native share sheet for the given temp file of an attachment.
///
/// Returns true if the share sheet was shown. Enqueues a popup error upon any failure.
fn share_file(filename: &str, kind: DownloadKind, path: PathBuf) -> bool {
    let result = share_attachment_file(filename, kind, AttachmentFile::Path(path));
    if let Err(e) = &result {
        enqueue_share_failed_notification(filename, e);
    }
    result.is_ok()
}

/// Returns the temp file into which an attachment is written to share it.
fn share_file_path(filename: &str, mxc: &MxcUri) -> PathBuf {
    get_temp_dir_path()
        .join(sanitize_filename::sanitize(mxc.as_str()))
        .join(sanitize_file_name(filename))
}

/// Returns the temp file into which an earlier share wrote the given attachment, if it's still there.
fn existing_share_file(info: &DownloadableAttachment) -> Option<PathBuf> {
    let path = share_file_path(&info.filename, media_source_mxc(&info.media_source));
    path.is_file().then_some(path)
}

/// Writes the given attachment `bytes` into the given share file.
///
/// The bytes go into a new file that then replaces the share file, so the share file
/// is complete whenever it exists, even if two shares of the same attachment write it at once.
fn write_share_file(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    // The thread ID keeps two threads from writing to the same new file.
    let new_path = path.with_file_name(format!("{:?}.partial", std::thread::current().id()));
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let result = std::fs::write(&new_path, bytes).and_then(|()| std::fs::rename(&new_path, path));
    if result.is_err() {
        let _ = std::fs::remove_file(&new_path);
    }
    result
}

enum DownloadOutcome {
    Succeeded,
    Failed,
    /// The user dismissed the save dialog; return the indicator to idle.
    Cancelled,
}

/// Saves `data` as a new file in the given folder, or else in the user's Downloads folder,
/// without showing any dialog, and then opens that file if `open` is true.
///
/// If that fails (e.g., because the folder is gone, or because the user denied Robrix access
/// to their Downloads folder), this falls back to the native save dialog so the user can choose
/// where to save it.
///
/// iOS has no shared Downloads directory, so there we save it into the Downloads folder
/// within Robrix's own folder in the Files app (see `packaging/ios/Info.additions.plist`).
///
/// Getting access to the folder can be slow, so don't call this on the main UI thread.
fn save_to_folder(
    filename: String,
    data: Arc<[u8]>,
    mut folder: Option<DownloadsFolder>,
    mxc: Option<OwnedMxcUri>,
    update_sender: TimelineUpdateSenderOption,
    open: bool,
) {
    // The attachment's sender chose its name, so we can't save it to a file as-is.
    let file_name = sanitize_file_name(&filename);
    let picked_folder = folder.as_mut().map(DownloadsFolder::restore).transpose();
    let folder_name = match &folder {
        Some(folder) => {
            let path = Path::new(&folder.name);
            format!("your \"{}\" folder", path.file_name().and_then(OsStr::to_str).unwrap_or(&folder.name))
        }
        None if cfg!(target_os = "ios") => "Robrix's Downloads folder in the Files app".to_owned(),
        None => "your Downloads folder".to_owned(),
    };

    let on_failure = {
        let (file_name, folder_name, data) = (file_name.clone(), folder_name.clone(), data.clone());
        let (mxc, update_sender) = (mxc.clone(), update_sender.clone());
        move |e: robius_file_picker::Error| {
            error!("Failed to save {file_name:?} to {folder_name}: {e:?}");
            enqueue_popup_notification(
                format!(
                    "Couldn't save \"{file_name}\" to {folder_name}: {}\n\nPlease choose where to save it.",
                    stringify_file_picker_error(&e),
                ),
                PopupKind::Warning,
                Some(10.0),
            );
            show_save_dialog(file_name, || Ok(data), None, mxc, update_sender, open);
        }
    };
    let on_failure2 = on_failure.clone();
    let dialog = FileDialog::new().set_file_name(&file_name);
    let on_done = move |result: robius_file_picker::Result<Option<PickedFile>>| {
        match result {
            Ok(Some(saved_file)) => {
                // This differs from `file_name` if a file with that name already existed.
                let saved_name = saved_file.file_name().unwrap_or(&file_name);
                enqueue_popup_notification(
                    format!("Saved \"{saved_name}\" to {folder_name}."),
                    PopupKind::Success,
                    Some(DOWNLOAD_RESULT_DURATION_SECS),
                );
                if let Some(mxc) = &mxc {
                    remember_downloaded_file(mxc, saved_file, &filename, open);
                }
                finish_download_indicator(&update_sender, mxc.as_ref(), DownloadOutcome::Succeeded);
            }
            // The user dismissed the save dialog that's shown on platforms
            // where we can't save directly to the Downloads folder.
            Ok(None) => {
                finish_download_indicator(&update_sender, mxc.as_ref(), DownloadOutcome::Cancelled);
            }
            Err(e) => on_failure(e),
        }
    };

    let result = picked_folder.and_then(|folder| match folder {
        Some(folder) => dialog.save_data_to_folder(data, &folder, on_done),
        None => dialog.save_data_to_downloads(data, on_done),
    });
    if let Err(e) = result {
        on_failure2(e);
    }
}

/// Makes the given attachment name, which was chosen by its sender, safe to use as a file name.
fn sanitize_file_name(filename: &str) -> String {
    let sanitized = sanitize_filename::sanitize(filename);
    // A leading dot would hide the file on Unix-like systems.
    let name = sanitized.trim_start_matches(['.', ' ']);
    if name.is_empty() {
        "attachment".to_owned()
    } else {
        name.to_owned()
    }
}

/// Shows the native save-file dialog, writes the data from `get_data` to the user-chosen location,
/// and then opens that file if `open` is true.
///
/// The dialog starts in the given folder, or else in the user's Downloads folder.
/// `get_data` can block, as it's called on another thread. If the attachment has to be downloaded,
/// it returns the error from [`get_attachment()`] if that fails.
fn show_save_dialog<D: AsRef<[u8]> + Send + 'static>(
    file_name: String,
    get_data: impl FnOnce() -> io::Result<D> + Send + 'static,
    start_folder: Option<DownloadsFolder>,
    mxc: Option<OwnedMxcUri>,
    update_sender: TimelineUpdateSenderOption,
    open: bool,
) {
    let file_name2 = file_name.clone();
    let mxc2 = mxc.clone();
    let sender2 = update_sender.clone();
    let on_done = move |result: robius_file_picker::Result<Option<PickedFile>>| {
        match result {
            Ok(Some(saved_file)) => {
                // The user can change the file's name in the dialog.
                let saved_name = saved_file.file_name().unwrap_or(&file_name).to_owned();
                enqueue_popup_notification(
                    format!("Downloaded \"{saved_name}\"."),
                    PopupKind::Success,
                    Some(DOWNLOAD_RESULT_DURATION_SECS),
                );
                if let Some(mxc) = &mxc {
                    remember_downloaded_file(mxc, saved_file, &saved_name, open);
                }
                finish_download_indicator(&update_sender, mxc.as_ref(), DownloadOutcome::Succeeded);
            }
            // User dismissed the save dialog. The bytes are discarded, but the
            // matrix media cache makes a re-download effectively instant, so we
            // just return the indicator to idle without a popup.
            Ok(None) => {
                finish_download_indicator(&update_sender, mxc.as_ref(), DownloadOutcome::Cancelled);
            }
            // The download failed or was cancelled, which was already dealt with.
            Err(robius_file_picker::Error::Io(e)) if e.get_ref().is_some_and(|e| e.is::<mpsc::RecvError>()) => {}
            Err(e) => {
                error!("Failed to save {file_name:?}: {e:?}");
                enqueue_popup_notification(
                    format!("Failed to save \"{file_name}\": {}", stringify_file_picker_error(&e)),
                    PopupKind::Error,
                    None,
                );
                finish_download_indicator(&update_sender, mxc.as_ref(), DownloadOutcome::Failed);
            }
        }
    };

    // Getting access to the folder can be slow, so don't do that on the main UI thread.
    std::thread::spawn(move || {
        let res = new_file_dialog(start_folder)
            .set_file_name(&file_name2)
            .save_data_with(get_data, on_done);
        if let Err(e) = res {
            error!("Failed to open the save dialog for {file_name2:?}: {e:?}");
            enqueue_popup_notification(
                format!("Failed to open save dialog: {}", stringify_file_picker_error(&e)),
                PopupKind::Error,
                None,
            );
            finish_download_indicator(&sender2, mxc2.as_ref(), DownloadOutcome::Failed);
        }
    });
}

/// Handles the completion of a download, whether success, failure, or cancelled.
fn finish_download_indicator(
    update_sender: &TimelineUpdateSenderOption,
    mxc: Option<&OwnedMxcUri>,
    outcome: DownloadOutcome,
) {
    let Some(mxc) = mxc else { return };
    let Some(sender) = update_sender.as_ref() else { return };
    match outcome {
        DownloadOutcome::Cancelled => {
            let _ = sender.send(TimelineUpdate::AttachmentDownloadReset(mxc.clone()));
            SignalToUI::set_ui_signal();
        }
        DownloadOutcome::Succeeded | DownloadOutcome::Failed => {
            let result = match outcome {
                DownloadOutcome::Succeeded => Ok(()),
                _ => Err(String::new()),
            };
            let _ = sender.send(TimelineUpdate::AttachmentDownloadFinished(mxc.clone(), result));
            SignalToUI::set_ui_signal();
            // Clear the success/failure display after a short delay.
            let sender = sender.clone();
            let mxc = mxc.clone();
            crate::sliding_sync::spawn_async_task(async move {
                tokio::time::sleep(Duration::from_secs_f64(DOWNLOAD_RESULT_DURATION_SECS)).await;
                let _ = sender.send(TimelineUpdate::AttachmentDownloadResultExpired(mxc));
                SignalToUI::set_ui_signal();
            });
        }
    }
}
