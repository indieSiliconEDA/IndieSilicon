//! IHP open MPW (SG13G2). Submission is a GitHub issue on `IHP-GmbH/Open-Silicon-MPW` that
//! points at a repository with the generated IP structure (`gen_structure.py`): `doc/info.json`
//! and `release/<version>/` with the GDS and netlist. The shuttle's check is IHP's KLayout DRC
//! deck with the minimum rules ("precheck") from the PDK, plus LVS, a seal ring and fillers.
//! We run the PDK's own `run_drc.py --minimum_drc`; seal ring, fillers and LVS are on the
//! checklist (LVS is in the signoff gate).

use std::path::{Path, PathBuf};

use anyhow::Result;
use indie_exec::Arg;
use indie_signoff::Check;

use crate::shuttle::*;

pub struct Ihp;

/// The release folder name used in the package.
pub const RELEASE: &str = "v1";

const REPO: &str =
    "IHP-GmbH/Open-Silicon-MPW at 3221ec31178c44151859f12473d895cb36d74f95 (read 2026-11-30)";

impl Shuttle for Ihp {
    fn id(&self) -> &'static str {
        "ihp"
    }
    fn title(&self) -> &'static str {
        "IHP open MPW (SG13G2)"
    }
    fn supported_pdks(&self) -> &'static [&'static str] {
        &["ihp-sg13g2"]
    }
    fn template(&self, _pdk: &str) -> Option<&'static str> {
        None // the skeleton comes from IHP's gen_structure.py
    }

    fn wrap(&self, _ctx: &Ctx, _env: &dyn Env) -> Result<FlowPlan> {
        // IHP publishes no digital flow harness in the repository read; the project's own flow
        // is used. Padframe, seal ring and fillers are on the checklist.
        Ok(FlowPlan::IndieFlow)
    }

    fn run_dir(&self, ctx: &Ctx) -> Result<PathBuf> {
        let base = ctx.project_root.join("runs").join("flow");
        let name = std::fs::read_to_string(base.join("latest")).map_err(|_| {
            anyhow::anyhow!("there is no flow run yet; run `indie flow` first or pass --run")
        })?;
        Ok(base.join(name.trim()))
    }

    fn precheck(&self, ctx: &Ctx, run_dir: &Path, env: &dyn Env) -> Check {
        let gds = run_dir
            .join("final")
            .join("gds")
            .join(format!("{}.gds", ctx.top));
        if !gds.is_file() {
            return not_run(format!("{} does not exist", gds.display()));
        }
        let out_dir = ctx
            .project_root
            .join(".indie")
            .join("tapeout")
            .join("ihp-drc");
        if let Err(e) = std::fs::create_dir_all(&out_dir) {
            return not_run(e);
        }
        let pdk_root = match env.pdk_root() {
            Ok(r) => r,
            Err(e) => return not_run(format!("{e:#}")),
        };
        let mut args = base_env(&pdk_root, &ctx.pdk);
        args.push(Arg::Lit("python3".into()));
        args.push(Arg::Lit(format!(
            "{}/ihp-sg13g2/libs.tech/klayout/tech/drc/run_drc.py",
            pdk_root.trim_end_matches('/')
        )));
        args.push(Arg::PrefixedPath("--path=".into(), gds));
        args.push(Arg::Lit(format!("--topcell={}", ctx.top)));
        args.push(Arg::Lit("--minimum_drc".into()));
        args.push(Arg::PrefixedPath("--run_dir=".into(), out_dir));
        match env.run(&ToolStep {
            label: "IHP KLayout DRC, minimum rules".into(),
            args,
            cwd: ctx.project_root.clone(),
        }) {
            Ok(out) => precheck_check(
                &out,
                "IHP KLayout DRC with the minimum (precheck) rules passed",
            ),
            Err(e) => not_run(format!("{e:#}")),
        }
    }

    fn entries(&self, ctx: &Ctx, run_dir: &Path) -> Vec<Entry> {
        let mut v = common_entries(ctx, run_dir);
        let fin = run_dir.join("final");
        let top = &ctx.top;
        v.push(file(
            format!("release/{RELEASE}/{top}.gds"),
            fin.join("gds").join(format!("{top}.gds")),
            true,
        ));
        v.push(file(
            format!("release/{RELEASE}/{top}.v"),
            fin.join("nl").join(format!("{top}.nl.v")),
            true,
        ));
        v.push(file(
            "doc/info.json",
            ctx.project_root.join("doc").join("info.json"),
            true,
        ));
        v
    }

    fn checklist(&self) -> Checklist {
        Checklist {
            shuttle: self.id(),
            title: "IHP open MPW (SG13G2)",
            licence: fact(
                "Open source is not stated as a rule in the files read. Free runs are funded for non-commercial activities, and a submission is a public GitHub repository added as a submodule, so expect to publish the design (our inference).",
                false,
                "Open-Silicon-MPW Submission-process.md; IHP-Open-DesignLib docs (https://ihp-open-ip.readthedocs.io/)",
            ),
            items: vec![
                item(
                    "licence",
                    "Decide the licence of the design: the submission repository is a public GitHub submodule, and the free runs are for non-commercial use.",
                ),
                item(
                    "structure",
                    "Generate the IP repository skeleton with IHP's gen_structure.py (python3 gen_structure.py IHP <subcategory>) and keep the top cell name equal to the generated name in every view.",
                ),
                item(
                    "info-json",
                    "doc/info.json is complete and its release paths resolve (this package refuses to build without doc/info.json).",
                ),
                item(
                    "trl",
                    "The Technology Readiness Level document for your category is filled in under doc/ (templates in the TRL-templates folder).",
                ),
                item("seal-ring", "A seal ring is present in the final GDS."),
                item("fillers", "Filler cells are generated and included."),
                item(
                    "klayout-save",
                    "The release GDS is saved with the KLayout options shown in IHP's figure (fig/klayout_save.png): re-save it in KLayout if unsure.",
                ),
                item(
                    "pinout",
                    "Document the pinout and packaging (the QFN64 padframe is a separate IHP repository).",
                ),
                item("test-plan", "Describe how the chip will be tested."),
                item(
                    "submit",
                    "Open the GitHub issue 'Request for submission <Month-Year> IHP__<subcategory><4digits>' on IHP-GmbH/Open-Silicon-MPW before the deadline. This tool never contacts GitHub.",
                ),
            ],
            facts: vec![
                fact(
                    "Submission is a GitHub issue plus a .gitmodules snippet; the foundry evaluates the design and answers in the issue.",
                    true,
                    REPO,
                ),
                fact(
                    "A submission-ready GDS needs a seal ring, fillers, DRC clean including the minimum rules (ihp-sg13g2/libs.tech/klayout/tech/drc/docs/precheck_rules.md) and LVS clean against the final netlist; the foundry can reject designs with errors from that list.",
                    true,
                    REPO,
                ),
                fact(
                    "The automated check runs IHP's official KLayout DRC deck with pre-checks, and LVS when both a GDS and a netlist are referenced in doc/info.json. We run `run_drc.py --minimum_drc` from the PDK (older PDK copies only have the deprecated --precheck_drc).",
                    true,
                    "IHP-Open-PDK run_drc.py at e73adb4045731ddec21634146d536380057f6a26 (read 2026-11-30)",
                ),
                fact(
                    "IHP offers a QFN64 package with a fixed 18 sq. mm padframe in a separate repository.",
                    true,
                    "Open-Silicon-MPW Packaging.md",
                ),
                fact(
                    "Selection prefers first-time submitters and SiGe designs on SG13G2, and designs made with tools the IHP open PDK supports.",
                    true,
                    "IHP-Open-DesignLib docs (via search summary; open the page to confirm)",
                ),
                fact(
                    "Chips are loaned, and shipping is to EU/CH only.",
                    false,
                    "ROADMAP section 3.1; not found in the files read",
                ),
                fact(
                    "Deadline, price and the current run.",
                    false,
                    "https://github.com/IHP-GmbH/Open-Silicon-MPW (directories March-2026, July-2026, Oct-2026)",
                ),
                fact(
                    "The package layout (release/v1/, doc/info.json) follows IP-development-steps.md; the exact release folder naming is an assumption.",
                    false,
                    REPO,
                ),
            ],
        }
    }
}
