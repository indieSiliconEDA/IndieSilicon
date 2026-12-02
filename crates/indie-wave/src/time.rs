//! Simulation time. Everything public uses femtoseconds so callers never need to know a
//! file's timescale; the waveform converts to and from its own tick unit.

use std::fmt;

use serde::Serialize;

use crate::WaveError;

/// A point in simulation time, in femtoseconds (u64 covers about 5 hours of simulated time).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(transparent)]
pub struct Time(pub u64);

const UNITS: &[(&str, u64)] = &[
    ("s", 1_000_000_000_000_000),
    ("ms", 1_000_000_000_000),
    ("us", 1_000_000_000),
    ("ns", 1_000_000),
    ("ps", 1_000),
    ("fs", 1),
];

impl Time {
    pub const ZERO: Time = Time(0);

    pub fn from_fs(fs: u64) -> Self {
        Time(fs)
    }

    pub fn fs(self) -> u64 {
        self.0
    }

    /// Parses `200ns`, `1.5us`, `0`, `10 ps`. A unit is required unless the value is zero;
    /// use [`crate::Waveform::parse_time`] to also accept bare numbers as timescale ticks.
    pub fn parse(text: &str) -> Result<Self, WaveError> {
        match parse_with_unit(text)? {
            (fs, true) => Ok(Time(fs)),
            (0, false) => Ok(Time::ZERO),
            (_, false) => Err(WaveError::BadTime(format!(
                "`{text}` has no unit (use fs, ps, ns, us, ms or s)"
            ))),
        }
    }
}

/// Returns (femtoseconds or raw number, had_unit). Without a unit the number is returned
/// unscaled.
pub(crate) fn parse_with_unit(text: &str) -> Result<(u64, bool), WaveError> {
    let bad = |why: &str| WaveError::BadTime(format!("`{text}`: {why}"));
    let t = text.trim();
    let split = t
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(t.len());
    let (num, unit) = t.split_at(split);
    let unit = unit.trim().to_ascii_lowercase();
    if num.is_empty() {
        return Err(bad("expected a number such as 200ns"));
    }
    if unit.is_empty() {
        let n: u64 = num
            .parse()
            .map_err(|_| bad("a number without a unit must be a whole number"))?;
        return Ok((n, false));
    }
    let mult = UNITS
        .iter()
        .find(|(u, _)| *u == unit)
        .map(|(_, m)| *m)
        .ok_or_else(|| bad("unknown unit (use fs, ps, ns, us, ms or s)"))?;
    let (int, frac) = num.split_once('.').unwrap_or((num, ""));
    let int: u64 = if int.is_empty() {
        0
    } else {
        int.parse().map_err(|_| bad("not a number"))?
    };
    let mut fs = int.checked_mul(mult).ok_or_else(|| bad("time too large"))?;
    if !frac.is_empty() {
        let digits: u32 = frac.len().min(15) as u32;
        let f: u64 = frac[..digits as usize]
            .parse()
            .map_err(|_| bad("not a number"))?;
        fs = fs
            .checked_add(f.saturating_mul(mult) / 10u64.pow(digits))
            .ok_or_else(|| bad("time too large"))?;
    }
    Ok((fs, true))
}

impl fmt::Display for Time {
    /// The largest unit that divides the time exactly: `200ns`, `1500ps`, `0`.
    #[allow(clippy::manual_is_multiple_of)] // keep the declared MSRV (1.88)
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.0 == 0 {
            return write!(f, "0");
        }
        let (unit, mult) = UNITS
            .iter()
            .find(|(_, m)| self.0 % m == 0)
            .copied()
            .unwrap_or(("fs", 1));
        write!(f, "{}{unit}", self.0 / mult)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_prints() {
        assert_eq!(Time::parse("200ns").unwrap(), Time(200_000_000));
        assert_eq!(Time::parse("1.5us").unwrap(), Time(1_500_000_000));
        assert_eq!(Time::parse("10 PS").unwrap(), Time(10_000));
        assert_eq!(Time::parse("0").unwrap(), Time::ZERO);
        assert!(Time::parse("5").unwrap_err().to_string().contains("unit"));
        assert_eq!(Time(200_000_000).to_string(), "200ns");
        assert_eq!(Time(1_500_000).to_string(), "1500ps");
        assert_eq!(Time(1_500_000_000).to_string(), "1500ns");
        assert_eq!(Time(3_000_000_000_000_000).to_string(), "3s");
        assert_eq!(Time(7).to_string(), "7fs");
        assert_eq!(Time::ZERO.to_string(), "0");
    }

    #[test]
    fn rejects_garbage() {
        assert!(Time::parse("ns").is_err());
        assert!(Time::parse("5 parsecs").is_err());
        assert!(Time::parse("1e3ns").is_err());
    }
}
