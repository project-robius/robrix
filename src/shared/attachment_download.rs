//! Download a Matrix media attachment and save it to storage.

use std::{borrow::Cow, path::{Path, PathBuf}, sync::Arc, time::Duration};
use makepad_widgets::{SignalToUI, error};
use matrix_sdk::ruma::{MxcUri, OwnedMxcUri, api::error::ErrorKind, events::room::MediaSource};
use robius_share::ShareSheet;
use crate::{
    home::room_screen::TimelineUpdate,
    shared::{
        downloaded_files::{DownloadedFiles, remember_downloaded_file},
        popup_list::{PopupKind, enqueue_popup_notification},
    },
    sliding_sync::{MatrixRequest, submit_async_request},
    temp_storage::get_temp_dir_path,
    utils::{UNKNOWN_ERROR_TEXT, explain_matrix_error, stringify_file_picker_error, stringify_io_error},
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

/// Downloads the attachment and saves it into the user's Downloads directory,
/// unless an earlier share already downloaded it.
pub fn start_attachment_download(
    info: DownloadableAttachment,
    update_sender: TimelineUpdateSenderOption,
) {
    save_attachment(info, update_sender, false);
}

/// Like [`start_attachment_download()`], and then opens the file that the attachment was saved to.
pub fn start_attachment_download_and_open(
    info: DownloadableAttachment,
    update_sender: TimelineUpdateSenderOption,
) {
    save_attachment(info, update_sender, true);
}

/// Saves the attachment into the user's Downloads directory, downloading it first
/// unless an earlier share already did, and then opens the saved file if `open` is true.
fn save_attachment(info: DownloadableAttachment, update_sender: TimelineUpdateSenderOption, open: bool) {
    let Some(path) = existing_share_file(&info) else {
        download_and_save(info, update_sender, open);
        return;
    };
    // Don't read a large attachment file on the main UI thread.
    std::thread::spawn(move || match std::fs::read(&path) {
        Ok(bytes) => {
            let mxc = media_source_mxc(&info.media_source).clone();
            save_to_downloads(info.filename, bytes.into(), Some(mxc), update_sender, open);
        }
        Err(_) => download_and_save(info, update_sender, open),
    });
}

/// Downloads the attachment and saves it into the user's Downloads directory,
/// and then opens the saved file if `open` is true.
fn download_and_save(info: DownloadableAttachment, update_sender: TimelineUpdateSenderOption, open: bool) {
    download_media(info, update_sender, move |filename, mxc, bytes, sender| {
        save_to_downloads(filename, bytes.into(), Some(mxc), sender, open);
    });
}

/// Saves an attachment already in memory directly into the user's Downloads directory.
pub fn save_loaded_attachment(info: &DownloadableAttachment, bytes: Arc<[u8]>) {
    let mxc = media_source_mxc(&info.media_source).clone();
    save_to_downloads(info.filename.clone(), bytes, Some(mxc), None, false);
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

/// Saves `data` as a new file in the user's Downloads directory, without showing any dialog,
/// and then opens that file if `open` is true.
///
/// If that fails (e.g., because the user denied Robrix access to their Downloads folder),
/// this falls back to the native save dialog so the user can choose where to save it.
/// iOS has no shared Downloads directory, so there we save it into the Downloads folder
/// within Robrix's own folder in the Files app (see `packaging/ios/Info.additions.plist`).
fn save_to_downloads(
    filename: String,
    data: Arc<[u8]>,
    mxc: Option<OwnedMxcUri>,
    update_sender: TimelineUpdateSenderOption,
    open: bool,
) {
    use robius_file_picker::{FileDialog, PickedFile};
    // The attachment's sender chose its name, so we can't save it to a file as-is.
    let file_name = sanitize_file_name(&filename);
    let dialog = FileDialog::new().set_file_name(&file_name);
    let file_name2 = file_name.clone();
    let mxc2 = mxc.clone();
    let sender2 = update_sender.clone();
    let fallback_data = Arc::clone(&data);
    let on_done = move |result: robius_file_picker::Result<Option<PickedFile>>| {
        match result {
            Ok(Some(saved_file)) => {
                // This differs from `file_name` if a file with that name already existed.
                let saved_name = saved_file.file_name().unwrap_or(&file_name);
                let message = if cfg!(target_os = "ios") {
                    format!("Saved \"{saved_name}\" to Robrix's Downloads folder in the Files app.")
                } else {
                    format!("Saved \"{saved_name}\" to your Downloads folder.")
                };
                enqueue_popup_notification(message, PopupKind::Success, Some(DOWNLOAD_RESULT_DURATION_SECS));
                if let Some(mxc) = &mxc {
                    remember_downloaded_file(mxc, &saved_file, &filename, open);
                }
                finish_download_indicator(&update_sender, mxc.as_ref(), DownloadOutcome::Succeeded);
            }
            // The user dismissed the save dialog that's shown on platforms
            // where we can't save directly to the Downloads folder.
            Ok(None) => {
                finish_download_indicator(&update_sender, mxc.as_ref(), DownloadOutcome::Cancelled);
            }
            Err(e) => {
                error!("Failed to save {file_name:?} to the Downloads folder: {e:?}");
                enqueue_popup_notification(
                    format!(
                        "Couldn't save \"{file_name}\" to your Downloads folder: {}\n\nPlease choose where to save it.",
                        stringify_file_picker_error(&e),
                    ),
                    PopupKind::Warning,
                    Some(10.0),
                );
                show_save_dialog(file_name, fallback_data, mxc, update_sender, open);
            }
        }
    };

    if let Err(e) = dialog.save_data_to_downloads(data, on_done) {
        error!("Failed to save {file_name2:?}: {e:?}");
        enqueue_popup_notification(
            format!("Failed to save \"{file_name2}\": {}", stringify_file_picker_error(&e)),
            PopupKind::Error,
            None,
        );
        finish_download_indicator(&sender2, mxc2.as_ref(), DownloadOutcome::Failed);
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

/// Shows the native save-file dialog and writes `data` to the user-chosen location,
/// and then opens that file if `open` is true.
fn show_save_dialog<D: AsRef<[u8]> + Send + 'static>(
    filename: String,
    data: D,
    mxc: Option<OwnedMxcUri>,
    update_sender: TimelineUpdateSenderOption,
    open: bool,
) {
    use robius_file_picker::{PickedFile, FileDialog, StartLocation};
    let filename2 = filename.clone();
    let mxc2 = mxc.clone();
    let sender2 = update_sender.clone();
    let on_done = move |result: robius_file_picker::Result<Option<PickedFile>>| {
        match result {
            Ok(Some(saved_file)) => {
                enqueue_popup_notification(
                    format!("Downloaded \"{filename2}\"."),
                    PopupKind::Success,
                    Some(DOWNLOAD_RESULT_DURATION_SECS),
                );
                if let Some(mxc) = &mxc {
                    remember_downloaded_file(mxc, &saved_file, &filename2, open);
                }
                finish_download_indicator(&update_sender, mxc.as_ref(), DownloadOutcome::Succeeded);
            }
            // User dismissed the save dialog. The bytes are discarded, but the
            // matrix media cache makes a re-download effectively instant, so we
            // just return the indicator to idle without a popup.
            Ok(None) => {
                finish_download_indicator(&update_sender, mxc.as_ref(), DownloadOutcome::Cancelled);
            }
            Err(e) => {
                error!("Failed to save {filename2:?}: {e:?}");
                enqueue_popup_notification(
                    format!("Failed to save \"{filename2}\": {}", stringify_file_picker_error(&e)),
                    PopupKind::Error,
                    None,
                );
                finish_download_indicator(&update_sender, mxc.as_ref(), DownloadOutcome::Failed);
            }
        }
    };

    let res = FileDialog::new()
        .set_file_name(&filename)
        .set_start_location(StartLocation::Downloads)
        .save_data(data, on_done);
    if let Err(e) = res {
        error!("Failed to open the save dialog for {filename:?}: {e:?}");
        enqueue_popup_notification(
            format!("Failed to open save dialog: {}", stringify_file_picker_error(&e)),
            PopupKind::Error,
            None,
        );
        finish_download_indicator(&sender2, mxc2.as_ref(), DownloadOutcome::Failed);
    }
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
