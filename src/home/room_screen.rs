//! The `RoomScreen` widget is the UI view that displays a single room or thread's timeline
//! of events (messages，state changes, etc.), along with an input bar at the bottom.

use std::{borrow::Cow, cell::RefCell, ops::{DerefMut, Range}, path::PathBuf, sync::Arc, time::{Duration, Instant}};

use bitflags::bitflags;
use hashbrown::{HashMap, HashSet};
use imbl::Vector;
use makepad_widgets::{image_cache::ImageBuffer, makepad_draw::turtle::RowAlign, makepad_platform::event::finger::{ScrollPhase, TAP_COUNT_DISTANCE, TouchState}, *};
use matrix_sdk::reqwest::StatusCode;
use matrix_sdk::{
    RoomState, media::{MediaFormat, MediaRequestParameters}, room::{RoomMember, reply::{EnforceThread, Reply}}, serde_helpers::extract_bundled_thread, ruma::{
        EventId, MxcUri, OwnedEventId, OwnedMxcUri, OwnedRoomId, OwnedRoomOrAliasId, OwnedTransactionId, RoomId, UserId, events::{
            receipt::Receipt,
            room::{
                ImageInfo, MediaSource, message::{
                    AudioMessageEventContent, EmoteMessageEventContent, FileMessageEventContent, FormattedBody, ImageMessageEventContent, KeyVerificationRequestEventContent, LocationMessageEventContent, MessageFormat, MessageType, NoticeMessageEventContent, ReplyWithinThread, TextMessageEventContent, VideoMessageEventContent
                }
            },
            sticker::StickerEventContent,
        }, matrix_uri::MatrixId
    }
};
use matrix_sdk_ui::timeline::{
    self, EmbeddedEvent, EventSendState, EventTimelineItem, InReplyToDetails, MsgLikeContent, MsgLikeKind, TimelineDetails, TimelineEventItemId, TimelineItem, TimelineItemContent
};
use ruma::{MilliSecondsSinceUnixEpoch, OwnedUserId, api::client::receipt::create_receipt::v3::ReceiptType};

use matrix_sdk_ui::sync_service::State;
use crate::{
    app::{AppState, AppStateAction, PositiveConfirmationModalAction, SelectedRoom}, event_preview::{plaintext_body_of_timeline_item, text_preview_of_thread_reply, text_preview_of_timeline_item}, home::{edited_indicator::EditedIndicatorWidgetRefExt, invite_modal::InviteModalAction, link_preview::{LinkPreviewCache, LinkPreviewRef, LinkPreviewWidgetRefExt}, loading_pane::LoadingPaneWidgetExt, message_shield::{MessageShieldWidgetExt, MessageShieldWidgetRefExt}, navigation_tab_bar::NavigationBarAction, read_receipts_popup::ShowReadReceiptsAction, room_image_viewer::{fetch_full_image_for_viewer, get_image_file_details, open_mxc_media}, rooms_list::{RoomsListAction, RoomsListRef, RoomsListUpdate, enqueue_rooms_list_update}, rooms_list_header::{RoomsListHeaderAction, SyncStatus, get_sync_status}, tombstone_footer::SuccessorRoomDetails}, media_cache::{get_image_cache_key, MediaCache, MediaCacheEntry}, moderation::ReportTarget, moderation_modal::{ModerationModalAction, ModerationRequest}, notifications::{RejectedEdit, TappedTimeline, TappedTimelineShown}, profile::{
        user_profile::{RoomMembershipInfo, ShowUserProfileAction, UserProfile, UserProfileAndRoomId, UserProfilePaneAction, UserProfilePaneInfo, UserProfileSlidingPaneRef, UserProfileSlidingPaneWidgetExt},
        user_profile_cache::{self, CachedName},
        user_verification_cache::{UserVerificationStatesUpdated, get_or_fetch_user_verification_state},
    },
    room::{input_bar_glow::{INPUT_BAR_GLOW_HEIGHT, update_input_bar_glow}, reply_preview::{CollapsiblePreviewRef, CollapsiblePreviewWidgetRefExt}, room_info_strip::{RoomInfoStripAction, RoomInfoStripRef, RoomInfoStripWidgetExt, RoomInfoSource}, room_input_bar::{RoomInputBarRef, RoomInputBarState, RoomInputBarWidgetRefExt}, typing_notice::{TypingNoticeRef, TypingNoticeWidgetExt}},
    shared::{
        attachment_download::{enqueue_already_downloading_notification, download_display_state, DownloadDisplayState, DownloadKind, DownloadStatus, DownloadableAttachment, PendingDownload, PendingDownloadState, SaveTo, TimelineUpdateSenderOption, TransferKind, media_source_mxc, start_attachment_download, start_attachment_download_and_open, start_attachment_share, track_long_press}, avatar::{AvatarState, AvatarWidgetRefExt}, confirmation_modal::ConfirmationModalContent, downloaded_files::DownloadedFiles, emoji_picker_popup::get_emoji_picker_popup, file_upload_modal::FileUploadAttemptId, hover_highlight::{can_highlight, handle_hover_hit, is_highlighted_after_press}, html_or_plaintext::{HtmlOrPlaintextRef, HtmlOrPlaintextWidgetRefExt, RobrixHtmlLinkAction}, image_viewer::{ImageViewerAction, ImageViewerError, ImageViewerMetaData, LoadState}, inline_image::hide_inline_images, jump_to_bottom_button::{JumpToBottomButtonRef, JumpToBottomButtonWidgetExt, UnreadMessageCount, JUMP_TO_BOTTOM_BUTTON_HEIGHT, JUMP_TO_BOTTOM_BUTTON_WIDTH, SCROLL_TO_BOTTOM_SPEED}, lazy_view::{LazyViewRef, LazyViewWidgetExt, LazyViewWidgetRefExt}, matrix_links::ELEMENTS_WITHOUT_LINKS, popup_list::{PopupKind, enqueue_popup_notification}, restore_status_view::RestoreStatusViewWidgetExt, room_input_popup_menu::{RoomInputPopupMenuAction, RoomInputPopupMenuRef, RoomInputPopupMenuWidgetExt}, styles::set_view_bg_color, text_or_image::{TextOrImageAction, TextOrImageRef, TextOrImageWidgetRefExt}, timestamp::TimestampWidgetRefExt, username_label::{UsernameLabelRef, UsernameLabelWidgetExt, UsernameLabelWidgetRefExt}, verification_badge::UserVerificationBadgeWidgetRefExt
    },
    sliding_sync::{BackwardsPaginateUntilEventRequest, MatrixRequest, MessageToSend, PaginationDirection, TimelineEndpoints, TimelineKind, TimelineRequestSender, UserPowerLevels, current_user_id, get_client, is_offline, submit_async_request, take_timeline_endpoints, TimelineEndpointsRecreated}, utils::{self, ANIMATED_MEDIA_THUMBNAIL_FORMAT, MEDIA_THUMBNAIL_FORMAT, RoomNameId, unix_time_millis_to_datetime}
};
use crate::home::event_reaction_list::ReactionListWidgetRefExt;
use crate::home::poll::{ChosenPollVote, PollData, PollViewAction, PollViewRef, PollViewWidgetExt, PollViewWidgetRefExt, PollVoteStatus, is_editable};
use crate::home::poll_editor_modal::{EditablePoll, PollEditorModalAction};
use crate::home::keyword_highlights::{KeywordRules, get_keywords_to_highlight, highlight_keywords};
use crate::home::edit_history_modal::{EditHistoryModalAction, EditHistoryRequest};
use crate::home::backwards_pagination::BackwardsPaginationState;
use crate::home::kept_place::{KeptPlace, PAGE_SIZE, goes_back_to_place, without_blocked_users};
use crate::home::scroll_anchors::ScrollAnchors;
use crate::home::read_marker::{ReadMarkerState, is_read_marker};
use crate::home::home_screen::effective_is_desktop;
use crate::home::unread_jumps::{PILL_SPACING, UnreadJumps, UnreadPillsRef, UnreadPillsWidgetExt};
use crate::home::state_event_group::{self, StateEventGroupHeaderWidgetRefExt, StateEventGroups};
use crate::home::small_state_event::{populate_small_state_event, populate_group_summary_item};
use crate::home::room_creation_item::{get_creation_item_to_redraw, populate_room_creation_item};
use crate::home::timeline_items::{ChangedItems, GroupEdge, ItemDraw, PendingKnocks, TimelineInfo, date_divider_text, divider_span_end, event_closest_to, goes_back_to, has_timestamps_above, index_of_event, index_of_timeline_event, is_continued_by_next_message, is_timeline_event, item_draw, uses_compact_view};
use crate::room::{
    membership::{RoomMembership, RoomMembershipChanged, get_or_fetch_room_membership, get_room_membership},
    pane_dock::{RoomPaneDockAction, RoomPaneDockWidgetExt, RoomPaneDockWidgetRefExt, SavedRoomPane},
    pinned_messages_list::{PinnedMessagesListAction, confirm_unpin_message},
    pinned_messages_strip::{STRIP_CORNER_HEIGHT, PinnedMessagesStripAction, PinnedMessagesStripRef, PinnedMessagesStripWidgetExt, PinnedMessagesStripWidgetRefExt, SavedPinnedMessagesStrip},
    room_action_bar::{RoomActionBarAction, RoomActionBarWidgetExt},
    room_members_list::{LISTED_MEMBERSHIPS, RoomMembersChanged, RoomMembersListAction, show_member_profile},
    room_pane::{self, RoomPaneKind},
};
use crate::home::failed_send_banner::{BlockedSend, FailedSendBannerWidgetExt};
use crate::home::identity_reset_banner::{IdentityReset, IdentityResetBannerWidgetExt};
use crate::home::message_action_bar::{ActionBarButton, AVOID_GAP, BAR_HEIGHT as ACTION_BAR_HEIGHT, MESSAGE_RIGHT_INSET, MessageActionBarLayer, MessageActionBarRef, MessageActionBarWidgetRefExt};
use crate::home::message_highlight::{HighlightShape, MessageHighlight};
use crate::home::message_swipe::{MessageSwipe, ReplyOrEdit, SwipeUpdate};
use crate::home::speech_bubble::{BubbleStyle, SpeechBubbleRef, SpeechBubbleWidgetRefExt};
use crate::home::message_footer::{MessageFooterRef, link_footer_to_message};
use crate::home::send_status_indicator::{SendStatusIndicatorAction, SendStatusIndicatorRef, SendStatusIndicatorWidgetExt, unsent_deletion_state, unsent_edit_state};
use crate::room::room_input_bar::RoomInputBarWidgetExt;
use crate::settings::app_preferences::{AppPreferencesAction, AppPreferencesGlobal, MarkAsReadBehavior, MaxTextWidth, TimelineLayout, preferred_receipt_type};
use crate::settings::media_preview_config::RoomMediaRules;
use crate::unreads_sync::{UnreadMention, Unreads};
use crate::verification::VerificationStateAction;
use crate::{LivePtr, widget_ref_from_live_ptr};

use rangemap::RangeSet;

use super::{event_reaction_list::{ReactionData, toggle_reaction}, loading_pane::LoadingPaneRef, message_double_tap::MessageDoubleTap, new_message_context_menu::{MessageAbilities, MessageDetails, ContextMenuTrigger}, room_read_receipt::{self, populate_read_receipts}};

/// The maximum number of timeline items to search through
/// when looking for a particular event.
///
/// This is a safety measure to prevent the main UI thread
/// from getting into a long-running loop if an event cannot be found quickly.
const MAX_ITEMS_TO_SEARCH_THROUGH: usize = 100;

/// The size (width and height) that we decode a blurhash image at, whatever the shape of the actual image.
/// Blurhash is a blurred placeholder — it is designed to be decoded at a small
/// size and then stretched by the GPU. Decoding at large sizes is extremely
/// expensive (CPU-bound, O(width*height)) and completely unnecessary since the
/// result is inherently blurry. A 32×32 decode is ~240x faster than 500×500
/// while being visually indistinguishable when scaled up.
const BLURHASH_IMAGE_SIZE: u32 = 32;

/// How long after scrolling/interaction stops before we send read receipts.
const READ_RECEIPT_SEND_DELAY: f64 = 0.5;

/// How far the user has to scroll back the other way before it counts, since a finger can slip a bit as it's lifted off.
const TURN_AROUND_DISTANCE: f64 = 10.0;

/// How many seconds we wait for a sync to bring in the message of a tapped notification before we search
/// older messages for it, or check again if we're still syncing.
const TAPPED_EVENT_SYNC_TIMEOUT: f64 = 3.0;

/// How many pixels per frame a jump scrolls.
const JUMP_SPEED: f64 = 50.0;
/// How far below the top of the timeline the target of a jump ends up.
const JUMP_TOP_OFFSET: f64 = 10.0;
/// The same for any jump in a timeline with unread messages, which leaves room for two lines of pills,
/// or for the "New Messages" divider and a message or two before it. That way, an unread message
/// is still fully on screen after the divider moves away, which it does once the message is read.
const JUMP_TO_UNREAD_TOP_OFFSET: f64 = 100.0;

/// How long after a backwards pagination fails before we try again, automatically or when the user scrolls up.
///
/// When offline, every try fails right away and pops up an error, so we shouldn't retry on every draw or scroll.
const RETRY_PAGINATION_AFTER_ERROR_DELAY: Duration = Duration::from_secs(3);

/// The download, cancel, and open buttons beneath a message take turns in the same place,
/// so they all get at least the width of the widest one (the download button).
const DOWNLOAD_SLOT_MIN_WIDTH: f64 = 112.0;
/// The share and cancel buttons beneath a message take turns in the same place,
/// so they both get at least the width of the wider one (the cancel button).
const SHARE_SLOT_MIN_WIDTH: f64 = 92.0;
/// The space between the buttons beneath a message.
const DOWNLOAD_SECTION_SPACING: f64 = 8.0;

/// The least room we leave to the left of a message on the right side,
/// which is enough for its read receipts there: 3 avatars and a two-digit "+N".
const LEFT_GUTTER_MIN_WIDTH: f64 = 70.0;
/// How much of the timeline's width we leave to the left of a message on the right side,
/// so that even a long one looks like it's on the right.
const LEFT_GUTTER_FRACTION: f64 = 0.15;
/// How much more room the action bar leaves beside a message on the right side than beside a button,
/// which makes it as far from the text as the timestamp on the other side.
const ACTION_BAR_EXTRA_GAP: f64 = 10.0;
/// How far the action bar can stick out above a speech bubble to leave the bubble's timestamp free.
/// Any further, and it would cover the timestamp of the message above.
const ACTION_BAR_MAX_OVERHANG: f64 = 12.0;

/// What the top of a timeline says while earlier messages are being loaded, and what it says if that doesn't fit on one line.
const LOADING_TEXT: &str = "Loading earlier messages...";
const SHORT_LOADING_TEXT: &str = "Loading...";
/// How far the text of a `LoadingMessagesLabel` is from the sides of that label, and how far its middle is from the top.
const LOADING_TEXT_MARGIN: f64 = 30.0;
const LOADING_TEXT_CENTER: f64 = 28.0;


static UNNAMED_ROOM: &str = "Unnamed Room";

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    // An empty item that takes up no space in the portal list.
    mod.widgets.ZeroHeightItem = #(ZeroHeightItem::register_widget(vm)) {
        width: Fill, height: 0
    }

    // The icon of a status in the download section beneath a message,
    // in a view so that it can be hidden.
    let DownloadStatusIcon = View {
        visible: false,
        width: Fit, height: Fit
        // A bit more space between the buttons and the status than between the buttons.
        margin: Inset{left: 4}
    }

    // The text of a status in the download section beneath a message, in the color of its icon.
    mod.widgets.DownloadStatusLabel = #(DownloadStatusLabel::register_widget(vm)) {
        ..mod.widgets.Label
        visible: false,
        width: Fit, height: Fit,
        padding: 0
        margin: 0
        draw_text +: {
            text_style: REGULAR_TEXT { font_size: 10 },
        }
    }

    // The buttons for an attachment shown beneath a message, followed by its download status.
    // Each button keeps its place and width as the download progresses, and the status
    // comes last, so that changing any of them doesn't move anything else.
    mod.widgets.MessageDownloadSection = View {
        visible: false,
        width: Fill, height: Fit,
        flow: Flow.Right{wrap: true, row_align: RowAlign.Center},
        spacing: #(DOWNLOAD_SECTION_SPACING),
        wrap_spacing: #(DOWNLOAD_SECTION_SPACING)
        margin: Inset{top: 8, bottom: 2}

        // The first slot holds the download button, which becomes a cancel button
        // while downloading, and an open button once the attachment has been downloaded.
        download_button := RobrixIconButton {
            width: Fit{min: "min(" + #(DOWNLOAD_SLOT_MIN_WIDTH) + "px, 80vw)", max: "100%"}
            min_height: mod.widgets.SETTINGS_BUTTON_HEIGHT,
            padding: Inset{top: 10, bottom: 10, left: 12, right: 12}
            margin: 0
            align: Align{x: 0.5, y: 0.5}
            draw_icon.svg: (ICON_DOWNLOAD)
            icon_walk: Walk{width: 16, height: 16}
            text: "Download"
        }

        cancel_download_button := RobrixNegativeIconButton {
            visible: false,
            width: Fit{min: "min(" + #(DOWNLOAD_SLOT_MIN_WIDTH) + "px, 80vw)", max: "100%"}
            min_height: mod.widgets.SETTINGS_BUTTON_HEIGHT,
            padding: Inset{top: 10, bottom: 10, left: 12, right: 12}
            margin: 0
            align: Align{x: 0.5, y: 0.5}
            draw_icon.svg: (ICON_CLOSE)
            icon_walk: Walk{width: 16, height: 16}
            text: "Cancel"
        }

        open_button := RobrixIconButton {
            visible: false,
            width: Fit{min: "min(" + #(DOWNLOAD_SLOT_MIN_WIDTH) + "px, 80vw)", max: "100%"}
            min_height: mod.widgets.SETTINGS_BUTTON_HEIGHT,
            padding: Inset{top: 10, bottom: 10, left: 12, right: 12}
            margin: 0
            align: Align{x: 0.5, y: 0.5}
            draw_icon.svg: (ICON_EXTERNAL_LINK)
            icon_walk: Walk{width: 16, height: 16}
            text: "Open"
        }

        // The second slot holds the share button, which becomes a cancel button while sharing.
        share_button := RobrixIconButton {
            width: Fit{min: "min(" + #(SHARE_SLOT_MIN_WIDTH) + "px, 80vw)", max: "100%"}
            min_height: mod.widgets.SETTINGS_BUTTON_HEIGHT,
            padding: Inset{top: 10, bottom: 10, left: 12, right: 12}
            margin: 0
            align: Align{x: 0.5, y: 0.5}
            draw_icon.svg: (ICON_SHARE)
            icon_walk: Walk{width: 16, height: 16}
            text: "Share"
        }

        cancel_share_button := RobrixNegativeIconButton {
            visible: false,
            width: Fit{min: "min(" + #(SHARE_SLOT_MIN_WIDTH) + "px, 80vw)", max: "100%"}
            min_height: mod.widgets.SETTINGS_BUTTON_HEIGHT,
            padding: Inset{top: 10, bottom: 10, left: 12, right: 12}
            margin: 0
            align: Align{x: 0.5, y: 0.5}
            draw_icon.svg: (ICON_CLOSE)
            icon_walk: Walk{width: 16, height: 16}
            text: "Cancel"
        }

        // After the buttons comes the status: whether the attachment is downloading or has been
        // downloaded, or whether its download just failed. Only one status is shown at a time,
        // and only its icon if its text doesn't fit in the rest of the row.
        // These are in the same row as the buttons so that the text can tell whether it fits.
        in_progress_icon := LoadingSpinner {
            visible: false,
            width: 16, height: 16
            margin: Inset{left: 4}
            draw_bg.color: (COLOR_ACTIVE_PRIMARY)
        }
        in_progress_label := mod.widgets.DownloadStatusLabel {
            text: "Downloading…"
            draw_text +: { color: (COLOR_TEXT_MUTED) }
        }
        downloaded_icon := DownloadStatusIcon {
            Icon {
                draw_icon +: {
                    svg: (ICON_CHECKMARK)
                    color: (COLOR_FG_ACCEPT_GREEN)
                }
                icon_walk: Walk{width: 16, height: 16}
            }
        }
        downloaded_label := mod.widgets.DownloadStatusLabel {
            text: "Downloaded"
            draw_text +: { color: (COLOR_FG_ACCEPT_GREEN) }
        }
        failed_icon := DownloadStatusIcon {
            Icon {
                draw_icon +: {
                    svg: (ICON_WARNING)
                    color: (COLOR_FG_DANGER_RED)
                }
                icon_walk: Walk{width: 16, height: 16}
            }
        }
        failed_label := mod.widgets.DownloadStatusLabel {
            text: "Download failed"
            draw_text +: { color: (COLOR_FG_DANGER_RED) }
        }
    }

    // A summary at the bottom of a message that is the root of a thread.
    mod.widgets.ThreadRootSummary = RoundedView {
        visible: false
        width: Fill,
        height: Fit
        // The latest reply goes below the number of replies if there's too little room beside it.
        flow: Flow.Right{wrap: true, row_align: RowAlign.Center}
        spacing: 5.0
        wrap_spacing: 5.0
        margin: Inset{ top: 5.0 }
        padding: Inset{left: 18, right: 12, top: 12, bottom: 12}
        max_side_padding: "9%"
        cursor: MouseCursor.Hand

        show_bg: true
        draw_bg +: {
            color: (mod.widgets.COLOR_THREAD_SUMMARY_BG)
            border_radius: 4.0
            border_size: 1.5
            border_color: (mod.widgets.COLOR_THREAD_SUMMARY_BORDER)
        }

        thread_summary_count := Label {
            width: Fit{max: "100%"}, max_lines: 1
            padding +: { left: 0 }
            draw_text +: {
                text_style: USERNAME_TEXT_STYLE { font_size: 11 }
                color: (mod.widgets.COLOR_THREAD_SUMMARY_REPLY_COUNT)
                shrink_to_fit: true
            }
            text: ""
        }

        thread_summary_icon := Icon {
            is_optional: true
            width: Fit, height: Fit,
            align: Align{x: 0.5, y: 0.5}
            draw_icon +: {
                svg: crate_resource("self://resources/icons/double_chat.svg")
                color: (mod.widgets.COLOR_THREAD_SUMMARY_REPLY_COUNT)
            }
            icon_walk: Walk{ width: 25, height: 25, margin: Inset{top: 3, right: 7} }
        }

        thread_summary_latest_view := View {
            width: Fill{min: 70}, max_width: "100%", height: Fit
            thread_summary_latest := MessageHtml {
                max_lines: 2
                text_overflow: Ellipsis
                // A two-line preview keeps its paragraphs close together.
                paragraph_margin: Inset{ top: 0.33, bottom: 0.33 }
            }
        }
    }

    // A small purple pill beneath a pinned message's timestamp.
    let PinnedBadge = RoundedView {
        visible: false
        width: Fit, height: Fit
        margin: Inset{top: 5.5, bottom: -1.5}
        padding: Inset{top: 3, bottom: 3, left: 7, right: 7}
        draw_bg +: {
            color: (COLOR_BG_LAVENDER_SELECTED)
            border_radius: 7.0
        }
        Label {
            padding: 0
            draw_text +: {
                text_style: REGULAR_TEXT {font_size: 7.5}
                color: (COLOR_TEXT_ON_ACCENT)
            }
            text: "Pinned"
        }
    }

    // The view used for each text-based message event in a room's timeline.
    mod.widgets.Message = set_type_default() do #(Message::register_widget(vm)) {

        width: Fill,
        height: Fit,
        margin: 0.0
        flow: Down,
        cursor: MouseCursor.Default,
        padding: 0.0,
        spacing: 0.0

        thread_summary_bg_color: (COLOR_THREAD_SUMMARY_BG)
        thread_summary_bg_color_hover: (COLOR_THREAD_SUMMARY_BG_HOVER)
        transfer_icon_color: (COLOR_TEXT_ON_ACCENT)
        transfer_icon_color_disabled: (COLOR_FG_DISABLED)
        // Floats over this message while the mouse hovers over it.
        // It isn't part of this message's layout, so showing it never moves anything.
        action_bar: mod.widgets.MessageActionBar {}
        // Wraps this message if the timeline's layout has speech bubbles.
        speech_bubble: mod.widgets.SpeechBubble {}
        // Swiping this message to the left with a finger replies to it, or edits it if it's the user's own.
        swipe: mod.widgets.MessageSwipe {}

        show_bg: true
        draw_bg +: {
            hover: instance(0.0)
            mention: instance(0.0)
            // Whether this message is in a speech bubble, which shows all of these itself.
            in_bubble: instance(0.0)
            color: instance((COLOR_PRIMARY)) // default color)
            color_hover: instance(COLOR_LIST_ITEM_BG_HOVER)
            color_mention: uniform(COLOR_MENTION_HIGHLIGHT_BG)
            color_mention_hover: uniform(COLOR_MENTION_HIGHLIGHT_BG_HOVER)

            mentions_bar_color: uniform(COLOR_MENTION_HIGHLIGHT_BAR)
            mentions_bar_width: instance(4.0)
            border_radius: uniform(4.0)
            border_inset: uniform(vec4(4.0, 0.0, 4.0, 0.0))

            pixel: fn() {
                if (self.hover + self.mention) * (1.0 - self.in_bubble) <= 0.0 {
                    return vec4(0.0);
                }
                let mut fill_color = self.color;
                let mut fill_color_hover = self.color_hover;
                if self.mention > 0.5 {
                    fill_color = self.color_mention;
                    fill_color_hover = self.color_mention_hover;
                }
                let with_hover = mix(
                    fill_color,
                    fill_color_hover,
                    self.hover
                );

                let sdf = Sdf2d.viewport(self.pos * self.rect_size);

                // A mention's background covers the full width, while other backgrounds are inset.
                let inset = self.border_inset * (1.0 - self.mention);

                // draw bg
                sdf.box(
                    inset.x,
                    inset.y,
                    self.rect_size.x - (inset.x + inset.z),
                    self.rect_size.y - (inset.y + inset.w),
                    self.border_radius
                );
                sdf.fill_keep(with_hover);

                // draw the left vertical line
                sdf.rect(inset.x, 0., self.mentions_bar_width, self.rect_size.y);
                sdf.intersect(); // clip it to the bg's rounded corners
                sdf.fill(self.mentions_bar_color * self.mention);

                return sdf.result;
            }
        }

        animator: Animator{
            bg_hover: {
                default: @off
                off: AnimatorState{
                    redraw: true,
                    from: { all: Snap }
                    apply: { draw_bg: {hover: 0.0} }
                }
                on: AnimatorState{
                    redraw: true,
                    from: { all: Snap }
                    apply: { draw_bg: {hover: 1.0} }
                }
            }
        }

        // A preview of the earlier message that this message was in reply to.
        replied_to_message := LazyView {
            template: mod.widgets.RepliedToMessage {
                visible: true
                flow: Down
                margin: Inset{ bottom: 0, top: 10 }
                // The left bar hangs down to 4px above the sender's avatar.
                left_bar_overhang: 3.5
                preview_content +: {
                    margin +: { left: 20 }
                    // Lines up the reply's text with this message's text.
                    padding +: { left: 32.5 }
                }
            }
        }

        // The sender's avatar and username, which a condensed message hides.
        header := View {
            width: Fill,
            height: Fit
            flow: Right,
            padding: Inset{left: 8, right: 10},

            avatar_box := View {
                width: Fit, height: Fit
                // Centered over the timestamp column below it.
                margin: Inset{top: 7.5, bottom: 6.1, left: 4, right: 12}
                flow: Overlay
                align: Align{x: 1.0, y: 0.0}
                avatar := Avatar { width: 42, height: 42 }
                verification_badge := UserVerificationBadge { }
            }
            username := UsernameLabel {
                margin: Inset{top: 20.0, right: 10.0} // centers it on the avatar
                text: "<Username not available>"
            }
        }

        body := View {
            width: Fill,
            height: Fit
            // Aligns the timestamp with the baseline of the content's first line
            flow: Flow.Right{row_align: RowAlign.Baseline},
            padding: Inset{top: 0, bottom: 7.5, left: 8, right: 10},
            // The box behind a spoiler or code sticks out of the content's first line a bit.
            clip_y: false

            profile := View {
                align: Align{x: 0.5, y: 0.0} // centered horizontally, top aligned
                width: 50.0,
                height: Fit,
                margin: Inset{right: 8}
                flow: Down,
                // The pinned badge hangs a little below this column.
                clip_y: false
                timestamp := Timestamp { }
                pinned_badge := PinnedBadge { }
                edited_indicator := LazyView { template: EditedIndicator { visible: true } }
                message_shield := MessageShield { }
                tsp_sign_indicator := TspSignIndicator { }
            }

            content := View {
                width: Fill,
                height: Fit
                flow: Down,
                padding: 0.0
                clip_y: false

                message := HtmlOrPlaintext { limits_line_width: true }
                link_preview_view := mod.widgets.LinkPreview {}
                download_section := LazyView { template: mod.widgets.MessageDownloadSection { visible: true } }
                message_footer := mod.widgets.MessageFooter {}
                thread_root_summary := LazyView { template: mod.widgets.ThreadRootSummary { visible: true } }
            }
        }
    }

    // The view used for a condensed message that came right after another message
    // from the same sender, and thus doesn't need to display the sender's profile again.
    mod.widgets.CondensedMessage = mod.widgets.Message {
        padding: Inset{ top: 2.0, bottom: 2.0 }
        replied_to_message +: { template +: {
            left_bar_overhang: 0.0
            reply_left_bar +: { draw_bg +: { arc_radius: 5.0 } }
            preview_content +: {
                margin: Inset{ left: 55, bottom: 5.0 }
                padding +: { left: 22 }
            }
        } }
        header +: { visible: false }
        body +: {
            padding: Inset{ top: 2.5, bottom: 2.5, left: 8.0, right: 10.0 },
        }
    }

    // The image of an image message or a sticker.
    let MessageImage = TextOrImage {
        // The same spacing as timestamps in other text-based messages
        image_view +: { baseline: Baseline.At(13.57) }
        hidden_view +: { template +: { baseline: Baseline.At(13.57) } }
    }

    // The view used for each static image-based message event in a room's timeline.
    // This excludes stickers and other animated GIFs, video clips, audio clips, etc.
    mod.widgets.ImageMessage = mod.widgets.Message {
        // The buttons of an image that can't be shown aren't blue like the ones beneath a message.
        transfer_icon_color: (COLOR_TEXT_BODY)
        body +: {
            content +: {
                message := View {
                    width: Fill, height: Fit,
                    flow: Down,
                    clip_y: false
                    caption_view := View {
                        visible: false,
                        width: Fill, height: Fit,
                        margin: Inset{ bottom: 5.0 }
                        clip_y: false
                        caption := HtmlOrPlaintext { limits_line_width: true }
                    }
                    image := MessageImage {}
                }
            }

        }
    }

    // The view used for a condensed image message that came right after another message
    // from the same sender, and thus doesn't need to display the sender's profile again.
    // This excludes stickers and other animated GIFs, video clips, audio clips, etc.
    mod.widgets.CondensedImageMessage = mod.widgets.CondensedMessage {
        // The buttons of an image that can't be shown aren't blue like the ones beneath a message.
        transfer_icon_color: (COLOR_TEXT_BODY)
        body +: {
            content +: {
                message := View {
                    width: Fill, height: Fit,
                    flow: Down,
                    clip_y: false
                    caption_view := View {
                        visible: false,
                        width: Fill, height: Fit,
                        margin: Inset{ bottom: 5.0 }
                        clip_y: false
                        caption := HtmlOrPlaintext { limits_line_width: true }
                    }
                    image := MessageImage {}
                }
            }
        }
    }

    // The view used for a poll, which the user can vote in right within the timeline.
    mod.widgets.PollMessage = mod.widgets.Message {
        body +: { content +: {
            message := PollView {}
        } }
    }

    // The condensed version of `PollMessage`.
    mod.widgets.CondensedPollMessage = mod.widgets.CondensedMessage {
        body +: { content +: {
            message := PollView {}
        } }
    }

    // The view used for a notice message, which is sent by an automated bot,
    // so we show it in a different font color.
    mod.widgets.NoticeMessage = mod.widgets.Message {
        header +: { username +: { draw_text +: { color: (COLOR_MESSAGE_NOTICE_TEXT) } } }
        body +: { content +: { message +: {
            html_view +: { html +: {
                font_color: (COLOR_MESSAGE_NOTICE_TEXT)
                draw_block +: { quote_fg_color: (COLOR_MESSAGE_NOTICE_TEXT) }
            } }
            plaintext_view +: { pt_label +: { draw_text +: { color: (COLOR_MESSAGE_NOTICE_TEXT) } } }
        } } }
    }

    // The condensed version of `NoticeMessage`.
    mod.widgets.CondensedNoticeMessage = mod.widgets.CondensedMessage {
        body +: { content +: { message +: {
            html_view +: { html +: {
                font_color: (COLOR_MESSAGE_NOTICE_TEXT)
                draw_block +: { quote_fg_color: (COLOR_MESSAGE_NOTICE_TEXT) }
            } }
            plaintext_view +: { pt_label +: { draw_text +: { color: (COLOR_MESSAGE_NOTICE_TEXT) } } }
        } } }
    }

    // The view used for a server notice, which always has the same red header.
    mod.widgets.ServerNoticeMessage = mod.widgets.Message {
        header +: {
            avatar_box +: { avatar +: { text_view +: { draw_bg.color: (COLOR_BG_DANGER_RED_SOLID), text +: { text: "⚠" } } } }
            username +: {
                draw_text +: { color: (COLOR_FG_DANGER_RED) }
                text: "Server notice"
            }
        }
        body +: { content +: { message +: { html_view +: { html +: {
            font_color: (COLOR_FG_DANGER_RED)
            draw_text +: { color: (COLOR_FG_DANGER_RED) }
            draw_block +: {
                line_color: (COLOR_FG_DANGER_RED)
                quote_fg_color: (COLOR_FG_DANGER_RED)
            }
        } } } } }
    }

    // The view used for a redacted (deleted) message, which has a smaller font size.
    mod.widgets.RedactedMessage = mod.widgets.Message {
        body +: { content +: { message +: { html_view +: { html +: {
            font_size: (REDACTED_MESSAGE_FONT_SIZE)
            text_style_normal +: { font_size: (REDACTED_MESSAGE_FONT_SIZE) }
            text_style_italic +: { font_size: (REDACTED_MESSAGE_FONT_SIZE) }
            text_style_bold +: { font_size: (REDACTED_MESSAGE_FONT_SIZE) }
            text_style_bold_italic +: { font_size: (REDACTED_MESSAGE_FONT_SIZE) }
            text_style_fixed +: { font_size: (REDACTED_MESSAGE_FONT_SIZE) }
        } } } } }
    }

    // The condensed version of `RedactedMessage`.
    mod.widgets.CondensedRedactedMessage = mod.widgets.CondensedMessage {
        body +: { content +: { message +: { html_view +: { html +: {
            font_size: (REDACTED_MESSAGE_FONT_SIZE)
            text_style_normal +: { font_size: (REDACTED_MESSAGE_FONT_SIZE) }
            text_style_italic +: { font_size: (REDACTED_MESSAGE_FONT_SIZE) }
            text_style_bold +: { font_size: (REDACTED_MESSAGE_FONT_SIZE) }
            text_style_bold_italic +: { font_size: (REDACTED_MESSAGE_FONT_SIZE) }
            text_style_fixed +: { font_size: (REDACTED_MESSAGE_FONT_SIZE) }
        } } } } }
    }

    // A deleted message that's the first item of an expanded group, under that group's header.
    mod.widgets.GroupStartRedactedMessage = View {
        width: Fill,
        height: Fit,
        flow: Down,

        group_header := mod.widgets.StateEventGroupHeader {}
        first_event := mod.widgets.RedactedMessage {}
    }

    // A deleted message that's the last item of an expanded group,
    // above the line with a button to collapse that group.
    mod.widgets.GroupEndRedactedMessage = View {
        width: Fill,
        height: Fit,
        flow: Down,
        margin: Inset{bottom: 4.0}

        last_event := mod.widgets.RedactedMessage {}
        collapse_line := mod.widgets.GroupToggleLine {}
    }

    // The condensed version of `GroupEndRedactedMessage`.
    mod.widgets.GroupEndCondensedRedactedMessage = mod.widgets.GroupEndRedactedMessage {
        last_event := mod.widgets.CondensedRedactedMessage {}
    }

    // In a message with large emoji, a spoiler's reason still looks like it does in any other message.
    let LargeEmojiSpoilerReason = theme.font_italic {
        font_size: (MESSAGE_FONT_SIZE), line_spacing: (MESSAGE_TEXT_LINE_SPACING)
    }

    // The text of a message that only contains a few emoji, in a larger font.
    // `EMOJI_TEXT` draws every emoji in color, even the few that the regular font has in black.
    mod.widgets.LargeEmojiText = HtmlOrPlaintext {
        limits_line_width: true
        html_view +: { html +: {
            font_size: (LARGE_EMOJI_FONT_SIZE)
            text_style_normal: EMOJI_TEXT { font_size: (LARGE_EMOJI_FONT_SIZE) }
            text_style_italic: EMOJI_TEXT { font_size: (LARGE_EMOJI_FONT_SIZE) }
            text_style_bold: EMOJI_TEXT { font_size: (LARGE_EMOJI_FONT_SIZE) }
            text_style_bold_italic: EMOJI_TEXT { font_size: (LARGE_EMOJI_FONT_SIZE) }
            text_style_fixed: EMOJI_TEXT { font_size: (LARGE_EMOJI_FONT_SIZE) }
            font +: { spoiler_reason_text_style: LargeEmojiSpoilerReason {} }
            span +: { spoiler_reason_text_style: LargeEmojiSpoilerReason {} }
        } }
        plaintext_view +: { pt_label +: { draw_text +: {
            text_style: EMOJI_TEXT { font_size: (LARGE_EMOJI_FONT_SIZE) }
        } } }
    }

    // The view used for a text message that only contains a few emoji.
    mod.widgets.EmojiMessage = mod.widgets.Message {
        body +: { content +: { message := mod.widgets.LargeEmojiText {} } }
    }

    // The condensed version of `EmojiMessage`.
    mod.widgets.CondensedEmojiMessage = mod.widgets.CondensedMessage {
        body +: { content +: { message := mod.widgets.LargeEmojiText {} } }
    }


    // Says that more messages are being loaded, at the top or bottom of the timeline.
    mod.widgets.LoadingMessagesLabel = Label {
        width: Fill,
        height: Fit,
        align: Align{x: 0.5, y: 0.5},
        flow: Flow.Right { wrap: true },
        padding: Inset{ top: 10.0, bottom: 7.0, left: 15.0, right: 15.0 }
        draw_text +: {
            text_style: MESSAGE_TEXT_STYLE { font_size: 10 },
            color: (TIMESTAMP_TEXT_COLOR)
            shrink_to_fit: true
        }
    }

    // The top space is used to display a loading message while the room is being paginated.
    mod.widgets.TopSpace = SolidView {
        visible: false,
        width: Fill,
        height: Fit,
        // Our background also shows behind the round corners of the strip with the pinned messages.
        margin: Inset{top: #(-STRIP_CORNER_HEIGHT)}
        align: Align{x: 0.5, y: 0}
        flow: Down,
        show_bg: true,
        draw_bg.color: (COLOR_TIMELINE_LOADING_BG), // mostly opaque light green

        label := mod.widgets.LoadingMessagesLabel {
            text: #(LOADING_TEXT)
        }
    }

    mod.widgets.Timeline = View {
        width: Fill,
        height: Fill,
        align: Align{x: 0.5, y: 0.0} // center horizontally, align to top vertically
        flow: Overlay,
        new_batch: true
        // What's at the top also shows behind the round corners of the strip with the pinned messages above us.
        // So instead of us, and of the list and the layer in us, the view around us and that strip does the clipping.
        clip_y: false

        // The glow that the room info strip is shown in. It's beneath the list so that it doesn't cover the scroll bar,
        // and in its own batch so that the typing notice's glow can't be drawn together with it.
        View {
            width: Fill, height: Fill,
            align: Align{y: 1.0}
            new_batch: true
            input_bar_glow := mod.widgets.InputBarGlow { }
        }

        list := PortalList {
            height: Fill,
            width: Fill
            flow: Down
            clip_y: false
            scroll_bar: ListScrollBar {}

            auto_tail: true, // set to `true` to lock the view to the last item.
            keep_end_on_resize: true,
            align_top_when_empty: false, // a few messages sit at the bottom, right above the room info strip
            // `draw_walk()` turns this on once the timeline is fully paginated;
            // before that, reaching the top back-paginates instead of bouncing.
            bounce_at_start: false,
            bounce_at_end: true,
            // RoomScreen checks for scroll position changes itself after drawing the list.
            emit_scroll_actions: false,
            // Prefetch older history shortly before the user actually hits the top.
            reached_start_margin: 2,
            keep_nearby_items: true,
            // TODO: enable `reuse_items: true` once Makepad's Html/TextFlow widget
            //   properly resets all internal state during `script_apply(Reload)`.
            //   Currently, stale TextFlow layout state (particularly related to
            //   list items) leaks through when a widget is recycled, causing
            //   excessive whitespace in HTML messages with `<ul>`/`<ol>` lists.

            // Below, we must place all of the possible templates (views) that can be used in the portal list.
            Message := mod.widgets.Message {}
            CondensedMessage := mod.widgets.CondensedMessage {}
            EmojiMessage := mod.widgets.EmojiMessage {}
            CondensedEmojiMessage := mod.widgets.CondensedEmojiMessage {}
            ImageMessage := mod.widgets.ImageMessage {}
            CondensedImageMessage := mod.widgets.CondensedImageMessage {}
            PollMessage := mod.widgets.PollMessage {}
            CondensedPollMessage := mod.widgets.CondensedPollMessage {}
            NoticeMessage := mod.widgets.NoticeMessage {}
            CondensedNoticeMessage := mod.widgets.CondensedNoticeMessage {}
            ServerNoticeMessage := mod.widgets.ServerNoticeMessage {}
            RedactedMessage := mod.widgets.RedactedMessage {}
            CondensedRedactedMessage := mod.widgets.CondensedRedactedMessage {}
            GroupStartRedactedMessage := mod.widgets.GroupStartRedactedMessage {}
            GroupEndRedactedMessage := mod.widgets.GroupEndRedactedMessage {}
            GroupEndCondensedRedactedMessage := mod.widgets.GroupEndCondensedRedactedMessage {}
            SmallStateEventItem := mod.widgets.SmallStateEventItem {}
            GroupSummaryItem := mod.widgets.GroupSummaryItem {}
            RoomCreationItem := mod.widgets.RoomCreationItem {}
            ZeroHeightItem := mod.widgets.ZeroHeightItem {}
            DateDivider := mod.widgets.DateDivider {}
            ReadMarker := mod.widgets.ReadMarker {}
            // Comes after the last message while we keep the user's place, if there are newer messages that aren't shown yet.
            NewerMessagesNotice := mod.widgets.LoadingMessagesLabel {}
            // The empty space at the end, which is where the room info strip and the typing notice go.
            BottomSpace := View { width: Fill, height: #(INPUT_BAR_GLOW_HEIGHT) }
        }

        // When other users in the room are typing, a typing notice takes the place of the room info strip.
        // It's always at the bottom of the timeline, so it can also be seen while the list is scrolled up.
        View {
            width: Fill, height: Fill,
            flow: Overlay,
            align: Align{y: 1.0}
            room_info_strip := RoomInfoStrip { }
            typing_notice := TypingNotice { }
        }

        // The top space is displayed as an overlay at the top of the timeline.
        top_space := mod.widgets.TopSpace { }

        // The action bar of the message that the mouse hovers over floats over the list, the typing notice, and the top space,
        // beneath the overlays below, and so does the icon beside a message that's being swiped.
        action_bar_layer := mod.widgets.MessageActionBarLayer { clip_y: false }

        // A jump to bottom button (with an unread message badge) that is shown
        // when the timeline is more than a screen away from the bottom.
        jump_to_bottom_button := JumpToBottomButton { }
        // At the top, the pills that jump to messages that mention the user and to the first unread message.
        unread_pills := mod.widgets.UnreadPills { }
    }


    mod.widgets.RoomScreen = #(RoomScreen::register_widget(vm)) {
        width: Fill, height: Fill,
        cursor: MouseCursor.Default,
        flow: Down,
        spacing: 0.0

        room_actions := mod.widgets.RoomActionBar {}

        // We shrink above the soft keyboard while one of our text inputs has the key focus.
        keyboard_view := KeyboardView {
            keyboard_resize: true

            room_screen_wrapper := mod.widgets.InputBarGlowBackground {
                flow: Overlay,

                restore_status_view := RestoreStatusView {}

                timeline_and_input_bar := View {
                    width: Fill, height: Fill,
                    flow: Down,

                    // First, display the timeline of all messages/events,
                    // surrounded by any of this room's panes that are docked around it.
                    room_pane_dock := mod.widgets.RoomPaneDock {
                        body +: { mid +: { center +: {
                            flow: Overlay
                            View {
                                width: Fill, height: Fill,
                                flow: Down,
                                // The space that the strip with the pinned messages takes up, unless it's minimized.
                                pinned_messages_space := View { width: Fill, height: 0 }
                                timeline := mod.widgets.Timeline { }
                            }
                            pinned_messages_strip := mod.widgets.PinnedMessagesStrip { }
                        }}}
                    }

                    room_input_bar := RoomInputBar { }
                }

                // Note: here, we're within a View that has an Overlay flow,
                // so the order that we define the below views determines which one is on top.

                // The user profile sliding pane should be displayed on top of other "static" subviews
                // (on top of all other views that are always visible).
                user_profile_sliding_pane := mod.widgets.UserProfileSlidingPane { }

                // The loading pane appears while the user is waiting for something in the room screen
                // to finish loading, e.g., when loading an older replied-to message.
                loading_pane := LoadingPane { }

                // The popup menu for uploading/sending other content to this room,
                // which is controlled by actions from the RoomInputBar.
                room_input_popup_menu := RoomInputPopupMenu { }
            }
        }
    }
}

/// What the user last did with a timeline, which decides whether they've seen what's on screen once it stops moving.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum TimelineInput {
    /// Nothing that counts, e.g., they haven't scrolled far enough yet.
    #[default]
    None,
    /// They pressed on it, which only counts once it turns out to be a tap or a scroll.
    Press,
    /// They tapped or clicked on it, or did something else that means that they've seen what's on screen.
    Tap,
    ScrollUp,
    ScrollDown,
}

/// Tracks when the user has seen a timeline event, for sending read receipts.
///
/// A short timer starts upon direct user interaction with the timeline,
/// and starts over for as long as the timeline keeps moving or the user holds on to it.
/// When the timer fires, receipts are sent for the visible events,
/// unless the user was scrolling up towards earlier/older messages, or only went back down a bit after that.
#[derive(Default)]
struct ReadReceiptState {
    timer: Timer,
    /// Whether the user still has a finger on the timeline, or on the trackpad they're scrolling it with.
    ///
    /// They aren't done scrolling until they lift it, no matter how long they pause. It's the same for a mouse button.
    is_held: bool,
    last_input: TimelineInput,
    /// The timeline's `user_scroll_travel` where the user could last have turned around.
    ///
    /// They have to scroll a bit further from there before it counts. Otherwise, a finger
    /// that slips as it's lifted off the screen would count as having scrolled the other way.
    turning_point: f64,
    /// The first message that was on screen before the user scrolled up, and where it started.
    ///
    /// Until they're back down past that or at the very bottom, they're still looking at earlier messages.
    scrolled_up_from: Option<(OwnedEventId, f64)>,
    /// The timeline's `user_scroll_travel` when we last sampled it.
    last_user_scroll_travel: f64,
    /// The timeline's first item and its scroll offset when it was last drawn.
    last_drawn_position: (usize, f64),
    /// When that position last changed.
    last_moved_at: Option<Instant>,
}

impl ReadReceiptState {
    /// Returns whether the timer is running, i.e., the user's latest interaction with the timeline isn't over yet.
    fn is_pending(&self) -> bool {
        !self.timer.is_empty()
    }

    /// Starts the timer, or starts it over if it's already running.
    fn start_timer(&mut self, cx: &mut Cx) {
        cx.stop_timer(self.timer);
        self.timer = cx.start_timeout(READ_RECEIPT_SEND_DELAY);
    }

    /// Call this when the user presses on the timeline or starts to scroll it, before the timeline handles that.
    fn on_input(&mut self, input: TimelineInput, portal_list: &PortalListRef) {
        // Until the timeline comes to rest, this is still part of the last scroll, e.g., a press that stops it.
        if self.is_pending() && self.last_input != TimelineInput::None {
            return;
        }
        self.last_input = input;
        if input == TimelineInput::Press {
            self.turning_point = portal_list.user_scroll_travel();
        }
    }

    /// Call this when the user lets go of the timeline, e.g., by lifting their finger off the screen.
    fn on_let_go(&mut self, cx: &mut Cx) {
        if !std::mem::take(&mut self.is_held) {
            return;
        }
        if self.last_input == TimelineInput::Press {
            self.on_tap(cx);
        } else if self.is_pending() {
            // The timeline may keep moving from here.
            self.start_timer(cx);
        }
    }

    /// Call this when the user taps on the timeline, or does something else that means that they've seen what's on screen.
    fn on_tap(&mut self, cx: &mut Cx) {
        self.last_input = TimelineInput::Tap;
        self.start_timer(cx);
    }

    /// Cancels any pending read receipt send.
    fn cancel_timer(&mut self, cx: &mut Cx) {
        cx.stop_timer(self.timer);
        self.clear();
    }

    /// Forgets a pending read receipt send, but doesn't stop the timer.
    fn clear(&mut self) {
        self.timer = Timer::empty();
        self.is_held = false;
        self.last_input = TimelineInput::None;
        self.turning_point = self.last_user_scroll_travel;
        self.scrolled_up_from = None;
    }

    /// Returns whether the timeline is at the very bottom or further down than where the user scrolled up from, if they did.
    fn is_back_down(&self, portal_list: &PortalListRef, tl: Option<&TimelineUiState>) -> bool {
        let Some((event_id, old_start)) = &self.scrolled_up_from else { return true };
        portal_list.is_at_end()
            || tl.and_then(|tl| index_of_event(&tl.items, event_id, tl.items.len(), usize::MAX))
                .and_then(|index| portal_list.item_start(index))
                .is_some_and(|start| start < old_start - TURN_AROUND_DISTANCE)
    }

    /// Updates which way the user last scrolled. Returns whether they scrolled at all since the last time.
    fn update_scroll_direction(&mut self, portal_list: &PortalListRef, tl: Option<&TimelineUiState>) -> bool {
        let travel = portal_list.user_scroll_travel();
        if travel == std::mem::replace(&mut self.last_user_scroll_travel, travel) {
            return false;
        }
        let distance = travel - self.turning_point;
        let (is_going_on, min_distance) = match self.last_input {
            TimelineInput::ScrollUp => (distance > 0.0, TURN_AROUND_DISTANCE),
            // After they pulled the timeline past its end, letting it go back there doesn't scroll it up.
            TimelineInput::ScrollDown => (distance < 0.0 || portal_list.is_at_end(), TURN_AROUND_DISTANCE),
            _ => (false, TAP_COUNT_DISTANCE),
        };
        if is_going_on {
            self.turning_point = travel;
        } else if distance.abs() > min_distance {
            self.turning_point = travel;
            if distance < 0.0 {
                self.last_input = TimelineInput::ScrollDown;
            } else {
                self.last_input = TimelineInput::ScrollUp;
                if self.is_back_down(portal_list, tl) {
                    // The timeline has already moved up by this distance.
                    self.scrolled_up_from = tl.and_then(|tl| (portal_list.first_id()..tl.items.len()).find_map(|index| {
                        let event_id = tl.items.get(index)?.as_event()?.event_id()?;
                        Some((event_id.to_owned(), portal_list.item_start(index)? - distance))
                    }));
                }
            }
        }
        true
    }

    /// Reacts to the timeline having scrolled since it was last drawn,
    /// based on whether the user caused the movement and in which direction.
    ///
    /// Returns whether the user scrolled down.
    fn handle_scroll(&mut self, cx: &mut Cx, portal_list: &PortalListRef, tl: Option<&TimelineUiState>) -> bool {
        let did_user_scroll = self.update_scroll_direction(portal_list, tl);
        let position = (portal_list.first_id(), portal_list.scroll_position());
        let has_moved = position != std::mem::replace(&mut self.last_drawn_position, position);
        if has_moved {
            self.last_moved_at = Some(Instant::now());
        }
        // If this movement wasn't from a user interaction, e.g., because the timeline keeps moving after they let go,
        // restart the timer unless we're at the bottom of a room where new messages are being appended.
        if did_user_scroll || (has_moved && self.is_pending() && !portal_list.is_at_end()) {
            self.start_timer(cx);
        }
        has_moved
            && self.is_pending()
            && self.last_input == TimelineInput::ScrollDown
            && portal_list.is_smooth_scrolling().is_none()
    }

    /// Returns whether the timeline has been still for long enough that the user has seen what's on screen.
    fn is_timeline_at_rest(&self) -> bool {
        self.last_moved_at.is_none_or(|at| at.elapsed().as_secs_f64() >= READ_RECEIPT_SEND_DELAY)
    }

    /// If the given event is from our timer, returns whether read receipts should be sent for the currently-visible events.
    fn handle_timer(&mut self, cx: &mut Cx, event: &Event, portal_list: &PortalListRef, tl: Option<&TimelineUiState>) -> Option<bool> {
        self.timer.is_event(event)?;
        self.timer = Timer::empty();
        if self.is_held {
            self.start_timer(cx);
            return None;
        }
        self.update_scroll_direction(portal_list, tl);
        let should_send = match self.last_input {
            TimelineInput::None | TimelineInput::Press => false,
            TimelineInput::Tap => true,
            // Scrolling up to earlier messages doesn't mean the user read them!
            // they might've just been scrolling up to find an old message quickly.
            TimelineInput::ScrollUp => false,
            // If they only went back down a bit after that, they're still looking at those.
            TimelineInput::ScrollDown => self.is_back_down(portal_list, tl),
        };
        // The next scroll starts from here, but ones that were too small to count add up.
        if self.last_input != TimelineInput::None {
            self.clear();
        }
        Some(should_send)
    }

    /// Reads the last user scroll travel when a new timeline is first shown.
    fn on_timeline_shown(&mut self, portal_list: &PortalListRef) {
        self.last_user_scroll_travel = portal_list.user_scroll_travel();
        self.turning_point = self.last_user_scroll_travel;
    }
}


/// Returns the user's display name in the given room, falling back to their user ID.
pub fn display_name_or_user_id(cx: &mut Cx, room_id: &OwnedRoomId, user_id: OwnedUserId) -> String {
    user_profile_cache::get_user_display_name_for_room(cx, user_id.clone(), Some(room_id), false)
        .into_option()
        .unwrap_or_else(|| user_id.to_string())
}

/// The main widget that displays a single Matrix room.
#[derive(Script, Widget)]
pub struct RoomScreen {
    #[deref] view: View,

    /// The name and ID of the currently-shown room, if any.
    #[rust] room_name_id: Option<RoomNameId>,
    /// The timeline currently displayed by this RoomScreen, if any.
    #[rust] timeline_kind: Option<TimelineKind>,
    /// The persistent UI-relevant states for the room that this widget is currently displaying.
    #[rust] tl_state: Option<TimelineUiState>,
    /// The timeline whose items our timeline list holds.
    #[rust] drawn_timeline_kind: Option<TimelineKind>,
    /// The set of pinned events in this room.
    #[rust] pinned_events: Vec<OwnedEventId>,
    /// Whether this room has been successfully loaded (received from the homeserver).
    #[rust] is_loaded: bool,
    /// Whether or not all rooms have been loaded (received from the homeserver).
    #[rust] all_rooms_loaded: bool,
    /// Our membership in this room if we aren't in it (anymore),
    /// in which case we show the timeline that we have but don't let the user do anything in it.
    #[rust] not_joined: Option<RoomMembership>,
    /// What the user had typed in a room that we just rejoined, to put into that room's new timeline.
    #[rust] rejoin_input_bar_state: Option<RoomInputBarState>,
    /// Whether this screen was revealed beneath another view due to a swipe gesture,
    /// in which case it doesn't yet count as having opened that room (for marking it as read).
    #[rust] is_revealed_by_swipe: bool,
    /// A flag to set key focus for the text input after it has been drawn.
    #[rust] focus_input_bar_on_show: bool,
    /// Whether to start the read receipt timer as if from user input once the timeline is drawn with items,
    /// since a notification tap opened it, or since the receipts had to wait (see [`KeptPlace::holds_read_receipts()`]).
    #[rust] start_read_receipt_timer_on_draw: bool,
    /// The unread message that the user is jumping to, until we've scrolled to it.
    #[rust] unread_target: Option<UnreadTarget>,
    /// The last message that the user has read, while we're searching for the first unread one after it.
    #[rust] first_unread_search: Option<OwnedEventId>,
    /// Whether a search for an unread message has loaded everything, and ends once we hear what's unread now.
    #[rust] is_awaiting_unreads: bool,
    /// The timeline's `user_scroll_travel()` as of the last event, to tell which way the user scrolls.
    #[rust] last_scroll_travel: f64,
    #[rust] cached_refs: Option<RoomScreenWidgetRefs>,
    /// Decides when to send read receipts; see [`ReadReceiptState`].
    #[rust] read_receipt_state: ReadReceiptState,
    /// The user whose read receipt we're currently waiting to jump to, if any.
    /// This lets us ignore a response that arrives after the user gave up on it.
    #[rust] pending_read_receipt_jump: Option<OwnedUserId>,
    /// A jump that's waiting for the timeline to be drawn with its latest items.
    #[rust] deferred_jump: Option<DeferredJump>,
    /// Goes off once we should try again to load back to the user's place (see [`KeptPlace`]).
    #[rust] retry_timer: Timer,
    /// The reaction that the user just sent, which we scroll into view once the timeline shows it.
    #[rust] reaction_to_reveal: Option<ReactionToReveal>,
}

/// Cached references to RoomScreen child widgets used in every event handler.
#[derive(Clone)]
struct RoomScreenWidgetRefs {
    portal_list: PortalListRef,
    user_profile_sliding_pane: UserProfileSlidingPaneRef,
    loading_pane: LoadingPaneRef,
    room_input_popup_menu: RoomInputPopupMenuRef,
    top_space: ViewRef,
    jump_to_bottom_button: JumpToBottomButtonRef,
    unread_pills: UnreadPillsRef,
    pinned_messages_strip: PinnedMessagesStripRef,
    pinned_messages_space: ViewRef,
    room_input_bar: RoomInputBarRef,
    input_bar_glow: ViewRef,
    background: ViewRef,
    room_info_strip: RoomInfoStripRef,
    typing_notice: TypingNoticeRef,
}

impl Drop for RoomScreen {
    fn drop(&mut self) {
        // This ensures that the `TimelineUiState` instance owned by this room is *always* returned
        // back to the timeline state store, which ensures that its UI state(s) are not lost
        // and that other RoomScreen instances can show this room in the future.
        // RoomScreen will be dropped whenever its widget instance is destroyed, e.g.,
        // when a Tab is closed or the app is resized to a different AdaptiveView layout.
        self.hide_timeline();
    }
}

impl ScriptHook for RoomScreen {
    fn on_after_reload(&mut self, vm: &mut ScriptVm) {
        // A script reload changes the RoomScreen's children; invalidate the ones we cached.
        self.cached_refs = None;
        vm.with_cx_mut(|cx| {
            // The reapply also resets the RoomInputBar, so we need to re-update its state.
            if self.tl_state.is_some() || self.not_joined.is_some() {
                self.update_input_bar_mode(cx);
            }
            if let Some(tl_state) = self.tl_state.as_ref() {
                // Restore the send button's flag, colors, and encryption state too.
                self.view.room_input_bar(cx, ids!(room_input_bar))
                    .update_encryption_state(cx, tl_state.is_encrypted);
                self.view.redraw(cx);
            }
        });
    }
}

impl Widget for RoomScreen {
    // Handle events and actions for the RoomScreen widget and its inner Timeline view.
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        // Skip event handling if this RoomScreen is uninitialized (a background dock tab after dock restore).
        if self.tl_state.is_none() && self.room_name_id.is_none() {
            return;
        }

        // If the user presses or types anything before we've focused our input bar, we don't steal their focus.
        if self.focus_input_bar_on_show
            && (matches!(event, Event::MouseDown(_) | Event::KeyDown(_) | Event::TextInput(_))
                || matches!(event, Event::TouchUpdate(e) if e.touches.iter().any(|t| matches!(t.state, TouchState::Start))))
        {
            self.focus_input_bar_on_show = false;
        }

        // Our input bar can still have the key focus while another screen covers us, e.g., one that a notification opened,
        // but nothing that the user types there should end up in this room.
        if matches!(event, Event::KeyDown(_) | Event::TextInput(_))
            && let Some(app_state) = scope.data.get::<AppState>()
            && !app_state.visible_screens(cx).iter().any(|screen| screen.timeline_kind() == self.timeline_kind)
        {
            return;
        }

        let room_screen_widget_uid = self.widget_uid();
        let RoomScreenWidgetRefs {
            portal_list,
            user_profile_sliding_pane,
            loading_pane,
            room_input_popup_menu,
            jump_to_bottom_button,
            unread_pills,
            pinned_messages_strip,
            room_info_strip,
            ..
        } = self.cached_widget_refs(cx);

        let is_pane_shown = loading_pane.is_currently_shown(cx)
            || user_profile_sliding_pane.is_currently_shown(cx);
        let is_popup_menu_open = room_input_popup_menu.is_open();

        let was_held = self.read_receipt_state.is_held;
        match event {
            Event::MouseUp(_) => self.read_receipt_state.on_let_go(cx),
            // The mouse only moves freely once the user's fingers aren't scrolling anymore, even if nothing else told us so.
            Event::MouseMove(_) if cx.fingers.first_mouse_button.is_none() => self.read_receipt_state.on_let_go(cx),
            // `Began` comes again once fingers that only rested on the trackpad are lifted.
            Event::Scroll(e) if !matches!(e.phase, ScrollPhase::Changed | ScrollPhase::Touched) => self.read_receipt_state.on_let_go(cx),
            Event::TouchUpdate(e) => match e.touches.first().map(|t| t.state) {
                Some(TouchState::Stop) => self.read_receipt_state.on_let_go(cx),
                Some(TouchState::Cancel) => {
                    // The system took the touch over, so it's no tap.
                    if self.read_receipt_state.last_input == TimelineInput::Press {
                        self.read_receipt_state.last_input = TimelineInput::None;
                    }
                    self.read_receipt_state.on_let_go(cx);
                }
                _ => {}
            },
            _ => {}
        }
        // Only direct interaction with the timeline itself can send a read receipt;
        // the direction of any scrolling gets checked later via `user_scroll_travel()`.
        let interaction_pos = match event {
            Event::MouseDown(e) => Some(e.abs),
            Event::Scroll(e) => match e.phase {
                ScrollPhase::None => e.scroll.y != 0.0,
                ScrollPhase::Began => !was_held,
                ScrollPhase::Changed => true,
                // The timeline only keeps moving on its own now.
                _ => false,
            }.then_some(e.abs),
            Event::TouchUpdate(e) => e.touches.first()
                .filter(|t| matches!(t.state, TouchState::Start))
                .map(|t| t.abs),
            _ => None,
        };
        if interaction_pos.is_some_and(|pos| portal_list.area().rect(cx).contains(pos))
            // Interactions aimed at one of our own panes don't count, nor do those aimed
            // at an app-level overlay (modals and menus block scrolling while open).
            && !is_pane_shown
            && !is_popup_menu_open
            && cx.is_scrolling_allowed_within(&portal_list.area())
        {
            // Fingers that only rest on the trackpad don't tell us whether the user has seen anything.
            let is_resting = matches!(event, Event::Scroll(e) if e.scroll.y == 0.0);
            if !is_resting && self.read_receipt_state.is_timeline_at_rest() && let Some(tl) = self.tl_state.as_mut() {
                tl.unread_jumps.mark_on_screen_as_seen();
            }
            match event {
                // These fingers are still on the trackpad.
                Event::Scroll(_) if self.read_receipt_state.is_held => {}
                // We only know which way the user scrolled once the timeline has handled this.
                Event::Scroll(e) => {
                    self.read_receipt_state.on_input(TimelineInput::None, &portal_list);
                    // There's nothing to hold on a mouse wheel, and some platforms don't tell us when fingers are lifted off a trackpad.
                    if e.phase == ScrollPhase::None {
                        self.read_receipt_state.start_timer(cx);
                    } else {
                        self.read_receipt_state.is_held = true;
                    }
                }
                // Pressing a pill that jumps to an unread message isn't about the messages that are on screen now,
                // and neither is showing the pinned messages.
                _ if interaction_pos.is_some_and(|pos| unread_pills.jumps_at(cx, pos) || pinned_messages_strip.contains(pos)) => {}
                _ => {
                    self.read_receipt_state.on_input(TimelineInput::Press, &portal_list);
                    self.read_receipt_state.is_held = true;
                }
            }
        }
        // we wanna make sure to check that direct user input occurred to avoid
        // sending read receipts for auto-tailed messages that appeared on screen
        // but that the user may not have necessarily seen.
        if let Some(should_send) = self.read_receipt_state.handle_timer(cx, event, &portal_list, self.tl_state.as_ref()) {
            if should_send && !loading_pane.is_currently_shown(cx) {
                if let Some(tl) = self.tl_state.as_mut() {
                    tl.unread_jumps.mark_on_screen_as_seen();
                }
                self.send_read_receipts_for_visible_events(cx, &portal_list);
            }
            // The pills depend on what the user has read, and on whether they're done scrolling.
            portal_list.redraw(cx);
        }

        // Try again to load back to the user's place, which happens once we draw.
        if self.retry_timer.is_event(event).is_some()
            && let Some(tl) = self.tl_state.as_mut().filter(|tl| tl.kept_place.is_some())
        {
            tl.last_pagination_error_at = None;
            portal_list.redraw(cx);
        }

        // Draw the next step of the read marker's animation, or of a message's highlight.
        if self.tl_state.as_ref().is_some_and(|tl| tl.read_marker.is_next_frame(event)
            || tl.message_highlight.as_ref().is_some_and(|highlight| highlight.is_next_frame(event)))
        {
            portal_list.redraw(cx);
        }

        // An event that still isn't in the timeline after we waited for a sync to bring it in gets searched for instead.
        if let Some(DeferredJump { kind: DeferredJumpKind::OnceSynced { search_timer, .. }, .. }) = self.deferred_jump.as_mut()
            && search_timer.is_event(event).is_some()
        {
            match &self.tl_state {
                // The timeline goes back to its start, so only a sync can still bring the event in.
                Some(tl) if tl.backwards_pagination.is_fully_paginated() => {}
                Some(_) if get_sync_status(cx) != SyncStatus::Syncing => {
                    *search_timer = Timer::empty();
                    self.redraw(cx);
                }
                // The sync that may bring it in is still catching up.
                _ => *search_timer = cx.start_timeout(TAPPED_EVENT_SYNC_TIMEOUT),
            }
        }

        // Perform a jump that was waiting for the timeline to be drawn.
        if let Some(jump) = self.deferred_jump.as_ref() && jump.frame.is_event(event).is_some() {
            if self.tl_state.as_ref().is_some_and(|tl| tl.items.len() != jump.num_items || tl.latest_items_to_show().is_some()) {
                // If the timeline changed after it was drawn, or is about to, wait for it to be drawn again.
                self.redraw(cx);
            }
            else if let Some(jump) = self.deferred_jump.take() {
                match jump.kind {
                    DeferredJumpKind::Search { event_id, description } if !loading_pane.is_searching_for(&event_id) => {
                        loading_pane.hide(cx);
                        self.jump_to_event(cx, &event_id, None, description, &portal_list, &loading_pane);
                    }
                    DeferredJumpKind::ScrollTo { timeline_event_id } => {
                        if let Some(index) = self.tl_state.as_ref()
                            .and_then(|tl| index_of_timeline_event(&tl.items, &timeline_event_id))
                        {
                            self.scroll_to_event(cx, &portal_list, index, timeline_event_id);
                        }
                    }
                    DeferredJumpKind::ToFirstUnread => self.jump_to_first_unread(cx, &portal_list, &loading_pane),
                    DeferredJumpKind::ToBottom => portal_list.smooth_scroll_to_end(cx, SCROLL_TO_BOTTOM_SPEED, None),
                    // If the user started scrolling while we waited, we leave them where they are.
                    DeferredJumpKind::OnceSynced { user_scroll_travel, .. } if user_scroll_travel != portal_list.user_scroll_travel() => {}
                    DeferredJumpKind::OnceSynced { timeline_event_id, description, search_timer, user_scroll_travel } => {
                        let index = self.tl_state.as_ref()
                            .and_then(|tl| index_of_timeline_event(&tl.items, &timeline_event_id));
                        if let Some(index) = index {
                            loading_pane.hide(cx);
                            self.scroll_to_event(cx, &portal_list, index, timeline_event_id);
                        } else if search_timer.is_empty() {
                            loading_pane.hide(cx);
                            // An unsent message isn't among the older ones, so if it's not here, it was cancelled.
                            if let TimelineEventItemId::EventId(event_id) = timeline_event_id {
                                self.jump_to_event(cx, &event_id, None, description, &portal_list, &loading_pane);
                            }
                        } else {
                            // The next draw checks again, which each change of the timeline brings.
                            if let Some(tl) = self.tl_state.as_mut() {
                                tl.leave_kept_place_for(&timeline_event_id);
                            }
                            self.deferred_jump = Some(DeferredJump::new(
                                DeferredJumpKind::OnceSynced { timeline_event_id, description, search_timer, user_scroll_travel }
                            ));
                        }
                    }
                    _ => {}
                }
            }
        }

        // Scroll the reaction that the user just sent into view, once the timeline has been drawn with it.
        if self.reaction_to_reveal.as_ref().is_some_and(|reveal| reveal.frame.is_event(event).is_some()) {
            self.reveal_sent_reaction(cx, &portal_list, &jump_to_bottom_button);
        }

        // Handle actions here before processing timeline updates.
        // Normally (in most other widgets), the order of event handling doesn't matter much.
        // However, since actions may refer to a specific timeline item's index,
        // we want to handle those before processing any updates that might change
        // the set of timeline indices (which would invalidate the index values in any actions).
        if let Event::Actions(actions) = event {
            if let Some(action) = room_input_popup_menu.selected(actions) {
                self.handle_room_input_popup_menu_action(cx, action);
            }

            if let Some(app_state) = scope.data.get_mut::<AppState>() {
                room_info_strip.handle_button_click(cx, actions, app_state);
            }
            if let RoomInfoStripAction::TogglePane(kind) = actions.find_widget_action(room_info_strip.widget_uid()).cast() {
                self.view.room_pane_dock(cx, ids!(room_pane_dock)).toggle(cx, kind);
            }
            match actions.find_widget_action(pinned_messages_strip.widget_uid()).cast() {
                PinnedMessagesStripAction::MessageClicked { timeline_kind, event_id, description } => {
                    if self.is_event_in_this_timeline(&timeline_kind, &event_id) {
                        self.jump_to_event_after_draw(cx, event_id, description);
                    } else if let Some(room_name_id) = self.room_name_id.clone() {
                        cx.action(NavigateToLinkAction::Event { room_name_id, timeline_kind, event_id, description });
                    }
                }
                PinnedMessagesStripAction::TogglePane => {
                    self.view.room_pane_dock(cx, ids!(room_pane_dock)).toggle(cx, RoomPaneKind::PinnedMessages);
                }
                PinnedMessagesStripAction::ToggleMinimized => {
                    if let Some(app_state) = scope.data.get_mut::<AppState>()
                        && let Some(room_id) = self.room_id()
                        && app_state.minimized_pinned_messages.remove(room_id).is_none()
                    {
                        app_state.minimized_pinned_messages.insert(room_id.clone(), self.pinned_events.clone());
                    }
                    pinned_messages_strip.redraw(cx);
                }
                PinnedMessagesStripAction::None => {}
            }

            // An item is listed once for each of its actions, so these keep us from handling a click twice.
            let mut toggled_group_index = None;
            let mut edit_history_index = None;
            for (index, wr) in portal_list.items_with_actions(actions) {
                // Handle a hover-in action on the reaction list: show a reaction summary.
                let reaction_list = wr.reaction_list(cx, ids!(reaction_list));
                if let RoomScreenTooltipActions::HoverInReactionButton {
                    widget_rect,
                    reaction_data,
                } = reaction_list.hovered_in(actions) {
                    let Some(_tl_state) = self.tl_state.as_ref() else { continue };
                    let mut tooltip_text = room_read_receipt::tooltip_list_of_users(
                        cx,
                        reaction_data.reaction_senders.keys(),
                        &reaction_data.room_id,
                    );
                    tooltip_text.push_str(&format!(" reacted with: {}", reaction_data.format_with_shortcodes()));
                    cx.widget_action(
                        room_screen_widget_uid, 
                        TooltipAction::HoverIn {
                            text: tooltip_text,
                            widget_rect,
                            options: CalloutTooltipOptions {
                                position: TooltipPosition::Bottom,
                                ..Default::default()
                            },
                        },
                    );
                }

                // Handle a hover-out action on the reaction list or an avatar row.
                let avatar_rows = state_event_group::avatar_rows(cx, &wr);
                if (reaction_list.hovered_out(actions) || avatar_rows.iter().any(|row| row.hover_out(actions)))
                    // Don't hover out if any current actions are about to hover in and show any tooltip.
                    // This prevents a brief flicker when hovering out of one tooltip to hovering into another one immediately.
                    && !actions.iter().any(|a| a.as_widget_action().is_some_and(|wa|
                        matches!(
                            wa.action.downcast_ref::<TooltipAction>(),
                            Some(TooltipAction::HoverIn { .. }),
                        )
                        || matches!(
                            wa.action.downcast_ref::<RoomScreenTooltipActions>(),
                            Some(RoomScreenTooltipActions::HoverInReactionButton { .. }
                                | RoomScreenTooltipActions::HoverInReadReceipt { .. }
                            ),
                        )
                    ))
                {
                    cx.widget_action(
                        room_screen_widget_uid, 
                        TooltipAction::HoverOut,
                    );
                }

                // Handle a hover-in action on an avatar row: show a read receipts summary.
                if let Some(RoomScreenTooltipActions::HoverInReadReceipt {
                    widget_rect,
                    read_receipts
                }) = avatar_rows.iter()
                    .map(|row| row.hover_in(actions))
                    .find(|action| matches!(action, RoomScreenTooltipActions::HoverInReadReceipt { .. }))
                {
                    let Some(room_id) = self.room_id() else { return; };
                    let tooltip_text= room_read_receipt::populate_tooltip(cx, read_receipts, room_id);
                    // The tooltip goes over the timeline, whichever side of it the read receipts are on.
                    let is_left_half = widget_rect.center().x < portal_list.area().rect(cx).center().x;
                    cx.widget_action(
                        room_screen_widget_uid, 
                        TooltipAction::HoverIn {
                            text: tooltip_text,
                            widget_rect,
                            options: CalloutTooltipOptions {
                                position: if is_left_half { TooltipPosition::Right } else { TooltipPosition::Left },
                                ..Default::default()
                            },
                        },
                    );
                }

                // Handle a click on an avatar row: show everyone who has seen the event.
                if let Some((anchor, read_receipts)) = avatar_rows.iter().find_map(|row| row.clicked(actions)) {
                    if let Some(tl) = self.tl_state.as_ref() {
                        cx.action(ShowReadReceiptsAction {
                            room_screen_widget_uid,
                            timeline_kind: tl.kind.clone(),
                            anchor,
                            read_receipts,
                        });
                    }
                    continue;
                }

                // Handle a click on the "edited" indicator: show the message's edit history.
                if edit_history_index != Some(index)
                    && wr.lazy_view(cx, ids!(profile.edited_indicator)).content().as_edited_indicator().clicked(actions)
                {
                    edit_history_index = Some(index);
                    if let Some(tl) = self.tl_state.as_ref()
                        && let Some(event_tl_item) = tl.items.get(index).and_then(|item| item.as_event())
                    {
                        show_edit_history(cx, tl, event_tl_item);
                    }
                    continue;
                }

                // Handle an image within the message being clicked.
                let content_message = wr.text_or_image(cx, ids!(content.message.image));
                let image_action = actions.find_widget_action(content_message.widget_uid()).cast();
                if let TextOrImageAction::Clicked(mxc_uri) = image_action {
                    let texture = content_message.get_texture(cx);
                    self.handle_image_click(
                        cx,
                        mxc_uri,
                        texture,
                        index,
                    );
                    continue;
                }

                // Handle a click on a hidden image, in the message itself or in one of its link previews.
                let link_preview = wr.link_preview(cx, ids!(content.link_preview_view));
                if matches!(image_action, TextOrImageAction::ClickedHiddenImage) || link_preview.hidden_image_clicked(actions) {
                    if let Some(tl) = self.tl_state.as_mut()
                        && let Some(event) = tl.items.get(index).and_then(|item| item.as_event())
                    {
                        tl.shown_media.insert(event.identifier());
                        tl.content_drawn_since_last_update.remove(index .. index + 1);
                        self.redraw(cx);
                    }
                    continue;
                }

                // Populate a message again once one of its images turns out to be broken, so that it says so.
                if matches!(image_action, TextOrImageAction::BrokenImage) || link_preview.found_broken_image(cx, actions) {
                    if let Some(tl) = self.tl_state.as_mut() {
                        tl.content_drawn_since_last_update.remove(index .. index + 1);
                        self.redraw(cx);
                    }
                }

                // Handle a click on the header of a small state event group, and also
                // a click on the collapse button/line after the last event in an expanded group.
                if toggled_group_index != Some(index) && state_event_group::group_toggled(cx, &wr, actions) {
                    toggled_group_index = Some(index);
                    self.toggle_state_event_group(cx, index, &portal_list);
                    continue;
                }

                // Handle a click on the "Show more links" or "Show fewer links" button under a message's link previews.
                if let Some(is_expanded) = link_preview.toggled(actions) {
                    if let Some(tl) = self.tl_state.as_mut()
                        && let Some(event) = tl.items.get(index).and_then(|item| item.as_event())
                    {
                        if is_expanded {
                            tl.expanded_link_previews.insert(event.identifier());
                        } else {
                            tl.expanded_link_previews.remove(&event.identifier());
                        }
                        // Populate the message again, since only the link previews that are shown get created and fetched.
                        tl.content_drawn_since_last_update.remove(index .. index + 1);
                    }
                    self.handle_preview_toggled(cx, index, is_expanded, &portal_list);
                    continue;
                }

                // Handle the invite_user_button (in a SmallStateEvent) being clicked.
                if wr.button(cx, ids!(invite_user_button)).clicked(actions) {
                    let Some(tl) = self.tl_state.as_ref() else { continue };
                    if let Some(event_tl_item) = tl.items.get(index).and_then(|item| item.as_event()) {
                        let user_id = event_tl_item.sender().to_owned();
                        let username = utils::get_or_fetch_event_sender(event_tl_item, None);
                        let room_id = tl.kind.room_id().clone();
                        let content = ConfirmationModalContent {
                            title_text: "Send Invitation".into(),
                            body_text: format!("Are you sure you want to invite {username} to this room?").into(),
                            accept_button_text: Some("Invite".into()),
                            on_accept_clicked: Some(Box::new(move |_cx| {
                                submit_async_request(MatrixRequest::InviteUser { room_id, user_id });
                            })),
                            ..Default::default()
                        };
                        cx.action(InviteAction::ShowInviteConfirmationModal(RefCell::new(Some(content))));
                    }
                }
            }

            self.handle_message_actions(cx, actions, &portal_list, &loading_pane, scope);

            // If we're showing the room member pane, refresh this timeline's member list.
            if actions.iter().any(|a| a.downcast_ref::<RoomMembersChanged>()
                .is_some_and(|c| self.tl_state.as_ref().is_some_and(|tl| c.room_id == *tl.kind.room_id())))
            {
                self.refresh_members_pane(cx);
            }

            let room_pane_dock_uid = self.view.room_pane_dock(cx, ids!(room_pane_dock)).widget_uid();
            for action in actions {
                // A popup that isn't within this RoomScreen (like the list of who has seen a message)
                // asks us to show the profile of a user that was clicked in it.
                if let ShowUserProfileAction::ShowUserProfile(info) = action.as_widget_action().widget_uid_eq(room_screen_widget_uid).cast() {
                    self.show_user_profile_in_room(cx, &user_profile_sliding_pane, info);
                    continue;
                }

                // Highlight the buttons in the room action bar for any panes that are currently shown.
                if let RoomPaneDockAction::ShownPanesChanged(kinds) = action.as_widget_action().widget_uid_eq(room_pane_dock_uid).cast() {
                    self.view.room_action_bar(cx, ids!(room_actions)).set_shown_panes(cx, kinds);
                    continue;
                }

                // Our timeline may show users whose profiles were just fetched, e.g., for an item whose sender wasn't known.
                if action.downcast_ref::<user_profile_cache::UserProfilesUpdated>().is_some() {
                    self.redraw(cx);
                    continue;
                }

                // Message headers in encrypted rooms show their senders' verification states, which may have just changed.
                if action.downcast_ref::<UserVerificationStatesUpdated>().is_some() {
                    if let Some(tl) = self.tl_state.as_mut().filter(|tl| tl.is_encrypted) {
                        tl.profile_drawn_since_last_update.clear();
                        self.redraw(cx);
                    }
                    continue;
                }

                if let Some(input_bar_focus::InputBarFocusRequested { timeline_kind }) = action.downcast_ref()
                    && self.timeline_kind.as_ref() == Some(timeline_kind)
                {
                    self.focus_input_bar_after_draw(cx);
                    continue;
                }

                if let Some(TappedTimelineShown(TappedTimeline { timeline_kind, timeline_event_id })) = action.downcast_ref()
                    && self.timeline_kind.as_ref() == Some(timeline_kind)
                {
                    self.start_read_receipt_timer_on_draw = true;
                    if let Some(timeline_event_id) = timeline_event_id {
                        self.jump_to_event_once_synced(cx, timeline_event_id.clone(), &portal_list);
                    }
                    self.redraw(cx);
                    continue;
                }

                // If the backend sync task rebuilt this room's timeline, our timeline update receiver is dead,
                // so we need to get a new one.
                if let Some(TimelineEndpointsRecreated { room_id }) = action.downcast_ref()
                    && self.timeline_kind.as_ref().is_some_and(|k| k.room_id() == room_id)
                {
                    self.reconnect_timeline_endpoints(cx, true);
                    continue;
                }

                // We left, got removed from, or got back into this room.
                if let Some(RoomMembershipChanged { room_id }) = action.downcast_ref()
                    && self.timeline_kind.as_ref().is_some_and(|k| k.room_id() == room_id)
                {
                    self.update_membership(cx);
                    continue;
                }

                if let Some(AppStateAction::RoomNameUpdated(new_room_name)) = action.downcast_ref()
                    && let Some(room_name_id) = self.room_name_id.as_mut()
                    && room_name_id.room_id() == new_room_name.room_id()
                {
                    *room_name_id = new_room_name.clone();
                    continue;
                }

                // Handle actions related to restoring the previously-saved state of rooms.
                if let Some(AppStateAction::RoomLoadedSuccessfully { room_name_id, ..}) = action.downcast_ref() {
                    if self.room_name_id.as_ref().is_some_and(|rn| rn.room_id() == room_name_id.room_id()) {
                        let was_shown = self.tl_state.is_some();
                        // `set_displayed_room()` does nothing if the room_name_id is unchanged, so we clear it first.
                        self.room_name_id = None;
                        let thread_root_event_id = self.timeline_kind.as_ref()
                            .and_then(|k| k.thread_root_event_id().cloned());
                        self.set_displayed_room(cx, room_name_id, thread_root_event_id);
                        if was_shown {
                            // If the timeline was already shown, continue processing actions for it.
                            continue;
                        }
                        return;
                    }
                }

                // Once we resolve a clicked link, navigate to that destination (unless the user canceled it already).
                if let Some(RoomLinkResolved { link, result }) = action.downcast_ref()
                    && loading_pane.is_resolving_link(link)
                {
                    match result {
                        Ok(destination) => {
                            loading_pane.hide(cx);
                            self.show_link_destination(cx, link, destination, &loading_pane, &portal_list);
                        }
                        Err(error_message) => loading_pane.show_error(cx, error_message.clone()),
                    }
                    continue;
                }

                // Handle InviteResultAction to show popup notifications.
                if let Some(InviteResultAction::Sent { room_id, .. }) = action.downcast_ref() {
                    // Only handle if this is for the current room.
                    if self.room_name_id.as_ref().is_some_and(|rn| rn.room_id() == room_id) {
                        enqueue_popup_notification(
                            "Sent invite successfully.",
                            PopupKind::Success,
                            Some(4.0),
                        );
                    }
                }
                if let Some(InviteResultAction::Failed { room_id, error, .. }) = action.downcast_ref() {
                    // Only handle if this is for the current room.
                    if self.room_name_id.as_ref().is_some_and(|rn| rn.room_id() == room_id) {
                        enqueue_popup_notification(
                            format!("Failed to send invite: {}", utils::explain_matrix_error(error)),
                            PopupKind::Error,
                            None,
                        );
                    }
                }

                // Messages that we can't decrypt tell the user to verify this device, unless it's verified.
                if let Some(VerificationStateAction::Update(_)) = action.downcast_ref()
                    && let Some(tl) = self.tl_state.as_mut()
                {
                    tl.content_drawn_since_last_update.clear();
                    self.view.portal_list(cx, ids!(timeline.list)).redraw(cx);
                }

                // When transitioning from offline to online, abort all pending downloads
                // and clear stale `Requested`/`Failed` entries from per-room caches so they can be re-fetched.
                if let Some(RoomsListHeaderAction::StateUpdate(new_state)) = action.downcast_ref() {
                    if matches!(new_state, State::Offline) {
                        if let Some(tl) = self.tl_state.as_mut() {
                            // Tell the worker to abort every in-flight download
                            // for this room before we drop them from local state.
                            for entry in tl.pending_downloads.drain(..) {
                                submit_async_request(MatrixRequest::CancelDownload(entry.mxc));
                            }
                            self.view.portal_list(cx, ids!(timeline.list)).redraw(cx);
                        }
                    } else if let Some(tl) = self.tl_state.as_mut() {
                        tl.media_cache.clear_all_pending_and_failed_requests();
                        tl.link_preview_cache.clear_all_pending_and_failed_requests();
                        tl.content_drawn_since_last_update.clear();
                        // If we need to load older messages, there's no need to wait any longer after an earlier error.
                        tl.last_pagination_error_at = None;
                        self.view.portal_list(cx, ids!(timeline.list)).redraw(cx);
                        // Retry syncing members that failed to sync while we were offline.
                        self.refresh_members_pane(cx);
                    }
                    continue;
                }

                if let Some(AppPreferencesAction::ShowTypingNoticesChanged(show)) = action.downcast_ref() {
                    if !*show {
                        self.view.typing_notice(cx, ids!(typing_notice)).show_or_hide(cx, &[], Animate::No);
                    }
                    // Only change the typing subscription for a loaded main room that we're still in.
                    if self.is_loaded
                        && let Some(tl) = self.tl_state.as_ref()
                        && matches!(tl.kind, TimelineKind::MainRoom { .. })
                        && !timeline_state_store::is_invalidated(&tl.kind)
                    {
                        submit_async_request(MatrixRequest::SubscribeToTypingNotices {
                            room_id: tl.kind.room_id().clone(),
                            subscribe: *show,
                        });
                    }
                    continue;
                }

                // Once a jump is done scrolling to its target, highlight that.
                let Some(tl) = self.tl_state.as_mut() else { continue };
                if let Some(jump) = tl.ongoing_jump.take_if(|_| portal_list.smooth_scroll_reached(actions)) {
                    self.unread_target = None;
                    tl.unread_jumps.mark_on_screen_as_seen();
                    tl.message_highlight = Some(MessageHighlight::new(jump.timeline_event_id, tl.message_highlight.take()));
                    portal_list.redraw(cx);
                }
            }

            // Back paginate the timeline when the start of the timeline comes into view.
            self.send_pagination_request_on_reached_start(cx, actions, &portal_list);

            // Handle a click on the jump to bottom button.
            if jump_to_bottom_button.clicked(cx, actions) && let Some(tl) = self.tl_state.as_mut() {
                tl.unread_jumps.on_jump_ahead();
                // The user wants to see what's at the bottom, even if they were still scrolling up when they clicked this.
                self.read_receipt_state.on_tap(cx);
                if tl.kept_place.is_some() {
                    tl.stop_keeping_place();
                    self.deferred_jump = Some(DeferredJump::new(DeferredJumpKind::ToBottom));
                    self.redraw(cx);
                } else {
                    portal_list.smooth_scroll_to_end(cx, SCROLL_TO_BOTTOM_SPEED, None);
                }
            }

            // If the timeline's latest items had to wait for a smooth scroll to end, the next draw checks whether we can show them.
            if portal_list.smooth_scroll_reached(actions) && self.tl_state.as_ref().is_some_and(|tl| tl.kept_place.is_some()) {
                portal_list.redraw(cx);
            }

            // Handle the pills that jump to unread messages.
            if unread_pills.mentions_clicked(cx, actions) {
                self.jump_to_next_mention(cx, &portal_list, &loading_pane);
            }
            if unread_pills.unread_clicked(cx, actions) {
                self.jump_to_first_unread(cx, &portal_list, &loading_pane);
            }
            if unread_pills.unread_dismissed(cx, actions) && let Some(tl) = self.tl_state.as_mut() {
                tl.unread_jumps.dismiss_first_unread();
                portal_list.redraw(cx);
            }
        }

        // Currently, a Signal event is only used to tell this widget:
        // 1. to check if the room has been loaded from the homeserver yet, or
        // 2. that its timeline events have been updated in the background.
        if let Event::Signal = event {
            if let (false, Some(room_name_id), true) = (self.is_loaded, self.room_name_id.as_ref(), cx.has_global::<RoomsListRef>()) {
                let rooms_list_ref = cx.get_global::<RoomsListRef>();
                if rooms_list_ref.is_room_loaded(room_name_id.room_id()) {
                    let room_name_clone = room_name_id.clone();
                    let thread_root_event_id = self.timeline_kind.as_ref()
                        .and_then(|k| k.thread_root_event_id().cloned());
                    // This room has been loaded now, so we call `set_displayed_room()`.
                    // We first clear the `room_name_id`, otherwise that function will do nothing.
                    self.room_name_id = None;
                    self.set_displayed_room(cx, &room_name_clone, thread_root_event_id);
                } else {
                    self.all_rooms_loaded = rooms_list_ref.all_rooms_loaded();
                    return;
                }
            }

            // If this RoomScreen is waiting to show a thread timeline (not the main room timeline),
            // then we need to retry showing the timeline now (upon a Signal),
            // because the thread timeline may have been successfully created.
            if self.tl_state.is_none() && self.timeline_kind.is_some()
                // A room we aren't in has no timeline to wait for.
                && self.not_joined.is_none()
            {
                self.show_timeline(cx);
            }

            let had_pinned_messages = !self.pinned_events.is_empty();
            self.process_timeline_updates(cx, &portal_list);
            // If the pinned messages have changed since the user minimized them, we show them again.
            // It's not a change if there still aren't any, since the homeserver might not have told us about them yet.
            if (had_pinned_messages || !self.pinned_events.is_empty())
                && let Some(app_state) = scope.data.get_mut::<AppState>()
                && let Some(room_id) = self.room_id()
                && app_state.minimized_pinned_messages.get(room_id).is_some_and(|event_ids| *event_ids != self.pinned_events)
            {
                app_state.minimized_pinned_messages.remove(room_id);
                pinned_messages_strip.redraw(cx);
            }
        }

        // Forward the event to the inner timeline view, but capture any actions it produces
        // such that we can handle the ones relevant to only THIS RoomScreen widget right here and now,
        // ensuring they are not mistakenly handled by other RoomScreen widget instances.
        // When an overlay pane is shown, all "interactive" user inputs are only forwarded to it.
        // The popup menu allows events to fall through, but they do dismiss it.
        let mut actions_generated_within_this_room_screen = cx.capture_actions(|cx| {
            if is_pane_shown && utils::is_interactive_hit_event(event) {
                if loading_pane.is_currently_shown(cx) {
                    loading_pane.handle_event(cx, event, &mut Scope::empty());
                } else {
                    user_profile_sliding_pane.handle_event(cx, event, &mut Scope::empty());
                }
            } else if is_popup_menu_open && room_input_popup_menu.is_event_within_popup_menu(cx, event) {
                room_input_popup_menu.handle_event(cx, event, &mut Scope::empty());
            } else {
                self.view.handle_event(cx, event, &mut Scope::empty());
            }
        });

        let scroll_travel = portal_list.user_scroll_travel();
        let last_scroll_travel = std::mem::replace(&mut self.last_scroll_travel, scroll_travel);

        // Scrolling up while the start of the timeline is showing still kicks off back pagination,
        // even if the timeline is too short to actually move or be scrolled.
        // Also covers the case when pagination failed (see [`RETRY_PAGINATION_AFTER_ERROR_DELAY`]).
        let scrolled_up = scroll_travel > last_scroll_travel;
        if scrolled_up
            && let Some(tl) = self.tl_state.as_mut()
            && !tl.backwards_pagination.is_fully_paginated()
            && !tl.backwards_pagination.is_loading()
            && !tl.failed_recently()
            && !tl.has_older_content(portal_list.first_id())
        {
            tl.paginate_backwards();
        }

        // Here, we handle and remove any general actions that are relevant to only this RoomScreen.
        // Removing the handled actions ensures they are not mistakenly handled by other RoomScreen widget instances.
        actions_generated_within_this_room_screen.retain(|action| {
            if self.handle_link_clicked(cx, action, &user_profile_sliding_pane, &loading_pane, &portal_list) {
                return false;
            }

            // Handle actions related to the room input popup menu.
            match action.as_widget_action().cast() {
                RoomInputPopupMenuAction::None => {}
                room_popup_menu_action => {
                    self.handle_room_input_popup_menu_action(cx, room_popup_menu_action);
                    return false;
                }
            }

            // Handle the action that requests to show the user profile sliding pane.
            if let ShowUserProfileAction::ShowUserProfile(info) = action.as_widget_action().cast() {
                self.show_user_profile_in_room(cx, &user_profile_sliding_pane, info);
            }

            // Handle a button being clicked in this room's action bar.
            match action.as_widget_action().cast() {
                RoomActionBarAction::LayoutChanged { .. } | RoomActionBarAction::None => {}
                bar_action => {
                    self.handle_room_action_bar_action(cx, bar_action);
                    return false;
                }
            }

            // Handle a member being clicked in the room member pane.
            if let RoomMembersListAction::MemberClicked { room_name_id, member } = action.as_widget_action().cast() {
                show_member_profile(cx, &user_profile_sliding_pane, &room_name_id, member);
                self.redraw(cx);
                return false;
            }

            // Handle a message being clicked in the pinned messages pane.
            if let PinnedMessagesListAction::MessageClicked { timeline_kind, event_id, description, .. } = action.as_widget_action().cast() {
                if !self.is_event_in_this_timeline(&timeline_kind, &event_id) {
                    // Our parent will show the timeline that contains this message,
                    // so jump to it in that room screen's timeline instead of here.
                    return true;
                }
                self.jump_to_event_after_draw(cx, event_id, description);
                return false;
            }

            // Handle a request to jump to a given user's latest read receipt (last-seen event).
            if let UserProfilePaneAction::JumpToReadReceipt(user_id) = action.as_widget_action().cast() {
                let Some(timeline_kind) = self.tl_state.as_ref().map(|tl| tl.kind.clone()) else {
                    error!("BUG: can't jump to {user_id}'s read receipt with no timeline kind.");
                    return false;
                };
                submit_async_request(MatrixRequest::GetUserReadReceipt {
                    timeline_kind,
                    user_id: user_id.clone(),
                });
                self.pending_read_receipt_jump = Some(user_id);
                return false;
            }

            // Keep all unhandled actions so we can add them back to the global action list below.
            true
        });
        // Add back any unhandled actions to the global action list.
        cx.extend_actions(actions_generated_within_this_room_screen);
        self.update_top_space_visibility(cx);
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        // If the room isn't loaded yet, we show the restore status label only.
        if !self.is_loaded {
            let Some(room_name) = &self.room_name_id else {
                // No room selected yet, nothing to show.
                return DrawStep::done();
            };
            let mut restore_status_view = self.view.restore_status_view(cx, ids!(restore_status_view));
            restore_status_view.set_content(cx, self.all_rooms_loaded, room_name);
            return restore_status_view.draw(cx, scope);
        }
        if self.tl_state.is_none() && self.not_joined.is_none() {
            // Tl_state may not be ready after dock loading.
            // If return DrawStep::done() inside self.view.draw_walk, turtle will misalign and panic.
            return DrawStep::done();
        }

        self.update_top_space_visibility(cx);
        let rect = cx.peek_walk_turtle(walk);
        let header_bottom = (!effective_is_desktop(cx)).then_some(rect.pos.y);
        // The soft keyboard covers the bottom of the room.
        let room_size = rect.size - dvec2(0.0, cx.keyboard.virtual_keyboard_height());
        self.update_pinned_messages_strip(cx, scope.data.get::<AppState>(), room_size, header_bottom);
        let RoomScreenWidgetRefs {
            portal_list, top_space, jump_to_bottom_button, unread_pills, pinned_messages_strip, room_input_bar, input_bar_glow, background, room_info_strip, typing_notice, ..
        } = self.cached_widget_refs(cx);
        // Without a timeline, there's no bottom to jump to.
        if self.tl_state.is_none() {
            jump_to_bottom_button.hide(cx);
        }
        // Clicking a sender's name mentions them in the message that the user is writing,
        // so it can't be clicked if the user can't write messages here.
        let can_mention_senders = room_input_bar.can_send_messages(cx);

        let room_screen_widget_uid = self.widget_uid();
        let mut is_list_drawn = false;
        // The highlighted message (or another kind of event), if it's on screen.
        let mut highlighted_event = None;
        let mut unsent_changes = Vec::new();
        while let Some(subview) = self.view.draw_walk(cx, scope, walk).step() {
            // Now that the list has placed its messages, we can draw the action bar over the hovered one, the icon beside the one
            // that's being swiped, and the highlight around another. The pills that jump to unread messages get drawn after this.
            if let Some(mut layer) = subview.borrow_mut::<MessageActionBarLayer>() {
                // Once scrolling stops, the read receipt timer determines which events are
                // actually visible and sends read receipts for them.
                let did_scroll_down = is_list_drawn && self.read_receipt_state.handle_scroll(cx, &portal_list, self.tl_state.as_ref());
                self.update_unread_pills(cx, &portal_list, did_scroll_down);
                let drawn_bars = if is_list_drawn {
                    draw_message_swipe_icons(cx, &portal_list);
                    if let Some(highlight) = self.tl_state.as_mut().and_then(|tl| tl.message_highlight.as_mut()) {
                        let shape = highlighted_event.take().and_then(|event| highlight_shape(cx, &event));
                        let mut viewport = portal_list.area().rect(cx);
                        // The timeline also gets dimmed behind the round corners of the strip with the pinned messages.
                        viewport.pos.y -= STRIP_CORNER_HEIGHT;
                        viewport.size.y += STRIP_CORNER_HEIGHT;
                        highlight.draw(cx, &mut layer.draw_highlight, viewport, shape);
                    }
                    draw_message_action_bars(cx, scope, &portal_list, &jump_to_bottom_button, &pinned_messages_strip, &unread_pills)
                } else {
                    Vec::new()
                };
                layer.set_drawn_bars(drawn_bars);
                continue;
            }
            // Other than that, we only need to handle drawing the portal list.
            let portal_list_ref = subview.as_portal_list();
            let Some(mut list_ref) = portal_list_ref.borrow_mut() else {
                error!("!!! RoomScreen::draw_walk(): BUG: expected a PortalList widget, but got something else");
                continue;
            };
            room_info_strip.begin_draw();
            let Some(tl_state) = self.tl_state.as_mut() else {
                // We have no timeline for a room we aren't in, so we only show the membership footer.
                list_ref.set_item_range(cx, 0, 0);
                while list_ref.next_visible_item(cx).is_some() { }
                continue;
            };
            is_list_drawn = true;
            // We can't do anything in a room we aren't in, so we don't offer to.
            let user_power = if self.not_joined.is_some() { UserPowerLevels::empty() } else { tl_state.user_power };
            // Re-populate all items after a reload, since it resets their widgets,
            // even if it happened while this timeline state was parked.
            if tl_state.drawn_reload_generation != cx.reload_generation {
                tl_state.drawn_reload_generation = cx.reload_generation;
                tl_state.content_drawn_since_last_update.clear();
                tl_state.profile_drawn_since_last_update.clear();
            }

            // Set the portal list's range based on the number of timeline items,
            // plus the empty space after them for the room info strip and the typing notice.
            let tl_items = &tl_state.items;
            let timeline = TimelineInfo { items: tl_items, kind: &tl_state.kind, pending_knocks: &tl_state.pending_knocks };
            // While we keep the user's place, there's also a notice after the last item.
            let bottom_space_id = tl_items.len() + usize::from(tl_state.kept_place.is_some());
            let mut is_notice_drawn = false;

            let list = list_ref.deref_mut();
            list.set_item_range(cx, 0, bottom_space_id + 1);
            // Set the ranges of collapsed groups, such that the portallist will skip iterating over them
            // instead of drawing them only for them to be invisible anyway, a big perf win!
            list.set_skipped_ranges(tl_state.state_event_groups.collapsed_ranges());
            list.bounce_at_start = tl_state.backwards_pagination.is_fully_paginated();
            tl_state.read_marker.prepare_for_draw();
            tl_state.message_highlight.take_if(|highlight| !highlight.prepare_for_draw());

            while let Some(item_id) = list.next_visible_item(cx) {
                if item_id == bottom_space_id {
                    let space = list.item(cx, item_id, id!(BottomSpace));
                    space.draw_all(cx, scope);
                    let source = RoomInfoSource {
                        room_id: tl_state.kind.room_id(),
                        thread_root_event_id: tl_state.kind.thread_root_event_id(),
                        is_encrypted: tl_state.is_encrypted,
                        items: tl_state.latest_items(),
                        members: tl_state.room_members.as_ref()
                            .filter(|_| tl_state.were_all_members_fetched)
                            .map(|members| members.as_slice()),
                        num_pinned_messages: self.pinned_events.len(),
                        show_read_receipts: cx.global::<AppPreferencesGlobal>().0.show_read_receipts,
                    };
                    room_info_strip.show_in_space(cx, space.area(), &source, typing_notice.bg_opacity() >= 1.0);
                    continue;
                }
                if let Some(place) = tl_state.kept_place.as_ref().filter(|_| item_id == tl_items.len()) {
                    is_notice_drawn = true;
                    let notice = list.item(cx, item_id, id!(NewerMessagesNotice));
                    notice.set_text(cx, if is_offline() {
                        "You're offline. Newer messages will be loaded when you're back online."
                    } else if place.num_failures > 0 {
                        "Couldn't load newer messages. Trying again soon..."
                    } else {
                        "Loading newer messages..."
                    });
                    notice.draw_all(cx, scope);
                    continue;
                }
                let item = {
                    let tl_idx = item_id;
                    let Some(draw) = item_draw(timeline, &tl_state.state_event_groups, tl_idx) else {
                        // This shouldn't happen (unless the timeline gets corrupted or some other weird error),
                        // but we can always safely fill the item with an empty widget that takes up no space.
                        list.item(cx, item_id, id!(ZeroHeightItem));
                        continue;
                    };

                    // Determine whether this item's content and profile have been drawn since the last update.
                    // Pass this state to each of the `populate_*` functions so they can attempt to re-use
                    // an item in the timeline's portallist that was previously populated, if one exists.
                    let item_drawn_status = ItemDrawnStatus {
                        content_drawn: tl_state.content_drawn_since_last_update.contains(&tl_idx),
                        profile_drawn: tl_state.profile_drawn_since_last_update.contains(&tl_idx),
                    };
                    // A small event never has HTML content or a room mention.
                    let small_event_details = |event: &EventTimelineItem| MessageDetails::new(
                        event,
                        item_id,
                        &tl_state.kind,
                        &user_power,
                        &self.pinned_events,
                        false,
                        false,
                        room_screen_widget_uid,
                    );
                    let (item, item_new_draw_status) = match draw {
                        ItemDraw::SummaryItem { group, event, content } => populate_group_summary_item(
                            cx,
                            list,
                            item_id,
                            timeline,
                            group,
                            event,
                            content.as_ref(),
                            small_event_details(event),
                            item_drawn_status,
                        ),
                        ItemDraw::RoomCreation { group, event, content } => populate_room_creation_item(
                            cx,
                            list,
                            item_id,
                            timeline,
                            group,
                            event,
                            &content,
                            small_event_details(event),
                            self.room_name_id.as_ref(),
                            item_drawn_status,
                        ),
                        ItemDraw::Message { event: event_tl_item, content: msg_like_content, group_edge } => {
                            let is_newest_sent = tl_state.index_of_last_own_sent == Some(tl_idx);
                            let is_change_unsent = unsent_deletion_state(event_tl_item).or_else(|| unsent_edit_state(event_tl_item)).is_some();
                            if is_change_unsent {
                                unsent_changes.extend(event_tl_item.event_id().map(ToOwned::to_owned));
                            }
                            // An edit or a deletion was queued after that failed message, wherever the message is that it changes.
                            let is_blocked_by_failed_send = tl_state.index_of_first_own_failed.is_some_and(|i| i < tl_idx || is_change_unsent);
                            populate_message_view(
                                cx,
                                list,
                                item_id,
                                &tl_state.kind,
                                event_tl_item,
                                msg_like_content,
                                group_edge,
                                tl_items,
                                &tl_state.state_event_groups,
                                &mut tl_state.media_cache,
                                &mut tl_state.link_preview_cache,
                                &tl_state.fetched_thread_summaries,
                                &mut tl_state.pending_thread_summary_fetches,
                                &user_power,
                                &self.pinned_events,
                                &tl_state.pending_downloads,
                                scope.data.get::<AppState>().map(|app_state| &app_state.downloaded_files),
                                &tl_state.expanded_reply_previews,
                                &tl_state.expanded_link_previews,
                                tl_state.media_rules,
                                &tl_state.keyword_rules,
                                &tl_state.shown_media,
                                &tl_state.poll_votes,
                                is_newest_sent,
                                is_blocked_by_failed_send,
                                tl_state.is_encrypted,
                                can_mention_senders,
                                item_drawn_status,
                                room_screen_widget_uid,
                            )
                        }
                        ItemDraw::SmallState { event, content, shows_collapse_line, shows_invite_button } => populate_small_state_event(
                            cx,
                            list,
                            item_id,
                            &tl_state.kind,
                            event,
                            &content,
                            small_event_details(event),
                            item_drawn_status,
                            shows_collapse_line,
                            shows_invite_button && user_power.can_invite(),
                        ),
                        ItemDraw::DateDivider(millis) => {
                            let (item, existed) = list.item_with_existed(cx, item_id, id!(DateDivider));
                            if !(existed && item_drawn_status.content_drawn) {
                                // A collapsed group right under this divider may span multiple days (or months/years),
                                // so we show that date range as part of this divider so that the user can easily understand the timeline.
                                let span_end = divider_span_end(timeline, &tl_state.state_event_groups, tl_idx);
                                item.label(cx, ids!(date)).set_text(cx, &date_divider_text(millis, span_end));
                            }
                            (item, ItemDrawnStatus::both_drawn())
                        }
                        ItemDraw::ReadMarker => {
                            let item = list.item(cx, item_id, id!(ReadMarker));
                            tl_state.read_marker.populate_item(&item);
                            (item, ItemDrawnStatus::both_drawn())
                        }
                        ItemDraw::Empty => (list.item(cx, item_id, id!(ZeroHeightItem)), ItemDrawnStatus::both_drawn()),
                    };

                    // Now that we've drawn the item, record whether it's fully drawn (if that changed).
                    if item_new_draw_status.content_drawn != item_drawn_status.content_drawn {
                        if item_new_draw_status.content_drawn {
                            tl_state.content_drawn_since_last_update.insert(tl_idx .. tl_idx + 1);
                        } else {
                            tl_state.content_drawn_since_last_update.remove(tl_idx .. tl_idx + 1);
                        }
                    }
                    if item_new_draw_status.profile_drawn != item_drawn_status.profile_drawn {
                        if item_new_draw_status.profile_drawn {
                            tl_state.profile_drawn_since_last_update.insert(tl_idx .. tl_idx + 1);
                        } else {
                            tl_state.profile_drawn_since_last_update.remove(tl_idx .. tl_idx + 1);
                        }
                    }
                    item
                };
                if let Some(highlight) = &tl_state.message_highlight
                    && tl_items.get(item_id).is_some_and(|item| highlight.is_on(item))
                    && let Some((template, list_item)) = list.get_item(item_id)
                {
                    let event = event_in_list_item(cx, template, &list_item);
                    // It jumps toward the middle of the timeline.
                    let is_on_right = event.borrow::<Message>().is_some_and(|message| message.is_on_right_side());
                    let offset = if is_on_right { -highlight.offset() } else { highlight.offset() };
                    let mut walk = item.walk(cx);
                    walk.margin.left += offset;
                    walk.margin.right -= offset;
                    item.draw_walk_all(cx, scope, walk);
                    highlighted_event = Some(event);
                } else {
                    item.draw_all(cx, scope);
                }
                tl_state.read_marker.draw_outgoing_marker_after(cx, scope, tl_items, item_id);
            }

            tl_state.scroll_anchors = None;
            tl_state.read_marker.finish_draw(cx);

            // If the list is not filling the viewport (and back pagination isn't already in-progress),
            // then we need to back paginate the timeline until we have enough history to fill the viewport.
            // Likewise, if the latest items don't go back to the user's place yet, back paginate until they do.
            let place_to_load = tl_state.kept_place.as_ref()
                .filter(|place| place.should_load_more(is_notice_drawn) && !is_offline());
            let is_loading_to_place = place_to_load.is_some();
            let can_load = self.not_joined.is_none() && !tl_state.backwards_pagination.is_loading();
            if let Some(place) = place_to_load && can_load && tl_state.failed_recently() {
                cx.stop_timer(self.retry_timer);
                self.retry_timer = cx.start_timeout(place.retry_delay(RETRY_PAGINATION_AFTER_ERROR_DELAY).as_secs_f64());
            }
            else if can_load
                && !tl_state.failed_recently()
                && (is_loading_to_place || tl_state.backwards_pagination.needs_more_history(
                    false,
                    true,
                    list.is_filling_viewport(),
                    false,
                ))
            {
                log!("Automatically paginating timeline to {} for room {:?}",
                    if is_loading_to_place { "get back to the user's place" } else { "fill viewport" }, self.room_name_id);
                tl_state.paginate_backwards();
            }
            top_space.set_visible(cx, self.not_joined.is_none()
                && tl_state.backwards_pagination.is_loading()
                && tl_state.loads_at_top(list.first_id())
            );
        }

        if is_list_drawn {
            if self.start_read_receipt_timer_on_draw
                && self.tl_state.as_ref().is_some_and(|tl| {
                    !tl.items.is_empty() && !tl.kept_place.as_ref().is_some_and(|place| place.holds_read_receipts())
                })
            {
                self.start_read_receipt_timer_on_draw = false;
                self.read_receipt_state.on_tap(cx);
            }
            if let Some(tl) = self.tl_state.as_mut() {
                tl.is_at_bottom = tl.is_bottom_visible(cx, &portal_list);
                tl.update_kept_place_after_draw(&portal_list);
            }
            let is_keeping_place = self.tl_state.as_ref().is_some_and(|tl| tl.kept_place.is_some());
            jump_to_bottom_button.update_visibility_after_draw(cx, &portal_list, is_keeping_place);
            // Messages that haven't been sent yet are at the bottom, so whether we notify the user about those
            // depends on this, like it depends on which messages they see for edits and deletions that haven't been sent yet.
            // An ongoing smooth scroll could be on its way there, so we wait until it's done.
            if portal_list.is_smooth_scrolling().is_none()
                && let Some(tl) = self.tl_state.as_ref()
                && let Some(app_state) = scope.data.get::<AppState>()
            {
                crate::notifications::set_timeline_at_bottom(cx, app_state, &tl.kind, tl.is_at_bottom);
                crate::notifications::set_shown_unsent_changes(cx, app_state, &tl.kind, unsent_changes);
            }
        }

        // Now that the room info strip has been drawn, have the glow follow it.
        let input_bar_rect = room_input_bar.area().rect(cx);
        update_input_bar_glow(cx, &input_bar_glow, &background, input_bar_rect, room_info_strip.offset(), typing_notice.bg_opacity());
        // The messages above the strip have moved into the glow as far as the strip has moved out of it.
        typing_notice.set_overlap(cx, room_info_strip.offset());

        let room_rect = self.view.area().rect(cx);
        self.view.room_action_bar(cx, ids!(room_actions)).draw_shadow(cx, room_rect);

        // If we were asked to focus the input bar (e.g., for a "Reply In Thread"),
        // then focus on the text input in the RoomInputBar now that it's been drawn.
        if self.focus_input_bar_on_show {
            self.focus_input_bar_on_show = false;
            self.view.room_input_bar(cx, ids!(room_input_bar)).set_key_focus(cx);
        }

        // Now that the timeline has been drawn with its items, a deferred jump can happen.
        if let Some(jump) = self.deferred_jump.as_mut()
            && let Some(tl) = self.tl_state.as_ref()
            && !tl.items.is_empty()
        {
            jump.num_items = tl.items.len();
            jump.frame = cx.new_next_frame();
        }

        // Now that the timeline has been drawn, we can see whether it shows the reaction that the user just sent.
        if is_list_drawn
            && let Some(reveal) = self.reaction_to_reveal.as_mut()
            && let Some(tl) = self.tl_state.as_ref()
        {
            reveal.num_items = tl.items.len();
            reveal.frame = cx.new_next_frame();
        }

        DrawStep::done()
    }
}

impl RoomScreen {
    fn room_id(&self) -> Option<&OwnedRoomId> {
        self.room_name_id.as_ref().map(|r| r.room_id())
    }

    fn show_room_input_popup_menu(&mut self, cx: &mut Cx, button_rect: Rect) {
        let popup_menu = self.room_input_popup_menu(cx, ids!(room_input_popup_menu));
        let room_screen_rect = self.view(cx, ids!(room_screen_wrapper)).area().rect(cx);
        let space_beside = button_rect.pos.x - room_screen_rect.pos.x;
        let margin = Inset {
            left: space_beside,
            top: 0.0,
            right: space_beside,
            // The menu adds the bottom safe area itself, as opening it can close the soft keyboard in front of that area.
            bottom: room_screen_rect.pos.y + room_screen_rect.size.y
                - utils::bottom_safe_area_overlap(cx, room_screen_rect)
                - button_rect.pos.y
                + 9.0
        };

        popup_menu.show(cx, margin);
        self.view.redraw(cx);
    }

    fn handle_room_input_popup_menu_action(
        &mut self,
        cx: &mut Cx,
        action: RoomInputPopupMenuAction,
    ) {
        let room_input_bar = self.view.room_input_bar(cx, ids!(room_input_bar));
        match action {
            RoomInputPopupMenuAction::Show { button_rect } => {
                self.show_room_input_popup_menu(cx, button_rect);
            }
            RoomInputPopupMenuAction::UploadPhotoOrVideo => {
                let Some(timeline_kind) = self.timeline_kind.clone() else { return };
                room_input_bar.open_photo_video_picker(cx, timeline_kind);
            }
            RoomInputPopupMenuAction::UploadFile => {
                let Some(timeline_kind) = self.timeline_kind.clone() else { return };
                room_input_bar.open_file_picker(cx, timeline_kind);
            }
            RoomInputPopupMenuAction::SendCurrentLocation => {
                room_input_bar.show_current_location_preview(cx);
            }
            RoomInputPopupMenuAction::CreatePoll => {
                let Some(tl) = self.tl_state.as_ref() else { return };
                if tl.user_power.can_send_poll() {
                    cx.action(PollEditorModalAction::Create(tl.kind.clone()));
                } else {
                    enqueue_popup_notification(
                        "You don't have permission to create polls in this room.",
                        PopupKind::Warning,
                        Some(4.0),
                    );
                }
            }
            RoomInputPopupMenuAction::Closed | RoomInputPopupMenuAction::None => {}
        }
    }

    /// Processes all pending background updates to the currently-shown timeline.
    ///
    /// Redraws this RoomScreen view if any updates were applied.
    fn process_timeline_updates(&mut self, cx: &mut Cx, portal_list: &PortalListRef) {
        let top_space = self.view(cx, ids!(top_space));
        let jump_to_bottom_button = self.jump_to_bottom_button(cx, ids!(jump_to_bottom_button));
        let loading_pane = self.view.loading_pane(cx, ids!(loading_pane));
        let curr_first_id = portal_list.first_id();
        let ui = self.widget_uid();
        let Some(tl) = self.tl_state.as_mut() else { return };

        let mut items_changed = false;
        let mut should_continue_backwards_pagination = false;
        let mut typing_users = None;
        let mut identity_resets = None;
        let mut jump_to_read_receipt = None;
        let mut has_searched_everything = false;
        let mut has_new_unreads = false;
        let mut num_updates = 0;
        let mut postponed_update = None;

        while let Some(update) = tl.latest_items_to_show()
            .or_else(|| postponed_update.take())
            .or_else(|| tl.update_receiver.try_recv().ok())
        {
            num_updates += 1;
            let update = match update {
                // When an existing timeline is reconnected (new channels/tasks in the backend),
                // it sends a `FirstUpdate` that includes the new channel endpoints.
                // We differentiate this from the initial `FirstUpdate` that occurs when the timeline
                // is first created by checking to see if we have any timeline items.
                // If we do, we just treat it as a `NewItems` update instead, which maintains the user's scroll anchor.
                TimelineUpdate::FirstUpdate { initial_items } if !tl.items.is_empty() => {
                    let len = initial_items.len();
                    TimelineUpdate::NewItems {
                        new_items: initial_items,
                        changed_indices: 0..len,
                        clear_cache: true,
                        was_timeline_reset: true,
                        is_append: false,
                        num_unchanged_at_end: 0,
                    }
                }
                update => update,
            };

            // Blocking someone resets the timeline. If we keep showing the items that we have until it's back,
            // their messages still go away right now.
            if let TimelineUpdate::NewItems { new_items, was_timeline_reset: true, .. } = &update
                && self.not_joined.is_none()
                && tl.drop_blocked_users(portal_list, new_items)
            {
                postponed_update = Some(update);
                continue;
            }

            match update {
                TimelineUpdate::FirstUpdate { initial_items } => {
                    tl.content_drawn_since_last_update.clear();
                    tl.profile_drawn_since_last_update.clear();
                    tl.backwards_pagination.mark_items_updated(
                        initial_items.is_empty(),
                        initial_items.front().is_some_and(|item| item.is_timeline_start()),
                        true,
                    );
                    tl.paginate_again_when_done = false;
                    // Set the portal list to the very bottom of the timeline.
                    portal_list.set_first_id_and_scroll(initial_items.len().saturating_sub(1), 0.0);
                    portal_list.set_tail_range(true);
                    jump_to_bottom_button.hide(cx);

                    tl.items = initial_items;
                    tl.pending_knocks = PendingKnocks::new(&tl.items);
                    let (groups, timeline) = tl.groups_and_timeline_info();
                    groups.rebuild(&timeline, 0..usize::MAX, 0);
                    // The list hasn't drawn these items yet, so until it does, keep its new first item where it is.
                    tl.scroll_anchors = Some(ScrollAnchors::at_list_position(portal_list, &tl.items, &tl.state_event_groups));
                    items_changed = true;
                }

                TimelineUpdate::NewItems { new_items, changed_indices, is_append, clear_cache, was_timeline_reset, num_unchanged_at_end } => {
                    // The user just sent a message, so they've seen what's on screen, like when they click on it.
                    if is_append && new_items.last().and_then(|item| item.as_event()).is_some_and(|event| event.is_local_echo()) {
                        tl.unread_jumps.on_message_sent(&tl.kind, &new_items);
                        self.read_receipt_state.on_tap(cx);
                    }

                    let prior_items_changed = clear_cache || changed_indices.start <= tl.next_drawn_index(curr_first_id);
                    if prior_items_changed {
                        // update the loading pane with the number of new items we back-paginated
                        loading_pane.paginated_more_events(cx, new_items.len().saturating_sub(tl.latest_items().len()));
                    }
                    tl.backwards_pagination.mark_items_updated(
                        new_items.is_empty(),
                        new_items.front().is_some_and(|item| item.is_timeline_start()),
                        was_timeline_reset,
                    );

                    // If the messages on screen aren't in the timeline anymore, keep showing the items we have
                    // until we've loaded enough older messages to get back to them, which `draw_walk()` takes care of.
                    // Nothing more can be loaded in a room we aren't in, though.
                    if self.not_joined.is_none() && tl.should_keep_place(portal_list, &new_items) {
                        if tl.kept_place.is_none() {
                            log!("process_timeline_updates(): keeping the user's place in {}, which went from {} to {} items", tl.kind, tl.items.len(), new_items.len());
                        }
                        if is_append {
                            show_unread_message_badge(cx, &jump_to_bottom_button, &tl.kind);
                        }
                        tl.kept_place.get_or_insert_default().set_latest_items(new_items, &tl.items);
                        continue;
                    }
                    let was_keeping_place = tl.kept_place.take().is_some();
                    // This update doesn't say what changed since the items that we were still showing.
                    let (changed_indices, clear_cache, num_unchanged_at_end) = if was_keeping_place {
                        (0..new_items.len(), true, 0)
                    } else {
                        (changed_indices, clear_cache, num_unchanged_at_end)
                    };

                    if new_items.is_empty() && !tl.items.is_empty() {
                        log!("process_timeline_updates(): timeline (had {} items) was cleared for room {}", tl.items.len(), tl.kind.room_id());
                        // Load the latest messages again, in order to be able to show something at least.
                        should_continue_backwards_pagination = true;
                    }

                    let first_change = if clear_cache { 0 } else { changed_indices.start };
                    let changes = ChangedItems::between(&tl.items, &new_items, first_change, num_unchanged_at_end);
                    // Knocks that were changed (answered or not) might need us to recalculate collapsed groups.
                    let changed_knocks = tl.pending_knocks.update(&tl.items, &new_items, &changes);

                    if !was_timeline_reset && !was_keeping_place {
                        tl.read_marker.animate_if_moved(cx, &tl.items, &new_items, &changes, &tl.state_event_groups);
                    }

                    // Whether older events were added, even if they're not visible (like in a collapsed group).
                    let added_older_events = new_items.iter().find_map(|i| i.as_event()?.event_id())
                        != tl.items.iter().find_map(|i| i.as_event()?.event_id());

                    // The items that were on screen when the portallist was last drawn,
                    // which we want to keep at the same places on screen (in the viewport)
                    // to prevent the view from jumping around.
                    let mut anchors = ScrollAnchors::take(&mut tl.scroll_anchors, portal_list, &tl.items, &tl.state_event_groups);
                    let added_at_front = first_change == 0 && added_older_events && !was_keeping_place;
                    let anchors_moved = anchors.refind(&tl.items, &new_items, added_at_front);

                    // New items shouldn't put the list at its end while a jump is already happening.
                    let jumping = tl.ongoing_jump.as_ref().is_some_and(|jump| portal_list.is_smooth_scrolling() == Some(jump.scroll_target));
                    if is_append {
                        // If the last event in the timeline was even partially visible, we auto-tail it to the end.
                        if tl.is_at_bottom && !jumping {
                            portal_list.smooth_scroll_to_end(cx, SCROLL_TO_BOTTOM_SPEED, None);
                        }
                        // Otherwise the new items are off-screen (or will be once the ongoing jump is done),
                        // so flag them on the jump to bottom button.
                        else {
                            show_unread_message_badge(cx, &jump_to_bottom_button, &tl.kind);
                        }
                    }

                    let has_more_history = clear_cache && !tl.backwards_pagination.is_fully_paginated();

                    if clear_cache {
                        tl.content_drawn_since_last_update.clear();
                        tl.profile_drawn_since_last_update.clear();
                    } else {
                        tl.forget_drawn([changed_indices.clone()]);
                        // An answer to a knock changes whether that (earlier) knock shows an invite button.
                        tl.forget_drawn(changed_knocks.iter().map(|&index| index..index + 1));
                        // A change to the room's settings changes what its (earlier) creation item says about them.
                        tl.forget_drawn(get_creation_item_to_redraw(&new_items, &changes).map(|index| index..index + 1));
                        // log!("process_timeline_updates(): changed_indices: {changed_indices:?}, items len: {}\ncontent drawn: {:#?}\nprofile drawn: {:#?}", items.len(), tl.content_drawn_since_last_update, tl.profile_drawn_since_last_update);
                    }

                    tl.items = new_items;
                    // A message the user already saw may have been edited to mention them, so it needs another receipt.
                    tl.last_sent_read_receipt = None;

                    let (groups, timeline) = tl.groups_and_timeline_info();
                    let regrouped = groups.rebuild_ranges(&timeline, changes.iter().map(|change| (change.new.clone(), change.len_change())));
                    // Regrouping can also change items outside of the given `changed_indices`,
                    // like a group's summary or the day divider above it,
                    // so we have to redraw those too just to be safe.
                    if !clear_cache {
                        tl.forget_drawn(regrouped);
                    }

                    // A knock that has been answered is now eligible to be included in a collapsed group.
                    let (groups, timeline) = tl.groups_and_timeline_info();
                    let regrouped = groups.regroup_around(&timeline, &changed_knocks);
                    tl.forget_drawn(regrouped);

                    if was_keeping_place && anchors.first_index().is_none() {
                        // None of the items that we were still showing are left, so the first one is the closest to the user's place.
                        portal_list.set_first_id_and_scroll_in_place(0, 0.0);
                        anchors = ScrollAnchors::at_list_position(portal_list, &tl.items, &tl.state_event_groups);
                    }
                    // Find the first item that is still in the same viewport position that it was before,
                    // and anchor our scroll position on that.
                    if let Some((first_id, first_scroll)) = anchors.pin(&tl.items, &tl.state_event_groups) {
                        if anchors_moved {
                            log!("process_timeline_updates(): keeping the view in place at index {first_id}, scroll {first_scroll}");
                            // Hide the tooltip when items move, as a hover-out event won't occur.
                            cx.widget_action(ui, TooltipAction::HoverOut);
                        }
                        portal_list.set_first_id_and_scroll_in_place(first_id, first_scroll);
                        if was_keeping_place {
                            // The end of the items that we were still showing isn't the end anymore, so stay there if the user was at it.
                            portal_list.set_tail_range(false);
                        }
                    }
                    else if portal_list.first_id() >= tl.items.len() {
                        log!("process_timeline_updates(): jumping to bottom: first_id {} is out of bounds for {} new items", portal_list.first_id(), tl.items.len());
                        portal_list.set_first_id_and_scroll(tl.items.len().saturating_sub(1), 0.0);
                        portal_list.set_tail_range(true);
                        jump_to_bottom_button.hide(cx);
                    }
                    anchors.remember_list_position(portal_list);
                    tl.scroll_anchors = Some(anchors);

                    // If the top of the timeline is still showing after getting older items,
                    // go ahead and paginate more so the user doesn't have to scroll up again manually.
                    if has_more_history {
                        if tl.has_older_content(portal_list.first_id()) {
                            // Something new showed up above, so the user can just keep scrolling up for more.
                            tl.paginate_again_when_done = false;
                        } else {
                            // Older events were added but they all went into the collapsed group at the top.
                            // This is still progress, but they're not obviously visible to the user.
                            // Keep going until older content becomes visible or we reach the timeline start.
                            should_continue_backwards_pagination = true;
                        }
                    }
                    items_changed = true;
                }

                TimelineUpdate::DroppedItems(items) => tl.dropped_items = items,

                TimelineUpdate::NewUnreadMessagesCount(unread_messages_count) => {
                    // Only main room timelines get a count on their unread badge,
                    // because the matrix SDK doesn't currently support querying unread message counts for threads.
                    if matches!(tl.kind, TimelineKind::MainRoom { .. }) {
                        jump_to_bottom_button.show_unread_message_badge(cx, unread_messages_count);
                    }
                }

                TimelineUpdate::TargetEventFound { target_event_id, index } => {
                    // log!("Target event found in room {}: {target_event_id}, index: {index}", tl.kind.room_id());
                    // Ignore a target-event-found result if we're no longer waiting on it.
                    if !loading_pane.is_searching_for(&target_event_id) {
                        continue;
                    }
                    // sanity check: ensure the target event is in the timeline at the given `index`.
                    let item = tl.latest_items().get(index);
                    let is_valid = item.is_some_and(|item|
                        item.as_event()
                            .is_some_and(|ev| ev.event_id() == Some(&target_event_id))
                    );

                    // log!("TargetEventFound: is_valid? {is_valid}. room {}, event {target_event_id}, index {index} of {}\n  --> item: {item:?}", tl.kind.room_id(), tl.items.len());
                    if is_valid {
                        // We successfully found the target event, so we can close the loading pane,
                        // reset the loading panestate to `None`, and stop issuing backwards pagination requests.
                        loading_pane.hide(cx);
                        // The user is going there, so there's no need to keep their place anymore.
                        tl.stop_keeping_place();
                        // It may have just been paginated in, so we can't scroll to it until it's been drawn.
                        self.deferred_jump = Some(DeferredJump::new(DeferredJumpKind::ScrollTo {
                            timeline_event_id: TimelineEventItemId::EventId(target_event_id),
                        }));
                    }
                    else {
                        // Here, the target event was not found in the current timeline,
                        // or we found it previously but it is no longer in the timeline (or has moved),
                        // which means we encountered an error and are unable to jump to the target event.
                        error!("Target event index {index} of {} is out of bounds for room {}", tl.latest_items().len(), tl.kind.room_id());
                        // Show this error in the loading pane, which should already be open.
                        loading_pane.search_failed(cx);
                    }

                    should_continue_backwards_pagination = false;
                    tl.paginate_again_when_done = false;

                    // redraw now before any other items get added to the timeline list.
                    self.view.redraw(cx);
                }

                TimelineUpdate::PaginationRunning(direction) => {
                    if direction == PaginationDirection::Backwards {
                        tl.backwards_pagination.mark_running();
                    } else {
                        error!("Unexpected PaginationRunning update in the Forwards direction");
                    }
                }

                TimelineUpdate::PaginationError { error, direction } => {
                    error!("Pagination error ({direction}) in {:?}: {error:?}", self.room_name_id);
                    let room_name = self.room_name_id.as_ref().map(|r| r.to_string());
                    let error_message = format!(
                        "Failed to load earlier messages in \"{}\": {}",
                        room_name.as_deref().unwrap_or(UNNAMED_ROOM),
                        utils::stringify_timeline_load_error(&error),
                    );
                    // If this ended a search, the loading pane says why.
                    if direction == PaginationDirection::Backwards && loading_pane.is_searching() {
                        loading_pane.show_error(cx, error_message);
                    }
                    // If this only kept us from getting back to the user's place, the notice after the last message says so.
                    else if tl.loads_at_top(portal_list.first_id()) {
                        enqueue_popup_notification(error_message, PopupKind::Error, Some(10.0));
                    }
                    // Normally, we don't automatically retry after a failure, as it's not
                    // really that valuable when the user can just try to scroll again.
                    tl.paginate_again_when_done = false;
                    if direction == PaginationDirection::Backwards {
                        tl.backwards_pagination.mark_error();
                        tl.last_pagination_error_at = Some(Instant::now());
                        if let Some(place) = tl.kept_place.as_mut() {
                            place.num_failures += 1;
                        }
                    }
                    should_continue_backwards_pagination = false;
                }

                TimelineUpdate::PaginationCompleted { is_fully_paginated, direction } => {
                    if direction == PaginationDirection::Backwards {
                        // The backend sends the page's items before this completion notice.
                        // We've handled those items by now, so we can mark the request as finished.
                        tl.backwards_pagination.mark_completed(is_fully_paginated);
                        tl.last_pagination_error_at = None;
                        if let Some(place) = tl.kept_place.as_mut() {
                            place.num_failures = 0;
                            // There's nothing left to load that could get us back to the user's place.
                            place.is_over |= is_fully_paginated;
                        }
                    } else {
                        error!("Unexpected PaginationCompleted update in the Forwards direction");
                    }
                }
                TimelineUpdate::EventDetailsFetched {event_id, result } => {
                    if let Err(_e) = result {
                        error!("Failed to fetch details fetched for event {event_id} in room {}. Error: {_e:?}", tl.kind.room_id());
                    }
                    // Here, to be most efficient, we could redraw only the updated event,
                    // but for now we just fall through and let the final `redraw()` call re-draw the whole timeline view.
                }
                TimelineUpdate::ThreadSummaryDetailsFetched {
                    thread_root_event_id,
                    timeline_item_index,
                    num_replies,
                    latest_reply_preview_text,
                } => {
                    tl.pending_thread_summary_fetches.remove(&thread_root_event_id);
                    let event_id_matches_at_index = tl.items
                        .get(timeline_item_index)
                        .and_then(|item| item.as_event())
                        .and_then(|ev| ev.event_id())
                        .is_some_and(|id| id == thread_root_event_id);
                    let sdk_num_replies = tl.items
                        .get(timeline_item_index)
                        .filter(|_| event_id_matches_at_index)
                        .or_else(|| tl.items.iter().find(|item| item.as_event().and_then(|ev| ev.event_id()) == Some(&*thread_root_event_id)))
                        .and_then(|item| item.as_event()?.content().thread_summary())
                        .map_or(0, |summary| summary.num_replies);
                    tl.fetched_thread_summaries.insert(
                        thread_root_event_id.clone(),
                        FetchedThreadSummary {
                            num_replies,
                            latest_reply_preview_text,
                            sdk_num_replies_at_fetch: sdk_num_replies,
                        },
                    );
                    if event_id_matches_at_index {
                        tl.content_drawn_since_last_update
                            .remove(timeline_item_index .. timeline_item_index + 1);
                    } else {
                        tl.content_drawn_since_last_update.clear();
                    }
                }
                TimelineUpdate::RoomMembersSynced => {
                    // log!("process_timeline_updates(): room members fetched for room {}", tl.kind.room_id());
                    // Now that the full room members list has been synced in the background,
                    // we need to actually get the new list for use in this room screen.
                    submit_async_request(MatrixRequest::GetRoomMembers {
                        timeline_kind: tl.kind.clone(),
                        memberships: LISTED_MEMBERSHIPS,
                        local_only: true,
                    });
                    // Here, to be most efficient, we could redraw only the user avatars and names in the timeline,
                    // but for now we just fall through and let the final `redraw()` call re-draw the whole timeline view.
                }
                TimelineUpdate::RoomMembersListFetched { members, is_complete } => {
                    // Store room members directly in TimelineUiState
                    tl.room_members = Some(Arc::new(members));
                    tl.were_all_members_fetched |= is_complete;
                    self.view.room_input_bar(cx, ids!(room_input_bar))
                        .set_room_context(cx, ui, tl.kind.clone(), tl.room_members.clone());
                    self.view.room_pane_dock(cx, ids!(room_pane_dock))
                        .set_room_members(cx, tl.room_members.clone());
                },
                TimelineUpdate::RoomMembersListFetchFailed { error } => {
                    // Keep showing any members fetched earlier.
                    if tl.room_members.is_none() {
                        self.view.room_pane_dock(cx, ids!(room_pane_dock)).set_room_members_error(cx, error);
                    }
                }
                TimelineUpdate::MediaFetched(_request) => {
                    log!("process_timeline_updates(): media fetched for room {}", tl.kind.room_id());
                    // Here, to be most efficient, we could redraw only the media items in the timeline,
                    // but for now we just fall through and let the final `redraw()` call re-draw the whole timeline view.
                }
                TimelineUpdate::MessageEdited { timeline_event_item_id: timeline_event_id, result } => {
                    self.view.room_input_bar(cx, ids!(room_input_bar))
                        .handle_edit_result(cx, timeline_event_id, result);
                }
                TimelineUpdate::EditRejected(edit) => {
                    // We get this again if this timeline gets loaded again.
                    let is_known = tl.rejected_edits.iter().any(|known| known.transaction_id == edit.transaction_id)
                        || self.view.room_input_bar(cx, ids!(room_input_bar)).has_rejected_edit(cx, &edit.transaction_id);
                    if !is_known {
                        tl.rejected_edits.push(edit);
                    }
                }
                TimelineUpdate::TypingUsers { users } => {
                    // This update loop should be kept tight & fast, so all we do here is
                    // save the list of typing users for future use after the loop exits.
                    // Then, we "process" it later (by turning it into a string) after the
                    // update loop has completed, which avoids unnecessary expensive work
                    // if the list of typing users gets updated many times in a row.
                    typing_users = Some(users);
                }
                TimelineUpdate::IdentityResets(resets) => {
                    identity_resets = Some(resets);
                }
                TimelineUpdate::PinnedEventIds(pinned_events) => {
                    self.pinned_events = pinned_events;
                    // We need to redraw any events that might have been pinned or unpinned
                    // in order to have all events properly reflect their pinned state.
                    // However, it's intractable to find exactly which events in the timeline
                    // had a change in their pinned state, so we just clear all draw caches.
                    tl.content_drawn_since_last_update.clear();
                    tl.profile_drawn_since_last_update.clear();
                }
                TimelineUpdate::Unreads(unreads) => {
                    tl.unread_jumps.set_unreads(unreads, &tl.items);
                    has_new_unreads = true;
                }
                TimelineUpdate::UserPowerLevels(user_power_levels) => {
                    tl.user_power = user_power_levels;
                    self.view.room_input_bar(cx, ids!(room_input_bar))
                        .update_room_state(cx, tl.kind.room_id(), tl.tombstone_info.as_ref(), user_power_levels, self.not_joined.as_ref());
                    // We need to redraw all events in order to reflect the new power levels,
                    // e.g., for the message context menu to be correctly populated.
                    tl.content_drawn_since_last_update.clear();
                    tl.profile_drawn_since_last_update.clear();
                }
                TimelineUpdate::Tombstoned(successor_room_details) => {
                    tl.tombstone_info = Some(successor_room_details);
                    self.view.room_input_bar(cx, ids!(room_input_bar))
                        .update_room_state(cx, tl.kind.room_id(), tl.tombstone_info.as_ref(), tl.user_power, self.not_joined.as_ref());
                }
                TimelineUpdate::RoomEncrypted => {
                    tl.is_encrypted = true;
                    self.view.room_input_bar(cx, ids!(room_input_bar))
                        .update_encryption_state(cx, true);
                }
                TimelineUpdate::MediaRules(media_rules) => {
                    tl.media_rules = media_rules;
                    self.view.room_input_bar(cx, ids!(room_input_bar)).set_media_rules(media_rules);
                    // Re-populate every message, which shows or hides its images.
                    tl.content_drawn_since_last_update.clear();
                }
                TimelineUpdate::KeywordRules(keyword_rules) => {
                    // Other changes to the push rules (e.g., a room's notification setting) don't change these.
                    if tl.keyword_rules != keyword_rules {
                        tl.keyword_rules = keyword_rules;
                        // Re-populate every message, which highlights the keywords that highlighted it.
                        tl.content_drawn_since_last_update.clear();
                    }
                }
                TimelineUpdate::UserReadReceiptFetched { user_id, event_id } => {
                    if self.pending_read_receipt_jump.take_if(|u| *u == user_id).is_none() {
                        continue;
                    }
                    let name = display_name_or_user_id(cx, tl.kind.room_id(), user_id);
                    if let Some(event_id) = event_id {
                        jump_to_read_receipt = Some((event_id, format!("the latest event seen by {name}")));
                    } else {
                        enqueue_popup_notification(
                            format!("Couldn't find the last-seen event of {name} in this {}.", tl.kind.desc()),
                            PopupKind::Error,
                            Some(6.0),
                        );
                    }
                }
                TimelineUpdate::LinkPreviewFetched => {
                    // fall through to this item being redrawn
                }
                TimelineUpdate::FileUploadStarted { upload_id, file_name, in_reply_to, abort_handle } => {
                    self.view.room_input_bar(cx, ids!(room_input_bar))
                        .handle_file_upload_started(cx, upload_id, &file_name, in_reply_to.as_ref(), abort_handle, tl.kind.clone());
                }
                TimelineUpdate::FileUploadQueuing { upload_id, transaction_id } => {
                    self.view.room_input_bar(cx, ids!(room_input_bar))
                        .set_upload_as_queued(cx, upload_id, transaction_id, tl.is_encrypted);
                }
                TimelineUpdate::FileUploadProgress { upload_id, current_bytes, total_bytes } => {
                    self.view.room_input_bar(cx, ids!(room_input_bar))
                        .set_upload_progress(cx, upload_id, current_bytes, total_bytes);
                }
                TimelineUpdate::LocalEchoProgress { new_items } => {
                    // we don't have to do anything except update the timeline items and redraw.
                    if let Some(place) = tl.kept_place.as_mut() {
                        place.latest_items = new_items;
                    } else {
                        tl.items = new_items;
                    }
                    portal_list.redraw(cx);
                }
                TimelineUpdate::SendFailedBeforeBeingQueued { message, replied_to } => {
                    // Every message in a separate thread also has a `replied_to` field,
                    // which is just there to indicate that its part of a threaded reply to the thread room message.
                    // Obviously those shouldn't be treated as a "reply" to restore as the replying_preview.
                    let real_reply = replied_to.as_ref().filter(
                        |reply| !matches!(reply.enforce_thread, EnforceThread::Threaded(ReplyWithinThread::No))
                    );
                    let replied_to_item = real_reply
                        .and_then(|reply| index_of_event(&tl.items, &reply.event_id, tl.items.len(), MAX_ITEMS_TO_SEARCH_THROUGH))
                        .and_then(|index| tl.items.get(index)?.as_event().cloned())
                        .map(|event_tl_item| {
                            let replied_to_info = EmbeddedEvent::from_timeline_item(&event_tl_item);
                            (event_tl_item, replied_to_info)
                        });
                    if real_reply.is_some() && replied_to_item.is_none() {
                        enqueue_popup_notification(
                            "Your unsent reply was restored, but the message you were replying to is no longer loaded. Please reply to it again.",
                            PopupKind::Warning,
                            Some(10.0),
                        );
                    }
                    self.view.room_input_bar(cx, ids!(room_input_bar))
                        .restore_unsent_message(cx, &message, replied_to_item, &tl.kind);
                }
                TimelineUpdate::FileUploadError { upload_id, error, retryable_upload } => {
                    self.view.room_input_bar(cx, ids!(room_input_bar))
                        .show_upload_error(cx, upload_id, &error, retryable_upload);
                }
                TimelineUpdate::FileUploadComplete { upload_id } => {
                    self.view.room_input_bar(cx, ids!(room_input_bar))
                        .hide_upload_progress(cx, upload_id);
                }
                TimelineUpdate::AttachmentDownloadFinished(mxc, result) => {
                    if let Some(entry) = tl.pending_downloads.iter_mut().find(|p| p.mxc == mxc) {
                        entry.state = match result {
                            Ok(()) => PendingDownloadState::JustSucceeded,
                            Err(_) => PendingDownloadState::JustFailed,
                        };
                    }
                    portal_list.redraw(cx);
                }
                TimelineUpdate::AttachmentDownloadResultExpired(mxc) => {
                    tl.pending_downloads.retain(|p| p.mxc != mxc || p.state == PendingDownloadState::InProgress);
                    portal_list.redraw(cx);
                }
                TimelineUpdate::AttachmentDownloadReset(mxc) => {
                    tl.pending_downloads.retain(|p| p.mxc != mxc);
                    portal_list.redraw(cx);
                }
                TimelineUpdate::PollVote { poll_start_event_id, vote } => {
                    tl.update_poll_vote(poll_start_event_id, vote);
                }
            }
        }
        if num_updates > 0 {
            items_changed |= tl.update_dropped_items(portal_list);
        }
        tl.forget_synced_poll_votes();

        // Put a rejected edit back into the editing pane, once we've loaded the edited message and unless that pane is in use.
        // A poll has its own editor, so an edit of one waits until the user edits that poll again.
        if !tl.rejected_edits.is_empty() && !self.view.room_input_bar(cx, ids!(room_input_bar)).is_editing(cx) {
            let loaded = tl.rejected_edits.iter().enumerate().filter(|(_, edit)| edit.poll.is_none()).find_map(|(edit_index, edit)| {
                // The edited message can be far up the timeline, so we search all of it.
                let index = index_of_event(&tl.items, &edit.event_id, tl.items.len(), tl.items.len())?;
                Some((edit_index, tl.items.get(index)?.as_event()?.clone()))
            });
            if let Some((edit_index, event_tl_item)) = loaded {
                let edit = tl.rejected_edits.remove(edit_index);
                self.view.room_input_bar(cx, ids!(room_input_bar)).show_rejected_edit(cx, event_tl_item, edit);
            }
        }

        // If older items came in during a jump, its target is now at a different index,
        // so re-start the jump procedure that targets it (unless another jump is already waiting).
        if self.deferred_jump.is_none()
            && let Some(OngoingJump { timeline_event_id, .. }) = tl.ongoing_jump.take_if(|jump|
                portal_list.is_smooth_scrolling() == Some(jump.scroll_target)
                && !tl.items.get(jump.item_id).is_some_and(|item| is_timeline_event(item, &jump.timeline_event_id))
            )
        {
            self.deferred_jump = Some(DeferredJump::new(DeferredJumpKind::ScrollTo { timeline_event_id }));
        }

        if items_changed {
            (tl.index_of_last_own_sent, tl.index_of_first_own_failed) =
                own_send_indices(&tl.items, tl.kind.thread_root_event_id().is_none());
        }

        // A failed message may not be shown yet if we're keeping the user's place.
        let index_of_first_own_failed = if tl.kept_place.is_some() {
            own_send_indices(tl.latest_items(), tl.kind.thread_root_event_id().is_none()).1
        } else {
            tl.index_of_first_own_failed
        };
        let blocked_send = index_of_first_own_failed
            .and_then(|i| tl.latest_items().get(i))
            .and_then(|item| item.as_event())
            .and_then(|event| match event.send_state() {
                Some(EventSendState::SendingFailed { error, .. }) => Some(BlockedSend {
                    timeline_kind: tl.kind.clone(),
                    timeline_event_id: event.identifier(),
                    error: error.clone(),
                }),
                _ => None,
            });

        if let Some(is_fully_paginated) = tl.backwards_pagination.take_completed_result() {
            if is_fully_paginated {
                tl.paginate_again_when_done = false;
                should_continue_backwards_pagination = false;
                has_searched_everything = true;
            } else {
                // Check the updated scroll anchors after the new page of events has actually arrived.
                should_continue_backwards_pagination |= 
                    std::mem::take(&mut tl.paginate_again_when_done)
                    || tl.backwards_pagination.needs_more_history(
                        portal_list.first_id() <= 2,
                        tl.has_older_content(portal_list.first_id()),
                        true,
                        loading_pane.is_searching(),
                    );
            }
        }

        // If we're searching for an event, we must always keep back paginating until the search ends.
        if should_continue_backwards_pagination {
            tl.paginate_backwards();
        }
        top_space.set_visible(cx, tl.backwards_pagination.is_loading() && tl.loads_at_top(portal_list.first_id()));

        self.view.failed_send_banner(cx, ids!(failed_send_banner))
            .show_or_hide(cx, blocked_send);

        if let Some(resets) = identity_resets {
            self.view.identity_reset_banner(cx, ids!(identity_reset_banner))
                .show_or_hide(cx, resets.into_iter().next());
        }

        // We unsubscribe once typing notices are hidden, but one might've already been in flight.
        if let Some(users) = typing_users
            && cx.global::<AppPreferencesGlobal>().0.show_typing_notices
        {
            self.view
                .typing_notice(cx, ids!(typing_notice))
                .show_or_hide(cx, &users, Animate::Yes);
        }

        if loading_pane.is_searching() {
            self.check_search_for_unread_message(cx, &loading_pane, has_searched_everything, has_new_unreads);
        }

        if let Some((event_id, searching_for)) = jump_to_read_receipt {
            // This jump supersedes any search already showing, so close that one out first.
            loading_pane.hide(cx);
            self.jump_to_event(cx, &event_id, None, searching_for, portal_list, &loading_pane);
        }

        if num_updates > 0 {
            self.view.room_info_strip(cx, ids!(room_info_strip)).update();
            // log!("Applied {} timeline updates for room {}, redrawing with {} items...", num_updates, tl.kind.room_id(), tl.items.len());
            self.redraw(cx);
        }
    }


    /// Handles a link being clicked in any child widgets of this RoomScreen.
    ///
    /// Returns `true` if the given `action` was handled as a link click.
    fn handle_link_clicked(
        &mut self,
        cx: &mut Cx,
        action: &Action,
        pane: &UserProfileSlidingPaneRef,
        loading_pane: &LoadingPaneRef,
        portal_list: &PortalListRef,
    ) -> bool {
        let (url, matrix_id) = if let HtmlLinkAction::Clicked { url, .. } = action.as_widget_action().cast() {
            let matrix_id = utils::parse_matrix_link(&url).map(|(matrix_id, _via)| matrix_id);
            (url, matrix_id)
        } else if let RobrixHtmlLinkAction::ClickedMatrixLink { url, matrix_id, .. } = action.as_widget_action().cast() {
            (url, Some(matrix_id))
        } else {
            return false;
        };
        // A link to media opens in the image viewer, along with who sent the message it's in.
        let mxc_uri = <&MxcUri>::from(url.as_str());
        if mxc_uri.is_valid() {
            let message = action.as_widget_action()
                .and_then(|action| action.group.as_ref())
                .and_then(|group| portal_list.borrow()?.items().iter()
                    .find_map(|(index, item)| (item.widget.widget_uid() == group.item_uid).then_some(*index))
                )
                .and_then(|index| {
                    let tl = self.tl_state.as_ref()?;
                    Some((tl.kind.clone(), tl.items.get(index)?.as_event()?.clone()))
                });
            open_mxc_media(cx, mxc_uri, message);
            return true;
        }

        let (room_or_alias_id, event_id) = match matrix_id {
            Some(MatrixId::Room(room_id)) => (room_id.into(), None),
            Some(MatrixId::RoomAlias(alias)) => (alias.into(), None),
            Some(MatrixId::Event(room_or_alias_id, event_id)) => (room_or_alias_id, Some(event_id)),
            Some(MatrixId::User(user_id)) => {
                let Some(room_name_id) = self.room_name_id.as_ref() else {
                    utils::open_url(&url);
                    return true;
                };
                // There is no synchronous way to get the user's full profile info
                // including the details of their room membership,
                // so we fill in with the details we *do* know currently
                // and then show the UserProfileSlidingPane immediately.
                // Then, the UserProfileSlidingPane itself will fire off an async request
                // to get the rest of the details.
                self.show_user_profile(
                    cx,
                    pane,
                    UserProfilePaneInfo {
                        user_profile: UserProfile {
                            user_id,
                            username: None,
                            avatar_state: AvatarState::Unknown,
                        },
                        room: Some(RoomMembershipInfo {
                            room_id: room_name_id.room_id().clone(),
                            room_name: room_name_id.to_string(),
                            room_member: None,
                        }),
                    },
                );
                return true;
            }
            _ => {
                utils::open_url(&url);
                return true;
            }
        };
        let link = RoomLink { room_or_alias_id, event_id, url };

        // Fast path: first check the rooms list to see if we already know the room.
        let rooms_list_ref = cx.get_global::<RoomsListRef>();
        let known_room = match <&RoomId>::try_from(&*link.room_or_alias_id) {
            Ok(room_id) => rooms_list_ref.get_room_name(&room_id.to_owned()),
            Err(alias) => rooms_list_ref.get_room_name_by_alias(alias),
        };
        let known_room_state = known_room.as_ref().and_then(|rn| rooms_list_ref.get_room_state(rn.room_id()));
        let destination = match (&known_room, known_room_state, &link.event_id) {
            (Some(room_name_id), Some(RoomState::Invited), _) => Some(RoomLinkDestination::Invite(room_name_id.clone())),
            (Some(room_name_id), Some(RoomState::Joined), None) => Some(RoomLinkDestination::Timeline {
                room_name_id: room_name_id.clone(),
                timeline_kind: TimelineKind::MainRoom { room_id: room_name_id.room_id().clone() },
            }),
            (Some(room_name_id), Some(RoomState::Joined), Some(event_id)) => self.tl_state.as_ref()
                .filter(|tl| tl.kind.room_id() == room_name_id.room_id()
                    && index_of_event(&tl.items, event_id, tl.items.len(), MAX_ITEMS_TO_SEARCH_THROUGH).is_some()
                )
                .map(|tl| RoomLinkDestination::Timeline { room_name_id: room_name_id.clone(), timeline_kind: tl.kind.clone() }),
            _ => None,
        };
        match destination {
            Some(destination) => self.show_link_destination(cx, &link, &destination, loading_pane, portal_list),
            None => {
                loading_pane.start_resolving_link(cx, link.clone());
                submit_async_request(MatrixRequest::ResolveRoomLink {
                    link,
                    known_room_id: known_room.map(|rn| rn.room_id().clone()),
                });
                self.redraw(cx);
            }
        }
        true
    }

    /// Returns `true` if this RoomScreen's timeline shows the given event from the given timeline.
    fn is_event_in_this_timeline(&self, timeline_kind: &TimelineKind, event_id: &OwnedEventId) -> bool {
        // A thread's timeline also includes its root message.
        self.tl_state.as_ref().is_some_and(|tl|
            &tl.kind == timeline_kind || tl.kind.thread_root_event_id() == Some(event_id)
        )
    }

    /// Shows the given destination of a clicked link to a room, space, or event.
    fn show_link_destination(
        &mut self,
        cx: &mut Cx,
        link: &RoomLink,
        destination: &RoomLinkDestination,
        loading_pane: &LoadingPaneRef,
        portal_list: &PortalListRef,
    ) {
        let (room_name_id, navigation) = match destination {
            RoomLinkDestination::Timeline { room_name_id, timeline_kind } => match &link.event_id {
                Some(event_id) => {
                    let description = String::from("the linked message");
                    if self.is_event_in_this_timeline(timeline_kind, event_id) {
                        self.jump_to_event(cx, event_id, None, description, portal_list, loading_pane);
                        return;
                    }
                    (room_name_id, NavigateToLinkAction::Event {
                        room_name_id: room_name_id.clone(),
                        timeline_kind: timeline_kind.clone(),
                        event_id: event_id.clone(),
                        description,
                    })
                }
                None if self.timeline_kind.as_ref() == Some(timeline_kind) => {
                    enqueue_popup_notification(
                        "You are already viewing that room.",
                        PopupKind::Info,
                        Some(4.0),
                    );
                    return;
                }
                None => (room_name_id, NavigateToLinkAction::Screen(room_pane::timeline_screen(room_name_id, timeline_kind))),
            },
            RoomLinkDestination::Space(space_name_id) => {
                cx.action(AppStateAction::NavigateToSpace { space_name_id: space_name_id.clone() });
                return;
            }
            RoomLinkDestination::Invite(room_name_id) => (
                room_name_id,
                NavigateToLinkAction::Screen(SelectedRoom::InvitedRoom { room_name_id: room_name_id.clone() }),
            ),
            RoomLinkDestination::NotJoined => {
                cx.action(NavigationBarAction::GoToAddRoom { search_for: Some(link.url.clone()) });
                return;
            }
        };
        enqueue_rooms_list_update(RoomsListUpdate::ScrollToRoom(room_name_id.room_id().clone()));
        cx.action(navigation);
    }

    /// Handles image clicks in message content by opening the image viewer.
    fn handle_image_click(
        &mut self,
        cx: &mut Cx,
        mxc_uri: Option<MediaSource>,
        texture: Option<Texture>,
        item_id: usize,
    ) {
        let Some(media_source) = mxc_uri else {
            return;
        };
        let Some(tl_state) = self.tl_state.as_ref() else { return };
        let Some(event_tl_item) = tl_state.items.get(item_id).and_then(|item| item.as_event()) else { return };

        let timestamp_millis = event_tl_item.timestamp();
        let image_details = get_image_file_details(event_tl_item);
        let downloadable = Some(DownloadableAttachment {
            media_source: media_source.clone(),
            filename: image_details.name.clone(),
            size: image_details.size_in_bytes,
            kind: DownloadKind::Image,
        });
        cx.action(ImageViewerAction::Show(LoadState::Loading(
            texture.clone(),
            Some(ImageViewerMetaData {
                image_name: image_details.name,
                image_caption: image_details.caption,
                image_format: image_details.format,
                image_file_size: image_details.size_in_bytes,
                timestamp: unix_time_millis_to_datetime(timestamp_millis),
                avatar_parameter: Some((
                    tl_state.kind.clone(),
                    event_tl_item.clone(),
                )),
                downloadable,
            }),
        )));

        fetch_full_image_for_viewer(media_source);
    }

    /// Looks up the event specified by the given message details in the given timeline.
    ///
    /// This will first try an instant index-based lookup via `details.item_id`,
    /// and then fall back to searching the timeline in reverse for the `details.event_id`
    /// if the index is "stale", meaning the timeline items have changed (e.g., due to pagination)
    /// since the message context menu was opened or the `MessageAction` was received by the `RoomScreen`.
    ///
    /// We search in reverse because it is far more likely that the user is interacting
    /// with an event that is close to the end of the timeline.
    fn find_event_in_timeline<'a>(
        items: &'a Vector<Arc<TimelineItem>>,
        details: &MessageDetails,
    ) -> Option<&'a EventTimelineItem> {
        let Some(target_event_id) = details.event_id() else {
            // A local echo doesn't have an event ID yet, so we can only find it via its index.
            return items.get(details.item_id)?.as_event()
                .filter(|ev| ev.identifier() == details.timeline_event_id);
        };
        if let Some(event) = items.get(details.item_id)
            .and_then(|item| item.as_event())
            .filter(|ev| ev.event_id().is_some_and(|id| id == target_event_id))
        {
            return Some(event);
        }
        let index = index_of_event(items, target_event_id, items.len(), MAX_ITEMS_TO_SEARCH_THROUGH)?;
        items.get(index).and_then(|item| item.as_event())
    }

    /// Registers a pending download for a media transfer (e.g., download, share)
    /// and shows the loading spinner, then calls `start` to kick off the transfer.
    ///
    /// Does nothing if a transfer of that attachment is already in progress.
    fn begin_media_transfer(
        &mut self,
        cx: &mut Cx,
        portal_list: &PortalListRef,
        info: &DownloadableAttachment,
        kind: TransferKind,
        start: impl FnOnce(DownloadableAttachment, TimelineUpdateSenderOption),
    ) {
        let Some(tl) = self.tl_state.as_mut() else { return };
        let mxc = media_source_mxc(&info.media_source);
        if let Some(i) = tl.pending_downloads.iter().position(|p| &p.mxc == mxc) {
            if tl.pending_downloads[i].state == PendingDownloadState::InProgress {
                enqueue_already_downloading_notification();
                return;
            }
            // A finished transfer is only showing its status, which the new transfer replaces.
            tl.pending_downloads.swap_remove(i);
        }
        tl.pending_downloads.push(PendingDownload {
            mxc: mxc.clone(),
            state: PendingDownloadState::InProgress,
            kind,
        });
        portal_list.redraw(cx);
        let update_sender = tl.media_cache.timeline_update_sender().cloned();
        start(info.clone(), update_sender);
    }

    /// Handles any [`MessageAction`]s received by this RoomScreen.
    fn handle_message_actions(
        &mut self,
        cx: &mut Cx,
        actions: &ActionsBuf,
        portal_list: &PortalListRef,
        loading_pane: &LoadingPaneRef,
        scope: &mut Scope,
    ) {
        let room_screen_widget_uid = self.widget_uid();
        for action in actions {
            match action.as_widget_action().widget_uid_eq(room_screen_widget_uid).cast_ref() {
                MessageAction::React { details, reaction } => {
                    let Some(tl) = self.tl_state.as_ref() else { return };
                    let reactions = Self::find_event_in_timeline(&tl.items, details).map(|event_tl_item| event_tl_item.reactions());
                    let is_adding = toggle_reaction(cx, &tl.kind, &details.timeline_event_id, reactions, reaction);
                    // Make sure that the user sees the reaction they added, so they know it went through.
                    self.reaction_to_reveal = is_adding.then(|| ReactionToReveal::new(details, reaction));
                }
                MessageAction::OpenReactionPicker { details, anchor_rect } => {
                    let Some(tl) = self.tl_state.as_ref() else { return };
                    let reactions = Self::find_event_in_timeline(&tl.items, details).map(|event_tl_item| event_tl_item.reactions());
                    get_emoji_picker_popup(cx).show_reaction_picker(cx, details.clone(), reactions, *anchor_rect);
                }
                MessageAction::Reply(details) => {
                    let Some(tl) = self.tl_state.as_ref() else { return };
                    if let Some(event_tl_item) = Self::find_event_in_timeline(&tl.items, details).cloned() {
                        let replied_to_info = EmbeddedEvent::from_timeline_item(&event_tl_item);
                        self.view.room_input_bar(cx, ids!(room_input_bar))
                            .show_replying_to(cx, (event_tl_item, replied_to_info), &tl.kind);
                    }
                    else {
                        enqueue_popup_notification(
                            "Could not find message in timeline to reply to. Please try again.",
                            PopupKind::Error,
                            Some(5.0),
                        );
                        error!("MessageAction::Reply: couldn't find event [{}] {:?} to reply to in room {:?}",
                            details.item_id,
                            details.timeline_event_id,
                            self.room_id(),
                        );
                    }
                }
                MessageAction::ReplyInThread(details) => {
                    let Some(room_name_id) = self.room_name_id.clone() else {
                        error!("BUG: MessageAction::ReplyInThread: room_name_id was None in room {:?}", self.room_id());
                        continue;
                    };
                    // If this message was already part of a thread, use that thread root.
                    // If not, use the message's event ID as the root for a new thread.
                    let Some(thread_root_event_id) = details.thread_root_event_id.clone()
                        .or_else(|| details.event_id().cloned())
                    else {
                        enqueue_popup_notification(
                            "Cannot reply in thread to an unsent message.",
                            PopupKind::Error,
                            Some(5.0),
                        );
                        continue;
                    };
                    let thread_kind = TimelineKind::Thread {
                        room_id: room_name_id.room_id().clone(),
                        thread_root_event_id: thread_root_event_id.clone(),
                    };
                    if self.timeline_kind.as_ref() == Some(&thread_kind) {
                        // We're already viewing this thread, so just focus the input bar.
                        self.focus_input_bar_after_draw(cx);
                    } else {
                        // Emit an action to open the thread's RoomScreen
                        // and tell it to grab key focus once it's drawn.
                        input_bar_focus::request(cx, thread_kind);
                        cx.widget_action(
                            room_screen_widget_uid,
                            RoomsListAction::Selected(SelectedRoom::Thread {
                                room_name_id,
                                thread_root_event_id,
                            }),
                        );
                    }
                }
                MessageAction::Edit(details) => {
                    let Some(tl) = self.tl_state.as_mut() else { return };
                    if let Some(event_tl_item) = Self::find_event_in_timeline(&tl.items, details) {
                        start_editing(cx, &self.view, event_tl_item.clone(), tl.kind.clone(), &mut tl.rejected_edits);
                    }
                    else {
                        enqueue_popup_notification(
                            "Could not find message in timeline to edit. Please try again.",
                            PopupKind::Error,
                            Some(5.0),
                        );
                        error!("MessageAction::Edit: couldn't find event [{}] {:?} to edit in room {:?}",
                            details.item_id,
                            details.timeline_event_id,
                            self.room_id(),
                        );
                    }
                }
                MessageAction::MentionSender { user_id, name } => {
                    self.view.room_input_bar(cx, ids!(room_input_bar)).insert_mention(cx, user_id, name);
                }
                MessageAction::EditLatest => {
                    let Some(tl) = self.tl_state.as_mut() else { return };
                    if let Some(latest_sent_msg) = tl.latest_items()
                        .iter()
                        .rev()
                        .take(MAX_ITEMS_TO_SEARCH_THROUGH)
                        .find_map(|item| item.as_event().filter(|ev| is_editable(ev)).cloned())
                    {
                        start_editing(cx, &self.view, latest_sent_msg, tl.kind.clone(), &mut tl.rejected_edits);
                    }
                    else {
                        enqueue_popup_notification(
                            "No recent message available to edit. Please manually select a message to edit.",
                            PopupKind::Warning,
                            Some(5.0),
                        );
                    }
                }
                MessageAction::VoteInPoll { details, answers } => {
                    let Some(tl) = self.tl_state.as_mut() else { return };
                    let Some(poll_start_event_id) = details.event_id() else { continue };
                    let vote = ChosenPollVote {
                        answers: answers.clone(),
                        chosen_at: MilliSecondsSinceUnixEpoch::now(),
                        status: PollVoteStatus::of_new_vote(),
                    };
                    // The poll keeps showing this vote while it's being sent, even if it's redrawn from scratch.
                    tl.update_poll_vote(poll_start_event_id.clone(), vote.clone());
                    submit_async_request(MatrixRequest::RespondToPoll {
                        room_id: tl.kind.room_id().clone(),
                        poll_start_event_id: poll_start_event_id.clone(),
                        vote,
                    });
                }
                MessageAction::EndPoll(details) => {
                    let Some(tl) = self.tl_state.as_ref() else { return };
                    let Some(poll_start_event_id) = details.event_id().cloned() else { continue };
                    let timeline_kind = tl.kind.clone();
                    let content = ConfirmationModalContent {
                        title_text: "End Poll".into(),
                        body_text: "Are you sure you want to end this poll? Nobody will be able to vote anymore, \
                            and everyone will see the final results.".into(),
                        accept_button_text: Some("End Poll".into()),
                        on_accept_clicked: Some(Box::new(move |_cx| {
                            submit_async_request(MatrixRequest::EndPoll { timeline_kind, poll_start_event_id });
                        })),
                        ..Default::default()
                    };
                    cx.action(PositiveConfirmationModalAction::Show(RefCell::new(Some(content))));
                }
                MessageAction::Pin(details) => {
                    let Some(tl) = self.tl_state.as_ref() else { return };
                    if let Some(event_id) = details.event_id() {
                        submit_async_request(MatrixRequest::PinEvent {
                            room_id: tl.kind.room_id().clone(),
                            event_id: event_id.clone(),
                            pin: true,
                        });
                    } else {
                        enqueue_popup_notification(
                            "This event cannot be pinned.",
                            PopupKind::Error,
                            Some(5.0),
                        );
                    }
                }
                MessageAction::Unpin(details) => {
                    let Some(tl) = self.tl_state.as_ref() else { return };
                    if let Some(event_id) = details.event_id() {
                        confirm_unpin_message(cx, tl.kind.room_id().clone(), event_id.clone(), false);
                    } else {
                        enqueue_popup_notification(
                            "This event cannot be unpinned.",
                            PopupKind::Error,
                            Some(5.0),
                        );
                    }
                }
                MessageAction::CopyText(details) => {
                    let Some(tl) = self.tl_state.as_ref() else { return };
                    if let Some(event_tl_item) = Self::find_event_in_timeline(&tl.items, details) {
                        cx.copy_to_clipboard(&plaintext_body_of_timeline_item(event_tl_item));
                    }
                    else {
                        enqueue_popup_notification(
                            "Could not find message in timeline to copy text from. Please try again.",
                            PopupKind::Error,
                            Some(5.0),
                        );
                        error!("MessageAction::CopyText: couldn't find event [{}] {:?} to copy text from in room {}",
                            details.item_id,
                            details.timeline_event_id,
                            tl.kind.room_id(),
                        );
                    }
                }
                MessageAction::CopyHtml(details) => {
                    let Some(tl) = self.tl_state.as_ref() else { return };
                    // The logic for getting the formatted body of a message is the same
                    // as the logic used in `populate_message_view()`.
                    let mut success = false;
                    if let Some(event_tl_item) = Self::find_event_in_timeline(&tl.items, details) {
                        if let Some(message) = event_tl_item.content().as_message() {
                            match message.msgtype() {
                                MessageType::Text(TextMessageEventContent { formatted: Some(FormattedBody { body, .. }), .. })
                                | MessageType::Notice(NoticeMessageEventContent { formatted: Some(FormattedBody { body, .. }), .. })
                                | MessageType::Emote(EmoteMessageEventContent { formatted: Some(FormattedBody { body, .. }), .. })
                                | MessageType::Image(ImageMessageEventContent { formatted: Some(FormattedBody { body, .. }), .. })
                                | MessageType::File(FileMessageEventContent { formatted: Some(FormattedBody { body, .. }), .. })
                                | MessageType::Audio(AudioMessageEventContent { formatted: Some(FormattedBody { body, .. }), .. })
                                | MessageType::Video(VideoMessageEventContent { formatted: Some(FormattedBody { body, .. }), .. })
                                | MessageType::VerificationRequest(KeyVerificationRequestEventContent { formatted: Some(FormattedBody { body, .. }), .. }) =>
                                {
                                    cx.copy_to_clipboard(body);
                                    success = true;
                                }
                                _ => {}
                            }
                        }
                    }
                    if !success {
                        enqueue_popup_notification(
                            "Could not find message in timeline to copy HTML from. Please try again.",
                            PopupKind::Error,
                            Some(5.0),
                        );
                        error!("MessageAction::CopyHtml: couldn't find event [{}] {:?} to copy HTML from in room {}",
                            details.item_id,
                            details.timeline_event_id,
                            tl.kind.room_id(),
                        );
                    }
                }
                MessageAction::CopyLink(details) => {
                    let Some(tl) = self.tl_state.as_ref() else { return };
                    if let Some(event_id) = details.event_id() {
                        submit_async_request(MatrixRequest::GenerateMatrixLink {
                            room_id: tl.kind.room_id().clone(),
                            event_id: Some(event_id.clone()),
                            use_matrix_scheme: false,
                            join_on_click: false,
                            copy_to_clipboard: true,
                        });
                    } else {
                        enqueue_popup_notification(
                            "Couldn't create permalink to message. Please try again.",
                            PopupKind::Error,
                            Some(5.0),
                        );
                        error!("MessageAction::CopyLink: no `event_id`: [{}] {:?} in room {}",
                            details.item_id,
                            details.timeline_event_id,
                            tl.kind.room_id(),
                        );
                    }
                }
                MessageAction::ViewSource(details) => {
                    let Some(tl) = self.tl_state.as_ref() else { continue };
                    let Some(event_tl_item) = Self::find_event_in_timeline(&tl.items, details) else {
                        enqueue_popup_notification(
                            "Could not find message in timeline to view source.",
                            PopupKind::Error,
                            Some(5.0),
                        );
                        continue;
                    };
                    // Get the latest JSON from the event and pretty-print it
                    let latest_json: Option<String> = event_tl_item
                        .latest_json()
                        .and_then(|raw_event| serde_json::to_value(raw_event).ok())
                        .and_then(|value| serde_json::to_string_pretty(&value).ok());

                    let event_id = event_tl_item.event_id().map(|e| e.to_owned());

                    cx.action(super::event_source_modal::EventSourceModalAction::Open {
                        room_id: tl.kind.room_id().clone(),
                        event_id,
                        latest_json,
                    });
                }
                MessageAction::JumpToRelated(details) => {
                    let Some(related_event_id) = details.related_event_id.as_ref() else {
                        error!("BUG: MessageAction::JumpToRelated had no related event ID.\n{details:#?}");
                        enqueue_popup_notification(
                            "Could not find related message or event in timeline.",
                            PopupKind::Error,
                            Some(5.0),
                        );
                        continue;
                    };
                    // Get the sender of the replied-to event so we can show it in the loading pane.
                    let replied_to_sender_and_room = self.tl_state.as_ref().and_then(|tl| {
                        let sender = tl.items.get(details.item_id)
                            .and_then(|item| item.as_event())
                            .and_then(|ev| match ev.content() {
                                TimelineItemContent::MsgLike(msg_like) => msg_like.in_reply_to.as_ref(),
                                _ => None,
                            })
                            .and_then(|reply| match &reply.event {
                                TimelineDetails::Ready(replied_to) => Some(replied_to.sender.clone()),
                                _ => None,
                            })?;
                        Some((sender, tl.kind.room_id().clone()))
                    });
                    let searching_for = match replied_to_sender_and_room {
                        Some((sender, room_id)) => format!(
                            "the message from {}", display_name_or_user_id(cx, &room_id, sender),
                        ),
                        None => String::from("the replied-to message"),
                    };
                    self.jump_to_event(
                        cx,
                        related_event_id,
                        Some(details.item_id),
                        searching_for,
                        portal_list,
                        loading_pane
                    );
                }
                MessageAction::ToggleReplyPreviewExpanded(details) => {
                    let Some(tl) = self.tl_state.as_mut() else { return };
                    let was_expanded = tl.expanded_reply_previews.remove(&details.timeline_event_id);
                    if !was_expanded {
                        tl.expanded_reply_previews.insert(details.timeline_event_id.clone());
                    }
                    self.handle_preview_toggled(cx, details.item_id, !was_expanded, portal_list);
                }
                MessageAction::JumpToEvent(event_id) => {
                    self.jump_to_event(
                        cx,
                        event_id,
                        None,
                        String::from("the message you're replying to"),
                        portal_list,
                        loading_pane
                    );
                }
                MessageAction::OpenThread { thread_root_event_id, is_touch } => {
                    let Some(room_name_id) = self.room_name_id.as_ref().cloned() else {
                        error!("### ERROR: MessageAction::OpenThread: thread_root_event_id: {thread_root_event_id}, but room_name_id was None!");
                        continue
                    };
                    // Like clicking on a room, clicking (not tapping) on a thread summary focuses the thread's input bar.
                    if !is_touch {
                        input_bar_focus::request(cx, TimelineKind::Thread {
                            room_id: room_name_id.room_id().clone(),
                            thread_root_event_id: thread_root_event_id.clone(),
                        });
                    }
                    cx.widget_action(
                        room_screen_widget_uid, 
                        RoomsListAction::Selected(SelectedRoom::Thread {
                            room_name_id,
                            thread_root_event_id: thread_root_event_id.clone(),
                        }),
                    );
                }
                MessageAction::Redact(details) => {
                    let Some(tl) = self.tl_state.as_ref() else { return };
                    let timeline_event_id = details.timeline_event_id.clone();
                    let timeline_kind = tl.kind.clone();
                    // An unsent message should just be immediately discarded without confirmation,
                    // as the user might be rushing to quickly cancel it before it actually sends.
                    if matches!(timeline_event_id, TimelineEventItemId::TransactionId(_)) {
                        submit_async_request(MatrixRequest::RedactMessage {
                            timeline_kind,
                            timeline_event_id,
                            reason: None,
                        });
                        continue;
                    }
                    let sender_name = Self::find_event_in_timeline(&tl.items, details)
                        .filter(|event| !event.is_own())
                        .map(|event| display_name_or_user_id(cx, tl.kind.room_id(), event.sender().to_owned()));
                    cx.action(ModerationModalAction::Open(ModerationRequest::DeleteMessage {
                        timeline_kind,
                        timeline_event_id,
                        sender_name,
                    }));
                }
                MessageAction::RetrySend(details) => {
                    let Some(tl) = self.tl_state.as_ref() else { return };
                    submit_async_request(MatrixRequest::RetrySend {
                        timeline_kind: tl.kind.clone(),
                        timeline_event_id: details.timeline_event_id.clone(),
                    });
                }
                MessageAction::Report(details) => {
                    let Some(tl) = self.tl_state.as_ref() else { return };
                    let Some(event_id) = details.event_id() else { continue };
                    let (room_id, event_id) = (tl.kind.room_id().clone(), event_id.clone());
                    let target = if details.abilities.contains(MessageAbilities::IsMessage) {
                        ReportTarget::Message { room_id, event_id }
                    } else {
                        ReportTarget::Event { room_id, event_id }
                    };
                    cx.action(ModerationModalAction::Open(ModerationRequest::Report(target)));
                }
                MessageAction::DownloadAttachment(info, save_to) => {
                    let save_to = save_to.clone();
                    self.begin_media_transfer(cx, portal_list, info, TransferKind::Download, |info, update_sender| {
                        start_attachment_download(info, save_to, update_sender);
                    });
                }
                // This action is repeated once we can access the file that the attachment was downloaded to.
                action @ (MessageAction::OpenAttachment(info) | MessageAction::ShareAttachment(info))
                    if scope.data.get::<AppState>().is_some_and(|app_state| {
                        app_state.downloaded_files.restore_access(info, room_screen_widget_uid, action)
                    }) => { }
                MessageAction::OpenAttachment(info) => {
                    let opened_downloaded_file = scope.data.get_mut::<AppState>()
                        .is_some_and(|app_state| app_state.downloaded_files.open(info));
                    if !opened_downloaded_file {
                        // The file that the attachment was downloaded to was moved or deleted,
                        // so download it again and then open it. This also redraws the message.
                        let save_to = SaveTo::new(cx, false);
                        self.begin_media_transfer(cx, portal_list, info, TransferKind::Download, |info, update_sender| {
                            start_attachment_download_and_open(info, save_to, update_sender);
                        });
                    }
                }
                MessageAction::ShareAttachment(info) => {
                    // Share the file that the attachment was downloaded to, if it's still there,
                    // rather than downloading the attachment again.
                    let shared_downloaded_file = scope.data.get_mut::<AppState>()
                        .is_some_and(|app_state| app_state.downloaded_files.share(info));
                    if !shared_downloaded_file {
                        // This also redraws the message, in case its downloaded file was gone.
                        self.begin_media_transfer(cx, portal_list, info, TransferKind::Share, start_attachment_share);
                    }
                }
                MessageAction::CancelDownload(mxc) => {
                    submit_async_request(MatrixRequest::CancelDownload(mxc.clone()));
                    if let Some(tl) = self.tl_state.as_mut()
                        && let Some(i) = tl.pending_downloads.iter().position(|p| &p.mxc == mxc)
                    {
                        tl.pending_downloads.swap_remove(i);
                        portal_list.redraw(cx);
                    }
                }
                // This is handled by the top-level App itself.
                MessageAction::OpenMessageContextMenu { .. } => { }
                MessageAction::None => { }
            }
        }
    }

    /// Expands or collapses the state event group that contains the timeline item at `index`.
    fn toggle_state_event_group(&mut self, cx: &mut Cx, index: usize, portal_list: &PortalListRef) {
        let Some(tl) = self.tl_state.as_mut() else { return };
        let anchors = ScrollAnchors::take(&mut tl.scroll_anchors, portal_list, &tl.items, &tl.state_event_groups);
        let (groups, timeline) = tl.groups_and_timeline_info();
        let Some(group) = groups.toggle(index, &timeline) else {
            tl.scroll_anchors = Some(anchors);
            return;
        };
        tl.forget_drawn(group.ranges_to_redraw());
        let mut starts_at_summary_item = false;

        if !group.is_expanded {
            let summary_item_scrolled_off = portal_list.drawn_slot(group.range.start).is_none_or(|slot| slot.start < 0.0);
            // If it was collapsed using the "Collapse" button under its last event while its summary item
            // is scrolled up (even partly) out of view, keep the item after the group where it is on screen,
            // so the view doesn't jump. The summary item then ends up right above it.
            if index + 1 == group.range.end
                && summary_item_scrolled_off
                && let Some(slot) = portal_list.drawn_slot(group.range.end)
            {
                portal_list.set_first_id_and_scroll_in_place(group.range.end, slot.start);
            }
            // Otherwise, if the list starts at an item that's now hidden in the collapsed group,
            // start it at the group's summary item instead, since hidden items take up no space.
            else if group.items_after_summary().contains(&portal_list.first_id()) {
                portal_list.set_first_id_and_scroll_in_place(group.range.start, 0.0);
                starts_at_summary_item = true;
            }
        }
        tl.scroll_anchors = Some(if starts_at_summary_item {
            ScrollAnchors::at_list_position(portal_list, &tl.items, &tl.state_event_groups)
        } else {
            anchors.through_toggle(portal_list, &tl.items, &tl.state_event_groups, group.range.clone())
        });
        self.redraw(cx);
    }

    /// Keeps the timeline in place after the reply preview or link previews in the message at `index`
    /// got expanded or collapsed.
    fn handle_preview_toggled(&mut self, cx: &mut Cx, index: usize, is_expanded: bool, portal_list: &PortalListRef) {
        let Some(tl) = self.tl_state.as_mut() else { return };
        let anchors = ScrollAnchors::take(&mut tl.scroll_anchors, portal_list, &tl.items, &tl.state_event_groups);
        let next = tl.next_drawn_index(index);
        // If the preview got collapsed while the message's top is scrolled up (even partly) out of view,
        // keep the item after the message where it is on screen, so the preview's button doesn't move.
        // After the newest message that's the spot past the end, which a list at its end keeps in place anyway.
        if !is_expanded
            && (next < tl.items.len() || !portal_list.is_at_end())
            && let Some(slot) = portal_list.drawn_slot(index)
            && slot.start < 0.0
        {
            portal_list.set_first_id_and_scroll_in_place(next, slot.start + slot.size);
        }
        tl.scroll_anchors = Some(anchors.through_toggle(portal_list, &tl.items, &tl.state_event_groups, index .. index + 1));
        self.redraw(cx);
    }

    /// Smoothly scrolls the timeline to the event at `index` and then highlights it.
    ///
    /// If that event is hidden in a collapsed group, this expands the group instead,
    /// and the scroll happens later, once the expanded group has been drawn.
    fn scroll_to_event(&mut self, cx: &mut Cx, portal_list: &PortalListRef, index: usize, timeline_event_id: TimelineEventItemId) {
        let Some(tl) = self.tl_state.as_mut() else { return };
        // The items on screen, taken while the groups still match the list's last draw.
        let anchors = ScrollAnchors::take(&mut tl.scroll_anchors, portal_list, &tl.items, &tl.state_event_groups);
        let (groups, timeline) = tl.groups_and_timeline_info();
        if let Some(group) = groups.expand_containing(index, &timeline) {
            tl.forget_drawn(group.ranges_to_redraw());
            tl.scroll_anchors = Some(anchors.through_toggle(portal_list, &tl.items, &tl.state_event_groups, group.range.clone()));
            portal_list.redraw(cx);
            self.deferred_jump = Some(DeferredJump::new(DeferredJumpKind::ScrollTo { timeline_event_id }));
            return;
        }
        tl.scroll_anchors = Some(anchors);
        let is_unread_target = self.unread_target.as_ref()
            .is_some_and(|target| matches!(&timeline_event_id, TimelineEventItemId::EventId(event_id) if *event_id == target.event_id));
        if is_unread_target {
            // Whatever the user sees after tapping a notification or jumping to a mention counts as read,
            // but not after jumping to new messages, which the user still has to read.
            self.start_read_receipt_timer_on_draw = true;
        }
        if index > portal_list.first_id() && portal_list.drawn_slot(index).is_none() {
            tl.unread_jumps.on_jump_ahead();
        }
        // Some of the pills that jump to unread messages may only show up once we're there.
        let top_offset = if is_unread_target || tl.unread_jumps.may_show_pills() { JUMP_TO_UNREAD_TOP_OFFSET } else { JUMP_TOP_OFFSET };
        let viewport_height = portal_list.area().rect(cx).size.y;
        // There might not be much of a viewport left above a soft keyboard.
        let top_offset = top_offset.min(viewport_height / 3.0);
        // The list doesn't move if its target already starts on screen, even if most of that is cut off at the bottom.
        let scroll_target = match portal_list.drawn_slot(index) {
            Some(slot) if slot.start > top_offset && slot.start + slot.size > viewport_height => {
                tl.scroll_down_by(cx, portal_list, slot.start - top_offset, index, JUMP_SPEED)
            }
            _ => {
                portal_list.smooth_scroll_to(cx, index, JUMP_SPEED, None, top_offset);
                index
            }
        };
        // On a far jump, the list first moves close to the target, so redraw it there right away:
        // the scroll animation needs those items drawn to know their real heights.
        portal_list.redraw(cx);
        tl.ongoing_jump = Some(OngoingJump { item_id: index, scroll_target, timeline_event_id });
    }

    /// If the timeline has been drawn with the reaction that the user just sent, but it's (partly) below
    /// what's visible of the timeline, this smoothly scrolls down to show the bottom of its message.
    ///
    /// The reaction's message must still be on screen, since the user may have scrolled away from it.
    fn reveal_sent_reaction(&mut self, cx: &mut Cx, portal_list: &PortalListRef, jump_to_bottom_button: &JumpToBottomButtonRef) {
        let Some(reveal) = self.reaction_to_reveal.as_mut() else { return };
        let Some(tl) = self.tl_state.as_ref() else { return };
        if reveal.sent_at.elapsed() > REACTION_TO_REVEAL_TIMEOUT {
            self.reaction_to_reveal = None;
            return;
        }
        // If the timeline changed after it was drawn, wait for it to be drawn again.
        if tl.items.len() != reveal.num_items {
            return;
        }
        // Let another scroll (like a jump to a message) finish first.
        if portal_list.is_smooth_scrolling().is_some() {
            reveal.frame = cx.new_next_frame();
            return;
        }
        let Some((index, slot)) = reveal.find_message(&tl.items)
            .and_then(|index| Some((index, portal_list.drawn_slot(index)?)))
        else {
            self.reaction_to_reveal = None;
            return;
        };
        let Some(reaction_rect) = portal_list.get_item(index).and_then(|(template, item)|
            message_in_list_item(cx, template, &item)
                .reaction_list(cx, ids!(content.reaction_list))
                .own_reaction_rect(cx, &reveal.reaction)
        ) else {
            // The timeline doesn't show the reaction yet, so we wait for it to be drawn with it.
            return;
        };
        self.reaction_to_reveal = None;

        let viewport = portal_list.area().rect(cx);
        // The jump to bottom button floats over the bottom right corner of the timeline.
        let is_under_jump_to_bottom_button = jump_to_bottom_button.visible()
            && reaction_rect.pos.x + reaction_rect.size.x > viewport.pos.x + viewport.size.x - JUMP_TO_BOTTOM_BUTTON_WIDTH;
        let visible_height = viewport.size.y - if is_under_jump_to_bottom_button { JUMP_TO_BOTTOM_BUTTON_HEIGHT } else { 0.0 };
        if reaction_rect.pos.y + reaction_rect.size.y - viewport.pos.y <= visible_height + 0.5 {
            return;
        }
        // Positions along the list go from the top of the viewport.
        let distance = slot.start + slot.size - visible_height;
        let speed = (distance / REVEAL_REACTION_SCROLL_FRAMES).max(1.0);
        tl.scroll_down_by(cx, portal_list, distance, index, speed);
    }

    /// Jumps to the target event ID in this timeline by smooth scrolling to it.
    ///
    /// This function searches backwards from the given `max_tl_idx` in the timeline
    /// for the given `event_id`. If found, it smooth-scrolls the portal list to that event.
    /// If not found, it displays the loading pane and starts a background search for the event.
    fn jump_to_event(
        &mut self,
        cx: &mut Cx,
        target_event_id: &OwnedEventId,
        max_tl_idx: Option<usize>,
        searching_for: String,
        portal_list: &PortalListRef,
        loading_pane: &LoadingPaneRef,
    ) {
        // Jumping to an event isn't really a user scroll action, so don't send read receipts based on jumps.
        self.read_receipt_state.cancel_timer(cx);
        // This jump replaces any jump that was waiting to happen until the timeline is drawn,
        // or that's still scrolling toward its target.
        self.deferred_jump = None;
        self.unread_target.take_if(|target| target.event_id != *target_event_id);
        self.is_awaiting_unreads = false;
        self.reaction_to_reveal = None;
        let Some(tl) = self.tl_state.as_mut() else { return };
        tl.ongoing_jump = None;
        // A jump from outside of the timeline (e.g., from a pinned message or an unread mention)
        // has no item to start from, and often goes much further back than a reply does,
        // so we look through all loaded items rather than briefly showing the loading pane.
        let max_items_to_search = if max_tl_idx.is_some() { MAX_ITEMS_TO_SEARCH_THROUGH } else { usize::MAX };
        let max_tl_idx = max_tl_idx.unwrap_or_else(|| tl.items.len());

        // Attempt to find the index of replied-to message in the timeline.
        // Start from the current item's index (`tl_idx`) and search backwards,
        // since we know the related message must come before the current item.
        let related_msg_tl_index = index_of_event(&tl.items, target_event_id, max_tl_idx, max_items_to_search);

        if let Some(index) = related_msg_tl_index {
            // log!("The related message {replied_to_event} was immediately found in room {}, scrolling to from index {reply_message_item_id} --> {index} (first ID {}).", tl.kind.room_id(), portal_list.first_id());
            self.scroll_to_event(cx, portal_list, index, TimelineEventItemId::EventId(target_event_id.clone()));
        } else if tl.leave_kept_place_for(&TimelineEventItemId::EventId(target_event_id.clone())) {
            self.deferred_jump = Some(DeferredJump::new(DeferredJumpKind::ScrollTo {
                timeline_event_id: TimelineEventItemId::EventId(target_event_id.clone()),
            }));
        } else {
            log!("The related event {target_event_id} wasn't immediately available in room {}, searching for it in the background...", tl.kind.room_id());
            // The main logic is handled in `process_timeline_updates()`, the only
            // place where we receive updates to the timeline from background tasks.
            loading_pane.start_search(
                cx,
                target_event_id.clone(),
                searching_for,
                tl.kind.desc(),
                Some(tl.request_sender.clone()),
            );

            tl.request_sender.send_if_modified(|req| {
                let request = BackwardsPaginateUntilEventRequest::new(
                    tl.kind.room_id().clone(),
                    target_event_id.clone(),
                    // Avoid searching through items we already searched through.
                    max_tl_idx.saturating_sub(max_items_to_search),
                    tl.items.len(),
                );
                if let Some(existing) = req.backwards_paginate.iter_mut().find(|r| &r.room_id == tl.kind.room_id()) {
                    warning!("Unexpected: room {} already had an existing timeline request in progress, event: {:?}", tl.kind.room_id(), existing.target_event_id);
                    *existing = request;
                } else {
                    req.backwards_paginate.push(request);
                }
                true
            });

            // Don't unconditionally start backwards pagination here, because we want to give the
            // background `timeline_subscriber_handler` task a chance to process the request first
            // and search our locally-known timeline history for the replied-to message.
        }
        self.redraw(cx);
    }

    /// Jumps to the next message that mentions the user, which may be in one of this room's threads.
    fn jump_to_next_mention(&mut self, cx: &mut Cx, portal_list: &PortalListRef, loading_pane: &LoadingPaneRef) {
        let Some(tl) = self.tl_state.as_mut() else { return };
        let Some(mention) = tl.unread_jumps.next_mention() else { return };
        if mention.thread_root_event_id.as_ref() == tl.kind.thread_root_event_id() {
            let event_id = mention.event_id.clone();
            self.unread_target = Some(mention.into());
            self.jump_to_event(cx, &event_id, None, MENTION_DESCRIPTION.into(), portal_list, loading_pane);
        } else if let Some(room_name_id) = self.room_name_id.clone() {
            cx.action(NavigateToLinkAction::Mention { room_name_id, mention });
        }
    }

    /// Jumps to the first message that the user hasn't read, searching for it if it isn't loaded yet.
    fn jump_to_first_unread(&mut self, cx: &mut Cx, portal_list: &PortalListRef, loading_pane: &LoadingPaneRef) {
        let Some(tl) = self.tl_state.as_mut() else { return };
        // The pill that goes there may be hidden by now, since a search for it can bring it on screen.
        let is_fully_paginated = tl.backwards_pagination.is_fully_paginated();
        let Some(first_unread) = tl.unread_jumps.find_first_unread(&tl.items, tl.kept_place.as_ref(), is_fully_paginated) else { return };
        if let Some(event_id) = first_unread.event_id {
            self.jump_to_event(cx, &event_id, None, FIRST_UNREAD_DESCRIPTION.into(), portal_list, loading_pane);
            return;
        }
        // We don't know which message comes after the last one that the user has read, so we go by that one.
        // Unlike a message that we jump to, it may not be shown in the timeline, so the backend can't look for it there.
        loading_pane.start_search(
            cx,
            first_unread.last_read_event_id.clone(),
            FIRST_UNREAD_DESCRIPTION.into(),
            tl.kind.desc(),
            None,
        );
        // The user asked for this, so don't wait any longer after an earlier error.
        tl.last_pagination_error_at = None;
        tl.paginate_backwards();
        self.first_unread_search = Some(first_unread.last_read_event_id);
        self.is_awaiting_unreads = false;
        self.read_receipt_state.cancel_timer(cx);
        self.redraw(cx);
        // If we've been keeping the user's place, the timeline's latest items may already go back far enough.
        self.check_search_for_unread_message(cx, loading_pane, false, false);
    }

    /// Ends the search for an unread message if we don't need to load any more messages for it.
    ///
    /// That's once the first unread message is loaded, or once a message that mentions the user can't be found,
    /// e.g., because it was deleted. In the latter case, we jump to the message that was sent closest to it instead.
    ///
    /// If all of the timeline is loaded, which `has_searched_everything` says, this also ends any other search.
    /// `has_new_unreads` is whether we just heard what's unread.
    fn check_search_for_unread_message(
        &mut self,
        cx: &mut Cx,
        loading_pane: &LoadingPaneRef,
        mut has_searched_everything: bool,
        has_new_unreads: bool,
    ) {
        let Some(tl) = self.tl_state.as_mut() else { return };
        let is_first_unread_search = self.first_unread_search.as_ref().is_some_and(|event_id| loading_pane.is_searching_for(event_id));
        let unread_target = self.unread_target.as_ref().filter(|target| loading_pane.is_searching_for(&target.event_id));
        // If someone edited an older message to mention the user, we may only find out now that it's in a thread.
        if let Some(target) = unread_target
            && let Some(mention) = tl.unread_jumps.mention_elsewhere(&target.event_id, &tl.kind)
            && let Some(room_name_id) = self.room_name_id.clone()
        {
            cx.action(NavigateToLinkAction::Mention { room_name_id, mention: mention.clone() });
            loading_pane.hide(cx);
            self.unread_target = None;
            return;
        }
        if is_first_unread_search || unread_target.is_some() {
            // The messages that we just loaded can change what's unread, so ask for that again before giving up.
            if has_searched_everything {
                self.is_awaiting_unreads = true;
                submit_async_request(MatrixRequest::SubscribeToUnreads { timeline_kind: tl.kind.clone(), subscribe: true });
                return;
            }
            has_searched_everything = has_new_unreads && std::mem::take(&mut self.is_awaiting_unreads);
        }

        let mut jump = None;
        if is_first_unread_search {
            if has_searched_everything || tl.unread_jumps.is_last_read_loaded(tl.latest_items()) {
                jump = Some(DeferredJumpKind::ToFirstUnread);
            }
        } else if let Some(target) = unread_target
            && (has_searched_everything || target.sent_at.is_some_and(|sent_at| goes_back_to(tl.latest_items(), sent_at)))
            && index_of_event(tl.latest_items(), &target.event_id, tl.latest_items().len(), usize::MAX).is_none()
        {
            tl.unread_jumps.give_up_on_mention(&target.event_id);
            let latest_timeline = TimelineInfo { items: tl.latest_items(), ..tl.timeline_info() };
            if let Some(closest_event_id) = target.sent_at.and_then(|sent_at| event_closest_to(latest_timeline, sent_at)) {
                enqueue_popup_notification(
                    "Couldn't find the message that mentions you. It may have been deleted, so here's the closest one.",
                    PopupKind::Info,
                    Some(8.0),
                );
                self.unread_target = Some(UnreadTarget { event_id: closest_event_id.clone(), sent_at: None });
                jump = Some(DeferredJumpKind::ScrollTo { timeline_event_id: TimelineEventItemId::EventId(closest_event_id) });
            }
        }

        if let Some(jump) = jump {
            loading_pane.hide(cx);
            tl.stop_keeping_place();
            self.deferred_jump = Some(DeferredJump::new(jump));
            self.redraw(cx);
        } else if has_searched_everything {
            loading_pane.search_failed(cx);
        }
    }

    /// Has the strip at the top show this room's pinned messages, and makes room for it above the timeline.
    ///
    /// This must happen right before both of them are drawn.
    fn update_pinned_messages_strip(&mut self, cx: &mut Cx, app_state: Option<&AppState>, room_size: Vec2d, header_bottom: Option<f64>) {
        let RoomScreenWidgetRefs { pinned_messages_strip, pinned_messages_space, .. } = self.cached_widget_refs(cx);
        // A thread's messages aren't what the room's pinned messages are about.
        let height = if let Some(TimelineKind::MainRoom { room_id }) = self.timeline_kind.as_ref() {
            let is_minimized = app_state.is_some_and(|app_state| app_state.minimized_pinned_messages.contains_key(room_id));
            pinned_messages_strip.update(cx, room_id, &self.pinned_events, is_minimized, room_size, header_bottom)
        } else {
            0.0
        };
        if let Some(mut space) = pinned_messages_space.borrow_mut() {
            space.walk.height = Size::Fixed(height);
        }
    }

    /// Updates the pills that jump to unread messages, once the timeline's list has been drawn and before they are.
    ///
    /// `did_scroll_down` is whether the user scrolled down since the last draw.
    fn update_unread_pills(&mut self, cx: &mut Cx, portal_list: &PortalListRef, did_scroll_down: bool) {
        let RoomScreenWidgetRefs { top_space, unread_pills, pinned_messages_strip, .. } = self.cached_widget_refs(cx);
        let will_mark_as_read = self.read_receipt_state.is_pending()
            && cx.global::<AppPreferencesGlobal>().0.mark_as_read_behavior != MarkAsReadBehavior::Manual;
        let mut num_mentions = 0;
        let mut first_unread = None;
        // There's nowhere to jump from until the timeline shows something,
        // and nothing more can be loaded in a room we aren't in.
        if let Some(tl) = self.tl_state.as_mut().filter(|tl| !tl.items.is_empty() && self.not_joined.is_none()) {
            tl.unread_jumps.update_after_draw(
                cx,
                &tl.kind,
                &tl.items,
                &tl.state_event_groups,
                portal_list,
                tl.kept_place.as_ref(),
                tl.backwards_pagination.is_fully_paginated(),
                did_scroll_down,
                will_mark_as_read,
            );
            if tl.unread_jumps.first_unread().is_some_and(|first_unread| first_unread.event_id.is_some())
                && let Some(event_id) = tl.withheld_fully_read.take()
            {
                tl.move_read_marker(event_id);
            }
            num_mentions = tl.unread_jumps.num_mentions();
            first_unread = tl.unread_jumps.first_unread();
        }
        let viewport = portal_list.area().rect(cx);
        let bubble = pinned_messages_strip.bubble_rect(cx, viewport);
        unread_pills.update(cx, viewport, bubble, num_mentions, first_unread);
        place_top_space_text(cx, &top_space, viewport, unread_pills.height(), bubble);
    }

    /// Shows the user profile sliding pane with the given avatar info.
    fn show_user_profile(
        &mut self,
        cx: &mut Cx,
        pane: &UserProfileSlidingPaneRef,
        info: UserProfilePaneInfo,
    ) {
        pane.set_info(cx, info);
        pane.show(cx);
        self.redraw(cx);
    }

    /// Shows the user profile sliding pane for the given user in the given room,
    /// e.g., after their avatar was clicked.
    fn show_user_profile_in_room(
        &mut self,
        cx: &mut Cx,
        pane: &UserProfileSlidingPaneRef,
        UserProfileAndRoomId { user_profile, room_id }: UserProfileAndRoomId,
    ) {
        let room_name = self.room_name_id.as_ref().map_or_else(
            || UNNAMED_ROOM.to_string(),
            |r| r.to_string(),
        );
        self.show_user_profile(
            cx,
            pane,
            UserProfilePaneInfo {
                user_profile,
                room: Some(RoomMembershipInfo { room_id, room_name, room_member: None }),
            },
        );
    }

    /// Invoke this when this timeline is being shown,
    /// e.g., when the user navigates to this timeline.
    fn show_timeline(&mut self, cx: &mut Cx) {
        let kind = self.timeline_kind.clone()
            .expect("BUG: Timeline::show_timeline(): no timeline_kind was set.");
        let room_id = kind.room_id().clone();
        let owner = self.widget_uid();

        let (mut tl_state, is_new_tl_state) = match timeline_state_store::take(cx, &kind, owner) {
            timeline_state_store::TakeResult::Taken(existing) => (existing, false),
            timeline_state_store::TakeResult::AlreadyTaken { owner: current_owner } => {
                error!("RoomScreen::show_timeline(): timeline {kind} is already taken by widget {current_owner:?}");
                return;
            }
            timeline_state_store::TakeResult::Missing => {
                let Some(timeline_endpoints) = take_timeline_endpoints(&kind) else {
                    // A room we aren't in never gets loaded, so we just show our membership in it.
                    if self.not_joined.is_some() {
                        self.is_loaded = true;
                        self.view.restore_status_view(cx, ids!(restore_status_view)).set_visible(cx, false);
                        self.update_input_bar_mode(cx);
                        self.redraw(cx);
                        return;
                    }
                    // The rooms list never loads an outdated room (one that a newer room replaced),
                    // so if this room isn't loaded yet, we ask for it to be loaded in case it's one of those.
                    if !cx.has_global::<RoomsListRef>() || !cx.get_global::<RoomsListRef>().is_room_loaded(&room_id) {
                        submit_async_request(MatrixRequest::LoadOutdatedRoom { room_id: room_id.clone() });
                        // It might also be a room we aren't in anymore, which we get told about if so.
                        get_or_fetch_room_membership(cx, &room_id);
                    }
                    if let Some(thread_root_event_id) = kind.thread_root_event_id() {
                        submit_async_request(MatrixRequest::CreateThreadTimeline {
                            room_id: room_id.clone(),
                            thread_root_event_id: thread_root_event_id.clone(),
                        });
                        return;
                    }
                    if !self.is_loaded && self.all_rooms_loaded {
                        error!("BUG: timeline {kind} is not loaded, but its RoomScreen \
                        was not waiting for its timeline to be loaded either.");
                    }
                    return;
                };
                let TimelineEndpoints {
                    update_receiver,
                    update_sender,
                    request_sender,
                    successor_room,
                    is_encrypted,
                } = timeline_endpoints;

                // Start with the basic tombstone info, and fetch the full details
                // if the room has been tombstoned.
                let tombstone_info = if let Some(sr) = successor_room {
                    submit_async_request(MatrixRequest::GetSuccessorRoomDetails {
                        tombstoned_room_id: room_id.clone(),
                    });
                    Some(SuccessorRoomDetails::Basic { successor_room: sr, via: Vec::new() })
                } else {
                    None
                };

                let tl_state = TimelineUiState {
                    kind,
                    // Initially, we assume the user has all regular powers by default.
                    // This avoids unexpectedly hiding any UI elements that should be visible to the user.
                    // This doesn't mean that the user can actually perform all actions;
                    // the power levels will be updated from the homeserver once the room is opened.
                    user_power: UserPowerLevels::assumed_until_fetched(),
                    is_encrypted,
                    media_rules: RoomMediaRules::default(),
                    keyword_rules: KeywordRules::default(),
                    // Room members start as None and get populated when fetched from the server
                    room_members: None,
                    were_all_members_fetched: false,
                    backwards_pagination: BackwardsPaginationState::default(),
                    items: Vector::new(),
                    kept_place: None,
                    dropped_items: Vector::new(),
                    is_at_bottom: true,
                    index_of_last_own_sent: None,
                    index_of_first_own_failed: None,
                    content_drawn_since_last_update: RangeSet::new(),
                    profile_drawn_since_last_update: RangeSet::new(),
                    drawn_reload_generation: cx.reload_generation,
                    drawn_room_screen_uid: owner,
                    update_receiver,
                    request_sender,
                    media_cache: MediaCache::new(Some(update_sender.clone())),
                    link_preview_cache: LinkPreviewCache::new(Some(update_sender)),
                    fetched_thread_summaries: HashMap::new(),
                    pending_thread_summary_fetches: HashSet::new(),
                    saved_state: SavedState {
                        room_input_bar_state: self.rejoin_input_bar_state.take().unwrap_or_default(),
                        ..Default::default()
                    },
                    ongoing_jump: None,
                    message_highlight: None,
                    paginate_again_when_done: false,
                    last_pagination_error_at: None,
                    last_sent_read_receipt: None,
                    last_sent_fully_read: None,
                    withheld_fully_read: None,
                    tombstone_info,
                    pending_downloads: SmallVec::new(),
                    expanded_reply_previews: HashSet::new(),
                    expanded_link_previews: HashSet::new(),
                    shown_media: HashSet::new(),
                    poll_votes: HashMap::new(),
                    rejected_edits: Vec::new(),
                    state_event_groups: StateEventGroups::default(),
                    pending_knocks: PendingKnocks::default(),
                    scroll_anchors: None,
                    read_marker: ReadMarkerState::default(),
                    unread_jumps: UnreadJumps::default(),
                };
                timeline_state_store::mark_taken(cx, &tl_state.kind, owner);
                (tl_state, true)
            }
        };
        // Re-populate all items if our list's widgets were last drawn for another timeline,
        // or if another RoomScreen drew this timeline since we did.
        if tl_state.drawn_room_screen_uid != owner || self.drawn_timeline_kind.as_ref() != Some(&tl_state.kind) {
            tl_state.content_drawn_since_last_update.clear();
            tl_state.profile_drawn_since_last_update.clear();
        }
        tl_state.drawn_room_screen_uid = owner;
        self.drawn_timeline_kind = Some(tl_state.kind.clone());
        let mut is_first_time_being_loaded = is_new_tl_state;

        // It is possible that this room has already been loaded (received from the server)
        // but that the RoomsList doesn't yet know about it.
        // In that case, `is_first_time_being_loaded` will already be `true` here,
        // so we can bypass checking the RoomsList to determine if a room is loaded.
        //
        // Note that we *do* still need to check the RoomsList to see whether this room is loaded
        // in order to handle the case when we're switching between rooms within
        // the same RoomScreen widget, as one room may be loaded while another is not.
        if is_first_time_being_loaded {
            self.is_loaded = true;
        } else if cx.has_global::<RoomsListRef>() {
            let rooms_list_ref = cx.get_global::<RoomsListRef>();
            let is_loaded_now = rooms_list_ref.is_room_loaded(&room_id);
            if is_loaded_now && !self.is_loaded {
                // log!("Detected that {}} is now loaded for the first time", tl_state.kind);
                is_first_time_being_loaded = true;
            }
            self.is_loaded = is_loaded_now;
        }

        self.view.restore_status_view(cx, ids!(restore_status_view)).set_visible(cx, !self.is_loaded);

        if is_first_time_being_loaded {
            // Even though we specify that room member profiles should be lazy-loaded,
            // the matrix server still doesn't consistently send them to our client properly.
            // So we kick off a request to fetch the room members here upon first viewing the room.
            submit_async_request(MatrixRequest::SyncRoomMemberList {
                timeline_kind: tl_state.kind.clone(),
            });
        }

        // If the room is loaded, we need to get a few key states:
        // 1. Get the current user's power levels for this room so that we can
        //    show/hide UI elements based on the user's permissions.
        // 2. Get the list of members in this room (from the SDK's local cache).
        // 3. Subscribe to our own user's read receipts so that unread counts
        //    refresh when our read position advances (from any device).
        // 4. Subscribe to typing notices again if they're enabled, now that the room is being shown.
        // 5. Subscribe to the room's pinned events and what's unread in this timeline, which threads need too.
        if self.is_loaded {
            submit_async_request(MatrixRequest::GetRoomPowerLevels {
                room_id: room_id.clone(),
            });
            submit_async_request(MatrixRequest::GetRoomMembers {
                timeline_kind: tl_state.kind.clone(),
                memberships: LISTED_MEMBERSHIPS,
                // Fetch from the local cache, as we already requested to sync
                // the room members from the homeserver above.
                local_only: true,
            });
            let show_typing_notices = cx.global::<AppPreferencesGlobal>().0.show_typing_notices;
            subscribe_to_room_updates(&tl_state.kind, true, show_typing_notices);
            // The SDK has no per-thread unread counts.
            if matches!(tl_state.kind, TimelineKind::MainRoom { .. }) && !self.is_revealed_by_swipe {
                clear_unread_flag_on_open(cx, &room_id);
            }
        }

        // We've just subscribed to these, but we want to show them right away.
        self.pinned_events = get_client()
            .and_then(|client| client.get_room(&room_id)?.pinned_event_ids())
            .unwrap_or_default();

        // Now, restore the visual state of this timeline from its previously-saved state.
        self.restore_state(cx, &mut tl_state);
        // Until the list draws this timeline for the first time, keep its restored first item in place.
        if tl_state.scroll_anchors.is_none() {
            let list = self.portal_list(cx, ids!(timeline.list));
            tl_state.scroll_anchors = Some(ScrollAnchors::at_list_position(&list, &tl_state.items, &tl_state.state_event_groups));
        }

        // Store the tl_state for this room into this RoomScreen widget,
        // such that it can be accessed in future functions like event/draw handlers.
        self.tl_state = Some(tl_state);

        // Tell the background subscriber that this timeline is now open (if it was previously closed).
        if let Some(tl) = self.tl_state.as_ref() {
            tl.request_sender.send_if_modified(|req| !std::mem::replace(&mut req.is_timeline_open, true));
        }

        let list = self.portal_list(cx, ids!(timeline.list));
        self.read_receipt_state.on_timeline_shown(&list);

        // Now that we have restored the TimelineUiState into this RoomScreen widget,
        // we can proceed to processing pending background updates.
        // We first need to check that we have the latest endpoints, to get the latest updates.
        self.reconnect_timeline_endpoints(cx, false);
        self.process_timeline_updates(cx, &list);

        // Kick off a back pagination request if it's the first time loading this room, so the user
        // sees some messages asap. This comes after processing updates in case the rooms list already sent
        // one for this room, since that request's `PaginationCompleted` would make us think ours was done too.
        //
        // If it's NOT the first time loading this room, don't paginate, since that'll mess up our indices.
        if is_new_tl_state
            && let Some(tl) = self.tl_state.as_mut()
            && !tl.backwards_pagination.is_fully_paginated()
            && !tl.backwards_pagination.is_loading()
        {
            log!("Sending a first-time backwards pagination request for {}", tl.kind);
            tl.paginate_backwards();
        }

        self.redraw(cx);
    }

    /// Sets this timeline's endpoints to the latest ones created by the backend task,
    /// if there are any new ones.
    ///
    /// `take_timeline_endpoints()` only returns `Some` when a fresh unclaimed channel exists,
    /// so it's safe to call this repeatedly as a check.
    fn reconnect_timeline_endpoints(&mut self, cx: &mut Cx, resubscribe: bool) {
        let Some(tl) = self.tl_state.as_mut() else { return };
        // An invalidated state means we destructed the timeline on purpose
        // (e.g., for a left/banned room or a closed thread),
        // so don't take the endpoints for it even if they're available.
        if timeline_state_store::is_invalidated(&tl.kind) {
            return;
        }
        let Some(TimelineEndpoints {
            update_sender,
            update_receiver,
            request_sender,
            successor_room,
            is_encrypted,
        }) = take_timeline_endpoints(&tl.kind) else {
            // If a room timeline was rebuilt, its thread timelines were also dropped,
            // so we need to ask the backend to recreate them for us.
            if let Some(thread_root_event_id) = tl.kind.thread_root_event_id() {
                submit_async_request(MatrixRequest::CreateThreadTimeline {
                    room_id: tl.kind.room_id().clone(),
                    thread_root_event_id: thread_root_event_id.clone(),
                });
            }
            return;
        };

        log!("Reconnecting timeline {} to its newly-created backend channel.", tl.kind);

        // Transfer over any pending jump-to-event searches so it isn't silently dropped.
        let mut pending_searches = Vec::new();
        tl.request_sender.send_if_modified(|req| {
            pending_searches = std::mem::take(&mut req.backwards_paginate);
            false
        });
        tl.update_receiver = update_receiver;
        // Pagination requests sent to the old timeline report back on the old channel we just dropped,
        // so forget about them. The new timeline's first items will tell us whether it's fully paginated.
        tl.backwards_pagination.reset();
        tl.paginate_again_when_done = false;
        tl.request_sender = request_sender;
        if !pending_searches.is_empty() {
            tl.request_sender.send_if_modified(|req| {
                req.backwards_paginate = pending_searches;
                true
            });
        }
        tl.media_cache.set_timeline_update_sender(update_sender.clone());
        tl.link_preview_cache.set_timeline_update_sender(update_sender);
        tl.is_encrypted = is_encrypted;
        if tl.tombstone_info.is_none() && let Some(successor_room) = successor_room {
            submit_async_request(MatrixRequest::GetSuccessorRoomDetails {
                tombstoned_room_id: tl.kind.room_id().clone(),
            });
            tl.tombstone_info = Some(SuccessorRoomDetails::Basic { successor_room, via: Vec::new() });
        }
        // If `tl_state` was Some here, it means the timeline is being shown (it's visible),
        // so inform the subscribers of that status.
        tl.request_sender.send_if_modified(|req| !std::mem::replace(&mut req.is_timeline_open, true));
        let reconnected_sender = tl.request_sender.clone();
        let timeline_kind = tl.kind.clone();
        submit_async_request(MatrixRequest::SyncRoomMemberList { timeline_kind: timeline_kind.clone() });
        // Re-subscribe to things needed for this timeline to be properly updated
        // while it's open. The previously-created async tasks for these things are either dead
        // or still running but with the old channel endpoints, so they're useless either way.
        if resubscribe {
            let show_typing_notices = cx.global::<AppPreferencesGlobal>().0.show_typing_notices;
            subscribe_to_room_updates(&timeline_kind, true, show_typing_notices);
        }
        let loading_pane = self.loading_pane(cx, ids!(loading_pane));
        // Also update the loading pane's timeline request sender.
        loading_pane.set_timeline_request_sender(reconnected_sender);
        // If the loading pane was searching for an older event, the in-progress pagination request
        // might've been cancelled while the timeline was being re-created. So we restart it here.
        if loading_pane.is_searching() && let Some(tl) = self.tl_state.as_mut() {
            tl.paginate_backwards();
        }
        // The bkgd upload task still holds the old channel endpoints, so let the upload
        // progress view deal with whatever upload it was showing.
        self.view.room_input_bar(cx, ids!(room_input_bar)).on_timeline_reconnected(cx);
        self.redraw(cx);
    }

    /// Invoke this when this RoomScreen/timeline is being hidden or no longer being shown.
    fn hide_timeline(&mut self) {
        let Some(timeline_kind) = self.timeline_kind.clone() else { return };
        if self.tl_state.is_none() {
            return;
        }

        // Don't send read receipts if we're hiding the timeline.
        self.read_receipt_state.clear();
        // Closing/hiding the room should cancel any pending jump/search.
        self.pending_read_receipt_jump = None;
        self.deferred_jump = None;
        self.unread_target = None;
        self.first_unread_search = None;
        self.reaction_to_reveal = None;

        // Tell the background subscriber that this timeline is now closed.
        if let Some(tl) = self.tl_state.as_ref() {
            tl.request_sender.send_if_modified(|req| std::mem::replace(&mut req.is_timeline_open, false));
        }

        self.save_state();

        // When closing a room view, we do the following with non-persistent states.
        // (This should be the inverse of what's done in `show_timeline()`.)
        // * Unsubscribe from typing notices, since we don't care about them
        //   when a given room isn't visible.
        // * Unsubscribe from updates to this room's pinned events and what's unread, for the same reason.
        // * Unsubscribe from updates to our own user's read receipts, for the same reason.
        subscribe_to_room_updates(&timeline_kind, false, false);
    }

    /// Removes the current room's visual UI state from this widget
    /// and saves it to the timeline state store such that it can be restored later.
    ///
    /// Note: after calling this function, the widget's `tl_state` will be `None`.
    fn save_state(&mut self) {
        let Some(mut tl) = self.tl_state.take() else {
            error!("Timeline::save_state(): skipping due to missing state, room {:?}, {:?}", self.timeline_kind, self.room_name_id.as_ref().map(|r| r.display_name()));
            return;
        };

        let portal_list = self.child_by_path(ids!(timeline.list)).as_portal_list();
        // The list's last draw of this timeline won't be around once it's shown again, so capture its anchors now.
        if tl.scroll_anchors.is_none() {
            tl.scroll_anchors = Some(ScrollAnchors::capture(&portal_list, &tl.items, &tl.state_event_groups));
        }
        let room_input_bar = self.child_by_path(ids!(room_input_bar)).as_room_input_bar();
        log!("Saving state for room {:?}\n\t{:?}\n\tfirst_id: {:?}, scroll: {}", self.room_name_id.as_ref().map(|r| r.display_name()), self.timeline_kind, portal_list.first_id(), portal_list.scroll_position());
        let state = SavedState {
            first_index_and_scroll: Some((portal_list.first_id(), portal_list.scroll_position())),
            was_at_end: tl.is_at_bottom && portal_list.is_at_end(),
            room_input_bar_state: room_input_bar.save_state(),
            room_panes: self.child_by_path(ids!(room_pane_dock)).as_room_pane_dock().save_state(),
            pinned_messages_strip: self.child_by_path(ids!(pinned_messages_strip)).as_pinned_messages_strip().save_state(),
        };
        tl.saved_state = state;
        // Clear room_members to avoid wasting memory (in case this room is never re-opened).
        tl.room_members = None;
        tl.read_marker = ReadMarkerState::default();
        tl.on_left();
        tl.unread_jumps.on_timeline_hidden();
        // Store this Timeline's `TimelineUiState` until a RoomScreen shows it again.
        timeline_state_store::put_back(self.widget_uid(), tl);
    }

    /// Restores the previously-saved visual UI state of this room.
    ///
    /// Note: this accepts a direct reference to the timeline's UI state,
    /// so this function must not try to re-obtain it by accessing `self.tl_state`.
    fn restore_state(&mut self, cx: &mut Cx, tl_state: &mut TimelineUiState) {
        let SavedState {
            first_index_and_scroll,
            was_at_end,
            room_input_bar_state,
            room_panes,
            pinned_messages_strip,
        } = &mut tl_state.saved_state;

        // 0. Restore this timeline's docked panes.
        if let Some(room_name_id) = self.room_name_id.as_ref() {
            self.view.room_pane_dock(cx, ids!(room_pane_dock)).show_timeline(
                cx,
                room_name_id,
                tl_state.kind.clone(),
                tl_state.room_members.clone(),
                std::mem::take(room_panes),
            );
        }
        self.view.pinned_messages_strip(cx, ids!(pinned_messages_strip)).restore_state(std::mem::take(pinned_messages_strip));

        // 1. Restore the position of the timeline.
        let portal_list = self.portal_list(cx, ids!(timeline.list));
        if let Some((first_index, scroll_from_first_id)) = first_index_and_scroll {
            log!("Restoring state for room {:?}: first_id: {:?}, scroll: {}", self.room_name_id, first_index, scroll_from_first_id);
            portal_list.set_first_id_and_scroll(*first_index, *scroll_from_first_id);
            portal_list.set_tail_range(*was_at_end);
        } else {
            // If the first index is not set, then the timeline has not yet been scrolled by the user,
            // so we reset the portal list's scroll position and set it to "tail" (track) the bottom.
            // The explicit reset is necessary when the same RoomScreen widget is reused for a
            // different room (e.g., via stack navigation view alternation), otherwise the portal list
            // would retain the previous room's scroll position which may be out of bounds.
            log!("Restoring state for room {:?}: first_id: None, scroll: None", self.room_name_id);
            portal_list.set_first_id_and_scroll(0, 0.0);
            portal_list.set_tail_range(true);
        }

        // 2. Restore the state of the room input bar.
        let room_input_bar = self.child_by_path(ids!(room_input_bar)).as_room_input_bar();
        room_input_bar.set_media_rules(tl_state.media_rules);
        let saved_room_input_bar_state = std::mem::take(room_input_bar_state);
        room_input_bar.restore_state(
            cx,
            tl_state.kind.clone(),
            saved_room_input_bar_state,
            tl_state.user_power,
            tl_state.tombstone_info.as_ref(),
            self.not_joined.as_ref(),
            tl_state.is_encrypted,
        );
    }

    /// Re-fetches this timeline's members if they're shown in a docked members pane,
    /// syncing them from the server if some might be missing locally (which the SDK determines).
    fn refresh_members_pane(&mut self, cx: &mut Cx) {
        if self.is_loaded
            && let Some(tl) = self.tl_state.as_ref()
            && !timeline_state_store::is_invalidated(&tl.kind)
            && self.view.room_pane_dock(cx, ids!(room_pane_dock)).has_pane(&RoomPaneKind::Members)
        {
            submit_async_request(MatrixRequest::GetRoomMembers {
                timeline_kind: tl.kind.clone(),
                memberships: LISTED_MEMBERSHIPS,
                local_only: false,
            });
        }
    }

    /// Sets what the input bar shows based on the current room's tombstone state,
    /// our power levels in it, and whether we're still in it.
    fn update_input_bar_mode(&mut self, cx: &mut Cx) {
        let Some(kind) = self.timeline_kind.as_ref() else { return };
        let (tombstone_info, user_power) = match self.tl_state.as_ref() {
            Some(tl) => (tl.tombstone_info.as_ref(), tl.user_power),
            None => (None, UserPowerLevels::empty()),
        };
        self.view.room_input_bar(cx, ids!(room_input_bar))
            .update_room_state(cx, kind.room_id(), tombstone_info, user_power, self.not_joined.as_ref());
    }

    /// Applies our latest membership in this screen's room, e.g., after we left it or got kicked.
    fn update_membership(&mut self, cx: &mut Cx) {
        let Some(kind) = self.timeline_kind.clone() else { return };
        let not_joined = get_room_membership(cx, kind.room_id())
            .filter(|membership| membership.state != RoomState::Joined);
        if self.not_joined == not_joined { return; }
        let was_joined = self.not_joined.is_none();
        self.not_joined = not_joined;

        // We're back in this room, but if the backend dropped its timeline when we left,
        // we have to wait for the rooms list to load it again.
        if self.not_joined.is_none()
            && (self.tl_state.is_none() || timeline_state_store::is_invalidated(&kind))
        {
            // The dead timeline's saved state gets dropped, so we hold on to what the user had typed.
            if self.tl_state.is_some() {
                self.rejoin_input_bar_state = Some(self.view.room_input_bar(cx, ids!(room_input_bar)).save_state());
            }
            self.hide_timeline();
            self.is_loaded = false;
            self.view.restore_status_view(cx, ids!(restore_status_view)).set_visible(cx, true);
            if let Some(room_name_id) = self.room_name_id.take() {
                self.set_displayed_room(cx, &room_name_id, kind.thread_root_event_id().cloned());
            }
            self.redraw(cx);
            return;
        }

        if was_joined {
            // Nothing that was in progress can be finished in a room we aren't in.
            self.read_receipt_state.clear();
            self.focus_input_bar_on_show = false;
            self.start_read_receipt_timer_on_draw = false;
            self.room_input_popup_menu(cx, ids!(room_input_popup_menu)).close(cx);
            self.view.typing_notice(cx, ids!(typing_notice)).show_or_hide(cx, &[], Animate::No);
            if let Some(tl) = self.tl_state.as_mut() {
                tl.stop_keeping_place();
            }
        }
        // A room we aren't in has no timeline to wait for.
        if self.not_joined.is_some() && self.tl_state.is_none() {
            self.is_loaded = true;
            self.view.restore_status_view(cx, ids!(restore_status_view)).set_visible(cx, false);
        }
        self.update_input_bar_mode(cx);
        // Redraw every item, since what the user can do with each one has changed.
        if let Some(tl) = self.tl_state.as_mut() {
            tl.content_drawn_since_last_update.clear();
            tl.profile_drawn_since_last_update.clear();
        }
        self.redraw(cx);
    }

    fn handle_room_action_bar_action(&mut self, cx: &mut Cx, action: RoomActionBarAction) {
        match action {
            RoomActionBarAction::TogglePane(kind) => {
                // A pane can only be docked in a loaded timeline, so if ours is still loading, it opens after that.
                if self.tl_state.is_none() && self.not_joined.is_none()
                    && let Some(timeline_kind) = self.timeline_kind.clone()
                {
                    room_pane::dock_when_shown(cx, timeline_kind, kind, None);
                } else {
                    self.view.room_pane_dock(cx, ids!(room_pane_dock)).toggle(cx, kind);
                }
            }
            RoomActionBarAction::Invite => {
                let Some(room_name_id) = self.room_name_id.clone() else { return };
                cx.action(InviteModalAction::Open(room_name_id));
            }
            RoomActionBarAction::LayoutChanged { .. } | RoomActionBarAction::None => {}
        }
    }

    /// Jumps to the given event in this RoomScreen's timeline once it has been drawn.
    fn jump_to_event_after_draw(&mut self, cx: &mut Cx, event_id: OwnedEventId, description: String) {
        self.deferred_jump = Some(DeferredJump::new(DeferredJumpKind::Search { event_id, description }));
        self.redraw(cx);
    }

    /// Jumps to the event that a tapped notification was for, once this RoomScreen's timeline has it.
    ///
    /// The sync that brings it in may still be running, so we wait for that before we search older events for it.
    fn jump_to_event_once_synced(&mut self, cx: &mut Cx, timeline_event_id: TimelineEventItemId, portal_list: &PortalListRef) {
        self.unread_target = match &timeline_event_id {
            TimelineEventItemId::EventId(event_id) => Some(UnreadTarget { event_id: event_id.clone(), sent_at: None }),
            // The user sent this one themselves.
            TimelineEventItemId::TransactionId(_) => None,
        };
        self.deferred_jump = Some(DeferredJump::new(DeferredJumpKind::OnceSynced {
            timeline_event_id,
            description: "the message from the notification".into(),
            search_timer: cx.start_timeout(TAPPED_EVENT_SYNC_TIMEOUT),
            user_scroll_travel: portal_list.user_scroll_travel(),
        }));
        self.redraw(cx);
    }

    /// Focuses the text input in this RoomScreen's input bar once it has been drawn.
    fn focus_input_bar_after_draw(&mut self, cx: &mut Cx) {
        self.focus_input_bar_on_show = true;
        self.redraw(cx);
    }

    /// Sets this `RoomScreen` widget to display the timeline for the given room.
    pub fn set_displayed_room(
        &mut self,
        cx: &mut Cx,
        room_name_id: &RoomNameId,
        thread_root_event_id: Option<OwnedEventId>,
    ) {
        let timeline_kind = if let Some(thread_root_event_id) = thread_root_event_id {
            TimelineKind::Thread {
                room_id: room_name_id.room_id().clone(),
                thread_root_event_id,
            }
        } else {
            TimelineKind::MainRoom {
                room_id: room_name_id.room_id().clone(),
            }
        };

        if self.timeline_kind.as_ref() != Some(&timeline_kind) {
            self.deferred_jump = None;
            self.reaction_to_reveal = None;
            self.focus_input_bar_on_show = false;
            self.start_read_receipt_timer_on_draw = false;
            self.rejoin_input_bar_state = None;
        }

        // If this timeline is already displayed, we don't need to do anything major,
        // but we do need update the `room_name_id` in case it has changed/cleared.
        if self.tl_state.is_some() && self.timeline_kind.as_ref().is_some_and(|k| k == &timeline_kind) {
            self.room_name_id = Some(room_name_id.clone());
            self.view.room_pane_dock(cx, ids!(room_pane_dock)).set_room_name(cx, room_name_id);
            // Our membership might have changed while this screen wasn't getting any actions.
            self.update_membership(cx);
            return;
        }

        // Hiding the previous timeline saves its docked panes, so we can then clear them.
        self.hide_timeline();
        self.view.room_pane_dock(cx, ids!(room_pane_dock)).clear(cx);
        // Reset the the state of the inner loading pane.
        self.loading_pane(cx, ids!(loading_pane)).hide(cx);
        // Reset the user profile sliding pane so a previous room's open profile
        // pane doesn't remain shown when this RoomScreen is reused for a new room.
        self.user_profile_sliding_pane(cx, ids!(user_profile_sliding_pane)).reset(cx);
        // Hide any pinned messages, room info, typing notice or identity reset banner left over from the previous room.
        self.pinned_events.clear();
        self.view.pinned_messages_strip(cx, ids!(pinned_messages_strip)).reset(cx);
        self.view.room_info_strip(cx, ids!(room_info_strip)).reset(cx);
        self.view.typing_notice(cx, ids!(typing_notice)).show_or_hide(cx, &[], Animate::No);
        self.view.identity_reset_banner(cx, ids!(identity_reset_banner)).show_or_hide(cx, None);

        self.room_input_popup_menu(cx, ids!(room_input_popup_menu)).close(cx);

        self.room_name_id = Some(room_name_id.clone());
        self.timeline_kind = Some(timeline_kind.clone());
        self.not_joined = get_room_membership(cx, room_name_id.room_id())
            .filter(|membership| membership.state != RoomState::Joined);
        self.view.room_action_bar(cx, ids!(room_actions)).set_room_id(cx, Some(room_name_id.room_id().clone()));

        // Tell the room input bar which room/thread we're now displaying.
        // The list of room members is None for now, it'll get updated later.
        self.view.room_input_bar(cx, ids!(room_input_bar))
            .set_room_context(cx, self.widget_uid(), timeline_kind.clone(), None);

        self.show_timeline(cx);
    }

    pub fn hide_displayed_room(&mut self, cx: &mut Cx) {
        if self.tl_state.is_some() {
            self.hide_timeline();
        }

        // Close all overlay views before this screen is reused for another room.
        self.view.room_pane_dock(cx, ids!(room_pane_dock)).clear(cx);
        self.loading_pane(cx, ids!(loading_pane)).hide(cx); // also cancels an in-progress search
        self.user_profile_sliding_pane(cx, ids!(user_profile_sliding_pane)).reset(cx);
        self.room_input_popup_menu(cx, ids!(room_input_popup_menu)).close(cx);
        // Hiding a view doesn't take away its key focus, so we do that ourselves.
        if self.view.room_input_bar(cx, ids!(room_input_bar)).key_focus(cx) {
            cx.set_key_focus(Area::Empty);
        }

        self.room_name_id = None;
        self.timeline_kind = None;
        self.not_joined = None;
        self.rejoin_input_bar_state = None;
        self.deferred_jump = None;
        self.reaction_to_reveal = None;
        self.focus_input_bar_on_show = false;
        self.start_read_receipt_timer_on_draw = false;
        self.pinned_events.clear();
        self.view.pinned_messages_strip(cx, ids!(pinned_messages_strip)).reset(cx);
        self.view.room_info_strip(cx, ids!(room_info_strip)).reset(cx);
        self.is_loaded = false;
        self.all_rooms_loaded = false;
        self.is_revealed_by_swipe = false;
        self.view.restore_status_view(cx, ids!(restore_status_view)).set_visible(cx, false);
        self.redraw(cx);
    }

    /// Sends read receipts for the events the user has seen in the timeline.
    ///
    /// This should only be called if a user's direct timeline interaction has finished.
    fn send_read_receipts_for_visible_events(
        &mut self,
        cx: &mut Cx,
        portal_list: &PortalListRef,
    ) {
        if cx.global::<AppPreferencesGlobal>().0.mark_as_read_behavior == MarkAsReadBehavior::Manual
            || self.not_joined.is_some()
        {
            return;
        }
        let Some(tl_state) = self.tl_state.as_mut() else { return };
        if tl_state.kept_place.as_ref().is_some_and(|place| place.holds_read_receipts()) {
            self.start_read_receipt_timer_on_draw = true;
            return;
        }
        // The receipts below don't cover the mentions that edits added to the messages that the user has seen.
        let seen_edited = tl_state.unread_jumps.take_seen_edited();
        if !seen_edited.is_empty() {
            submit_async_request(MatrixRequest::MarkMentionsAsSeen { room_id: tl_state.kind.room_id().clone(), event_ids: seen_edited });
        }
        if tl_state.items.is_empty() { return; }

        // If we're at the very bottom of the timeline, mark everything as read.
        let index_of_last_seen = if portal_list.is_at_end() {
            Some(tl_state.items.len() - 1)
        } else {
            let visible_count = portal_list.visible_items();
            if visible_count == 0 { return; }
            let first_index = portal_list.first_id();
            let list_rect = portal_list.area().rect(cx);
            if list_rect.size.y <= 0.0 { return; }
            // A small tolerance so an item flush with the bottom edge counts as seen.
            let viewport_bottom = list_rect.pos.y + list_rect.size.y + 1.0;
            // The portallist skips over anything hidden in a collapsed group, so find the items it actually drew.
            let mut drawn = Vec::with_capacity(visible_count);
            let mut index = first_index;
            while drawn.len() < visible_count && index < tl_state.items.len() {
                drawn.push(index);
                index = tl_state.next_drawn_index(index);
            }
            // A message counts as seen once its bottom edge is fully within the portallist viewport.
            let mut found = None;
            for &index in drawn.iter().rev() {
                let Some((_, item_widget)) = portal_list.get_item(index) else { continue };
                let rect = item_widget.area().rect(cx);
                if rect.size.y <= 0.0 { continue; }
                if rect.pos.y + rect.size.y <= viewport_bottom {
                    found = Some(index);
                    break;
                }
            }
            found
        };
        let Some(index_of_last_seen) = index_of_last_seen else { return };
        // If the user has seen a collapsed group's summary, we can only treat that
        // as the user having seen the entire group, which is what they certainly expect.
        let index_of_last_seen = tl_state.state_event_groups.containing(index_of_last_seen)
            .filter(|group| !group.is_expanded)
            .map_or(index_of_last_seen, |group| group.range.end - 1);

        // The read receipt target is the nearest *real* event at or above that item
        // (we ignore virtual items like day dividers, the read marker, and local echoes).
        // For homeservers, a deleted message isn't in its thread anymore, so a thread's receipt can't be on one.
        let is_thread = tl_state.kind.thread_root_event_id().is_some();
        let target_event_id = (0 ..= index_of_last_seen).rev().find_map(|index|
            tl_state.items
                .get(index)
                .and_then(|item| item.as_event())
                .filter(|ev| !is_thread || !ev.content().is_redacted())
                .and_then(|ev| ev.event_id())
                .map(|ev_id| ev_id.to_owned())
        );
        let Some(target_event_id) = target_event_id else { return };

        if tl_state.last_sent_read_receipt.as_deref() != Some(&target_event_id) {
            tl_state.unread_jumps.remember_skipped_mentions(&tl_state.kind, &tl_state.items, index_of_last_seen + 1);
            tl_state.last_sent_read_receipt = Some(target_event_id.clone());
            submit_async_request(MatrixRequest::ReadReceipt {
                timeline_kind: tl_state.kind.clone(),
                event_id: target_event_id.clone(),
                receipt_type: preferred_receipt_type(),
            });
        }

        // FullyRead moves the room-wide read marker; do NOT send it from a thread.
        if !matches!(tl_state.kind, TimelineKind::MainRoom { .. }) { return; }
        // Unread messages above what we've seen mean that the user jumped past them,
        // so the marker stays there until they've gone back to it or reached the bottom.
        if let Some(first_unread) = tl_state.unread_jumps.first_unread() {
            if !portal_list.is_at_end() { return; }
            // Until the timeline has loaded where the marker is now, we couldn't jump back there after moving it.
            if first_unread.event_id.is_none() {
                tl_state.withheld_fully_read = Some(target_event_id);
                return;
            }
        }

        // A "New Messages" marker still below what we've seen means there are
        // unread messages further down, so don't claim to have read past it.
        // (No marker at all just means the fully-read event isn't loaded.)
        let num_items_below_view = tl_state.items.len() - 1 - index_of_last_seen;
        let is_marker_below_view = tl_state.items
            .iter()
            .rev()
            .take(num_items_below_view)
            .any(|item| is_read_marker(item));
        // Never move the marker backwards past a FullyRead we already sent.
        // Look backwards from the end to find the last-sent FullyRead event.
        let mut advances = !is_marker_below_view;
        if let Some(last_sent_id) = tl_state.last_sent_fully_read.as_deref() {
            for item in tl_state.items.iter().rev() {
                let Some(ev_id) = item.as_event().and_then(|ev| ev.event_id()) else { continue };
                if ev_id == last_sent_id {
                    advances = false;
                    break;
                }
                if ev_id == target_event_id {
                    break;
                }
            }
        }
        if advances {
            tl_state.move_read_marker(target_event_id);
        } else {
            tl_state.unread_jumps.on_skipped_read_up_to(&target_event_id, &tl_state.items);
        }
    }

    /// Returns the widget refs used on every event, caching them if None.
    fn cached_widget_refs(&mut self, cx: &mut Cx) -> RoomScreenWidgetRefs {
        if let Some(refs) = &self.cached_refs {
            return refs.clone();
        }
        let refs = RoomScreenWidgetRefs {
            portal_list: self.portal_list(cx, ids!(timeline.list)),
            user_profile_sliding_pane: self.user_profile_sliding_pane(cx, ids!(user_profile_sliding_pane)),
            loading_pane: self.loading_pane(cx, ids!(loading_pane)),
            room_input_popup_menu: self.room_input_popup_menu(cx, ids!(room_input_popup_menu)),
            top_space: self.view.view(cx, ids!(top_space)),
            jump_to_bottom_button: self.jump_to_bottom_button(cx, ids!(jump_to_bottom_button)),
            unread_pills: self.view.unread_pills(cx, ids!(unread_pills)),
            pinned_messages_strip: self.view.pinned_messages_strip(cx, ids!(pinned_messages_strip)),
            pinned_messages_space: self.view.view(cx, ids!(pinned_messages_space)),
            room_input_bar: self.view.room_input_bar(cx, ids!(room_input_bar)),
            input_bar_glow: self.view.view(cx, ids!(input_bar_glow)),
            background: self.view.view(cx, ids!(room_screen_wrapper)),
            room_info_strip: self.view.room_info_strip(cx, ids!(room_info_strip)),
            typing_notice: self.view.typing_notice(cx, ids!(typing_notice)),
        };
        self.cached_refs = Some(refs.clone());
        refs
    }

    /// Asks for older history when the first item(s) in the timeline come into view.
    fn send_pagination_request_on_reached_start(
        &mut self,
        _cx: &mut Cx,
        actions: &ActionsBuf,
        portal_list: &PortalListRef,
    ) {
        if !portal_list.reached_start(actions) || self.not_joined.is_some() { return };
        let Some(tl) = self.tl_state.as_mut() else { return };
        if tl.backwards_pagination.is_fully_paginated() { return };
        log!("Timeline hit first item in {}", tl.kind);
        tl.paginate_backwards();
    }

    /// Shows the loading indicator for when we're fetching older messages.
    ///
    /// We keep the indicator visible until the UI has actually processed the new items.
    fn update_top_space_visibility(&mut self, cx: &mut Cx) {
        let RoomScreenWidgetRefs { portal_list, top_space, .. } = self.cached_widget_refs(cx);
        // A room we aren't in can't load any more of its history.
        let is_loading = self.not_joined.is_none()
            && self.tl_state.as_ref().is_some_and(|tl| tl.backwards_pagination.is_loading() && tl.loads_at_top(portal_list.first_id()));
        top_space.set_visible(cx, is_loading);
    }
}

impl RoomScreenRef {
    /// See [`RoomScreen::set_displayed_room()`].
    pub fn set_displayed_room(
        &self,
        cx: &mut Cx,
        room_name_id: &RoomNameId,
        thread_root_event_id: Option<OwnedEventId>,
    ) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.set_displayed_room(cx, room_name_id, thread_root_event_id);
    }

    pub fn hide_displayed_room(&self, cx: &mut Cx) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.hide_displayed_room(cx);
    }

    /// Marks this room as having been opened by the backwards swipe gesture,
    /// meaning that it isn't yet fully visible or considered "open".
    pub fn mark_as_revealed_by_swipe(&self) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.is_revealed_by_swipe = true;
    }

    /// Marks this screen's room as opened, which clears its unread flag.
    ///
    /// Loading a room's timeline already does this, so it's only needed for a room that was loaded earlier,
    /// e.g., one whose tab was already open, or one that was revealed by a swipe gesture that just completed.
    pub fn mark_as_opened(&self, cx: &mut Cx) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.is_revealed_by_swipe = false;
        if inner.is_loaded
            && inner.not_joined.is_none()
            && let Some(TimelineKind::MainRoom { room_id }) = inner.timeline_kind.as_ref()
        {
            clear_unread_flag_on_open(cx, room_id);
        }
    }

    pub fn handle_room_action_bar_action(&self, cx: &mut Cx, action: RoomActionBarAction) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.handle_room_action_bar_action(cx, action);
    }

    /// Returns whether panes can be opened in this RoomScreen, which is showing a timeline of the given room,
    /// or will show it once it's initialized (if it's in a background dock tab after dock restore).
    ///
    /// Panes are docked in a loaded timeline, and the timeline of a room we aren't in (anymore) never gets loaded.
    /// But if we got removed from the room while its timeline was already loaded, its panes still work.
    pub fn can_open_panes(&self, cx: &mut Cx, room_id: &OwnedRoomId) -> bool {
        self.borrow().is_some_and(|inner| inner.tl_state.is_some())
            || get_or_fetch_room_membership(cx, room_id)
                .is_none_or(|membership| membership.state == RoomState::Joined)
    }

    /// Returns the kinds of panes that are docked in the given timeline, which this RoomScreen is showing,
    /// or will show once it's initialized (if it's in a background dock tab after dock restore).
    ///
    /// Returns `None` if no pane can be opened there; see [`Self::can_open_panes()`].
    pub fn shown_panes(&self, cx: &mut Cx, timeline_kind: &TimelineKind) -> Option<Vec<RoomPaneKind>> {
        if !self.can_open_panes(cx, timeline_kind.room_id()) {
            return None;
        }
        let inner = self.borrow()?;
        Some(if inner.tl_state.is_some() {
            inner.view.room_pane_dock(cx, ids!(room_pane_dock)).shown_panes()
        } else {
            timeline_state_store::stored_panes(timeline_kind)
        })
    }

    /// Jumps to the given event once this RoomScreen has drawn the given timeline,
    /// e.g., right after navigating to that timeline, which could still be loading.
    ///
    /// Does nothing if this RoomScreen isn't showing the given timeline.
    pub fn jump_to_event_when_shown(
        &self,
        cx: &mut Cx,
        timeline_kind: &TimelineKind,
        event_id: OwnedEventId,
        description: String,
    ) {
        let Some(mut inner) = self.borrow_mut() else { return };
        if inner.timeline_kind.as_ref() != Some(timeline_kind) {
            error!("BUG: can't jump to event {event_id}: this RoomScreen isn't showing {timeline_kind}.");
            return;
        }
        inner.jump_to_event_after_draw(cx, event_id, description);
    }

    /// Like [`Self::jump_to_event_when_shown()`], but for an unread message that mentions the user,
    /// so what they see there counts as read.
    pub fn jump_to_mention_when_shown(&self, cx: &mut Cx, timeline_kind: &TimelineKind, mention: UnreadMention) {
        let event_id = mention.event_id.clone();
        if let Some(mut inner) = self.borrow_mut() {
            inner.unread_target = Some(mention.into());
        }
        self.jump_to_event_when_shown(cx, timeline_kind, event_id, MENTION_DESCRIPTION.into());
    }

    /// Focuses the text input in this RoomScreen's input bar once it has been drawn.
    pub fn focus_input_bar_when_shown(&self, cx: &mut Cx) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.focus_input_bar_after_draw(cx);
    }

    /// Cancels what this RoomScreen hasn't done yet since it was opened: focusing its input bar,
    /// starting its read receipt timer, and jumping to the event of a tapped notification.
    pub fn cancel_pending_actions(&self) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.focus_input_bar_on_show = false;
        inner.start_read_receipt_timer_on_draw = false;
        inner.deferred_jump.take_if(|jump| matches!(jump.kind, DeferredJumpKind::OnceSynced { .. }));
    }

    /// Call this when the user leaves this RoomScreen, e.g., for another tab, but its timeline stays open.
    pub fn on_timeline_left(&self) {
        let Some(mut inner) = self.borrow_mut() else { return };
        // If the user is still holding on to the timeline, we won't hear about it when they let go.
        inner.read_receipt_state.is_held = false;
        if let Some(tl) = inner.tl_state.as_mut() {
            tl.on_left();
        }
    }
}


/// Shows the unread badge on the jump to bottom button, so that the user knows
/// that there are new messages below the viewport.
fn show_unread_message_badge(cx: &mut Cx, jump_to_bottom_button: &JumpToBottomButtonRef, timeline_kind: &TimelineKind) {
    // The count is unknown at first.
    jump_to_bottom_button.show_unread_message_badge(cx, UnreadMessageCount::Unknown);
    // We can fetch the actual unread count for MainRoom timelines only (an SDK limitation).
    if matches!(timeline_kind, TimelineKind::MainRoom { .. }) {
        submit_async_request(MatrixRequest::GetNumberUnreadMessages {
            timeline_kind: timeline_kind.clone(),
        });
    }
}

/// Subscribes to or unsubscribes from room-level updates that are needed
/// while a timeline is open and being shown.
///
/// Thread timelines only need the room's pinned events and what's unread.
fn subscribe_to_room_updates(timeline_kind: &TimelineKind, subscribe: bool, show_typing_notices: bool) {
    submit_async_request(MatrixRequest::SubscribeToPinnedEventIds {
        timeline_kind: timeline_kind.clone(),
        subscribe,
    });
    submit_async_request(MatrixRequest::SubscribeToUnreads {
        timeline_kind: timeline_kind.clone(),
        subscribe,
    });
    let TimelineKind::MainRoom { room_id } = timeline_kind else { return };
    submit_async_request(MatrixRequest::SubscribeToOwnUserReadReceiptsChanged {
        room_id: room_id.clone(),
        subscribe,
    });
    submit_async_request(MatrixRequest::SubscribeToTypingNotices {
        room_id: room_id.clone(),
        subscribe: subscribe && show_typing_notices,
    });
    submit_async_request(MatrixRequest::SubscribeToIdentityResets {
        room_id: room_id.clone(),
        subscribe,
    });
}


/// Actions for the room screen's tooltip.
#[derive(Clone, Debug, Default)]
pub enum RoomScreenTooltipActions {
    /// Mouse over event when the mouse is over the read receipt.
    HoverInReadReceipt {
        /// The rect of the moused over widget
        widget_rect: Rect,
        /// Includes the list of users who have seen this event
        read_receipts: indexmap::IndexMap<matrix_sdk::ruma::OwnedUserId, Receipt>,
    },
    /// Mouse over event when the mouse is over the reaction button.
    HoverInReactionButton {
        /// The rectangle (bounds) of the hovered-over widget.
        widget_rect: Rect,
        /// Includes the list of users who have reacted to the emoji.
        reaction_data: ReactionData,
    },
    /// Mouse out event and clear tooltip.
    HoverOut,
    #[default]
    None,
}

/// A message that is sent from a background async task to a room's timeline view
/// for the purpose of update the Timeline UI contents or metadata.
pub enum TimelineUpdate {
    /// The very first update a given room's timeline receives.
    FirstUpdate {
        /// The initial list of timeline items (events) for a room.
        initial_items: Vector<Arc<TimelineItem>>,
    },
    /// The content of a room's timeline was updated in the background.
    NewItems {
        /// The entire list of timeline items (events) for a room.
        new_items: Vector<Arc<TimelineItem>>,
        /// The range of indices in the `items` list that have been changed in this update
        /// and thus must be removed from any caches of drawn items in the timeline.
        /// Any items outside of this range are assumed to be unchanged and need not be redrawn.
        changed_indices: Range<usize>,
        /// An optimization that informs the UI whether the changes to the timeline
        /// resulted in new items being *appended to the end* of the timeline.
        is_append: bool,
        /// Whether to clear the entire cache of drawn items in the timeline.
        ///
        /// This supersedes `changed_indices` and is used when the entire timeline is being redrawn.
        clear_cache: bool,
        /// Whether the UI should forget where the previous history started.
        ///
        /// Set this to `true` when history is cleared or replaced. Also set it when the backend
        /// sends the full current item list after a backwards pagination request, because that
        /// list may include a history reset the UI hasn't seen yet.
        ///
        /// On success, the following [`TimelineUpdate::PaginationCompleted`] update tells us whether
        /// we've reached the beginning of the current history.
        was_timeline_reset: bool,
        /// How many items at the end of `new_items` this update didn't touch, though they may have moved.
        num_unchanged_at_end: usize,
    },
    /// The items that were dropped from the timeline, e.g., because lots of messages came in at once.
    ///
    /// The user may still see those, so they're kept up to date until we send a [`MatrixRequest::ForgetDroppedItems`].
    DroppedItems(Vector<Arc<TimelineItem>>),
    /// Only the upload progress of local echoes (pending message) changed.
    LocalEchoProgress {
        new_items: Vector<Arc<TimelineItem>>,
    },
    /// The updated number of unread messages in the room.
    NewUnreadMessagesCount(UnreadMessageCount),
    /// The target event ID was found at the given `index` in the timeline items vector.
    ///
    /// This means that the RoomScreen widget can scroll the timeline up to this event,
    /// and the background `timeline_subscriber_handler` async task can stop looking for this event.
    TargetEventFound {
        target_event_id: OwnedEventId,
        index: usize,
    },
    /// A notice that the background task doing pagination for this room is currently running
    /// a pagination request in the given direction, and is waiting for that request to complete.
    PaginationRunning(PaginationDirection),
    /// An error occurred while paginating the timeline for this room.
    PaginationError {
        error: timeline::Error,
        direction: PaginationDirection,
    },
    /// One pagination request finished successfully.
    ///
    /// The backend sends the full current item list and any found target event *before* this notice,
    /// so the UI handles those items before deciding whether to hide the loading indicator or request another page.
    PaginationCompleted {
        /// Whether the requested end of history was reached, and no more pages are needed.
        /// This is the timeline start for backwards pagination, and the timeline end for forwards pagination.
        is_fully_paginated: bool,
        direction: PaginationDirection,
    },
    /// A notice that event details have been fetched from the server,
    /// including a `result` that indicates whether the request was successful.
    EventDetailsFetched {
        event_id: OwnedEventId,
        result: Result<(), matrix_sdk_ui::timeline::Error>,
    },
    /// A notice that fresh thread-summary details were fetched for a thread root.
    ThreadSummaryDetailsFetched {
        thread_root_event_id: OwnedEventId,
        timeline_item_index: usize,
        num_replies: Option<u32>,
        latest_reply_preview_text: Option<String>,
    },
    /// The result of a request to edit a message in this timeline.
    MessageEdited {
        timeline_event_item_id: TimelineEventItemId,
        result: Result<(), matrix_sdk_ui::timeline::Error>,
    },
    /// One of the user's edits was rejected, so what they typed should go back into its editor.
    EditRejected(RejectedEdit),
    /// A notice that the room's members have been fetched from the server,
    /// though the success or failure of the request is not yet known until the client
    /// requests the member info via a timeline event's `sender_profile()` method.
    RoomMembersSynced,
    /// A notice that the room's full member list has been fetched from the server,
    /// includes a complete list of room members that can be shared across components.
    /// This is different from RoomMembersSynced which only indicates members were fetched
    /// but doesn't provide the actual data.
    RoomMembersListFetched {
        members: Vec<RoomMember>,
        /// Whether none are missing, which some can be until all of them were synced from the server.
        is_complete: bool,
    },
    /// A notice that the room's member list could not be fetched.
    RoomMembersListFetchFailed {
        error: String,
    },
    /// A notice with an option of Media Request Parameters that one or more requested media items (images, videos, etc.)
    /// that should be displayed in this timeline have now been fetched and are available.
    MediaFetched(MediaRequestParameters),
    /// A notice that one or more members of a this room are currently typing.
    TypingUsers {
        /// The list of users (their displayable name) who are currently typing in this room.
        users: Vec<String>,
    },
    /// An update containing the set of pinned events in this room.
    PinnedEventIds(Vec<OwnedEventId>),
    /// What the user hasn't read yet in this timeline.
    Unreads(Unreads),
    /// The members of this room whose identities were reset, which we haven't acknowledged yet.
    IdentityResets(Vec<IdentityReset>),
    /// An update containing the currently logged-in user's power levels for this room.
    UserPowerLevels(UserPowerLevels),
    /// A notice that this room has been changed to use encryption.
    /// It's only possible to go from unencrypted --> encrypted, not the other way.
    RoomEncrypted,
    /// The rules for showing images in this room, sent before its first items and again after they change.
    MediaRules(RoomMediaRules),
    /// The account's notification keywords, sent before this timeline's first items and again after they change.
    KeywordRules(KeywordRules),
    /// The search for the given user's read receipt (last-seen event) finished.
    UserReadReceiptFetched {
        user_id: OwnedUserId,
        /// Their last-seen event ID (which we should now jump to),
        /// or `None` if we couldn't find it.
        event_id: Option<OwnedEventId>,
    },
    /// A notice that the given room has been tombstoned (closed)
    /// and replaced by the given successor room.
    Tombstoned(SuccessorRoomDetails),
    /// A notice that link preview data for a URL has been fetched and is now available.
    LinkPreviewFetched,
    /// A file upload has been started in the background for this timeline.
    FileUploadStarted {
        upload_id: FileUploadAttemptId,
        file_name: String,
        in_reply_to: Option<OwnedEventId>,
        abort_handle: futures_util::future::AbortHandle,
    },
    /// The file being uploaded was read from storage and handed to the send queue.
    /// This means that we have to discard the local echo message if we cancel it.
    FileUploadQueuing {
        upload_id: FileUploadAttemptId,
        transaction_id: OwnedTransactionId,
    },
    /// There's an update on the progress for a specific file upload attempt.
    FileUploadProgress {
        upload_id: FileUploadAttemptId,
        current_bytes: usize,
        total_bytes: usize,
    },
    /// A message failed before it even reached the send queue,
    /// so we should restore/redisplay it in the room input bar.
    SendFailedBeforeBeingQueued {
        message: MessageToSend,
        replied_to: Option<Reply>,
    },
    /// An error occurred during a specific file-upload attempt.
    FileUploadError {
        upload_id: FileUploadAttemptId,
        error: String,
        /// The upload to resubmit if the error was retry-able, otherwise `None`.
        retryable_upload: Option<crate::shared::file_upload_modal::AttachmentUpload>,
    },
    /// The room input bar is done showing this upload's status (either success or failure).
    ///
    /// At this point, the upload status view can be hidden, as the
    /// message's send indicator will show its status from here on out.
    FileUploadComplete {
        upload_id: FileUploadAttemptId,
    },
    /// Download finished. `Ok` if bytes hit disk, `Err(msg)` otherwise.
    /// The download section briefly shows its success/failure status, then
    /// `AttachmentDownloadResultExpired` clears the entry from `pending_downloads`.
    AttachmentDownloadFinished(OwnedMxcUri, Result<(), String>),
    /// The status of a finished download has been shown for long enough, so drop its entry,
    /// unless a new download of that attachment has begun since then.
    AttachmentDownloadResultExpired(OwnedMxcUri),
    /// Drop the entry so the download section goes back to its default buttons.
    AttachmentDownloadReset(OwnedMxcUri),
    /// How the user's latest vote in a poll in this room is going, which the poll shows until it has been sent
    /// (see [`ChosenPollVote`]).
    PollVote {
        poll_start_event_id: OwnedEventId,
        vote: ChosenPollVote,
    },
}

/// An action indicating that the main UI thread can now free the given set
/// of decoded images from makepad's image cache.
///
/// This is typically used for when a timeline has been closed and its
/// decoded images are no longer needed, so they can be dropped to save memory.
#[derive(Debug)]
pub struct DropDecodedImagesAction(pub Vec<PathBuf>);

/// Stores timeline UI state that is not currently owned by a `RoomScreen`.
mod timeline_state_store {
    use super::*;

    /// The current ownership state for a timeline's UI state.
    #[allow(clippy::large_enum_variant)]
    enum StateEntry {
        /// No widget is displaying this timeline, so its state is parked here,
        /// and can be taken by another `RoomScreen` in the future.
        Stored(TimelineUiState),
        /// A `RoomScreen` is displaying this timeline, so it's not available.
        Taken {
            /// The widget UID of the RoomScreen that is currently displaying this timeline.
            owner: WidgetUid,
            /// A flag indicating that this timeline's backend async task that handles
            /// timeline sync & updates was closed while the timeline was still being shown.
            /// See [`put_back()`] for more info. 
            invalidated: bool,
            /// A flag indicating that the screen showing this timeline was closed,
            /// so its docked panes can drop their loaded data once it's put back.
            was_closed: bool,
        },
    }

    /// Result of trying to take ownership of a timeline's UI state.
    #[allow(clippy::large_enum_variant)]
    pub(super) enum TakeResult {
        /// A previously-saved state existed and has been taken by the caller.
        Taken(TimelineUiState),
        /// Another widget already took this timeline state and is displaying it.
        AlreadyTaken { owner: WidgetUid },
        /// No saved state exists, so a new `TimelineUiState` can be created
        /// from newly-available timeline endpoints.
        Missing,
    }

    thread_local! {
        /// All timeline states (for timelines that have been shown),
        /// one per room/thread timeline. Only relevant from the main UI thread.
        static TIMELINE_STATES: RefCell<HashMap<TimelineKind, StateEntry>> = RefCell::new(HashMap::new());
    }

    /// Attempts to take ownership of the saved UI state for `kind`.
    pub(super) fn take(_cx: &mut Cx, kind: &TimelineKind, owner: WidgetUid) -> TakeResult {
        TIMELINE_STATES.with_borrow_mut(|states| {
            match states.remove(kind) {
                Some(StateEntry::Stored(state)) => {
                    states.insert(kind.clone(), StateEntry::Taken { owner, invalidated: false, was_closed: false });
                    TakeResult::Taken(state)
                }
                Some(StateEntry::Taken { owner: current_owner, invalidated, was_closed }) => {
                    states.insert(kind.clone(), StateEntry::Taken { owner: current_owner, invalidated, was_closed });
                    TakeResult::AlreadyTaken { owner: current_owner }
                }
                None => TakeResult::Missing,
            }
        })
    }

    /// Records that `owner` has created and taken ownership of a new timeline state.
    ///
    /// This is only supposed to be used when a new timeline is created by taking
    /// the backend timeline endpoints.
    pub(super) fn mark_taken(_cx: &mut Cx, kind: &TimelineKind, owner: WidgetUid) {
        TIMELINE_STATES.with_borrow_mut(|states| {
            match states.insert(kind.clone(), StateEntry::Taken { owner, invalidated: false, was_closed: false }) {
                Some(StateEntry::Stored(_)) => {
                    error!("RoomScreen::show_timeline(): timeline {kind} unexpectedly had a stored state while creating a new state");
                }
                Some(StateEntry::Taken { owner: current_owner, .. }) if current_owner != owner => {
                    error!("RoomScreen::show_timeline(): timeline {kind} was already taken by widget {current_owner:?}, but widget {owner:?} created a new state");
                }
                Some(StateEntry::Taken { .. }) | None => {}
            }
        });
    }

    /// Puts a timeline's UI state back into the store after a `RoomScreen` hides it,
    /// which allows a future RoomScreen to take it again.
    ///
    /// Note: this function gets called from drop handlers so it can't take `&mut Cx`,
    ///       but those drop handlers are only reachable from the main UI thread anyway.
    pub(super) fn put_back(owner: WidgetUid, mut state: TimelineUiState) {
        let kind = state.kind.clone();
        TIMELINE_STATES.with_borrow_mut(|states| {
            match states.remove(&kind) {
                Some(StateEntry::Taken { owner: current_owner, invalidated, was_closed }) if current_owner == owner => {
                    if invalidated || was_closed {
                        drop_decoded_images(&state);
                    }
                    // If it was invalidated and we (the `owner`) was the RoomScreen currently showing it,
                    // just return here to keep it removed from the TIMELINE_STATES.
                    if invalidated {
                        return;
                    }
                    if was_closed {
                        state.saved_state.room_panes.iter_mut().for_each(SavedRoomPane::drop_data);
                    }
                }
                Some(StateEntry::Taken { owner: current_owner, .. }) => {
                    error!("RoomScreen::save_state(): timeline {kind} was put back by widget {owner:?}, but it was taken by widget {current_owner:?}");
                }
                Some(StateEntry::Stored(_)) => {
                    error!("RoomScreen::save_state(): timeline {kind} was put back by widget {owner:?}, but a stored state already existed");
                }
                None => {
                    log!("RoomScreen::save_state(): timeline {kind} was put back by widget {owner:?} without a taken marker");
                }
            }
            states.insert(kind, StateEntry::Stored(state));
        });
    }

    /// Returns the kinds of panes that will be docked in the given timeline once a `RoomScreen` shows it again.
    pub(super) fn stored_panes(kind: &TimelineKind) -> Vec<RoomPaneKind> {
        TIMELINE_STATES.with_borrow(|states| match states.get(kind) {
            Some(StateEntry::Stored(state)) => state.saved_state.room_panes.iter().map(|pane| pane.kind().clone()).collect(),
            _ => Vec::new(),
        })
    }

    /// Drops the loaded data of the given timeline's docked panes.
    /// Since its screen was closed, its decoded images get freed too.
    pub(super) fn drop_pane_data(_cx: &mut Cx, kind: &TimelineKind) {
        TIMELINE_STATES.with_borrow_mut(|states| match states.get_mut(kind) {
            Some(StateEntry::Stored(state)) => {
                state.saved_state.room_panes.iter_mut().for_each(SavedRoomPane::drop_data);
                drop_decoded_images(state);
            }
            Some(StateEntry::Taken { was_closed, .. }) => *was_closed = true,
            None => {}
        });
    }

    /// Drops every stored timeline state and `Taken` marker.
    ///
    /// This is used when all timeline UI state is being reset globally, such as
    /// during logout or session teardown.
    pub(super) fn clear_all(_cx: &mut Cx) {
        TIMELINE_STATES.with_borrow_mut(|states| {
            for entry in states.values() {
                if let StateEntry::Stored(state) = entry {
                    drop_decoded_images(state);
                }
            }
            states.clear();
        });
    }

    /// Marks the given timeline's cached UI state as invalidated because we closed/stopped
    /// the corresponding backend async timeline sync loop task for it.
    ///
    /// This ensures that a new timeline (and async sync task) will be re-created for it
    /// the next time that we want to show it.
    pub(super) fn invalidate(_cx: &mut Cx, kind: &TimelineKind) {
        TIMELINE_STATES.with_borrow_mut(|states| {
            if let Some(StateEntry::Taken { invalidated, .. }) = states.get_mut(kind) {
                // If this timeline is currently being shown (it was `Taken`), just set the flag
                // so it'll be dropped (see `put_back()`) when it's hidden by the RoomScreen.
                *invalidated = true;
                return;
            }

            // Otherwise, if it's not being shown, just remove it now.
            if let Some(StateEntry::Stored(state)) = states.remove(kind) {
                drop_decoded_images(&state);
            }
        });
    }

    /// Invalidates the states of a room's main timeline and all of its thread timelines,
    /// e.g., for when that room has been left or banned.
    pub(super) fn invalidate_entire_room(_cx: &mut Cx, room_id: &RoomId) {
        TIMELINE_STATES.with_borrow_mut(|states| {
            states.retain(|kind, entry| {
                if kind.room_id() != room_id {
                    return true;
                }
                match entry {
                    // Same as `invalidate()`: keep the shown UI state but flag it
                    // such that `put_back()` drops it when the RoomScreen hides it.
                    StateEntry::Taken { invalidated, .. } => {
                        *invalidated = true;
                        true
                    }
                    StateEntry::Stored(state) => {
                        drop_decoded_images(state);
                        false
                    }
                }
            });
        });
    }

    /// Frees the decoded images of a timeline that nothing shows anymore.
    fn drop_decoded_images(state: &TimelineUiState) {
        let image_keys = state.media_cache.get_image_cache_keys();
        if !image_keys.is_empty() {
            Cx::post_action(DropDecodedImagesAction(image_keys));
        }
    }

    /// Returns `true` if the given timeline's state was invalidated while a RoomScreen was still displaying it,
    /// meaning we deliberately destructed it (and therefore it shouldn't be auto-reconnected to new endpoints).
    pub(super) fn is_invalidated(kind: &TimelineKind) -> bool {
        TIMELINE_STATES.with_borrow(|states| {
            matches!(states.get(kind), Some(StateEntry::Taken { invalidated: true, .. }))
        })
    }
}

/// The UI-side state of a single room's timeline, which is only accessed/updated by the UI thread.
///
/// This struct should only include states that need to be persisted for a given room
/// across multiple `Hide`/`Show` cycles of that room's timeline within a RoomScreen.
/// If a state is more temporary and shouldn't be persisted when the timeline is hidden,
/// then it should be stored in the RoomScreen widget itself, not in this struct.
struct TimelineUiState {
    /// Info determining whether this is a main room timeline is a thread-focused timeline.
    kind: TimelineKind,

    /// The power levels of the currently logged-in user in this room.
    user_power: UserPowerLevels,

    /// Whether this room is encrypted. Once enabled it can never be disabled.
    is_encrypted: bool,

    /// The rules for showing images in this room.
    media_rules: RoomMediaRules,

    /// The account's notification keywords, which we highlight in the messages they highlighted.
    keyword_rules: KeywordRules,

    /// The list of room members for this room.
    room_members: Option<Arc<Vec<RoomMember>>>,
    /// Whether `room_members` was complete at some point, in which case it can only miss a few recent changes.
    were_all_members_fetched: bool,

    /// Tracks requests for older messages, their pending results, and whether the start was reached.
    ///
    /// Keeps the loading indicator visible until the UI has processed a page's items and result.
    backwards_pagination: BackwardsPaginationState,

    /// The list of items (events) in this room's timeline that our client currently knows about.
    ///
    /// While there's a `kept_place`, these are older than the latest items, which are in there.
    items: Vector<Arc<TimelineItem>>,

    /// The timeline's latest items, if we're still showing older ones so that the user doesn't lose their place.
    kept_place: Option<KeptPlace>,

    /// The latest versions of the items that were dropped from the timeline, as long as we still show them.
    dropped_items: Vector<Arc<TimelineItem>>,

    /// Whether the last message was on screen when the timeline was last drawn, even if only partially.
    /// A new timeline starts out there.
    is_at_bottom: bool,

    /// The index (in `items`) of our newest fully-sent message that nobody has read yet,
    /// which is the only message that should show a "Sent" status icon.
    index_of_last_own_sent: Option<usize>,

    /// The index (in `items`) of our earliest message that failed to send unrecoverably,
    /// which blocks every message queued after it until it's retried or cancelled.
    index_of_first_own_failed: Option<usize>,

    /// The range of items (indices in the above `items` list) whose event **contents** have been drawn
    /// since the last update and thus do not need to be re-populated on future draw events.
    ///
    /// This range is partially cleared on each background update (see below) to ensure that
    /// items modified during the update are properly redrawn. Thus, it is a conservative
    /// "cache tracker" that may not include all items that have already been drawn,
    /// but that's okay because big updates that clear out large parts of the rangeset
    /// only occur during back pagination, which is both rare and slow in and of itself.
    /// During typical usage, new events are appended to the end of the timeline,
    /// meaning that the range of already-drawn items doesn't need to be cleared.
    ///
    /// Upon a background update, only the changed items are removed from this set,
    /// plus any items whose state event group changed along with them.
    /// Toggling a group (or jumping into a collapsed one) also forgets that group's items.
    content_drawn_since_last_update: RangeSet<usize>,

    /// Same as `content_drawn_since_last_update`, but for the event **profiles** (avatar, username).
    profile_drawn_since_last_update: RangeSet<usize>,

    /// The `cx.reload_generation` that the above drawn-item caches were filled in.
    drawn_reload_generation: u64,

    /// The RoomScreen whose timeline list the above drawn-item caches were filled in.
    drawn_room_screen_uid: WidgetUid,

    /// The channel receiver for timeline updates for this room.
    ///
    /// Here we use a synchronous (non-async) channel because the receiver runs
    /// in a sync context and the sender runs in an async context,
    /// which is okay because a sender on an unbounded channel never needs to block.
    update_receiver: crossbeam_channel::Receiver<TimelineUpdate>,

    /// The sender for timeline requests from a RoomScreen showing this room
    /// to the background async task that handles this room's timeline updates.
    request_sender: TimelineRequestSender,

    /// The cache of media items (images, videos, etc.) that appear in this timeline.
    ///
    /// Currently this excludes avatars, as those are shared across multiple rooms.
    media_cache: MediaCache,

    /// Cache for link preview data indexed by URL to avoid redundant network requests.
    link_preview_cache: LinkPreviewCache,
    /// Cached fetched thread-summary details, keyed by thread-root event ID.
    fetched_thread_summaries: HashMap<OwnedEventId, FetchedThreadSummary>,
    /// Set of thread roots currently being fetched to avoid duplicate in-flight requests.
    pending_thread_summary_fetches: HashSet<OwnedEventId>,

    /// The states relevant to the UI display of this timeline that are saved upon
    /// a `Hide` action and restored upon a `Show` action.
    saved_state: SavedState,

    /// The jump that's still scrolling, e.g., after a click on a reply preview.
    ongoing_jump: Option<OngoingJump>,
    /// The highlight of the message that the latest jump went to, while it's shown.
    message_highlight: Option<MessageHighlight>,

    /// Whether another backwards pagination was asked for while one was already in progress.
    ///
    /// See `paginate_backwards()`, which handles this.
    paginate_again_when_done: bool,

    /// When a backwards pagination last failed; see [`RETRY_PAGINATION_AFTER_ERROR_DELAY`].
    last_pagination_error_at: Option<Instant>,

    /// The last event we sent a `Read`/`ReadPrivate` receipt for (to avoid re-sending).
    last_sent_read_receipt: Option<OwnedEventId>,
    /// The last event we sent a `FullyRead` receipt for (to avoid re-sending).
    last_sent_fully_read: Option<OwnedEventId>,
    /// The event that we'll send a `FullyRead` receipt for once the first unread message is loaded, or once the user leaves.
    withheld_fully_read: Option<OwnedEventId>,

    /// If `Some`, this room has been tombstoned and the details of its successor room
    /// are contained within. If `None`, the room has not been tombstoned.
    tombstone_info: Option<SuccessorRoomDetails>,

    /// Media/file attachments in this timeline that are currently being downloaded.
    pending_downloads: SmallVec<[PendingDownload; 1]>,

    /// Reply previews the user has expanded that should be shown in full.
    /// Collapsed reply previews (their default state) are absent from this set.
    expanded_reply_previews: HashSet<TimelineEventItemId>,

    /// Messages whose link previews the user has expanded to show all of them, not just the first few.
    expanded_link_previews: HashSet<TimelineEventItemId>,

    /// Messages whose images were hidden (see `AppPreferences::auto_show_media`) until the user clicked them.
    shown_media: HashSet<TimelineEventItemId>,

    /// The votes that the user chose last in this room's polls, keyed by each poll's start event,
    /// which those polls show until they've been sent and this timeline shows them too.
    poll_votes: HashMap<OwnedEventId, ChosenPollVote>,

    /// The user's rejected edits that still have to go back into their editor, oldest first.
    rejected_edits: Vec<RejectedEdit>,

    /// Contiguous groups of small state events that can be collapsed together.
    state_event_groups: StateEventGroups,

    /// Which knocks in this timeline are still waiting to be answered.
    ///
    /// Pending knocks should not be part of a collapsed group, and should show an invite button.
    pending_knocks: PendingKnocks,

    /// The items to keep in place on screen through timeline updates, until the list draws again.
    ///
    /// Right after the list draws, this is `None`, since those items are wherever that draw put them
    /// (see [`ScrollAnchors::take()`]). They're kept while the timeline is hidden too, so the updates
    /// it gets in the meantime keep those items in place.
    scroll_anchors: Option<ScrollAnchors>,

    /// Animates the read marker out of its old spot and into its new one.
    read_marker: ReadMarkerState,

    /// The unread messages that the user can jump to.
    unread_jumps: UnreadJumps,
}

impl TimelineUiState {
    /// Returns whether the last event in this timeline is on screen, even if only partially.
    fn is_bottom_visible(&self, cx: &Cx, portal_list: &PortalListRef) -> bool {
        // While we're keeping the user's place, our last item isn't the latest one.
        self.kept_place.is_none() && (portal_list.is_at_end() || self.items.len().checked_sub(1).is_some_and(|last_id| {
            // A last item hidden in a collapsed group takes up no space,
            // so check the summary item for that group instead.
            let last_shown = self.state_event_groups.summary_item_if_collapsed(last_id).unwrap_or(last_id);
            let list_height = portal_list.area().rect(cx).size.y;
            portal_list.position_of_item(cx, last_shown).is_some_and(|position| position < list_height)
        }))
    }

    /// Returns whether messages that are being loaded go above the first one the user sees,
    /// rather than somewhere below it to get back to their place.
    fn loads_at_top(&self, first_id: usize) -> bool {
        self.kept_place.is_none() || !self.has_older_content(first_id)
    }

    /// Returns the timeline's latest items, even if they aren't shown yet.
    fn latest_items(&self) -> &Vector<Arc<TimelineItem>> {
        self.kept_place.as_ref().map_or(&self.items, |place| &place.latest_items)
    }

    /// Returns the update that shows the timeline's latest items, once there's no place to keep for the user anymore.
    fn latest_items_to_show(&self) -> Option<TimelineUpdate> {
        let new_items = self.kept_place.as_ref().filter(|place| place.is_over)?.latest_items.clone();
        Some(TimelineUpdate::NewItems {
            changed_indices: 0..new_items.len(),
            new_items,
            is_append: false,
            clear_cache: true,
            // We already checked these for the timeline's start when we got them.
            was_timeline_reset: false,
            num_unchanged_at_end: 0,
        })
    }

    /// Returns whether we should keep showing the items that we have, because the messages that the user is looking at
    /// aren't in the timeline's new items (yet).
    ///
    /// At the bottom, they want to see the newest messages, so there's no place to keep.
    fn should_keep_place(&mut self, portal_list: &PortalListRef, new_items: &Vector<Arc<TimelineItem>>) -> bool {
        let scroll_target = portal_list.is_smooth_scrolling();
        match &self.kept_place {
            Some(place) if place.is_over => return false,
            // Replacing the items could make a smooth scroll miss its target, so that waits until the scroll is done.
            Some(_) if scroll_target.is_some() => return true,
            _ => {}
        }
        // A scroll to the bottom goes past the last item.
        if self.is_at_bottom || scroll_target.is_some_and(|target| target >= self.items.len())
            // Nothing got dropped from the front.
            || self.items.front().zip(new_items.front()).is_some_and(|(old, new)| Arc::ptr_eq(old, new))
        {
            return false;
        }
        let anchors = ScrollAnchors::take(&mut self.scroll_anchors, portal_list, &self.items, &self.state_event_groups);
        let place = anchors.first_index();
        self.scroll_anchors = Some(anchors);
        place.is_some_and(|place| !goes_back_to_place(&self.items, new_items, place))
    }

    /// If we should keep showing the items that we have instead of the given new ones, this drops the messages from blocked users.
    ///
    /// Returns whether there were any, in which case `latest_items_to_show()` returns the update that shows the remaining items.
    fn drop_blocked_users(&mut self, portal_list: &PortalListRef, new_items: &Vector<Arc<TimelineItem>>) -> bool {
        // Like above, this waits until an ongoing smooth scroll is done.
        if portal_list.is_smooth_scrolling().is_some() || !self.should_keep_place(portal_list, new_items) {
            return false;
        }
        let Some(remaining_items) = without_blocked_users(&self.items) else { return false };
        self.kept_place = Some(KeptPlace { latest_items: remaining_items, is_over: true, ..Default::default() });
        true
    }

    /// Shows the timeline's latest items if the user has scrolled down to a message that those have too.
    fn update_kept_place_after_draw(&mut self, portal_list: &PortalListRef) {
        let Some(place) = self.kept_place.as_ref().filter(|_| portal_list.is_smooth_scrolling().is_none()) else { return };
        let anchors = ScrollAnchors::capture(portal_list, &self.items, &self.state_event_groups);
        if anchors.first_index().is_some_and(|index| goes_back_to_place(&self.items, &place.latest_items, index)) {
            self.stop_keeping_place();
        }
    }

    /// Shows any changes to the items that were dropped from the timeline, e.g., a reaction, or forgets those once we don't show them anymore.
    ///
    /// Returns whether any of our `items` changed.
    fn update_dropped_items(&mut self, portal_list: &PortalListRef) -> bool {
        let Some(place) = self.kept_place.as_ref() else {
            if !self.dropped_items.is_empty() {
                self.dropped_items.clear();
                submit_async_request(MatrixRequest::ForgetDroppedItems { timeline_kind: self.kind.clone() });
            }
            return false;
        };
        let Some(new_items) = place.latest_versions(&self.items, &self.dropped_items) else { return false };
        let changes = ChangedItems::between(&self.items, &new_items, 0, 0);
        let mut anchors = ScrollAnchors::take(&mut self.scroll_anchors, portal_list, &self.items, &self.state_event_groups);
        anchors.refind(&self.items, &new_items, false);
        self.items = new_items;
        self.forget_drawn(changes.iter().map(|change| change.new.clone()));
        // A message that just got deleted may belong to a group now, for example.
        let (groups, timeline) = self.groups_and_timeline_info();
        let regrouped = groups.rebuild_ranges(&timeline, changes.iter().map(|change| (change.new.clone(), change.len_change())));
        self.forget_drawn(regrouped);
        if let Some((first_id, first_scroll)) = anchors.pin(&self.items, &self.state_event_groups) {
            portal_list.set_first_id_and_scroll_in_place(first_id, first_scroll);
        }
        anchors.remember_list_position(portal_list);
        self.scroll_anchors = Some(anchors);
        true
    }

    /// Makes the next signal show the timeline's latest items, e.g., because the user is leaving the place that we've been keeping.
    fn stop_keeping_place(&mut self) {
        if let Some(place) = self.kept_place.as_mut() {
            place.is_over = true;
            SignalToUI::set_ui_signal();
        }
    }

    /// Does the same if the latest items include the given message, which the user wants to go to. Returns whether they do.
    fn leave_kept_place_for(&mut self, timeline_event_id: &TimelineEventItemId) -> bool {
        let is_included = self.kept_place.as_ref()
            .is_some_and(|place| index_of_timeline_event(&place.latest_items, timeline_event_id).is_some());
        if is_included {
            self.stop_keeping_place();
        }
        is_included
    }

    /// Updates the user's latest vote in the poll started by the given event, unless we know of a newer one.
    fn update_poll_vote(&mut self, poll_start_event_id: OwnedEventId, vote: ChosenPollVote) {
        if self.poll_votes.get(&poll_start_event_id).is_some_and(|latest| latest.chosen_at > vote.chosen_at) {
            return;
        }
        self.forget_drawn_event(&poll_start_event_id);
        if vote.status == PollVoteStatus::Dropped {
            self.poll_votes.remove(&poll_start_event_id);
        } else {
            self.poll_votes.insert(poll_start_event_id, vote);
        }
    }

    /// Forgets the user's votes in polls that have been sent and that this timeline shows now.
    ///
    /// After that, the timeline can't show one of their earlier votes anymore, since those were all sent before.
    fn forget_synced_poll_votes(&mut self) {
        if self.poll_votes.is_empty() {
            return;
        }
        let Some(own_user_id) = current_user_id() else { return };
        let synced: Vec<OwnedEventId> = self.poll_votes.iter()
            .filter(|(event_id, vote)| vote.status == PollVoteStatus::Sent
                && index_of_event(&self.items, event_id, self.items.len(), usize::MAX)
                    .and_then(|index| self.items.get(index)?.as_event()?.content().as_poll())
                    .is_some_and(|poll| vote.is_shown_in(poll, &own_user_id))
            )
            .map(|(event_id, _)| event_id.clone())
            .collect();
        for event_id in synced {
            self.poll_votes.remove(&event_id);
            self.forget_drawn_event(&event_id);
        }
    }

    /// Makes the given event's item get populated again the next time it's drawn.
    fn forget_drawn_event(&mut self, event_id: &EventId) {
        if let Some(index) = index_of_event(&self.items, event_id, self.items.len(), usize::MAX) {
            self.content_drawn_since_last_update.remove(index .. index + 1);
        }
    }

    /// Returns this timeline's items, kind and pending knocks, which decide how items get drawn and grouped.
    fn timeline_info(&self) -> TimelineInfo<'_> {
        TimelineInfo { items: &self.items, kind: &self.kind, pending_knocks: &self.pending_knocks }
    }

    /// Returns this timeline's state event groups, plus the [`TimelineInfo`] they're grouped from.
    ///
    /// Regrouping needs the groups borrowed mutably and the items immutably at the same time,
    /// which only works by borrowing those fields separately, like this.
    fn groups_and_timeline_info(&mut self) -> (&mut StateEventGroups, TimelineInfo<'_>) {
        (&mut self.state_event_groups, TimelineInfo { items: &self.items, kind: &self.kind, pending_knocks: &self.pending_knocks })
    }

    /// Returns whether a backwards pagination failed less than [`RETRY_PAGINATION_AFTER_ERROR_DELAY`] ago.
    fn failed_recently(&self) -> bool {
        self.last_pagination_error_at.is_some_and(|at| at.elapsed() < RETRY_PAGINATION_AFTER_ERROR_DELAY)
    }

    /// Sends a back pagination request, or if one's already in progress, queues up another one for right after it.
    ///
    /// * Shows the loading indicator immediately.
    /// * Skips the request if we've reached the start or are waiting for the retry delay after an error.
    /// * Repeated requests will set `paginate_again_when_done`, which allows us to auto-ask for
    ///   another page after the current pagination request finishes.
    fn paginate_backwards(&mut self) {
        if self.backwards_pagination.is_fully_paginated() || self.failed_recently() {
            return;
        }
        if self.backwards_pagination.is_loading() {
            self.paginate_again_when_done = true;
            return;
        }
        self.backwards_pagination.mark_requested();
        submit_async_request(MatrixRequest::PaginateTimeline {
            timeline_kind: self.kind.clone(),
            num_events: if self.kept_place.is_some() { PAGE_SIZE } else { 50 },
            direction: PaginationDirection::Backwards,
        });
    }

    /// Returns the index of the next item after `index` that the portal list draws.
    ///
    /// The portal list skips items hidden in collapsed groups (see [`StateEventGroups::next_drawn_after()`]).
    fn next_drawn_index(&self, index: usize) -> usize {
        self.state_event_groups.next_drawn_after(index, self.items.len())
    }

    /// Moves the room's read marker, i.e., the "New Messages" divider, to right after the given event.
    fn move_read_marker(&mut self, event_id: OwnedEventId) {
        self.unread_jumps.on_read_up_to(&event_id);
        self.withheld_fully_read = None;
        self.last_sent_fully_read = Some(event_id.clone());
        submit_async_request(MatrixRequest::ReadReceipt {
            timeline_kind: self.kind.clone(),
            event_id,
            receipt_type: ReceiptType::FullyRead,
        });
    }

    /// Call this when the user leaves this timeline, even if it stays open.
    fn on_left(&mut self) {
        if let Some(event_id) = self.withheld_fully_read.take() {
            self.unread_jumps.on_read_up_to(&event_id);
            self.last_sent_fully_read = Some(event_id.clone());
            submit_async_request(MatrixRequest::MoveReadMarkerAfterLeaving {
                room_id: self.kind.room_id().clone(),
                event_id,
            });
        }
        self.unread_jumps.on_timeline_left();
    }

    /// Smoothly scrolls the timeline's `portal_list` down by `distance`, where the item at `index` must be on screen.
    /// Returns the item that the list scrolls to for that.
    ///
    /// A smooth scroll to an item doesn't move the list if that item already starts within the viewport,
    /// so this moves the first item after it that starts below the viewport up by `distance`.
    /// If there's none, it does the same with the end of the list.
    fn scroll_down_by(&self, cx: &mut Cx, portal_list: &PortalListRef, distance: f64, index: usize, speed: f64) -> usize {
        let viewport_height = portal_list.area().rect(cx).size.y;
        let mut target = index;
        let mut target_top = 0.0;
        while target_top < viewport_height
            && let Some(slot) = portal_list.drawn_slot(target)
        {
            target_top = slot.start + slot.size;
            target = self.next_drawn_index(target);
        }
        if target_top >= viewport_height {
            portal_list.smooth_scroll_to(cx, target, speed, Some(usize::MAX), target_top - distance);
        }
        target
    }

    /// Returns whether there is visible older content above the viewport's `first_id` item.
    ///
    /// This skips a collapsed group of state events immediately above it.
    /// Loading more events into that group alone will not result in more message history
    /// being actually shown or available to scroll through.
    fn has_older_content(&self, first_id: usize) -> bool {
        let timeline = self.timeline_info();
        let top = self.state_event_groups.collapsed_group_right_before(&timeline, first_id).unwrap_or(first_id);
        state_event_group::shows_anything_before(&timeline, top)
    }

    /// Marks the items in the given ranges as not drawn, so they'll be fully redrawn next time.
    fn forget_drawn(&mut self, ranges: impl IntoIterator<Item = Range<usize>>) {
        for range in ranges {
            self.content_drawn_since_last_update.remove(range.clone());
            self.profile_drawn_since_last_update.remove(range);
        }
    }
}

/// A jump whose target gets highlighted once the list is done scrolling to it.
struct OngoingJump {
    item_id: usize,
    /// The item that the list is actually scrolling to, which is a later one
    /// if the target is already on screen (see `TimelineUiState::scroll_down_by()`).
    scroll_target: usize,
    /// This tells us if older items came in during the scroll and moved the target to a different index.
    timeline_event_id: TimelineEventItemId,
}

/// An unread message that the user wants to see, from a tapped notification or the pill that jumps to mentions.
struct UnreadTarget {
    event_id: OwnedEventId,
    /// When the message was sent, if known, so we can jump to the one closest to it if it isn't in the timeline.
    sent_at: Option<MilliSecondsSinceUnixEpoch>,
}

impl From<UnreadMention> for UnreadTarget {
    fn from(mention: UnreadMention) -> Self {
        Self { event_id: mention.event_id, sent_at: mention.sent_at }
    }
}

/// What the loading pane says we're looking for.
const MENTION_DESCRIPTION: &str = "the message that mentions you";
const FIRST_UNREAD_DESCRIPTION: &str = "the first unread message";

/// A jump that must wait until the timeline has been drawn with its latest items,
/// since the timeline's PortalList can only scroll to an item that has actually been drawn.
struct DeferredJump {
    kind: DeferredJumpKind,
    /// This next frame gets triggered after the timeline was drawn,
    /// which is how the jump action actually gets started.
    frame: NextFrame,
    /// How many items the timeline had when it was drawn.
    num_items: usize,
}

impl DeferredJump {
    fn new(kind: DeferredJumpKind) -> Self {
        Self { kind, frame: NextFrame::default(), num_items: 0 }
    }
}

enum DeferredJumpKind {
    /// Jump to the given event, searching for it if needed (see `RoomScreen::jump_to_event()`).
    Search {
        event_id: OwnedEventId,
        description: String,
    },
    /// Scroll to the given event, which has already been found in the timeline.
    ScrollTo {
        timeline_event_id: TimelineEventItemId,
    },
    /// Jump to the first unread message, now that it's loaded.
    ToFirstUnread,
    /// Scroll to the bottom of the timeline.
    ToBottom,
    /// Scroll to the given event as soon as the timeline has it, or jump to it like `Search`
    /// if it still doesn't have it once we're synced and `search_timer` is done, which is then empty.
    OnceSynced {
        timeline_event_id: TimelineEventItemId,
        description: String,
        search_timer: Timer,
        /// How far the user had scrolled the timeline when we started waiting, so we can tell if they scroll meanwhile.
        user_scroll_travel: f64,
    },
}

/// How long we wait for the timeline to show a reaction that the user sent before we give up on revealing it.
const REACTION_TO_REVEAL_TIMEOUT: Duration = Duration::from_secs(5);
/// How many frames it takes to scroll a reaction that the user sent into view.
const REVEAL_REACTION_SCROLL_FRAMES: f64 = 15.0;

/// A reaction that the user just sent, which we scroll into view once the timeline shows it
/// (see `RoomScreen::reveal_sent_reaction()`), so they can see that it went through.
struct ReactionToReveal {
    /// The message that the user reacted to.
    timeline_event_id: TimelineEventItemId,
    /// Where the message was in the timeline when the user reacted to it, which is where we look for it first.
    index: usize,
    reaction: String,
    /// When the user sent the reaction, so that we stop waiting for it to show up at some point.
    sent_at: Instant,
    /// This next frame gets triggered after the timeline was drawn, which is when we look for the reaction.
    frame: NextFrame,
    /// How many items the timeline had when it was drawn.
    num_items: usize,
}

impl ReactionToReveal {
    fn new(details: &MessageDetails, reaction: &str) -> Self {
        Self {
            timeline_event_id: details.timeline_event_id.clone(),
            index: details.item_id,
            reaction: reaction.to_owned(),
            sent_at: Instant::now(),
            frame: NextFrame::default(),
            num_items: 0,
        }
    }

    /// Returns the current index of the message that the user reacted to.
    fn find_message(&self, items: &Vector<Arc<TimelineItem>>) -> Option<usize> {
        if items.get(self.index).is_some_and(|item| is_timeline_event(item, &self.timeline_event_id)) {
            Some(self.index)
        } else {
            index_of_timeline_event(items, &self.timeline_event_id)
        }
    }
}

/// States that are necessary to save in order to maintain a consistent UI display for a timeline.
///
/// These are saved when navigating away from a timeline (upon `Hide`)
/// and restored when navigating back to a timeline (upon `Show`).
#[derive(Default)]
struct SavedState {
    /// The index of the first item in the timeline's PortalList that is currently visible,
    /// and the scroll offset from the top of the list's viewport to the beginning of that item.
    /// If this is `None`, then the timeline has not yet been scrolled by the user
    /// and the portal list will be set to "tail" (track) the bottom of the list.
    first_index_and_scroll: Option<(usize, f64)>,
    /// Whether the timeline was tracking the end of the list.
    was_at_end: bool,
    /// The state of all UI elements in the `RoomInputBar`.
    room_input_bar_state: RoomInputBarState,
    /// The panes docked around this timeline, e.g., the room's member list.
    room_panes: Vec<SavedRoomPane>,
    pinned_messages_strip: SavedPinnedMessagesStrip,
}

/// The timeline's zero-height item, for hidden items, plus the odd one in a collapsed group that the list couldn't skip over.
///
/// It's a bare widget rather than a `View` for the sake of efficiency.
#[derive(Script, ScriptHook, Widget)]
pub struct ZeroHeightItem {
    #[uid] uid: WidgetUid,
    #[redraw] #[rust] area: Area,
    #[walk] walk: Walk,
}

impl Widget for ZeroHeightItem {
    fn handle_event(&mut self, _cx: &mut Cx, _event: &Event, _scope: &mut Scope) {}

    fn draw_walk(&mut self, cx: &mut Cx2d, _scope: &mut Scope, walk: Walk) -> DrawStep {
        cx.walk_turtle_with_area(&mut self.area, walk);
        DrawStep::done()
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) struct ItemDrawnStatus {
    /// Whether the profile info (avatar and displayable username) were drawn for this item.
    pub(super) profile_drawn: bool,
    /// Whether the content of the item was drawn (e.g., the message text, image, video, sticker, etc).
    pub(super) content_drawn: bool,
}

#[derive(Clone, Debug)]
struct FetchedThreadSummary {
    /// The server's reply count (0 if the root had no thread summary), or `None` if we couldn't fetch the root.
    num_replies: Option<u32>,
    latest_reply_preview_text: Option<String>,
    /// The SDK's own reply count when this was fetched, so its later changes apply on top.
    sdk_num_replies_at_fetch: u32,
}
impl ItemDrawnStatus {
    /// Returns a new `ItemDrawnStatus` with both `profile_drawn` and `content_drawn` set to `true`.
    const fn both_drawn() -> Self {
        Self {
            profile_drawn: true,
            content_drawn: true,
        }
    }
}

/// Searches backwards for our newest fully-sent message that nobody has read yet,
/// and for our earliest failed send, which blocks everything queued behind it.
fn own_send_indices(
    items: &Vector<Arc<TimelineItem>>,
    is_main_timeline: bool,
) -> (Option<usize>, Option<usize>) {
    let mut first_failed = None;
    for (index, item) in items.iter().enumerate().rev() {
        let Some(event) = item.as_event() else { continue };
        // Anyone who read this has read past everything older, so we can stop here.
        // Local echoes carry no receipts, so a failed send is always found first.
        if !event.read_receipts().is_empty() { return (None, first_failed) }
        if !event.is_own() { continue }
        match event.send_state() {
            Some(EventSendState::SendingFailed { is_recoverable: false, .. }) => first_failed = Some(index),
            None | Some(EventSendState::Sent { .. }) => {
                let is_message = matches!(event.content(), TimelineItemContent::MsgLike(msg_like)
                    if matches!(msg_like.kind, MsgLikeKind::Message(_) | MsgLikeKind::Sticker(_) | MsgLikeKind::Poll(_) | MsgLikeKind::Redacted)
                        && !(is_main_timeline && msg_like.thread_root.is_some())
                );
                if is_message { return (Some(index), first_failed) }
            }
            _ => { }
        }
    }
    (None, first_failed)
}

/// Creates, populates, and adds a Message liveview widget to the given `PortalList`
/// with the given `item_id`.
///
/// The content of the returned `Message` widget is populated with data from a message
/// or sticker and its containing `EventTimelineItem`.
///
/// If `group_edge` is `Some`, the message is a deleted one at that end of an expanded group,
/// and the returned item also contains that group's header or collapse line.
fn populate_message_view(
    cx: &mut Cx2d,
    list: &mut PortalList,
    item_id: usize,
    timeline_kind: &TimelineKind,
    event_tl_item: &EventTimelineItem,
    msg_like_content: &MsgLikeContent,
    group_edge: Option<GroupEdge>,
    tl_items: &Vector<Arc<TimelineItem>>,
    state_event_groups: &StateEventGroups,
    media_cache: &mut MediaCache,
    link_preview_cache: &mut LinkPreviewCache,
    fetched_thread_summaries: &HashMap<OwnedEventId, FetchedThreadSummary>,
    pending_thread_summary_fetches: &mut HashSet<OwnedEventId>,
    user_power_levels: &UserPowerLevels,
    pinned_events: &[OwnedEventId],
    pending_downloads: &[PendingDownload],
    downloaded_files: Option<&DownloadedFiles>,
    expanded_reply_previews: &HashSet<TimelineEventItemId>,
    expanded_link_previews: &HashSet<TimelineEventItemId>,
    media_rules: RoomMediaRules,
    keyword_rules: &KeywordRules,
    shown_media: &HashSet<TimelineEventItemId>,
    poll_votes: &HashMap<OwnedEventId, ChosenPollVote>,
    is_newest_sent: bool,
    is_blocked_by_failed_send: bool,
    is_room_encrypted: bool,
    can_mention_sender: bool,
    item_drawn_status: ItemDrawnStatus,
    room_screen_widget_uid: WidgetUid,
) -> (WidgetRef, ItemDrawnStatus) {
    let mut new_drawn_status = item_drawn_status;
    let ts_millis = event_tl_item.timestamp();

    let mut is_server_notice = false; // whether this message is a Server Notice

    // Certain kinds of messages might set this to false anyway (to use the full Message) that.
    let mut use_compact_view = uses_compact_view(tl_items, state_event_groups, item_id, event_tl_item);

    let has_html_body: bool;

    // Sometimes we need to get the username/avatar up-front,
    // so we save that here to avoid calling the function twice.
    let mut set_username_and_get_avatar_retval = None;
    let mut has_room_mention = false;
    let mut download_info: Option<DownloadableAttachment> = None;
    // Whether the message shows buttons beneath it to download and share its `download_info`.
    let mut shows_download_section = true;
    let should_show_media = media_rules.should_show_media_from(cx, event_tl_item.sender())
        || shown_media.contains(&event_tl_item.identifier());
    let get_link_preview = |cx: &mut Cx, item: &WidgetRef| {
        let link_preview_ref = item.link_preview(cx, ids!(content.link_preview_view));
        link_preview_ref.set_expanded(cx, expanded_link_previews.contains(&event_tl_item.identifier()));
        link_preview_ref
    };
    // The list item that the message is drawn in, if that also contains a group's header or collapse line.
    let mut group_edge_item = None;
    // Whether the message only has something like a sticker, which looks better without a speech bubble around it.
    let mut needs_no_bubble = false;

    let (item, used_cached_item) = match &msg_like_content.kind {
        MsgLikeKind::Message(msg) => {
            let room_mention_room_id = if msg.mentions().is_some_and(|m| m.room) {
                has_room_mention = true;
                Some(timeline_kind.room_id())
            } else {
                None
            };
            // This looks for keywords in the message's body, so we only call it to populate its content.
            let get_keywords = || get_keywords_to_highlight(keyword_rules, event_tl_item, msg);
            match msg.msgtype() {
                // A notice message is just a message sent by an automated bot,
                // so we treat it just like a message but use a different font color.
                MessageType::Text(TextMessageEventContent { body, formatted, .. })
                | MessageType::Notice(NoticeMessageEventContent { body, formatted, .. }) => {
                    has_html_body = formatted.as_ref().is_some_and(|f| f.format == MessageFormat::Html);
                    let is_notice = matches!(msg.msgtype(), MessageType::Notice(_));
                    // Checking for only emoji scans the whole text, so we don't redo it on every draw:
                    // content that's already drawn keeps the template it was drawn with.
                    let is_emoji_only = match list.get_item(item_id) {
                        Some((template, _)) if item_drawn_status.content_drawn => {
                            template == id!(EmojiMessage) || template == id!(CondensedEmojiMessage)
                        }
                        _ => cx.global::<AppPreferencesGlobal>().0.enlarge_emoji_only_messages
                            && event_tl_item.contains_only_emojis(),
                    };
                    needs_no_bubble = is_emoji_only && !is_notice;
                    let template = match (is_notice, is_emoji_only, use_compact_view) {
                        (false, false, false) => id!(Message),
                        (false, false, true) => id!(CondensedMessage),
                        (false, true, false) => id!(EmojiMessage),
                        (false, true, true) => id!(CondensedEmojiMessage),
                        (true, _, false) => id!(NoticeMessage),
                        (true, _, true) => id!(CondensedNoticeMessage),
                    };
                    let (item, existed) = list.item_with_existed(cx, item_id, template);
                    if existed && item_drawn_status.content_drawn {
                        (item, true)
                    } else {
                        // The SDK ignores the whitespace around the emoji, which would take up a lot of room at their size.
                        let body = if is_emoji_only { body.trim() } else { body.as_str() };
                        let html_or_plaintext_ref =
                            item.html_or_plaintext(cx, ids!(content.message));
                        let mut link_preview_ref = get_link_preview(cx, &item);
                        new_drawn_status.content_drawn = populate_text_message_content(
                            cx,
                            &html_or_plaintext_ref,
                            None,
                            body,
                            formatted.as_ref(),
                            room_mention_room_id,
                            get_keywords(),
                            Some(&mut link_preview_ref),
                            Some(media_cache),
                            Some(link_preview_cache),
                            should_show_media,
                        );
                        (item, false)
                    }
                }
                MessageType::ServerNotice(sn) => {
                    is_server_notice = true;
                    has_html_body = false;
                    let (item, existed) = list.item_with_existed(cx, item_id, id!(ServerNoticeMessage));
                    if existed && item_drawn_status.content_drawn {
                        (item, true)
                    } else {
                        let html_or_plaintext_ref = item.html_or_plaintext(cx, ids!(content.message));
                        let formatted = format!(
                            "<b>Server notice:</b> {}<br><br><i>Notice type:</i>: {}{}{}",
                            utils::escape_text_and_line_breaks(&sn.body),
                            sn.server_notice_type.as_str(),
                            sn.limit_type.as_ref()
                                .map(|l| format!("<br><i>Limit type:</i> {}", l.as_str()))
                                .unwrap_or_default(),
                            sn.admin_contact.as_ref()
                                .map(|c| format!("<br><i>Admin contact:</i> {}", c))
                                .unwrap_or_default(),
                        );
                        let mut link_preview_ref = get_link_preview(cx, &item);
                        new_drawn_status.content_drawn = populate_text_message_content(
                            cx,
                            &html_or_plaintext_ref,
                            None,
                            &sn.body,
                            Some(&FormattedBody {
                                format: MessageFormat::Html,
                                body: formatted,
                            }),
                            room_mention_room_id,
                            None,
                            Some(&mut link_preview_ref),
                            Some(media_cache),
                            Some(link_preview_cache),
                            should_show_media,
                        );
                        (item, false)
                    }
                }
                // An emote is just like a message but is prepended with the user's name
                // to indicate that it's an "action" that the user is performing.
                MessageType::Emote(EmoteMessageEventContent { body, formatted, .. }) => {
                    has_html_body = formatted.as_ref().is_some_and(|f| f.format == MessageFormat::Html);
                    let template = if use_compact_view {
                        id!(CondensedMessage)
                    } else {
                        id!(Message)
                    };
                    let (item, existed) = list.item_with_existed(cx, item_id, template);
                    if existed && item_drawn_status.content_drawn {
                        (item, true)
                    } else {
                        // Draw the profile up front here because we need the username for the emote body.
                        let (sender_name, profile_drawn) = item.avatar(cx, ids!(header.avatar)).set_avatar_and_get_name(
                            cx,
                            timeline_kind,
                            event_tl_item.sender(),
                            Some(event_tl_item.sender_profile()),
                            event_tl_item.event_id(),
                            true,
                        );

                        let html_or_plaintext_ref =
                            item.html_or_plaintext(cx, ids!(content.message));
                        let mut link_preview_ref = get_link_preview(cx, &item);
                        let link_previews_drawn = populate_text_message_content(
                            cx,
                            &html_or_plaintext_ref,
                            Some(&sender_name.name),
                            body,
                            formatted.as_ref(),
                            room_mention_room_id,
                            get_keywords(),
                            Some(&mut link_preview_ref),
                            Some(media_cache),
                            Some(link_preview_cache),
                            should_show_media,
                        );
                        set_username_and_get_avatar_retval = Some((sender_name, profile_drawn));
                        new_drawn_status.content_drawn = link_previews_drawn;
                        (item, false)
                    }
                }
                MessageType::Image(image) => {
                    has_html_body = image.formatted.as_ref()
                        .is_some_and(|f| f.format == MessageFormat::Html);
                    let template = if use_compact_view {
                        id!(CondensedImageMessage)
                    } else {
                        id!(ImageMessage)
                    };
                    let (item, existed) = list.item_with_existed(cx, item_id, template);
                    let was_cached = existed && item_drawn_status.content_drawn;
                    let text_or_image_ref = item.text_or_image(cx, ids!(content.message.image));
                    if !was_cached {
                        new_drawn_status.content_drawn = populate_or_hide_image_message_content(
                            cx,
                            &text_or_image_ref,
                            image.info.as_deref().unwrap_or(&ImageInfo::default()),
                            image.source.clone(),
                            image.filename(),
                            media_cache,
                            should_show_media,
                        );
                        populate_media_caption(cx, &item, image.formatted_caption(), image.caption(), get_keywords(), should_show_media);
                    }
                    (download_info, shows_download_section) = image_download_info(&text_or_image_ref, DownloadableAttachment {
                        media_source: image.source.clone(),
                        filename: image.filename().to_owned(),
                        size: image.info.as_ref().and_then(|i| i.size).map(u64::from),
                        kind: DownloadKind::Image,
                    });
                    (item, was_cached)
                }
                MessageType::Location(location) => {
                    has_html_body = false;
                    let template = if use_compact_view {
                        id!(CondensedMessage)
                    } else {
                        id!(Message)
                    };
                    let (item, existed) = list.item_with_existed(cx, item_id, template);
                    if existed && item_drawn_status.content_drawn {
                        (item, true)
                    } else {
                        let html_or_plaintext_ref =
                            item.html_or_plaintext(cx, ids!(content.message));
                        item.link_preview(cx, ids!(content.link_preview_view)).clear(cx);
                        let is_location_fully_drawn = populate_location_message_content(
                            cx,
                            &html_or_plaintext_ref,
                            location,
                        );
                        new_drawn_status.content_drawn = is_location_fully_drawn;
                        (item, false)
                    }
                }
                MessageType::File(file_content) => {
                    has_html_body = file_content.formatted.as_ref().is_some_and(|f| f.format == MessageFormat::Html);
                    download_info = Some(DownloadableAttachment {
                        media_source: file_content.source.clone(),
                        filename: file_content.filename().to_owned(),
                        size: file_content.info.as_ref().and_then(|i| i.size).map(u64::from),
                        kind: DownloadKind::File,
                    });
                    let template = if use_compact_view {
                        id!(CondensedMessage)
                    } else {
                        id!(Message)
                    };
                    let (item, existed) = list.item_with_existed(cx, item_id, template);
                    if existed && item_drawn_status.content_drawn {
                        (item, true)
                    } else {
                        let html_or_plaintext_ref =
                            item.html_or_plaintext(cx, ids!(content.message));
                        item.link_preview(cx, ids!(content.link_preview_view)).clear(cx);
                        new_drawn_status.content_drawn = populate_file_message_content(
                            cx,
                            &html_or_plaintext_ref,
                            file_content,
                            get_keywords(),
                            should_show_media,
                        );
                        (item, false)
                    }
                }
                MessageType::Audio(audio) => {
                    has_html_body = audio.formatted.as_ref().is_some_and(|f| f.format == MessageFormat::Html);
                    download_info = Some(DownloadableAttachment {
                        media_source: audio.source.clone(),
                        filename: audio.filename().to_owned(),
                        size: audio.info.as_ref().and_then(|i| i.size).map(u64::from),
                        kind: DownloadKind::Audio,
                    });
                    let template = if use_compact_view {
                        id!(CondensedMessage)
                    } else {
                        id!(Message)
                    };
                    let (item, existed) = list.item_with_existed(cx, item_id, template);
                    if existed && item_drawn_status.content_drawn {
                        (item, true)
                    } else {
                        let html_or_plaintext_ref =
                            item.html_or_plaintext(cx, ids!(content.message));
                        item.link_preview(cx, ids!(content.link_preview_view)).clear(cx);
                        new_drawn_status.content_drawn = populate_audio_message_content(
                            cx,
                            &html_or_plaintext_ref,
                            audio,
                            get_keywords(),
                            should_show_media,
                        );
                        (item, false)
                    }
                }
                MessageType::Video(video) => {
                    has_html_body = video.formatted.as_ref().is_some_and(|f| f.format == MessageFormat::Html);
                    download_info = Some(DownloadableAttachment {
                        media_source: video.source.clone(),
                        filename: video.filename().to_owned(),
                        size: video.info.as_ref().and_then(|i| i.size).map(u64::from),
                        kind: DownloadKind::Video,
                    });
                    let template = if use_compact_view {
                        id!(CondensedMessage)
                    } else {
                        id!(Message)
                    };
                    let (item, existed) = list.item_with_existed(cx, item_id, template);
                    if existed && item_drawn_status.content_drawn {
                        (item, true)
                    } else {
                        let html_or_plaintext_ref =
                            item.html_or_plaintext(cx, ids!(content.message));
                        item.link_preview(cx, ids!(content.link_preview_view)).clear(cx);
                        new_drawn_status.content_drawn = populate_video_message_content(
                            cx,
                            &html_or_plaintext_ref,
                            video,
                            get_keywords(),
                            should_show_media,
                        );
                        (item, false)
                    }
                }
                MessageType::VerificationRequest(verification) => {
                    has_html_body = verification.formatted.as_ref().is_some_and(|f| f.format == MessageFormat::Html);
                    use_compact_view = false;
                    let template = id!(Message);
                    let (item, existed) = list.item_with_existed(cx, item_id, template);
                    if existed && item_drawn_status.content_drawn {
                        (item, true)
                    } else {
                        // Use `FormattedBody` to hold our custom summary of this verification request.
                        let formatted = FormattedBody {
                            format: MessageFormat::Html,
                            body: format!(
                                "<i>Sent a <b>verification request</b> to {}.<br>(Supported methods: {})</i>",
                                verification.to,
                                verification.methods
                                    .iter()
                                    .map(|m| m.as_str())
                                    .collect::<Vec<_>>()
                                    .join(", "),
                            ),
                        };
                        let html_or_plaintext_ref =
                            item.html_or_plaintext(cx, ids!(content.message));
                        let mut link_preview_ref = get_link_preview(cx, &item);

                        new_drawn_status.content_drawn = populate_text_message_content(
                            cx,
                            &html_or_plaintext_ref,
                            None,
                            &verification.body,
                            Some(&formatted),
                            room_mention_room_id,
                            None,
                            Some(&mut link_preview_ref),
                            Some(media_cache),
                            Some(link_preview_cache),
                            should_show_media,
                        );
                        (item, false)
                    }
                }
                _ => {
                    has_html_body = false;
                    use_compact_view = false;
                    let (item, existed) = list.item_with_existed(cx, item_id, id!(Message));
                    if existed && item_drawn_status.content_drawn {
                        (item, true)
                    } else {
                        item.link_preview(cx, ids!(content.link_preview_view)).clear(cx);
                        item.html_or_plaintext(cx, ids!(content.message)).show_plaintext(
                            cx,
                            format!("[Unsupported {:?}]", msg_like_content.kind),
                        );
                        new_drawn_status.content_drawn = true;
                        (item, false)
                    }
                }
            }
        }
        // Handle sticker messages that are static images.
        MsgLikeKind::Sticker(sticker) => {
            has_html_body = false;
            needs_no_bubble = true;
            let StickerEventContent { body, info, source, .. } = sticker.content();
            let template = if use_compact_view {
                id!(CondensedImageMessage)
            } else {
                id!(ImageMessage)
            };
            let (item, existed) = list.item_with_existed(cx, item_id, template);
            let was_cached = existed && item_drawn_status.content_drawn;

            let text_or_image_ref = item.text_or_image(cx, ids!(content.message.image));
            let media_source: MediaSource = source.clone().into();
            if !was_cached {
                new_drawn_status.content_drawn = populate_or_hide_image_message_content(
                    cx,
                    &text_or_image_ref,
                    info,
                    media_source.clone(),
                    body,
                    media_cache,
                    should_show_media,
                );
                populate_media_caption(cx, &item, None, None, None, should_show_media);
            }
            (download_info, shows_download_section) = image_download_info(&text_or_image_ref, DownloadableAttachment {
                media_source,
                filename: if body.is_empty() { "sticker" } else { body.as_str() }.to_owned(),
                size: info.size.map(u64::from),
                kind: DownloadKind::Image,
            });
            (item, was_cached)
        }
        MsgLikeKind::Poll(poll_state) => {
            has_html_body = false;
            let template = if use_compact_view {
                id!(CondensedPollMessage)
            } else {
                id!(PollMessage)
            };
            let (item, existed) = list.item_with_existed(cx, item_id, template);
            if existed && item_drawn_status.content_drawn {
                (item, true)
            } else {
                // Only the poll's creator, or someone who can delete others' messages, may end it.
                let can_end = user_power_levels.can_end_poll()
                    && (event_tl_item.is_own() || user_power_levels.can_redact_others());
                let mut poll = PollData::new(
                    poll_state,
                    current_user_id().as_deref(),
                    event_tl_item.event_id().is_some(),
                    user_power_levels.can_vote_in_poll(),
                    can_end,
                );
                poll.show_chosen_vote(event_tl_item.event_id().and_then(|event_id| poll_votes.get(event_id)));
                item.poll_view(cx, ids!(content.message)).set_poll(cx, &event_tl_item.identifier(), poll);
                new_drawn_status.content_drawn = true;
                (item, false)
            }
        }
        // Handle messages that have been redacted (deleted).
        MsgLikeKind::Redacted => {
            has_html_body = false;
            let template = match (group_edge, use_compact_view) {
                // A group's first item never uses the compact view.
                (Some(GroupEdge::Start), _) => id!(GroupStartRedactedMessage),
                (Some(GroupEdge::End), false) => id!(GroupEndRedactedMessage),
                (Some(GroupEdge::End), true) => id!(GroupEndCondensedRedactedMessage),
                (None, false) => id!(RedactedMessage),
                (None, true) => id!(CondensedRedactedMessage),
            };
            let (list_item, existed) = list.item_with_existed(cx, item_id, template);
            let item = message_in_list_item(cx, template, &list_item);
            if group_edge.is_some() {
                // The group is expanded, so its header only shows the button to collapse it.
                if !existed {
                    list_item.state_event_group_header(cx, ids!(group_header)).set_expanded(cx, true);
                }
                group_edge_item = Some(list_item);
            }
            if existed && item_drawn_status.content_drawn {
                (item, true)
            } else {
                let html_or_plaintext_ref = item.html_or_plaintext(cx, ids!(content.message));
                new_drawn_status.content_drawn = populate_redacted_message_content(
                    cx,
                    &html_or_plaintext_ref,
                    event_tl_item,
                    timeline_kind.room_id(),
                );
                (item, false)
            }
        }
        other => {
            has_html_body = false;
            use_compact_view = false;
            let (item, existed) = list.item_with_existed(cx, item_id, id!(Message));
            if existed && item_drawn_status.content_drawn {
                (item, true)
            } else {
                item.link_preview(cx, ids!(content.link_preview_view)).clear(cx);
                item.html_or_plaintext(cx, ids!(content.message)).show_plaintext(
                    cx,
                    format!("[Unsupported {:?}] ", other),
                );
                new_drawn_status.content_drawn = true;
                (item, false)
            }
        }
    };

    // Re-set even for cached items: the portal list recycles widgets, so
    // the same template might now be showing a totally different message.
    let message_details = MessageDetails::new(
        event_tl_item,
        item_id,
        timeline_kind,
        user_power_levels,
        pinned_events,
        has_html_body,
        has_room_mention,
        room_screen_widget_uid,
    );
    let timeline_event_id = &message_details.timeline_event_id;

    // If we didn't use a cached item, we need to draw all other message content:
    // the reactions, the read receipts avatar row, the reply preview.
    if !used_cached_item {
        // Redacted messages must never show reactions, even if the SDK still reports some.
        let reactions = (!matches!(msg_like_content.kind, MsgLikeKind::Redacted))
            .then(|| event_tl_item.reactions());
        let should_show_others_media = media_rules.should_show_others_media(cx);
        item.reaction_list(cx, ids!(content.reaction_list)).set_list(
            cx,
            reactions,
            timeline_kind,
            timeline_event_id,
            item_id,
            user_power_levels.can_send_reaction(),
            should_show_others_media,
        );
        populate_read_receipts(&item, cx, timeline_kind, event_tl_item);
        let is_reply_fully_drawn = draw_replied_to_message(
            cx,
            &item.lazy_view(cx, ids!(replied_to_message)),
            timeline_kind,
            msg_like_content.in_reply_to.as_ref(),
            event_tl_item.event_id(),
            media_rules,
        );
        let is_thread_summary_fully_drawn = populate_thread_root_summary(
            cx,
            &item,
            item_id,
            timeline_kind,
            msg_like_content,
            event_tl_item,
            fetched_thread_summaries,
            pending_thread_summary_fetches,
            media_rules,
        );

        // The content is only considered to be fully drawn if the logic above marked it as such
        // *and* if the reply preview was also fully drawn
        // *and* if the thread root summary (if applicable) was also fully drawn.
        new_drawn_status.content_drawn &= is_reply_fully_drawn;
        new_drawn_status.content_drawn &= is_thread_summary_fully_drawn;
    }

    let download_state = download_info.as_ref()
        .map(|info| download_display_state(media_source_mxc(&info.media_source), pending_downloads, downloaded_files))
        .unwrap_or_default();
    let is_reply_expanded = expanded_reply_previews.contains(timeline_event_id);
    let has_bubble_layout = cx.global::<AppPreferencesGlobal>().0.timeline_layout == TimelineLayout::SpeechBubbles;
    let bubble_style = has_bubble_layout.then(|| BubbleStyle {
        is_own: event_tl_item.is_own(),
        is_continuation: use_compact_view && !is_server_notice,
        is_continued: is_continued_by_next_message(tl_items, state_event_groups, item_id),
        is_mention: message_details.should_be_highlighted,
        is_bare: needs_no_bubble && !message_details.should_be_highlighted && msg_like_content.in_reply_to.is_none(),
    });
    item.as_message().set_data(
        cx,
        message_details,
        event_tl_item,
        download_info,
        shows_download_section,
        download_state,
        is_reply_expanded,
        is_newest_sent,
        is_blocked_by_failed_send,
        is_room_encrypted,
        can_mention_sender,
        bubble_style,
    );


    // If `used_cached_item` is false, we should always redraw the profile, even if profile_drawn is true.
    let skip_draw_profile =
        use_compact_view || (used_cached_item && item_drawn_status.profile_drawn);
    // A server notice doesn't need a special header (it's fixed).
    if skip_draw_profile || is_server_notice {
        // log!("\t --> populate_message_view(): SKIPPING profile draw for item_id: {item_id}");
        new_drawn_status.profile_drawn = true;
    } else {
        // log!("\t --> populate_message_view(): DRAWING  profile draw for item_id: {item_id}");
        let (sender_name, profile_drawn) = set_username_and_get_avatar_retval.unwrap_or_else(||
            item.avatar(cx, ids!(header.avatar)).set_avatar_and_get_name(
                cx,
                timeline_kind,
                event_tl_item.sender(),
                Some(event_tl_item.sender_profile()),
                event_tl_item.event_id(),
                true,
            )
        );
        item.username_label(cx, ids!(header.username))
            .set_user(cx, event_tl_item.sender(), &sender_name.name, sender_name.is_ambiguous);
        // Verification can't vouch for unencrypted messages, and our own avatar doesn't need a badge.
        let verification_state = (is_room_encrypted && !event_tl_item.is_own())
            .then(|| get_or_fetch_user_verification_state(cx, event_tl_item.sender()))
            .flatten();
        item.user_verification_badge(cx, ids!(header.verification_badge)).show_state(cx, verification_state);
        new_drawn_status.profile_drawn = profile_drawn;
    }

    // If we've previously drawn the item content, skip all other steps.
    if used_cached_item && item_drawn_status.content_drawn && item_drawn_status.profile_drawn {
        return (group_edge_item.unwrap_or(item), new_drawn_status);
    }

    // Set the timestamp.
    if let Some(dt) = unix_time_millis_to_datetime(ts_millis) {
        item.timestamp(cx, ids!(profile.timestamp)).set_date_time(cx, dt);
    }
    let is_pinned = event_tl_item.event_id().is_some_and(|event_id| pinned_events.iter().any(|ev| ev == event_id));
    item.view(cx, ids!(profile.pinned_badge)).set_visible(cx, is_pinned);

    // Set the "edited" indicator if this message was edited, otherwise hide it
    // (this widget may be reused for a non-edited message at the same row).
    let edited_indicator = item.lazy_view(cx, ids!(profile.edited_indicator));
    let is_edited = match &msg_like_content.kind {
        MsgLikeKind::Message(msg) => msg.is_edited(),
        MsgLikeKind::Poll(poll) => poll.is_edit(),
        _ => false,
    };
    if is_edited {
        edited_indicator.set_visible(cx, true);
        edited_indicator.content().as_edited_indicator().set_latest_edit(cx, event_tl_item);
    } else {
        edited_indicator.set_visible(cx, false);
    }

    item.message_shield(cx, ids!(profile.message_shield)).show_for_message(cx, event_tl_item);

    #[cfg(feature = "tsp")] {
        use matrix_sdk::ruma::serde::Base64;
        use crate::tsp::{self, tsp_sign_indicator::{TspSignState, TspSignIndicatorWidgetRefExt}};

        if let Some(mut tsp_sig) = event_tl_item.latest_json()
            .and_then(|raw| raw.get_field::<serde_json::Value>("content").ok())
            .flatten()
            .and_then(|content_obj| content_obj.get("org.robius.tsp_signature").cloned())
            .and_then(|tsp_sig_value| serde_json::from_value::<Base64>(tsp_sig_value).ok())
            .map(|b64| b64.into_inner())
        {
            log!("Found event {:?} with TSP signature.", event_tl_item.event_id());
            let tsp_sign_state = if let Some(sender_vid) = tsp::tsp_state_ref().lock().unwrap()
                .get_verified_vid_for(event_tl_item.sender())
            {
                log!("Found verified VID for sender {}: \"{}\"", event_tl_item.sender(), sender_vid.identifier());
                tsp_sdk::crypto::verify(&*sender_vid, &mut tsp_sig).map_or(
                    TspSignState::WrongSignature,
                    |(msg, msg_type)| {
                        log!("TSP signature verified successfully!\n    Msg type: {msg_type:?}\n    Message: {:?} ({msg:X?})", std::str::from_utf8(msg));
                        TspSignState::Verified
                    }
                )
            } else {
                TspSignState::Unknown
            };

            log!("TSP signature state for event {:?} is {:?}", event_tl_item.event_id(), tsp_sign_state);
            item.tsp_sign_indicator(cx, ids!(profile.tsp_sign_indicator))
                .show_with_state(cx, tsp_sign_state);
        } else {
            // Hide the TSP indicator (in case we reused the message widget at this item index).
            item.tsp_sign_indicator(cx, ids!(profile.tsp_sign_indicator)).hide(cx);
        }
    }

    (group_edge_item.unwrap_or(item), new_drawn_status)
}

/// Returns the message in a timeline list item that was created from the given `template`.
///
/// That's the item itself, unless it's a deleted message drawn along with a group's header or collapse line.
fn message_in_list_item(cx: &Cx, template: LiveId, list_item: &WidgetRef) -> WidgetRef {
    if template == id!(GroupStartRedactedMessage) {
        list_item.widget(cx, ids!(first_event))
    } else if template == id!(GroupEndRedactedMessage) || template == id!(GroupEndCondensedRedactedMessage) {
        list_item.widget(cx, ids!(last_event))
    } else {
        list_item.clone()
    }
}

/// Returns the message or state event in a timeline list item that was created from the given `template`,
/// without anything that comes along with it, like the header of its group.
fn event_in_list_item(cx: &Cx, template: LiveId, list_item: &WidgetRef) -> WidgetRef {
    if template == id!(SmallStateEventItem) {
        list_item.widget(cx, ids!(event))
    } else if template == id!(GroupSummaryItem) {
        list_item.widget(cx, ids!(first_event))
    } else {
        message_in_list_item(cx, template, list_item)
    }
}

/// Returns what the highlight goes around for the given message (or state event), which must have already been drawn.
fn highlight_shape(cx: &mut Cx, event: &WidgetRef) -> Option<HighlightShape> {
    /// The space on both sides of an event's background, except for a message that mentions the user.
    const BG_INSET: f64 = 4.0;

    let message = event.borrow::<Message>();
    if let Some(message) = &message
        && message.bubble_style.is_some()
        && let Some(bubble) = &message.speech_bubble_ref
    {
        return bubble.get_highlight_shape(cx);
    }
    let is_mention = message.is_some_and(|message| message.details.as_ref().is_some_and(|details| details.should_be_highlighted));
    let inset = if is_mention { 0.0 } else { BG_INSET };
    let rect = event.area().rect(cx);
    Some(HighlightShape {
        rect: Rect { pos: rect.pos + dvec2(inset, 0.0), size: rect.size - dvec2(2.0 * inset, 0.0) },
        bubble_style: None,
        parts: Vec::new(),
    })
}

/// Draws the Html or plaintext body of the given Text, Notice, or Emote message, or an image's caption, into the `message_content_widget`.
/// Also populates link previews if a link_preview_ref is provided.
///
/// If this is an emote, i.e., a `/me` message, the name of its `emote_sender` is shown in front of it.
///
/// Any images in its Html and its link previews are hidden unless `should_show_media` is true,
/// and any of the given `keywords` in its text are highlighted.
///
/// Returns whether the text items were fully drawn.
pub fn populate_text_message_content(
    cx: &mut Cx,
    message_content_widget: &HtmlOrPlaintextRef,
    emote_sender: Option<&str>,
    body: &str,
    formatted_body: Option<&FormattedBody>,
    room_mention_room_id: Option<&OwnedRoomId>,
    keywords: Option<&KeywordRules>,
    link_preview_ref: Option<&mut LinkPreviewRef>,
    media_cache: Option<&mut MediaCache>,
    link_preview_cache: Option<&mut LinkPreviewCache>,
    should_show_media: bool,
) -> bool {
    /// If this is a room mention, replace `@room` text in `html` with a pill
    /// link to the room so it renders as a red room pill with the room's avatar.
    fn apply_room_mention<'a>(html: Cow<'a, str>, room_id: Option<&OwnedRoomId>) -> Cow<'a, str> {
        const ROOM_MENTION: [char; 5] = ['@', 'r', 'o', 'o', 'm'];
        let Some(room_id) = room_id else { return html };
        // Some clients already link @room in the formatted_body, and it can be part of
        // another link too, e.g., one to `@roombot:matrix.org`.
        let html_with_pills = utils::wrap_html_text(&html, &ELEMENTS_WITHOUT_LINKS, "</a>", |_, text| {
            text.windows(ROOM_MENTION.len()).enumerate()
                .filter(|(_, chars)| *chars == ROOM_MENTION)
                .map(|(i, chars)| (i..i + chars.len(), format!("<a href=\"https://matrix.to/#/{room_id}\">").into()))
                .collect()
        });
        html_with_pills.map_or(html, Cow::Owned)
    }

    /// Puts an emote's "* <username> " in front of it, as suggested by the Matrix spec.
    ///
    /// The name isn't part of the message, so this has to come last, to keep an ID or keyword in it as it is.
    fn add_emote_sender<'a>(text: Cow<'a, str>, emote_sender: Option<&str>, is_html: bool) -> Cow<'a, str> {
        match emote_sender {
            Some(name) if is_html => format!("* {} {text}", htmlize::escape_text(name)).into(),
            Some(name) => format!("* {name} {text}").into(),
            None => text,
        }
    }

    // The message was HTML-formatted rich text.
    let mut links = Vec::new();
    if let Some(fb) = formatted_body.as_ref()
        .and_then(|fb| (fb.format == MessageFormat::Html).then_some(fb))
    {
        let linkified_html = utils::linkify_get_urls(
            utils::trim_start_html_line_breaks(&fb.body),
            true,
            Some(&mut links),
        );
        let html = highlight_keywords(apply_room_mention(linkified_html, room_mention_room_id), keywords);
        message_content_widget.show_message_html(cx, &add_emote_sender(html, emote_sender, true), should_show_media);
    }
    // The message was non-HTML plaintext.
    else {
        let html = match utils::linkify_get_urls(body, false, Some(&mut links)) {
            // `apply_room_mention()` and `highlight_keywords()` may turn this plaintext into HTML, so we escape it first.
            Cow::Borrowed(plaintext) if room_mention_room_id.is_some() || keywords.is_some() => htmlize::escape_text(plaintext),
            linkified_html => linkified_html,
        };
        let html = highlight_keywords(apply_room_mention(html, room_mention_room_id), keywords);
        let is_html = matches!(html, Cow::Owned(_));
        let text = add_emote_sender(html, emote_sender, is_html);
        if is_html {
            message_content_widget.show_html(cx, text.replace('\n', "<br>"));
        } else {
            message_content_widget.show_plaintext(cx, text);
        }
    };

    // Populate link previews if all required parameters are provided
    if let (Some(link_preview_ref), Some(media_cache), Some(link_preview_cache)) = 
        (link_preview_ref, media_cache, link_preview_cache)
    {
        link_preview_ref.populate_below_message(
            cx,
            &links,
            should_show_media,
            media_cache,
            link_preview_cache,
            &populate_image_message_content,
        )
    } else {
        true
    }
}


/// Populates the caption (and makes its view visible) for the given message `item`.
///
/// Prefers the formatted caption (HTML), with an optional plaintext caption as fallback.
/// Any images in the formatted caption are hidden unless `should_show_media` is true,
/// and any of the given `keywords` in the caption are highlighted.
fn populate_media_caption(
    cx: &mut Cx,
    item: &WidgetRef,
    formatted_caption: Option<&FormattedBody>,
    backup_caption: Option<&str>,
    keywords: Option<&KeywordRules>,
    should_show_media: bool,
) {
    let formatted_caption = formatted_caption
        .filter(|fb| fb.format == MessageFormat::Html && !fb.body.trim().is_empty());
    let backup_caption = backup_caption.filter(|c| !c.trim().is_empty());
    let should_show = formatted_caption.is_some() || backup_caption.is_some();
    if should_show {
        populate_text_message_content(
            cx,
            &item.html_or_plaintext(cx, ids!(content.message.caption_view.caption)),
            None,
            backup_caption.unwrap_or_default(),
            formatted_caption,
            None,
            keywords,
            None,
            None,
            None,
            should_show_media,
        );
    }
    item.view(cx, ids!(content.message.caption_view)).set_visible(cx, should_show);
}

/// Returns the HTML of a file's caption and a line break after it, or nothing if it has no caption.
///
/// Any of the given `keywords` in the caption are highlighted.
fn get_file_caption_html(
    formatted_caption: Option<&FormattedBody>,
    backup_caption: Option<&str>,
    keywords: Option<&KeywordRules>,
) -> String {
    let caption = match (formatted_caption.filter(|fb| fb.format == MessageFormat::Html), backup_caption) {
        (Some(fb), _) => utils::linkify(&fb.body, true),
        (None, Some(text)) => utils::linkify_plaintext(text).into(),
        (None, None) => return String::new(),
    };
    format!("{}<br>", highlight_keywords(caption, keywords))
}

/// Like `populate_image_message_content`, but if `should_show_media` is false,
/// this hides the image instead, without fetching it.
fn populate_or_hide_image_message_content(
    cx: &mut Cx,
    text_or_image_ref: &TextOrImageRef,
    image_info: &ImageInfo,
    original_source: MediaSource,
    name: &str,
    media_cache: &mut MediaCache,
    should_show_media: bool,
) -> bool {
    if !should_show_media {
        let aspect_ratio = image_aspect_ratio(image_info);
        if image_info.mimetype.as_deref().is_none_or(utils::is_supported_image_mimetype) {
            text_or_image_ref.show_hidden_image(cx, aspect_ratio);
        } else {
            // We can't show this image anyway, so we already say so, but without its blurred preview.
            let reason = ImageViewerError::UnsupportedFormat.to_string();
            text_or_image_ref.show_failed_image(cx, aspect_ratio, &reason, name, None);
        }
        return true;
    }

    populate_image_message_content(
        cx,
        text_or_image_ref,
        image_info,
        original_source,
        name,
        media_cache,
    )
}

/// Returns how to download the image `attachment` shown in the given `TextOrImage`, unless it's hidden,
/// and whether its message should show buttons to download and share it.
///
/// A message only shows those buttons if it couldn't show its image,
/// but the user can still download and share a shown image from its action bar or the image viewer.
fn image_download_info(
    text_or_image_ref: &TextOrImageRef,
    attachment: DownloadableAttachment,
) -> (Option<DownloadableAttachment>, bool) {
    let status = text_or_image_ref.status();
    // A hidden image mustn't be fetched until the user chooses to show it.
    let can_download = !status.is_hidden();
    (can_download.then_some(attachment), status.is_failed())
}

/// Returns the aspect ratio (width divided by height) that the image with the given `info` is shown at,
/// or a common one if its `info` doesn't say.
fn image_aspect_ratio(info: &ImageInfo) -> f64 {
    info.width.zip(info.height)
        .map(|(width, height)| f64::from(width) / f64::from(height))
        .filter(|aspect_ratio| aspect_ratio.is_normal())
        .unwrap_or(16.0 / 9.0)
}

/// Returns whether an image with the given RGBA pixels has hardly any color.
fn is_gray(pixels: &[u8]) -> bool {
    // The blurred previews of most screenshots and documents are below this (on a scale of 0 to 255),
    // and those of most photos are above it.
    const MIN_COLORFULNESS: usize = 15;
    let (pixels, _) = pixels.as_chunks::<4>();
    let colorfulness: usize = pixels.iter()
        .map(|&[r, g, b, _]| (r.max(g).max(b) - r.min(g).min(b)) as usize)
        .sum();
    colorfulness < MIN_COLORFULNESS * pixels.len()
}

/// Returns the blurred preview of the image with the given `info`, if it has one.
///
/// A gray preview only counts if `can_be_gray` is true.
fn decode_blurhash(cx: &mut Cx, info: &ImageInfo, can_be_gray: bool) -> Option<Texture> {
    let blurhash = info.blurhash.as_deref()?;
    let (width, height): (usize, usize) = (info.width?.try_into().ok()?, info.height?.try_into().ok()?);
    if width == 0 || height == 0 {
        return None;
    }
    let data = blurhash::decode(blurhash, BLURHASH_IMAGE_SIZE, BLURHASH_IMAGE_SIZE, 1.0)
        .inspect_err(|e| error!("Failed to decode blurhash {blurhash:?}: {e:?}"))
        .ok()?;
    if !can_be_gray && is_gray(&data) {
        return None;
    }
    let texture = ImageBuffer::new(&data, BLURHASH_IMAGE_SIZE as usize, BLURHASH_IMAGE_SIZE as usize).ok()?.into_new_texture(cx);
    // This makes it take up exactly as much space as the image itself.
    texture.set_natural_size(cx, Some((width, height)));
    Some(texture)
}

/// Draws an image into the given `text_or_image_ref`, or says why it can't be shown.
///
/// Returns whether it was fully drawn (meaning its content was fully loaded/available).
fn populate_image_message_content(
    cx: &mut Cx,
    text_or_image_ref: &TextOrImageRef,
    image_info: &ImageInfo,
    original_source: MediaSource,
    name: &str,
    media_cache: &mut MediaCache,
) -> bool {
    let aspect_ratio = image_aspect_ratio(image_info);
    let show_failed_image = |cx: &mut Cx, reason: ImageViewerError| {
        // Once it's darkened, a gray preview would just look like a gray box.
        let preview = decode_blurhash(cx, image_info, false);
        text_or_image_ref.show_failed_image(cx, aspect_ratio, &reason.to_string(), name, preview);
    };

    let mimetype = image_info.mimetype.as_deref();
    if mimetype.is_some_and(|mime| !utils::is_supported_image_mimetype(mime)) {
        show_failed_image(cx, ImageViewerError::UnsupportedFormat);
        return true; // consider this as fully drawn
    }

    // A still thumbnail only shows an animated image's first frame, which is often blank.
    // Encrypted media can't be thumbnailed, so asking for one downloads the whole original.
    let mut should_animate = image_info.is_animated.unwrap_or_else(||
        mimetype.is_some_and(|mime| matches!(mime, "image/gif" | "image/webp" | "image/apng"))
    );
    let is_encrypted = matches!(original_source, MediaSource::Encrypted(_));
    // Use the provided thumbnail URI if it exists; otherwise use the original URI.
    let get_still_thumbnail_source = || image_info.thumbnail_source.clone().unwrap_or_else(|| original_source.clone());
    let (mut media_source, requested_format) = if should_animate {
        (original_source.clone(), ANIMATED_MEDIA_THUMBNAIL_FORMAT.into())
    } else {
        (get_still_thumbnail_source(), MEDIA_THUMBNAIL_FORMAT.into())
    };
    let mut media_entry = media_cache.try_get_media_or_fetch(&media_source, requested_format);
    // If the original image can't be found, try its thumbnail, which may have been uploaded separately.
    if should_animate && matches!(
        media_entry,
        (MediaCacheEntry::Failed(StatusCode::NOT_FOUND), MediaFormat::Thumbnail(_))
    ) {
        should_animate = false;
        media_source = get_still_thumbnail_source();
        media_entry = media_cache.try_get_media_or_fetch(&media_source, MEDIA_THUMBNAIL_FORMAT.into());
    }
    // The server can't thumbnail this image (the spec's errors for that), so show the original instead.
    if matches!(
        media_entry,
        (MediaCacheEntry::Failed(StatusCode::BAD_REQUEST | StatusCode::PAYLOAD_TOO_LARGE | StatusCode::BAD_GATEWAY), MediaFormat::Thumbnail(_))
    ) {
        media_entry = media_cache.try_get_media_or_fetch(&media_source, MediaFormat::File);
    }

    // The image keeps the original source rather than the thumbnail's,
    // so that clicking on it opens (or downloads) the original image.
    // A placeholder texture stays visible until the new image is decoded.
    // Returns false if the image is broken.
    let show_loaded_image = |cx: &mut Cx, media_format: MediaFormat, data: Arc<[u8]>, placeholder: Option<Texture>| -> bool {
        let cache_key = get_image_cache_key(media_source_mxc(&media_source), &media_format);
        let show_image_result = text_or_image_ref.show_image(cx, Some(original_source.clone()), aspect_ratio, |cx, img| {
            if placeholder.is_some() {
                img.set_texture(cx, placeholder);
            }
            utils::load_image_with_cache_key(&img, cx, &cache_key, data)
                .map(|()| img.size_in_pixels(cx).unwrap_or_default())
        });
        if let Err(e) = show_image_result {
            error!("Failed to display image {name:?}: {e:?}");
            show_failed_image(cx, ImageViewerError::from(&e));
            return false;
        }
        true
    };

    match media_entry {
        // The server sent a non-animated thumbnail, so we show that while fetching
        // the original image that *can* be animated.
        (MediaCacheEntry::Loaded(data), MediaFormat::Thumbnail(settings))
            if should_animate && !is_encrypted && !is_animated_image(&data) =>
        {
            match media_cache.try_get_media_or_fetch(&media_source, MediaFormat::File) {
                (MediaCacheEntry::Loaded(full_data), MediaFormat::File) => {
                    // Keep showing the thumbnail until the original is full decoded.
                    let still = text_or_image_ref.is_showing_image_from(&original_source)
                        .then(|| text_or_image_ref.get_texture(cx))
                        .flatten();
                    if !show_loaded_image(cx, MediaFormat::File, full_data, still) {
                        show_loaded_image(cx, MediaFormat::Thumbnail(settings), data, None);
                    }
                    true
                }
                (MediaCacheEntry::Failed(_), _) => {
                    show_loaded_image(cx, MediaFormat::Thumbnail(settings), data, None);
                    true
                }
                _ => {
                    show_loaded_image(cx, MediaFormat::Thumbnail(settings), data, None);
                    false
                }
            }
        }
        (MediaCacheEntry::Loaded(data), media_format) => {
            show_loaded_image(cx, media_format, data, None);
            // We're done drawing the image, so mark it as fully drawn.
            true
        }
        (MediaCacheEntry::Requested, _media_format) => {
            // If the image is being fetched, we try to show its blurhash.
            // Only decode the image once, not on every draw while we're wait.
            if !text_or_image_ref.is_showing_image_from(&original_source) {
                if let Some(blurred_image) = decode_blurhash(cx, image_info, true) {
                    let _ = text_or_image_ref.show_image(cx, Some(original_source.clone()), aspect_ratio, |cx, img| {
                        img.set_texture(cx, Some(blurred_image));
                        Ok::<_, ()>(img.size_in_pixels(cx).unwrap_or_default())
                    });
                } else {
                    // Without a blurhash, a placeholder with a spinner takes up the image's space,
                    // so that nothing moves once the image arrives.
                    text_or_image_ref.show_loading_image(cx, aspect_ratio);
                }
            }
            false
        }
        (MediaCacheEntry::Failed(status_code), _media_format) => {
            show_failed_image(cx, match status_code {
                StatusCode::NOT_FOUND => ImageViewerError::NotFound,
                _ => ImageViewerError::Unknown,
            });
            // For now, we consider this as being "complete". In the future, we could support
            // retrying to fetch thumbnail of the image on a user click/tap.
            true
        }
    }
}


/// Draws a file message's content into the given `message_content_widget`.
///
/// Returns whether the file message content was fully drawn.
fn populate_file_message_content(
    cx: &mut Cx,
    message_content_widget: &HtmlOrPlaintextRef,
    file_content: &FileMessageEventContent,
    keywords: Option<&KeywordRules>,
    should_show_media: bool,
) -> bool {
    let filename = htmlize::escape_text(file_content.filename());
    let size = file_content
        .info
        .as_ref()
        .and_then(|info| info.size)
        .map(|bytes| format!("  ({})", utils::format_decimal_file_size(bytes.into())))
        .unwrap_or_default();
    let caption = get_file_caption_html(file_content.formatted_caption(), file_content.caption(), keywords);

    message_content_widget.show_message_html(
        cx,
        &format!("<b>File: </b>{caption}{filename}{size}"),
        should_show_media,
    );
    true
}

/// Draws an audio message's content into the given `message_content_widget`.
///
/// Returns whether the audio message content was fully drawn.
fn populate_audio_message_content(
    cx: &mut Cx,
    message_content_widget: &HtmlOrPlaintextRef,
    audio: &AudioMessageEventContent,
    keywords: Option<&KeywordRules>,
    should_show_media: bool,
) -> bool {
    let filename = htmlize::escape_text(audio.filename());
    let (duration, mime, size) = audio
        .info
        .as_ref()
        .map(|info| (
            info.duration
                .map(|d| format!(",  {:.2} sec", d.as_secs_f64()))
                .unwrap_or_default(),
            info.mimetype
                .as_ref()
                .map(|m| format!(",  {}", htmlize::escape_text(m)))
                .unwrap_or_default(),
            info.size
                .map(|bytes| format!("  ({})", utils::format_decimal_file_size(bytes.into())))
                .unwrap_or_default(),
        ))
        .unwrap_or_default();
    let caption = get_file_caption_html(audio.formatted_caption(), audio.caption(), keywords);

    // TODO: add an audio to play the audio file

    message_content_widget.show_message_html(
        cx,
        &format!("<b>Audio: </b>{caption}File: <i>{filename}</i>{size}{mime}{duration}<br> → <i>Audio playback not yet supported.</i>"),
        should_show_media,
    );
    true
}


/// Draws a video message's content into the given `message_content_widget`.
///
/// Returns whether the video message content was fully drawn.
fn populate_video_message_content(
    cx: &mut Cx,
    message_content_widget: &HtmlOrPlaintextRef,
    video: &VideoMessageEventContent,
    keywords: Option<&KeywordRules>,
    should_show_media: bool,
) -> bool {
    let filename = htmlize::escape_text(video.filename());
    let (duration, mime, size, dimensions) = video
        .info
        .as_ref()
        .map(|info| (
            info.duration
                .map(|d| format!(",  {:.2} sec", d.as_secs_f64()))
                .unwrap_or_default(),
            info.mimetype
                .as_ref()
                .map(|m| format!(",  {}", htmlize::escape_text(m)))
                .unwrap_or_default(),
            info.size
                .map(|bytes| format!("  ({})", utils::format_decimal_file_size(bytes.into())))
                .unwrap_or_default(),
            info.width.and_then(|width|
                info.height.map(|height| format!(",  {width}x{height}"))
            ).unwrap_or_default(),
        ))
        .unwrap_or_default();
    let caption = get_file_caption_html(video.formatted_caption(), video.caption(), keywords);

    // TODO: populate a video widget here, once makepad supports that

    message_content_widget.show_message_html(
        cx,
        &format!("<b>Video: </b>{caption}File: <i>{filename}</i>{size}{mime}{duration}{dimensions}<br> → <i>Video playback not yet supported.</i>"),
        should_show_media,
    );
    true
}



/// Draws the given location message's content into the `message_content_widget`.
///
/// Returns whether the location message content was fully drawn.
fn populate_location_message_content(
    cx: &mut Cx,
    message_content_widget: &HtmlOrPlaintextRef,
    location: &LocationMessageEventContent,
) -> bool {
    if let Some((lat, long)) = location.geo_uri.strip_prefix(utils::GEO_URI_SCHEME).and_then(|s| s.split_once(',')) {
        let short_lat = lat.find('.').and_then(|dot| lat.get(..dot + 7)).unwrap_or(lat);
        let short_long = long.find('.').and_then(|dot| long.get(..dot + 7)).unwrap_or(long);
        let safe_lat = htmlize::escape_attribute(lat);
        let safe_long = htmlize::escape_attribute(long);
        let safe_geo_uri = htmlize::escape_attribute(&location.geo_uri);
        let safe_short_lat = htmlize::escape_text(short_lat);
        let safe_short_long = htmlize::escape_text(short_long);
        let html_body = format!(
            "Location: <a href=\"{}\">{safe_short_lat},{safe_short_long}</a><br>\
            <ul>\
            <li><a href=\"https://www.openstreetmap.org/?mlat={safe_lat}&amp;mlon={safe_long}#map=15/{safe_lat}/{safe_long}\">Open in OpenStreetMap</a></li>\
            <li><a href=\"https://www.google.com/maps/search/?api=1&amp;query={safe_lat},{safe_long}\">Open in Google Maps</a></li>\
            <li><a href=\"https://maps.apple.com/?ll={safe_lat},{safe_long}&amp;q={safe_lat},{safe_long}\">Open in Apple Maps</a></li>\
            </ul>",
            safe_geo_uri,
        );
        message_content_widget.show_html(cx, html_body);
    } else {
        message_content_widget.show_html(
            cx,
            format!("<i>[Location invalid]</i> {}", utils::escape_text_and_line_breaks(&location.body))
        );
    }

    // Currently we do not fetch location thumbnail previews, so we consider this as fully drawn.
    // In the future, when we do support this, we'll return false until the thumbnail is fetched,
    // at which point we can return true.
    true
}


/// Draws the given redacted message's content into the `message_content_widget`.
///
/// Returns whether the redacted message content was fully drawn.
fn populate_redacted_message_content(
    cx: &mut Cx,
    message_content_widget: &HtmlOrPlaintextRef,
    event_tl_item: &EventTimelineItem,
    room_id: &OwnedRoomId,
) -> bool {
    let fully_drawn: bool;
    let html = if unsent_deletion_state(event_tl_item).is_some() {
        fully_drawn = true;
        String::from("⛔ <i>Deleting this message...</i>")
    } else if let Some(redactor) = event_tl_item.redacted_by() {
        let reason = event_tl_item.redaction_reason();
        if redactor == event_tl_item.sender() {
            fully_drawn = true;
            match reason {
                Some(r) => format!("⛔ <i>Deleted their own message. Reason: \"{}\".</i>", utils::escape_text_and_line_breaks(r)),
                None => String::from("⛔ <i>Deleted their own message.</i>"),
            }
        } else {
            // Try to get the displayable name of the user who redacted this message.
            let redactor_name = user_profile_cache::get_user_display_name_for_room(
                cx,
                redactor.to_owned(),
                Some(room_id),
                true,
            );
            fully_drawn = redactor_name.was_found();
            let redactor_name_esc = htmlize::escape_text(redactor_name.as_deref().unwrap_or(redactor.as_str()));
            match reason {
                Some(r) => format!("⛔ <i>{} deleted this message. Reason: \"{}\".</i>",
                    redactor_name_esc,
                    utils::escape_text_and_line_breaks(r),
                ),
                None => format!("⛔ <i>{} deleted this message.</i>", redactor_name_esc),
            }
        }
    } else {
        fully_drawn = true;
        String::from("⛔ <i>Message deleted.</i>")
    };
    message_content_widget.show_html(cx, html);
    fully_drawn
}


/// Draws a ReplyPreview above a message if it was in-reply to another message.
///
/// ## Arguments
/// * `replied_to_message`: the destination `RepliedToMessage` view that will be populated.
/// * `timeline_kind`: the [`TimelineKind`] of the timeline that is being drawn.
/// * `in_reply_to`: if `Some`, the details that will be used to populate the `replied_to_message`.
///   If `None`, this function will mark it as non-visible and consider it fully drawn.
/// * `message_event_id`: the [`EventId`] of the message that is the reply itself (the response).
///   This is needed to fetch the details of the replied-to message (if not yet available).
/// * `media_rules`: the rules for showing images in this room.
///
/// Returns whether the in-reply-to information was available and fully drawn,
/// i.e., whether it can be considered cached and not needing to be redrawn later.
fn draw_replied_to_message(
    cx: &mut Cx2d,
    replied_to_message: &LazyViewRef,
    timeline_kind: &TimelineKind,
    in_reply_to: Option<&InReplyToDetails>,
    message_event_id: Option<&EventId>,
    media_rules: RoomMediaRules,
) -> bool {
    let fully_drawn: bool;
    // We show the reply preview before populating it, since it only gets built once it's shown.
    replied_to_message.set_visible(cx, in_reply_to.is_some());
    let replied_to_message_view = replied_to_message.content();

    if let Some(in_reply_to_details) = in_reply_to {
        match &in_reply_to_details.event {
            TimelineDetails::Ready(replied_to_event) => {
                let (in_reply_to_sender_name, is_avatar_fully_drawn) =
                    replied_to_message_view
                        .avatar(cx, ids!(preview_content.reply_preview_avatar))
                        .set_avatar_and_get_name(
                            cx,
                            timeline_kind,
                            &replied_to_event.sender,
                            Some(&replied_to_event.sender_profile),
                            Some(in_reply_to_details.event_id.as_ref()),
                            true,
                        );

                fully_drawn = is_avatar_fully_drawn;

                replied_to_message_view
                    .username_label(cx, ids!(preview_content.reply_preview_username))
                    .set_user(cx, &replied_to_event.sender, &in_reply_to_sender_name.name, in_reply_to_sender_name.is_ambiguous);
                let msg_body = replied_to_message_view.html_or_plaintext(cx, ids!(reply_preview_body));
                let should_show_media = media_rules.should_show_media_from(cx, &replied_to_event.sender);
                populate_preview_of_timeline_item(
                    cx,
                    &msg_body,
                    &replied_to_event.content,
                    &replied_to_event.sender,
                    &in_reply_to_sender_name.name,
                    should_show_media,
                );
            }
            TimelineDetails::Error(_e) => {
                fully_drawn = true;
                replied_to_message_view
                    .username_label(cx, ids!(preview_content.reply_preview_username))
                    .set_text(cx, "[Error fetching username]");
                replied_to_message_view
                    .avatar(cx, ids!(preview_content.reply_preview_avatar))
                    .show_text(cx, None, None, "?");
                replied_to_message_view
                    .html_or_plaintext(cx, ids!(preview_content.reply_preview_body))
                    .show_plaintext(cx, "[Error fetching replied-to event]");
            }
            td @ TimelineDetails::Pending | td @ TimelineDetails::Unavailable => {
                // We don't have the replied-to message yet, so we can't fully draw the preview.
                fully_drawn = false;
                replied_to_message_view
                    .username_label(cx, ids!(preview_content.reply_preview_username))
                    .set_text(cx, "[Loading username...]");
                replied_to_message_view
                    .avatar(cx, ids!(preview_content.reply_preview_avatar))
                    .show_text(cx, None, None, "?");
                replied_to_message_view
                    .html_or_plaintext(cx, ids!(preview_content.reply_preview_body))
                    .show_plaintext(cx, "[Loading replied-to message...]");

                // Confusingly, we need to fetch the details of the `message` (the event that is the reply),
                // not the details of the original event that this `message` is replying to.
                if matches!(td, TimelineDetails::Unavailable) {
                    if let Some(event_id) = message_event_id {
                        submit_async_request(MatrixRequest::FetchDetailsForEvent {
                            timeline_kind: timeline_kind.clone(),
                            event_id: event_id.to_owned(),
                        });
                    }
                }
            }
        }
    } else {
        // This message was not in reply to another message, so we don't need to show a reply.
        fully_drawn = true;
    }

    // After we changed a reply preview's content, we need to clear its cached view and measured height.
    replied_to_message_view.view(cx, ids!(preview_content)).redraw_texture_cache();
    replied_to_message_view.as_collapsible_preview().reset_measured_height();
    fully_drawn
}

/// Draws a one-line thread summary at the bottom of a message if it is the root of a thread.
///
/// Returns whether the thread summary information was available and fully drawn,
/// i.e., whether it can be considered cached and not needing to be redrawn later.
fn populate_thread_root_summary(
    cx: &mut Cx2d,
    item: &WidgetRef,
    timeline_item_index: usize,
    timeline_kind: &TimelineKind,
    msg_like_content: &MsgLikeContent,
    event_tl_item: &EventTimelineItem,
    fetched_thread_summaries: &HashMap<OwnedEventId, FetchedThreadSummary>,
    pending_thread_summary_fetches: &mut HashSet<OwnedEventId>,
    media_rules: RoomMediaRules,
) -> bool {
    let thread_summary_view = item.lazy_view(cx, ids!(thread_root_summary));
    thread_summary_view.set_visible(cx, false); // hide by default
    let fully_drawn: bool;

    if matches!(timeline_kind, TimelineKind::Thread { .. }) {
        // If we're already drawing a message in a thread-focused timeline,
        // it doesn't make sense to show a redundant thread summary.
        fully_drawn = true;
        return fully_drawn;
    }

    let Some(thread_summary) = msg_like_content.thread_summary.as_ref() else {
        // consider this as fully drawn since there's no thread summary to show.
        fully_drawn = true;
        return fully_drawn;
    };

    let sdk_num_replies = thread_summary.num_replies;
    // The SDK only counts the replies it has seen itself, and the count the server sent with the root can be stale.
    let bundled_num_replies = event_tl_item.original_json()
        .and_then(extract_bundled_thread)
        .map_or(0, |bundled| u32::try_from(bundled.count).unwrap_or(u32::MAX));
    // Only synced data decides whether to show this, since a fetch must not change the item's height.
    if sdk_num_replies == 0 && bundled_num_replies == 0 {
        fully_drawn = true;
        return fully_drawn;
    }

    // Here, we actually need to show the thread summary.
    thread_summary_view.set_visible(cx, true);
    let thread_root_event_id = event_tl_item.event_id().map(|id| id.to_owned());
    // A fetched summary goes stale once the SDK switches between showing the server's count and its own.
    let fetched_summary = thread_root_event_id
        .as_ref()
        .and_then(|root_id| fetched_thread_summaries.get(root_id))
        .filter(|fetched| (fetched.sdk_num_replies_at_fetch == bundled_num_replies) == (sdk_num_replies == bundled_num_replies));
    // Replies the SDK added or removed since the fetch change the fetched count by as much.
    let replies_count = match fetched_summary {
        // A fetched 0 means the root had no thread summary, which only proves it has no replies
        // if the server bundles them at all, as the synced root shows.
        Some(FetchedThreadSummary { num_replies: Some(fetched_num_replies), sdk_num_replies_at_fetch, .. })
            if *fetched_num_replies > 0 || bundled_num_replies > 0 =>
            (fetched_num_replies + sdk_num_replies).saturating_sub(*sdk_num_replies_at_fetch),
        _ => sdk_num_replies.max(bundled_num_replies),
    };

    // Fetch the real count and latest reply if we can't tell them locally.
    if fetched_summary.is_none()
        && (thread_summary.latest_event.is_unavailable() || sdk_num_replies != bundled_num_replies)
        && let Some(thread_root_event_id) = thread_root_event_id
        && pending_thread_summary_fetches.insert(thread_root_event_id.clone())
    {
        submit_async_request(MatrixRequest::FetchThreadSummaryDetails {
            timeline_kind: timeline_kind.clone(),
            thread_root_event_id,
            timeline_item_index,
        });
    }

    // The SDK's latest reply is more current than the fetched one once its count has changed.
    let sdk_latest_is_newer = fetched_summary.is_none_or(|fetched| fetched.sdk_num_replies_at_fetch != sdk_num_replies);
    let fetched_preview = fetched_summary.and_then(|fetched| fetched.latest_reply_preview_text.as_deref());
    // We don't know who sent a fetched reply, so we treat it as someone else's.
    let mut should_show_media = media_rules.should_show_others_media(cx);
    let latest_preview: Cow<str> = match (&thread_summary.latest_event, fetched_preview) {
        (TimelineDetails::Ready(embedded_event), _) if sdk_latest_is_newer || fetched_preview.is_none() => {
            should_show_media = media_rules.should_show_media_from(cx, &embedded_event.sender);
            let cached_name = match &embedded_event.sender_profile {
                TimelineDetails::Ready(profile) => CachedName::FoundInRoom(profile.display_name.clone()),
                _ => user_profile_cache::get_user_display_name_for_room(cx, embedded_event.sender.clone(), Some(timeline_kind.room_id()), true),
            };
            fully_drawn = cached_name.was_found();
            let sender_name = cached_name.as_deref().unwrap_or(embedded_event.sender.as_str());
            let preview = text_preview_of_thread_reply(&embedded_event.sender, sender_name, Some(&embedded_event.content));
            utils::replace_linebreaks_separators(&preview, true).into_owned().into()
        }
        (_, Some(preview)) => {
            fully_drawn = true;
            preview.into()
        }
        _ if replies_count == 0 => {
            fully_drawn = true;
            "".into()
        }
        (TimelineDetails::Error(_), None) => {
            fully_drawn = true; // consider this fully drawn since there's no point retrying.
            "<i>Unable to load latest reply</i>".into()
        }
        _ => {
            fully_drawn = true;
            let preview = match fetched_summary {
                Some(_) => "<i>Unable to load latest reply</i>",
                None => "<i>Loading latest reply...</i>",
            };
            preview.into()
        }
    };
    let latest_preview = if should_show_media { latest_preview } else { hide_inline_images(&latest_preview).into() };

    let replies_count_text = match replies_count {
        1 => Cow::Borrowed("1 reply"),
        n => Cow::Owned(format!("{n} replies"))
    };
    item.label(cx, ids!(thread_summary_count))
        .set_text(cx, &replies_count_text);
    item.html(cx, ids!(thread_summary_latest))
        .set_text(cx, &latest_preview);
    fully_drawn
}

/// Generates a rich HTML text preview of the given `timeline_item_content`
/// and populates the given `widget_out` with that content.
///
/// Any inline images in it are hidden unless `should_show_media` is true.
pub fn populate_preview_of_timeline_item(
    cx: &mut Cx,
    widget_out: &HtmlOrPlaintextRef,
    timeline_item_content: &TimelineItemContent,
    sender_user_id: &UserId,
    sender_username: &str,
    should_show_media: bool,
) {
    if let Some(m) = timeline_item_content.as_message() {
        match m.msgtype() {
            MessageType::Text(TextMessageEventContent { body, formatted, .. })
            | MessageType::Notice(NoticeMessageEventContent { body, formatted, .. }) => {
                let _ = populate_text_message_content(cx, widget_out, None, body, formatted.as_ref(), None, None, None, None, None, should_show_media);
                return;
            }
            _ => { } // fall through to the general case for all timeline items below.
        }
    }
    let html = text_preview_of_timeline_item(
        timeline_item_content,
        sender_user_id,
        sender_username,
    ).format_with(sender_username, true);
    widget_out.show_message_html(cx, &html, should_show_media);
}


/// Actions related to invites within a room.
///
/// These are NOT widget actions, just regular actions.
#[derive(Debug)]
pub enum InviteAction {
    /// Show a confirmation modal for sending an invite.
    ///
    /// The content is wrapped in a `RefCell` to ensure that only one entity handles it
    /// and that that one entity can take ownership of the content object,
    /// which avoids having to clone it.
    ShowInviteConfirmationModal(RefCell<Option<ConfirmationModalContent>>),
}

/// The result of inviting a user to a room.
///
#[derive(Debug)]
pub enum InviteResultAction {
    /// The invite was sent successfully.
    ///
    /// This action is posted in response to the [`MatrixRequest::InviteUser`] request.
    Sent {
        room_id: OwnedRoomId,
        user_id: OwnedUserId,
    },
    /// The invite failed to be sent.
    ///
    /// This action is posted in response to the [`MatrixRequest::InviteUser`] request.
    Failed {
        room_id: OwnedRoomId,
        user_id: OwnedUserId,
        error: matrix_sdk::Error,
    },
}


/// A clicked link to a room, or space, or an event within a room.
#[derive(Clone, Debug, PartialEq)]
pub struct RoomLink {
    pub room_or_alias_id: OwnedRoomOrAliasId,
    pub event_id: Option<OwnedEventId>,
    /// The full link, which the AddRoom screen can show and search for.
    pub url: String,
}

/// The screen that should show the room, space, or event that a [`RoomLink`] points to.
#[derive(Debug)]
pub enum RoomLinkDestination {
    /// A joined room's timeline, which also contains the linked event, if there is one.
    Timeline {
        room_name_id: RoomNameId,
        timeline_kind: TimelineKind,
    },
    /// A joined space's lobby.
    Space(RoomNameId),
    /// The invite to a room or space.
    Invite(RoomNameId),
    /// A room or space that the user hasn't joined, so show it in the AddRoom screen.
    NotJoined,
}

/// The result of a [`MatrixRequest::ResolveRoomLink`] request.
///
/// This is NOT a widget action.
#[derive(Debug)]
pub struct RoomLinkResolved {
    pub link: RoomLink,
    /// The resolved link's destination, or an error message if it couldn't be resolved.
    pub result: Result<RoomLinkDestination, String>,
}

/// A request to show the room, space, or event that a clicked link leads to.
///
/// This is NOT a widget action, and is handled by `MainDesktopUI` or the mobile `HomeScreen`.
#[derive(Clone, Debug)]
pub enum NavigateToLinkAction {
    /// Show the given room, space, thread, or invite screen.
    Screen(SelectedRoom),
    /// Show the given timeline, and then jump to the given event in it.
    Event {
        room_name_id: RoomNameId,
        timeline_kind: TimelineKind,
        event_id: OwnedEventId,
        /// How to describe this event to the user while searching for it.
        description: String,
    },
    /// Show the timeline of the thread that mentions the user, and then jump to the mention in it.
    Mention {
        room_name_id: RoomNameId,
        mention: UnreadMention,
    },
}


/// Actions related to a specific message within a room timeline.
#[derive(Clone, Default, Debug)]
pub enum MessageAction {
    /// The user clicked the "react" button on a message
    /// and wants to send the given `reaction` to that message.
    React {
        details: MessageDetails,
        reaction: String,
    },
    /// The user wants to react to a message with any emoji,
    /// so we show the emoji picker at the given window-absolute `anchor_rect`.
    OpenReactionPicker {
        details: MessageDetails,
        anchor_rect: Rect,
    },
    /// The user clicked the "reply" button on a message.
    Reply(MessageDetails),
    /// The user clicked the "reply in thread" button on a message, indicating
    /// they want to open (or start) that message's thread and reply within it.
    ReplyInThread(MessageDetails),
    /// The user clicked the "edit" button on a message.
    Edit(MessageDetails),
    /// The user requested to edit their latest message in this room.
    EditLatest,
    /// The user voted in a poll, choosing the given answers (none to take back their vote).
    VoteInPoll {
        details: MessageDetails,
        answers: Vec<String>,
    },
    /// The user asked to end a poll, which we first confirm with them.
    EndPoll(MessageDetails),
    /// The user clicked the "pin" button on a message.
    Pin(MessageDetails),
    /// The user clicked the "unpin" button on a message.
    Unpin(MessageDetails),
    /// The user clicked the "copy text" button on a message.
    CopyText(MessageDetails),
    /// The user clicked the "copy HTML" button on a message.
    CopyHtml(MessageDetails),
    /// The user clicked the "copy link" button on a message.
    CopyLink(MessageDetails),
    /// The user clicked the "view source" button on a message.
    ViewSource(MessageDetails),
    /// The user clicked the "jump to related" button on a message,
    /// indicating that they want to auto-scroll back to the related message,
    /// e.g., a replied-to message.
    JumpToRelated(MessageDetails),
    /// The user clicked the "Show more" or "Show less" button on a tall reply preview.
    ToggleReplyPreviewExpanded(MessageDetails),
    /// The user clicked the thread summary on a thread-root message.
    OpenThread { thread_root_event_id: OwnedEventId, is_touch: bool },
    /// The user clicked the name of a message's sender, to mention that sender in the message they're writing.
    MentionSender {
        user_id: OwnedUserId,
        /// The sender's name as shown, which becomes the text of the mention.
        name: String,
    },
    /// The user requested to jump to a specific event in this room.
    JumpToEvent(OwnedEventId),
    /// The user clicked the "delete" button on a message.
    #[doc(alias("delete"))]
    Redact(MessageDetails),
    /// The user clicked the "retry sending" button on a message that failed to send.
    RetrySend(MessageDetails),
    /// The user clicked the "report" button on a message.
    Report(MessageDetails),
    /// The user clicked the "Download" button on a media/file message.
    DownloadAttachment(DownloadableAttachment, SaveTo),
    /// The user clicked the "Open" button on a media/file message that they already downloaded.
    OpenAttachment(DownloadableAttachment),
    /// The user clicked the "Share" button on a media/file message.
    ShareAttachment(DownloadableAttachment),
    /// User clicked the cancel × next to the in-progress spinner.
    CancelDownload(OwnedMxcUri),
    /// The user requested that we show a context menu with actions
    /// that can be performed on a given message.
    OpenMessageContextMenu {
        details: MessageDetails,
        /// The absolute position where we should show the context menu,
        /// in which the (0,0) origin coordinate is the top left corner of the app window.
        abs_pos: DVec2,
        own_reactions: Vec<String>,
    },
    #[default]
    None,
}

impl ActionDefaultRef for MessageAction {
    fn default_ref() -> &'static Self {
        static DEFAULT: MessageAction = MessageAction::None;
        &DEFAULT
    }
}

/// A widget representing a single message of any kind within a room timeline.
#[derive(Script, Widget, Animator)]
pub struct Message {
    #[source] source: ScriptObjectRef,
    #[deref] view: View,
    #[apply_default] animator: Animator,

    #[live] thread_summary_bg_color: Vec4f,
    #[live] thread_summary_bg_color_hover: Vec4f,
    /// The icon colors of the download and share buttons when enabled and disabled.
    #[live] transfer_icon_color: Vec4f,
    #[live] transfer_icon_color_disabled: Vec4f,
    /// The template of the action bar that floats over this message while the mouse hovers over it.
    #[live] action_bar: Option<LivePtr>,
    /// The template of the speech bubble around this message, if the timeline's layout has those.
    #[live] speech_bubble: Option<LivePtr>,
    /// A finger can swipe this message to the left to reply to it or edit it.
    #[live] swipe: MessageSwipe,

    #[rust] details: Option<MessageDetails>,
    #[rust] context_menu_trigger: ContextMenuTrigger,
    /// Set on file/image/audio/video messages so the download button knows
    /// what to save when the user clicks it. `None` for plain text messages,
    /// which hide the download button entirely.
    #[rust] download_info: Option<DownloadableAttachment>,
    /// Whether the buttons to download and share the `download_info` are shown.
    /// A shown image doesn't have them, but its action bar does.
    #[rust] is_download_section_shown: bool,
    /// Cached so `set_data` can reset_hover only on the buttons that just
    /// transitioned into visibility, not on every redraw.
    #[rust] download_state: DownloadDisplayState,
    #[rust] double_tap: MessageDoubleTap,
    /// A tap on the sender's name, which mentions that user (by the name shown) once its timer fires,
    /// unless another press comes first, which could make it the first tap of a double tap.
    #[rust] pending_mention: Option<(Timer, OwnedUserId, String)>,
    /// Whether we're on the right side of the timeline, see [`Self::set_on_right()`].
    #[rust] is_on_right: bool,
    /// What our speech bubble looks like, if we're in one.
    #[rust] bubble_style: Option<BubbleStyle>,
    /// Our speech bubble, which we only build from its template once we need it.
    #[rust] speech_bubble_ref: Option<SpeechBubbleRef>,
    /// Whether our action bar is shown, which it is while the mouse hovers over this message.
    #[rust] is_action_bar_shown: bool,
    /// The action bar, which we only build from its template once it's first shown.
    #[rust] action_bar_ref: Option<MessageActionBarRef>,

    // Belowhere: cached references to child widgets, for efficiency.
    #[rust] replied_to_message_view: Option<LazyViewRef>,
    #[rust] replied_to_message_content: Option<WidgetRef>,
    #[rust] reply_expand_button: Option<ButtonRef>,
    #[rust] reply_collapse_button: Option<ButtonRef>,
    #[rust] thread_root_summary_view: Option<LazyViewRef>,
    #[rust] send_status_indicator: Option<SendStatusIndicatorRef>,
    #[rust] download_section: Option<LazyViewRef>,
    #[rust] content: Option<ViewRef>,
    #[rust] footer: Option<MessageFooterRef>,
    #[rust] poll_view: Option<PollViewRef>,
    #[rust] sender_name_label: Option<UsernameLabelRef>,
}

impl ScriptHook for Message {
    fn on_before_reload(&mut self, vm: &mut ScriptVm) {
        // A reload only resets what the DSL mentions, e.g., some sides of a margin, so undo our mirroring first.
        vm.with_cx_mut(|cx| self.set_on_right(cx, false));
    }

    fn on_after_reload(&mut self, _vm: &mut ScriptVm) {
        // A script reload changes the Message's children; invalidate the ones we cached.
        self.replied_to_message_view = None;
        self.replied_to_message_content = None;
        self.reply_expand_button = None;
        self.reply_collapse_button = None;
        self.thread_root_summary_view = None;
        self.send_status_indicator = None;
        self.download_section = None;
        self.content = None;
        self.footer = None;
        self.poll_view = None;
        self.sender_name_label = None;
        // A reload never reaches what we built from a template, so we build it again.
        self.speech_bubble_ref = None;
        self.action_bar_ref = None;
        self.is_action_bar_shown = false;
        self.swipe.reset();
    }
}

impl Widget for Message {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        if self.animator_handle_event(cx, event).must_redraw() {
            self.redraw(cx);
        }

        let Some(d) = self.details.as_ref() else { return };
        let room_screen_widget_uid = d.room_screen_widget_uid;
        let thread_root_event_id = d.thread_root_event_id.clone();
        let abilities = d.abilities;

        // No press came after a tap on the sender's name in time, so it was a single tap.
        if let Some((_, user_id, name)) = self.pending_mention.take_if(|(timer, ..)| timer.is_event(event).is_some()) {
            cx.widget_action(room_screen_widget_uid, MessageAction::MentionSender { user_id, name });
        }

        // determine if any other ancestor widget has already claimed this pointer event.
        let claim_before = event.pointer_claimed_area();
        // Our action bar floats over us and the messages around us, so it handles events before
        // any message does (see `MessageActionBarLayer`), which keeps the parts of us beneath it
        // from handling them. Yet the pointer being over it still counts as being over us.
        let is_over_action_bar = self.is_action_bar_shown
            && self.action_bar_ref.as_ref().is_some_and(|action_bar| action_bar.owns_area(cx, claim_before));
        let claim_before = if is_over_action_bar { Area::Empty } else { claim_before };

        if let Some(abs_pos) = self.context_menu_trigger.handle_press(
            cx,
            event,
            self.view.area(),
            |cx, abs, is_long_press| self.is_within_excluded_child(cx, abs, is_long_press),
        ) {
            let details = d.clone();
            self.animator_play(cx, ids!(bg_hover.on));
            self.open_context_menu(cx, details, abs_pos);
        }

        // We first handle a click on the replied-to message preview, if present,
        // because we don't want any widgets within the replied-to message to be
        // clickable or otherwise interactive.
        let reply = self.replied_to_message_view(cx);
        // A reply preview that was never shown hasn't been built yet, so there's nothing to hit or cache.
        let reply_content_area = if reply.is_empty() {
            Area::Empty
        } else {
            self.replied_to_message_content
                .get_or_insert_with(|| reply.widget(cx, ids!(preview_content)))
                .area()
        };
        let reply_hit = event.hits(cx, reply_content_area);
        match reply_hit {
            Hit::FingerHoverIn(FingerHoverEvent { device, .. }) | Hit::FingerDown(FingerDownEvent { device, .. })
                if can_highlight(cx, &device) =>
            {
                self.animator_play(cx, ids!(bg_hover.on));
            }
            Hit::FingerUp(fe) => {
                if fe.is_over && fe.is_primary_hit() && fe.was_tap() {
                    // Tapping on a collapsed reply preview expands it.
                    // Tapping on an expanded reply preview jumps to the replied-to message.
                    let details = self.details.clone().unwrap(); // guaranteed to be Some()
                    let action = if reply.is_collapsed() {
                        MessageAction::ToggleReplyPreviewExpanded(details)
                    } else {
                        MessageAction::JumpToRelated(details)
                    };
                    cx.widget_action(room_screen_widget_uid, action);
                }
                // since we already captured this finger-up, the hit test on the message body itself
                // won't result in anything, so we have to un-set the hover here.
                if !self.context_menu_trigger.is_menu_open {
                    let still_hovered = is_highlighted_after_press(cx, &fe);
                    self.animator_toggle(cx, still_hovered, Animate::Yes, ids!(bg_hover.on), ids!(bg_hover.off));
                }
            }
            _ => { }
        }

        // Handle clicks on the thread summary shown beneath a thread-root message.
        if let Some(thread_root_event_id) = thread_root_event_id.as_ref() {
            let thread_root_summary = self.thread_root_summary_view(cx);
            let bg_color = self.thread_summary_bg_color;
            let bg_color_hover = self.thread_summary_bg_color_hover;
            let apply_hover = |cx: &mut Cx, is_hovered: bool| {
                set_view_bg_color(cx, &thread_root_summary, if is_hovered { bg_color_hover } else { bg_color });
            };
            let summary_hit = event.hits(cx, thread_root_summary.area());
            match summary_hit {
                Hit::FingerHoverIn(FingerHoverEvent { device, .. }) | Hit::FingerDown(FingerDownEvent { device, .. })
                    if can_highlight(cx, &device) =>
                {
                    self.animator_play(cx, ids!(bg_hover.on));
                    apply_hover(cx, true);
                }
                Hit::FingerHoverOut(_) => {
                    apply_hover(cx, false);
                }
                Hit::FingerMove(fe) if !fe.is_over => {
                    apply_hover(cx, false);
                }
                Hit::FingerLongPress(fe) if can_highlight(cx, &fe.device) => {
                    apply_hover(cx, true);
                }
                Hit::FingerUp(fe) => {
                    let still_hovered = is_highlighted_after_press(cx, &fe);
                    apply_hover(cx, still_hovered);
                    // Same as the reply preview: this press never reaches the body's
                    // hit test, so settle the message highlight here too.
                    if !self.context_menu_trigger.is_menu_open {
                        self.animator_toggle(cx, still_hovered, Animate::Yes, ids!(bg_hover.on), ids!(bg_hover.off));
                    }
                    if fe.is_over && fe.is_primary_hit() && fe.was_tap() {
                        cx.widget_action(
                            room_screen_widget_uid,
                            MessageAction::OpenThread {
                                thread_root_event_id: thread_root_event_id.clone(),
                                is_touch: fe.is_touch(),
                            },
                        );
                    }
                }
                _ => { }
            }
        }

        if self.is_download_section_shown {
            track_long_press(event, || self.download_section(cx).button(cx, ids!(download_button)));
        }

        // Next, we forward the event to the child view such that it has the chance
        // to handle it before the Message widget handles it.
        // This ensures that events like right-clicking/long-pressing a reaction button
        // or a link within a message will be treated as an action upon that child view
        // rather than an action upon the message itself.
        self.view.handle_event(cx, event, scope);

        // Finally, handle any hits on the rest of the message body itself.
        let message_view_area = self.view.area();
        // Our action bar can stick out past us, e.g., beneath a single-line message.
        let keep_hovered = self.context_menu_trigger.is_menu_open || is_over_action_bar;
        let body_hit = handle_hover_hit(self, cx, event, message_view_area, claim_before, keep_hovered);
        match body_hit {
            Hit::FingerDown(fe) => {
                // This press could make the last tap on the sender's name the first tap of a double tap.
                self.cancel_pending_mention(cx);
                // On touch, taking the key focus would hide the keyboard
                // even when the user is just scrolling the timeline.
                if !fe.device.is_touch() {
                    cx.set_key_focus(message_view_area);
                }
            }
            Hit::FingerUp(fe) => {
                let double_tap_wait = self.details.as_ref()
                    .and_then(|details| self.double_tap.handle_finger_up(cx, &fe, details));
                // A tap on the sender's name mentions them in the message that the user is writing,
                // but a double tap there counts as a double tap on this message, so we wait to see which it is.
                if let Some(wait) = double_tap_wait
                    && let Some((user_id, name)) = self.sender_name_label(cx).clickable_user_at(cx, fe.abs_start)
                {
                    self.pending_mention = Some((cx.start_timeout(wait), user_id, name));
                }
            }
            _ => { }
        }
        self.update_action_bar_visibility(cx, event, claim_before, is_over_action_bar);

        // A finger can swipe us to reply to us or edit us, unless the user turned that off. This comes after everything
        // else that handles presses on us, since it takes the press from whichever of them has it once it's a swipe.
        let swipe_action = match event {
            Event::TouchUpdate(_) if cx.global::<AppPreferencesGlobal>().0.swipe_gestures_on_messages => ReplyOrEdit::for_message(abilities),
            _ => None,
        };
        match self.swipe.handle_event(cx, event, claim_before, swipe_action) {
            SwipeUpdate::None => {}
            // An animation doesn't change anything about the press, so it leaves our highlight alone.
            SwipeUpdate::Animated => self.redraw(cx),
            SwipeUpdate::Ended => {
                if !self.context_menu_trigger.is_menu_open {
                    self.animator_play(cx, ids!(bg_hover.off));
                }
                self.redraw(cx);
            }
            update => {
                // We stay highlighted until we're back in place, even if the press was on something within us
                // that lets go of our highlight when the swipe takes the press from it, like our reply preview.
                self.animator_play(cx, ids!(bg_hover.on));
                match update {
                    // A long press can't open our context menu in the middle of a swipe.
                    SwipeUpdate::Started => self.context_menu_trigger.forget_press(),
                    SwipeUpdate::Released(Some(action)) => if let Some(details) = self.details.clone() {
                        cx.widget_action(room_screen_widget_uid, action.message_action(details));
                    }
                    _ => {}
                }
                self.redraw(cx);
            }
        }

        // All of our claim sites have run by now, so a press claimed since our
        // entry snapshot came from within us; remember it for the LongPress guard.
        self.context_menu_trigger.track_touches(event, claim_before);

        // TODO: use regular animator states for the thread root summary hover too.
        if let Event::ClearHover = event && thread_root_event_id.is_some() {
            let summary = self.thread_root_summary_view(cx);
            set_view_bg_color(cx, &summary, self.thread_summary_bg_color);
        }

        if let Event::Actions(actions) = event {
            for action in actions {
                self.context_menu_trigger.handle_menu_closed(action);
            }

            // Handle clicks on the reply preview's "show more" or "show less" buttons,
            // which only exist once the reply preview has been built.
            let reply = self.replied_to_message_view(cx);
            if !reply.is_empty() {
                let reply_expand_button = self.reply_expand_button
                    .get_or_insert_with(|| reply.button(cx, ids!(reply_expand_button)))
                    .clone();
                let reply_collapse_button = self.reply_collapse_button
                    .get_or_insert_with(|| reply.button(cx, ids!(reply_collapse_button)))
                    .clone();
                if reply_expand_button.clicked(actions) || reply_collapse_button.clicked(actions) {
                    cx.widget_action(
                        room_screen_widget_uid,
                        MessageAction::ToggleReplyPreviewExpanded(self.details.clone().unwrap()), // guaranteed to be Some()
                    );
                    reply_expand_button.reset_hover(cx);
                    reply_collapse_button.reset_hover(cx);
                }
            }

            // Handle clicks on the media-related buttons (download, open, share, cancel) beneath media messages.
            let section = self.is_download_section_shown.then(|| self.download_section(cx));
            if let Some((section, info)) = section.zip(self.download_info.as_ref()) {
                let download_button = section.button(cx, ids!(download_button));
                if let Some(save_to) = SaveTo::from_clicked(cx, &download_button, actions) {
                    cx.widget_action(
                        room_screen_widget_uid,
                        MessageAction::DownloadAttachment(info.clone(), save_to),
                    );
                }
                if section.button(cx, ids!(open_button)).clicked(actions) {
                    cx.widget_action(
                        room_screen_widget_uid,
                        MessageAction::OpenAttachment(info.clone()),
                    );
                }
                if section.button(cx, ids!(share_button)).clicked(actions) {
                    cx.widget_action(
                        room_screen_widget_uid,
                        MessageAction::ShareAttachment(info.clone()),
                    );
                }
                if section.button(cx, ids!(cancel_download_button)).clicked(actions)
                    || section.button(cx, ids!(cancel_share_button)).clicked(actions)
                {
                    cx.widget_action(
                        room_screen_widget_uid,
                        MessageAction::CancelDownload(media_source_mxc(&info.media_source).clone()),
                    );
                }
            }

            // Handle the user voting in a poll or ending it.
            if let Some(details) = self.details.as_ref()
                && details.abilities.contains(MessageAbilities::IsPoll)
            {
                let poll_view = self.poll_view
                    .get_or_insert_with(|| self.view.poll_view(cx, ids!(content.message)))
                    .clone();
                match poll_view.action(actions) {
                    PollViewAction::Vote(answers) => cx.widget_action(
                        room_screen_widget_uid,
                        MessageAction::VoteInPoll { details: details.clone(), answers },
                    ),
                    PollViewAction::End => cx.widget_action(
                        room_screen_widget_uid,
                        MessageAction::EndPoll(details.clone()),
                    ),
                    PollViewAction::None => {}
                }
            }

            // Clicking a failed message's status indicator opens its context menu to retry or cancel it.
            let indicator = self.send_status_indicator(cx);
            if let SendStatusIndicatorAction::Clicked { abs_pos } = actions.find_widget_action(indicator.widget_uid()).cast() {
                let details = self.details.as_ref().unwrap(); // guaranteed to be Some()
                if details.abilities.intersects(MessageAbilities::CanRetrySend | MessageAbilities::CanCancelSend) {
                    let details = details.clone();
                    self.animator_play(cx, ids!(bg_hover.on));
                    self.open_context_menu(cx, details, abs_pos);
                }
            }

            // Handle clicks on the buttons in our action bar.
            if let Some(action_bar) = self.action_bar_ref.clone()
                && let Some((button, modifiers, popup_anchor)) = action_bar.clicked(cx, actions)
            {
                self.handle_action_bar_click(cx, button, modifiers, popup_anchor);
            }
        }

        self.update_bubble(cx);
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        if self.animator.is_animating() {
            self.animator.next_frame = cx.new_next_frame();
        }
        let is_mention = self.details.as_ref().is_some_and(|d| d.should_be_highlighted);
        self.view.draw_bg.set_dyn_instance(cx, id!(mention), &[if is_mention { 1.0 } else { 0.0 }]);
        self.view.draw_bg.set_dyn_instance(cx, id!(in_bubble), &[if self.bubble_style.is_some() { 1.0 } else { 0.0 }]);
        let is_narrow = has_timestamps_above(cx);
        if self.is_on_right {
            let timeline_width = cx.turtle().inner_width();
            let min_width = if is_narrow { 0.0 } else { LEFT_GUTTER_MIN_WIDTH };
            self.set_left_gutter(cx, min_width.max(timeline_width * LEFT_GUTTER_FRACTION));
        }

        // A swipe moves us to the left of where we belong, without changing our width.
        let offset = self.swipe.offset();
        let mut walk = walk;
        walk.margin.left -= offset;
        walk.margin.right += offset;
        let step = match self.bubble_style {
            Some(style) => self.draw_in_bubble(cx, scope, walk, style),
            None => {
                if let Some(mut thread_summary) = self.thread_root_summary_view(cx).borrow_mut() {
                    thread_summary.walk.max_width = MaxTextWidth::current_bound(cx);
                }
                if is_narrow {
                    self.draw_narrow(cx, scope, walk)
                } else {
                    self.view.draw_walk(cx, scope, walk)
                }
            }
        };
        if step.is_done() {
            let rect = self.view.area().rect(cx);
            self.swipe.set_area(cx, Rect { pos: dvec2(rect.pos.x + offset, rect.pos.y), size: rect.size });
        }
        step
    }
}

impl Message {
    /// Draws our view with only a speech bubble in it, which draws everything that's usually in our view itself.
    fn draw_in_bubble(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk, style: BubbleStyle) -> DrawStep {
        let bubble = self.speech_bubble_ref.get_or_insert_with(|| {
            let bubble = widget_ref_from_live_ptr(cx, self.speech_bubble).as_speech_bubble();
            bubble.set_message(cx, &self.view);
            bubble
        }).clone();
        bubble.set_style(style);
        self.update_bubble(cx);

        let children = std::mem::take(&mut self.view.children);
        self.view.children.push((id!(speech_bubble), (*bubble).clone()));
        let step = self.view.draw_walk(cx, scope, walk);
        self.view.children = children;
        step
    }

    /// Draws our view for a narrow timeline, where the timestamp (and anything else beneath it) is above our content
    /// instead of beside it.
    fn draw_narrow(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        /// The bar of a reply preview is in line with our text, and the preview leaves just enough room for the bar's curved end.
        const REPLY_MARGIN: f64 = -4.0;
        const REPLY_PADDING: f64 = 18.0;
        /// The space between the sender's avatar, which is in line with our text too, and their name.
        const AVATAR_SPACING: f64 = 8.0;

        let is_on_right = self.is_on_right;
        let mirrored = |mut inset: Inset| {
            if is_on_right {
                utils::mirror_inset(&mut inset);
            }
            inset
        };
        let reply = self.replied_to_message_view(cx);
        let header = self.view.view(cx, ids!(header));
        let avatar_box = self.view.view(cx, ids!(header.avatar_box));
        let body = self.view.view(cx, ids!(body));
        let profile = self.view.view(cx, ids!(body.profile));
        let pinned_badge = self.view.view(cx, ids!(profile.pinned_badge));
        let edited_indicator = self.view.lazy_view(cx, ids!(profile.edited_indicator)).content().as_edited_indicator();
        let message_shield = self.view.message_shield(cx, ids!(profile.message_shield));

        // Our template is for how we're usually drawn, so we only change our layout until we've been drawn.
        let mut swap_layout = {
            let (mut reply_margin, mut reply_padding) = (REPLY_MARGIN, REPLY_PADDING);
            // The name has enough space after it already.
            let mut header_padding = mirrored(Inset { left: 8.0, ..Inset::default() });
            let mut avatar_margin = avatar_box.borrow().map(|view| view.walk.margin).unwrap_or_default();
            let sides = mirrored(Inset { right: AVATAR_SPACING, ..Inset::default() });
            (avatar_margin.left, avatar_margin.right) = (sides.left, sides.right);
            let mut body_flow = Flow::Down;
            let mut profile_walk = Walk { margin: Inset { bottom: 2.0, ..Inset::default() }, ..Walk::fill_fit() };
            let mut profile_layout = Layout {
                flow: Flow::Right { row_align: RowAlign::Center, wrap: true },
                spacing: 6.0,
                align: Align { x: if is_on_right { 1.0 } else { 0.0 }, y: 0.0 },
                ..Layout::default()
            };
            let mut indicator_walks = [Walk::fit(); 3];
            move |cx: &mut Cx2d| {
                reply.swap_indent(cx, &mut reply_margin, &mut reply_padding);
                if let Some(mut header) = header.borrow_mut() {
                    std::mem::swap(&mut header.layout.padding, &mut header_padding);
                }
                if let Some(mut avatar_box) = avatar_box.borrow_mut() {
                    std::mem::swap(&mut avatar_box.walk.margin, &mut avatar_margin);
                }
                if let Some(mut body) = body.borrow_mut() {
                    std::mem::swap(&mut body.layout.flow, &mut body_flow);
                    // The timestamp is usually last on the right side.
                    if is_on_right {
                        body.children.reverse();
                    }
                }
                if let Some(mut profile) = profile.borrow_mut() {
                    std::mem::swap(&mut profile.walk, &mut profile_walk);
                    std::mem::swap(&mut profile.layout, &mut profile_layout);
                }
                let [pinned_walk, edited_walk, shield_walk] = &mut indicator_walks;
                if let Some(mut badge) = pinned_badge.borrow_mut() {
                    std::mem::swap(&mut badge.walk, pinned_walk);
                }
                if let Some(mut edited) = edited_indicator.borrow_mut() {
                    std::mem::swap(&mut edited.walk, edited_walk);
                }
                if let Some(mut shield) = message_shield.borrow_mut() {
                    std::mem::swap(&mut shield.walk, shield_walk);
                }
            }
        };
        swap_layout(cx);
        let step = self.view.draw_walk(cx, scope, walk);
        swap_layout(cx);
        step
    }

    /// Makes our speech bubble show whether we're hovered over, if we're in one.
    fn update_bubble(&self, cx: &mut Cx) {
        if self.bubble_style.is_some()
            && let Some(bubble) = &self.speech_bubble_ref
        {
            // Our animator changes this value of our own background, which isn't visible then.
            let mut hover = [0.0];
            self.view.draw_bg.get_instance(cx, id!(hover), &mut hover);
            bubble.set_hover(cx, hover[0]);
        }
    }

    /// Whether we're on the right side of the timeline, in whichever layout.
    fn is_on_right_side(&self) -> bool {
        self.is_on_right || self.bubble_style.is_some_and(|style| style.is_own)
    }

    /// Returns the reply preview, or an empty ref if this message has never shown one.
    fn replied_to_message_view(&mut self, cx: &mut Cx) -> CollapsiblePreviewRef {
        if let Some(reply) = &self.replied_to_message_view {
            return reply.content().as_collapsible_preview();
        }
        let reply = self.view.lazy_view(cx, ids!(replied_to_message));
        self.replied_to_message_view = Some(reply.clone());
        reply.content().as_collapsible_preview()
    }

    /// Whether a click/tap at `abs` is within a child widget (within this message) that has its own hit behavior.
    ///
    /// This currently includes: reactions, download/share buttons, the read receipts row, the action bar.
    /// On long-presses specifically, it also excludes timestamps, edited indicators, and TSP sign indicators.
    fn is_within_excluded_child(&self, cx: &mut Cx, abs: DVec2, is_long_press: bool) -> bool {
        self.view.widget(cx, ids!(reaction_list)).as_reaction_list().contains_button(cx, abs)
            || self.view.widget(cx, ids!(avatar_row)).area().clipped_rect(cx).contains(abs)
            || self.view.widget(cx, ids!(content.download_section)).area().clipped_rect(cx).contains(abs)
            || self.view.widget(cx, ids!(content.message.image.failed_image.buttons)).area().clipped_rect(cx).contains(abs)
            || self.shown_action_bar_rect(cx).is_some_and(|rect| rect.contains(abs))
            || (is_long_press && (
                self.view.send_status_indicator(cx, ids!(send_status_indicator)).has_tooltip_at(cx, abs)
                || self.view.widget(cx, ids!(timestamp)).area().clipped_rect(cx).contains(abs)
                || self.view.widget(cx, ids!(edited_indicator)).area().clipped_rect(cx).contains(abs)
                || self.view.widget(cx, ids!(message_shield)).area().clipped_rect(cx).contains(abs)
                || self.view.widget(cx, ids!(tsp_sign_indicator)).area().clipped_rect(cx).contains(abs)
            ))
    }

    fn open_context_menu(&mut self, cx: &mut Cx, details: MessageDetails, abs_pos: DVec2) {
        let own_reactions = self.view.widget(cx, ids!(reaction_list)).as_reaction_list().get_own_reactions();
        self.context_menu_trigger.open_menu(cx, details, abs_pos, own_reactions);
    }

    /// Returns where our action bar is on the screen, if it's shown and was drawn.
    fn shown_action_bar_rect(&self, cx: &Cx) -> Option<Rect> {
        if !self.is_action_bar_shown {
            return None;
        }
        let rect = self.action_bar_ref.as_ref()?.area().clipped_rect(cx);
        (rect.size.x > 0.0 && rect.size.y > 0.0).then_some(rect)
    }

    /// Shows our action bar while the mouse hovers over us or over the action bar itself, and hides it otherwise.
    ///
    /// This follows the same rules as our hover highlight (see [`handle_hover_hit()`]).
    /// Only a mouse can hover, so touchscreens never show the action bar.
    fn update_action_bar_visibility(&mut self, cx: &mut Cx, event: &Event, claim_before: Area, is_over_action_bar: bool) {
        let is_shown = match event {
            Event::MouseMove(mm) => {
                if !is_over_action_bar && !self.view.area().clipped_rect(cx).contains(mm.abs) {
                    false
                } else if cx.fingers.first_mouse_button.is_some() {
                    // Dragging a press (e.g., to select text) doesn't change what's hovered.
                    return;
                } else {
                    // Something in front of us (e.g., the jump to bottom button) is hovered instead.
                    claim_before.is_empty()
                }
            }
            // Scrolling moves us away from the mouse, so we wait for the mouse to move again.
            // A trackpad also sends scroll events that don't scroll, e.g., whenever it's touched.
            Event::Scroll(se) if se.scroll.y != 0.0 => false,
            Event::MouseLeave(_) | Event::ClearHover => false,
            _ => return,
        };
        // A context menu that we opened (e.g., from the action bar's "more" button) keeps it shown.
        if !is_shown && self.context_menu_trigger.is_menu_open {
            return;
        }
        if self.set_action_bar_shown(cx, is_shown) {
            self.redraw(cx);
        }
    }

    /// Shows or hides our action bar, building it the first time that it's shown.
    ///
    /// Returns `false` if it was already shown (or hidden). This doesn't redraw it.
    fn set_action_bar_shown(&mut self, cx: &mut Cx, is_shown: bool) -> bool {
        if is_shown == self.is_action_bar_shown {
            return false;
        }
        self.is_action_bar_shown = is_shown;
        if is_shown {
            if self.action_bar_ref.is_none() {
                self.action_bar_ref = Some(widget_ref_from_live_ptr(cx, self.action_bar).as_message_action_bar());
            }
            self.update_action_bar_buttons(cx);
        } else if let Some(action_bar) = &self.action_bar_ref {
            // The mouse may still be over one of its buttons.
            action_bar.reset_hover(cx);
        }
        // It still gets events until it's no longer drawn, which it ignores while hidden.
        if let Some(action_bar) = &self.action_bar_ref {
            action_bar.set_visible(cx, is_shown);
        }
        true
    }

    /// Shows only the buttons in our action bar for the actions that can be taken on this message.
    fn update_action_bar_buttons(&self, cx: &mut Cx) {
        let (Some(action_bar), Some(details)) = (&self.action_bar_ref, &self.details) else { return };
        let attachment = self.download_info.is_some().then_some(&self.download_state);
        action_bar.show_buttons(cx, details.abilities, attachment);
    }

    /// Takes the action of the given `button` in our action bar, which was clicked with the given `modifiers`.
    ///
    /// A menu or emoji picker that the button opens goes at `popup_anchor`, just beneath the button.
    fn handle_action_bar_click(&mut self, cx: &mut Cx, button: ActionBarButton, modifiers: KeyModifiers, popup_anchor: Rect) {
        let Some(details) = self.details.clone() else { return };
        let room_screen_widget_uid = details.room_screen_widget_uid;
        let attachment = || self.download_info.clone();
        let action = match button {
            ActionBarButton::React => MessageAction::OpenReactionPicker { details, anchor_rect: popup_anchor },
            ActionBarButton::Reply => MessageAction::Reply(details),
            ActionBarButton::ReplyInThread => MessageAction::ReplyInThread(details),
            ActionBarButton::Edit => MessageAction::Edit(details),
            ActionBarButton::Download => {
                let Some(info) = attachment() else { return };
                MessageAction::DownloadAttachment(info, SaveTo::new(cx, modifiers.alt))
            }
            ActionBarButton::Open => {
                let Some(info) = attachment() else { return };
                MessageAction::OpenAttachment(info)
            }
            ActionBarButton::Share => {
                let Some(info) = attachment() else { return };
                MessageAction::ShareAttachment(info)
            }
            // Like a right-click, but the menu goes beneath the "more" button, lined up with its right edge.
            ActionBarButton::More => {
                self.animator_play(cx, ids!(bg_hover.on));
                let anchor_pos = dvec2(popup_anchor.pos.x + popup_anchor.size.x, popup_anchor.pos.y);
                self.open_context_menu(cx, details, anchor_pos);
                return;
            }
        };
        cx.widget_action(room_screen_widget_uid, action);
    }

    /// Draws our action bar if it's shown, over the part of us that's within the timeline's `viewport`,
    /// and returns it if so.
    ///
    /// The timeline's list must have already placed us where we'll be shown.
    /// The action bar moves aside for the buttons that float over the timeline at `floating_buttons`,
    /// and for our read receipts and send status, which are often at the end of our last line.
    /// If we're on the right side, it also moves aside for our avatar and timestamp, and for any short content.
    /// If we're in a speech bubble, see [`place_action_bar_at_bubble()`].
    pub fn draw_action_bar(
        &mut self,
        cx: &mut Cx2d,
        scope: &mut Scope,
        viewport: Rect,
        floating_buttons: &[Rect],
    ) -> Option<MessageActionBarRef> {
        if !self.is_action_bar_shown {
            return None;
        }
        let action_bar = self.action_bar_ref.clone()?;
        // We weren't drawn this time, e.g., because we're scrolled out of view.
        let area = self.view.area();
        if !area.is_valid(cx) {
            return None;
        }
        let mut message_rect = area.rect(cx);
        let read_receipts = self.view.widget(cx, ids!(avatar_row)).area().rect(cx);
        // The read receipts can be at our left edge, in which case the action bar can only go as far as them.
        let is_own_bubble = self.bubble_style.is_some_and(|style| style.is_own);
        if self.is_on_right || is_own_bubble {
            let left = message_rect.pos.x.max(read_receipts.pos.x + read_receipts.size.x);
            message_rect.size.x -= left - message_rect.pos.x;
            message_rect.pos.x = left;
        }
        let bar_width = action_bar.full_width();
        let bubble = self.speech_bubble_ref.as_ref().filter(|_| self.bubble_style.is_some());
        let (message_rect, mut avoid) = if let Some(bubble) = bubble {
            place_action_bar_at_bubble(
                bubble.get_rect(cx),
                bubble.get_timestamp_rect(cx),
                is_own_bubble,
                message_rect,
                read_receipts,
                bar_width,
            )
        } else if self.is_on_right {
            (message_rect, self.get_content_to_avoid_on_right(cx, message_rect, bar_width))
        } else {
            (message_rect, vec![read_receipts, self.send_status_indicator(cx).area().rect(cx)])
        };
        avoid.extend_from_slice(floating_buttons);
        // Ones that aren't shown have no size.
        avoid.retain(|rect| rect.size.x > 0.0 && rect.size.y > 0.0);
        if self.is_on_right {
            avoid.sort_by(|a, b| b.pos.x.total_cmp(&a.pos.x));
        }
        action_bar.draw_over_message(cx, scope, message_rect, viewport, &avoid);
        Some(action_bar)
    }

    /// Returns what an action bar of the given `bar_width` moves aside for if we're on the right side:
    /// our avatar, timestamp, and send status, and anything that it would hide more than a third of, like short text.
    ///
    /// It still goes over something short if there's no room for it to the left of that within `message_rect`.
    fn get_content_to_avoid_on_right(&mut self, cx: &mut Cx, message_rect: Rect, bar_width: f64) -> Vec<Rect> {
        let message = self.view.widget(cx, ids!(content.message));
        let mut avoid = vec![
            self.sender_name_label(cx).area().rect(cx),
            self.view.widget(cx, ids!(replied_to_message.preview_content.reply_preview_username)).area().rect(cx),
            message.as_html_or_plaintext().text_rect(cx),
            message.html_or_plaintext(cx, ids!(caption_view.caption)).text_rect(cx),
            self.view.widget(cx, ids!(download_section.download_button)).area().rect(cx),
            self.view.widget(cx, ids!(reaction_list)).area().rect(cx),
        ];
        avoid.retain(|rect| rect.size.x < 3.0 * bar_width && rect.pos.x - message_rect.pos.x > bar_width + ACTION_BAR_EXTRA_GAP);
        avoid.push(self.send_status_indicator(cx).area().rect(cx));
        for rect in &mut avoid {
            rect.pos.x -= ACTION_BAR_EXTRA_GAP;
            rect.size.x += ACTION_BAR_EXTRA_GAP;
        }
        let timestamp_view = self.view.view(cx, ids!(body.profile)).area().rect(cx);
        if timestamp_view.size.x < message_rect.size.x * 0.5 {
            // The avatar is right above the timestamp.
            avoid.push(Rect {
                pos: dvec2(timestamp_view.pos.x, message_rect.pos.y),
                size: dvec2(timestamp_view.size.x, message_rect.size.y),
            });
        } else {
            // In a narrow timeline, the timestamp has its own line above the content, which is as wide as us.
            avoid.push(self.view.view(cx, ids!(header.avatar_box)).area().rect(cx));
            avoid.push(self.view.widget(cx, ids!(body.profile.timestamp)).area().rect(cx));
        }
        avoid
    }

    /// Draws the icon that a swipe reveals beside us while we're swiped, within the timeline's `viewport`.
    ///
    /// The timeline's list must have already placed us where we'll be shown.
    pub fn draw_swipe_icon(&mut self, cx: &mut Cx2d, viewport: Rect) {
        let area = self.view.area();
        // We weren't drawn this time, e.g., because we're scrolled out of view.
        if self.swipe.offset() <= 0.0 || !area.is_valid(cx) {
            return;
        }
        self.swipe.draw_icon(cx, area.rect(cx), viewport);
    }

    /// Returns the thread summary, or an empty ref if this message has never shown one.
    fn thread_root_summary_view(&mut self, cx: &mut Cx) -> ViewRef {
        if let Some(view) = &self.thread_root_summary_view {
            return view.content().as_view();
        }
        let view = self.lazy_view(cx, ids!(thread_root_summary));
        self.thread_root_summary_view = Some(view.clone());
        view.content().as_view()
    }

    /// Returns the view with the buttons to download and share our attachment, and the status of its download.
    ///
    /// It's beneath the message, or in the space of an image that can't be shown.
    fn download_section(&mut self, cx: &mut Cx) -> LazyViewRef {
        if self.download_info.as_ref().is_some_and(|info| info.kind == DownloadKind::Image) {
            return self.view.lazy_view(cx, ids!(content.message.image.failed_image));
        }
        self.download_section
            .get_or_insert_with(|| self.view.lazy_view(cx, ids!(content.download_section)))
            .clone()
    }

    /// Moves everything in this message to the right side of the timeline, or back to the left.
    ///
    /// The right side is a mirror image of the usual layout, with the sender's avatar and the timestamp on the right
    /// and the read receipts on the left, except that lines of text still start below each other on their left.
    fn set_on_right(&mut self, cx: &mut Cx, is_on_right: bool) {
        // We may have only just built these from their templates, which are for the left side.
        self.replied_to_message_view(cx).set_on_right(cx, is_on_right);
        if self.is_download_section_shown && self.download_info.as_ref().is_some_and(|info| info.kind != DownloadKind::Image) {
            let section = self.download_section(cx);
            set_download_section_on_right(cx, &section, is_on_right);
        }

        if self.is_on_right == is_on_right {
            return;
        }
        self.is_on_right = is_on_right;
        let message = self.view.widget(cx, ids!(content.message));
        for text in [message.as_html_or_plaintext(), message.html_or_plaintext(cx, ids!(caption_view.caption))] {
            text.set_on_right(cx, is_on_right);
        }
        message.text_or_image(cx, ids!(image)).set_on_right(cx, is_on_right);
        self.footer(cx).set_on_right(cx, is_on_right);
        self.sender_name_label(cx).set_on_right(is_on_right);
        // Some content isn't as wide as we are, like a poll or a large link preview.
        if let Some(mut content) = self.content(cx).borrow_mut() {
            content.layout.align.x = if is_on_right { 1.0 } else { 0.0 };
        }
        if !is_on_right {
            self.set_left_gutter(cx, 0.0);
        }
        for (path, is_row) in [
            (ids!(header), true),
            (ids!(avatar_box), false),
            (ids!(body), true),
            (ids!(profile), false),
        ] {
            let view = self.view.view(cx, path);
            let Some(mut view) = view.borrow_mut() else { continue };
            utils::mirror_inset(&mut view.walk.margin);
            utils::mirror_inset(&mut view.layout.padding);
            if is_row {
                view.children.reverse();
            }
        }
    }

    /// Sets how much room we leave to the left of everything in this message.
    fn set_left_gutter(&mut self, cx: &mut Cx, width: f64) {
        if let Some(mut content) = self.content(cx).borrow_mut() {
            content.layout.padding.left = width;
        }
        self.replied_to_message_view(cx).set_left_gutter(width);
        self.footer(cx).set_left_gutter(width);
        // The buttons beneath the message can use that room, or else they'd wrap on a phone.
        let section = self.download_section
            .get_or_insert_with(|| self.view.lazy_view(cx, ids!(content.download_section)))
            .content();
        if let Some(mut section) = section.borrow_mut::<View>() {
            section.walk.margin.left = -width;
        }
    }

    fn content(&mut self, cx: &mut Cx) -> ViewRef {
        self.content.get_or_insert_with(|| self.view.view(cx, ids!(body.content))).clone()
    }

    fn footer(&mut self, cx: &mut Cx) -> &MessageFooterRef {
        self.footer.get_or_insert_with(|| link_footer_to_message(cx, &self.view))
    }

    fn send_status_indicator(&mut self, cx: &mut Cx) -> SendStatusIndicatorRef {
        if let Some(indicator) = &self.send_status_indicator {
            return indicator.clone();
        }
        let indicator = self.view.send_status_indicator(cx, ids!(send_status_indicator));
        self.send_status_indicator = Some(indicator.clone());
        indicator
    }

    /// Forgets a tap on the sender's name that hasn't mentioned them yet.
    fn cancel_pending_mention(&mut self, cx: &mut Cx) {
        if let Some((timer, ..)) = self.pending_mention.take() {
            cx.stop_timer(timer);
        }
    }

    fn sender_name_label(&mut self, cx: &mut Cx) -> UsernameLabelRef {
        if let Some(label) = &self.sender_name_label {
            return label.clone();
        }
        let label = self.view.username_label(cx, ids!(header.username));
        self.sender_name_label = Some(label.clone());
        label
    }

    /// Called every time `populate_message_view` runs, including on cached
    /// items, so all states must be re-set unconditionally.
    fn set_data(
        &mut self,
        cx: &mut Cx,
        details: MessageDetails,
        event_tl_item: &EventTimelineItem,
        download_info: Option<DownloadableAttachment>,
        shows_download_section: bool,
        download_state: DownloadDisplayState,
        is_reply_expanded: bool,
        is_newest_sent: bool,
        is_blocked_by_failed_send: bool,
        is_room_encrypted: bool,
        can_mention_sender: bool,
        bubble_style: Option<BubbleStyle>,
    ) {
        let prev_section_visible = self.is_download_section_shown;
        let prev_state = self.download_state;

        // If the message details changed, reset any UI state that belongs to the old message.
        if self.details.as_ref().is_none_or(|d| d.timeline_event_id != details.timeline_event_id) {
            self.context_menu_trigger = ContextMenuTrigger::default();
            self.double_tap = MessageDoubleTap::default();
            self.cancel_pending_mention(cx);
            self.animator_cut(cx, ids!(bg_hover.off));
            self.set_action_bar_shown(cx, false);
            self.swipe.reset();
        }

        self.details = Some(details);
        self.download_info = download_info;
        self.send_status_indicator(cx).set_from_event(cx, event_tl_item, is_newest_sent, is_blocked_by_failed_send, is_room_encrypted);
        self.footer(cx);
        self.sender_name_label(cx).set_clickable(can_mention_sender);

        // Re-apply this every time to ensure a re-used portallist item is still correctly expanded.
        self.replied_to_message_view(cx).set_expanded(is_reply_expanded);

        let section_visible = self.download_info.is_some() && shows_download_section;
        self.is_download_section_shown = section_visible;
        let section = self.download_section(cx);
        section.set_visible(cx, section_visible);
        if section_visible {
            let shown = DownloadButtons::shown_in(&download_state);
            // Only reset hover for the buttons that are just now becoming visible.
            let newly_shown = if prev_section_visible {
                shown.difference(DownloadButtons::shown_in(&prev_state))
            } else {
                shown
            };
            for (flag, path) in [
                (DownloadButtons::Download, ids!(download_button)),
                (DownloadButtons::CancelDownload, ids!(cancel_download_button)),
                (DownloadButtons::Open, ids!(open_button)),
                (DownloadButtons::Share, ids!(share_button)),
                (DownloadButtons::CancelShare, ids!(cancel_share_button)),
            ] {
                let button = section.button(cx, path);
                button.set_visible(cx, shown.contains(flag));
                if newly_shown.contains(flag) {
                    button.reset_hover(cx);
                }
            }
            // Only one transfer can be in progress at a time, so grey out the button for the other one.
            let in_progress = download_state.in_progress();
            let download_button = section.button(cx, ids!(download_button));
            self.set_transfer_button_enabled(cx, &download_button, in_progress != Some(TransferKind::Share));
            let share_button = section.button(cx, ids!(share_button));
            self.set_transfer_button_enabled(cx, &share_button, in_progress != Some(TransferKind::Download));

            let status = download_state.status();
            for (shown_status, icon, label) in [
                (DownloadStatus::InProgress, ids!(in_progress_icon), ids!(in_progress_label)),
                (DownloadStatus::Downloaded, ids!(downloaded_icon), ids!(downloaded_label)),
                (DownloadStatus::Failed, ids!(failed_icon), ids!(failed_label)),
            ] {
                let is_shown = status == Some(shown_status);
                section.widget(cx, icon).set_visible(cx, is_shown);
                section.widget(cx, label).set_visible(cx, is_shown);
            }
            // The status takes the place of the name of an image that can't be shown.
            section.widget(cx, ids!(name_label)).set_visible(cx, status.is_none());
        }
        self.download_state = download_state;
        let is_on_right = event_tl_item.is_own()
            && cx.global::<AppPreferencesGlobal>().0.timeline_layout == TimelineLayout::OwnOnRight;
        self.set_on_right(cx, is_on_right);
        self.bubble_style = bubble_style;
        // What can be done to this message may have changed, e.g., once it was sent.
        if self.is_action_bar_shown {
            self.update_action_bar_buttons(cx);
        }
    }

    /// Sets whether the given download or share button can be clicked, and makes it look that way too.
    fn set_transfer_button_enabled(&self, cx: &mut Cx, button: &ButtonRef, is_enabled: bool) {
        let icon_color = if is_enabled { self.transfer_icon_color } else { self.transfer_icon_color_disabled };
        // This runs on every draw, and changing a button redraws it, so only change it when needed.
        // A theme switch or a rotation resets the icon of a disabled button, so check that too.
        if button.borrow().is_none_or(|inner| inner.enabled() == is_enabled && inner.draw_icon.color == icon_color) {
            return;
        }
        button.set_enabled(cx, is_enabled);
        button.set_disabled(cx, !is_enabled);
        if let Some(mut button) = button.borrow_mut() {
            button.draw_icon.color = icon_color;
        }
    }
}

bitflags! {
    /// A set of the buttons in the download section beneath a message.
    #[derive(Copy, Clone, Debug)]
    struct DownloadButtons: u8 {
        const Download = 1 << 0;
        const CancelDownload = 1 << 1;
        const Open = 1 << 2;
        const Share = 1 << 3;
        const CancelShare = 1 << 4;
    }
}

impl DownloadButtons {
    /// Returns the buttons that are shown in the given state.
    ///
    /// The download, cancel download, and open buttons take turns in one place,
    /// and the share and cancel share buttons take turns in another.
    fn shown_in(state: &DownloadDisplayState) -> Self {
        let in_progress = state.in_progress();
        let download_slot = if in_progress == Some(TransferKind::Download) {
            Self::CancelDownload
        } else if state.is_downloaded {
            Self::Open
        } else {
            Self::Download
        };
        let share_slot = if in_progress == Some(TransferKind::Share) {
            Self::CancelShare
        } else {
            Self::Share
        };
        download_slot | share_slot
    }
}

/// Moves the buttons and the status beneath a message to the right side, or back to the left.
///
/// The status comes first on the right side, so that it still doesn't move the buttons.
fn set_download_section_on_right(cx: &mut Cx, section: &LazyViewRef, is_on_right: bool) {
    for path in [ids!(in_progress_label), ids!(downloaded_label), ids!(failed_label)] {
        if let Some(mut label) = section.widget(cx, path).borrow_mut::<DownloadStatusLabel>() {
            label.width_after = if is_on_right {
                DOWNLOAD_SLOT_MIN_WIDTH + SHARE_SLOT_MIN_WIDTH + 2.0 * DOWNLOAD_SECTION_SPACING
            } else {
                0.0
            };
        }
    }
    let section = section.content();
    let Some(mut section) = section.borrow_mut::<View>() else { return };
    section.layout.align.x = if is_on_right { 1.0 } else { 0.0 };
    let first = if is_on_right { live_id!(in_progress_icon) } else { live_id!(download_button) };
    if let Some(index) = section.children.iter().position(|(id, _)| *id == first) {
        section.children.rotate_left(index);
    }
}

/// The text of a status in the download section beneath a message, e.g., "Downloaded".
///
/// This is only drawn if it fits in the rest of the row after its icon,
/// so a message that's too narrow for it only shows the icon.
#[derive(Script, ScriptHook, Widget)]
struct DownloadStatusLabel {
    #[source] source: ScriptObjectRef,
    #[deref] label: Label,
    /// How much of the row to leave for what comes after this.
    #[rust] width_after: f64,
}

impl Widget for DownloadStatusLabel {
    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        if !self.label.visible() {
            return DrawStep::done();
        }
        let text = self.label.text();
        let text_width = self.label.draw_text.layout(cx, 0.0, 0.0, None, false, Align::default(), &text)
            .size_in_lpxs.width as f64
            * self.label.draw_text.font_scale as f64;
        // The download section would wrap this onto the next row, away from its icon.
        let width = cx.turtle_next_walk_offset().x + walk.margin.width() + text_width;
        if width > cx.turtle().unused_inner_width_for_current_row() - self.width_after {
            return DrawStep::done();
        }
        self.label.draw_walk(cx, scope, walk)
    }

    fn text(&self) -> String {
        self.label.text()
    }

    fn set_text(&mut self, cx: &mut Cx, v: &str) {
        self.label.set_text(cx, v);
    }
}

impl MessageRef {
    fn set_data(
        &self,
        cx: &mut Cx,
        details: MessageDetails,
        event_tl_item: &EventTimelineItem,
        download_info: Option<DownloadableAttachment>,
        shows_download_section: bool,
        download_state: DownloadDisplayState,
        is_reply_expanded: bool,
        is_newest_sent: bool,
        is_blocked_by_failed_send: bool,
        is_room_encrypted: bool,
        can_mention_sender: bool,
        bubble_style: Option<BubbleStyle>,
    ) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.set_data(cx, details, event_tl_item, download_info, shows_download_section, download_state, is_reply_expanded, is_newest_sent, is_blocked_by_failed_send, is_room_encrypted, can_mention_sender, bubble_style);
    }
}

/// Returns where an action bar of the given `bar_width` goes for a message in a speech `bubble`:
/// the part of its `message_rect` that the bar is placed over, and what the bar moves aside for.
///
/// The bar goes beside the bubble if there's room, except that it stays on the right side for the user's own long messages.
/// Otherwise, it goes over the top right corner of the bubble, but never over the `timestamp` or what's next to that,
/// so that these can still be hovered over.
fn place_action_bar_at_bubble(
    bubble: Rect,
    mut timestamp: Rect,
    is_own: bool,
    mut message_rect: Rect,
    read_receipts: Rect,
    bar_width: f64,
) -> (Rect, Vec<Rect>) {
    let fits_beside = if is_own {
        let is_short = bubble.size.x < 3.0 * bar_width;
        is_short && bubble.pos.x - message_rect.pos.x > bar_width + 2.0 * ACTION_BAR_EXTRA_GAP
    } else {
        let right = bubble.pos.x + bubble.size.x + ACTION_BAR_EXTRA_GAP + bar_width;
        let max_right = message_rect.pos.x + message_rect.size.x - MESSAGE_RIGHT_INSET;
        message_rect.size.x -= (max_right - right).max(0.0);
        // The read receipts are on the same line as the timestamp, if there are any.
        let is_free = read_receipts.size.x <= 0.0 || right + AVOID_GAP <= read_receipts.pos.x;
        right <= max_right && is_free
    };

    // If the bar goes over the bubble, it's above the timestamp, or to the left of it if there's too little room above.
    let bottom = timestamp.pos.y - AVOID_GAP;
    let overhang = bubble.pos.y + ACTION_BAR_HEIGHT - bottom;
    (message_rect.pos.y, message_rect.size.y) = if fits_beside || overhang > ACTION_BAR_MAX_OVERHANG {
        (bubble.pos.y, bubble.size.y)
    } else {
        let top = bubble.pos.y - overhang.max(0.0);
        (top, bottom - top)
    };

    timestamp.pos.x -= ACTION_BAR_EXTRA_GAP - AVOID_GAP;
    let avoid = if !is_own {
        vec![read_receipts, timestamp]
    } else if fits_beside {
        let left = bubble.pos.x - (ACTION_BAR_EXTRA_GAP - AVOID_GAP);
        vec![Rect { pos: dvec2(left, bubble.pos.y), size: bubble.size }]
    } else {
        vec![timestamp]
    };
    (message_rect, avoid)
}

/// Draws the action bar of the message that the mouse hovers over, within the timeline's list,
/// and returns the action bars that were drawn.
///
/// This must happen after the list has placed all of its messages.
fn draw_message_action_bars(
    cx: &mut Cx2d,
    scope: &mut Scope,
    portal_list: &PortalListRef,
    jump_to_bottom_button: &JumpToBottomButtonRef,
    pinned_messages_strip: &PinnedMessagesStripRef,
    unread_pills: &UnreadPillsRef,
) -> Vec<MessageActionBarRef> {
    let Some(list) = portal_list.borrow() else { return Vec::new() };
    let viewport = list.area().rect(cx);
    // The jump to bottom button floats over the bottom right corner of the list,
    // the minimized pinned messages over its top right corner, and the pills over its top.
    let jump_to_bottom_rect = jump_to_bottom_button.visible().then(|| Rect {
        pos: dvec2(
            viewport.pos.x + viewport.size.x - JUMP_TO_BOTTOM_BUTTON_WIDTH,
            viewport.pos.y + viewport.size.y - JUMP_TO_BOTTOM_BUTTON_HEIGHT,
        ),
        size: dvec2(JUMP_TO_BOTTOM_BUTTON_WIDTH, JUMP_TO_BOTTOM_BUTTON_HEIGHT),
    });
    let floating_buttons: Vec<Rect> = jump_to_bottom_rect.into_iter()
        .chain(pinned_messages_strip.bubble_rect(cx, viewport))
        .chain(unread_pills.rects())
        .collect();
    list.items().values()
        .filter_map(|item| message_in_list_item(cx, item.template, &item.widget)
            .borrow_mut::<Message>()?
            .draw_action_bar(cx, scope, viewport, &floating_buttons)
        )
        .collect()
}

/// Draws the icon that a swipe reveals beside each message that's being swiped, within the timeline's list.
///
/// This must happen after the list has placed all of its messages.
fn draw_message_swipe_icons(cx: &mut Cx2d, portal_list: &PortalListRef) {
    let Some(list) = portal_list.borrow() else { return };
    let viewport = list.area().rect(cx);
    for item in list.items().values() {
        if let Some(mut message) = message_in_list_item(cx, item.template, &item.widget).borrow_mut::<Message>() {
            message.draw_swipe_icon(cx, viewport);
        }
    }
}

/// Puts the text in the given `top_space` beneath the pills, which reach down by `pills_height` from the top of the `viewport`,
/// i.e., the part of the timeline that's on screen.
///
/// Without any pills, the text goes next to the `bubble` with the pinned messages (if any), or beneath it if there's not enough room.
fn place_top_space_text(cx: &mut Cx, top_space: &ViewRef, viewport: Rect, pills_height: f64, bubble: Option<Rect>) {
    let label = top_space.label(cx, ids!(label));
    let mut width_of = |text: &str| label.borrow().map_or(0.0, |label| utils::unwrapped_text_width(cx, &label.draw_text, text));
    let mut text = LOADING_TEXT;
    let mut text_width = width_of(text);
    if 2.0 * LOADING_TEXT_MARGIN + text_width > viewport.size.x {
        text = SHORT_LOADING_TEXT;
        text_width = width_of(text);
    }
    let is_new_text = label.text() != text;
    if is_new_text {
        label.set_text(cx, text);
    }

    let mut padding = Inset { top: pills_height, ..Default::default() };
    if pills_height == 0.0 && let Some(bubble) = bubble {
        let free_width = bubble.pos.x - PILL_SPACING - viewport.pos.x;
        if LOADING_TEXT_MARGIN + text_width <= free_width {
            padding.top = bubble.center().y - viewport.pos.y - LOADING_TEXT_CENTER;
            padding.bottom = padding.top;
            // The text is centered, unless it would reach into the bubble.
            padding.right = 2.0 * ((viewport.size.x + text_width) / 2.0 - free_width).max(0.0);
        } else {
            padding.top = bubble.pos.y + bubble.size.y - viewport.pos.y;
        }
    }
    padding.top += STRIP_CORNER_HEIGHT;
    if let Some(mut top_space) = top_space.borrow_mut() {
        let old = std::mem::replace(&mut top_space.layout.padding, padding);
        if is_new_text || [old.top, old.right, old.bottom] != [padding.top, padding.right, padding.bottom] {
            // The top space is drawn before the pills are updated, so it has to be drawn again.
            cx.redraw_area_in_draw(top_space.area());
        }
    }
}

/// Lets the user edit the given message in the editing pane, or the given poll in the poll editor,
/// which starts with their latest rejected edit of that poll, if any.
fn start_editing(
    cx: &mut Cx,
    view: &View,
    event_tl_item: EventTimelineItem,
    timeline_kind: TimelineKind,
    rejected_edits: &mut Vec<RejectedEdit>,
) {
    if let Some(poll) = event_tl_item.content().as_poll() {
        // Like the message menu, which only offers to edit a poll once it's sent.
        if event_tl_item.is_local_echo() {
            enqueue_popup_notification("You can edit this poll once it has been sent.", PopupKind::Info, Some(4.0));
            return;
        }
        // Each edit replaces the whole poll, so only the latest one matters.
        let mut rejected_edit = None;
        for edit in rejected_edits.extract_if(.., |edit| event_tl_item.event_id() == Some(&edit.event_id)) {
            submit_async_request(MatrixRequest::ForgetRejectedEdit { transaction_id: edit.transaction_id });
            rejected_edit = edit.poll;
        }
        cx.action(PollEditorModalAction::Edit {
            timeline_kind,
            timeline_event_item_id: event_tl_item.identifier(),
            // Only the user's own polls can be edited, so the poll's sender is the user.
            poll: EditablePoll::new(poll, event_tl_item.sender()),
            rejected_edit: rejected_edit.map(EditablePoll::from),
        });
    } else {
        view.room_input_bar(cx, ids!(room_input_bar)).show_editing_pane(cx, event_tl_item, timeline_kind);
    }
}

/// Opens the modal that shows the edit history of the given message.
fn show_edit_history(cx: &mut Cx, tl: &TimelineUiState, event_tl_item: &EventTimelineItem) {
    let Some(event_id) = event_tl_item.event_id() else {
        enqueue_popup_notification("This message hasn't been sent yet, so it has no edit history.", PopupKind::Info, Some(4.0));
        return;
    };
    let should_show_media = tl.media_rules.should_show_media_from(cx, event_tl_item.sender())
        || tl.shown_media.contains(&event_tl_item.identifier());
    cx.action(EditHistoryModalAction::Open(EditHistoryRequest {
        room_id: tl.kind.room_id().clone(),
        event_id: event_id.to_owned(),
        sender_name: utils::get_or_fetch_event_sender(event_tl_item, None),
        should_show_media,
        has_unsent_edit: unsent_edit_state(event_tl_item).is_some(),
    }));
}

/// Clears all UI-related timeline states for all known rooms.
///
/// Takes `&mut Cx` (unused) to enforce that it's only called from the main UI thread.
pub fn clear_timeline_states(cx: &mut Cx) {
    timeline_state_store::clear_all(cx);
}

/// Invalidates the UI-side cached state for a single timeline whose backend was just closed,
/// so the next time it's shown, it'll rebuild it instead of reusing the stale cached data.
///
/// Takes `&mut Cx` (unused) to enforce that it's only called from the main UI thread.
pub fn invalidate_single_timeline_state(cx: &mut Cx, kind: &TimelineKind) {
    timeline_state_store::invalidate(cx, kind);
}

/// Invalidates the cached UI states of the given room's main timeline
/// and all of its thread timelines.
pub fn invalidate_entire_room_timeline_states(cx: &mut Cx, room_id: &RoomId) {
    timeline_state_store::invalidate_entire_room(cx, room_id);
}

/// Drops the loaded data of the given timeline's docked panes once its screen is closed for good,
/// which stops their data feeds, e.g., a threads pane's background worker.
///
/// Takes `&mut Cx` (unused) to enforce that it's only called from the main UI thread.
pub fn drop_docked_pane_data(cx: &mut Cx, kind: &TimelineKind) {
    timeline_state_store::drop_pane_data(cx, kind);
}

fn clear_unread_flag_on_open(cx: &mut Cx, room_id: &OwnedRoomId) {
    // The matrix spec says that opening a room should clear the marked-as-unread flag.
    if cx.global::<AppPreferencesGlobal>().0.mark_as_read_behavior != MarkAsReadBehavior::Manual {
        submit_async_request(MatrixRequest::SetUnreadFlag {
            room_id: room_id.clone(),
            mark_as_unread: false,
        });
    }
}

/// A request to focus a timeline's input bar once its RoomScreen is
/// shown, sent as an action so whichever screen ends up showing it can pick it up.
pub mod input_bar_focus {
    use super::*;

    /// Emitted to make the RoomScreen showing this timeline focus its input bar.
    ///
    /// This is NOT a widget action.
    #[derive(Clone, Debug)]
    pub(super) struct InputBarFocusRequested {
        pub(super) timeline_kind: TimelineKind,
    }

    /// Requests that the RoomScreen showing `kind` focus its input bar once it's shown.
    pub fn request(cx: &mut Cx, kind: TimelineKind) {
        cx.action(InputBarFocusRequested { timeline_kind: kind });
    }
}
