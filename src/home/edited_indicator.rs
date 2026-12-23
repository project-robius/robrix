//! An indicator that is shown nearby a message that has been edited.
//!
//! This widget is basically just a clickable label that shows the text "edited"
//! with an underline to indicate that it is clickable, or "editing..." until the user's own edit has been sent.
//! Upon hover, it shows a tooltip with the date and time when the message was edited.
//!
//! On click, this widget opens a scrollable modal dialog that shows the full edit history
//! of the message, including all previous content versions and their timestamps
//! (see [`EditHistoryModal`](super::edit_history_modal::EditHistoryModal)).

use chrono::{DateTime, Local};
use makepad_widgets::*;
use matrix_sdk_ui::timeline::EventTimelineItem;

use crate::{home::send_status_indicator::unsent_edit_state, utils::{self, unix_time_millis_to_datetime}};

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*


    mod.widgets.EDITED_INDICATOR_FONT_SIZE = 9.5

    mod.widgets.EditedIndicator = #(EditedIndicator::register_widget(vm)) {
        visible: false, // default to hidden
        width: Fit, height: Fit
        flow: Right,
        padding: 0,
        margin: Inset{ top: 5 }

        cursor: MouseCursor.Hand,

        edit_html := Html {
            width: Fit, height: Fit
            flow: Flow.Right { wrap: false },
            padding: 0,
            margin: 0,

            font_size: (mod.widgets.EDITED_INDICATOR_FONT_SIZE),
            font_color: (COLOR_INPUT_BAR_ADD_BUTTON_ICON),
            body: "<i><u>edited</u></i>",
        }
    }
}

/// A interactive label that indicates a message has been edited.
#[derive(Script, ScriptHook, Widget)]
pub struct EditedIndicator {
    #[deref] view: View,
    #[rust] latest_edit_ts: Option<DateTime<Local>>,
    /// Whether the latest edit is one of the user's own that hasn't been sent yet.
    #[rust] is_unsent: bool,
}

impl Widget for EditedIndicator {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        self.view.handle_event(cx, event, scope);

        let area = self.view.area();
        let should_hover_in = match event.hits(cx, area) {
            Hit::FingerLongPress(_) => {
                utils::long_press_feedback(cx);
                true
            }
            Hit::FingerHoverIn(..) => true,
            Hit::FingerUp(fue) if fue.is_over && fue.is_primary_hit() && fue.was_tap() => {
                // The edit history modal covers this indicator, so its tooltip would only be in the way.
                cx.widget_action(self.widget_uid(), TooltipAction::HoverOut);
                cx.widget_action(self.widget_uid(), EditedIndicatorAction::ShowEditHistory);
                false
            }
            Hit::FingerHoverOut(_) => {
                cx.widget_action(self.widget_uid(),  TooltipAction::HoverOut);
                false
            }
            _ => false,
        };
        if should_hover_in {
            let text = if self.is_unsent {
                "Your edit hasn't been sent yet.".to_string()
            } else if let Some(ts) = self.latest_edit_ts.as_ref() {
                format!("Last edited {}", format_edit_time(ts))
            } else {
                "Last edit time unknown".to_string()
            };
            cx.widget_action(
                self.widget_uid(), 
                TooltipAction::HoverIn {
                    text,
                    widget_rect: area.rect(cx),
                    options: CalloutTooltipOptions {
                        position: TooltipPosition::Right,
                        ..Default::default()
                    }
                },
            );
        }
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        self.view.draw_walk(cx, scope, walk)
    }
}

impl EditedIndicator {
    /// Sets this indicator to show the timestamp of the latest edit of the given `EventTimelineItem`,
    /// or that this edit hasn't been sent yet.
    pub fn set_latest_edit(&mut self, cx: &mut Cx, event_tl_item: &EventTimelineItem) {
        // Always replace the old time, since this indicator may have shown a different message before.
        self.latest_edit_ts = event_tl_item
            .latest_edit_json()
            .and_then(|json| json.deserialize().ok())
            .and_then(|aste| unix_time_millis_to_datetime(aste.origin_server_ts()));
        self.is_unsent = unsent_edit_state(event_tl_item).is_some();
        let html = if self.is_unsent { "<i><u>editing...</u></i>" } else { "<i><u>edited</u></i>" };
        self.view.html(cx, ids!(edit_html)).set_text(cx, html);
        self.visible = true;
        self.redraw(cx);
    }
}

impl EditedIndicatorRef {
    /// See [`EditedIndicator::set_latest_edit()`].
    pub fn set_latest_edit(&self, cx: &mut Cx, event_tl_item: &EventTimelineItem) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.set_latest_edit(cx, event_tl_item);
        }
    }

    /// Returns whether this indicator was clicked, meaning that its message's edit history should be shown.
    pub fn clicked(&self, actions: &Actions) -> bool {
        // A click also hides our tooltip, so this isn't the only action we emit for it.
        !self.is_empty() && actions.filter_widget_actions(self.widget_uid())
            .any(|action| matches!(action.cast(), EditedIndicatorAction::ShowEditHistory))
    }
}

/// Formats the time of a message's edit (or of the original message),
/// e.g., "Tue Dec 15, 2026, 03:04:12 PM".
pub fn format_edit_time(time: &DateTime<Local>) -> String {
    // TODO: use pure_rust_locales crate to format the time based on the chosen Locale.
    time.format("%a %b %-d, %Y, %r").to_string()
}


/// Actions emitted by an `EditedIndicator` widget.
#[derive(Clone, Debug, Default)]
pub enum EditedIndicatorAction {
    /// The indicator was clicked, and thus we should open
    /// a modal/dialog showing the message's full edit history.
    ShowEditHistory,
    #[default]
    None,
}
