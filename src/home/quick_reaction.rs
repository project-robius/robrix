//! `QuickReaction`, the reaction that double-tapping a message toggles on it.
//!
//! Users choose it in the App Settings, where they also choose what double-tapping a message does.

use serde::{Deserialize, Serialize};
use crate::home::event_reaction_list::get_typed_reaction;

/// The reaction that double-tapping a message toggles on it, 👍 by default.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct QuickReaction(String);

impl Default for QuickReaction {
    fn default() -> Self {
        Self("👍".into())
    }
}

impl QuickReaction {
    /// See [`get_typed_reaction()`].
    pub fn from_typed_text(text: &str) -> Option<Self> {
        get_typed_reaction(text).map(Self)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}
