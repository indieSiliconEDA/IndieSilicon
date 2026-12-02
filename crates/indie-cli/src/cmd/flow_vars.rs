//! `indie flow vars`: the flow's configuration variables (task 6D). Lists LibreLane's real
//! variable metadata (or the curated ORFS list), checks `[flow.config]` of the project, and
//! sets or removes keys in `indie.toml` without touching its comments. The logic is in
//! `indie_flow::variables`; the desktop app's config editor uses the same functions.

use anyhow::{Context, Result, anyhow, bail};
use indie_flow::variables::{
    Issue, Level, VariableSet, edit_config, parse_value, read_config, variables,
};
use indie_flow::{EngineKind, select_engine};
use indie_pdk::Catalog;
use indie_project::Project;
use serde_json::{Map, json};

use super::Ctx;

/// List, check and edit the flow configuration variables.
#[derive(clap::Args)]
#[command(after_help = "Examples:\n  \
indie flow vars --filter density      variables that mention density\n  \
indie flow vars --check               check [flow.config] in indie.toml\n  \
indie flow vars --set PL_TARGET_DENSITY_PCT=60 --unset FP_CORE_UTIL\n  \
indie --json flow vars                the full metadata as JSON")]
pub struct VarsArgs {
    /// `librelane` or `orfs`. Default: the engine of the project's PDK, else librelane.
    #[arg(long, value_name = "ENGINE")]
    engine: Option<String>,
    /// Only variables whose name or description contains this text.
    #[arg(long, value_name = "TEXT")]
    filter: Option<String>,
    /// Check `[flow.config]` against the variable types (status 1 on a type error).
    #[arg(long)]
    check: bool,
    /// Set a key in `[flow.config]`. The value is TOML (`60`, `0.5`, `true`, `"text"`, `[0, 0, 90, 90]`).
    #[arg(long = "set", value_name = "NAME=VALUE")]
    set: Vec<String>,
    /// Remove a key from `[flow.config]` (back to the default).
    #[arg(long, value_name = "NAME")]
    unset: Vec<String>,
}

pub fn run(ctx: &Ctx, args: &VarsArgs) -> Result<bool> {
    let project = Project::discover(&ctx.dir);
    let engine = match (&args.engine, &project) {
        (Some(e), _) => parse_engine(e)?,
        (None, Ok(p)) => project_engine(p)?,
        (None, Err(_)) => EngineKind::Librelane,
    };
    let set = variables(engine);
    if !args.set.is_empty() || !args.unset.is_empty() {
        return edit(ctx, set, &project?, args);
    }
    if args.check {
        return check(ctx, set, &project?);
    }
    list(ctx, set, args.filter.as_deref())
}

fn parse_engine(s: &str) -> Result<EngineKind> {
    match s {
        "librelane" => Ok(EngineKind::Librelane),
        "orfs" => Ok(EngineKind::Orfs),
        other => bail!("--engine {other}: use librelane or orfs"),
    }
}

fn project_engine(project: &Project) -> Result<EngineKind> {
    let Some(pdk) = project.manifest.pdk.as_ref() else {
        return Ok(EngineKind::Librelane);
    };
    let flow = project.manifest.flow.clone().unwrap_or_default();
    select_engine(&flow.engine, Catalog::embedded().find(&pdk.name)?)
}

fn list(ctx: &Ctx, set: &VariableSet, filter: Option<&str>) -> Result<bool> {
    let needle = filter.map(str::to_lowercase);
    let mut shown = set.clone();
    shown.variables.retain(|v| {
        needle.as_ref().is_none_or(|n| {
            v.name.to_lowercase().contains(n) || v.description.to_lowercase().contains(n)
        })
    });
    if ctx.json {
        println!("{}", serde_json::to_string_pretty(&shown)?);
        return Ok(true);
    }
    if !set.verified {
        println!("note: {}", set.note.as_deref().unwrap_or("not verified"));
    }
    println!("{} variables ({} flow)", shown.variables.len(), set.flow);
    for v in &shown.variables {
        let default = if v.default.is_null() {
            "-".into()
        } else {
            v.default.to_string()
        };
        println!(
            "  {:<34} {:<12} default {:<10} from {:<8} {}",
            v.name,
            v.stage,
            default,
            v.first_step,
            v.ty.label()
        );
    }
    Ok(true)
}

fn read_toml(project: &Project) -> Result<(std::path::PathBuf, String)> {
    let path = project.root().join("indie.toml");
    let text =
        std::fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
    Ok((path, text))
}

fn print_issues(issues: &[Issue]) {
    for i in issues {
        let level = if i.level == Level::Error {
            "error"
        } else {
            "warning"
        };
        println!("{level}: {}: {}", i.name, i.message);
    }
}

fn check(ctx: &Ctx, set: &VariableSet, project: &Project) -> Result<bool> {
    let (_, text) = read_toml(project)?;
    let issues = set.check(&read_config(&text)?);
    let ok = !issues.iter().any(|i| i.level == Level::Error);
    if ctx.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({ "ok": ok, "issues": issues }))?
        );
    } else if issues.is_empty() {
        println!("[flow.config] is fine");
    } else {
        print_issues(&issues);
    }
    Ok(ok)
}

fn edit(ctx: &Ctx, set: &VariableSet, project: &Project, args: &VarsArgs) -> Result<bool> {
    let mut changes = Map::new();
    for pair in &args.set {
        let (name, raw) = pair
            .split_once('=')
            .ok_or_else(|| anyhow!("--set {pair}: use NAME=VALUE"))?;
        changes.insert(name.trim().to_string(), parse_value(raw));
    }
    let (path, text) = read_toml(project)?;
    let new = edit_config(&text, &changes, &args.unset)?;
    // Only the keys just set must be valid: an old mistake elsewhere must not block a fix.
    let issues: Vec<Issue> = set
        .check(&read_config(&new)?)
        .into_iter()
        .filter(|i| changes.contains_key(&i.name))
        .collect();
    let ok = !issues.iter().any(|i| i.level == Level::Error);
    if ok {
        std::fs::write(&path, &new).with_context(|| format!("writing {}", path.display()))?;
    }
    let names: Vec<String> = changes.keys().chain(args.unset.iter()).cloned().collect();
    let invalidation = set.invalidation(&names);
    if ctx.json {
        let out =
            json!({ "ok": ok, "written": ok, "invalidation": invalidation, "issues": issues });
        println!("{}", serde_json::to_string_pretty(&out)?);
    } else {
        print_issues(&issues);
        match (ok, invalidation) {
            (false, _) => println!("indie.toml was not changed"),
            (true, Some(i)) => println!(
                "indie.toml updated. Rerun with `indie flow --from {}` ({} of {} steps)",
                i.from, i.rerun, i.total
            ),
            (true, None) => println!("indie.toml updated"),
        }
    }
    Ok(ok)
}
