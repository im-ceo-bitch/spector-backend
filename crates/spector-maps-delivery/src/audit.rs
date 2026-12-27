//! Offline full archive scan; verify each stored tile and gather transport metrics.
use crate::{
    model::{Options, LAYERS, MAX_TILE_BYTES},
    pack::Pack,
    tiles,
};
use anyhow::{ensure, Result};
use geozero::mvt::{Message, Tile};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Instant,
};

pub fn run(pack: &Pack) -> Result<Value> {
    let grid = tile_grid::tms().lookup("WebMercatorQuad")?;
    let coords = tiles::enumerate(
        &grid,
        pack.manifest.bounds,
        Options {
            min_zoom: pack.manifest.min_zoom,
            max_zoom: pack.manifest.max_zoom,
            max_tiles: crate::model::MAX_TILES,
        },
    )?;
    let graph_field = pack.manifest.graph_field();
    let mut counts = BTreeMap::<u8, usize>::new();
    let mut layer_counts = BTreeMap::<String, usize>::new();
    let mut languages = BTreeMap::<String, usize>::new();
    let mut unique = BTreeMap::<String, BTreeSet<String>>::new();
    let mut codepoints = BTreeSet::<u32>::new();
    let mut raw_bytes = 0u64;
    let mut gzip_bytes = 0u64;
    let mut max_raw = 0usize;
    let mut size_samples = Vec::new();
    let mut latency = Vec::new();
    let mut height_count = 0usize;
    let mut output_tiles = 0usize;
    let mut total_features = 0usize;
    for coord in coords {
        let start = Instant::now();
        let Some(raw) = pack.tile(coord, false)? else {
            continue;
        };
        latency.push(start.elapsed().as_secs_f64() * 1000.);
        let gz = pack
            .tile(coord, true)?
            .ok_or_else(|| anyhow::anyhow!("compressed representation missing"))?;
        ensure!(
            raw.len() <= MAX_TILE_BYTES && !raw.is_empty(),
            "invalid raw tile length"
        );
        raw_bytes += raw.len() as u64;
        gzip_bytes += gz.len() as u64;
        max_raw = max_raw.max(raw.len());
        size_samples.push(gz.len());
        output_tiles += 1;
        *counts.entry(coord.z()).or_default() += 1;
        let tile = Tile::decode(&raw[..])?;
        ensure!(!tile.layers.is_empty(), "empty stored tile");
        for layer in tile.layers {
            ensure!(
                layer.version == 2
                    && layer.extent == Some(4096)
                    && LAYERS
                        .iter()
                        .any(|(l, z)| *l == layer.name && *z <= coord.z()),
                "invalid MVT layer"
            );
            *layer_counts.entry(layer.name.clone()).or_default() += layer.features.len();
            total_features += layer.features.len();
            for f in layer.features {
                ensure!(
                    !f.geometry.is_empty() && f.tags.len() % 2 == 0,
                    "empty geometry or malformed tag pairs"
                );
                let mut id = None;
                for pair in f.tags.as_chunks::<2>().0 {
                    let key = layer
                        .keys
                        .get(pair[0] as usize)
                        .ok_or_else(|| anyhow::anyhow!("bad tag key"))?;
                    let v = layer
                        .values
                        .get(pair[1] as usize)
                        .ok_or_else(|| anyhow::anyhow!("bad tag value"))?;
                    let localized = key.strip_prefix("name_").is_some_and(|lang| {
                        pack.manifest
                            .region_policy
                            .as_ref()
                            .is_some_and(|p| p.locales.iter().any(|l| l == lang))
                    });
                    ensure!(
                        localized
                            || key == graph_field
                            || matches!(
                                key.as_str(),
                                "osm_id"
                                    | "source_id"
                                    | "source_attribution"
                                    | "class"
                                    | "name"
                                    | "name_ar"
                                    | "name_en"
                                    | "height_m"
                            ),
                        "unexpected property {key}"
                    );
                    if matches!(key.as_str(), "osm_id" | "source_id") {
                        id = v.string_value.clone();
                    }
                    if localized || matches!(key.as_str(), "name" | "name_ar" | "name_en") {
                        let name = v
                            .string_value
                            .as_ref()
                            .ok_or_else(|| anyhow::anyhow!("invalid name"))?;
                        *languages.entry(key.clone()).or_default() += 1;
                        codepoints.extend(name.chars().map(u32::from));
                    }
                    if key == "height_m" {
                        ensure!(
                            v.double_value
                                .is_some_and(|h| h.is_finite() && h > 0. && h <= 1000.),
                            "invalid height"
                        );
                        height_count += 1;
                    }
                }
                if coord.z() == pack.manifest.max_zoom {
                    unique
                        .entry(layer.name.clone())
                        .or_default()
                        .insert(id.ok_or_else(|| anyhow::anyhow!("missing ID"))?);
                }
            }
        }
    }
    ensure!(
        output_tiles == pack.manifest.stats.written_tiles
            && total_features == pack.manifest.stats.encoded_features,
        "archive statistics mismatch"
    );
    ensure!(
        pack.manifest.stats.raw_tile_bytes == 0 || raw_bytes == pack.manifest.stats.raw_tile_bytes,
        "raw byte count mismatch"
    );
    size_samples.sort_unstable();
    latency.sort_by(f64::total_cmp);
    let p95 = (size_samples.len() * 95).div_ceil(100).saturating_sub(1);
    Ok(
        json!({"archive_sha256":pack.sha256,"tiles":output_tiles,"tiles_by_zoom":counts,"layer_feature_instances":layer_counts,
        "distinct_source_ids_at_max_zoom":unique.into_iter().map(|(k,v)|(k,v.len())).collect::<BTreeMap<_,_>>(),
        "name_tag_instances":languages,"height_feature_instances":height_count,"label_codepoints":codepoints,
        "raw_tile_bytes":raw_bytes,"gzip_tile_bytes":gzip_bytes,"max_raw_tile_bytes":max_raw,
        "gzip_tile_p95_bytes":size_samples.get(p95),"local_read_decompress_p95_ms":latency.get(p95),"encoded_features":total_features}),
    )
}
