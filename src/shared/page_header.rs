//! The header atop a root page, like Settings or AddRoom: the page's title with a close button to its right.
//!
//! Also the title in the header of the pages that are shown atop a root page on mobile.

use makepad_widgets::*;

use crate::utils::{MIN_PHONE_WIDTH, unwrapped_text_width};

/// The space between a page's content and the screen's left and right edges, which its header lines up with.
pub const PAGE_SIDE_PADDING: f64 = 15.0;
/// A mobile header that's narrower than this leaves too little room for its title, even if that takes up two lines.
pub const MIN_WIDTH_FOR_FULL_SIZE_TITLE: f64 = 200.0;
/// The space that the back button takes up, which is also on the other side to keep the title centered.
const BACK_BUTTON_SPACE: f64 = 63.0;
/// The most of a narrow header's width that this space takes up.
const MAX_BACK_BUTTON_SPACE_FRACTION: f64 = 0.28;

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    // Below 300 points, the sides of a page shrink along with the window.
    mod.widgets.MAX_PAGE_SIDE_PADDING = "5vw"

    // In the mobile view mode, the `HideOnScrollView` slides this out of view while the user scrolls the page down.
    // In windows narrower than 275 points, like on a phone with a large UI zoom, its buttons and then its title shrink.
    mod.widgets.PageHeader = View {
        width: Fill, height: Fit
        flow: Down
        padding: Inset{top: 10, left: #(PAGE_SIDE_PADDING), right: #(PAGE_SIDE_PADDING)}
        max_side_padding: (mod.widgets.MAX_PAGE_SIDE_PADDING)

        title_row := View {
            flow: Right,
            width: Fill, height: Fit
            align: Align{y: 0.5}
            spacing: 12,

            // An optional button before the title, like one that shows a sidebar.
            leading_button := RobrixNeutralIconButton {
                visible: false
                width: "min(44px, 16vw)",
                height: "min(44px, 16vw)",
                align: Align{x: 0.5, y: 0.5}
                spacing: 0,
                margin: 0,
                padding: 0,
                icon_walk: Walk{width: "min(20px, 7.27vw)", height: "min(20px, 7.27vw)"}
            }

            title := TitleLabel {
                padding: 0,
                margin: 0,
                max_lines: 3
                draw_text +: {
                    text_style: theme.font_regular {font_size: 18},
                    shrink_to_fit: true
                }
            }

            // The "X" close button on the top right
            close_button := RobrixNeutralIconButton {
                width: "min(44px, 16vw)",
                height: "min(46px, 16.7vw)",
                align: Align{x: 0.5, y: 0.5}
                spacing: 0,
                margin: 0,
                padding: 0,
                draw_icon.svg: (ICON_CLOSE)
                icon_walk: Walk{width: "min(14px, 5.09vw)", height: "min(14px, 5.09vw)"}
            }
        }

        LineH { margin: Inset{top: 10} }
    }

    // The title in the header of a `StackNavigationView`, beside the back button.
    mod.widgets.StackPageTitle = #(StackPageTitle::register_widget(vm)) {
        ..mod.widgets.View

        width: Fill, height: Fit
        align: Align{x: 0.5, y: 0.5}

        title := H4 {
            width: Fill, height: Fit
            margin: 0
            align: Align{x: 0.5, y: 0.5}
            max_lines: 1
            text_overflow: TextOverflow.Ellipsis
            draw_text +: {
                color: (ROOM_NAME_TEXT_COLOR)
            }
        }
    }
}

/// Lets the title in a narrow header take up two lines. In a very narrow header, it also shrinks if that isn't enough.
pub fn fit_title(title: &mut Label, header_width: f64) {
    title.max_lines = if header_width < MIN_PHONE_WIDTH { 2 } else { 1 };
    title.draw_text.shrink_to_fit = header_width < MIN_WIDTH_FOR_FULL_SIZE_TITLE;
}

#[derive(Script, ScriptHook, Widget)]
pub struct StackPageTitle {
    #[source] source: ScriptObjectRef,
    #[deref] view: View,
}

impl Widget for StackPageTitle {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        self.view.handle_event(cx, event, scope);
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        let width = cx.peek_walk_turtle(walk).size.x;
        let left = BACK_BUTTON_SPACE.min(width * MAX_BACK_BUTTON_SPACE_FRACTION);
        let mut right = left;
        if let Some(mut title) = self.view.label(cx, ids!(title)).borrow_mut() {
            fit_title(&mut title, width);
            // Without room for a centered title, it can also use the empty space across from the back button.
            if width < MIN_PHONE_WIDTH && unwrapped_text_width(cx, &title.draw_text, &title.text()) > width - 2.0 * left {
                right = 8.0;
            }
        }
        self.view.layout.padding = Inset { left, right, ..Inset::default() };
        self.view.draw_walk(cx, scope, walk)
    }
}
