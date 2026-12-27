//! Finds the room addresses and room IDs that someone wrote in a text without making them links,
//! like `#robrix:matrix.org`, and makes them links to those rooms, which `MessageHtml` shows as pills.

use std::{net::Ipv4Addr, ops::Range};

use matrix_sdk::ruma::{MatrixToUri, RoomAliasId, RoomId};

use crate::utils::wrap_html_text;

/// The elements that we don't link rooms in: other links, and code, which has to stay as it was written.
const ELEMENTS_WITHOUT_ROOM_LINKS: [&str; 3] = ["a", "code", "pre"];

/// The characters that we don't take as part of an address's name. Almost any character can be in one,
/// but these are much more likely to be from the text around it. ruma also doesn't escape a `%` in links.
const NOT_IN_ADDRESS_NAMES: &str = ":%,;\"`|\\<>()[]{}，；：、。！？“”（）《》「」【】";

/// The length of a newer room ID (since room version 12), which is only a hash with no server name, without its `!`.
const ROOM_ID_HASH_LEN: usize = 43;

/// Returns the given HTML with a link around each bare room address and room ID in its text, or `None` if it has none.
pub fn link_rooms(html: &str) -> Option<String> {
    if !html.contains(['#', '!']) {
        return None;
    }
    wrap_html_text(html, &ELEMENTS_WITHOUT_ROOM_LINKS, "</a>", |prev_char, text| {
        find_rooms(prev_char, text).into_iter()
            .map(|(room, uri)| (room, format!("<a href=\"{}\">", htmlize::escape_attribute(uri.to_string())).into()))
            .collect()
    })
}

/// Returns where each room address and room ID is in `text`, which comes after `prev_char`, along with a link to that room.
fn find_rooms(prev_char: Option<char>, text: &[char]) -> Vec<(Range<usize>, MatrixToUri)> {
    let mut rooms = Vec::new();
    let mut prev_char = prev_char;
    let mut i = 0;
    while let Some(&c) = text.get(i) {
        if !matches!(c, '#' | '!') {
            prev_char = Some(c);
            i += 1;
            continue;
        }
        let name_len = get_name_len(&text[i..]);
        // Right after a letter or digit, it's the end of a word, like in `C#` or `Look!`.
        let is_in_word = prev_char.is_some_and(|c| c.is_ascii_alphanumeric());
        let room = if is_in_word { None } else { parse_room(&text[i..], name_len) };
        // If this isn't a room, then nothing else in its name is one either.
        let len = room.as_ref().map_or(1 + name_len, |(len, _)| *len);
        if let Some((len, uri)) = room {
            rooms.push((i..i + len, uri));
        }
        i += len;
        prev_char = Some(text[i - 1]);
    }
    rooms
}

/// Returns the length of what could be the name in the room address or room ID that `text` starts with,
/// i.e., what's between its `#` or `!` and its `:`.
fn get_name_len(text: &[char]) -> usize {
    let is_address = text[0] == '#';
    text.windows(2)
        .take_while(|chars| match chars[1] {
            // Room IDs only have these characters.
            c if !is_address => c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_' | '~'),
            // The address of a bridged IRC channel can have the channel's own `#`, e.g., `#_oftc_#matrix:matrix.org`.
            '#' => matches!(chars[0], '#' | '_'),
            c => !c.is_whitespace() && !c.is_control() && !NOT_IN_ADDRESS_NAMES.contains(c),
        })
        .count()
}

/// Returns the length of the room address or room ID that `text` starts with and a link to that room,
/// or `None` if it doesn't start with one.
///
/// The `name_len` is what [`get_name_len()`] returns for the `text`.
fn parse_room(text: &[char], name_len: usize) -> Option<(usize, MatrixToUri)> {
    let get_id = |len: usize| text[..len].iter().collect::<String>();
    let is_address = text[0] == '#';
    let name_end = 1 + name_len;
    if name_len > 0
        && text.get(name_end) == Some(&':')
        && let Some(server_name_len) = get_server_name_len(&text[name_end + 1..])
    {
        let len = name_end + 1 + server_name_len;
        let uri = if is_address {
            RoomAliasId::parse(get_id(len)).ok()?.matrix_to_uri()
        } else {
            let room_id = RoomId::parse(get_id(len)).ok()?;
            // Our homeserver can only find a room by its ID through a server that's in it, which this one most likely is.
            room_id.matrix_to_uri_via(room_id.server_name())
        };
        return Some((len, uri));
    }
    let hash_len = text[1..].iter().take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')).count();
    if !is_address && hash_len == ROOM_ID_HASH_LEN {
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
