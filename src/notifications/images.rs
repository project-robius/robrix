//! The images that notifications show with their messages, like an image message's photo or a sticker.
//!
//! These can be decrypted copies of encrypted media. Robrix deletes its own file of each one soon after no notification
//! it posted uses it, or in its next run if it stopped before then, and deletes all of them whenever it takes down
//! all of its notifications, like at logout. robius-notifications can keep copies of its own, like on Android.

use std::{cmp, ffi::OsStr, io::ErrorKind, path::PathBuf, sync::{Arc, Mutex}, time::Duration};
use makepad_widgets::warning;
use matrix_sdk::{Client, media::{MediaRequestParameters, UniqueKey}, reqwest::StatusCode};
use ruma::{
    OwnedRoomId, RoomId,
    events::{AnySyncMessageLikeEvent, SyncMessageLikeEvent, room::{ImageInfo, MediaSource, message::MessageType}},
};
use rustc_hash::{FxHashMap, FxHashSet};
use serde::{Deserialize, Serialize};
use tokio::{sync::{Semaphore, mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel}}, task::AbortHandle};
use uuid::Uuid;
use crate::{cache_dir, persistence::write_file_atomically, settings::app_preferences::AutoShowMedia, utils::MEDIA_THUMBNAIL_FORMAT};
use super::{NotificationPrefs, task::NotificationsTaskState};

const IMAGES_DIR_NAME: &str = "notification_images";
/// The most an image can weigh, in bytes. An encrypted image without a thumbnail downloads whole, so this keeps out big photos.
const MAX_IMAGE_SIZE: usize = 2 * 1024 * 1024;
/// How long an image's download can take, since the SDK gives media downloads all the time they need.
const IMAGE_FETCH_TIMEOUT: Duration = Duration::from_secs(60);
/// How many images download at once, since a room's notification can show many of them.
const MAX_CONCURRENT_FETCHES: usize = 3;
/// The types of encrypted images we download whole, which are the ones we pass to notifications:
/// PNG, JPEG and GIF everywhere, and WebP only on Android.
const IMAGE_MIMETYPES: &[&str] = &[
    "image/png",
    "image/jpeg",
    "image/jpg",
    "image/gif",
    #[cfg(target_os = "android")]
    "image/webp",
];
/// The longest side of an image we pass to notifications, in pixels. Some OS decodes the whole image
/// before it scales it down, so a small file that says it's huge could take gigabytes of memory.
const MAX_IMAGE_SIDE: usize = 4096;
/// The most pixels an image we pass to notifications can have, for the same reason.
const MAX_IMAGE_PIXELS: usize = 16_000_000;

/// The image a shown message carries, like an image message's photo or a sticker.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct MessageImage {
    /// The timeline's request for a still image, which shares the timeline's entry in the SDK's media store
    /// only when the timeline shows the image still. It requests the original of an image it animates
    /// (one marked `is_animated`, or a GIF, WebP or APNG whose info has no `is_animated`) in `ANIMATED_MEDIA_THUMBNAIL_FORMAT`.
    pub request: MediaRequestParameters,
    /// What its file is named before the extension, which is the same for every message with this image.
    pub file_stem: String,
}

// Two messages show the same image if they fetch the same thing.
impl PartialEq for MessageImage {
    fn eq(&self, other: &Self) -> bool {
        self.file_stem == other.file_stem
    }
}

impl Eq for MessageImage {}

impl MessageImage {
    /// Returns the image that a notification shows for this message, if it shows one.
    ///
    /// The `edit` is the new content of the message's newest valid edit, if it has one.
    pub(crate) fn from_message(event: &AnySyncMessageLikeEvent, edit: Option<&MessageType>) -> Option<Self> {
        if let Some(edit) = edit {
            return Self::from_message_type(edit);
        }
        match event {
            AnySyncMessageLikeEvent::RoomMessage(SyncMessageLikeEvent::Original(message)) => Self::from_message_type(&message.content.msgtype),
            AnySyncMessageLikeEvent::Sticker(SyncMessageLikeEvent::Original(sticker)) => {
                Self::new(sticker.content.source.clone().into(), Some(&sticker.content.info))
            }
            _ => None,
        }
    }

    /// Returns the image that a notification shows for a message of this type, if it shows one.
    pub(crate) fn from_message_type(msgtype: &MessageType) -> Option<Self> {
        match msgtype {
            MessageType::Image(image) => Self::new(image.source.clone(), image.info.as_deref()),
            _ => None,
        }
    }

    /// Returns what a notification fetches to show the image with this source and info, or `None` if a notification
    /// can't use it, like an encrypted original that may be too big or isn't of a type we pass to notifications.
    fn new(source: MediaSource, info: Option<&ImageInfo>) -> Option<Self> {
        // Like the timeline, we show the image's own thumbnail if it has one.
        let (source, size) = match info.and_then(|info| info.thumbnail_source.clone()) {
            Some(thumbnail_source) => (thumbnail_source, info.and_then(|info| info.thumbnail_info.as_ref()?.size)),
            // The server usually makes a small thumbnail of a plain image, so its size isn't checked up front,
            // and one that the server won't thumbnail is left out.
            None if matches!(source, MediaSource::Plain(_)) => (source, None),
            // An encrypted image downloads whole, so we only take a small one of a type we pass to notifications.
            None => {
                let info = info.filter(|info| info.mimetype.as_deref().is_some_and(|mimetype| IMAGE_MIMETYPES.contains(&mimetype)))?;
                (source, Some(info.size?))
            }
        };
        if size.is_some_and(|size| u64::from(size) > MAX_IMAGE_SIZE as u64) { return None }
        let request = MediaRequestParameters { source, format: MEDIA_THUMBNAIL_FORMAT.into() };
        let file_stem = Uuid::new_v5(&Uuid::NAMESPACE_URL, request.unique_key().as_bytes()).to_string();
        Some(Self { request, file_stem })
    }
}

pub(crate) struct ImageCache {
    // The key is an image's file stem, and the value is how far along its file is.
    // Rendering only reads the task's state, so this sits behind a mutex to let it start fetches.
    files: Mutex<FxHashMap<String, ImageFile>>,
    fetched_sender: UnboundedSender<FetchedImage>,
    fetched_receiver: UnboundedReceiver<FetchedImage>,
    fetch_permits: Arc<Semaphore>,
}

enum ImageFile {
    /// Being fetched for the notifications of these rooms.
    Fetching {
        room_ids: FxHashSet<OwnedRoomId>,
        /// Whether notifications wait for it, which they stop doing once it fails or takes too long.
        should_wait: bool,
        _fetch: FetchTask,
    },
    /// Its last fetch failed, so renders fetch it again but don't wait for it anymore.
    Failed,
    /// No notification can show it, like one that's too big or of a type we don't pass to notifications,
    /// so it isn't fetched again.
    Unusable,
    Saved(PathBuf),
}

/// A running fetch, which stops once its entry goes, like when the session ends.
struct FetchTask(AbortHandle);

impl Drop for FetchTask {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// An image that finished fetching, with its bytes, or else how its fetch failed.
pub(crate) struct FetchedImage {
    file_stem: String,
    image: Result<Vec<u8>, FetchFailure>,
}

enum FetchFailure {
    /// Like being offline, so a later render fetches it again.
    Temporary,
    /// Like the server not having it, it being too big, or it not decrypting, so it isn't fetched again.
    Permanent,
}

impl Default for ImageCache {
    fn default() -> Self {
        let (fetched_sender, fetched_receiver) = unbounded_channel();
        let fetch_permits = Arc::new(Semaphore::new(MAX_CONCURRENT_FETCHES));
        Self { files: Mutex::default(), fetched_sender, fetched_receiver, fetch_permits }
    }
}

impl ImageCache {
    /// Starts fetching the images of these that aren't saved yet, for the given room's notification,
    /// which re-renders once they're saved.
    pub(crate) fn fetch_images(&self, client: &Client, images: &[&MessageImage], room_id: &RoomId) {
        let mut files = self.files.lock().unwrap();
        for image in images {
            let has_failed = match files.get_mut(&image.file_stem) {
                Some(ImageFile::Saved(_) | ImageFile::Unusable) => continue,
                Some(ImageFile::Fetching { room_ids, .. }) => {
                    room_ids.insert(room_id.to_owned());
                    continue;
                }
                Some(ImageFile::Failed) => true,
                None => false,
            };
            let (client, image, fetched_sender, fetch_permits) =
                (client.clone(), (*image).clone(), self.fetched_sender.clone(), self.fetch_permits.clone());
            let file_stem = image.file_stem.clone();
            let fetch = tokio::spawn(async move {
                let result = fetch_image(&client, &image.request, &fetch_permits).await;
                let _ = fetched_sender.send(FetchedImage { file_stem: image.file_stem, image: result });
            });
            files.insert(file_stem, ImageFile::Fetching {
                room_ids: FxHashSet::from_iter([room_id.to_owned()]),
                should_wait: !has_failed,
                _fetch: FetchTask(fetch.abort_handle()),
            });
        }
    }

    /// Returns the files of these images that are saved, by file stem,
    /// and starts fetching the others for the given room's notification.
    pub(crate) fn get_image_files(&self, client: &Client, images: &[&MessageImage], room_id: &RoomId) -> FxHashMap<String, PathBuf> {
        self.fetch_images(client, images, room_id);
        let files = self.files.lock().unwrap();
        images.iter()
            .filter_map(|image| match files.get(&image.file_stem) {
                Some(ImageFile::Saved(path)) => Some((image.file_stem.clone(), path.clone())),
                _ => None,
            })
            .collect()
    }

    /// Returns whether a notification with these images waits for one that's still being fetched.
    pub(crate) fn should_wait_for_any(&self, images: &[&MessageImage]) -> bool {
        let files = self.files.lock().unwrap();
        images.iter().any(|image| matches!(files.get(&image.file_stem), Some(ImageFile::Fetching { should_wait: true, .. })))
    }

    /// Makes notifications show without these images until they're saved, instead of waiting for them.
    pub(crate) fn stop_waiting_for(&mut self, images: &[&MessageImage]) {
        let files = self.files.get_mut().unwrap();
        for image in images {
            if let Some(ImageFile::Fetching { should_wait, .. }) = files.get_mut(&image.file_stem) {
                *should_wait = false;
            }
        }
    }

    pub(crate) async fn next_fetched_image(&mut self) -> Option<FetchedImage> {
        self.fetched_receiver.recv().await
    }

    /// Saves a fetched image to its file, unless no notification shows it anymore,
    /// returning the rooms whose notifications can show it now.
    ///
    /// One that couldn't be fetched or saved gets fetched again the next time a notification needs it,
    /// unless no notification can show it.
    async fn save_fetched_image(&mut self, fetched: FetchedImage, is_shown: bool) -> FxHashSet<OwnedRoomId> {
        let FetchedImage { file_stem, image } = fetched;
        // Its messages went, or their images got hidden, while we fetched it, so it's not worth saving.
        if !is_shown {
            self.files.get_mut().unwrap().remove(&file_stem);
            return FxHashSet::default();
        }
        let file = match image {
            Ok(image) => match get_image_extension(&image) {
                Some(extension) if has_usable_size(&image) => {
                    let path = get_images_dir().join(format!("{file_stem}.{extension}"));
                    // It's synced to disk, since later runs use it without checking what's in it.
                    match write_file_atomically(&path, &image, true).await {
                        Ok(()) => ImageFile::Saved(path),
                        Err(e) => {
                            warning!("Couldn't save an image for notifications: {e}");
                            ImageFile::Failed
                        }
                    }
                }
                _ => ImageFile::Unusable,
            },
            Err(FetchFailure::Temporary) => ImageFile::Failed,
            Err(FetchFailure::Permanent) => ImageFile::Unusable,
        };
        let is_saved = matches!(file, ImageFile::Saved(_));
        match self.files.get_mut().unwrap().insert(file_stem, file) {
            Some(ImageFile::Fetching { room_ids, .. }) if is_saved => room_ids,
            _ => FxHashSet::default(),
        }
    }

    /// Deletes the saved images whose file stems aren't in `used`.
    async fn delete_files_except(&mut self, used: &FxHashSet<&str>) {
        let unused_paths: Vec<PathBuf> = self.files.get_mut().unwrap()
            .extract_if(|file_stem, file| matches!(file, ImageFile::Saved(_)) && !used.contains(file_stem.as_str()))
            .filter_map(|(_, file)| match file {
                ImageFile::Saved(path) => Some(path),
                _ => None,
            })
            .collect();
        for path in unused_paths {
            if let Err(e) = tokio::fs::remove_file(&path).await && e.kind() != ErrorKind::NotFound {
                warning!("Couldn't delete the notification image {}: {e}", path.display());
            }
        }
    }

    /// Starts out with the image files named in `file_names`, deleting every other file in their folder,
    /// like the ones an earlier run left half-written.
    async fn keep_only_files(&mut self, file_names: &FxHashSet<&str>) {
        let Ok(mut entries) = tokio::fs::read_dir(get_images_dir()).await else { return };
        let files = self.files.get_mut().unwrap();
        while let Ok(Some(entry)) = entries.next_entry().await {
            let path = entry.path();
            let is_kept = entry.file_name().to_str().is_some_and(|file_name| file_names.contains(file_name));
            match path.file_stem().and_then(OsStr::to_str).filter(|_| is_kept).map(ToOwned::to_owned) {
                Some(file_stem) => { files.insert(file_stem, ImageFile::Saved(path)); }
                None => { let _ = tokio::fs::remove_file(&path).await; }
            }
        }
    }
}

impl NotificationsTaskState {
    /// Returns where others' images show right away, going by the user's prefs and their account's media preview config.
    pub(crate) fn get_auto_show_media(&self, prefs: &NotificationPrefs) -> AutoShowMedia {
        choose_auto_show_media(prefs, self.account_auto_show_media)
    }

    /// Saves a fetched image if a notification still shows it, then re-renders the notifications that can show it now.
    pub(crate) async fn on_image_fetched(&mut self, fetched: FetchedImage) {
        let mut is_shown = false;
        if let Some(prefs) = &self.prefs {
            for (room_id, state) in &self.rooms {
                let has_image = |image: &MessageImage| image.file_stem == fetched.file_stem;
                if !state.messages.iter().any(|message| message.image.as_ref().is_some_and(has_image)) { continue }
                let Some(room) = self.client.get_room(room_id) else { continue };
                // The same rules as at render, so the prefs and the room's media rules can hide it.
                if self.get_shown_images(&room, state, prefs).await.iter().flatten().any(has_image) {
                    is_shown = true;
                    break;
                }
            }
        }
        for room_id in self.images.save_fetched_image(fetched, is_shown).await {
            if self.rooms.get(&room_id).is_some_and(|room| !room.messages.is_empty()) {
                self.mark_room_for_render(&room_id);
            }
        }
    }

    /// Deletes the image files that no notification shows or is about to show,
    /// once the crate answered every show that may still read one.
    pub(crate) async fn delete_unused_images(&mut self) {
        // The crate reads a notification's images later, on its own thread.
        if self.num_pending_shows > 0 { return }
        // What each notification showed when it was last posted, and what the ones that are about to post show.
        let posted_file_stems = self.posted_messages.values()
            .flatten()
            .filter_map(|message| message.image_file.as_deref())
            .map(|file_name| file_name.rsplit_once('.').map_or(file_name, |(file_stem, _)| file_stem));
        let pending_file_stems = self.rooms.values()
            .filter(|room| room.needs_render)
            .flat_map(|room| &room.messages)
            .filter_map(|message| Some(message.image.as_ref()?.file_stem.as_str()));
        let used: FxHashSet<&str> = posted_file_stems.chain(pending_file_stems).collect();
        self.images.delete_files_except(&used).await;
    }

    /// Keeps the image files of what an earlier run's notifications showed, which the OS may still show,
    /// and deletes the rest.
    pub(crate) async fn keep_posted_image_files(&mut self) {
        let file_names: FxHashSet<&str> = self.posted_messages.values()
            .flatten()
            .filter_map(|message| message.image_file.as_deref())
            .collect();
        self.images.keep_only_files(&file_names).await;
    }
}

/// Returns where others' images show right away: where the user's prefs say, or in fewer places if their account's
/// media preview config says so, since a UI only puts that in the prefs once it loads it.
/// A choice the user made here that isn't saved to their account yet wins over that config, like in the timeline.
fn choose_auto_show_media(prefs: &NotificationPrefs, account_auto_show_media: Option<AutoShowMedia>) -> AutoShowMedia {
    match account_auto_show_media {
        Some(account_auto_show_media) if !prefs.is_auto_show_media_unsaved => {
            cmp::max_by_key(prefs.auto_show_media, account_auto_show_media, |value| get_strictness(*value))
        }
        _ => prefs.auto_show_media,
    }
}

/// Ranks each `AutoShowMedia` by how many images it hides.
pub(crate) fn get_strictness(auto_show_media: AutoShowMedia) -> u8 {
    match auto_show_media {
        AutoShowMedia::Always => 0,
        AutoShowMedia::InPrivateRooms => 1,
        AutoShowMedia::Never => 2,
    }
}

/// Downloads an image, giving up on one that turns out bigger than `MAX_IMAGE_SIZE` or takes too long.
async fn fetch_image(client: &Client, request: &MediaRequestParameters, fetch_permits: &Semaphore) -> Result<Vec<u8>, FetchFailure> {
    let Ok(_permit) = fetch_permits.acquire().await else { return Err(FetchFailure::Temporary) };
    let media = client.media();
    let mut content_request = media.get_media_content(request, true);
    let mut progress = content_request.subscribe_to_recv_progress();
    // An event can say its image is smaller than it is, so we stop as soon as too much of it comes.
    let gets_too_big = async {
        while let Some(progress) = progress.next().await {
            if progress.total.max(progress.current) > MAX_IMAGE_SIZE { return }
        }
        std::future::pending().await
    };
    let result = tokio::select! {
        result = tokio::time::timeout(IMAGE_FETCH_TIMEOUT, content_request) => result,
        () = gets_too_big => return Err(FetchFailure::Permanent),
    };
    match result {
        Ok(Ok(image)) if image.len() > MAX_IMAGE_SIZE => Err(FetchFailure::Permanent),
        Ok(Ok(image)) => Ok(image),
        Ok(Err(e)) => {
            warning!("Couldn't fetch image {} for a notification: {e}", request.uri());
            Err(if is_permanent_failure(&e) { FetchFailure::Permanent } else { FetchFailure::Temporary })
        }
        Err(_) => {
            warning!("Fetching image {} for a notification took too long.", request.uri());
            Err(FetchFailure::Temporary)
        }
    }
}

/// Returns whether fetching an image that failed with this error would fail again.
fn is_permanent_failure(error: &matrix_sdk::Error) -> bool {
    // For a media request, these only come from an encrypted image that doesn't decrypt, like one with the wrong hash.
    if matches!(error, matrix_sdk::Error::Io(_) | matrix_sdk::Error::DecryptorError(_)) { return true }
    // The server can't make a thumbnail of it, or it doesn't have it or won't give it to us.
    error.as_client_api_error().is_some_and(|error|
        error.status_code.is_client_error()
            && !matches!(error.status_code, StatusCode::REQUEST_TIMEOUT | StatusCode::TOO_MANY_REQUESTS)
    )
}

/// Returns the file extension of an image of a type we pass to notifications, from its first bytes,
/// or `None` for any other type: PNG, JPEG and GIF everywhere, and WebP only on Android.
fn get_image_extension(image: &[u8]) -> Option<&'static str> {
    match image {
        [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1A, b'\n', ..] => Some("png"),
        [0xFF, 0xD8, 0xFF, ..] => Some("jpg"),
        [b'G', b'I', b'F', b'8', b'7' | b'9', b'a', ..] => Some("gif"),
        #[cfg(target_os = "android")]
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Some("webp"),
        _ => None,
    }
}

/// Returns whether an image's headers say it has pixels and is small enough to pass to notifications,
/// or `false` if its size can't be read.
///
/// This reads the headers itself, since makepad's `image_size_by_data` does much more: it inflates a PNG's
/// compressed text and color profile, allocates as much as a WebP's EXIF chunk says it holds, and copies a JPEG's
/// metadata, going over all of its extended XMP again after each segment.
fn has_usable_size(image: &[u8]) -> bool {
    let size = match get_image_extension(image) {
        Some("png") => get_png_size(image),
        Some("jpg") => get_jpeg_size(image),
        Some("gif") => get_gif_size(image),
        #[cfg(target_os = "android")]
        Some("webp") => get_webp_size(image),
        _ => None,
    };
    size.is_some_and(|(width, height)|
        width.min(height) > 0 && width.max(height) <= MAX_IMAGE_SIDE && width * height <= MAX_IMAGE_PIXELS
    )
}

/// Returns a PNG's size from its IHDR chunk, which has to come first.
fn get_png_size(png: &[u8]) -> Option<(usize, usize)> {
    // The signature, IHDR's length and type, then its big-endian width and height.
    match *png {
        [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1A, b'\n', _, _, _, _, b'I', b'H', b'D', b'R', w0, w1, w2, w3, h0, h1, h2, h3, ..] => {
            Some((u32::from_be_bytes([w0, w1, w2, w3]) as usize, u32::from_be_bytes([h0, h1, h2, h3]) as usize))
        }
        _ => None,
    }
}

/// Returns a JPEG's size from its frame header, which has to be its only one before its first scan.
fn get_jpeg_size(jpeg: &[u8]) -> Option<(usize, usize)> {
    let get_u16 = |i: usize| Some(usize::from(u16::from_be_bytes([*jpeg.get(i)?, *jpeg.get(i + 1)?])));
    let mut size = None;
    // After the start of image, each segment is 0xFF, any number of 0xFF fill bytes and a marker byte,
    // then, for most markers, a big-endian length that counts itself.
    let mut i = 2;
    loop {
        if *jpeg.get(i)? != 0xFF { return None }
        while jpeg.get(i + 1) == Some(&0xFF) { i += 1 }
        let marker = *jpeg.get(i + 1)?;
        match marker {
            // The first scan, whose compressed data follows.
            0xDA => return size,
            // TEM and RST0 to RST7, which have no length.
            0x01 | 0xD0..=0xD7 => {
                i += 2;
                continue;
            }
            // A stuffed 0, another start of image, or the end of the image, none of which belong before the first scan.
            0x00 | 0xD8 | 0xD9 => return None,
            // A frame header (SOF0 to SOF15 but for DHT, JPG and DAC): its length and sample precision, then its height and width.
            // A second one makes the size ambiguous, and libjpeg refuses it too.
            0xC0..=0xCF if !matches!(marker, 0xC4 | 0xC8 | 0xCC) => {
                if size.is_some() { return None }
                size = Some((get_u16(i + 7)?, get_u16(i + 5)?));
            }
            _ => {}
        }
        let len = get_u16(i + 2)?;
        if len < 2 { return None }
        i += 2 + len;
    }
}

/// Returns a GIF's size, which is its logical screen's, if every frame fits in that screen.
///
/// Decoders like gdk-pixbuf size each frame by its own descriptor, which can say it's much bigger than the screen,
/// so this walks every block to check each frame's descriptor. It also refuses the GIFs that a decoder could split
/// into other blocks than this walk does, since a frame could hide from it in those.
fn get_gif_size(gif: &[u8]) -> Option<(usize, usize)> {
    // Reads a little-endian 16-bit number into 32 bits, so that adding two can't overflow.
    let get_u16 = |i: usize| Some(u32::from(u16::from_le_bytes([*gif.get(i)?, *gif.get(i + 1)?])));
    // A color table follows a packed byte whose high bit is set, with 2^(n + 1) colors of 3 bytes for its low 3 bits n.
    let get_color_table_len = |packed: u8| if packed & 0x80 != 0 { 3 << ((packed & 7) + 1) } else { 0 };
    // Returns where the data sub-blocks that start at `i` end, which are each a length byte and that many bytes,
    // up to one of length 0, or `None` if they're cut off or one is shorter than `min_len` but not empty.
    let skip_sub_blocks = |mut i: usize, min_len: usize| loop {
        let len = usize::from(*gif.get(i)?);
        if len == 0 { return Some(i + 1) }
        if len < min_len { return None }
        i += 1 + len;
    };
    let (width, height) = (get_u16(6)?, get_u16(8)?);
    // The signature and the logical screen descriptor take 13 bytes, then the global color table follows,
    // and all of them have to be there.
    let mut i = 13 + get_color_table_len(*gif.get(10)?);
    if i > gif.len() { return None }
    loop {
        i = match gif.get(i) {
            // The trailer ends a GIF, and so does the end of the data between blocks, since every frame before it was checked.
            Some(0x3B) | None => return Some((width as usize, height as usize)),
            // An extension's label, then its sub-blocks.
            Some(0x21) => {
                let label = *gif.get(i + 1)?;
                let first_sub_block = gif.get(i + 3..i + 3 + usize::from(*gif.get(i + 2)?))?;
                // gdk-pixbuf and Qt read on past an empty first sub-block of a graphic control or application extension, and Skia
                // reads at least 4 bytes of a graphic control extension's first one, which the spec makes 4 bytes long, and at least 3
                // of each later sub-block of a NETSCAPE2.0 or ANIMEXTS1.0 application extension, which sets how many times
                // an animation loops. They'd find other blocks than this walk does if those sub-blocks were shorter.
                // gdk-pixbuf's loader, which GNOME Shell hands a file 4096 bytes and then 64 KiB at a time, also loses its place
                // when a piece ends inside an extension whose label is 0, since it takes that label to mean it hasn't read one
                // yet. And in an application extension other than a loop extension, it reads on past the empty sub-block that
                // ends it if that sub-block starts a piece. Every piece starts at a multiple of 4096 bytes.
                let min_len = match (label, first_sub_block) {
                    (0xF9, [_, _, _, _]) => 0,
                    (0x00, _) | (0xF9, _) | (0xFF, []) => return None,
                    (0xFF, b"NETSCAPE2.0" | b"ANIMEXTS1.0") => 3,
                    _ => 0,
                };
                let end = skip_sub_blocks(i + 2, min_len)?;
                if label == 0xFF && min_len == 0 && (end - 1) % 4096 == 0 { return None }
                end
            }
            // An image descriptor, with the frame's left, top, width and height and a packed byte,
            // then the frame's local color table, its LZW minimum code size and its image data's sub-blocks.
            Some(0x2C) => {
                let (left, top, frame_width, frame_height) = (get_u16(i + 1)?, get_u16(i + 3)?, get_u16(i + 5)?, get_u16(i + 7)?);
                if left + frame_width > width || top + frame_height > height { return None }
                skip_sub_blocks(i + 10 + get_color_table_len(*gif.get(i + 9)?) + 1, 0)?
            }
            // Anything else isn't a block.
            _ => return None,
        };
    }
}

/// Returns a WebP's size from its first chunk: the canvas of an extended WebP, which every frame has to fit in,
/// or else the size of its one frame.
#[cfg(target_os = "android")]
fn get_webp_size(webp: &[u8]) -> Option<(usize, usize)> {
    // The RIFF header takes 12 bytes, then the first chunk's type and length come before its data.
    match (webp.get(12..16)?, webp.get(20..)?) {
        // A lossy key frame's tag, whose low bit is 0, and its start code, then its width and height in 14 bits each.
        (b"VP8 ", &[tag, _, _, 0x9D, 0x01, 0x2A, w0, w1, h0, h1, ..]) if tag & 1 == 0 => {
            Some((usize::from(u16::from_le_bytes([w0, w1]) & 0x3FFF), usize::from(u16::from_le_bytes([h0, h1]) & 0x3FFF)))
        }
        // A lossless frame's signature, then its width and height less 1, in 14 bits each.
        (b"VP8L", &[0x2F, b0, b1, b2, b3, ..]) => {
            let bits = u32::from_le_bytes([b0, b1, b2, b3]);
            Some(((bits & 0x3FFF) as usize + 1, ((bits >> 14) & 0x3FFF) as usize + 1))
        }
        // An extended WebP's flags and 3 reserved bytes, then its canvas width and height less 1, in 24 bits each.
        (b"VP8X", &[_, _, _, _, w0, w1, w2, h0, h1, h2, ..]) => {
            Some((u32::from_le_bytes([w0, w1, w2, 0]) as usize + 1, u32::from_le_bytes([h0, h1, h2, 0]) as usize + 1))
        }
        _ => None,
    }
}

pub(crate) fn get_images_dir() -> PathBuf {
    cache_dir().join(IMAGES_DIR_NAME)
}

pub(crate) async fn delete_image_files() {
    let dir = get_images_dir();
    if let Err(e) = tokio::fs::remove_dir_all(&dir).await && e.kind() != ErrorKind::NotFound {
        warning!("Couldn't delete the notification images in {}: {e}", dir.display());
    }
}
