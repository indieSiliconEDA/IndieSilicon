//! The commented reference a new `indie.toml` carries (`templates/reference.toml`), and turning a
//! commented sample section back on when a setting is written from the app or the CLI.

/// Every section of indie.toml with sample values, commented out.
pub const REFERENCE: &str = include_str!("../templates/reference.toml");

/// The table a reference block describes: `# [constraints]  # ...` gives `constraints`.
fn header_of(line: &str) -> Option<&str> {
    let rest = commented(line)?.trim_start().strip_prefix('[')?;
    let (name, _) = rest.split_once(']')?;
    Some(name.trim())
}

/// The text after the comment sign of a commented line (`# x` gives `x`), None for other lines.
fn commented(line: &str) -> Option<&str> {
    let rest = line.trim_start().strip_prefix('#')?;
    Some(rest.strip_prefix(' ').unwrap_or(rest))
}

fn has_table(text: &str, table: &str) -> bool {
    let header = format!("[{table}]");
    text.lines().any(|l| l.trim_start().starts_with(&header))
}

/// `manifest` with the reference appended: its intro, then the sample of every section the
/// manifest does not have yet, and for a section it has, the sample keys it does not set.
pub fn with_reference(manifest: &str) -> String {
    let parsed: toml::Table = manifest.parse().unwrap_or_default();
    let mut out = manifest.trim_end().to_string();
    out.push('\n');
    let reference = REFERENCE.replace("\r\n", "\n"); // a CRLF checkout
    for block in reference.split("\n\n") {
        let block = block.trim_matches('\n');
        if block.is_empty() {
            continue;
        }
        let Some(table) = block.lines().next().and_then(header_of) else {
            out.push('\n');
            out.push_str(block);
            out.push('\n');
            continue;
        };
        if !has_table(manifest, table) {
            out.push('\n');
            out.push_str(block);
            out.push('\n');
            continue;
        }
        let live = table
            .split('.')
            .try_fold(&parsed, |t, part| t.get(part).and_then(|v| v.as_table()));
        let more: Vec<&str> = block
            .lines()
            .skip(1)
            .filter(|l| {
                commented(l)
                    .and_then(|r| r.split_once('='))
                    .is_some_and(|(k, _)| live.is_some_and(|t| !t.contains_key(k.trim())))
            })
            .collect();
        if !more.is_empty() {
            out.push_str(&format!(
                "\n# More keys for [{table}] (add them under [{table}] above):\n"
            ));
            out.push_str(&more.join("\n"));
            out.push('\n');
        }
    }
    out
}

/// When `text` has no `[table]` but a commented sample of it, uncomments the sample's header and
/// the lines of `keys`, in place; the other sample lines stay commented. A writer then edits the
/// section where it is. Otherwise returns `text` unchanged.
pub fn uncomment_sample(text: &str, table: &str, keys: &[&str]) -> String {
    if has_table(text, table) {
        return text.to_string();
    }
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let Some(start) = lines.iter().position(|l| header_of(l) == Some(table)) else {
        return text.to_string();
    };
    let mut out: Vec<String> = lines.iter().map(|l| l.to_string()).collect();
    out[start] = uncomment(lines[start]);
    for (i, line) in lines.iter().enumerate().skip(start + 1) {
        // The sample ends at a blank line, a live line or the next commented section.
        let Some(rest) = commented(line) else { break };
        if rest.trim_start().starts_with('[') {
            break;
        }
        if let Some((key, _)) = rest.split_once('=')
            && keys.contains(&key.trim())
        {
            out[i] = uncomment(line);
        }
    }
    out.concat()
}

fn uncomment(line: &str) -> String {
    let indent = &line[..line.len() - line.trim_start().len()];
    format!("{indent}{}", commented(line).unwrap_or(line))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse_manifest;

    const BASE: &str = "[project]\nname = \"x\"\ntop = \"x\"\n\n[sources]\nrtl = [\"rtl/*.v\"]\n";

    #[test]
    fn the_reference_is_all_comments_and_every_sample_section_parses_when_uncommented() {
        let text = with_reference(BASE);
        assert!(text.starts_with(BASE));
        assert_eq!(
            parse_manifest(&text).unwrap(),
            parse_manifest(BASE).unwrap()
        );
        // [sources] is live in BASE, so its sample is not appended a second time.
        assert!(!text.contains("# [sources]"));
        // Its other keys are listed, the ones it sets are not.
        let more = text.split("# More keys for [sources]").nth(1).expect(&text);
        assert!(
            more.contains("# include_dirs") && more.contains("# defines"),
            "{text}"
        );
        assert!(
            !more.lines().take(4).any(|l| l.starts_with("# rtl")),
            "{text}"
        );
        // Uncommenting a whole sample section gives a valid manifest: the samples use real keys.
        for block in REFERENCE.split("\n\n") {
            let Some(table) = block.trim_matches('\n').lines().next().and_then(header_of) else {
                continue;
            };
            let live: String = block
                .lines()
                .filter(|l| commented(l).is_some_and(|r| !r.starts_with('(')))
                .map(|l| uncomment(l) + "\n")
                .collect();
            let base = if table == "sources" {
                "[project]\nname = \"x\"\ntop = \"x\"\n"
            } else {
                BASE
            };
            let full = format!("{base}\n{live}");
            parse_manifest(&full).unwrap_or_else(|e| panic!("[{table}]: {e}\n{full}"));
        }
    }

    #[test]
    fn uncommenting_turns_on_the_header_and_the_written_keys_only() {
        let text = with_reference(BASE);
        let out = uncomment_sample(&text, "constraints", &["clock_port", "clock_period_ns"]);
        assert!(out.contains("\n[constraints]"), "{out}");
        assert!(out.contains("\nclock_port = \"clk\""));
        assert!(out.contains("\nclock_period_ns = 10.0"));
        assert!(out.contains("\n# io_delay_fraction = 0.2"));
        assert!(out.contains("\n# [pdk]"), "other samples stay commented");
        assert!(parse_manifest(&out).unwrap().constraints.is_some());
        // Once live, nothing more is uncommented; without a sample, nothing changes.
        assert_eq!(
            uncomment_sample(&out, "constraints", &["io_delay_fraction"]),
            out
        );
        assert_eq!(uncomment_sample(BASE, "pdk", &["name"]), BASE);
    }

    #[test]
    fn a_nested_table_is_found_by_its_full_name() {
        let text = with_reference(BASE);
        let out = uncomment_sample(&text, "flow.config", &["FP_CORE_UTIL"]);
        assert!(out.contains("\n[flow.config]") && out.contains("\nFP_CORE_UTIL = 50"));
        assert!(out.contains("\n# [flow]\n"), "{out}");
        assert!(out.contains("\n# FP_SIZING"));
        parse_manifest(&out).unwrap();
    }
}
