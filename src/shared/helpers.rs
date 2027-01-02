use makepad_widgets::*;

/// The maximum width of a `SmallModal`.
pub const SMALL_MODAL_MAX_WIDTH: f64 = 500.0;

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*


    // Every scroll bar uses this styling.
    mod.widgets.ScrollBar.draw_bg.color = (COLOR_SCROLL_BAR_HANDLE)
    mod.widgets.ScrollBar.draw_bg.color_hover = (COLOR_SCROLL_BAR_HANDLE_HOVER)
    mod.widgets.ScrollBar.draw_bg.color_drag = (COLOR_SCROLL_BAR_HANDLE_DRAG)

    // Every toggle, checkbox, and radio button uses this styling.
    mod.widgets.ToggleFlat.draw_bg.color = (COLOR_TOGGLE_BG)
    mod.widgets.ToggleFlat.draw_bg.color_hover = (COLOR_TOGGLE_BG)
    mod.widgets.ToggleFlat.draw_bg.color_down = (COLOR_TOGGLE_BG)
    mod.widgets.ToggleFlat.draw_bg.color_focus = (COLOR_TOGGLE_BG)
    mod.widgets.ToggleFlat.draw_bg.color_active = (COLOR_TOGGLE_BG)
    mod.widgets.ToggleFlat.draw_bg.color_disabled = (COLOR_TOGGLE_BG_DISABLED)
    mod.widgets.ToggleFlat.draw_bg.border_color = (COLOR_TOGGLE_BORDER)
    mod.widgets.ToggleFlat.draw_bg.border_color_hover = (COLOR_TOGGLE_BORDER_HOVER)
    mod.widgets.ToggleFlat.draw_bg.border_color_down = (COLOR_TOGGLE_BORDER_HOVER)
    mod.widgets.ToggleFlat.draw_bg.border_color_focus = (COLOR_TOGGLE_BORDER_HOVER)
    mod.widgets.ToggleFlat.draw_bg.border_color_active = (COLOR_TOGGLE_BORDER)
    mod.widgets.ToggleFlat.draw_bg.border_color_disabled = (COLOR_TOGGLE_BORDER_DISABLED)

    // ToggleFlat derives from CheckBoxFlat but has its own knob colors.
    mod.widgets.ToggleFlat.draw_bg.mark_color = (COLOR_TOGGLE_MARK)
    mod.widgets.ToggleFlat.draw_bg.mark_color_hover = (COLOR_TOGGLE_MARK)
    mod.widgets.ToggleFlat.draw_bg.mark_color_active = (COLOR_TOGGLE_MARK_ACTIVE)
    mod.widgets.ToggleFlat.draw_bg.mark_color_disabled = (COLOR_TOGGLE_BORDER_DISABLED)

    mod.widgets.RadioButtonFlat.draw_bg.color = (COLOR_TOGGLE_BG)
    mod.widgets.RadioButtonFlat.draw_bg.color_hover = (COLOR_TOGGLE_BG)
    mod.widgets.RadioButtonFlat.draw_bg.color_down = (COLOR_TOGGLE_BG)
    mod.widgets.RadioButtonFlat.draw_bg.color_focus = (COLOR_TOGGLE_BG)
    mod.widgets.RadioButtonFlat.draw_bg.color_active = (COLOR_TOGGLE_BG)
    mod.widgets.RadioButtonFlat.draw_bg.color_disabled = (COLOR_TOGGLE_BG_DISABLED)
    mod.widgets.RadioButtonFlat.draw_bg.border_color = (COLOR_TOGGLE_BORDER)
    mod.widgets.RadioButtonFlat.draw_bg.border_color_hover = (COLOR_TOGGLE_BORDER_HOVER)
    mod.widgets.RadioButtonFlat.draw_bg.border_color_down = (COLOR_TOGGLE_BORDER_HOVER)
    mod.widgets.RadioButtonFlat.draw_bg.border_color_focus = (COLOR_TOGGLE_BORDER_HOVER)
    mod.widgets.RadioButtonFlat.draw_bg.border_color_active = (COLOR_TOGGLE_BORDER)
    mod.widgets.RadioButtonFlat.draw_bg.border_color_disabled = (COLOR_TOGGLE_BORDER_DISABLED)
    mod.widgets.RadioButtonFlat.draw_bg.mark_color_active = (COLOR_TOGGLE_MARK_ACTIVE)

    mod.widgets.DrawCheckLabel.color = (COLOR_TOGGLE_TEXT)
    mod.widgets.DrawCheckLabel.color_hover = (COLOR_TOGGLE_TEXT)
    mod.widgets.DrawCheckLabel.color_down = (COLOR_TOGGLE_TEXT)
    mod.widgets.DrawCheckLabel.color_focus = (COLOR_TOGGLE_TEXT)
    mod.widgets.DrawCheckLabel.color_active = (COLOR_TOGGLE_TEXT)
    mod.widgets.DrawCheckLabel.color_disabled = (COLOR_TOGGLE_TEXT_DISABLED)

    // A checkbox's box is the exception, since it matches our tinted buttons.
    mod.widgets.CheckBoxFlat.draw_bg.color = (COLOR_BG_ACCENT_TINT)
    mod.widgets.CheckBoxFlat.draw_bg.color_hover = (COLOR_BG_ACCENT_TINT_HOVER)
    mod.widgets.CheckBoxFlat.draw_bg.color_down = (COLOR_BG_ACCENT_TINT_DOWN)
    mod.widgets.CheckBoxFlat.draw_bg.color_focus = (COLOR_BG_ACCENT_TINT)
    mod.widgets.CheckBoxFlat.draw_bg.color_active = (COLOR_BG_ACCENT_TINT)
    mod.widgets.CheckBoxFlat.draw_bg.color_disabled = (COLOR_BG_NEUTRAL)
    mod.widgets.CheckBoxFlat.draw_bg.border_color = (COLOR_TOGGLE_BORDER)
    mod.widgets.CheckBoxFlat.draw_bg.border_color_hover = (COLOR_TOGGLE_BORDER_HOVER)
    mod.widgets.CheckBoxFlat.draw_bg.border_color_down = (COLOR_TOGGLE_BORDER_HOVER)
    mod.widgets.CheckBoxFlat.draw_bg.border_color_focus = (COLOR_TOGGLE_BORDER_HOVER)
    mod.widgets.CheckBoxFlat.draw_bg.border_color_active = (COLOR_TOGGLE_BORDER)
    mod.widgets.CheckBoxFlat.draw_bg.border_color_disabled = (COLOR_TOGGLE_BORDER_DISABLED)
    mod.widgets.CheckBoxFlat.draw_bg.mark_color_active = (COLOR_ACTIVE_PRIMARY_DARKER)

    // The scroll bar used by all lists (like portallists).
    mod.widgets.ListScrollBar = ScrollBar { bar_size: 9 }

    // A text input widget styled for Robrix.
    mod.widgets.RobrixTextInput = TextInput {
        width: Fill, height: Fit
        flow: Flow.Right{wrap: true},
        align: Align{y: 0.5}
        margin: 0,
        padding: 10,
        scroll_bar_inset: (mod.widgets.TEXT_INPUT_SCROLL_BAR_INSET)

        draw_bg +: {
            border_radius: 4.0 // was previously 2.0
            border_size: 1.0

            color: (mod.widgets.COLOR_PRIMARY)
            color_hover: (mod.widgets.COLOR_PRIMARY)
            color_focus: (mod.widgets.COLOR_PRIMARY)
            color_down: (mod.widgets.COLOR_PRIMARY)
            color_empty: (mod.widgets.COLOR_PRIMARY)
            color_disabled: (mod.widgets.COLOR_BG_DISABLED)

            border_color: (mod.widgets.COLOR_TEXT_INPUT_BORDER)
            border_color_hover: (mod.widgets.COLOR_TEXT_INPUT_BORDER_HOVER)
            border_color_focus: (mod.widgets.COLOR_ACTIVE_PRIMARY_DARKER)
            border_color_down: (mod.widgets.COLOR_ACTIVE_PRIMARY_DARKER)
            border_color_empty: (mod.widgets.COLOR_TEXT_INPUT_BORDER)
            border_color_disabled: (mod.widgets.COLOR_FG_DISABLED)

            color_2: vec4(-1.0, -1.0, -1.0, -1.0) // don't use color_2*
            border_color_2: vec4(-1.0, -1.0, -1.0, -1.0) // don't use border_color_2*
        }

        draw_selection +: {
            color: mod.widgets.COLOR_SELECT_TEXT
            // color: mix(mod.widgets.COLOR_BG_DISABLED, mod.widgets.COLOR_SELECT_TEXT, 0.5)
            color_hover:  (mod.widgets.COLOR_SELECT_TEXT)
            color_focus:  (mod.widgets.COLOR_SELECT_TEXT)
            color_down:  (mod.widgets.COLOR_SELECT_TEXT)
            color_empty:  (mod.widgets.COLOR_SELECT_TEXT)
            color_disabled: (mod.widgets.COLOR_SELECT_TEXT)
        }

        draw_cursor +: {
            color: (mod.widgets.MESSAGE_TEXT_COLOR)
        }

        draw_text +: {
            color: (mod.widgets.MESSAGE_TEXT_COLOR),
            color_hover: (mod.widgets.MESSAGE_TEXT_COLOR),
            color_focus: (mod.widgets.MESSAGE_TEXT_COLOR),
            color_down: (mod.widgets.MESSAGE_TEXT_COLOR),
            color_disabled: (mod.widgets.COLOR_FG_DISABLED),
            color_empty: (COLOR_TEXT_INPUT_PLACEHOLDER),
            color_empty_hover: (COLOR_TEXT_INPUT_PLACEHOLDER_HOVER),
            color_empty_focus: (COLOR_TEXT_INPUT_PLACEHOLDER_FOCUS),

            text_style: mod.widgets.MESSAGE_TEXT_STYLE {},
        }
    }

    // A read-only CodeView with our light-theme syntax highlighting colors.
    mod.widgets.LightCodeView = mod.widgets.CodeView {
        editor +: {
            word_wrap: true
            scroll_bars +: {
                show_scroll_x: false
                scroll_bar_y.drag_scrolling: true
            }
            draw_bg +: { color: (mod.widgets.COLOR_TRANSPARENT) }
            draw_selection +: {
                color: (mod.widgets.COLOR_SELECT_TEXT)
                color_focus: (mod.widgets.COLOR_SELECT_TEXT)
            }

            // Light mode syntax highlighting (inspired by GitHub Light / VS Code Light+)
            token_colors +: {
                whitespace: (COLOR_CODE_WHITESPACE),                   // Gray for whitespace markers
                delimiter: (COLOR_CODE_DELIMITER),                     // Dark gray for punctuation
                delimiter_highlight: (COLOR_CODE_DELIMITER_HIGHLIGHT), // Blue for highlighted delimiters
                error_decoration: (COLOR_CODE_ERROR_DECORATION),       // Red for errors
                warning_decoration: (COLOR_CODE_WARNING_DECORATION),   // Dark yellow/amber for warnings

                unknown: (COLOR_CODE_TEXT),                            // Default dark text
                branch_keyword: (COLOR_CODE_BRANCH_KEYWORD),           // Red/pink for keywords (if, else, match)
                constant: (COLOR_CODE_CONSTANT),                       // Blue for constants
                identifier: (COLOR_CODE_IDENTIFIER),                   // Dark gray for variables
                loop_keyword: (COLOR_CODE_LOOP_KEYWORD),               // Red/pink for loop keywords
                number: (COLOR_CODE_NUMBER),                           // Blue for numbers
                other_keyword: (COLOR_CODE_OTHER_KEYWORD),             // Red/pink for other keywords
                punctuator: (COLOR_CODE_PUNCTUATOR),                   // Dark gray for punctuation
                string: (COLOR_CODE_STRING),                           // Green for strings
                function: (COLOR_CODE_FUNCTION),                       // Purple for functions
                macro_identifier: (COLOR_CODE_MACRO_IDENTIFIER),       // Purple: a macro reads as a call
                attribute: (COLOR_CODE_ATTRIBUTE),                     // Purple for #[derive(..)] and friends
                typename: (COLOR_CODE_TYPENAME),                       // Orange for types
                comment: (COLOR_CODE_COMMENT),                         // Gray for comments
            }
        }
    }

    // A read-only CodeView with light-theme color without any syntax highlighting.
    mod.widgets.PlainCodeView = mod.widgets.LightCodeView {
        editor +: {
            token_colors +: {
                whitespace: (COLOR_CODE_TEXT),
                delimiter: (COLOR_CODE_TEXT),
                delimiter_highlight: (COLOR_CODE_TEXT),
                error_decoration: (COLOR_CODE_TEXT),
                warning_decoration: (COLOR_CODE_TEXT),
                unknown: (COLOR_CODE_TEXT),
                branch_keyword: (COLOR_CODE_TEXT),
                constant: (COLOR_CODE_TEXT),
                identifier: (COLOR_CODE_TEXT),
                loop_keyword: (COLOR_CODE_TEXT),
                number: (COLOR_CODE_TEXT),
                other_keyword: (COLOR_CODE_TEXT),
                punctuator: (COLOR_CODE_TEXT),
                string: (COLOR_CODE_TEXT),
                function: (COLOR_CODE_TEXT),
                macro_identifier: (COLOR_CODE_TEXT),
                attribute: (COLOR_CODE_TEXT),
                typename: (COLOR_CODE_TEXT),
                comment: (COLOR_CODE_TEXT),
            }
        }
    }


    mod.widgets.TitleLabel = Label {
        width: Fill, height: Fit
        margin: Inset{top: 5},
        align: Align{x: 0.0, y: 0.5}
        flow: Flow.Right{wrap: true},
        draw_text +: {
            text_style: TITLE_TEXT {font_size: 15},
            color: (COLOR_TEXT_TITLE)
        }
    }

    mod.widgets.SubsectionLabel = Label {
        width: Fill, height: Fit
        margin: Inset{top: 5},
        align: Align{x: 0.0, y: 0.5}
        flow: Flow.Right { wrap: true },
        draw_text +: {
            color: (COLOR_TEXT),
            text_style: theme.font_bold { font_size: 13 },
        }
    }

    mod.widgets.LineH = RoundedView {
        width: Fill,
        height: 2.0,
        margin: 0.0,
        padding: 0.0, spacing: 0.0
        show_bg: true
        draw_bg.color: (COLOR_DIVIDER_DARK)
    }

    // A light divider between the items of a side pane, with round ends.
    mod.widgets.PaneItemDivider = View {
        width: Fill, height: 2
        show_bg: true
        draw_bg +: {
            color: (COLOR_DIVIDER)
            pixel: fn() {
                // This is in screen pixels. The line is a whole number of them thick, so that all of these lines look the same.
                let dpi = max(self.draw_pass.dpi_factor, 0.0001)
                let p = self.pos * self.rect_size * dpi
                let radius = 0.5 * max(floor(1.5 * dpi + 0.5), 1.0)
                let y = floor(p.y) + 0.5 - radius
                if abs(y) > radius {
                    return #0000
                }
                // The ends are as soft as the edges of an `Sdf2d` shape, so that they line up with the button or avatar above them.
                let end = radius - sqrt(radius * radius - y * y)
                let x = min(p.x, self.rect_size.x * dpi - p.x)
                let alpha = self.color.a * clamp((x - end) * 0.7071, 0.0, 1.0)
                return vec4(self.color.rgb * alpha, alpha)
            }
        }
    }

    mod.widgets.Filler = View { width: Fill, height: Fill }

    mod.widgets.FillerX = View { width: Fill, height: Fit }
    mod.widgets.FillerY = View { width: Fit,  height: Fill }

    // A cancel icon to be displayed next to a room's name when the room is tombstoned.
    mod.widgets.TombstoneIcon = View {
        width: 19, height: 19,
        visible: false,

        icon := Icon {
            width: Fill, height: Fill,
            align: Align{x: 0.5, y: 0.5}
            draw_icon +: {
                svg: (ICON_TOMBSTONE)
                color: (COLOR_FG_DANGER_RED)
            }
            icon_walk: Walk{ width: 15, height: 15 }
        }
    }


    // A green circle with a white checkmark, which says that something was sent, like the newest message that the user sent.
    mod.widgets.SentCheckmark = CircleView {
        width: 15, height: 15,
        align: Align{x: 0.5, y: 0.5}
        show_bg: true,
        draw_bg.color: (COLOR_BG_ACCEPT_GREEN_SOLID)

        check := Icon {
            draw_icon +: {
                svg: (ICON_CHECKMARK),
                color: (COLOR_TEXT_ON_ACCENT),
            }
            icon_walk: Walk{width: 8.5, height: Fit}
        }
    }

    // The "Sent" that goes after a `SentCheckmark`.
    mod.widgets.SentLabel = Label {
        padding: 0,
        margin: 0,
        flow: Flow.Right { wrap: false },
        draw_text +: {
            text_style: theme.font_regular { font_size: 9.5 },
            color: (COLOR_FG_ACCEPT_GREEN),
        }
        text: "Sent"
    }

    // The margin around every modal, which also keeps it out of the device's unsafe areas.
    mod.widgets.MODAL_MARGIN = Inset {
        top: max(30, mod.widgets.SAFE_INSET_PAD_TOP),
        bottom: max(30, mod.widgets.SAFE_INSET_PAD_BOTTOM),
        left: max(15, mod.widgets.SAFE_INSET_PAD_LEFT),
        right: max(15, mod.widgets.SAFE_INSET_PAD_RIGHT),
    }

    // The base widget definition used for all "small" modals in Robrix.
    mod.widgets.SmallModal = RoundedView {
        width: Fill { max: #(SMALL_MODAL_MAX_WIDTH) }
        height: Fit { max: FitBound.Rel{base: Base.Full, factor: 1.0} }
        margin: (mod.widgets.MODAL_MARGIN)
        padding: Inset{top: 30, right: 25, bottom: 20, left: 25}
        // Below 320 points, the narrowest phone's width, the sides shrink along with the window.
        max_side_padding: "8%"
        flow: Down

        // Make the modal scrollable for cases when it's too tall for the app window.
        scroll_bars: ScrollBars {
            show_scroll_x: false
            show_scroll_y: true
            scroll_bar_y.drag_scrolling: true
        }

        show_bg: true
        draw_bg +: {
            color: (COLOR_BG_FLOATING)
            border_radius: 4.0
        }
    }

    // The base widget definition used for all "large" modals in Robrix.
    mod.widgets.LargeModal = RoundedView {
        ..mod.widgets.SmallModal

        width: Fill { max: 1000 }
        align: Align{x: 0.5, y: 0}
        padding: Inset{top: 20, right: 25, bottom: 20, left: 25}
        draw_bg +: {
            border_radius: 6.0
            border_size: 0.0
        }
    }

    mod.widgets.ModalTitle = Label {
        width: Fill, height: Fit
        flow: Flow.Right{wrap: true}
        align: Align{x: 0.5}
        margin: Inset{bottom: 17}
        draw_text +: {
            text_style: TITLE_TEXT {font_size: 13},
            color: (COLOR_TEXT_TITLE)
            shrink_to_fit: true
        }
    }

    // The width of a modal's buttons, so that short ones aren't too small.
    mod.widgets.MODAL_BUTTON_WIDTH = Fit{min: "min(120px, 100%)", max: "100%"}

    // A modal body or description label, which fills the width and wraps.
    mod.widgets.ModalBody = Label {
        width: Fill, height: Fit
        flow: Flow.Right{wrap: true}
        draw_text +: {
            text_style: REGULAR_TEXT {font_size: 11.5},
            color: (COLOR_TEXT_BODY)
        }
    }

    // A warning shown beneath a modal's body, only when it applies.
    mod.widgets.ModalWarning = mod.widgets.ModalBody {
        visible: false
        margin: Inset{top: 8}
        draw_text +: { color: (COLOR_TEXT_WARNING_NOT_FOUND) }
    }

    // A checkbox within a modal, whose label wraps beside its box.
    mod.widgets.ModalCheckBox = CheckBoxFlat {
        width: Fill, height: Fit
        flow: Flow.Right{wrap: true}
        // The box is taller than a line of text, so its edges get cut off without this.
        padding: Inset{top: 2, bottom: 2}
        label_walk +: { margin: Inset{left: 30} }
        draw_bg +: { size: 20.0 }
        draw_text +: {
            color: (COLOR_TEXT_BODY)
            color_hover: (COLOR_TEXT_BODY)
            color_down: (COLOR_TEXT_BODY)
            color_focus: (COLOR_TEXT_BODY)
            color_active: (COLOR_TEXT_BODY)
            text_style: REGULAR_TEXT {font_size: 11}
        }
    }

    // A modal buttons row that fills the width, is right-aligned,
    // and wraps to the next line.
    mod.widgets.ModalButtonsRow = View {
        width: Fill, height: Fit
        flow: Flow.Right{wrap: true}
        align: Align{x: 1.0, y: 0.5}
        spacing: 15
        // Along with the modal's own bottom padding, this adds up to the same space as beside the buttons.
        padding: Inset{bottom: 5}

        // Sets the buttons apart from the modal's content above them.
        // Below 320 points, the narrowest phone's width, this shrinks along with the window.
        space_above := View { width: Fill, height: "clamp(10px, 25vw - 40px, 40px)" }
    }
}
