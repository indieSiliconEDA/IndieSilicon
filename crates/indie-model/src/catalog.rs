//! The pinned model catalog (`models.toml`, embedded).

use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LicenceClass {
    Permissive,
    NonCommercial,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CatalogModel {
    pub id: String,
    pub name: String,
    /// Ollama tag, always explicit (never "latest").
    pub tag: String,
    /// Approximate download size.
    pub size_bytes: u64,
    pub ram_gb: u32,
    pub vram_gb: u32,
    /// SPDX id, or the licence's own name when it has none (`Qwen-Research`).
    pub licence_id: String,
    pub licence_class: LicenceClass,
    pub licence_url: String,
    /// Tried with our agent's tools.
    pub tested: bool,
    pub notes: String,
}

impl CatalogModel {
    /// The label the picker shows next to the name.
    pub fn licence_label(&self) -> String {
        match self.licence_class {
            LicenceClass::Permissive => self.licence_id.clone(),
            LicenceClass::NonCommercial => format!("{} licence: non-commercial", self.licence_id),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct Meta {
    pub checked: String,
    pub default_family: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Catalog {
    pub meta: Meta,
    #[serde(rename = "model")]
    pub models: Vec<CatalogModel>,
}

impl Catalog {
    pub fn parse(text: &str) -> Result<Self, toml::de::Error> {
        toml::from_str(text)
    }

    /// The embedded catalog.
    pub fn builtin() -> &'static Catalog {
        static C: OnceLock<Catalog> = OnceLock::new();
        C.get_or_init(|| {
            Catalog::parse(include_str!("models.toml")).expect("models.toml is valid (unit-tested)")
        })
    }

    pub fn by_tag(&self, tag: &str) -> Option<&CatalogModel> {
        self.models.iter().find(|m| m.tag == tag)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_catalog_is_pinned_and_labels_the_3b() {
        let c = Catalog::builtin();
        for size in ["0.5b", "1.5b", "3b", "7b", "14b", "32b"] {
            assert!(
                c.by_tag(&format!("qwen2.5-coder:{size}")).is_some(),
                "{size}"
            );
        }
        for m in &c.models {
            assert!(
                m.tag.contains(':') && !m.tag.ends_with(":latest"),
                "{}",
                m.tag
            );
            assert!(m.licence_url.starts_with("https://"), "{}", m.id);
            assert!(m.size_bytes > 0);
        }
        let three = c.by_tag("qwen2.5-coder:3b").unwrap();
        assert_eq!(three.licence_class, LicenceClass::NonCommercial);
        assert_eq!(
            three.licence_label(),
            "Qwen-Research licence: non-commercial"
        );
        let seven = c.by_tag("qwen2.5-coder:7b").unwrap();
        assert_eq!(seven.licence_class, LicenceClass::Permissive);
        assert_eq!(seven.licence_label(), "Apache-2.0");
        // Only the 3B is non-commercial.
        let nc: Vec<_> = c
            .models
            .iter()
            .filter(|m| m.licence_class == LicenceClass::NonCommercial)
            .map(|m| m.tag.as_str())
            .collect();
        assert_eq!(nc, ["qwen2.5-coder:3b"]);
    }
}
