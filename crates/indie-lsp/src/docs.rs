//! Open-document tracking, so a restarted server can be told what the editor has open.

use std::collections::BTreeMap;

use serde_json::{Value, json};

#[derive(Debug, Clone, PartialEq)]
pub struct OpenDoc {
    pub language_id: String,
    pub version: i64,
    pub text: String,
}

/// The documents the client has open, keyed by the URI as the client wrote it.
#[derive(Debug, Default)]
pub struct OpenDocs {
    docs: BTreeMap<String, OpenDoc>,
}

impl OpenDocs {
    /// Updates from a client notification. Other messages are ignored.
    pub fn observe(&mut self, msg: &Value) {
        let Some(method) = msg.get("method").and_then(Value::as_str) else {
            return;
        };
        let params = &msg["params"];
        let td = &params["textDocument"];
        let Some(uri) = td.get("uri").and_then(Value::as_str) else {
            return;
        };
        match method {
            "textDocument/didOpen" => {
                self.docs.insert(
                    uri.to_string(),
                    OpenDoc {
                        language_id: td["languageId"].as_str().unwrap_or("systemverilog").into(),
                        version: td["version"].as_i64().unwrap_or(0),
                        text: td["text"].as_str().unwrap_or("").into(),
                    },
                );
            }
            "textDocument/didChange" => {
                if let Some(doc) = self.docs.get_mut(uri) {
                    for change in params["contentChanges"].as_array().into_iter().flatten() {
                        let new_text = change["text"].as_str().unwrap_or("");
                        match change.get("range").filter(|r| r.is_object()) {
                            Some(range) => apply_edit(&mut doc.text, range, new_text),
                            None => doc.text = new_text.to_string(),
                        }
                    }
                    if let Some(v) = td["version"].as_i64() {
                        doc.version = v;
                    }
                }
            }
            "textDocument/didClose" => {
                self.docs.remove(uri);
            }
            _ => {}
        }
    }

    pub fn get(&self, uri: &str) -> Option<&OpenDoc> {
        self.docs.get(uri)
    }

    pub fn len(&self) -> usize {
        self.docs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.docs.is_empty()
    }

    /// `didOpen` notifications for everything open now, in URI order.
    pub fn did_open_messages(&self) -> Vec<Value> {
        self.docs
            .iter()
            .map(|(uri, d)| {
                json!({"jsonrpc": "2.0", "method": "textDocument/didOpen", "params": {
                    "textDocument": {
                        "uri": uri, "languageId": d.language_id,
                        "version": d.version, "text": d.text}}})
            })
            .collect()
    }
}

/// Applies one incremental change. Positions are UTF-16 code units, as in the protocol.
fn apply_edit(text: &mut String, range: &Value, new_text: &str) {
    let start = offset(text, &range["start"]);
    let end = offset(text, &range["end"]).max(start);
    text.replace_range(start..end, new_text);
}

/// Byte offset of an LSP position, clamped to the line and to the document.
fn offset(text: &str, pos: &Value) -> usize {
    let line = pos["line"].as_u64().unwrap_or(0) as usize;
    let character = pos["character"].as_u64().unwrap_or(0) as usize;
    let mut line_start = 0;
    for _ in 0..line {
        match text[line_start..].find('\n') {
            Some(i) => line_start += i + 1,
            None => return text.len(),
        }
    }
    let line_text = &text[line_start..];
    let line_len = line_text.find('\n').unwrap_or(line_text.len());
    let line_text = &line_text[..line_len];
    let mut units = 0;
    for (i, c) in line_text.char_indices() {
        if units >= character {
            return line_start + i;
        }
        units += c.len_utf16();
    }
    line_start + line_text.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open(uri: &str, text: &str) -> Value {
        json!({"method": "textDocument/didOpen", "params": {"textDocument": {
            "uri": uri, "languageId": "systemverilog", "version": 1, "text": text}}})
    }

    fn change(uri: &str, version: i64, changes: Value) -> Value {
        json!({"method": "textDocument/didChange", "params": {
            "textDocument": {"uri": uri, "version": version}, "contentChanges": changes}})
    }

    #[test]
    fn tracks_open_change_close() {
        let mut d = OpenDocs::default();
        d.observe(&open("file:///a.sv", "module a;\nendmodule\n"));
        assert_eq!(d.len(), 1);
        d.observe(&change(
            "file:///a.sv",
            2,
            json!([{"range": {"start": {"line": 0, "character": 7},
                              "end": {"line": 0, "character": 8}}, "text": "top"}]),
        ));
        let doc = d.get("file:///a.sv").unwrap();
        assert_eq!(doc.text, "module top;\nendmodule\n");
        assert_eq!(doc.version, 2);
        d.observe(&change("file:///a.sv", 3, json!([{"text": "full"}])));
        assert_eq!(d.get("file:///a.sv").unwrap().text, "full");
        d.observe(&json!({"method": "textDocument/didClose",
            "params": {"textDocument": {"uri": "file:///a.sv"}}}));
        assert!(d.is_empty());
    }

    #[test]
    fn incremental_edits_use_utf16_columns() {
        // The emoji is two UTF-16 units and four UTF-8 bytes.
        let mut d = OpenDocs::default();
        d.observe(&open("file:///a.sv", "// 😀 x\nwire w;\n"));
        d.observe(&change(
            "file:///a.sv",
            2,
            json!([{"range": {"start": {"line": 0, "character": 6},
                              "end": {"line": 0, "character": 7}}, "text": "y"}]),
        ));
        assert_eq!(d.get("file:///a.sv").unwrap().text, "// 😀 y\nwire w;\n");
    }

    #[test]
    fn multiple_changes_apply_in_order_and_ranges_clamp() {
        let mut d = OpenDocs::default();
        d.observe(&open("file:///a.sv", "ab\ncd\n"));
        d.observe(&change(
            "file:///a.sv",
            2,
            json!([
                {"range": {"start": {"line": 1, "character": 1}, "end": {"line": 1, "character": 99}}, "text": "X"},
                {"range": {"start": {"line": 9, "character": 0}, "end": {"line": 9, "character": 0}}, "text": "!"}
            ]),
        ));
        assert_eq!(d.get("file:///a.sv").unwrap().text, "ab\ncX\n!");
    }

    #[test]
    fn replay_messages_carry_current_text() {
        let mut d = OpenDocs::default();
        d.observe(&open("file:///b.sv", "b"));
        d.observe(&open("file:///a.sv", "a"));
        d.observe(&change("file:///a.sv", 5, json!([{"text": "a2"}])));
        let msgs = d.did_open_messages();
        assert_eq!(msgs.len(), 2);
        assert_eq!(msgs[0]["params"]["textDocument"]["uri"], "file:///a.sv");
        assert_eq!(msgs[0]["params"]["textDocument"]["text"], "a2");
        assert_eq!(msgs[0]["params"]["textDocument"]["version"], 5);
    }

    #[test]
    fn changes_to_unopened_documents_are_ignored() {
        let mut d = OpenDocs::default();
        d.observe(&change("file:///x.sv", 2, json!([{"text": "z"}])));
        assert!(d.is_empty());
    }
}
