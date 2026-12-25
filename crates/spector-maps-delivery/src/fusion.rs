//! Optional CDLA places visual overlay, separate source layer; never routing or pickup evidence.
use crate::model::{is_sha, FusionProvenance};
use anyhow::{ensure, Context, Result};
use serde_json::Value;
use spector_map_data::{
    model::{Provider, Record},
    Snapshot,
};
use spector_road_graph::model::Coordinate;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    path::Path,
};

type VisualPlace = (String, [Option<String>; 3], Coordinate, String);

pub struct Selection {
    pub provenance: FusionProvenance,
    allowed: BTreeMap<String, String>,
}
impl Selection {
    pub fn open(snapshot: &Snapshot, path: &Path, expected: &str) -> Result<Self> {
        let mut file = File::open(path)?;
        ensure!(
            is_sha(expected)
                && file.metadata()?.len() <= 64 * 1024 * 1024
                && crate::pack::sha256(&mut file)? == expected,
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
        })
    }
    pub(crate) fn feature(&self, r: &Record) -> Result<Option<VisualPlace>> {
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
        if names.iter().all(Option::is_none) {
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
        if !p.in_saudi_envelope() {
            return Ok(None);
        }
        Ok(Some((
            class.clone(),
            names,
            p,
            providers.into_iter().collect::<Vec<_>>().join("; "),
        )))
    }
}
