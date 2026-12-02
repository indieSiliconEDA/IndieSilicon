//! Shuttle info (deadlines, prices, links). A JSON feed can be configured; the bundled copy
//! is the fallback. Fetching it is a plain GET: no project data, no user identity, a generic
//! client name and a short timeout (see `tools::http_get`). Nothing is submitted anywhere.

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};

const BUNDLED: &str = include_str!("../data/shuttles.json");
pub const SCHEMA: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Feed {
    pub schema: u32,
    /// `YYYY-MM-DD`, shown next to the data.
    pub last_updated: String,
    pub shuttles: Vec<ShuttleInfo>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShuttleInfo {
    pub id: String,
    pub name: String,
    pub url: String,
    pub submit_url: String,
    pub runs: Vec<RunInfo>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunInfo {
    pub name: String,
    pub pdk: Option<String>,
    pub deadline: Option<String>,
    pub price: Option<String>,
    pub link: Option<String>,
    /// False when the value was not read from a primary page: verify before relying on it.
    pub confirmed: bool,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Loaded {
    pub feed: Feed,
    /// `bundled` or the feed URL.
    pub source: String,
    /// Why the configured feed was not used.
    pub warning: Option<String>,
}

impl Loaded {
    pub fn for_shuttle(&self, id: &str) -> Option<&ShuttleInfo> {
        self.feed.shuttles.iter().find(|s| s.id == id)
    }
}

pub fn bundled() -> Feed {
    parse(BUNDLED.as_bytes()).expect("bundled shuttle data is valid (tested)")
}

pub fn parse(bytes: &[u8]) -> Result<Feed> {
    let feed: Feed = serde_json::from_slice(bytes)?;
    if feed.schema != SCHEMA {
        bail!(
            "feed schema {} is not supported (expected {SCHEMA})",
            feed.schema
        );
    }
    Ok(feed)
}

/// Uses the feed when `url` is set and it loads and parses; the bundled data otherwise. Only
/// `https` feeds are fetched.
pub fn load(url: Option<&str>, get: &dyn Fn(&str) -> Result<Vec<u8>>) -> Loaded {
    let Some(url) = url else {
        return Loaded {
            feed: bundled(),
            source: "bundled".into(),
            warning: None,
        };
    };
    let fetched = if url.starts_with("https://") {
        get(url).and_then(|b| parse(&b))
    } else {
        Err(anyhow::anyhow!("the feed URL must start with https://"))
    };
    match fetched {
        Ok(feed) => Loaded {
            feed,
            source: url.into(),
            warning: None,
        },
        Err(e) => Loaded {
            feed: bundled(),
            source: "bundled".into(),
            warning: Some(format!(
                "could not use the shuttle info feed {url}: {e:#}; showing the bundled data"
            )),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_data_parses_and_covers_every_shuttle() {
        let f = bundled();
        assert_eq!(f.last_updated.len(), 10);
        for id in ["tinytapeout", "waferspace-gf180", "ihp"] {
            assert!(f.shuttles.iter().any(|s| s.id == id), "{id}");
        }
        // A date nobody confirmed is not presented as confirmed.
        for s in &f.shuttles {
            for r in &s.runs {
                assert!(r.confirmed || r.deadline.is_none(), "{}", r.name);
            }
        }
    }

    #[test]
    fn a_working_feed_wins_and_a_broken_one_falls_back() {
        let mut feed = bundled();
        feed.last_updated = "2030-01-01".into();
        let json = serde_json::to_vec(&feed).unwrap();
        let ok = load(Some("https://example.org/f.json"), &|_| Ok(json.clone()));
        assert_eq!(ok.feed.last_updated, "2030-01-01");
        assert_eq!(ok.source, "https://example.org/f.json");

        for (url, get) in [
            (
                "https://example.org/f.json",
                Box::new(|_: &str| Err(anyhow::anyhow!("timeout")))
                    as Box<dyn Fn(&str) -> Result<Vec<u8>>>,
            ),
            (
                "https://example.org/f.json",
                Box::new(|_: &str| Ok(b"not json".to_vec())),
            ),
            (
                "https://example.org/f.json",
                Box::new(
                    |_: &str| Ok(br#"{"schema":9,"last_updated":"x","shuttles":[]}"#.to_vec()),
                ),
            ),
            (
                "http://example.org/f.json",
                Box::new(|_: &str| panic!("must not fetch over http")),
            ),
        ] {
            let l = load(Some(url), &*get);
            assert_eq!(l.source, "bundled");
            assert!(l.warning.is_some());
            assert_eq!(l.feed, bundled());
        }
        assert!(
            load(None, &|_| panic!("no URL, no request"))
                .warning
                .is_none()
        );
    }
}
