//! App-wide preferences and related types.

use std::sync::atomic::{AtomicUsize, Ordering};

use makepad_widgets::*;
use matrix_sdk::ruma::api::client::receipt::create_receipt::v3::ReceiptType;
use robius_theme::Theme;
use serde::{Deserialize, Serialize};

use crate::{directory_search::RoomDirectories, home::quick_reaction::QuickReaction, notifications::NotificationPrefs, persistence, room::room_info_strip::RoomInfoKind, settings::system_theme, shared::attachment_download::DownloadsFolder};

/// App-wide user preferences controlled by the App Settings UI.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AppPreferences {
    /// Forces the HomeScreen `AdaptiveView` into a particular layout,
    /// or falls back to the default automatic width-based layout.
    #[serde(default, deserialize_with = "crate::utils::deserialize_or_default")]
    pub view_mode: ViewModeOverride,
    /// * If `true` (default), plain Enter sends the message (Shift+Enter inserts a newline).
    /// * If `false`, Cmd+Enter (Apple platforms) / Ctrl+Enter (other platforms) sends the
    ///   message and plain Enter inserts a newline. This is only relevant for physical keyboards;
    ///   virtual/soft keyboards always insert a newline upon Enter.
    #[serde(default = "default_true", deserialize_with = "deserialize_or_true")]
    pub send_on_enter: bool,
    /// What double-tapping (or double-clicking) a message does.
    ///
    /// This used to be the `double_tap_to_react` bool, which we still read from older saved preferences.
    #[serde(default, alias = "double_tap_to_react", deserialize_with = "deserialize_double_tap_action")]
    pub double_tap_action: DoubleTapAction,
    #[serde(default, deserialize_with = "crate::utils::deserialize_or_default")]
    pub quick_reaction: QuickReaction,
    /// Whether swiping a message to the left with a finger replies to it, or edits it if it's the user's own.
    #[serde(default = "default_true", deserialize_with = "deserialize_or_true")]
    pub swipe_gestures_on_messages: bool,
    /// Whether the user's recent emoji are shared with their other Matrix clients through their account data.
    #[serde(default = "default_true", deserialize_with = "deserialize_or_true")]
    pub sync_recent_emojis: bool,
    /// Whether a text message that only contains a few emoji shows them in a larger font.
    #[serde(default = "default_true", deserialize_with = "deserialize_or_true")]
    pub enlarge_emoji_only_messages: bool,
    /// Whether a mouse highlights the message, room, or other item that it hovers over.
    #[serde(default = "default_true", deserialize_with = "deserialize_or_true")]
    pub highlight_on_hover: bool,
    /// Whether a mouse or trackpad can scroll views by clicking and dragging them.
    #[serde(default = "default_true", deserialize_with = "deserialize_or_true")]
    pub mouse_drag_scrolling: bool,
    /// Whether scrolling down the rooms list, Settings, or AddRoom page hides its header in the narrow layout.
    #[serde(default = "default_true", deserialize_with = "deserialize_or_true")]
    pub hide_header_on_scroll: bool,
    /// Whether scrolling down the rooms list, Settings, or AddRoom page hides the bottom bars (navigation and spaces bars)
    /// in the narrow layout, instead of shrinking the nav bar into a pill.
    #[serde(default, deserialize_with = "crate::utils::deserialize_or_default")]
    pub hide_bottom_bars_on_scroll: bool,
    /// Where images in messages are shown right away.
    ///
    /// The account's `m.media_preview_config` has this setting too, see [`super::media_preview_config`].
    #[serde(default, deserialize_with = "crate::utils::deserialize_or_default")]
    pub auto_show_media: AutoShowMedia,
    /// Whether the avatars of other users are hidden.
    /// Hidden avatars only show the first letter of a name, and aren't fetched until the user clicks them.
    #[serde(default, deserialize_with = "crate::utils::deserialize_or_default")]
    pub hide_user_avatars: bool,
    /// Like `hide_user_avatars`, but for the avatars of rooms.
    #[serde(default, deserialize_with = "crate::utils::deserialize_or_default")]
    pub hide_room_avatars: bool,
    /// Like `hide_user_avatars`, but for the avatars of spaces.
    #[serde(default, deserialize_with = "crate::utils::deserialize_or_default")]
    pub hide_space_avatars: bool,
    /// Whether invites hide the avatars of their room and inviter.
    /// If `false`, the above preferences still decide which of those are hidden.
    ///
    /// The account's `m.media_preview_config` has this setting too, see [`super::media_preview_config`].
    #[serde(default, deserialize_with = "crate::utils::deserialize_or_default")]
    pub hide_invite_avatars: bool,
    /// Max height of image thumbnails in the room timeline.
    #[serde(default, deserialize_with = "crate::utils::deserialize_or_default")]
    pub thumbnail_max_height: ThumbnailMaxHeight,
    /// How the previews of links in messages look, if they're shown at all.
    #[serde(default, deserialize_with = "crate::utils::deserialize_or_default")]
    pub link_preview_style: LinkPreviewStyle,
    /// Whether to ask the user where to save each download, instead of saving it straight to the `downloads_folder`.
    #[serde(default, deserialize_with = "crate::utils::deserialize_or_default")]
    pub ask_where_to_save_downloads: bool,
    /// The folder that the user chose for their downloads, or `None` (default) for their Downloads folder.
    #[serde(default, deserialize_with = "crate::utils::deserialize_or_default")]
    pub downloads_folder: Option<DownloadsFolder>,
    /// UI-wide zoom level, which scaled the entire UI (not just text).
    #[serde(default, deserialize_with = "crate::utils::deserialize_or_default")]
    pub ui_zoom: UiZoom,
    /// Whether we send read receipts that are visible to other users or just ourself.
    #[serde(default, deserialize_with = "crate::utils::deserialize_or_default")]
    pub read_receipts_privacy: ReadReceiptsPrivacy,
    /// When rooms get automatically marked as read.
    #[serde(default, deserialize_with = "crate::utils::deserialize_or_default")]
    pub mark_as_read_behavior: MarkAsReadBehavior,
    /// How messages are laid out in the timeline.
    #[serde(default, deserialize_with = "crate::utils::deserialize_or_default")]
    pub timeline_layout: TimelineLayout,
    /// How wide the lines of text in the timeline can get.
    #[serde(default, deserialize_with = "crate::utils::deserialize_or_default")]
    pub max_text_width: MaxTextWidth,
    /// Whether to show other users' read receipts beneath timeline events.
    #[serde(default = "default_true", deserialize_with = "deserialize_or_true")]
    pub show_read_receipts: bool,
    /// Whether to show a notice in a room when other users are typing.
    #[serde(default = "default_true", deserialize_with = "deserialize_or_true")]
    pub show_typing_notices: bool,
    /// Whether to let other users see when we're typing a message.
    #[serde(default = "default_true", deserialize_with = "deserialize_or_true")]
    pub send_typing_notices: bool,
    /// Whether to show a red or gray shield next to messages that aren't encrypted or may not be authentic.
    #[serde(default, deserialize_with = "crate::utils::deserialize_or_default")]
    pub show_message_shields: bool,
    /// The other room directories that we can search for rooms and spaces, besides our homeserver's.
    #[serde(default, deserialize_with = "crate::utils::deserialize_or_default")]
    pub room_directories: RoomDirectories,
    /// When the rooms list shows a preview of each room's latest message.
    #[serde(default, deserialize_with = "crate::utils::deserialize_or_default")]
    pub show_latest_message_preview: ShowLatestMessagePreview,
    /// Whether the rooms list's Unreads and Mentions filters also show the rooms we've been invited to.
    #[serde(default, deserialize_with = "crate::utils::deserialize_or_default")]
    pub show_invites_in_unread_filters: bool,
    /// Whether to show system notifications for new messages and invites.
    #[serde(default = "default_true", deserialize_with = "deserialize_or_true")]
    pub show_system_notifications: bool,
    /// Whether system notifications show what each message says, not just who sent it.
    #[serde(default = "default_true", deserialize_with = "deserialize_or_true")]
    pub show_notification_content: bool,
    /// The ID of the push service the user picked to bring new messages while Robrix isn't running,
    /// or `None` for the device's default one. Another one takes over while it fails.
    #[serde(default, deserialize_with = "crate::utils::deserialize_or_default")]
    pub push_provider: Option<String>,
    /// The info that every room's info strip keeps showing, or `None` (default) if it shows them all in turn.
    #[serde(default, deserialize_with = "crate::utils::deserialize_or_default")]
    pub paused_room_info: Option<RoomInfoKind>,

    // Note: if you add a new preference here, be sure to add a new
    // function `on_<NEW_PREFERENCE>_changed` and update `broadcast_all()`.
}

impl Default for AppPreferences {
    fn default() -> Self {
        Self {
            view_mode: ViewModeOverride::default(),
            send_on_enter: true,
            double_tap_action: DoubleTapAction::default(),
            quick_reaction: QuickReaction::default(),
            swipe_gestures_on_messages: true,
            sync_recent_emojis: true,
            enlarge_emoji_only_messages: true,
            highlight_on_hover: true,
            mouse_drag_scrolling: true,
            hide_header_on_scroll: true,
            hide_bottom_bars_on_scroll: false,
            auto_show_media: AutoShowMedia::default(),
            hide_user_avatars: false,
            hide_room_avatars: false,
            hide_space_avatars: false,
            hide_invite_avatars: false,
            thumbnail_max_height: ThumbnailMaxHeight::default(),
            link_preview_style: LinkPreviewStyle::default(),
            ask_where_to_save_downloads: false,
            downloads_folder: None,
            ui_zoom: UiZoom::default(),
            read_receipts_privacy: ReadReceiptsPrivacy::default(),
            mark_as_read_behavior: MarkAsReadBehavior::default(),
            timeline_layout: TimelineLayout::default(),
            max_text_width: MaxTextWidth::default(),
            show_read_receipts: true,
            show_typing_notices: true,
            send_typing_notices: true,
            show_message_shields: false,
            room_directories: RoomDirectories::default(),
            show_latest_message_preview: ShowLatestMessagePreview::default(),
            show_invites_in_unread_filters: false,
            show_system_notifications: true,
            show_notification_content: true,
            push_provider: None,
            paused_room_info: None,
        }
    }
}

impl From<&AppPreferences> for NotificationPrefs {
    fn from(prefs: &AppPreferences) -> Self {
        Self {
            is_enabled: prefs.show_system_notifications,
            is_content_shown: prefs.show_notification_content,
            are_user_avatars_hidden: prefs.hide_user_avatars,
            are_room_avatars_hidden: prefs.hide_room_avatars,
            auto_show_media: prefs.auto_show_media,
            // The app state says this, not the prefs.
            is_auto_show_media_unsaved: false,
            receipt_type: prefs.read_receipts_privacy.to_receipt_type(),
        }
    }
}

impl Default for NotificationPrefs {
    fn default() -> Self {
        Self::from(&AppPreferences::default())
    }
}

impl AppPreferences {
    /// Broadcasts the current `view_mode` to listening widgets.
    ///
    /// Call this whenever the `view_mode` preference has just changed.
    pub fn on_view_mode_changed(&self, cx: &mut Cx) {
        cx.global::<AppPreferencesGlobal>().0.view_mode = self.view_mode;
        cx.action(AppPreferencesAction::ViewModeChanged(self.view_mode));
    }

    /// Applies the current `send_on_enter` value.
    pub fn on_send_on_enter_changed(&self, cx: &mut Cx) {
        cx.global::<AppPreferencesGlobal>().0.send_on_enter = self.send_on_enter;
        // Message inputs check this pref at draw time, so redraw everything.
        cx.redraw_all();
    }

    /// Applies the current `double_tap_action` value.
    pub fn on_double_tap_action_changed(&self, cx: &mut Cx) {
        cx.global::<AppPreferencesGlobal>().0.double_tap_action = self.double_tap_action;
    }

    /// Applies the current `quick_reaction` value.
    pub fn on_quick_reaction_changed(&self, cx: &mut Cx) {
        cx.global::<AppPreferencesGlobal>().0.quick_reaction = self.quick_reaction.clone();
    }

    /// Applies the current `swipe_gestures_on_messages` value.
    pub fn on_swipe_gestures_on_messages_changed(&self, cx: &mut Cx) {
        cx.global::<AppPreferencesGlobal>().0.swipe_gestures_on_messages = self.swipe_gestures_on_messages;
    }

    /// Applies the current `sync_recent_emojis` value.
    pub fn on_sync_recent_emojis_changed(&self, cx: &mut Cx) {
        cx.global::<AppPreferencesGlobal>().0.sync_recent_emojis = self.sync_recent_emojis;
    }

    /// Applies the current `enlarge_emoji_only_messages` value.
    pub fn on_enlarge_emoji_only_messages_changed(&self, cx: &mut Cx) {
        cx.global::<AppPreferencesGlobal>().0.enlarge_emoji_only_messages = self.enlarge_emoji_only_messages;
        // This makes every timeline re-populate its messages, which redraws them at the new size.
        cx.request_script_reapply();
    }

    /// Applies the current `highlight_on_hover` value.
    pub fn on_highlight_on_hover_changed(&self, cx: &mut Cx) {
        cx.global::<AppPreferencesGlobal>().0.highlight_on_hover = self.highlight_on_hover;
        // The buttons in the Room Info pane check this pref at draw time, so redraw everything.
        cx.redraw_all();
    }

    /// Applies the current `mouse_drag_scrolling` value.
    pub fn on_mouse_drag_scrolling_changed(&self, cx: &mut Cx) {
        cx.global::<AppPreferencesGlobal>().0.mouse_drag_scrolling = self.mouse_drag_scrolling;
        cx.set_mouse_drag_scrolling(self.mouse_drag_scrolling);
    }

    /// Applies the current `hide_header_on_scroll` value.
    pub fn on_hide_header_on_scroll_changed(&self, cx: &mut Cx) {
        cx.global::<AppPreferencesGlobal>().0.hide_header_on_scroll = self.hide_header_on_scroll;
    }

    /// Applies the current `hide_bottom_bars_on_scroll` value.
    pub fn on_hide_bottom_bars_on_scroll_changed(&self, cx: &mut Cx) {
        cx.global::<AppPreferencesGlobal>().0.hide_bottom_bars_on_scroll = self.hide_bottom_bars_on_scroll;
    }

    /// Applies the current `auto_show_media` value.
    pub fn on_auto_show_media_changed(&self, cx: &mut Cx) {
        cx.global::<AppPreferencesGlobal>().0.auto_show_media = self.auto_show_media;
        // This makes every timeline re-populate its messages, which shows or hides their images.
        cx.request_script_reapply();
        cx.action(AppPreferencesAction::AutoShowMediaChanged(self.auto_show_media));
    }

    /// Applies the current `hide_user_avatars`, `hide_room_avatars`, and `hide_space_avatars` values.
    pub fn on_hide_avatars_changed(&self, cx: &mut Cx) {
        let global_prefs = &mut cx.global::<AppPreferencesGlobal>().0;
        global_prefs.hide_user_avatars = self.hide_user_avatars;
        global_prefs.hide_room_avatars = self.hide_room_avatars;
        global_prefs.hide_space_avatars = self.hide_space_avatars;
        // Avatars check these prefs at draw time, so redraw everything.
        cx.redraw_all();
        cx.action(AppPreferencesAction::HideAvatarsChanged);
    }

    /// Whether every kind of avatar is hidden. If so, `hide_invite_avatars` has no effect.
    pub fn hides_all_avatars(&self) -> bool {
        self.hide_user_avatars && self.hide_room_avatars && self.hide_space_avatars
    }

    /// Applies the current `hide_invite_avatars` value.
    pub fn on_hide_invite_avatars_changed(&self, cx: &mut Cx) {
        cx.global::<AppPreferencesGlobal>().0.hide_invite_avatars = self.hide_invite_avatars;
        // Avatars check this pref at draw time, so redraw everything.
        cx.redraw_all();
    }

    /// Applies the current `thumbnail_max_height` value.
    pub fn on_thumbnail_max_height_changed(&self, cx: &mut Cx) {
        cx.global::<AppPreferencesGlobal>().0.thumbnail_max_height = self.thumbnail_max_height;
        // This makes every timeline re-populate its messages, which resizes their images.
        cx.request_script_reapply();
    }

    /// Applies the current `link_preview_style` value.
    pub fn on_link_preview_style_changed(&self, cx: &mut Cx) {
        cx.global::<AppPreferencesGlobal>().0.link_preview_style = self.link_preview_style;
        // This makes every timeline re-populate its messages, which rebuilds their link previews.
        cx.request_script_reapply();
    }

    /// Applies the current `ask_where_to_save_downloads` value.
    pub fn on_ask_where_to_save_downloads_changed(&self, cx: &mut Cx) {
        cx.global::<AppPreferencesGlobal>().0.ask_where_to_save_downloads = self.ask_where_to_save_downloads;
    }

    /// Applies the current `downloads_folder` value.
    pub fn on_downloads_folder_changed(&self, cx: &mut Cx) {
        cx.global::<AppPreferencesGlobal>().0.downloads_folder = self.downloads_folder.clone();
    }

    /// Applies the current `ui_zoom` value by overriding the window's dpi factor.
    pub fn on_ui_zoom_changed(&self, cx: &mut Cx) {
        cx.global::<AppPreferencesGlobal>().0.ui_zoom = self.ui_zoom;
        let window_id = CxWindowPool::id_zero();
        let dpi_override = if self.ui_zoom.is_default() {
            None
        } else {
            let window = &cx.windows[window_id];
            let baseline = window.os_dpi_factor.unwrap_or(window.window_geom.dpi_factor);
            Some(baseline * self.ui_zoom.multiplier())
        };
        cx.set_window_dpi_override(window_id, dpi_override);
        cx.action(AppPreferencesAction::UiZoomChanged(self.ui_zoom));
    }

    /// Re-applies the `ui_zoom` dpi override if the window's native dpi factor changed.
    pub fn refresh_ui_zoom_override(&self, cx: &mut Cx) {
        if self.ui_zoom.is_default() {
            return;
        }
        let window = &cx.windows[CxWindowPool::id_zero()];
        let baseline = match (window.os_dpi_factor, window.dpi_override) {
            // The OS-reported dpi factor is treated as ground truth.
            (Some(os_dpi), _) => os_dpi,
            (None, None) => window.window_geom.dpi_factor,
            (None, Some(_)) => return,
        };
        let new = baseline * self.ui_zoom.multiplier();
        let needs_update = window
            .dpi_override
            .is_none_or(|current| (current - new).abs() > 1e-6);
        if needs_update {
            self.on_ui_zoom_changed(cx);
        }
    }

    /// Applies the current `read_receipts_privacy` value for all receipt senders.
    pub fn on_read_receipts_privacy_changed(&self, cx: &mut Cx) {
        cx.global::<AppPreferencesGlobal>().0.read_receipts_privacy = self.read_receipts_privacy;
        READ_RECEIPTS_PRIVACY.store(self.read_receipts_privacy.to_index(), Ordering::Relaxed);
        cx.action(AppPreferencesAction::ReadReceiptsPrivacyChanged(self.read_receipts_privacy));
    }

    /// Applies the current `mark_as_read_behavior` value.
    pub fn on_mark_as_read_behavior_changed(&self, cx: &mut Cx) {
        cx.global::<AppPreferencesGlobal>().0.mark_as_read_behavior = self.mark_as_read_behavior;
    }

    /// Applies the current `timeline_layout` value.
    pub fn on_timeline_layout_changed(&self, cx: &mut Cx) {
        cx.global::<AppPreferencesGlobal>().0.timeline_layout = self.timeline_layout;
        cx.redraw_all();
    }

    /// Applies the current `max_text_width` value.
    pub fn on_max_text_width_changed(&self, cx: &mut Cx) {
        cx.global::<AppPreferencesGlobal>().0.max_text_width = self.max_text_width;
        // Everything with text in a timeline checks this pref at draw time, so redraw everything.
        cx.redraw_all();
    }

    /// Applies the current `show_read_receipts` value.
    pub fn on_show_read_receipts_changed(&self, cx: &mut Cx) {
        cx.global::<AppPreferencesGlobal>().0.show_read_receipts = self.show_read_receipts;
        // Read receipt avatar rows check this pref at draw time, so redraw everything.
        cx.redraw_all();
    }

    /// Applies the current `show_typing_notices` value.
    pub fn on_show_typing_notices_changed(&self, cx: &mut Cx) {
        cx.global::<AppPreferencesGlobal>().0.show_typing_notices = self.show_typing_notices;
        cx.action(AppPreferencesAction::ShowTypingNoticesChanged(self.show_typing_notices));
    }

    /// Applies the current `send_typing_notices` value.
    pub fn on_send_typing_notices_changed(&self, cx: &mut Cx) {
        cx.global::<AppPreferencesGlobal>().0.send_typing_notices = self.send_typing_notices;
        cx.action(AppPreferencesAction::SendTypingNoticesChanged(self.send_typing_notices));
    }

    /// Applies the current `show_message_shields` value.
    pub fn on_show_message_shields_changed(&self, cx: &mut Cx) {
        cx.global::<AppPreferencesGlobal>().0.show_message_shields = self.show_message_shields;
        // Message shields check this pref at draw time, so redraw everything.
        cx.redraw_all();
    }

    /// Applies the current `room_directories` value.
    pub fn on_room_directories_changed(&self, cx: &mut Cx) {
        cx.global::<AppPreferencesGlobal>().0.room_directories = self.room_directories.clone();
        cx.action(AppPreferencesAction::RoomDirectoriesChanged);
    }

    /// Applies the current `show_latest_message_preview` value.
    pub fn on_show_latest_message_preview_changed(&self, cx: &mut Cx) {
        cx.global::<AppPreferencesGlobal>().0.show_latest_message_preview = self.show_latest_message_preview;
        // The rooms list's entries check this pref at draw time, so redraw everything.
        cx.redraw_all();
    }

    /// Applies the current `show_invites_in_unread_filters` value.
    pub fn on_show_invites_in_unread_filters_changed(&self, cx: &mut Cx) {
        cx.global::<AppPreferencesGlobal>().0.show_invites_in_unread_filters = self.show_invites_in_unread_filters;
        cx.action(AppPreferencesAction::ShowInvitesInUnreadFiltersChanged(self.show_invites_in_unread_filters));
    }

    /// Applies the current `show_system_notifications` value.
    pub fn on_show_system_notifications_changed(&self, cx: &mut Cx) {
        cx.global::<AppPreferencesGlobal>().0.show_system_notifications = self.show_system_notifications;
        cx.action(AppPreferencesAction::ShowSystemNotificationsChanged(self.show_system_notifications));
    }

    /// Applies the current `show_notification_content` value.
    pub fn on_show_notification_content_changed(&self, cx: &mut Cx) {
        cx.global::<AppPreferencesGlobal>().0.show_notification_content = self.show_notification_content;
        cx.action(AppPreferencesAction::ShowNotificationContentChanged(self.show_notification_content));
    }

    /// Applies the current `push_provider` value.
    pub fn on_push_provider_changed(&self, cx: &mut Cx) {
        cx.global::<AppPreferencesGlobal>().0.push_provider = self.push_provider.clone();
        cx.action(AppPreferencesAction::PushProviderChanged(self.push_provider.clone()));
    }

    /// Applies the current `paused_room_info` value.
    pub fn on_paused_room_info_changed(&self, cx: &mut Cx) {
        cx.global::<AppPreferencesGlobal>().0.paused_room_info = self.paused_room_info;
        // Every open room has an info strip.
        cx.redraw_all();
    }

    /// Broadcasts every preference to listening widgets.
    ///
    /// Used upon app-state restore so every listener picks up the loaded
    /// values without having to poll `AppState` every draw, and also
    /// after every `Event::LiveEdit` so a hot-reloaded `script_mod!` block
    /// doesn't clobber our runtime heap overrides.
    pub fn broadcast_all(&self, cx: &mut Cx) {
        self.on_view_mode_changed(cx);
        self.on_send_on_enter_changed(cx);
        self.on_double_tap_action_changed(cx);
        self.on_quick_reaction_changed(cx);
        self.on_swipe_gestures_on_messages_changed(cx);
        self.on_sync_recent_emojis_changed(cx);
        self.on_enlarge_emoji_only_messages_changed(cx);
        self.on_highlight_on_hover_changed(cx);
        self.on_mouse_drag_scrolling_changed(cx);
        self.on_hide_header_on_scroll_changed(cx);
        self.on_hide_bottom_bars_on_scroll_changed(cx);
        self.on_auto_show_media_changed(cx);
        self.on_hide_avatars_changed(cx);
        self.on_hide_invite_avatars_changed(cx);
        self.on_thumbnail_max_height_changed(cx);
        self.on_link_preview_style_changed(cx);
        self.on_ask_where_to_save_downloads_changed(cx);
        self.on_downloads_folder_changed(cx);
        self.on_ui_zoom_changed(cx);
        self.on_read_receipts_privacy_changed(cx);
        self.on_mark_as_read_behavior_changed(cx);
        self.on_timeline_layout_changed(cx);
        self.on_max_text_width_changed(cx);
        self.on_show_read_receipts_changed(cx);
        self.on_show_typing_notices_changed(cx);
        self.on_send_typing_notices_changed(cx);
        self.on_show_message_shields_changed(cx);
        self.on_room_directories_changed(cx);
        self.on_show_latest_message_preview_changed(cx);
        self.on_show_invites_in_unread_filters_changed(cx);
        self.on_show_system_notifications_changed(cx);
        self.on_show_notification_content_changed(cx);
        self.on_push_provider_changed(cx);
        self.on_paused_room_info_changed(cx);
    }
}

/// Forces the main `HomeScreen` layout into a specific variant.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ViewModeOverride {
    /// Select desktop/mobile based on window width.
    #[default]
    Automatic,
    /// Always use the wide "desktop" layout.
    ForceWide,
    /// Always use the narrow "mobile" layout.
    ForceNarrow,
}

impl ViewModeOverride {
    pub fn from_index(index: usize) -> Self {
        match index {
            1 => Self::ForceWide,
            2 => Self::ForceNarrow,
            _ => Self::Automatic,
        }
    }
    pub fn to_index(self) -> usize {
        match self {
            Self::Automatic => 0,
            Self::ForceWide => 1,
            Self::ForceNarrow => 2,
        }
    }

    /// Returns a closure for use in `AdaptiveView::set_variant_selector`
    /// that selects this view mode override.
    pub fn variant_selector(self) -> impl FnMut(&mut Cx, &Vec2d) -> LiveId + 'static {
        move |cx: &mut Cx, parent_size: &Vec2d| match self {
            Self::Automatic => {
                let is_desktop = if cx.display_context.is_screen_size_known() {
                    cx.display_context.is_desktop()
                } else {
                    // Fall back to the parent's layout size when the screen size isn't known yet.
                    cx.display_context.is_desktop_width(parent_size.x)
                };
                if is_desktop {
                    live_id!(Desktop)
                } else {
                    live_id!(Mobile)
                }
            }
            Self::ForceWide => live_id!(Desktop),
            Self::ForceNarrow => live_id!(Mobile),
        }
    }
}

/// How messages are laid out in the timeline.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TimelineLayout {
    /// Everyone's messages are on the left side, next to their avatars.
    #[default]
    AllOnLeft,
    /// The messages that the user sent are on the right side instead.
    OwnOnRight,
    /// Each message is in a speech bubble, with the ones that the user sent on the right side.
    SpeechBubbles,
}

/// How wide the lines of text in the timeline can get.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum MaxTextWidth {
    /// As wide as there's room for.
    #[default]
    Unlimited,
    /// At most this many pixels wide.
    Pixels(u32),
}
impl MaxTextWidth {
    /// The narrowest one to choose from, which fits about 30 letters.
    const MIN_PIXELS: u32 = 200;
    /// The widest one to choose from, which is about as wide as text gets in a maximized window on a Full HD screen.
    const MAX_PIXELS: u32 = 1500;
    /// The difference between two choices.
    const PIXELS_PER_STEP: u32 = 5;
    /// The choices are the steps of a slider from 0 to this one, which stands for `Unlimited`.
    pub const LAST_STEP: usize = ((Self::MAX_PIXELS - Self::MIN_PIXELS) / Self::PIXELS_PER_STEP) as usize + 1;

    pub fn from_step(step: usize) -> Self {
        if step >= Self::LAST_STEP {
            Self::Unlimited
        } else {
            Self::Pixels(Self::MIN_PIXELS + step as u32 * Self::PIXELS_PER_STEP)
        }
    }
    pub fn to_step(self) -> usize {
        match self {
            Self::Unlimited => Self::LAST_STEP,
            Self::Pixels(pixels) => {
                let pixels = pixels.clamp(Self::MIN_PIXELS, Self::MAX_PIXELS);
                ((pixels - Self::MIN_PIXELS) / Self::PIXELS_PER_STEP) as usize
            }
        }
    }

    /// Returns the user's current choice in pixels, which is infinite if there's no limit.
    pub fn current(cx: &mut Cx) -> f64 {
        match cx.global::<AppPreferencesGlobal>().0.max_text_width {
            Self::Unlimited => f64::INFINITY,
            Self::Pixels(pixels) => pixels as f64,
        }
    }

    /// Returns the user's current choice as the `max_width` of the [`Walk`] of something with text in it.
    pub fn current_bound(cx: &mut Cx) -> Option<FitBound> {
        Some(Self::current(cx)).filter(|pixels| pixels.is_finite()).map(FitBound::Abs)
    }
}

/// What double-tapping (or double-clicking) a message does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DoubleTapAction {
    /// Toggles the user's `quick_reaction` on the message.
    #[default]
    React,
    /// Replies to the message, or edits it if it's the user's own.
    ReplyOrEdit,
    Nothing,
}
impl DoubleTapAction {
    pub fn from_index(index: usize) -> Self {
        match index {
            1 => Self::ReplyOrEdit,
            2 => Self::Nothing,
            _ => Self::React,
        }
    }
    pub fn to_index(self) -> usize {
        match self {
            Self::React => 0,
            Self::ReplyOrEdit => 1,
            Self::Nothing => 2,
        }
    }
}

/// Like `deserialize_or_default`, but also reads the old `double_tap_to_react` bool, which was off for `Nothing`.
fn deserialize_double_tap_action<'de, D>(deserializer: D) -> Result<DoubleTapAction, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(match value {
        serde_json::Value::Bool(false) => DoubleTapAction::Nothing,
        value => serde_json::from_value(value).unwrap_or_default(),
    })
}

/// Where images in messages are shown right away, including stickers, custom emoji, and the images in link previews.
///
/// Anywhere else, others' images stay hidden (and aren't even fetched) until the user clicks them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum AutoShowMedia {
    /// In every room.
    #[default]
    Always,
    /// Only in private rooms, i.e., the ones that not just anyone can join.
    InPrivateRooms,
    /// Images are never shown right away.
    Never,
}
impl AutoShowMedia {
    pub fn from_index(index: usize) -> Self {
        match index {
            1 => Self::InPrivateRooms,
            2 => Self::Never,
            _ => Self::Always,
        }
    }
    pub fn to_index(self) -> usize {
        match self {
            Self::Always => 0,
            Self::InPrivateRooms => 1,
            Self::Never => 2,
        }
    }
}

/// The maximum height (in pixels) of image thumbnails in the room timeline.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ThumbnailMaxHeight {
    /// 200 pixels.
    Small,
    /// 300 pixels.
    #[default]
    Medium,
    /// 400 pixels.
    Large,
    /// A user-specified maximum height in pixels.
    Custom(u32),
}

impl ThumbnailMaxHeight {
    /// Returns the max height in pixels.
    pub fn to_pixels(&self) -> u32 {
        match self {
            Self::Small => 200,
            Self::Medium => 300,
            Self::Large => 400,
            Self::Custom(v) => *v,
        }
    }
}

/// How the previews of links in messages look.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum LinkPreviewStyle {
    /// A card with the image beside the text, or above it if there isn't enough room.
    /// Links to images (like GIFs) show a bigger image instead.
    #[default]
    Automatic,
    /// Always a card with the image beside the text.
    Compact,
    /// Always a card with the image above the text, or a bigger image for links to images.
    Large,
    /// Link previews aren't shown, or even fetched.
    Off,
}
impl LinkPreviewStyle {
    pub fn from_index(index: usize) -> Self {
        match index {
            1 => Self::Compact,
            2 => Self::Large,
            3 => Self::Off,
            _ => Self::Automatic,
        }
    }
    pub fn to_index(self) -> usize {
        match self {
            Self::Automatic => 0,
            Self::Compact => 1,
            Self::Large => 2,
            Self::Off => 3,
        }
    }
}

/// Whether the read receipts we send are visible to other users.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReadReceiptsPrivacy {
    /// Sends public `m.read` receipts that other users can see.
    #[default]
    Everyone,
    /// Sends private `m.read.private` receipts, which update unread counts
    /// across your own devices, but nobody else can see your read marker.
    OnlyMyDevices,
}
impl ReadReceiptsPrivacy {
    pub fn from_index(index: usize) -> Self {
        match index {
            1 => Self::OnlyMyDevices,
            _ => Self::Everyone,
        }
    }
    pub const fn to_index(self) -> usize {
        match self {
            Self::Everyone => 0,
            Self::OnlyMyDevices => 1,
        }
    }
    pub fn to_receipt_type(self) -> ReceiptType {
        match self {
            Self::Everyone => ReceiptType::Read,
            Self::OnlyMyDevices => ReceiptType::ReadPrivate,
        }
    }
}

/// When the rooms list shows a preview of each room's latest message.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ShowLatestMessagePreview {
    /// Only if the list is wide enough.
    #[default]
    Automatic,
    /// Even if the list is narrow, unless it's so narrow that only the avatars fit.
    Always,
    Never,
}
impl ShowLatestMessagePreview {
    pub fn from_index(index: usize) -> Self {
        match index {
            1 => Self::Always,
            2 => Self::Never,
            _ => Self::Automatic,
        }
    }

    pub fn to_index(self) -> usize {
        match self {
            Self::Automatic => 0,
            Self::Always => 1,
            Self::Never => 2,
        }
    }
}

/// How we mark rooms as read.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MarkAsReadBehavior {
    /// Read receipts are automatically sent for messages that are visible
    /// once the user has interacted with the timeline (scrolled, clicked, or tapped it).
    #[default]
    WhenViewingMessages,
    /// Read receipts are never sent automatically, the user must manually mark rooms as read.
    Manual,
}
impl MarkAsReadBehavior {
    pub fn from_index(index: usize) -> Self {
        match index {
            1 => Self::Manual,
            _ => Self::WhenViewingMessages,
        }
    }
    pub fn to_index(self) -> usize {
        match self {
            Self::WhenViewingMessages => 0,
            Self::Manual => 1,
        }
    }
}

/// A way to allow `read_receipts_privacy` to be accessed by all threads.
static READ_RECEIPTS_PRIVACY: AtomicUsize = AtomicUsize::new(ReadReceiptsPrivacy::Everyone.to_index());

/// Returns the user's current preference of read receipt type.
pub fn preferred_receipt_type() -> ReceiptType {
    ReadReceiptsPrivacy::from_index(READ_RECEIPTS_PRIVACY.load(Ordering::Relaxed)).to_receipt_type()
}

fn default_true() -> bool {
    true
}

fn deserialize_or_true<'de, D>(deserializer: D) -> Result<bool, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(serde_json::from_value(value).unwrap_or(true))
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct UiZoom(pub f32);

impl UiZoom {
    pub const MIN: f32 = 0.25;
    pub const MAX: f32 = 3.00;
    pub const DEFAULT: f32 = 1.00;

    /// Step size for keyboard shortcuts.
    pub const STEP: f32 = 0.01;
    /// Step size for the app settings +/- buttons.
    pub const BUTTON_STEP: f32 = 0.05;

    /// Create a new zoom value that is properly clamped.
    pub fn new(value: f32) -> Self {
        let v = if value.is_finite() { value } else { Self::DEFAULT };
        Self(v.clamp(Self::MIN, Self::MAX))
    }

    pub fn multiplier(self) -> f64 {
        self.0 as f64
    }

    /// Returns whether this zoom value is within 0.001 of the default 100%.
    pub fn is_default(self) -> bool {
        (self.0 - Self::DEFAULT).abs() < 0.001
    }

    pub fn zoom_in_by(self, delta: f32) -> Self {
        Self::new(self.0 + delta)
    }

    pub fn zoom_out_by(self, delta: f32) -> Self {
        Self::new(self.0 - delta)
    }

    pub fn reset() -> Self {
        Self(Self::DEFAULT)
    }

    pub fn format_percent(self) -> String {
        let pct = self.0 * 100.0;
        let rounded = pct.round();
        if (pct - rounded).abs() < 0.05 {
            format!("{}%", rounded as i32)
        } else {
            format!("{:.1}%", pct)
        }
    }
}

impl Default for UiZoom {
    fn default() -> Self {
        Self(Self::DEFAULT)
    }
}

/// Actions emitted when an app-wide preference changes so other parts of the
/// app can react.
///
/// Note: the thumbnail max-height preference is *not* an action — it relies on
/// `cx.request_script_reapply()` to make every timeline re-populate its messages.
#[derive(Debug, Clone)]
pub enum AppPreferencesAction {
    ViewModeChanged(ViewModeOverride),
    AutoShowMediaChanged(AutoShowMedia),
    /// See [`AppPreferencesGlobal`] for which avatars are hidden now.
    HideAvatarsChanged,
    UiZoomChanged(UiZoom),
    ShowTypingNoticesChanged(bool),
    SendTypingNoticesChanged(bool),
    /// See [`AppPreferencesGlobal`] for the new room directories.
    RoomDirectoriesChanged,
    ShowInvitesInUnreadFiltersChanged(bool),
    ReadReceiptsPrivacyChanged(ReadReceiptsPrivacy),
    ShowSystemNotificationsChanged(bool),
    ShowNotificationContentChanged(bool),
    PushProviderChanged(Option<String>),
}

/// A `Cx` global mirror of the current [`AppPreferences`].
///
/// Kept in sync by the individual `on_*_changed` methods (and thus by
/// [`AppPreferences::broadcast_all`] at app-state restore). Widgets that
/// need to read a preference value at construction time — where
/// `scope.data` is not yet populated with `AppState` — can read it from
/// here via `cx.global::<AppPreferencesGlobal>()`.
#[derive(Default, Clone)]
pub struct AppPreferencesGlobal(pub AppPreferences);

/// The app's appearance preference, saved per device rather than per account.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Appearance {
    Light,
    Dark,
    #[default]
    Auto,
}

impl Appearance {
    pub fn from_index(index: usize) -> Self {
        match index {
            1 => Self::Light,
            2 => Self::Dark,
            _ => Self::Auto,
        }
    }
    pub fn to_index(self) -> usize {
        match self {
            Self::Auto => 0,
            Self::Light => 1,
            Self::Dark => 2,
        }
    }

    /// The theme to draw the app in. With no system preference, `Auto` is light.
    pub fn resolve(self, system_theme: Option<Theme>) -> Theme {
        match self {
            Self::Light => Theme::Light,
            Self::Dark => Theme::Dark,
            Self::Auto => system_theme.unwrap_or(Theme::Light),
        }
    }
}

/// A `Cx` global holding the current [`Appearance`].
#[derive(Clone, Copy, Default, Debug)]
pub struct AppearanceGlobal(pub Appearance);

/// Switches the whole app to the given appearance and saves it for future launches.
pub fn set_appearance(cx: &mut Cx, appearance: Appearance) {
    system_theme::apply(cx, |cx| {
        cx.global::<AppearanceGlobal>().0 = appearance;
        if appearance == Appearance::Auto {
            system_theme::refresh(cx);
        }
    });
    if let Err(e) = persistence::save_appearance(appearance) {
        error!("Failed to save appearance. Error: {e}");
    }
}
