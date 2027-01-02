//! The building blocks of each settings category: the cards that group settings,
//! the highlightable item that holds one setting, the controls inside them,
//! and the sidebar's search bar, search results and buttons that scroll to each category.

use makepad_widgets::*;

/// How long a highlighted setting takes to light up.
const HIGHLIGHT_RISE_SECS: f64 = 0.5;
/// How long a highlighted setting takes to fade back out once it has lit up.
const HIGHLIGHT_FADE_SECS: f64 = 4.5;
/// How far from a card's top its first item's highlight starts (upwards) and its last item's highlight ends,
/// which reaches past the card's padding above and below them in even the tallest card.
const HIGHLIGHT_EDGE: f64 = 100_000.0;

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
        // This maximum includes the margin, which needs no room beside a text that fills the whole width.
        width: Fit{max: "100% + 4px"}, height: Fit,
        margin: Inset{right: 4}
        padding: 0
        align: Align{x: 0.0, y: 0.5}
        flow: Flow.Right{wrap: true}
        draw_text +: {
            color: (MESSAGE_TEXT_COLOR),
            text_style: mod.widgets.SETTINGS_BOLD_TEXT_STYLE {},
            shrink_to_fit: true
        }
    }

    // A description beneath a toggle, lined up with the toggle's text: its left padding is the toggle's
    // margin and padding plus the space before its text (see `ToggleFlat`).
    // The variants below line up with other kinds of controls.
    mod.widgets.SettingsSectionDescription = Html {
        width: Fill, height: Fit
        flow: Flow.Right{wrap: true}
        margin: Inset{top: 3, bottom: 6, right: 5}
        padding: Inset{left: 42.5}
        // Leaves at least 95 for the text, so that even a long word fits.
        max_side_padding: "100% - 100px"
        font_size: 11,
        font_color: (COLOR_TEXT_MUTED),
        text_style_normal: MESSAGE_TEXT_STYLE { font_size: 11 },
    }

    // A description lined up with its setting's heading, like the dropdowns, radio buttons and other controls under it.
    mod.widgets.SettingsItemDescription = mod.widgets.SettingsSectionDescription {
        padding: 0
    }

    // Notes about a whole setting rather than one of its controls, at its top or bottom, as a `<ul>` list.
    // Wrapped lines hang under each note's text rather than under its bullet.
    mod.widgets.SettingsInfoList = mod.widgets.SettingsSectionDescription {
        margin: Inset{top: 0, bottom: 6, right: 5}
        padding: 0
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
        margin: Inset{top: 5, bottom: 5}

        show_bg: true,
        draw_bg +: {
            color: (COLOR_PRIMARY)
            border_color: (COLOR_SETTINGS_CARD_BORDER)
            border_size: 1.0
            border_radius: 4.0
        }
    }

    mod.widgets.SettingsAddRow = View {
        width: Fill, height: Fit
        margin: Inset{top: 5, bottom: 5}
        flow: Right
        // Leaves at least 100 for the input beside the button.
        stack_below_width: 180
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
            min_height: mod.widgets.SETTINGS_BUTTON_HEIGHT,
            padding: Inset{top: 10, bottom: 10, left: 12, right: 15}
            draw_icon.svg: (ICON_ADD)
            icon_walk: Walk{width: 16, height: 16}
            text: "Add"
        }
    }

    // A DropDown2 styled to match other Robrix settings controls.
    mod.widgets.RobrixSettingsDropDown = DropDown2Flat {
        width: "min(218px, 100%)", height: Fit, min_height: (mod.widgets.SETTINGS_BUTTON_HEIGHT),
        wrap_label_below_width: 200
        padding: Inset{top: 8, bottom: 8, left: 12, right: 30}
        margin: Inset{left: -0.5, top: 5, bottom: 5}
        align: Align{x: 0.0, y: 0.5}

        item_height: (mod.widgets.SETTINGS_BUTTON_HEIGHT),
        item_padding: Inset{left: 28, right: 14, top: 5, bottom: 5}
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
            shrink_to_fit: true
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
        width: Fit{max: "100%"}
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
            shrink_to_fit: true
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
        width: Fit{max: "100%"}
        flow: Flow.Right{wrap: true}
        margin: Inset{left: 0.5, top: 8.5, bottom: 6.5}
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

            // This is ToggleFlat's shader, except hovering an enabled toggle darkens its purple instead of turning it gray,
            // and the toggle can be anywhere in its row.
            draw_toggle: fn(left: float) -> vec4 {
                let sdf = Sdf2d.viewport(self.pos * self.rect_size - vec2(left, 0.0))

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
            pixel: fn() {
                return self.draw_toggle(0.0)
            }
        }
        draw_text +: {
            text_style: mod.widgets.SETTINGS_BOLD_TEXT_STYLE {},
            shrink_to_fit: true
        }
    }


    // The start of a category of settings: its icon (the same as its sidebar button's) and its name,
    // above a line across the whole category.
    mod.widgets.SettingsCategoryTitle = View {
        width: Fill, height: Fit
        flow: Right
        align: Align{y: 0.5}
        spacing: 12
        padding: Inset{bottom: 12}
        show_bg: true
        draw_bg +: {
            color: (COLOR_SETTINGS_CARD_BORDER)
            // As thick as the lines between settings (see `SettingsItem`).
            pixel: fn() {
                let dpi = max(self.draw_pass.dpi_factor, 0.0001)
                if (1.0 - self.pos.y) * self.rect_size.y * dpi >= max(floor(dpi + 0.5), 1.0) {
                    return #0000
                }
                return vec4(self.color.rgb * self.color.a, self.color.a)
            }
        }

        // As tall as the title's capital letters.
        icon := Icon {
            margin: Inset{left: 1}
            icon_walk: Walk{width: Fit, height: 19}
            draw_icon +: { color: (COLOR_TEXT_TITLE) }
        }

        title := Label {
            width: Fill, height: Fit
            flow: Flow.Right{wrap: true}
            padding: 0
            draw_text +: {
                color: (COLOR_TEXT_TITLE)
                text_style: theme.font_bold {font_size: 20},
                shrink_to_fit: true
            }
        }
    }

    // The name of a group of related settings, shown above the card that holds them.
    // Its top margin (which a `Label` applies twice, like its left margin) is the space below its category's title,
    // and the bottom margin of the card above it adds to that between groups.
    // Its left margin lines it up with the headings and controls inside the cards.
    mod.widgets.SettingsGroupTitle = Label {
        width: Fill, height: Fit
        margin: Inset{top: 12, bottom: 7, left: 9.25}
        padding: 0
        flow: Flow.Right{wrap: true}
        draw_text +: {
            color: (COLOR_TEXT_MUTED)
            // Bigger than the headings inside the cards, and smaller than the category's title.
            text_style: theme.font_bold { font_size: 13 }
            shrink_to_fit: true
        }
    }

    // A description of a whole group of settings, shown beneath its title.
    mod.widgets.SettingsGroupDescription = mod.widgets.SettingsSectionDescription {
        // Lines up with the title's text above it.
        margin: Inset{top: -6, bottom: 10, right: 5}
        padding: Inset{left: 18.5}
    }

    // A setting's label beside the control that changes it.
    // The control wraps below the label if there isn't room beside it.
    mod.widgets.SettingsRow = View {
        width: Fill, height: Fit
        margin: Inset{top: 4, bottom: 2}
        // `row_align` (not `align.y`) is what centers items within a wrapping row.
        flow: Flow.Right{wrap: true, row_align: RowAlign.Center}
        // Between the label and the control beside it, but not before a control that wraps below the label.
        spacing: 5
    }

    // The label in a `SettingsRow`, whose minimum width lines up the controls of each row in a card.
    mod.widgets.SettingsRowLabel = mod.widgets.SettingsItemLabel {
        // Just wider than "View mode:", the longest label in a card with more than one row.
        width: Fit{min: "min(96px, 100%)", max: "100% + 4px"}
        // No left padding, so it lines up with the other labels and toggles in its card.
        padding: Inset{top: theme.space_1, right: theme.space_1, bottom: theme.space_1}
    }

    // A card that groups related settings together, with a line between each of its shown items.
    mod.widgets.SettingsCard = #(SettingsCard::register_widget(vm)) {
        width: Fill, height: Fit
        flow: Down
        // Sets this group apart from the next one (see `SettingsGroupTitle`).
        margin: Inset{bottom: 10}
        padding: 3
        show_bg: true
        draw_bg +: {
            color: instance((COLOR_SETTINGS_CARD_BG))
            border_color: instance((COLOR_SETTINGS_CARD_BORDER))
            border_size: uniform(1.0)
            border_radius: uniform(5.0)
            // How lit up the highlighted item is (from 0 to 1), and how far its top and bottom are below the card's top.
            highlight: instance(0.0)
            highlight_top: instance(0.0)
            highlight_bottom: instance(0.0)
            color_highlight: uniform((COLOR_SETTINGS_ITEM_HIGHLIGHT))
            pixel: fn() {
                let sdf = Sdf2d.viewport(self.pos * self.rect_size)
                sdf.box(
                    self.border_size
                    self.border_size
                    self.rect_size.x - self.border_size * 2.0
                    self.rect_size.y - self.border_size * 2.0
                    self.border_radius
                )
                // The highlight spans the card's whole width, so the card's own border rounds off its outer corners.
                let y = self.pos.y * self.rect_size.y
                let in_highlight = clamp(y - self.highlight_top + 0.5, 0.0, 1.0) * clamp(self.highlight_bottom - y + 0.5, 0.0, 1.0)
                sdf.fill_keep(self.color.mix(self.color_highlight, in_highlight * self.highlight))
                sdf.stroke(self.border_color, self.border_size)
                return sdf.result
            }
        }
    }

    // One setting (or a few closely related ones) in a card,
    // which lights up when the user jumps to it, like a message that a reply jumps to.
    // Its card draws its highlight, beneath the card's other items.
    mod.widgets.SettingsItem = #(SettingsItem::register_widget(vm)) {
        width: Fill, height: Fit
        flow: Down
        // With the card's padding (3), its sides leave as much space beside a setting's heading as above the heading
        // of a card's first setting. A setting with a button at its top or bottom edge uses 11.5 there instead, which
        // with the button's margin (5) and the card's padding leaves as much space above or below the button as beside it.
        padding: Inset{left: 16.5, right: 16.5, top: 4, bottom: 6}
        max_side_padding: "8% - 6px"
        // The same gray as the label of a disabled toggle or radio button.
        text_color_disabled: (COLOR_TOGGLE_TEXT_DISABLED)
        show_bg: true
        draw_bg +: {
            // How visible the line above this item is, from 0 to 1.
            // It's only shown below another shown item in its card, and fades away beside a highlighted item.
            divider: instance(0.0)
            color_divider: uniform((COLOR_SETTINGS_CARD_BORDER))
            // `Sdf2d` washes out a line this thin, so this fills a whole number of screen pixels instead.
            // The line starts at the left edge of the item's toggles (its padding, their margin, and half their border)
            // and ends as far from the item's right edge. The padding has the same limit as `max_side_padding` above.
            pixel: fn() {
                let p = self.pos * self.rect_size
                let dpi = max(self.draw_pass.dpi_factor, 0.0001)
                if p.y * dpi >= max(floor(dpi + 0.5), 1.0) {
                    return #0000
                }
                let inside = min(p.x, self.rect_size.x - p.x) - min(16.5, self.rect_size.x * 0.08 - 6.0) - 1.0
                let alpha = self.color_divider.a * self.divider * clamp(inside * dpi + 0.5, 0.0, 1.0)
                return vec4(self.color_divider.rgb * alpha, alpha)
            }
        }
    }

    // The search bar atop the sidebar, which searches all of the settings.
    mod.widgets.SettingsSearchBar = RoomFilterInputBar {
        input +: {
            has_mic: false
            text_input +: { empty_text: "Search settings…" }
        }
    }

    // A button in the sidebar's list of categories, with the category's icon and name, which scrolls to that category.
    mod.widgets.SettingsCategoryButton = NavigationBarButton {
        // A long press shows nothing, since these buttons have no tooltips.
        long_press_needs_tooltip: true
        width: Fill, height: Fit
        flow: Right
        align: Align{x: 0.0, y: 0.5}
        padding: Inset{left: 12, right: 10, top: 10, bottom: 10}
        max_side_padding: "3.8vw"
        spacing: 12
        draw_bg +: {
            color_hover: instance((COLOR_FLOATING_ITEM_BG_HOVER))
            color_active: instance((COLOR_BG_ACCENT_TINT))
            border_radius: uniform(4.0)
        }

        icon := Icon {
            margin: 0
            icon_walk: Walk{width: 18, height: 18, margin: 0}
            // The button of the category being viewed is drawn in `COLOR_ACTIVE_PRIMARY_DARKER` instead.
            draw_icon +: { color: (MESSAGE_TEXT_COLOR) }
        }

        label := Label {
            width: Fill, height: Fit, max_lines: 1
            padding: 0
            draw_text +: {
                color: (MESSAGE_TEXT_COLOR)
                text_style: theme.font_regular { font_size: 11.5 }
                shrink_to_fit: true
            }
        }
    }

    // One search result in the sidebar: the name of a setting (or a category) above where it is.
    mod.widgets.SettingsSearchResult = NavigationBarButton {
        // A long press shows nothing, since these buttons have no tooltips.
        long_press_needs_tooltip: true
        width: Fill, height: Fit
        flow: Right
        align: Align{x: 0.0, y: 0.5}
        padding: Inset{left: 12, right: 10, top: 8, bottom: 8}
        draw_bg +: {
            color_hover: instance((COLOR_FLOATING_ITEM_BG_HOVER))
            color_active: instance((COLOR_BG_ACCENT_TINT))
            border_radius: uniform(4.0)
        }

        View {
            width: Fill, height: Fit
            flow: Down
            spacing: 2

            title := Label {
                width: Fill, height: Fit
                padding: 0
                flow: Flow.Right{wrap: true}
                draw_text +: {
                    color: (MESSAGE_TEXT_COLOR)
                    text_style: theme.font_regular { font_size: 11.5 }
                }
            }
            location := Label {
                width: Fill, height: Fit
                padding: 0
                flow: Flow.Right{wrap: true}
                draw_text +: {
                    color: (COLOR_TEXT_MUTED)
                    text_style: theme.font_regular { font_size: 9.5 }
                }
            }
        }
    }
}


/// A card that groups related settings together.
///
/// It draws a line between each pair of its shown [`SettingsItem`]s,
/// so a hidden item never leaves a doubled line or a line at the card's edge.
/// It also draws a highlighted item's highlight, which reaches out to its own border.
#[derive(Script, ScriptHook, Widget)]
pub struct SettingsCard {
    #[deref] view: View,
}

impl Widget for SettingsCard {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        self.view.handle_event(cx, event, scope);
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        // How lit up the most highlighted item is, and where its highlight starts and ends.
        let mut highlight = (0.0f32, 0.0, 0.0);
        // How lit up the shown item above is, if there's one.
        let mut highlight_above = None;
        for (_, child) in self.view.children.iter().filter(|(_, child)| child.visible()) {
            let Some(mut item) = child.borrow_mut::<SettingsItem>() else {
                highlight_above = Some(0.0);
                continue;
            };
            let amount = item.highlight_amount;
            // A line beside a highlighted item would cut across the edge of its highlight.
            item.set_divider(cx, highlight_above.map_or(0.0, |above: f32| 1.0 - above.max(amount)));
            if amount > highlight.0 {
                let (top, bottom) = item.highlight_span;
                highlight = (amount, top, bottom);
            }
            highlight_above = Some(amount);
        }
        let (amount, top, bottom) = highlight;
        self.view.draw_bg.set_dyn_instance(cx, id!(highlight), &[amount]);
        self.view.draw_bg.set_dyn_instance(cx, id!(highlight_top), &[top as f32]);
        self.view.draw_bg.set_dyn_instance(cx, id!(highlight_bottom), &[bottom as f32]);

        let step = self.view.draw_walk(cx, scope, walk);
        if step.is_done() {
            self.measure_highlight_spans(cx);
        }
        step
    }
}

impl SettingsCard {
    /// Remembers where each shown item's highlight would start and end, from where they were just drawn.
    ///
    /// We draw a highlight beneath our items, before they're drawn,
    /// so we use where they were in our last draw (a highlight only starts after one).
    fn measure_highlight_spans(&mut self, cx: &mut Cx) {
        let card_top = self.view.area().rect(cx).pos.y;
        let shown_count = self.view.children.iter().filter(|(_, child)| child.visible()).count();
        for (index, (_, child)) in self.view.children.iter().filter(|(_, child)| child.visible()).enumerate() {
            let Some(mut item) = child.borrow_mut::<SettingsItem>() else { continue };
            let rect = item.view.area().rect(cx);
            // The first and last items' highlights also cover the card's padding above or below them.
            let top = if index == 0 { -HIGHLIGHT_EDGE } else { rect.pos.y - card_top };
            let bottom = if index + 1 == shown_count { HIGHLIGHT_EDGE } else { rect.pos.y + rect.size.y - card_top };
            item.highlight_span = (top, bottom);
        }
    }
}


/// One setting (or a few closely related ones) in a [`SettingsCard`],
/// which lights up when the user jumps to it, and grays out its text while it's disabled.
#[derive(Script, Widget)]
pub struct SettingsItem {
    #[deref] view: View,
    /// The color of this item's descriptions and labels while its setting is disabled.
    #[live] text_color_disabled: Vec4f,
    /// Whether this item's setting is disabled.
    #[rust] is_disabled: bool,
    /// The colors that this item's descriptions and labels have while it's enabled, by their order among its widgets
    /// (see [`Self::recolor_widgets()`]), which we keep while they're grayed out.
    #[rust] enabled_text_colors: Vec<(usize, Vec4f)>,
    /// Whether this item's text must be recolored before its next draw.
    #[rust] is_text_stale: bool,
    /// When the current highlight started, and the next frame we're waiting for to animate it.
    #[rust] highlight: Option<(f64, NextFrame)>,
    /// How lit up this item is, from 0 to 1, which its card draws.
    #[rust] highlight_amount: f32,
    /// How far below its card's top this item's highlight starts and ends, as of the card's last draw.
    #[rust] highlight_span: (f64, f64),
}

impl Widget for SettingsItem {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        if let Some((started_at, next_frame)) = &mut self.highlight
            && next_frame.is_event(event).is_some()
        {
            let elapsed = Cx::monotonic_now() - *started_at;
            if elapsed < HIGHLIGHT_RISE_SECS + HIGHLIGHT_FADE_SECS {
                self.highlight_amount = highlight_amount_at(elapsed);
                *next_frame = cx.new_next_frame();
            } else {
                self.highlight_amount = 0.0;
                self.highlight = None;
            }
            // This also redraws our card, which draws our highlight.
            self.view.redraw(cx);
        }
        self.view.handle_event(cx, event, scope);
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        if std::mem::take(&mut self.is_text_stale) {
            self.recolor_text(cx);
        }
        self.view.draw_walk(cx, scope, walk)
    }
}

impl ScriptHook for SettingsItem {
    fn on_after_apply(
        &mut self,
        _vm: &mut ScriptVm,
        _apply: &Apply,
        _scope: &mut Scope,
        _value: ScriptValue,
    ) {
        // Applying the DSL gave our text back the colors it has while it's enabled.
        self.enabled_text_colors.clear();
        self.is_text_stale = self.is_disabled;
    }
}

impl SettingsItem {
    /// Grays out this item's descriptions and labels, or gives them back their own colors,
    /// to match whether its setting is enabled. Its controls show that themselves.
    pub fn set_enabled(&mut self, cx: &mut Cx, is_enabled: bool) {
        if self.is_disabled == is_enabled {
            self.is_disabled = !is_enabled;
            self.is_text_stale = true;
            self.view.redraw(cx);
        }
    }

    /// Gives this item's descriptions and labels the gray of a disabled setting, or their own colors again.
    fn recolor_text(&mut self, cx: &mut Cx) {
        let children: Vec<WidgetRef> = self.view.children.iter().map(|(_, child)| child.clone()).collect();
        self.recolor_widgets(cx, &children, &mut 0);
        if !self.is_disabled {
            self.enabled_text_colors.clear();
        }
    }

    /// Recolors the descriptions and labels among the given widgets, including those inside views like a row's label,
    /// numbering each widget in order from `index`.
    fn recolor_widgets(&mut self, cx: &mut Cx, widgets: &[WidgetRef], index: &mut usize) {
        for widget in widgets {
            let nested: Option<Vec<WidgetRef>> = widget.borrow::<View>()
                .map(|view| view.children.iter().map(|(_, child)| child.clone()).collect());
            if let Some(nested) = nested {
                self.recolor_widgets(cx, &nested, index);
                continue;
            }
            if let Some(mut html) = widget.borrow_mut::<Html>() {
                let color = self.text_color(*index, html.font_color);
                html.set_font_color(cx, color);
            } else if let Some(mut label) = widget.borrow_mut::<Label>() {
                let color = self.text_color(*index, label.draw_text.color);
                label.set_text_color(cx, color);
            }
            *index += 1;
        }
    }

    /// Returns the color that the widget with the given index should have, given the color it has now.
    fn text_color(&mut self, index: usize, color: Vec4f) -> Vec4f {
        let enabled_color = self.enabled_text_colors.iter().find(|(i, _)| *i == index).map(|(_, color)| *color);
        if self.is_disabled {
            if enabled_color.is_none() {
                self.enabled_text_colors.push((index, color));
            }
            self.text_color_disabled
        } else {
            enabled_color.unwrap_or(color)
        }
    }

    /// Lights this item up, and then slowly fades it back out.
    pub fn highlight(&mut self, cx: &mut Cx) {
        self.highlight = Some((Cx::monotonic_now(), cx.new_next_frame()));
    }

    /// Sets how visible the line above this item is, from 0 to 1.
    fn set_divider(&mut self, cx: &mut Cx, visibility: f32) {
        self.view.draw_bg.set_dyn_instance(cx, id!(divider), &[visibility]);
    }
}

impl SettingsItemRef {
    /// See [`SettingsItem::highlight()`].
    pub fn highlight(&self, cx: &mut Cx) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.highlight(cx);
    }

    /// See [`SettingsItem::set_enabled()`].
    pub fn set_enabled(&self, cx: &mut Cx, is_enabled: bool) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.set_enabled(cx, is_enabled);
    }
}

/// Returns how lit up a highlighted item is (from 0 to 1) the given number of seconds after it started.
///
/// It quickly lights up, then fades out slowly at first and faster towards the end,
/// like a message that a reply jumps to.
fn highlight_amount_at(elapsed: f64) -> f32 {
    let amount = if elapsed < HIGHLIGHT_RISE_SECS {
        1.0 - (1.0 - elapsed / HIGHLIGHT_RISE_SECS).powi(3)
    } else {
        1.0 - ((elapsed - HIGHLIGHT_RISE_SECS) / HIGHLIGHT_FADE_SECS).min(1.0).powi(4)
    };
    amount as f32
}
