//! A small indicator widget next to a message that indicates its send status.

use std::sync::Arc;

use makepad_widgets::*;
use matrix_sdk::{QueueWedgeError, media::MediaError, ruma::{api::error::ErrorKind, events::room::message::MessageType}};
use matrix_sdk_base::crypto::{OlmError, SessionRecipientCollectionError};
use matrix_sdk_ui::timeline::{EventSendState, EventTimelineItem};

use crate::{LivePtr, sliding_sync::is_offline, utils::{self, SERVER_REJECTED_TEXT, UNKNOWN_ERROR_TEXT, format_decimal_file_size, stringify_matrix_error}, widget_ref_from_live_ptr};

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    mod.widgets.SendStatusIndicator = #(SendStatusIndicator::register_widget(vm)) {
        width: Fit,
        height: Fit{min: FitBound.Abs(15.0)},
        // The left margin keeps our label off the read receipts before it.
        margin: Inset{top: 5, left: 6},
        flow: Right,
        align: Align{y: 0.0},
        spacing: 3,

        tooltip_bg_color_failed: (COLOR_BG_DANGER_RED_SOLID),

        sending_icon: LoadingSpinner {
            width: 15,
            // a bit of a hack, but this moves it up a tiny bit without cutting anything off,
            // while the LoadingSpinner widget itself ensures it's still a perfect circle
            height: 14.5,
            draw_bg +: {
                color: (COLOR_ACTIVE_PRIMARY)
                stroke_width: 2.0
            }
        }

        queued_icon: Icon {
            width: 15, height: 15,
            align: Align{x: 0.5, y: 1.0}
            draw_icon +: {
                svg: (ICON_CLOUD_OFFLINE),
                color: (mod.widgets.SEND_STATUS_ICON_COLOR),
            }
            icon_walk: Walk{width: 13.5, height: Fit}
        }

        sent_icon: mod.widgets.SentCheckmark {}

        failed_icon: CircleView {
            width: 15, height: 15,
            align: Align{x: 0.5, y: 0.5}
            show_bg: true,
            draw_bg.color: (COLOR_BG_DANGER_RED_SOLID)

            exclamation := View {
                width: 3.0, height: 10.5,
                show_bg: true,
                draw_bg +: {
                    color: uniform((COLOR_TEXT_ON_ACCENT))
                    pixel: fn() {
                        let sdf = Sdf2d.viewport(self.pos * self.rect_size)
                        let w = self.rect_size.x
                        let dot_r = w * 0.5
                        let gap = w * 0.4
                        sdf.box(0.0, 0.0, w, self.rect_size.y - dot_r * 2.0 - gap, dot_r)
                        sdf.fill(self.color)
                        sdf.circle(dot_r, self.rect_size.y - dot_r, dot_r)
                        sdf.fill(self.color)
                        return sdf.result
                    }
                }
            }
        }

        progress_label: Label {
            padding: 0,
            margin: Inset{top: 1.0},
            flow: Flow.Right { wrap: false },
            draw_text +: {
                text_style: theme.font_regular { font_size: 8.0 },
                color: (mod.widgets.SEND_STATUS_ICON_COLOR),
            }
            text: ""
        }

        sent_label: mod.widgets.SentLabel {}

        failed_label: Label {
            padding: 0,
            margin: 0,
            flow: Flow.Right { wrap: true },
            text_overflow: Ellipsis,
            draw_text +: {
                text_style: theme.font_regular { font_size: 9.5 },
                color: (COLOR_FG_DANGER_RED),
            }
            text: "Send failed, tap to retry."
        }

        queued_label: Label {
            padding: 0,
            margin: 0,
            flow: Flow.Right { wrap: true },
            text_overflow: Ellipsis,
            draw_text +: {
                text_style: theme.font_regular { font_size: 9.5 },
                color: (mod.widgets.SEND_STATUS_ICON_COLOR),
            }
            text: "Will send when online."
        }

        blocked_label: Label {
            padding: 0,
            margin: 0,
            flow: Flow.Right { wrap: true },
            text_overflow: Ellipsis,
            draw_text +: {
                text_style: theme.font_regular { font_size: 9.5 },
                color: (mod.widgets.SEND_STATUS_ICON_COLOR),
            }
            text: "Waiting on an earlier message."
        }
    }
}


#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum SendStatusIcon {
    Sending,
    Queued,
    Retry,
    Failed,
    Sent,
}

/// Which label should be shown next to the status icon.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum SendStatusLabel {
    Progress,
    Sent,
    Queued,
    Blocked,
    Failed,
}


/// What of a message the indicator is about.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum SendStatusSubject {
    /// The message itself.
    Message,
    /// The user's edit of the message.
    Edit,
    /// The user's deletion of the message.
    Deletion,
}

/// Everything the indicator needs to be displayed for a given message.
#[derive(Clone)]
struct SendStatusInfo {
    icon: SendStatusIcon,
    subject: SendStatusSubject,
    upload_percent: Option<u8>,
    /// A queued attachment whose upload hasn't started, meaning it's still being encrypted.
    is_encrypting: bool,
    /// Queued behind an earlier message that failed to send, so it can't be sent
    /// until that one is retried or cancelled.
    is_blocked: bool,
    /// Only our newest sent message that nobody has read yet shows a "Sent" checkmark.
    is_newest_sent: bool,
    error: Option<Arc<matrix_sdk::Error>>,
}
impl PartialEq for SendStatusInfo {
    fn eq(&self, other: &Self) -> bool {
        self.icon == other.icon
            && self.subject == other.subject
            && self.upload_percent == other.upload_percent
            && self.is_encrypting == other.is_encrypting
            && self.is_blocked == other.is_blocked
            && self.is_newest_sent == other.is_newest_sent
            && match (&self.error, &other.error) {
                (None, None) => true,
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                _ => false,
            }
    }
}
impl SendStatusInfo {
    fn label(&self) -> Option<SendStatusLabel> {
        match self.icon {
            SendStatusIcon::Sending if self.is_blocked => Some(SendStatusLabel::Blocked),
            SendStatusIcon::Sending => (self.upload_percent.is_some() || self.is_encrypting)
                .then_some(SendStatusLabel::Progress),
            SendStatusIcon::Queued => Some(SendStatusLabel::Queued),
            SendStatusIcon::Retry | SendStatusIcon::Failed => Some(SendStatusLabel::Failed),
            SendStatusIcon::Sent => Some(SendStatusLabel::Sent),
        }
    }

    /// Returns whether we show anything, since a sent message only shows that while it's our newest one nobody has read.
    ///
    /// An edit or a deletion that's still on its way only takes the place of that, since the message says so already:
    /// an edited one next to its text, and a deleted one in it.
    fn is_shown(&self) -> bool {
        match self.icon {
            SendStatusIcon::Sent => self.is_newest_sent,
            SendStatusIcon::Sending if self.subject != SendStatusSubject::Message => self.is_newest_sent || self.is_blocked,
            _ => true,
        }
    }
}

/// Actions emitted by the send status indicator widget.
#[derive(Clone, Debug, Default)]
pub enum SendStatusIndicatorAction {
    Clicked { abs_pos: DVec2 },
    #[default]
    None,
}

#[derive(Script, Widget)]
pub struct SendStatusIndicator {
    #[deref] view: View,
    #[walk] walk: Walk,
    #[layout] layout: Layout,
    #[redraw] #[area] #[rust] area: Area,

    #[live] sending_icon: Option<LivePtr>,
    #[live] queued_icon: Option<LivePtr>,
    #[live] sent_icon: Option<LivePtr>,
    #[live] failed_icon: Option<LivePtr>,
    #[live] progress_label: Option<LivePtr>,
    #[live] sent_label: Option<LivePtr>,
    #[live] failed_label: Option<LivePtr>,
    #[live] queued_label: Option<LivePtr>,
    #[live] blocked_label: Option<LivePtr>,
    #[live] tooltip_bg_color_failed: Vec4f,

    /// `None` means this indicator isn't shown by a message.
    #[rust] info: Option<SendStatusInfo>,
    #[rust] tooltip_text: String,
    #[rust] has_failed: bool,
    #[rust] icon_widget: Option<(SendStatusIcon, WidgetRef)>,
    #[rust] label_widget: Option<(SendStatusLabel, LabelRef)>,
}

impl ScriptHook for SendStatusIndicator {
    fn on_after_reload(&mut self, _vm: &mut ScriptVm) {
        // A reload never reaches the icon and label we built from templates, so we drop them,
        // and reset the info too since `set_from_event()` does nothing when it's unchanged.
        self.icon_widget = None;
        self.label_widget = None;
        self.info = None;
        self.tooltip_text.clear();
        self.has_failed = false;
    }
}

/// Send status icons are small, so we make their hit box a bit larger.
const HIT_MARGIN: Inset = Inset { left: 8.0, top: 5.0, right: 5.0, bottom: 5.0 };

/// The space occupied by a send icon and its spacing (for calculating label width).
const ICON_WITH_SPACING: f64 = 18.0;

impl Widget for SendStatusIndicator {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, _scope: &mut Scope) {
        if self.info.is_none() { return }
        let uid = self.widget_uid();
        match event.hits_with_options(cx, self.area, HitOptions::new().with_margin(HIT_MARGIN)) {
            hit @ (Hit::FingerHoverIn(..) | Hit::FingerLongPress(_)) if !self.tooltip_text.is_empty() => {
                if let Hit::FingerLongPress(_) = hit {
                    utils::long_press_feedback(cx);
                }
                let options = CalloutTooltipOptions {
                    position: TooltipPosition::Left,
                    bg_color: self.has_failed.then_some(self.tooltip_bg_color_failed),
                    ..Default::default()
                };
                cx.widget_action(
                    uid,
                    TooltipAction::HoverIn {
                        text: self.tooltip_text.clone(),
                        widget_rect: self.area.rect(cx),
                        options,
                    },
                );
            }
            Hit::FingerHoverOut(_) => {
                cx.widget_action(uid, TooltipAction::HoverOut);
            }
            Hit::FingerUp(fue) if self.has_failed && fue.is_over && fue.is_primary_hit() && fue.was_tap() => {
                cx.widget_action(uid, SendStatusIndicatorAction::Clicked { abs_pos: fue.abs });
            }
            _ => {}
        }
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        let Some(info) = &self.info else {
            self.area = Area::Empty;
            return DrawStep::done();
        };
        if !info.is_shown() {
            self.area = Area::Empty;
            return DrawStep::done();
        }
        let icon = info.icon;
        let show_label = info.label().is_some();
        // We need to let the label wrap to the next line if the roomscreen is too narrow
        if show_label
            && let Some((_, label)) = &self.label_widget
            && let Some(mut label) = label.borrow_mut()
        {
            // The read receipts can already be on this line.
            let available = cx.turtle().unused_inner_width() - walk.margin.width();
            label.walk.width = Size::Fit {
                min: None,
                max: Some(FitBound::Abs((available - ICON_WITH_SPACING).max(0.0))),
            };
        }
        let mut icon_widget = match &self.icon_widget {
            Some((cached, widget)) if *cached == icon => widget.clone(),
            _ => {
                let template = match icon {
                    SendStatusIcon::Sending => self.sending_icon,
                    SendStatusIcon::Queued => self.queued_icon,
                    SendStatusIcon::Retry | SendStatusIcon::Failed => self.failed_icon,
                    SendStatusIcon::Sent => self.sent_icon,
                };
                let widget = widget_ref_from_live_ptr(cx, template);
                self.icon_widget = Some((icon, widget.clone()));
                widget
            }
        };
        cx.begin_turtle(walk, self.layout);
        if show_label && let Some((_, label)) = &mut self.label_widget {
            let _ = label.draw(cx, scope);
        }
        let _ = icon_widget.draw(cx, scope);
        cx.end_turtle_with_area(&mut self.area);
        DrawStep::done()
    }
}

impl SendStatusIndicator {
    /// Populates this send status indicator from an event's send state.
    fn set_from_event(
        &mut self,
        cx: &mut Cx,
        event_tl_item: &EventTimelineItem,
        is_newest_sent: bool,
        is_blocked_by_failed_send: bool,
        is_room_encrypted: bool,
    ) {
        // Whether an edit or a deletion got through matters more than whether the message itself did.
        let (subject, send_state) = if let Some(state) = unsent_deletion_state(event_tl_item) {
            (SendStatusSubject::Deletion, Some(state))
        } else if let Some(state) = unsent_edit_state(event_tl_item) {
            (SendStatusSubject::Edit, Some(state))
        } else {
            (SendStatusSubject::Message, event_tl_item.send_state())
        };
        let upload = match send_state {
            Some(EventSendState::NotSentYet { progress: Some(p) }) =>
                Some((p.progress.current, p.progress.total)),
            _ => None,
        };
        let is_blocked = is_blocked_by_failed_send
            && matches!(send_state, Some(EventSendState::NotSentYet { .. }));
        // The send queue will fully encrypt an attachment before starting to upload it,
        // so we want to display that status to the user too since it can take a while.
        let is_encrypting = is_room_encrypted
            && subject == SendStatusSubject::Message
            && upload.is_none()
            && !is_blocked
            && matches!(send_state, Some(EventSendState::NotSentYet { .. }))
            && event_tl_item.content().as_message().is_some_and(|msg| matches!(
                msg.msgtype(),
                MessageType::Image(_) | MessageType::Video(_) | MessageType::File(_) | MessageType::Audio(_),
            ));

        let new_info = match send_state {
            None if !event_tl_item.is_own() => None,
            None | Some(EventSendState::Sent { .. }) => Some(SendStatusInfo {
                icon: SendStatusIcon::Sent,
                subject,
                upload_percent: None,
                is_encrypting: false,
                is_blocked: false,
                error: None,
                is_newest_sent,
            }),
            Some(EventSendState::NotSentYet { .. }) => Some(SendStatusInfo {
                icon: if upload.is_none() && is_offline() && !is_blocked { SendStatusIcon::Queued } else { SendStatusIcon::Sending },
                subject,
                upload_percent: upload.map(|(current, total)| upload_percent(current, total)),
                is_encrypting,
                is_blocked,
                error: None,
                is_newest_sent,
            }),
            Some(EventSendState::SendingFailed { error, is_recoverable }) => Some(SendStatusInfo {
                icon: match (is_recoverable, is_offline()) {
                    (true, true) => SendStatusIcon::Queued,
                    (true, false) => SendStatusIcon::Retry,
                    // A rejected edit or deletion is about to be cancelled, which brings back the message as it was.
                    (false, _) if subject != SendStatusSubject::Message => SendStatusIcon::Sending,
                    (false, _) => SendStatusIcon::Failed,
                },
                subject,
                upload_percent: None,
                is_encrypting: false,
                is_blocked: false,
                error: Some(error.clone()),
                is_newest_sent,
            }),
        };
        if new_info == self.info { return }

        let Some(info) = &new_info else {
            self.info = None;
            self.tooltip_text.clear();
            self.has_failed = false;
            self.redraw(cx);
            return;
        };

        let error = info.error.as_ref().map(|e| stringify_send_error(e));
        self.has_failed = matches!(info.icon, SendStatusIcon::Retry | SendStatusIcon::Failed);
        self.tooltip_text = match (info.icon, upload, error) {
            (SendStatusIcon::Sending, _, _) if info.is_blocked => "Waiting for an earlier failed message to be retried or cancelled.".into(),
            (SendStatusIcon::Sending, Some((current, total)), _) => upload_progress_text(current, total),
            (SendStatusIcon::Sending, None, _) if info.is_encrypting => "Encrypting the file...".into(),
            (SendStatusIcon::Sending, None, _) => match subject {
                SendStatusSubject::Message => "Sending...".into(),
                SendStatusSubject::Edit => "Sending your edit...".into(),
                SendStatusSubject::Deletion => "Deleting...".into(),
            },
            (SendStatusIcon::Queued, _, None) => "Queued while offline.".into(),
            (SendStatusIcon::Queued, _, Some(e)) => format!("Queued: {e}"),
            (SendStatusIcon::Retry, _, e) => format!(
                "Couldn't {}: {} Retrying...",
                match subject {
                    SendStatusSubject::Message => "send",
                    SendStatusSubject::Edit => "send your edit",
                    SendStatusSubject::Deletion => "delete",
                },
                e.unwrap_or(UNKNOWN_ERROR_TEXT),
            ),
            (SendStatusIcon::Failed, _, e) => format!(
                "Couldn't send: {}",
                e.unwrap_or(UNKNOWN_ERROR_TEXT),
            ),
            (SendStatusIcon::Sent, ..) => String::new(),
        };

        // now draw the appropriate label text next to the status icon 
        if let Some(kind) = info.label() {
            let label = match &self.label_widget {
                Some((cached, label)) if *cached == kind => label.clone(),
                _ => {
                    let template = match kind {
                        SendStatusLabel::Progress => self.progress_label,
                        SendStatusLabel::Sent => self.sent_label,
                        SendStatusLabel::Queued => self.queued_label,
                        SendStatusLabel::Blocked => self.blocked_label,
                        SendStatusLabel::Failed => self.failed_label,
                    };
                    let label = widget_ref_from_live_ptr(cx, template).as_label();
                    self.label_widget = Some((kind, label.clone()));
                    label
                }
            };
            match kind {
                SendStatusLabel::Progress => match info.upload_percent {
                    None => label.set_text(cx, "Encrypting"),
                    Some(percent) if percent < 100 => label.set_text(cx, &format!("{percent}%")),
                    Some(_) => label.set_text(cx, "Sending"),
                },
                SendStatusLabel::Failed => label.set_text(cx, match info.icon {
                    SendStatusIcon::Retry => match subject {
                        SendStatusSubject::Message => "Send failed, retrying...",
                        SendStatusSubject::Edit => "Edit failed, retrying...",
                        SendStatusSubject::Deletion => "Delete failed, retrying...",
                    },
                    _ if info.error.as_deref().is_none_or(is_send_error_retryable) => "Send failed, tap to retry.",
                    _ => "Send failed, tap for options.",
                }),
                SendStatusLabel::Queued => label.set_text(cx, match subject {
                    SendStatusSubject::Message => "Will send when online.",
                    SendStatusSubject::Edit => "Will send edit when online.",
                    SendStatusSubject::Deletion => "Will delete when online.",
                }),
                SendStatusLabel::Sent | SendStatusLabel::Blocked => { }
            }
        }
        self.info = new_info;
        self.redraw(cx);
    }
}

impl SendStatusIndicatorRef {
    /// See [`SendStatusIndicator::set_from_event()`].
    pub fn set_from_event(
        &self,
        cx: &mut Cx,
        event_tl_item: &EventTimelineItem,
        is_newest_sent: bool,
        is_blocked_by_failed_send: bool,
        is_room_encrypted: bool,
    ) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.set_from_event(cx, event_tl_item, is_newest_sent, is_blocked_by_failed_send, is_room_encrypted);
    }

    /// Returns whether this indicator shows anything.
    pub fn is_shown(&self) -> bool {
        self.borrow().is_some_and(|inner| inner.info.as_ref().is_some_and(SendStatusInfo::is_shown))
    }

    /// Returns how wide this indicator and its margin are on one line, or zero if it doesn't show anything.
    pub fn one_line_width(&self, cx: &mut Cx) -> f64 {
        let Some(inner) = self.borrow() else { return 0.0 };
        let Some(info) = inner.info.as_ref().filter(|info| info.is_shown()) else { return 0.0 };
        let label_width = match &inner.label_widget {
            Some((_, label)) if info.label().is_some() => label.borrow()
                .map_or(0.0, |label| utils::unwrapped_text_width(cx, &label.draw_text, &label.text())),
            _ => 0.0,
        };
        label_width + ICON_WITH_SPACING + inner.walk.margin.width()
    }

    /// Whether `abs` is within this indicator's hit area and it has a tooltip to show there.
    pub fn has_tooltip_at(&self, cx: &Cx, abs: DVec2) -> bool {
        let Some(inner) = self.borrow() else { return false };
        !inner.tooltip_text.is_empty()
            && Inset::rect_contains_with_inset(abs, &inner.area.clipped_rect(cx), &Some(HIT_MARGIN))
    }
}

/// Returns the send state of the user's edit of the given message, or `None` if there's none or the server has taken it.
pub fn unsent_edit_state(event_tl_item: &EventTimelineItem) -> Option<&EventSendState> {
    event_tl_item.edit_send_state()
        // Someone could have deleted that message since, which leaves nothing to edit.
        .filter(|state| !matches!(state, EventSendState::Sent { .. }) && !event_tl_item.content().is_redacted())
}

/// Returns the send state of the user's deletion of the given message, or `None` if there's none or the server has taken it.
pub fn unsent_deletion_state(event_tl_item: &EventTimelineItem) -> Option<&EventSendState> {
    event_tl_item.redaction_send_state().filter(|state| !matches!(state, EventSendState::Sent { .. }))
}

/// Returns how much of an upload is done, from 0 to 100 percent.
pub fn upload_percent(current_bytes: usize, total_bytes: usize) -> u8 {
    // Widen first: `current_bytes * 100` overflows a 32-bit `usize` (e.g., armv7) above ~43 MB.
    (current_bytes as u128 * 100).checked_div(total_bytes as u128).unwrap_or(0).min(100) as u8
}

/// Stringifies an upload's progress, e.g. "Uploading... 40% (2 MB / 5 MB)".
pub fn upload_progress_text(current_bytes: usize, total_bytes: usize) -> String {
    if current_bytes >= total_bytes {
        return "Uploaded, sending...".to_string();
    }
    format!(
        "Uploading... {}% ({} / {})",
        upload_percent(current_bytes, total_bytes),
        format_decimal_file_size(current_bytes as u64),
        format_decimal_file_size(total_bytes as u64),
    )
}

/// Returns whether a failed send's error indicates that it can be retried.
pub fn is_send_error_retryable(error: &matrix_sdk::Error) -> bool {
    let matrix_sdk::Error::SendQueueWedgeError(wedge) = error else { return true };
    !matches!(**wedge, QueueWedgeError::MissingMediaContent)
}

/// Returns a nice short description of the given send error.
pub fn stringify_send_error(error: &matrix_sdk::Error) -> &'static str {
    // Only set when the server answered with a real Matrix errcode.
    if let Some(kind) = error.client_api_error_kind() {
        match kind {
            ErrorKind::Forbidden => "you don't have permission to post.",
            ErrorKind::TooLarge => "it's too large to send.",
            ErrorKind::DuplicateAnnotation => "you already sent that reaction.",
            ErrorKind::NotFound => "the server couldn't find it.",
            _ => stringify_matrix_error(error),
        }
    } else {
        match error {
            matrix_sdk::Error::OlmError(olm) => match &**olm {
                OlmError::SessionRecipientCollectionError(e) => match e {
                    SessionRecipientCollectionError::VerifiedUserHasUnsignedDevice(_) => UNVERIFIED_DEVICES_TEXT,
                    SessionRecipientCollectionError::VerifiedUserChangedIdentity(_) => IDENTITY_CHANGED_TEXT,
                    SessionRecipientCollectionError::CrossSigningNotSetup
                    | SessionRecipientCollectionError::SendingFromUnverifiedDevice => OWN_VERIFICATION_TEXT,
                },
                _ => "this message couldn't be encrypted.",
            },
            matrix_sdk::Error::SendQueueWedgeError(wedge) => match &**wedge {
                QueueWedgeError::InsecureDevices { .. } => UNVERIFIED_DEVICES_TEXT,
                QueueWedgeError::IdentityViolations { .. } => IDENTITY_CHANGED_TEXT,
                QueueWedgeError::CrossVerificationRequired => OWN_VERIFICATION_TEXT,
                QueueWedgeError::ExpiredAccessToken => "your session has expired.",
                QueueWedgeError::MissingMediaContent => "the attached file is missing.",
                QueueWedgeError::InvalidMimeType { .. } => "that file type isn't supported.",
                QueueWedgeError::GenericApiError { .. } => SERVER_REJECTED_TEXT,
            },
            matrix_sdk::Error::Media(MediaError::MediaTooLargeToUpload { .. }) => "the file is too large to upload.",
            matrix_sdk::Error::Media(_) => "the file couldn't be uploaded.",
            matrix_sdk::Error::WrongRoomState(_) => NOT_IN_ROOM_TEXT,
            _ => stringify_matrix_error(error),
        }
    }
}

/// Returns a nice short description of why a message couldn't be deleted.
pub fn stringify_deletion_error(error: &matrix_sdk::Error) -> &'static str {
    match error.client_api_error_kind() {
        Some(ErrorKind::Forbidden) => "you don't have permission to delete it.",
        _ => stringify_send_error(error),
    }
}

/// Returns a nice short description of why the timeline couldn't queue something to be sent, like a message or an edit.
pub fn stringify_timeline_send_error(error: &matrix_sdk_ui::timeline::Error) -> &'static str {
    use matrix_sdk::{room::edit::EditError as RoomEditError, send_queue::RoomSendQueueError};
    use matrix_sdk_ui::timeline::{EditError, Error as TimelineError, RedactError};
    match error {
        TimelineError::SendQueueError(RoomSendQueueError::RoomNotJoined) => NOT_IN_ROOM_TEXT,
        TimelineError::SendQueueError(RoomSendQueueError::RoomDisappeared) => "this room isn't available right now.",
        TimelineError::SendQueueError(RoomSendQueueError::StorageError(_)) => "this device's storage had a problem.",
        TimelineError::Sdk(error) => stringify_send_error(error),
        TimelineError::EditError(EditError::InvalidLocalEchoState) => "the message was just sent, so please try again.",
        TimelineError::EditError(EditError::RoomError(RoomEditError::Fetch(error))) => stringify_matrix_error(error),
        // The type of a message only changes if it's deleted.
        TimelineError::EditError(EditError::RoomError(RoomEditError::IncompatibleEditType { .. })) => "the message was deleted.",
        TimelineError::EventNotInTimeline(_) | TimelineError::RedactError(RedactError::ItemNotFound(_)) => "that message couldn't be found.",
        _ => UNKNOWN_ERROR_TEXT,
    }
}

const NOT_IN_ROOM_TEXT: &str = "you're no longer in this room.";
const UNVERIFIED_DEVICES_TEXT: &str = "some recipients have unverified devices.";
const IDENTITY_CHANGED_TEXT: &str = "someone's verified identity has changed.";
const OWN_VERIFICATION_TEXT: &str = "this device isn't verified yet.";
