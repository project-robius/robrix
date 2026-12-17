//! Serde for the saved dock state, since makepad's `DockItem` and `LiveId` don't derive it.
//! The format is the same one makepad's old `serde` feature wrote, so app state saved before still loads.

use std::{collections::HashMap, hash::BuildHasher};
use makepad_widgets::*;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

#[derive(Serialize, Deserialize)]
enum SavedSplitterAxis {
    Horizontal,
    Vertical,
}

#[derive(Serialize, Deserialize)]
enum SavedSplitterAlign {
    FromA(f64),
    FromB(f64),
    Weighted(f64),
}

#[derive(Serialize, Deserialize)]
enum SavedDockItem {
    Splitter {
        axis: SavedSplitterAxis,
        align: SavedSplitterAlign,
        a: u64,
        b: u64,
    },
    Tabs {
        tabs: Vec<u64>,
        selected: usize,
        closable: bool,
        #[serde(default)]
        hide_tab_bar: bool,
    },
    Tab {
        name: String,
        template: u64,
        kind: u64,
    },
}

impl From<&DockItem> for SavedDockItem {
    fn from(item: &DockItem) -> Self {
        match item {
            DockItem::Splitter { axis, align, a, b } => SavedDockItem::Splitter {
                axis: match axis {
                    SplitterAxis::Horizontal => SavedSplitterAxis::Horizontal,
                    SplitterAxis::Vertical => SavedSplitterAxis::Vertical,
                },
                align: match *align {
                    SplitterAlign::FromA(v) => SavedSplitterAlign::FromA(v),
                    SplitterAlign::FromB(v) => SavedSplitterAlign::FromB(v),
                    SplitterAlign::Weighted(v) => SavedSplitterAlign::Weighted(v),
                },
                a: a.0,
                b: b.0,
            },
            DockItem::Tabs { tabs, selected, closable, hide_tab_bar } => SavedDockItem::Tabs {
                tabs: tabs.iter().map(|id| id.0).collect(),
                selected: *selected,
                closable: *closable,
                hide_tab_bar: *hide_tab_bar,
            },
            DockItem::Tab { name, template, kind } => SavedDockItem::Tab {
                name: name.clone(),
                template: template.0,
                kind: kind.0,
            },
        }
    }
}

impl From<SavedDockItem> for DockItem {
    fn from(item: SavedDockItem) -> Self {
        match item {
            SavedDockItem::Splitter { axis, align, a, b } => DockItem::Splitter {
                axis: match axis {
                    SavedSplitterAxis::Horizontal => SplitterAxis::Horizontal,
                    SavedSplitterAxis::Vertical => SplitterAxis::Vertical,
                },
                align: match align {
                    SavedSplitterAlign::FromA(v) => SplitterAlign::FromA(v),
                    SavedSplitterAlign::FromB(v) => SplitterAlign::FromB(v),
                    SavedSplitterAlign::Weighted(v) => SplitterAlign::Weighted(v),
                },
                a: LiveId(a),
                b: LiveId(b),
            },
            SavedDockItem::Tabs { tabs, selected, closable, hide_tab_bar } => DockItem::Tabs {
                tabs: tabs.into_iter().map(LiveId).collect(),
                selected,
                closable,
                hide_tab_bar,
            },
            SavedDockItem::Tab { name, template, kind } => DockItem::Tab {
                name,
                template: LiveId(template),
                kind: LiveId(kind),
            },
        }
    }
}

/// For a `HashMap<LiveId, DockItem>` field, with `#[serde(with = "...")]`.
pub mod dock_items {
    use super::*;

    pub fn serialize<S: Serializer>(items: &HashMap<LiveId, DockItem>, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_map(items.iter().map(|(id, item)| (id.0, SavedDockItem::from(item))))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<HashMap<LiveId, DockItem>, D::Error> {
        Ok(HashMap::<u64, SavedDockItem>::deserialize(deserializer)?
            .into_iter()
            .map(|(id, item)| (LiveId(id), item.into()))
            .collect())
    }
}

/// For any map keyed by `LiveId`, with `#[serde(with = "...")]`.
pub mod live_id_map {
    use super::*;

    pub fn serialize<S: Serializer, V: Serialize, H>(map: &HashMap<LiveId, V, H>, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_map(map.iter().map(|(id, value)| (id.0, value)))
    }

    pub fn deserialize<'de, D, V, H>(deserializer: D) -> Result<HashMap<LiveId, V, H>, D::Error>
    where
        D: Deserializer<'de>,
        V: Deserialize<'de>,
        H: BuildHasher + Default,
    {
        Ok(HashMap::<u64, V>::deserialize(deserializer)?
            .into_iter()
            .map(|(id, value)| (LiveId(id), value))
            .collect())
    }
}
