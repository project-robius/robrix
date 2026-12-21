//! A `TextOrImage` view displays either a text label or an image.
//!
//! This is useful to display a loading message while waiting for an image to be fetched,
//! or to display an error message if the image fails to load, etc.
//!
//! It can also show a placeholder for an image that's hidden until the user clicks it.

use makepad_widgets::{image_cache::ImageCacheImpl, *};
use matrix_sdk::ruma::events::room::MediaSource;
use crate::{settings::app_preferences::AppPreferencesGlobal, shared::{attachment_download::media_source_mxc, lazy_view::LazyViewWidgetExt, styles::set_view_bg_color}};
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

        text_view := SolidView {
            visible: true,
            width: Fill, height: Fit,
            show_bg: true,
            draw_bg.color: (COLOR_IMAGE_PLACEHOLDER_BG)

            label := Label {
                width: Fill, height: Fit,
                flow: Flow.Right{wrap: true},
                draw_text +: {
                    text_style: MESSAGE_TEXT_STYLE { }
                    color: (MESSAGE_TEXT_COLOR),
                }
            }
        }
        image_view := View {
            visible: false,
            cursor: MouseCursor.Default, // Use `Hand` once we support clicking on the image
            width: Fill, height: Fit,
            image := Image {
                width: Fill, height: Fit,
                fit: ImageFit.Smallest,
                downscale_to_drawn_size: true,
            }
        }
        // Takes up the space of an image that's hidden or still loading,
        // see `show_hidden_image()` and `show_loading_image()`.
        hidden_view := LazyView {
            template: RoundedView {
                width: Fill, height: Fit,
                // This leaves enough room for the label, whatever the image's shape is.
                min_width: 130, min_height: 40
                flow: Overlay,
                align: Align{x: 0.5, y: 0.5}
                show_bg: true,
                draw_bg +: {
                    color: (COLOR_BG_PREVIEW_TRANSLUCENT)
                    border_radius: 4.0
                }

                show_image_label := mod.widgets.ShowImageLabel {}
                loading_spinner := LoadingSpinner {
                    visible: false,
                    width: 24, height: 24
                    draw_bg +: { color: (COLOR_ACTIVE_PRIMARY) }
                }
            }
        }
    }
}


/// A view that holds an image or text content, and can switch between the two.
///
/// This is useful for displaying alternate text when an image is not (yet) available
/// or fails to load. It can also be used to display a loading message while an image
/// is being fetched.
#[derive(Script, Widget, ScriptHook)]
pub struct TextOrImage {
    #[deref] view: View,
    #[rust] status: TextOrImageStatus,
    // #[rust(TextOrImageStatus::Text)] status: TextOrImageStatus,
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
                Hit::FingerHoverIn(_) | Hit::FingerDown(_) => {
                    cx.set_cursor(MouseCursor::Hand);
                    set_view_bg_color(cx, &hidden_view, self.hidden_bg_color_hover);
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
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        self.view.draw_walk(cx, scope, walk)
    }
}

impl TextOrImage {
    /// Sets the text content, which will be displayed on future draw operations.
    ///
    /// ## Arguments
    /// * `text`: the text that will be displayed in this `TextOrImage`, e.g.,
    ///   a message like "Loading..." or an error message.
    pub fn show_text<T: AsRef<str>>(&mut self, cx: &mut Cx, text: T) {
        self.view(cx, ids!(image_view)).set_visible(cx, false);
        self.lazy_view(cx, ids!(hidden_view)).set_visible(cx, false);
        self.view(cx, ids!(text_view)).set_visible(cx, true);
        self.view.label(cx, ids!(text_view.label)).set_text(cx, text.as_ref());
        self.status = TextOrImageStatus::Text;
    }

    /// Sets the image content, which will be displayed on future draw operations.
    ///
    /// ## Arguments
    /// * `image_set_function`: this function will be called with an [ImageRef] argument,
    ///   which refers to the image that will be displayed within this `TextOrImage`.
    ///   This allows the caller to set the image contents in any way they want.
    ///   * If successful, the `image_set_function` should return the size of the image
    ///     in pixels as a tuple, `(width, height)`.
    ///   * If `image_set_function` returns an error, no change is made to this `TextOrImage`.
    pub fn show_image<F, E>(&mut self, cx: &mut Cx, source_url: Option<MediaSource>, image_set_function: F) -> Result<(), E>
        where F: FnOnce(&mut Cx, ImageRef) -> Result<(usize, usize), E>
    {
        let image_ref = self.view.image(cx, ids!(image_view.image));
        match image_set_function(cx, image_ref) {
            Ok(size_in_pixels) => {
                self.status = TextOrImageStatus::Image(source_url);
                self.size_in_pixels = size_in_pixels;
                self.view(cx, ids!(image_view)).set_visible(cx, true);
                self.view(cx, ids!(text_view)).set_visible(cx, false);
                self.lazy_view(cx, ids!(hidden_view)).set_visible(cx, false);
                Ok(())
            }
            Err(e) => {
                self.show_text(cx, "Failed to display image.");
                Err(e)
            }
        }
    }

    /// Shows a placeholder for an image that's hidden until the user clicks it.
    ///
    /// The `aspect_ratio` of the image (its width divided by its height) lets the placeholder
    /// take up the same space as the image, so nothing moves once the image is shown.
    pub fn show_hidden_image(&mut self, cx: &mut Cx, aspect_ratio: f64) {
        let placeholder = self.show_placeholder(cx, aspect_ratio);
        placeholder.view(cx, ids!(show_image_label)).set_visible(cx, true);
        placeholder.view(cx, ids!(loading_spinner)).set_visible(cx, false);
        self.status = TextOrImageStatus::Hidden;
    }

    /// Shows the same placeholder as [`Self::show_hidden_image()`], but with a spinner,
    /// for an image that's still being fetched.
    pub fn show_loading_image(&mut self, cx: &mut Cx, aspect_ratio: f64) {
        let placeholder = self.show_placeholder(cx, aspect_ratio);
        placeholder.view(cx, ids!(show_image_label)).set_visible(cx, false);
        placeholder.view(cx, ids!(loading_spinner)).set_visible(cx, true);
        self.status = TextOrImageStatus::Loading;
    }

    /// Shows the placeholder that takes up the space of an image with the given `aspect_ratio`,
    /// and returns it.
    fn show_placeholder(&mut self, cx: &mut Cx, aspect_ratio: f64) -> ViewRef {
        self.view(cx, ids!(text_view)).set_visible(cx, false);
        self.view(cx, ids!(image_view)).set_visible(cx, false);
        let hidden_view = self.lazy_view(cx, ids!(hidden_view));
        hidden_view.set_visible(cx, true);
        let hidden_view = hidden_view.content().as_view();
        set_view_bg_color(cx, &hidden_view, self.hidden_bg_color);
        let max_height = cx.global::<AppPreferencesGlobal>().0.thumbnail_max_height.to_pixels() as f64;
        if let Some(mut hidden_view) = hidden_view.borrow_mut() {
            hidden_view.walk.aspect = Some(aspect_ratio);
            hidden_view.walk.max_width = Some(FitBound::Abs(max_height * aspect_ratio));
            hidden_view.walk.max_height = Some(FitBound::Abs(max_height));
        }
        hidden_view
    }

    /// Returns whether this `TextOrImage` is currently displaying an image or text.
    pub fn status(&self) -> TextOrImageStatus {
        self.status.clone()
    }

    /// Hides all content, leaving this widget blank.
    ///
    /// Note that a newly-created `TextOrImage` shows its (empty) text view, so call
    /// this to blank it out, or to drop a previous image when reusing the widget.
    pub fn clear(&mut self, cx: &mut Cx) {
        self.view(cx, ids!(text_view)).set_visible(cx, false);
        self.view(cx, ids!(image_view)).set_visible(cx, false);
        self.lazy_view(cx, ids!(hidden_view)).set_visible(cx, false);
        self.status = TextOrImageStatus::Text;
    }
}

impl TextOrImageRef {
    /// See [TextOrImage::show_text()].
    pub fn show_text<T: AsRef<str>>(&self, cx: &mut Cx, text: T) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.show_text(cx, text);
        }
    }

    /// See [TextOrImage::show_image()].
    pub fn show_image<F, E>(&self, cx: &mut Cx, source_url: Option<MediaSource>, image_set_function: F) -> Result<(), E>
        where F: FnOnce(&mut Cx, ImageRef) -> Result<(usize, usize), E>
    {
        if let Some(mut inner) = self.borrow_mut() {
            inner.show_image(cx, source_url, image_set_function)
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

    /// See [TextOrImage::status()].
    pub fn status(&self) -> TextOrImageStatus {
        if let Some(inner) = self.borrow() {
            inner.status()
        } else {
            TextOrImageStatus::Text
        }
    }

    /// Returns whether this is showing an image (or its placeholder) from the given source.
    pub fn is_showing_image_from(&self, source: &MediaSource) -> bool {
        self.borrow().is_some_and(|inner| matches!(
            &inner.status,
            TextOrImageStatus::Image(Some(shown)) if media_source_mxc(shown) == media_source_mxc(source)
        ))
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

/// Whether a `TextOrImage` instance is currently displaying text or an image.
#[derive(Debug, Default, Clone)]
pub enum TextOrImageStatus {
    #[default]
    Text,
    /// Image source URL stored in this variant to be used 
    Image(Option<MediaSource>),
    /// A placeholder for an image that's hidden until the user clicks it.
    Hidden,
    /// The same placeholder, but with a spinner, for an image that's still being fetched.
    Loading,
}
impl TextOrImageStatus {
    pub fn is_text(&self) -> bool {
        matches!(self, TextOrImageStatus::Text)
    }

    pub fn is_image(&self) -> bool {
        matches!(self, TextOrImageStatus::Image(_))
    }

    pub fn is_hidden(&self) -> bool {
        matches!(self, TextOrImageStatus::Hidden)
    }
}

/// Actions emitted by the `TextOrImage` based on user interaction with it.
#[derive(Debug, Clone, Default)]
pub enum TextOrImageAction {
    /// The user has clicked the `TextOrImage`, with source URL stored in this variant.
    Clicked(Option<MediaSource>),
    /// The user has clicked the placeholder of a hidden image, so that image should be shown.
    ClickedHiddenImage,
    #[default]
    None
}
