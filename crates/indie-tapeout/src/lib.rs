//! Tapeout packager for open shuttles (task 8B; decisions in docs/status/8B-shuttles.md).
//!
//! `indie tapeout <shuttle>` takes a project through the shuttle's own harness and precheck
//! and writes a local package. It never submits, uploads or logs in anywhere. The only network
//! use is the optional shuttle-info feed and the fetch of the shuttles' pinned tools.
//!
//! The gate in [`gate`] has no override. Learning PDKs and runs that are not
//! `manufacturing_ready` are refused (CLAUDE.md rule 5).

pub mod gate;
pub mod ihp;
pub mod info;
pub mod package;
pub mod pipeline;
pub mod shuttle;
pub mod tinytapeout;
pub mod tools;
pub mod waferspace;

pub use gate::Refusal;
pub use pipeline::{Options, Outcome, tapeout};
pub use shuttle::{Checklist, Ctx, Env, Fact, FlowPlan, Shuttle, StepOutput, ToolStep, all, by_id};
