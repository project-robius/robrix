//! A modal dialog for previewing and confirming file uploads.
//!
//! Also includes various helper functions to uploading/previewing attachments.

use makepad_code_editor::code_view::CodeViewWidgetExt;
use makepad_widgets::*;
use makepad_widgets::image_cache::{ImageBuffer, decode_image_from_data};
use robius_media_metadata::MediaFile;
use ruma::OwnedEventId;
use std::{io::Read, sync::{Arc, Mutex, atomic::{AtomicU64, Ordering}}, time::Duration};
use crate::{
    settings::account_settings::AccountSettingsAction,
    shared::popup_list::{PopupKind, enqueue_popup_notification},
    sliding_sync::{MatrixRequest, TimelineKind, submit_async_request},
    utils::{file_type_label, format_decimal_file_size, format_media_length, is_window_tiny, stringify_file_picker_error, stringify_io_error},
};

const TEXT_PREVIEW_MAX_BYTES: u64 = 128 * 1024;

/// The size in pixels that a video's preview picture fits in.
///
/// The modal is up to 1000 points wide, so this looks sharp on a screen with two pixels per point.
const VIDEO_PREVIEW_MAX_SIZE: (u32, u32) = (2000, 2000);

/// How many seconds a preview may take before we offer to skip it.
///
/// Most previews are ready well before that, so the button doesn't flash by.
const SKIP_PREVIEW_DELAY: f64 = 2.0;

/// The preview's frame must be this tall for the skip button to fit below the spinner. If it's shorter,
/// e.g., on a phone in landscape, they're side by side.
const MIN_HEIGHT_FOR_STACKED_SKIP_BUTTON: f64 = 110.0;

/// The preview's frame is at least this tall in a tiny window, where the whole modal scrolls.
/// It fits the spinner, its text, and the skip button below each other.
const MIN_HEIGHT_IN_TINY_WINDOW: f64 = 160.0;

/// The preview's frame must be this tall for an icon to fit above "No preview available".
const MIN_HEIGHT_FOR_NO_PREVIEW_ICON: f64 = 170.0;

/// File size above which the upload confirmation modal shows a warning.
pub const LARGE_ATTACHMENT_WARNING_THRESHOLD_BYTES: u64 = 10 * 1000 * 1000;

/// Unique identifier for a single file-upload attempt.
pub type FileUploadAttemptId = u64;

fn next_file_upload_attempt_id() -> FileUploadAttemptId {
    static NEXT_FILE_UPLOAD_ATTEMPT_ID: AtomicU64 = AtomicU64::new(1);
    NEXT_FILE_UPLOAD_ATTEMPT_ID.fetch_add(1, Ordering::Relaxed)
}

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    mod.widgets.PreviewTruncatedLabel = Label {
        visible: false,
        width: Fill, height: Fit,
        padding: 0
        flow: Flow.Right { wrap: true }
        margin: Inset{top: 8, right: 10}
        draw_text +: {
            text_style: REGULAR_TEXT { font_size: 10 },
            color: (SMALL_STATE_TEXT_COLOR)
            shrink_to_fit: true
        }
        text: "Preview truncated to 128 KB."
    }

    mod.widgets.FileUploadModal = set_type_default() do #(FileUploadModal::register_widget(vm)) {
        ..mod.widgets.LargeModal

        // The minimum still fits everything but the file's preview.
        height: Fill { min: 225 }
        spacing: 12

        header := View {
            width: Fill, height: Fit,
            flow: Right,
            align: Align{y: 0.5},
            spacing: 10,

            title := Label {
                width: Fill, height: Fit,
                draw_text +: {
                    text_style: TITLE_TEXT { font_size: 16 },
                    color: (COLOR_TEXT_TITLE)
                    shrink_to_fit: true
                }
                text: "Upload File"
            }

            close_button := mod.widgets.LargeModalCloseButton {}
        }

        caption_view := View {
            width: Fill, height: Fit,
            flow: Down

            caption_input := RobrixTextInput {
                width: Fill,
                height: Fit { max: FitBound.Rel{base: Base.Full, factor: 0.5} },
                is_multiline: true,
                submit_on_enter: true,
                empty_text: "Enter caption..."
                padding: 10,
                draw_text +: {
                    text_style: REGULAR_TEXT { font_size: 11 },
                    color: (COLOR_TEXT),
                }
            }
        }

        file_info_label := Label {
            width: Fill, height: Fit,
            padding: 0
            margin: Inset { left: 5 }
            flow: Flow.Right { wrap: true }
            draw_text +: {
                text_style: REGULAR_TEXT { font_size: 11 },
                color: (SMALL_STATE_TEXT_COLOR)
            }
            text: ""
        }

        large_attachment_warning_label := Label {
            visible: false,
            width: Fill, height: Fit,
            padding: 0
            margin: Inset { left: 5 }
            flow: Flow.Right { wrap: true }
            draw_text +: {
                text_style: REGULAR_TEXT { font_size: 11 },
                color: (COLOR_TEXT_WARNING_NOT_FOUND)
                shrink_to_fit: true
            }
            text: "This file is large (over 10 MB). Are you sure you want to upload it to the homeserver?"
        }

        empty_attachment_warning_label := Label {
            visible: false,
            width: Fill, height: Fit,
            padding: 0
            margin: Inset { left: 5 }
            flow: Flow.Right { wrap: true }
            draw_text +: {
                text_style: REGULAR_TEXT { font_size: 11 },
                color: (COLOR_TEXT_WARNING_NOT_FOUND)
                shrink_to_fit: true
            }
            text: "This file is empty (0 bytes). Are you sure you want to upload it?"
        }

        // The view showing the preview of the file being uploaded, switching between
        // multiple options: loading page, image, code, plain text, or no preview.
        preview_block := View {
            width: Fill, height: Fill,
            flow: Overlay

            preview_flip := PageFlip {
                width: Fill, height: Fill,
                padding: Inset{top: 10, left: 10, bottom: 10}
                active_page: @loading_page

                // Spinner shown while the preview is being generated.
                loading_page := View {
                    width: Fill, height: Fill,
                    padding: Inset{right: 10},
                    flow: Down,
                    align: Align{x: 0.5, y: 0.5},
                    spacing: 12

                    View {
                        width: Fill, height: Fit,
                        flow: Right,
                        // "Generating" doesn't fit beside the spinner in a narrower one.
                        stack_below_width: 115
                        align: Align{x: 0.5, y: 0.5},
                        spacing: 12

                        LoadingSpinner {
                            width: 28, height: 28,
                            draw_bg +: { color: (SMALL_STATE_TEXT_COLOR) }
                        }
                        Label {
                            width: Fit{max: FitBound.Rel{base: Base.Line, factor: 1.0}}, height: Fit,
                            text_overflow: Ellipsis,
                            draw_text +: {
                                text_style: REGULAR_TEXT { font_size: 13 },
                                color: (SMALL_STATE_TEXT_COLOR)
                                shrink_to_fit: true
                            }
                            text: "Generating preview..."
                        }
                    }

                    // This keeps the button's space free until it shows up, so that the spinner doesn't move.
                    View {
                        width: "min(110px, 100%)", height: 40,
                        align: Align{x: 0.5, y: 0.5}

                        skip_preview_button := RobrixNeutralIconButton {
                            visible: false,
                            margin: 0
                            padding: 11
                            text: "Skip preview"
                        }
                    }
                }

                // Image preview, shown for displayable image files and for a picture of a video.
                image_page := View {
                    width: Fill, height: Fill,
                    margin: Inset{right: 10},
                    flow: Down,
                    align: Align{x: 0.5, y: 0.5},

                    // This is as big as the image, so that the badge ends up in the image's corner.
                    View {
                        width: Fit, height: Fit,
                        flow: Overlay,
                        align: Align{x: 1.0, y: 1.0},

                        image_preview := Image {
                            width: Fit { max: FitBound.Rel{base: Base.Full, factor: 1.0} },
                            height: Fit { max: FitBound.Rel{base: Base.Full, factor: 0.99} },
                            fit: ImageFit.Smallest,
                        }

                        // How long the video plays.
                        video_length_badge := RoundedView {
                            visible: false,
                            width: Fit, height: Fit,
                            margin: 6,
                            padding: Inset{top: 3, bottom: 3, left: 5, right: 5},
                            show_bg: true,
                            draw_bg +: {
                                color: (COLOR_IMAGE_PREVIEW_OVERLAY_BG)
                                border_radius: 3.0
                            }

                            video_length_label := Label {
                                width: Fit, height: Fit,
                                padding: 0
                                draw_text +: {
                                    text_style: REGULAR_TEXT { font_size: 11 },
                                    color: (COLOR_IMAGE_PREVIEW_FG)
                                }
                            }
                        }
                    }
                }

                // Code preview, shown with syntax highlighting.
                code_text_page := View {
                    width: Fill, height: Fill,
                    flow: Down

                    code_preview := mod.widgets.LightCodeView {
                        editor +: {
                            width: Fill, height: Fill,
                            pad_right: 10,
                            draw_text +: { text_style +: { font_size: 11 } }
                        }
                        text: ""
                    }
                    code_truncated_label := mod.widgets.PreviewTruncatedLabel {}
                }

                // Plaintext preview, shown without syntax highlighting.
                plain_text_page := View {
                    width: Fill, height: Fill,
                    flow: Down

                    plain_preview := mod.widgets.PlainCodeView {
                        editor +: {
                            width: Fill, height: Fill,
                            pad_right: 10,
                            draw_text +: { text_style +: { font_size: 11 } }
                        }
                        text: ""
                    }
                    plain_truncated_label := mod.widgets.PreviewTruncatedLabel {}
                }

                // Note: add other types of previews here when they're supported.

                // Fallback shown when no preview can be generated.
                no_preview_page := View {
                    width: Fill, height: Fill,
                    padding: Inset{right: 10},
                    flow: Down,
                    align: Align{x: 0.5, y: 0.5},
                    spacing: 12

                    no_preview_icon_badge := RoundedView {
                        width: 110, height: 110, align: Align{x: 0.5, y: 0.5}, show_bg: true,
                        draw_bg +: {
                            color_disc: uniform((COLOR_NO_PREVIEW_ICON_DISC))
                            color_page: uniform((COLOR_NO_PREVIEW_ICON_PAGE))
                            color_accent: uniform((COLOR_NO_PREVIEW_ICON_ACCENT))
                            pixel: fn() {
                                let sdf = Sdf2d.viewport(self.pos * self.rect_size)
                                let cx = self.rect_size.x * 0.5
                                let cy = self.rect_size.y * 0.5
                                let disc = 46.0
                                sdf.circle(cx, cy, disc)
                                sdf.fill(self.color_disc)
                                let pw = 38.0
                                let ph = 48.0
                                let px = cx - pw * 0.5
                                let py = cy - ph * 0.5
                                let fold = 13.0
                                // Full rounded page; the fold is a triangle over the top-right corner.
                                sdf.box(px, py, pw, ph, 4.0)
                                sdf.fill(self.color_page)
                                sdf.move_to(px + pw - fold, py)
                                sdf.line_to(px + pw, py + fold)
                                sdf.line_to(px + pw - fold, py + fold)
                                sdf.close_path()
                                sdf.fill(self.color_accent)
                                let lx = px + 7.0
                                let lw = pw - 14.0
                                sdf.box(lx, py + fold + 7.0, lw * 0.6, 3.0, 1.5)
                                sdf.fill(self.color_accent)
                                sdf.box(lx, py + fold + 16.0, lw, 3.0, 1.5)
                                sdf.fill(self.color_accent)
                                sdf.box(lx, py + fold + 25.0, lw, 3.0, 1.5)
                                sdf.fill(self.color_accent)
                                return sdf.result
                            }
                        }
                    }

                    Label {
                        width: Fill, height: Fit,
                        padding: Inset{top: theme.space_1, bottom: theme.space_1}
                        align: Align {x: 0.5}
                        flow: Flow.Right { wrap: true }
                        draw_text +: {
                            text_style: TITLE_TEXT { font_size: 15 },
                            color: (SMALL_STATE_TEXT_COLOR)
                            shrink_to_fit: true
                        }
                        text: "No preview available"
                    }
                }
            }

            border_frame := RoundedView {
                width: Fill, height: Fill,
                show_bg: true,
                draw_bg +: {
                    color: (COLOR_TRANSPARENT)
                    border_radius: 6.0
                    border_size: 1.0,
                    border_color: (COLOR_SECONDARY_DARKER)
                }
            }
        }

        buttons := View {
            width: Fill, height: Fit,
            flow: Flow.Right{wrap: true, row_align: RowAlign.Center},
            align: Align{x: 1.0, y: 0.5},
            spacing: 10,
            wrap_spacing: 10,

            cancel_button := RobrixNeutralIconButton {
                padding: 13
                text: "Cancel"
            }

            upload_button := RobrixPositiveIconButton {
                padding: 13
                draw_icon +: { svg: (ICON_UPLOAD) }
                icon_walk: Walk{width: 16, height: Fit, margin: Inset{right: 4}}
                text: "Upload"
            }
        }
    }
}

/// Metadata describing a file to be uploaded.
#[derive(Clone, Debug)]
pub struct FileUploadMetadata {
    /// The local source file. For Android content selections this is a temp
    /// copy, auto-deleted once this metadata and all its clones drop.
    pub source: robius_file_picker::LocalFile,
    /// The optional user-editable caption to send with the attachment.
    pub caption: Option<String>,
    /// The MIME type of the file.
    pub mime_type: String,
    /// A preview of the file's content, generated when the file was selected.
    pub preview: FilePreview,
    /// The file size in bytes.
    pub size: u64,
}

/// A preview of a pending upload's content.
#[derive(Clone, Debug, Default)]
pub enum FilePreview {
    /// No preview could be generated for this file.
    #[default]
    None,
    /// The preview is still being built on a background thread.
    Loading,
    /// A fully decoded image, uploaded to a GPU texture by the UI thread when shown.
    Image(ImageBuffer),
    /// A picture of a video, and how long the video plays, if that's known.
    Video {
        picture: ImageBuffer,
        length: Option<Duration>,
    },
    /// A bounded UTF-8 text excerpt for text-like files.
    Text(TextPreview),
}

/// A simple file preview wrapper for cheap cloning within makepad actions.
#[derive(Clone, Debug)]
pub struct PreviewPayload(Arc<Mutex<Option<FilePreview>>>);

impl PreviewPayload {
    pub fn new(preview: FilePreview) -> Self {
        Self(Arc::new(Mutex::new(Some(preview))))
    }

    pub fn take(&self) -> Option<FilePreview> {
        self.0.lock().ok().and_then(|mut guard| guard.take())
    }
}

#[derive(Clone, Debug)]
pub struct TextPreview {
    pub content: String,
    pub truncated: bool,
    pub is_code: bool,
}

impl FileUploadMetadata {
    /// The local filesystem path of the file to upload.
    pub fn path(&self) -> &std::path::Path {
        self.source.path()
    }

    /// Returns the file name portion of the local path, or a fallback for invalid paths.
    pub fn file_name(&self) -> String {
        self.path()
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("Unknown file")
            .to_string()
    }
}

/// Metadata for a pending attachment upload.
#[derive(Clone, Debug)]
pub struct AttachmentUpload {
    /// The timeline that was active when the file picker was opened.
    pub timeline_kind: TimelineKind,
    /// The selected file and preview data.
    pub file_data: FileUploadMetadata,
    /// The event being replied to, if any.
    pub in_reply_to: Option<OwnedEventId>,
    /// Whether TSP signing was enabled when the file picker was opened.
    #[cfg(feature = "tsp")]
    pub sign_with_tsp: bool,
}

/// A file that has been picked, but is waiting for the user to confirm the upload.
#[derive(Clone, Debug)]
pub enum PendingUpload {
    /// Send the file as an attachment to a room's timeline.
    Attachment(AttachmentUpload),
    /// Upload the image and set it as our own account's avatar.
    Avatar(FileUploadMetadata),
}

impl PendingUpload {
    fn file_data(&self) -> &FileUploadMetadata {
        match self {
            Self::Attachment(upload) => &upload.file_data,
            Self::Avatar(file_data) => file_data,
        }
    }
}

/// Actions handled by the file upload modal.
#[derive(Clone, Debug, Default)]
#[allow(clippy::large_enum_variant)]
pub enum FileUploadModalAction {
    #[default]
    None,
    /// Show the file upload modal (in its initial loading state).
    Show {
        upload: PendingUpload,
        preview_id: FileUploadAttemptId,
    },
    /// The preview has been generated in the background and is ready to be shown.
    PreviewReady {
        preview_id: FileUploadAttemptId,
        preview: PreviewPayload,
    },
    Hide,
}

/// A modal for previewing and confirming file uploads.
#[derive(Script, Widget)]
pub struct FileUploadModal {
    #[source] source: ScriptObjectRef,
    #[deref] view: View,

    #[rust] upload: Option<PendingUpload>,

    /// The ID of the preview that is being generated by a bg thread.
    #[rust] preview_id: Option<FileUploadAttemptId>,

    /// Whether the shown preview is a text excerpt, which the file info line mentions.
    #[rust] is_text_preview: bool,
    /// The preview page being shown, so a reapply can restore it.
    #[rust] preview_page: LiveId,
    /// Whether the preview was truncated, also so a reapply can restore it.
    #[rust] preview_truncated: bool,
    /// How long the shown video plays, also so a reapply can restore it.
    #[rust] video_length: Option<Duration>,
    /// Fires once the preview has taken so long that we offer to skip it.
    #[rust] skip_preview_timer: Timer,
    /// Whether we offer to skip the preview, also so a reapply can restore it.
    #[rust] can_skip_preview: bool,
    /// The height that the preview's frame was last drawn at.
    #[rust] preview_height: Option<f64>,
}

impl ScriptHook for FileUploadModal {
    fn on_after_apply(&mut self, vm: &mut ScriptVm, apply: &Apply, _scope: &mut Scope, _value: ScriptValue) {
        // A reapply (e.g., rotation on mobile) resets the splash DSL defaults,
        // so re-populate whatever upload preview content we were showing.
        if apply.is_script_reapply() {
            self.populate(vm.cx_mut());
        }
    }
}

impl Widget for FileUploadModal {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        if self.skip_preview_timer.is_event(event).is_some() {
            self.set_can_skip_preview(cx, true);
        }

        if let Event::Actions(actions) = event {
            if self.button(cx, ids!(skip_preview_button)).clicked(actions) {
                // The preview might still get ready later, so ignore it then.
                self.preview_id = None;
                self.show_preview(cx, FilePreview::None);
                self.redraw(cx);
            }

            if self.button(cx, ids!(cancel_button)).clicked(actions)
                || self.button(cx, ids!(close_button)).clicked(actions)
            {
                self.reset(cx);
                Cx::post_action(FileUploadModalAction::Hide);
            } else if actions.iter().any(|a| matches!(a.downcast_ref(), Some(ModalAction::Dismissed))) {
                self.reset(cx);
            }

            // Handle upload button being clicked or Enter being pressed in the caption input.
            let caption_input = self.text_input(cx, ids!(caption_input));
            let returned = self.view(cx, ids!(caption_view)).visible()
                && caption_input.returned(actions).is_some();
            if self.button(cx, ids!(upload_button)).clicked(actions) || returned {
                let caption = match caption_input.text().trim() {
                    "" => None,
                    caption => Some(caption.to_string()),
                };
                if let Some(upload) = self.upload.take() {
                    // The preview is only needed by this modal, not the bg matrix task.
                    match upload {
                        PendingUpload::Attachment(mut attachment) => {
                            attachment.file_data.caption = caption;
                            attachment.file_data.preview = FilePreview::None;
                            submit_attachment_upload(attachment);
                        }
                        PendingUpload::Avatar(mut file_data) => {
                            file_data.preview = FilePreview::None;
                            submit_avatar_upload(cx, file_data);
                        }
                    }
                    self.reset(cx);
                    Cx::post_action(FileUploadModalAction::Hide);
                }
            }
        }

        self.view.handle_event(cx, event, scope);
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        let is_at_least = |height: f64| self.preview_height.is_none_or(|preview_height| preview_height >= height);
        let has_room_below_spinner = is_at_least(MIN_HEIGHT_FOR_STACKED_SKIP_BUTTON);
        let has_room_for_icon = is_at_least(MIN_HEIGHT_FOR_NO_PREVIEW_ICON);
        if let Some(mut loading_page) = self.view(cx, ids!(loading_page)).borrow_mut() {
            loading_page.layout.flow = if has_room_below_spinner { Flow::Down } else { Flow::right() };
        }
        self.view(cx, ids!(no_preview_icon_badge)).set_visible(cx, has_room_for_icon);
        if let Some(mut preview_block) = self.view(cx, ids!(preview_block)).borrow_mut()
            && let Size::Fill { min, .. } = &mut preview_block.walk.height
        {
            *min = is_window_tiny(cx).then(|| {
                // A text scrolls by itself, so leave enough room beside it to scroll the whole modal.
                let max = if self.is_text_preview { 0.5 * cx.display_context.screen_size.y } else { f64::INFINITY };
                MIN_HEIGHT_IN_TINY_WINDOW.min(max)
            });
        }

        let step = self.view.draw_walk(cx, scope, walk);

        // If the height is a new one, e.g., after a rotation, draw again to go by it.
        let preview_height = Some(self.view(cx, ids!(preview_block)).area().rect(cx).size.y);
        if self.preview_height != preview_height {
            self.preview_height = preview_height;
            self.redraw(cx);
        }
        step
    }
}

/// Submits a confirmed attachment upload request to the Matrix worker.
pub fn submit_attachment_upload(upload: AttachmentUpload) {
    #[cfg(feature = "tsp")]
    if upload.sign_with_tsp {
        enqueue_popup_notification(
            "TSP-signed attachment uploads are not supported yet. Disable TSP signing to upload files.",
            PopupKind::Error,
            None,
        );
        return;
    }

    let upload_id = next_file_upload_attempt_id();
    submit_async_request(MatrixRequest::SendAttachment {
        upload_id,
        upload,
    });
}

/// Submits a confirmed avatar upload request to the Matrix worker.
fn submit_avatar_upload(cx: &mut Cx, file_data: FileUploadMetadata) {
    submit_async_request(MatrixRequest::UploadAvatar { file_data });
    cx.action(AccountSettingsAction::AvatarUploadStarted);
    enqueue_popup_notification(
        "Uploading your new avatar...",
        PopupKind::Info,
        Some(5.0),
    );
}

/// Returns the modal's title for a file with the given [`file_type_label()`].
fn upload_title(type_label: &str) -> &'static str {
    let type_label = type_label.to_ascii_lowercase();
    [
        ("gif", "Upload GIF"),
        ("image", "Upload Image"),
        ("video", "Upload Video"),
        ("audio", "Upload Audio"),
        ("document", "Upload Document"),
        ("spreadsheet", "Upload Spreadsheet"),
        ("presentation", "Upload Presentation"),
        ("archive", "Upload Archive"),
    ]
    .into_iter()
    .find_map(|(kind, title)| type_label.contains(kind).then_some(title))
    .unwrap_or("Upload File")
}

impl FileUploadModal {
    /// Shows the modal content with the loading spinner at first.
    ///
    /// The real preview will be shown later once it has been generated
    /// and delivered from the background thread.
    fn set_upload(&mut self, cx: &mut Cx, upload: PendingUpload, preview_id: FileUploadAttemptId) {
        self.upload = Some(upload);
        self.preview_id = Some(preview_id);
        self.is_text_preview = false;
        self.show_preview(cx, FilePreview::Loading);
        self.populate(cx);
        // We write the caption once here to avoid overwriting a user's changed caption in `populate()`.
        let caption = self.upload.as_ref()
            .and_then(|u| u.file_data().caption.clone())
            .unwrap_or_default();
        self.text_input(cx, ids!(caption_input)).set_text(cx, &caption);

        self.button(cx, ids!(cancel_button)).reset_hover(cx);
        self.button(cx, ids!(upload_button)).reset_hover(cx);
        self.button(cx, ids!(close_button)).reset_hover(cx);
        self.redraw(cx);
    }

    /// Populates the modal content based on the pending upload: what it's for, the file's info, etc.
    fn populate(&mut self, cx: &mut Cx) {
        let Some(upload) = self.upload.as_ref() else { return };
        let is_avatar = matches!(upload, PendingUpload::Avatar(_));
        let size = upload.file_data().size;

        self.populate_file_info(cx);
        self.button(cx, ids!(upload_button)).set_text(cx, if is_avatar { "Set Avatar" } else { "Upload" });
        // Avatars don't have captions, so hide it.
        self.view(cx, ids!(caption_view)).set_visible(cx, !is_avatar);
        self.label(cx, ids!(large_attachment_warning_label))
            .set_visible(cx, size > LARGE_ATTACHMENT_WARNING_THRESHOLD_BYTES);
        self.label(cx, ids!(empty_attachment_warning_label))
            .set_visible(cx, size == 0);
        self.page_flip(cx, ids!(preview_flip)).set_active_page(cx, self.preview_page);
        let truncated = self.preview_truncated;
        self.label(cx, ids!(code_truncated_label))
            .set_visible(cx, truncated && self.preview_page == id!(code_text_page));
        self.label(cx, ids!(plain_truncated_label))
            .set_visible(cx, truncated && self.preview_page == id!(plain_text_page));
        self.populate_video_length(cx);
        self.set_can_skip_preview(cx, self.can_skip_preview);
    }

    /// Shows the file's info, like `"name • size • type"`, and a title that matches its type.
    fn populate_file_info(&mut self, cx: &mut Cx) {
        let Some(upload) = self.upload.as_ref() else { return };
        let file_data = upload.file_data();
        let type_label = file_type_label(&file_data.mime_type, self.is_text_preview);
        let title = match upload {
            PendingUpload::Attachment(_) => upload_title(type_label),
            PendingUpload::Avatar(_) => "Upload Avatar",
        };
        let info_text = format!("{}  •  {}  •  {type_label}",
            file_data.file_name(),
            format_decimal_file_size(file_data.size),
        );
        self.label(cx, ids!(title)).set_text(cx, title);
        self.label(cx, ids!(file_info_label)).set_text(cx, &info_text);
    }

    fn populate_video_length(&mut self, cx: &mut Cx) {
        self.view(cx, ids!(video_length_badge)).set_visible(cx, self.video_length.is_some());
        if let Some(length) = self.video_length {
            self.label(cx, ids!(video_length_label)).set_text(cx, &format_media_length(length));
        }
    }

    /// Shows or hides the button for skipping the preview.
    fn set_can_skip_preview(&mut self, cx: &mut Cx, can_skip_preview: bool) {
        self.can_skip_preview = can_skip_preview;
        let skip_preview_button = self.button(cx, ids!(skip_preview_button));
        skip_preview_button.set_visible(cx, can_skip_preview);
        skip_preview_button.reset_hover(cx);
    }

    /// Displays the generated filed preview.
    fn set_preview(&mut self, cx: &mut Cx, preview_id: FileUploadAttemptId, preview: FilePreview) {
        if self.preview_id != Some(preview_id) {
            return;
        }
        self.is_text_preview = matches!(preview, FilePreview::Text(_));
        self.populate_file_info(cx);
        self.show_preview(cx, preview);
        self.redraw(cx);
    }

    fn show_preview(&mut self, cx: &mut Cx, preview: FilePreview) {
        self.preview_truncated = false;
        self.video_length = match preview {
            FilePreview::Video { length, .. } => length,
            _ => None,
        };
        self.populate_video_length(cx);
        cx.stop_timer(self.skip_preview_timer);
        self.set_can_skip_preview(cx, false);
        self.preview_page = match preview {
            FilePreview::Loading => {
                self.skip_preview_timer = cx.start_timeout(SKIP_PREVIEW_DELAY);
                id!(loading_page)
            }
            FilePreview::Image(buffer) | FilePreview::Video { picture: buffer, .. } => {
                let texture = buffer.into_new_texture(cx);
                self.image(cx, ids!(image_preview)).set_texture(cx, Some(texture));
                id!(image_page)
            }
            FilePreview::Text(tp) if tp.is_code => {
                self.code_view(cx, ids!(code_preview)).set_text(cx, &tp.content);
                self.label(cx, ids!(code_truncated_label)).set_visible(cx, tp.truncated);
                self.preview_truncated = tp.truncated;
                id!(code_text_page)
            }
            FilePreview::Text(tp) => {
                self.code_view(cx, ids!(plain_preview)).set_text(cx, &tp.content);
                self.label(cx, ids!(plain_truncated_label)).set_visible(cx, tp.truncated);
                self.preview_truncated = tp.truncated;
                id!(plain_text_page)
            }
            FilePreview::None => id!(no_preview_page),
        };
        self.page_flip(cx, ids!(preview_flip)).set_active_page(cx, self.preview_page);
    }

    /// Clears state and frees every preview resource (texture, text, source file).
    fn reset(&mut self, cx: &mut Cx) {
        self.upload = None;
        self.preview_id = None;
        self.is_text_preview = false;
        self.preview_truncated = false;
        self.video_length = None;
        cx.stop_timer(self.skip_preview_timer);
        self.set_can_skip_preview(cx, false);
        self.image(cx, ids!(image_preview)).set_texture(cx, None);
        self.code_view(cx, ids!(code_preview)).set_text(cx, "");
        self.code_view(cx, ids!(plain_preview)).set_text(cx, "");
        // Back to the loading page so a reopen can't flash stale content.
        self.preview_page = id!(loading_page);
        self.page_flip(cx, ids!(preview_flip)).set_active_page(cx, self.preview_page);
    }
}

impl FileUploadModalRef {
    pub fn handle_file_previewer_action(&self, cx: &mut Cx, outer_modal: ModalRef, action: &FileUploadModalAction) {
        match action {
            FileUploadModalAction::Show { upload, preview_id } => {
                if let Some(mut inner) = self.borrow_mut() {
                    inner.set_upload(cx, upload.clone(), *preview_id);
                }
                outer_modal.open(cx);
            }
            FileUploadModalAction::PreviewReady { preview_id, preview } => {
                // Take from the payload so the decoded image isn't cloned.
                if let Some(preview) = preview.take() {
                    if let Some(mut inner) = self.borrow_mut() {
                        inner.set_preview(cx, *preview_id, preview);
                    }
                }
            }
            FileUploadModalAction::Hide => outer_modal.close(cx),
            FileUploadModalAction::None => {}
        }
    }
}


fn next_file_preview_id() -> FileUploadAttemptId {
    static NEXT_FILE_PREVIEW_ID: AtomicU64 = AtomicU64::new(1);
    NEXT_FILE_PREVIEW_ID.fetch_add(1, Ordering::Relaxed)
}

/// Shows the upload modal for the file that the user just picked, if any.
///
/// The `into_upload` callback closure converts the picked file into a specific
/// pending upload, e.g., an avatar or file upload, and can also just reject
/// a picked file that isn't suitable for that purpose.
///
/// Note: do not run this on the main UI thread, as it may do expensive operations
///       like reading files, scanning file data for strings, and decoding images.
pub fn handle_picked_file(
    picked_file_result: robius_file_picker::Result<Option<robius_file_picker::PickedFile>>,
    into_upload: impl FnOnce(FileUploadMetadata) -> Result<PendingUpload, String>,
) {
    let Some((upload, preview_source)) = load_picked_file(picked_file_result, into_upload) else { return };

    // Show the preview modal instantly, and then re-use this bg thread
    // to read the file and generate the preview.
    let preview_id = next_file_preview_id();
    Cx::post_action(FileUploadModalAction::Show { upload, preview_id });
    let preview = preview_source.build();
    Cx::post_action(FileUploadModalAction::PreviewReady {
        preview_id,
        preview: PreviewPayload::new(preview),
    });
}

/// Loads the file that the user just picked, if any, and converts it with `into_upload`.
///
/// Upon an error, this shows an error popup and returns `None`. Don't run this on the main UI thread.
pub fn load_picked_file<T>(
    picked_file_result: robius_file_picker::Result<Option<robius_file_picker::PickedFile>>,
    into_upload: impl FnOnce(FileUploadMetadata) -> Result<T, String>,
) -> Option<(T, PreviewSource)> {
    let picked = match picked_file_result {
        Ok(Some(picked)) => picked,
        // The user dismissed the picker, so there's nothing to do.
        Ok(None) => return None,
        Err(err) => {
            error!("Failed to pick a file: {err:?}");
            enqueue_popup_notification(
                format!("Error selecting a file: {}", stringify_file_picker_error(&err)),
                PopupKind::Error,
                None,
            );
            return None;
        }
    };
    let upload_and_preview = picked
        .into_local_file()
        .map_err(|e| {
            error!("Failed to read the selected file: {e:?}");
            format!("Failed to read selected file: {}", stringify_file_picker_error(&e))
        })
        .and_then(load_file_metadata)
        .and_then(|(file_data, preview_source)| {
            into_upload(file_data).map(|upload| (upload, preview_source))
        });
    match upload_and_preview {
        Ok(pair) => Some(pair),
        Err(e) => {
            enqueue_popup_notification(e, PopupKind::Error, None);
            None
        }
    }
}

/// Validates that a picked file is an acceptable avatar image format and size.
pub fn validate_avatar_image(file_data: FileUploadMetadata) -> Result<FileUploadMetadata, String> {
    let name = file_data.file_name();
    if !crate::utils::is_supported_avatar_mimetype(&file_data.mime_type) {
        return Err(format!(
            "\"{name}\" isn't an image type that Matrix avatars support. \
             Please choose a PNG, JPEG, GIF, WebP, or AVIF image."
        ));
    }
    if file_data.size == 0 {
        return Err(format!("\"{name}\" is empty (0 bytes). Please choose a different image."));
    }
    Ok(file_data)
}

pub fn handle_picker_launch_errors(result: robius_file_picker::Result<()>) {
    match result {
        Ok(()) => {}
        Err(robius_file_picker::Error::AlreadyOpen) => {
            enqueue_popup_notification(
                "A file picker is already open.",
                PopupKind::Error,
                Some(4.0),
            );
        }
        Err(err) => {
            error!("Failed to launch file picker: {err:?}");
            enqueue_popup_notification(
                format!("Failed to open file picker: {}", stringify_file_picker_error(&err)),
                PopupKind::Error,
                None,
            );
        }
    }
}

/// Inspects the given picked file and returns upload-related metadata for it.
fn load_file_metadata(
    source: robius_file_picker::LocalFile,
) -> Result<(FileUploadMetadata, PreviewSource), String> {
    let path = source.path();
    let metadata = std::fs::metadata(path).map_err(|e| {
        error!("Failed to get the metadata of {path:?}: {e:?}");
        format!("Unable to access file: {}", stringify_io_error(&e))
    })?;
    if !metadata.is_file() {
        return Err("Cannot upload directories or special files".to_string());
    }
    let file_size = metadata.len();
    // We can trust a platform-provided MIME type, but not one that we guessed.
    let (mime_type, is_mime_guaranteed) = match source
        .mime_type()
        .filter(|m| !m.is_empty() && *m != "application/octet-stream")
    {
        Some(m) => (m.to_owned(), true),
        None => (mime_guess::from_path(path).first_or_octet_stream().to_string(), false),
    };

    let preview_source = PreviewSource {
        // Keep the source `LocalFile` object alive throughout the preview creation.
        source: source.clone(),
        mime_type: mime_type.clone(),
        file_size,
        is_mime_guaranteed,
    };

    let file_data = FileUploadMetadata {
        source,
        caption: None,
        mime_type,
        preview: FilePreview::Loading,
        size: file_size,
    };
    Ok((file_data, preview_source))
}

/// Info needed to create a preview of a file.
pub struct PreviewSource {
    source: robius_file_picker::LocalFile,
    mime_type: String,
    file_size: u64,
    is_mime_guaranteed: bool,
}

impl PreviewSource {
    /// Creates a preview of this file by reading it, figuring out what kind of file it is,
    /// and generating a text, code, image, video, or other preview.
    ///
    /// Note: do not run this on the main UI thread, as it may do expensive operations
    ///       like reading files, scanning file data for strings, and decoding images and videos.
    pub fn build(self) -> FilePreview {
        let path = self.source.path();
        if crate::image_utils::is_displayable_image(&self.mime_type) {
            match std::fs::read(path) {
                Ok(data) => match decode_image_from_data(&data) {
                    Ok(buffer) => return FilePreview::Image(buffer),
                    Err(e) => {
                        makepad_widgets::warning!("Unable to decode image preview for {path:?}: {e:?}");
                        return FilePreview::None;
                    }
                },
                Err(e) => {
                    makepad_widgets::warning!("Unable to read image preview for {path:?}: {e}");
                    return FilePreview::None;
                }
            }
        }
        // A TypeScript file has the same extension as some videos (`.ts`), so check for text first.
        if let Some(text_preview) = read_text_preview(path, &self.mime_type, self.file_size, self.is_mime_guaranteed) {
            return FilePreview::Text(text_preview);
        }
        if self.mime_type.starts_with("video/") {
            match get_video_preview(path) {
                Ok(preview) => return preview,
                Err(e) => makepad_widgets::warning!("Unable to get a preview picture of {path:?}: {e}"),
            }
        }
        FilePreview::None
    }
}

/// Gets a picture of the video at the given path, and how long the video plays.
fn get_video_preview(path: &std::path::Path) -> anyhow::Result<FilePreview> {
    let video = MediaFile::open(path)?;
    let frame = video.preview(VIDEO_PREVIEW_MAX_SIZE)?;
    let picture = ImageBuffer::new(&frame.rgba, frame.width as usize, frame.height as usize)?;
    Ok(FilePreview::Video { picture, length: video.duration() })
}

/// Reads a subset of the text file (max 128KB) and returns it as a string.
///
/// Returns `None` for non-text files, or upon any other error.
fn read_text_preview(
    path: &std::path::Path,
    mime_type: &str,
    file_size: u64,
    is_mime_guaranteed: bool,
) -> Option<TextPreview> {
    if !crate::utils::mimetype_might_be_text(mime_type, is_mime_guaranteed) {
        return None;
    }
    let mut file = std::fs::File::open(path).ok()?;
    let mut buf = Vec::new();
    file.by_ref().take(TEXT_PREVIEW_MAX_BYTES).read_to_end(&mut buf).ok()?;
    let truncated = file_size > buf.len() as u64;
    let content = bytes_to_string_excerpt(&buf, truncated)?;
    if content.trim().is_empty() {
        return None;
    }
    Some(TextPreview { content, truncated, is_code: crate::utils::is_code_file(path) })
}

fn bytes_to_string_excerpt(bytes: &[u8], was_capped: bool) -> Option<String> {
    // binary files often have null bytes, and we don't want to treat those as text
    if bytes.contains(&0) {
        return None;
    }
    match std::str::from_utf8(bytes) {
        Ok(s) => Some(s.to_string()),
        Err(e) if was_capped && e.error_len().is_none() => {
            std::str::from_utf8(&bytes[..e.valid_up_to()]).ok().map(ToString::to_string)
        }
        Err(_) => None,
    }
}
