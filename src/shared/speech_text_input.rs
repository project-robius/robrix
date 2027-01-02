//! A text input with a microphone button inside it, for native speech-to-text dictation.
//!
//! Dictated words go into the text as ordinary undo-able edits, and the user can keep
//! typing, moving the caret, or composing with an IME while dictation is running.

use std::{cell::OnceCell, sync::{OnceLock, atomic::{AtomicBool, Ordering}}};
use makepad_widgets::{thread::SignalToUI, *};
use robius_speech::{NativeSpeechEvent, NativeSpeechSession, Replacement, SpeechErrorKind};
use crate::shared::popup_list::{PopupKind, enqueue_popup_notification};
use super::speech_input::{SpeechInput, SpeechPhase};

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    // Style the inner input via `text_input +: {..}`, but set its padding with `text_padding`;
    // while the microphone is shown, `mic_gutter` replaces its right padding to make room for it.
    mod.widgets.SpeechTextInput = #(SpeechTextInput::register_widget(vm)) {
        width: Fill, height: Fit
        flow: Overlay
        text_padding: 10
        mic_gutter: 40
        mic_tooltip: "Dictate"

        draw_meter: mod.draw.DrawQuad {
            // Set from Rust: the three most recent microphone levels, each normalized 0..=1.
            levels: instance(vec3(0.0, 0.0, 0.0))
            bar_color: instance((COLOR_SPEECH_BUTTON_LEVEL_BARS))
            pixel: fn() {
                let sdf = Sdf2d.viewport(self.pos * self.rect_size)
                // Three bars, centred in the button and scaled to its size.
                let unit = self.rect_size.y / 32.0
                let bar = 3.0 * unit
                let gap = 3.0 * unit
                let x = (self.rect_size.x - (bar * 3.0 + gap * 2.0)) * 0.5
                let middle = self.rect_size.y * 0.5
                let h0 = (4.0 + self.levels.x * 13.0) * unit
                let h1 = (4.0 + self.levels.y * 13.0) * unit
                let h2 = (4.0 + self.levels.z * 13.0) * unit
                sdf.box(x, middle - h0 * 0.5, bar, h0, 1.5 * unit)
                sdf.fill(self.bar_color)
                sdf.box(x + bar + gap, middle - h1 * 0.5, bar, h1, 1.5 * unit)
                sdf.fill(self.bar_color)
                sdf.box(x + (bar + gap) * 2.0, middle - h2 * 0.5, bar, h2, 1.5 * unit)
                sdf.fill(self.bar_color)
                return sdf.result
            }
        }

        text_input := RobrixTextInput {}

        speech_overlay := View {
            width: Fill, height: Fill
            flow: Right
            align: Align{x: 1.0, y: 1.0}
            // No vertical padding: the button is nearly as tall as a
            // single-line input, so any would push it past the bottom edge.
            padding: Inset{top: 0, bottom: 0, left: 4, right: 3}

            // Buttons put here sit beside the mic, then the two stack up
            // if the text would still wrap beside just one of them.
            extra_buttons := View { width: Fit, height: Fit }

            // One widget for both states: the icon at rest, the face under `draw_meter` while recording.
            speech_button := RobrixIconButton {
                width: 32, height: 32
                padding: 7
                spacing: 0
                grab_key_focus: false
                enable_long_press: false
                icon_walk: Walk{width: 18, height: 18}
                draw_icon +: {
                    svg: crate_resource("self://resources/icons/microphone.svg")
                    color: (COLOR_SPEECH_BUTTON_ICON)
                }
                draw_bg +: {
                    color: (COLOR_TRANSPARENT)
                    color_hover: (COLOR_SPEECH_BUTTON_BG_HOVER)
                    color_down: (COLOR_SPEECH_BUTTON_BG_DOWN)
                    blend: fn(under: vec4, over: vec4) -> vec4 {
                        let alpha = over.w + under.w * (1.0 - over.w)
                        let color = over.xyz * over.w + under.xyz * under.w * (1.0 - over.w)
                        return vec4(color / max(alpha, 0.0001), alpha)
                    }
                    pixel: fn() {
                        let sdf = Sdf2d.viewport(self.pos * self.rect_size)
                        let hovered = vec4(self.color_hover.xyz, self.color_hover.w * self.hover)
                        let pressed = vec4(self.color_down.xyz, self.color_down.w * self.down)
                        let face = self.blend(self.blend(self.color, hovered), pressed)
                        sdf.box(0.5, 0.5, self.rect_size.x - 1.0, self.rect_size.y - 1.0, self.border_radius)
                        sdf.fill(face)
                        return sdf.result
                    }
                }
            }
        }
    }
}

/// If a text has less room than this beside the microphone and the `extra_buttons`, which can't be stacked,
/// it gets the microphone's space.
/// This fits about 10 letters.
const MIN_TEXT_WIDTH: f64 = 60.0;

/// Whether a stopped session is still transcribing its last words.
///
/// Only one session can run at a time, so this is shared by all `SpeechTextInput`s.
static IS_FINISHING: AtomicBool = AtomicBool::new(false);

/// Cancels all dictation, e.g., when navigation hides the text input being dictated into.
pub fn cancel_all_dictation() {
    robius_speech::cancel_all();
    // Wake every `SpeechTextInput` up so that it notices its session has ended.
    SignalToUI::set_ui_signal();
}

/// Whether this platform has native speech recognition, checked once per app run.
fn is_speech_supported() -> bool {
    static IS_SPEECH_SUPPORTED: OnceLock<bool> = OnceLock::new();
    *IS_SPEECH_SUPPORTED.get_or_init(|| {
        let supported = NativeSpeechSession::is_supported();
        log!("Native speech-to-text input is {} (engine: {}).",
            if supported { "available" } else { "unavailable" },
            robius_speech::engine_name(),
        );
        supported
    })
}

/// A text input with a microphone button for speech-to-text dictation.
///
/// Its inner `text_input` is an ordinary `TextInput`; check its actions via [`SpeechTextInputRef::text_input_ref()`].
#[derive(Script, Widget)]
pub struct SpeechTextInput {
    #[source] source: ScriptObjectRef,
    #[deref] view: View,

    /// Whether to offer dictation at all, where the platform supports it.
    #[live(true)] has_mic: bool,
    /// The inner text input's padding, not counting the microphone's gutter.
    #[live] text_padding: Inset,
    /// The inner text input's right padding while the microphone button is shown.
    #[live] mic_gutter: f64,
    /// How much wider the gutter gets while `extra_buttons` sit beside the microphone.
    #[live] extra_buttons_width: f64,
    /// The space between the microphone and `extra_buttons`, whether side by side or stacked.
    #[live] button_spacing: f64,
    /// Puts the buttons and their gutter on the input's left side, rather than its right.
    #[live] are_buttons_on_left: bool,
    /// Keeps `extra_buttons` in the corner, so the mic is what moves up when the buttons stack.
    #[live] are_extra_buttons_in_corner: bool,
    /// The microphone button's tooltip while no session is running.
    #[live] mic_tooltip: String,
    /// Whether to drop the punctuation that recognizers add to sentences,
    /// e.g., for search filters that match names.
    #[live] drop_punctuation: bool,
    /// The microphone level meter, drawn over the microphone button while recording.
    #[live] draw_meter: DrawQuad,

    /// The currently-running speech-to-text dictation session.
    #[rust] speech: Option<SpeechInput>,
    /// Held while a session is running, so an `Escape` will cancel dictation.
    #[rust] cancel_scope: Option<CancelScope>,
    /// The phase shown by the microphone button, or `None` when no session is running.
    #[rust] shown_phase: Option<SpeechPhase>,
    /// The three most recent microphone levels shown in the button, oldest first.
    #[rust] shown_levels: Option<[f32; 3]>,
    /// Whether the recognizer turned out to be unavailable after all.
    #[rust] is_mic_hidden: bool,
    /// Whether this widget's session set [`IS_FINISHING`].
    #[rust] holds_finishing: bool,
    /// The inner text input, looked up once since we check its actions on every event.
    #[rust] text_input: OnceCell<TextInputRef>,
    #[rust] is_mic_shown: bool,
    /// Whether the text has the microphone's space for now, see [`MIN_TEXT_WIDTH`].
    #[rust] is_mic_left_out: bool,
    #[rust] are_buttons_stacked: bool,
    /// Whether there's enough room around us to stack the buttons, which makes us taller. They never stack in a single-line input.
    #[rust(true)] can_stack_buttons: bool,
    /// Our width at the last draw, so we notice when a resize should rearrange the buttons.
    #[rust] last_drawn_width: f64,
    /// The inner text input's padding, as we last set it.
    #[rust] input_padding: Inset,
}

impl ScriptHook for SpeechTextInput {
    fn on_after_apply(&mut self, vm: &mut ScriptVm, apply: &Apply, _scope: &mut Scope, _value: ScriptValue) {
        if apply.is_eval() || apply.is_animate() { return; }
        if apply.is_reload() {
            self.text_input = OnceCell::new();
        }
        let show_mic = self.has_mic && is_speech_supported() && !self.is_mic_hidden;
        vm.with_cx_mut(|cx| {
            self.show_mic(cx, show_mic);
            // Re-applying the DSL resets the button to its idle look, so restyle it for any running session.
            self.shown_phase = None;
            self.shown_levels = None;
            self.update_speech_controls(cx);
        });
    }
}

impl Drop for SpeechTextInput {
    fn drop(&mut self) {
        self.clear_finishing();
    }
}

impl Widget for SpeechTextInput {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        // Pressing `Escape` stops recording regardless of key focus, but only when
        // this session is the foreground thing (the latest owner of the cancel scope).
        if let Event::KeyDown(key) = event
            && key.key_code == KeyCode::Escape
            && self.cancel_scope.as_ref().is_some_and(|s| cx.owns_cancel(s))
        {
            match self.phase() {
                Some(SpeechPhase::Listening) => self.stop(),
                Some(SpeechPhase::Starting) => self.cancel(cx),
                _ => {}
            }
            self.update_speech_controls(cx);
            // Return here to prevent the inner text input from emitting its `Escaped` action
            // when we already "consumed" that Escape key press here for stopping dictation.
            return;
        }

        self.handle_speech_event(cx, event);
        self.view.handle_event(cx, event, scope);

        if let Event::Actions(actions) = event {
            if self.speech_button().clicked(actions) {
                self.toggle(cx);
            }
            if self.extra_buttons_width > 0.0 && self.text_input_ref().changed(actions).is_some() {
                self.rearrange_buttons(cx);
            }
        }

        // Now that the text in the input is up to date (after handling this event),
        // we can add any dictated words to it.
        // But we still wait if an IME is composing, or the user is dragging a selection
        // since we don't want those two things to conflict.
        let Some(speech) = self.speech.as_mut() else { return };
        let input = self.view.child_by_path(ids!(text_input)).as_text_input();
        if input.is_composing() || cx.fingers.is_area_captured(input.area()) {
            speech.dictation.interrupt();
            return;
        }
        let selection = input.selection();
        if let Some(replacement) = speech.dictation.settle(&input.text(), selection.start().index..selection.end().index) {
            self.apply_replacement(cx, replacement);
        }
        if self.speech.as_ref().is_some_and(|speech| speech.ended) {
            self.cancel(cx);
        }
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        self.view.draw_walk(cx, scope, walk)?;
        if self.shown_phase.is_some() {
            let rect = self.speech_button().area().rect(cx);
            self.draw_meter.draw_abs(cx, rect);
        }
        let width = self.view.area().rect(cx).size.x;
        if width != self.last_drawn_width {
            self.last_drawn_width = width;
            self.rearrange_buttons(cx);
        }
        DrawStep::done()
    }

    fn text(&self) -> String {
        self.text_input_ref().text()
    }

    /// Replaces the text, which ends any dictation into it.
    fn set_text(&mut self, cx: &mut Cx, text: &str) {
        self.cancel(cx);
        self.text_input_ref().set_text(cx, text);
        self.rearrange_buttons(cx);
    }

    fn set_key_focus(&self, cx: &mut Cx) {
        self.text_input_ref().set_key_focus(cx);
    }

    fn key_focus(&self, cx: &Cx) -> bool {
        self.text_input_ref().key_focus(cx)
    }
}

impl SpeechTextInput {
    fn text_input_ref(&self) -> TextInputRef {
        self.text_input
            .get_or_init(|| self.view.child_by_path(ids!(text_input)).as_text_input())
            .clone()
    }

    fn speech_button(&self) -> ButtonRef {
        self.view.child_by_path(ids!(speech_button)).as_button()
    }

    /// Returns the phase of the current speech recognition session, if one is running.
    fn phase(&self) -> Option<SpeechPhase> {
        self.speech.as_ref().filter(|speech| !speech.ended).map(|speech| speech.phase)
    }

    /// Starts, stops, or cancels dictation, as a click on the microphone button does.
    fn toggle(&mut self, cx: &mut Cx) {
        match self.phase() {
            Some(SpeechPhase::Listening) => self.stop(),
            Some(SpeechPhase::Starting) => self.cancel(cx),
            // Its last words are still on their way, so don't throw them away.
            Some(SpeechPhase::Finishing) => {}
            None => {
                let input = self.text_input_ref();
                input.set_key_focus(cx);
                let started = match SpeechInput::start(&input) {
                    // Only one session can run at a time, so the newest microphone press wins,
                    // unless the other session has stopped recording and is just finishing up.
                    Err(error) if error.kind() == SpeechErrorKind::Busy && !IS_FINISHING.load(Ordering::Relaxed) => {
                        cancel_all_dictation();
                        SpeechInput::start(&input)
                    }
                    started => started,
                };
                match started {
                    Ok(speech) => self.speech = Some(speech),
                    Err(error) => enqueue_popup_notification(format!("Speech input: {error}"), PopupKind::Error, Some(8.0)),
                }
            }
        }
        self.update_speech_controls(cx);
    }

    /// Stops recording, but keeps the session until its last words have been transcribed.
    fn stop(&mut self) {
        if let Some(speech) = self.speech.as_mut() {
            speech.stop();
            IS_FINISHING.store(true, Ordering::Relaxed);
            self.holds_finishing = true;
        }
    }

    /// Stop and discard any pending speech-to-text callbacks (with recognition text results).
    ///
    /// Any already-displayed text will stay in the text input.
    fn cancel(&mut self, cx: &mut Cx) {
        self.speech = None;
        self.clear_finishing();
        self.update_speech_controls(cx);
    }

    /// Marks the session as ended, committing any words held back while the user was editing.
    fn end_session(&mut self, cx: &mut Cx) {
        let replacement = self.speech.as_mut().and_then(|speech| {
            speech.ended = true;
            speech.dictation.transcript("", true)
        });
        if let Some(replacement) = replacement {
            self.apply_replacement(cx, replacement);
        }
        self.clear_finishing();
    }

    fn clear_finishing(&mut self) {
        if std::mem::take(&mut self.holds_finishing) {
            IS_FINISHING.store(false, Ordering::Relaxed);
        }
    }

    /// Puts a dictated replacement text snippet into the text input.
    ///
    /// This goes into the text input as an ordinary series of undo-able text edits.
    fn apply_replacement(&mut self, cx: &mut Cx, replacement: Replacement) {
        let undo = if replacement.continues { text_input::UndoGroup::Extend } else { text_input::UndoGroup::New };
        match self.text_input_ref().replace_range(cx, replacement.range, &replacement.text, undo) {
            Ok(()) => {
                if let Some(speech) = self.speech.as_mut() {
                    speech.dictation.applied();
                }
            }
            // If the text replacement was refused due to a live IME composition or the input filter,
            // nothing gets lost, so no worries.
            // The next transcript will still include the same words that weren't applied.
            Err(error) => log!("Speech input could not update the text: {error:?}"),
        }
        self.redraw(cx);
    }

    /// Shows or hides the microphone button, and the gutter it needs.
    fn show_mic(&mut self, cx: &mut Cx, show: bool) {
        self.is_mic_shown = show;
        // Without the mic, any extra buttons take its place.
        self.view.view(cx, ids!(speech_overlay)).set_visible(cx, show || self.extra_buttons_width > 0.0);
        self.is_mic_left_out = self.should_leave_out_mic(cx);
        self.are_buttons_stacked = self.should_stack_buttons(cx);
        self.apply_gutter(cx);
    }

    /// Stacks the buttons or puts them back side by side, and leaves out the microphone or brings it back, as the text calls for.
    fn rearrange_buttons(&mut self, cx: &mut Cx) {
        let should_stack = self.should_stack_buttons(cx);
        let should_leave_out_mic = self.should_leave_out_mic(cx);
        if should_stack != self.are_buttons_stacked || should_leave_out_mic != self.is_mic_left_out {
            self.are_buttons_stacked = should_stack;
            self.is_mic_left_out = should_leave_out_mic;
            self.apply_gutter(cx);
            self.redraw(cx);
        }
    }

    fn has_extra_buttons(&self, cx: &mut Cx) -> bool {
        self.extra_buttons_width > 0.0 && self.view.view(cx, ids!(extra_buttons)).visible()
    }

    /// Returns whether the text needs the microphone's space (see [`MIN_TEXT_WIDTH`]).
    ///
    /// The microphone stays while dictation is running, since that's also the button that stops it.
    fn should_leave_out_mic(&self, cx: &mut Cx) -> bool {
        if !self.is_mic_shown || self.phase().is_some() || !self.has_extra_buttons(cx)
            || (self.can_stack_buttons && self.text_input_ref().is_multiline())
        {
            return false;
        }
        let width = self.view.area().rect(cx).size.x;
        let far_padding = if self.are_buttons_on_left { self.text_padding.right } else { self.text_padding.left };
        // We don't know how much room the text has until we've been drawn.
        width > 0.0 && width - far_padding - self.mic_gutter - self.extra_buttons_width < MIN_TEXT_WIDTH
    }

    /// Returns whether the text would still wrap with the buttons stacked, leaving just one beside its line.
    ///
    /// Only then do they stack, so the text can't fit on one line again and unstack them.
    fn should_stack_buttons(&self, cx: &mut Cx) -> bool {
        if !self.is_mic_shown || self.extra_buttons_width <= 0.0 || !self.can_stack_buttons || !self.text_input_ref().is_multiline() {
            return false;
        }
        let far_padding = if self.are_buttons_on_left { self.text_padding.right } else { self.text_padding.left };
        let max_width = self.view.area().rect(cx).size.x - far_padding - self.mic_gutter;
        // We don't know how much room the text has until we've been drawn.
        if max_width <= 0.0 { return false; }
        let text_input = self.text_input_ref();
        let Some(input) = text_input.borrow() else { return false };
        let text = input.text();
        if text.contains('\n') { return true; }
        let laidout = input.draw_text.layout(cx, 0.0, 0.0, None, false, Align::default(), text.trim_end());
        // Half a point of slack, so rounding can't move them up for text that just fits.
        laidout.size_in_lpxs.width as f64 * input.draw_text.font_scale as f64 > max_width + 0.5
    }

    /// Sets the text input's padding to leave room for the buttons over it.
    ///
    /// In a multi-line input, the buttons are centered on the last line of text.
    /// Once they stack, the top one sits in the top corner,
    /// and the input grows tall enough to fit both.
    fn apply_gutter(&mut self, cx: &mut Cx) {
        let has_extra_buttons = self.has_extra_buttons(cx);
        let has_mic = self.is_mic_shown && !self.is_mic_left_out;
        self.speech_button().set_visible(cx, has_mic);
        let has_buttons = has_mic || has_extra_buttons;
        let is_stacked = self.are_buttons_stacked;
        let is_left = self.are_buttons_on_left;
        let mut padding = self.text_padding;
        if has_buttons {
            let mut gutter = self.mic_gutter;
            if has_extra_buttons && has_mic && !is_stacked {
                gutter += self.extra_buttons_width;
            }
            if is_left { padding.left = gutter; } else { padding.right = gutter; }
        }
        self.input_padding = padding;
        let text_input = self.text_input_ref();
        let line_height = text_input.is_multiline().then(|| get_line_height(cx, &text_input)).flatten();
        let speech_button = self.view.child_by_path(ids!(speech_button));
        if let Some(line_height) = line_height {
            let button_height = match speech_button.walk(cx).height {
                Size::Fixed(height) => height,
                _ => speech_button.area().rect(cx).size.y,
            };
            let extra_buttons_height = Some(self.view.view(cx, ids!(extra_buttons)).area().rect(cx).size.y)
                .filter(|height| *height > 0.0)
                .unwrap_or(button_height);
            // The buttons sit this far in from the side edge, and from the top or bottom edge they're against.
            let inset = self.text_padding.bottom + (line_height - button_height) / 2.0;
            if let Some(mut overlay) = self.view.view(cx, ids!(speech_overlay)).borrow_mut() {
                overlay.layout.flow = if is_stacked { Flow::Down } else { Flow::right() };
                overlay.layout.spacing = self.button_spacing;
                overlay.layout.distribute = if is_stacked { Distribute::SpaceBetween } else { Distribute::Start };
                overlay.layout.padding.top = inset;
                overlay.layout.padding.bottom = inset;
                if is_left { overlay.layout.padding.left = inset; } else { overlay.layout.padding.right = inset; }
            }
            if let Size::Fit { max, .. } = text_input.walk(cx).height {
                let min = is_stacked.then_some(FitBound::Abs(2.0 * inset + button_height + self.button_spacing + extra_buttons_height));
                text_input.set_height(cx, Size::Fit { min, max });
            }
        }
        if let Some(mut overlay) = self.view.view(cx, ids!(speech_overlay)).borrow_mut() {
            if is_left {
                overlay.layout.align.x = 0.0;
            }
            // The button in the corner comes last, except when the buttons sit side by side on the left.
            let is_corner_button_first = is_left && !is_stacked;
            let should_mic_be_first = is_corner_button_first != self.are_extra_buttons_in_corner;
            if (overlay.child_index(&speech_button) == Some(0)) != should_mic_be_first {
                overlay.swap_child(0, 1);
            }
        }
        let mut input = text_input;
        script_apply_eval!(cx, input, {padding: #(padding)});
    }

    fn update_speech_controls(&mut self, cx: &mut Cx) {
        let new_phase = self.phase();
        // We only want to update (re-own) the cancel scope if we've actually just started
        // a new speech session. We don't want updates (e.g., the phase going from Starting -> Listening)
        // to re-own the cancel scope, which would surprisingly make the Escape key stop dictation
        // even if something else had opened in front of the dictation session since it started.
        if matches!(new_phase, Some(SpeechPhase::Starting | SpeechPhase::Listening)) {
            if self.cancel_scope.is_none() {
                self.cancel_scope = Some(self.begin_cancel_scope_for(cx, CancelScopeKind::Escape));
            }
        } else {
            self.cancel_scope = None;
        }
        let levels = self.speech.as_ref().map(|speech| speech.levels);
        // Starting or ending a session completely re-styles the whole button;
        // a phase change only affects the tooltip, so only that needs redrawing.
        let is_active = new_phase.is_some();
        if is_active != self.shown_phase.is_some() {
            let mut button = self.speech_button();
            if is_active {
                // The soundwave animation replaces the icon rather than sitting beside it,
                // so we just hide the microphone icon while recording.
                script_apply_eval!(cx, button, {
                    draw_icon +: {color: mod.widgets.COLOR_TRANSPARENT}
                    draw_bg +: {
                        color: mod.widgets.COLOR_SPEECH_BUTTON_BG_RECORDING,
                        color_hover: mod.widgets.COLOR_SPEECH_BUTTON_BG_RECORDING_HOVER,
                        color_down: mod.widgets.COLOR_SPEECH_BUTTON_BG_RECORDING_HOVER,
                    }
                });
            } else {
                script_apply_eval!(cx, button, {
                    draw_icon +: {color: mod.widgets.COLOR_SPEECH_BUTTON_ICON}
                    draw_bg +: {
                        color: mod.widgets.COLOR_TRANSPARENT,
                        color_hover: mod.widgets.COLOR_SPEECH_BUTTON_BG_HOVER,
                        color_down: mod.widgets.COLOR_SPEECH_BUTTON_BG_DOWN,
                    }
                });
            }
            self.redraw(cx);
        }
        if new_phase != self.shown_phase {
            self.shown_phase = new_phase;
            self.rearrange_buttons(cx);
            self.redraw(cx);
        }
        if levels != self.shown_levels {
            self.shown_levels = levels;
            if let Some(levels) = levels {
                self.draw_meter.set_dyn_instance(cx, id!(levels), &levels);
                self.draw_meter.update_instance_area_value(cx, ids!(levels));
            }
        }
    }

    fn handle_speech_event(&mut self, cx: &mut Cx, event: &Event) {
        // Leaving the app ends dictation. Typing in the text input does not.
        if self.speech.is_some() && matches!(event, Event::Background | Event::Shutdown) {
            self.cancel(cx);
        } else if let Some(speech) = self.speech.as_mut() {
            // This event may be about to change the text, and we read new
            // speech results below, before it gets there. So hold the words back.
            speech.dictation.interrupt();
        }
        let events = self.speech.as_mut().map(|speech| speech.poll()).unwrap_or_default();
        for event in events {
            match event {
                NativeSpeechEvent::Transcript { text, is_final } => {
                    let text = if self.drop_punctuation { remove_punctuation(&text) } else { text };
                    // Returns nothing while held: the keystroke hasn't reached the text
                    // input yet, so writing now would drag the caret out from under it.
                    let Some(speech) = self.speech.as_mut() else { break };
                    if let Some(replacement) = speech.dictation.transcript(&text, is_final) {
                        self.apply_replacement(cx, replacement);
                    }
                }
                // The session is dropped once this event has been dispatched, so
                // a final utterance that arrived alongside its end still lands.
                NativeSpeechEvent::Stopped => {
                    self.end_session(cx);
                    break;
                }
                NativeSpeechEvent::Error(error) => {
                    self.end_session(cx);
                    // Only hide the microphone once the recognizer is really gone:
                    // Unavailable can also mean something retryable, like lost network.
                    if error.kind() == SpeechErrorKind::Unavailable
                        && !NativeSpeechSession::is_supported()
                    {
                        self.is_mic_hidden = true;
                        self.show_mic(cx, false);
                    }
                    enqueue_popup_notification(format!("Speech input: {error}"), PopupKind::Error, Some(8.0));
                    break;
                }
                _ => {}
            }
        }
        self.update_speech_controls(cx);

        let button = self.speech_button();
        let area = button.area();
        match event.hits(cx, area) {
            Hit::FingerHoverIn(_) => {
                cx.widget_action(button.widget_uid(), TooltipAction::HoverIn {
                    // Name the shortcut only while it does something, and name what
                    // it does: while finishing there is nothing left for it to stop.
                    text: match self.phase() {
                        Some(SpeechPhase::Listening) => "Stop speech input (Esc)".into(),
                        Some(SpeechPhase::Starting) => "Cancel speech input (Esc)".into(),
                        Some(SpeechPhase::Finishing) => "Finishing transcription…".into(),
                        None => self.mic_tooltip.clone(),
                    },
                    widget_rect: area.rect(cx),
                    options: CalloutTooltipOptions { position: TooltipPosition::Left, ..Default::default() },
                });
            }
            Hit::FingerHoverOut(_) => cx.widget_action(button.widget_uid(), TooltipAction::HoverOut),
            _ => {}
        }
    }
}

impl SpeechTextInputRef {
    /// Returns the inner text input, e.g., to check for its actions like `changed()` or `returned()`.
    pub fn text_input_ref(&self) -> TextInputRef {
        self.child_by_path(ids!(text_input)).as_text_input()
    }

    /// Sets the padding on the left of the text, or makes it the same as the right one if it's `None`.
    pub fn set_left_text_padding(&self, cx: &mut Cx, padding: Option<f64>) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.text_padding.left = padding.unwrap_or(inner.text_padding.right);
        inner.apply_gutter(cx);
    }

    /// Shows or hides the `extra_buttons`, and the gutter they need.
    pub fn show_extra_buttons(&self, cx: &mut Cx, show: bool) {
        let Some(mut inner) = self.borrow_mut() else { return };
        let extra_buttons = inner.view.view(cx, ids!(extra_buttons));
        if extra_buttons.visible() != show {
            extra_buttons.set_visible(cx, show);
            inner.is_mic_left_out = inner.should_leave_out_mic(cx);
            inner.apply_gutter(cx);
            inner.redraw(cx);
        }
    }

    /// Stops dictation, discarding words not yet transcribed; words already in the text input stay.
    pub fn cancel_dictation(&self, cx: &mut Cx) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.cancel(cx);
        }
    }

    /// Restores the inner text input's text and selection from the given saved state.
    pub fn restore_text_input_state(&self, cx: &mut Cx, state: TextInputState) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.text_input_ref().restore_state(cx, state);
        inner.rearrange_buttons(cx);
    }

    /// Returns whether the input's empty text would still fit on one line if the input were `narrower_by` narrower.
    ///
    /// Before we've been drawn we can't tell, so this says it fits.
    pub fn does_empty_text_fit(&self, cx: &mut Cx, narrower_by: f64) -> bool {
        let Some(inner) = self.borrow() else { return true };
        if inner.view.area().is_empty() { return true; }
        let width = inner.view.area().rect(cx).size.x;
        let text_input = inner.text_input_ref();
        let Some(input) = text_input.borrow() else { return true };
        let laidout = input.draw_text.layout(cx, 0.0, 0.0, None, false, Align::default(), input.empty_text());
        laidout.size_in_lpxs.width as f64 * input.draw_text.font_scale as f64
            <= width - inner.input_padding.left - inner.input_padding.right - narrower_by
    }

    /// Sets whether the buttons can stack, which makes us taller. If not, a text that's too narrow gets the microphone's space.
    pub fn set_can_stack_buttons(&self, cx: &mut Cx, can_stack_buttons: bool) {
        let Some(mut inner) = self.borrow_mut() else { return };
        if inner.can_stack_buttons != can_stack_buttons {
            inner.can_stack_buttons = can_stack_buttons;
            inner.rearrange_buttons(cx);
        }
    }

    /// Returns the smallest height our text input can be while still showing a full line of text,
    /// or our stacked buttons if they're taller.
    pub fn get_min_text_input_height(&self, cx: &mut Cx) -> f64 {
        let Some(inner) = self.borrow() else { return 0.0 };
        let text_input = inner.text_input_ref();
        let one_line_height = get_line_height(cx, &text_input).unwrap_or(0.0) + inner.text_padding.height();
        let stacked_buttons_height = match text_input.walk(cx).height {
            Size::Fit { min: Some(FitBound::Abs(height)), .. } => height,
            _ => 0.0,
        };
        one_line_height.max(stacked_buttons_height)
    }

    /// Returns the smallest height we can be while our text input still shows a full line of text.
    pub fn get_min_height(&self, cx: &mut Cx) -> f64 {
        let min_text_input_height = self.get_min_text_input_height(cx);
        let Some(inner) = self.borrow() else { return 0.0 };
        min_text_input_height + inner.view.layout.padding.height()
    }

    /// Like [`Self::cancel_dictation()`] for callers without a `Cx`:
    /// releases the microphone and cancel scope now.
    pub fn release_microphone(&self) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.speech = None;
            inner.cancel_scope = None;
            inner.clear_finishing();
        }
    }

}

/// Removes the punctuation that recognizers add at the end of a sentence, and often after a pause.
pub(super) fn remove_punctuation(text: &str) -> String {
    const MARKS: [char; 4] = ['.', ',', '!', '?'];
    // Chinese and Japanese don't put a space after their marks.
    let text = text.replace(['。', '，', '、', '！', '？'], "");
    let words = text.split_whitespace()
        // A period after a few letters usually belongs to an abbreviation, as in "St. Louis".
        .map(|word| if word.ends_with('.') && word.len() <= 4 { word } else { word.trim_end_matches(MARKS) })
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>();
    words.join(" ").trim_end_matches(MARKS).to_owned()
}

/// Returns how tall one line of the given text input's text is.
///
/// Every line is as tall as the font says, whatever text is in it.
fn get_line_height(cx: &mut Cx, text_input: &TextInputRef) -> Option<f64> {
    let input = text_input.borrow()?;
    let laidout = input.draw_text.layout(cx, 0.0, 0.0, None, false, Align::default(), "X");
    Some(laidout.size_in_lpxs.height as f64 * input.draw_text.font_scale as f64)
}

