//! Immutable gazetteer artifact. Derived Tantivy/R*-tree indexes are rebuilt
//! once from verified places when opening an engine.
use crate::model::*;
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{BufReader, BufWriter, Write},
    path::Path,
};
use tempfile::NamedTempFile;
const MAX_FILE: u64 = 512 * 1024 * 1024;
#[derive(Serialize)]
struct EnvelopeRef<'a> {
    sha256: &'a str,
    gazetteer: &'a Artifact,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    sha256: String,
    gazetteer: Artifact,
}
struct HashWriter(Sha256);
impl Write for HashWriter {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.update(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
pub fn fingerprint(a: &Artifact) -> Result<String> {
    let mut w = HashWriter(Sha256::new());
    serde_json::to_writer(&mut w, a)?;
    Ok(format!("{:x}", w.0.finalize()))
}
pub fn validate(a: &Artifact) -> Result<()> {
    let region = a.region_context()?;
    ensure!(
        a.graph_sha256.len() == 64
            && a.graph_sha256
                .bytes()
                .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f')),
        "invalid graph checksum"
    );
    ensure!(
        a.places.len() <= place_limit(&region) && a.stats.indexed_places == a.places.len(),
        "invalid place count"
    );
    ensure!(
        a.excluded_pickup_ways.len() <= 300_000
            && a.stats.pickup_excluded_ways == a.excluded_pickup_ways.len()
            && a.excluded_pickup_ways.windows(2).all(|v| v[0] < v[1]),
        "invalid exclusion index"
    );
    let mut bytes = 0usize;
    let mut pickup = 0;
    for p in &a.places {
        p.coordinate.validate()?;
        ensure!(
            region.contains(p.coordinate) && a.permits_labels(p),
            "place outside region or unsupported localized label"
        );
        let (kind, id) = p.id.split_once(':').context("invalid OSM place id")?;
        ensure!(
            matches!(kind, "node" | "way" | "relation") && id.parse::<i64>().is_ok(),
            "invalid OSM object id"
        );
        ensure!(p.aliases.len() <= 12, "alias budget exceeded");
        for field in p.text_fields() {
            ensure!(
                !field.trim().is_empty()
                    && field.len() <= 512
                    && !field.chars().any(|c| c.is_control()
                        || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')),
                "invalid label or address"
            );
            bytes = bytes
                .checked_add(field.len())
                .context("text size overflow")?;
            ensure!(bytes <= MAX_TEXT_BYTES, "text size budget exceeded");
        }
        if p.pickup_evidence {
            ensure!(
                !region.motorcar()
                    && kind == "node"
                    && p.geometry_kind == GeometryKind::MappedPoint
                    && matches!(p.category, Category::TaxiStand | Category::Entrance),
                "invalid pickup evidence"
            );
            pickup += 1;
        }
    }
    ensure!(
        pickup == a.stats.mapped_pickup_evidence && a.places.windows(2).all(|v| v[0].id < v[1].id),
        "invalid place index"
    );
    Ok(())
}
pub fn save(a: &Artifact, path: &Path) -> Result<String> {
    validate(a)?;
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    std::fs::create_dir_all(parent)?;
    let sha = fingerprint(a)?;
    let mut file = NamedTempFile::new_in(parent)?;
    {
        let mut w = BufWriter::new(file.as_file_mut());
        serde_json::to_writer(
            &mut w,
            &EnvelopeRef {
                sha256: &sha,
                gazetteer: a,
            },
        )?;
        w.flush()?;
    }
    ensure!(
        file.as_file().metadata()?.len() <= MAX_FILE,
        "gazetteer size exceeded"
    );
    file.as_file().sync_all()?;
    file.persist_noclobber(path)
        .map_err(|e| e.error)
        .context("use a new immutable gazetteer filename")?;
    #[cfg(unix)]
    File::open(parent)?.sync_all()?;
    Ok(sha)
}
pub fn load(path: &Path) -> Result<Artifact> {
    let f = File::open(path)?;
    ensure!(
        f.metadata()?.len() <= MAX_FILE,
        "oversized gazetteer artifact"
    );
    let e: Envelope = serde_json::from_reader(BufReader::new(f))?;
    ensure!(
        fingerprint(&e.gazetteer)? == e.sha256,
        "gazetteer checksum mismatch"
    );
    validate(&e.gazetteer)?;
    Ok(e.gazetteer)
}
