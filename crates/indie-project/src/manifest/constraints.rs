//! `[constraints]`.
//! Owner: core; 5D-sta-gls extends it.
//!
//! ```toml
//! [constraints]
//! clock_port = "clk"
//! clock_period_ns = 20.0
//! io_delay_fraction = 0.2   # optional; input and output delay as a fraction of the period
//! ```

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ConstraintsSection {
    pub clock_port: String,
    pub clock_period_ns: f64,
    /// `set_input_delay` and `set_output_delay` on every non-clock port, as a fraction of
    /// the clock period (`indie sta`). 0 leaves the ports unconstrained against the clock
    /// edge; values must be in `0..1`.
    #[serde(default = "default_io_delay_fraction")]
    pub io_delay_fraction: f64,
}

/// A fifth of the period for the outside world on each side, leaving 60 % for the logic
/// between an input and an output.
pub const DEFAULT_IO_DELAY_FRACTION: f64 = 0.2;

fn default_io_delay_fraction() -> f64 {
    DEFAULT_IO_DELAY_FRACTION
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn io_delay_fraction_is_optional() {
        let c: ConstraintsSection =
            toml::from_str("clock_port = \"clk\"\nclock_period_ns = 10.0\n").unwrap();
        assert_eq!(c.io_delay_fraction, DEFAULT_IO_DELAY_FRACTION);
        let c: ConstraintsSection =
            toml::from_str("clock_port = \"c\"\nclock_period_ns = 5\nio_delay_fraction = 0.1\n")
                .unwrap();
        assert_eq!(c.io_delay_fraction, 0.1);
    }
}
