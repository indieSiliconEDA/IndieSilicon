//! Chunks about the open project: stage states and the latest run errors.

use indie_core::Workspace;

use super::Chunk;
use crate::context::{latest_snapshots, pack_run_context};

pub fn chunks(ws: &Workspace) -> Vec<Chunk> {
    let status = ws.project_status();
    let mut text = String::new();
    for s in &status.stages {
        text.push_str(&format!(
            "{:?} stage: {:?}. {}\n",
            s.stage, s.state, s.summary
        ));
    }
    if let Some(n) = &status.learning_note {
        text.push_str(&format!("Learning PDK: {n}\n"));
    }
    let mut out = vec![chunk("Project status", text)];
    let snaps = latest_snapshots(ws);
    let m = &ws.project.manifest.project;
    if let Some(runs) = pack_run_context(&m.name, &m.top, ws.project.root(), &snaps, 500) {
        let body = runs
            .trim_start_matches("<project_context>")
            .trim_end_matches("</project_context>");
        out.push(chunk("Latest runs", body.trim().to_string()));
    }
    out
}

fn chunk(heading: &str, text: String) -> Chunk {
    Chunk {
        text,
        source: "project".into(),
        heading: heading.into(),
        url_or_path: format!("project#{}", heading.to_lowercase().replace(' ', "-")),
        score: 0.0,
    }
}
