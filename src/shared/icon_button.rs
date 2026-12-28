use makepad_widgets::*;

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    // The base Robrix button widget.
    // Uses COLOR_ACTIVE_PRIMARY (blue) background with white text by default.
    // See also the preset variants below:
    //   RobrixPositiveIconButton, RobrixNegativeIconButton, RobrixNeutralIconButton.
    mod.widgets.RobrixIconButton = Button {
        width: Fit,
        height: Fit,
        spacing: 10,
        padding: 10,
        align: Align{x: 0, y: 0.5}

        // Disable focus visual styling entirely so that clicking a button
        // and hovering away doesn't leave it stuck on the theme's focus color.
        // This works by keeping the `focus` uniform at 0.0 in both on/off states,
        // so the shader's `mix(color, color_focus, focus)` always evaluates to just `color`.
        animator +: {
            focus: {
                default: @off
                off: AnimatorState {
                    from: {all: Forward {duration: 0.0}}
                    apply: {
                        draw_bg: {focus: 0.0}
                        draw_text: {focus: 0.0}
                    }
                }
                on: AnimatorState {
                    from: {all: Forward {duration: 0.0}}
                    apply: {
                        draw_bg: {focus: 0.0}
                        draw_text: {focus: 0.0}
                    }
                }
            }
            // A disabled button's icon turns gray like its label, instead of fading.
            disabled: {
                default: @off
                off: AnimatorState {
                    from: {all: Forward {duration: 0.0}}
                    apply: {
                        draw_bg: {disabled: 0.0}
                        draw_text: {disabled: 0.0}
                        draw_icon: {disabled: 0.0}
                    }
                }
                on: AnimatorState {
                    from: {all: Forward {duration: 0.2}}
                    apply: {
                        draw_bg: {disabled: 1.0}
                        draw_text: {disabled: 1.0}
                        draw_icon: {disabled: 1.0}
                    }
                }
            }
        }

        draw_bg +: {
            border_size: 0.0
            border_radius: 4.0

            color: (COLOR_ACTIVE_PRIMARY)
            color_hover: (COLOR_ACTIVE_PRIMARY_HOVER)
            color_down: (COLOR_ACTIVE_PRIMARY_DOWN)
            color_disabled: (COLOR_BG_DISABLED)

            border_color: (COLOR_TRANSPARENT)
            border_color_hover: (COLOR_TRANSPARENT)
            border_color_down: (COLOR_TRANSPARENT)
            border_color_focus: (COLOR_TRANSPARENT)
            border_color_disabled: (COLOR_TRANSPARENT)

            // Disable gradient (color_2) by default
            color_2: vec4(-1.0, -1.0, -1.0, -1.0)
            border_color_2: vec4(-1.0, -1.0, -1.0, -1.0)
        }

        draw_icon +: {
            color: (COLOR_TEXT_ON_ACCENT)
            disabled: instance(0.0)
            color_disabled: uniform(COLOR_FG_DISABLED)
            get_color: fn() {
                let base = self.eval_gradient()
                let color = self.color.mix(self.color_disabled, self.disabled)
                return vec4(color.rgb * color.a * base.a, color.a * base.a) * self.opacity
            }
        }
        icon_walk: Walk{width: 16, height: 16}

        draw_text +: {
            color: (COLOR_TEXT_ON_ACCENT)
            color_hover: (COLOR_TEXT_ON_ACCENT)
            color_down: (COLOR_TEXT_ON_ACCENT)
            color_disabled: (COLOR_FG_DISABLED)
            text_style: mod.widgets.REGULAR_TEXT {font_size: 10},
        }
        text: ""
    }

    // Green button for positive/accept actions: joining a room, confirming, accepting an invite.
    mod.widgets.RobrixPositiveIconButton = mod.widgets.RobrixIconButton {
        draw_bg +: {
            border_color: (COLOR_FG_ACCEPT_GREEN)
            border_color_hover: (COLOR_FG_ACCEPT_GREEN)
            border_color_down: (COLOR_FG_ACCEPT_GREEN)
            color: (COLOR_BG_ACCEPT_GREEN)
            color_hover: (COLOR_BG_ACCEPT_GREEN_HOVER)
            color_down: (COLOR_BG_ACCEPT_GREEN_DOWN)
        }
        draw_icon.color: (COLOR_FG_ACCEPT_GREEN)
        draw_text +: {
            color: (COLOR_FG_ACCEPT_GREEN)
            color_hover: (COLOR_FG_ACCEPT_GREEN)
            color_down: (COLOR_FG_ACCEPT_GREEN)
        }
    }

    // Red button for negative/dangerous actions: rejecting, leaving, deleting, blocking.
    mod.widgets.RobrixNegativeIconButton = mod.widgets.RobrixIconButton {
        draw_bg +: {
            border_color: (COLOR_FG_DANGER_RED)
            border_color_hover: (COLOR_FG_DANGER_RED)
            border_color_down: (COLOR_FG_DANGER_RED)
            color: (COLOR_BG_DANGER_RED)
            color_hover: (COLOR_BG_DANGER_RED_HOVER)
            color_down: (COLOR_BG_DANGER_RED_DOWN)
        }
        draw_icon.color: (COLOR_FG_DANGER_RED)
        draw_text +: {
            color: (COLOR_FG_DANGER_RED)
            color_hover: (COLOR_FG_DANGER_RED)
            color_down: (COLOR_FG_DANGER_RED)
        }
    }

    // Gray button for cancel/dismiss actions: canceling, closing, going back.
    mod.widgets.RobrixNeutralIconButton = mod.widgets.RobrixIconButton {
        draw_bg +: {
            border_color: (COLOR_BG_DISABLED)
            border_color_hover: (COLOR_BG_DISABLED)
            border_color_down: (COLOR_BG_DISABLED)
            color: (COLOR_BG_NEUTRAL)
            color_hover: (COLOR_BG_NEUTRAL_HOVER)
            color_down: (COLOR_BG_NEUTRAL_DOWN)
        }
        draw_icon.color: (COLOR_TEXT)
        draw_text +: {
            color: (COLOR_TEXT)
            color_hover: (COLOR_TEXT)
            color_down: (COLOR_TEXT)
        }
    }

    // A small gray button with just a copy icon.
    mod.widgets.SmallCopyButton = mod.widgets.RobrixNeutralIconButton {
        margin: 0,
        padding: 5,
        spacing: 0,
        draw_icon.svg: (ICON_COPY)
        icon_walk: Walk{width: 13, height: 13, margin: 0}
    }
}

/// Sets whether the given icon button can be clicked, and makes it look that way too.
pub fn set_icon_button_enabled(cx: &mut Cx, button: &ButtonRef, is_enabled: bool, icon_color: Vec4f, icon_color_disabled: Vec4f) {
    button.set_enabled(cx, is_enabled);
    button.set_disabled(cx, !is_enabled);
    if let Some(mut button) = button.borrow_mut() {
        button.draw_icon.color = if is_enabled { icon_color } else { icon_color_disabled };
    }
}
