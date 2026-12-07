//! Saved assistant chats: one JSON file per chat in `<project>/.indie/chats/` (ADR-019).
//! The model conversation is kept as JSON (`indie_agent::Message` serialised), so this crate does
//! not depend on `indie-agent`. The folder carries a `.gitignore` of `*`: chats hold file contents
//! and logs and must not be committed by accident.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::Value;

const VERSION: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Chat {
    pub version: u32,
    pub id: String,
    pub title: String,
    pub created_ms: u64,
    pub updated_ms: u64,
    /// The model that answered last, as the panel shows it ("qwen2.5-coder:3b").
    pub model: String,
    pub messages: Vec<Value>,
}

/// One row of the history list.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ChatSummary {
    pub id: String,
    pub title: String,
    pub created_ms: u64,
    pub updated_ms: u64,
    pub model: String,
    pub messages: usize,
}

pub fn dir(root: &Path) -> PathBuf {
    root.join(".indie").join("chats")
}

/// A fresh id: `chat-<unix ms>-<4 hex>`.
pub fn new_id() -> String {
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u64(now_ms());
    format!("chat-{}-{:04x}", now_ms(), h.finish() & 0xffff)
}

/// Only ids of the form `new_id` makes; anything else (`..`, slashes) never becomes a path.
pub fn valid_id(id: &str) -> bool {
    let Some(rest) = id.strip_prefix("chat-") else {
        return false;
    };
    let Some((ms, hex)) = rest.split_once('-') else {
        return false;
    };
    !ms.is_empty()
        && ms.len() <= 20
        && ms.bytes().all(|b| b.is_ascii_digit())
        && hex.len() == 4
        && hex.bytes().all(|b| b.is_ascii_hexdigit())
}

fn path_of(root: &Path, id: &str) -> Result<PathBuf> {
    if !valid_id(id) {
        bail!("not a chat id: {id:?}");
    }
    Ok(dir(root).join(format!("{id}.json")))
}

pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// What the person typed in a user message: its last text block (the app sends any project
/// context as an earlier block of the same message). None for a message of tool results.
pub fn typed_text(message: &Value) -> Option<&str> {
    if message["role"] != "user" {
        return None;
    }
    message["content"]
        .as_array()?
        .iter()
        .rev()
        .find(|b| b["type"] == "text")?["text"]
        .as_str()
}

/// The chat title: the first non-empty line of the first thing typed, at most 80 characters.
pub fn title_of(messages: &[Value]) -> String {
    let first = messages.iter().find_map(typed_text).unwrap_or_default();
    let line = first
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("Chat");
    let mut t: String = line.chars().take(80).collect();
    if line.chars().count() > 80 {
        t.push('…');
    }
    t
}

/// Writes `chat` (temporary file, then rename). Creates the folder and its `.gitignore`.
pub fn save(root: &Path, chat: &Chat) -> Result<()> {
    let path = path_of(root, &chat.id)?;
    let d = dir(root);
    std::fs::create_dir_all(&d).with_context(|| format!("creating {}", d.display()))?;
    let ignore = d.join(".gitignore");
    if !ignore.exists() {
        std::fs::write(
            &ignore,
            "# Assistant chats (ADR-019): never committed.\n*\n",
        )?;
    }
    let tmp = d.join(format!(".{}.tmp", chat.id));
    std::fs::write(&tmp, serde_json::to_vec_pretty(chat)?)
        .with_context(|| format!("writing {}", tmp.display()))?;
    std::fs::rename(&tmp, &path).with_context(|| format!("saving {}", path.display()))?;
    Ok(())
}

pub fn load(root: &Path, id: &str) -> Result<Chat> {
    let path = path_of(root, id)?;
    let bytes = std::fs::read(&path).with_context(|| format!("no saved chat {id}"))?;
    serde_json::from_slice(&bytes).with_context(|| format!("reading {}", path.display()))
}

/// Saved chats, newest first. Unreadable files are skipped.
pub fn list(root: &Path) -> Result<Vec<ChatSummary>> {
    let Ok(entries) = std::fs::read_dir(dir(root)) else {
        return Ok(Vec::new());
    };
    let mut out: Vec<ChatSummary> = entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let id = name.strip_suffix(".json")?;
            load(root, id).ok()
        })
        .map(|c| ChatSummary {
            messages: c.messages.len(),
            id: c.id,
            title: c.title,
            created_ms: c.created_ms,
            updated_ms: c.updated_ms,
            model: c.model,
        })
        .collect();
    out.sort_by(|a, b| b.updated_ms.cmp(&a.updated_ms).then(b.id.cmp(&a.id)));
    Ok(out)
}

/// Deletes a saved chat. Returns false when there was none.
pub fn delete(root: &Path, id: &str) -> Result<bool> {
    let path = path_of(root, id)?;
    match std::fs::remove_file(&path) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e).with_context(|| format!("deleting {}", path.display())),
    }
}

/// A chat record for `messages`, keeping `created_ms` of an earlier save.
pub fn record(id: &str, created_ms: Option<u64>, model: &str, messages: Vec<Value>) -> Chat {
    let now = now_ms();
    Chat {
        version: VERSION,
        id: id.to_string(),
        title: title_of(&messages),
        created_ms: created_ms.unwrap_or(now),
        updated_ms: now,
        model: model.to_string(),
        messages,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn user(t: &str) -> Value {
        json!({"role": "user", "content": [{"type": "text", "text": t}]})
    }

    fn user_with_context(context: &str, t: &str) -> Value {
        json!({"role": "user", "content": [{"type": "text", "text": context}, {"type": "text", "text": t}]})
    }

    #[test]
    fn save_list_load_delete_round_trip() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        assert!(list(root).unwrap().is_empty());
        let a = record(
            &new_id(),
            None,
            "m1",
            vec![user_with_context(
                "<project_context>log</project_context>",
                "\nWhy did sim fail?\nmore",
            )],
        );
        save(root, &a).unwrap();
        assert_eq!(a.title, "Why did sim fail?");
        assert_eq!(
            std::fs::read_to_string(dir(root).join(".gitignore"))
                .unwrap()
                .lines()
                .last(),
            Some("*")
        );
        let mut b = record("chat-1-abcd", None, "m2", vec![user("second")]);
        b.updated_ms = a.updated_ms + 10;
        save(root, &b).unwrap();
        let l = list(root).unwrap();
        assert_eq!(
            l.iter().map(|c| c.title.as_str()).collect::<Vec<_>>(),
            ["second", "Why did sim fail?"]
        );
        assert_eq!(load(root, &a.id).unwrap(), a);
        assert!(delete(root, &a.id).unwrap());
        assert!(!delete(root, &a.id).unwrap());
        assert_eq!(list(root).unwrap().len(), 1);
    }

    #[test]
    fn ids_never_become_paths_outside_the_folder() {
        assert!(valid_id(&new_id()));
        for bad in [
            "",
            "chat-",
            "chat-1-",
            "chat-1-abcg",
            "chat-1-abcde",
            "../x",
            "chat-1/../-abcd",
            "chat-..-abcd",
            "main",
            "chat-2",
        ] {
            assert!(!valid_id(bad), "{bad}");
        }
        let tmp = tempfile::tempdir().unwrap();
        assert!(load(tmp.path(), "../../etc").is_err());
        assert!(delete(tmp.path(), "..\\x").is_err());
    }

    #[test]
    fn two_ids_made_in_a_row_differ() {
        assert_ne!(new_id(), new_id());
    }

    #[test]
    fn the_title_is_what_was_typed_not_the_added_context() {
        let tool_results = json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": "t", "content": "x"}]});
        let m = [
            tool_results,
            user_with_context(
                "<user_actions>applied</user_actions>",
                "  Fix the counter  ",
            ),
        ];
        assert_eq!(title_of(&m), "Fix the counter");
        assert_eq!(title_of(&[]), "Chat");
        assert_eq!(title_of(&[user(&"a".repeat(100))]).chars().count(), 81);
    }
}
