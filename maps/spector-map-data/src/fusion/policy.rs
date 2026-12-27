//! A small projection of the graph's regional contract. No graph dependency
//! (the graph builder itself imports this crate). Consumers check the digest
//! against a fully validated RegionPolicy before publishing an overlay.
use crate::{
    address::AddressRules,
    model::{safe_name, sha_hex},
};
use anyhow::{ensure, Result};
use serde::Deserialize;
use std::{collections::BTreeSet, fs::File, io::Read, path::Path};

#[derive(Deserialize)]
struct Projection {
    schema_version: u32,
    region_id: String,
    country_iso: String,
    revision: String,
    locales: Vec<String>,
}

/// Fingerprint only the projection used for fusion. Ordered locales and revision
/// matter. Unrelated changes to the graph's geometry cannot silently change it.
pub fn policy_fingerprint(
    region_id: &str,
    country_iso: &str,
    revision: &str,
    locales: &[String],
) -> String {
    sha_hex(
        &serde_json::to_vec(&(
            "regional-fusion-v1",
            1,
            region_id,
            country_iso,
            revision,
            locales,
        ))
        .expect("strings"),
    )
}

pub(super) struct Policy {
    pub osm_keys: Vec<String>,
    pub common: BTreeSet<String>,
    pub addresses: Option<AddressRules>,
    pub fingerprint: Option<String>,
}

impl Policy {
    // A v1 catalog has no region policy. Recognize the same explicit language
    // tags as the existing clients. Do not infer country from a slug or a name.
    pub fn unconfigured() -> Self {
        Self::new(["ar", "en", "uz-Latn", "uz-Cyrl", "ru"], None, None)
    }

    fn new<'a>(
        locales: impl IntoIterator<Item = &'a str>,
        addresses: Option<AddressRules>,
        fingerprint: Option<String>,
    ) -> Self {
        let mut osm_keys = vec!["name".to_owned(), "official_name".to_owned()];
        let mut common = BTreeSet::new();
        for locale in locales {
            common.insert(locale.to_owned());
            for key in ["name", "official_name"] {
                osm_keys.push(format!("{key}:{locale}"));
                if locale == "uz-Latn" {
                    osm_keys.push(format!("{key}:uz"));
                }
            }
            match locale {
                "ar" => {
                    common.insert("ar-SA".to_owned());
                }
                "en" => {
                    common.extend(["en-US".to_owned(), "en-GB".to_owned()]);
                }
                "uz-Latn" => {
                    common.insert("uz".to_owned());
                }
                _ => {}
            }
        }
        Self {
            osm_keys,
            common,
            addresses,
            fingerprint,
        }
    }

    pub fn read(path: &Path, expected_region: &str) -> Result<Self> {
        let mut bytes = Vec::new();
        const MAX_BYTES: u64 = 2 * 1024 * 1024;
        File::open(path)?
            .take(MAX_BYTES + 1)
            .read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() as u64 <= MAX_BYTES,
            "fusion policy exceeds byte limit"
        );
        let p: Projection = serde_json::from_slice(&bytes)?;
        ensure!(
            p.schema_version == 1
                && safe_name(&p.region_id)
                && p.region_id == expected_region
                && p.country_iso.len() == 2
                && p.country_iso.bytes().all(|b| b.is_ascii_uppercase())
                && (1..=128).contains(&p.revision.len())
                && p.revision
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.')),
            "invalid or mismatched fusion policy identity"
        );
        ensure!(
            (1..=16).contains(&p.locales.len())
                && p.locales.iter().all(|locale| locale_shape(locale))
                && p.locales.iter().collect::<BTreeSet<_>>().len() == p.locales.len(),
            "invalid or duplicate fusion locales"
        );
        let fingerprint = policy_fingerprint(&p.region_id, &p.country_iso, &p.revision, &p.locales);
        Ok(Self::new(
            p.locales.iter().map(String::as_str),
            Some(AddressRules::for_country(&p.country_iso)),
            Some(fingerprint),
        ))
    }
}

// Restrict input to canonical language[-Script][-REGION] tags supported by this
// projection. Full ICU validation belongs to the graph RegionPolicy reader.
fn locale_shape(tag: &str) -> bool {
    let mut parts = tag.split('-').peekable();
    let Some(lang) = parts.next() else {
        return false;
    };
    if !(2..=3).contains(&lang.len()) || !lang.bytes().all(|b| b.is_ascii_lowercase()) {
        return false;
    }
    if let Some(script) = parts.next_if(|part| part.len() == 4) {
        if !script.as_bytes()[0].is_ascii_uppercase()
            || !script.bytes().skip(1).all(|b| b.is_ascii_lowercase())
        {
            return false;
        }
    }
    if let Some(region) = parts.next() {
        if !(region.len() == 2 && region.bytes().all(|b| b.is_ascii_uppercase())
            || region.len() == 3 && region.bytes().all(|b| b.is_ascii_digit()))
        {
            return false;
        }
    }
    parts.next().is_none()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn profile_keys_are_ordered_and_restricted() {
        for tag in ["ar", "ru", "en-US", "uz-Latn", "uz-Cyrl-UZ", "es-419"] {
            assert!(locale_shape(tag));
        }
        for tag in [
            "",
            "ru-",
            "RU",
            "uz-cyrl",
            "en_US",
            "ru:evil",
            "en-CA-CA",
            "x",
            "uz-latn-uz",
        ] {
            assert!(!locale_shape(tag));
        }
        let p = Policy::new(["uz-Latn", "ru"], None, None);
        assert!(p.common.contains("uz") && p.common.contains("ru") && !p.common.contains("ar"));
        assert!(
            p.osm_keys.contains(&"official_name:uz".to_owned())
                && !p.osm_keys.contains(&"name:en".to_owned())
        );
    }
}
