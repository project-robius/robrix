//! The topic of a room or space, which can have formatting.

use std::borrow::Cow;

use matrix_sdk::{Room, ruma::events::room::topic::RoomTopicEventContent};
use matrix_sdk_ui::spaces::SpaceRoom;

use crate::utils;

/// The most tags that we accept in the HTML version of a topic, which is a lot more than any normal topic has.
///
/// If there are more, we show the plaintext version instead.
const MAX_HTML_TAGS: usize = 500;

/// The topic of a room or space, ready to be shown. It's never empty.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoomTopic {
    text: String,
    html: String,
}

impl RoomTopic {
    /// Returns the topic that has the given plaintext and HTML versions, or `None` if it's empty.
    ///
    /// Without a plaintext version, a room has no topic, even if there's an HTML version.
    pub fn new(text: Option<&str>, html: Option<&str>) -> Option<Self> {
        let text = text.map(str::trim).filter(|text| !text.is_empty())?;
        let formatted = html
            .filter(|html| html.matches('<').count() <= MAX_HTML_TAGS)
            .map(utils::get_inline_html)
            .map(|html| Self { text: utils::get_html_text(&html, false), html })
            .filter(|topic| !topic.text.trim().is_empty());
        Some(formatted.unwrap_or_else(|| Self {
            text: text.to_owned(),
            html: utils::escape_text_and_line_breaks(text).into_owned(),
        }))
    }

    /// Returns the topic that an event with the given content sets, or `None` if that removes the topic.
    pub fn from_content(content: &RoomTopicEventContent) -> Option<Self> {
        Self::new(Some(&content.topic), content.topic_block.text.find_html())
    }

    /// Returns the given room's topic, if it has one.
    pub fn of_room(room: &Room) -> Option<Self> {
        Self::new(room.topic().as_deref(), room.topic_html().as_deref())
    }

    /// Returns the topic of the given space or room in a space, if it has one.
    pub fn of_space_room(space_room: &SpaceRoom) -> Option<Self> {
        Self::new(space_room.topic.as_deref(), space_room.topic_html.as_deref())
    }

    /// The topic without any formatting.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The topic as HTML, with nothing but text, links, inline formatting, and `<br>` tags.
    pub fn html(&self) -> &str {
        &self.html
    }

    /// Like [`Self::html()`], but with a space instead of each line break.
    pub fn html_without_line_breaks(&self) -> Cow<'_, str> {
        utils::replace_linebreaks_separators(&self.html, true)
    }
}

/// Returns the content of the event that sets the topic written in the given Markdown.
///
/// Like in other apps, its plaintext version is the Markdown as written, so that the topic can be edited later.
pub fn topic_content_from_markdown(markdown: &str) -> RoomTopicEventContent {
    match utils::formatted_body_from_markdown(markdown) {
        Some(formatted) => RoomTopicEventContent::html(markdown, formatted.body),
        None => RoomTopicEventContent::new(markdown.to_owned()),
    }
}
