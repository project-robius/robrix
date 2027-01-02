//! A `TextOrImage` view displays either an image, or a text that says why it can't be shown.
//!
//! It can also show a placeholder for an image that's still loading, or hidden until the user clicks it.
//! An image never leaves the space that we reserve for it, so that nothing moves when one of these replaces another.

use makepad_widgets::{image_cache::ImageCacheImpl, *};
use matrix_sdk::ruma::events::room::MediaSource;
use crate::{
    settings::app_preferences::AppPreferencesGlobal,
    shared::{attachment_download::media_source_mxc, failed_image::FailedImageWidgetRefExt, hover_highlight::can_highlight, lazy_view::{LazyViewWidgetExt, LazyViewWidgetRefExt}, styles::set_view_bg_color},
};

/// The least height of an image's space, which is just enough for everything that its placeholder can show.
const MIN_IMAGE_SPACE_HEIGHT: f64 = 40.0;
/// The same as the minimum width of the `hidden_view` below.
const MIN_PLACEHOLDER_WIDTH: f64 = 130.0;
/// The buttons of an image that can't be shown fit beneath the reason if the image can be at least this tall.
/// If not, they go beside it, which takes up more width than the image itself might.
const MIN_HEIGHT_FOR_NARROW_FAILED_IMAGE: f64 = 155.0;
const MIN_WIDTH_OF_LOW_FAILED_IMAGE: f64 = 440.0;
/// The radius of the rounded corners of an image's placeholder, and of the image itself if it has any.
const CORNER_RADIUS: f64 = 8.0;

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    // Shown in the space of a hidden image, which shows up once the user clicks this.
    mod.widgets.ShowImageLabel = View {
        width: Fit, height: Fit
        flow: Right
        align: Align{y: 0.5}
        spacing: 6

        icon := Icon {
            width: Fit, height: Fit
            draw_icon +: {
                svg: (ICON_EYE_OPEN)
                color: (COLOR_TEXT_MUTED)
            }
            icon_walk: Walk{width: 16, height: 16}
        }
        label := Label {
            width: Fit, height: Fit
            padding: 0
            draw_text +: {
                text_style: theme.font_regular { font_size: 10.5 }
                color: (COLOR_TEXT_MUTED)
            }
            text: "Show image"
        }
    }

    mod.widgets.TextOrImage = #(TextOrImage::register_widget(vm)) {

        width: Fill, height: Fit,
        flow: Overlay,
        hidden_bg_color: (COLOR_BG_PREVIEW_TRANSLUCENT)
        hidden_bg_color_hover: (COLOR_BG_PREVIEW_HOVER)

        image_view := View {
            visible: false,
            cursor: MouseCursor.Default, // Use `Hand` once we support clicking on the image
            width: Fill, height: Fit,
            min_height: #(MIN_IMAGE_SPACE_HEIGHT)
            image := mod.widgets.RoundableImage {
                width: Fill, height: Fill,
                fit: ImageFit.Smallest,
                downscale_to_drawn_size: true,
            }
        }
        // Takes up the space of an image that's hidden, still loading, or can't be shown,
        // see `show_hidden_image()`, `show_loading_image()`, and `show_failed_image()`.
        hidden_view := LazyView {
            template: RoundedView {
                width: Fill, height: Fit,
                // This leaves enough room for what's in it, whatever the image's shape is.
                min_width: "min(130px, 100%)", min_height: #(MIN_IMAGE_SPACE_HEIGHT)
                flow: Overlay,
                align: Align{x: 0.5, y: 0.5}
                show_bg: true,
                draw_bg +: {
                    color: (COLOR_BG_PREVIEW_TRANSLUCENT)
                    border_radius: #(CORNER_RADIUS / 2.0) // the corners are drawn with twice this radius
                }

                show_image_label := mod.widgets.ShowImageLabel {}
                loading_spinner := LoadingSpinner {
                    visible: false,
                    width: 24, height: 24
                    draw_bg +: { color: (COLOR_ACTIVE_PRIMARY) }
                }
                failed_image := LazyView { template: mod.widgets.FailedImage {} }
            }
        }
    }
}


/// A view that shows an image, or what takes its place while it's loading, hidden, or if it can't be shown.
#[derive(Script, Widget, ScriptHook)]
pub struct TextOrImage {
    #[deref] view: View,
    #[rust] status: TextOrImageStatus,
    #[rust] size_in_pixels: (usize, usize),
    /// The background color of a hidden image's placeholder.
    #[live] hidden_bg_color: Vec4f,
    #[live] hidden_bg_color_hover: Vec4f,
}

impl Widget for TextOrImage {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        // We handle hit events if the status is `Image`.
        if let TextOrImageStatus::Image(mxc_uri) = &self.status {
            let image_area = self.view.image(cx, ids!(image_view.image)).area();
            match event.hits(cx, image_area) {
                Hit::FingerDown(fe) if !fe.device.is_touch() => {
                    cx.set_key_focus(image_area);
                }
                Hit::FingerUp(fe) if fe.is_over && fe.is_primary_hit() && fe.was_tap() => {
                    cx.widget_action(
                        self.widget_uid(), 
                        TextOrImageAction::Clicked(mxc_uri.clone()),
                    );
                    cx.set_cursor(MouseCursor::Default);
                }
                Hit::FingerHoverIn(_) => {
                    cx.set_cursor(MouseCursor::Hand);
                }
                Hit::FingerHoverOut(_) => {
                    cx.set_cursor(MouseCursor::Default);
                }
                _ => {}
            }
        }
        // The placeholder of a hidden image can be clicked too, to show that image.
        else if let TextOrImageStatus::Hidden = &self.status {
            let hidden_view = self.view.lazy_view(cx, ids!(hidden_view)).content().as_view();
            if let Event::ClearHover = event {
                set_view_bg_color(cx, &hidden_view, self.hidden_bg_color);
            }
            match event.hits(cx, hidden_view.area()) {
                Hit::FingerHoverIn(FingerHoverEvent { device, .. }) | Hit::FingerDown(FingerDownEvent { device, .. }) => {
                    cx.set_cursor(MouseCursor::Hand);
                    if can_highlight(cx, &device) {
                        set_view_bg_color(cx, &hidden_view, self.hidden_bg_color_hover);
                    }
                }
                Hit::FingerHoverOut(_) => {
                    cx.set_cursor(MouseCursor::Default);
                    set_view_bg_color(cx, &hidden_view, self.hidden_bg_color);
                }
                Hit::FingerUp(fe) => {
                    set_view_bg_color(cx, &hidden_view, self.hidden_bg_color);
                    if fe.is_over && fe.is_primary_hit() && fe.was_tap() {
                        cx.widget_action(self.widget_uid(), TextOrImageAction::ClickedHiddenImage);
                        cx.set_cursor(MouseCursor::Default);
                    }
                }
                _ => {}
            }
        }
        self.view.handle_event(cx, event, scope);

        // We only find out that some images are broken once they've been decoded.
        if matches!(event, Event::Actions(_)) && self.status.is_image() {
            let image = self.view.image(cx, ids!(image_view.image));
            if !image.is_loading() && !image.has_content() {
                self.clear(cx);
                cx.widget_action(self.widget_uid(), TextOrImageAction::BrokenImage);
            }
        }
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        self.view.draw_walk(cx, scope, walk)
    }
}

impl TextOrImage {
    /// Sets the image content, which will be displayed on future draw operations.
    ///
    /// ## Arguments
    /// * `aspect_ratio`: the image's width divided by its height, as far as we know.
    ///   This sets how much space the image takes up, and it's drawn as big as it fits into that.
    ///   In a parent that sets our height itself, this has no effect.
    /// * `image_set_function`: this function will be called with an [ImageRef] argument,
    ///   which refers to the image that will be displayed within this `TextOrImage`.
    ///   This allows the caller to set the image contents in any way they want.
    ///   * If successful, the `image_set_function` should return the size of the image
    ///     in pixels as a tuple, `(width, height)`.
    ///   * If `image_set_function` returns an error, this `TextOrImage` is left blank.
    pub fn show_image<F, E>(&mut self, cx: &mut Cx, source_url: Option<MediaSource>, aspect_ratio: f64, image_set_function: F) -> Result<(), E>
        where F: FnOnce(&mut Cx, ImageRef) -> Result<(usize, usize), E>
    {
        let image_ref = self.view.image(cx, ids!(image_view.image));
        match image_set_function(cx, image_ref) {
            Ok(size_in_pixels) => {
                self.status = TextOrImageStatus::Image(source_url);
                self.size_in_pixels = size_in_pixels;
                let image_view = self.view(cx, ids!(image_view));
                image_view.set_visible(cx, true);
                self.lazy_view(cx, ids!(hidden_view)).set_visible(cx, false);
                if !self.view.walk.height.is_fill() {
                    reserve_image_space(cx, &image_view, aspect_ratio);
                }
                Ok(())
            }
            Err(e) => {
                self.clear(cx);
                Err(e)
            }
        }
    }

    /// Shows a placeholder for an image that's hidden until the user clicks it.
    ///
    /// The `aspect_ratio` of the image (its width divided by its height) lets the placeholder
    /// take up the same space as the image, so nothing moves once the image is shown.
    pub fn show_hidden_image(&mut self, cx: &mut Cx, aspect_ratio: f64) {
        self.show_placeholder(cx, TextOrImageStatus::Hidden, aspect_ratio);
    }

    /// Shows the same placeholder as [`Self::show_hidden_image()`], but with a spinner,
    /// for an image that's still being fetched.
    pub fn show_loading_image(&mut self, cx: &mut Cx, aspect_ratio: f64) {
        self.show_placeholder(cx, TextOrImageStatus::Loading, aspect_ratio);
    }

    /// Shows the same placeholder as [`Self::show_hidden_image()`], but with the `reason` why the image can't be shown,
    /// the image's `name`, and buttons to download and share it, all on top of its blurred `preview` if it has one.
    pub fn show_failed_image(&mut self, cx: &mut Cx, aspect_ratio: f64, reason: &str, name: &str, preview: Option<Texture>) {
        let placeholder = self.show_placeholder(cx, TextOrImageStatus::Failed, aspect_ratio);
        placeholder.lazy_view(cx, ids!(failed_image)).content().as_failed_image().set_content(cx, reason, name, preview);
    }

    /// Shows the placeholder that takes up the space of an image with the given `aspect_ratio`,
    /// with what belongs in it for the given `status`, and returns it.
    fn show_placeholder(&mut self, cx: &mut Cx, status: TextOrImageStatus, aspect_ratio: f64) -> ViewRef {
        self.view(cx, ids!(image_view)).set_visible(cx, false);
        let hidden_view = self.lazy_view(cx, ids!(hidden_view));
        hidden_view.set_visible(cx, true);
        let hidden_view = hidden_view.content().as_view();
        set_view_bg_color(cx, &hidden_view, self.hidden_bg_color);
        hidden_view.view(cx, ids!(show_image_label)).set_visible(cx, status.is_hidden());
        hidden_view.view(cx, ids!(loading_spinner)).set_visible(cx, matches!(status, TextOrImageStatus::Loading));
        hidden_view.lazy_view(cx, ids!(failed_image)).set_visible(cx, status.is_failed());

        let max_height = reserve_image_space(cx, &hidden_view, aspect_ratio);
        let mut max_width = max_height * aspect_ratio;
        if status.is_failed() && max_height < MIN_HEIGHT_FOR_NARROW_FAILED_IMAGE {
            // Making it wider than the image never makes it taller, since it's already as tall as it can be then.
            max_width = max_width.max(MIN_WIDTH_OF_LOW_FAILED_IMAGE);
        }
        if let Some(mut hidden_view) = hidden_view.borrow_mut() {
            hidden_view.walk.max_width = Some(FitBound::Abs(max_width));
        }
        self.status = status;
        hidden_view
    }

    /// Returns what this `TextOrImage` is currently showing.
    pub fn status(&self) -> TextOrImageStatus {
        self.status.clone()
    }

    /// Returns how wide the image (or its placeholder) can get within `max_width`, or `None` if this is blank.
    pub fn get_fitted_width(&self, cx: &mut Cx, max_width: f64) -> Option<f64> {
        let view = match self.status {
            TextOrImageStatus::Blank => return None,
            TextOrImageStatus::Image(_) => self.view.view(cx, ids!(image_view)),
            _ => self.view.lazy_view(cx, ids!(hidden_view)).content().as_view(),
        };
        let walk = view.borrow()?.walk;
        let points = |bound| match bound {
            Some(FitBound::Abs(points)) => Some(points),
            _ => None,
        };
        // The aspect ratio and the max height are always set, see `reserve_image_space()`.
        let width = points(walk.max_width).unwrap_or(points(walk.max_height)? * walk.aspect?);
        let min_width = if matches!(self.status, TextOrImageStatus::Image(_)) { 0.0 } else { MIN_PLACEHOLDER_WIDTH };
        Some(width.max(min_width).min(max_width))
    }

    /// Moves the image or its placeholder to the right side of our width, or back to the left.
    pub fn set_on_right(&mut self, cx: &mut Cx, is_on_right: bool) {
        let align_x = if is_on_right { 1.0 } else { 0.0 };
        self.view.layout.align.x = align_x;
        // An image can be narrower than its view, whose height is limited.
        if let Some(mut image_view) = self.view.view(cx, ids!(image_view)).borrow_mut() {
            image_view.layout.align.x = align_x;
        }
    }

    /// Hides all content, leaving this widget blank, e.g., to drop a previous image when reusing it.
    pub fn clear(&mut self, cx: &mut Cx) {
        self.view(cx, ids!(image_view)).set_visible(cx, false);
        self.lazy_view(cx, ids!(hidden_view)).set_visible(cx, false);
        self.status = TextOrImageStatus::Blank;
    }
}

/// Makes the given view as tall as an image with the given `aspect_ratio` in a message, and returns the max height.
///
/// This is the one place that decides how much space an image takes up, whatever we show in that space.
fn reserve_image_space(cx: &mut Cx, view: &ViewRef, aspect_ratio: f64) -> f64 {
    let max_height = cx.global::<AppPreferencesGlobal>().0.thumbnail_max_height.to_pixels() as f64;
    if let Some(mut view) = view.borrow_mut() {
        view.walk.aspect = Some(aspect_ratio);
        view.walk.max_height = Some(FitBound::Abs(max_height));
    }
    max_height
}

impl TextOrImageRef {
    /// See [TextOrImage::show_image()].
    pub fn show_image<F, E>(&self, cx: &mut Cx, source_url: Option<MediaSource>, aspect_ratio: f64, image_set_function: F) -> Result<(), E>
        where F: FnOnce(&mut Cx, ImageRef) -> Result<(usize, usize), E>
    {
        if let Some(mut inner) = self.borrow_mut() {
            inner.show_image(cx, source_url, aspect_ratio, image_set_function)
        } else {
            Ok(())
        }
    }

    /// See [TextOrImage::show_hidden_image()].
    pub fn show_hidden_image(&self, cx: &mut Cx, aspect_ratio: f64) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.show_hidden_image(cx, aspect_ratio);
        }
    }

    /// See [TextOrImage::show_loading_image()].
    pub fn show_loading_image(&self, cx: &mut Cx, aspect_ratio: f64) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.show_loading_image(cx, aspect_ratio);
        }
    }

    /// See [TextOrImage::show_failed_image()].
    pub fn show_failed_image(&self, cx: &mut Cx, aspect_ratio: f64, reason: &str, name: &str, preview: Option<Texture>) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.show_failed_image(cx, aspect_ratio, reason, name, preview);
        }
    }

    /// See [TextOrImage::status()].
    pub fn status(&self) -> TextOrImageStatus {
        self.borrow().map(|inner| inner.status()).unwrap_or_default()
    }

    /// Returns whether this is showing an image (or its placeholder) from the given source.
    pub fn is_showing_image_from(&self, source: &MediaSource) -> bool {
        self.borrow().is_some_and(|inner| matches!(
            &inner.status,
            TextOrImageStatus::Image(Some(shown)) if media_source_mxc(shown) == media_source_mxc(source)
        ))
    }

    /// See [TextOrImage::get_fitted_width()].
    pub fn get_fitted_width(&self, cx: &mut Cx, max_width: f64) -> Option<f64> {
        self.borrow()?.get_fitted_width(cx, max_width)
    }

    /// Draws the image with rounded corners, just like its placeholder always has, e.g., in a speech bubble.
    pub fn draw_with_rounded_corners(&self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) {
        let Some(mut inner) = self.borrow_mut() else { return };
        let images = [
            inner.view.image(cx, ids!(image_view.image)),
            inner.view.image(cx, ids!(failed_image.preview)),
        ];
        let set_corner_radius = |cx: &mut Cx, radius: f64| {
            for image in &images {
                if let Some(mut image) = image.borrow_mut() {
                    image.draw_bg.set_dyn_instance(cx, id!(corner_radius), &[radius as f32]);
                }
            }
        };
        set_corner_radius(cx, CORNER_RADIUS);
        inner.draw_walk_all(cx, scope, walk);
        set_corner_radius(cx, 0.0);
    }

    /// See [TextOrImage::set_on_right()].
    pub fn set_on_right(&self, cx: &mut Cx, is_on_right: bool) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.set_on_right(cx, is_on_right);
        }
    }

    /// See [TextOrImage::clear()].
    pub fn clear(&self, cx: &mut Cx) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.clear(cx);
        }
    }

    /// Returns the current image texture if the `TextOrImage` is currently displaying an image.
    ///
    /// If the `TextOrImage` is not displaying an image, this function returns `None`.
    ///
    /// Note that this function will return `None` if the `TextOrImage` widget is not yet laid out.
    pub fn get_texture(&self, cx: &mut Cx) -> Option<Texture> {
        self.borrow().and_then(|inner| {
            inner
                .view
                .image(cx, ids!(image_view.image))
                .borrow()
                .and_then(|image_inner| image_inner.get_texture(0).clone())
        })
    }
}

/// What a `TextOrImage` instance is currently showing.
#[derive(Debug, Default, Clone)]
pub enum TextOrImageStatus {
    #[default]
    Blank,
    /// Image source URL stored in this variant to be used 
    Image(Option<MediaSource>),
    /// A placeholder for an image that's hidden until the user clicks it.
    Hidden,
    /// The same placeholder, but with a spinner, for an image that's still being fetched.
    Loading,
    /// The same placeholder, but it says why the image can't be shown.
    Failed,
}
impl TextOrImageStatus {
    pub fn is_image(&self) -> bool {
        matches!(self, TextOrImageStatus::Image(_))
    }

    pub fn is_hidden(&self) -> bool {
        matches!(self, TextOrImageStatus::Hidden)
    }

    pub fn is_failed(&self) -> bool {
        matches!(self, TextOrImageStatus::Failed)
    }
}

/// Actions emitted by the `TextOrImage` based on user interaction with it.
#[derive(Debug, Clone, Default)]
pub enum TextOrImageAction {
    /// The user has clicked the `TextOrImage`, with source URL stored in this variant.
    Clicked(Option<MediaSource>),
    /// The user has clicked the placeholder of a hidden image, so that image should be shown.
    ClickedHiddenImage,
    /// The shown image turned out to be broken. Trying to show it again returns the reason why.
    BrokenImage,
    #[default]
    None
}
