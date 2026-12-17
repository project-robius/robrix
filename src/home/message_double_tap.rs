//! Double-tapping (or double-clicking) a message does what the user chose in the App Settings:
//! it toggles their quick reaction on the message, or replies to it (or edits it, if it's their own), or does nothing.
//!
//! It only counts on the parts of a message that don't take the press themselves, unlike a link or the reply preview.
//! Once messages have selectable text, selecting it should take precedence too, so that double-clicking text selects a word.

use makepad_widgets::*;

use crate::{
    home::{event_reaction_list::REACTING_NOT_ALLOWED, message_swipe::ReplyOrEdit, new_message_context_menu::{MessageAbilities, MessageDetails}, quick_reaction::QuickReaction, room_screen::MessageAction},
    settings::app_preferences::{AppPreferencesGlobal, DoubleTapAction},
    shared::{double_tap::{DOUBLE_TAP_TIMEOUT, Tap}, popup_list::{PopupKind, enqueue_popup_notification}},
};

/// The taps on a message, which take the user's chosen action on it when they make a double tap.
#[derive(Default)]
pub struct MessageDoubleTap {
    last_tap: Option<Tap>,
}

impl MessageDoubleTap {
    /// Handles the release of a press on the given message,
    /// taking the user's chosen action on it if that was the second tap of a double tap.
    ///
    /// If it was a tap that could still be the first tap of a double tap,
    /// this returns how many seconds to wait before it's known to be a single tap.
    pub fn handle_finger_up(&mut self, cx: &mut Cx, fe: &FingerUpEvent, details: &MessageDetails) -> Option<f64> {
        let last_tap = self.last_tap.take();
        if !(fe.is_over && fe.is_primary_hit() && fe.was_tap()) {
            return None;
        }
        if !last_tap.is_some_and(|tap| tap.is_followed_by(fe.abs_start, fe.capture_time, fe.device.is_mouse())) {
            self.last_tap = Some(Tap { down_abs: fe.abs_start, down_time: fe.capture_time, up_time: fe.time });
            return Some((DOUBLE_TAP_TIMEOUT - (fe.time - fe.capture_time)).max(0.0));
        }
        let prefs = &cx.global::<AppPreferencesGlobal>().0;
        let action = match prefs.double_tap_action {
            DoubleTapAction::React => react(details, &prefs.quick_reaction),
            DoubleTapAction::ReplyOrEdit => reply_or_edit(details),
            DoubleTapAction::Nothing => return None,
        };
        match action {
            Ok(action) => cx.widget_action(details.room_screen_widget_uid, action),
            // A double tap has nothing to show for itself, so we always say why it didn't work.
            Err(reason) => enqueue_popup_notification(reason, PopupKind::Warning, Some(4.0)),
        }
        None
    }
}

/// Returns the action that toggles the given `reaction` on the given message, or why it can't.
fn react(details: &MessageDetails, reaction: &QuickReaction) -> Result<MessageAction, &'static str> {
    let abilities = details.abilities;
    if abilities.contains(MessageAbilities::CanReact) {
        Ok(MessageAction::React { details: details.clone(), reaction: reaction.as_str().to_owned() })
    } else if !abilities.contains(MessageAbilities::IsMessage) {
        Err("You can only react to messages.")
    } else if !abilities.contains(MessageAbilities::CanReactInRoom) {
        Err(REACTING_NOT_ALLOWED)
    } else if !abilities.contains(MessageAbilities::HasEventId) {
        Err("You can't react to a message that hasn't been sent yet.")
    } else {
        Err("You can't react to a deleted message.")
    }
}

/// Returns the action that edits the given message if it's the user's own, or else replies to it, or why it can't.
fn reply_or_edit(details: &MessageDetails) -> Result<MessageAction, &'static str> {
    match ReplyOrEdit::for_message(details.abilities) {
        Some(action) => Ok(action.message_action(details.clone())),
        // Only the user's own messages can be unsent, and some of them (e.g., uploads) can't be edited until they're sent.
        None if !details.abilities.contains(MessageAbilities::HasEventId) => Err("You can't edit a message that hasn't been sent yet."),
        None => Err("You don't have permission to post to this room."),
    }
}
