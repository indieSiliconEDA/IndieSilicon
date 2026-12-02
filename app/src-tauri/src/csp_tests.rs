//! The webview has a shell (the terminal) behind it, so its content security policy must not be
//! switched off or loosened for scripts. Verified in the real app on 2026-11-30: with this
//! policy the app, the Surfer viewer (WebAssembly) and the ELK layout worker run, and inline
//! scripts, remote scripts and remote requests are blocked.

use serde_json::Value;

fn csp() -> String {
    let conf: Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
    conf["app"]["security"]["csp"]
        .as_str()
        .expect("app.security.csp must be set (null disables the policy)")
        .to_string()
}

fn directive(csp: &str, name: &str) -> String {
    csp.split(';')
        .map(str::trim)
        .find(|d| d.split_whitespace().next() == Some(name))
        .unwrap_or_else(|| panic!("CSP has no {name} directive"))
        .to_string()
}

#[test]
fn csp_is_set_and_keeps_scripts_strict() {
    let csp = csp();
    let script = directive(&csp, "script-src");
    for loose in ["'unsafe-inline'", "'unsafe-eval'", "http:", "https:", "*"] {
        assert!(
            !script.split_whitespace().any(|t| t == loose),
            "script-src must not allow {loose}: {script}"
        );
    }
    assert!(directive(&csp, "default-src").contains("'self'"));
    assert_eq!(directive(&csp, "object-src"), "object-src 'none'");
}
