//! The header atop a root page, like Settings or AddRoom: the page's title with a close button to its right.

use makepad_widgets::*;

/// The space between a page's content and the screen's left and right edges, which its header lines up with.
pub const PAGE_SIDE_PADDING: f64 = 15.0;

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    // In the mobile view mode, the `HideOnScrollView` slides this out of view while the user scrolls the page down.
    mod.widgets.PageHeader = View {
        width: Fill, height: Fit
        flow: Down
        padding: Inset{top: 10, left: #(PAGE_SIDE_PADDING), right: #(PAGE_SIDE_PADDING)}

        title_row := View {
            flow: Right,
            width: Fill, height: Fit
            align: Align{y: 0.5}
            spacing: 12,

            // An optional button before the title, like one that shows a sidebar.
            leading_button := RobrixNeutralIconButton {
                visible: false
                width: Fit,
                height: Fit,
                spacing: 0,
                margin: 0,
                padding: 12,
                icon_walk: Walk{width: 20, height: 20}
            }

            title := TitleLabel {
                padding: 0,
                margin: 0,
                draw_text +: {
                    text_style: theme.font_regular {font_size: 18},
                }
            }

            // The "X" close button on the top right
            close_button := RobrixNeutralIconButton {
                width: Fit,
                height: Fit,
                spacing: 0,
                margin: 0,
                padding: 15,
                draw_icon.svg: (ICON_CLOSE)
                icon_walk: Walk{width: 14, height: 14}
            }
        }

        LineH { margin: Inset{top: 10} }
    }
}
