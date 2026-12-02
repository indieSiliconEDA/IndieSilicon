//! Embeds the docs site Markdown (`site/src/**/*.md`) so the guide index needs no files at
//! runtime. Writes `$OUT_DIR/docs_embed.rs`: a sorted `&[(path, contents)]`.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

fn collect(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            collect(&p, out);
        } else if p.extension().is_some_and(|x| x == "md") {
            out.push(p);
        }
    }
}

fn main() {
    let manifest = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap());
    let site = manifest.join("../../site/src");
    println!("cargo:rerun-if-changed={}", site.display());
    let mut files = Vec::new();
    collect(&site, &mut files);
    files.sort();
    let mut code = String::from("pub static DOCS: &[(&str, &str)] = &[\n");
    for f in &files {
        println!("cargo:rerun-if-changed={}", f.display());
        let rel = f
            .strip_prefix(&site)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        // mdBook pages that are only `{{#include path}}` (ci.md, mcp.md) carry no text of their own:
        // embed the included file, or the guide could not answer questions about those pages.
        let text = std::fs::read_to_string(f).unwrap_or_default();
        if let Some(inc) = text
            .trim()
            .strip_prefix("{{#include ")
            .and_then(|t| t.strip_suffix("}}"))
        {
            let target = f.parent().unwrap().join(inc.trim());
            println!("cargo:rerun-if-changed={}", target.display());
            let body = std::fs::read_to_string(&target)
                .unwrap_or_else(|e| panic!("{}: {e}", target.display()));
            let _ = writeln!(code, "    ({rel:?}, {body:?}),");
            continue;
        }
        let abs = f
            .canonicalize()
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        let abs = abs.trim_start_matches("//?/");
        let _ = writeln!(code, "    ({rel:?}, include_str!({abs:?})),");
    }
    code.push_str("];\n");
    let out = PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("docs_embed.rs");
    std::fs::write(out, code).unwrap();
}
