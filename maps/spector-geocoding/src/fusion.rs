//! Shared licensed Overture selection for search and visual maps; never pickup evidence.
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use spector_map_data::{
    model::{Provider, Record},
    Snapshot,
};
use spector_road_graph::{model::Coordinate, region::RegionContext};
use std::io::{Read, Seek, SeekFrom};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    path::Path,
};

pub type RegionalVisualPlace = (VisualPlace, BTreeMap<String, String>);
pub type VisualPlace = (String, [Option<String>; 3], Coordinate, String);

pub struct Selection {
    pub provenance: FusionProvenance,
    allowed: BTreeMap<String, String>,
    policy_pin: Option<String>,
}
impl Selection {
    pub fn open(snapshot: &Snapshot, path: &Path, expected: &str) -> Result<Self> {
        let mut file = File::open(path)?;
        ensure!(
            is_sha(expected)
                && file.metadata()?.len() <= 64 * 1024 * 1024
                && file_sha256(&mut file)? == expected,
            "fusion checksum/size mismatch"
        );
        let v: Value = serde_json::from_reader(file)?;
        let report = &v["report"];
        ensure!(
            report["algorithm"] == "spector-fusion-v1"
                && report["manifest_sha256"] == snapshot.meta.manifest_sha256
                && report["region"] == snapshot.meta.manifest.region
                && report["release"] == snapshot.meta.manifest.release,
            "fusion snapshot mismatch"
        );
        let policy_pin = report
            .get("fusion_policy_sha256")
            .map(|value| -> Result<String> {
                let pin = value
                    .as_str()
                    .filter(|s| is_sha(s))
                    .context("invalid fusion policy pin")?;
                let version_input = serde_json::to_vec(&[
                    &report["algorithm"],
                    &report["region"],
                    &report["release"],
                    &report["manifest_sha256"],
                    &report["normalized_records_sha256"],
                    value,
                ])?;
                ensure!(
                    report["fusion_version_id"]
                        == format!("fusion-v1:{:x}", Sha256::digest(version_input)),
                    "fusion policy/version mismatch"
                );
                Ok(pin.to_owned())
            })
            .transpose()?;
        let inputs: Vec<_> = snapshot
            .meta
            .manifest
            .inputs
            .iter()
            .filter(|i| {
                i.provider == Provider::Overture
                    && i.theme.as_deref() == Some("places")
                    && i.license == "CDLA-Permissive-2.0"
            })
            .collect();
        let input = inputs.first().context("no CDLA Overture places input")?;
        ensure!(
            inputs.iter().all(|i| i.dataset == input.dataset),
            "multiple overlay datasets unsupported"
        );
        let blocked: BTreeSet<_> = v["decisions"]
            .as_array()
            .context("fusion decisions missing")?
            .iter()
            .filter_map(|d| d["overture_source_identity"].as_str())
            .collect();
        let mut allowed = BTreeMap::new();
        for e in v["entities"]
            .as_array()
            .context("fusion entities missing")?
        {
            let s = &e["source"];
            if s["dataset"] != input.dataset
                || e["resolution"] != "unlinked"
                || blocked.contains(s["source_identity"].as_str().unwrap_or(""))
            {
                continue;
            }
            let Some(c) = e["category"].as_str() else {
                continue;
            };
            let id = s["id"].as_str().context("missing overlay ID")?;
            ensure!(
                allowed.insert(id.to_owned(), c.to_owned()).is_none(),
                "duplicate fusion entity"
            );
        }
        Ok(Self {
            provenance: FusionProvenance {
                sha256: expected.into(),
                version: report["fusion_version_id"]
                    .as_str()
                    .context("missing fusion version")?
                    .into(),
                dataset: input.dataset.clone(),
                attribution: input.attribution.clone(),
                license: input.license.clone(),
            },
            allowed,
            policy_pin,
        })
    }
    /// Check once, before either consumer starts importing a regional selection.
    /// Previously published overlays have no policy digest and retain their original SHA.
    pub fn validate_region(&self, region: &RegionContext) -> Result<()> {
        if let Some(pin) = &self.policy_pin {
            let policy = region
                .policy()
                .context("regional fusion requires regional graph")?;
            let expected = spector_map_data::fusion::policy_fingerprint(
                &policy.region_id,
                &policy.country_iso,
                &policy.revision,
                &policy.locales,
            );
            ensure!(*pin == expected, "fusion and graph policy mismatch");
        }
        Ok(())
    }
    pub fn feature(&self, r: &Record) -> Result<Option<VisualPlace>> {
        Ok(self
            .regional_feature(r, &RegionContext::legacy())?
            .map(|(place, _)| place))
    }
    pub fn regional_feature(
        &self,
        r: &Record,
        region: &RegionContext,
    ) -> Result<Option<RegionalVisualPlace>> {
        let Some(class) = self.allowed.get(&r.id) else {
            return Ok(None);
        };
        if r.properties["confidence"].as_f64().unwrap_or(0.) < 0.70
            || r.properties["operating_status"]
                .as_str()
                .is_some_and(|s| s != "open")
        {
            return Ok(None);
        }
        let Some(sources) = r.properties["sources"].as_array() else {
            return Ok(None);
        };
        if sources.is_empty()
            || sources
                .iter()
                .any(|s| s["license"] != "CDLA-Permissive-2.0")
        {
            return Ok(None);
        }
        let providers: BTreeSet<_> = sources
            .iter()
            .filter_map(|s| s["dataset"].as_str())
            .collect();
        if providers.is_empty() {
            return Ok(None);
        }
        let names = &r.properties["names"];
        fn clean(v: Option<&Value>) -> Option<String> {
            v?.as_str()
                .map(str::trim)
                .filter(|s| {
                    !s.is_empty()
                        && s.len() <= 512
                        && !s.chars().any(|c| {
                            c.is_control()
                                || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
                        })
                })
                .map(str::to_owned)
        }
        let common = &names["common"];
        let localized = |keys: &[&str]| {
            keys.iter().find_map(|k| {
                clean(common.get(*k)).or_else(|| {
                    common.as_array()?.iter().find_map(|a| {
                        if a.get("key").and_then(Value::as_str) == Some(*k) {
                            clean(a.get("value"))
                        } else if a.get(0).and_then(Value::as_str) == Some(*k) {
                            clean(a.get(1))
                        } else {
                            None
                        }
                    })
                })
            })
        };
        let names = [
            clean(names.get("primary")),
            localized(&["ar", "ar-SA"]),
            localized(&["en", "en-US", "en-GB"]),
        ];
        let extra: BTreeMap<_, _> = region
            .policy()
            .iter()
            .flat_map(|p| &p.locales)
            .filter(|lang| !matches!(lang.as_str(), "ar" | "en"))
            .filter_map(|lang| {
                let name = if lang == "uz-Latn" {
                    localized(&["uz-Latn", "uz"])
                } else {
                    localized(&[lang])
                }?;
                Some((lang.clone(), name))
            })
            .collect();
        if extra.is_empty() && names.iter().all(Option::is_none) {
            return Ok(None);
        }
        let Some(g) = &r.geometry else {
            return Ok(None);
        };
        if g["type"] != "Point" {
            return Ok(None);
        }
        let Some(lon) = g["coordinates"][0].as_f64() else {
            return Ok(None);
        };
        let Some(lat) = g["coordinates"][1].as_f64() else {
            return Ok(None);
        };
        let p = Coordinate::new(lon, lat)?;
        if !region.contains(p) {
            return Ok(None);
        }
        Ok(Some((
            (
                class.clone(),
                names,
                p,
                providers.into_iter().collect::<Vec<_>>().join("; "),
            ),
            extra,
        )))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FusionProvenance {
    pub sha256: String,
    pub version: String,
    pub dataset: String,
    pub attribution: String,
    pub license: String,
}
pub fn is_sha(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
pub(crate) fn file_sha256(file: &mut File) -> Result<String> {
    file.seek(SeekFrom::Start(0))?;
    let mut hash = Sha256::new();
    let mut buf = [0u8; 65536];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
    }
    file.seek(SeekFrom::Start(0))?;
    Ok(format!("{:x}", hash.finalize()))
}
