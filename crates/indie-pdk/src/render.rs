//! Human text for `indie pdk info` and `indie pdk list`.
//!
//! The wording follows CLAUDE.md rule 5: a Learning PDK is described as "Predictive PDK, not
//! manufacturable" and never gets tapeout or "manufacturing-ready" text. Whether a PDK may show
//! tapeout UI is decided by [`crate::PdkClass::is_manufacturable`], nowhere else.

use crate::catalog::{Catalog, Pdk};
use crate::manager::PdkStatus;

/// Full description of one PDK: class, flow, pins, licence and restrictions. Restrictions come
/// first and are shown in capitals-free but prominent form when they limit commercial use.
pub fn info_text(pdk: &Pdk, catalog: &Catalog) -> String {
    let mut out = String::new();
    out.push_str(&format!("{} - {}\n", pdk.name, pdk.title));
    if let Some(banner) = pdk.class.banner() {
        out.push_str(&format!("\n*** {banner} ***\n"));
    }
    if pdk.license.commercial_use == "no" || !pdk.license.restrictions.is_empty() {
        out.push_str("\nRestrictions\n");
        for r in &pdk.license.restrictions {
            out.push_str(&format!("  ! {r}\n"));
        }
    }
    out.push_str(&format!(
        "\n  class       {}\n  node        {}\n  vendor      {}\n  flow        {}\n",
        pdk.class.label(),
        pdk.node,
        pdk.vendor,
        pdk.flow
    ));
    if pdk.is_manufacturable() {
        if let Some(s) = &pdk.shuttles {
            out.push_str(&format!("  shuttles    {s}\n"));
        }
    } else {
        out.push_str("  fabrication none (not manufacturable)\n");
    }
    out.push_str(&format!(
        "  licence     {} ({})\n  commercial  {}\n  size        about {} GB (full install)\n  std cells   {} (default)\n",
        pdk.license.id,
        pdk.license.url,
        match pdk.license.commercial_use.as_str() {
            "yes" => "allowed by the PDK licence",
            "no" => "NOT allowed (see restrictions)",
            _ => "not applicable",
        },
        pdk.size_gb,
        pdk.default_std_cell_lib,
    ));
    match &pdk.ciel {
        Some(c) => out.push_str(&format!(
            "  installer   ciel, {} {}\n  libraries   {} (lean); {}\n",
            c.family,
            c.version,
            c.lean_libraries.join(" "),
            if c.extra_libraries.is_empty() {
                "no optional libraries".to_string()
            } else {
                format!("full adds {}", c.extra_libraries.join(" "))
            }
        )),
        None => {
            out.push_str("  installer   git checkout via all_free_pdks install_pdks.py\n");
            for g in &pdk.git_checks {
                out.push_str(&format!("  pinned      {} @ {}\n", g.repo, g.commit));
            }
        }
    }
    out.push_str(&format!(
        "  pins from   all_free_pdks {} ({})\n",
        &catalog.meta.all_free_pdks_commit[..12],
        catalog.meta.all_free_pdks_license
    ));
    if let Some(n) = &pdk.notes {
        out.push_str(&format!("\n{n}\n"));
    }
    out
}

/// One line per PDK for `indie pdk list`.
pub fn list_text(rows: &[PdkStatus]) -> String {
    let mut out = format!(
        "{:<12} {:<18} {:<7} {:<22} {:>6}  {}\n",
        "name", "class", "node", "flow", "~GB", "installed"
    );
    for r in rows {
        out.push_str(&format!(
            "{:<12} {:<18} {:<7} {:<22} {:>6}  {}\n",
            r.name,
            r.class_label,
            r.node,
            r.flow,
            r.size_gb,
            match r.installed {
                Some(true) => "yes",
                Some(false) => "no",
                None => "unknown",
            }
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::PdkClass;

    #[test]
    fn learning_pdks_never_show_tapeout_wording() {
        let cat = Catalog::embedded();
        let learning: Vec<_> = cat
            .pdks
            .iter()
            .filter(|p| p.class == PdkClass::Learning)
            .collect();
        assert_eq!(learning.len(), 4);
        for p in learning {
            let text = info_text(p, cat).to_lowercase();
            assert!(
                text.contains("predictive pdk, not manufacturable"),
                "{}",
                p.name
            );
            for banned in [
                "tapeout",
                "tape-out",
                "tape out",
                "manufacturing-ready",
                "manufacturing ready",
                "shuttle",
            ] {
                assert!(
                    !text.contains(banned),
                    "{} info mentions '{banned}'",
                    p.name
                );
            }
        }
        let rows = crate::manager::status_list(cat, None);
        let list = list_text(&rows).to_lowercase();
        for r in rows.iter().filter(|r| !r.manufacturable) {
            assert_eq!(
                r.banner.as_deref(),
                Some("Predictive PDK, not manufacturable")
            );
        }
        assert!(!list.contains("tapeout") && !list.contains("manufacturing-ready"));
    }

    #[test]
    fn icsprout55_restriction_is_shown_before_anything_else() {
        let cat = Catalog::embedded();
        let text = info_text(cat.find("icsprout55").unwrap(), cat);
        let restriction = text.find("strictly prohibited").expect("restriction shown");
        let class_line = text.find("class ").unwrap();
        assert!(
            restriction < class_line,
            "restriction must come first:\n{text}"
        );
        assert!(text.contains("commercial  NOT allowed"));
        assert!(text.contains("Fab (experimental)"));
    }

    #[test]
    fn fab_pdks_show_their_shuttles() {
        let cat = Catalog::embedded();
        let text = info_text(cat.find("sky130").unwrap(), cat);
        assert!(text.contains("Tiny Tapeout"), "{text}");
        assert!(text.contains("8afc8346a57fe1ab7934ba5a6056ea8b43078e71"));
    }
}
