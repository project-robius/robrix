//! A modal dialog that shows a message's edit history: its original content and each edit of it,
//! oldest first, along with when each version was sent.
//!
//! It's shown when the user clicks a message's [`EditedIndicator`](super::edited_indicator::EditedIndicator).
//! The edits are fetched from the homeserver each time, since the timeline only knows about the latest one.

use std::sync::Arc;

use makepad_widgets::*;
use matrix_sdk::{
    Client, check_validity_of_replacement_events,
    deserialized_responses::{TimelineEvent, TimelineEventKind},
    room::{IncludeRelations, RelationsOptions},
    ruma::{
        EventId, MilliSecondsSinceUnixEpoch, OwnedEventId, OwnedRoomId, RoomId,
        api::Direction,
        events::{
            AnySyncMessageLikeEvent, AnySyncTimelineEvent, SyncMessageLikeEvent,
            poll::unstable_start::UnstablePollStartEventContent,
            relation::RelationType,
            room::message::{
                EmoteMessageEventContent, FormattedBody, MessageType, NoticeMessageEventContent,
                Relation, RoomMessageEventContentWithoutRelation, TextMessageEventContent,
            },
        },
        html::{HtmlSanitizerMode, RemoveReplyFallback},
        serde::Raw,
    },
};

use crate::{
    LivePtr,
    event_preview::text_preview_of_message,
    home::{
        edited_indicator::format_edit_time,
        poll_editor_modal::poll_fallback_text,
        room_screen::populate_text_message_content,
    },
    shared::{
        collapsible_html::handle_link_clicked,
        html_or_plaintext::{HtmlOrPlaintextRef, HtmlOrPlaintextWidgetRefExt, RobrixHtmlLinkAction},
        popup_list::{PopupKind, enqueue_popup_notification},
    },
    sliding_sync::{MatrixRequest, submit_async_request},
    utils::{self, unix_time_millis_to_datetime},
    widget_ref_from_live_ptr,
};

/// The most edits of a message that we show, since a bot can edit its message thousands of times.
const MAX_EDITS_SHOWN: u32 = 100;

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    // The versions of a message, each one shown in a card built from the `entry` template.
    mod.widgets.MessageVersionList = #(MessageVersionList::register_widget(vm)) {
        width: Fill, height: Fit
        flow: Down
        spacing: 10

        entry: RoundedView {
            width: Fill, height: Fit
            flow: Down
            spacing: 6
            padding: Inset{top: 10, right: 14, bottom: 12, left: 14}
            show_bg: true
            draw_bg +: {
                color: (COLOR_FLOATING_CARD_BG)
                border_radius: 5.0
            }

            header := View {
                width: Fill, height: Fit
                flow: Right
                align: Align{y: 0.5}
                spacing: 8

                // Copies this version of the message.
                copy_button := SmallCopyButton {
                    draw_bg +: {
                        color: (COLOR_FLOATING_CARD_BUTTON_BG)
                        color_hover: (COLOR_FLOATING_CARD_BUTTON_BG_HOVER)
                        color_down: (COLOR_FLOATING_CARD_BUTTON_BG_DOWN)
                    }
                }

                labels := View {
                    width: Fill, height: Fit
                    flow: Flow.Right{wrap: true, row_align: RowAlign.Baseline}
                    spacing: 8

                    version_label := Label {
                        width: Fit, height: Fit
                        padding: 0
                        draw_text +: {
                            text_style: theme.font_bold {font_size: 10.5}
                            color: (COLOR_TEXT_TITLE)
                        }
                    }
                    time_label := Label {
                        width: Fit, height: Fit
                        padding: 0
                        draw_text +: {
                            text_style: REGULAR_TEXT {font_size: 10}
                            color: (COLOR_TEXT_MUTED)
                        }
                    }
                }
            }

            LineH { height: 1 }

            content := HtmlOrPlaintext {}
        }
    }

    mod.widgets.EditHistoryModal = set_type_default() do #(EditHistoryModal::register_widget(vm)) {
        ..mod.widgets.LargeModal

        padding: Inset{top: 20}
        cursor: MouseCursor.Default
        // The body below the title does the scrolling here, not the whole modal.
        scroll_bars: ScrollBars { show_scroll_x: false, show_scroll_y: false }

        // The title and close button stay in view while the body scrolls.
        title_view := View {
            width: Fill, height: Fit,
            flow: Right,
            align: Align{y: 0.5}
            padding: Inset{left: 25, right: 25}

            title := Label {
                width: Fill, height: Fit,
                draw_text +: {
                    text_style: TITLE_TEXT {font_size: 16},
                    color: (COLOR_TEXT_TITLE)
                }
                text: "Edit History"
            }

            close_button := RobrixIconButton {
                width: Fit, height: Fit,
                padding: 12,
                spacing: 0
                align: Align{x: 0.5, y: 0.5}
                icon_walk: Walk{width: 18, height: 18, margin: 0}
                draw_icon.svg: (ICON_CLOSE)
                draw_icon.color: (COLOR_TEXT_MUTED)
                draw_bg +: {
                    border_size: 0
                    color: (COLOR_TRANSPARENT)
                    color_hover: (COLOR_FLAT_ICON_BUTTON_BG_HOVER)
                    color_down: (COLOR_FLAT_ICON_BUTTON_BG_DOWN)
                }
            }
        }

        // Everything below the title scrolls as one, up to the height left in the modal.
        body_view := View {
            width: Fill
            height: Fit { max: FitBound.Rel{base: Base.Unused, factor: 1.0} }
            flow: Down
            spacing: 12
            margin: Inset{top: 8}
            padding: Inset{right: 25, bottom: 25, left: 25}

            scroll_bars: ScrollBars {
                show_scroll_x: false, show_scroll_y: true,
                scroll_bar_y: ScrollBar {drag_scrolling: true}
            }

            loading_view := View {
                width: Fill, height: Fit
                flow: Right, spacing: 8
                align: Align{y: 0.5}
                padding: Inset{top: 8, bottom: 8}

                LoadingSpinner {
                    width: 18, height: 18
                    draw_bg +: { color: (COLOR_ACTIVE_PRIMARY), stroke_width: 2.5 }
                }
                Label {
                    width: Fit, height: Fit
                    padding: 0
                    draw_text +: { color: (COLOR_TEXT_MUTED), text_style: REGULAR_TEXT {font_size: 11} }
                    text: "Loading edit history…"
                }
            }

            // Why the edit history couldn't be loaded, or why some of it might be missing.
            notice_label := ModalWarning { margin: 0 }

            versions := mod.widgets.MessageVersionList {}
        }
    }
}


/// Which message's edit history to show in the [`EditHistoryModal`], and how to show it.
#[derive(Clone, Debug)]
pub struct EditHistoryRequest {
    pub room_id: OwnedRoomId,
    pub event_id: OwnedEventId,
    /// The display name of the message's sender, which an emote begins with.
    pub sender_name: String,
    /// Whether to show images within the message, following the room's media rules.
    pub should_show_media: bool,
    /// Whether the user has edited the message but that edit hasn't been sent yet, so its history can't include it.
    pub has_unsent_edit: bool,
}

/// The edit history of a message, as fetched by [`fetch_edit_history()`].
#[derive(Clone, Debug)]
pub struct EditHistory {
    /// Each version of the message, oldest first, starting with the original message.
    pub versions: Vec<MessageVersion>,
    /// Whether the message has older edits that aren't in `versions`.
    pub has_older_edits: bool,
    /// How many of the message's edits couldn't be decrypted, which aren't in `versions`.
    pub num_undecryptable_edits: usize,
    /// Why the message's edits couldn't be fetched from the homeserver,
    /// in which case `versions` only has the edits that we had already received.
    pub fetch_error: Option<&'static str>,
}

impl EditHistory {
    /// Returns why some of this history might be missing, if any of it might be.
    fn notice(&self, has_unsent_edit: bool) -> Option<String> {
        let mut notices = Vec::new();
        if has_unsent_edit {
            notices.push("Your latest edit isn't shown here, since it hasn't been sent yet.".into());
        }
        if let Some(error) = self.fetch_error {
            notices.push(format!(
                "Couldn't get this message's edits from the server: {error} Only the edits that were already loaded are shown."
            ));
        }
        match self.num_undecryptable_edits {
            0 => {}
            1 => notices.push("1 edit couldn't be decrypted.".into()),
            n => notices.push(format!("{n} edits couldn't be decrypted.")),
        }
        if self.has_older_edits {
            notices.push(format!("Only the latest {MAX_EDITS_SHOWN} edits are shown."));
        }
        if notices.is_empty() && self.versions.len() < 2 {
            notices.push("No edits of this message were found.".into());
        }
        (!notices.is_empty()).then(|| notices.join("\n"))
    }
}

/// One version of a message: the original message or one of its edits.
#[derive(Clone, Debug)]
pub struct MessageVersion {
    /// When this version was sent.
    pub timestamp: Option<MilliSecondsSinceUnixEpoch>,
    pub content: MessageVersionContent,
}

/// The content of one version of a message.
#[derive(Clone, Debug)]
pub enum MessageVersionContent {
    Message(RoomMessageEventContentWithoutRelation),
    Poll {
        question: String,
        answers: Vec<String>,
    },
}

impl MessageVersionContent {
    /// Returns the plaintext of this version, like the timeline's "Copy Text" action copies it.
    fn plaintext(&self) -> String {
        match self {
            MessageVersionContent::Message(message) => message.msgtype.body().to_owned(),
            MessageVersionContent::Poll { question, answers } => {
                poll_fallback_text(question, answers.iter().map(String::as_str))
            }
        }
    }
}

/// Actions that open, close, or fill in the [`EditHistoryModal`].
#[derive(Debug)]
pub enum EditHistoryModalAction {
    /// Open the modal to show the given message's edit history.
    Open(EditHistoryRequest),
    /// Close the modal.
    Close,
    /// The result of [`fetch_edit_history()`]:
    /// the edit history, or why it couldn't be fetched (to be shown after "Couldn't ...: ").
    Fetched {
        fetch_id: u64,
        result: Result<EditHistory, &'static str>,
    },
}


/// The versions of a message, each one drawn from our `entry` template.
#[derive(Script, Widget)]
pub struct MessageVersionList {
    #[uid] uid: WidgetUid,
    #[source] source: ScriptObjectRef,
    #[redraw] #[rust] area: Area,
    #[walk] walk: Walk,
    #[layout] layout: Layout,
    /// The template for each version's entry.
    #[live] entry: Option<LivePtr>,
    #[rust] entries: Vec<ViewRef>,
}

impl ScriptHook for MessageVersionList {
    fn on_after_reload(&mut self, _vm: &mut ScriptVm) {
        // The entries were built from the old template, so we let the `EditHistoryModal` rebuild them.
        self.entries.clear();
    }
}

impl Widget for MessageVersionList {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        // The links and pills within each version can be clicked.
        for entry in &self.entries {
            entry.handle_event(cx, event, scope);
        }
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        if self.entries.is_empty() {
            self.area = Area::Empty;
            return DrawStep::done();
        }
        cx.begin_turtle(walk, self.layout);
        for entry in self.entries.iter_mut() {
            let _ = entry.draw(cx, scope);
        }
        cx.end_turtle_with_area(&mut self.area);
        DrawStep::done()
    }
}

impl MessageVersionListRef {
    /// Returns exactly `count` entries, building any that are missing from our template.
    fn entries(&self, cx: &mut Cx, count: usize) -> Vec<ViewRef> {
        let Some(mut inner) = self.borrow_mut() else { return Vec::new() };
        inner.entries.truncate(count);
        while inner.entries.len() < count {
            let entry = widget_ref_from_live_ptr(cx, inner.entry).as_view();
            inner.entries.push(entry);
        }
        inner.entries.clone()
    }

    /// Returns the index of the entry whose copy button was clicked, if any.
    fn copy_button_clicked(&self, cx: &mut Cx, actions: &Actions) -> Option<usize> {
        let inner = self.borrow()?;
        inner.entries.iter().position(|entry| entry.button(cx, ids!(copy_button)).clicked(actions))
    }
}


/// A modal that shows each version of a message, from the original one to the current one.
#[derive(Script, Widget)]
pub struct EditHistoryModal {
    #[deref] view: View,
    #[rust] request: Option<EditHistoryRequest>,
    #[rust] history: Option<EditHistory>,
    /// The ID of our latest fetch, so that we can ignore the results of any earlier ones.
    #[rust] fetch_id: u64,
    /// Whether to show our versions again at the next draw, e.g., after a reload dropped them.
    #[rust] needs_populate: bool,
}

impl ScriptHook for EditHistoryModal {
    fn on_after_reload(&mut self, _vm: &mut ScriptVm) {
        self.needs_populate = true;
    }
}

impl Widget for EditHistoryModal {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        // We open the links that were clicked within this modal, since nothing else will.
        let mut inner_actions = cx.capture_actions(|cx| self.view.handle_event(cx, event, scope));
        // A Matrix link opens in Robrix, behind this modal.
        if inner_actions.iter().any(|action| matches!(action.as_widget_action().cast(), RobrixHtmlLinkAction::ClickedMatrixLink { .. })) {
            cx.action(EditHistoryModalAction::Close);
        }
        inner_actions.retain(|action| !handle_link_clicked(action));
        cx.extend_actions(inner_actions);

        self.widget_match_event(cx, event, scope);
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        if self.needs_populate {
            self.needs_populate = false;
            self.populate_versions(cx);
        }
        self.view.draw_walk(cx, scope, walk)
    }
}

impl WidgetMatchEvent for EditHistoryModal {
    fn handle_actions(&mut self, cx: &mut Cx, actions: &Actions, _scope: &mut Scope) {
        if self.view.button(cx, ids!(close_button)).clicked(actions) {
            cx.action(EditHistoryModalAction::Close);
        }

        if let Some(index) = self.view.message_version_list(cx, ids!(versions)).copy_button_clicked(cx, actions)
            && let Some(version) = self.history.as_ref().and_then(|history| history.versions.get(index))
        {
            cx.copy_to_clipboard(&version.content.plaintext());
            enqueue_popup_notification("Copied this version of the message to clipboard.", PopupKind::Success, Some(3.0));
        }

        for action in actions {
            if let Some(EditHistoryModalAction::Fetched { fetch_id, result }) = action.downcast_ref()
                && *fetch_id == self.fetch_id
            {
                self.show_fetched(cx, result);
            }
        }
    }
}

impl EditHistoryModal {
    /// Shows the edit history of the given message, which we start fetching.
    fn show(&mut self, cx: &mut Cx, request: EditHistoryRequest) {
        self.fetch_id = self.fetch_id.wrapping_add(1);
        submit_async_request(MatrixRequest::GetEditHistory {
            room_id: request.room_id.clone(),
            event_id: request.event_id.clone(),
            fetch_id: self.fetch_id,
        });
        self.request = Some(request);
        self.history = None;
        self.populate_versions(cx);
        self.view.view(cx, ids!(loading_view)).set_visible(cx, true);
        self.view.label(cx, ids!(notice_label)).set_visible(cx, false);
        self.view.button(cx, ids!(close_button)).reset_hover(cx);
        self.view.view(cx, ids!(body_view)).set_scroll_pos(cx, Vec2d::default());
        self.view.redraw(cx);
    }

    /// Shows the given result of fetching the edit history.
    fn show_fetched(&mut self, cx: &mut Cx, result: &Result<EditHistory, &'static str>) {
        let notice = match result {
            Ok(history) => {
                self.history = Some(history.clone());
                history.notice(self.request.as_ref().is_some_and(|request| request.has_unsent_edit))
            }
            Err(error) => Some(format!("Couldn't load this message's edit history: {error}")),
        };
        self.populate_versions(cx);
        self.view.view(cx, ids!(loading_view)).set_visible(cx, false);
        let notice_label = self.view.label(cx, ids!(notice_label));
        notice_label.set_text(cx, notice.as_deref().unwrap_or_default());
        notice_label.set_visible(cx, notice.is_some());
        self.view.redraw(cx);
    }

    /// Shows each version of the message in its own entry, or none if we don't have them yet.
    fn populate_versions(&mut self, cx: &mut Cx) {
        let list = self.view.message_version_list(cx, ids!(versions));
        let (Some(request), Some(history)) = (self.request.as_ref(), self.history.as_ref()) else {
            list.entries(cx, 0);
            return;
        };
        let entries = list.entries(cx, history.versions.len());
        let last_index = history.versions.len().saturating_sub(1);
        for (index, (entry, version)) in entries.iter().zip(&history.versions).enumerate() {
            let version_label = if index == 0 {
                "Original"
            } else if index == last_index {
                "Current"
            } else {
                "Edited"
            };
            entry.label(cx, ids!(version_label)).set_text(cx, version_label);
            let time = version.timestamp
                .and_then(unix_time_millis_to_datetime)
                .map(|time| format_edit_time(&time))
                .unwrap_or_default();
            entry.label(cx, ids!(time_label)).set_text(cx, &time);
            populate_version_content(cx, &entry.html_or_plaintext(cx, ids!(content)), &version.content, request);
        }
    }
}

impl EditHistoryModalRef {
    /// See [`EditHistoryModal::show()`].
    pub fn show(&self, cx: &mut Cx, request: EditHistoryRequest) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.show(cx, request);
    }
}

/// Shows the given content of one version of a message in the given widget, like the timeline shows it.
fn populate_version_content(
    cx: &mut Cx,
    widget: &HtmlOrPlaintextRef,
    content: &MessageVersionContent,
    request: &EditHistoryRequest,
) {
    let should_show_media = request.should_show_media;
    match content {
        MessageVersionContent::Message(message) => {
            let room_mention_room_id = message.mentions.as_ref()
                .is_some_and(|mentions| mentions.room)
                .then_some(&request.room_id);
            match &message.msgtype {
                MessageType::Text(TextMessageEventContent { body, formatted, .. })
                | MessageType::Notice(NoticeMessageEventContent { body, formatted, .. }) => {
                    populate_text_message_content(
                        cx, widget, body, formatted.as_ref(), room_mention_room_id, None, None, None, None, should_show_media,
                    );
                }
                // An emote begins with its sender's name.
                MessageType::Emote(EmoteMessageEventContent { body, formatted, .. }) => {
                    let body = format!("* {} {body}", request.sender_name);
                    let formatted = formatted.as_ref().map(|formatted| FormattedBody {
                        format: formatted.format.clone(),
                        body: format!("* {} {}", htmlize::escape_text(&request.sender_name), formatted.body),
                    });
                    populate_text_message_content(
                        cx, widget, &body, formatted.as_ref(), room_mention_room_id, None, None, None, None, should_show_media,
                    );
                }
                // We don't show any media here, only its caption or file name.
                other => {
                    let html = text_preview_of_message(other, &request.sender_name)
                        .format_under_username(&request.sender_name, true);
                    widget.show_message_html(cx, &html, should_show_media);
                }
            }
        }
        MessageVersionContent::Poll { question, answers } => {
            let mut html = format!("<b>{}</b><ol>", htmlize::escape_text(question));
            for answer in answers {
                html.push_str(&format!("<li>{}</li>", htmlize::escape_text(answer)));
            }
            html.push_str("</ol>");
            widget.show_html(cx, html);
        }
    }
}


/// Fetches the edit history of the given message, which gets posted as an [`EditHistoryModalAction::Fetched`].
pub async fn fetch_edit_history(client: Client, room_id: OwnedRoomId, event_id: OwnedEventId, fetch_id: u64) {
    let result = get_edit_history(&client, &room_id, &event_id).await;
    if let Err(error) = &result {
        error!("Failed to get the edit history of {event_id} in {room_id}: {error}");
    }
    Cx::post_action(EditHistoryModalAction::Fetched { fetch_id, result });
}

/// Returns the edit history of the given message, or why it couldn't be gotten.
async fn get_edit_history(client: &Client, room_id: &RoomId, event_id: &EventId) -> Result<EditHistory, &'static str> {
    let room = client.get_room(room_id).ok_or("this room wasn't found.")?;
    // The timeline shows this message, so it's almost always in the event cache already.
    let original = room.load_or_fetch_event(event_id, None).await
        .map_err(|e| utils::stringify_matrix_error(&e))?;
    let original_content = version_content(original.raw(), false)
        .ok_or("this kind of message isn't supported.")?;

    let (edits, mut has_older_edits, fetch_error) = match fetch_latest_edits(&room, event_id).await {
        Ok((edits, has_older_edits)) => (edits, has_older_edits, None),
        Err(e) => {
            warning!("Failed to fetch the edits of {event_id} in {room_id}, so only the ones we have are shown: {e:?}");
            (cached_edits(client, room_id, event_id).await, false, Some(utils::stringify_matrix_error(&e)))
        }
    };

    let original_sender = original.sender();
    let original_encryption_info = original.encryption_info().map(Arc::as_ref);
    let mut num_undecryptable_edits = 0;
    let mut edit_versions = Vec::with_capacity(edits.len());
    for edit in edits {
        if matches!(edit.kind, TimelineEventKind::UnableToDecrypt { .. }) {
            // We can't tell much about an edit that we can't decrypt, but only the sender can edit their message.
            if original_sender.is_some() && edit.sender() == original_sender {
                num_undecryptable_edits += 1;
            }
            continue;
        }
        if let Err(e) = check_validity_of_replacement_events(
            original.raw(),
            original_encryption_info,
            edit.raw(),
            edit.encryption_info().map(Arc::as_ref),
        ) {
            warning!("Ignoring invalid edit {:?} of {event_id} in {room_id}: {e}", edit.event_id());
            continue;
        }
        // A deleted edit has no content left to show.
        let Some(content) = version_content(edit.raw(), true) else { continue };
        let version = MessageVersion { timestamp: timestamp_of(&edit), content };
        edit_versions.push((edit.event_id().map(ToOwned::to_owned), version));
    }
    // An edit's order is its timestamp, and then its event ID for edits sent at the same time.
    edit_versions.sort_by(|(a_id, a), (b_id, b)| (a.timestamp, a_id).cmp(&(b.timestamp, b_id)));
    if let Some(num_older) = edit_versions.len().checked_sub(MAX_EDITS_SHOWN as usize).filter(|n| *n > 0) {
        edit_versions.drain(..num_older);
        has_older_edits = true;
    }

    let original_version = MessageVersion { timestamp: timestamp_of(&original), content: original_content };
    Ok(EditHistory {
        versions: std::iter::once(original_version)
            .chain(edit_versions.into_iter().map(|(_, version)| version))
            .collect(),
        has_older_edits,
        num_undecryptable_edits,
        fetch_error,
    })
}

/// Fetches the latest edits of the given event from the homeserver, up to [`MAX_EDITS_SHOWN`] of them.
///
/// Also returns whether the event has older edits than those.
async fn fetch_latest_edits(room: &matrix_sdk::Room, event_id: &EventId) -> matrix_sdk::Result<(Vec<TimelineEvent>, bool)> {
    let mut options = RelationsOptions {
        include_relations: IncludeRelations::RelationsOfType(RelationType::Replacement),
        // The latest edits come first.
        dir: Direction::Backward,
        limit: Some(MAX_EDITS_SHOWN.into()),
        ..Default::default()
    };
    let mut edits = Vec::new();
    loop {
        let relations = room.relations(event_id.to_owned(), options.clone()).await?;
        edits.extend(relations.chunk);
        // A server that gives us the same token again would never let us finish.
        let Some(next_token) = relations.next_batch_token.filter(|token| options.from.as_ref() != Some(token)) else {
            return Ok((edits, false));
        };
        if edits.len() >= MAX_EDITS_SHOWN as usize {
            return Ok((edits, true));
        }
        options.from = Some(next_token);
    }
}

/// Returns the edits of the given event that we've already received, from the event cache.
async fn cached_edits(client: &Client, room_id: &RoomId, event_id: &EventId) -> Vec<TimelineEvent> {
    let Some(event_cache) = client.event_cache() else { return Vec::new() };
    let Ok((room_event_cache, _drop_handles)) = event_cache.room(room_id).await else { return Vec::new() };
    room_event_cache.find_event_relations(event_id, Some(vec![RelationType::Replacement])).await
        .unwrap_or_default()
}

/// Returns the content of the given version of a message, i.e., the original message itself or one of its edits.
///
/// The content is cleaned up like the timeline does it, e.g., removing the quoted message from a reply.
/// Returns `None` if the version isn't a message or poll, e.g., if it was deleted.
fn version_content(raw: &Raw<AnySyncTimelineEvent>, is_edit: bool) -> Option<MessageVersionContent> {
    let AnySyncTimelineEvent::MessageLike(event) = raw.deserialize().ok()? else { return None };
    match event {
        AnySyncMessageLikeEvent::RoomMessage(SyncMessageLikeEvent::Original(message)) => {
            let mut content = message.content;
            if is_edit {
                let Some(Relation::Replacement(replacement)) = content.relates_to else { return None };
                let mut new_content = replacement.new_content;
                new_content.msgtype.sanitize(HtmlSanitizerMode::Compat, RemoveReplyFallback::No);
                Some(MessageVersionContent::Message(new_content))
            } else {
                // This only removes the quoted message if it's a reply.
                content.sanitize(HtmlSanitizerMode::Compat, RemoveReplyFallback::Yes);
                Some(MessageVersionContent::Message(content.into()))
            }
        }
        AnySyncMessageLikeEvent::UnstablePollStart(SyncMessageLikeEvent::Original(poll)) => {
            let poll_start = match poll.content {
                UnstablePollStartEventContent::New(content) if !is_edit => content.poll_start,
                UnstablePollStartEventContent::Replacement(content) if is_edit => content.relates_to.new_content.poll_start,
                _ => return None,
            };
            Some(MessageVersionContent::Poll {
                question: poll_start.question.text,
                answers: poll_start.answers.iter().map(|answer| answer.text.clone()).collect(),
            })
        }
        _ => None,
    }
}

/// Returns when the given event was sent, without the SDK's warning about parsing it from the raw event.
fn timestamp_of(event: &TimelineEvent) -> Option<MilliSecondsSinceUnixEpoch> {
    event.timestamp_raw()
        .or_else(|| event.raw().get_field("origin_server_ts").ok().flatten())
}
