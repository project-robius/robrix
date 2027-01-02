use std::{borrow::Cow, iter, mem, ops::{Deref, DerefMut, Range}, sync::{Arc, atomic::{AtomicU8, Ordering}}};
use serde::{Deserialize, Serialize};
use url::Url;

use unicode_segmentation::UnicodeSegmentation;
use chrono::{DateTime, Duration, Local, TimeZone};
use makepad_widgets::{error, live_id, live_id_num, log, Align, Base, Cx, DrawText, Event, FitBound, ImageRef, Inset, LiveId, Rect, Size, Vec2d, ViewRef, image_cache::{looks_like_svg, ImageError}, makepad_platform::event::finger::TouchState};
use matrix_sdk::{HttpError, RefreshTokenError, authentication::oauth::error::{OAuthAuthorizationCodeError, OAuthClientRegistrationError, OAuthDiscoveryError, OAuthError, OAuthTokenRevocationError, RequestTokenError}, media::{MediaFormat, MediaThumbnailSettings}, reqwest::StatusCode, ruma::{api::{client::media::get_content_thumbnail::v3::Method, error::{ErrorBody, ErrorKind}}, events::room::message::{FormattedBody, MessageFormat, MessageType}, html::{ElementData, Html, NodeRef, SanitizerConfig}, matrix_uri::MatrixId, MatrixToUri, MatrixUri, MilliSecondsSinceUnixEpoch, OwnedRoomAliasId, OwnedRoomId, OwnedServerName, RoomAliasId, RoomId}, RoomDisplayName};
use matrix_sdk_ui::{spaces::SpaceRoom, timeline::{EventTimelineItem, PaginationError, TimelineDetails}};

use crate::{
    settings::{settings_catalog::parse_settings_link, settings_screen::open_settings},
    shared::{confirmation_modal::ConfirmationModalContent, matrix_links::{ELEMENTS_WITHOUT_LINKS, add_matrix_links, find_ids, get_server_name_len, starts_user_id, starts_with_matrix_link}, popup_list::{enqueue_popup_notification, PopupKind}},
    sliding_sync::{submit_async_request, MatrixRequest, TimelineKind},
    space_service_sync::SpaceRoomExt,
};

/// The scheme for GEO links, used for location messages in Matrix.
pub const GEO_URI_SCHEME: &str = "geo:";

/// The schemes of the links that we open right away. Any other link might open a local file or start an app.
const USUAL_LINK_SCHEMES: [&str; 7] = ["https", "http", "ftp", "mailto", "magnet", "matrix", "geo"];

/// Opens the given URL or shows an error popup.
///
/// Anyone can send a link that starts an app, so we ask the user before opening any unusual link.
pub fn open_url(url: &str) {
    // Links to the settings screen, like `robrix://settings/appearance/theme`, open it right here.
    if let Some(target) = parse_settings_link(url) {
        open_settings(target);
        return;
    }
    let opens_right_away = match url.split_once(':') {
        Some((scheme, _)) => USUAL_LINK_SCHEMES.iter().any(|usual| scheme.eq_ignore_ascii_case(usual)),
        // Without a scheme, it might be the path of a local file.
        None => url.is_empty(),
    };
    if opens_right_away {
        open_url_without_asking(url);
    } else {
        Cx::post_action(ConfirmOpenUrlAction(url.to_owned()));
    }
}

/// An action to ask the user whether to open the given URL.
///
/// This is NOT a widget action.
#[derive(Debug)]
pub struct ConfirmOpenUrlAction(pub String);

impl ConfirmOpenUrlAction {
    /// Returns what the confirmation modal shows, which opens the URL if the user accepts.
    pub fn modal_content(&self) -> ConfirmationModalContent {
        let url = self.0.clone();
        ConfirmationModalContent {
            title_text: "Open this link?".into(),
            body_text: format!(
                "This link opens a file or another app on your device:\n\n{}\n\nOnly open it if you trust whoever it's from.",
                shorten_url(&url),
            ).into(),
            accept_button_text: Some("Open".into()),
            on_accept_clicked: Some(Box::new(move |_cx| open_url_without_asking(&url))),
            ..Default::default()
        }
    }
}

/// Returns the given URL without any line breaks, and without its middle if it's very long.
fn shorten_url(url: &str) -> String {
    /// These take up about ten lines on a phone.
    const MAX_CHARS: usize = 300;
    /// How many of them are from the end, which says what kind of file it is.
    const END_CHARS: usize = 100;
    let url = url.split_whitespace().collect::<Vec<_>>().join("%20");
    let num_chars = url.chars().count();
    if num_chars <= MAX_CHARS {
        return url;
    }
    let start: String = url.chars().take(MAX_CHARS - END_CHARS).collect();
    let end: String = url.chars().skip(num_chars - END_CHARS).collect();
    format!("{start}…{end}")
}

fn open_url_without_asking(url: &str) {
    log!("Opening URL \"{}\"", url);
    let on_late_failure = {
        let url = url.to_owned();
        move || {
            error!("Failed to open URL {:?}", url);
            enqueue_open_url_failed_notification(&url);
        }
    };
    if let Err(e) = open_uri(url, on_late_failure) {
        error!("Failed to open URL {:?}. Error: {:?}", url, e);
        enqueue_open_url_failed_notification(url);
    }
}

fn enqueue_open_url_failed_notification(url: &str) {
    enqueue_popup_notification(
        format!("Could not open URL: {}", shorten_url(url)),
        PopupKind::Error,
        Some(6.0),
    );
}

/// Opens the given URI, returning an error if the platform couldn't open it right away,
/// or calling `on_late_failure` (possibly on another thread) if it fails later on, e.g., on Linux.
pub fn open_uri(uri: &str, on_late_failure: impl Fn() + Send + Sync + 'static) -> robius_open::Result<()> {
    const RETURNED_OK: u8 = 1;
    const FAILED: u8 = 2;
    let outcome = Arc::new(AtomicU8::new(0));
    let on_late_failure = Arc::new(on_late_failure);
    let result = robius_open::Uri::new(uri).open_with_completion({
        let (outcome, on_late_failure) = (outcome.clone(), on_late_failure.clone());
        move |opened| {
            if !opened && outcome.fetch_or(FAILED, Ordering::AcqRel) & RETURNED_OK != 0 {
                on_late_failure();
            }
        }
    });
    if result.is_ok() && outcome.fetch_or(RETURNED_OK, Ordering::AcqRel) & FAILED != 0 {
        on_late_failure();
    }
    result
}

/// Parses a `https://matrix.to/#/...` or `matrix:` link into its Matrix ID and `via` servers.
pub fn parse_matrix_link(url: &str) -> Option<(MatrixId, Vec<OwnedServerName>)> {
    const MATRIX_TO_PREFIX: &str = "https://matrix.to/#/";
    // ruma panics on an empty segment in a matrix.to link's IDs, e.g., `!abc:x.org//`,
    // so we drop those first.
    let matrix_to_url = url.strip_prefix(MATRIX_TO_PREFIX)
        .map(|rest| rest.split_at(rest.find('?').unwrap_or(rest.len())))
        .filter(|(ids, _)| ids.split('/').any(str::is_empty))
        .map_or(Cow::Borrowed(url), |(ids, query)| {
            let ids = ids.split('/').filter(|segment| !segment.is_empty()).collect::<Vec<_>>().join("/");
            Cow::Owned(format!("{MATRIX_TO_PREFIX}{ids}{query}"))
        });
    MatrixToUri::parse(&matrix_to_url)
        .map(|uri| (uri.id().clone(), uri.via().to_owned()))
        .or_else(|_| MatrixUri::parse(url).map(|uri| (uri.id().clone(), uri.via().to_owned())))
        .ok()
}

/// Returns whether the given link is a mention, i.e., a link to a user or a room rather than to an event.
fn is_mention_link(url: &str) -> bool {
    parse_matrix_link(url).is_some_and(|(id, _)| matches!(id, MatrixId::User(_) | MatrixId::Room(_) | MatrixId::RoomAlias(_)))
}

/// The Markdown options that ruma makes a message's HTML body with.
const MARKDOWN_OPTIONS: pulldown_cmark::Options = pulldown_cmark::Options::ENABLE_TABLES
    .union(pulldown_cmark::Options::ENABLE_STRIKETHROUGH);

/// Returns the plain-text body of a message written in the given Markdown.
///
/// That's the Markdown with each mention's link replaced by the link's text,
/// since the spec asks for only a mention's name in a message's body.
pub fn plain_body_from_markdown(markdown: &str) -> String {
    use pulldown_cmark::{Event, Parser, Tag, TagEnd};

    let mut body = String::with_capacity(markdown.len());
    let mut copied_until = 0;
    // The mention link we're in, along with the part of it that its text spans so far.
    let mut mention: Option<(Range<usize>, Option<Range<usize>>)> = None;
    for (event, range) in Parser::new_ext(markdown, MARKDOWN_OPTIONS).into_offset_iter() {
        match mention.take() {
            Some((link, text)) => match event {
                Event::End(TagEnd::Link) => {
                    body.push_str(&markdown[copied_until..link.start]);
                    body.push_str(text.map_or("", |text| &markdown[text]));
                    copied_until = link.end;
                }
                _ => {
                    let text = text.map_or(range.clone(), |text| text.start.min(range.start)..text.end.max(range.end));
                    mention = Some((link, Some(text)));
                }
            },
            None => if let Event::Start(Tag::Link { dest_url, .. }) = &event && is_mention_link(dest_url) {
                mention = Some((range, None));
            },
        }
    }
    body.push_str(&markdown[copied_until..]);
    body
}

/// Returns the HTML body of a message written in the given Markdown, or `None` if it doesn't need one.
///
/// Unlike ruma, this keeps every bare link, room address, and ID as it was typed, even if a part of it looks like Markdown,
/// e.g., the `__main__` in `https://docs.python.org/3/library/__main__.html`.
pub fn formatted_body_from_markdown(markdown: &str) -> Option<FormattedBody> {
    use pulldown_cmark::{Event, Parser, Tag};

    let text: Vec<char> = markdown.chars().collect();
    let char_starts: Vec<usize> = markdown.char_indices().map(|(start, _)| start).collect();
    let get_char_index = |byte_index| char_starts.partition_point(|&start| start < byte_index);
    // The first and last character of each part that has a format.
    let formatted_parts: Vec<(usize, usize)> = Parser::new_ext(markdown, MARKDOWN_OPTIONS).into_offset_iter()
        .filter(|(event, _)| matches!(event, Event::Start(Tag::Emphasis | Tag::Strong | Tag::Strikethrough)))
        .map(|(_, range)| (get_char_index(range.start), get_char_index(range.end) - 1))
        .collect();
    let mut is_escaped = vec![false; text.len()];
    for (link, _) in find_urls(&text).into_iter().chain(find_ids(None, &text)) {
        let is_broken_up = formatted_parts.iter().any(|(first, last)| link.contains(first)
            // The last `_` in `_https://robrix.app/docs_` counts as part of the link, but still ends the format.
            || link.contains(last) && text[*last..link.end].iter().any(|c| c.is_alphanumeric())
        );
        if is_broken_up {
            is_escaped[link].fill(true);
        }
    }
    let mut escaped_markdown = String::with_capacity(markdown.len());
    for (c, is_escaped) in text.into_iter().zip(is_escaped) {
        if is_escaped && c.is_ascii_punctuation() {
            escaped_markdown.push('\\');
        }
        escaped_markdown.push(c);
    }
    FormattedBody::markdown(escaped_markdown)
}

/// Returns the given message, which ruma made from Markdown, with the plain-text body that the spec asks for
/// and an HTML body that keeps bare links whole.
///
/// See [`plain_body_from_markdown()`] and [`formatted_body_from_markdown()`].
pub fn with_fixed_bodies(mut msgtype: MessageType) -> MessageType {
    let (body, formatted) = match &mut msgtype {
        MessageType::Text(content) => (&mut content.body, &mut content.formatted),
        MessageType::Emote(content) => (&mut content.body, &mut content.formatted),
        MessageType::Notice(content) => (&mut content.body, &mut content.formatted),
        _ => return msgtype,
    };
    *formatted = formatted_body_from_markdown(body);
    *body = plain_body_from_markdown(body);
    msgtype
}

/// Returns the Markdown to edit or resend the given message with.
///
/// That's its plain-text body with a Markdown link put back around each mention that its HTML body has,
/// since a body has only a mention's name (see [`plain_body_from_markdown()`]).
pub fn markdown_from_message(msgtype: &MessageType) -> String {
    use pulldown_cmark::{Event, Parser, Tag, TagEnd};

    let (body, formatted) = match msgtype {
        MessageType::Text(content) => (&content.body, &content.formatted),
        MessageType::Emote(content) => (&content.body, &content.formatted),
        MessageType::Notice(content) => (&content.body, &content.formatted),
        MessageType::Image(content) => (&content.body, &content.formatted),
        MessageType::Audio(content) => (&content.body, &content.formatted),
        MessageType::File(content) => (&content.body, &content.formatted),
        MessageType::Video(content) => (&content.body, &content.formatted),
        other => return other.body().to_owned(),
    };
    let mut markdown = body.clone();
    let Some(formatted) = formatted.as_ref().filter(|formatted| formatted.format == MessageFormat::Html) else {
        return markdown;
    };
    let html = Html::parse(&formatted.body);
    html.sanitize();
    let mut pieces = Vec::new();
    for node in html.children() {
        collect_html_text(&node, &mut pieces);
    }

    // A mention's name is in the body's text, outside of links and code.
    let mut text_runs: Vec<Range<usize>> = Vec::new();
    let mut link_or_code_depth = 0;
    for (event, range) in Parser::new_ext(&markdown, MARKDOWN_OPTIONS).into_offset_iter() {
        match event {
            // Robrix used to send the Markdown as the body, so a body with a mention's link needs nothing put back.
            Event::Start(Tag::Link { dest_url, .. }) if is_mention_link(&dest_url) => return markdown,
            Event::Start(Tag::Link { .. } | Tag::CodeBlock(_)) => link_or_code_depth += 1,
            Event::End(TagEnd::Link | TagEnd::CodeBlock) => link_or_code_depth -= 1,
            Event::Text(_) if link_or_code_depth == 0 => match text_runs.last_mut() {
                Some(run) if run.end == range.start => run.end = range.end,
                _ => text_runs.push(range),
            },
            _ => {}
        }
    }
    // Each mention's link goes around the same match of its name in the body as in the HTML,
    // e.g., the second one in "Alice, meet Alice" if only that one is a mention.
    let mut links = Vec::new();
    for (i, piece) in pieces.iter().enumerate() {
        let HtmlText::Mention { text: name, href } = piece else { continue };
        if name.is_empty() {
            continue;
        }
        let matches_before: usize = pieces[..i].iter()
            .map(|piece| match piece {
                HtmlText::Plain(text) | HtmlText::Mention { text, .. } => text.matches(name.as_str()).count(),
            })
            .sum();
        let start = text_runs.iter()
            .flat_map(|run| markdown[run.clone()].match_indices(name.as_str()).map(|(i, _)| run.start + i))
            .nth(matches_before);
        if let Some(start) = start {
            links.push((start..start + name.len(), format!("[{name}]({href})")));
        }
    }
    links.sort_by_key(|(range, _)| range.start);
    let mut next_start = markdown.len();
    for (range, link) in links.into_iter().rev() {
        if range.end <= next_start {
            next_start = range.start;
            markdown.replace_range(range, &link);
        }
    }
    markdown
}

/// A piece of the text of a message's HTML body.
enum HtmlText {
    /// Text outside of code and links.
    Plain(String),
    /// The text and link of a mention.
    Mention { text: String, href: String },
}

/// Adds the text of the given HTML to `pieces`, without code or links that aren't mentions,
/// which the body doesn't have as text either.
fn collect_html_text(node: &NodeRef, pieces: &mut Vec<HtmlText>) {
    if let Some(text) = node.as_text() {
        pieces.push(HtmlText::Plain(text.borrow().to_string()));
        return;
    }
    if let Some(element) = node.as_element() {
        match &*element.name.local {
            "code" | "pre" => return,
            "a" => {
                if let Some(href) = get_attribute(element, "href") {
                    if is_mention_link(&href) {
                        let mut text = String::new();
                        collect_text(node, &mut text);
                        pieces.push(HtmlText::Mention { text, href });
                    }
                    return;
                }
            }
            _ => {}
        }
    }
    for child in node.children() {
        collect_html_text(&child, pieces);
    }
}

/// Adds all of the text in the given HTML to `text`.
fn collect_text(node: &NodeRef, text: &mut String) {
    if let Some(node_text) = node.as_text() {
        text.push_str(&node_text.borrow());
    }
    for child in node.children() {
        collect_text(&child, text);
    }
}

/// Returns the plain-text body of a message with the given HTML body.
///
/// That's the text that the HTML shows, with each mention as just its name like in [`plain_body_from_markdown()`],
/// or else the HTML itself if it shows no text, like a lone image, so that the body isn't empty.
pub fn plain_body_from_html(html: &str) -> String {
    let html = parse_html_body(html);
    let text = HtmlTextBuilder::default().build(&html);
    if text.trim().is_empty() { html.to_string() } else { text }
}

/// Returns the text that the given HTML body of a message shows, without its formatting or what its spoilers hide.
///
/// A link shows only its text, and with `marks_mentions`, a user mention shows `@` and a name.
pub fn get_html_text(html: &str, marks_mentions: bool) -> String {
    HtmlTextBuilder { hides_spoilers: true, marks_mentions, ..Default::default() }.build(&parse_html_body(html))
}

/// Returns the given HTML with only the text, links, and inline formatting in it, or an empty string if it shows no text.
///
/// Anything bigger becomes normal lines of text: a heading is just bold, each item of a list is on a line
/// that starts with its number or a bullet, and an image is only its alt text.
pub fn get_inline_html(html: &str) -> String {
    HtmlTextBuilder { keeps_formatting: true, ..Default::default() }.build(&parse_html_body(html))
}

/// Parses the given HTML body of a message without what isn't shown as text.
///
/// Like the timeline, that leaves out a reply fallback and deeply nested elements,
/// along with scripts and styles, since those hold code.
fn parse_html_body(html: &str) -> Html {
    let html = Html::parse(html);
    html.sanitize_with(&SanitizerConfig::compat().remove_reply_fallback().remove_elements(["script", "style"]));
    html
}

/// Builds the text of some HTML, on the lines that the HTML shows it on.
#[derive(Default)]
struct HtmlTextBuilder {
    text: String,
    /// Whether to build HTML instead of plain text, which keeps links, inline formatting, and blank lines.
    keeps_formatting: bool,
    /// Whether a spoiler only shows that it is one, not what it hides.
    hides_spoilers: bool,
    /// Whether a user mention gets an `@` before its name.
    marks_mentions: bool,
    /// What goes between the text so far and the next text.
    separator: Separator,
    /// The marker of the list item whose text comes next.
    list_marker: Option<String>,
    /// The start tags of the formatting that we're in and that has no text yet.
    start_tags: Vec<String>,
    /// Whether the next text is a user mention's, which gets an `@` before it unless it has one.
    is_mention_next: bool,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
enum Separator {
    #[default]
    None,
    Space,
    LineBreak,
    /// A blank line between two lines of text, which plain text leaves out.
    BlankLine,
}

impl HtmlTextBuilder {
    fn build(mut self, html: &Html) -> String {
        for node in html.children() {
            self.push_node(&node, false);
        }
        self.text
    }

    /// Adds the text that the given node shows, keeping its whitespace if it's `preformatted`.
    fn push_node(&mut self, node: &NodeRef, is_preformatted: bool) {
        if let Some(text) = node.as_text() {
            let text = text.borrow();
            if is_preformatted {
                for (i, line) in text.split('\n').enumerate() {
                    if i > 0 { self.break_line() }
                    self.push_str(line);
                }
            } else {
                // HTML shows each run of whitespace as one space.
                for (i, word) in text.split(|c: char| c.is_ascii_whitespace()).enumerate() {
                    if i > 0 { self.separate(Separator::Space) }
                    self.push_str(word);
                }
            }
            return;
        }
        let Some(element) = node.as_element() else { return };
        let name = &*element.name.local;
        match name {
            "br" => return self.break_line(),
            // A custom emoji is an image whose alt text is its shortcode.
            "img" => return self.push_str(&get_attribute(element, "alt").unwrap_or_default()),
            "span" if self.hides_spoilers && get_attribute(element, "data-mx-spoiler").is_some() => return self.push_str("[Spoiler]"),
            _ => {}
        }
        let is_block = is_heading(name) || matches!(name,
            "p" | "div" | "pre" | "blockquote" | "ul" | "ol" | "li"
            | "hr" | "table" | "caption" | "tr" | "details" | "summary"
        );
        let is_list = matches!(name, "ul" | "ol");
        let inline_tags = if self.keeps_formatting { get_inline_tags(element) } else { None };
        let is_mention = self.marks_mentions && name == "a" && get_attribute(element, "href")
            .and_then(|href| parse_matrix_link(&href))
            .is_some_and(|(id, _)| matches!(id, MatrixId::User(_)));
        if is_block { self.separate(if is_heading(name) { Separator::BlankLine } else { Separator::LineBreak }) }
        // A list goes right below the line before it, which usually says what it lists.
        if is_list { self.separator = self.separator.min(Separator::LineBreak) }
        if name == "li" { self.list_marker = Some(get_list_marker(node)) }
        if is_mention { self.is_mention_next = true }
        let end_tag = inline_tags.map(|(start_tag, end_tag)| {
            self.start_tags.push(start_tag);
            end_tag
        });
        for child in node.children() {
            self.push_node(&child, is_preformatted || name == "pre");
        }
        // If the start tag is still waiting for some text, there's nothing to format.
        if let Some(end_tag) = end_tag && self.start_tags.pop().is_none() {
            self.text.push_str(&end_tag);
        }
        if name == "li" { self.list_marker = None }
        if is_mention { self.is_mention_next = false }
        if is_block {
            let has_blank_line_after = matches!(name, "p" | "pre" | "blockquote" | "table") || is_list && !is_in_list_item(node);
            self.separate(if has_blank_line_after { Separator::BlankLine } else { Separator::LineBreak });
        } else if matches!(name, "td" | "th") {
            self.separate(Separator::Space);
        }
    }

    /// Puts at least the given separator before the next text.
    fn separate(&mut self, separator: Separator) {
        self.separator = self.separator.max(separator);
    }

    /// Ends the current line, or leaves a blank line if nothing is on it.
    fn break_line(&mut self) {
        let is_line_empty = self.separator >= Separator::LineBreak;
        self.separate(if is_line_empty { Separator::BlankLine } else { Separator::LineBreak });
    }

    fn push_str(&mut self, s: &str) {
        if s.is_empty() { return }
        self.text.push_str(match mem::take(&mut self.separator) {
            _ if self.text.is_empty() => "",
            Separator::None => "",
            Separator::Space => " ",
            Separator::LineBreak if self.keeps_formatting => "<br>",
            Separator::BlankLine if self.keeps_formatting => "<br><br>",
            Separator::LineBreak | Separator::BlankLine => "\n",
        });
        if let Some(marker) = self.list_marker.take() {
            self.text.push_str(&marker);
        }
        self.text.extend(self.start_tags.drain(..));
        if mem::take(&mut self.is_mention_next) && !s.starts_with('@') {
            self.text.push('@');
        }
        if self.keeps_formatting {
            self.text.push_str(&htmlize::escape_text(s));
        } else {
            self.text.push_str(s);
        }
    }
}

fn is_heading(element_name: &str) -> bool {
    matches!(element_name, "h1" | "h2" | "h3" | "h4" | "h5" | "h6")
}

fn is_in_list_item(node: &NodeRef) -> bool {
    node.parent().as_ref().and_then(NodeRef::as_element).is_some_and(|parent| &*parent.name.local == "li")
}

/// Returns the start and end tag that format the text in the given element, if it's a link, inline formatting, or a heading.
fn get_inline_tags(element: &ElementData) -> Option<(String, String)> {
    let name = &*element.name.local;
    if is_heading(name) {
        return Some(("<b>".to_owned(), "</b>".to_owned()));
    }
    if !INLINE_ELEMENTS.contains(&name) || name == "a" && get_attribute(element, "href").is_none() {
        return None;
    }
    let attributes: String = element.attrs.borrow().iter()
        .map(|attribute| format!(" {}=\"{}\"", attribute.name.local, htmlize::escape_attribute(&*attribute.value)))
        .collect();
    Some((format!("<{name}{attributes}>"), format!("</{name}>")))
}

/// Returns what goes before a list item's text: its number in an ordered list, or else a bullet.
fn get_list_marker(item: &NodeRef) -> String {
    let parent = item.parent();
    let Some(list) = parent.as_ref().and_then(NodeRef::as_element).filter(|list| &*list.name.local == "ol") else {
        return "• ".to_owned();
    };
    let start = get_attribute(list, "start").and_then(|start| start.trim().parse::<i64>().ok()).unwrap_or(1);
    let num_items_before = iter::successors(item.prev_sibling(), NodeRef::prev_sibling)
        .filter(|node| node.as_element().is_some_and(|element| &*element.name.local == "li"))
        .count();
    format!("{}. ", start.saturating_add(num_items_before as i64))
}

fn get_attribute(element: &ElementData, name: &str) -> Option<String> {
    element.attrs.borrow().iter()
        .find(|attribute| &*attribute.name.local == name)
        .map(|attribute| attribute.value.to_string())
}


/// Formats a byte count using decimal units with user-facing byte suffixes, e.g. KB/MB/GB.
pub fn format_decimal_file_size(bytes: u64) -> String {
    let mut size = bytesize::ByteSize::b(bytes).display().si().to_string();
    // SI suffixes are always ASCII
    size.make_ascii_uppercase();
    size
}

/// Formats the length of a video or audio file, e.g., `0:05`, `3:20`, or `1:02:45`.
pub fn format_media_length(length: std::time::Duration) -> String {
    // Something that plays for less than half a second still isn't empty.
    let seconds = (length.as_secs_f64().round() as u64).max(1);
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

pub fn deserialize_or_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned + Default,
{
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(serde_json::from_value(value).unwrap_or_default())
}


/// A wrapper type that implements the `Debug` trait for non-`Debug` types.
pub struct DebugWrapper<T>(T);
impl<T> std::fmt::Debug for DebugWrapper<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "({})", std::any::type_name::<T>())
    }
}
impl<T> Deref for DebugWrapper<T> {
    type Target = T;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}
impl<T> DerefMut for DebugWrapper<T> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}
impl<T> From<T> for DebugWrapper<T> {
    fn from(value: T) -> Self {
        DebugWrapper(value)
    }
}
impl<T: Default> Default for DebugWrapper<T> {
    fn default() -> Self {
        DebugWrapper(T::default())
    }
}
impl<T> DebugWrapper<T> {
    /// Consumes the wrapper and returns the inner value.
    pub fn into_inner(self) -> T {
        self.0
    }
}

/// Returns true if the given event is an interactive hit-related event
/// that should require a view/widget to be visible in order to handle/receive it.
pub fn is_interactive_hit_event(event: &Event) -> bool {
    matches!(
        event,
        Event::MouseDown(..)
        | Event::MouseUp(..)
        | Event::MouseMove(..)
        | Event::MouseLeave(..)
        | Event::TouchUpdate(..)
        | Event::Scroll(..)
        | Event::KeyDown(..)
        | Event::KeyUp(..)
        | Event::TextInput(..)
        | Event::TextCopy(..)
        | Event::TextCut(..)
    )
}

/// Keeps the key focus where it is if the given event is a press by the mouse or a finger that `is_ours`, based on its position.
///
/// Otherwise, that press would take it away from the message that the user is writing.
pub fn keep_key_focus_on_press(cx: &mut Cx, event: &Event, is_ours: impl FnOnce(&mut Cx, Vec2d) -> bool) {
    let (abs, digit_id) = match event {
        Event::MouseDown(e) => (e.abs, live_id!(mouse).into()),
        Event::TouchUpdate(e) => {
            let Some(touch) = e.touches.iter().find(|touch| touch.state == TouchState::Start) else { return };
            (touch.abs, live_id_num!(touch, touch.uid).into())
        }
        _ => return,
    };
    if is_ours(cx, abs) {
        cx.fingers.mark_press_as_keeping_key_focus(digit_id);
    }
}

/// Returns true if the given MIME type is an image format that makepad can display.
pub fn is_supported_image_mimetype(mimetype: &str) -> bool {
    matches!(
        mimetype,
        "image/png"
            | "image/apng"
            | "image/jpeg"
            | "image/jpg"
            | "image/gif"
            | "image/webp"
            | "image/bmp"
            | "image/x-bmp"
            | "image/x-ms-bmp"
            | "image/x-icon"
            | "image/vnd.microsoft.icon"
            | "image/qoi"
            | "image/x-qoi"
            | "image/svg+xml"
    )
}

/// File extensions offered by the avatar image picker.
pub const AVATAR_IMAGE_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "gif", "webp", "avif"];

/// Returns true if the given MIME type is a valid Matrix avatar.
///
/// The spec doesn't restrict avatar formats, but only certain ones will actually
/// show up as avatars in the actual room timelines.
/// SVG is excluded on purpose, since homeservers won't serve it to clients as an avatar.
pub fn is_supported_avatar_mimetype(mimetype: &str) -> bool {
    matches!(mimetype,
        "image/png"
            | "image/apng"
            | "image/jpeg"
            | "image/jpg"
            | "image/gif"
            | "image/webp"
            | "image/avif"
    )
}

/// The width of the narrowest phones.
pub const MIN_PHONE_WIDTH: f64 = 320.0;
/// What's left of that when they're held sideways, without the system's own bars.
const MIN_PHONE_HEIGHT: f64 = 280.0;

/// Returns whether our window is lower than any phone's screen, e.g., due to a large UI zoom on a phone held sideways.
pub fn is_window_low(cx: &Cx) -> bool {
    cx.display_context.is_screen_size_known() && cx.display_context.screen_size.y < MIN_PHONE_HEIGHT
}

/// Returns whether our window is smaller than any phone's screen, e.g., due to a large UI zoom.
pub fn is_window_tiny(cx: &Cx) -> bool {
    is_window_low(cx)
        || cx.display_context.is_screen_size_known() && cx.display_context.screen_size.x < MIN_PHONE_WIDTH
}

/// Limits the height of a modal's body to what's left in the modal, such that only the body scrolls, not the title above it.
///
/// In a low window, there's not enough room left for that, so the title scrolls along with the body.
pub fn limit_modal_body_height(cx: &Cx, body: &ViewRef) {
    let max_height = (!is_window_low(cx)).then_some(FitBound::Rel { base: Base::Unused, factor: 1.0 });
    if let Some(mut body) = body.borrow_mut()
        && let Size::Fit { max, .. } = &mut body.walk.height
    {
        *max = max_height;
    }
}

/// Returns the width of the given text laid out by the given `DrawText` on one unwrapped line.
pub fn unwrapped_text_width(cx: &mut Cx, draw_text: &DrawText, text: &str) -> f64 {
    draw_text.layout(cx, 0.0, 0.0, None, false, Align::default(), text).size_in_lpxs.width as f64
        * draw_text.font_scale as f64
}

/// Returns the height of one line of text laid out by the given `DrawText`.
pub fn text_line_height(cx: &mut Cx, draw_text: &DrawText) -> f64 {
    draw_text.layout(cx, 0.0, 0.0, None, false, Align::default(), "M").size_in_lpxs.height as f64
        * draw_text.font_scale as f64
}


/// Loads the encoded image `data` into the given `ImageRef`,
/// auto-detecting and handling any image format that makepad supports.
pub fn load_image_with_cache_key(
    img: &ImageRef,
    cx: &mut Cx,
    cache_key: &std::path::Path,
    data: std::sync::Arc<[u8]>,
) -> Result<(), ImageError> {
    if data.is_empty() {
        return Err(ImageError::EmptyData);
    }
    if looks_like_svg(&data) {
        return img.load_svg_from_shared_data(cx, data);
    }
    img.load_image_from_data_async(cx, cache_key, data)
}


/// Returns a human-readable label for a file, e.g. "PNG image".
pub fn file_type_label(mime_type: &str, is_text_preview: bool) -> &'static str {
    let has_family = mime_type.starts_with("video/")
        || mime_type.starts_with("audio/")
        || mime_type.starts_with("image/")
        || mime_type.starts_with("font/");
    if is_text_preview && has_family {
        "Text file"
    } else {
        display_file_type_label(mime_type)
    }
}

fn display_file_type_label(mime_type: &str) -> &'static str {
    let mime_type = mime_type
        .split(';')
        .next()
        .unwrap_or(mime_type)
        .trim()
        .to_ascii_lowercase();

    match mime_type.as_str() {
        "text/plain" => "Plain text file",
        "text/markdown" | "text/x-markdown" => "Markdown file",
        "text/csv" => "CSV spreadsheet",
        "text/html" => "HTML document",
        "text/css" => "CSS stylesheet",
        "text/javascript" | "application/javascript" | "application/x-javascript" => "JavaScript file",
        "text/xml" | "application/xml" => "XML document",
        "application/json" => "JSON file",
        "application/pdf" => "PDF document",
        "application/rtf" | "text/rtf" => "Rich text document",
        "application/msword" |
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document" => "Word document",
        "application/vnd.ms-excel" |
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet" => "Excel spreadsheet",
        "application/vnd.ms-powerpoint" |
        "application/vnd.openxmlformats-officedocument.presentationml.presentation" => "PowerPoint presentation",
        "application/zip" => "ZIP archive",
        "application/x-tar" => "TAR archive",
        "application/gzip" | "application/x-gzip" => "Gzip archive",
        "application/x-bzip2" => "Bzip2 archive",
        "application/x-7z-compressed" => "7-Zip archive",
        "application/vnd.rar" | "application/x-rar-compressed" => "RAR archive",
        "application/x-sh" => "Shell script",
        "application/x-sql" => "SQL file",
        "image/png" => "PNG image",
        "image/jpeg" | "image/jpg" => "JPEG image",
        "image/gif" => "GIF image",
        "image/webp" => "WebP image",
        "image/bmp" => "BMP image",
        "image/svg+xml" => "SVG image",
        "image/tiff" => "TIFF image",
        "audio/mpeg" => "MP3 audio",
        "audio/mp4" => "MPEG-4 audio",
        "audio/wav" | "audio/x-wav" => "WAV audio",
        "audio/ogg" => "Ogg audio",
        "audio/flac" => "FLAC audio",
        "video/mp4" => "MP4 video",
        "video/webm" => "WebM video",
        "video/quicktime" => "QuickTime video",
        "video/x-msvideo" => "AVI video",
        "font/ttf" | "font/otf" | "font/woff" | "font/woff2" => "Font file",
        _ if mime_type.starts_with("text/") => "Text file",
        _ if mime_type.starts_with("image/") => "Image file",
        _ if mime_type.starts_with("audio/") => "Audio file",
        _ if mime_type.starts_with("video/") => "Video file",
        _ if mime_type.starts_with("font/") => "Font file",
        _ => "File",
    }
}

/// Returns true if the file path's extension indicates a code file.
///
/// Plain text, logs, CSVs, markdown, etc all return false.
pub fn is_code_file(path: &std::path::Path) -> bool {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    matches!(
        ext.as_str(),
        "rs" | "py" | "pyi" | "js" | "mjs" | "cjs" | "jsx" | "ts" | "tsx" | "mts" | "cts"
            | "json" | "json5" | "jsonc" | "html" | "htm" | "xhtml" | "xml" | "svg"
            | "css" | "scss" | "sass" | "less" | "toml" | "yaml" | "yml" | "ini" | "cfg" | "conf"
            | "c" | "h" | "cpp" | "cc" | "cxx" | "hpp" | "hh" | "hxx" | "java" | "kt" | "kts"
            | "go" | "rb" | "php" | "pl" | "pm" | "lua" | "sh" | "bash" | "zsh" | "fish"
            | "sql" | "swift" | "scala" | "groovy" | "clj" | "cljs" | "hs" | "ml" | "mli"
            | "fs" | "fsx" | "r" | "jl" | "nim" | "zig" | "v" | "sol" | "dart" | "ex" | "exs"
            | "erl" | "hrl" | "proto" | "graphql" | "gql" | "vue" | "svelte" | "astro"
            | "gradle" | "cmake" | "mk" | "bat" | "cmd" | "ps1" | "psm1" | "tex" | "bib"
    )
}

/// Returns true if `mime_type` could be a text-like format worth attempting a text preview for.
pub fn mimetype_might_be_text(mime_type: &str, is_mime_guaranteed: bool) -> bool {
    if !is_mime_guaranteed {
        return true;
    }
    let mt = mime_type.split(';').next().unwrap_or(mime_type).trim().to_ascii_lowercase();
    if mt.starts_with("text/") {
        return true;
    }
    if mt.starts_with("image/")
        || mt.starts_with("audio/")
        || mt.starts_with("video/")
        || mt.starts_with("font/")
    {
        return false;
    }
    if mt.ends_with("+json") || mt.ends_with("+xml") {
        return true;
    }
    matches!(
        mt.as_str(),
        "application/json" | "application/ld+json" | "application/xml"
            | "application/javascript" | "application/x-javascript" | "application/ecmascript"
            | "application/x-sh" | "application/x-shellscript" | "application/x-python"
            | "application/x-perl" | "application/x-ruby" | "application/x-php"
            | "application/x-httpd-php" | "application/x-yaml" | "application/yaml"
            | "application/toml" | "application/x-toml" | "application/sql"
            | "application/x-sql" | "application/graphql" | "application/x-latex"
            | "application/x-tex" | "application/manifest+json"
            | "application/octet-stream" | ""
    )
}


/// Parses a CSS-style hex color string into a `Vec4` with RGBA components in `[0.0, 1.0]`.
///
/// Supports the following formats (with or without a leading `#`):
/// * 3 hex digits: `RGB` (each digit is doubled, alpha = 1.0)
/// * 4 hex digits: `RGBA` (each digit is doubled)
/// * 6 hex digits: `RRGGBB` (alpha = 1.0)
/// * 8 hex digits: `RRGGBBAA`
pub fn vec4_from_hex_str(s: &str) -> Option<makepad_widgets::Vec4> {
    let s = s.strip_prefix('#').unwrap_or(s);
    let (r, g, b, a) = match s.len() {
        3 => {
            let r = u8::from_str_radix(&s[0..1], 16).ok()?;
            let g = u8::from_str_radix(&s[1..2], 16).ok()?;
            let b = u8::from_str_radix(&s[2..3], 16).ok()?;
            (r * 17, g * 17, b * 17, 255)
        }
        4 => {
            let r = u8::from_str_radix(&s[0..1], 16).ok()?;
            let g = u8::from_str_radix(&s[1..2], 16).ok()?;
            let b = u8::from_str_radix(&s[2..3], 16).ok()?;
            let a = u8::from_str_radix(&s[3..4], 16).ok()?;
            (r * 17, g * 17, b * 17, a * 17)
        }
        6 => {
            let r = u8::from_str_radix(&s[0..2], 16).ok()?;
            let g = u8::from_str_radix(&s[2..4], 16).ok()?;
            let b = u8::from_str_radix(&s[4..6], 16).ok()?;
            (r, g, b, 255)
        }
        8 => {
            let r = u8::from_str_radix(&s[0..2], 16).ok()?;
            let g = u8::from_str_radix(&s[2..4], 16).ok()?;
            let b = u8::from_str_radix(&s[4..6], 16).ok()?;
            let a = u8::from_str_radix(&s[6..8], 16).ok()?;
            (r, g, b, a)
        }
        _ => return None,
    };
    Some(makepad_widgets::vec4(
        r as f32 / 255.0,
        g as f32 / 255.0,
        b as f32 / 255.0,
        a as f32 / 255.0,
    ))
}

/// A simplified version of `eyeball_im::VectorDiff` that uses `Vec` instead of `imbl::Vector`.
///
/// This is used to communicate room order changes from the room list service to the RoomsList widget.
#[derive(Debug)]
pub enum VecDiff<T> {
    /// Append the given elements at the end.
    Append { values: Vec<T> },
    /// Clear the list.
    Clear,
    /// Insert an element at the given index.
    Insert { index: usize, value: T },
    /// Set (replace) the element at the given index.
    Set { index: usize, value: T },
    /// Remove the element at the given index.
    Remove { index: usize },
    /// Push an element at the front.
    PushFront { value: T },
    /// Push an element at the back.
    PushBack { value: T },
    /// Pop an element from the front.
    PopFront,
    /// Pop an element from the back.
    PopBack,
    /// Truncate the list to the given length.
    Truncate { length: usize },
    /// Replace the whole list with the given elements.
    Reset { values: Vec<T> },
}


pub fn unix_time_millis_to_datetime(millis: MilliSecondsSinceUnixEpoch) -> Option<DateTime<Local>> {
    let millis: i64 = millis.get().into();
    Local.timestamp_millis_opt(millis).single()
}

/// Returns whether the HTML tag with the given name causes a line break, e.g., `<br>`, `<h1>` or `<li>`.
fn is_html_break_tag(tag_name: &[u8]) -> bool {
    const BREAK_TAGS: [&[u8]; 20] = [
        b"br", b"p", b"hr", b"div", b"h1", b"h2", b"h3", b"h4", b"h5", b"h6",
        b"pre", b"blockquote", b"ul", b"ol", b"li", b"table", b"tr", b"td", b"th", b"details",
    ];
    BREAK_TAGS.iter().any(|tag| tag_name.eq_ignore_ascii_case(tag))
}

/// Returns the name of an HTML tag from its `tag_content` between `<` and `>`, e.g., `p` for `</p>`.
fn get_html_tag_name(tag_content: &[u8]) -> Option<&[u8]> {
    let mut i = 0;
    while i < tag_content.len() && tag_content[i].is_ascii_whitespace() {
        i += 1;
    }
    if i < tag_content.len() && tag_content[i] == b'/' {
        i += 1;
        while i < tag_content.len() && tag_content[i].is_ascii_whitespace() {
            i += 1;
        }
    }

    let name_start = i;
    while i < tag_content.len() && tag_content[i].is_ascii_alphanumeric() {
        i += 1;
    }
    (name_start < i).then(|| &tag_content[name_start..i])
}

/// Replaces all line breaks, tabs, paragraphs and other separators with a single space `' '`.
///
/// If `is_html` is true, it also removes line-breaking tags, e.g., `<br>`, and block tags, e.g., `<h1>` or `<li>`.
pub fn replace_linebreaks_separators<'a>(s: &'a str, is_html: bool) -> Cow<'a, str> {
    #[inline]
    fn is_separator(byte: u8) -> bool {
        matches!(byte, b'\n' | b'\r' | b'\t' | 0x0B | 0x0C)
    }

    let mut has_allocated = false;
    let mut out = String::new();
    let mut segment_start = 0;
    let bytes = s.as_bytes();

    if !is_html {
        for (i, &byte) in bytes.iter().enumerate() {
            if is_separator(byte) {
                if !has_allocated {
                    has_allocated = true;
                    out = String::with_capacity(s.len());
                }
                out.push_str(&s[segment_start..i]);
                out.push(' ');
                segment_start = i + 1;
            }
        }
    } else {
        let mut i = 0;
        while i < bytes.len() {
            let byte = bytes[i];

            if is_separator(byte) {
                if !has_allocated {
                    has_allocated = true;
                    out = String::with_capacity(s.len());
                }
                out.push_str(&s[segment_start..i]);
                out.push(' ');
                i += 1;
                segment_start = i;
                continue;
            }

            if byte == b'<' {
                let mut tag_end = i + 1;
                while tag_end < bytes.len() && bytes[tag_end] != b'>' {
                    tag_end += 1;
                }

                if tag_end < bytes.len() && get_html_tag_name(&bytes[i + 1..tag_end]).is_some_and(is_html_break_tag) {
                    if !has_allocated {
                        has_allocated = true;
                        out = String::with_capacity(s.len());
                    }
                    out.push_str(&s[segment_start..i]);
                    out.push(' ');
                    i = tag_end + 1;
                    segment_start = i;
                    continue;
                }

                if tag_end < bytes.len() {
                    i = tag_end + 1;
                    continue;
                }
            }

            i += 1;
        }
    }

    if segment_start == 0 {
        return Cow::Borrowed(s);
    }

    out.push_str(&s[segment_start..]);
    Cow::Owned(out)
}

/// Removes each `<br>` from the given `html` that would leave a blank line,
/// so that a run of line breaks shows up as just one.
pub fn collapse_html_line_breaks(html: String) -> String {
    let bytes = html.as_bytes();
    let mut collapsed: Option<String> = None;
    let mut segment_start = 0;
    let mut is_at_line_start = true;
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'<' {
            is_at_line_start &= bytes[i].is_ascii_whitespace();
            i += 1;
            continue;
        }
        let Some(tag_end) = bytes[i..].iter().position(|&byte| byte == b'>').map(|len| i + len) else { break };
        match get_html_tag_name(&bytes[i + 1..tag_end]) {
            Some(name) if name.eq_ignore_ascii_case(b"br") => {
                if is_at_line_start {
                    collapsed.get_or_insert_with(|| String::with_capacity(html.len()))
                        .push_str(&html[segment_start..i]);
                    segment_start = tag_end + 1;
                }
                is_at_line_start = true;
            }
            Some(name) if is_html_break_tag(name) => is_at_line_start = true,
            // Images like custom emoji show up even without any text.
            Some(name) if name.eq_ignore_ascii_case(b"img") => is_at_line_start = false,
            _ => {}
        }
        i = tag_end + 1;
    }
    match collapsed {
        Some(mut collapsed) => {
            collapsed.push_str(&html[segment_start..]);
            collapsed
        }
        None => html,
    }
}

/// Looks for and removes the `<mx-reply>` element from the given HTML message body, if it exists.
///
/// Follows this behavior defined in the Matrix spec:
/// <https://spec.matrix.org/v1.13/client-server-api/#rich-replies>
pub fn remove_mx_reply(html_message_body: &str) -> &str {
    const MX_REPLY_START: &str = "<mx-reply>";
    const MX_REPLY_END:   &str = "</mx-reply>";
    if html_message_body.trim().starts_with(MX_REPLY_START) {
        if let Some(end) = html_message_body.find(MX_REPLY_END) {
            if let Some(after) = html_message_body.get(end + MX_REPLY_END.len() ..) {
                return after;
            }
        }
    }
    html_message_body
}

/// Returns a string error message, handling special cases related to joining/leaving rooms.
pub fn stringify_join_leave_error(
    error: &matrix_sdk::Error,
    room_name_id: &RoomNameId,
    was_join: bool,
    was_invite: bool,
) -> String {
    let msg_opt = match error {
        // The below is a stupid hack to workaround `WrongRoomState` being private.
        // We get the string representation of the error and then search for the "got" state.
        matrix_sdk::Error::WrongRoomState(wrs) => {
            if was_join && wrs.to_string().contains(", got: Joined") {
                Some(format!("Failed to join {room_name_id}: it has already been joined."))
            } else if !was_join && wrs.to_string().contains(", got: Left") {
                Some(format!("Failed to leave {room_name_id}: it has already been left."))
            } else {
                None
            }
        }
        // Special case for 404 errors, which indicate the room no longer exists.
        // This avoids the weird "no known servers" error, which is misleading and incorrect.
        // See: <https://github.com/element-hq/element-web/issues/25627>.
        matrix_sdk::Error::Http(error)
            if error.as_client_api_error().is_some_and(|e| e.status_code.as_u16() == 404) =>
        {
            Some(format!(
                "Failed to {} {room_name_id}: the room no longer exists on the server.{}",
                if was_join { "join" } else { "leave" },
                if was_join && was_invite { "\n\nYou may safely reject this invite." } else { "" },
            ))
        }
        _ => None,
    };
    msg_opt.unwrap_or_else(|| format!(
        "Failed to {} {}: {}",
        match (was_join, was_invite) {
            (true, true) => "accept invite to",
            (true, false) => "join",
            (false, true) => "reject invite to",
            (false, false) => "leave",
        },
        room_name_id,
        explain_matrix_error(error),
    ))
}

/// Returns the text of the popup that tells the user whether their knock on a room or space was sent.
pub fn stringify_knock_result(room_name_id: &RoomNameId, error: Option<&matrix_sdk::Error>) -> String {
    let room_or_space = if room_name_id.is_space() { "space" } else { "room" };
    match error {
        None => format!("Successfully knocked on {room_or_space} \"{room_name_id}\"."),
        Some(error) => format!("Failed to knock on {room_or_space} \"{room_name_id}\": {}", explain_matrix_error(error)),
    }
}

/// Returns the latter half of an error message explaining why we couldn't leave a space.
pub fn stringify_leave_space_error(error: &matrix_sdk_ui::spaces::Error) -> &'static str {
    match error {
        matrix_sdk_ui::spaces::Error::LeaveSpace(error) => stringify_matrix_error(error),
        _ => UNKNOWN_ERROR_TEXT,
    }
}

/// Describes a failed Matrix request as the latter half of an error message,
/// i.e., the part after "Couldn't do this action: {}".
///
/// This only covers account- and server-wide errors that mean the same thing everywhere.
pub fn stringify_matrix_error(error: &matrix_sdk::Error) -> &'static str {
    match error {
        matrix_sdk::Error::Http(error) => stringify_http_error(error),
        matrix_sdk::Error::OAuth(error) => stringify_oauth_error(error),
        matrix_sdk::Error::AuthenticationRequired => "you've been logged out.",
        matrix_sdk::Error::Timeout => SERVER_SLOW_TEXT,
        matrix_sdk::Error::StateStore(_)
        | matrix_sdk::Error::CryptoStoreError(_)
        | matrix_sdk::Error::EventCacheStore(_)
        | matrix_sdk::Error::MediaStore(_) => STORAGE_PROBLEM_TEXT,
        _ => UNKNOWN_ERROR_TEXT,
    }
}

/// Like [`stringify_matrix_error()`], but for an error that came straight from a request to the server.
pub fn stringify_http_error(mut error: &HttpError) -> &'static str {
    // An error that we encounter while offline will be wrapped, sometimes more than once.
    while let HttpError::Cached(cached) = error {
        error = cached;
    }
    let Some(api_error) = error.as_client_api_error() else {
        return match error {
            // We couldn't ask the server for a new token, which doesn't mean that it won't give us one.
            HttpError::RefreshToken(RefreshTokenError::OAuth(e)) if stringify_oauth_error(e) == NO_CONNECTION_TEXT => NO_CONNECTION_TEXT,
            HttpError::RefreshToken(_) => "your session has expired.",
            HttpError::Reqwest(e) if e.is_timeout() => SERVER_SLOW_TEXT,
            HttpError::Reqwest(_) => NO_CONNECTION_TEXT,
            _ => BAD_RESPONSE_TEXT,
        };
    };
    match api_error.error_kind() {
        Some(ErrorKind::LimitExceeded { .. }) => RATE_LIMITED_TEXT,
        Some(ErrorKind::UnknownToken { .. } | ErrorKind::MissingToken) => "your session has expired.",
        Some(ErrorKind::UserDeactivated) => "your account is deactivated.",
        Some(ErrorKind::UserLocked) => "your account is locked.",
        Some(ErrorKind::UserSuspended) => "your account is suspended.",
        Some(ErrorKind::ResourceLimitExceeded { .. }) => "your homeserver has reached a limit.",
        Some(ErrorKind::Unrecognized) => "your homeserver doesn't support this.",
        Some(ErrorKind::Forbidden) => NO_PERMISSION_TEXT,
        _ if api_error.status_code == StatusCode::TOO_MANY_REQUESTS => RATE_LIMITED_TEXT,
        _ if api_error.status_code.is_server_error() => SERVER_PROBLEM_TEXT,
        _ => SERVER_REJECTED_TEXT,
    }
}

/// Like [`stringify_matrix_error()`], but for an error that came from an OAuth homeserver's login service.
fn stringify_oauth_error(error: &OAuthError) -> &'static str {
    match error {
        OAuthError::Discovery(OAuthDiscoveryError::Http(error)) => stringify_http_error(error),
        OAuthError::Discovery(OAuthDiscoveryError::Oidc(RequestTokenError::Request(_)))
        | OAuthError::ClientRegistration(OAuthClientRegistrationError::OAuth(RequestTokenError::Request(_)))
        | OAuthError::AuthorizationCode(OAuthAuthorizationCodeError::RequestToken(RequestTokenError::Request(_)))
        | OAuthError::RefreshToken(RequestTokenError::Request(_))
        | OAuthError::Logout(OAuthTokenRevocationError::Revoke(RequestTokenError::Request(_))) => NO_CONNECTION_TEXT,
        OAuthError::AuthorizationCode(OAuthAuthorizationCodeError::Cancelled) => "it was cancelled.",
        OAuthError::Discovery(_) => BAD_RESPONSE_TEXT,
        OAuthError::ClientRegistration(_)
        | OAuthError::AuthorizationCode(_)
        | OAuthError::RefreshToken(_)
        | OAuthError::Logout(_) => SERVER_REJECTED_TEXT,
        _ => UNKNOWN_ERROR_TEXT,
    }
}

pub const RATE_LIMITED_TEXT: &str = "you have been rate-limited by the server.";
pub const SERVER_REJECTED_TEXT: &str = "the server rejected it.";
pub const NO_PERMISSION_TEXT: &str = "you don't have permission to do that.";
pub const SERVER_PROBLEM_TEXT: &str = "the server encountered a problem.";
pub const SERVER_SLOW_TEXT: &str = "the server took too long.";
pub const NO_CONNECTION_TEXT: &str = "no connection to the server.";
pub const BAD_RESPONSE_TEXT: &str = "the server sent a bad response.";
pub const STORAGE_PROBLEM_TEXT: &str = "this device's storage had a problem.";
/// Shown when we can't tell what went wrong, or when there's no error to describe.
pub const UNKNOWN_ERROR_TEXT: &str = "something went wrong.";


/// Like [`stringify_matrix_error()`], but if the server rejected the request and said why,
/// this returns the server's own words, e.g., "You don't have permission to invite users."
pub fn explain_matrix_error(error: &matrix_sdk::Error) -> Cow<'static, str> {
    match stringify_matrix_error(error) {
        text @ (SERVER_REJECTED_TEXT | NO_PERMISSION_TEXT) => get_rejection_reason(error).map_or(text.into(), Cow::Owned),
        text => text.into(),
    }
}

/// Returns why the server rejected a request, in its own words.
///
/// Returns `None` if it didn't say why, or if users can't make sense of it, e.g., because it has a room ID or URL in it.
fn get_rejection_reason(error: &matrix_sdk::Error) -> Option<String> {
    let ErrorBody::Standard(body) = &error.as_client_api_error()?.body else { return None };
    // Some servers put the error code in front of it, e.g., "M_FORBIDDEN: You can't do this".
    let reason = match body.message.split_once(": ") {
        Some((code, reason)) if code.starts_with("M_") => reason.trim(),
        _ => body.message.trim(),
    };
    let is_technical = |word: &str| {
        let word = word.trim_start_matches(['"', '\'', '`', '(', '[']);
        word.contains("://")
            || word.strip_prefix(['!', '$', '/']).is_some_and(|rest| !rest.is_empty())
            // A name from the server's code, like "user_level", but not "@some_user:matrix.org".
            || (word.contains('_') && !word.contains(['@', '#']))
    };
    if reason.is_empty() || reason.split_whitespace().any(is_technical) {
        return None;
    }
    let period = if reason.ends_with(['.', '!', '?']) { "" } else { "." };
    Some(format!("{reason}{period}"))
}

/// Returns the latter half of an error message explaining why the event cache failed.
pub fn stringify_event_cache_error(error: &matrix_sdk::event_cache::EventCacheError) -> &'static str {
    use matrix_sdk::{event_cache::EventCacheError, paginators::PaginatorError};
    match error {
        EventCacheError::PaginationError(error) => stringify_matrix_error(error),
        EventCacheError::InitialPaginationError(PaginatorError::SdkError(error)) => stringify_matrix_error(error),
        EventCacheError::Storage(_) | EventCacheError::LockingStorage(_) => STORAGE_PROBLEM_TEXT,
        _ => UNKNOWN_ERROR_TEXT,
    }
}

/// Returns the latter half of an error message explaining why we couldn't load a timeline's messages.
pub fn stringify_timeline_load_error(error: &matrix_sdk_ui::timeline::Error) -> &'static str {
    use matrix_sdk::paginators::PaginatorError;
    use matrix_sdk_ui::timeline::Error as TimelineError;
    match error {
        TimelineError::Sdk(error) => stringify_matrix_error(error),
        TimelineError::PaginationError(PaginationError::Pagination(PaginatorError::SdkError(error))) => stringify_matrix_error(error),
        TimelineError::EventCacheError(error) => stringify_event_cache_error(error),
        _ => UNKNOWN_ERROR_TEXT,
    }
}

/// Returns the latter half of an error message explaining why we couldn't read or write a file.
pub fn stringify_io_error(error: &std::io::Error) -> &'static str {
    use std::io::ErrorKind;
    match error.kind() {
        ErrorKind::NotFound => "it couldn't be found.",
        ErrorKind::PermissionDenied => "Robrix isn't allowed to access it.",
        ErrorKind::StorageFull | ErrorKind::QuotaExceeded => "there isn't enough free space.",
        ErrorKind::ReadOnlyFilesystem => "that location is read-only.",
        _ => UNKNOWN_ERROR_TEXT,
    }
}

/// Returns the latter half of an error message explaining why the user couldn't pick or save a file.
pub fn stringify_file_picker_error(error: &robius_file_picker::Error) -> &'static str {
    use robius_file_picker::Error;
    match error {
        Error::Io(error) => stringify_io_error(error),
        Error::InvalidFileName => "that file name isn't allowed.",
        Error::AlreadyOpen => "another file picker is already open.",
        Error::Unsupported => "this device doesn't support it.",
        _ => UNKNOWN_ERROR_TEXT,
    }
}



/// Formats a given Unix timestamp in milliseconds into a relative human-readable date.
///
/// # Cases:
/// - **Less than 60 seconds ago**: Returns `"Just now"`.
/// - **Less than 60 minutes ago**: Returns `"X min(s) ago"`, where X is the number of minutes.
/// - **Same day**: Returns `"HH:MM"` (current time format for today).
/// - **Yesterday**: Returns `"Yesterday` for messages from the previous day.
/// - **2 to 6 days ago**: Returns the name of the day (e.g., "Tuesday").
/// - **Older**: Returns `"YYYY-MM-DD"` as the absolute date.
///
/// # Returns:
/// - `Option<String>` representing the human-readable time or `None` if formatting fails.
pub fn relative_format(millis: MilliSecondsSinceUnixEpoch) -> Option<Cow<'static, str>> {
    let datetime = unix_time_millis_to_datetime(millis)?;
    Some(relative_format_at(datetime, Local::now()))
}

/// Formats the given `datetime` relative to the given `now`; see [`relative_format()`].
pub fn relative_format_at(datetime: DateTime<Local>, now: DateTime<Local>) -> Cow<'static, str> {
    let duration = now - datetime;
    if duration < Duration::seconds(60) {
        "Just now".into()
    } else if duration < Duration::minutes(60) {
        let mins = duration.num_minutes();
        if mins == 1 {
            "1 min ago".into()
        } else {
            format!("{mins} mins ago").into()
        }
    } else {
        // We count calendar days, since a day isn't always 24 hours long (e.g., upon a DST change).
        match (now.date_naive() - datetime.date_naive()).num_days() {
            0 => datetime.format("%H:%M").to_string().into(),
            1 => "Yesterday".into(),
            // A week ago is shown as a date, else it'd have the same day name as today.
            2..=6 => datetime.format("%A").to_string().into(),
            _ => datetime.format("%F").to_string().into(),
        }
    }
}

/// Formats the given Unix timestamp in milliseconds into a fully-relative "time ago" label,
///
/// # Cases:
/// - **Less than 1 hour ago**: Delegates to [`relative_format`] (`"Just now"` or `"X mins ago"`).
/// - **Less than 24 hours ago**: Returns `"X hours ago"`, where X is the number of hours.
/// - **Yesterday** (24 to 48 hours ago): Returns `"yesterday"`.
/// - **Older than that**: Returns `"X days ago"`, where X is the number of days.
///
/// # Returns:
/// - `Option<String>` representing the human-readable time or `None` if formatting fails.
pub fn time_ago(millis: MilliSecondsSinceUnixEpoch) -> Option<Cow<'static, str>> {
    let datetime = unix_time_millis_to_datetime(millis)?;
    let duration = Local::now() - datetime;
    if duration < Duration::hours(1) {
        // Same as the rooms-list format for recent times ("Now", "X mins ago").
        relative_format(millis)
    } else if duration < Duration::hours(24) {
        let hours = duration.num_hours();
        if hours == 1 {
            Some("1 hour ago".into())
        } else {
            Some(format!("{hours} hours ago").into())
        }
    } else if duration < Duration::hours(48) {
        Some("yesterday".into())
    } else {
        Some(format!("{} days ago", duration.num_days()).into())
    }
}

/// Returns the first "letter" (Unicode grapheme) of given user name,
/// skipping any leading "@" characters.
pub fn user_name_first_letter(user_name: &str) -> Option<&str> {
    use unicode_segmentation::UnicodeSegmentation;
    user_name
        .graphemes(true)
        .find(|&g| g != "@")
}


/// A const-compatible version of [`MediaFormat`].
#[derive(Clone, Debug)]
pub enum MediaFormatConst {
    /// The file that was uploaded.
    File,
    /// A thumbnail of the file that was uploaded.
    Thumbnail(MediaThumbnailSettingsConst),
}
impl From<MediaFormatConst> for MediaFormat {
    fn from(constant: MediaFormatConst) -> Self {
        match constant {
            MediaFormatConst::File => Self::File,
            MediaFormatConst::Thumbnail(size) => Self::Thumbnail(size.into()),
        }
    }
}

/// A const-compatible version of [`MediaThumbnailSettings`].
#[derive(Clone, Debug)]
pub struct MediaThumbnailSettingsConst {
    /// The desired resizing method.
    pub method: Method,
    /// The desired width of the thumbnail. The actual thumbnail may not match
    /// the size specified.
    pub width: u32,
    /// The desired height of the thumbnail. The actual thumbnail may not match
    /// the size specified.
    pub height: u32,
    /// If we want to request an animated thumbnail from the homeserver.
    ///
    /// If it is `true`, the server should return an animated thumbnail if
    /// the media supports it.
    ///
    /// Defaults to `false`.
    pub animated: bool,
}
impl From<MediaThumbnailSettingsConst> for MediaThumbnailSettings {
    fn from(constant: MediaThumbnailSettingsConst) -> Self {
        Self {
            method: constant.method,
            width: constant.width.into(),
            height: constant.height.into(),
            animated: constant.animated,
        }
    }
}


/// The thumbnail format to use for user and room avatars.
pub const AVATAR_THUMBNAIL_FORMAT: MediaFormatConst = MediaFormatConst::Thumbnail(
    MediaThumbnailSettingsConst {
        method: Method::Scale,
        // while we typically show avatars at around 40x40,
        // fetching a higher quality one is needed for good downscaling.
        width: 192,
        height: 192,
        animated: false,
    }
);

/// The thumbnail settings to use for regular media images.
const MEDIA_THUMBNAIL_SETTINGS: MediaThumbnailSettingsConst = MediaThumbnailSettingsConst {
    method: Method::Scale,
    width: 400,
    height: 400,
    animated: false,
};

/// The thumbnail format to use for regular media images.
pub const MEDIA_THUMBNAIL_FORMAT: MediaFormatConst = MediaFormatConst::Thumbnail(MEDIA_THUMBNAIL_SETTINGS);

/// The thumbnail format to use for media images that may be animated, e.g., GIFs.
pub const ANIMATED_MEDIA_THUMBNAIL_FORMAT: MediaFormatConst = MediaFormatConst::Thumbnail(
    MediaThumbnailSettingsConst { animated: true, ..MEDIA_THUMBNAIL_SETTINGS }
);

/// Removes leading whitespace and HTML whitespace tags (`<p>` and `<br>`) from the given `text`.
pub fn trim_start_html_whitespace(mut text: &str) -> &str {
    let mut prev_text_len = text.len();
    loop {
        text = trim_start_html_line_breaks(text).trim_start_matches("<p>");

        if text.len() == prev_text_len {
            break;
        }
        prev_text_len = text.len();
    }
    text
}

/// Removes leading whitespace and `<br>` tags from the given `text`, but keeps a leading `<p>`
/// so that the first paragraph still gets its bottom margin.
pub fn trim_start_html_line_breaks(mut text: &str) -> &str {
    let mut prev_text_len = text.len();
    loop {
        text = text
            .trim_start_matches("<br>")
            .trim_start_matches("<br/>")
            .trim_start_matches("<br />")
            .trim_start();

        if text.len() == prev_text_len {
            break;
        }
        prev_text_len = text.len();
    }
    text
}

/// Escapes the given plaintext `text` into HTML, turning its line breaks into `<br>` tags.
pub fn escape_text_and_line_breaks(text: &str) -> Cow<'_, str> {
    let escaped = htmlize::escape_text(text);
    if escaped.contains('\n') {
        Cow::Owned(escaped.replace('\n', "<br>"))
    } else {
        escaped
    }
}

/// Returns whether the given `text` has a URL or an email address that [`linkify_get_urls()`] would find.
pub fn has_link(text: &str) -> bool {
    !find_urls(&text.chars().collect::<Vec<_>>()).is_empty()
}

/// Looks for bare links, room addresses, room IDs, and user IDs in the given `text` and converts them into proper HTML links,
/// except in code.
///
/// If `links_found` is provided, it will be populated with the list of URLs that the text has links to.
pub fn linkify_get_urls<'t>(
    text: &'t str,
    is_html: bool,
    links_found: Option<&mut Vec<Url>>,
) -> Cow<'t, str> {
    let html = if is_html { Cow::Borrowed(text) } else { htmlize::escape_text(text) };
    let html_with_urls = wrap_html_text(&html, &ELEMENTS_WITHOUT_LINKS, "</a>", |_, text| {
        find_urls(text).into_iter()
            // `add_matrix_links()` finds these, and knows better where they end, e.g., in `https://matrix.to/#/#robrix:matrix.org's topic`.
            .filter(|(_, url)| !starts_with_matrix_link(url))
            .map(|(range, url)| (range, format!("<a href=\"{}\">", htmlize::escape_attribute(&url)).into()))
            .collect()
    });
    // Now that all other URLs are in links, any room address, ID, or Matrix link that's left isn't part of one.
    let html_with_links = add_matrix_links(html_with_urls.as_deref().unwrap_or(&html)).or(html_with_urls);
    if let Some(links_found) = links_found {
        let html = html_with_links.as_deref().unwrap_or(&html);
        links_found.extend(html.split("<a").skip(1).filter_map(|link| {
            // There can be spaces around the `=`, and the quotes are optional.
            let href = link.split_once("href")?.1.trim_start().strip_prefix('=')?.trim_start();
            let url = match href.chars().next()? {
                quote @ ('"' | '\'') => href[1..].split(quote).next()?,
                _ => href.split(|c: char| c.is_whitespace() || c == '>').next()?,
            };
            Url::parse(&htmlize::unescape_attribute(url)).ok()
        }));
    }
    html_with_links.map_or(Cow::Borrowed(text), Cow::Owned)
}

/// Returns where each URL and email address is in `text`, along with the URL of a link to it.
fn find_urls(text: &[char]) -> Vec<(Range<usize>, String)> {
    let prepared_text = prepare_for_linkify(text);
    let char_starts: Vec<usize> = prepared_text.char_indices().map(|(start, _)| start).collect();
    let get_char_index = |byte_index| char_starts.partition_point(|&start| start < byte_index);
    linkify::LinkFinder::new()
        .links(&prepared_text)
        .filter_map(|link| {
            let (mut start, end) = (get_char_index(link.start()), get_char_index(link.end()));
            if *link.kind() != linkify::LinkKind::Email {
                let url: String = text[start..end].iter().collect();
                let has_no_scheme = url.get(..4).is_some_and(|start| start.eq_ignore_ascii_case("www."));
                return Some((start..end, if has_no_scheme { format!("https://{url}") } else { url }));
            }
            let at_sign = start + text[start..end].iter().position(|&c| c == '@')?;
            // In a text like `'@first.last:matrix.org'`, the crate finds an email address, `'@first.last`.
            if starts_user_id(text, at_sign) {
                return None;
            }
            // The crate takes any punctuation or Chinese text right before an address as part of it, e.g., in `'me@example.org'`.
            let name = text[start..at_sign].rsplit(|&c| c >= FIRST_CJK_CHAR).next().unwrap_or_default();
            if let Some(name_start) = name.iter().position(|&c| c.is_alphanumeric() || matches!(c, '_' | '+')) {
                start = at_sign - name.len() + name_start;
            }
            Some((start..end, format!("mailto:{}", text[start..end].iter().collect::<String>())))
        })
        .collect()
}

/// Returns `text` with some characters replaced, so that the `linkify` crate finds each link in it and where that link ends.
fn prepare_for_linkify(text: &[char]) -> String {
    let mut prepared_text = text.to_vec();
    let mut is_in_url = false;
    let mut server_end = None;
    let mut is_web_server = false;
    for (i, &c) in text.iter().enumerate() {
        // Right after the name of a server, these aren't part of the link, e.g., in `me@example.org谢谢` or `https://robrix.app's`.
        let is_after_server = server_end == Some(i) && (c >= FIRST_CJK_CHAR || is_web_server && "!$&'()*+,;=".contains(c));
        if is_after_server || ends_link(c, i.checked_sub(1).map(|i| text[i])) {
            prepared_text[i] = ' ';
        }
        // No URL has any of these in it.
        if prepared_text[i].is_whitespace() || "\"<>`|".contains(c) {
            is_in_url = false;
            continue;
        }

        let is_web_link = match &text[..=i] {
            [.., 'h', 't', 't', 'p', ':', '/', '/'] | [.., 'h', 't', 't', 'p', 's', ':', '/', '/'] => true,
            [before @ .., 'w' | 'W', 'w' | 'W', 'w' | 'W', '.'] if !is_in_url
                && before.last().is_none_or(|&c| c >= FIRST_CJK_CHAR || !c.is_alphanumeric() && !"#!@:/._-+".contains(c)) => true,
            [.., ':', '/', '/'] | [.., '@'] => false,
            _ => continue,
        };
        let server_name = &mut prepared_text[i + 1..];
        if is_web_link {
            // The crate only knows top-level domains with ASCII letters, unlike the one in `https://пример.рф`.
            // Chinese text is only part of a name that starts with it, like in `https://例子.中国`.
            let is_cjk_name = c == '/' && server_name.first().is_some_and(|&c| c >= FIRST_CJK_CHAR);
            server_name.iter_mut()
                .take_while(|c| c.is_alphanumeric() && (is_cjk_name || **c < FIRST_CJK_CHAR) || matches!(c, '-' | '.'))
                .filter(|c| !c.is_ascii())
                .for_each(|c| *c = 'a');
        }
        server_end = get_server_name_len(server_name).map(|len| i + 1 + len);
        if c == '.' {
            if server_end.is_none_or(|end| text.get(end) == Some(&'@')) {
                continue;
            }
            // The crate only finds URLs with a scheme, so we show it `w://` instead of `www.`.
            prepared_text[i - 3..=i].copy_from_slice(&['w', ':', '/', '/']);
        }
        // The path of a URL can have another URL in it, along with anything after that one's server.
        is_web_server = is_web_link && !is_in_url;
        is_in_url |= c != '@';
    }
    prepared_text.into_iter().collect()
}

/// The first of the Chinese, Japanese, and Korean characters. Only a few other scripts and the emojis come after them.
const FIRST_CJK_CHAR: char = '⺀';

/// Returns whether a URL or an email address ends before `c`, which comes after `prev_char`.
///
/// The `linkify` crate takes every non-ASCII character as part of one, since they can be in the title of a page,
/// but these are much more likely to be from the text around it.
fn ends_link(c: char, prev_char: Option<char>) -> bool {
    match c {
        // Long dashes, quotes, `…`, and so on, but not the `–` that many titles have.
        '«' | '»' | '—'..='\u{206F}'
        // Chinese and Japanese punctuation, but not the letters `々`, `〆`, and `〇`.
        | '、'..='〃' | '〈'..='】' | '〔'..='〟'
        // Full-width punctuation, but not the full-width letters and digits.
        | '！'..='／' | '：'..='＠' | '［'..='｀' | '｛'..='､' => true,
        // Symbols and emojis, but not the one in `https://emojipedia.org/🎉`.
        '←'..='⯿' | '\u{1F000}'..='\u{1FAFF}' => prev_char.is_some_and(char::is_alphanumeric),
        _ => !c.is_ascii() && c.is_whitespace(),
    }
}

/// Looks for bare links, room addresses, room IDs, and user IDs in the given `text` and converts them into proper HTML links.
///
/// To obtain the list of found URLs, use [`linkify_get_urls()`] instead.
pub fn linkify(text: &str, is_html: bool) -> Cow<'_, str> {
    linkify_get_urls(text, is_html, None)
}

/// Returns the given plaintext as HTML, with the same links that [`linkify()`] adds and a `<br>` tag for each line break.
pub fn linkify_plaintext(text: &str) -> String {
    match linkify(text, false) {
        Cow::Borrowed(plaintext) => escape_text_and_line_breaks(plaintext).into_owned(),
        Cow::Owned(linkified) => linkified.replace('\n', "<br>"),
    }
}

/// The elements that only format the text in them, so it belongs to the same text as what's right before and after them.
const INLINE_ELEMENTS: [&str; 15] = [
    "a", "b", "code", "del", "em", "font", "i", "mark", "s", "span", "strike", "strong", "sub", "sup", "u",
];

/// Puts a start tag and the given `end_tag` around parts of the text in the given HTML, except in the `skipped_elements`.
///
/// `find_parts` gets the characters of each run of text between two tags, along with the character before that run,
/// if they belong to the same text. It returns the parts to put tags around, in order and without overlaps:
/// each one's range in those characters, and its start tag.
///
/// Returns `None` if there are no such parts.
pub fn wrap_html_text(
    html: &str,
    skipped_elements: &[&str],
    end_tag: &str,
    find_parts: impl Fn(Option<char>, &[char]) -> Vec<(Range<usize>, Cow<'static, str>)>,
) -> Option<String> {
    let mut wrapped_html = String::new();
    let mut copied_until = 0;
    // How many of each skipped element we're in. They're separate because a stray `</code>` in a link doesn't end the link.
    let mut skipped_depths = vec![0usize; skipped_elements.len()];
    let mut prev_char = None;
    let mut i = 0;
    while i < html.len() {
        let rest = &html[i..];
        if rest.starts_with("<!--") {
            i += rest.find("-->").map_or(rest.len(), |end| end + 3);
            continue;
        }
        // Like in the HTML parser, only a `<` followed by a letter, `/` or `!` starts a tag.
        if rest.starts_with('<') && rest[1..].starts_with(|c: char| c.is_ascii_alphabetic() || matches!(c, '/' | '!')) {
            let tag_len = get_tag_len(rest);
            let tag = rest[1..tag_len].trim_end_matches('>');
            let (is_end_tag, tag) = tag.strip_prefix('/').map_or((false, tag), |tag| (true, tag));
            let name = tag.split(|c: char| c.is_ascii_whitespace() || c == '/').next().unwrap_or_default();
            let find_in = |elements: &[&str]| elements.iter().position(|element| element.eq_ignore_ascii_case(name));
            if let Some(element) = find_in(skipped_elements) {
                let depth = &mut skipped_depths[element];
                if is_end_tag {
                    *depth = depth.saturating_sub(1);
                } else if !tag.trim_end().ends_with('/') {
                    *depth += 1;
                }
            }
            if find_in(&INLINE_ELEMENTS).is_none() {
                prev_char = None;
            }
            i += tag_len;
            continue;
        }
        // A run of text, up to the next `<` after its first character (which may be a `<` that isn't a tag).
        let text_len = rest.char_indices().skip(1).find(|&(_, c)| c == '<').map_or(rest.len(), |(len, _)| len);
        if skipped_depths.iter().all(|&depth| depth == 0) {
            let text_chars = decode_html_text(&rest[..text_len]);
            let chars: Vec<char> = text_chars.iter().map(|(c, _)| *c).collect();
            for (part, start_tag) in find_parts(prev_char, &chars) {
                let start = i + text_chars[part.start].1.start;
                let end = i + text_chars[part.end - 1].1.end;
                // Two parts can't both have some of one character reference.
                if start < copied_until {
                    continue;
                }
                wrapped_html.push_str(&html[copied_until..start]);
                wrapped_html.push_str(&start_tag);
                wrapped_html.push_str(&html[start..end]);
                wrapped_html.push_str(end_tag);
                copied_until = end;
            }
        }
        prev_char = rest[..text_len].chars().next_back();
        i += text_len;
    }
    if wrapped_html.is_empty() {
        return None;
    }
    wrapped_html.push_str(&html[copied_until..]);
    Some(wrapped_html)
}

/// Returns the length of the tag at the start of `html`, up to and including its `>`, skipping over quoted attribute values.
fn get_tag_len(html: &str) -> usize {
    let mut quote = None;
    let mut prev = '<';
    for (i, c) in html.char_indices().skip(1) {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => {}
            None if c == '>' => return i + 1,
            None if matches!(c, '"' | '\'') && prev == '=' => quote = Some(c),
            None => {}
        }
        if !c.is_ascii_whitespace() {
            prev = c;
        }
    }
    html.len()
}

/// Returns each character that the given run of HTML text shows, along with the part of the run that writes it,
/// which for a character reference like `&amp;` is the whole reference.
fn decode_html_text(text: &str) -> Vec<(char, Range<usize>)> {
    /// The most characters that we look for between a character reference's `&` and its `;`.
    const MAX_REFERENCE_LEN: usize = 32;

    let mut chars = Vec::with_capacity(text.len());
    let mut i = 0;
    while let Some(c) = text[i..].chars().next() {
        let reference = (c == '&')
            .then(|| text.as_bytes()[i + 1..].iter().take(MAX_REFERENCE_LEN + 1).position(|&b| b == b';'))
            .flatten()
            .filter(|&len| len > 0 && text[i + 1..i + 1 + len].chars().all(|c| c.is_ascii_alphanumeric() || c == '#'))
            .map(|len| &text[i..i + len + 2]);
        match reference.map(|reference| (reference, htmlize::unescape(reference))) {
            Some((reference, decoded)) if decoded != reference => {
                chars.extend(decoded.chars().map(|c| (c, i..i + reference.len())));
                i += reference.len();
            }
            _ => {
                chars.push((c, i..i + c.len_utf8()));
                i += c.len_utf8();
            }
        }
    }
    chars
}

/// Joins the given items into a comma-separated list.
///
/// Examples: "a", "a and b", or "a, b, and c".
///
/// Yes, this uses the oxford comma because I'm a grammar fan.
pub fn join_with_and<S: AsRef<str>>(items: &[S]) -> String {
    match items {
        [] => String::new(),
        [one] => one.as_ref().to_owned(),
        [a, b] => format!("{} and {}", a.as_ref(), b.as_ref()),
        [rest @ .., last] => {
            let mut result = String::new();
            for item in rest {
                result.push_str(item.as_ref());
                result.push_str(", ");
            }
            result.push_str("and ");
            result.push_str(last.as_ref());
            result
        }
    }
}

/// Returns the given String, or `None` if it's empty or just whitespace.
pub fn non_blank(name: Option<String>) -> Option<String> {
    name.filter(|name| !name.trim().is_empty())
}

/// Returns a label for each of the given people (their user ID and display name, if any).
///
/// A label is their display name, or their user ID if the display name is missing or blank.
/// An ambiguous display name (the same as someone else's name) will also include
/// the user ID added in parentheses, in order to avoid confusing two different users as the same.
pub fn distinct_user_labels(people: &[(&str, Option<&str>)]) -> Vec<String> {
    let labels: Vec<&str> = people.iter()
        .map(|&(user_id, name)| name.filter(|name| !name.trim().is_empty()).unwrap_or(user_id))
        .collect();
    people.iter().zip(&labels).map(|(&(user_id, _), &label)| {
        let looks_like_a_user_id = label.starts_with('@') && label.contains(':');
        let is_shared = labels.iter().filter(|&&other| other == label).count() > 1;
        if label != user_id && (looks_like_a_user_id || is_shared) {
            format!("{label} ({user_id})")
        } else {
            label.to_owned()
        }
    }).collect()
}

/// Combines the list of `names` into a comma-separated list.
///
/// Example: "Alice, Bob, and Carol". Or "Alice, Bob, and 4 others".
///
/// Only shows at most `max` names, after that it ends with "... and N others".
/// There is no trailing punctuation or period at the end of the returned string.
pub fn human_readable_list<S: AsRef<str>>(names: &[S], max: usize) -> String {
    let shown = names.len().min(max.max(1));
    let mut items: Vec<&str> = names[..shown].iter().map(AsRef::as_ref).collect();
    let others = match names.len() - shown {
        0 => None,
        1 => Some(String::from("1 other")),
        n => Some(format!("{n} others")),
    };
    items.extend(others.as_deref());
    join_with_and(&items)
}

/// Returns the sender's display name if available.
///
/// If not available, and if the `room_id` is provided, this function will
/// submit an async request to fetch the event details.
/// In this case, this will return the event sender's user ID as a string.
pub fn get_or_fetch_event_sender(
    event_tl_item: &EventTimelineItem,
    room_id: Option<&OwnedRoomId>,
) -> String {
    let sender_username = match event_tl_item.sender_profile() {
        TimelineDetails::Ready(profile) => profile.display_name.as_deref(),
        TimelineDetails::Unavailable => {
            if let Some(room_id) = room_id {
                if let Some(event_id) = event_tl_item.event_id() {
                    submit_async_request(MatrixRequest::FetchDetailsForEvent {
                        timeline_kind: TimelineKind::MainRoom {
                            room_id: room_id.clone(),
                        },
                        event_id: event_id.to_owned(),
                    });
                }
            }
            None
        }
        _ => None,
    }
    .unwrap_or_else(|| event_tl_item.sender().as_str());
    sender_username.to_owned()
}

/// How well a string matches a given query, ordered from best to worst.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum MatchQuality {
    Exact,
    Prefix,
    Substring,
    None,
}
impl MatchQuality {
    /// Both args to [`MatchQuality::of`] must be lowercase.
    pub fn of(haystack: &str, needle: &str) -> MatchQuality {
        if haystack == needle {
            MatchQuality::Exact
        } else if haystack.starts_with(needle) {
            MatchQuality::Prefix
        } else if haystack.contains(needle) {
            MatchQuality::Substring
        } else {
            MatchQuality::None
        }
    }

    /// True for any match, i.e. anything but `None`.
    pub fn is_match(self) -> bool {
        !matches!(self, MatchQuality::None)
    }
}

/// Returns the "localpart" of an alias, like "robrix" for alias "#robrix:matrix.org".
pub fn alias_localpart(alias: &OwnedRoomAliasId) -> &str {
    alias.as_str()
        .strip_prefix('#')
        .and_then(|ss| ss.split(':').next())
        .unwrap_or_else(|| alias.as_str())
}

/// Returns the given room name, or if the room has none, its canonical alias or else its first alt alias.
///
/// We always use the full alias, e.g., `#foo:matrix.org`, rather than the SDK's name for such a room, `foo`.
pub fn get_name_or_alias(
    display_name: Option<RoomDisplayName>,
    canonical_alias: Option<&RoomAliasId>,
    alt_aliases: &[OwnedRoomAliasId],
) -> RoomDisplayName {
    let alias = canonical_alias.or_else(|| alt_aliases.first().map(|alias| &**alias));
    match (display_name, alias) {
        (None | Some(RoomDisplayName::Empty | RoomDisplayName::Aliased(_)), Some(alias)) => {
            RoomDisplayName::Aliased(alias.as_str().to_owned())
        }
        (Some(display_name), _) => display_name,
        (None, None) => RoomDisplayName::Empty,
    }
}

/// Converts a byte index in a string to the corresponding grapheme index
pub fn byte_index_to_grapheme_index(text: &str, byte_idx: usize) -> usize {
    let mut current_byte_pos = 0;
    for (i, g) in text.graphemes(true).enumerate() {
        if current_byte_pos <= byte_idx && current_byte_pos + g.len() > byte_idx {
            return i;
        }
        current_byte_pos += g.len();
    }
    // If byte_idx is at end of string or past it, return grapheme count
    text.graphemes(true).count()
}

/// Safely replaces text between byte indices with a new string,
/// ensuring proper grapheme boundaries are respected
pub fn safe_replace_by_byte_indices(text: &str, start_byte: usize, end_byte: usize, replacement: &str) -> String {
    let text_graphemes: Vec<&str> = text.graphemes(true).collect();

    let start_grapheme_idx = byte_index_to_grapheme_index(text, start_byte);
    let end_grapheme_idx = byte_index_to_grapheme_index(text, end_byte);

    let before = text_graphemes[..start_grapheme_idx].join("");
    let after = text_graphemes[end_grapheme_idx..].join("");

    format!("{before}{replacement}{after}")
}

/// The name and ID of a room or space.
///
/// Two `RoomNameId`s are considered equal if they have the same room ID;
/// the name string is ignored for purposes of equality testing.
///
/// This type combines `RoomDisplayName` with `OwnedRoomId` to provide:
/// * Automatic fallback to an `Unnamed Room` or `Unnamed Space` label when displaying empty/unknown room names.
/// * Type-safe room name handling throughout the codebase.
/// * Simplified `Display` implementation that doesn't require passing room_id separately.
#[derive(Clone, Serialize, Deserialize)]
pub struct RoomNameId {
    display_name: RoomDisplayName,
    room_id: OwnedRoomId,
    #[serde(default)]
    is_space: bool,
}

impl RoomNameId {
    /// Create a new `RoomNameId` with the given display name and room ID.
    pub fn new(display_name: RoomDisplayName, room_id: OwnedRoomId, is_space: bool) -> Self {
        Self { display_name, room_id, is_space }
    }

    /// Creates a new `RoomNameId` for a room with an empty display name.
    pub fn empty(room_id: OwnedRoomId) -> Self {
        Self::new(RoomDisplayName::Empty, room_id, false)
    }

    /// Creates a new `RoomNameId` from a `Room`.
    pub async fn from_room(room: &matrix_sdk::Room) -> Self {
        Self::new(
            get_name_or_alias(room.display_name().await.ok(), room.canonical_alias().as_deref(), &room.alt_aliases()),
            room.room_id().to_owned(),
            room.is_space(),
        )
    }

    /// Creates a new `RoomNameId` from a `Room` with the name that it had last, without working out its name again.
    pub fn from_cached_name(room: &matrix_sdk::Room) -> Self {
        Self::new(
            get_name_or_alias(room.cached_display_name(), room.canonical_alias().as_deref(), &room.alt_aliases()),
            room.room_id().to_owned(),
            room.is_space(),
        )
    }

    /// Creates a new `RoomNameId` from a room or space within a space.
    ///
    /// `SpaceRoom` only has the SDK's computed name as a string, so we work out which kind of name it is.
    pub fn from_space_room(space_room: &SpaceRoom) -> Self {
        let display_name = match (space_room.name.as_deref(), &space_room.canonical_alias) {
            (Some(name), _) if !name.is_empty() => Some(RoomDisplayName::Named(name.trim().to_owned())),
            // The SDK only names rooms after heroes with display names, else it says "Empty Room" or "N people".
            (_, None) if space_room.heroes.iter().flatten().any(|hero| hero.display_name.is_some()) => {
                // If everyone else left, the SDK's name is its label for an `EmptyWas` name.
                Some(match space_room.display_name.strip_prefix("Empty Room (was ").and_then(|names| names.strip_suffix(')')) {
                    Some(names) => RoomDisplayName::EmptyWas(names.to_owned()),
                    None => RoomDisplayName::Calculated(space_room.display_name.clone()),
                })
            }
            _ => None,
        };
        Self::new(
            get_name_or_alias(display_name, space_room.canonical_alias.as_deref(), &[]),
            space_room.room_id.clone(),
            space_room.is_space(),
        )
    }

    /// Deserializes the name of a space, which older saved app states didn't mark as a space.
    pub fn deserialize_space<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Self::deserialize(deserializer).map(|space_name_id| Self { is_space: true, ..space_name_id })
    }

    /// Returns an efficient displayable/string representation.
    pub fn display(&self) -> Cow<'_, str> {
        match &self.display_name {
            RoomDisplayName::Named(n)
            | RoomDisplayName::Aliased(n)
            | RoomDisplayName::Calculated(n) => Cow::Borrowed(n),
            RoomDisplayName::Empty => Cow::Borrowed(if self.is_space { "Unnamed Space" } else { "Unnamed Room" }),
            RoomDisplayName::EmptyWas(name) => Cow::Owned(format!("Empty Room (was \"{name}\")")),
        }
    }

    /// Get a reference to the underlying display name.
    #[inline]
    pub fn display_name(&self) -> &RoomDisplayName {
        &self.display_name
    }

    /// Get a reference to the room ID or space ID.
    #[inline]
    pub fn room_id(&self) -> &OwnedRoomId {
        &self.room_id
    }

    /// Returns `true` if the display name is `Empty` only (not `EmptyWas` or other).
    #[inline]
    pub fn is_empty(&self) -> bool {
        matches!(self.display_name, RoomDisplayName::Empty)
    }

    pub fn is_space(&self) -> bool {
        self.is_space
    }

    pub fn set_is_space(&mut self, is_space: bool) {
        self.is_space = is_space;
    }

    /// Get the display name as a string for avatar generation.
    ///
    /// Returns `None` for `RoomDisplayName::Empty` (no name to use for avatar).
    /// For `EmptyWas`, returns the previous name (preserving the old name for avatar).
    /// For other variants, returns the string representation.
    /// Unlike `Display::to_string()`, this does NOT fall back to the `Unnamed Room/Space` label for Empty names.
    pub fn name_for_avatar(&self) -> Option<&str> {
        match &self.display_name {
            RoomDisplayName::Empty => None,
            // Use previous name so that avatars show "A" for "Empty(was Alice)", not "E".
            RoomDisplayName::EmptyWas(name)
            | RoomDisplayName::Aliased(name)
            | RoomDisplayName::Calculated(name)
            | RoomDisplayName::Named(name) => Some(name.as_str()),
        }
    }

    /// Returns the first letter of this room's name for a text avatar, skipping any `#` or `!` sigil.
    pub fn first_letter(&self) -> Option<&str> {
        self.name_for_avatar().and_then(room_name_first_letter)
    }

    /// Returns the name to match search terms against, which for a room named after its alias
    /// is just the alias's localpart, since that's how we match aliases.
    pub fn name_for_search(&self) -> Option<&str> {
        match &self.display_name {
            RoomDisplayName::Aliased(alias) => Some(<&RoomAliasId>::try_from(alias.as_str()).map_or(alias.as_str(), RoomAliasId::alias)),
            _ => self.name_for_avatar(),
        }
    }

    /// Convert into the inner display name and room ID.
    pub fn into_inner(self) -> (RoomDisplayName, OwnedRoomId) {
        (self.display_name, self.room_id)
    }
}

impl PartialEq for RoomNameId {
    fn eq(&self, other: &Self) -> bool {
        self.room_id == other.room_id
    }
}
impl Eq for RoomNameId { }
impl std::fmt::Debug for RoomNameId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut ds = f.debug_struct("RoomNameId");
        match &self.display_name {
            RoomDisplayName::Empty => ds.field("name", &"Empty"),
            RoomDisplayName::EmptyWas(name) => ds.field("name", &format!("Empty Room (was \"{name}\")")),
            RoomDisplayName::Aliased(name)
            | RoomDisplayName::Calculated(name)
            | RoomDisplayName::Named(name) => ds.field("name", name)
        };
        ds.field("ID", &self.room_id)
            .finish()
    }
}
impl std::ops::Deref for RoomNameId {
    type Target = RoomDisplayName;

    fn deref(&self) -> &Self::Target {
        &self.display_name
    }
}
impl AsRef<RoomDisplayName> for RoomNameId {
    fn as_ref(&self) -> &RoomDisplayName {
        &self.display_name
    }
}
impl AsRef<RoomId> for RoomNameId {
    fn as_ref(&self) -> &RoomId {
        &self.room_id
    }
}
impl AsRef<OwnedRoomId> for RoomNameId {
    fn as_ref(&self) -> &OwnedRoomId {
        &self.room_id
    }
}

/// See [`RoomNameId::display()`].
impl std::fmt::Display for RoomNameId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.display())
    }
}
impl From<(RoomDisplayName, OwnedRoomId)> for RoomNameId {
    fn from((display_name, room_id): (RoomDisplayName, OwnedRoomId)) -> Self {
        Self::new(display_name, room_id, false)
    }
}
impl From<(&RoomDisplayName, &OwnedRoomId)> for RoomNameId {
    fn from((display_name, room_id): (&RoomDisplayName, &OwnedRoomId)) -> Self {
        Self::new(display_name.clone(), room_id.clone(), false)
    }
}
impl From<(Option<RoomDisplayName>, OwnedRoomId)> for RoomNameId {
    fn from((display_name, room_id): (Option<RoomDisplayName>, OwnedRoomId)) -> Self {
        Self::new(display_name.unwrap_or(RoomDisplayName::Empty), room_id, false)
    }
}

/// Returns the first character of the given room name that isn't a `#` or `!` sigil.
pub fn room_name_first_letter(room_name: &str) -> Option<&str> {
    room_name.graphemes(true).find(|&g| g != "#" && g != "!")
}

/// Returns whether a soft keyboard is the only keyboard, so focusing a text input brings it up.
pub fn has_only_soft_keyboard(cx: &Cx) -> bool {
    cfg!(any(target_os = "ios", target_os = "android")) && !cx.keyboard.has_physical_keyboard()
}

/// Returns how far the given rect reaches into the screen's bottom safe area, e.g., under iOS's home indicator.
pub fn bottom_safe_area_overlap(cx: &Cx, rect: Rect) -> f64 {
    let display_context = &cx.display_context;
    let safe_area_height = display_context.safe_area_insets.bottom;
    let safe_area_top = display_context.screen_size.y - safe_area_height;
    (rect.pos.y + rect.size.y - safe_area_top).max(0.0).min(safe_area_height)
}

/// Swaps the left and the right of the given margin or padding.
pub fn mirror_inset(inset: &mut Inset) {
    std::mem::swap(&mut inset.left, &mut inset.right);
}

/// Plays the haptic feedback for a long press that just did something, like showing a tooltip or opening a menu.
///
/// A long press that does nothing gives no feedback, so only call this once the long press has done something.
/// Several things can respond to the same long press (e.g., a button's tooltip and its menu), but it only plays once.
pub fn long_press_feedback(cx: &mut Cx) {
    /// When it last played. Holding a long press takes half a second, so two long presses are never closer than that.
    #[derive(Default)]
    struct LastLongPressFeedback(Option<std::time::Instant>);
    let last = &mut cx.global::<LastLongPressFeedback>().0;
    let now = std::time::Instant::now();
    if last.is_some_and(|last| now.duration_since(last) < std::time::Duration::from_millis(400)) {
        return;
    }
    *last = Some(now);
    // Haptics are a nicety, and many devices don't have them.
    let _ = robius_haptics::perform(robius_haptics::Feedback::LongPress);
}
