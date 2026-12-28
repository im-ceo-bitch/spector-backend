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
    scan(pack, false)
}

/// Include label candidates selected by the same locale fallback as the
/// style. Collision placement and shaping still require a device test.
pub fn scan(pack: &Pack, display_labels: bool) -> Result<Value> {
    let mut display = BTreeMap::<String, BTreeSet<u32>>::new();
    if display_labels {
        if let Some(policy) = &pack.manifest.region_policy {
            for lang in &policy.locales {
                display.entry(lang.clone()).or_default();
            }
        } else {
            for lang in ["ar", "en"] {
                display.entry(lang.into()).or_default();
            }
        }
    }
    let mut observed = BTreeMap::<i8, usize>::new();
    let mut bridges = 0usize;
    let mut tunnels = 0usize;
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
            let address_layer = layer.name == "addresses";
            let allowed_layer = if address_layer {
                pack.manifest.has_house_numbers() && coord.z() >= crate::model::NUMBER_ZOOM
            } else {
                LAYERS
                    .iter()
                    .any(|(l, z)| *l == layer.name && *z <= coord.z())
            };
            ensure!(
                layer.version == 2 && layer.extent == Some(4096) && allowed_layer,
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
                let mut number_seen = false;
                let mut class_seen = false;
                if address_layer {
                    ensure!(
                        f.r#type == Some(geozero::mvt::tile::GeomType::Point as i32)
                            && matches!(&f.geometry[..], [9,x,y] if x%2==0 && y%2==0 && *x <= 8192 && *y <= 8192)
                            && f.tags.len() == 6,
                        "invalid house number point or tag count"
                    );
                }
                let mut structure = crate::source::RoadStructure::default();
                let mut labels = BTreeMap::new();
                let mut settlement = false;
                for pair in f.tags.as_chunks::<2>().0 {
                    let key = layer
                        .keys
                        .get(pair[0] as usize)
                        .ok_or_else(|| anyhow::anyhow!("bad tag key"))?;
                    let v = layer
                        .values
                        .get(pair[1] as usize)
                        .ok_or_else(|| anyhow::anyhow!("bad tag value"))?;
                    if address_layer {
                        let text = v
                            .string_value
                            .as_deref()
                            .ok_or_else(|| anyhow::anyhow!("invalid address value"))?;
                        match key.as_str() {
                            "osm_id" => {
                                ensure!(
                                    text.split_once(':').is_some_and(|(kind, value)| matches!(
                                        kind,
                                        "node" | "way" | "relation"
                                    ) && value
                                        .parse::<u64>()
                                        .is_ok_and(|n| n > 0)),
                                    "invalid address source"
                                );
                                id = Some(text.to_owned());
                            }
                            "class" => {
                                ensure!(text == "house_number", "invalid address class");
                                class_seen = true;
                            }
                            "number" => {
                                ensure!(crate::source::valid_number(text), "invalid house number");
                                number_seen = true;
                                codepoints.extend(text.chars().map(u32::from));
                                for cps in display.values_mut() {
                                    cps.extend(text.chars().map(u32::from));
                                }
                            }
                            _ => anyhow::bail!("unexpected address property {key}"),
                        }
                        continue;
                    }
                    let localized = key.strip_prefix("name_").is_some_and(|lang| {
                        pack.manifest
                            .region_policy
                            .as_ref()
                            .is_some_and(|p| p.locales.iter().any(|l| l == lang))
                    });
                    let is_grade = matches!(key.as_str(), "bridge" | "tunnel" | "layer");
                    if is_grade {
                        ensure!(
                            layer.name == "roads" && !pack.manifest.stats.road_levels.is_empty(),
                            "undeclared road structure"
                        );
                        match key.as_str() {
                            "bridge" | "tunnel" => {
                                let flag = v
                                    .bool_value
                                    .ok_or_else(|| anyhow::anyhow!("invalid structure flag"))?;
                                let field = if key == "bridge" {
                                    &mut structure.bridge
                                } else {
                                    &mut structure.tunnel
                                };
                                ensure!(field.replace(flag).is_none(), "repeated structure flag");
                            }
                            _ => {
                                let level = v
                                    .double_value
                                    .ok_or_else(|| anyhow::anyhow!("invalid road layer"))?;
                                ensure!(
                                    level.fract() == 0.0
                                        && level.abs() <= f64::from(crate::model::MAX_ROAD_LAYER),
                                    "invalid layer"
                                );
                                ensure!(
                                    structure.layer.replace(level as i8).is_none(),
                                    "repeated road layer"
                                );
                            }
                        }
                    }
                    if key == "class" {
                        settlement = v.string_value.as_deref() == Some("settlement");
                    }
                    ensure!(
                        is_grade
                            || localized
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
                        if display_labels {
                            labels.insert(key.strip_prefix("name_").unwrap_or(""), name);
                        }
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
                ensure!(
                    !address_layer || (number_seen && class_seen && id.is_some()),
                    "incomplete house number"
                );
                if layer.name == "roads" && !pack.manifest.stats.road_levels.is_empty() {
                    let level = structure.draw_level();
                    ensure!(
                        pack.manifest.stats.road_levels.contains(&level),
                        "undeclared draw level"
                    );
                    *observed.entry(level).or_default() += 1;
                    bridges += usize::from(structure.bridge == Some(true));
                    tunnels += usize::from(structure.tunnel == Some(true));
                }
                if display_labels && !labels.is_empty() {
                    let min_zoom = match layer.name.as_str() {
                        "places" if settlement => 8,
                        "places" => 10,
                        "roads" => 12,
                        "overture_places" => 15,
                        _ => u8::MAX,
                    };
                    if coord.z() >= min_zoom {
                        for (lang, cps) in &mut display {
                            let fallback = if lang == "en" { "ar" } else { "en" };
                            if let Some(label) = labels
                                .get(lang.as_str())
                                .or_else(|| labels.get(""))
                                .or_else(|| labels.get(fallback))
                            {
                                cps.extend(label.chars().map(u32::from));
                            }
                        }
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
    let mut out = json!({"archive_sha256":pack.sha256,"tiles":output_tiles,"tiles_by_zoom":counts,"layer_feature_instances":layer_counts,
        "distinct_source_ids_at_max_zoom":unique.into_iter().map(|(k,v)|(k,v.len())).collect::<BTreeMap<_,_>>(),
        "name_tag_instances":languages,"height_feature_instances":height_count,"label_codepoints":codepoints,
        "raw_tile_bytes":raw_bytes,"gzip_tile_bytes":gzip_bytes,"max_raw_tile_bytes":max_raw,
        "gzip_tile_p95_bytes":size_samples.get(p95),"local_read_decompress_p95_ms":latency.get(p95),"encoded_features":total_features});
    if display_labels {
        out["display_label_codepoints"] = json!(display);
    }
    if !observed.is_empty() {
        out["road_structure"] = json!({"draw_level_instances":observed,"bridge_instances":bridges,"tunnel_instances":tunnels});
    }
    Ok(out)
}
