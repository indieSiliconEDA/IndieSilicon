//! Finding [`ProposedEdit`]s in a tool result's structured `data`.

use indie_toolhost::ProposedEdit;
use serde_json::Value;

/// Accepts a single edit object, an array of edits, or either one under an `edit` / `edits`
/// key. Anything that doesn't deserialize as a [`ProposedEdit`] is ignored.
pub fn extract_proposed_edits(data: &Value) -> Vec<ProposedEdit> {
    fn one(v: &Value) -> Option<ProposedEdit> {
        serde_json::from_value(v.clone()).ok()
    }
    match data {
        Value::Array(items) => items.iter().filter_map(one).collect(),
        Value::Object(map) => {
            if let Some(e) = one(data) {
                return vec![e];
            }
            ["edits", "edit"]
                .iter()
                .filter_map(|k| map.get(*k))
                .flat_map(extract_proposed_edits)
                .collect()
        }
        _ => Vec::new(),
    }
}

/// Keeps only the newest proposal per path. Two proposals for one file are both based on the
/// same original, so applying the second after the first would be refused as stale.
pub fn latest_per_path(edits: Vec<ProposedEdit>) -> Vec<ProposedEdit> {
    let mut out: Vec<ProposedEdit> = Vec::new();
    for e in edits {
        if let Some(slot) = out.iter_mut().find(|o| o.path == e.path) {
            *slot = e;
        } else {
            out.push(e);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn edit(path: &str, content: &str) -> Value {
        json!({"path": path, "original_sha256": null, "new_content": content,
               "unified_diff": "d", "rationale": "r"})
    }

    #[test]
    fn finds_edits_in_every_supported_shape() {
        assert_eq!(extract_proposed_edits(&edit("a.v", "x")).len(), 1);
        assert_eq!(
            extract_proposed_edits(&json!([edit("a.v", "x"), edit("b.v", "y")])).len(),
            2
        );
        assert_eq!(
            extract_proposed_edits(&json!({"edit": edit("a.v", "x")})).len(),
            1
        );
        assert_eq!(
            extract_proposed_edits(&json!({"edits": [edit("a.v", "x")], "other": 1})).len(),
            1
        );
        assert!(extract_proposed_edits(&json!({"summary": "no edits"})).is_empty());
        assert!(extract_proposed_edits(&json!("text")).is_empty());
    }

    #[test]
    fn keeps_the_newest_proposal_per_path() {
        let all = extract_proposed_edits(&json!([
            edit("a.v", "first"),
            edit("b.v", "b"),
            edit("a.v", "second")
        ]));
        let kept = latest_per_path(all);
        assert_eq!(kept.len(), 2);
        assert_eq!(kept[0].new_content, "second");
    }
}
