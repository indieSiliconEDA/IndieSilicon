//! Tokenizer, stemmer and the Markdown chunker. Deterministic and dependency-free.

use super::Chunk;

/// Function words only. "not", "from" and "to" stay: they decide "NOT READY" and `--from`.
const STOPWORDS: &[&str] = &[
    "a", "an", "the", "is", "are", "was", "be", "do", "does", "did", "how", "i", "my", "me", "we",
    "you", "it", "of", "on", "in", "at", "for", "with", "and", "or", "this", "that", "what", "why",
    "which", "can", "should", "when", "where", "there", "your", "if", "as", "by", "so",
];

/// Lowercased alphanumeric words without stopwords, stemmed.
pub fn tokenize(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() > 1)
        .map(str::to_lowercase)
        .filter(|w| !STOPWORDS.contains(&w.as_str()))
        .map(|w| stem(&w))
        .collect()
}

/// A tiny suffix stripper (plural, -ing, -ed, -ion, final -e). Only has to map the query and
/// the docs to the same stem; it is not linguistically correct ("timing" and "time" meet at "tim").
pub fn stem(w: &str) -> String {
    let mut s = w.to_string();
    if s.len() > 4 && s.ends_with("ies") {
        s.truncate(s.len() - 3);
        s.push('y');
    } else if s.len() > 3 && s.ends_with('s') && !["ss", "us", "is"].iter().any(|e| s.ends_with(e))
    {
        s.pop();
    }
    for suf in ["ing", "ed"] {
        if s.len() >= suf.len() + 3 && s.ends_with(suf) {
            s.truncate(s.len() - suf.len());
            let b = s.as_bytes();
            if b.len() > 3
                && b[b.len() - 1] == b[b.len() - 2]
                && !b"aeioulsz".contains(&b[b.len() - 1])
            {
                s.pop();
            }
            break;
        }
    }
    if s.len() > 5 && s.ends_with("ion") {
        s.truncate(s.len() - 3);
    }
    if s.len() > 4 && s.ends_with('e') {
        s.pop();
    }
    s
}

/// mdBook's heading anchor: lowercase, spaces to `-`, everything but alphanumerics, `-` and `_` dropped.
fn slug(heading: &str) -> String {
    heading
        .chars()
        .filter_map(|c| match c {
            c if c.is_alphanumeric() => Some(c.to_lowercase().next().unwrap_or(c)),
            '-' | '_' => Some(c),
            c if c.is_whitespace() => Some('-'),
            _ => None,
        })
        .collect()
}

/// Longest chunk body. Longer sections split at line boundaries (same heading and anchor).
const MAX_CHUNK_CHARS: usize = 1500;

/// One chunk per Markdown heading section of `md`, found at `path` (relative to `site/src`).
/// `#` lines inside code fences are not headings.
pub fn chunk_markdown(path: &str, md: &str) -> Vec<Chunk> {
    let mut out = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    let mut heading = String::new();
    let mut anchor = String::new();
    let mut body = String::new();
    let mut fence = false;
    let flush = |out: &mut Vec<Chunk>, heading: &str, anchor: &str, body: &mut String| {
        let mut part = String::new();
        let mut push = |part: &mut String| {
            if !part.trim().is_empty() {
                out.push(Chunk {
                    text: part.trim().to_string(),
                    source: path.to_string(),
                    heading: heading.to_string(),
                    url_or_path: if anchor.is_empty() {
                        path.to_string()
                    } else {
                        format!("{path}#{anchor}")
                    },
                    score: 0.0,
                });
            }
            part.clear();
        };
        for line in body.lines() {
            if part.len() + line.len() > MAX_CHUNK_CHARS && !part.is_empty() {
                push(&mut part);
            }
            part.push_str(line);
            part.push('\n');
        }
        push(&mut part);
        body.clear();
    };
    for line in md.lines() {
        if line.trim_start().starts_with("```") {
            fence = !fence;
        }
        let level = line.bytes().take_while(|&b| b == b'#').count();
        if !fence && (1..=6).contains(&level) && line[level..].starts_with(' ') {
            flush(&mut out, &heading, &anchor, &mut body);
            heading = line[level..].trim().replace('`', "");
            let mut a = slug(&heading);
            let n = seen.iter().filter(|s| **s == a).count();
            seen.push(a.clone());
            if n > 0 {
                a = format!("{a}-{n}");
            }
            anchor = a;
        } else {
            body.push_str(line);
            body.push('\n');
        }
    }
    flush(&mut out, &heading, &anchor, &mut body);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokenizer_drops_stopwords_and_stems() {
        assert_eq!(tokenize("How do I run a simulation?"), ["run", "simulat"]);
        assert_eq!(
            tokenize("Simulating, simulated and simulate"),
            ["simulat"; 3]
        );
        // "not" and "from" are content words here.
        assert_eq!(tokenize("signoff NOT READY"), ["signoff", "not", "ready"]);
        assert_eq!(tokenize("indie flow --from"), ["indi", "flow", "from"]);
        assert_eq!(tokenize("running runs"), ["run", "run"]);
        assert_eq!(
            tokenize("policies synthesis pass"),
            ["policy", "synthesis", "pass"]
        );
    }

    #[test]
    fn chunks_follow_headings_with_mdbook_anchors() {
        let md = "# Title\nintro\n\n## `indie sim`\nruns it\n```sh\n# not a heading\n```\n\n## Dup\na\n## Dup\nb\n";
        let c = chunk_markdown("reference/x.md", md);
        let anchors: Vec<_> = c.iter().map(|c| c.url_or_path.as_str()).collect();
        assert_eq!(
            anchors,
            [
                "reference/x.md#title",
                "reference/x.md#indie-sim",
                "reference/x.md#dup",
                "reference/x.md#dup-1"
            ]
        );
        assert_eq!(c[1].heading, "indie sim");
        assert!(c[1].text.contains("# not a heading"));
    }

    #[test]
    fn long_sections_split_at_line_boundaries() {
        let md = format!("# T\n{}", "word word word\n".repeat(400));
        let c = chunk_markdown("a.md", &md);
        assert!(c.len() > 3);
        assert!(
            c.iter()
                .all(|c| c.text.len() <= MAX_CHUNK_CHARS && c.heading == "T")
        );
    }
}
