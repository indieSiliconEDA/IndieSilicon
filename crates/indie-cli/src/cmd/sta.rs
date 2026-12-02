//! `indie sta` (OpenSTA timing of a mapped netlist) and `indie gls` (gate-level simulation).

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use indie_core::gls::GlsOptions;
use indie_core::sta::{PdkFile, StaOptions};
use indie_core::{CancelToken, Workspace};
use indie_pdk::paths::resolve;
use indie_pdk::{Catalog, Corner, Inventory, OpenOptions, PdkManager, PdkPaths};

use super::{Ctx, cancel_on_ctrl_c};

/// Where the PDK files come from. Default: the PDK named in `[pdk]` of indie.toml, found
/// by `indie pdk paths`.
#[derive(clap::Args)]
pub struct PdkArgs {
    /// PDK name (default: `[pdk] name` of indie.toml).
    #[arg(long)]
    pdk: Option<String>,
    /// Standard cell library (default: the PDK's default).
    #[arg(long)]
    std_cell_lib: Option<String>,
    /// Use a PDK_ROOT directory on this machine (holding e.g. `sky130A/`) instead of the
    /// installed one. It must be visible to the backend (inside the project, or a mount).
    #[arg(long)]
    pdk_root: Option<PathBuf>,
}

#[derive(clap::Args)]
pub struct StaArgs {
    #[command(flatten)]
    pdk: PdkArgs,
    /// Netlist to time (default: `netlist.v` of the latest synth run).
    #[arg(long)]
    netlist: Option<PathBuf>,
    /// Liberty file(s), instead of the PDK's.
    #[arg(long)]
    liberty: Vec<PathBuf>,
    /// PDK corner for the Liberty file.
    #[arg(long, value_enum, default_value = "typical")]
    corner: CornerArg,
    /// Clock period in ns (default: `[constraints] clock_period_ns`).
    #[arg(long)]
    period: Option<f64>,
    /// Paths to report per check.
    #[arg(long, default_value_t = 5)]
    paths: usize,
}

#[derive(clap::Args)]
pub struct GlsArgs {
    #[command(flatten)]
    pdk: PdkArgs,
    /// Netlist to simulate (default: `netlist.v` of the latest synth run).
    #[arg(long)]
    netlist: Option<PathBuf>,
    /// Cell Verilog model file(s), instead of the PDK's.
    #[arg(long)]
    cell_models: Vec<PathBuf>,
    /// Value of `-DUNIT_DELAY=` for the functional models.
    #[arg(long, default_value = indie_core::gls::DEFAULT_UNIT_DELAY)]
    unit_delay: String,
}

#[derive(Clone, Copy, clap::ValueEnum)]
enum CornerArg {
    Typical,
    Fast,
    Slow,
}

impl From<CornerArg> for Corner {
    fn from(c: CornerArg) -> Corner {
        match c {
            CornerArg::Typical => Corner::Typical,
            CornerArg::Fast => Corner::Fast,
            CornerArg::Slow => Corner::Slow,
        }
    }
}

pub fn sta(ctx: &Ctx, args: &StaArgs) -> Result<bool> {
    let ws = Workspace::open(&ctx.dir)?;
    let corner = Corner::from(args.corner);
    let liberty = if args.liberty.is_empty() {
        let p = pdk_paths(&ws, &args.pdk)?;
        let files = p.paths.liberty(corner);
        if files.is_empty() {
            bail!(
                "{} has no Liberty file for the {corner} corner",
                p.paths.pdk
            );
        }
        files.iter().map(|f| p.file(f)).collect()
    } else {
        args.liberty.iter().map(|f| host_file(f)).collect()
    };
    let opts = StaOptions {
        netlist: args.netlist.as_deref().map(abs),
        liberty,
        period_ns: args.period,
        paths: Some(args.paths),
    };
    let record = ws.sta(&opts, cancel_on_ctrl_c(), &|e| ctx.printer.event(e))?;
    ctx.printer.record(&ws.project, &record);
    Ok(record.ok)
}

pub fn gls(ctx: &Ctx, args: &GlsArgs) -> Result<bool> {
    let ws = Workspace::open(&ctx.dir)?;
    let cell_models = if args.cell_models.is_empty() {
        let p = pdk_paths(&ws, &args.pdk)?;
        let Some(models) = p.paths.verilog.first() else {
            bail!("{} has no cell Verilog models", p.paths.pdk);
        };
        let mut files = Vec::new();
        // SkyWater's models use UDPs that live in `primitives.v` next to them.
        if let Some((dir, name)) = models.rsplit_once('/')
            && name.starts_with("sky130_fd_sc_")
        {
            let prim = format!("{dir}/primitives.v");
            if p.host_root.is_none() || Path::new(&prim).is_file() {
                files.push(p.file(&prim));
            }
        }
        files.push(p.file(models));
        files
    } else {
        args.cell_models.iter().map(|f| host_file(f)).collect()
    };
    let opts = GlsOptions {
        netlist: args.netlist.as_deref().map(abs),
        cell_models,
        unit_delay: Some(args.unit_delay.clone()),
    };
    let record = ws.gls(&opts, cancel_on_ctrl_c(), &|e| ctx.printer.event(e))?;
    ctx.printer.record(&ws.project, &record);
    Ok(record.ok)
}

fn abs(p: &Path) -> PathBuf {
    std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf())
}

fn host_file(p: &Path) -> PdkFile {
    PdkFile::Host(abs(p))
}

struct Resolved {
    paths: PdkPaths,
    /// Set when the files are on this machine (`--pdk-root`), not inside the backend.
    host_root: Option<PathBuf>,
}

impl Resolved {
    fn file(&self, f: &str) -> PdkFile {
        match self.host_root {
            Some(_) => PdkFile::Host(PathBuf::from(f)),
            None => PdkFile::Backend(f.to_string()),
        }
    }
}

fn pdk_paths(ws: &Workspace, args: &PdkArgs) -> Result<Resolved> {
    let manifest_pdk = ws.project.manifest.pdk.as_ref();
    let name = args
        .pdk
        .clone()
        .or_else(|| manifest_pdk.map(|p| p.name.clone()))
        .context("no PDK: pass --pdk NAME or add a [pdk] section to indie.toml")?;
    let lib = args
        .std_cell_lib
        .clone()
        .or_else(|| manifest_pdk.and_then(|p| p.std_cell_lib.clone()));
    if let Some(root) = &args.pdk_root {
        let root = abs(root);
        let pdk = Catalog::embedded().find(&name)?;
        let dir = root.join(&pdk.dir);
        let inv =
            Inventory::from_host_dir(&dir).with_context(|| format!("reading {}", dir.display()))?;
        let paths = resolve(pdk, &root.to_string_lossy(), lib.as_deref(), &inv)?;
        return Ok(Resolved {
            paths,
            host_root: Some(root),
        });
    }
    let manager = PdkManager::open(&ws.toolchain, &OpenOptions::default())?;
    let paths = manager.paths(&name, lib.as_deref(), &CancelToken::new())?;
    Ok(Resolved {
        paths,
        host_root: None,
    })
}
