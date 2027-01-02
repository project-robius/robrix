//! A text input used to filter a list of rooms/spaces
//! with a search icon, a microphone button for dictation, and a button to clear the input.

use makepad_widgets::*;
use crate::shared::speech_text_input::{SpeechTextInputWidgetExt, remove_punctuation};

/// Makes room for the search icon.
const LEFT_TEXT_PADDING: f64 = 33.0;
/// In a narrower bar than this, the text gets the search icon's space,
/// since it'd have less than 50 left between that icon and the clear button.
const MIN_WIDTH_FOR_SEARCH_ICON: f64 = 120.0;

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*


    // The little "X" button inside a text input that clears its text, shown only while it has text.
    mod.widgets.ClearTextButton = RobrixNeutralIconButton {
        visible: false,
        margin: 0
        padding: Inset{top: 5, bottom: 5, left: 9, right: 9},
        spacing: 0,
        align: Align{x: 0.5, y: 0.5}
        draw_icon.svg: (ICON_CLOSE)
        icon_walk: Walk{width: Fit, height: 10, margin: 0}
    }

    // A small button that clears the main filter bar, shown next to the rooms and spaces it filtered.
    mod.widgets.ClearFilterButton = RobrixIconButton {
        padding: Inset{top: 6, bottom: 6, left: 10, right: 12}
        spacing: 6
        align: Align{x: 0.5, y: 0.5}
        // Only a tap clears the filter, not a press that scrolls the list it's in.
        enable_long_press: true
        // It disappears once clicked, so it shouldn't still look hovered when it comes back.
        reset_hover_on_click: true
        draw_bg +: {
            color: (COLOR_BG_ACCENT_TINT)
            color_hover: (COLOR_BG_ACCENT_TINT_HOVER)
            color_down: (COLOR_BG_ACCENT_TINT_DOWN)
        }
        draw_icon +: {
            svg: (ICON_CLOSE)
            color: (COLOR_ACTIVE_PRIMARY_DARKER)
        }
        icon_walk: Walk{width: 9, height: 9}
        draw_text +: {
            color: (COLOR_ACTIVE_PRIMARY_DARKER)
            color_hover: (COLOR_ACTIVE_PRIMARY_DARKER)
            color_down: (COLOR_ACTIVE_PRIMARY_DARKER)
            text_style: REGULAR_TEXT {font_size: 9}
        }
        text: "Clear filter"
    }

    // A smaller ClearFilterButton for narrow layouts, with just the X and "Clear".
    mod.widgets.CompactClearFilterButton = mod.widgets.ClearFilterButton {
        padding: 6
        flow: Flow.Right{wrap: true, row_align: RowAlign.Center}
        spacing: 5
        wrap_spacing: 3
        icon_walk: Walk{width: 8, height: 8}
        draw_text +: {
            text_style: REGULAR_TEXT {font_size: 8}
        }
        text: "Clear"
    }

    mod.widgets.RoomFilterInputBar = set_type_default() do #(RoomFilterInputBar::register_widget(vm)) {
        ..mod.widgets.View

        width: Fill,
        height: 35,

        margin: 0
        flow: Overlay
        align: Align{x: 0.0, y: 0.5},

        // This fills the whole bar, so the bar has the same border and highlight as every other text input.
        // Its paddings leave room for the search icon and the buttons, which are drawn on top of it.
        input := SpeechTextInput {
            height: Fill
            text_padding: Inset{top: 0, bottom: 0, left: #(LEFT_TEXT_PADDING), right: 9.5}
            mic_gutter: 36.5
            // The clear button plus the space between it and the mic.
            extra_buttons_width: 32
            are_extra_buttons_in_corner: true
            mic_tooltip: "Filter by voice"
            drop_punctuation: true

            text_input +: {
                height: Fill
                empty_text: "Filter rooms & spaces..."
                autocapitalize: None,

                draw_text +: {
                    text_style: theme.font_regular { font_size: 10 },
                }
            }

            // A smaller microphone button, centred in the single-line bar.
            speech_overlay +: {
                align: Align{x: 1.0, y: 0.5}
                padding: Inset{top: 0, bottom: 0, left: 2, right: 4.5}
                // Only shown while there's text to clear.
                extra_buttons +: {
                    visible: false
                    clear_button := mod.widgets.ClearTextButton { visible: true, margin: Inset{left: 4} }
                }
                speech_button +: {
                    margin: Inset{right: 2}
                    width: 26, height: 26
                    padding: 5
                    icon_walk: Walk{width: 16, height: 16}
                }
            }
        }

        search_icon := View {
            width: Fit, height: Fit
            clip_x: false, clip_y: false
            margin: Inset{left: 10}
            Icon {
                draw_icon +: {
                    svg: (ICON_SEARCH),
                    color: (COLOR_TEXT_INPUT_IDLE),
                }
                icon_walk: Walk{width: 14, height: 14}
            }
        }
    }
}

/// A text input (with a search icon and cancel button) used to filter a list of rooms/spaces.
///
/// See the module-level docs for more detail.
#[derive(Script, Widget)]
pub struct RoomFilterInputBar {
    #[deref] view: View,

    /// Whether this is the app's main filter bar that applies to rooms and spaces.
    /// All other filter bars should set this to false.
    #[live] is_main_filter: bool,

    /// Whether we're too narrow to show the search icon.
    #[rust] is_narrow: bool,
}

impl ScriptHook for RoomFilterInputBar {
    fn on_after_apply(
        &mut self,
        _vm: &mut ScriptVm,
        apply: &Apply,
        _scope: &mut Scope,
        _value: ScriptValue,
    ) {
        // The clear button mirrors "input has text", which is runtime state, not DSL.
        // Re-derive it after every apply walk so the DSL's `visible: false`
        // doesn't reset it.
        if !apply.is_script_reapply() {
            return;
        }
        // The DSL shows the search icon again, which our next draw can undo.
        self.is_narrow = false;
        let cx = _vm.cx_mut();
        let input = self.speech_text_input(cx, ids!(input));
        input.show_extra_buttons(cx, !input.text().is_empty());
    }
}

/// Returns whether the given text contains the given lowercase `keywords` from a filter bar.
///
/// This also looks for them in the text without its punctuation, since voice input leaves that out.
pub fn contains_keywords(text: &str, keywords: &str) -> bool {
    let text = text.to_lowercase();
    text.contains(keywords) || remove_punctuation(&text).contains(keywords)
}

/// Actions emitted by the `RoomFilterInputBar` based on user interaction with it.
#[derive(Clone, Debug, Default)]
pub enum FilterAction {
    /// The user has changed the text entered into the filter bar.
    Changed(String),
    #[default]
    None,
}

impl ActionDefaultRef for FilterAction {
    fn default_ref() -> &'static Self {
        static DEFAULT: FilterAction = FilterAction::None;
        &DEFAULT
    }
}

/// An action emitted by the HomeScreen or RoomsSideBar when the keywords in the
/// main filter input bar (for rooms and spaces) changes.
///
/// This is a separate action type from [`FilterAction`] so that consumers
/// like `RoomsList` and `SpacesBar` only react to filter changes from
/// the home screen's filter bar, ignoring other filter bar instances.
#[derive(Debug)]
pub enum MainFilterAction {
    /// The user changed the home screen's filter text to the given keywords.
    Changed(String),
    /// Request to clear the main filter bar's text, which then emits an empty `Changed` action.
    Clear,
}

impl Widget for RoomFilterInputBar {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        self.view.handle_event(cx, event, scope);
        self.widget_match_event(cx, event, scope);
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        let is_narrow = cx.peek_walk_turtle(walk).size.x < MIN_WIDTH_FOR_SEARCH_ICON;
        if is_narrow != self.is_narrow {
            self.is_narrow = is_narrow;
            self.view.view(cx, ids!(search_icon)).set_visible(cx, !is_narrow);
            self.view.speech_text_input(cx, ids!(input)).set_left_text_padding(cx, (!is_narrow).then_some(LEFT_TEXT_PADDING));
        }
        self.view.draw_walk(cx, scope, walk)
    }
}

impl RoomFilterInputBar {
    /// Returns `Some(keywords)` if the filter text in this filter input bar
    /// was changed in the given `actions`.
    /// The returned keywords are already trimmed of whitespace.
    pub fn changed(&self, actions: &Actions) -> Option<String> {
        if let Some(item) = actions.find_widget_action(self.widget_uid()) {
            if let FilterAction::Changed(keywords) = item.cast() {
                return Some(keywords);
            }
        }
        None
    }
}

impl RoomFilterInputBarRef {
    /// See [`RoomFilterInputBar::changed()`].
    pub fn changed(&self, actions: &Actions) -> Option<String> {
        self.borrow().and_then(|inner| inner.changed(actions))
    }

    /// Clears the filter text (ending any dictation into it) without emitting a `Changed` action.
    pub fn clear(&self, cx: &mut Cx) {
        self.set_text(cx, "");
    }

    /// Sets the filter text (ending any dictation into it) without emitting a `Changed` action.
    pub fn set_text(&self, cx: &mut Cx, text: &str) {
        let Some(inner) = self.borrow() else { return };
        let input = inner.speech_text_input(cx, ids!(input));
        input.set_text(cx, text);
        input.show_extra_buttons(cx, !text.is_empty());
    }
}

impl WidgetMatchEvent for RoomFilterInputBar {
    fn handle_actions(&mut self, cx: &mut Cx, actions: &Actions, _scope: &mut Scope) {
        let input = self.text_input(cx, ids!(input.text_input));
        let clear_button = self.button(cx, ids!(clear_button));

        // Handle user changing the input text
        if let Some(keywords) = input.changed(actions) {
            // Trim whitespace, and only alloc a new string if it was trimmed.
            let keywords_trimmed = keywords.trim();
            let keywords = if keywords_trimmed.len() < keywords.len() {
                keywords_trimmed.to_string()
            } else {
                keywords
            };
            self.speech_text_input(cx, ids!(input)).show_extra_buttons(cx, !keywords.is_empty());
            clear_button.reset_hover(cx);
            if self.is_main_filter {
                cx.action(MainFilterAction::Changed(keywords.clone()));
            }
            cx.widget_action(
                self.widget_uid(),
                FilterAction::Changed(keywords)
            );
        }

        let was_clear_button_clicked = clear_button.clicked(actions);
        let is_clear_requested = self.is_main_filter && actions.iter()
            .any(|action| matches!(action.downcast_ref(), Some(MainFilterAction::Clear)));
        if was_clear_button_clicked || is_clear_requested {
            let speech_text_input = self.speech_text_input(cx, ids!(input));
            speech_text_input.set_text(cx, "");
            speech_text_input.show_extra_buttons(cx, false);
            if was_clear_button_clicked {
                input.set_key_focus(cx);
            }
            if self.is_main_filter {
                cx.action(MainFilterAction::Changed(String::new()));
            }
            cx.widget_action(
                self.widget_uid(),
                FilterAction::Changed(String::new())
            );
        }
    }
}
