use makepad_widgets::*;
use matrix_sdk::ruma::{EventId, OwnedEventId};

use crate::{home::room_screen::RoomLink, sliding_sync::TimelineRequestSender};


script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*


    // This shrinks in windows lower than 500 points, which keeps the button below it in view.
    let Gap = View { width: Fill, height: "clamp(4px, 36vh - 140px, 40px)" }

    mod.widgets.LoadingPane = set_type_default() do #(LoadingPane::register_widget(vm)) {
        ..mod.widgets.SolidView

        visible: false,
        flow: Overlay,
        width: Fill,
        height: Fill,
        align: Align{x: 0.5, y: 0.5}

        show_bg: true
        draw_bg +: {
            color: (COLOR_LOADING_PANE_OVERLAY_BG)
        }

        main_content := RoundedView {
            flow: Down
            width: Fill {max: 400}
            height: Fit{max: "100%"}
            padding: Inset{top: 25, right: 30 bottom: 30 left: 45}
            max_side_padding: "18% - 12px"
            spacing: 10
            // This only scrolls in a window that's too low for everything in it.
            scroll_bars: mod.widgets.ScrollBars {
                show_scroll_x: false show_scroll_y: true
                scroll_bar_y.drag_scrolling: true
            }

            show_bg: true
            draw_bg +: {
                color: (COLOR_BG_FLOATING)
                border_radius: 4.0
            }

            title_view := View {
                width: Fill,
                height: Fit,
                flow: Down
                align: Align{x: 0.5, y: 0.0}

                title := Label {
                    width: Fit{max: "100%"}
                    flow: Flow.Right{wrap: true}
                    align: Align{x: 0.5}
                    text: "Loading content..."
                    draw_text +: {
                        text_style: TITLE_TEXT {font_size: 13},
                        color: (COLOR_TEXT_TITLE)
                        shrink_to_fit: true
                    }
                }
                Gap {}
            }

            body := View {
                width: Fill,
                height: Fit, // TODO: ideally this would be a range, maybe like 300-500 px
                flow: Down,

                status := Label {
                    width: Fill,
                    height: Fit,
                    flow: Flow.Right{wrap: true},
                    draw_text +: {
                        text_style: REGULAR_TEXT {
                            font_size: 11.5,
                        },
                        color: (COLOR_TEXT_BODY)
                    }
                }
                Gap {}

                View {
                    width: Fill, height: Fit
                    flow: Right,
                    align: Align{x: 1.0, y: 0.5}
                    spacing: 20

                    cancel_button := RobrixNegativeIconButton {
                        align: Align{x: 0.5, y: 0.5}
                        padding: 15
                        icon_walk: Walk{width: 0, height: 0 }
                        text: "Cancel"
                    }
                }
            }
        }
    }
}


/// The error shown when a jumped-to event can't be found.
/// `noun` is what the search covered, i.e. "room" or "thread".
fn jump_target_not_found_msg(noun: &str) -> String {
    format!("Couldn't find that event in this {noun}'s history.\n\n\
        It may have been deleted, or the homeserver may not be able to return it.")
}


/// The state of a LoadingPane: the possible tasks that it may be performing.
#[derive(Default)]
enum LoadingPaneState {
    /// The room is being backwards paginated until the target event is reached.
    BackwardsPaginateUntilEvent {
        target_event_id: OwnedEventId,
        /// A human-friendly description of what message/event we're searching for.
        description: String,
        /// The number of events paginated so far, which is only used to display progress.
        events_paginated: usize,
        /// "room" or "thread", used when telling the user we couldn't find the event.
        timeline_noun: &'static str,
        /// The sender for timeline requests for the room that is showing this modal.
        /// This is used to inform the `timeline_subscriber_handler` that the user has
        /// cancelled the request, so that it can stop looking for the target event.
        ///
        /// This is `None` if it isn't looking for it, because the room screen itself does.
        request_sender: Option<TimelineRequestSender>,
    },
    /// We're resolving a link to a room (or space); see [`RoomLink`] for more.
    ResolvingLink(RoomLink),
    /// The loading pane is displaying an error message until the user closes it.
    Error(String),
    /// The LoadingPane is not doing anything and can be hidden.
    #[default]
    None,
}
impl Drop for LoadingPaneState {
    fn drop(&mut self) {
        // upon drop, tell the background async task to stop looking for the target event,
        // because the UI side no longer cares about it (the user closed the room, thread, or loading pane).
        let Self::BackwardsPaginateUntilEvent { target_event_id, request_sender: Some(request_sender), .. } = self else { return };
        request_sender.send_if_modified(|req| {
            let initial_len = req.backwards_paginate.len();
            req.backwards_paginate.retain(|r| &r.target_event_id != target_event_id);
            req.backwards_paginate.len() != initial_len
        });
    }
}


#[derive(Script, ScriptHook, Widget)]
pub struct LoadingPane {
    #[deref] view: View,
    #[rust] state: LoadingPaneState,
    #[rust] orig_key_focus_area: Option<Area>,
    /// Hold a cancel scope while this pane is shown, so it receives Escape/Back cancel events.
    #[rust] cancel_scope: Option<CancelScope>,
    /// The click that opened this pane. If it was a double-click, its second click shouldn't do anything in here.
    #[rust] opening_click: OpeningClick,
}


impl Widget for LoadingPane {
    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        self.visible = true;
        if matches!(self.state, LoadingPaneState::None) {
            self.visible = false;
            return self.view.draw_walk(cx, scope, walk);
        }

        self.view.draw_walk(cx, scope, walk)
    }

    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        self.visible = !matches!(self.state, LoadingPaneState::None);
        if !self.visible {
            self.cancel_scope = None;
            return;
        }
        if self.opening_click.takes(cx, event, self.view.area()) {
            return;
        }
        self.view.handle_event(cx, event, scope);

        let area = self.view.area();

        // Close the pane if:
        // 1. The cancel button is clicked,
        // 2. The back navigational gesture/action occurs (e.g., Back on Android)
        //    or the escape key is pressed while this pane owns the cancel gesture,
        // 3. The back mouse button is clicked within this view,
        // 4. The user clicks/touches outside the main_content view area.
        let close_pane = {
            matches!(
                event,
                Event::Actions(actions) if self.button(cx, ids!(cancel_button)).clicked(actions)
            )
            || (self.cancel_scope.as_ref().is_some_and(|s| cx.owns_cancel(s))
                && (event.back_pressed() || matches!(event, Event::KeyUp(key) if key.key_code == KeyCode::Escape))
            )
            || match event.hits_with_capture_overload(cx, area, true) {
                Hit::FingerDown(fde) if !fde.device.is_touch() => {
                    cx.set_key_focus(area);
                    false
                }
                Hit::FingerUp(fue) if fue.is_over => {
                    fue.mouse_button().is_some_and(|b| b.is_back())
                    || !self.view(cx, ids!(main_content)).area().rect(cx).contains(fue.abs)
                }
                _ => false,
            }
        };
        if close_pane {
            self.hide(cx);
        }
    }
}


impl LoadingPane {
    /// Returns `true` if this pane is currently being shown.
    pub fn is_currently_shown(&self, _cx: &mut Cx) -> bool {
        self.visible
    }

    /// Returns `true` if this pane is currently searching for any event.
    pub fn is_searching(&self) -> bool {
        matches!(self.state, LoadingPaneState::BackwardsPaginateUntilEvent { .. })
    }

    /// Shows this pane and starts searching backwards for the given event.
    ///
    /// If another search was in progress, it will be cancelled.
    pub fn start_search(
        &mut self,
        cx: &mut Cx,
        target_event_id: OwnedEventId,
        description: String,
        timeline_noun: &'static str,
        request_sender: Option<TimelineRequestSender>,
    ) {
        self.show(cx, LoadingPaneState::BackwardsPaginateUntilEvent {
            target_event_id,
            description,
            events_paginated: 0,
            timeline_noun,
            request_sender,
        });
    }

    /// Shows this pane while we wait for the given link to be resolved.
    ///
    /// If a search was already in progress, it will be cancelled.
    pub fn start_resolving_link(&mut self, cx: &mut Cx, link: RoomLink) {
        self.show(cx, LoadingPaneState::ResolvingLink(link));
    }

    /// Returns `true` if this pane is waiting to resolve the given link.
    pub fn is_resolving_link(&self, link: &RoomLink) -> bool {
        matches!(&self.state, LoadingPaneState::ResolvingLink(l) if l == link)
    }

    /// Shows the given error message until the user closes this pane.
    ///
    /// This is a "final" state of the loading pane, which waits for the user.
    pub fn show_error(&mut self, cx: &mut Cx, error_message: String) {
        self.set_state(cx, LoadingPaneState::Error(error_message));
    }

    /// Adds `num_events` to the progress shown by an in-progress search.
    ///
    /// This is additive, not a replacement.
    pub fn paginated_more_events(&mut self, cx: &mut Cx, num_events: usize) {
        let LoadingPaneState::BackwardsPaginateUntilEvent { events_paginated, .. } = &mut self.state else { return };
        *events_paginated += num_events;
        self.populate(cx);
    }

    /// Sets the timeline request sender for this loading pane's current search.
    ///
    /// Does nothing if there's no search in progress.
    ///
    /// This is useful for when the timeline endpoint channels get re-created,
    /// and we need to update them so that the loading pane can send requests
    /// back to the new backend task that's doing the searching.
    pub fn set_timeline_request_sender(&mut self, request_sender: TimelineRequestSender) {
        let LoadingPaneState::BackwardsPaginateUntilEvent { request_sender: Some(sender), .. } = &mut self.state else { return };
        *sender = request_sender;
    }

    /// Ends the current search and shows an error (we couldn't find the event).
    pub fn search_failed(&mut self, cx: &mut Cx) {
        let LoadingPaneState::BackwardsPaginateUntilEvent { timeline_noun, .. } = &self.state else { return };
        let error_message = jump_target_not_found_msg(timeline_noun);
        self.show_error(cx, error_message);
    }

    /// Hides this pane, which also cancels any search it was showing.
    pub fn hide(&mut self, cx: &mut Cx) {
        self.set_state(cx, LoadingPaneState::None);
        // Give key focus back if we're still holding the focus we initially took.
        if let Some(area) = self.orig_key_focus_area.take() && cx.has_key_focus(area) {
            cx.revert_key_focus();
        }
        self.visible = false;
    }

    /// Returns `true` if this pane is searching for the given target event.
    pub fn is_searching_for(&self, target_event_id: &EventId) -> bool {
        matches!(
            &self.state,
            LoadingPaneState::BackwardsPaginateUntilEvent { target_event_id: id, .. }
                if &**id == target_event_id
        )
    }

    fn show(&mut self, cx: &mut Cx, state: LoadingPaneState) {
        self.set_state(cx, state);
        let area = self.view.area();
        self.orig_key_focus_area = Some(area);
        cx.set_key_focus(area);
    }

    fn set_state(&mut self, cx: &mut Cx, state: LoadingPaneState) {
        // This will drop the previous `self.state`, which cancels its background request.
        self.state = state;
        self.visible = !matches!(self.state, LoadingPaneState::None);
        // All state changes go through this function, so we update the cancel scope here
        // based on that state.
        if matches!(self.state, LoadingPaneState::None) {
            self.cancel_scope = None;
        } else if self.cancel_scope.is_none() {
            self.cancel_scope = Some(self.begin_cancel_scope(cx));
            self.opening_click = OpeningClick::new(cx);
        }
        self.view(cx, ids!(main_content)).set_scroll_pos(cx, Vec2d::default());
        self.populate(cx);
    }

    /// Populates this pane's labels and button from its current state.
    fn populate(&mut self, cx: &mut Cx) {
        let ui_text = match &self.state {
            LoadingPaneState::BackwardsPaginateUntilEvent { description, events_paginated, .. } => Some((
                "Searching older messages...",
                format!(
                    "Looking for {description}...\n\n\
                    Fetched {events_paginated} messages so far...",
                ),
                "Cancel",
            )),
            LoadingPaneState::ResolvingLink(link) => Some((
                "Opening link...",
                if link.event_id.is_some() {
                    String::from("Looking for the linked message...")
                } else if link.room_or_alias_id.is_room_alias_id() {
                    format!("Looking up {}...", link.room_or_alias_id)
                } else {
                    String::from("Looking up the linked room...")
                },
                "Cancel",
            )),
            LoadingPaneState::Error(error_message) => Some((
                "Error loading content",
                error_message.clone(),
                "Okay",
            )),
            LoadingPaneState::None => None,
        };
        if let Some((title_text, status_text, button_text)) = ui_text {
            self.label(cx, ids!(title)).set_text(cx, title_text);
            self.label(cx, ids!(status)).set_text(cx, &status_text);
            self.button(cx, ids!(cancel_button)).set_text(cx, button_text);
        }
        self.redraw(cx);
    }
}

impl LoadingPaneRef {
    /// See [`LoadingPane::is_currently_shown()`]
    pub fn is_currently_shown(&self, cx: &mut Cx) -> bool {
        let Some(inner) = self.borrow() else { return false };
        inner.is_currently_shown(cx)
    }

    /// See [`LoadingPane::is_searching()`]
    pub fn is_searching(&self) -> bool {
        self.borrow().is_some_and(|inner| inner.is_searching())
    }

    /// See [`LoadingPane::is_searching_for()`]
    pub fn is_searching_for(&self, target_event_id: &EventId) -> bool {
        self.borrow().is_some_and(|inner| inner.is_searching_for(target_event_id))
    }

    /// See [`LoadingPane::start_search()`]
    pub fn start_search(
        &self,
        cx: &mut Cx,
        target_event_id: OwnedEventId,
        description: String,
        timeline_noun: &'static str,
        request_sender: Option<TimelineRequestSender>,
    ) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.start_search(cx, target_event_id, description, timeline_noun, request_sender);
    }

    /// See [`LoadingPane::start_resolving_link()`]
    pub fn start_resolving_link(&self, cx: &mut Cx, link: RoomLink) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.start_resolving_link(cx, link);
    }

    /// See [`LoadingPane::is_resolving_link()`]
    pub fn is_resolving_link(&self, link: &RoomLink) -> bool {
        self.borrow().is_some_and(|inner| inner.is_resolving_link(link))
    }

    /// See [`LoadingPane::show_error()`]
    pub fn show_error(&self, cx: &mut Cx, error_message: String) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.show_error(cx, error_message);
    }

    /// See [`LoadingPane::paginated_more_events()`]
    pub fn paginated_more_events(&self, cx: &mut Cx, num_events: usize) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.paginated_more_events(cx, num_events);
    }

    /// See [`LoadingPane::set_timeline_request_sender()`]
    pub fn set_timeline_request_sender(&self, request_sender: TimelineRequestSender) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.set_timeline_request_sender(request_sender);
    }

    /// See [`LoadingPane::search_failed()`]
    pub fn search_failed(&self, cx: &mut Cx) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.search_failed(cx);
    }

    /// See [`LoadingPane::hide()`]
    pub fn hide(&self, cx: &mut Cx) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.hide(cx);
    }
}
