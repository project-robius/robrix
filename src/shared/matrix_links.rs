//! Finds the room addresses, room IDs, user IDs, and Matrix links that someone wrote in a text without making them links,
//! like `#robrix:matrix.org`, and makes them links to those rooms and users, which `MessageHtml` shows as pills.

use std::{net::Ipv4Addr, ops::Range};

use matrix_sdk::ruma::{MatrixToUri, RoomAliasId, RoomId, UserId};

use crate::utils::{parse_matrix_link, wrap_html_text};

/// The elements that we don't add links in: other links, and code, which has to stay as it was written.
const ELEMENTS_WITHOUT_LINKS: [&str; 3] = ["a", "code", "pre"];

/// The characters that we don't take as part of an address's name. Almost any character can be in one,
/// but these are much more likely to be from the text around it. ruma also doesn't escape a `%` in links.
const NOT_IN_ADDRESS_NAMES: &str = ":%,;\"`|\\<>()[]{}，；：、。！？“”（）《》「」【】";

/// The length of a newer room ID (since room version 12), which is only a hash with no server name, without its `!`.
const ROOM_ID_HASH_LEN: usize = 43;

/// The characters other than letters and digits that we take as part of a Matrix link.
const LINK_PUNCTUATION: &str = "-._~:/?&=%+#!@$";

/// No real Matrix link is longer than this. Without a limit, a hostile text could take us very long to go through.
const MAX_LINK_LEN: usize = 1000;

/// The maximum length of a user ID, according to the Matrix spec.
const MAX_USER_ID_LEN: usize = 255;

/// Returns the given HTML with a link around each bare room address, room ID, user ID, and Matrix link in its text,
/// or `None` if it has none.
pub fn add_matrix_links(html: &str) -> Option<String> {
    if !html.contains(['#', '!', '@']) && !html.contains("matrix:") {
        return None;
    }
    wrap_html_text(html, &ELEMENTS_WITHOUT_LINKS, "</a>", |prev_char, text| {
        find_ids(prev_char, text).into_iter()
            .map(|(id, url)| (id, format!("<a href=\"{}\">", htmlize::escape_attribute(&url)).into()))
            .collect()
    })
}

/// Returns whether the `@` at the given index of `text` starts a user ID, instead of being part of an email address.
pub fn starts_user_id(text: &str, at_sign_index: usize) -> bool {
    let (before, id) = text.split_at(at_sign_index);
    if before.ends_with(|c: char| c.is_ascii_alphanumeric()) {
        return false;
    }
    let id: Vec<char> = id.chars().take(MAX_USER_ID_LEN).collect();
    parse_id(&id, get_name_len(&id)).is_some()
}

/// Returns whether `text` starts with a Matrix link that [`add_matrix_links()`] would find.
pub fn starts_with_matrix_link(text: &str) -> bool {
    parse_link(&text.chars().collect::<Vec<_>>()).is_some()
}

/// Returns where each room address, room ID, user ID, and Matrix link is in `text`, which comes after `prev_char`,
/// along with the URL of a link to that room or user.
fn find_ids(prev_char: Option<char>, text: &[char]) -> Vec<(Range<usize>, String)> {
    let mut ids = Vec::new();
    let mut prev_char = prev_char;
    let mut i = 0;
    while let Some(&c) = text.get(i) {
        let name_len = if matches!(c, '#' | '!' | '@') { get_name_len(&text[i..]) } else { 0 };
        let id = match c {
            // Right after a letter or digit, it's part of a word, like in `C#`, `Look!`, or `git@github.com`.
            _ if prev_char.is_some_and(|c| c.is_ascii_alphanumeric()) => None,
            '#' | '!' | '@' => parse_id(&text[i..], name_len).map(|(len, uri)| (len, uri.to_string())),
            'm' | 'h' => parse_link(&text[i..]),
            _ => None,
        };
        // If this isn't an ID, then nothing else in its name is one either.
        let len = id.as_ref().map_or(1 + name_len, |(len, _)| *len);
        if let Some((len, url)) = id {
            ids.push((i..i + len, url));
        }
        i += len;
        prev_char = Some(text[i - 1]);
    }
    ids
}

/// Returns the length of the Matrix link that `text` starts with and its full URL, or `None` if it doesn't start with one.
///
/// It can be a `matrix:` link, like `matrix:r/robrix:matrix.org`, or a matrix.to link, with or without its `https://`,
/// like `https://matrix.to/#/#robrix:matrix.org`.
fn parse_link(text: &[char]) -> Option<(usize, String)> {
    let starts_with = |prefix: &str| prefix.chars().eq(text.iter().take(prefix.len()).copied());
    let missing_start = if starts_with("matrix:") || starts_with("https://matrix.to/#/") {
        ""
    } else if starts_with("matrix.to/#/") {
        "https://"
    } else {
        return None;
    };
    let link: String = text.iter()
        .take(MAX_LINK_LEN)
        .take_while(|c| c.is_ascii_alphanumeric() || LINK_PUNCTUATION.contains(**c))
        .collect();
    // The punctuation at the end of a sentence isn't part of it.
    let link = link.trim_end_matches(|c: char| !c.is_ascii_alphanumeric());
    let url = format!("{missing_start}{link}");
    parse_matrix_link(&url)?;
    Some((link.len(), url))
}

/// Returns the length of what could be the name in the room address, room ID, or user ID that `text` starts with,
/// i.e., what's between its `#`, `!`, or `@` and its `:`.
fn get_name_len(text: &[char]) -> usize {
    text.windows(2)
        .take_while(|chars| match (text[0], chars[1]) {
            // Room IDs and user IDs only have these characters.
            ('!', c) => c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_' | '~'),
            ('@', c) => c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_' | '=' | '/' | '+'),
            // The address of a bridged IRC channel can have the channel's own `#`, e.g., `#_oftc_#matrix:matrix.org`.
            (_, '#') => matches!(chars[0], '#' | '_'),
            // This `#` is part of a URL that was written without its `https://`, e.g., `matrix.to/#/@alice:matrix.org`.
            (_, '/') => chars[0] != '#',
            (_, c) => !c.is_whitespace() && !c.is_control() && !NOT_IN_ADDRESS_NAMES.contains(c),
        })
        .count()
}

/// Returns the length of the room address, room ID, or user ID that `text` starts with and a link to that room or user,
/// or `None` if it doesn't start with one.
///
/// The `name_len` is what [`get_name_len()`] returns for the `text`.
fn parse_id(text: &[char], name_len: usize) -> Option<(usize, MatrixToUri)> {
    let get_id = |len: usize| text[..len].iter().collect::<String>();
    let name_end = 1 + name_len;
    if name_len > 0
        && text.get(name_end) == Some(&':')
        && let Some(server_name_len) = get_server_name_len(&text[name_end + 1..])
    {
        let len = name_end + 1 + server_name_len;
        let uri = match text[0] {
            '#' => RoomAliasId::parse(get_id(len)).ok()?.matrix_to_uri(),
            '@' => UserId::parse(get_id(len)).ok()?.matrix_to_uri(),
            _ => {
                let room_id = RoomId::parse(get_id(len)).ok()?;
                // Our homeserver can only find a room by its ID through a server that's in it, which this one most likely is.
                room_id.matrix_to_uri_via(room_id.server_name())
            }
        };
        return Some((len, uri));
    }
    let hash_len = text[1..].iter().take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')).count();
    if text[0] == '!' && hash_len == ROOM_ID_HASH_LEN {
        let len = 1 + hash_len;
        return Some((len, RoomId::parse(get_id(len)).ok()?.matrix_to_uri()));
    }
    None
}

/// Returns the length of the server name that `text` starts with, or `None` if it doesn't start with one.
///
/// A server name can be any word or number, but we only accept what looks like one in a text,
/// i.e., a domain name, an IPv4 address, or `localhost`, but not the `30` in `#1:30`.
fn get_server_name_len(text: &[char]) -> Option<usize> {
    let host: String = text.iter().take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.')).collect();
    // The period at the end of a sentence isn't part of it.
    let host = host.trim_end_matches(['-', '.']);
    let is_domain_name = host.rsplit_once('.').is_some_and(|(domain, tld)|
        tld.len() > 1 && tld.starts_with(|c: char| c.is_ascii_alphabetic()) && domain.split('.').all(|label| !label.is_empty())
    );
    if !is_domain_name && host != "localhost" && host.parse::<Ipv4Addr>().is_err() {
        return None;
    }
    let port_len = text[host.len()..].strip_prefix(&[':'])
        .map(|text| text.iter().take_while(|c| c.is_ascii_digit()).collect::<String>())
        .filter(|port| port.parse::<u16>().is_ok())
        .map_or(0, |port| 1 + port.len());
    Some(host.len() + port_len)
}
