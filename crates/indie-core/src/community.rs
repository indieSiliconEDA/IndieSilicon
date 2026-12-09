//! "Share to community" (ADR-022): the address of a new GitHub Discussions post in "Show and tell",
//! with a title and body filled in from the project summary. Nothing is sent: the person reads the
//! page in their browser and posts it with their own GitHub account, or closes it. The text holds
//! no path (paths carry user and folder names).

use crate::status::PdkKind;
use crate::summary::ProjectSummary;

pub const NEW_DISCUSSION: &str = "https://github.com/indieSiliconEDA/IndieSilicon/discussions/new";
/// The slug GitHub gave the category when Discussions was turned on (checked with the API).
const CATEGORY: &str = "show-and-tell";

/// The prefilled new-discussion address for this project.
pub fn share_url(s: &ProjectSummary) -> String {
    let pdk = s.pdk.as_deref().unwrap_or("no PDK yet");
    let title = format!("{} on {pdk}, built with IndieSilicon", s.name);
    let mut body = vec![
        "What it does: (a line or two)".to_string(),
        String::new(),
        format!("- Design: {} (top module `{}`)", s.name, s.top),
    ];
    if let Some(lang) = &s.language {
        body.push(format!("- Language: {lang}"));
    }
    if let Some(p) = &s.pdk {
        let note = if s.pdk_class == Some(PdkKind::Learning) {
            " (Learning PDK, not manufacturable)"
        } else {
            ""
        };
        body.push(format!("- PDK: {p}{note}"));
    }
    if let Some(c) = &s.constraints {
        body.push(format!("- Clock: {} ns", c.clock_period_ns));
    }
    if let Some(cells) = s.synth.as_ref().and_then(|x| x.cells) {
        body.push(format!("- Cells after synthesis: {cells}"));
    }
    if let Some(area) = s.synth.as_ref().and_then(|x| x.area_um2) {
        body.push(format!("- Area: {area:.0} um2"));
    }
    if let Some(f) = s.sta.as_ref().and_then(|x| x.fmax_mhz) {
        body.push(format!("- Fmax: {f:.0} MHz"));
    }
    body.push(String::new());
    body.push("Code: (a link to your repository, if you want)".into());
    format!(
        "{NEW_DISCUSSION}?category={CATEGORY}&title={}&body={}",
        encode(&title),
        encode(&body.join("\n"))
    )
}

/// Percent-encodes everything but RFC 3986's unreserved characters.
fn encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::summary::SynthSummary;

    fn summary() -> ProjectSummary {
        ProjectSummary {
            name: "bcd counter".into(),
            pdk: Some("asap7".into()),
            pdk_class: Some(PdkKind::Learning),
            learning_note: None,
            top: "bcd_counter".into(),
            modified: None,
            language: Some("Verilog".into()),
            constraints: None,
            last_run: None,
            synth: Some(SynthSummary {
                run: "synth/20261209-101500".into(),
                cells: Some(42),
                area_um2: Some(12.6),
            }),
            sta: None,
        }
    }

    fn decode(s: &str) -> String {
        let b = s.as_bytes();
        let mut out = Vec::new();
        let mut i = 0;
        while i < b.len() {
            if b[i] == b'%' {
                out.push(u8::from_str_radix(&s[i + 1..i + 3], 16).unwrap());
                i += 3;
            } else {
                out.push(b[i]);
                i += 1;
            }
        }
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn the_address_is_a_prefilled_show_and_tell_post_without_paths() {
        let url = share_url(&summary());
        let (base, query) = url.split_once('?').unwrap();
        assert_eq!(base, NEW_DISCUSSION);
        let params: Vec<(&str, String)> = query
            .split('&')
            .map(|p| p.split_once('=').unwrap())
            .map(|(k, v)| (k, decode(v)))
            .collect();
        assert_eq!(params[0], ("category", "show-and-tell".into()));
        assert_eq!(params[1].1, "bcd counter on asap7, built with IndieSilicon");
        let body = &params[2].1;
        assert!(
            body.contains("- PDK: asap7 (Learning PDK, not manufacturable)"),
            "{body}"
        );
        assert!(body.contains("- Cells after synthesis: 42"), "{body}");
        // No run folder or other path; the encoded query has no raw separators either.
        assert!(!body.contains("synth/") && !body.contains('\\'), "{body}");
        assert!(!query.contains(' ') && !query.contains('\n') && query.matches('&').count() == 2);
    }
}
