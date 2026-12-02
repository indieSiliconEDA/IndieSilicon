//! The bridge protocol: JSON lines over TCP on 127.0.0.1.
//!
//! The first line of a connection is `hello` with the session token (the token reaches the
//! macro through the `INDIE_BRIDGE_TOKEN` environment variable, never the command line).
//! Requests carry an `id`; the reply echoes it with `ok` and either result fields or `error`.
//! Events (`selection`, `closed`) have no `id`. The Python reference is
//! `engine/klayout/indie_bridge.py`.

use serde::{Deserialize, Serialize};

pub const PROTOCOL_VERSION: u32 = 1;

/// Unit of the coordinates in a [`BoxArg`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Unit {
    /// Microns (default).
    #[default]
    Um,
    /// Database units of the open layout.
    Dbu,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BoxArg {
    pub x1: f64,
    pub y1: f64,
    pub x2: f64,
    pub y2: f64,
    #[serde(default)]
    pub unit: Unit,
}

impl BoxArg {
    pub fn um(x1: f64, y1: f64, x2: f64, y2: f64) -> Self {
        Self {
            x1,
            y1,
            x2,
            y2,
            unit: Unit::Um,
        }
    }
}

/// A request body; the client adds the `id`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum Command {
    Hello {
        token: String,
    },
    Ping,
    Info,
    Open {
        path: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        lyp: Option<String>,
    },
    Zoom(BoxArg),
    ZoomFit,
    LoadRdb {
        path: String,
    },
    SelectMarker {
        category: String,
        index: u32,
        #[serde(skip_serializing_if = "Option::is_none")]
        rdb: Option<u32>,
    },
    HighlightBox {
        #[serde(flatten)]
        area: BoxArg,
        #[serde(skip_serializing_if = "Option::is_none")]
        color: Option<String>,
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        clear: bool,
    },
    ClearHighlights,
    Screenshot {
        path: String,
        w: u32,
        h: u32,
    },
    Quit,
}

impl Command {
    /// The wire name, for error messages.
    pub fn name(&self) -> String {
        serde_json::to_value(self)
            .ok()
            .and_then(|v| v["cmd"].as_str().map(str::to_string))
            .unwrap_or_default()
    }
}

#[derive(Debug, Serialize)]
pub(crate) struct Request<'a> {
    pub id: u64,
    #[serde(flatten)]
    pub command: &'a Command,
}

/// `[left, bottom, right, top]` in microns.
pub type Rect = [f64; 4];

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct PingInfo {
    pub protocol: u32,
    pub klayout: String,
    pub headless: bool,
    pub has_layout: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct LayoutInfo {
    pub path: String,
    pub top_cell: String,
    pub dbu: f64,
    /// Bounding box of the top cell, microns.
    pub bbox: Rect,
    pub layers: u32,
    /// What the view currently shows, microns.
    pub viewport: Rect,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct Viewport {
    pub viewport: Rect,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct RdbCategory {
    pub id: u32,
    /// Dotted path, e.g. `space.m1`.
    pub path: String,
    #[serde(default)]
    pub description: String,
    /// Items in the category including sub-categories.
    pub count: u32,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct RdbInfo {
    pub index: u32,
    pub name: String,
    pub items: u32,
    pub categories: Vec<RdbCategory>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct MarkerInfo {
    pub category: String,
    pub index: u32,
    /// Items in the category (sub-categories included).
    pub count: u32,
    /// The marker's bounding box, microns.
    #[serde(rename = "box")]
    pub area: Rect,
    pub viewport: Rect,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct HighlightInfo {
    pub highlight: u32,
    pub count: u32,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct ScreenshotInfo {
    pub path: String,
    pub w: u32,
    pub h: u32,
    pub bytes: u64,
}

/// Events pushed by the bridge.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Event {
    /// The user selected shapes in KLayout. `count == 0` means the selection was cleared.
    Selection {
        count: u32,
        #[serde(default)]
        cell: Option<String>,
        /// `"layer/datatype"`, e.g. `"68/20"`.
        #[serde(default)]
        layer: Option<String>,
        #[serde(default)]
        layer_number: Option<i32>,
        #[serde(default)]
        datatype: Option<i32>,
        #[serde(default)]
        layer_name: Option<String>,
        /// Box of the first selected object, microns, top-cell coordinates.
        #[serde(rename = "box", default)]
        area: Option<Rect>,
    },
    /// The layout view was closed or KLayout exited.
    Closed,
}
