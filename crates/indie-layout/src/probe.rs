//! One KLayout session for the project, driven by what the user clicks in the app: a DRC marker,
//! the cells of a timing path, or a selection made in KLayout itself.
//!
//! The manager does not know how a session is started: it gets a launcher. The app passes one
//! that starts the real KLayout (killed with its process tree when the session is dropped);
//! tests pass one that connects to a fake bridge, so no window ever opens.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;

use crate::instances::{InstanceIndex, source_of};
use crate::protocol::{BoxArg, Event, LayoutInfo, Rect};
use crate::run::RunFiles;
use crate::{LayoutError, Session};

/// Starts a session on a layout file (and a layer properties file).
pub type Launcher = Box<dyn FnMut(&Path, Option<&Path>) -> Result<Session, LayoutError> + Send>;

pub struct Probe {
    launcher: Launcher,
    project: Option<PathBuf>,
    live: Option<Live>,
}

struct Live {
    session: Session,
    gds: PathBuf,
    lyp: Option<PathBuf>,
    /// The loaded marker database and its index in the bridge.
    rdb: Option<(PathBuf, u32)>,
    run: RunFiles,
    instances: Option<Arc<InstanceIndex>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Opened {
    pub info: LayoutInfo,
    /// True when the KLayout that was already running switched layouts (no new process).
    pub reused: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ShownBy {
    /// `select_marker` on the loaded `.lyrdb`.
    Marker,
    /// A highlighted box (Magic results, or a marker KLayout could not resolve).
    Box,
}

#[derive(Debug, Clone, Serialize)]
pub struct Shown {
    pub by: ShownBy,
    /// What was highlighted, microns.
    pub area: Rect,
    pub viewport: Rect,
    /// Why the box fallback was used, when it was.
    pub note: Option<String>,
}

/// A selection made in KLayout, with the placed cell under it when the instance table is known.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Picked {
    pub count: u32,
    pub cell: Option<String>,
    pub layer: Option<String>,
    pub layer_name: Option<String>,
    pub area: Option<Rect>,
    pub instance: Option<String>,
    pub master: Option<String>,
    /// `file:line.col` from the netlist, usually absent: the flow strips `src` while mapping.
    pub source: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Polled {
    pub selections: Vec<Picked>,
    /// KLayout was closed (or died): the session is gone.
    pub closed: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Status {
    pub open: bool,
    pub run_dir: Option<PathBuf>,
    pub gds: Option<PathBuf>,
    pub has_lyp: bool,
    pub has_instances: bool,
}

impl Probe {
    pub fn new(launcher: Launcher) -> Self {
        Probe {
            launcher,
            project: None,
            live: None,
        }
    }

    pub fn status(&self) -> Status {
        let l = self.live.as_ref();
        Status {
            open: l.is_some(),
            run_dir: l.map(|l| l.run.run_dir.clone()),
            gds: l.map(|l| l.gds.clone()),
            has_lyp: l.is_some_and(|l| l.lyp.is_some()),
            has_instances: l.is_some_and(|l| l.instances.is_some()),
        }
    }

    pub fn run(&self) -> Option<&RunFiles> {
        self.live.as_ref().map(|l| &l.run)
    }

    pub fn instances(&self) -> Option<Arc<InstanceIndex>> {
        self.live.as_ref().and_then(|l| l.instances.clone())
    }

    pub fn set_instances(&mut self, idx: Arc<InstanceIndex>) {
        if let Some(l) = &mut self.live {
            l.instances = Some(idx);
        }
    }

    /// Shows `run`'s layout. A KLayout that is already running switches layouts in place
    /// (about 100 ms instead of a 4-6 s start); another project, or a session that no longer
    /// answers, gets a fresh KLayout.
    pub fn open(
        &mut self,
        project: &Path,
        run: RunFiles,
        lyp: Option<PathBuf>,
    ) -> Result<Opened, LayoutError> {
        if self.project.as_deref() != Some(project) {
            self.close();
        }
        if let Some(l) = &mut self.live {
            let same = l.gds == run.gds && l.lyp == lyp;
            let info = if same {
                l.session.info()
            } else {
                l.session.open(&run.gds, lyp.as_deref())
            };
            match info {
                Ok(info) => {
                    l.gds.clone_from(&run.gds);
                    l.lyp = lyp;
                    if !same {
                        // `open` drops the markers and the loaded databases.
                        l.rdb = None;
                        l.instances = None;
                    }
                    l.run = run;
                    return Ok(Opened { info, reused: true });
                }
                Err(LayoutError::Cancelled) => return Err(LayoutError::Cancelled),
                Err(_) => self.live = None,
            }
        }
        let mut session = (self.launcher)(&run.gds, lyp.as_deref())?;
        let info = session.info()?;
        self.project = Some(project.to_path_buf());
        self.live = Some(Live {
            session,
            gds: run.gds.clone(),
            lyp,
            rdb: None,
            run,
            instances: None,
        });
        Ok(Opened {
            info,
            reused: false,
        })
    }

    fn live(&mut self) -> Result<&mut Live, LayoutError> {
        let gone = match &mut self.live {
            None => return Err(LayoutError::Invalid("no layout is open".into())),
            Some(l) => !l.session.is_running(),
        };
        if gone {
            self.live = None;
            return Err(LayoutError::Disconnected);
        }
        Ok(self.live.as_mut().expect("checked above"))
    }

    /// Runs `f` on the live session; a lost connection drops it so the next `open` relaunches.
    fn with<T>(
        &mut self,
        f: impl FnOnce(&mut Live) -> Result<T, LayoutError>,
    ) -> Result<T, LayoutError> {
        let r = f(self.live()?);
        if matches!(r, Err(LayoutError::Disconnected)) {
            self.live = None;
        }
        r
    }

    /// Zooms to a DRC marker. With the run's `.lyrdb` the marker is selected through KLayout's
    /// marker browser (`select_marker`); when that cannot be resolved (Magic results, a rule name
    /// KLayout reads as a category path, another box), the clicked box is highlighted instead.
    pub fn show_drc(&mut self, rule: &str, area: Rect) -> Result<Shown, LayoutError> {
        self.with(|l| {
            let mut note = match &l.run.lyrdb {
                None => Some("no KLayout marker database in this run".to_string()),
                Some(_) => None,
            };
            if let Some(rdb) = l.run.lyrdb.clone() {
                match select_in_rdb(l, &rdb, rule, area) {
                    Ok(Some(shown)) => return Ok(shown),
                    Ok(None) => note = Some(format!("marker of {rule} not found in the database")),
                    Err(LayoutError::Remote { message, .. }) => note = Some(message),
                    Err(e) => return Err(e),
                }
            }
            let mut shown = show_rects(l, &[area])?;
            shown.note = note;
            Ok(shown)
        })
    }

    /// Highlights boxes (the cells of a timing path) and zooms to all of them.
    pub fn show_boxes(&mut self, boxes: &[Rect]) -> Result<Shown, LayoutError> {
        if boxes.is_empty() {
            return Err(LayoutError::Invalid("nothing to highlight".into()));
        }
        self.with(|l| show_rects(l, boxes))
    }

    /// Selection events from KLayout, waiting up to `wait` for the first one.
    pub fn poll(&mut self, wait: Duration) -> Result<Polled, LayoutError> {
        let mut out = Polled::default();
        let Some(l) = &mut self.live else {
            return Ok(out);
        };
        let mut next = l.session.wait_event(wait);
        loop {
            match next {
                Ok(Some(Event::Selection {
                    count,
                    cell,
                    layer,
                    layer_name,
                    area,
                    ..
                })) => out
                    .selections
                    .push(pick(l, count, cell, layer, layer_name, area)),
                Ok(Some(Event::Closed)) => {
                    out.closed = true;
                    break;
                }
                Ok(None) => break,
                Err(LayoutError::Disconnected) => {
                    out.closed = true;
                    break;
                }
                Err(e) => return Err(e),
            }
            next = l.session.wait_event(Duration::from_millis(5));
        }
        if out.closed {
            self.live = None;
        }
        Ok(out)
    }

    /// Asks KLayout to quit (the process tree is killed if it does not).
    pub fn close(&mut self) {
        if let Some(l) = self.live.take() {
            l.session.close();
        }
        self.project = None;
    }
}

fn pick(
    l: &Live,
    count: u32,
    cell: Option<String>,
    layer: Option<String>,
    layer_name: Option<String>,
    area: Option<Rect>,
) -> Picked {
    let hit = area.and_then(|a| {
        let idx = l.instances.as_ref()?;
        idx.at((a[0] + a[2]) / 2.0, (a[1] + a[3]) / 2.0).cloned()
    });
    let source = hit.as_ref().and_then(|i| source_of(&l.run, &i.name));
    Picked {
        count,
        cell,
        layer,
        layer_name,
        area,
        instance: hit.as_ref().map(|i| i.name.clone()),
        master: hit.map(|i| i.master),
        source,
    }
}

/// Index of the marker whose box is `area` within `rule`, from the run's `.lyrdb` (the same file
/// and order the signoff page shows), then `select_marker`. `None` when the marker is not
/// there or KLayout selected something else.
fn select_in_rdb(
    l: &mut Live,
    rdb: &Path,
    rule: &str,
    area: Rect,
) -> Result<Option<Shown>, LayoutError> {
    let text = std::fs::read_to_string(rdb)
        .map_err(|e| LayoutError::io(format!("reading {}", rdb.display()), e))?;
    let report = indie_signoff::parsers::drc::parse_lyrdb(&text).map_err(LayoutError::Invalid)?;
    let Some(index) = report
        .rules
        .iter()
        .find(|r| r.rule == rule)
        .and_then(|r| r.locations.iter().position(|b| same_box(*b, area)))
    else {
        return Ok(None);
    };
    let rdb_index = match &l.rdb {
        Some((p, i)) if p == rdb => *i,
        _ => {
            let info = l.session.load_rdb(rdb)?;
            l.rdb = Some((rdb.to_path_buf(), info.index));
            info.index
        }
    };
    let m = l
        .session
        .select_marker(rule, index as u32, Some(rdb_index))?;
    Ok(same_box(m.area, area).then_some(Shown {
        by: ShownBy::Marker,
        area: m.area,
        viewport: m.viewport,
        note: None,
    }))
}

fn same_box(a: Rect, b: Rect) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-3)
}

fn show_rects(l: &mut Live, rects: &[Rect]) -> Result<Shown, LayoutError> {
    let mut u = rects[0];
    for (i, r) in rects.iter().enumerate() {
        l.session
            .highlight_box(BoxArg::um(r[0], r[1], r[2], r[3]), None, i == 0)?;
        u = [
            u[0].min(r[0]),
            u[1].min(r[1]),
            u[2].max(r[2]),
            u[3].max(r[3]),
        ];
    }
    let m = 0.1 * (u[2] - u[0]).max(u[3] - u[1]).max(1.0);
    let v = l
        .session
        .zoom(BoxArg::um(u[0] - m, u[1] - m, u[2] + m, u[3] + m))?;
    Ok(Shown {
        by: ShownBy::Box,
        area: u,
        viewport: v.viewport,
        note: None,
    })
}

#[cfg(test)]
mod tests;
