//! A `FailedImage` says why an image can't be shown, and lets the user download or share it instead.
//!
//! It fills the space that the image would've taken up, so that nothing moves when an image fails.
//! If the image came with a blurred preview, that stays in the background, but darkened.

use makepad_widgets::*;

use crate::{room::room_action_bar::RoomActionTooltip, utils};

/// The space between our icon, texts, and buttons.
/// If they're beneath each other, that's also the least space above and below them.
const SPACING: f64 = 12.0;
/// The space between two buttons, and the least space to the left and right of everything.
/// If only the texts and buttons fit beside each other, this is also the space between those.
const SIDE_SPACING: f64 = 8.0;
const ICON_SIZE: f64 = 28.0;
const BUTTON_SIZE: f64 = 36.0;
/// The size of our buttons if they're beside the texts.
const SMALL_BUTTON_SIZE: f64 = 30.0;
const MAX_TEXT_WIDTH: f64 = 280.0;
/// The space between the reason and the line beneath it.
const TEXT_SPACING: f64 = 8.0;
/// The height of the line beneath the reason, with the image's name or the status of its download.
const NAME_LINE_HEIGHT: f64 = 16.0;
/// How much the reason may shrink to fit on one line beside our buttons.
/// Every reason fits that way on a 320-point-wide screen.
const MIN_FONT_SCALE: f64 = 0.65;
/// If the texts have less room than this beside our buttons, which is about ten letters per line, they go above them.
const MIN_TEXT_WIDTH: f64 = 60.0;
/// The space between the texts and the buttons in that case, and above and below them.
const SMALL_SPACING: f64 = 4.0;

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    let FailedImageButton = RobrixIconButton {
        // A long press shows its tooltip.
        enable_long_press: true
        width: Fit, height: Fill
        aspect: 1.0
        margin: 0
        padding: 0
        spacing: 0
        align: Align{x: 0.5, y: 0.5}
        icon_walk: Walk{width: 18, height: 18}
        draw_icon.color: (COLOR_TEXT_BODY)
        draw_bg +: {
            color: (COLOR_POLL_OPTION_BG)
            color_hover: (COLOR_POLL_OPTION_BG_HOVER)
            color_down: (COLOR_BG_ACCENT_TINT_DOWN)
            color_disabled: (COLOR_POLL_OPTION_BG)
            border_size: 1.0
            border_color: (COLOR_POLL_OPTION_BORDER)
            border_color_hover: (COLOR_POLL_OPTION_BORDER_HOVER)
            border_color_down: (COLOR_POLL_OPTION_BORDER_HOVER)
            border_color_disabled: (COLOR_BG_DISABLED)
        }
    }

    let FailedImageCancelButton = FailedImageButton {
        visible: false
        icon_walk: Walk{width: 14, height: 14}
        draw_icon +: { svg: (ICON_CLOSE), color: (COLOR_FG_DANGER_RED) }
        draw_bg +: {
            color: (COLOR_BG_DANGER_RED)
            color_hover: (COLOR_BG_DANGER_RED_HOVER)
            color_down: (COLOR_BG_DANGER_RED_DOWN)
            border_color: (COLOR_FG_DANGER_RED)
            border_color_hover: (COLOR_FG_DANGER_RED)
            border_color_down: (COLOR_FG_DANGER_RED)
        }
    }

    // An image that can have rounded corners (see `TextOrImage::draw_with_rounded_corners()`),
    // and a translucent color on top of it.
    mod.widgets.RoundableImage = Image {
        draw_bg +: {
            corner_radius: instance(0.0)
            overlay_color: uniform(#0000)
            pixel: fn() {
                let image_color = mix(self.get_color(), #3, self.async_load)
                let color = mix(image_color.xyz, self.overlay_color.xyz, self.overlay_color.w)
                let result = Pal.premul(vec4(color, image_color.w * self.opacity))
                if self.corner_radius <= 0.0 {
                    return result
                }
                let from_corner = abs(self.pos - vec2(0.5, 0.5)) * self.rect_size - self.rect_size * 0.5 + vec2(self.corner_radius, self.corner_radius)
                let outside = length(max(from_corner, vec2(0.0, 0.0))) - self.corner_radius
                return result * clamp(0.5 - outside * self.draw_pass.dpi_factor, 0.0, 1.0)
            }
        }
    }

    let NameLineLabel = Label {
        width: Fit{max: "100%"}, height: Fit
        padding: 0
        max_lines: 1
        text_overflow: Ellipsis
        draw_text +: { text_style: theme.font_regular { font_size: 9.5 } }
    }

    mod.widgets.FailedImage = #(FailedImage::register_widget(vm)) {
        width: Fill, height: Fill
        flow: Overlay

        // `set_content()` sets these colors of our texts and icons.
        text_color: (MESSAGE_TEXT_COLOR)
        muted_color: (COLOR_TEXT_MUTED)
        spinner_color: (COLOR_ACTIVE_PRIMARY)
        green_color: (COLOR_FG_ACCEPT_GREEN)
        red_color: (COLOR_FG_DANGER_RED)
        text_color_on_preview: (COLOR_IMAGE_PREVIEW_FG)
        muted_color_on_preview: (COLOR_IMAGE_PREVIEW_FG_MUTED)
        green_color_on_preview: (COLOR_IMAGE_PREVIEW_FG_GREEN)
        red_color_on_preview: (COLOR_IMAGE_PREVIEW_FG_RED)

        // The image's blurred preview, darkened enough to read our texts on top of it.
        preview := mod.widgets.RoundableImage {
            visible: false
            width: Fill, height: Fill
            fit: ImageFit.Stretch
            draw_bg.overlay_color: (COLOR_IMAGE_PREVIEW_OVERLAY_BG)
        }

        // `fit_to_size()` puts these beside each other if there isn't enough room beneath each other.
        contents := View {
            width: Fill, height: Fill
            flow: Down
            spacing: #(SPACING)
            padding: Inset{left: #(SIDE_SPACING), right: #(SIDE_SPACING)}
            align: Align{x: 0.5, y: 0.5}

            reason_icon := View {
                width: Fit, height: Fit
                icon := Icon {
                    width: Fit, height: Fit
                    draw_icon.svg: (ICON_BROKEN_IMAGE)
                    icon_walk: Walk{width: #(ICON_SIZE), height: #(ICON_SIZE)}
                }
            }

            texts := View {
                width: #(MAX_TEXT_WIDTH), height: Fit
                flow: Down
                spacing: #(TEXT_SPACING)

                reason_label := Label {
                    width: Fill, height: Fit
                    padding: 0
                    flow: Flow.Right{wrap: true}
                    text_overflow: Ellipsis
                    draw_text +: { text_style: theme.font_regular { font_size: 11 } }
                }

                // The status of a download takes the place of the image's name, so that it doesn't move anything.
                name_line := View {
                    width: Fill, height: #(NAME_LINE_HEIGHT)
                    flow: Right
                    spacing: 5
                    align: Align{y: 0.5}

                    name_label := NameLineLabel {}
                    in_progress_icon := LoadingSpinner {
                        visible: false
                        width: 14, height: 14
                    }
                    in_progress_label := NameLineLabel {
                        visible: false
                        text: "Downloading…"
                    }
                    downloaded_icon := View {
                        visible: false
                        width: Fit, height: Fit
                        icon := Icon {
                            draw_icon.svg: (ICON_CHECKMARK)
                            icon_walk: Walk{width: 14, height: 14}
                        }
                    }
                    downloaded_label := NameLineLabel {
                        visible: false
                        text: "Downloaded"
                    }
                    failed_icon := View {
                        visible: false
                        width: Fit, height: Fit
                        icon := Icon {
                            draw_icon.svg: (ICON_WARNING)
                            icon_walk: Walk{width: 14, height: 14}
                        }
                    }
                    failed_label := NameLineLabel {
                        visible: false
                        text: "Download failed"
                    }
                }
            }

            // Like in the section beneath a message with a file, the first three take turns in one place,
            // and the other two take turns in another. The message shows the right ones and handles clicks on them.
            buttons := View {
                width: Fit, height: #(BUTTON_SIZE)
                flow: Right
                spacing: #(SIDE_SPACING)

                download_button := FailedImageButton { draw_icon.svg: (ICON_DOWNLOAD) }
                cancel_download_button := FailedImageCancelButton {}
                open_button := FailedImageButton { visible: false, draw_icon.svg: (ICON_EXTERNAL_LINK) }
                share_button := FailedImageButton { draw_icon.svg: (ICON_SHARE) }
                cancel_share_button := FailedImageCancelButton {}
            }
        }
    }
}

/// Each button's ID and tooltip.
const BUTTONS: [(LiveId, &str); 5] = [
    (id!(download_button), "Download"),
    (id!(cancel_download_button), "Cancel"),
    (id!(open_button), "Open"),
    (id!(share_button), "Share"),
    (id!(cancel_share_button), "Cancel"),
];

/// Says why an image can't be shown, in that image's space. See [`TextOrImage::show_failed_image()`].
///
/// [`TextOrImage::show_failed_image()`]: super::text_or_image::TextOrImage::show_failed_image
#[derive(Script, ScriptHook, Widget)]
pub struct FailedImage {
    #[source] source: ScriptObjectRef,
    #[deref] view: View,
    #[live] text_color: Vec4f,
    #[live] muted_color: Vec4f,
    #[live] spinner_color: Vec4f,
    #[live] green_color: Vec4f,
    #[live] red_color: Vec4f,
    #[live] text_color_on_preview: Vec4f,
    #[live] muted_color_on_preview: Vec4f,
    #[live] green_color_on_preview: Vec4f,
    #[live] red_color_on_preview: Vec4f,
    /// Shows the tooltip of whichever button the mouse is over.
    #[rust] tooltip: RoomActionTooltip,
}

impl Widget for FailedImage {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        if !self.view.visible() {
            return;
        }
        // This must come before our buttons handle the event, else they'd claim the hover first.
        let buttons = self.view.child(id!(contents)).child(id!(buttons));
        let buttons_with_tooltips = BUTTONS.iter()
            // A long press on the download button does something else, see `SaveTo::from_clicked()`.
            .filter(|(id, _)| *id != id!(download_button) || !matches!(event, Event::Actions(_)))
            .map(|(id, tooltip)| (buttons.child(*id), *tooltip));
        self.tooltip.handle_event(cx, event, buttons_with_tooltips, TooltipPosition::Bottom);
        self.view.handle_event(cx, event, scope);
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        let size = cx.peek_walk_turtle(walk).size;
        self.fit_to_size(cx, size);
        self.view.draw_walk(cx, scope, walk)
    }
}

impl FailedImage {
    /// Puts our icon, texts, and buttons beneath each other if they fit into the given `size` that way.
    ///
    /// If not, the icon goes first. If even that isn't enough, they're all beside each other instead,
    /// with smaller buttons, and the reason shrinks if it doesn't fit on one line.
    /// A space that's too narrow for that, e.g., with a large UI zoom, has the smaller buttons beneath the texts.
    fn fit_to_size(&mut self, cx: &mut Cx2d, size: Vec2d) {
        let contents = self.view.child(id!(contents));
        let texts = contents.child(id!(texts));
        let name_line = texts.child(id!(name_line));
        let (reason_label, name_label) = (texts.child(id!(reason_label)).as_label(), name_line.child(id!(name_label)).as_label());
        let (Some(mut reason_label), Some(name_label)) = (reason_label.borrow_mut(), name_label.borrow()) else { return };
        let reason = reason_label.text();
        reason_label.draw_text.font_scale = 1.0;
        reason_label.draw_text.max_lines = 0;

        let width = (size.x - 2.0 * SIDE_SPACING).max(0.0);
        let mut text_width = width.min(MAX_TEXT_WIDTH);
        let reason_height = reason_label.draw_text
            .layout(cx, 0.0, 0.0, Some(text_width as f32), true, Align::default(), &reason)
            .size_in_lpxs.height as f64;
        let height_without_icon = reason_height + TEXT_SPACING + NAME_LINE_HEIGHT + SPACING + BUTTON_SIZE;
        let height = size.y - 2.0 * SPACING;
        let room_beside_buttons = width - 2.0 * SMALL_BUTTON_SIZE - SIDE_SPACING;
        let has_room_for_all = height_without_icon <= height;
        let is_stacked = has_room_for_all || room_beside_buttons - SIDE_SPACING < MIN_TEXT_WIDTH;

        let mut is_name_shown = true;
        let (has_room_for_icon, text_spacing, spacing, button_size) = if has_room_for_all {
            reason_label.max_lines = 0;
            (ICON_SIZE + SPACING + height_without_icon <= height, TEXT_SPACING, SPACING, BUTTON_SIZE)
        } else if is_stacked {
            let reason_width = utils::unwrapped_text_width(cx, &reason_label.draw_text, &reason) + 1.0;
            let font_scale = (width / reason_width).clamp(MIN_FONT_SCALE, 1.0);
            reason_label.draw_text.font_scale = font_scale as f32;
            let line_height = utils::text_line_height(cx, &reason_label.draw_text);
            let num_lines = reason_label.draw_text
                .layout(cx, 0.0, 0.0, Some((width / font_scale) as f32), true, Align::default(), &reason)
                .rows.len();
            let room_for_texts = size.y - SMALL_BUTTON_SIZE - 3.0 * SMALL_SPACING;
            reason_label.max_lines = ((room_for_texts / line_height) as usize).max(1);
            is_name_shown = num_lines as f64 * line_height + NAME_LINE_HEIGHT <= room_for_texts;
            (false, 0.0, SMALL_SPACING, SMALL_BUTTON_SIZE)
        } else {
            // The extra point keeps rounding from cutting off a text.
            let reason_width = utils::unwrapped_text_width(cx, &reason_label.draw_text, &reason) + 1.0;
            let name_width = utils::unwrapped_text_width(cx, &name_label.draw_text, &name_label.text()) + 1.0;
            let room_beside_icon = room_beside_buttons - ICON_SIZE - 2.0 * SPACING;
            let has_room_for_icon = reason_width <= room_beside_icon;
            let room_for_texts = if has_room_for_icon { room_beside_icon } else { room_beside_buttons - SIDE_SPACING };
            text_width = reason_width.max(name_width).min(room_for_texts).min(MAX_TEXT_WIDTH);
            reason_label.draw_text.font_scale = (room_for_texts / reason_width).clamp(MIN_FONT_SCALE, 1.0) as f32;
            let line_height = utils::text_line_height(cx, &reason_label.draw_text);
            reason_label.max_lines = (((size.y - NAME_LINE_HEIGHT - 2.0 * TEXT_SPACING) / line_height) as usize).max(1);
            // In a very short space, this is as much as the space above and below the texts.
            let text_spacing = ((size.y - line_height - NAME_LINE_HEIGHT) / 3.0).clamp(0.0, TEXT_SPACING);
            let spacing = if has_room_for_icon { SPACING } else { SIDE_SPACING };
            (has_room_for_icon, text_spacing, spacing, SMALL_BUTTON_SIZE)
        };

        let text_align = if is_stacked { 0.5 } else { 0.0 };
        reason_label.align.x = text_align;
        drop((reason_label, name_label));
        name_line.set_visible(cx, is_name_shown);
        if let Some(mut name_line) = name_line.as_view().borrow_mut() {
            name_line.layout.align.x = text_align;
        }
        if let Some(mut texts) = texts.as_view().borrow_mut() {
            texts.walk.width = Size::Fixed(text_width);
            texts.layout.spacing = text_spacing;
        }
        if let Some(mut buttons) = contents.child(id!(buttons)).as_view().borrow_mut() {
            buttons.walk.height = Size::Fixed(button_size);
        }
        contents.child(id!(reason_icon)).set_visible(cx, has_room_for_icon);
        if let Some(mut contents) = contents.as_view().borrow_mut() {
            contents.layout.flow = if is_stacked { Flow::Down } else { Flow::right() };
            contents.layout.spacing = spacing;
        }
    }
}

impl FailedImageRef {
    /// Sets why the image can't be shown, its name, and its blurred preview if it has one.
    pub fn set_content(&self, cx: &mut Cx, reason: &str, name: &str, preview: Option<Texture>) {
        let Some(inner) = self.borrow() else { return };
        inner.view.label(cx, ids!(reason_label)).set_text(cx, reason);
        inner.view.label(cx, ids!(name_label)).set_text(cx, name);

        // A darkened preview takes light colors, whatever the theme is.
        let choose = |color, color_on_preview| if preview.is_some() { color_on_preview } else { color };
        let text_color = choose(inner.text_color, inner.text_color_on_preview);
        let muted_color = choose(inner.muted_color, inner.muted_color_on_preview);
        let spinner_color = choose(inner.spinner_color, inner.muted_color_on_preview);
        let green_color = choose(inner.green_color, inner.green_color_on_preview);
        let red_color = choose(inner.red_color, inner.red_color_on_preview);
        for (label, color) in [
            (ids!(reason_label), text_color),
            (ids!(name_label), muted_color),
            (ids!(in_progress_label), muted_color),
            (ids!(downloaded_label), green_color),
            (ids!(failed_label), red_color),
        ] {
            inner.view.label(cx, label).set_text_color(cx, color);
        }
        for (icon_path, color) in [
            (ids!(reason_icon.icon), muted_color),
            (ids!(downloaded_icon.icon), green_color),
            (ids!(failed_icon.icon), red_color),
        ] {
            let mut icon = inner.view.icon(cx, icon_path);
            script_apply_eval!(cx, icon, { draw_icon +: { color: #(color) } });
        }
        if let Some(mut spinner) = inner.view.view(cx, ids!(in_progress_icon)).borrow_mut() {
            spinner.draw_bg.set_uniform(cx, id!(color), &[spinner_color.x, spinner_color.y, spinner_color.z, spinner_color.w]);
        }

        let preview_image = inner.view.image(cx, ids!(preview));
        preview_image.set_visible(cx, preview.is_some());
        preview_image.set_texture(cx, preview);
    }
}
