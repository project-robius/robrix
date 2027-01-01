//! Wrapper around a `TextInput` that shows an auto-complete popup upon trigger characters,
//! with a microphone button for speech-to-text dictation (see [`SpeechTextInput`](crate::shared::speech_text_input::SpeechTextInput)).
//!
//! Currently we use it for:
//! 1. Showing members in a room (upon pressing '@')
//! 2. Showing known rooms and spaces (upon pressing '#')
//! 3. Showing slash commands (upon pressing '/')
//! 4. Showing emoji (upon typing a ':' and the start of a shortcode)
//!
//! It also has a button that shows the emoji picker, which inserts emoji into its text.

use std::{collections::{BTreeSet, HashMap}, sync::Arc};
use makepad_widgets::{text::selection::Cursor, text_input::UndoGroup, *};
use makepad_widgets::makepad_platform::event::finger::TouchState;
use matrix_sdk::{
    room::RoomMember,
    ruma::{
        events::{Mentions, room::member::MembershipState},
        matrix_uri::MatrixId, OwnedRoomId, OwnedUserId, UserId,
    },
};
use crate::{
    home::rooms_list::RoomsListRef,
    profile::user_profile::member_display_name,
    settings::app_preferences::AppPreferencesGlobal,
    shared::{
        emoji_catalog::{can_draw, get_emoji_catalog, get_shortcode, with_skin_tone, without_skin_tone},
        emoji_picker::{EmojiPickerAction, get_picked_emoji},
        emoji_picker_popup::get_emoji_picker_popup,
        mention_popup::{MentionItem, MentionablePopupRef},
        recent_emojis::{get_pick_counts, get_skin_tone, record_emoji_pick},
        slash_commands::{self, SlashCommandOutcome},
        speech_text_input::{SpeechTextInputRef, SpeechTextInputWidgetRefExt},
    },
    sliding_sync::{submit_async_request, MatrixLinkAction, MatrixRequest, UserPowerLevels},
    utils::{self, MatchQuality, has_only_soft_keyboard},
};

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    mod.widgets.MentionableTextInput = #(MentionableTextInput::register_widget(vm)) {
        width: Fill,
        height: Fit
        allow_slash_commands: true

        speech_text_input := SpeechTextInput {
            mic_tooltip: "Dictate a message"
            // 30 pt buttons, so the mic still fits above the emoji button in a two-line message.
            mic_gutter: 38
            // The emoji button plus the space between it and the mic.
            extra_buttons_width: 32
            button_spacing: 2
            are_extra_buttons_in_corner: true
            text_input +: { is_multiline: true }

            speech_overlay +: {
                extra_buttons +: {
                    emoji_button := RobrixIconButton {
                        width: 30, height: 30
                        margin: 0, padding: 0, spacing: 0
                        align: Align{x: 0.5, y: 0.5}
                        // Tapping it keeps the message focused, so the soft keyboard stays up while picking emoji.
                        grab_key_focus: false
                        hide_keyboard_on_tap: false
                        icon_walk: Walk{width: 19, height: 19}
                        draw_icon +: {
                            svg: (ICON_EMOJI)
                            color: (COLOR_SPEECH_BUTTON_ICON)
                        }
                        draw_bg +: {
                            color: (COLOR_TRANSPARENT)
                            color_hover: (COLOR_SPEECH_BUTTON_BG_HOVER)
                            color_down: (COLOR_SPEECH_BUTTON_BG_DOWN)
                        }
                    }
                }
                speech_button +: {
                    width: 30, height: 30
                    margin: 0
                    padding: 6
                }
            }
        }
    }
}

#[derive(Script, ScriptHook, Widget)]
pub struct MentionableTextInput {
    #[source] source: ScriptObjectRef,
    #[deref] view: View,

    /// Whether typing '/' at the start should offer slash commands.
    /// Inputs that edit an existing message set this to `false`, since they
    /// send an edit rather than a new message.
    #[live] allow_slash_commands: bool,

    #[rust] room_id: Option<OwnedRoomId>,
    #[rust] room_members: Option<Arc<Vec<RoomMember>>>,
    /// Cached room display name, refreshed on room change (avoids a per-keystroke lookup).
    #[rust] room_name: String,
    #[rust] user_power_levels: UserPowerLevels,

    #[rust] active_trigger: Option<ActiveTrigger>,
    #[rust] request_id: u64,

    /// A superset of possible mentions that might be in the current textinput.
    /// Mentions may have been deleted after adding them, so we have to check for them
    /// before sending the message in the textinput.
    #[rust] possible_mentions: Mentions,
    /// The links we generated for mentioned rooms that don't have an alias,
    /// which replace those rooms' plain links right before sending.
    #[rust] mentioned_room_links: HashMap<OwnedRoomId, String>,
    /// Whether the current mouse press started on the mention popup or the emoji picker.
    #[rust] was_mouse_down_on_popup: bool,
    /// Whether our text input had the key focus when the emoji picker was opened, so closing it gives that back.
    #[rust] was_focused_before_emoji_picker: bool,
    /// Whether the user's latest typing ended with a colon, which can close a `:shortcode:`.
    #[rust] was_colon_typed: bool,
}

impl Widget for MentionableTextInput {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        let uid = self.widget_uid();

        let popup_ref = self.popup_ref(cx);

        if let Event::TextInput(text_event) = event && cx.has_key_focus(self.text_input_ref().area()) {
            self.was_colon_typed = text_event.input.ends_with(':');
        }

        // The mentionable popup can close on its own (without us explicitly telling it to),
        // so if that happens we need to clear our state and disconnect from it.
        if self.active_trigger.is_some() && !popup_ref.is_open_for(uid) {
            self.active_trigger = None;
            // Invalidate any in-flight background match, as `close_popup` does.
            self.request_id = self.request_id.wrapping_add(1);
            self.redraw(cx);
        }

        // Holding down Enter shouldn't send anything, as its press may have just picked a mention, or saved an edit
        // and brought the user back to a message that they aren't done writing.
        if let Event::KeyDown(KeyEvent { key_code: KeyCode::ReturnKey | KeyCode::NumpadEnter, is_repeat: true, modifiers, .. }) = event
            && (modifiers.is_primary() || (cx.global::<AppPreferencesGlobal>().0.send_on_enter && !modifiers.any()))
        {
            return;
        }

        // Handle events/actions that are relevant to a currently-open mention popup.
        if popup_ref.is_open_for(uid) {
            // On a window resize, the textinput moved, so re-anchor the popup to the cursor.
            if let Event::Actions(actions) = event {
                if actions.iter().any(|a| matches!(a.as_widget_action().cast(), WindowAction::WindowGeomChange(_))) {
                    let anchor = self.popup_anchor(cx);
                    popup_ref.set_anchor(cx, uid, anchor);
                }
            }

            // When the mention popup is open, key presses like arrows and return should be forwarded
            // to it so it can handle them (instead of treating them as regular TextInput navigation).
            // Obviously we can't just give key focus to the popup because we still need to let
            // the user type characters into the text input so they can filter the matches in the popup.
            //
            // While we typically don't want to match on "raw" events (see the comments i added to the
            // various `Event` variants in Makepad), here we don't really have a choice because we're
            // handling events for a different widget and delivering events to it.
            let text_input_area = self.text_input_ref().area();
            if cx.has_key_focus(text_input_area) {
                if let Event::KeyDown(ke) = event {
                    match ke.key_code {
                        KeyCode::ArrowDown => {
                            popup_ref.move_focus(cx, 1);
                            return;
                        }
                        KeyCode::ArrowUp => {
                            popup_ref.move_focus(cx, -1);
                            return;
                        }
                        KeyCode::ReturnKey | KeyCode::NumpadEnter => {
                            if let Some(item) = popup_ref.focused_item() {
                                self.selection_made(cx, item);
                                return;
                            }
                        }
                        _ => {}
                    }
                }
            }

            /// Returns true if the tap/click location was outside of the text input or the mention popup.
            fn is_outside(cx: &mut Cx, pref: &MentionablePopupRef, input_area: &Area, loc: DVec2) -> bool {
                !pref.content_rect(cx).contains(loc) && !input_area.rect(cx).contains(loc)
            }

            // The popup handles Escape/Back itself; the input also detects outside clicks.
            let should_dismiss = match event {
                // Let the popup itself handle the back button, otherwise if we both handle it
                // then a single back-press would hide the popup and go back to the previous room.
                Event::MouseDown(e) => !e.button.is_back()
                    && is_outside(cx, &popup_ref, &text_input_area, e.abs),
                Event::TouchUpdate(e) => e.touches.iter().any(
                    |t| t.state == TouchState::Start && is_outside(cx, &popup_ref, &text_input_area, t.abs)
                ),
                _ => false,
            };
            if should_dismiss {
                self.close_popup(cx);
            }
        }

        // Don't send presses on the popup (or emoji picker) to the text input, otherwise it will lose key focus
        // and hide the soft keyboard / IME, which is super annoying on mobile.
        // The only exception is when the text input is being dragged.
        let is_on_popup = |cx: &mut Cx, loc: DVec2| {
            let emoji_picker = get_emoji_picker_popup(cx);
            (popup_ref.is_open_for(uid) && popup_ref.content_rect(cx).contains(loc))
                || (emoji_picker.is_open_for(uid) && emoji_picker.content_rect(cx).contains(loc))
        };
        let is_popup_press = match event {
            Event::MouseDown(e) => {
                self.was_mouse_down_on_popup = is_on_popup(cx, e.abs);
                self.was_mouse_down_on_popup
            }
            // Any mouse up event outside the text input will unfocus it, so don't let that happen.
            Event::MouseUp(_) => std::mem::take(&mut self.was_mouse_down_on_popup),
            // Withholding a touch's start is enough, as the text input ignores touches it didn't see start.
            Event::TouchUpdate(e) => e.touches.iter().any(|t| t.state == TouchState::Start && is_on_popup(cx, t.abs)),
            _ => false,
        };
        if !is_popup_press || cx.fingers.is_area_captured(self.text_input_ref().area()) {
            self.view.handle_event(cx, event, scope);
        }

        if let Event::Actions(actions) = event {
            for action in actions {
                // Handle updated matches for the current query, but only if it's ours.
                if let Some(results) = action.downcast_ref::<MentionMatches>() {
                    if results.owner == uid && results.request_id == self.request_id {
                        let empty = self.active_trigger.map_or("", |t| t.kind.empty_message());
                        popup_ref.set_results(cx, uid, results.items.clone(), false, empty);
                    }
                }
                // Only keep a generated link if our text has a plain link to that room.
                if let Some(MatrixLinkAction { room_id, copy_to_clipboard: false, result: Ok(link) }) = action.downcast_ref()
                    && self.text().contains(&format!("]({})", room_id.matrix_to_uri()))
                {
                    self.mentioned_room_links.insert(room_id.clone(), link.clone());
                }
            }

            if popup_ref.is_open_for(uid) {
                if let Some(item) = popup_ref.clicked_item(actions) {
                    self.selection_made(cx, item);
                    return;
                }
            }

            let emoji_picker = get_emoji_picker_popup(cx);
            let emoji_button = self.child_by_path(ids!(emoji_button)).as_button();
            let text_input = self.text_input_ref();
            // We check this upon the press, since releasing it outside of the text input takes its key focus away.
            if emoji_button.pressed(actions) && !emoji_picker.is_open_for(uid) {
                self.was_focused_before_emoji_picker = cx.has_key_focus(text_input.area());
            }
            if emoji_button.clicked(actions) {
                if emoji_picker.is_open_for(uid) {
                    emoji_picker.close(cx);
                    if self.was_focused_before_emoji_picker {
                        text_input.take_key_focus(cx);
                    }
                } else {
                    // Only one popup can block scrolling elsewhere at a time.
                    self.close_popup(cx);
                    emoji_picker.show_insert_picker(cx, uid, self.child_by_path(ids!(speech_text_input)), self.child_by_path(ids!(emoji_button)));
                }
            }
            if let Some((emoji, keep_open)) = get_picked_emoji(actions, uid) {
                let selection = text_input.selection();
                if let Err(e) = text_input.replace_range(cx, selection.start().index .. selection.end().index, &emoji, UndoGroup::New) {
                    error!("Failed to insert the picked emoji {emoji} into the message input: {e:?}");
                }
                // The emoji picker closed, so the user can keep typing right away.
                if !keep_open {
                    text_input.set_key_focus(cx);
                }
            }
            // Giving the key focus back to a soft keyboard would also bring it back up.
            if self.was_focused_before_emoji_picker
                && !has_only_soft_keyboard(cx)
                && actions.filter_widget_actions(uid).any(|action| matches!(action.cast(), EmojiPickerAction::Cancelled))
            {
                text_input.take_key_focus(cx);
            }

            // The emoji picker places itself beside us as it's drawn, so it needs to be drawn again as we grow.
            if emoji_picker.is_open_for(uid) && text_input.changed(actions).is_some() {
                emoji_picker.redraw(cx);
            }
            if cx.has_key_focus(text_input.area()) && text_input.changed(actions).is_some() {
                self.refresh_popup(cx);
            }
        }
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        let text_input = self.text_input_ref();
        let send_on_enter = cx.global::<AppPreferencesGlobal>().0.send_on_enter;
        // Drawing the text input also tells the platform whether a physical Enter key adds a line. If so, mobile platforms
        // add it without sending us the key press, which the popup needs, so we never tell them that while it's open.
        let does_popup_need_enter = !has_only_soft_keyboard(cx) && self.popup_ref(cx).is_open_for(self.widget_uid());
        text_input.set_submit_on_enter(send_on_enter || does_popup_need_enter);
        let step = self.view.draw_walk(cx, scope, walk);
        text_input.set_submit_on_enter(send_on_enter);
        step
    }

    fn text(&self) -> String {
        self.text_input_ref().text()
    }

    fn set_text(&mut self, cx: &mut Cx, text: &str) {
        self.close_popup(cx);
        self.speech_text_input_ref().set_text(cx, text);
        if text.trim().is_empty() {
            self.possible_mentions = Mentions::new();
            self.mentioned_room_links.clear();
        }
        self.redraw(cx);
    }

    fn set_key_focus(&self, cx: &mut Cx) {
        self.text_input_ref().set_key_focus(cx);
    }
}

impl MentionableTextInput {
    fn text_input_ref(&self) -> TextInputRef {
        self.child_by_path(ids!(text_input)).as_text_input()
    }

    fn speech_text_input_ref(&self) -> SpeechTextInputRef {
        self.child_by_path(ids!(speech_text_input)).as_speech_text_input()
    }

    fn popup_ref(&self, cx: &mut Cx) -> MentionablePopupRef {
        if cx.has_global::<MentionablePopupRef>() {
            cx.get_global::<MentionablePopupRef>().clone()
        } else {
            MentionablePopupRef::default()
        }
    }

    /// Returns the rectangle of the current line of text, in absolute window coordinates.
    ///
    /// If the text input cursor isn't set, it returns the rectangle of the text input itself.
    fn popup_anchor(&self, cx: &mut Cx) -> Rect {
        self.text_input_ref()
            .cursor_rect_in_absolute(cx)
            .unwrap_or_else(|| self.text_input_ref().area().rect(cx))
    }

    /// Re-detects the active trigger (e.g., when text changed) and starts or closes the matching.
    fn refresh_popup(&mut self, cx: &mut Cx) {
        let text = self.text_input_ref().text();
        let cursor = self.text_input_ref().cursor().index;
        let was_colon_typed = std::mem::take(&mut self.was_colon_typed);

        match detect_trigger(&text, cursor, self.allow_slash_commands) {
            // Typing a `:shortcode:`'s closing colon replaces it with its emoji right away,
            // but undoing that brings back the shortcode without replacing it again.
            Some((TriggerKind::Emoji, start_byte, query)) if query.ends_with(':') => {
                let shortcode = query.trim_end_matches(':').to_lowercase();
                if was_colon_typed && let Some(emoji) = get_emoji_catalog().get_by_shortcode(&shortcode).filter(|emoji| can_draw(emoji)) {
                    self.active_trigger = Some(ActiveTrigger { kind: TriggerKind::Emoji, start_byte });
                    // A name like "thumbsup_tone3" already has its own skin tone.
                    let emoji = if without_skin_tone(emoji) == emoji { with_skin_tone(emoji, get_skin_tone(cx)) } else { emoji };
                    self.selection_made(cx, MentionItem::Emoji { emoji, shortcode: None });
                } else {
                    self.close_popup(cx);
                }
            }
            Some((kind, start_byte, query)) => {
                self.active_trigger = Some(ActiveTrigger { kind, start_byte });
                self.start_matching(cx, kind, &query);
            }
            None => self.close_popup(cx),
        }
    }

    fn start_matching(&mut self, cx: &mut Cx, kind: TriggerKind, query: &str) {
        let uid = self.widget_uid();
        let anchor = self.popup_anchor(cx);
        let trigger_start = self.active_trigger.map_or(0, |t| t.start_byte);
        let popup_ref = self.popup_ref(cx);
        popup_ref.show(cx, uid, &self.speech_text_input_ref(), anchor, trigger_start, kind.header(), kind.loading_message());

        match kind {
            TriggerKind::User => self.match_members(cx, &popup_ref, query),
            TriggerKind::Room => self.match_rooms(cx, &popup_ref, query),
            TriggerKind::Command => {
                let items = slash_commands::matching_commands(query)
                    .filter(|command| command.is_allowed(self.user_power_levels))
                    .map(MentionItem::Command)
                    .collect();
                popup_ref.set_results(cx, uid, Arc::new(items), false, kind.empty_message());
            }
            TriggerKind::Emoji => {
                let skin_tone = get_skin_tone(cx);
                let items: Vec<MentionItem> = get_emoji_catalog().search(query, &get_pick_counts(cx))
                    .into_iter()
                    .map(|entry| MentionItem::Emoji {
                        emoji: with_skin_tone(entry.emoji, skin_tone),
                        shortcode: get_shortcode(entry.emoji).map(|shortcode| format!(":{shortcode}:")),
                    })
                    .collect();
                // A colon is also part of emoticons like ":-D", so we don't show anything unless an emoji matched.
                if items.is_empty() {
                    self.close_popup(cx);
                } else {
                    popup_ref.set_results(cx, uid, Arc::new(items), false, kind.empty_message());
                }
            }
        }
    }

    fn match_members(&mut self, cx: &mut Cx, popup_ref: &MentionablePopupRef, query: &str) {
        let uid = self.widget_uid();
        self.request_id = self.request_id.wrapping_add(1);
        // Show the loading spinner while we wait for the member list / ranking.
        popup_ref.set_results(cx, uid, Arc::new(Vec::new()), true, TriggerKind::User.empty_message());

        let (Some(_), Some(members)) = (self.room_id.as_ref(), self.room_members.clone()) else {
            // Room members not yet available, just keep showing the loading spinner for now
            return;
        };
        let request_id = self.request_id;
        let query = query.to_string();
        let can_notify_room = self.user_power_levels.can_notify_room();
        let room_name = self.room_name.clone();

        std::thread::spawn(move || {
            let current_user = crate::sliding_sync::current_user_id();
            let items = rank_members(&query, &members, can_notify_room, current_user, room_name);
            Cx::post_action(MentionMatches::new(request_id, uid, items));
        });
    }

    /// Submits a request for the background matrix worker task to match & rank rooms/space.
    fn match_rooms(&mut self, cx: &mut Cx, popup_ref: &MentionablePopupRef, query: &str) {
        let uid = self.widget_uid();
        self.request_id = self.request_id.wrapping_add(1);
        // Show the loading spinner while the worker task does the rooms/spaces ranking.
        popup_ref.set_results(cx, uid, Arc::new(Vec::new()), true, TriggerKind::Room.empty_message());

        submit_async_request(MatrixRequest::GetMatchingRooms {
            query: query.to_string(),
            request_id: self.request_id,
            owner: uid,
        });
    }

    /// The user selected the given `item`, so insert that item's text/link at the trigger location.
    fn selection_made(&mut self, cx: &mut Cx, item: MentionItem) {
        let Some(trigger) = self.active_trigger else {
            self.close_popup(cx);
            return;
        };

        let text_to_insert = match &item {
            MentionItem::User { user_id, display_name, .. } => {
                self.possible_mentions.user_ids.insert(user_id.clone());
                format!("{} ", user_mention_link(user_id, display_name))
            }
            MentionItem::NotifyRoom { .. } => {
                self.possible_mentions.room = true;
                "@room ".to_string()
            }
            MentionItem::Room(candidate) => {
                // Prefer the room alias so we don't need the `via` servers list.
                let (label, uri) = match candidate.alias.as_ref() {
                    Some(alias) => (alias.to_string(), alias.matrix_to_uri()),
                    None => {
                        submit_async_request(MatrixRequest::GenerateMatrixLink {
                            room_id: candidate.room_name_id.room_id().clone(),
                            event_id: None,
                            use_matrix_scheme: false,
                            join_on_click: false,
                            copy_to_clipboard: false,
                        });
                        (candidate.room_name_id.to_string(), candidate.room_name_id.room_id().matrix_to_uri())
                    }
                };
                format!("[{label}]({uri}) ")
            }
            MentionItem::Command(cmd) => format!("/{} ", cmd.name),
            MentionItem::Emoji { emoji, .. } => {
                record_emoji_pick(cx, emoji.as_str());
                // An emoji only replaces the shortcode typed so far, which also keeps the undo history.
                // `replace_range` refuses text that a soft keyboard is still composing, and setting the cursor ends that.
                let text_input = self.text_input_ref();
                let cursor = text_input.cursor();
                text_input.set_cursor(cx, cursor, false);
                if let Err(e) = text_input.replace_range(cx, trigger.start_byte .. cursor.index, emoji.as_str(), UndoGroup::New) {
                    error!("Failed to replace the shortcode before the cursor with {}: {e:?}", emoji.as_str());
                }
                self.close_popup(cx);
                text_input.set_key_focus(cx);
                return;
            }
        };

        let text_input = self.text_input_ref();
        let text = text_input.text();
        let start = trigger.start_byte.min(text.len());
        if !text.is_char_boundary(start) {
            return;
        }
        // Replace the whole trigger and query substring, up until the next whitespace.
        let end = text[start..]
            .find(char::is_whitespace)
            .map_or(text.len(), |i| start + i);
        let new_text = utils::safe_replace_by_byte_indices(&text, start, end, &text_to_insert);

        text_input.set_text(cx, &new_text);
        text_input.set_cursor(
            cx,
            Cursor { index: start + text_to_insert.len(), prefer_next_row: false },
            false,
        );
        cx.hide_clipboard_actions();
        self.close_popup(cx);
        // give key focus back to the text input so the user can keep typing
        text_input.set_key_focus(cx);
        self.redraw(cx);
    }

    fn close_popup(&mut self, cx: &mut Cx) {
        let uid = self.widget_uid();
        self.active_trigger = None;
        // Invalidate any in-flight background match.
        self.request_id = self.request_id.wrapping_add(1);
        self.popup_ref(cx).hide(cx, uid);
        self.redraw(cx);
    }
}

impl MentionableTextInputRef {
    pub fn text_input_ref(&self) -> TextInputRef {
        self.borrow()
            .map(|inner| inner.text_input_ref())
            .unwrap_or_default()
    }

    /// Returns the inner text input's wrapper, which handles speech-to-text dictation.
    pub fn speech_text_input_ref(&self) -> SpeechTextInputRef {
        self.borrow()
            .map(|inner| inner.speech_text_input_ref())
            .unwrap_or_default()
    }

    /// Stops any speech-to-text dictation into this input; words already in the text stay there.
    pub fn cancel_dictation(&self, cx: &mut Cx) {
        self.speech_text_input_ref().cancel_dictation(cx);
    }

    /// Dismisses the mentionable popup and emoji picker tied to this mentionable input.
    ///
    /// This is useful for cases where the input was hidden, so the popup also needs to be hidden.
    pub fn hide_popup(&self, cx: &mut Cx) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.close_popup(cx);
        }
        let emoji_picker = get_emoji_picker_popup(cx);
        if emoji_picker.is_open_for(self.widget_uid()) {
            emoji_picker.close(cx);
        }
    }

    /// See [`SpeechTextInputRef::release_microphone()`].
    pub fn release_microphone(&self) {
        self.speech_text_input_ref().release_microphone();
    }

    /// Updates the user's power levels. Refreshes an open `@` or `/` popup so that the
    /// "Notify the entire room" entry and commands like /invite and /kick appear or disappear accordingly.
    pub fn set_user_power_levels(&self, cx: &mut Cx, user_power_levels: UserPowerLevels) {
        let Some(mut inner) = self.borrow_mut() else { return };
        if inner.user_power_levels != user_power_levels {
            inner.user_power_levels = user_power_levels;
            if inner.active_trigger.is_some_and(|t| matches!(t.kind, TriggerKind::User | TriggerKind::Command)) {
                inner.refresh_popup(cx);
            }
        }
    }

    /// Updates the room context the input matches against. The RoomScreen calls this on
    /// room change / member-list fetch, so we don't poll for these rare changes every event.
    pub fn set_room_context(
        &self,
        cx: &mut Cx,
        room_id: OwnedRoomId,
        room_members: Option<Arc<Vec<RoomMember>>>,
    ) {
        let Some(mut inner) = self.borrow_mut() else { return };
        let uid = inner.widget_uid();
        let room_changed = inner.room_id.as_ref() != Some(&room_id);
        if room_changed {
            inner.room_name = cx.has_global::<RoomsListRef>()
                .then(|| cx.get_global::<RoomsListRef>().get_room_name(&room_id))
                .flatten()
                .and_then(|n| n.name_for_avatar().map(str::to_owned))
                .unwrap_or_default();
        }
        inner.room_id = Some(room_id);
        let members_arrived = inner.room_members.is_none() && room_members.is_some();
        inner.room_members = room_members;

        // The input is reused across rooms, so reset the user's power levels (re-fetched
        // for the new room) and close a popup left open in the old one.
        if room_changed {
            inner.user_power_levels = UserPowerLevels::empty();
            if inner.popup_ref(cx).is_open_for(uid) {
                inner.close_popup(cx);
            }
        }
        // Repopulate a "loading members" popup once the members arrive.
        if members_arrived && inner.active_trigger.is_some_and(|t| t.kind == TriggerKind::User) {
            inner.refresh_popup(cx);
        }
    }

    /// Returns a saved instance of this widget's state.
    pub fn save_state(&self) -> MentionableTextInputState {
        self.borrow().map_or_else(
            MentionableTextInputState::default,
            |inner| MentionableTextInputState {
                text_input_state: inner.text_input_ref().save_state(),
                possible_mentions: inner.possible_mentions.clone(),
                mentioned_room_links: inner.mentioned_room_links.clone(),
            }
        )
    }

    pub fn restore_state(&self, cx: &mut Cx, state: MentionableTextInputState) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.close_popup(cx);
        inner.speech_text_input_ref().cancel_dictation(cx);
        inner.speech_text_input_ref().restore_text_input_state(cx, state.text_input_state);
        inner.possible_mentions = state.possible_mentions;
        inner.mentioned_room_links = state.mentioned_room_links;
    }

    /// Inserts a mention of the given user in place of the selected text, or at the cursor if there's none,
    /// then focuses this input so that the user can keep typing after it.
    pub fn insert_mention(&self, cx: &mut Cx, user_id: &UserId, name: &str) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.close_popup(cx);
        let text_input = inner.text_input_ref();
        // `replace_range` refuses to replace text that a soft keyboard is still composing, and setting the selection ends that.
        let selection = text_input.selection();
        text_input.set_selection(cx, selection);
        let (start, end) = (selection.start().index, selection.end().index);
        let text = text_input.text();
        // Keep the mention apart from the words around it.
        let space_before = if text[..start].chars().next_back().is_some_and(|c| !c.is_whitespace()) { " " } else { "" };
        let space_after = if text[end..].chars().next().is_some_and(char::is_whitespace) { "" } else { " " };
        let mention = format!("{space_before}{}{space_after}", user_mention_link(user_id, name));
        match text_input.replace_range(cx, start..end, &mention, UndoGroup::New) {
            Ok(()) => {
                inner.possible_mentions.user_ids.insert(user_id.to_owned());
            }
            Err(e) => error!("Failed to insert a mention of {user_id} into the message input: {e:?}"),
        }
        text_input.set_key_focus(cx);
    }

    /// Adds the given mentions to the ones that this input's text might have,
    /// e.g., when a message that failed to send is put back into this input.
    pub fn add_possible_mentions(&self, mentions: &Mentions) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.possible_mentions.user_ids.extend(mentions.user_ids.iter().cloned());
            inner.possible_mentions.room |= mentions.room;
        }
    }

    /// Clears the possible mentions, e.g., after we've sent the edit.
    pub fn clear_mentions(&self) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.possible_mentions = Mentions::new();
            inner.mentioned_room_links.clear();
        }
    }

    /// Parses the entered text to determine what should happen.
    ///
    /// Returns the outcome: send a message, run a command, or show an error.
    /// If it's a message, it will already contain the mentions present in `entered_text`.
    pub fn parse_input(&self, entered_text: &str) -> SlashCommandOutcome {
        let Some(inner) = self.borrow() else {
            return slash_commands::parse_input(entered_text, UserPowerLevels::empty());
        };
        let entered_text = inner.add_via_to_room_links(entered_text);
        match slash_commands::parse_input(&entered_text, inner.user_power_levels) {
            SlashCommandOutcome::Message(message) => SlashCommandOutcome::Message(
                message.with_mentions(inner.real_mentions_in_markdown(&entered_text))
            ),
            other => other,
        }
    }

    /// Returns the mentions whose links still exist in the given `text`.
    pub fn get_mentions_in(&self, text: &str) -> Mentions {
        self.borrow().map_or_else(Mentions::new, |inner| inner.real_mentions_in_markdown(text))
    }

    /// See [`MentionableTextInput::add_via_to_room_links()`].
    pub fn add_via_to_room_links(&self, text: &str) -> String {
        self.borrow().map_or_else(|| text.to_owned(), |inner| inner.add_via_to_room_links(text))
    }
}

impl MentionableTextInput {
    /// Returns the given `text` with `via` servers added to its links to mentioned rooms.
    fn add_via_to_room_links(&self, text: &str) -> String {
        let mut text = text.to_owned();
        for (room_id, link) in &self.mentioned_room_links {
            text = text.replace(
                &format!("]({})", room_id.matrix_to_uri()),
                &format!("]({link})"),
            );
        }
        text
    }

    /// The possible mentions whose link text is still present in `text`.
    fn real_mentions_in_markdown(&self, text: &str) -> Mentions {
        let mut user_ids = BTreeSet::new();
        for user_id in &self.possible_mentions.user_ids {
            if contains_user_mention(text, user_id) {
                user_ids.insert(user_id.clone());
            }
        }

        let mut mentions = Mentions::new();
        mentions.user_ids = user_ids;
        mentions.room = self.possible_mentions.room && contains_room_mention(text);
        mentions
    }
}


/// The saved state of a `MentionableTextInput`.
#[derive(Clone, Default)]
pub struct MentionableTextInputState {
    text_input_state: TextInputState,
    possible_mentions: Mentions,
    mentioned_room_links: HashMap<OwnedRoomId, String>,
}

/// Matched users or rooms/spaces, ranked on a background thread.
#[derive(Clone, Debug)]
pub struct MentionMatches {
    request_id: u64,
    owner: WidgetUid,
    items: Arc<Vec<MentionItem>>,
}
impl MentionMatches {
    pub fn new(request_id: u64, owner: WidgetUid, items: Vec<MentionItem>) -> Self {
        Self { request_id, owner, items: Arc::new(items) }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum TriggerKind {
    User,
    Room,
    Command,
    Emoji,
}

impl TriggerKind {
    fn from_char(c: char) -> Option<Self> {
        match c {
            '@' => Some(TriggerKind::User),
            '#' => Some(TriggerKind::Room),
            '/' => Some(TriggerKind::Command),
            ':' => Some(TriggerKind::Emoji),
            _ => None,
        }
    }

    fn header(self) -> &'static str {
        match self {
            TriggerKind::User => "Mention a user in this room",
            TriggerKind::Room => "Link to a room or space",
            TriggerKind::Command => "Special Commands",
            TriggerKind::Emoji => "Insert an emoji",
        }
    }

    fn empty_message(self) -> &'static str {
        match self {
            TriggerKind::User => "No matching users",
            TriggerKind::Room => "No matching rooms or spaces",
            TriggerKind::Command => "No matching commands",
            TriggerKind::Emoji => "No matching emoji",
        }
    }

    fn loading_message(self) -> &'static str {
        match self {
            TriggerKind::User => "Loading user members…",
            TriggerKind::Room => "Loading rooms…",
            TriggerKind::Command => "Loading commands…",
            TriggerKind::Emoji => "Loading emoji…",
        }
    }
}

#[derive(Clone, Copy)]
struct ActiveTrigger {
    kind: TriggerKind,
    /// The byte-wise index of the trigger character within the text.
    start_byte: usize,
}

/// Returns the Markdown link that mentions the given user, with `name` as its text.
fn user_mention_link(user_id: &UserId, name: &str) -> String {
    format!("[{name}]({})", user_id.matrix_to_uri())
}

/// Returns true if the given Markdown `text` contains a link to the given user.
pub(crate) fn contains_user_mention(text: &str, user_id: &UserId) -> bool {
    // Match on the link's URI, not its label, so editing the displayed name
    // (while keeping the link) still counts as a mention.
    text.contains(&format!("]({})", user_id.matrix_to_uri()))
        // Other apps can write that URI differently than we do, e.g., `matrix:u/alice:matrix.org`.
        || text.split("](").skip(1)
            .filter_map(|link| utils::parse_matrix_link(get_link_target(link)?))
            .any(|(id, _)| matches!(id, MatrixId::User(id) if id == user_id))
}

/// Returns the target of a Markdown link, given the text after its opening parenthesis.
///
/// The target can have pairs of parentheses in it, since some user IDs do.
fn get_link_target(text: &str) -> Option<&str> {
    let mut depth = 0;
    let end = text.find(|c| {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            _ => {}
        }
        depth < 0
    })?;
    Some(&text[..end])
}

/// Returns true if `text` contains a standalone `@room` word.
pub(crate) fn contains_room_mention(text: &str) -> bool {
    const ROOM_MENTION: &str = "@room";
    text.match_indices(ROOM_MENTION).any(|(i, _)| {
        let has_whitespace_before = text[..i].chars().next_back().is_none_or(|c| c.is_whitespace());
        let has_whitespace_after  = text[i + ROOM_MENTION.len()..].chars().next().is_none_or(|c| c.is_whitespace());
        has_whitespace_before && has_whitespace_after
    })
}

/// Ranks and builds all matching members.
///
/// Note: run this on a bg thread, as it can be computationally expensive.
fn rank_members(
    query: &str,
    members: &[RoomMember],
    can_notify_room: bool,
    current_user: Option<OwnedUserId>,
    room_name: String,
) -> Vec<MentionItem> {
    let query_lower = query.to_lowercase();
    let mut ranked: Vec<((MatchQuality, u8), String, usize)> = members
        .iter()
        .enumerate()
        .filter(|(_, m)| current_user.as_deref() != Some(m.user_id()))
        // Invited users can't see the room's messages yet, so exclude them from being mentioned.
        .filter(|(_, m)| matches!(m.membership(), MembershipState::Join))
        .filter_map(|(i, m)| {
            let display_lower = member_display_name(m).to_lowercase();
            let localpart_lower = m.user_id().localpart().to_lowercase();
            user_match_priority(&display_lower, &localpart_lower, &query_lower).map(|p| (p, display_lower, i))
        })
        .collect();
    ranked.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));

    let mut items = Vec::with_capacity(ranked.len() + 1);
    if can_notify_room && (query_lower.is_empty() || "room".starts_with(&query_lower)) {
        items.push(MentionItem::NotifyRoom { room_name });
    }
    for (_, _, i) in ranked {
        let member = &members[i];
        items.push(MentionItem::User {
            user_id: member.user_id().to_owned(),
            display_name: member_display_name(member).to_owned(),
            avatar_url: member.avatar_url().map(ToOwned::to_owned),
        });
    }
    items
}

fn user_match_priority(display_lower: &str, localpart_lower: &str, query_lc: &str) -> Option<(MatchQuality, u8)> {
    if query_lc.is_empty() {
        return Some((MatchQuality::Substring, u8::MAX));
    }
    [ (MatchQuality::of(display_lower, query_lc), 0u8), (MatchQuality::of(localpart_lower, query_lc), 1u8) ]
        .into_iter()
        .filter(|(q, _)| q.is_match())
        .min()
}

/// Finds the active trigger "token" that ends at the current cursor, if any.
///
/// Returns a tuple of: (the detected trigger, the trigger's byte location, the query string).
///
/// We only accept '@' and '#' if there's leading whitespace before it (or they're at the beginning),
/// and '/' only if it's the first non-whitespace character and `allow_slash_commands` is set.
fn detect_trigger(text: &str, cursor_byte: usize, allow_slash_commands: bool) -> Option<(TriggerKind, usize, String)> {
    if cursor_byte == 0 {
        return None;
    }
    // Start of the whitespace-delimited token the cursor sits in.
    let token_start = text[..cursor_byte]
        .char_indices()
        .rev()
        .find(|(_, c)| c.is_whitespace())
        .map_or(0, |(i, c)| i + c.len_utf8());
    if token_start >= cursor_byte {
        return None; // cursor sits right after whitespace: empty token
    }

    // The trigger is the token's first char, so a second trigger char (like "@@" or "#@")
    // should be treated as part of the query text, not another trigger.
    let trigger_char = text[token_start..cursor_byte].chars().next()?;
    let kind = TriggerKind::from_char(trigger_char)?;
    let is_first_word = text[..token_start].trim_start().is_empty();
    if kind == TriggerKind::Command && (!is_first_word || !allow_slash_commands) {
        return None;
    }

    let query = text[token_start + trigger_char.len_utf8()..cursor_byte].to_string();
    // A colon also starts emoticons like ":D" and ":/", so we wait for two characters of a shortcode
    // (or one that's already closed with a colon, like ":+1:").
    if kind == TriggerKind::Emoji {
        let shortcode = query.strip_suffix(':').unwrap_or(&query);
        let is_shortcode = !shortcode.is_empty()
            && shortcode.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '+' | '-'))
            // Emoticons like ":-D" have a nose, but the only shortcodes that start with one are "+1" and "-1".
            && (shortcode.starts_with(char::is_alphanumeric) || matches!(shortcode, "+1" | "-1"));
        if !is_shortcode || (shortcode.len() < 2 && !query.ends_with(':')) {
            return None;
        }
    }
    Some((kind, token_start, query))
}


#[cfg(test)]
mod tests_detect_trigger {
    use super::*;

    /// Detects the trigger with the cursor at the end of `text`, commands allowed.
    fn detect(text: &str) -> Option<TriggerKind> {
        detect_trigger(text, text.len(), true).map(|(kind, ..)| kind)
    }

    #[test]
    fn command_fires_on_the_first_word_even_after_whitespace() {
        assert_eq!(detect("/me"), Some(TriggerKind::Command));
        // The send path trims before parsing, so leading whitespace must still
        // open the popup, otherwise " /me hi" would send an emote unannounced.
        assert_eq!(detect("  /me"), Some(TriggerKind::Command));
        assert_eq!(detect("\n/me"), Some(TriggerKind::Command));
    }

    #[test]
    fn command_does_not_fire_mid_message() {
        assert_eq!(detect("hi /me"), None);
        assert_eq!(detect("line one\n/me"), None);
    }

    #[test]
    fn only_the_command_trigger_is_gated_by_allow_slash_commands() {
        assert_eq!(detect_trigger("/me", 3, false), None);
        assert_eq!(detect_trigger("@bo", 3, false).map(|(k, ..)| k), Some(TriggerKind::User));
        assert_eq!(detect_trigger("#ro", 3, false).map(|(k, ..)| k), Some(TriggerKind::Room));
    }

    #[test]
    fn user_and_room_triggers_need_a_word_boundary() {
        assert_eq!(detect("hi @bo"), Some(TriggerKind::User));
        assert_eq!(detect("e@mail"), None);
    }
}
