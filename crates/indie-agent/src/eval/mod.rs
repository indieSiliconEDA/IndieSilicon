//! Evaluation harness (task Q5): the same scripted questions and designs against any provider,
//! so a local model and Claude can be compared (ROADMAP "Stretch goal: offline assistant").
//!
//! - [`guide`]: 20 app questions with the doc page that answers each. Retrieval (is the page in
//!   the top 3?) needs no model; answers are scored on their `[source: path#anchor]` citation.
//! - [`design`]: UART tx, SPI master, sync FIFO, counter. The autopilot writes the model's RTL,
//!   then a golden self-checking testbench the model never saw is run against it.
//!
//! Nothing here scores by reading prose with another model: every check is mechanical, so a
//! number means what its name says and nothing more.

pub mod design;
pub mod guide;
pub mod report;

#[cfg(test)]
mod tests;
