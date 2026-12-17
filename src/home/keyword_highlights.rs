//! Marks the account's notification keywords in a message that one of them highlighted,
//! as if with a highlighter, so that it's clear why the message is highlighted.

use std::{borrow::Cow, cmp::Reverse, ops::Range, sync::Arc};

use futures_util::{StreamExt, stream::BoxStream};
use matrix_sdk::{Client, ruma::{events::{GlobalAccountDataEvent, push_rules::PushRulesEventContent}, push::{Action, Ruleset}}};
use matrix_sdk_ui::timeline::{EventTimelineItem, Message};

use crate::sliding_sync::current_user_id;

/// The tags around a keyword in a message's HTML, which `MessageHtml` draws as a highlighter's mark.
const MARK_START_TAG: &str = "<mark>";
const MARK_END_TAG: &str = "</mark>";

/// The elements that a keyword's mark doesn't go inside of: code, which a mark would split into separate boxes.
const ELEMENTS_WITHOUT_MARKS: [&str; 2] = ["code", "pre"];

/// The account's notification keywords: its enabled content push rules that aren't server defaults,
/// in the order that they apply.
///
/// This is empty when none of them highlight, since then no keyword can be why a message is highlighted.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct KeywordRules(Arc<[KeywordRule]>);

#[derive(Debug, PartialEq)]
struct KeywordRule {
    /// The glob that this rule looks for in a message's body.
    pattern: Box<[char]>,
    /// Whether this rule highlights the messages that it applies to.
    highlights: bool,
}

impl KeywordRules {
    fn new(ruleset: &Ruleset) -> Self {
        let rules: Arc<[KeywordRule]> = ruleset.content.iter()
            .filter(|rule| !rule.default && rule.enabled)
            .map(|rule| KeywordRule {
                pattern: rule.pattern.chars().collect(),
                highlights: rule.actions.iter().any(Action::is_highlight),
            })
            .collect();
        if rules.iter().any(|rule| rule.highlights) {
            Self(rules)
        } else {
            Self::default()
        }
    }
}

/// Returns the account's notification keywords, along with a stream that yields them again after they change.
pub async fn observe_keyword_rules(client: &Client) -> (KeywordRules, BoxStream<'static, KeywordRules>) {
    let observer = client.observe_events::<GlobalAccountDataEvent<PushRulesEventContent>, ()>();
    let changes = observer.subscribe();
    let keyword_rules = client.account().push_rules().await
        .map(|ruleset| KeywordRules::new(&ruleset))
        .unwrap_or_default();
    let mut last_keyword_rules = keyword_rules.clone();
    let new_keyword_rules = changes.filter_map(move |(push_rules, ())| {
        // The stream ends once its observer is dropped, so we keep that here.
        let _observer = &observer;
        // Most changes to the push rules are to other rules, like muting a room, which leave ours as they were.
        let keyword_rules = KeywordRules::new(&push_rules.content.global);
        let is_changed = keyword_rules != last_keyword_rules;
        if is_changed {
            last_keyword_rules = keyword_rules.clone();
        }
        std::future::ready(is_changed.then_some(keyword_rules))
    });
    (keyword_rules, new_keyword_rules.boxed())
}

/// Returns the keywords to highlight in the given message: all of them if a keyword is what highlighted it.
pub fn get_keywords_to_highlight<'k>(
    keyword_rules: &'k KeywordRules,
    event_tl_item: &EventTimelineItem,
    message: &Message,
) -> Option<&'k KeywordRules> {
    if !event_tl_item.is_highlighted() || keyword_rules.0.is_empty() {
        return None;
    }
    // The rules for mentions apply before any keyword's rule, so a message that mentions
    // the current user or the room was highlighted for that mention.
    let is_mention = message.mentions().is_some_and(|mentions| mentions.room
        || (!mentions.user_ids.is_empty()
            && current_user_id().is_some_and(|user_id| mentions.user_ids.contains(&user_id)))
    );
    if is_mention {
        return None;
    }
    // Only the first keyword rule that applies to the message decides whether it's highlighted.
    let body: Vec<char> = message.body().chars().collect();
    keyword_rules.0.iter()
        .find(|rule| find_keyword(&body, &rule.pattern, 0).is_some())
        .is_some_and(|rule| rule.highlights)
        .then_some(keyword_rules)
}

/// Puts each of the given keywords in the given HTML in a tag that `MessageHtml` marks as if with a highlighter,
/// except in code.
pub fn highlight_keywords<'a>(html: Cow<'a, str>, keywords: Option<&KeywordRules>) -> Cow<'a, str> {
    match keywords.and_then(|keywords| tag_keywords(&html, keywords)) {
        Some(tagged_html) => Cow::Owned(tagged_html),
        None => html,
    }
}

/// Returns the HTML of the given plaintext with the given keywords highlighted, or `None` if it has none of them.
pub fn highlight_keywords_in_plaintext(text: &str, keywords: Option<&KeywordRules>) -> Option<String> {
    tag_keywords(&htmlize::escape_text(text), keywords?).map(|html| html.replace('\n', "<br>"))
}

/// Returns the given HTML with a tag around each of the given keywords in its text, or `None` if it has none.
fn tag_keywords(html: &str, keywords: &KeywordRules) -> Option<String> {
    let mut tagged_html = String::new();
    let mut copied_until = 0;
    // How many elements that a mark can't go inside of we're in.
    let mut depth_without_marks = 0usize;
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
            if ELEMENTS_WITHOUT_MARKS.iter().any(|element| element.eq_ignore_ascii_case(name)) {
                if is_end_tag {
                    depth_without_marks = depth_without_marks.saturating_sub(1);
                } else if !tag.trim_end().ends_with('/') {
                    depth_without_marks += 1;
                }
            }
            i += tag_len;
            continue;
        }
        // A run of text, up to the next `<` after its first character (which may be a `<` that isn't a tag).
        let text_len = rest.char_indices().skip(1).find(|&(_, c)| c == '<').map_or(rest.len(), |(len, _)| len);
        if depth_without_marks == 0 {
            let text_chars = decode_html_text(&rest[..text_len]);
            let chars: Vec<char> = text_chars.iter().map(|(c, _)| *c).collect();
            for keyword in find_keywords(&chars, keywords) {
                let start = i + text_chars[keyword.start].1.start;
                let end = i + text_chars[keyword.end - 1].1.end;
                // Two keywords can't both have part of one character reference.
                if start < copied_until {
                    continue;
                }
                tagged_html.push_str(&html[copied_until..start]);
                tagged_html.push_str(MARK_START_TAG);
                tagged_html.push_str(&html[start..end]);
                tagged_html.push_str(MARK_END_TAG);
                copied_until = end;
            }
        }
        i += text_len;
    }
    if tagged_html.is_empty() {
        return None;
    }
    tagged_html.push_str(&html[copied_until..]);
    Some(tagged_html)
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
    let mut chars = Vec::with_capacity(text.len());
    let mut i = 0;
    while let Some(c) = text[i..].chars().next() {
        let reference = (c == '&')
            .then(|| text[i + 1..].find(';'))
            .flatten()
            .filter(|&len| (1..=32).contains(&len) && text[i + 1..i + 1 + len].chars().all(|c| c.is_ascii_alphanumeric() || c == '#'))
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

/// Returns where all of the given keywords are in `text`, as ranges of its chars, in order and without overlaps.
fn find_keywords(text: &[char], keywords: &KeywordRules) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    for rule in keywords.0.iter() {
        let mut from = 0;
        while let Some(keyword) = find_keyword(text, &rule.pattern, from) {
            from = keyword.end;
            found.push(keyword);
        }
    }
    // Of two keywords that overlap, we keep the one that starts first, or else the longer one.
    found.sort_unstable_by_key(|keyword| (keyword.start, Reverse(keyword.end)));
    let mut end = 0;
    found.retain(|keyword| {
        let is_kept = keyword.start >= end;
        if is_kept {
            end = keyword.end;
        }
        is_kept
    });
    found
}

/// Finds the first match of a keyword's `pattern` in `text` that starts at or after `from`, as a range of its chars.
///
/// It matches the way that a push rule matches a message's body: case-insensitively, with `*` and `?` as wildcards,
/// and only where the match starts and ends at a word boundary. Of the matches, this returns the one that ends first.
fn find_keyword(text: &[char], pattern: &[char], from: usize) -> Option<Range<usize>> {
    /// Lets each match in progress skip a `*`, which can match nothing.
    fn skip_wildcards(pattern: &[char], starts: &mut [Option<usize>]) {
        for (j, &p) in pattern.iter().enumerate() {
            if p == '*' && let Some(start) = starts[j] {
                starts[j + 1] = Some(starts[j + 1].map_or(start, |s| s.min(start)));
            }
        }
    }

    if pattern.is_empty() {
        return None;
    }
    // For each position in the pattern, the earliest start of a match in progress that has reached it.
    let mut starts = vec![None; pattern.len() + 1];
    let mut next_starts = starts.clone();
    for (i, &c) in text.iter().enumerate().skip(from) {
        if starts[0].is_none() && is_word_boundary(text, i) {
            starts[0] = Some(i);
            skip_wildcards(pattern, &mut starts);
        }
        next_starts.fill(None);
        for (j, &p) in pattern.iter().enumerate() {
            let Some(start) = starts[j] else { continue };
            // Like `.` in the regex that ruma matches wildcards with, they don't match a line break.
            let next = match p {
                '*' if c != '\n' => j,
                '?' if c != '\n' => j + 1,
                _ if eq_ignoring_case(p, c) => j + 1,
                _ => continue,
            };
            next_starts[next] = Some(next_starts[next].map_or(start, |s: usize| s.min(start)));
        }
        skip_wildcards(pattern, &mut next_starts);
        std::mem::swap(&mut starts, &mut next_starts);
        if let Some(start) = starts[pattern.len()] && is_word_boundary(text, i + 1) {
            return Some(start..i + 1);
        }
    }
    None
}

/// Returns whether two characters are the same when case is ignored.
fn eq_ignoring_case(a: char, b: char) -> bool {
    a == b || if a.is_ascii() && b.is_ascii() {
        a.eq_ignore_ascii_case(&b)
    } else {
        a.to_lowercase().eq(b.to_lowercase())
    }
}

/// Returns whether there's a word boundary before `text[i]`, as the spec defines it for push rules:
/// at the start or end of the text, or next to a character that isn't an ASCII letter or digit or `_`.
fn is_word_boundary(text: &[char], i: usize) -> bool {
    let is_word_char = |c: &char| c.is_ascii_alphanumeric() || *c == '_';
    !(i.checked_sub(1).and_then(|prev| text.get(prev)).is_some_and(is_word_char)
        && text.get(i).is_some_and(is_word_char))
}
