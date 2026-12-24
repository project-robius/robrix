//! Keeps the user's place in a timeline when the messages that they're looking at get dropped from it.
//!
//! If lots of messages come in at once, e.g., after a phone was locked for a while, the homeserver only sends us
//! the newest ones. The SDK then drops all older messages from the timeline, since the ones in between are missing.
//! We can load all of those again, but until we've gotten back to the user's place, the timeline keeps showing
//! the items that it had, and its latest items wait in a [`KeptPlace`].

use std::{sync::Arc, time::Duration};
use hashbrown::{HashMap, HashSet};
use imbl::Vector;
use matrix_sdk_ui::timeline::TimelineItem;
use ruma::EventId;

use crate::home::unread_jumps::counts_as_unread;

/// How many messages we ask for at once while we load back to the user's place.
///
/// Each page is a request of its own, so larger ones get us there faster.
pub(super) const PAGE_SIZE: u16 = 100;

/// How many items we load before we wait for the user to reach the end of the ones that they still see.
///
/// Until then, they might not even want to see any newer messages, so we don't load thousands of them.
const MAX_ITEMS_LOADED_AHEAD: usize = 1000;

/// The latest items of a timeline, which we don't show yet because the user would lose their place.
#[derive(Default)]
pub(super) struct KeptPlace {
    pub latest_items: Vector<Arc<TimelineItem>>,
    /// How many of those are messages from somebody else that the timeline doesn't show yet.
    pub num_new_messages: usize,
    /// How many times in a row we failed to load more of them.
    pub num_failures: u32,
    /// Whether to show them now anyway, because the user is going there or because there's nothing left to load.
    pub is_over: bool,
}

impl KeptPlace {
    /// Sets the timeline's latest items, given the ones that it still shows.
    pub fn set_latest_items(&mut self, latest_items: Vector<Arc<TimelineItem>>, shown_items: &Vector<Arc<TimelineItem>>) {
        let shown_event_ids = event_ids(shown_items);
        self.num_new_messages = latest_items.iter()
            .filter_map(|item| item.as_event())
            .filter(|event| counts_as_unread(event) && event.event_id().is_some_and(|event_id| !shown_event_ids.contains(event_id)))
            .count();
        self.latest_items = latest_items;
    }

    /// Returns the latest version of each of the given `shown_items`, or `None` if none of them changed.
    ///
    /// The timeline has that version if it already loaded an item again. Otherwise, it's one of the `dropped_items`.
    pub fn latest_versions(
        &self,
        shown_items: &Vector<Arc<TimelineItem>>,
        dropped_items: &Vector<Arc<TimelineItem>>,
    ) -> Option<Vector<Arc<TimelineItem>>> {
        let latest_versions: HashMap<_, _> = dropped_items.iter().chain(&self.latest_items)
            .filter_map(|item| Some((item.as_event()?.event_id()?, item)))
            .collect();
        let items: Vector<_> = shown_items.iter()
            .filter_map(|shown| match shown.as_event().map(|event| event.event_id()) {
                Some(Some(event_id)) => Some(latest_versions.get(event_id).copied().unwrap_or(shown)),
                // An unsent message stays in the timeline, unless the user cancels it.
                Some(None) => self.latest_items.iter().rfind(|latest| latest.unique_id() == shown.unique_id()),
                None => Some(shown),
            })
            .cloned()
            .collect();
        let has_changed = items.len() != shown_items.len()
            || items.iter().zip(shown_items).any(|(latest, shown)| !Arc::ptr_eq(latest, shown));
        has_changed.then_some(items)
    }

    /// Returns whether to load more items, where `is_end_visible` is whether the user sees the end of the ones that we still show.
    pub fn should_load_more(&self, is_end_visible: bool) -> bool {
        is_end_visible || self.latest_items.len() < MAX_ITEMS_LOADED_AHEAD
    }

    /// Returns whether read receipts wait until the timeline has the user's place again.
    ///
    /// The SDK can't tell where a message is that it dropped from the timeline. But once we've stopped loading more items,
    /// it could take forever until that one is back, so then it's up to the homeserver to figure that out.
    pub fn holds_read_receipts(&self) -> bool {
        self.should_load_more(false)
    }

    /// Returns how long to wait before we try again, which doubles with each failure in a row.
    pub fn retry_delay(&self, first_delay: Duration) -> Duration {
        first_delay * 2_u32.pow(self.num_failures.saturating_sub(1).min(4))
    }
}

/// Returns whether `new_items` go back to the user's place, which is at the index `place` of the `old_items`.
pub(super) fn goes_back_to_place(old_items: &Vector<Arc<TimelineItem>>, new_items: &Vector<Arc<TimelineItem>>, place: usize) -> bool {
    if new_items.front().is_some_and(|item| item.is_timeline_start()) {
        return true;
    }
    // The message there may be gone for good, e.g., because the user blocked its sender, so an older one will do too.
    let new_event_ids = event_ids(new_items);
    old_items.iter().take(place + 1).rev()
        .filter_map(|item| item.as_event()?.event_id())
        .any(|event_id| new_event_ids.contains(event_id))
}

fn event_ids(items: &Vector<Arc<TimelineItem>>) -> HashSet<&EventId> {
    items.iter().filter_map(|item| item.as_event()?.event_id()).collect()
}
