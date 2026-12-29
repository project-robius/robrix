//! A label for a user's name, which also shows their user ID if another member of the room has the same name.

use makepad_widgets::{makepad_draw::{shader::draw_text::TextOverflow, turtle::RowAlign}, *};
use matrix_sdk::ruma::{OwnedUserId, UserId};

use crate::utils;

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    // A user's name on one line. If another member of the room has the same name,
    // it's followed by the user's ID in parentheses, in a slightly smaller font.
    mod.widgets.UsernameLabel = #(UsernameLabel::register_widget(vm)) {
        width: Fill, height: Fit
        draw_text +: {
            text_style: USERNAME_TEXT_STYLE {},
            color: (USERNAME_TEXT_COLOR)
        }
    }
}

/// A label for a user's name, which also shows their user ID if another member of the room has the same name.
///
/// It's only as wide as its text, so a clickable name only shows a hand cursor over the text.
/// If the name and the user ID don't both fit, the name gets cut short first,
/// since the user ID is what tells apart users with the same name.
#[derive(Script, ScriptHook, Widget)]
pub struct UsernameLabel {
    #[uid] uid: WidgetUid,
    #[source] source: ScriptObjectRef,
    #[walk] walk: Walk,
    /// Draws both the name and the user ID, the latter in a smaller font.
    #[redraw] #[live] pub draw_text: DrawText,
    /// The user's name, or another text shown in its place (e.g., while it's loading).
    #[live] text: ArcStringMut,
    /// How big the user ID's font is compared to the name's.
    #[live(0.85)] user_id_font_scale: f32,
    /// The space between the name and the user ID.
    #[live(4.0)] spacing: f64,
    /// Whether the user's name can be clicked, in which case hovering over it shows a hand cursor.
    /// Our parent handles the clicks: see [`UsernameLabelRef::clickable_user_at()`].
    #[live] is_clickable: bool,

    /// The user whose name is shown, if any.
    #[rust] user_id: Option<OwnedUserId>,
    /// Whether another member of the room has the same name, in which case the user ID is shown too.
    #[rust] is_ambiguous: bool,
    /// Whether we're on the right side, see [`UsernameLabelRef::set_on_right()`].
    #[rust] is_on_right: bool,
    #[area] #[rust] area: Area,
}

impl Widget for UsernameLabel {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, _scope: &mut Scope) {
        // We only hit-test mouse moves, which never take a press, so that a press on us reaches our parent.
        // It handles clicks on us, since it can tell a single click on us from a double click on itself.
        if self.is_clickable
            && self.user_id.is_some()
            && let Event::MouseMove(_) = event
            && let Hit::FingerHoverIn(_) | Hit::FingerHoverOver(_) = event.hits(cx, self.area)
        {
            cx.set_cursor(MouseCursor::Hand);
        }
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, _scope: &mut Scope, walk: Walk) -> DrawStep {
        let walk = if self.is_on_right {
            cx.begin_turtle(walk, Layout { flow: Flow::right(), align: Align { x: 1.0, y: 0.0 }, ..Layout::default() });
            Walk::fill_fit()
        } else {
            walk
        };
        // We shrink to fit our text, but our walk still says how wide we can be.
        let max_width = cx.turtle().max_width(walk).or_else(|| cx.walk_max_width(walk));
        cx.begin_turtle(
            Walk { width: Size::fit(), ..walk },
            Layout {
                flow: Flow::Right { row_align: RowAlign::Baseline, wrap: false },
                ..Layout::default()
            },
        );
        self.draw_text.max_lines = 1;
        self.draw_text.text_overflow = TextOverflow::Ellipsis;

        let user_id_text = self.user_id.as_ref()
            .filter(|_| self.is_ambiguous)
            .map(|user_id| format!("({user_id})"));
        // How wide the name can be (`None` is as wide as it needs), leaving room for the user ID if it's shown.
        let (name_max_width, user_id_text) = match (max_width, user_id_text) {
            (Some(max_width), Some(user_id_text)) => match self.name_max_width(cx, max_width, &user_id_text) {
                Some(name_max_width) => (Some(name_max_width), Some(user_id_text)),
                // There's no room for the user ID, so the name gets all the room.
                None => (Some(max_width), None),
            },
            (max_width, user_id_text) => (max_width, user_id_text),
        };

        // Text can't be drawn if it's empty.
        let name = if self.text.as_ref().is_empty() { " " } else { self.text.as_ref() };
        let name_rect = self.draw_text.draw_walk(cx, fit_walk(name_max_width), Align::default(), name);
        if let Some(user_id_text) = user_id_text {
            // The user ID gets all the room the name left, which can be a bit more than planned,
            // since a name that's cut short ends at a whole character.
            let walk = Walk {
                margin: Inset { left: self.spacing, ..Inset::default() },
                ..fit_walk(max_width.map(|max_width| max_width - name_rect.size.x - self.spacing))
            };
            self.with_user_id_font(|draw_text| draw_text.draw_walk(cx, walk, Align::default(), &user_id_text));
        }

        cx.end_turtle_with_area(&mut self.area);
        if self.is_on_right {
            cx.end_turtle();
        }
        DrawStep::done()
    }

    fn text(&self) -> String {
        self.text.as_ref().to_owned()
    }

    fn set_text(&mut self, cx: &mut Cx, v: &str) {
        self.set_name(cx, None, v, false);
    }
}

impl UsernameLabel {
    /// Shows the given `name`, followed by the given user's ID if `is_ambiguous` is true.
    fn set_name(&mut self, cx: &mut Cx, user_id: Option<&UserId>, name: &str, is_ambiguous: bool) {
        if self.user_id.as_deref() == user_id && self.text.as_ref() == name && self.is_ambiguous == is_ambiguous {
            return;
        }
        self.user_id = user_id.map(ToOwned::to_owned);
        self.text.as_mut_empty().push_str(name);
        self.is_ambiguous = is_ambiguous;
        self.redraw(cx);
    }

    /// Returns how wide the name can be so that the given user ID still fits after it within `max_width`,
    /// or `None` if there's no room for the user ID.
    ///
    /// The name gets cut short first, but it keeps half of `max_width` (or less, if it needs less).
    fn name_max_width(&mut self, cx: &mut Cx2d, max_width: f64, user_id_text: &str) -> Option<f64> {
        let name_width = utils::unwrapped_text_width(cx, &self.draw_text, self.text.as_ref());
        let (user_id_width, min_user_id_width) = self.with_user_id_font(|draw_text| (
            utils::unwrapped_text_width(cx, draw_text, user_id_text),
            // The user ID can't be cut any shorter than this.
            utils::unwrapped_text_width(cx, draw_text, "(…"),
        ));
        let name_max_width = (max_width - self.spacing - user_id_width).max(name_width.min(max_width / 2.0));
        (max_width - name_width.min(name_max_width) - self.spacing >= min_user_id_width).then_some(name_max_width)
    }

    /// Calls `f` with our `draw_text` set to the user ID's smaller font.
    fn with_user_id_font<R>(&mut self, f: impl FnOnce(&mut DrawText) -> R) -> R {
        let font_size = self.draw_text.text_style.font_size;
        self.draw_text.text_style.font_size = font_size * self.user_id_font_scale;
        let result = f(&mut self.draw_text);
        self.draw_text.text_style.font_size = font_size;
        result
    }
}

/// Returns a walk that fits its content, but is no wider than `max_width`.
fn fit_walk(max_width: Option<f64>) -> Walk {
    Walk {
        width: Size::Fit { min: None, max: max_width.map(FitBound::Abs) },
        ..Walk::fit()
    }
}

impl UsernameLabelRef {
    /// Shows the given user's name, followed by their user ID if `is_ambiguous` is true,
    /// i.e., if another member of the room has the same name.
    pub fn set_user(&self, cx: &mut Cx, user_id: &UserId, name: &str, is_ambiguous: bool) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.set_name(cx, Some(user_id), name, is_ambiguous);
        }
    }

    /// Moves the text to the right side of our width, as a mirror image of our usual layout, or back to the left.
    pub fn set_on_right(&self, is_on_right: bool) {
        if let Some(mut inner) = self.borrow_mut()
            && inner.is_on_right != is_on_right
        {
            inner.is_on_right = is_on_right;
            utils::mirror_inset(&mut inner.walk.margin);
        }
    }

    /// Sets whether the user's name can be clicked.
    pub fn set_clickable(&self, is_clickable: bool) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.is_clickable = is_clickable;
        }
    }

    /// Returns the user whose name this is (and that name), if it can be clicked and the point `abs` is on it.
    pub fn clickable_user_at(&self, cx: &Cx, abs: DVec2) -> Option<(OwnedUserId, String)> {
        let inner = self.borrow()?;
        let user_id = inner.user_id.as_ref().filter(|_| inner.is_clickable)?;
        inner.area.rect(cx).contains(abs).then(|| (user_id.clone(), inner.text.as_ref().to_owned()))
    }
}
