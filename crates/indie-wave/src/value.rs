//! Signal values and their text formats.

use serde::{Serialize, Serializer};

/// How to print a multi-bit value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Radix {
    /// One bit as `0`/`1`/`x`/`z`; wider values as `0x..` hex, or `0b..` binary when any bit is
    /// `x` or `z`.
    #[default]
    Auto,
    Bin,
    Hex,
    /// Unsigned decimal; falls back to binary when a bit is `x`/`z` or the value is over 128 bits.
    Dec,
}

impl std::str::FromStr for Radix {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        match s.to_ascii_lowercase().as_str() {
            "auto" => Ok(Radix::Auto),
            "bin" | "binary" | "b" => Ok(Radix::Bin),
            "hex" | "h" | "x" => Ok(Radix::Hex),
            "dec" | "decimal" | "d" => Ok(Radix::Dec),
            other => Err(format!("unknown radix `{other}` (auto, bin, hex or dec)")),
        }
    }
}

/// The value of a signal at one moment.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    /// Bits, most significant first, one char per bit: `0 1 x z` (VCD) or the nine-value
    /// letters of FST/GHW files.
    Bits(String),
    Real(f64),
    Text(String),
    /// A pulse of an `event` variable.
    Event,
}

impl Value {
    pub fn format(&self, radix: Radix) -> String {
        match self {
            Value::Real(r) => r.to_string(),
            Value::Text(s) => s.clone(),
            Value::Event => "event".to_string(),
            Value::Bits(bits) => format_bits(bits, radix),
        }
    }
}

impl std::fmt::Display for Value {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.format(Radix::Auto))
    }
}

impl Serialize for Value {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.format(Radix::Auto))
    }
}

fn is_two_state(bits: &str) -> bool {
    bits.bytes().all(|b| b == b'0' || b == b'1')
}

fn format_bits(bits: &str, radix: Radix) -> String {
    if bits.len() == 1 && radix != Radix::Dec {
        return bits.to_string();
    }
    match radix {
        Radix::Bin => format!("0b{bits}"),
        Radix::Hex => format!("0x{}", hex(bits)),
        Radix::Auto if is_two_state(bits) => format!("0x{}", hex(bits)),
        Radix::Auto => format!("0b{bits}"),
        Radix::Dec => {
            if is_two_state(bits) && bits.len() <= 128 {
                u128::from_str_radix(bits, 2)
                    .map_or_else(|_| format!("0b{bits}"), |v| v.to_string())
            } else {
                format!("0b{bits}")
            }
        }
    }
}

/// Hex digits, one per 4 bits from the right. A digit with unknown bits is `x`/`z` when all
/// four bits agree, `X`/`Z` when mixed (as in Verilog).
fn hex(bits: &str) -> String {
    let b = bits.as_bytes();
    let first = b.len() % 4;
    let mut out = String::new();
    let mut push = |chunk: &[u8]| {
        if chunk.iter().all(|c| *c == b'0' || *c == b'1') {
            let v = chunk.iter().fold(0u8, |a, c| (a << 1) | (c - b'0'));
            out.push(char::from_digit(u32::from(v), 16).unwrap_or('?'));
        } else if chunk.iter().all(|c| c.eq_ignore_ascii_case(&b'z')) {
            out.push('z');
        } else if chunk.iter().all(|c| c.eq_ignore_ascii_case(&b'x')) {
            out.push('x');
        } else if chunk.iter().any(|c| c.eq_ignore_ascii_case(&b'x')) {
            out.push('X');
        } else {
            out.push('Z');
        }
    };
    if first > 0 {
        push(&b[..first]);
    }
    for chunk in b[first..].chunks(4) {
        push(chunk);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bits(s: &str) -> Value {
        Value::Bits(s.to_string())
    }

    #[test]
    fn formats() {
        assert_eq!(bits("1").format(Radix::Auto), "1");
        assert_eq!(bits("0101").format(Radix::Auto), "0x5");
        assert_eq!(bits("101").format(Radix::Hex), "0x5");
        assert_eq!(bits("11111111").format(Radix::Dec), "255");
        assert_eq!(bits("0101").format(Radix::Bin), "0b0101");
        assert_eq!(bits("01xx").format(Radix::Auto), "0b01xx");
        assert_eq!(bits("xxxx").format(Radix::Hex), "0xx");
        assert_eq!(bits("01xz0000").format(Radix::Hex), "0xX0");
        assert_eq!(bits("zzzz").format(Radix::Dec), "0bzzzz");
        assert_eq!(Value::Real(1.5).format(Radix::Hex), "1.5");
    }
}
