//! `NavigationBarButton`: a unified base button widget for the
//! `NavigationTabBar` and `SpacesBar`.
//!
//! This widget exists to consolidate the three previously-disjoint button styles
//! used in the navigation bar (Makepad radio buttons, `SpacesBarEntry`s, and the
//! `ProfileIcon`) into a single base type.
//!
//! ## Behavior
//! * **Arbitrary inner content.** A `NavigationBarButton` is a [`View`] under the
//!   hood, so any DSL children (icons, avatars, badges, etc.) nest naturally.
//! * **Hover animation.** On `FingerHoverIn`, the background fades to
//!   `COLOR_NAVIGATION_TAB_BG_HOVER` (a lighter gray).
//! * **"Selected" state.** Programmatically toggled via
//!   [`NavigationBarButton::set_selected`]; renders the background as
//!   `COLOR_NAVIGATION_TAB_BG_ACTIVE` (a darker gray).
//! * **Optional built-in tooltip.** When `tooltip_text` is non-empty, the widget
//!   emits `TooltipAction::HoverIn` / `HoverOut` with that text on hover.
//!   When empty (e.g. for `ProfileIcon`, which provides its own dynamic tooltip
//!   with verification badge info), the widget emits no tooltip actions.
//! * **Click actions.** Emits [`NavigationBarButtonAction::Clicked`] on primary
//!   tap and [`NavigationBarButtonAction::SecondaryClicked`] on right-click /
//!   long-press. With `long_press_needs_tooltip`, a long press does nothing
//!   (and plays no haptic feedback) unless there's a built-in tooltip to show.
//! * **Double clicks.** Each tap of a double tap (or click of a mouse's double click)
//!   is a click of its own, unless [`NavigationBarButton::set_double_click_mode`] says otherwise.
//!
//! ## Selection model
//! Selection is *not* enforced by this widget. The parent (e.g. `NavigationTabBar`)
//! is responsible for ensuring radio-button-like mutual exclusion: when one
//! button is clicked, the parent should call [`NavigationBarButtonRef::set_selected`]
//! on each of the buttons in the group as appropriate. This makes the widget
//! flexible enough to also be used for a button whose clicks don't always select it
//! (e.g. the "show/hide spaces bar" button, which is selected while a space is).

use makepad_widgets::*;

use crate::{home::home_screen::effective_is_desktop, shared::double_tap::{DOUBLE_TAP_TIMEOUT, Tap}, utils};

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    mod.widgets.NavigationBarButton = #(NavigationBarButton::register_widget(vm)) {
        width: Fit,
        height: Fit,
        align: Align{x: 0.5, y: 0.5}
        cursor: MouseCursor.Hand

        // Empty by default. Parent DSL definitions can set this to enable
        // a built-in tooltip on hover. Leave empty if the parent provides
        // its own tooltip handling (e.g. ProfileIcon).
        tooltip_text: ""

        show_bg: true
        draw_bg +: {
            hover: instance(0.0)
            active: instance(0.0)

            color_hover: instance((COLOR_NAVIGATION_TAB_BG_HOVER))
            color_active: instance((COLOR_NAVIGATION_TAB_BG_ACTIVE))

            border_color: instance((COLOR_TRANSPARENT))
            border_size: uniform(0.0)
            border_radius: uniform(4.0)
            border_inset: uniform(vec4(0.0))

            // Fade `color_hover` in/out by scaling its own alpha rather than
            // mix()ing toward `#0000`. mix()ing pulls RGB toward black,
            // which combined with the dropping alpha makes the blend briefly
            // DARKER mid-fade, visible as a flicker on hover-out.
            get_color: fn() -> vec4 {
                let hover_color = vec4(self.color_hover.xyz, self.color_hover.w * self.hover)
                return mix(hover_color, self.color_active, self.active)
            }

            pixel: fn() {
                let sdf = Sdf2d.viewport(self.pos * self.rect_size)
                sdf.box(
                    self.border_inset.x + self.border_size,
                    self.border_inset.y + self.border_size,
                    self.rect_size.x - (self.border_inset.x + self.border_inset.z + self.border_size * 2.0),
                    self.rect_size.y - (self.border_inset.y + self.border_inset.w + self.border_size * 2.0),
                    max(1.0, self.border_radius)
                )
                sdf.fill_keep(self.get_color())
                if self.border_size > 0.0 {
                    sdf.stroke(self.border_color, self.border_size)
                }
                return sdf.result;
            }
        }

        animator: Animator {
            hover: {
                default: @off
                off: AnimatorState{
                    from: {all: Forward {duration: 0.15}}
                    apply: { draw_bg: {hover: 0.0} }
                }
                on: AnimatorState{
                    from: {all: Snap}
                    apply: { draw_bg: {hover: 1.0} }
                }
                down: AnimatorState{
                    from: {all: Snap}
                    apply: { draw_bg: {hover: 1.0} }
                }
            }
            active: {
                default: @off
                off: AnimatorState{
                    from: {all: Snap}
                    apply: { draw_bg: {active: 0.0} }
                }
                on: AnimatorState{
                    from: {all: Snap}
                    apply: { draw_bg: {active: 1.0} }
                }
            }
        }
    }
}

/// What a double tap (or a mouse's double click) on a [`NavigationBarButton`] counts as.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum DoubleClickMode {
    /// Two clicks, one for each tap.
    #[default]
    TwoClicks,
    /// One click, as soon as the first tap is released.
    OneClick,
    /// A double click, as soon as the second tap goes down.
    /// A single click has to wait until it's too late for a second tap.
    DoubleClick,
}

/// A unified base button widget used by the `NavigationTabBar` and `SpacesBar`.
///
/// See the [module docs](self) for behavior and the selection model.
#[derive(Script, ScriptHook, Widget, Animator)]
pub struct NavigationBarButton {
    #[source] source: ScriptObjectRef,
    /// The inner View. Public so that wrapper widgets (e.g. `ProfileIcon`,
    /// `SpacesBarEntry`) which embed a `NavigationBarButton` via `#[deref]` can
    /// reach its child widgets via `child_by_path` for configuration during draw.
    #[deref] pub view: View,
    #[apply_default] animator: Animator,

    /// The text shown in a built-in tooltip when this button is hovered.
    /// If empty, no tooltip action is emitted (the parent may provide its own).
    #[live] tooltip_text: String,
    /// Whether a long press only does something when there's a built-in tooltip to show.
    ///
    /// Otherwise, a long press always plays haptic feedback and emits `SecondaryClicked`
    /// (e.g., for a space's menu) and `HoverIn` (e.g., for a wrapper's own tooltip).
    #[live] long_press_needs_tooltip: bool,

    #[rust] double_click_mode: DoubleClickMode,
    /// The last click, which could be the first tap of a double tap.
    #[rust] last_click: Option<Tap>,
    /// While `last_click` is waiting for a second tap, this fires once it's too late for one.
    #[rust] single_click_timer: Timer,
}

impl Widget for NavigationBarButton {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        if self.animator_handle_event(cx, event).must_redraw() {
            self.redraw(cx);
        }

        // IMPORTANT: run our own `event.hits()` BEFORE forwarding to children.
        // Otherwise child widgets (e.g. an Avatar's View with `show_bg`) will
        // mark the event as handled on their own area, causing our hit test to
        // see `handled_area != self.area` and return `FingerHoverOut` (or
        // consume the click). After our hit test fires, children still receive
        // Event::Actions / Signal / etc. via the forward below — they just
        // won't intercept the hover/click on our button area.
        let area = self.view.area();
        let widget_uid = self.widget_uid();

        let emit_hover_in = |this: &Self, cx: &mut Cx| {
            let widget_rect = area.rect(cx);
            // Always emit a HoverIn action so that wrapping widgets (e.g. `ProfileIcon`)
            // can react with their own custom tooltip. This avoids requiring those
            // wrappers to call `event.hits()` again on the same area.
            cx.widget_action(
                widget_uid,
                NavigationBarButtonAction::HoverIn { widget_rect },
            );
            // If a built-in tooltip text is set, additionally emit a TooltipAction.
            if this.tooltip_text.is_empty() { return; }
            let is_desktop = effective_is_desktop(cx);
            cx.widget_action(
                widget_uid,
                TooltipAction::HoverIn {
                    widget_rect,
                    text: this.tooltip_text.clone(),
                    options: CalloutTooltipOptions {
                        position: if is_desktop {
                            TooltipPosition::Right
                        } else {
                            TooltipPosition::Top
                        },
                        ..Default::default()
                    },
                },
            );
        };

        let emit_hover_out = |this: &Self, cx: &mut Cx| {
            cx.widget_action(widget_uid, NavigationBarButtonAction::HoverOut);
            if !this.tooltip_text.is_empty() {
                cx.widget_action(widget_uid, TooltipAction::HoverOut);
            }
        };

        if self.single_click_timer.is_event(event).is_some() {
            self.forget_last_click(cx);
            cx.widget_action(widget_uid, NavigationBarButtonAction::Clicked);
        }

        match event.hits(cx, area) {
            Hit::FingerHoverIn(_) => {
                self.animator_play(cx, ids!(hover.on));
                emit_hover_in(self, cx);
            }
            Hit::FingerHoverOut(_) => {
                self.animator_play(cx, ids!(hover.off));
                emit_hover_out(self, cx);
            }
            Hit::FingerDown(fe) => {
                if fe.device.is_primary_hit()
                    && self.stop_waiting(cx)
                    && self.is_second_tap(fe.abs, fe.time, &fe.device)
                {
                    cx.widget_action(widget_uid, NavigationBarButtonAction::DoubleClicked);
                }
                self.animator_play(cx, ids!(hover.down));
                if fe.device.mouse_button().is_some_and(|b| b.is_secondary()) {
                    cx.widget_action(widget_uid, NavigationBarButtonAction::SecondaryClicked);
                }
            }
            // Reset if the finger drags off mid-press. Critical inside a
            // `PortalList`, since once it commits a drag-scroll it eats
            // `FingerUp` from children, leaving the button stuck pressed.
            Hit::FingerMove(fe) if !fe.is_over => {
                self.animator_play(cx, ids!(hover.off));
                if !fe.device.has_hovers() {
                    emit_hover_out(self, cx);
                }
            }
            // There's nothing to show, so there's no haptic feedback either.
            Hit::FingerLongPress(_) if self.long_press_needs_tooltip && self.tooltip_text.is_empty() => {}
            Hit::FingerLongPress(_) => {
                self.animator_play(cx, ids!(hover.down));
                // This shows a tooltip, or a menu (e.g., for a space).
                utils::long_press_feedback(cx);
                emit_hover_in(self, cx);
                cx.widget_action(widget_uid, NavigationBarButtonAction::SecondaryClicked);
            }
            Hit::FingerUp(fe) => {
                if fe.is_over && fe.is_primary_hit() && fe.was_tap()
                    && !self.is_second_tap(fe.abs_start, fe.capture_time, &fe.device)
                {
                    if self.double_click_mode != DoubleClickMode::TwoClicks {
                        self.last_click = Some(Tap { down_abs: fe.abs_start, down_time: fe.capture_time, up_time: fe.time });
                    }
                    if self.double_click_mode == DoubleClickMode::DoubleClick {
                        let wait = DOUBLE_TAP_TIMEOUT - (fe.time - fe.capture_time);
                        self.single_click_timer = cx.start_timeout(wait.max(0.0));
                    } else {
                        cx.widget_action(widget_uid, NavigationBarButtonAction::Clicked);
                    }
                }
                // Pick the resting state. On a mouse with the cursor still over
                // the button, stay on `hover.on`. Otherwise (touch, or release
                // off the button) reset to `hover.off`. This also catches
                // `is_over && !was_tap()` (e.g. release after a long press),
                // which used to leave the animator stuck in `hover.down`.
                // While a click waits for a second tap, the button stays highlighted to show that it got the first one.
                if (fe.device.has_hovers() && fe.is_over) || self.is_click_waiting() {
                    self.animator_play(cx, ids!(hover.on));
                } else {
                    self.animator_play(cx, ids!(hover.off));
                }
            }
            _ => {}
        }

        // Forward to children so they still receive non-hit events
        // (Event::Actions, Event::Signal, etc.). Their own hit tests on this
        // same area will short-circuit because we've already handled it above.
        self.view.handle_event(cx, event, scope);
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        self.view.draw_walk(cx, scope, walk)
    }
}

impl NavigationBarButton {
    /// Sets the text shown in the built-in tooltip when this button is hovered.
    /// Pass an empty string to disable the built-in tooltip.
    pub fn set_tooltip_text(&mut self, text: impl Into<String>) {
        self.tooltip_text = text.into();
    }

    /// Sets what a double tap (or a mouse's double click) on this button counts as.
    pub fn set_double_click_mode(&mut self, mode: DoubleClickMode) {
        self.double_click_mode = mode;
    }

    /// Returns whether a click is still waiting for a second tap.
    pub fn is_click_waiting(&self) -> bool {
        !self.single_click_timer.is_empty()
    }

    /// Forgets the last click, e.g., because the user went somewhere else in the meantime.
    ///
    /// If it's still waiting for a second tap, it won't count at all.
    pub fn forget_last_click(&mut self, cx: &mut Cx) {
        self.stop_waiting(cx);
        self.last_click = None;
    }

    /// Stops waiting for a second tap, and returns whether we were.
    fn stop_waiting(&mut self, cx: &mut Cx) -> bool {
        if !self.is_click_waiting() {
            return false;
        }
        cx.stop_timer(std::mem::take(&mut self.single_click_timer));
        self.animator_play(cx, ids!(hover.off));
        true
    }

    /// Returns whether a press that went down at `abs` and `time` is the second tap after our `last_click`.
    fn is_second_tap(&self, abs: DVec2, time: f64, device: &DigitDevice) -> bool {
        self.last_click.is_some_and(|click| click.is_followed_by(abs, time, device.is_mouse()))
    }

    /// Sets whether this button is visually marked as selected.
    ///
    /// The "selected" state is drawn with a darker background
    /// (`COLOR_NAVIGATION_TAB_BG_ACTIVE`).
    ///
    /// Selection is *not* exclusive — to achieve radio-button-like behavior,
    /// the caller is responsible for clearing the selection on the other
    /// `NavigationBarButton`s in the group.
    pub fn set_selected(&mut self, cx: &mut Cx, is_selected: bool) {
        self.animator_toggle(cx, is_selected, Animate::No, ids!(active.on), ids!(active.off));
    }

    /// Shows this button as neither hovered nor pressed,
    /// for a button that moved away or was hidden without the pointer ever leaving it.
    pub fn reset_hover(&mut self, cx: &mut Cx) {
        self.animator_cut(cx, ids!(hover.off));
    }

    /// Returns `true` if this button was clicked (primary tap) in the given actions.
    pub fn clicked(&self, actions: &Actions) -> bool {
        if let Some(item) = actions.find_widget_action(self.widget_uid()) {
            return matches!(item.cast(), NavigationBarButtonAction::Clicked);
        }
        false
    }

    /// Returns `true` if this button was double-clicked in the given actions,
    /// which only happens in [`DoubleClickMode::DoubleClick`].
    pub fn double_clicked(&self, actions: &Actions) -> bool {
        if let Some(item) = actions.find_widget_action(self.widget_uid()) {
            return matches!(item.cast(), NavigationBarButtonAction::DoubleClicked);
        }
        false
    }

    /// Returns `true` if this button was secondary-clicked or long-pressed
    /// in the given actions.
    pub fn secondary_clicked(&self, actions: &Actions) -> bool {
        if let Some(item) = actions.find_widget_action(self.widget_uid()) {
            return matches!(item.cast(), NavigationBarButtonAction::SecondaryClicked);
        }
        false
    }
}

impl NavigationBarButtonRef {
    /// See [`NavigationBarButton::set_selected`].
    pub fn set_selected(&self, cx: &mut Cx, is_selected: bool) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.set_selected(cx, is_selected);
    }

    /// See [`NavigationBarButton::reset_hover`].
    pub fn reset_hover(&self, cx: &mut Cx) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.reset_hover(cx);
    }

    /// See [`NavigationBarButton::clicked`].
    pub fn clicked(&self, actions: &Actions) -> bool {
        self.borrow().is_some_and(|inner| inner.clicked(actions))
    }

    /// See [`NavigationBarButton::secondary_clicked`].
    pub fn secondary_clicked(&self, actions: &Actions) -> bool {
        self.borrow().is_some_and(|inner| inner.secondary_clicked(actions))
    }
}

/// Actions emitted by [`NavigationBarButton`] in response to user input.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum NavigationBarButtonAction {
    /// The user primary-clicked or tapped this button.
    Clicked,
    /// The user double-clicked or double-tapped this button, in [`DoubleClickMode::DoubleClick`].
    DoubleClicked,
    /// The user secondary-clicked or long-pressed this button.
    SecondaryClicked,
    /// The button has been hovered over (mouse-enter or long-press start).
    /// Includes the on-screen rect of the button so wrappers can position
    /// their own custom tooltip.
    HoverIn { widget_rect: Rect },
    /// The pointer has left the button.
    HoverOut,
    #[default]
    None,
}
