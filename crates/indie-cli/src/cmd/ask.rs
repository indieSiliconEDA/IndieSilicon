//! `indie ask "<question>"`: streams the agent's answer, shows each tool call and its result,
//! and offers every proposed edit for approval (`Apply? [y/N]`). There is deliberately no
//! `--yes`: a human answers every time (ADR-005).

use std::io::{BufRead, IsTerminal, Write};
use std::path::Path;
use std::process::exit;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Result, bail};
use indie_agent::claude::{ANTHROPIC_API_URL, ClaudeProvider};
use indie_agent::context::agent_context;
use indie_agent::edits::{extract_proposed_edits, latest_per_path};
use indie_agent::keys::{ApiKey, KeyringStore, resolve_api_key};
use indie_agent::{
    AgentEvent, AgentSettings, LocalProvider, Orchestrator, OrchestratorConfig, OrchestratorError,
    Provider, Usage,
};
use indie_core::{CancelToken, Workspace};
use indie_project::{AgentProvider, AgentSection};
use indie_toolhost::edit::apply_edit;
use indie_toolhost::{ProposedEdit, ToolHost};
use serde_json::json;
use tokio::sync::mpsc;

use super::Ctx;

#[derive(clap::Args)]
pub struct Args {
    /// What to ask, e.g. "why does sim fail?".
    question: String,
    /// Print the exact request that would be sent (API key redacted) and send nothing.
    #[arg(long)]
    dry_run: bool,
    /// Model ID for this question (overrides `INDIE_MODEL` / `INDIE_LOCAL_MODEL` and `[agent]`).
    #[arg(long)]
    model: Option<String>,
    /// Which model answers: `claude` (cloud, needs a key) or `local` (Ollama or another
    /// OpenAI-compatible server on this machine). Overrides `[agent] provider`.
    #[arg(long, value_parser = ["claude", "local"])]
    provider: Option<String>,
}

pub fn run(ctx: &Ctx, args: &Args) -> Result<bool> {
    let ws = Arc::new(Workspace::open(&ctx.dir)?);
    let settings = settings_for(&ws, args.provider.as_deref(), args.model.as_deref());
    let local = settings.provider == AgentProvider::Local;
    let context = agent_context(&ws, &args.question, "claude");
    let root = ws.project.root().to_path_buf();
    let host = make_host(Arc::clone(&ws));
    let config = OrchestratorConfig {
        max_iterations: settings.max_iterations,
        max_output_tokens: settings.max_output_tokens,
        ..Default::default()
    };

    if args.dry_run {
        // No key needed, and none is read: the preview shows a placeholder.
        let preview = if local {
            let p = Arc::new(LocalProvider::new(&settings.local)?);
            let orch = Orchestrator::with_config(p.clone(), host, config);
            p.request_preview(&orch.first_request(&args.question, context.as_deref()))
        } else {
            let p = ClaudeProvider::new(ApiKey::new(""), &settings.model);
            let orch = Orchestrator::with_config(Arc::new(p), host, config);
            let request = orch.first_request(&args.question, context.as_deref());
            indie_agent::claude::request_preview(ANTHROPIC_API_URL, &settings.model, &request)
        };
        if ctx.json {
            println!("{}", json!({"dry_run": true, "request": preview}));
        } else {
            println!("{}", serde_json::to_string_pretty(&preview)?);
            eprintln!("(dry run: nothing was sent)");
        }
        return Ok(true);
    }

    let provider = make_provider(&settings)?;
    let orch = Orchestrator::with_config(provider, host, config);

    let (cancel, prompting) = install_ctrl_c();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let (outcome, collected) = rt.block_on(async {
        let (tx, rx) = mpsc::unbounded_channel();
        let out = Output::new(ctx.json, ctx.quiet);
        let consumer = tokio::spawn(consume(rx, out));
        let mut history = Vec::new();
        let outcome = orch
            .run_turn(
                &mut history,
                args.question.clone(),
                context,
                cancel.clone(),
                tx,
            )
            .await;
        let collected = consumer.await.unwrap_or_default();
        (outcome, collected)
    });

    let out = Output::new(ctx.json, ctx.quiet);
    out.finish_stream();
    match &outcome {
        Err(OrchestratorError::Cancelled) => {
            out.note("cancelled");
            return Ok(false);
        }
        Err(_) => return Ok(false), // the Error event already printed the message
        Ok(()) => {}
    }

    if !collected.edits.is_empty() {
        prompting.store(true, Ordering::SeqCst); // Ctrl+C at the prompt exits at once
        let edits = latest_per_path(collected.edits);
        let stdin = std::io::stdin();
        let results = review_edits(
            &root,
            &edits,
            &mut stdin.lock(),
            &mut std::io::stderr(),
            &mut |e| out.show_edit(e),
            &mut |e, r| out.edit_result(e, r),
        );
        let failed = results.iter().any(|r| r.error.is_some());
        if failed {
            return Ok(false);
        }
    }
    out.usage_footer(&collected.usage);
    Ok(true)
}

/// `[agent]` and the environment, then `--provider` and `--model` on top.
pub(super) fn settings_for(
    ws: &Workspace,
    provider: Option<&str>,
    model: Option<&str>,
) -> AgentSettings {
    settings_from(ws.project.manifest.agent.as_ref(), provider, model)
}

/// Like [`settings_for`], for commands that may run outside a project (`indie eval`).
pub(super) fn settings_from(
    section: Option<&AgentSection>,
    provider: Option<&str>,
    model: Option<&str>,
) -> AgentSettings {
    let mut settings = AgentSettings::from_env(section);
    match provider {
        Some("local") => settings.provider = AgentProvider::Local,
        Some(_) => settings.provider = AgentProvider::Claude,
        None => {}
    }
    if let Some(m) = model.filter(|m| !m.trim().is_empty()) {
        if settings.provider == AgentProvider::Local {
            settings.local.model = m.trim().to_string();
        } else {
            settings.model = m.trim().to_string();
        }
    }
    settings
}

/// The model behind `settings`: a local server, or Claude with the key from the keychain or
/// the environment.
pub(super) fn make_provider(settings: &AgentSettings) -> Result<Arc<dyn Provider>> {
    if settings.provider == AgentProvider::Local {
        return Ok(Arc::new(LocalProvider::new(&settings.local)?));
    }
    let Some((key, _source)) = resolve_api_key(&KeyringStore)? else {
        bail!(
            "no API key: run `indie auth login` or set ANTHROPIC_API_KEY (`indie ask --dry-run` needs none)"
        );
    };
    Ok(Arc::new(ClaudeProvider::new(key, &settings.model)))
}

/// The project's allowlisted tools (ADR-005). The orchestrator needs a `'static` host, so the
/// host shares ownership of the workspace.
fn make_host(ws: Arc<Workspace>) -> Arc<dyn ToolHost> {
    Arc::new(indie_core::toolhost::IndieToolHost::shared(ws))
}

/// Ctrl+C cancels the turn (and any running tool, which shares the token). Pressing it again,
/// or while a prompt is waiting for input, exits immediately with status 130.
pub(super) fn install_ctrl_c() -> (CancelToken, Arc<AtomicBool>) {
    let cancel = CancelToken::new();
    let prompting = Arc::new(AtomicBool::new(false));
    let (c, p) = (cancel.clone(), prompting.clone());
    let _ = ctrlc::set_handler(move || {
        if p.load(Ordering::SeqCst) || c.is_cancelled() {
            exit(130);
        }
        c.cancel();
    });
    (cancel, prompting)
}

#[derive(Default)]
struct Collected {
    edits: Vec<ProposedEdit>,
    usage: Usage,
}

async fn consume(mut rx: mpsc::UnboundedReceiver<AgentEvent>, out: Output) -> Collected {
    let mut c = Collected::default();
    while let Some(event) = rx.recv().await {
        out.event(&event);
        match event {
            AgentEvent::ToolCallResult {
                data: Some(d),
                is_error: false,
                ..
            } => c.edits.extend(extract_proposed_edits(&d)),
            AgentEvent::Usage { usage } => {
                let add = |a: &mut Option<u64>, b: Option<u64>| {
                    if let Some(b) = b {
                        *a = Some(a.unwrap_or(0) + b);
                    }
                };
                add(&mut c.usage.input_tokens, usage.input_tokens);
                add(&mut c.usage.output_tokens, usage.output_tokens);
                add(
                    &mut c.usage.cache_creation_input_tokens,
                    usage.cache_creation_input_tokens,
                );
                add(
                    &mut c.usage.cache_read_input_tokens,
                    usage.cache_read_input_tokens,
                );
            }
            _ => {}
        }
    }
    c
}

#[derive(Debug, PartialEq, Eq)]
struct EditResult {
    path: String,
    applied: bool,
    error: Option<String>,
}

/// Shows each edit, asks `Apply? [y/N]` on `prompt`, reads the answer from `input`, and applies
/// only on an explicit `y` / `yes`. End of input, anything else, or an empty line declines.
fn review_edits(
    root: &Path,
    edits: &[ProposedEdit],
    input: &mut dyn BufRead,
    prompt: &mut dyn Write,
    show: &mut dyn FnMut(&ProposedEdit),
    done: &mut dyn FnMut(&ProposedEdit, &EditResult),
) -> Vec<EditResult> {
    let mut results = Vec::new();
    for edit in edits {
        show(edit);
        let _ = write!(prompt, "Apply {}? [y/N] ", edit.path);
        let _ = prompt.flush();
        let mut answer = String::new();
        let read = input.read_line(&mut answer).unwrap_or(0);
        let yes = read > 0 && matches!(answer.trim().to_lowercase().as_str(), "y" | "yes");
        let result = if yes {
            match apply_edit(root, edit) {
                Ok(()) => EditResult {
                    path: edit.path.clone(),
                    applied: true,
                    error: None,
                },
                Err(e) => EditResult {
                    path: edit.path.clone(),
                    applied: false,
                    error: Some(e.to_string()),
                },
            }
        } else {
            let _ = writeln!(prompt);
            EditResult {
                path: edit.path.clone(),
                applied: false,
                error: None,
            }
        };
        done(edit, &result);
        results.push(result);
    }
    results
}

/// Human or NDJSON output.
struct Output {
    json: bool,
    quiet: bool,
    color: bool,
}

impl Output {
    fn new(json: bool, quiet: bool) -> Self {
        let color = std::io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none();
        Self { json, quiet, color }
    }

    fn dim(&self, s: &str) -> String {
        if self.color {
            format!("\x1b[2m{s}\x1b[0m")
        } else {
            s.to_string()
        }
    }

    fn event(&self, e: &AgentEvent) {
        if self.json {
            if let Ok(line) = serde_json::to_string(e) {
                println!("{line}");
            }
            return;
        }
        match e {
            AgentEvent::TextDelta { text } => {
                print!("{text}");
                let _ = std::io::stdout().flush();
            }
            AgentEvent::ToolCallStarted { name, input, .. } if !self.quiet => {
                println!(
                    "\n{}",
                    self.dim(&format!("  > {name} {}", clip(&input.to_string(), 100)))
                );
            }
            AgentEvent::ToolCallResult {
                output,
                is_error,
                data,
                ..
            } if !self.quiet => {
                let first = output.lines().next().unwrap_or("");
                // A lint/sim/synth run that finds design problems is a normal tool result
                // (is_error = false); its run record says `ok: false`.
                let run_failed = data
                    .as_ref()
                    .and_then(|d| d.get("ok"))
                    .and_then(|v| v.as_bool())
                    == Some(false);
                let label = if *is_error {
                    "error"
                } else if run_failed {
                    "failed"
                } else {
                    "ok"
                };
                println!(
                    "{}",
                    self.dim(&format!("  < {label}: {}", clip(first, 100)))
                );
            }
            AgentEvent::Notice { message } => eprintln!("\nnote: {message}"),
            AgentEvent::Error { message } => eprintln!("\nerror: {message}"),
            _ => {}
        }
    }

    /// Ends the streamed text with a newline.
    fn finish_stream(&self) {
        if !self.json {
            println!();
        }
    }

    fn note(&self, msg: &str) {
        if self.json {
            // The Cancelled event was already emitted.
        } else {
            eprintln!("{msg}");
        }
    }

    fn show_edit(&self, e: &ProposedEdit) {
        if self.json {
            println!(
                "{}",
                json!({"type": "edit_proposed", "path": e.path, "rationale": e.rationale,
                       "diff": e.unified_diff})
            );
        } else {
            println!("\nProposed edit to {}: {}", e.path, e.rationale);
            println!("{}", e.unified_diff);
        }
    }

    fn edit_result(&self, e: &ProposedEdit, r: &EditResult) {
        if self.json {
            println!(
                "{}",
                json!({"type": "edit_result", "path": e.path, "applied": r.applied, "error": r.error})
            );
        } else if let Some(err) = &r.error {
            eprintln!("could not apply {}: {err}", e.path);
        } else if r.applied {
            println!("Applied {}.", e.path);
        } else {
            println!("Skipped {}.", e.path);
        }
    }

    fn usage_footer(&self, u: &Usage) {
        if self.json || self.quiet {
            return;
        }
        let n = |v: Option<u64>| v.unwrap_or(0);
        println!(
            "{}",
            self.dim(&format!(
                "tokens: {} in, {} out, {} cache read, {} cache write",
                n(u.input_tokens),
                n(u.output_tokens),
                n(u.cache_read_input_tokens),
                n(u.cache_creation_input_tokens)
            ))
        );
    }
}

fn clip(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        format!("{}...", s.chars().take(max).collect::<String>())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use indie_toolhost::edit::make_edit;

    fn setup() -> (tempfile::TempDir, ProposedEdit) {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("rtl")).unwrap();
        std::fs::write(dir.path().join("rtl/a.v"), "count + 2\n").unwrap();
        let e = make_edit(dir.path(), "rtl/a.v", "count + 1\n", "fix step").unwrap();
        (dir, e)
    }

    fn review(dir: &Path, e: &ProposedEdit, answer: &str) -> (Vec<EditResult>, String) {
        let mut prompt = Vec::new();
        let r = review_edits(
            dir,
            std::slice::from_ref(e),
            &mut answer.as_bytes(),
            &mut prompt,
            &mut |_| {},
            &mut |_, _| {},
        );
        (r, String::from_utf8(prompt).unwrap())
    }

    #[test]
    fn nothing_is_applied_unless_the_answer_is_an_explicit_yes() {
        for answer in ["", "\n", "n\n", "no\n", "maybe\n", "yy\n", " \n"] {
            let (dir, e) = setup();
            let (r, prompt) = review(dir.path(), &e, answer);
            assert!(!r[0].applied, "answer {answer:?}");
            assert_eq!(
                std::fs::read_to_string(dir.path().join("rtl/a.v")).unwrap(),
                "count + 2\n",
                "answer {answer:?}"
            );
            assert!(prompt.contains("[y/N]"));
        }
    }

    #[test]
    fn yes_applies_and_a_stale_file_is_reported() {
        for answer in ["y\n", "Y\n", "yes\n", " YES \n"] {
            let (dir, e) = setup();
            let (r, _) = review(dir.path(), &e, answer);
            assert!(r[0].applied && r[0].error.is_none(), "answer {answer:?}");
            assert_eq!(
                std::fs::read_to_string(dir.path().join("rtl/a.v")).unwrap(),
                "count + 1\n"
            );
        }
        let (dir, e) = setup();
        std::fs::write(dir.path().join("rtl/a.v"), "changed meanwhile\n").unwrap();
        let (r, _) = review(dir.path(), &e, "y\n");
        assert!(!r[0].applied);
        assert!(r[0].error.as_deref().unwrap().contains("changed since"));
        assert_eq!(
            std::fs::read_to_string(dir.path().join("rtl/a.v")).unwrap(),
            "changed meanwhile\n"
        );
    }

    #[test]
    fn each_edit_is_asked_separately() {
        let (dir, e1) = setup();
        std::fs::write(dir.path().join("rtl/b.v"), "x\n").unwrap();
        let e2 = make_edit(dir.path(), "rtl/b.v", "y\n", "b").unwrap();
        let mut prompt = Vec::new();
        let r = review_edits(
            dir.path(),
            &[e1, e2],
            &mut "y\nn\n".as_bytes(),
            &mut prompt,
            &mut |_| {},
            &mut |_, _| {},
        );
        assert_eq!(
            r.iter().map(|r| r.applied).collect::<Vec<_>>(),
            [true, false]
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join("rtl/b.v")).unwrap(),
            "x\n"
        );
    }

    #[tokio::test]
    async fn the_event_consumer_collects_edits_and_usage_but_applies_nothing() {
        use indie_agent::testing::{ScriptedProvider, Step};
        use indie_toolhost::{Effect, ToolResult, ToolSpec};

        struct ProposeHost(std::path::PathBuf);
        impl ToolHost for ProposeHost {
            fn specs(&self) -> Vec<ToolSpec> {
                vec![ToolSpec {
                    name: "propose_edit".into(),
                    description: "p".into(),
                    input_schema: json!({"type": "object"}),
                    effect: Effect::ProposesChanges,
                }]
            }
            fn call(&self, _n: &str, _i: &serde_json::Value, _c: &CancelToken) -> ToolResult {
                let e = make_edit(
                    &self.0,
                    "rtl/a.v",
                    "count + 1
",
                    "fix",
                )
                .unwrap();
                ToolResult::ok(e.unified_diff.clone()).with_data(serde_json::to_value(e).unwrap())
            }
        }

        let (dir, _) = setup();
        let provider = ScriptedProvider::new(vec![
            Step::thinking_then_tool("c1", "propose_edit", "{}"),
            Step::text("proposed"),
        ]);
        let orch = Orchestrator::new(
            Arc::new(provider),
            Arc::new(ProposeHost(dir.path().to_path_buf())),
        );
        let (tx, rx) = mpsc::unbounded_channel();
        let consumer = tokio::spawn(consume(rx, Output::new(true, true)));
        let mut history = Vec::new();
        orch.run_turn(&mut history, "fix".into(), None, CancelToken::new(), tx)
            .await
            .unwrap();
        let c = consumer.await.unwrap();
        assert_eq!(c.edits.len(), 1);
        assert_eq!(c.usage.input_tokens, Some(10));
        assert_eq!(
            std::fs::read_to_string(dir.path().join("rtl/a.v")).unwrap(),
            "count + 2
"
        );
    }
}
