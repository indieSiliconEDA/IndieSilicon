//! BM25 over chunks, and the on-disk cache of the docs part of the index.

use std::collections::HashMap;
use std::path::Path;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::Chunk;
use super::text::{chunk_markdown, tokenize};

mod embedded {
    include!(concat!(env!("OUT_DIR"), "/docs_embed.rs"));
}

/// Bump when chunking or tokenizing changes, so old caches are rebuilt.
const INDEX_VERSION: &str = "guide-index-1";
const K1: f32 = 1.2;
const B: f32 = 0.75;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Doc {
    chunk: Chunk,
    tf: HashMap<String, u32>,
    len: u32,
}

impl Doc {
    pub fn new(chunk: Chunk) -> Self {
        // The heading counts double and the page path once: "tutorials/01-first-simulation"
        // should match "first simulation" even when the body says "run indie sim".
        let text = format!(
            "{h} {h} {p} {t}",
            h = chunk.heading,
            p = chunk.source,
            t = chunk.text
        );
        let mut tf = HashMap::new();
        let mut len = 0;
        for t in tokenize(&text) {
            *tf.entry(t).or_insert(0) += 1;
            len += 1;
        }
        Doc { chunk, tf, len }
    }
}

pub struct Index {
    docs: Vec<Doc>,
    df: HashMap<String, u32>,
    avg_len: f32,
}

impl Index {
    pub fn new(docs: Vec<Doc>) -> Self {
        let mut df: HashMap<String, u32> = HashMap::new();
        for d in &docs {
            for t in d.tf.keys() {
                *df.entry(t.clone()).or_insert(0) += 1;
            }
        }
        let avg_len = docs.iter().map(|d| d.len as f32).sum::<f32>() / docs.len().max(1) as f32;
        Index { docs, df, avg_len }
    }

    pub fn len(&self) -> usize {
        self.docs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.docs.is_empty()
    }

    /// Every `path#anchor` a chunk can be cited by (the evaluation checks citations against it).
    pub fn targets(&self) -> impl Iterator<Item = &str> {
        self.docs.iter().map(|d| d.chunk.url_or_path.as_str())
    }

    /// The `top` best chunks with a positive score, best first; ties keep corpus order.
    pub fn search(&self, query: &str, top: usize) -> Vec<Chunk> {
        let mut terms = tokenize(query);
        terms.sort();
        terms.dedup();
        let n = self.docs.len() as f32;
        let mut scored: Vec<(f32, usize)> = Vec::new();
        for (i, d) in self.docs.iter().enumerate() {
            let mut score = 0.0;
            for t in &terms {
                let Some(&f) = d.tf.get(t) else { continue };
                let df = self.df[t] as f32;
                let idf = ((n - df + 0.5) / (df + 0.5) + 1.0).ln();
                let f = f as f32;
                score +=
                    idf * f * (K1 + 1.0) / (f + K1 * (1.0 - B + B * d.len as f32 / self.avg_len));
            }
            if score > 0.0 {
                scored.push((score, i));
            }
        }
        scored.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        scored
            .into_iter()
            .take(top)
            .map(|(s, i)| Chunk {
                score: s,
                ..self.docs[i].chunk.clone()
            })
            .collect()
    }
}

/// Hash of everything the docs index is built from.
pub fn docs_hash() -> String {
    let mut h = Sha256::new();
    h.update(INDEX_VERSION);
    for (p, c) in embedded::DOCS {
        h.update(p);
        h.update([0]);
        h.update(c);
        h.update([0]);
    }
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

pub fn build_docs() -> Vec<Doc> {
    embedded::DOCS
        .iter()
        .flat_map(|(p, md)| chunk_markdown(p, md))
        .map(Doc::new)
        .collect()
}

#[derive(Serialize, Deserialize)]
struct Cache {
    hash: String,
    docs: Vec<Doc>,
}

/// The docs part of the index. With a cache path: read it when its hash matches the embedded
/// docs, otherwise rebuild and rewrite it (a failed write is ignored: the cache is optional).
/// The bool is true when the cache was used.
pub fn load_docs(cache: Option<&Path>, force_rebuild: bool) -> (Vec<Doc>, bool) {
    let hash = docs_hash();
    let Some(p) = cache else {
        return (build_docs(), false);
    };
    if !force_rebuild
        && let Ok(bytes) = std::fs::read(p)
        && let Ok(c) = serde_json::from_slice::<Cache>(&bytes)
        && c.hash == hash
    {
        return (c.docs, true);
    }
    let c = Cache {
        hash,
        docs: build_docs(),
    };
    if let Some(dir) = p.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(json) = serde_json::to_vec(&c) {
        let _ = std::fs::write(p, json);
    }
    (c.docs, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chunk(source: &str, heading: &str, text: &str) -> Chunk {
        Chunk {
            text: text.into(),
            source: source.into(),
            heading: heading.into(),
            url_or_path: format!("{source}#{heading}"),
            score: 0.0,
        }
    }

    fn tiny() -> Index {
        Index::new(
            [
                chunk("a.md", "Simulation", "run the testbench with the simulator"),
                chunk("b.md", "Synthesis", "yosys maps the design to gates"),
                chunk(
                    "c.md",
                    "Signoff",
                    "NOT READY means a check failed or did not run",
                ),
            ]
            .into_iter()
            .map(Doc::new)
            .collect(),
        )
    }

    #[test]
    fn ranks_the_matching_chunk_first_and_ignores_unrelated_queries() {
        let i = tiny();
        let r = i.search("how do I run simulations", 3);
        assert_eq!(r[0].source, "a.md");
        assert!(r[0].score > 0.0);
        assert_eq!(i.search("why is signoff NOT READY", 1)[0].source, "c.md");
        assert!(i.search("zebra", 3).is_empty());
        assert_eq!(i.search("synthesis", 5).len(), 1);
    }

    #[test]
    fn real_docs_are_embedded_and_cache_follows_the_hash() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("g/index.json");
        let (d1, cached) = load_docs(Some(&p), false);
        assert!(!cached && d1.len() > 100);
        let (d2, cached) = load_docs(Some(&p), false);
        assert!(cached && d2.len() == d1.len());
        // A cache written for other docs is not trusted.
        let stale = serde_json::to_vec(&Cache {
            hash: "old".into(),
            docs: vec![],
        })
        .unwrap();
        std::fs::write(&p, stale).unwrap();
        let (d3, cached) = load_docs(Some(&p), false);
        assert!(!cached && d3.len() == d1.len());
        assert!(
            load_docs(Some(&p), false).1,
            "rewritten with the current hash"
        );
        assert!(
            !load_docs(Some(&p), true).1,
            "forced rebuild ignores the cache"
        );
    }
}
