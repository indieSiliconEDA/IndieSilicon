//! The diagnostics bundle for bug reports (`indie diagnostics`, and the desktop app's "Save
//! diagnostics" button): versions, doctor output, `wsl --status`, disk and RAM, and recent log
//! files, in one zip. Project sources are included only when the caller asks for them.
//!
//! Every text entry goes through [`Redactor`] first: home paths, the user and machine name,
//! e-mail addresses and API tokens are replaced. Redaction is a safety net, not a promise:
//! the README in the zip tells the user to look before attaching it.

use std::fs;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result};
use indie_exec::CancelToken;
use regex::Regex;
use serde::Serialize;

use crate::doctor::DoctorReport;
use indie_exec::runner::Runner;

const MAX_LOG_FILES: usize = 20;
const MAX_LOG_BYTES: u64 = 256 * 1024;
const MAX_SOURCE_BYTES: u64 = 2 * 1024 * 1024;
const PROBE_TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Debug, Clone, Default)]
pub struct Options {
    /// Version of the calling program (the app passes its own).
    pub app_version: String,
    /// `std::env::consts::OS` (a parameter so tests can pick the platform).
    pub os: String,
    /// Directory of the app's or the CLI's log files, if any.
    pub logs_dir: Option<PathBuf>,
    /// The open project, if any. Nothing from it is read unless `include_sources`.
    pub project: Option<PathBuf>,
    /// The user ticked "include my project sources".
    pub include_sources: bool,
    /// Where `indie setup` keeps tools (listed, not copied).
    pub tools_dir: Option<PathBuf>,
    /// Extra named texts (the app adds its settings and wizard state), stored as `extra/<name>`.
    pub extra: Vec<(String, String)>,
}

#[derive(Debug, Clone)]
pub struct Entry {
    pub name: String,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Summary {
    pub path: PathBuf,
    pub entries: Vec<String>,
    pub bytes: u64,
    pub sources_included: bool,
}

/// Replaces personal data in text. Build it with [`Redactor::from_env`] or by hand in tests.
pub struct Redactor {
    home: Option<Regex>,
    user: Option<Regex>,
    host: Option<Regex>,
}

fn literal(text: &str, min_len: usize) -> Option<Regex> {
    let t = text.trim();
    (t.len() >= min_len).then(|| Regex::new(&format!(r"(?i)\b{}\b", regex::escape(t))).unwrap())
}

impl Redactor {
    pub fn new(home: Option<&str>, user: Option<&str>, host: Option<&str>) -> Self {
        // The home directory in both slash styles, with or without the `\\?\` prefix.
        let home = home
            .map(|h| h.trim().trim_start_matches(r"\\?\").replace('\\', "/"))
            .filter(|h| h.trim_matches('/').len() >= 3)
            .map(|h| {
                let body = regex::escape(h.trim_end_matches('/')).replace('/', r"[\\/]+");
                Regex::new(&format!(r"(?i)(?:\\\\\?\\)?{body}")).unwrap()
            });
        Self {
            home,
            user: user.and_then(|u| literal(u, 3)),
            host: host.and_then(|h| literal(h, 3)),
        }
    }

    pub fn from_env() -> Self {
        let var = |names: &[&str]| names.iter().find_map(|n| std::env::var(n).ok());
        Self::new(
            var(&["USERPROFILE", "HOME"]).as_deref(),
            var(&["USERNAME", "USER", "LOGNAME"]).as_deref(),
            var(&["COMPUTERNAME", "HOSTNAME"]).as_deref(),
        )
    }

    pub fn redact(&self, text: &str) -> String {
        use std::sync::OnceLock;
        struct Fixed {
            users: Regex,
            email: Regex,
            token: Regex,
            bearer: Regex,
            assign: Regex,
        }
        static FIXED: OnceLock<Fixed> = OnceLock::new();
        let f = FIXED.get_or_init(|| Fixed {
            // C:\Users\x, /home/x, /Users/x, /mnt/c/Users/x, \\wsl.localhost\D\home\x
            users: Regex::new(
                r#"(?i)(?:[A-Za-z]:[\\/]+users[\\/]+|/mnt/[a-z]/users/|/home/|/users/|\\\\wsl[.$a-z]*\\[^\\\s"']+\\home\\)[^\\/\s"':;,)]+"#,
            )
            .unwrap(),
            email: Regex::new(r"[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}").unwrap(),
            token: Regex::new(
                r"\b(?:sk-[A-Za-z0-9_-]{16,}|gh[pousr]_[A-Za-z0-9]{20,}|github_pat_[A-Za-z0-9_]{20,}|AKIA[0-9A-Z]{16}|xox[abprs]-[A-Za-z0-9-]{10,}|hf_[A-Za-z0-9]{20,})",
            )
            .unwrap(),
            bearer: Regex::new(r"(?i)bearer\s+[A-Za-z0-9._~+/=-]{8,}").unwrap(),
            assign: Regex::new(
                r#"(?i)((?:api[_-]?key|token|secret|password|passwd|authorization)["']?\s*[:=]\s*["']?)[^\s"',;]+"#,
            )
            .unwrap(),
        });
        let mut s = text.to_string();
        if let Some(h) = &self.home {
            s = h.replace_all(&s, "<HOME>").into_owned();
        }
        s = f.users.replace_all(&s, "<HOME>").into_owned();
        s = f.email.replace_all(&s, "<email>").into_owned();
        s = f.token.replace_all(&s, "<token>").into_owned();
        s = f.bearer.replace_all(&s, "Bearer <token>").into_owned();
        s = f.assign.replace_all(&s, "${1}<redacted>").into_owned();
        if let Some(u) = &self.user {
            s = u.replace_all(&s, "<user>").into_owned();
        }
        if let Some(h) = &self.host {
            s = h.replace_all(&s, "<host>").into_owned();
        }
        s
    }
}

fn text_entry(name: &str, text: &str, red: &Redactor) -> Entry {
    Entry {
        name: name.to_string(),
        bytes: red.redact(text).into_bytes(),
    }
}

/// Output of a probe program as text, or a line saying why there is none.
fn probe(runner: &dyn Runner, program: &str, args: &[&str]) -> String {
    let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
    match runner.run(program, &args, PROBE_TIMEOUT, &CancelToken::new()) {
        Ok(o) if o.success() => o.stdout,
        Ok(o) => format!(
            "(exit {:?}{})\n{}{}",
            o.exit_code,
            if o.timed_out { ", timed out" } else { "" },
            o.stdout,
            o.stderr
        ),
        Err(e) => format!("(not available: {e})"),
    }
}

/// Fixed script, no user input: RAM and free disk space on Windows.
const WINDOWS_SYSTEM_SCRIPT: &str = "$o = Get-CimInstance Win32_OperatingSystem; \
'ram_total_kb=' + $o.TotalVisibleMemorySize; 'ram_free_kb=' + $o.FreePhysicalMemory; \
Get-PSDrive -PSProvider FileSystem | ForEach-Object { 'drive ' + $_.Name + ': free_bytes=' + $_.Free + ' used_bytes=' + $_.Used }";

fn system_text(opts: &Options, runner: &dyn Runner) -> String {
    let mut out = format!(
        "os={}\narch={}\n",
        if opts.os.is_empty() {
            std::env::consts::OS
        } else {
            &opts.os
        },
        std::env::consts::ARCH
    );
    match opts.os.as_str() {
        "windows" => {
            out += &probe(
                runner,
                "powershell.exe",
                &[
                    "-NoProfile",
                    "-NonInteractive",
                    "-Command",
                    WINDOWS_SYSTEM_SCRIPT,
                ],
            )
        }
        "macos" => {
            out += "ram_total_bytes=";
            out += &probe(runner, "sysctl", &["-n", "hw.memsize"]);
            out += &probe(runner, "df", &["-k", "/"]);
        }
        _ => {
            out += &probe(
                runner,
                "grep",
                &["-E", "^(MemTotal|MemAvailable):", "/proc/meminfo"],
            );
            out += &probe(runner, "df", &["-k", "/"]);
        }
    }
    out
}

/// The newest `.log` and `.txt` files in `dir`, each cut to its last [`MAX_LOG_BYTES`].
fn log_entries(dir: &Path, red: &Redactor) -> Vec<Entry> {
    let Ok(rd) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<_> = rd
        .filter_map(|e| e.ok())
        .filter(|e| {
            let p = e.path();
            p.is_file()
                && p.extension()
                    .is_some_and(|x| x == "log" || x == "txt" || x == "jsonl")
        })
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    files.sort_by_key(|a| std::cmp::Reverse(a.0));
    files
        .into_iter()
        .take(MAX_LOG_FILES)
        .filter_map(|(_, p)| {
            let mut f = fs::File::open(&p).ok()?;
            let len = f.metadata().ok()?.len();
            f.seek(SeekFrom::Start(len.saturating_sub(MAX_LOG_BYTES)))
                .ok()?;
            let mut buf = Vec::new();
            f.read_to_end(&mut buf).ok()?;
            let name = format!("logs/{}", p.file_name()?.to_string_lossy());
            Some(text_entry(&name, &String::from_utf8_lossy(&buf), red))
        })
        .collect()
}

/// `indie.toml`, design and testbench sources and the latest run records. Only on request.
fn source_entries(root: &Path, red: &Redactor) -> Vec<Entry> {
    let Ok(project) = indie_project::Project::load(root) else {
        return Vec::new();
    };
    let mut paths = vec![root.join("indie.toml")];
    paths.extend(project.rtl_files().unwrap_or_default());
    paths.extend(project.testbench_files().unwrap_or_default());
    let mut out = Vec::new();
    for p in paths {
        let Ok(meta) = fs::metadata(&p) else { continue };
        if meta.len() > MAX_SOURCE_BYTES {
            continue;
        }
        let Ok(text) = fs::read_to_string(&p) else {
            continue;
        };
        let rel = p
            .strip_prefix(root)
            .unwrap_or(&p)
            .to_string_lossy()
            .replace('\\', "/");
        out.push(text_entry(&format!("project/{rel}"), &text, red));
    }
    for op in ["lint", "sim", "synth"] {
        if let Some(v) = crate::run::latest_run(&project.runs_dir(), op) {
            out.push(text_entry(
                &format!("project/latest-{op}.json"),
                &serde_json::to_string_pretty(&v).unwrap_or_default(),
                red,
            ));
        }
    }
    out
}

/// Builds the list of entries (nothing is written yet). `doctor` is the caller's own report.
pub fn collect(
    opts: &Options,
    runner: &dyn Runner,
    doctor: Option<&DoctorReport>,
    red: &Redactor,
) -> Vec<Entry> {
    let mut e = Vec::new();
    let mut versions = format!(
        "indie-core={}\napp={}\n",
        env!("CARGO_PKG_VERSION"),
        opts.app_version
    );
    if let Some(d) = doctor {
        for t in &d.tools {
            versions += &format!(
                "{}={} ({})\n",
                t.name,
                t.version
                    .as_deref()
                    .unwrap_or(if t.found { "?" } else { "not found" }),
                t.backend.as_deref().unwrap_or("-")
            );
        }
        for b in &d.backends {
            versions += &format!(
                "backend {}: {}\n",
                b.label,
                if b.available {
                    "available"
                } else {
                    "unavailable"
                }
            );
        }
    }
    e.push(text_entry("versions.txt", &versions, red));
    if let Some(d) = doctor {
        let json = serde_json::to_string_pretty(d).unwrap_or_default();
        e.push(text_entry("doctor.json", &json, red));
    }
    e.push(text_entry("system.txt", &system_text(opts, runner), red));
    if opts.os == "windows" {
        let wsl = format!(
            "wsl --status\n{}\nwsl -l -v\n{}",
            probe(runner, "wsl.exe", &["--status"]),
            probe(runner, "wsl.exe", &["-l", "-v"]),
        );
        e.push(text_entry("wsl-status.txt", &wsl, red));
    }
    e.push(text_entry(
        "docker.txt",
        &probe(
            runner,
            "docker",
            &[
                "version",
                "--format",
                "client={{.Client.Version}} server={{.Server.Version}}",
            ],
        ),
        red,
    ));
    if let Some(dir) = &opts.tools_dir {
        let names: Vec<String> = fs::read_dir(dir)
            .map(|rd| {
                rd.filter_map(|e| e.ok())
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        e.push(text_entry("tools-dir.txt", &names.join("\n"), red));
    }
    for (name, text) in &opts.extra {
        e.push(text_entry(&format!("extra/{name}"), text, red));
    }
    if let Some(dir) = &opts.logs_dir {
        e.extend(log_entries(dir, red));
    }
    if opts.include_sources
        && let Some(root) = &opts.project
    {
        e.extend(source_entries(root, red));
    }
    let list: Vec<&str> = e.iter().map(|x| x.name.as_str()).collect();
    let readme = format!(
        "IndieSilicon diagnostics bundle\n\n\
         Made by `indie diagnostics` or the app's Save diagnostics button. Nothing was sent anywhere.\n\
         Project sources included: {}\n\n\
         Home paths, the user and machine name, e-mail addresses and API tokens were replaced\n\
         (<HOME>, <user>, <host>, <email>, <token>). Look through the files before you attach the\n\
         zip to a bug report: redaction is automatic and can miss things.\n\n\
         Files:\n  README.txt\n  {}\n",
        if opts.include_sources { "yes" } else { "no" },
        list.join("\n  ")
    );
    e.insert(0, text_entry("README.txt", &readme, red));
    e
}

/// Writes `entries` to `path` (a `.part` file first, then a rename).
pub fn write_zip(entries: &[Entry], path: &Path) -> Result<u64> {
    let tmp = path.with_extension("zip.part");
    {
        let file = fs::File::create(&tmp).with_context(|| format!("creating {}", tmp.display()))?;
        let mut zip = zip::ZipWriter::new(file);
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        for e in entries {
            zip.start_file(&e.name, opts)?;
            zip.write_all(&e.bytes)?;
        }
        zip.finish()?;
    }
    fs::rename(&tmp, path).with_context(|| format!("writing {}", path.display()))?;
    Ok(fs::metadata(path)?.len())
}

/// Collects and writes the bundle.
pub fn create(
    opts: &Options,
    runner: &dyn Runner,
    doctor: Option<&DoctorReport>,
    red: &Redactor,
    out: &Path,
) -> Result<Summary> {
    let entries = collect(opts, runner, doctor, red);
    let bytes = write_zip(&entries, out)?;
    Ok(Summary {
        path: out.to_path_buf(),
        entries: entries.iter().map(|e| e.name.clone()).collect(),
        bytes,
        sources_included: opts.include_sources && opts.project.is_some(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use indie_exec::runner::{Canned, FakeRunner};

    fn red() -> Redactor {
        Redactor::new(
            Some(r"C:\Users\alexX"),
            Some("alexX"),
            Some("DESKTOP-ABC123"),
        )
    }

    #[test]
    fn redacts_paths_names_emails_and_tokens() {
        let r = red();
        let t = r"open C:\Users\alexX\proj\a.v and c:/users/alexx/x, /home/bob/y, /mnt/c/Users/Zed/z, \\wsl.localhost\Ubuntu\home\amy\k
mail me@example.com on DESKTOP-ABC123 as alexX
ANTHROPIC_API_KEY=sk-ant-api03-abcdefghijklmnop1234
Authorization: Bearer abcdefgh12345678
token: ghp_abcdefghijklmnopqrstuv1234";
        let out = r.redact(t);
        for leak in [
            "alexX",
            "alexx",
            "bob",
            "Zed",
            "amy",
            "example.com",
            "DESKTOP",
            "sk-ant",
            "abcdefgh12345678",
            "ghp_",
        ] {
            assert!(!out.contains(leak), "{leak} leaked: {out}");
        }
        assert!(out.contains("<HOME>") && out.contains("<email>") && out.contains("<host>"));
        assert!(out.contains("proj"), "ordinary text is kept: {out}");
    }

    #[test]
    fn short_names_are_not_replaced_everywhere() {
        let r = Redactor::new(None, Some("al"), None);
        assert_eq!(r.redact("always align"), "always align");
    }

    fn runner() -> FakeRunner {
        FakeRunner::new(vec![
            Canned {
                program: "wsl.exe",
                args_prefix: vec!["--status"],
                code: 0,
                stdout: "Default Distribution: Ubuntu",
            },
            Canned {
                program: "wsl.exe",
                args_prefix: vec!["-l"],
                code: 0,
                stdout: "Ubuntu Running 2",
            },
            Canned {
                program: "powershell.exe",
                args_prefix: vec![],
                code: 0,
                stdout: "ram_total_kb=16000000",
            },
        ])
    }

    fn names(e: &[Entry]) -> Vec<&str> {
        e.iter().map(|e| e.name.as_str()).collect()
    }

    #[test]
    fn content_list_on_windows_without_sources() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("indie.toml"), "[project]\nname='x'\n").unwrap();
        let logs = tempfile::tempdir().unwrap();
        fs::write(logs.path().join("app.log"), "user alexX failed\n").unwrap();
        fs::write(logs.path().join("data.bin"), "not a log").unwrap();
        let opts = Options {
            app_version: "9.9.9".into(),
            os: "windows".into(),
            logs_dir: Some(logs.path().into()),
            project: Some(dir.path().into()),
            include_sources: false,
            tools_dir: None,
            extra: vec![("wizard.json".into(), "{}".into())],
        };
        let e = collect(&opts, &runner(), None, &red());
        let n = names(&e);
        assert_eq!(
            n,
            [
                "README.txt",
                "versions.txt",
                "system.txt",
                "wsl-status.txt",
                "docker.txt",
                "extra/wizard.json",
                "logs/app.log"
            ]
        );
        assert!(
            n.iter().all(|x| !x.starts_with("project/")),
            "no sources unless ticked"
        );
        let log = e.iter().find(|x| x.name == "logs/app.log").unwrap();
        assert_eq!(String::from_utf8_lossy(&log.bytes), "user <user> failed\n");
        let wsl = e.iter().find(|x| x.name == "wsl-status.txt").unwrap();
        assert!(String::from_utf8_lossy(&wsl.bytes).contains("Default Distribution"));
    }

    #[test]
    fn sources_only_when_ticked_and_zip_round_trips() {
        let proj = tempfile::tempdir().unwrap();
        let root = proj.path().join("demo");
        indie_project::templates::create(&root, "demo", "counter").expect("template");
        let mut opts = Options {
            os: "linux".into(),
            project: Some(root.clone()),
            include_sources: true,
            ..Default::default()
        };
        let r = FakeRunner::new(vec![]);
        let e = collect(&opts, &r, None, &red());
        assert!(names(&e).contains(&"project/indie.toml"), "{:?}", names(&e));
        assert!(
            names(&e)
                .iter()
                .any(|n| n.ends_with(".v") || n.ends_with(".sv"))
        );
        let out = tempfile::tempdir().unwrap();
        let path = out.path().join("d.zip");
        let s = create(&opts, &r, None, &red(), &path).unwrap();
        assert!(s.sources_included && s.bytes > 0);
        let mut z = zip::ZipArchive::new(fs::File::open(&path).unwrap()).unwrap();
        assert_eq!(z.len(), s.entries.len());
        assert!(z.by_name("README.txt").is_ok());
        opts.include_sources = false;
        assert!(
            !names(&collect(&opts, &r, None, &red()))
                .iter()
                .any(|n| n.starts_with("project/"))
        );
    }
}
