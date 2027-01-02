//! The categories of the settings screen and the settings in each category,
//! which we use to search for settings and to link to a category or setting.

use makepad_widgets::*;

use crate::utils::MatchQuality;

/// The scheme and path that start every link to the settings screen, like `robrix://settings/appearance/theme`.
const SETTINGS_LINK_PREFIX: &str = "robrix://settings";

/// The categories that the settings screen groups its settings into, one after another,
/// which its sidebar lists like a table of contents.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SettingsCategory {
    #[default]
    Account,
    Appearance,
    AppBehavior,
    Messaging,
    Media,
    Notifications,
    Privacy,
    Rooms,
    Encryption,
    Wallet,
    About,
}

impl SettingsCategory {
    /// Every category, in the order they're shown in.
    pub const ALL: [SettingsCategory; 11] = [
        Self::Account,
        Self::Appearance,
        Self::AppBehavior,
        Self::Messaging,
        Self::Media,
        Self::Notifications,
        Self::Privacy,
        Self::Rooms,
        Self::Encryption,
        Self::Wallet,
        Self::About,
    ];

    /// Returns the categories that this build of Robrix shows, in the order they're shown in.
    pub fn available() -> impl Iterator<Item = SettingsCategory> {
        Self::ALL.into_iter().filter(|category| category.is_available())
    }

    /// Returns whether this build of Robrix shows this category.
    pub fn is_available(self) -> bool {
        self != Self::Wallet || cfg!(feature = "tsp")
    }

    /// The category's name, as shown above its settings and in the sidebar.
    pub fn title(self) -> &'static str {
        match self {
            Self::Account => "Account",
            Self::Appearance => "Appearance",
            Self::AppBehavior => "App Behavior",
            Self::Messaging => "Messaging",
            Self::Media => "Media",
            Self::Notifications => "Notifications",
            Self::Privacy => "Privacy",
            Self::Rooms => "Rooms",
            Self::Encryption => "Encryption",
            Self::Wallet => "TSP Wallet",
            Self::About => "Help & About",
        }
    }

    /// The part of a link that names this category, like `appearance` in `robrix://settings/appearance`.
    pub fn path(self) -> &'static str {
        match self {
            Self::Account => "account",
            Self::Appearance => "appearance",
            Self::AppBehavior => "app-behavior",
            Self::Messaging => "messaging",
            Self::Media => "media",
            Self::Notifications => "notifications",
            Self::Privacy => "privacy",
            Self::Rooms => "rooms",
            Self::Encryption => "encryption",
            Self::Wallet => "wallet",
            Self::About => "about",
        }
    }

    /// Returns the category with the given [`path`](Self::path), if this build of Robrix shows it.
    pub fn from_path(path: &str) -> Option<Self> {
        Self::available().find(|category| category.path().eq_ignore_ascii_case(path))
    }

    /// Other words that people might search for to find this category.
    fn keywords(self) -> &'static str {
        match self {
            Self::Account => "profile user me",
            Self::Appearance => "display look theme layout",
            Self::AppBehavior => "general system behaviour",
            Self::Messaging => "messages chat",
            Self::Media => "images pictures photos",
            Self::Notifications => "alerts",
            Self::Privacy => "",
            Self::Rooms => "",
            Self::Encryption => "security e2ee keys",
            Self::Wallet => "tsp",
            Self::About => "version help support",
        }
    }

    /// The ID of the view in the settings screen that holds this category's title and settings.
    pub fn view_id(self) -> LiveId {
        match self {
            Self::Account => live_id!(account_category),
            Self::Appearance => live_id!(appearance_category),
            Self::AppBehavior => live_id!(app_behavior_category),
            Self::Messaging => live_id!(messaging_category),
            Self::Media => live_id!(media_category),
            Self::Notifications => live_id!(notifications_category),
            Self::Privacy => live_id!(privacy_category),
            Self::Rooms => live_id!(rooms_category),
            Self::Encryption => live_id!(encryption_category),
            Self::Wallet => live_id!(wallet_category),
            Self::About => live_id!(about_category),
        }
    }

    /// The ID of this category's button in the sidebar, which scrolls to the category.
    pub fn sidebar_button_id(self) -> LiveId {
        match self {
            Self::Account => live_id!(account_button),
            Self::Appearance => live_id!(appearance_button),
            Self::AppBehavior => live_id!(app_behavior_button),
            Self::Messaging => live_id!(messaging_button),
            Self::Media => live_id!(media_button),
            Self::Notifications => live_id!(notifications_button),
            Self::Privacy => live_id!(privacy_button),
            Self::Rooms => live_id!(rooms_button),
            Self::Encryption => live_id!(encryption_button),
            Self::Wallet => live_id!(wallet_button),
            Self::About => live_id!(about_button),
        }
    }
}


/// Information about one setting, used to search for it and to show it to the user.
#[derive(Clone, Copy, Debug)]
pub struct SettingInfo {
    /// The category that this setting is in.
    pub category: SettingsCategory,
    /// The ID of the `SettingsItem` that holds this setting, which we scroll to and highlight.
    ///
    /// Closely related settings, like the buttons beside each other, can share one item.
    pub item_id: LiveId,
    /// The part of a link that names this setting, like `theme` in `robrix://settings/appearance/theme`.
    pub path: &'static str,
    /// The setting's name, as shown in search results.
    pub title: &'static str,
    /// The name of the group of settings that this one is in, which is shown above that group.
    pub group: &'static str,
    /// Other words that people might search for to find this setting.
    pub keywords: &'static str,
}

/// Defines [`SettingId`], with one variant for each setting in the given table.
macro_rules! define_settings {
    ($(
        $variant:ident => $category:ident, $item_id:ident, $path:literal, $title:literal, $group:literal, $keywords:literal;
    )*) => {
        /// The settings that can be searched for and linked to, one for each row in a settings category.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum SettingId {
            $( $variant, )*
        }

        impl SettingId {
            /// Every setting, in the order they're shown in.
            pub const ALL: &'static [SettingId] = &[ $( SettingId::$variant, )* ];

            /// Returns information about this setting.
            pub fn info(self) -> SettingInfo {
                match self {
                    $(
                        SettingId::$variant => SettingInfo {
                            category: SettingsCategory::$category,
                            item_id: live_id!($item_id),
                            path: $path,
                            title: $title,
                            group: $group,
                            keywords: $keywords,
                        },
                    )*
                }
            }
        }
    };
}

define_settings! {
    DeviceVerification => Account, device_verification_setting, "verification", "Device verification", "", "verify verified unverified device session encrypted messages cross signing recovery security key phrase";
    Avatar => Account, avatar_setting, "avatar", "Avatar", "Your Profile", "profile picture photo image upload delete remove";
    DisplayName => Account, display_name_setting, "display-name", "Display name", "Your Profile", "name nickname username rename";
    UserId => Account, user_id_setting, "user-id", "User ID", "Your Profile", "matrix id mxid username handle address copy";
    ManageAccount => Account, account_actions_setting, "manage-account", "Manage account", "Account management", "password email deactivate delete homeserver";
    LogOut => Account, account_actions_setting, "log-out", "Log out", "Account management", "logout sign out signout exit leave";
    DeleteAccount => Account, account_actions_setting, "delete-account", "Delete account", "Account management", "remove close deactivate erase homeserver";

    Theme => Appearance, theme_setting, "theme", "Theme", "Display", "appearance dark mode light mode night color colour system";
    ViewMode => Appearance, view_mode_setting, "view-mode", "View mode", "Display", "force desktop mobile wide narrow layout tablet phone";
    UiZoom => Appearance, ui_zoom_setting, "zoom", "UI zoom", "Display", "scale size bigger smaller larger font text size magnify";
    HighlightOnHover => Appearance, highlight_on_hover_setting, "highlight-on-hover", "Highlight items on hover", "Display", "mouse hovering hovers over highlighted highlighting background messages rooms list side panes";
    SimplerTextRendering => Appearance, text_rendering_setting, "text-rendering", "Simpler text rendering", "Display", "font text blurry sharp faster performance older devices";
    TimelineLayout => Appearance, timeline_layout_setting, "timeline-layout", "Layout of messages", "Timeline", "timeline speech bubbles bubble chat own my messages right left side align alignment view mode style";
    MaxTextWidth => Appearance, max_text_width_setting, "max-text-width", "Max width of text", "Timeline", "maximum line length limit unlimited wide narrow wrap column characters messages readability reading slider";
    ShowReadReceipts => Appearance, show_read_receipts_setting, "show-read-receipts", "Show who has read a message", "Timeline", "read receipts seen avatars";
    ShowTyping => Appearance, show_typing_notices_setting, "show-typing", "Show when others are typing", "Timeline", "typing indicator notices notifications";

    OpenAtStartup => AppBehavior, autostart_setting, "open-at-startup", "Open Robrix when your computer starts", "Automatic Startup", "autostart auto start automatically launch run at startup boot login log in";
    HideWindowOnLogin => AppBehavior, hide_window_on_login_setting, "hide-window-on-login", "Hide (minimize) app window on login", "Automatic Startup", "autostart start launch startup boot log in computer hidden minimized background system tray menu bar";
    KeepRunning => AppBehavior, keep_running_setting, "keep-running", "Keep running when closed", "Menu Bar / System Tray", "system tray menu bar dock icon close window quit exit background minimize";
    SingleColorIcon => AppBehavior, single_color_icon_setting, "single-color-icon", "Use a single-color icon", "Menu Bar / System Tray", "system tray menu bar icon logo color colour colored monochrome one black white template";
    HideTopBar => AppBehavior, hide_header_on_scroll_setting, "hide-top-bar", "Hide top bar while scrolling", "Scrolling", "header auto hide autohide";
    HideBottomBar => AppBehavior, hide_bottom_bars_on_scroll_setting, "hide-bottom-bar", "Fully hide bottom bar while scrolling", "Scrolling", "tab bar navigation bar auto hide autohide";
    MouseDragScrolling => AppBehavior, mouse_drag_scrolling_setting, "drag-to-scroll", "Click and drag to scroll", "Scrolling", "mouse drag scrolling trackpad";

    SendShortcut => Messaging, send_shortcut_setting, "send-shortcut", "Keyboard shortcut to send", "Sending", "enter ctrl cmd command control shift new line newline keyboard send";
    DoubleTap => Messaging, double_tap_setting, "double-tap", "Double-tap a message", "Gestures", "double click react reaction quick reaction reply edit gesture thumbs up";
    SwipeToReply => Messaging, swipe_setting, "swipe", "Swipe to reply or edit", "Gestures", "swipe left gesture reply edit";
    SyncRecentEmoji => Messaging, sync_recent_emoji_setting, "sync-recent-emoji", "Sync recent emoji", "Emoji", "emoji emojis recent reactions sync devices";
    EnlargeEmoji => Messaging, enlarge_emoji_setting, "big-emoji", "Make emoji-only messages bigger", "Emoji", "emoji large big size jumbo";

    AutoShowMedia => Media, auto_show_media_setting, "auto-show-media", "Automatically show media", "Media within Messages", "images pictures photos videos gifs stickers custom emoji data usage fetch download public private rooms";
    ThumbnailHeight => Media, thumbnail_height_setting, "thumbnail-height", "Maximum height of thumbnails", "Media within Messages", "image size thumbnails previews height pixels small medium large custom";
    LinkPreviews => Media, link_preview_style_setting, "link-previews", "Link previews", "Media within Messages", "url urls embeds cards links preview style compact large off";
    HideUserAvatars => Media, hide_user_avatars_setting, "hide-user-avatars", "Hide user avatars", "Avatars", "people profile pictures photos images";
    HideRoomAvatars => Media, hide_room_avatars_setting, "hide-room-avatars", "Hide room avatars", "Avatars", "pictures photos images";
    HideSpaceAvatars => Media, hide_space_avatars_setting, "hide-space-avatars", "Hide space avatars", "Avatars", "spaces pictures photos images";
    HideInviteAvatars => Media, hide_invite_avatars_setting, "hide-invite-avatars", "Hide avatars in invites", "Avatars", "invites invitations pictures photos images";
    AskWhereToSaveDownloads => Media, ask_where_to_save_downloads_setting, "ask-where-to-save", "Ask where to save each download", "Downloads", "save as file attachment name location prompt dialog picker";
    DownloadsFolder => Media, downloads_folder_setting, "downloads-folder", "Downloads folder", "Downloads", "save file attachment directory location path choose change";

    ShowNotifications => Notifications, show_notifications_setting, "show-notifications", "Show notifications", "This device", "notifications alerts system banners desktop push new messages";
    NotificationContent => Notifications, notification_content_setting, "notification-content", "Show message content in notifications", "This device", "notifications preview text privacy";
    PushNotifications => Notifications, push_notifications_setting, "push", "Push notifications", "This device", "push service provider background closed quit test unifiedpush ntfy firebase fcm apns";
    DirectMessages => Notifications, direct_messages_setting, "direct-messages", "Direct messages", "Default rules for your account", "dms people one-to-one chats notify notifications sound silent off";
    RoomMessages => Notifications, room_messages_setting, "room-messages", "Room messages", "Default rules for your account", "all messages rooms group chats notify notifications sound silent off";
    BotMessages => Notifications, bot_messages_setting, "bot-messages", "Bot messages", "Default rules for your account", "bots notices notify notifications off";
    Mentions => Notifications, mentions_setting, "mentions", "Mentions", "Default rules for your account", "mention replies reply name notify notifications sound silent off";
    RoomMentions => Notifications, room_mentions_setting, "room-mentions", "@room mentions", "Default rules for your account", "room everyone mention notify notifications sound silent off";
    InviteNotifications => Notifications, invites_setting, "invites", "Invites", "Default rules for your account", "invitations invite notify notifications sound silent off";
    Calls => Notifications, calls_setting, "calls", "Calls", "Default rules for your account", "call ring video voice notify notifications sound silent off";
    RoomUpgrades => Notifications, room_upgrades_setting, "room-upgrades", "Room upgrades", "Default rules for your account", "upgraded replaced tombstone new room version notify notifications sound silent off";
    Keywords => Notifications, keywords_setting, "keywords", "Keywords", "Default rules for your account", "keyword words highlight custom mention notify notifications sound silent off";

    ReadReceiptsPrivacy => Privacy, read_receipts_privacy_setting, "read-receipts", "Send read receipts", "Your activity", "read receipts seen private who can see";
    SendTypingNotices => Privacy, send_typing_notices_setting, "send-typing", "Let others see when you're typing", "Your activity", "typing indicator notices send";
    BlockedUsers => Privacy, blocked_users_setting, "blocked-users", "Blocked users", "Blocked users", "block unblock ignore ignored people spam";

    ShowLatestMessagePreview => Rooms, show_latest_message_preview_setting, "latest-message-preview", "Show preview of latest message", "Rooms list", "last recent messages previews snippet time timestamp hide compact layout";
    ShowInvitesInUnreads => Rooms, show_invites_in_unreads_setting, "invites-in-unreads", "Show invites under Unreads & Mentions", "Rooms list", "filters filter invites unread mentions";
    MarkAsRead => Rooms, mark_as_read_setting, "mark-as-read", "Mark a room as read", "Rooms list", "read unread mark viewing manually";
    BackgroundLoading => Rooms, background_loading_setting, "background-loading", "Load older messages in the background", "Room history", "back pagination history data unread count";
    RoomDirectories => Rooms, room_directories_setting, "room-directories", "Room directories", "Room directories", "servers search public rooms explore directory";

    MessageShields => Encryption, message_shields_setting, "message-shields", "Show warning shields on messages", "Warnings", "shield shields warnings unverified unencrypted authenticity security";
    KeyBackup => Encryption, key_backup_setting, "key-backup", "Key backup & recovery", "Key backup & recovery", "recovery security key backup secure storage passphrase restore history verify";
    ResetIdentity => Encryption, reset_identity_setting, "reset-identity", "Reset encryption identity", "Encryption identity", "reset cross signing identity keys lost recovery key";

    WalletIdentity => Wallet, tsp_identity_setting, "identity", "Active identity", "Identity", "tsp did identity republish copy";
    Wallets => Wallet, tsp_wallets_setting, "wallets", "Wallets", "Wallets", "tsp wallet create import did";

    Version => About, version_setting, "version", "Version info", "Version", "version build sdk testflight copy";
    PrivacyPolicy => About, privacy_policy_setting, "privacy-policy", "Privacy policy", "Privacy & legal", "legal data";
    TermsOfUse => About, privacy_policy_setting, "terms-of-use", "Terms of use", "Privacy & legal", "legal terms conditions rules service";
    ProjectLinks => About, project_links_setting, "project", "Homepage, source code and issues", "Project & support", "homepage website github source code report issue bug feedback help support";
    ClearCache => About, clear_cache_setting, "clear-cache", "Clear cache and reload", "Troubleshooting", "cache reset reload troubleshoot problems fix broken";
}

impl SettingId {
    /// Returns the setting with the given [`path`](SettingInfo::path), preferring one in the given category.
    fn from_path(path: &str, category: Option<SettingsCategory>) -> Option<Self> {
        let mut matches = Self::ALL.iter().copied()
            .filter(|setting| setting.info().category.is_available() && setting.info().path.eq_ignore_ascii_case(path));
        let first = matches.next()?;
        Some(
            std::iter::once(first).chain(matches)
                .find(|setting| Some(setting.info().category) == category)
                .unwrap_or(first)
        )
    }
}


/// A category of the settings screen, or one setting in a category, to show to the user.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsTarget {
    Category(SettingsCategory),
    Setting(SettingId),
}

impl SettingsTarget {
    /// Returns the category that this target is (or is in).
    pub fn category(self) -> SettingsCategory {
        match self {
            Self::Category(category) => category,
            Self::Setting(setting) => setting.info().category,
        }
    }

    /// Returns a link to this category or setting, like `robrix://settings/appearance/theme`.
    pub fn link(self) -> String {
        match self {
            Self::Category(category) => format!("{SETTINGS_LINK_PREFIX}/{}", category.path()),
            Self::Setting(setting) => {
                let info = setting.info();
                format!("{SETTINGS_LINK_PREFIX}/{}/{}", info.category.path(), info.path)
            }
        }
    }
}

/// If the given URL links to the settings screen, returns the category or setting that it links to.
///
/// Returns `None` if this isn't a link to the settings screen at all,
/// or `Some(None)` if it links to the settings screen but not to any known category or setting,
/// like `robrix://settings`.
///
/// A link names a category and then optionally a setting in that category,
/// like `robrix://settings/appearance` or `robrix://settings/appearance/theme`.
pub fn parse_settings_link(url: &str) -> Option<Option<SettingsTarget>> {
    let prefix = url.get(..SETTINGS_LINK_PREFIX.len())?;
    if !prefix.eq_ignore_ascii_case(SETTINGS_LINK_PREFIX) {
        return None;
    }
    let rest = &url[SETTINGS_LINK_PREFIX.len()..];
    // Ignore any query or fragment.
    let path = rest.split(['?', '#']).next().unwrap_or_default();
    // This must be the end of the prefix's last path segment, not something like `robrix://settingsfoo`.
    if !path.is_empty() && !path.starts_with('/') {
        return None;
    }
    let mut segments = path.split('/').filter(|segment| !segment.is_empty());
    let category_path = segments.next();
    let setting_path = segments.next();

    let category = category_path.and_then(SettingsCategory::from_path);
    let setting = setting_path.and_then(|path| SettingId::from_path(path, category));
    Some(match (category, setting) {
        (_, Some(setting)) => Some(SettingsTarget::Setting(setting)),
        (Some(category), None) => Some(SettingsTarget::Category(category)),
        (None, None) => None,
    })
}


/// One result of searching the settings, ordered from the best to the worst match.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SearchResult {
    pub target: SettingsTarget,
    score: f32,
}

/// Words too common to help find a setting, which we ignore unless the query is nothing but these.
const STOP_WORDS: &[&str] = &[
    "a", "an", "and", "are", "can", "do", "for", "how", "i", "in", "is", "it",
    "me", "my", "of", "on", "or", "the", "to", "what", "when", "where", "with",
];

/// How much a match in a category or setting's title counts, versus a match in its other words.
const TITLE_WEIGHT: f32 = 1.0;
const OTHER_WEIGHT: f32 = 0.7;

/// Searches the available categories and settings for the given query, returning the matches from best to worst.
///
/// Every word in the query must match a word in a category or setting's title or its other searchable words,
/// either exactly, as the start of a word, inside a longer word, or with a typo or two.
///
/// `is_shown` says whether a setting is shown at all: some depend on the platform or the device's state.
pub fn search(query: &str, is_shown: impl Fn(SettingId) -> bool) -> Vec<SearchResult> {
    let mut query_words = words(query);
    if query_words.iter().any(|word| !STOP_WORDS.contains(&word.as_str())) {
        query_words.retain(|word| !STOP_WORDS.contains(&word.as_str()));
    }
    if query_words.is_empty() {
        return Vec::new();
    }
    let query_text = query_words.join(" ");

    let mut results = Vec::new();
    for category in SettingsCategory::available() {
        let fields = [(category.title(), TITLE_WEIGHT), (category.keywords(), OTHER_WEIGHT)];
        // A category only counts if the query clearly names it, not if it's merely a typo away from it.
        if let Some(score) = score(&query_words, &query_text, &fields)
            && score >= 0.5
        {
            // A category that the query names is a better result than any one setting in it.
            results.push(SearchResult { target: SettingsTarget::Category(category), score: score + 0.25 });
        }
    }
    for &setting in SettingId::ALL {
        let info = setting.info();
        if !info.category.is_available() || !is_shown(setting) {
            continue;
        }
        let fields = [
            (info.title, TITLE_WEIGHT),
            (info.group, OTHER_WEIGHT),
            (info.category.title(), OTHER_WEIGHT),
            (info.keywords, OTHER_WEIGHT),
        ];
        if let Some(score) = score(&query_words, &query_text, &fields) {
            results.push(SearchResult { target: SettingsTarget::Setting(setting), score });
        }
    }
    // A stable sort keeps equally good matches in the order they're shown in.
    results.sort_by(|a, b| b.score.total_cmp(&a.score));
    results
}

/// Returns how well the given query words match the given fields (texts and how much each counts),
/// or `None` if any query word doesn't match.
fn score(query_words: &[String], query_text: &str, fields: &[(&str, f32)]) -> Option<f32> {
    let field_words: Vec<(String, f32)> = fields.iter()
        .flat_map(|(text, weight)| words(text).into_iter().map(move |word| (word, *weight)))
        .collect();

    let mut total = 0.0;
    for query_word in query_words {
        let best = field_words.iter()
            .map(|(word, weight)| word_match_score(query_word, word) * weight)
            .fold(0.0_f32, f32::max);
        if best == 0.0 {
            return None;
        }
        total += best;
    }
    let mut score = total / query_words.len() as f32;
    // Favor titles that start with what was typed, like "Theme" for "the" or "Hide user avatars" for "hide u".
    if let Some((title, _)) = fields.first()
        && words(title).join(" ").starts_with(query_text)
    {
        score += 0.5;
    }
    Some(score)
}

/// Returns how well one query word matches one word of a category or setting, from 0 (not at all) to 1 (exactly).
fn word_match_score(query: &str, word: &str) -> f32 {
    match MatchQuality::of(word, query) {
        MatchQuality::Exact => return 1.0,
        MatchQuality::Prefix => return 0.9,
        // A short query inside a longer word, like "at" in "theme", is more likely a coincidence than what they meant.
        MatchQuality::Substring if query.chars().count() >= 3 => return 0.6,
        _ => {}
    }
    let query: Vec<char> = query.chars().collect();
    let word: Vec<char> = word.chars().collect();
    let allowed_typos = match query.len() {
        0..=3 => 0,
        4..=7 => 1,
        _ => 2,
    };
    if allowed_typos > 0 && prefix_edit_distance(&query, &word) <= allowed_typos {
        return 0.5;
    }
    if query.len() >= 3 && query.first() == word.first() && is_subsequence(&query, &word) {
        return 0.3;
    }
    0.0
}

/// Returns the fewest single-character edits (inserting, deleting or changing a character,
/// or swapping two neighboring ones) that turn `query` into the start of `word`.
fn prefix_edit_distance(query: &[char], word: &[char]) -> usize {
    // Each row holds the distances from the first `i` query characters to each start of `word`.
    let mut row_before_last = vec![0; word.len() + 1];
    let mut last_row: Vec<usize> = (0..=word.len()).collect();
    let mut row = vec![0; word.len() + 1];
    for i in 1..=query.len() {
        row[0] = i;
        for j in 1..=word.len() {
            let change_cost = usize::from(query[i - 1] != word[j - 1]);
            let mut distance = (last_row[j] + 1)
                .min(row[j - 1] + 1)
                .min(last_row[j - 1] + change_cost);
            if i > 1 && j > 1 && query[i - 1] == word[j - 2] && query[i - 2] == word[j - 1] {
                distance = distance.min(row_before_last[j - 2] + 1);
            }
            row[j] = distance;
        }
        std::mem::swap(&mut row_before_last, &mut last_row);
        std::mem::swap(&mut last_row, &mut row);
    }
    last_row.into_iter().min().unwrap_or(query.len())
}

/// Returns whether all of `query`'s characters appear in `word` in the same order.
fn is_subsequence(query: &[char], word: &[char]) -> bool {
    let mut word_chars = word.iter();
    query.iter().all(|query_char| word_chars.any(|word_char| word_char == query_char))
}

/// Splits the given text into lowercase words, dropping apostrophes and splitting at any other punctuation.
fn words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric() && c != '\'' && c != '’')
        .map(|word| word.chars().filter(|c| *c != '\'' && *c != '’').flat_map(char::to_lowercase).collect::<String>())
        .filter(|word| !word.is_empty())
        .collect()
}
