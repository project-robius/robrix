//! A text that names people, e.g., "Alice, Bob, and 3 others are typing".
//!
//! If it doesn't fit, its names get shortened evenly before the rest of it,
//! since the rest says what the text is about them.

use std::{fmt, ops::Add};

use makepad_widgets::{Cx, DrawText};
use unicode_segmentation::UnicodeSegmentation;

use crate::utils::unwrapped_text_width;

const ELLIPSIS: &str = "…";
/// How small a text can get in a narrow timeline, where that says more than shortening it.
const MIN_FONT_SCALE: f64 = 0.5;

/// Returns the font scale for a text that's `text_width` wide at its full size and should fit in `max_width`.
///
/// This only shrinks the text if the timeline `is_narrow`.
pub fn font_scale_to_fit(text_width: f64, max_width: f64, is_narrow: bool) -> f32 {
    // One less than the maximum, as rounding errors could otherwise make the scaled text a tiny bit too wide.
    if is_narrow { ((max_width - 1.0) / text_width).clamp(MIN_FONT_SCALE, 1.0) as f32 } else { 1.0 }
}

/// A text that names people, whose names get shortened first if it doesn't fit.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextWithNames {
    /// The parts of the text in order, each with whether it's a name.
    parts: Vec<(String, bool)>,
}

impl TextWithNames {
    /// Returns a text that's just the given name.
    pub fn name(name: impl Into<String>) -> Self {
        Self { parts: vec![(name.into(), true)] }
    }

    /// Joins the given texts into a comma-separated list, like [`crate::utils::join_with_and()`].
    pub fn join_with_and(items: Vec<TextWithNames>) -> Self {
        let num_items = items.len();
        let mut joined = Self::default();
        for (index, item) in items.into_iter().enumerate() {
            joined = match (index, num_items) {
                (0, _) => joined,
                (1, 2) => joined + " and ",
                (index, _) if index + 1 == num_items => joined + ", and ",
                _ => joined + ", ",
            } + item;
        }
        joined
    }

    /// Returns this text, with as much of each name as fits in `max_width` when drawn by `draw_text`.
    ///
    /// The names share whatever width the rest of the text leaves them, but a name that needs less than its share
    /// leaves the rest of it to the others. Each name keeps at least its first character, even if that doesn't fit.
    pub fn fit(&self, cx: &mut Cx, draw_text: &DrawText, max_width: f64) -> String {
        let full_text = self.to_string();
        if !self.parts.iter().any(|(_, is_name)| *is_name) || unwrapped_text_width(cx, draw_text, &full_text) <= max_width {
            return full_text;
        }
        let rest: String = self.parts.iter().filter(|(_, is_name)| !is_name).map(|(text, _)| text.as_str()).collect();
        let mut available = max_width - unwrapped_text_width(cx, draw_text, &rest);
        let mut names: Vec<(usize, f64)> = self.parts.iter().enumerate()
            .filter(|(_, (_, is_name))| *is_name)
            .map(|(index, (name, _))| (index, unwrapped_text_width(cx, draw_text, name)))
            .collect();
        // From the shortest name to the longest, each one takes what it needs, up to an even share of what's left.
        names.sort_by(|(_, a), (_, b)| a.total_cmp(b));
        let num_names = names.len();
        let mut max_widths = vec![f64::INFINITY; self.parts.len()];
        for (num_done, (index, width)) in names.into_iter().enumerate() {
            let share = available / (num_names - num_done) as f64;
            if width > share {
                max_widths[index] = share;
            }
            available -= width.min(share);
        }
        self.parts.iter().zip(max_widths)
            .map(|((text, _), max_width)| if max_width.is_finite() {
                shorten(cx, draw_text, text, max_width)
            } else {
                text.clone()
            })
            .collect()
    }
}

/// Returns as much of the start of the given name as fits in `max_width` with an ellipsis after it,
/// and at least its first character.
fn shorten(cx: &mut Cx, draw_text: &DrawText, name: &str, max_width: f64) -> String {
    let ends: Vec<usize> = name.grapheme_indices(true).map(|(start, grapheme)| start + grapheme.len()).collect();
    if ends.len() < 2 {
        return name.to_owned();
    }
    let shortened = |len: usize| format!("{}{ELLIPSIS}", name[..ends[len - 1]].trim_end());
    // The most characters that fit, found by halving the range in which that number must be.
    let (mut fits, mut too_many) = (1, ends.len());
    while too_many - fits > 1 {
        let len = (fits + too_many) / 2;
        if unwrapped_text_width(cx, draw_text, &shortened(len)) <= max_width {
            fits = len;
        } else {
            too_many = len;
        }
    }
    shortened(fits)
}

impl fmt::Display for TextWithNames {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.parts.iter().try_for_each(|(text, _)| f.write_str(text))
    }
}

impl From<&str> for TextWithNames {
    fn from(text: &str) -> Self {
        Self::from(text.to_owned())
    }
}

impl From<String> for TextWithNames {
    fn from(text: String) -> Self {
        Self { parts: vec![(text, false)] }
    }
}

impl<T: Into<TextWithNames>> Add<T> for TextWithNames {
    type Output = Self;

    fn add(mut self, other: T) -> Self {
        self.parts.extend(other.into().parts);
        self
    }
}
