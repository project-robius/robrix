//! Image processing utilities.

use makepad_widgets::{Cx, image_cache::{decode_image_from_data, ImageError}};
use matrix_sdk::{attachment::Thumbnail, ruma::UInt};

/// The size that the thumbnail of an image we send fits in, the same as in Element Web.
const THUMBNAIL_MAX_SIZE: (usize, usize) = (800, 600);

/// The quality of a JPEG thumbnail, which keeps it sharp at a fraction of the image's file size.
const THUMBNAIL_JPEG_QUALITY: u8 = 80;

/// A thumbnail that saves at least this many bytes is worth uploading, even if it isn't under half the image's size.
///
/// Our biggest thumbnails (800×600, in PNG format) are about 2 MB at most,
/// so one that only saves 10% of the image's size never saves this much.
const THUMBNAIL_MIN_SAVINGS: usize = 256 * 1024;

/// The size that the copy of an image we make its blurhash from fits in.
///
/// A blurhash only keeps an image's broadest changes in color, which this few pixels still show.
const BLURHASH_SOURCE_MAX_SIZE: (usize, usize) = (32, 32);

/// Returns true if the given MIME type is an image format that robrix can display.
///
/// Delegates to [`crate::utils::is_supported_image_mimetype`] so display and
/// upload-preview gating share a single source of truth.
pub fn is_displayable_image(mime_type: &str) -> bool {
    crate::utils::is_supported_image_mimetype(mime_type)
}

/// What we send along with an image, so that other clients can show it
/// before (or instead of) downloading all of it.
#[derive(Debug, Default)]
pub struct ImageUploadInfo {
    /// A [BlurHash](https://blurha.sh/) of the image, which is shown while the image loads.
    pub blurhash: Option<String>,
    /// A smaller copy of the image, which is shown in its place.
    pub thumbnail: Option<Thumbnail>,
    /// Whether the image is animated, or `None` if we can't tell.
    pub is_animated: Option<bool>,
}

/// Decodes the image in `data` to get what we send along with it.
///
/// This takes a while for a big image, so don't call it on the UI thread or in an async task.
pub fn get_image_upload_info(data: &[u8]) -> Result<ImageUploadInfo, ImageError> {
    let image = decode_image_from_data(data)?;
    // An animation holds all of its frames in one texture, with its first frame at the top left.
    let (width, height) = image.animation.as_ref()
        .map_or((image.width, image.height), |animation| (animation.width, animation.height));
    let first_frame = Pixels { data: image.data.as_slice(), stride: image.width, width, height };
    let is_animated = image.animation.as_ref().is_some_and(|animation| animation.num_frames > 1);
    let is_opaque = first_frame.is_opaque();

    // A thumbnail of an animation would only show its first frame.
    let thumbnail_pixels = (!is_animated).then(|| first_frame.shrink_to_fit(THUMBNAIL_MAX_SIZE));
    let thumbnail = thumbnail_pixels.as_ref()
        .and_then(|pixels| encode_thumbnail(pixels, is_opaque))
        // A thumbnail is worth uploading too if it's under half the image's size,
        // as then even a single viewer saves more than it costs to upload, or if it saves a lot anyway.
        .filter(|thumbnail| {
            thumbnail.data.len() < data.len() / 2
                || data.len().saturating_sub(thumbnail.data.len()) >= THUMBNAIL_MIN_SAVINGS
        });

    // A blurhash has no transparency, so it would fill in an image's transparent parts with a color.
    let blurhash = is_opaque.then(|| {
        // Shrinking the thumbnail is quicker than shrinking the whole image again.
        let pixels = match &thumbnail_pixels {
            Some(thumbnail_pixels) => thumbnail_pixels.shrink_to_fit(BLURHASH_SOURCE_MAX_SIZE),
            None => first_frame.shrink_to_fit(BLURHASH_SOURCE_MAX_SIZE),
        };
        // Like Element Web, this uses more components along the longer side, and 4 on both for a square.
        let components_x = if pixels.width >= pixels.height { 4 } else { 3 };
        let components_y = if pixels.height >= pixels.width { 4 } else { 3 };
        blurhash::encode(components_x, components_y, pixels.width as u32, pixels.height as u32, &pixels.to_rgba())
    }).and_then(Result::ok);

    Ok(ImageUploadInfo { blurhash, thumbnail, is_animated: Some(is_animated) })
}

/// Encodes the given pixels as a JPEG thumbnail, or as a PNG one if they aren't opaque.
fn encode_thumbnail<D: AsRef<[u32]>>(pixels: &Pixels<D>, is_opaque: bool) -> Option<Thumbnail> {
    let (data, content_type) = if is_opaque {
        let mut data = Vec::new();
        jpeg_encoder::Encoder::new(&mut data, THUMBNAIL_JPEG_QUALITY).encode(
            &pixels.to_rgb(),
            u16::try_from(pixels.width).ok()?,
            u16::try_from(pixels.height).ok()?,
            jpeg_encoder::ColorType::Rgb,
        ).ok()?;
        (data, mime::IMAGE_JPEG)
    } else {
        let data = Cx::encode_rgba_as_png(pixels.width as u32, pixels.height as u32, &pixels.to_rgba()).ok()?;
        (data, mime::IMAGE_PNG)
    };
    Some(Thumbnail {
        size: UInt::try_from(data.len()).ok()?,
        width: UInt::try_from(pixels.width).ok()?,
        height: UInt::try_from(pixels.height).ok()?,
        data,
        content_type,
    })
}

/// A rectangle of `0xAARRGGBB` pixels, in rows that start `stride` pixels apart.
struct Pixels<D> {
    data: D,
    stride: usize,
    width: usize,
    height: usize,
}

impl<D: AsRef<[u32]>> Pixels<D> {
    fn rows(&self) -> impl Iterator<Item = &[u32]> {
        let data = self.data.as_ref();
        (0..self.height).map(move |y| &data[y * self.stride..][..self.width])
    }

    fn is_opaque(&self) -> bool {
        self.rows().flatten().all(|pixel| pixel >> 24 == 0xFF)
    }

    fn to_rgb(&self) -> Vec<u8> {
        self.rows().flatten()
            .flat_map(|pixel| [(pixel >> 16) as u8, (pixel >> 8) as u8, *pixel as u8])
            .collect()
    }

    fn to_rgba(&self) -> Vec<u8> {
        self.rows().flatten()
            .flat_map(|pixel| [(pixel >> 16) as u8, (pixel >> 8) as u8, *pixel as u8, (pixel >> 24) as u8])
            .collect()
    }

    /// Returns a copy of these pixels, shrunk to fit within `max_size` if they don't already.
    ///
    /// Each new pixel is the average of the ones it covers, weighted by their opacity
    /// so that the color of a transparent pixel doesn't show.
    fn shrink_to_fit(&self, (max_width, max_height): (usize, usize)) -> Pixels<Vec<u32>> {
        let scale = (max_width as f64 / self.width as f64)
            .min(max_height as f64 / self.height as f64)
            .min(1.0);
        let width = ((self.width as f64 * scale).round() as usize).max(1);
        let height = ((self.height as f64 * scale).round() as usize).max(1);
        let source = self.data.as_ref();
        let mut data = Vec::with_capacity(width * height);
        for y in 0..height {
            let source_rows = y * self.height / height..(y + 1) * self.height / height;
            for x in 0..width {
                let source_columns = x * self.width / width..(x + 1) * self.width / width;
                let [mut alpha, mut red, mut green, mut blue] = [0u64; 4];
                for source_row in source_rows.clone() {
                    let row_start = source_row * self.stride;
                    for pixel in &source[row_start + source_columns.start..row_start + source_columns.end] {
                        let pixel_alpha = u64::from(pixel >> 24);
                        alpha += pixel_alpha;
                        red += u64::from(pixel >> 16 & 0xFF) * pixel_alpha;
                        green += u64::from(pixel >> 8 & 0xFF) * pixel_alpha;
                        blue += u64::from(pixel & 0xFF) * pixel_alpha;
                    }
                }
                let count = (source_rows.len() * source_columns.len()) as u64;
                data.push(match alpha {
                    0 => 0,
                    _ => ((alpha / count) << 24 | (red / alpha) << 16 | (green / alpha) << 8 | (blue / alpha)) as u32,
                });
            }
        }
        Pixels { data, stride: width, width, height }
    }
}
