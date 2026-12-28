#!/usr/bin/env python3
"""Screen Overture ML building candidates against OSM and build a standalone z16 layer.

Offline inputs only. Python 3.12, osmium 4.4.0, shapely 2.2.0, pyarrow 25.0.1,
mapbox-vector-tile 2.3.0 and pmtiles 3.8.2. Explicit footprints, no address claims.
"""

import argparse
import gzip
import json
import re
import tempfile
from collections import Counter, defaultdict
from pathlib import Path

import numpy as np
import osmium
import pyarrow.compute as pc
import pyarrow.parquet as pq
import shapely as g
from mapbox_vector_tile.Mapbox import vector_tile_pb2 as pb
from maps18_city import load, profile, require, sha
from pmtiles.reader import MmapSource, Reader, all_tiles
from pmtiles.tile import Compression, TileType, zxy_to_tileid
from pmtiles.writer import write

DATA = {
    "uz-tashkent": ("c44236c8a444dce3f227313a77ad275133ff2be2523abc64f511b97f7913cae0", 574101),
    "sa-riyadh-ruh": ("594fe5ff4df91541b5f8d5b6843f9e952c761953ead3697f0f1e302491d29d37", 754738),
}
ZOOM, EXTENT, BUFFER, BATCH = 16, 4096, 32, 16384
WORLD = (1 << ZOOM) * EXTENT
LAYER = "supplement"
ML = "Microsoft ML Buildings"
ATTRIBUTION = (
    "Overture Maps Foundation · Microsoft Global ML Building Footprints · "
    "© OpenStreetMap contributors · ODbL 1.0 · https://docs.overturemaps.org/attribution/"
)
UUID = re.compile(r"[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}")


def project(geoms):
    def mercator(x, y):
        return (x + 180) * (WORLD / 360), (1 - np.arcsinh(np.tan(np.deg2rad(y))) / np.pi) * (WORLD / 2)

    return g.transform(geoms, mercator, interleaved=False)


def sources(region, osm, overture, cities):
    cfg = profile(region)
    receipt = load(osm / (region + ".json"))
    folder = overture / region
    (spec,) = load(folder / "buildings-spec.json")
    src = folder / "buildings-odbl.parquet"
    pbf = osm / (region + ".osm.pbf")
    city = load(cities / region / "city.json")
    tile = city["objects"]["tiles"]
    require(
        not src.is_symlink()
        and not pbf.is_symlink()
        and sha(src) == DATA[region][0] == spec["sha256"]
        and sha(pbf) == cfg["osm"]["output_sha256"] == receipt["output_sha256"],
        "unverified geometry inputs",
    )
    require(
        receipt["region"] == spec["extraction"]["profile_region"] == city["pin"]["region_id"] == region
        and receipt["bbox"] == cfg["bounds"] == spec["extraction"]["bbox"] == city["bounds"]
        and receipt["source_sha256"] == cfg["osm"]["source_sha256"]
        and spec["license"] == receipt["license"] == "ODbL-1.0"
        and spec["theme"] == "buildings"
        and spec["upstream_release"] == cfg["overture"]["release"]
        and spec["extraction"]["stac_sha256"] == cfg["overture"]["stac_sha256"]
        and tile["sha256"] == sha(cities / region / "objects/city.pmtiles"),
        "mixed region sources",
    )
    return (
        pbf,
        src,
        {
            "region": region,
            "bounds": cfg["bounds"],
            "city_tiles_sha256": tile["sha256"],
            "osm_pbf_sha256": receipt["output_sha256"],
            "osm_upstream_sha256": cfg["osm"]["source_sha256"],
            "osm_url": cfg["osm"]["source_url"],
            "osm_date": cfg["osm"]["source_date"],
            "overture_release": spec["upstream_release"],
            "overture_sha256": spec["sha256"],
            "overture_url": spec["source_url"],
            "overture_spec_sha256": sha(folder / "buildings-spec.json"),
            "overture_partitions": spec["extraction"]["partitions"],
            "license": "ODbL-1.0",
            "attribution": ATTRIBUTION,
            "dataset": ML,
        },
    )


def osm_tree(pbf, stats):
    processor = (
        osmium.FileProcessor(str(pbf))
        .with_locations("sparse_mem_array")
        .with_areas()
        .with_filter(osmium.filter.EntityFilter(osmium.osm.AREA))
        .with_filter(osmium.filter.KeyFilter("building"))
    )
    wkb = osmium.geom.WKBFactory()
    chunks, records = [], []

    def append():
        polygons = g.from_wkb(records)
        polygons = np.where(g.is_valid(polygons), polygons, g.envelope(polygons))
        chunks.append(project(polygons))
        records.clear()

    for area in processor:
        if area.tags.get("building") == "no":
            continue
        try:
            records.append(bytes.fromhex(wkb.create_multipolygon(area)))
        except RuntimeError as e:
            if "invalid area" not in str(e):
                raise
            # Malformed OSM rings must never be painted as valid footprints.
            points = [(p.lon, p.lat) for ring in area.outer_rings() for p in ring if p.location.valid()]
            if points:
                records.append(g.to_wkb(g.envelope(g.MultiPoint(points))))
                stats["osm_envelope_masks"] += 1
            else:
                stats["osm_no_geometry"] += 1
        if len(records) == BATCH:
            append()
    if records:
        append()
    require(chunks, "no OSM building masks")
    stats["osm_masks"] = sum(map(len, chunks))
    return g.STRtree(np.concatenate(chunks))


def eligible(batch):
    # Only single-source ML records. Reject mixed provenance, unknown licenses
    # and Overture's OSM mirrors, even if the local OSM record has vanished.
    refs = batch.column("sources")
    off = refs.offsets.to_numpy()
    idx = np.flatnonzero(np.diff(off) == 1)
    sources = pc.take(refs.values, off[idx])
    keep = np.ones(len(idx), dtype=bool)
    for name, expected in (("dataset", ML), ("license", "ODbL-1.0"), ("property", "")):
        keep &= pc.fill_null(pc.equal(sources.field(name), expected), False).to_numpy(
            zero_copy_only=False
        )
    return idx[keep]


def screen(geoms, bounds, tree, stats):
    ids = np.arange(len(geoms))

    def keep(mask, reason):
        nonlocal ids, geoms
        stats[reason] += len(geoms) - int(np.count_nonzero(mask))
        ids, geoms = ids[mask], geoms[mask]

    west, south, east, north = bounds
    b = g.bounds(geoms)
    keep(
        (b[:, 0] >= west) & (b[:, 1] >= south) & (b[:, 2] <= east) & (b[:, 3] <= north),
        "outside_or_crossing_boundary",
    )
    # Exclude complex footprints instead of filling courtyards by mistake.
    keep(
        (g.get_type_id(geoms) == 3)
        & (g.get_num_interior_rings(geoms) == 0)
        & (g.get_num_coordinates(geoms) <= 256)
        & g.is_valid(geoms),
        "complex_or_invalid",
    )
    geoms = g.set_precision(project(geoms), 1, mode="pointwise")
    keep(g.is_valid(geoms) & (g.area(geoms) >= 400), "quantized_degenerate")
    geoms = g.remove_repeated_points(geoms)
    b = g.bounds(geoms)
    keep(
        g.is_valid(geoms)
        & (g.area(geoms) >= 400)
        & (np.max(b[:, 2:] - b[:, :2], axis=1) < EXTENT - 2 * BUFFER),
        "degenerate_tiny_or_oversize",
    )
    reject = np.zeros(len(ids), dtype=bool)
    # 12 global MVT units correspond to about 1.34–1.63 ground metres in
    # these pilots. Suppress near-edge conflicts as well as overlaps.
    conflicts = tree.query(geoms, predicate="dwithin", distance=12)[0]
    reject[conflicts] = True
    keep(~reject, "conflict_with_osm")
    return ids, g.orient_polygons(geoms, exterior_cw=False)


def isolation(geoms):
    # Remove both sides of an ambiguous intersection, never choose an
    # arbitrary footprint as truth. Batches share one index across row groups.
    index = g.STRtree(geoms)
    ok = np.ones(len(geoms), dtype=bool)
    for start in range(0, len(geoms), BATCH):
        a, b = index.query(geoms[start : start + BATCH], predicate="intersects")
        ok[start + a[start + a != b]] = False
    return ok


def select(src, tree, bounds, stats, region):
    f = pq.ParquetFile(src)
    require(f.metadata.num_rows == DATA[region][1], "input count mismatch")
    columns = ["id", "geometry", "is_underground", "height"] + [
        "sources.list.element." + key for key in ("dataset", "license", "property")
    ]
    all_ids, shapes, heights = [], [], []
    for batch in f.iter_batches(batch_size=BATCH, columns=columns):
        stats["source_records"] += len(batch)
        indexes = eligible(batch)
        stats["excluded_provenance"] += len(batch) - len(indexes)
        underground = pc.fill_null(batch.column("is_underground"), False).to_numpy(zero_copy_only=False)
        stats["underground"] += int(np.count_nonzero(underground[indexes]))
        indexes = indexes[~underground[indexes]]
        if not len(indexes):
            continue
        geoms = g.from_wkb(pc.take(batch.column("geometry"), indexes).to_numpy(zero_copy_only=False))
        passing, polygons = screen(geoms, bounds, tree, stats)
        ids = indexes[passing]
        if len(ids):
            all_ids.extend(pc.take(batch.column("id"), ids).to_pylist())
            shapes.append(polygons)
            heights.append(pc.take(batch.column("height"), ids).to_numpy(zero_copy_only=False))
    require(
        shapes and all(UUID.fullmatch(s) for s in all_ids) and len(set(all_ids)) == len(all_ids),
        "empty or duplicate IDs",
    )
    footprints = np.concatenate(shapes)
    ok = isolation(footprints)
    stats["ml_conflict"] = len(ok) - int(ok.sum())
    return np.asarray(all_ids, dtype=object)[ok], footprints[ok], np.concatenate(heights)[ok]


def tile_index(polygons):
    tiles = defaultdict(list)
    boxes = g.bounds(polygons)
    boxes[:, :2] -= BUFFER
    boxes[:, 2:] += BUFFER
    for i, (x0, y0, x1, y1) in enumerate((boxes // EXTENT).astype(np.int64).tolist()):
        for x in range(x0, x1 + 1):
            for y in range(y0, y1 + 1):
                tiles[x, y].append(i)
    return tiles


def zz(n):
    return (n << 1) ^ (n >> 31)


def encode(ids, polygons, heights, x, y):
    tile = pb.tile()
    layer = tile.layers.add(name=LAYER, version=2, extent=EXTENT)
    layer.keys.extend(["source_id", "height_m"])
    xy = g.get_coordinates(polygons).astype(np.int64)
    xy -= (x * EXTENT, y * EXTENT)
    require(np.min(xy) >= -EXTENT and np.max(xy) < 2 * EXTENT, "cross-tile ring out of range")
    coords = xy.tolist()
    pos = 0
    for key, size, height in zip(ids, g.get_num_coordinates(polygons).tolist(), heights.tolist()):
        ring = coords[pos : pos + size - 1]
        pos += size
        require(len(ring) >= 3 and ring[0] == coords[pos - 1], "unclosed ring")
        u, v = ring[0]
        cmd = [9, zz(u), zz(v), ((len(ring) - 1) << 3) | 2]
        for a, b in ring[1:]:
            cmd.extend((zz(a - u), zz(b - v)))
            u, v = a, b
        cmd.append(15)
        tags = [0, len(layer.values)]
        layer.values.add(string_value=key)
        if 0 < height <= 1000:
            tags.extend([1, len(layer.values)])
            layer.values.add(double_value=height)
        layer.features.add(type=pb.tile.Polygon, tags=tags, geometry=cmd)
    raw = tile.SerializeToString(deterministic=True)
    require(len(raw) <= 2 * 1024 * 1024, "tile exceeds budget")
    return gzip.compress(raw, compresslevel=4, mtime=0)


def publish(out, source, ids, polygons, heights, stats):
    boxes = ("min_lon_e7", "min_lat_e7", "max_lon_e7", "max_lat_e7")
    header = {k: round(v * 1e7) for k, v in zip(boxes, source["bounds"])}
    header.update(tile_type=TileType.MVT, tile_compression=Compression.GZIP, center_zoom=ZOOM)
    layers = [
        {
            "id": LAYER,
            "minzoom": ZOOM,
            "maxzoom": ZOOM,
            "fields": {"source_id": "String", "height_m": "Number"},
        }
    ]
    metadata = {
        "name": "Spector · additional footprints",
        "format": "pbf",
        "vector_layers": layers,
        "attribution": ATTRIBUTION,
        "source": {k: v for k, v in source.items() if k != "overture_partitions"},
    }
    tiles = tile_index(polygons)
    stats["tile_instances"] = sum(map(len, tiles.values()))
    order = sorted((zxy_to_tileid(ZOOM, x, y), x, y) for x, y in tiles)
    with write(out) as writer:
        for tid, x, y in order:
            mask = tiles[x, y]
            packed = encode(ids[mask], polygons[mask], heights[mask], x, y)
            writer.write_tile(tid, packed)
        writer.finalize(header, metadata)
    return len(tiles)


def verify(path, expected):
    keys = set()
    tiles = 0
    with path.open("rb") as stream:
        src = MmapSource(stream)
        reader = Reader(src)
        h = reader.header()
        require(
            h["min_zoom"] == h["max_zoom"] == ZOOM
            and h["tile_type"] == TileType.MVT
            and h["tile_compression"] == Compression.GZIP,
            "bad supplement header",
        )
        for (z, _, _), packed in all_tiles(src):
            raw = gzip.decompress(packed)
            require(z == ZOOM and len(raw) <= 2 * 1024 * 1024, "wrong tile extent")
            t = pb.tile.FromString(raw)
            (layer,) = t.layers
            require(
                layer.name == LAYER
                and layer.extent == EXTENT
                and list(layer.keys) == ["source_id", "height_m"],
                "wrong layer",
            )
            for feature in layer.features:
                require(
                    feature.type == pb.tile.Polygon
                    and feature.geometry[-1] == 15
                    and feature.tags[0] == 0
                    and len(feature.tags) in {2, 4},
                    "wrong feature",
                )
                keys.add(layer.values[feature.tags[1]].string_value)
            tiles += 1
        require(tiles == h["addressed_tiles_count"] and keys == set(expected), "incomplete archive")
    return tiles


def build(region, osm, overture, cities, dest):
    require(
        not (dest / "buildings.pmtiles").exists() and not (dest / "buildings.json").exists(),
        "refusing to replace existing files",
    )
    pbf, src, source = sources(region, osm, overture, cities)
    stats = Counter()
    print(region, "OSM mask", flush=True)
    tree = osm_tree(pbf, stats)
    print(region, "select", stats, flush=True)
    ids, polygons, heights = select(src, tree, source["bounds"], stats, region)
    del tree
    print(region, "tile", len(ids), stats, flush=True)
    require(
        sum(v for k, v in stats.items() if k != "source_records" and not k.startswith("osm_")) + len(ids)
        == stats["source_records"],
        "selection accounting mismatch",
    )
    dest.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=dest) as tmp:
        archive = Path(tmp) / "buildings.pmtiles"
        tiles = publish(archive, source, ids, polygons, heights, stats)
        require(verify(archive, ids) == tiles, "tile count mismatch")
        report = dict(
            source,
            stats=dict(stats),
            zoom=ZOOM,
            layer=LAYER,
            tiles=tiles,
            footprints=len(ids),
            observed_height=int(((heights > 0) & (heights <= 1000)).sum()),
            sha256=sha(archive),
            bytes=archive.stat().st_size,
            display_only=True,
            address_authority=False,
            method="OSM mask gap >12 z16 grid units, simple polygons, no candidate intersections",
        )
        tmp_report = Path(tmp) / "buildings.json"
        tmp_report.write_text(json.dumps(report, ensure_ascii=False, indent=2, sort_keys=True) + "\n")
        archive.rename(dest / archive.name)
        tmp_report.rename(dest / tmp_report.name)
        print(region, "finished", tiles, report["sha256"], report["bytes"], flush=True)


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--region", choices=DATA, required=True)
    for k in ("osm", "overture", "cities", "output"):
        p.add_argument("--" + k, required=True, type=Path)
    args = p.parse_args()
    build(args.region, args.osm, args.overture, args.cities, args.output)
