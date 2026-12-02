//! `indie layout`: open layouts in a native KLayout that IndieSilicon can control, render
//! thumbnails in batch mode, and show which KLayout was found. The work lives in `indie-layout`;
//! this file parses flags and prints.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use clap::Subcommand;
use indie_layout::protocol::{BoxArg, Event};
use indie_layout::{KLayout, LaunchOptions, LayoutError, ThumbnailOptions};
use serde_json::{Value, json};

use super::{Ctx, cancel_on_ctrl_c};

/// Open and control layouts in KLayout.
///
/// Finds a native KLayout (INDIE_KLAYOUT, PATH, standard install folders); WSLg is only a
/// warned fallback. With --json, `open` prints one JSON object per line: an `opened` object,
/// then the events KLayout sends (`selection`), then `closed`.
#[derive(clap::Args)]
#[command(after_help = "Examples:\n  \
indie layout find\n  \
indie layout open build/top.gds --lyp sky130.lyp --zoom 0,0,50,50\n  \
indie layout open top.gds --rdb drc.lyrdb --marker width:0\n  \
indie layout thumbnail top.gds -o top.png --size 800x600\n  \
indie layout boxes runs/flow/r1 _123_/A _130_/Y --json")]
pub struct Args {
    #[command(subcommand)]
    command: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Show which KLayout would be used.
    Find,
    /// Open a GDS/OASIS file in KLayout and stay attached until the window closes or Ctrl+C.
    Open {
        /// Layout file (.gds, .gds.gz, .oas).
        gds: PathBuf,
        /// Layer properties file (.lyp).
        #[arg(long)]
        lyp: Option<PathBuf>,
        /// Zoom to a box after opening: x1,y1,x2,y2 in microns.
        #[arg(long, value_name = "X1,Y1,X2,Y2")]
        zoom: Option<String>,
        /// Load a DRC marker database (.lyrdb) into the view.
        #[arg(long, value_name = "FILE")]
        rdb: Option<PathBuf>,
        /// With --rdb: zoom to a marker, as `category:index` (for example `space.m1:0`).
        #[arg(long, value_name = "CATEGORY:INDEX", requires = "rdb")]
        marker: Option<String>,
        /// Start a plain KLayout and return at once. IndieSilicon cannot control it afterwards.
        #[arg(long, conflicts_with_all = ["zoom", "marker"])]
        detach: bool,
    },
    /// Boxes (microns) of placed cells in a flow run, for highlighting a timing path in KLayout.
    /// Names are instances or STA pins (`_123_/A`); needs OpenROAD (batch, no GUI).
    Boxes {
        /// A LibreLane run directory (the one holding `final/`).
        run: PathBuf,
        #[arg(required = true, value_name = "NAME")]
        names: Vec<String>,
    },
    /// Render a PNG of a layout in batch mode (no window).
    Thumbnail {
        gds: PathBuf,
        /// Output PNG.
        #[arg(short, long, value_name = "PNG")]
        out: PathBuf,
        #[arg(long)]
        lyp: Option<PathBuf>,
        /// Image size as WIDTHxHEIGHT.
        #[arg(long, default_value = "512x512", value_name = "WxH")]
        size: String,
        /// Give up after this many seconds (KLayout is killed).
        #[arg(long, default_value_t = 120)]
        timeout: u64,
    },
}

pub fn run(ctx: &Ctx, args: &Args) -> Result<bool> {
    match &args.command {
        Cmd::Find => find(ctx),
        Cmd::Open {
            gds,
            lyp,
            zoom,
            rdb,
            marker,
            detach,
        } => open(
            ctx,
            &abs(ctx, gds),
            lyp.as_deref().map(|p| abs(ctx, p)),
            zoom.as_deref(),
            rdb.as_deref().map(|p| abs(ctx, p)),
            marker.as_deref(),
            *detach,
        ),
        Cmd::Boxes { run, names } => boxes(ctx, &abs(ctx, run), names),
        Cmd::Thumbnail {
            gds,
            out,
            lyp,
            size,
            timeout,
        } => thumbnail(
            ctx,
            &abs(ctx, gds),
            &abs(ctx, out),
            lyp.as_deref().map(|p| abs(ctx, p)),
            size,
            *timeout,
        ),
    }
}

fn abs(ctx: &Ctx, p: &Path) -> PathBuf {
    if p.is_absolute() {
        p.to_path_buf()
    } else {
        ctx.dir.join(p)
    }
}

fn locate(ctx: &Ctx) -> Result<KLayout> {
    let k = KLayout::locate()?;
    if !ctx.json && !ctx.quiet {
        for w in &k.warnings {
            eprintln!("warning: {w}");
        }
    }
    Ok(k)
}

fn find(ctx: &Ctx) -> Result<bool> {
    let k = locate(ctx)?;
    let version = k.version();
    if ctx.json {
        println!(
            "{}",
            json!({
                "ok": true,
                "program": k.program,
                "origin": k.origin.as_str(),
                "distro": k.distro,
                "version": version,
                "warnings": k.warnings,
            })
        );
    } else {
        println!(
            "KLayout {} at {} ({})",
            version.as_deref().unwrap_or("(unknown version)"),
            k.program.display(),
            k.origin.as_str()
        );
    }
    Ok(true)
}

fn parse_box(s: &str) -> Result<BoxArg> {
    let v: Vec<f64> = s
        .split(',')
        .map(|p| p.trim().parse::<f64>())
        .collect::<Result<_, _>>()
        .with_context(|| format!("--zoom wants four numbers x1,y1,x2,y2, got `{s}`"))?;
    let [x1, y1, x2, y2] = v[..] else {
        bail!("--zoom wants four numbers x1,y1,x2,y2, got `{s}`");
    };
    Ok(BoxArg::um(x1, y1, x2, y2))
}

fn parse_marker(s: &str) -> Result<(String, u32)> {
    let (cat, idx) = s
        .rsplit_once(':')
        .with_context(|| format!("--marker wants CATEGORY:INDEX, got `{s}`"))?;
    let idx = idx
        .parse()
        .with_context(|| format!("--marker index must be a number, got `{idx}`"))?;
    Ok((cat.to_string(), idx))
}

fn open(
    ctx: &Ctx,
    gds: &Path,
    lyp: Option<PathBuf>,
    zoom: Option<&str>,
    rdb: Option<PathBuf>,
    marker: Option<&str>,
    detach: bool,
) -> Result<bool> {
    // Validate flags before KLayout starts.
    let zoom = zoom.map(parse_box).transpose()?;
    let marker = marker.map(parse_marker).transpose()?;
    let k = locate(ctx)?;
    if !gds.is_file() {
        bail!("no such layout file: {}", gds.display());
    }

    if detach {
        let mut args: Vec<String> = Vec::new();
        if let Some(l) = &lyp {
            args.push("-l".into());
            args.push(k.host_path(l)?);
        }
        args.push(k.host_path(gds)?);
        if let Some(r) = &rdb {
            args.push("-m".into());
            args.push(k.host_path(r)?);
        }
        let child = k
            .command(&args, &[])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|source| LayoutError::Spawn {
                program: k.program.display().to_string(),
                source,
            })?;
        if ctx.json {
            println!(
                "{}",
                json!({"ok": true, "event": "opened", "detached": true, "pid": child.id(),
                       "warnings": k.warnings})
            );
        } else {
            println!(
                "KLayout started (pid {}), not controlled by indie",
                child.id()
            );
        }
        return Ok(true);
    }

    let opts = LaunchOptions {
        cancel: cancel_on_ctrl_c(),
        ..LaunchOptions::default()
    };
    let mut s = k.launch(Some(gds), lyp.as_deref(), &opts)?;
    let layout = s.info()?;
    if let Some(z) = zoom {
        s.zoom(z)?;
    }
    let mut rdb_info: Option<Value> = None;
    if let Some(r) = &rdb {
        let info = s.load_rdb(r)?;
        if let Some((cat, idx)) = &marker {
            s.select_marker(cat, *idx, Some(info.index))?;
        }
        rdb_info = Some(serde_json::to_value(&info)?);
    }
    if ctx.json {
        println!(
            "{}",
            json!({"ok": true, "event": "opened", "pid": s.pid(), "port": s.port(),
                   "layout": layout, "rdb": rdb_info, "warnings": k.warnings})
        );
    } else if !ctx.quiet {
        println!(
            "opened {} (top cell {}, {} layers); close the window or press Ctrl+C to stop",
            gds.display(),
            layout.top_cell,
            layout.layers
        );
    }

    loop {
        match s.wait_event(Duration::from_millis(250)) {
            Ok(Some(Event::Closed)) => break,
            Ok(Some(e)) => print_event(ctx, &e),
            Ok(None) => {}
            Err(LayoutError::Cancelled) => {
                if !ctx.json {
                    println!("interrupted, closing KLayout");
                }
                break;
            }
            Err(e) => return Err(e.into()),
        }
    }
    drop(s); // kills the KLayout process tree if it is still running
    if ctx.json {
        println!("{}", json!({"ok": true, "event": "closed"}));
    }
    Ok(true)
}

fn print_event(ctx: &Ctx, e: &Event) {
    if ctx.json {
        if let Ok(v) = serde_json::to_string(e) {
            println!("{v}");
        }
        return;
    }
    if ctx.quiet {
        return;
    }
    if let Event::Selection {
        count,
        layer,
        area,
        cell,
        ..
    } = e
    {
        match (count, layer, area) {
            (0, ..) => println!("selection cleared"),
            (n, Some(l), Some(b)) => println!(
                "selected {n} object(s); first: layer {l}{} box {:.3},{:.3} .. {:.3},{:.3} um",
                cell.as_deref()
                    .map(|c| format!(" in {c}"))
                    .unwrap_or_default(),
                b[0],
                b[1],
                b[2],
                b[3]
            ),
            (n, ..) => println!("selected {n} object(s)"),
        }
    }
}

fn parse_size(s: &str) -> Result<(u32, u32)> {
    let (w, h) = s
        .split_once(['x', 'X'])
        .with_context(|| format!("--size wants WIDTHxHEIGHT, got `{s}`"))?;
    Ok((
        w.trim()
            .parse()
            .with_context(|| format!("bad width in `{s}`"))?,
        h.trim()
            .parse()
            .with_context(|| format!("bad height in `{s}`"))?,
    ))
}

fn boxes(ctx: &Ctx, run: &Path, names: &[String]) -> Result<bool> {
    let ws = indie_core::Workspace::open(&ctx.dir)?;
    let tool = ws.toolchain.resolve("openroad")?;
    let files = indie_layout::RunFiles::find(run)?;
    let idx = indie_layout::instances::load_or_build(&tool, &files, &cancel_on_ctrl_c())?;
    let (found, missing) = idx.boxes_for(names);
    if ctx.json {
        println!(
            "{}",
            json!({"ok": true, "run": run, "boxes": found, "missing": missing})
        );
    } else {
        for b in &found {
            let a = b.bbox;
            println!(
                "{} {} {},{},{},{}",
                b.instance, b.master, a[0], a[1], a[2], a[3]
            );
        }
        for m in &missing {
            eprintln!("not an instance: {m}");
        }
    }
    Ok(missing.is_empty())
}

fn thumbnail(
    ctx: &Ctx,
    gds: &Path,
    out: &Path,
    lyp: Option<PathBuf>,
    size: &str,
    timeout: u64,
) -> Result<bool> {
    let (width, height) = parse_size(size)?;
    let k = locate(ctx)?;
    let mut opts = ThumbnailOptions::new(gds, out);
    opts.width = width;
    opts.height = height;
    opts.lyp = lyp;
    opts.timeout = Duration::from_secs(timeout);
    let r = k.thumbnail(&opts, &cancel_on_ctrl_c())?;
    if ctx.json {
        println!(
            "{}",
            json!({"ok": true, "png": r.png, "width": r.width, "height": r.height,
                   "top_cell": r.top_cell, "duration_ms": r.duration_ms, "warnings": k.warnings})
        );
    } else {
        println!(
            "wrote {} ({}x{}, {} ms)",
            r.png.display(),
            r.width,
            r.height,
            r.duration_ms
        );
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_flags() {
        assert_eq!(
            parse_box("0, 1,2.5,3").unwrap(),
            BoxArg::um(0.0, 1.0, 2.5, 3.0)
        );
        assert!(parse_box("1,2,3").is_err());
        assert!(parse_box("a,b,c,d").is_err());
        assert_eq!(parse_marker("space.m1:3").unwrap(), ("space.m1".into(), 3));
        assert!(parse_marker("nocolon").is_err());
        assert_eq!(parse_size("800x600").unwrap(), (800, 600));
        assert!(parse_size("800").is_err());
    }
}
