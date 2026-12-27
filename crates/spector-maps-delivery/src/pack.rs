//! Immutable PMTiles publication and verified local-file reader.
use crate::{
    model::{is_sha, Manifest, Options, MAX_PACK_BYTES, MAX_TILE_BYTES, PROFILE, REGIONAL_PROFILE},
    source, tiles,
};
use anyhow::{ensure, Context, Result};
use pmtiles::{Compression, PmTilesReader, PmTilesWriter, TileCoord, TileType};
use sha2::{Digest, Sha256};
use spector_geocoding::model::Artifact;
use spector_map_data::Snapshot;
use spector_road_graph::RoadGraph;
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::Path,
};
use tempfile::NamedTempFile;

pub fn sha256(file: &mut File) -> Result<String> {
    file.seek(SeekFrom::Start(0))?;
    let mut hash = Sha256::new();
    let mut buffer = [0u8; 65536];
    loop {
        let n = file.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        hash.update(&buffer[..n]);
    }
    file.seek(SeekFrom::Start(0))?;
    Ok(format!("{:x}", hash.finalize()))
}
pub fn build(
    snapshot: &Snapshot,
    graph: &RoadGraph,
    gazetteer: &Artifact,
    path: &Path,
    options: Options,
) -> Result<(Manifest, String)> {
    build_with_fusion(snapshot, graph, gazetteer, path, options, None)
}
pub fn build_with_fusion(
    snapshot: &Snapshot,
    graph: &RoadGraph,
    gazetteer: &Artifact,
    path: &Path,
    options: Options,
    fusion: Option<&crate::fusion::Selection>,
) -> Result<(Manifest, String)> {
    build_with_coverage(snapshot, graph, gazetteer, path, options, fusion, None)
}
pub fn build_with_coverage(
    snapshot: &Snapshot,
    graph: &RoadGraph,
    gazetteer: &Artifact,
    path: &Path,
    options: Options,
    fusion: Option<&crate::fusion::Selection>,
    coverage: Option<[f64; 4]>,
) -> Result<(Manifest, String)> {
    options.validate()?;
    let grid = tile_grid::tms().lookup("WebMercatorQuad")?;
    let (features, source_bounds, stats) =
        source::collect(snapshot, graph, gazetteer, &grid, fusion)?;
    let bounds = coverage.unwrap_or(source_bounds);
    let [w, s, e, n] = bounds;
    ensure!(
        bounds.iter().all(|v| v.is_finite())
            && w <= e
            && s <= n
            && w >= source_bounds[0]
            && s >= source_bounds[1]
            && e <= source_bounds[2]
            && n <= source_bounds[3],
        "selected coverage is invalid or outside source feature extent"
    );
    let mut m = Manifest {
        schema_version: if graph.region().is_legacy() { 1 } else { 2 },
        profile: if graph.region().is_legacy() {
            PROFILE
        } else {
            REGIONAL_PROFILE
        }
        .into(),
        region_policy: graph.region().policy().cloned(),
        source: graph.artifact().source.clone(),
        graph_sha256: spector_road_graph::storage::fingerprint(graph.artifact())?,
        gazetteer_sha256: spector_geocoding::storage::fingerprint(gazetteer)?,
        bounds,
        source_bounds: coverage.map(|_| source_bounds),
        min_zoom: options.min_zoom,
        max_zoom: options.max_zoom,
        stats,
        fusion: fusion.map(|f| f.provenance.clone()),
    };
    let coords = tiles::enumerate(&grid, bounds, options)?;
    m.stats.examined_tiles = coords.len();
    let renderer = tiles::Renderer::new(&features, &grid, m.graph_field());
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    std::fs::create_dir_all(parent)?;
    ensure!(!path.exists(), "use a new immutable PMTiles filename");
    let mut temp = NamedTempFile::new_in(parent)?;
    let [w, s, e, n] = bounds;
    let mut writer = PmTilesWriter::new(TileType::Mvt)
        .bounds(w, s, e, n)
        .min_zoom(options.min_zoom)
        .max_zoom(options.max_zoom)
        .center((w + e) / 2., (s + n) / 2.)
        .center_zoom(options.max_zoom.min(13))
        .create(temp.as_file_mut())?;
    let mut total = 0u64;
    for coord in coords {
        let (raw, count) = renderer.tile(coord)?;
        if raw.is_empty() {
            continue;
        }
        total = total
            .checked_add(raw.len() as u64)
            .context("tile byte overflow")?;
        ensure!(
            total <= MAX_PACK_BYTES,
            "total uncompressed tile budget exceeded"
        );
        m.stats.written_tiles += 1;
        m.stats.encoded_features += count;
        m.stats.max_tile_bytes = m.stats.max_tile_bytes.max(raw.len());
        writer.add_tile(coord, &raw)?;
    }
    m.stats.raw_tile_bytes = total;
    m.validate()?;
    writer.set_metadata(serde_json::to_string(&serde_json::json!({"name":format!("Spector Maps — {}",m.source.region),"format":"pbf","attribution":m.attribution(),"vector_layers":m.vector_layers(),"spector":m}))?);
    writer.finalize()?;
    temp.as_file().sync_all()?;
    ensure!(
        temp.as_file().metadata()?.len() <= MAX_PACK_BYTES,
        "archive size exceeded"
    );
    let sha = sha256(temp.as_file_mut())?;
    // Read the actual packed header/metadata before publishing it.
    let verified = Pack::open_file(temp.reopen()?, &sha)?;
    ensure!(
        verified.manifest.stats.written_tiles == m.stats.written_tiles,
        "archive verification mismatch"
    );
    drop(verified);
    temp.persist_noclobber(path)
        .map_err(|e| e.error)
        .context("immutable pack publication failed")?;
    #[cfg(unix)]
    File::open(parent)?.sync_all()?;
    Ok((m, sha))
}
pub struct Pack {
    pub manifest: Manifest,
    pub sha256: String,
    reader: PmTilesReader<File>,
}
impl Pack {
    pub fn open(path: &Path, expected: &str) -> Result<Self> {
        Self::open_file(File::open(path)?, expected)
    }
    fn open_file(mut file: File, expected: &str) -> Result<Self> {
        ensure!(is_sha(expected), "expected lowercase SHA-256 required");
        let before = file.metadata()?;
        ensure!(
            before.is_file() && before.len() <= MAX_PACK_BYTES,
            "invalid archive size/type"
        );
        ensure!(sha256(&mut file)? == expected, "archive checksum mismatch");
        let after = file.metadata()?;
        ensure!(
            after.len() == before.len() && after.modified()? == before.modified()?,
            "archive changed during verification"
        );
        let reader = PmTilesReader::try_from_source(file)?;
        let h = reader.get_header();
        ensure!(
            h.tile_type == TileType::Mvt && h.tile_compression == Compression::Gzip,
            "unsupported tile format/compression"
        );
        let metadata: serde_json::Value = serde_json::from_str(&reader.get_metadata()?)?;
        let manifest: Manifest = serde_json::from_value(metadata["spector"].clone())?;
        manifest.validate()?;
        ensure!(
            h.min_zoom == manifest.min_zoom && h.max_zoom == manifest.max_zoom,
            "header zoom mismatch"
        );
        for (a, b) in [
            h.min_longitude,
            h.min_latitude,
            h.max_longitude,
            h.max_latitude,
        ]
        .into_iter()
        .zip(manifest.bounds)
        {
            ensure!((a - b).abs() <= 0.0000002, "header extent mismatch");
        }
        Ok(Self {
            manifest,
            sha256: expected.into(),
            reader,
        })
    }
    pub fn tile(&self, coord: TileCoord, gzip: bool) -> Result<Option<Vec<u8>>> {
        if coord.z() < self.manifest.min_zoom || coord.z() > self.manifest.max_zoom {
            return Ok(None);
        }
        let data = if gzip {
            self.reader.get_tile(coord)?
        } else {
            self.reader.get_tile_decompressed(coord)?
        };
        if let Some(data) = data {
            ensure!(
                data.len() <= MAX_TILE_BYTES + 4096,
                "stored tile exceeds byte budget"
            );
            Ok(Some(data.to_vec()))
        } else {
            Ok(None)
        }
    }
}
