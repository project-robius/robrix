//! The Media category of the settings screen: when to show media, thumbnail sizes, link previews, avatars, and downloads.

use makepad_widgets::*;

use crate::{
    app::AppState,
    settings::{is_settings_screen_shown, select_radio, set_input_enabled, set_toggle_enabled, update_toggle_description, app_preferences::{AppPreferences, AppPreferencesGlobal, AutoShowMedia, LinkPreviewStyle, ThumbnailMaxHeight}, media_preview_config::{MediaPreviewConfigAction, set_auto_show_media, set_hide_invite_avatars}},
    shared::{attachment_download::{DownloadsFolderAction, choose_downloads_folder}, icon_button::set_icon_button_enabled, popup_list::{enqueue_popup_notification, PopupKind}},
};

const AUTO_SHOW_MEDIA_DESC_ALWAYS: &str =
    "Currently: media is fetched and shown automatically in all rooms.";
const AUTO_SHOW_MEDIA_DESC_IN_PRIVATE_ROOMS: &str =
    "Currently: media is only fetched and shown automatically in private rooms. In public rooms, tap/click on media to show it.";
const AUTO_SHOW_MEDIA_DESC_NEVER: &str =
    "Currently: media is never fetched and shown automatically in any room. You must tap/click on media to show it.";

/// The radio buttons of each [`AutoShowMedia`] choice, in the order of its indexes.
const AUTO_SHOW_MEDIA_RADIOS: &[&[LiveId]] = ids_array!(auto_show_media_always_radio, auto_show_media_private_rooms_radio, auto_show_media_never_radio);

const HIDE_INVITE_AVATARS_DESC_ON: &str =
    "Currently: avatars in invites are never fetched nor shown automatically.";
const HIDE_INVITE_AVATARS_DESC_OFF: &str =
    "Currently: avatars in invites are fetched and shown automatically (unless the above Avatar settings hide them).";
const HIDE_INVITE_AVATARS_DESC_DISABLED: &str =
    "Currently: the Avatar settings above already hide all avatars.";

const LINK_PREVIEW_STYLE_DESC_AUTOMATIC: &str =
    "Currently: a link's image goes beside its text, or above it if there isn't enough room.<br>Links to images and GIFs show a bigger image.";
const LINK_PREVIEW_STYLE_DESC_COMPACT: &str =
    "Currently: a link's image always goes beside its text.";
const LINK_PREVIEW_STYLE_DESC_LARGE: &str =
    "Currently: a link's image always goes above its text.<br>Links to images and GIFs show a bigger image.";
const LINK_PREVIEW_STYLE_DESC_OFF: &str =
    "Currently: links in messages don't fetch or show previews.";

/// The descriptions of the toggle for asking where to save each download, when it's on and off.
#[cfg(any(target_os = "ios", target_os = "android"))]
const ASK_WHERE_TO_SAVE_DOWNLOADS_DESC: (&str, &str) = (
    "Currently: you choose the file name and location of each download.<br>Long-press a download button to save the file straight to the folder below.",
    "Currently: downloads go straight to the folder below.<br>Long-press a download button to choose its file name and location.",
);
#[cfg(target_os = "macos")]
const ASK_WHERE_TO_SAVE_DOWNLOADS_DESC: (&str, &str) = (
    "Currently: you choose the file name and location of each download.<br>Option⌥ + click on a download button to save the file straight to the folder below.",
    "Currently: downloads go straight to the folder below.<br>Option⌥ + click on a download button to choose its file name and location.",
);
#[cfg(not(any(target_vendor = "apple", target_os = "android")))]
const ASK_WHERE_TO_SAVE_DOWNLOADS_DESC: (&str, &str) = (
    "Currently: you choose the file name and location of each download.<br>Alt + click on a download button to save the file straight to the folder below.",
    "Currently: downloads go straight to the folder below.<br>Alt + click on a download button to choose its file name and location.",
);

const DEFAULT_CUSTOM_THUMB_HEIGHT: u32 = 300;

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    mod.widgets.MediaSettings = #(MediaSettings::register_widget(vm)) {
        width: Fill, height: Fit
        flow: Down,
        reset_button_icon_color: (COLOR_TEXT)
        reset_button_icon_color_disabled: (COLOR_FG_DISABLED)

        mod.widgets.SettingsGroupTitle { text: "Media within Messages" }
        mod.widgets.SettingsGroupDescription {
            body: "Media includes images, stickers, GIFs, custom emoji, and more."
        }
        mod.widgets.SettingsCard {
            auto_show_media_setting := mod.widgets.SettingsItem {
                mod.widgets.SettingsItemLabel {
                    margin: Inset{top: 8, bottom: 5}
                    text: "Automatically fetch and show media:"
                }
                View {
                    width: Fill, height: Fit
                    flow: Down,
                    margin: Inset{bottom: 4},
                    spacing: 4,

                    auto_show_media_always_radio := mod.widgets.RobrixSettingsRadioButton {
                        text: "Always, in all rooms (default)"
                    }
                    auto_show_media_private_rooms_radio := mod.widgets.RobrixSettingsRadioButton {
                        text: "Only in private rooms"
                    }
                    auto_show_media_never_radio := mod.widgets.RobrixSettingsRadioButton {
                        text: "Never (reduces data usage)"
                    }
                }
                auto_show_media_description := mod.widgets.SettingsItemDescription {
                    body: "" // set dynamically, see `AUTO_SHOW_MEDIA_DESC_*`
                }
            }

            thumbnail_height_setting := mod.widgets.SettingsItem {
                mod.widgets.SettingsItemLabel {
                    margin: Inset{top: 8, bottom: 5}
                    text: "Maximum height of thumbnails & previews:"
                }
                View {
                    width: Fill, height: Fit
                    flow: Down,
                    margin: Inset{bottom: 4},
                    spacing: 4,

                    thumb_small_radio := mod.widgets.RobrixSettingsRadioButton {
                        text: "Small (200 pixels)"
                    }

                    thumb_medium_radio := mod.widgets.RobrixSettingsRadioButton {
                        text: "Medium (300 pixels, default)"
                    }

                    thumb_large_radio := mod.widgets.RobrixSettingsRadioButton {
                        text: "Large (400 pixels)"
                    }

                    View {
                        width: Fill, height: Fit
                        flow: Flow.Right{wrap: true, row_align: RowAlign.Center},
                        spacing: 6,

                        thumb_custom_radio := mod.widgets.RobrixSettingsRadioButton {
                            text: "Custom:"
                        }

                        // Read-only by default, enabled when `thumb_custom_radio` is selected.
                        thumb_custom_input := RobrixTextInput {
                            width: 60, height: Fit
                            padding: Inset{left: 8, right: 8, top: 5, bottom: 5}
                            empty_text: "300"
                            autocapitalize: None,
                            autocorrect: Disabled,
                            is_read_only: true
                            // Starts out disabled because it's read-only by default.
                            animator +: { disabled: { default: @on } }
                        }

                        Label {
                            width: Fit, height: Fit
                            draw_text +: {
                                color: (MESSAGE_TEXT_COLOR),
                                text_style: MESSAGE_TEXT_STYLE { font_size: 11 },
                            }
                            text: "pixels"
                        }
                    }
                }
            }

            link_preview_style_setting := mod.widgets.SettingsItem {
                mod.widgets.SettingsRow {
                    mod.widgets.SettingsRowLabel { text: "Link previews:" }
                    link_preview_style_dropdown := mod.widgets.RobrixSettingsDropDown {
                        width: "min(220px, 100%)",
                        labels: ["Automatic (default)", "Compact", "Large", "Off"]
                        selected_item: 0
                    }
                }
                link_preview_style_description := mod.widgets.SettingsItemDescription {
                    body: "" // set dynamically, see `LINK_PREVIEW_STYLE_DESC_*`
                }
            }
        }

        mod.widgets.SettingsGroupTitle { text: "Avatars" }
        mod.widgets.SettingsCard {
            hide_user_avatars_setting := mod.widgets.SettingsItem {
                hide_user_avatars_toggle := mod.widgets.RobrixSettingsToggle {
                    active: false,
                    text: "Hide user avatars"
                }
            }
            hide_room_avatars_setting := mod.widgets.SettingsItem {
                hide_room_avatars_toggle := mod.widgets.RobrixSettingsToggle {
                    active: false,
                    text: "Hide room avatars"
                }
            }
            hide_space_avatars_setting := mod.widgets.SettingsItem {
                hide_space_avatars_toggle := mod.widgets.RobrixSettingsToggle {
                    active: false,
                    text: "Hide space avatars"
                }
            }
            // Disabled while all of the toggles above are on.
            hide_invite_avatars_setting := mod.widgets.SettingsItem {
                hide_invite_avatars_toggle := mod.widgets.RobrixSettingsToggle {
                    active: false,
                    text: "Hide user and room avatars for invites"
                }
                hide_invite_avatars_description := mod.widgets.SettingsSectionDescription {
                    body: "" // set dynamically, see `HIDE_INVITE_AVATARS_DESC_*`
                }
            }
        }

        mod.widgets.SettingsGroupTitle { text: "Downloads" }
        mod.widgets.SettingsCard {
            ask_where_to_save_downloads_setting := mod.widgets.SettingsItem {
                ask_where_to_save_downloads_toggle := mod.widgets.RobrixSettingsToggle {
                    active: false,
                    text: "Ask where to save each download"
                }
                ask_where_to_save_downloads_description := mod.widgets.SettingsSectionDescription {
                    body: "" // set dynamically, see `ASK_WHERE_TO_SAVE_DOWNLOADS_DESC`
                }
            }

            downloads_folder_setting := mod.widgets.SettingsItem {
                padding: Inset{left: 16.5, right: 16.5, top: 4, bottom: 11.5}
                mod.widgets.SettingsItemLabel {
                    margin: Inset{top: 8, bottom: 5}
                    text: "Downloads folder:"
                }
                downloads_folder_description := mod.widgets.SettingsItemDescription {
                    body: "" // set dynamically, see `update_downloads_folder`
                }
                View {
                    width: Fill, height: Fit
                    flow: Flow.Right{wrap: true},
                    align: Align{y: 0.5},
                    spacing: 15,
                    wrap_spacing: 2

                    choose_downloads_folder_button := RobrixIconButton {
                        min_height: mod.widgets.SETTINGS_BUTTON_HEIGHT,
                        padding: Inset{top: 10, bottom: 10, left: 12, right: 15}
                        margin: Inset{top: 5, bottom: 5}
                        draw_icon.svg: (ICON_FOLDER)
                        icon_walk: Walk{width: 16, height: 16}
                        text: "Choose Folder"
                    }
                    // Disabled while there's nothing to reset.
                    reset_downloads_folder_button := RobrixNeutralIconButton {
                        min_height: mod.widgets.SETTINGS_BUTTON_HEIGHT,
                        padding: Inset{top: 10, bottom: 10, left: 12, right: 15}
                        margin: Inset{top: 5, bottom: 5}
                        draw_icon.svg: (ICON_DOWNLOAD)
                        icon_walk: Walk{width: 16, height: 16}
                        text: "Use Downloads"
                    }
                }
            }
        }
    }
}


/// The Media category of the settings screen.
#[derive(Script, Widget)]
pub struct MediaSettings {
    #[deref] view: View,
    #[live] reset_button_icon_color: Vec4f,
    #[live] reset_button_icon_color_disabled: Vec4f,
}

impl ScriptHook for MediaSettings {
    fn on_after_apply(
        &mut self,
        vm: &mut ScriptVm,
        apply: &Apply,
        _scope: &mut Scope,
        _value: ScriptValue,
    ) {
        // See `AppearanceSettings::on_after_apply()`.
        if !apply.is_script_reapply() {
            return;
        }
        vm.with_cx_mut(|cx| {
            let prefs = cx.global::<AppPreferencesGlobal>().0.clone();
            Self::populate_safe(cx, &self.view, &prefs);
            self.update_downloads_folder(cx, &prefs);
        });
    }
}

impl Widget for MediaSettings {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        if let Event::Actions(actions) = event {
            self.handle_actions(cx, actions, scope);
        }
        self.view.handle_event(cx, event, scope);
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        self.view.draw_walk(cx, scope, walk)
    }
}

impl MediaSettings {
    fn handle_actions(&mut self, cx: &mut Cx, actions: &Actions, scope: &mut Scope) {
        let is_shown = is_settings_screen_shown(scope);
        let app_state = scope.data.get_mut::<AppState>().unwrap();

        if is_shown && let Some(index) = self.view.radio_button_set(cx, AUTO_SHOW_MEDIA_RADIOS).selected(cx, actions) {
            let new_auto_show_media = AutoShowMedia::from_index(index);
            if new_auto_show_media != app_state.app_prefs.auto_show_media {
                set_auto_show_media(cx, app_state, new_auto_show_media);
                Self::update_auto_show_media_description(cx, &self.view, new_auto_show_media);
                enqueue_popup_notification(
                    "Updated image visibility.",
                    PopupKind::Success,
                    Some(3.0),
                );
            }
        }

        let prefs = &mut app_state.app_prefs;
        let mut is_avatar_visibility_changed = false;
        for (toggle, is_hidden) in [
            (ids!(hide_user_avatars_toggle), &mut prefs.hide_user_avatars),
            (ids!(hide_room_avatars_toggle), &mut prefs.hide_room_avatars),
            (ids!(hide_space_avatars_toggle), &mut prefs.hide_space_avatars),
        ] {
            if is_shown
                && let Some(hide) = self.view.check_box(cx, toggle).changed(actions)
                && hide != *is_hidden
            {
                *is_hidden = hide;
                is_avatar_visibility_changed = true;
            }
        }
        if is_avatar_visibility_changed {
            prefs.on_hide_avatars_changed(cx);
            set_toggle_enabled(cx, &self.view, ids!(hide_invite_avatars_setting), ids!(hide_invite_avatars_toggle), !prefs.hides_all_avatars(), Animate::Yes);
            Self::update_hide_invite_avatars_description(cx, &self.view, prefs);
            enqueue_popup_notification(
                "Updated avatar visibility.",
                PopupKind::Success,
                Some(3.0),
            );
        }

        if is_shown
            && let Some(hide) = self.view.check_box(cx, ids!(hide_invite_avatars_toggle)).changed(actions)
            && hide != app_state.app_prefs.hide_invite_avatars
        {
            set_hide_invite_avatars(cx, app_state, hide);
            Self::update_hide_invite_avatars_description(cx, &self.view, &app_state.app_prefs);
            enqueue_popup_notification(
                "Updated the visibility of avatars in invites.",
                PopupKind::Success,
                Some(3.0),
            );
        }

        // The user can also change these in their other clients.
        if actions.iter().any(|action| matches!(action.downcast_ref(), Some(MediaPreviewConfigAction::Updated { .. }))) {
            let prefs = &app_state.app_prefs;
            select_radio(cx, &self.view, AUTO_SHOW_MEDIA_RADIOS, prefs.auto_show_media.to_index(), Animate::Yes);
            Self::update_auto_show_media_description(cx, &self.view, prefs.auto_show_media);
            self.view.check_box(cx, ids!(hide_invite_avatars_toggle))
                .set_active(cx, prefs.hide_invite_avatars, Animate::Yes);
            Self::update_hide_invite_avatars_description(cx, &self.view, prefs);
        }

        let custom_input = self.view.text_input(cx, ids!(thumb_custom_input));
        if is_shown
            && let Some(selected) = self.view.radio_button_set(cx, ids_array!(
                thumb_small_radio,
                thumb_medium_radio,
                thumb_large_radio,
                thumb_custom_radio,
            )).selected(cx, actions)
        {
            let existing_custom = match app_state.app_prefs.thumbnail_max_height {
                ThumbnailMaxHeight::Custom(v) => Some(v),
                _ => parse_custom_thumb_height(&custom_input.text()),
            };
            let new_thumb = match selected {
                0 => ThumbnailMaxHeight::Small,
                1 => ThumbnailMaxHeight::Medium,
                2 => ThumbnailMaxHeight::Large,
                3 => ThumbnailMaxHeight::Custom(existing_custom.unwrap_or(DEFAULT_CUSTOM_THUMB_HEIGHT)),
                _ => ThumbnailMaxHeight::default(),
            };
            let custom_now = matches!(new_thumb, ThumbnailMaxHeight::Custom(_));
            set_input_enabled(cx, &self.view, ids!(thumb_custom_input), custom_now, Animate::Yes);
            if new_thumb != app_state.app_prefs.thumbnail_max_height {
                app_state.app_prefs.thumbnail_max_height = new_thumb;
                app_state.app_prefs.on_thumbnail_max_height_changed(cx);
                enqueue_popup_notification(
                    "Updated max image thumbnail height.",
                    PopupKind::Success,
                    Some(3.0),
                );
            }
            // If Custom is now selected, reflect the current value in the input.
            if let ThumbnailMaxHeight::Custom(v) = new_thumb {
                custom_input.set_text(cx, &v.to_string());
            }
        }

        if is_shown && let Some(index) = self.view.drop_down2(cx, ids!(link_preview_style_dropdown)).changed(actions) {
            let new_style = LinkPreviewStyle::from_index(index);
            if new_style != app_state.app_prefs.link_preview_style {
                app_state.app_prefs.link_preview_style = new_style;
                Self::update_link_preview_style_description(cx, &self.view, new_style);
                app_state.app_prefs.on_link_preview_style_changed(cx);
                enqueue_popup_notification(
                    "Updated link preview style.",
                    PopupKind::Success,
                    Some(3.0),
                );
            }
        }

        let prefs = &mut app_state.app_prefs;
        if is_shown
            && let Some(ask) = self.view.check_box(cx, ids!(ask_where_to_save_downloads_toggle)).changed(actions)
            && ask != prefs.ask_where_to_save_downloads
        {
            prefs.ask_where_to_save_downloads = ask;
            prefs.on_ask_where_to_save_downloads_changed(cx);
            update_toggle_description(cx, &self.view, ids!(ask_where_to_save_downloads_description), ask, ASK_WHERE_TO_SAVE_DOWNLOADS_DESC);
            enqueue_popup_notification(
                "Updated how downloads are saved.",
                PopupKind::Success,
                Some(3.0),
            );
        }
        if self.view.button(cx, ids!(choose_downloads_folder_button)).clicked(actions) {
            choose_downloads_folder(prefs.downloads_folder.clone());
        }
        if self.view.button(cx, ids!(reset_downloads_folder_button)).clicked(actions) {
            prefs.downloads_folder = None;
            prefs.on_downloads_folder_changed(cx);
            self.update_downloads_folder(cx, prefs);
            enqueue_popup_notification("Updated downloads folder.", PopupKind::Success, Some(3.0));
        }
        // The app itself handles this action by changing the preference.
        if actions.iter().any(|action| action.downcast_ref::<DownloadsFolderAction>().is_some()) {
            self.update_downloads_folder(cx, prefs);
        }

        // Only process the custom thumbnail input when the user presses Enter
        // or moves key focus away from the input, not on every keypress.
        if custom_input.returned(actions).is_some() || custom_input.key_focus_lost(actions) {
            let custom_selected = matches!(
                app_state.app_prefs.thumbnail_max_height,
                ThumbnailMaxHeight::Custom(_)
            );
            if custom_selected {
                let text = custom_input.text();
                match parse_custom_thumb_height(&text) {
                    Some(v) => {
                        let new_thumb = ThumbnailMaxHeight::Custom(v);
                        if new_thumb != app_state.app_prefs.thumbnail_max_height {
                            app_state.app_prefs.thumbnail_max_height = new_thumb;
                            app_state.app_prefs.on_thumbnail_max_height_changed(cx);
                            enqueue_popup_notification(
                                "Updated max image thumbnail height.",
                                PopupKind::Success,
                                Some(3.0),
                            );
                        }
                    }
                    None if !text.trim().is_empty() => {
                        enqueue_popup_notification(
                            "Custom thumbnail height must be a positive whole number.",
                            PopupKind::Error,
                            Some(4.0),
                        );
                    }
                    None => { /* empty: leave the preference unchanged */ }
                }
            }
        }
    }

    /// Populates the widget from the given prefs. Called on initial open
    /// or when fresh prefs arrive.
    ///
    /// Don't call from `Event::ScriptReapply`; see [`Self::populate_safe`].
    pub fn populate(&mut self, cx: &mut Cx, prefs: &AppPreferences) {
        Self::populate_safe(cx, &self.view, prefs);

        // These use `set_active(Animate::No)`, which would panic from `on_after_apply`.
        select_radio(cx, &self.view, AUTO_SHOW_MEDIA_RADIOS, prefs.auto_show_media.to_index(), Animate::No);
        self.view.check_box(cx, ids!(hide_user_avatars_toggle))
            .set_active(cx, prefs.hide_user_avatars, Animate::No);
        self.view.check_box(cx, ids!(hide_room_avatars_toggle))
            .set_active(cx, prefs.hide_room_avatars, Animate::No);
        self.view.check_box(cx, ids!(hide_space_avatars_toggle))
            .set_active(cx, prefs.hide_space_avatars, Animate::No);
        self.view.check_box(cx, ids!(hide_invite_avatars_toggle))
            .set_active(cx, prefs.hide_invite_avatars, Animate::No);
        self.view.check_box(cx, ids!(ask_where_to_save_downloads_toggle))
            .set_active(cx, prefs.ask_where_to_save_downloads, Animate::No);
        self.update_downloads_folder(cx, prefs);

        let (small, medium, large, custom, custom_text) = match prefs.thumbnail_max_height {
            ThumbnailMaxHeight::Small => (true, false, false, false, String::new()),
            ThumbnailMaxHeight::Medium => (false, true, false, false, String::new()),
            ThumbnailMaxHeight::Large => (false, false, true, false, String::new()),
            ThumbnailMaxHeight::Custom(v) => (false, false, false, true, v.to_string()),
        };
        self.view.radio_button(cx, ids!(thumb_small_radio)).set_active(cx, small, Animate::No);
        self.view.radio_button(cx, ids!(thumb_medium_radio)).set_active(cx, medium, Animate::No);
        self.view.radio_button(cx, ids!(thumb_large_radio)).set_active(cx, large, Animate::No);
        self.view.radio_button(cx, ids!(thumb_custom_radio)).set_active(cx, custom, Animate::No);

        // Only write `thumb_custom_input`'s text on initial populate.
        // `on_after_apply` leaves it alone so in-progress edits survive.
        self.view.text_input(cx, ids!(thumb_custom_input)).set_text(cx, &custom_text);
    }

    /// Re-populated fields set by code, for use after an apply action reset things to DSL defaults.
    ///
    /// This is safe to call from `on_after_apply` inside `vm.with_cx_mut`.
    fn populate_safe(cx: &mut Cx, view: &View, prefs: &AppPreferences) {
        view.drop_down2(cx, ids!(link_preview_style_dropdown))
            .set_selected_item(cx, prefs.link_preview_style.to_index());
        Self::update_link_preview_style_description(cx, view, prefs.link_preview_style);
        Self::update_auto_show_media_description(cx, view, prefs.auto_show_media);
        set_toggle_enabled(cx, view, ids!(hide_invite_avatars_setting), ids!(hide_invite_avatars_toggle), !prefs.hides_all_avatars(), Animate::No);
        Self::update_hide_invite_avatars_description(cx, view, prefs);
        update_toggle_description(cx, view, ids!(ask_where_to_save_downloads_description), prefs.ask_where_to_save_downloads, ASK_WHERE_TO_SAVE_DOWNLOADS_DESC);

        let custom_active = matches!(prefs.thumbnail_max_height, ThumbnailMaxHeight::Custom(_));
        set_input_enabled(cx, view, ids!(thumb_custom_input), custom_active, Animate::No);
    }

    fn update_auto_show_media_description(cx: &mut Cx, view: &View, auto_show_media: AutoShowMedia) {
        let text = match auto_show_media {
            AutoShowMedia::Always => AUTO_SHOW_MEDIA_DESC_ALWAYS,
            AutoShowMedia::InPrivateRooms => AUTO_SHOW_MEDIA_DESC_IN_PRIVATE_ROOMS,
            AutoShowMedia::Never => AUTO_SHOW_MEDIA_DESC_NEVER,
        };
        view.html(cx, ids!(auto_show_media_description)).set_text(cx, text);
    }

    fn update_hide_invite_avatars_description(cx: &mut Cx, view: &View, prefs: &AppPreferences) {
        let text = if prefs.hides_all_avatars() {
            HIDE_INVITE_AVATARS_DESC_DISABLED
        } else if prefs.hide_invite_avatars {
            HIDE_INVITE_AVATARS_DESC_ON
        } else {
            HIDE_INVITE_AVATARS_DESC_OFF
        };
        view.html(cx, ids!(hide_invite_avatars_description)).set_text(cx, text);
    }

    /// Shows which folder downloads are saved to.
    fn update_downloads_folder(&self, cx: &mut Cx, prefs: &AppPreferences) {
        let text = match &prefs.downloads_folder {
            Some(folder) => format!("Currently: {}", htmlize::escape_text(folder.name())),
            None if cfg!(target_os = "ios") => "Currently: Robrix's Downloads folder in the Files app".to_owned(),
            None => "Currently: Downloads (default)".to_owned(),
        };
        self.view.html(cx, ids!(downloads_folder_description)).set_text(cx, &text);
        let reset_button = self.view.button(cx, ids!(reset_downloads_folder_button));
        set_icon_button_enabled(cx, &reset_button, prefs.downloads_folder.is_some(), self.reset_button_icon_color, self.reset_button_icon_color_disabled);
    }

    fn update_link_preview_style_description(cx: &mut Cx, view: &View, style: LinkPreviewStyle) {
        let text = match style {
            LinkPreviewStyle::Automatic => LINK_PREVIEW_STYLE_DESC_AUTOMATIC,
            LinkPreviewStyle::Compact => LINK_PREVIEW_STYLE_DESC_COMPACT,
            LinkPreviewStyle::Large => LINK_PREVIEW_STYLE_DESC_LARGE,
            LinkPreviewStyle::Off => LINK_PREVIEW_STYLE_DESC_OFF,
        };
        view.html(cx, ids!(link_preview_style_description)).set_text(cx, text);
    }
}

impl MediaSettingsRef {
    /// See [`MediaSettings::populate`].
    pub fn populate(&self, cx: &mut Cx, prefs: &AppPreferences) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.populate(cx, prefs);
    }
}

fn parse_custom_thumb_height(text: &str) -> Option<u32> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    trimmed.parse::<u32>().ok().filter(|v| *v > 0)
}
