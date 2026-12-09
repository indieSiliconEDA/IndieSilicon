//! Shuttle packages from core (ADR-017, ADR-021): the machine side of `indie_tapeout::pipeline`
//! (the Linux backend, the PDK root, `indie flow` for IHP), shared by `indie tapeout` and the app,
//! and the preparation that puts a design into Tiny Tapeout's shape ([`prepare`]).

pub mod prepare;

use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Result, anyhow, bail};
use indie_exec::{CancelToken, ResolvedTool, Toolchain};
use indie_pdk::{OpenOptions, Pdk, PdkManager};
use indie_project::Project;
use indie_tapeout::shuttle::{Env, StepOutput, ToolStep};
use indie_tapeout::tools::{self, ToolSpec};

/// Lines kept from a tool's output for the error message of a failed step.
const TAIL: usize = 12;

/// The shuttles' view of this machine.
pub struct BackendEnv<'a> {
    project: &'a Project,
    pdk: &'a Pdk,
    toolchain: Arc<Toolchain>,
    cancel: CancelToken,
    /// A PDK root inside the Linux backend chosen by the person; default: the managed PDK store.
    pdk_root_arg: Option<String>,
    pdk_root: RefCell<Option<String>>,
    /// Every output line of the shuttle's tools, as it comes.
    line: &'a (dyn Fn(&str) + Sync),
    /// Runs `indie flow` and returns its run directory (IHP's plan); `None`: not available here.
    flow: Option<&'a dyn Fn() -> Result<PathBuf>>,
}

impl<'a> BackendEnv<'a> {
    pub fn new(
        project: &'a Project,
        pdk: &'a Pdk,
        toolchain: Arc<Toolchain>,
        cancel: CancelToken,
        pdk_root_arg: Option<String>,
        line: &'a (dyn Fn(&str) + Sync),
        flow: Option<&'a dyn Fn() -> Result<PathBuf>>,
    ) -> Self {
        Self {
            project,
            pdk,
            toolchain,
            cancel,
            pdk_root_arg,
            pdk_root: RefCell::new(None),
            line,
            flow,
        }
    }
}

impl Env for BackendEnv<'_> {
    fn run(&self, step: &ToolStep) -> Result<StepOutput> {
        let ll = self.toolchain.resolve("librelane").map_err(|e| {
            anyhow!("the Linux backend (engine or WSL) is not available; the shuttles' tools run there ({e})")
        })?;
        let tool = ResolvedTool {
            name: "env".into(),
            program: "/usr/bin/env".into(),
            backend: ll.backend.clone(),
        };
        let tail = Mutex::new(VecDeque::<String>::new());
        let out = tool
            .run(&step.args, &step.cwd, None, &self.cancel, &|_, line| {
                (self.line)(line);
                let mut t = tail.lock().unwrap();
                if t.len() == TAIL {
                    t.pop_front();
                }
                t.push_back(line.to_string());
            })
            .map_err(|e| anyhow!("{e}"))?;
        if out.cancelled {
            bail!("cancelled");
        }
        Ok(StepOutput {
            code: out.exit_code,
            tail: Vec::from(tail.into_inner().unwrap()).join("\n"),
        })
    }

    fn tool_dir(&self, spec: &ToolSpec) -> Result<PathBuf> {
        match spec.git_dir {
            Some(dir) => tools::ensure_git(spec, &self.project.root().join(dir)),
            None => tools::ensure(spec, &tools::cache_dir(self.project.root()), &|u| {
                tools::http_get(u, Duration::from_secs(120), 200 << 20)
            }),
        }
    }

    fn pdk_root(&self) -> Result<String> {
        if let Some(r) = &self.pdk_root_arg {
            return Ok(r.clone());
        }
        if let Some(r) = self.pdk_root.borrow().as_ref() {
            return Ok(r.clone());
        }
        let ll = self.toolchain.resolve("librelane")?;
        let opts = OpenOptions {
            backend: Some(ll.backend.kind()),
            docker_dir: None,
        };
        let lib = self
            .project
            .manifest
            .pdk
            .as_ref()
            .and_then(|p| p.std_cell_lib.clone())
            .unwrap_or_else(|| self.pdk.default_std_cell_lib.clone());
        let root = PdkManager::open(&self.toolchain, &opts)?
            .paths(&self.pdk.name, Some(&lib), &self.cancel)?
            .root;
        *self.pdk_root.borrow_mut() = Some(root.clone());
        Ok(root)
    }

    fn run_indie_flow(&self) -> Result<PathBuf> {
        match self.flow {
            Some(f) => f(),
            None => bail!(
                "this shuttle runs `indie flow` first: use `indie tapeout` on the command line"
            ),
        }
    }
}
