//! A popup menu that contains buttons for sending attachments, a location, or a poll to a room.
//! 
//! This is shown when clicking the add/plus-sign button in the RoomInputBar.

use makepad_widgets::*;
use makepad_widgets::makepad_platform::event::finger::TouchState;
use crate::utils;

/// The menu covers the input bar if there's less space than this above it, which fits two of the menu's buttons.
const MIN_HEIGHT_ABOVE_INPUT_BAR: f64 = 90.0;

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    mod.widgets.RoomInputPopupMenuButton = RobrixIconButton {
        height: Fit, min_height: 38
        width: Fill
        margin: 0
        padding: Inset{left: 10, right: 12, top: 9, bottom: 9}
        max_side_padding: "4vw"
        spacing: 10
        align: Align{x: 0, y: 0.5}

        draw_bg +: {
            color: (COLOR_BG_FLOATING)
            color_hover: (COLOR_FLOATING_ITEM_BG_HOVER)
            color_down: (COLOR_ROOM_INPUT_MENU_ITEM_BG_DOWN)
            border_radius: 4.0
        }
        draw_text +: {
            color: (COLOR_TEXT)
            color_hover: (COLOR_TEXT)
            color_down: (COLOR_TEXT)
            text_style: REGULAR_TEXT {font_size: 11}
            max_lines: 2, text_overflow: TextOverflow.Ellipsis
        }
        draw_icon.color: (COLOR_ACTIVE_PRIMARY_DARKER)
        icon_walk: Walk{width: "min(18px, 12vw)", height: "min(18px, 12vw)"}
    }

    mod.widgets.RoomInputPopupMenu = set_type_default() do #(RoomInputPopupMenu::register_widget(vm)) {
        ..mod.widgets.SolidView

        visible: false
        width: Fill
        height: Fill
        flow: Overlay
        align: Align{x: 0, y: 1}
        // No cursor here, since this is a Fill-Fill overlay pane.

        show_bg: false
        draw_bg +: {
            color: (COLOR_TRANSPARENT)
        } 

        // This works kinda like the other context menus; we position the main content
        // within the entire room screen using margins.
        main_content := RoundedShadowView {
            width: Fill, max_width: 235
            height: Fit{max: "100%"}
            flow: Down
            padding: Inset{top: 6, left: 6, right: 6}
            max_side_padding: "2vw"
            align: Align{x: 0, y: 0}

            show_bg: true
            draw_bg +: {
                color: (COLOR_BG_FLOATING)
                border_radius: 5.0
                border_size: 0.0
                shadow_color: (COLOR_SHADOW)
                shadow_radius: 14.0
                shadow_offset: vec2(0.0, 4.0)
            }

            // The view around this doesn't clip its content, since that would clip its shadow too.
            buttons := View {
                width: Fill
                height: Fit{max: FitBound.Rel{base: Base.Unused, factor: 1.0}}
                flow: Down, spacing: 2
                margin: Inset{bottom: 6}
                // These only scroll if they're taller than the space above the button that shows this menu.
                scroll_bars: ScrollBars {
                    show_scroll_x: false
                    show_scroll_y: true
                    scroll_bar_y.drag_scrolling: true
                }

                upload_photo_video_button := mod.widgets.RoomInputPopupMenuButton {
                    draw_icon.svg: (ICON_ADD_PHOTO)
                    text: "Upload photo or video"
                }

                upload_file_button := mod.widgets.RoomInputPopupMenuButton {
                    draw_icon.svg: (ICON_ADD_ATTACHMENT)
                    text: "Upload file"
                }

                send_location_button := mod.widgets.RoomInputPopupMenuButton {
                    draw_icon.svg: (ICON_LOCATION_PIN)
                    text: "Send current location"
                }

                create_poll_button := mod.widgets.RoomInputPopupMenuButton {
                    draw_icon.svg: (ICON_POLL)
                    text: "Create a poll"
                }
            }
        }
    }
}

/// Widget actions related to the room input popup menu.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum RoomInputPopupMenuAction {
    /// Emitted by the RoomInputBar when the add button is clicked,
    /// which is a request to show the room input popup menu.
    Show { button_rect: Rect },
    /// Emitted by the RoomInputPopupMenu when the upload photo/video button is clicked.
    UploadPhotoOrVideo,
    /// Emitted by the RoomInputPopupMenu when the upload file button is clicked.
    UploadFile,
    /// Emitted by the RoomInputPopupMenu when the send location button is clicked.
    SendCurrentLocation,
    /// Emitted by the RoomInputPopupMenu when the create poll button is clicked.
    CreatePoll,
    /// Posted by the RoomInputPopupMenu whenever it closes, as a plain action rather than a widget action.
    Closed,
    #[default]
    None,
}

#[derive(Script, ScriptHook, Widget)]
pub struct RoomInputPopupMenu {
    #[source] source: ScriptObjectRef,
    #[deref] view: View,
    /// Held while the popup is shown.
    #[rust] cancel_scope: Option<CancelScope>,
    /// Places the menu above the button that opened it.
    #[rust] margin: Inset,
    /// Whether the menu covers that button, since there's not enough space above it.
    #[rust] is_over_button: bool,
    /// The click that opened this menu. If it was a double-click, its second click shouldn't do anything in here.
    #[rust] opening_click: OpeningClick,
}

impl Widget for RoomInputPopupMenu {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        if !self.visible { return; }
        if self.is_over_button && self.opening_click.takes(cx, event, self.view.area()) { return; }

        if self.cancel_scope.as_ref().is_some_and(|s| cx.owns_cancel(s))
            && (event.back_pressed()
                || matches!(event, Event::KeyUp(KeyEvent {key_code: KeyCode::Escape, .. }))
                || matches!(event, Event::MouseUp(e) if e.button.is_back())
            )
        {
            self.close(cx);
            return;
        }

        // Clicks/taps outside the menu dismiss it, but do fall through to the widgets behind.
        if self.should_dismiss_for_outside_event(cx, event) {
            self.close(cx);
            return;
        }

        self.view.handle_event(cx, event, scope);
        self.widget_match_event(cx, event, scope);
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        // We stay clear of the bottom safe area just like the RoomInputBar does, so we always move along with it.
        let rect = cx.turtle().rect();
        self.view.layout.padding.bottom = utils::bottom_safe_area_overlap(cx, rect);
        let mut margin = self.margin;
        self.is_over_button = rect.size.y - self.view.layout.padding.bottom - margin.bottom < MIN_HEIGHT_ABOVE_INPUT_BAR;
        if self.is_over_button {
            margin.bottom = margin.left;
        }
        if let Some(mut main_content) = self.view.view(cx, ids!(main_content)).borrow_mut() {
            main_content.walk.margin = margin;
        }
        self.view.draw_walk(cx, scope, walk)
    }
}

impl WidgetMatchEvent for RoomInputPopupMenu {
    fn handle_actions(&mut self, cx: &mut Cx, actions: &Actions, _scope: &mut Scope) {
        let action = if self.button(cx, ids!(upload_photo_video_button)).clicked(actions) {
            RoomInputPopupMenuAction::UploadPhotoOrVideo
        } else if self.button(cx, ids!(upload_file_button)).clicked(actions) {
            RoomInputPopupMenuAction::UploadFile
        } else if self.button(cx, ids!(send_location_button)).clicked(actions) {
            RoomInputPopupMenuAction::SendCurrentLocation
        } else if self.button(cx, ids!(create_poll_button)).clicked(actions) {
            RoomInputPopupMenuAction::CreatePoll
        } else {
            RoomInputPopupMenuAction::None
        };

        if action != RoomInputPopupMenuAction::None {
            self.close(cx);
            cx.widget_action(self.widget_uid(), action);
        }
    }
}

impl RoomInputPopupMenu {
    pub fn is_open(&self) -> bool {
        self.visible
    }

    pub fn show(&mut self, cx: &mut Cx, margin: Inset) {
        self.margin = margin;
        self.view(cx, ids!(buttons)).set_scroll_pos(cx, Vec2d::default());
        self.reset_button_hover(cx);
        self.visible = true;
        self.cancel_scope = Some(self.begin_cancel_scope(cx));
        self.opening_click = OpeningClick::new(cx);
        cx.set_key_focus(self.view.area());
        self.redraw(cx);
    }

    pub fn close(&mut self, cx: &mut Cx) {
        self.cancel_scope = None;
        if !self.visible { return; }
        self.visible = false;
        cx.action(RoomInputPopupMenuAction::Closed);
        if cx.has_key_focus(self.view.area()) {
            cx.revert_key_focus();
        }
        self.redraw(cx);
    }

    fn reset_button_hover(&mut self, cx: &mut Cx) {
        self.button(cx, ids!(upload_photo_video_button)).reset_hover(cx);
        self.button(cx, ids!(upload_file_button)).reset_hover(cx);
        self.button(cx, ids!(send_location_button)).reset_hover(cx);
        self.button(cx, ids!(create_poll_button)).reset_hover(cx);
    }

    pub fn is_event_within_popup_menu(&self, cx: &mut Cx, event: &Event) -> bool {
        let main_rect = self.view(cx, ids!(main_content)).area().rect(cx);
        match event {
            Event::MouseDown(e) => main_rect.contains(e.abs),
            Event::MouseUp(e) => main_rect.contains(e.abs),
            Event::MouseMove(e) => main_rect.contains(e.abs),
            Event::Scroll(e) => main_rect.contains(e.abs),
            Event::LongPress(e) => main_rect.contains(e.abs),
            Event::TouchUpdate(e) => e.touches.iter().any(|touch| main_rect.contains(touch.abs)),
            _ => false,
        }
    }

    fn should_dismiss_for_outside_event(&self, cx: &mut Cx, event: &Event) -> bool {
        let main_rect = self.view(cx, ids!(main_content)).area().rect(cx);
        match event {
            // handle the back button so it doesn't also go back to the previous room.
            Event::MouseDown(e) => !e.button.is_back() && !main_rect.contains(e.abs),
            Event::LongPress(e) => !main_rect.contains(e.abs),
            Event::TouchUpdate(e) => e.touches.iter().any(|touch| {
                touch.state == TouchState::Start && !main_rect.contains(touch.abs)
            }),
            _ => false,
        }
    }
}

impl RoomInputPopupMenuRef {
    pub fn is_open(&self) -> bool {
        let Some(inner) = self.borrow() else { return false };
        inner.is_open()
    }

    pub fn close(&self, cx: &mut Cx) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.close(cx);
    }

    /// Shows this menu with the given margin around it, which places it above the button that opened it.
    pub fn show(&self, cx: &mut Cx, margin: Inset) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.show(cx, margin);
    }

    pub fn is_event_within_popup_menu(&self, cx: &mut Cx, event: &Event) -> bool {
        let Some(inner) = self.borrow() else { return false };
        inner.is_event_within_popup_menu(cx, event)
    }

    pub fn selected(&self, actions: &Actions) -> Option<RoomInputPopupMenuAction> {
        match actions.find_widget_action(self.widget_uid()).cast() {
            RoomInputPopupMenuAction::None => None,
            action => Some(action),
        }
    }

}

