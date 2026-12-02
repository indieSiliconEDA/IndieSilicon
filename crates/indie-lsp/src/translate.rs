//! Translates every path and URI in a JSON-RPC message between the client's (host) view
//! and the server's (backend) view.
//!
//! URIs are found structurally: a string value that is a `file://` URI, and a map key that
//! is one (`WorkspaceEdit.changes`). Free text (`text`, `newText`, markdown, messages) is
//! never rewritten, so file contents can't be corrupted.

use std::path::Path;
use std::sync::Arc;

use indie_exec::{Backend, BackendKind};
use serde_json::{Map, Value};

use crate::uri::{self, Spellings};

/// Keys whose string values are document text, never URIs.
const TEXT_KEYS: &[&str] = &["text", "newText"];

/// Maps path strings between host and backend conventions.
pub trait PathMapper: Send + Sync + std::fmt::Debug {
    /// Host path to the path the server sees. `None` when it is not reachable.
    fn to_server(&self, host_path: &str) -> Option<String>;
    /// Server path to host path. `None` when it has no host equivalent.
    fn to_host(&self, server_path: &str) -> Option<String>;
    /// True when the server runs on the host, so paths are not rewritten.
    fn is_identity(&self) -> bool {
        false
    }
}

/// Uses a backend's own path translation (`/mnt/f/...` for WSL, mounts for Docker).
#[derive(Debug)]
pub struct BackendMapper {
    backend: Arc<dyn Backend>,
}

impl BackendMapper {
    pub fn new(backend: Arc<dyn Backend>) -> Self {
        Self { backend }
    }
}

impl PathMapper for BackendMapper {
    fn to_server(&self, host_path: &str) -> Option<String> {
        self.backend.to_backend_path(Path::new(host_path)).ok()
    }

    fn to_host(&self, server_path: &str) -> Option<String> {
        self.backend
            .to_host_path(server_path)
            .map(|p| p.to_string_lossy().into_owned())
    }

    fn is_identity(&self) -> bool {
        self.backend.kind() == BackendKind::Native
    }
}

/// Two-way URI translation for one bridge.
#[derive(Debug)]
pub struct Translator {
    mapper: Arc<dyn PathMapper>,
    spellings: Spellings,
}

impl Translator {
    pub fn new(mapper: Arc<dyn PathMapper>) -> Self {
        Self {
            mapper,
            spellings: Spellings::default(),
        }
    }

    pub fn for_backend(backend: Arc<dyn Backend>) -> Self {
        Self::new(Arc::new(BackendMapper::new(backend)))
    }

    /// A translator that leaves every path alone (still normalizes URI spelling).
    pub fn identity() -> Self {
        #[derive(Debug)]
        struct Same;
        impl PathMapper for Same {
            fn to_server(&self, p: &str) -> Option<String> {
                Some(p.to_string())
            }
            fn to_host(&self, p: &str) -> Option<String> {
                Some(p.to_string())
            }
            fn is_identity(&self) -> bool {
                true
            }
        }
        Self::new(Arc::new(Same))
    }

    pub fn is_identity(&self) -> bool {
        self.mapper.is_identity()
    }

    /// A client URI as the server should see it. Unknown URIs pass through unchanged.
    pub fn uri_to_server(&self, host_uri: &str) -> Option<String> {
        let host_path = uri::uri_to_path(host_uri)?;
        self.spellings.learn(host_uri, &host_path);
        if self.mapper.is_identity() {
            return None; // keep the client's spelling for a server on the same machine
        }
        let server_path = self.mapper.to_server(&host_path)?;
        Some(uri::path_to_uri(&server_path, Default::default()))
    }

    /// A server URI as the client should see it.
    pub fn uri_to_host(&self, server_uri: &str) -> Option<String> {
        let server_path = uri::uri_to_path(server_uri)?;
        let host_path = self.mapper.to_host(&server_path)?;
        Some(self.spellings.uri_for(&host_path))
    }

    /// A client path (e.g. `rootPath`) as the server sees it.
    pub fn path_to_server(&self, host_path: &str) -> Option<String> {
        if self.mapper.is_identity() {
            return None;
        }
        self.mapper.to_server(host_path)
    }

    pub fn path_to_host(&self, server_path: &str) -> Option<String> {
        if self.mapper.is_identity() {
            return None;
        }
        self.mapper.to_host(server_path)
    }

    /// Rewrites a message the client sent, in place.
    pub fn client_to_server(&self, msg: &mut Value) {
        walk(msg, None, &|u| self.uri_to_server(u));
        if msg.get("method").and_then(Value::as_str) == Some("initialize") {
            self.fix_initialize(msg);
        }
    }

    /// Rewrites a message the server sent, in place.
    pub fn server_to_client(&self, msg: &mut Value) {
        walk(msg, None, &|u| self.uri_to_host(u));
    }

    fn fix_initialize(&self, msg: &mut Value) {
        if self.mapper.is_identity() {
            return;
        }
        let Some(params) = msg.get_mut("params").and_then(Value::as_object_mut) else {
            return;
        };
        // The editor's PID means nothing inside WSL or a container, and a server that
        // watches it would conclude its client died and exit.
        if params.get("processId").is_some_and(|p| !p.is_null()) {
            params.insert("processId".into(), Value::Null);
        }
        if let Some(Value::String(p)) = params.get("rootPath")
            && let Some(t) = self.path_to_server(p)
        {
            params.insert("rootPath".into(), Value::String(t));
        }
    }
}

fn walk(v: &mut Value, key: Option<&str>, f: &dyn Fn(&str) -> Option<String>) {
    match v {
        Value::String(s) => {
            if key.is_some_and(|k| TEXT_KEYS.contains(&k)) {
                return;
            }
            if uri::is_file_uri(s)
                && let Some(t) = f(s)
            {
                *s = t;
            }
        }
        Value::Array(items) => {
            for item in items {
                walk(item, key, f);
            }
        }
        Value::Object(map) => {
            let rekey = map.keys().any(|k| uri::is_file_uri(k));
            if rekey {
                let old = std::mem::take(map);
                let mut new = Map::with_capacity(old.len());
                for (k, mut val) in old {
                    walk(&mut val, Some(&k), f);
                    let k = if uri::is_file_uri(&k) {
                        f(&k).unwrap_or(k)
                    } else {
                        k
                    };
                    new.insert(k, val);
                }
                *map = new;
            } else {
                for (k, val) in map.iter_mut() {
                    walk(val, Some(k.as_str()), f);
                }
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use indie_exec::{ExecError, WslBackend};
    use serde_json::json;
    use std::path::PathBuf;
    use std::process::Command;

    fn wsl() -> Translator {
        Translator::for_backend(Arc::new(WslBackend::with_distro("Ubuntu")))
    }

    /// A native backend that never touches the OS, for identity tests on any host.
    #[derive(Debug)]
    struct HostBackend;
    impl Backend for HostBackend {
        fn kind(&self) -> BackendKind {
            BackendKind::Native
        }
        fn label(&self) -> String {
            "native".into()
        }
        fn is_available(&self) -> bool {
            true
        }
        fn which(&self, t: &str) -> Option<String> {
            Some(t.into())
        }
        fn to_backend_path(&self, h: &Path) -> Result<String, ExecError> {
            Ok(h.to_string_lossy().into_owned())
        }
        fn to_host_path(&self, p: &str) -> Option<PathBuf> {
            Some(p.into())
        }
        fn command(&self, p: &str, _a: &[String], _c: &str) -> Command {
            Command::new(p)
        }
    }

    fn native() -> Translator {
        Translator::for_backend(Arc::new(HostBackend))
    }

    #[test]
    fn wsl_initialize_is_rewritten() {
        let t = wsl();
        let mut msg = json!({
            "jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": {
                "processId": 4242,
                "rootPath": r"F:\Projects\My Chip",
                "rootUri": "file:///f%3A/Projects/My%20Chip",
                "workspaceFolders": [{"uri": "file:///f%3A/Projects/My%20Chip", "name": "My Chip"}],
                "capabilities": {}
            }
        });
        t.client_to_server(&mut msg);
        let p = &msg["params"];
        assert_eq!(p["processId"], Value::Null);
        assert_eq!(p["rootPath"], "/mnt/f/Projects/My Chip");
        assert_eq!(p["rootUri"], "file:///mnt/f/Projects/My%20Chip");
        assert_eq!(
            p["workspaceFolders"][0]["uri"],
            "file:///mnt/f/Projects/My%20Chip"
        );
        assert_eq!(p["workspaceFolders"][0]["name"], "My Chip");
    }

    #[test]
    fn wsl_did_open_translates_uri_but_never_the_text() {
        let t = wsl();
        let text = "// see file:///f%3A/x.sv\nmodule m; endmodule\n";
        let mut msg = json!({"method": "textDocument/didOpen", "params": {"textDocument": {
            "uri": "file:///F:/Projects/My%20Chip/rtl/a.sv", "languageId": "systemverilog",
            "version": 1, "text": text}}});
        t.client_to_server(&mut msg);
        let td = &msg["params"]["textDocument"];
        assert_eq!(td["uri"], "file:///mnt/f/Projects/My%20Chip/rtl/a.sv");
        assert_eq!(td["text"], text);
        let mut change = json!({"method": "textDocument/didChange", "params": {
            "textDocument": {"uri": "file:///F:/x.sv", "version": 2},
            "contentChanges": [{"text": "file:///F:/not/a/uri/but/text"}]}});
        t.client_to_server(&mut change);
        assert_eq!(
            change["params"]["contentChanges"][0]["text"],
            "file:///F:/not/a/uri/but/text"
        );
    }

    #[test]
    fn server_uris_come_back_in_the_clients_spelling() {
        let t = wsl();
        let client = "file:///f%3A/Projects/My%20Chip/rtl/a.sv";
        let mut open = json!({"method": "textDocument/didOpen",
            "params": {"textDocument": {"uri": client, "text": ""}}});
        t.client_to_server(&mut open);

        let mut diag = json!({"method": "textDocument/publishDiagnostics", "params": {
            "uri": "file:///mnt/f/Projects/My Chip/rtl/a.sv", "diagnostics": []}});
        t.server_to_client(&mut diag);
        assert_eq!(diag["params"]["uri"], client);

        // A definition in a file the client never opened: same style, fresh URI.
        let mut def = json!({"id": 3, "result": [{
            "targetUri": "file:///mnt/f/Projects/My%20Chip/rtl/b.sv",
            "uri": "file:///mnt/f/Projects/My%20Chip/rtl/b.sv"}]});
        t.server_to_client(&mut def);
        assert_eq!(
            def["result"][0]["uri"],
            "file:///f%3A/Projects/My%20Chip/rtl/b.sv"
        );
        assert_eq!(def["result"][0]["targetUri"], def["result"][0]["uri"]);
    }

    #[test]
    fn workspace_edit_changes_keys_are_translated() {
        let t = wsl();
        let mut edit = json!({"id": 9, "result": {"changes": {
            "file:///mnt/c/Users/me/a.sv": [{"newText": "x", "range": {}}],
            "file:///mnt/c/Users/me/b.sv": []}}});
        t.server_to_client(&mut edit);
        let changes = edit["result"]["changes"].as_object().unwrap();
        assert!(
            changes.contains_key("file:///C:/Users/me/a.sv"),
            "{changes:?}"
        );
        assert!(changes.contains_key("file:///C:/Users/me/b.sv"));
        assert_eq!(changes["file:///C:/Users/me/a.sv"][0]["newText"], "x");
    }

    #[test]
    fn untranslatable_uris_pass_through() {
        let t = wsl();
        let mut m = json!({"params": {"uri": "untitled:Untitled-1",
            "other": "file:///usr/include/x.sv"}});
        t.server_to_client(&mut m);
        assert_eq!(m["params"]["uri"], "untitled:Untitled-1");
        // /usr/include is inside the distro: a UNC URI the client can still open.
        assert_eq!(
            m["params"]["other"],
            "file://wsl.localhost/Ubuntu/usr/include/x.sv"
        );
    }

    #[test]
    fn unc_host_paths_map_into_the_distro() {
        let t = wsl();
        let mut m = json!({"method": "textDocument/didOpen", "params": {"textDocument": {
            "uri": "file://wsl.localhost/Ubuntu/home/me/p/a.sv", "text": ""}}});
        t.client_to_server(&mut m);
        assert_eq!(m["params"]["textDocument"]["uri"], "file:///home/me/p/a.sv");
        let mut other = json!({"params": {"uri": "file://wsl.localhost/Debian/home/x.sv"}});
        t.client_to_server(&mut other);
        assert_eq!(
            other["params"]["uri"],
            "file://wsl.localhost/Debian/home/x.sv"
        );
    }

    #[test]
    fn native_leaves_client_messages_alone_but_respells_server_uris() {
        let t = native();
        let client = "file:///f%3A/Projects/my%20proj/rtl/a.sv";
        let mut open = json!({"method": "textDocument/didOpen",
            "params": {"textDocument": {"uri": client, "text": ""}}});
        let before = open.clone();
        t.client_to_server(&mut open);
        assert_eq!(open, before);
        let mut init = json!({"method": "initialize", "params": {"processId": 77,
            "rootPath": r"F:\x", "rootUri": "file:///f%3A/x"}});
        let before = init.clone();
        t.client_to_server(&mut init);
        assert_eq!(init, before);

        // slang-server on Windows writes raw spaces and a capital drive letter.
        let mut diag = json!({"params": {"uri": "file:///F:/Projects/my proj/rtl/a.sv"}});
        t.server_to_client(&mut diag);
        assert_eq!(diag["params"]["uri"], client);
    }

    #[test]
    fn batches_and_non_object_values_are_walked() {
        let t = wsl();
        let mut batch = json!([
            {"params": {"uri": "file:///mnt/d/a.sv"}},
            {"result": [["file:///mnt/d/b.sv"], null, 3]}
        ]);
        t.server_to_client(&mut batch);
        assert_eq!(batch[0]["params"]["uri"], "file:///D:/a.sv");
        assert_eq!(batch[1]["result"][0][0], "file:///D:/b.sv");
    }
}
