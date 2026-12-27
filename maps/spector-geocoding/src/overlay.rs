//! Optional immutable, separately licensed POI layer. No inferred addresses or pickup permissions.
use crate::{
    fusion::{file_sha256, is_sha, FusionProvenance, Selection},
    model::*,
    storage,
};
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use spector_map_data::Snapshot;
use std::{
    fs::File,
    io::{BufReader, BufWriter, Write},
    path::Path,
};
const MAX_BYTES: u64 = 64 * 1024 * 1024;
const MAX_RECORDS: usize = 50_000;
pub const PROFILE: &str = "saudi-search-overlay-v1";
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub place: Place,
    pub provider_attribution: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Overlay {
    pub profile: String,
    pub gazetteer_sha256: String,
    pub graph_sha256: String,
    pub manifest_sha256: String,
    pub region: String,
    pub release: String,
    pub bounds: [f64; 4],
    pub fusion: FusionProvenance,
    pub entries: Vec<Entry>,
}
#[derive(Debug)]
pub struct VerifiedOverlay {
    pub(crate) data: Overlay,
    pub(crate) sha256: String,
}
impl VerifiedOverlay {
    pub fn sha256(&self) -> &str {
        &self.sha256
    }
    pub fn data(&self) -> &Overlay {
        &self.data
    }
}
fn category(class: &str) -> Category {
    match class {
        "mosque" | "place_of_worship" | "religious" | "worship" => Category::Worship,
        "hospital" | "clinic" | "medical" | "healthcare" => Category::Hospital,
        "hotel" | "accommodation" => Category::Hotel,
        "mall" | "shopping" | "supermarket" | "grocery" | "clothing" | "retail" | "shop"
        | "clothes" | "furniture" | "electronics" | "convenience" | "bakery" => Category::Shopping,
        "airport" => Category::Airport,
        "transport" => Category::Transport,
        _ => Category::Other,
    }
}
fn clean(s: &str) -> bool {
    !s.trim().is_empty()
        && s.len() <= 512
        && !s
            .chars()
            .any(|c| c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
}
fn in_bounds(b: [f64; 4], p: spector_road_graph::model::Coordinate) -> bool {
    (b[0]..=b[2]).contains(&p.lon) && (b[1]..=b[3]).contains(&p.lat)
}
fn profile(a: &Artifact) -> &'static str {
    if a.region_policy.is_some() {
        "regional-search-overlay-v2"
    } else {
        PROFILE
    }
}
impl Overlay {
    pub fn validate(&self, a: &Artifact) -> Result<()> {
        ensure!(
            self.profile == profile(a)
                && self.gazetteer_sha256 == storage::fingerprint(a)?
                && self.graph_sha256 == a.graph_sha256
                && self.manifest_sha256 == a.source.manifest_sha256
                && self.region == a.source.region
                && self.release == a.source.map_release,
            "search overlay provenance mismatch"
        );
        ensure!(
            self.fusion.license == "CDLA-Permissive-2.0"
                && is_sha(&self.fusion.sha256)
                && self
                    .fusion
                    .version
                    .strip_prefix("fusion-v1:")
                    .is_some_and(is_sha)
                && clean(&self.fusion.dataset)
                && clean(&self.fusion.attribution),
            "invalid search overlay source"
        );
        let region = a.region_context()?;
        let b = self.bounds;
        ensure!(
            b.iter().all(|x| x.is_finite())
                && b[0] < b[2]
                && b[1] < b[3]
                && b[0] >= -180.
                && b[2] <= 180.
                && b[1] >= -90.
                && b[3] <= 90.
                && (region.is_legacy()
                    || (region
                        .graph_contains(spector_road_graph::model::Coordinate::new(b[0], b[1])?)
                        && region.graph_contains(spector_road_graph::model::Coordinate::new(
                            b[2], b[3]
                        )?))),
            "invalid overlay extent"
        );
        ensure!(
            self.entries.len() <= MAX_RECORDS
                && self
                    .entries
                    .windows(2)
                    .all(|e| e[0].place.id < e[1].place.id),
            "overlay count or order invalid"
        );
        for e in &self.entries {
            let p = &e.place;
            p.coordinate.validate()?;
            let id =
                p.id.strip_prefix("overture:")
                    .context("invalid overlay identity")?;
            ensure!(
                !id.is_empty()
                    && id.len() <= 128
                    && id
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
                    && region.contains(p.coordinate)
                    && a.permits_labels(p)
                    && in_bounds(b, p.coordinate)
                    && p.geometry_kind == GeometryKind::MappedPoint
                    && p.address == Address::default()
                    && p.aliases.is_empty()
                    && !p.pickup_evidence
                    && !matches!(
                        p.category,
                        Category::Address
                            | Category::Road
                            | Category::Entrance
                            | Category::TaxiStand
                    )
                    && (!p.names_by_locale.is_empty()
                        || [&p.name, &p.name_ar, &p.name_en]
                            .into_iter()
                            .any(Option::is_some))
                    && p.text_fields().all(clean)
                    && clean(&e.provider_attribution),
                "invalid overlay record"
            );
        }
        Ok(())
    }
}
pub fn build(
    snapshot: &Snapshot,
    a: &Artifact,
    selection: &Selection,
    bounds: [f64; 4],
) -> Result<Overlay> {
    ensure!(
        snapshot.meta.manifest_sha256 == a.source.manifest_sha256,
        "catalog/gazetteer mismatch"
    );
    let region = a.region_context()?;
    selection.validate_region(&region)?;
    let mut entries = Vec::new();
    snapshot.for_each_dataset(&selection.provenance.dataset, |r| {
        if let Some((
            (class, [name, name_ar, name_en], coordinate, provider_attribution),
            names_by_locale,
        )) = selection.regional_feature(&r, &region)?
        {
            if in_bounds(bounds, coordinate) {
                ensure!(entries.len() < MAX_RECORDS, "partition overlay");
                entries.push(Entry {
                    place: Place {
                        id: format!("overture:{}", r.id),
                        category: category(&class),
                        coordinate,
                        geometry_kind: GeometryKind::MappedPoint,
                        name,
                        name_ar,
                        name_en,
                        names_by_locale,
                        aliases: vec![],
                        address: Address::default(),
                        pickup_evidence: false,
                    },
                    provider_attribution,
                });
            }
        }
        Ok(())
    })?;
    entries.sort_by(|a, b| a.place.id.cmp(&b.place.id));
    let result = Overlay {
        profile: profile(a).into(),
        gazetteer_sha256: storage::fingerprint(a)?,
        graph_sha256: a.graph_sha256.clone(),
        manifest_sha256: a.source.manifest_sha256.clone(),
        region: a.source.region.clone(),
        release: a.source.map_release.clone(),
        bounds,
        fusion: selection.provenance.clone(),
        entries,
    };
    result.validate(a)?;
    Ok(result)
}
pub fn save(data: &Overlay, a: &Artifact, path: &Path) -> Result<String> {
    data.validate(a)?;
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    std::fs::create_dir_all(parent)?;
    let mut f = tempfile::NamedTempFile::new_in(parent)?;
    {
        let mut w = BufWriter::new(f.as_file_mut());
        serde_json::to_writer(&mut w, data)?;
        w.flush()?;
    }
    ensure!(
        f.as_file().metadata()?.len() <= MAX_BYTES,
        "overlay too large"
    );
    let sha = file_sha256(f.as_file_mut())?;
    f.as_file().sync_all()?;
    f.persist_noclobber(path).map_err(|e| e.error)?;
    #[cfg(unix)]
    File::open(parent)?.sync_all()?;
    Ok(sha)
}
pub fn load(path: &Path, expected: &str, a: &Artifact) -> Result<VerifiedOverlay> {
    let mut f = File::open(path)?;
    ensure!(
        is_sha(expected) && f.metadata()?.len() <= MAX_BYTES && file_sha256(&mut f)? == expected,
        "overlay size/checksum mismatch"
    );
    let data: Overlay = serde_json::from_reader(BufReader::new(f))?;
    data.validate(a)?;
    Ok(VerifiedOverlay {
        data,
        sha256: expected.into(),
    })
}
