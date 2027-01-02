//! A button that underlines the words of its text that say what it opens or copies.

use makepad_widgets::{text::selection::{Cursor, Selection}, *};

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    mod.widgets.UnderlinedButton = #(UnderlinedButton::register_widget(vm)) {
        ..mod.widgets.RobrixIconButton
    }
}

/// A [`Button`] that underlines its text, or just the words at the end of it, see [`UnderlinedButtonRef::show_text()`].
#[derive(Script, ScriptHook, Widget)]
pub struct UnderlinedButton {
    #[deref] button: Button,
    // The button keeps these three to itself, but they have the same names there, so they get the same values.
    // Only the padding must have all four sides, since the button has its own defaults for the others.
    #[live] draw_text: DrawText,
    #[live] label_align: Align,
    #[live] padding: Inset,
    #[live] draw_underline: DrawColor,
    /// Where the underlined words start in the button's text.
    #[rust] words_start: usize,
}

impl Widget for UnderlinedButton {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        self.button.handle_event(cx, event, scope);
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        if !self.button.visible() {
            return DrawStep::done();
        }
        // We lay out the text again with as much room as it has in the button, so that it wraps in the same places.
        let max_width = cx.walk_max_width(walk);
        let _ = self.button.draw_walk(cx, scope, walk);
        let rect = self.button.area().rect(cx);
        let max_text_width = max_width
            .or((!walk.width.is_fit()).then_some(rect.size.x))
            .map(|width| (width - self.padding.left - self.padding.right) as f32);
        let text_pos = rect.pos + dvec2(self.padding.left, self.padding.top);
        let text = self.button.text();
        self.draw_underline.color = self.draw_text.color;
        self.draw_underline.color.w *= 0.65;
        // This is about half a point, but always a whole number of screen pixels, so that the line is sharp.
        let dpi_factor = cx.current_dpi_factor();
        let thickness = (0.5 * dpi_factor).round().max(1.0) / dpi_factor;
        let laidout_text = self.draw_text.layout(cx, 0.0, 0.0, max_text_width, true, self.label_align, &text);
        for row in &laidout_text.rows {
            let row_start = row.text.start_in_parent();
            let (start, end) = (self.words_start.max(row_start), row_start + row.text.trim_end().len());
            if start >= end { continue }
            let words = Selection {
                anchor: Cursor { index: start, prefer_next_row: true },
                cursor: Cursor { index: end, prefer_next_row: false },
            };
            // Words with right-to-left text in them can be in several places.
            for words in laidout_text.selection_rects(words) {
                let left = row.origin_in_lpxs.x + words.rect_in_lpxs.origin.x;
                // The line ends half a point below the text, however thick it is.
                let bottom = row.origin_in_lpxs.y - row.descender_in_lpxs + 0.5;
                self.draw_underline.draw_abs(cx, Rect {
                    pos: (text_pos + dvec2(left as f64, bottom as f64 - thickness)).dpi_snap(dpi_factor),
                    size: dvec2(words.rect_in_lpxs.size.width as f64, thickness),
                });
            }
        }
        DrawStep::done()
    }

    fn text(&self) -> String {
        self.button.text()
    }

    fn set_text(&mut self, cx: &mut Cx, v: &str) {
        self.words_start = 0;
        self.button.set_text(cx, v);
    }
}

impl UnderlinedButtonRef {
    /// See [`Button::clicked()`].
    pub fn clicked(&self, actions: &Actions) -> bool {
        self.borrow().is_some_and(|inner| inner.button.clicked(actions))
    }

    /// Shows `text` followed by `words`, and only underlines the latter.
    pub fn show_text(&self, cx: &mut Cx, text: &str, words: &str) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.button.set_text(cx, &format!("{text}{words}"));
        inner.words_start = text.len();
    }
}
