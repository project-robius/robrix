use makepad_widgets::*;

pub const SCROLL_TO_BOTTOM_SPEED: f64 = 90.0;
/// The width of the space that the jump to bottom button takes up in the bottom right corner of the timeline.
pub const JUMP_TO_BOTTOM_BUTTON_WIDTH: f64 = 65.0;
/// The height of the space that the jump to bottom button takes up in the bottom right corner of the timeline.
pub const JUMP_TO_BOTTOM_BUTTON_HEIGHT: f64 = 75.0;

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*


    mod.widgets.ICO_JUMP_TO_BOTTOM = crate_resource("self://resources/icon_jump_to_bottom.svg")

    // A jump to bottom button that appears when the timeline is not at the bottom.
    mod.widgets.JumpToBottomButton = #(JumpToBottomButton::register_widget(vm)) {
        width: Fill,
        height: Fill,
        flow: Overlay,
        align: Align{x: 1.0, y: 1.0},
        visible: false,
        View {
            width: #(JUMP_TO_BOTTOM_BUTTON_WIDTH), height: #(JUMP_TO_BOTTOM_BUTTON_HEIGHT),
            align: Align{x: 0.5, y: 1.0},
            flow: Overlay,
            inner_button := RobrixIconButton {
                spacing: 0,
                width: 50, height: 50,
                align: Align{x: 0.5, y: 0.5},
                margin: Inset{bottom: 8},
                draw_icon +: {
                    svg: (mod.widgets.ICO_JUMP_TO_BOTTOM),
                    color: (COLOR_TEXT_FAINT),
                    // TODO: once Makepad button support draw_icon hover/down animated states, reenable this.
                    // color: #BBB,
                    // color_hover: #000,
                    // color_down: #000,
                    // get_color: fn() -> vec4 {
                    //     return mix(self.color, self.color_hover, self.hover)
                    // }
                },
                icon_walk: Walk{width: 20, height: 20}
                // draw a circular background for the button
                draw_bg +: {
                    background_color: (COLOR_JUMP_TO_BOTTOM_BG),
                    background_color_hover: (COLOR_JUMP_TO_BOTTOM_BG_HOVER),
                    pixel: fn() {
                        let sdf = Sdf2d.viewport(self.pos * self.rect_size);
                        let c = self.rect_size * 0.5;
                        sdf.circle(c.x, c.x, c.x);
                        sdf.fill_keep(mix(self.background_color, self.background_color_hover, self.hover));
                        return sdf.result
                    }
                }
                enable_long_press: true,
            }

            // TODO: replace the below with the UnreadBadge widget

            // A badge overlay on the jump to bottom button showing unread messages
            unread_message_badge := View {
                visible: false,
                width: 25, height: 20,
                align: Align { x: 0.5, y: 0.5 }
                flow: Overlay,

                green_rounded_label := View {
                    width: Fill,
                    height: Fill,
                    show_bg: true,
                    draw_bg +: {
                        color: instance(COLOR_UNREAD_BADGE_MESSAGES)
                        border_radius: uniform(4.0)
                        // Adjust this border_size to larger value to make oval smaller
                        border_size: uniform(2.0)

                        pixel: fn() {
                            let sdf = Sdf2d.viewport(self.pos * self.rect_size)
                            sdf.box(
                                self.border_size,
                                self.border_size,
                                self.rect_size.x - (self.border_size * 2.0),
                                self.rect_size.y - (self.border_size * 2.0),
                                max(1.0, self.border_radius)
                            )
                            sdf.fill_keep(self.color)
                            return sdf.result;
                        }
                    }
                }
                // Label that displays the unread message count
                unread_messages_count := Label {
                    padding: 0,
                    width: Fit,
                    height: Fit,
                    flow: Flow.Right { wrap: false },
                    text: "",
                    draw_text +: {
                        color: (COLOR_TEXT_ON_ACCENT),
                        text_style: theme.font_regular {font_size: 8.0},
                    }
                }
            }
        }
        
    }
}


#[derive(Script, Widget)]
pub struct JumpToBottomButton {
    #[source] source: ScriptObjectRef,
    #[deref] view: View,
    /// The unread badge's border size, which is smaller for counts with more digits.
    #[rust] unread_badge_border_size: Option<f32>,
    /// The child widgets we use on every event and draw, looked up once.
    #[rust] child_refs: Option<ChildRefs>,
}

struct ChildRefs {
    inner_button: ButtonRef,
    unread_message_badge: ViewRef,
}

impl ScriptHook for JumpToBottomButton {
    fn on_after_reload(&mut self, vm: &mut ScriptVm) {
        self.child_refs = None;
        vm.with_cx_mut(|cx| self.apply_unread_badge_border_size(cx));
    }
}

impl Widget for JumpToBottomButton {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        let button_area = self.child_refs(cx).inner_button.area();
        match event.hits(cx, button_area) {
            Hit::FingerHoverIn(_) | Hit::FingerLongPress(_) => {
                cx.widget_action(
                    self.widget_uid(), 
                    TooltipAction::HoverIn {
                        text: "Jump to bottom".to_string(),
                        widget_rect: button_area.rect(cx),
                        options: CalloutTooltipOptions {
                            position: TooltipPosition::Left,
                            ..Default::default()
                        },
                    },
                );
            }
            Hit::FingerHoverOut(_) => {
                cx.widget_action(
                    self.widget_uid(), 
                    TooltipAction::HoverOut,
                );
            }
            _ => {}
        }

        self.view.handle_event(cx, event, scope);
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        self.view.draw_walk(cx, scope, walk)
    }
}

impl JumpToBottomButton {
    fn child_refs(&mut self, cx: &mut Cx) -> &ChildRefs {
        self.child_refs.get_or_insert_with(|| ChildRefs {
            inner_button: self.view.button(cx, ids!(inner_button)),
            unread_message_badge: self.view.view(cx, ids!(unread_message_badge)),
        })
    }

    /// Updates the visibility of the jump to bottom button *without* redrawing.
    ///
    /// * If `is_at_bottom` is `true`, both the main jump to bottom view and
    ///   the unread message badge are made invisible, since there's nothing
    ///   below the viewport to jump to.
    /// * If `is_at_bottom` is `false`, only the main jump to bottom "parent" view
    ///   is made visible; the unread message badge is *not* made visible, as that is done
    ///   via a separate call to [`JumpToBottomButton::show_unread_message_badge()`].
    pub fn update_visibility(&mut self, cx: &mut Cx, is_at_bottom: bool) {
        if is_at_bottom {
            self.visible = false;
            self.child_refs(cx).unread_message_badge.set_visible(cx, false);
        } else {
            self.visible = true;
        }
    }

    /// Sets both the jump to bottom view and its unread message badge to be visible.
    ///
    /// This does not automatically redraw any views.
    /// If unread_message_count is `0`, the unread message badge is hidden.
    pub fn show_unread_message_badge(&mut self, cx: &mut Cx, count: UnreadMessageCount) {
        match count {
            UnreadMessageCount::Unknown => {
                self.visible = true;
                self.child_refs(cx).unread_message_badge.set_visible(cx, true);
                self.label(cx, ids!(unread_messages_count)).set_text(cx, "");
            }
            UnreadMessageCount::Known(0) => {
                // Only hide the badge, not the entire button.
                // The button's visibility is controlled by `update_visibility()`
                // based on whether the portal list is at the end.
                self.child_refs(cx).unread_message_badge.set_visible(cx, false);
                self.label(cx, ids!(unread_messages_count)).set_text(cx, "");
            }
            UnreadMessageCount::Known(unread_message_count) => {
                self.visible = true;
                self.child_refs(cx).unread_message_badge.set_visible(cx, true);
                let (border_size, plus_sign) = if unread_message_count > 99 {
                    (0.0, "+")
                } else if unread_message_count > 9 {
                    (1.0, "")
                } else {
                    (2.0, "")
                };
                self.label(cx, ids!(unread_messages_count)).set_text(
                    cx,
                    &format!("{}{plus_sign}", std::cmp::min(unread_message_count, 99))
                );
                self.unread_badge_border_size = Some(border_size);
                self.apply_unread_badge_border_size(cx);
            }
        }
    }

    fn apply_unread_badge_border_size(&self, cx: &mut Cx) {
        let Some(border_size) = self.unread_badge_border_size else { return };
        self.view(cx, ids!(unread_message_badge.green_rounded_label))
            .set_uniform(cx, id!(border_size), &[border_size]);
    }

    /// Updates the visibility of the jump to bottom button and the unread message badge
    /// based on the given actions and the state of the portal list.
    ///
    /// Also handles the click event on the jump to bottom button.
    ///
    /// Redraws the jump to bottom button if its visibility changes.
    pub fn update_from_actions(
        &mut self,
        cx: &mut Cx,
        portal_list: &PortalListRef,
        actions: &Actions,
    ) {
        let was_visible = self.visible;
        // Note: here, we could choose to set visibility ONLY IF the portallist was scrolled.
        //       However, we intentionally skip that check, as it's actually more expensive
        //       to check if the portallist has been scrolled than to just directly
        //       query the portallist's `at_end` state and set the visibility accordingly.

        if self.child_refs(cx).inner_button.clicked(actions) {
            portal_list.smooth_scroll_to_end(
                cx,
                SCROLL_TO_BOTTOM_SPEED,
                None,
            );
            self.update_visibility(cx, false);
        } else {
            self.update_visibility(cx, portal_list.is_at_end());
        }

        if self.visible != was_visible {
            self.redraw(cx);
        }
    }

    /// Updates the visibility of the jump to bottom button after the portal list has been drawn.
    pub fn update_visibility_after_draw(&mut self, cx: &mut Cx, portal_list: &PortalListRef) {
        let was_visible = self.visible;
        self.update_visibility(cx, portal_list.is_at_end());
        if self.visible != was_visible {
            cx.redraw_area_in_draw(portal_list.area());
        }
    }
}

impl JumpToBottomButtonRef {
    /// See [`JumpToBottomButton::update_visibility()`].
    pub fn update_visibility(&self, cx: &mut Cx, is_at_bottom: bool) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.update_visibility(cx, is_at_bottom);
        }
    }

    /// See [`JumpToBottomButton::show_unread_message_badge()`].
    pub fn show_unread_message_badge(&self, cx: &mut Cx, count: UnreadMessageCount) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.show_unread_message_badge(cx, count);
        }
    }

    /// See [`JumpToBottomButton::update_from_actions()`].
    pub fn update_from_actions(
        &self,
        cx: &mut Cx,
        portal_list: &PortalListRef,
        actions: &Actions,
    ) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.update_from_actions(cx, portal_list, actions);
        }
    }

    /// See [`JumpToBottomButton::update_visibility_after_draw()`].
    pub fn update_visibility_after_draw(&self, cx: &mut Cx, portal_list: &PortalListRef) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.update_visibility_after_draw(cx, portal_list);
        }
    }
}

/// The number of unread messages in a room.
#[derive(Clone, Debug)]
pub enum UnreadMessageCount {
    /// There are unread messages, but we do not know how many.
    Unknown,
    /// There are unread messages, and we know exactly how many.
    Known(u64)
}
