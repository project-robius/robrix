//! App-related (behavior & appearance) settings within the SettingsScreen.

use makepad_widgets::*;

use crate::{
    app::AppState,
    home::quick_reaction::QuickReaction,
    persistence,
    settings::{is_settings_screen_shown, select_radio, set_input_enabled, set_toggle_enabled, update_toggle_description, app_preferences::{AppPreferences, AppPreferencesAction, AppPreferencesGlobal, Appearance, AppearanceGlobal, AutoShowMedia, DoubleTapAction, LinkPreviewStyle, MarkAsReadBehavior, ReadReceiptsPrivacy, ThumbnailMaxHeight, UiZoom, ViewModeOverride, set_appearance}, media_preview_config::{MediaPreviewConfigAction, set_auto_show_media, set_hide_invite_avatars}, text_rendering::{is_simpler_text_rendering_enabled, set_simpler_text_rendering}},
    shared::popup_list::{enqueue_popup_notification, PopupKind},
};

#[cfg(target_vendor = "apple")]
const SEND_SHORTCUT_TOGGLE_LABEL: &str = "Send with Cmd⌘ + Enter";
#[cfg(not(target_vendor = "apple"))]
const SEND_SHORTCUT_TOGGLE_LABEL: &str = "Send with Ctrl + Enter";

#[cfg(target_vendor = "apple")]
const SEND_SHORTCUT_DESC_CMD: &str = "<ul><li>Currently: 'Cmd⌘ + Enter' to send, 'Enter' for a new line</li></ul>";
#[cfg(not(target_vendor = "apple"))]
const SEND_SHORTCUT_DESC_CMD: &str = "<ul><li>Currently: 'Ctrl + Enter' to send, 'Enter' for a new line</li></ul>";

#[cfg(target_vendor = "apple")]
const UI_ZOOM_DESCRIPTION: &str = "<ul><li>Scales the entire UI uniformly.</li><li>'Cmd⌘ + +/-' zooms in or out, 'Cmd⌘ + 0' resets zoom</li></ul>";
#[cfg(not(target_vendor = "apple"))]
const UI_ZOOM_DESCRIPTION: &str = "<ul><li>Scales the entire UI uniformly.</li><li>'Ctrl + +/-' zooms in or out, 'Ctrl + 0' resets zoom.</li></ul>";

const APPEARANCE_DESC_AUTO: &str =
    "<ul><li>Currently: Robrix matches your system's light or dark appearance.</li></ul>";
const APPEARANCE_DESC_LIGHT: &str =
    "<ul><li>Currently: Robrix always uses the light theme.</li></ul>";
const APPEARANCE_DESC_DARK: &str =
    "<ul><li>Currently: Robrix always uses the dark theme.</li></ul>";

const VIEW_MODE_DESC_AUTOMATIC: &str =
    "<ul><li>Currently: Robrix adapts its layout to the window's width.</li></ul>";
const VIEW_MODE_DESC_FORCE_WIDE: &str =
    "<ul><li>Currently: Robrix always uses the wide (desktop) layout.</li></ul>";
const VIEW_MODE_DESC_FORCE_NARROW: &str =
    "<ul><li>Currently: Robrix always uses the narrow (mobile) layout.</li></ul>";

const READ_RECEIPTS_PRIVACY_DESC_EVERYONE: &str =
    "<ul><li>Currently: others can see how far you've read.</li></ul>";
const READ_RECEIPTS_PRIVACY_DESC_OWN_DEVICES: &str =
    "<ul><li>Currently: only your own devices can see how far you've read.</li></ul>";

/// The radio buttons of each [`DoubleTapAction`] choice, in the order of its indexes.
const DOUBLE_TAP_ACTION_RADIOS: &[&[LiveId]] = ids_array!(double_tap_react_radio, double_tap_reply_or_edit_radio, double_tap_nothing_radio);

// The descriptions beneath each on/off toggle, as `(on, off)` pairs.
const MOUSE_DRAG_SCROLLING_DESC: (&str, &str) = (
    "<ul><li>Currently: scroll via mouse wheel, trackpad, or clicking and dragging.</li></ul>",
    "<ul><li>Currently: scroll via mouse wheel or trackpad swipes.</li></ul>",
);
const SHOW_READ_RECEIPTS_DESC: (&str, &str) = (
    "<ul><li>Currently: each message shows the avatars of people who have read it.</li></ul>",
    "<ul><li>Currently: messages don't show who has read them.</li></ul>",
);
const SHOW_TYPING_NOTICES_DESC: (&str, &str) = (
    "<ul><li>Currently: a notice appears in a room when others are typing.</li></ul>",
    "<ul><li>Currently: you won't see when others are typing.</li></ul>",
);
const SEND_TYPING_NOTICES_DESC: (&str, &str) = (
    "<ul><li>Currently: others can see when you're typing a message.</li></ul>",
    "<ul><li>Currently: others can't see when you're typing.</li></ul>",
);

const AUTO_SHOW_MEDIA_DESC_ALWAYS: &str =
    "<ul><li>Currently: media is fetched and shown automatically in all rooms.</li></ul>";
const AUTO_SHOW_MEDIA_DESC_IN_PRIVATE_ROOMS: &str =
    "<ul><li>Currently: media is only fetched and shown automatically in private rooms. In public rooms, tap/click on media to show it.</li></ul>";
const AUTO_SHOW_MEDIA_DESC_NEVER: &str =
    "<ul><li>Currently: media is never fetched and shown automatically in any room. You must tap/click on media to show it.</li></ul>";

/// The radio buttons of each [`AutoShowMedia`] choice, in the order of its indexes.
const AUTO_SHOW_MEDIA_RADIOS: &[&[LiveId]] = ids_array!(auto_show_media_always_radio, auto_show_media_private_rooms_radio, auto_show_media_never_radio);

const HIDE_INVITE_AVATARS_DESC_ON: &str =
    "<ul><li>Currently: avatars in invites are never fetched nor shown automatically.</li></ul>";
const HIDE_INVITE_AVATARS_DESC_OFF: &str =
    "<ul><li>Currently: avatars in invites are fetched and shown automatically (unless the above Avatar settings hide them).</li></ul>";
const HIDE_INVITE_AVATARS_DESC_DISABLED: &str =
    "<ul><li>Currently: the Avatar settings above already hide all avatars.</li></ul>";

const MARK_AS_READ_DESC_VIEWING: &str =
    "<ul><li>Currently: messages are marked as read after you scroll or interact with a timeline.</li></ul>";
const MARK_AS_READ_DESC_MANUAL: &str =
    "<ul><li>Currently: you must mark each room as read manually.</li></ul>";

const LINK_PREVIEW_STYLE_DESC_AUTOMATIC: &str =
    "<ul><li>Currently: a link's image goes beside its text, or above it if there isn't enough room.</li><li>Links to images and GIFs show a bigger image.</li></ul>";
const LINK_PREVIEW_STYLE_DESC_COMPACT: &str =
    "<ul><li>Currently: a link's image always goes beside its text.</li></ul>";
const LINK_PREVIEW_STYLE_DESC_LARGE: &str =
    "<ul><li>Currently: a link's image always goes above its text.</li><li>Links to images and GIFs show a bigger image.</li></ul>";
const LINK_PREVIEW_STYLE_DESC_OFF: &str =
    "<ul><li>Currently: links in messages don't fetch or show previews.</li></ul>";


script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    // The bold counterpart to `SETTINGS_REGULAR_TEXT_STYLE`, for setting labels.
    mod.widgets.SETTINGS_BOLD_TEXT_STYLE = theme.font_bold {
        font_size: (mod.widgets.SETTINGS_REGULAR_FONT_SIZE),
    }

    // A label for one setting. It has no vertical margin: spacing above the row
    // comes from the row itself, so it stays the same when the control wraps below.
    mod.widgets.SettingsItemLabel = Label {
        width: Fit, height: Fit,
        margin: Inset{right: 4}
        align: Align{x: 0.0, y: 0.5}
        flow: Flow.Right{wrap: false}
        draw_text +: {
            color: (MESSAGE_TEXT_COLOR),
            text_style: mod.widgets.SETTINGS_BOLD_TEXT_STYLE {},
        }
    }

    // Descriptions are `<ul>` lists so that wrapped lines hang under the
    // text rather than under the bullet.
    mod.widgets.SettingsSectionDescription = Html {
        width: Fill, height: Fit
        flow: Flow.Right{wrap: true}
        margin: Inset{left: 14, top: 0, bottom: 6, right: 5}
        padding: 0,
        font_size: 11,
        font_color: (COLOR_TEXT_MUTED),
        text_style_normal: MESSAGE_TEXT_STYLE { font_size: 11 },
        list_item_walk: Walk{width: Fill, height: Fit, margin: Inset{bottom: 3}}
    }

    // The parts of a settings list that the user adds to and removes from.
    mod.widgets.SettingsEmptyListLabel = View {
        width: Fill, height: Fit
        label := Label {
            width: Fill, height: Fit
            padding: 0
            margin: Inset{top: 10, bottom: 0, left: 13, right: 10},
            flow: Flow.Right{wrap: true},
            draw_text +: {
                color: (COLOR_TEXT_WARNING_NOT_FOUND),
                text_style: MESSAGE_TEXT_STYLE { font_size: 11 },
            }
        }
    }

    mod.widgets.SettingsListBox = RoundedView {
        width: Fill, height: Fit
        margin: 5,

        show_bg: true,
        draw_bg +: {
            color: (COLOR_SETTINGS_LIST_BG)
            border_radius: 4.0
        }
    }

    mod.widgets.SettingsAddRow = View {
        width: Fill, height: Fit
        margin: Inset{left: 5, top: 5, bottom: 5}
        flow: Right
        align: Align{y: 0.5}
        spacing: 8

        input := RobrixTextInput {
            width: Fill { max: 300 }, height: Fit
            flow: Flow.Right { wrap: false }
            padding: Inset{left: 10, right: 10, top: 10, bottom: 10}
            autocapitalize: None,
            autocorrect: Disabled,
            keep_focus_on_submit: true,
        }

        add_button := RobrixPositiveIconButton {
            height: mod.widgets.SETTINGS_BUTTON_HEIGHT,
            padding: Inset{left: 12, right: 15}
            draw_icon.svg: (ICON_ADD)
            icon_walk: Walk{width: 16, height: 16}
            text: "Add"
        }
    }

    // A DropDown2 styled to match other Robrix settings controls.
    mod.widgets.RobrixSettingsDropDown = DropDown2Flat {
        width: 218, height: (mod.widgets.SETTINGS_BUTTON_HEIGHT),
        padding: Inset{top: 8, bottom: 8, left: 12, right: 30}
        margin: Inset{left: 5, top: 5, bottom: 5}
        align: Align{x: 0.0, y: 0.5}

        item_height: (mod.widgets.SETTINGS_BUTTON_HEIGHT),
        item_padding: Inset{left: 28, right: 14}
        popup_padding: 4,
        popup_min_width: 260,

        draw_popup_bg +: {
            color: (COLOR_BG_FLOATING),
            border_color: (COLOR_SECONDARY_DARKER),
            border_size: 1.0,
            border_radius: 4.0,
        }

        draw_item +: {
            color: (COLOR_BG_FLOATING),
            color_hover: (COLOR_FLOATING_ITEM_BG_HOVER),
            color_active: (COLOR_FLOATING_ITEM_BG_SELECTED),
            mark_color: uniform(COLOR_ACTIVE_PRIMARY_DARKER),
            pixel: fn() {
                let sdf = Sdf2d.viewport(self.pos * self.rect_size)
                sdf.box(0.0, 0.0, self.rect_size.x, self.rect_size.y, 3.0)
                sdf.fill(self.color.mix(self.color_active, self.active).mix(self.color_hover, self.hover))

                // Keep the selected option marked while another row is hovered.
                let c = vec2(12.0, self.rect_size.y * 0.5)
                sdf.move_to(c.x - 3.0, c.y - 1.0)
                sdf.line_to(c.x, c.y + 3.0)
                sdf.line_to(c.x + 4.0, c.y - 3.0)
                sdf.stroke(self.mark_color * self.active, 1.5)
                return sdf.result
            }
        }

        draw_item_text +: {
            color: (MESSAGE_TEXT_COLOR),
            color_hover: (MESSAGE_TEXT_COLOR),
            color_active: (COLOR_ACTIVE_PRIMARY_DARKER),
            text_style: SETTINGS_REGULAR_TEXT_STYLE {},
        }

        draw_scroll_arrow +: {
            color: (MESSAGE_TEXT_COLOR),
        }

        draw_text +: {
            color: (MESSAGE_TEXT_COLOR),
            color_hover: (MESSAGE_TEXT_COLOR),
            color_focus: (MESSAGE_TEXT_COLOR),
            color_down: (MESSAGE_TEXT_COLOR),
            text_style: SETTINGS_REGULAR_TEXT_STYLE {},
        }

        draw_bg +: {
            color: (COLOR_PRIMARY),
            color_hover: (COLOR_PRIMARY),
            color_down: (COLOR_PRIMARY),
            color_focus: (COLOR_PRIMARY),
            border_color: (COLOR_SECONDARY_DARKER),
            border_color_hover: (COLOR_ACTIVE_PRIMARY),
            border_color_focus: (COLOR_ACTIVE_PRIMARY_DARKER),
            border_color_down: (COLOR_ACTIVE_PRIMARY_DARKER),
            border_color_disabled: uniform(COLOR_SECONDARY_DARKER),
            border_size: 1.0,
            border_radius: 4.0,
            arrow_color: (MESSAGE_TEXT_COLOR),
            arrow_color_hover: (COLOR_ACTIVE_PRIMARY_DARKER),
            arrow_color_focus: uniform(COLOR_ACTIVE_PRIMARY_DARKER),
            arrow_color_down: uniform(COLOR_ACTIVE_PRIMARY_DARKER),
            arrow_color_disabled: uniform(COLOR_SECONDARY_DARKER),

            // Match the arrow size and state colors of the other settings controls.
            pixel: fn() {
                let sdf = Sdf2d.viewport(self.pos * self.rect_size)

                sdf.box(
                    self.border_size
                    self.border_size
                    self.rect_size.x - self.border_size * 2.
                    self.rect_size.y - self.border_size * 2.
                    self.border_radius
                )

                let fill = self.color
                    .mix(self.color_focus, self.focus)
                    .mix(self.color_hover, self.hover)
                    .mix(self.color_down, self.down * self.hover)
                    .mix(self.color_disabled, self.disabled)

                let stroke = self.border_color
                    .mix(self.border_color_focus, self.focus)
                    .mix(self.border_color_hover, self.hover)
                    .mix(self.border_color_down, self.down * self.hover)
                    .mix(self.border_color_disabled, self.disabled)

                sdf.fill_keep(fill)
                sdf.stroke(stroke, self.border_size)

                // Draw the down-arrow triangle on top of the filled box.
                let c = vec2(self.rect_size.x - 14.0, self.rect_size.y * 0.5)
                let sz = 3.5
                sdf.move_to(c.x - sz, c.y - sz * 0.5)
                sdf.line_to(c.x + sz, c.y - sz * 0.5)
                sdf.line_to(c.x, c.y + sz * 0.75)
                sdf.close_path()

                let arrow = self.arrow_color
                    .mix(self.arrow_color_focus, self.focus)
                    .mix(self.arrow_color_hover, self.hover)
                    .mix(self.arrow_color_down, self.down * self.hover)
                    .mix(self.arrow_color_disabled, self.disabled)

                sdf.fill(arrow)

                return sdf.result
            }
        }
    }

    // A radio button styled to match other Robrix settings controls.
    mod.widgets.RobrixSettingsRadioButton = RadioButton {
        // A label that's too long for our parent wraps onto more lines beside the radio button.
        width: Fit{max: FitBound.Rel{base: Base.Parent, factor: 1.0}}
        flow: Flow.Right{wrap: true}
        height: Fit,
        align: Align{y: 0.5},
        padding: Inset{top: 6, bottom: 6, left: 10, right: 4}

        draw_text +: {
            color: (MESSAGE_TEXT_COLOR),
            color_hover: (MESSAGE_TEXT_COLOR),
            color_active: (MESSAGE_TEXT_COLOR),
            color_focus: (MESSAGE_TEXT_COLOR),
            color_down: (MESSAGE_TEXT_COLOR),
            text_style: SETTINGS_REGULAR_TEXT_STYLE {},
        }

        draw_bg +: {
            color: (COLOR_PRIMARY),
            color_hover: (COLOR_PRIMARY),
            color_active: (COLOR_PRIMARY),
            color_focus: (COLOR_PRIMARY),
            color_down: (COLOR_PRIMARY),
            border_color: (COLOR_SECONDARY_DARKER),
            border_color_hover: (COLOR_ACTIVE_PRIMARY),
            border_color_active: (COLOR_ACTIVE_PRIMARY_DARKER),
            border_color_focus: (COLOR_ACTIVE_PRIMARY_DARKER),
            border_color_down: (COLOR_ACTIVE_PRIMARY_DARKER),
            mark_color: (COLOR_TRANSPARENT),
            mark_color_active: (COLOR_ACTIVE_PRIMARY_DARKER),
        }
    }

    // An on/off toggle styled to match other Robrix settings controls.
    mod.widgets.RobrixSettingsToggle = ToggleFlat {
        // A label that's too long for our parent wraps onto more lines beside the toggle.
        width: Fit{max: FitBound.Rel{base: Base.Parent, factor: 1.0}}
        flow: Flow.Right{wrap: true}
        margin: Inset{left: 0.5, top: 13.5, bottom: 8.5}
        // The toggle is taller than a line of text, so this keeps it from getting cut off.
        padding: Inset{left: 15, top: 1.5, bottom: 1.5}
        draw_bg +: {
            size: 21
            // An enabled toggle is Robrix purple with a white knob.
            color_active: (COLOR_ROBRIX_PURPLE)
            border_color_active: (COLOR_ROBRIX_PURPLE)
            mark_color_active: (COLOR_TEXT_ON_ACCENT)
            // Hovering a toggle darkens its track, whether it's on or off.
            color_hover: (COLOR_TOGGLE_BG_HOVER)
            color_down: (COLOR_TOGGLE_BG_HOVER)
            color_active_hover: uniform((COLOR_TOGGLE_BG_ACTIVE_HOVER))

            // This is ToggleFlat's shader, except hovering an enabled toggle darkens its purple instead of turning it gray.
            pixel: fn() {
                let sdf = Sdf2d.viewport(self.pos * self.rect_size)

                let sz_px = vec2(self.size * 1.6, self.size)
                let center_px = vec2(sz_px.x * 0.5, self.rect_size.y * 0.5 + self.mark_box_offset_y)
                let offset_px = vec2(0., center_px.y - sz_px.y * 0.5)

                sdf.box(
                    offset_px.x + self.border_size
                    offset_px.y + self.border_size
                    sz_px.x - self.border_size * 2.
                    sz_px.y - self.border_size * 2.
                    self.border_radius * self.size * 0.1
                )

                let color_fill = self.color
                    .mix(self.color_focus, self.focus)
                    .mix(self.color_hover, self.hover)
                    .mix(self.color_down, self.down)
                    .mix(self.color_active, self.active)
                    .mix(self.color_active_hover, self.active * self.hover)
                    .mix(self.color_disabled, self.disabled)

                let color_stroke = self.border_color
                    .mix(self.border_color_focus, self.focus)
                    .mix(self.border_color_hover, self.hover)
                    .mix(self.border_color_down, self.down)
                    .mix(self.border_color_active, self.active)
                    .mix(self.color_active_hover, self.active * self.hover)
                    .mix(self.border_color_disabled, self.disabled)

                sdf.fill_keep(color_fill)
                sdf.stroke(color_stroke, self.border_size)

                let mark_padding = 1.5
                let mark_size = sz_px.y * 0.5 - self.border_size - mark_padding
                let mark_target_y = sz_px.y - sz_px.x + self.border_size + mark_padding
                let mark_pos_y = sz_px.y * 0.5 + self.border_size - mark_target_y * self.active

                // The knob is a ring when off and a filled circle when on.
                sdf.circle(mark_pos_y, center_px.y, mark_size)
                sdf.circle(mark_pos_y, center_px.y, mark_size * 0.45)
                sdf.subtract()
                sdf.circle(mark_pos_y, center_px.y, mark_size)
                sdf.blend(self.active)

                let mark_color = self.mark_color
                    .mix(self.mark_color_hover, self.hover)
                    .mix(self.mark_color_active, self.active)
                    .mix(self.mark_color_disabled, self.disabled)

                sdf.fill(mark_color)
                return sdf.result
            }
        }
        draw_text +: {
            text_style: mod.widgets.SETTINGS_BOLD_TEXT_STYLE {},
        }
    }


    // The view containing Robrix app-wide preferences/settings.
    mod.widgets.AppSettings = #(AppSettings::register_widget(vm)) {
        width: Fill, height: Fit
        flow: Down,

        TitleLabel {
            text: "App Settings"
        }

        View {
            width: Fill, height: Fit
            margin: Inset{bottom: 5}
            flow: Flow.Right{wrap: true}
            align: Align{y: 0.5}

            SubsectionLabel {
                width: Fit,
                margin: Inset{top: 4}
                text: "Appearance:"
            }

            appearance_dropdown := mod.widgets.RobrixSettingsDropDown {
                labels: ["Auto (follow system)", "Light Theme", "Dark Theme"]
                selected_item: 0
            }
        }
        appearance_description := mod.widgets.SettingsSectionDescription {
            body: "" // set dynamically, see `APPEARANCE_DESC_*`
        }


        View {
            width: Fill, height: Fit
            margin: Inset{bottom: 5}
            flow: Flow.Right{wrap: true}
            align: Align{y: 0.5}

            SubsectionLabel {
                width: Fit,
                margin: Inset{top: 4}
                text: "Force View Mode:"
            }

            view_mode_dropdown := mod.widgets.RobrixSettingsDropDown {
                labels: ["Automatic (default)", "Force wide (desktop)", "Force narrow (mobile)"]
                selected_item: 0
            }
        }
        view_mode_description := mod.widgets.SettingsSectionDescription {
            body: "" // set dynamically, see `VIEW_MODE_DESC_*`
        }


        View {
            width: Fill, height: Fit
            margin: Inset{top: 5, bottom: 6}
            flow: Flow.Right{wrap: true}
            align: Align{y: 0.5}
            spacing: 6

            SubsectionLabel {
                width: Fit,
                margin: Inset{top: 4, right: 4}
                text: "UI Zoom Level:"
            }

            ui_zoom_controls := View {
                width: Fit
                height: Fit
                flow: Right,
                margin: Inset {top: 8}
                align: Align{y: 0.5}
                spacing: 4

                ui_zoom_minus_button := RobrixNeutralIconButton {
                    width: 28, height: 28,
                    padding: 0
                    align: Align{x: 0.5, y: 0.5}
                    draw_text +: {
                        text_style: mod.widgets.SETTINGS_REGULAR_TEXT_STYLE { font_size: 14 },
                    }
                    text: "-"
                }

                ui_zoom_input := RobrixTextInput {
                    width: 60, height: Fit
                    align: Align {y: 0.5}
                    padding: Inset{left: 8, right: 8, top: 5, bottom: 5}
                    empty_text: "100%"
                    autocapitalize: None,
                    autocorrect: Disabled,
                }

                ui_zoom_plus_button := RobrixNeutralIconButton {
                    width: 28, height: 28,
                    padding: 0
                    align: Align{x: 0.5, y: 0.5}
                    draw_text +: {
                        text_style: mod.widgets.SETTINGS_REGULAR_TEXT_STYLE { font_size: 14 },
                    }
                    text: "+"
                }
            }
        }

        ui_zoom_description := mod.widgets.SettingsSectionDescription {
            body: "" // see UI_ZOOM_DESCRIPTION
        }

        SubsectionLabel {
            margin: Inset{top: 10}
            text: "Keyboard Shortcut to Send Message"
        }

        send_on_cmd_enter_toggle := mod.widgets.RobrixSettingsToggle {
            margin: Inset{left: 6.5, top: 8.5, bottom: 8.5}
            active: false,
            text: "" // we set this text dynamically based on the toggle state and target platform
        }

        send_shortcut_description := mod.widgets.SettingsSectionDescription {
            body: "<ul><li>Current setting: 'Enter' to send, 'Shift + Enter' for a new line</li></ul>"
        }

        // An `Html` can't be hidden, so this wraps it.
        send_shortcut_soft_keyboard_warning := View {
            visible: false
            width: Fill, height: Fit

            mod.widgets.SettingsSectionDescription {
                font_color: (COLOR_TEXT_WARNING_NOT_FOUND)
                body: "<ul><li>Note: this only applies to physical (hardware) keyboards.</li></ul>"
            }
        }

        SubsectionLabel {
            margin: Inset{top: 10}
            text: "Emojis & Reactions"
        }

        View {
            width: Fill, height: Fit
            flow: Down,
            margin: Inset{left: 6},

            sync_recent_emojis_toggle := mod.widgets.RobrixSettingsToggle {
                active: true,
                text: "Sync recent emoji across devices"
            }
            enlarge_emoji_only_messages_toggle := mod.widgets.RobrixSettingsToggle {
                active: true,
                text: "Make emoji-only messages bigger"
            }
        }

        SubsectionLabel {
            margin: Inset{top: 10}
            text: "Gestures"
        }

        View {
            width: Fill, height: Fit
            flow: Down,
            margin: Inset{left: 6},

            mod.widgets.SettingsItemLabel {
                margin: Inset{top: 5, bottom: 5}
                padding: 0
                text: "Double-tap/click on a message to:"
            }
            View {
                width: Fill, height: Fit
                flow: Down,
                margin: Inset{bottom: 4},
                spacing: 4,

                View {
                    width: Fill, height: Fit
                    flow: Right,
                    align: Align{y: 0.5}
                    spacing: 6,

                    double_tap_react_radio := mod.widgets.RobrixSettingsRadioButton {
                        text: "React with:"
                    }
                    // Read-only unless `double_tap_react_radio` is selected.
                    quick_reaction_input := RobrixTextInput {
                        width: 50, height: Fit
                        padding: Inset{left: 8, right: 8, top: 5, bottom: 5}
                        empty_text: ":+1:"
                        autocapitalize: None,
                        autocorrect: Disabled,
                    }
                }
                double_tap_reply_or_edit_radio := mod.widgets.RobrixSettingsRadioButton {
                    text: "Reply to it (or edit your own)"
                }
                double_tap_nothing_radio := mod.widgets.RobrixSettingsRadioButton {
                    text: "Do nothing"
                }
            }

            swipe_gestures_on_messages_toggle := mod.widgets.RobrixSettingsToggle {
                active: true,
                text: "Swipe left on a message to reply or edit"
            }
        }

        mouse_drag_scrolling_section := View {
            width: Fill, height: Fit
            flow: Down,

            SubsectionLabel {
                margin: Inset{top: 10}
                text: "Mouse Drag Scrolling"
            }

            View {
                width: Fill, height: Fit
                flow: Down,
                margin: Inset{left: 6},

                mouse_drag_scrolling_toggle := mod.widgets.RobrixSettingsToggle {
                    active: true,
                    text: "Click and drag to scroll"
                }
                mouse_drag_scrolling_description := mod.widgets.SettingsSectionDescription {
                    body: "" // set dynamically, see `MOUSE_DRAG_SCROLLING_DESC`
                }
            }
        }

        SubsectionLabel {
            margin: Inset{top: 10}
            text: "Auto-Hide Bars While Scrolling"
        }

        View {
            width: Fill, height: Fit
            flow: Down,
            margin: Inset{left: 6},

            hide_header_on_scroll_toggle := mod.widgets.RobrixSettingsToggle {
                active: true,
                text: "Hide top bar while scrolling"
            }
            hide_bottom_bars_on_scroll_toggle := mod.widgets.RobrixSettingsToggle {
                active: false,
                text: "Fully hide bottom bar while scrolling"
            }
        }

        SubsectionLabel {
            margin: Inset{top: 10}
            text: "Rooms List Filters"
        }

        View {
            width: Fill, height: Fit
            flow: Down,
            margin: Inset{left: 6},

            show_invites_in_unread_filters_toggle := mod.widgets.RobrixSettingsToggle {
                active: false,
                text: "Show Invites under Unreads & Mentions"
            }
        }

        SubsectionLabel {
            margin: Inset{top: 10}
            text: "Media (Images, Previews, Custom Emoji)"
        }

        View {
            width: Fill, height: Fit
            flow: Down,
            margin: Inset{left: 6},

            mod.widgets.SettingsItemLabel {
                margin: Inset{top: 5, bottom: 5}
                padding: 0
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
            auto_show_media_description := mod.widgets.SettingsSectionDescription {
                body: "" // set dynamically, see `AUTO_SHOW_MEDIA_DESC_*`
            }
        }

        SubsectionLabel {
            margin: Inset{top: 10}
            text: "Avatar Settings"
        }

        View {
            width: Fill, height: Fit
            flow: Down,
            margin: Inset{left: 6},

            hide_user_avatars_toggle := mod.widgets.RobrixSettingsToggle {
                active: false,
                text: "Hide user avatars"
            }
            hide_room_avatars_toggle := mod.widgets.RobrixSettingsToggle {
                active: false,
                text: "Hide room avatars"
            }
            hide_space_avatars_toggle := mod.widgets.RobrixSettingsToggle {
                active: false,
                text: "Hide space avatars"
            }

            // Disabled while all of the toggles above are on.
            hide_invite_avatars_toggle := mod.widgets.RobrixSettingsToggle {
                active: false,
                text: "Hide user and room avatars for invites"
            }
            hide_invite_avatars_description := mod.widgets.SettingsSectionDescription {
                body: "" // set dynamically, see `HIDE_INVITE_AVATARS_DESC_*`
            }
        }

        SubsectionLabel {
            margin: Inset{top: 10}
            text: "Maximum Height of Thumbnails & Previews"
        }

        View {
            width: Fill, height: Fit
            flow: Down,
            margin: Inset{left: 6},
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
                flow: Right,
                align: Align{y: 0.5}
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

        SubsectionLabel {
            margin: Inset{top: 10}
            text: "Link Previews"
        }

        View {
            width: Fill, height: Fit
            flow: Down,
            margin: Inset{left: 6},

            View {
                width: Fill, height: Fit
                margin: Inset{top: 5, bottom: 5}
                // `row_align` (not `align.y`) is what centers items within a wrapping row.
                flow: Flow.Right{wrap: true, row_align: RowAlign.Center}

                mod.widgets.SettingsItemLabel {
                    width: Fit,
                    text: "Link preview style:"
                }

                link_preview_style_dropdown := mod.widgets.RobrixSettingsDropDown {
                    width: 220,
                    labels: ["Automatic (default)", "Compact", "Large", "Off"]
                    selected_item: 0
                }
            }
            link_preview_style_description := mod.widgets.SettingsSectionDescription {
                body: "" // set dynamically, see `LINK_PREVIEW_STYLE_DESC_*`
            }
        }

        SubsectionLabel {
            margin: Inset{top: 10}
            text: "Read Receipts"
        }

        View {
            width: Fill, height: Fit
            flow: Down,
            margin: Inset{left: 6},

            show_read_receipts_toggle := mod.widgets.RobrixSettingsToggle {
                active: true,
                text: "Show who has seen/read a message"
            }
            show_read_receipts_description := mod.widgets.SettingsSectionDescription {
                body: "" // set dynamically, see `SHOW_READ_RECEIPTS_DESC`
            }

            View {
                width: Fill, height: Fit
                margin: Inset{top: 5, bottom: 5}
                // `row_align` (not `align.y`) is what centers items within a wrapping row.
                flow: Flow.Right{wrap: true, row_align: RowAlign.Center}

                mod.widgets.SettingsItemLabel {
                    width: 155,
                    text: "Send read receipts to:"
                }

                read_receipts_privacy_dropdown := mod.widgets.RobrixSettingsDropDown {
                    labels: ["Everyone (default)", "Only my own devices"]
                    selected_item: 0
                }
            }
            read_receipts_privacy_description := mod.widgets.SettingsSectionDescription {
                body: "" // set dynamically, see `READ_RECEIPTS_PRIVACY_DESC_*`
            }

            View {
                width: Fill, height: Fit
                margin: Inset{top: 5, bottom: 5}
                // `row_align` (not `align.y`) is what centers items within a wrapping row.
                flow: Flow.Right{wrap: true, row_align: RowAlign.Center}

                mod.widgets.SettingsItemLabel {
                    width: 155,
                    text: "Mark a room as read:"
                }

                mark_as_read_dropdown := mod.widgets.RobrixSettingsDropDown {
                    width: 240,
                    labels: ["When viewing messages", "Only manually"]
                    selected_item: 0
                }
            }
            mark_as_read_description := mod.widgets.SettingsSectionDescription {
                body: "" // set dynamically, see `MARK_AS_READ_DESC_*`
            }
        }

        SubsectionLabel {
            margin: Inset{top: 10}
            text: "Typing Notifications"
        }

        View {
            width: Fill, height: Fit
            flow: Down,
            margin: Inset{left: 6},

            show_typing_notices_toggle := mod.widgets.RobrixSettingsToggle {
                active: true,
                text: "Show when others are typing"
            }
            show_typing_notices_description := mod.widgets.SettingsSectionDescription {
                body: "" // set dynamically, see `SHOW_TYPING_NOTICES_DESC`
            }

            send_typing_notices_toggle := mod.widgets.RobrixSettingsToggle {
                active: true,
                text: "Let others see when you're typing"
            }
            send_typing_notices_description := mod.widgets.SettingsSectionDescription {
                body: "" // set dynamically, see `SEND_TYPING_NOTICES_DESC`
            }
        }

        text_rendering_section := View {
            width: Fill, height: Fit
            flow: Down,

            SubsectionLabel {
                margin: Inset{top: 10}
                text: "Text Rendering"
            }

            View {
                width: Fill, height: Fit
                flow: Down,
                margin: Inset{left: 6},

                simpler_text_rendering_toggle := mod.widgets.RobrixSettingsToggle {
                    active: false,
                    text: "Use simpler text rendering"
                }
                mod.widgets.SettingsSectionDescription {
                    body: "<ul><li>Draws text faster on older devices, but it may look slightly softer.</li></ul>"
                }
            }
        }

        SubsectionLabel {
            margin: Inset{top: 10}
            text: "Background Loading"
        }

        View {
            width: Fill, height: Fit
            flow: Down,
            margin: Inset{left: 6},

            automatic_back_pagination_toggle := mod.widgets.RobrixSettingsToggle {
                active: true,
                text: "Load older messages in the background"
            }
            mod.widgets.SettingsSectionDescription {
                body: "<ul><li>Automatically back paginates room history for a more accurate latest message and unread count. Uses more data. Only takes effect after restarting Robrix.</li></ul>"
            }
        }
    }
}


/// The "App Settings" widget: controls app-wide user preferences.
///
/// Field-level state lives in [`AppState::app_prefs`]; this widget reads and
/// writes that state in response to user interactions and emits
/// [`AppPreferencesAction`]s so other widgets can apply changes live.
#[derive(Script, Widget)]
pub struct AppSettings {
    #[deref] view: View,
}

impl ScriptHook for AppSettings {
    fn on_after_apply(
        &mut self,
        vm: &mut ScriptVm,
        apply: &Apply,
        _scope: &mut Scope,
        _value: ScriptValue,
    ) {
        // The apply walk just reset every code-set field here to its DSL default.
        // Restore them inline before any draw fires, since doing it later
        // in `handle_event` would produce a one-frame flicker.
        //
        // Prefs come from the global mirror cuz the apply walk runs with
        // an empty `Scope`. The mirror is kept in sync by `on_*_changed`
        // in `app_preferences.rs`.
        if !apply.is_script_reapply() {
            return;
        }
        vm.with_cx_mut(|cx| {
            let prefs = cx.global::<AppPreferencesGlobal>().0.clone();
            Self::populate_safe(cx, &self.view, &prefs);
        });
    }
}

impl Widget for AppSettings {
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

impl AppSettings {
    fn handle_actions(&mut self, cx: &mut Cx, actions: &Actions, scope: &mut Scope) {
        // A hidden settings screen can't be clicked, but certainly actions (non-interactive)
        // should still be handled even if the settings screen isn't shown.
        let is_shown = is_settings_screen_shown(scope);
        let app_state = scope.data.get_mut::<AppState>().unwrap();

        if is_shown && let Some(index) = self.view.drop_down2(cx, ids!(appearance_dropdown)).changed(actions) {
            let new_appearance = Appearance::from_index(index);
            if new_appearance != cx.global::<AppearanceGlobal>().0 {
                set_appearance(cx, new_appearance);
                Self::update_appearance_description(cx, &self.view, new_appearance);
                enqueue_popup_notification(
                    "Updated appearance setting.",
                    PopupKind::Success,
                    Some(3.0),
                );
            }
        }

        if is_shown && let Some(index) = self.view.drop_down2(cx, ids!(view_mode_dropdown)).changed(actions) {
            let new_mode = ViewModeOverride::from_index(index);
            if new_mode != app_state.app_prefs.view_mode {
                app_state.app_prefs.view_mode = new_mode;
                Self::update_view_mode_description(cx, &self.view, new_mode);
                app_state.app_prefs.on_view_mode_changed(cx);
                enqueue_popup_notification(
                    "Updated view mode setting.",
                    PopupKind::Success,
                    Some(3.0),
                );
            }
        }

        let ui_zoom_input = self.view.text_input(cx, ids!(ui_zoom_input));

        // A tap on minus or plus can blur the input in the same batch, so we commit what was typed first.
        if ui_zoom_input.returned(actions).is_some() || ui_zoom_input.key_focus_lost(actions) {
            let text = ui_zoom_input.text();
            match parse_zoom_percent(&text) {
                Some(multiplier) => {
                    let new_zoom = UiZoom::new(multiplier);
                    if new_zoom != app_state.app_prefs.ui_zoom {
                        app_state.app_prefs.ui_zoom = new_zoom;
                        app_state.app_prefs.on_ui_zoom_changed(cx);
                    } else {
                        ui_zoom_input.set_text(cx, &new_zoom.format_percent());
                    }
                }
                None if !text.trim().is_empty() => {
                    enqueue_popup_notification(
                        "UI zoom must be a positive percentage, like 100 or 125%.",
                        PopupKind::Error,
                        Some(4.0),
                    );
                    ui_zoom_input.set_text(cx, &app_state.app_prefs.ui_zoom.format_percent());
                }
                None => { }
            }
        }

        if is_shown && self.view.button(cx, ids!(ui_zoom_minus_button)).clicked(actions) {
            let new_zoom = app_state.app_prefs.ui_zoom.zoom_out_by(UiZoom::BUTTON_STEP);
            if new_zoom != app_state.app_prefs.ui_zoom {
                app_state.app_prefs.ui_zoom = new_zoom;
                app_state.app_prefs.on_ui_zoom_changed(cx);
            }
        }

        if is_shown && self.view.button(cx, ids!(ui_zoom_plus_button)).clicked(actions) {
            let new_zoom = app_state.app_prefs.ui_zoom.zoom_in_by(UiZoom::BUTTON_STEP);
            if new_zoom != app_state.app_prefs.ui_zoom {
                app_state.app_prefs.ui_zoom = new_zoom;
                app_state.app_prefs.on_ui_zoom_changed(cx);
            }
        }

        for action in actions {
            if let Some(AppPreferencesAction::UiZoomChanged(new_zoom)) = action.downcast_ref() {
                let new_zoom = *new_zoom;
                if new_zoom != app_state.app_prefs.ui_zoom {
                    app_state.app_prefs.ui_zoom = new_zoom;
                }
                ui_zoom_input.set_text(cx, &new_zoom.format_percent());
            }
        }

        if is_shown
            && let Some(enabled) = self.view.check_box(cx, ids!(simpler_text_rendering_toggle)).changed(actions)
            && enabled != is_simpler_text_rendering_enabled(cx)
        {
            set_simpler_text_rendering(cx, enabled);
            enqueue_popup_notification(
                "Updated text rendering.",
                PopupKind::Success,
                Some(3.0),
            );
        }

        if is_shown && let Some(enabled) = self.view.check_box(cx, ids!(automatic_back_pagination_toggle)).changed(actions) {
            match persistence::save_automatic_back_pagination(enabled) {
                Ok(()) => enqueue_popup_notification(
                    "Updated background loading. Restart Robrix to apply it.",
                    PopupKind::Success,
                    Some(3.0),
                ),
                Err(e) => {
                    error!("Failed to save the background loading setting. Error: {e}");
                    self.view.check_box(cx, ids!(automatic_back_pagination_toggle)).set_active(cx, !enabled, Animate::Yes);
                    enqueue_popup_notification(
                        "Failed to save the background loading setting.",
                        PopupKind::Error,
                        Some(4.0),
                    );
                }
            }
        }

        if is_shown && let Some(cmd_enter_active) = self.view.check_box(cx, ids!(send_on_cmd_enter_toggle)).changed(actions)
        {
            // The toggle's "active" state is the invert of `send_on_enter`.
            let new_send_on_enter = !cmd_enter_active;
            if new_send_on_enter != app_state.app_prefs.send_on_enter {
                app_state.app_prefs.send_on_enter = new_send_on_enter;
                Self::update_send_shortcut_description(cx, &self.view, new_send_on_enter);
                app_state.app_prefs.on_send_on_enter_changed(cx);
                enqueue_popup_notification(
                    "Updated send message shortcut.",
                    PopupKind::Success,
                    Some(3.0),
                );
            }
        }

        if is_shown && let Some(index) = self.view.radio_button_set(cx, DOUBLE_TAP_ACTION_RADIOS).selected(cx, actions) {
            let new_action = DoubleTapAction::from_index(index);
            if new_action != app_state.app_prefs.double_tap_action {
                app_state.app_prefs.double_tap_action = new_action;
                set_input_enabled(cx, &self.view, ids!(quick_reaction_input), new_action == DoubleTapAction::React, Animate::Yes);
                app_state.app_prefs.on_double_tap_action_changed(cx);
                enqueue_popup_notification(
                    "Updated double-tap gesture.",
                    PopupKind::Success,
                    Some(3.0),
                );
            }
        }

        if is_shown
            && let Some(enabled) = self.view.check_box(cx, ids!(swipe_gestures_on_messages_toggle)).changed(actions)
            && enabled != app_state.app_prefs.swipe_gestures_on_messages
        {
            app_state.app_prefs.swipe_gestures_on_messages = enabled;
            app_state.app_prefs.on_swipe_gestures_on_messages_changed(cx);
            enqueue_popup_notification(
                "Updated swipe gestures.",
                PopupKind::Success,
                Some(3.0),
            );
        }

        if is_shown
            && let Some(enabled) = self.view.check_box(cx, ids!(sync_recent_emojis_toggle)).changed(actions)
            && enabled != app_state.app_prefs.sync_recent_emojis
        {
            app_state.app_prefs.sync_recent_emojis = enabled;
            app_state.app_prefs.on_sync_recent_emojis_changed(cx);
            enqueue_popup_notification(
                "Updated syncing of recent emoji.",
                PopupKind::Success,
                Some(3.0),
            );
        }

        if is_shown
            && let Some(enabled) = self.view.check_box(cx, ids!(enlarge_emoji_only_messages_toggle)).changed(actions)
            && enabled != app_state.app_prefs.enlarge_emoji_only_messages
        {
            app_state.app_prefs.enlarge_emoji_only_messages = enabled;
            app_state.app_prefs.on_enlarge_emoji_only_messages_changed(cx);
            enqueue_popup_notification(
                "Updated the size of emoji-only messages.",
                PopupKind::Success,
                Some(3.0),
            );
        }

        let quick_reaction_input = self.view.text_input(cx, ids!(quick_reaction_input));
        if quick_reaction_input.returned(actions).is_some() || quick_reaction_input.key_focus_lost(actions) {
            // A blank input goes back to the default reaction.
            let new_reaction = QuickReaction::from_typed_text(&quick_reaction_input.text()).unwrap_or_default();
            quick_reaction_input.set_text(cx, new_reaction.as_str());
            if new_reaction != app_state.app_prefs.quick_reaction {
                app_state.app_prefs.quick_reaction = new_reaction;
                app_state.app_prefs.on_quick_reaction_changed(cx);
                enqueue_popup_notification(
                    "Updated quick reaction.",
                    PopupKind::Success,
                    Some(3.0),
                );
            }
        }

        if is_shown
            && let Some(enabled) = self.view.check_box(cx, ids!(mouse_drag_scrolling_toggle)).changed(actions)
            && enabled != app_state.app_prefs.mouse_drag_scrolling
        {
            app_state.app_prefs.mouse_drag_scrolling = enabled;
            update_toggle_description(cx, &self.view, ids!(mouse_drag_scrolling_description), enabled, MOUSE_DRAG_SCROLLING_DESC);
            app_state.app_prefs.on_mouse_drag_scrolling_changed(cx);
            enqueue_popup_notification(
                "Updated mouse drag scrolling.",
                PopupKind::Success,
                Some(3.0),
            );
        }

        if is_shown
            && let Some(hide) = self.view.check_box(cx, ids!(hide_header_on_scroll_toggle)).changed(actions)
            && hide != app_state.app_prefs.hide_header_on_scroll
        {
            app_state.app_prefs.hide_header_on_scroll = hide;
            app_state.app_prefs.on_hide_header_on_scroll_changed(cx);
            enqueue_popup_notification(
                "Updated top bar scrolling.",
                PopupKind::Success,
                Some(3.0),
            );
        }

        if is_shown
            && let Some(hide) = self.view.check_box(cx, ids!(hide_bottom_bars_on_scroll_toggle)).changed(actions)
            && hide != app_state.app_prefs.hide_bottom_bars_on_scroll
        {
            app_state.app_prefs.hide_bottom_bars_on_scroll = hide;
            app_state.app_prefs.on_hide_bottom_bars_on_scroll_changed(cx);
            enqueue_popup_notification(
                "Updated bottom bar scrolling.",
                PopupKind::Success,
                Some(3.0),
            );
        }

        if is_shown
            && let Some(show) = self.view.check_box(cx, ids!(show_invites_in_unread_filters_toggle)).changed(actions)
            && show != app_state.app_prefs.show_invites_in_unread_filters
        {
            app_state.app_prefs.show_invites_in_unread_filters = show;
            app_state.app_prefs.on_show_invites_in_unread_filters_changed(cx);
            enqueue_popup_notification(
                "Updated the Unreads and Mentions filters.",
                PopupKind::Success,
                Some(3.0),
            );
        }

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
            set_toggle_enabled(cx, &self.view, ids!(hide_invite_avatars_toggle), !prefs.hides_all_avatars(), Animate::Yes);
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

        if is_shown && let Some(index) = self.view.drop_down2(cx, ids!(read_receipts_privacy_dropdown)).changed(actions) {
            let new_privacy = ReadReceiptsPrivacy::from_index(index);
            if new_privacy != app_state.app_prefs.read_receipts_privacy {
                app_state.app_prefs.read_receipts_privacy = new_privacy;
                Self::update_read_receipts_privacy_description(cx, &self.view, new_privacy);
                app_state.app_prefs.on_read_receipts_privacy_changed(cx);
                enqueue_popup_notification(
                    "Updated read receipt privacy.",
                    PopupKind::Success,
                    Some(3.0),
                );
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

        if is_shown && let Some(index) = self.view.drop_down2(cx, ids!(mark_as_read_dropdown)).changed(actions) {
            let new_behavior = MarkAsReadBehavior::from_index(index);
            if new_behavior != app_state.app_prefs.mark_as_read_behavior {
                app_state.app_prefs.mark_as_read_behavior = new_behavior;
                Self::update_mark_as_read_description(cx, &self.view, new_behavior);
                app_state.app_prefs.on_mark_as_read_behavior_changed(cx);
                enqueue_popup_notification(
                    "Updated mark-as-read behavior.",
                    PopupKind::Success,
                    Some(3.0),
                );
            }
        }

        if is_shown && let Some(show) = self.view.check_box(cx, ids!(show_read_receipts_toggle)).changed(actions) {
            if show != app_state.app_prefs.show_read_receipts {
                app_state.app_prefs.show_read_receipts = show;
                update_toggle_description(cx, &self.view, ids!(show_read_receipts_description), show, SHOW_READ_RECEIPTS_DESC);
                app_state.app_prefs.on_show_read_receipts_changed(cx);
                enqueue_popup_notification(
                    "Updated read receipt visibility.",
                    PopupKind::Success,
                    Some(3.0),
                );
            }
        }

        if is_shown
            && let Some(show) = self.view.check_box(cx, ids!(show_typing_notices_toggle)).changed(actions)
            && show != app_state.app_prefs.show_typing_notices
        {
            app_state.app_prefs.show_typing_notices = show;
            update_toggle_description(cx, &self.view, ids!(show_typing_notices_description), show, SHOW_TYPING_NOTICES_DESC);
            app_state.app_prefs.on_show_typing_notices_changed(cx);
            enqueue_popup_notification(
                "Updated typing notification visibility.",
                PopupKind::Success,
                Some(3.0),
            );
        }

        if is_shown
            && let Some(send) = self.view.check_box(cx, ids!(send_typing_notices_toggle)).changed(actions)
            && send != app_state.app_prefs.send_typing_notices
        {
            app_state.app_prefs.send_typing_notices = send;
            update_toggle_description(cx, &self.view, ids!(send_typing_notices_description), send, SEND_TYPING_NOTICES_DESC);
            app_state.app_prefs.on_send_typing_notices_changed(cx);
            enqueue_popup_notification(
                "Updated typing notification send setting.",
                PopupKind::Success,
                Some(3.0),
            );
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
    /// Don't call from `Event::ScriptReapply`. Code-set fields are handled
    /// in [`Self::on_after_apply`], and animator-driven fields are restored
    /// by the codegen apply chain.
    pub fn populate(&mut self, cx: &mut Cx, prefs: &AppPreferences) {
        Self::populate_safe(cx, &self.view, prefs);

        // The animator setup below uses `set_active(Animate::No)` →
        // `animator_cut` → `cx.with_vm`, which would panic from
        // `on_after_apply`. Fine here cuz we're outside any apply walk.
        let send_toggle = self.view.check_box(cx, ids!(send_on_cmd_enter_toggle));
        send_toggle.set_active(cx, !prefs.send_on_enter, Animate::No);
        select_radio(cx, &self.view, DOUBLE_TAP_ACTION_RADIOS, prefs.double_tap_action.to_index(), Animate::No);
        self.view.check_box(cx, ids!(swipe_gestures_on_messages_toggle))
            .set_active(cx, prefs.swipe_gestures_on_messages, Animate::No);
        self.view.check_box(cx, ids!(sync_recent_emojis_toggle))
            .set_active(cx, prefs.sync_recent_emojis, Animate::No);
        self.view.check_box(cx, ids!(enlarge_emoji_only_messages_toggle))
            .set_active(cx, prefs.enlarge_emoji_only_messages, Animate::No);

        self.view.check_box(cx, ids!(mouse_drag_scrolling_toggle))
            .set_active(cx, prefs.mouse_drag_scrolling, Animate::No);
        self.view.check_box(cx, ids!(hide_header_on_scroll_toggle))
            .set_active(cx, prefs.hide_header_on_scroll, Animate::No);
        self.view.check_box(cx, ids!(hide_bottom_bars_on_scroll_toggle))
            .set_active(cx, prefs.hide_bottom_bars_on_scroll, Animate::No);
        self.view.check_box(cx, ids!(show_invites_in_unread_filters_toggle))
            .set_active(cx, prefs.show_invites_in_unread_filters, Animate::No);
        select_radio(cx, &self.view, AUTO_SHOW_MEDIA_RADIOS, prefs.auto_show_media.to_index(), Animate::No);
        self.view.check_box(cx, ids!(hide_user_avatars_toggle))
            .set_active(cx, prefs.hide_user_avatars, Animate::No);
        self.view.check_box(cx, ids!(hide_room_avatars_toggle))
            .set_active(cx, prefs.hide_room_avatars, Animate::No);
        self.view.check_box(cx, ids!(hide_space_avatars_toggle))
            .set_active(cx, prefs.hide_space_avatars, Animate::No);
        self.view.check_box(cx, ids!(hide_invite_avatars_toggle))
            .set_active(cx, prefs.hide_invite_avatars, Animate::No);
        self.view.check_box(cx, ids!(show_read_receipts_toggle))
            .set_active(cx, prefs.show_read_receipts, Animate::No);
        self.view.check_box(cx, ids!(show_typing_notices_toggle))
            .set_active(cx, prefs.show_typing_notices, Animate::No);
        self.view.check_box(cx, ids!(send_typing_notices_toggle))
            .set_active(cx, prefs.send_typing_notices, Animate::No);
        let is_simpler_text_rendering = is_simpler_text_rendering_enabled(cx);
        self.view.check_box(cx, ids!(simpler_text_rendering_toggle))
            .set_active(cx, is_simpler_text_rendering, Animate::No);
        self.view.check_box(cx, ids!(automatic_back_pagination_toggle))
            .set_active(cx, persistence::load_automatic_back_pagination(), Animate::No);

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
        self.view.text_input(cx, ids!(quick_reaction_input)).set_text(cx, prefs.quick_reaction.as_str());
    }

    /// Re-populated fields set by code, for use after an apply action reset things to DSL defaults.
    ///
    /// This is safe to call from `on_after_apply` inside `vm.with_cx_mut`,
    /// which hands the VM back to `cx` so the animator can run right away.
    fn populate_safe(cx: &mut Cx, view: &View, prefs: &AppPreferences) {
        let appearance = cx.global::<AppearanceGlobal>().0;
        view.drop_down2(cx, ids!(appearance_dropdown))
            .set_selected_item(cx, appearance.to_index());
        Self::update_appearance_description(cx, view, appearance);

        view.drop_down2(cx, ids!(view_mode_dropdown))
            .set_selected_item(cx, prefs.view_mode.to_index());
        Self::update_view_mode_description(cx, view, prefs.view_mode);

        view.drop_down2(cx, ids!(read_receipts_privacy_dropdown))
            .set_selected_item(cx, prefs.read_receipts_privacy.to_index());
        Self::update_read_receipts_privacy_description(cx, view, prefs.read_receipts_privacy);
        view.drop_down2(cx, ids!(mark_as_read_dropdown))
            .set_selected_item(cx, prefs.mark_as_read_behavior.to_index());
        Self::update_mark_as_read_description(cx, view, prefs.mark_as_read_behavior);
        view.drop_down2(cx, ids!(link_preview_style_dropdown))
            .set_selected_item(cx, prefs.link_preview_style.to_index());
        Self::update_link_preview_style_description(cx, view, prefs.link_preview_style);
        set_input_enabled(cx, view, ids!(quick_reaction_input), prefs.double_tap_action == DoubleTapAction::React, Animate::No);
        update_toggle_description(cx, view, ids!(mouse_drag_scrolling_description), prefs.mouse_drag_scrolling, MOUSE_DRAG_SCROLLING_DESC);
        Self::update_auto_show_media_description(cx, view, prefs.auto_show_media);
        set_toggle_enabled(cx, view, ids!(hide_invite_avatars_toggle), !prefs.hides_all_avatars(), Animate::No);
        Self::update_hide_invite_avatars_description(cx, view, prefs);
        update_toggle_description(cx, view, ids!(show_read_receipts_description), prefs.show_read_receipts, SHOW_READ_RECEIPTS_DESC);
        update_toggle_description(cx, view, ids!(show_typing_notices_description), prefs.show_typing_notices, SHOW_TYPING_NOTICES_DESC);
        update_toggle_description(cx, view, ids!(send_typing_notices_description), prefs.send_typing_notices, SEND_TYPING_NOTICES_DESC);

        view.text_input(cx, ids!(ui_zoom_input))
            .set_text(cx, &prefs.ui_zoom.format_percent());
        view.html(cx, ids!(ui_zoom_description))
            .set_text(cx, UI_ZOOM_DESCRIPTION);

        view.check_box(cx, ids!(send_on_cmd_enter_toggle))
            .set_text(SEND_SHORTCUT_TOGGLE_LABEL);
        Self::update_send_shortcut_description(cx, view, prefs.send_on_enter);

        // The send shortcut only applies to a physical keyboard, so the
        // soft-keyboard caveat is only relevant on iOS/Android.
        view.widget(cx, ids!(send_shortcut_soft_keyboard_warning))
            .set_visible(cx, cfg!(any(target_os = "ios", target_os = "android")));
        // A mouse on iOS/Android acts like a touch, which can always drag to scroll.
        view.widget(cx, ids!(mouse_drag_scrolling_section))
            .set_visible(cx, !cfg!(any(target_os = "ios", target_os = "android")));
        // Linux and Windows already draw small text from the atlas, so there's nothing simpler to switch to.
        view.widget(cx, ids!(text_rendering_section))
            .set_visible(cx, !cfg!(any(target_os = "linux", target_os = "windows")));

        let custom_active = matches!(prefs.thumbnail_max_height, ThumbnailMaxHeight::Custom(_));
        set_input_enabled(cx, view, ids!(thumb_custom_input), custom_active, Animate::No);
    }

    fn update_appearance_description(cx: &mut Cx, view: &View, appearance: Appearance) {
        let text = match appearance {
            Appearance::Auto => APPEARANCE_DESC_AUTO,
            Appearance::Light => APPEARANCE_DESC_LIGHT,
            Appearance::Dark => APPEARANCE_DESC_DARK,
        };
        view.html(cx, ids!(appearance_description)).set_text(cx, text);
    }

    fn update_view_mode_description(cx: &mut Cx, view: &View, view_mode: ViewModeOverride) {
        let text = match view_mode {
            ViewModeOverride::Automatic => VIEW_MODE_DESC_AUTOMATIC,
            ViewModeOverride::ForceWide => VIEW_MODE_DESC_FORCE_WIDE,
            ViewModeOverride::ForceNarrow => VIEW_MODE_DESC_FORCE_NARROW,
        };
        view.html(cx, ids!(view_mode_description)).set_text(cx, text);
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

    fn update_read_receipts_privacy_description(cx: &mut Cx, view: &View, privacy: ReadReceiptsPrivacy) {
        let text = match privacy {
            ReadReceiptsPrivacy::Everyone => READ_RECEIPTS_PRIVACY_DESC_EVERYONE,
            ReadReceiptsPrivacy::OnlyMyDevices => READ_RECEIPTS_PRIVACY_DESC_OWN_DEVICES,
        };
        view.html(cx, ids!(read_receipts_privacy_description)).set_text(cx, text);
    }

    fn update_mark_as_read_description(cx: &mut Cx, view: &View, behavior: MarkAsReadBehavior) {
        let text = match behavior {
            MarkAsReadBehavior::WhenViewingMessages => MARK_AS_READ_DESC_VIEWING,
            MarkAsReadBehavior::Manual => MARK_AS_READ_DESC_MANUAL,
        };
        view.html(cx, ids!(mark_as_read_description)).set_text(cx, text);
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

    fn update_send_shortcut_description(cx: &mut Cx, view: &View, send_on_enter: bool) {
        let text = if send_on_enter {
            "<ul><li>Currently: 'Enter' to send, 'Shift + Enter' for a new line</li></ul>"
        } else {
            SEND_SHORTCUT_DESC_CMD
        };
        view.html(cx, ids!(send_shortcut_description)).set_text(cx, text);
    }
}


impl AppSettingsRef {
    /// See [`AppSettings::populate`].
    pub fn populate(&self, cx: &mut Cx, prefs: &AppPreferences) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.populate(cx, prefs);
    }
}

const DEFAULT_CUSTOM_THUMB_HEIGHT: u32 = 300;

fn parse_custom_thumb_height(text: &str) -> Option<u32> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    trimmed.parse::<u32>().ok().filter(|v| *v > 0)
}

fn parse_zoom_percent(text: &str) -> Option<f32> {
    let trimmed = text.trim().trim_end_matches('%').trim();
    if trimmed.is_empty() {
        return None;
    }
    let percent = trimmed.parse::<f32>().ok()?;
    if percent.is_finite() && percent > 0.0 {
        Some(percent / 100.0)
    } else {
        None
    }
}
