//! Shared logic for handling gray hover/press highlights for list items.

use makepad_widgets::*;

use crate::settings::app_preferences::AppPreferencesGlobal;

/// Returns whether the given device highlights an item that it hovers over or presses.
///
/// The user can turn this off for a mouse, but a touch always highlights what it presses.
pub fn can_highlight(cx: &mut Cx, device: &DigitDevice) -> bool {
    !device.has_hovers() || cx.global::<AppPreferencesGlobal>().0.highlight_on_hover
}

/// Returns whether an item is still highlighted after the given press on it ended,
/// which requires a mouse that's still hovering over it.
pub fn is_highlighted_after_press(cx: &mut Cx, fe: &FingerUpEvent) -> bool {
    fe.device.has_hovers() && fe.is_over && can_highlight(cx, &fe.device)
}

/// Hit-tests the given `area`, drives the widget's `bg_hover` animator, and returns the hit.
///
/// If the user turned off highlighting items on hover, only a touch turns the `bg_hover` on.
///
/// The `claim_before` area should come from `event.pointer_claimed_area()`, which should've been
/// obtained *before* the widget forwarded the event to its children (e.g., at the start of `handle_event()`).
///
/// If `keep_hovered` is `true`, the hover will be left on even if the hit-test says it should be off.
pub fn handle_hover_hit<W: AnimatorImpl>(
    widget: &mut W,
    cx: &mut Cx,
    event: &Event,
    area: Area,
    claim_before: Area,
    keep_hovered: bool,
) -> Hit {
    handle_hover_hit_with_test(
        widget,
        cx,
        event,
        area,
        claim_before,
        keep_hovered,
        Inset::rect_contains_with_inset
    ).0
}

/// Same as [`handle_hover_hit()`], but with a custom hit test.
///
/// The `hit_test` fn only narrows the returned hit, it doesn't affect
/// the area that may be hovered.
///
/// Also returns whether the `area` is now hovered (or pressed), or `None` if the event didn't change that.
/// This doesn't depend on whether the user turned off highlighting items on hover.
pub fn handle_hover_hit_with_test<W: AnimatorImpl, F>(
    widget: &mut W,
    cx: &mut Cx,
    event: &Event,
    area: Area,
    claim_before: Area,
    keep_hovered: bool,
    hit_test: F,
) -> (Hit, Option<bool>)
where
    F: Fn(Vec2d, &Rect, &Option<Inset>) -> bool,
{
    // A hover hit can only be delivered to exactly one widget, so if a child claimed it
    // then that would leave the given `widget` not hovered.
    // Here, we want to activate the hover for the widget even if a child claimed it,
    // but not if an ancestor widget claimed it.
    let mut is_hovered = match event {
        Event::MouseMove(mm) if !area.clipped_rect(cx).contains(mm.abs) => Some(false),
        Event::MouseMove(_) if cx.fingers.first_mouse_button.is_none() => Some(claim_before.is_empty()),
        Event::ClearHover => Some(false),
        _ => None,
    };

    let hit = event.hits_with_test(cx, area, hit_test);
    let mut is_touch = false;
    match &hit {
        Hit::FingerHoverIn(_) => is_hovered = Some(true),
        Hit::FingerDown(fe) => (is_hovered, is_touch) = (Some(true), fe.device.is_touch()),
        Hit::FingerLongPress(fe) => (is_hovered, is_touch) = (Some(true), fe.device.is_touch()),
        Hit::FingerMove(fe) if !fe.is_over => is_hovered = Some(false),
        // A released hit clears all hovers, unless the mouse is still hovering over us.
        Hit::FingerUp(fe) => is_hovered = Some(fe.device.has_hovers() && fe.is_over),
        _ => { }
    }

    match is_hovered {
        Some(true) if is_touch || cx.global::<AppPreferencesGlobal>().0.highlight_on_hover => {
            widget.animator_play(cx, ids!(bg_hover.on));
        }
        Some(_) if !keep_hovered => {
            widget.animator_play(cx, ids!(bg_hover.off));
        }
        _ => { }
    }
    (hit, is_hovered)
}
