//! Tiny Tapeout (sky130, IHP and GF variants). The harness is Tiny Tapeout's own
//! `tt-support-tools` at a pinned commit: `tt_tool.py` builds the tile config and hardens with
//! LibreLane, `--create-tt-submission` writes `tt_submission/`, and `precheck/precheck.py` is
//! the precheck the shuttle's GitHub action runs. We do not copy tile geometry: it lives in
//! their tool.

use std::path::{Path, PathBuf};

use anyhow::{Result, bail};
use indie_exec::Arg;
use indie_signoff::Check;

use crate::shuttle::*;
use crate::tools::TT_SUPPORT_TOOLS;

pub struct TinyTapeout;

const DOCS: &str = "https://tinytapeout.com/faq/";
const TEMPLATES: &str = "github.com/TinyTapeout/tt{sky,ihp,gf}-verilog-template (read 2026-11-30)";
const ACTION: &str = "the templates' .github/workflows/gds.yaml (read 2026-11-30)";

/// Tile counts the 2026-11-30 templates list as valid, per PDK. `info.yaml` is checked against
/// these before a long run; Tiny Tapeout's own tool has the final say.
fn tiles(pdk: &str) -> &'static [&'static str] {
    match pdk {
        "sky130A" => &["1x1", "1x2", "2x2", "3x2", "4x2", "6x2", "8x2"],
        "ihp-sg13g2" => &[
            "1x1", "1x2", "2x2", "3x2", "4x2", "6x2", "8x2", "3x4", "4x4", "5x4", "6x4", "8x4",
        ],
        "gf180mcuD" => &["1x1", "1x2", "2x2", "3x2", "4x2", "3x4", "4x4"],
        _ => &[],
    }
}

/// `key: "value"` on a line of `info.yaml` (a flat read: the file is TT's fixed template).
pub fn yaml_scalar(text: &str, key: &str) -> Option<String> {
    text.lines().find_map(|l| {
        let (k, v) = l.trim().split_once(':')?;
        (k.trim() == key).then(|| {
            let v = v.split('#').next().unwrap_or("").trim();
            v.trim_matches('"').trim_matches('\'').to_string()
        })
    })
}

/// HEAD points at a branch that exists (loose or packed) or is a detached hash.
fn has_commit(root: &Path) -> bool {
    let git = root.join(".git");
    let Ok(head) = std::fs::read_to_string(git.join("HEAD")) else {
        return false;
    };
    match head.trim().strip_prefix("ref: ") {
        None => !head.trim().is_empty(),
        Some(r) => {
            git.join(r).is_file()
                || std::fs::read_to_string(git.join("packed-refs"))
                    .is_ok_and(|p| p.lines().any(|l| l.ends_with(&format!(" {r}"))))
        }
    }
}

fn validate(ctx: &Ctx) -> Result<()> {
    let info = ctx.project_root.join("info.yaml");
    let text = std::fs::read_to_string(&info).map_err(|_| {
        anyhow::anyhow!("{} not found: a Tiny Tapeout project starts from `indie new <name> --template tt_sky130` (or tt_ihp, tt_gf)", info.display())
    })?;
    // tt_tool --harden records the project's git remote (commit_id.json) and fails without one.
    let git_config =
        std::fs::read_to_string(ctx.project_root.join(".git").join("config")).unwrap_or_default();
    if !git_config.contains("[remote") {
        bail!(
            "Tiny Tapeout's tool needs the project to be a git repository with a remote: run `git init` and `git remote add origin <your GitHub repository URL>`"
        );
    }
    if !has_commit(&ctx.project_root) {
        bail!(
            "Tiny Tapeout's tool records the commit hash: commit the project first (`git add -A && git commit`)"
        );
    }
    let top = yaml_scalar(&text, "top_module").unwrap_or_default();
    if !top.starts_with("tt_um_") {
        bail!("info.yaml: top_module \"{top}\" must start with tt_um_");
    }
    if top != ctx.top {
        bail!(
            "info.yaml top_module \"{top}\" differs from [project] top \"{}\" in indie.toml",
            ctx.top
        );
    }
    let tiles_value = yaml_scalar(&text, "tiles").unwrap_or_default();
    if !tiles(&ctx.pdk).contains(&tiles_value.as_str()) {
        bail!(
            "info.yaml: tiles \"{tiles_value}\" is not one of {:?} for {} (list from the 2026-11-30 template; check the current one)",
            tiles(&ctx.pdk),
            ctx.pdk
        );
    }
    Ok(())
}

impl Shuttle for TinyTapeout {
    fn id(&self) -> &'static str {
        "tinytapeout"
    }
    fn title(&self) -> &'static str {
        "Tiny Tapeout"
    }
    fn supported_pdks(&self) -> &'static [&'static str] {
        &["sky130A", "ihp-sg13g2", "gf180mcuD"]
    }
    fn template(&self, pdk: &str) -> Option<&'static str> {
        match pdk {
            "sky130A" => Some("tt_sky130"),
            "ihp-sg13g2" => Some("tt_ihp"),
            "gf180mcuD" => Some("tt_gf"),
            _ => None,
        }
    }

    fn wrap(&self, ctx: &Ctx, env: &dyn Env) -> Result<FlowPlan> {
        validate(ctx)?;
        let tool = env.tool_dir(&TT_SUPPORT_TOOLS)?;
        let deps = ensure_pydeps(ctx, env, &tool.join("requirements.txt"))?;
        let pdk_root = env.pdk_root()?;
        let step = |label: &str, flags: &[&str]| {
            let mut args = base_env(&pdk_root, &ctx.pdk);
            args.push(Arg::PrefixedPath("PYTHONPATH=".into(), deps.clone()));
            // The project is a bind mount owned by another user: git refuses it otherwise.
            args.push(Arg::Lit("GIT_CONFIG_COUNT=2".into()));
            args.push(Arg::Lit("GIT_CONFIG_KEY_0=safe.directory".into()));
            args.push(Arg::Lit("GIT_CONFIG_KEY_1=safe.directory".into()));
            args.push(Arg::PrefixedPath(
                "GIT_CONFIG_VALUE_1=".into(),
                tool.clone(),
            ));
            args.push(Arg::PrefixedPath(
                "GIT_CONFIG_VALUE_0=".into(),
                ctx.project_root.clone(),
            ));
            args.push(Arg::Lit("python3".into()));
            args.push(Arg::Path(tool.join("tt_tool.py")));
            args.extend(flags.iter().map(|f| Arg::Lit(f.to_string())));
            args.extend(["--pdk", ctx.pdk.as_str()].map(|s| Arg::Lit(s.into())));
            ToolStep {
                label: label.into(),
                args,
                cwd: ctx.project_root.clone(),
            }
        };
        Ok(FlowPlan::Harness {
            files: Vec::new(),
            steps: vec![
                step("tt_tool --create-user-config", &["--create-user-config"]),
                step("tt_tool --harden", &["--harden", "--no-docker"]),
                step(
                    "tt_tool --create-tt-submission",
                    &["--create-tt-submission"],
                ),
            ],
        })
    }

    fn run_dir(&self, ctx: &Ctx) -> Result<PathBuf> {
        Ok(ctx.project_root.join("runs").join("wokwi"))
    }

    fn precheck(&self, ctx: &Ctx, _run_dir: &Path, env: &dyn Env) -> Check {
        let gds = ctx
            .project_root
            .join("tt_submission")
            .join(format!("{}.gds", ctx.top));
        if !gds.is_file() {
            return not_run(format!(
                "{} does not exist (run without --package-only first)",
                gds.display()
            ));
        }
        let go = || -> Result<Check> {
            let tool = env.tool_dir(&TT_SUPPORT_TOOLS)?;
            let pre = tool.join("precheck");
            let deps = ensure_pydeps(ctx, env, &pre.join("requirements.txt"))?;
            let mut args = base_env(&env.pdk_root()?, &ctx.pdk);
            args.push(Arg::PrefixedPath("PYTHONPATH=".into(), deps));
            args.push(Arg::Lit("python3".into()));
            args.push(Arg::Path(pre.join("precheck.py")));
            args.push(Arg::Lit("--gds".into()));
            args.push(Arg::Path(gds.clone()));
            args.push(Arg::Lit("--tech".into()));
            args.push(Arg::Lit(ctx.pdk.clone()));
            let out = env.run(&ToolStep {
                label: "Tiny Tapeout precheck".into(),
                args,
                cwd: pre.clone(),
            })?;
            let mut c = precheck_check(
                &out,
                "Tiny Tapeout precheck (tt-support-tools precheck.py) passed",
            );
            c.source_reports
                .push(pre.join("reports").join("results.md"));
            Ok(c)
        };
        go().unwrap_or_else(|e| not_run(format!("{e:#}")))
    }

    fn entries(&self, ctx: &Ctx, run_dir: &Path) -> Vec<Entry> {
        let mut v = common_entries(ctx, run_dir);
        // Tiny Tapeout's gate-level netlist is `tt_submission/<top>.v`.
        for e in &mut v {
            if e.zip_path.starts_with("netlist/") {
                e.required = false;
            }
        }
        let p = &ctx.project_root;
        v.push(file("info.yaml", p.join("info.yaml"), true));
        v.push(dir("src", p.join("src"), true));
        v.push(file("docs/info.md", p.join("docs").join("info.md"), true));
        v.push(file("LICENSE", p.join("LICENSE"), true));
        v.push(dir("tt_submission", p.join("tt_submission"), true));
        v.push(file(
            "tt_submission/pdk.json",
            p.join("tt_submission").join("pdk.json"),
            true,
        ));
        v
    }

    fn checklist(&self) -> Checklist {
        Checklist {
            shuttle: self.id(),
            title: "Tiny Tapeout",
            licence: fact(
                "Tiny Tapeout projects must be open source: keep a LICENSE file in the project (the template ships Apache-2.0) and publish the repository.",
                true,
                "the project brief for this tool (task 8B). The FAQ page read on 2026-11-30 does not repeat it; it only says the templates are Apache-2.0 by default",
            ),
            items: vec![
                item(
                    "licence",
                    "LICENSE is in the project and the sources may be published.",
                ),
                item(
                    "pinout",
                    "info.yaml `pinout:` names every used ui/uo/uio pin (all 24 keys stay; leave unused ones empty). Check it against your board.",
                ),
                item(
                    "test-plan",
                    "docs/info.md says how to test the chip, and `test/` (cocotb) passes in RTL and gate-level.",
                ),
                item(
                    "tile-size",
                    "`tiles:` in info.yaml is the size you want to pay for.",
                ),
                item(
                    "submit",
                    "Submit at https://app.tinytapeout.com/ with the project's GitHub repository. Tiny Tapeout will not accept a project whose own GDS action fails.",
                ),
                item(
                    "deadline",
                    "Check the current shuttle's deadline and price on the Tiny Tapeout site; they are not in this tool.",
                ),
            ],
            facts: vec![
                fact(
                    "Tile sizes: SKY about 167x108 um, IHP about 202x155 um, GF about 340x160 um per tile; valid tile counts are listed per PDK in the template's info.yaml.",
                    true,
                    TEMPLATES,
                ),
                fact(
                    "Every project has 8 dedicated inputs (ui), 8 dedicated outputs (uo) and 8 bidirectional pins (uio), plus ena, clk and rst_n.",
                    true,
                    TEMPLATES,
                ),
                fact(
                    "The top module name must start with tt_um_.",
                    true,
                    TEMPLATES,
                ),
                fact(
                    "GDS action tags in the templates: ttsky26d (sky130A), ttihp27a (ihp-sg13g2 or ihp-sg13cmos5l), ttgf26c (gf180mcuD).",
                    true,
                    ACTION,
                ),
                fact(
                    "The IHP template builds with pdk ihp-sg13cmos5l (comment: or ihp-sg13g2). This tool supports ihp-sg13g2 only, because that is the catalogue PDK.",
                    false,
                    "TinyTapeout/ttihp-verilog-template gds.yaml; ask which PDK the open IHP shuttle uses",
                ),
                fact(
                    "The precheck runs magic 8.3.568 and KLayout 0.30.4 per precheck/tool-versions.json, and the PDK versions pinned in tt-gds-action/precheck. Our engine image has other versions, so a pass here is a strong hint, not proof; the shuttle's own GitHub action decides.",
                    true,
                    "tt-support-tools precheck/tool-versions.json and tt-gds-action precheck/action.yml (read 2026-11-30)",
                ),
                fact(
                    "The shuttle action hardens sky130A with LibreLane 3.0.14; the engine image has LibreLane 3.1.0.dev6.",
                    true,
                    "tt-gds-action action.yml (read 2026-11-30)",
                ),
                fact(
                    "Submission goes through app.tinytapeout.com; the project can be updated until the shuttle deadline.",
                    true,
                    DOCS,
                ),
                fact(
                    "Deadlines and prices.",
                    false,
                    "https://tinytapeout.com/chips/ and the price calculator",
                ),
            ],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_flat_yaml_scalars() {
        let t = "project:\n  tiles: \"2x2\"          # Valid\n  top_module:  \"tt_um_x\"\n";
        assert_eq!(yaml_scalar(t, "tiles").as_deref(), Some("2x2"));
        assert_eq!(yaml_scalar(t, "top_module").as_deref(), Some("tt_um_x"));
        assert_eq!(yaml_scalar(t, "nope"), None);
    }

    #[test]
    fn tile_lists_differ_per_pdk() {
        assert!(tiles("sky130A").contains(&"8x2") && !tiles("sky130A").contains(&"4x4"));
        assert!(tiles("ihp-sg13g2").contains(&"8x4"));
        assert!(tiles("gf180mcuD").contains(&"4x4") && !tiles("gf180mcuD").contains(&"6x2"));
        assert!(tiles("asap7").is_empty());
    }
}
