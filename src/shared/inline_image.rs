//! An `InlineImage` shows an `mxc://` image inline with text, like a custom emoji.
//!
//! It draws each `<img>` in a message's HTML, and the image of each custom emoji reaction.

use std::cell::RefCell;

use makepad_widgets::{makepad_draw::turtle::Baseline, *};
use matrix_sdk::{media::MediaFormat, ruma::{MxcUri, OwnedMxcUri, events::room::MediaSource}};

use crate::{
    media_cache::{MediaCache, MediaCacheEntry, get_image_cache_key},
    settings::app_preferences::AppPreferencesGlobal,
    shared::lazy_view::LazyViewWidgetExt,
    utils,
};

/// The size of the icon in the space of a broken image.
const BROKEN_IMAGE_ICON_SIZE: f64 = 16.0;
/// That space must be at least this big to fit both the icon and the image's name.
const MIN_SIZE_WITH_NAME: Vec2d = dvec2(60.0, 44.0);

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    mod.widgets.InlineImage = #(InlineImage::register_widget(vm)) {
        width: 18, height: 18
        align: Align{x: 0.5, y: 0.5}

        // Not just called `image`, since looking up a message's own `image` would find this one in its caption first.
        inline_img := Image {
            // Hidden until its image arrives.
            visible: false
            width: Fill, height: Fill
            fit: ImageFit.Smallest
            downscale_to_drawn_size: true
        }
        // Takes up the space of an image that can't be shown.
        broken_image := LazyView {
            template: RoundedView {
                width: Fill, height: Fill
                flow: Down
                spacing: 4
                align: Align{x: 0.5, y: 0.5}
                show_bg: true
                draw_bg +: {
                    color: (COLOR_BG_PREVIEW_TRANSLUCENT)
                    border_radius: 4.0
                }

                Icon {
                    width: Fit, height: Fit
                    draw_icon +: {
                        svg: (ICON_BROKEN_IMAGE)
                        color: (COLOR_TEXT_MUTED)
                    }
                    icon_walk: Walk{width: #(BROKEN_IMAGE_ICON_SIZE), height: #(BROKEN_IMAGE_ICON_SIZE)}
                }
                name_label := Label {
                    width: Fill, height: Fit
                    padding: Inset{left: 6, right: 6}
                    align: Align{x: 0.5}
                    max_lines: 1
                    text_overflow: Ellipsis
                    draw_text +: {
                        text_style: theme.font_regular { font_size: 9.5 }
                        color: (COLOR_TEXT_MUTED)
                    }
                }
            }
        }

        hidden_image_link: HtmlLink {
            color: (COLOR_LINK)
            hover_color: (COLOR_LINK_HOVER)
            grab_key_focus: false
        }
    }
}

thread_local! {
    /// The images of every `InlineImage`, shared by all rooms, since the same custom emoji show up everywhere.
    ///
    /// We fetch each image in full, since most are small emoji that may be animated.
    static INLINE_IMAGE_CACHE: RefCell<MediaCache> = RefCell::new(MediaCache::new(None));
}

/// How far along an `InlineImage` is with showing its image.
#[derive(Clone, Copy, Default, PartialEq)]
enum FetchState {
    /// We haven't fetched it, or fetching it failed.
    #[default]
    NotFetched,
    /// We're waiting for it to arrive.
    Fetching,
    /// We've loaded it into our `Image`.
    Fetched,
}

/// An `mxc://` image drawn inline with text, like a custom emoji.
#[derive(Script, Widget)]
pub struct InlineImage {
    #[deref] view: View,

    /// Our image's URI, or `None` for an `<img>` from anywhere else, since we only fetch `mxc://` images.
    #[rust] mxc_uri: Option<OwnedMxcUri>,
    #[rust] fetch_state: FetchState,
    #[rust] alt_text: String,
    #[rust] tooltip: String,
    /// The `:shortcode:` name of a custom emoji, or `None` for any other image.
    #[rust] shortcode: Option<String>,
    /// The size that the `<img>` tag asks for, in pixels.
    #[rust] html_width: Option<f64>,
    #[rust] html_height: Option<f64>,
    /// Whether [`hide_inline_images()`] marked this image as hidden.
    #[rust] is_hidden: bool,
    /// Whether this image is in a link or a spoiler, which handles the mouse over it.
    #[rust] is_in_link_or_spoiler: bool,
    /// Stands in for a hidden image, and opens it in the image viewer.
    #[live] hidden_image_link: HtmlLink,
}

impl ScriptHook for InlineImage {
    fn on_after_new_scoped(&mut self, _vm: &mut ScriptVm, scope: &mut Scope) {
        let Some(doc) = scope.props.get::<makepad_html::HtmlDoc>() else { return };
        let parse_size = |attr: &str| attr.trim()
            .trim_end_matches("px")
            .parse::<f64>()
            .ok()
            .filter(|size| *size > 0.0);
        let mut walker = doc.new_walker_with_index(scope.index + 1);
        while let Some((lc, attr)) = walker.while_attr_lc() {
            match lc {
                id!(src) => self.mxc_uri = <&MxcUri>::from(attr).is_valid().then(|| attr.into()),
                id!(alt) => self.alt_text = attr.into(),
                id!(title) => self.tooltip = attr.into(),
                id!(width) => self.html_width = parse_size(attr),
                id!(height) => self.html_height = parse_size(attr),
                id!(hidden) => self.is_hidden = true,
                _ => ()
            }
        }
        // The SDK's sanitizer drops `data-mx-emoticon`, so we know a custom emoji by its `:shortcode:` name.
        self.shortcode = [&self.alt_text, &self.tooltip].into_iter().find(|name|
            name.len() > 2
                && name.starts_with(':')
                && name.ends_with(':')
                && !name.contains(char::is_whitespace)
        ).cloned();
        if self.tooltip.is_empty() {
            self.tooltip = self.alt_text.clone();
        }
    }
}

impl Widget for InlineImage {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        if let Event::Signal = event
            && self.fetch_state == FetchState::Fetching
        {
            self.load_image(cx);
            if self.fetch_state != FetchState::Fetching {
                self.redraw(cx);
            }
        }

        // We only hit-test mouse moves, so that pressing on this image still presses what it's in, e.g., a message.
        if !self.tooltip.is_empty()
            && !self.is_in_link_or_spoiler
            && matches!(event, Event::MouseMove(_) | Event::MouseLeave(_))
        {
            let area = self.view.area();
            match event.hits(cx, area) {
                Hit::FingerHoverIn(_) => cx.widget_action(
                    self.widget_uid(),
                    TooltipAction::HoverIn {
                        text: self.tooltip.clone(),
                        widget_rect: area.rect(cx),
                        options: CalloutTooltipOptions {
                            position: TooltipPosition::Top,
                            ..Default::default()
                        },
                    },
                ),
                Hit::FingerHoverOut(_) => cx.widget_action(self.widget_uid(), TooltipAction::HoverOut),
                _ => ()
            }
        }

        self.hidden_image_link.handle_event(cx, event, scope);
        self.view.handle_event(cx, event, scope);
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        let Some(mxc_uri) = self.mxc_uri.as_ref() else {
            if let Some(tf) = scope.data.get_mut::<TextFlow>()
                && !self.alt_text.is_empty()
            {
                tf.draw_text(cx, &self.alt_text);
            }
            return DrawStep::done();
        };

        if self.is_hidden && let Some(tf) = scope.data.get_mut::<TextFlow>() {
            let name = self.name();
            // Clicking a short preview opens the message that it's of, so we don't put a link in it.
            if tf.max_lines > 0 {
                tf.draw_text(cx, &name);
                return DrawStep::done();
            }
            self.hidden_image_link.url = mxc_uri.to_string();
            self.hidden_image_link.set_text(cx, &name);
            return self.hidden_image_link.draw_walk(cx, scope, walk);
        }

        let can_show_image = self.load_image(cx);

        // In HTML, we size ourselves to fit the text around us.
        let walk = match scope.data.get_mut::<TextFlow>() {
            Some(tf) => {
                self.is_in_link_or_spoiler = tf.areas_tracker.is_tracking();
                let font_scale = tf.draw_text.font_scale as f64;
                let line_probe = tf.line_probe(cx);
                let Some(row) = line_probe.rows.first() else { return DrawStep::done() };
                let ascender = row.ascender_in_lpxs as f64 * font_scale;
                let line_height = ascender - row.descender_in_lpxs as f64 * font_scale;

                // A custom emoji is as tall as a line of text. So is any image in a short preview,
                // and any image of unknown size, since its height can't change once it arrives.
                let is_line_sized = self.shortcode.is_some()
                    || tf.max_lines > 0
                    || (self.html_width.is_none() && self.html_height.is_none());
                let (width, height, baseline) = if is_line_sized {
                    let aspect_ratio = self.html_width.zip(self.html_height)
                        .map_or(1.0, |(width, height)| width / height);
                    // This puts our top and bottom at the text's ascender and descender.
                    (line_height * aspect_ratio, line_height, Baseline::At(ascender as f32))
                } else {
                    let width = self.html_width.or(self.html_height).unwrap_or(line_height);
                    let height = self.html_height.or(self.html_width).unwrap_or(line_height);
                    let max_height = cx.global::<AppPreferencesGlobal>().0.thumbnail_max_height.to_pixels() as f64;
                    let scale = (cx.turtle().inner_width() / width).min(max_height / height).min(1.0);
                    // Like in a browser, a bigger image sits on the text's baseline.
                    (width * scale, height * scale, Baseline::None)
                };
                if is_line_sized && !can_show_image {
                    tf.draw_text(cx, &self.name());
                    return DrawStep::done();
                }
                self.show_broken_image(cx, !can_show_image, dvec2(width, height));
                Walk {
                    width: Size::Fixed(width),
                    height: Size::Fixed(height),
                    baseline,
                    ..walk
                }
            }
            None if can_show_image => walk,
            None => return DrawStep::done(),
        };
        self.view.draw_walk(cx, scope, walk)
    }
}

impl InlineImage {
    /// Returns the text that we show if this image is hidden, or if we can't show it.
    fn name(&self) -> String {
        match &self.shortcode {
            Some(shortcode) => shortcode.clone(),
            None if self.alt_text.is_empty() => "[Image]".into(),
            None => format!("[Image: {}]", self.alt_text),
        }
    }

    /// Sets whether we show that our image is broken, in the space of the given `size` that it would've taken up,
    /// so that nothing around it moves.
    fn show_broken_image(&mut self, cx: &mut Cx, is_broken: bool, size: Vec2d) {
        let broken_image = self.view.lazy_view(cx, ids!(broken_image));
        broken_image.set_visible(cx, is_broken && size.x.min(size.y) >= BROKEN_IMAGE_ICON_SIZE);
        if is_broken {
            self.view.image(cx, ids!(inline_img)).set_visible(cx, false);
            let name_label = broken_image.content().label(cx, ids!(name_label));
            name_label.set_text(cx, &self.alt_text);
            let has_room_for_name = size.x >= MIN_SIZE_WITH_NAME.x && size.y >= MIN_SIZE_WITH_NAME.y;
            name_label.set_visible(cx, has_room_for_name && !self.alt_text.is_empty());
        }
    }

    /// Shows our image if it has arrived, or else fetches it.
    ///
    /// Returns false if we can't show it, either because it's broken or because we couldn't fetch it.
    fn load_image(&mut self, cx: &mut Cx) -> bool {
        let Some(mxc_uri) = self.mxc_uri.as_ref() else { return false };
        let image = self.view.image(cx, ids!(inline_img));
        if self.fetch_state != FetchState::Fetched {
            let entry = INLINE_IMAGE_CACHE.with_borrow_mut(|cache|
                cache.try_get_media_or_fetch(&MediaSource::Plain(mxc_uri.clone()), MediaFormat::File).0
            );
            self.fetch_state = match entry {
                MediaCacheEntry::Loaded(data) => {
                    let cache_key = get_image_cache_key(mxc_uri, &MediaFormat::File);
                    match utils::load_image_with_cache_key(&image, cx, &cache_key, data) {
                        Ok(()) => image.set_visible(cx, true),
                        Err(e) => error!("Failed to load inline image {mxc_uri}: {e:?}"),
                    }
                    FetchState::Fetched
                }
                MediaCacheEntry::Requested => FetchState::Fetching,
                MediaCacheEntry::Failed(_) => FetchState::NotFetched,
            };
        }
        match self.fetch_state {
            FetchState::NotFetched => false,
            FetchState::Fetching => true,
            FetchState::Fetched => image.is_loading() || image.has_content(),
        }
    }
}

impl InlineImageRef {
    /// Shows the image at the given `mxc://` URI, fetching it first if needed.
    pub fn set_mxc_uri(&self, mxc_uri: OwnedMxcUri) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.mxc_uri = Some(mxc_uri);
        inner.fetch_state = FetchState::NotFetched;
    }

    /// See [`InlineImage::load_image()`].
    pub fn load_image(&self, cx: &mut Cx) -> bool {
        self.borrow_mut().is_some_and(|mut inner| inner.load_image(cx))
    }
}

/// Hides every image in the given message's HTML, such that we only show its name instead of fetching it.
///
/// That name is a link to the image, except in a short preview.
pub fn hide_inline_images(html: &str) -> String {
    let mut pieces = html.split_inclusive('<');
    let mut new_html = pieces.next().unwrap_or_default().to_owned();
    for piece in pieces {
        if let Some((tag_name, rest)) = piece.split_at_checked("img".len())
            && tag_name.eq_ignore_ascii_case("img")
            && rest.starts_with(|c: char| c.is_ascii_whitespace() || matches!(c, '/' | '>'))
        {
            new_html.push_str("img hidden");
            new_html.push_str(rest);
        } else {
            new_html.push_str(piece);
        }
    }
    new_html
}

/// Clears every inline image we've fetched, e.g., upon logout.
pub fn clear_inline_image_cache(_cx: &mut Cx) {
    INLINE_IMAGE_CACHE.with_borrow_mut(|cache| cache.clear());
}

/// Removes all `Requested` and `Failed` entries from the inline image cache,
/// allowing them to be re-fetched, e.g., after we're back online.
pub fn clear_all_pending_and_failed_requests() {
    INLINE_IMAGE_CACHE.with_borrow_mut(|cache| cache.clear_all_pending_and_failed_requests());
}
