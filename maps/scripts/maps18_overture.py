#!/usr/bin/env python3
"""MAPS-18 build tool. Requires Python 3.11+ and pyarrow (tested with 25.0.1).

python3 maps/scripts/maps18_overture.py --output-dir /data/overture-2026-12-16

Pass this output directory to maps18_city.py. Each <region>/spec.json is also
compatible with maps-region.py prepare --overture-spec.
Only CDLA-only places are inputs to fusion. Building and address bounding-box
overlaps are measured separately, without asserting address or POI completeness.
No credentials, global download, database migration, or automatic activation.
"""
from __future__ import annotations

import argparse
import collections
import hashlib
import io
import json
import math
from pathlib import Path
import re
import struct
import tempfile
import time
import urllib.error
import urllib.request

import pyarrow as pa
import pyarrow.compute as pc
import pyarrow.parquet as pq

RELEASE = "2026-12-16.0"
INDEX = f"https://stac.overturemaps.org/{RELEASE}/collections.parquet"
INDEX_SHA256 = "bc581bf6ecbc330119682503409fbb8fa4b80430a3e2e0acc180dc20e0025644"
BASE = f"https://overturemapswestus2.blob.core.windows.net/release/{RELEASE}/"
CDLA = "CDLA-Permissive-2.0"
REGIONS = {
    "uz-tashkent": [69.05, 41.16, 69.47, 41.44],
    "sa-riyadh-ruh": [46.45, 24.45, 47.05, 25.05],
}
BBOX = ("xmin", "ymin", "xmax", "ymax")
MIB = 1024**2


def require(ok, message):
    if not ok:
        raise ValueError(message)


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def save(path, value):
    path.write_text(json.dumps(value, ensure_ascii=False, indent=2, sort_keys=True) + "\n",
                    encoding="utf-8")


def hits(extent, box):
    x, y, xx, yy = (extent[key] for key in BBOX)
    require(all(math.isfinite(v) for v in (x, y, xx, yy)) and x <= xx and y <= yy,
            "invalid partition bounds")
    w, s, e, n = box
    return x <= e and xx >= w and y <= n and yy >= s


def clipped(table, box):
    bounds = table["bbox"].combine_chunks()
    w, s, e, n = box
    keep = pc.and_(pc.and_(pc.less_equal(bounds.field("xmin"), e),
                           pc.greater_equal(bounds.field("xmax"), w)),
                   pc.and_(pc.less_equal(bounds.field("ymin"), n),
                           pc.greater_equal(bounds.field("ymax"), s)))
    require(not keep.null_count, "missing feature bounding box")
    return table.filter(keep)


def in_box(wkb, box):
    require(isinstance(wkb, bytes) and len(wkb) == 21 and wkb[0] in (0, 1),
            "expected WKB Point")
    kind, x, y = struct.unpack(("<" if wkb[0] else ">") + "Idd", wkb[1:])
    require(kind == 1 and -180 <= x <= 180 and -90 <= y <= 90, "invalid WKB Point")
    w, s, e, n = box
    return w <= x <= e and s <= y <= n


def eligible(sources):
    return bool(sources) and all(
        src and src.get("license") == CDLA and (src.get("dataset") or "").strip()
        for src in sources)


def select_places(table, box):
    rows = clipped(table, box)
    pairs = zip(rows["geometry"].to_pylist(), rows["sources"].to_pylist(), strict=True)
    mask = [in_box(point, box) and eligible(sources) for point, sources in pairs]
    return rows.filter(pa.array(mask, type=pa.bool_()))


def write_places(folder, region, tables, partitions):
    box = REGIONS[region]
    require(tables, f"no approved places for {region}")
    joined = pa.concat_tables(tables).combine_chunks()
    count = joined.num_rows
    require(0 < count <= 250_000 and pc.count_distinct(joined["id"]).as_py() == count,
            "empty, oversized, or duplicate place selection")
    joined = joined.sort_by([("id", "ascending")])
    for key, value in (("theme", "places"), ("type", "place")):
        if key in joined.column_names:
            require(all(item == value for item in joined[key].to_pylist()), "theme/type mismatch")
        else:
            joined = joined.append_column(key, pa.repeat(value, count))
    geo = json.loads(joined.schema.metadata[b"geo"])
    column = geo["columns"]["geometry"]
    require(geo["version"].startswith("1.") and geo["primary_column"] == "geometry"
            and column["encoding"] == "WKB" and "crs" not in column,
            "unsupported GeoParquet geometry")
    bounds = joined["bbox"].combine_chunks()
    column["bbox"] = [(pc.min if key.endswith("min") else pc.max)(bounds.field(key)).as_py()
                      for key in BBOX]
    metadata = {**joined.schema.metadata, b"geo": json.dumps(geo, sort_keys=True).encode()}
    data = folder / "places-cdla.parquet"
    pq.write_table(joined.replace_schema_metadata(metadata), data, compression="zstd",
                   row_group_size=8192, version="2.6", write_page_checksum=True)
    stored = pq.read_table(data, columns=["id", "sources", "geometry", "theme", "type"],
                           page_checksum_verification=True)
    require(stored.num_rows == count and stored["id"].equals(joined["id"])
            and all(in_box(v, box) for v in stored["geometry"].to_pylist())
            and all(eligible(v) for v in stored["sources"].to_pylist()),
            "failed GeoParquet round-trip")
    providers = collections.Counter(
        src["dataset"] for group in stored["sources"].to_pylist() for src in group)
    spec = {
        "dataset": "overture-places-cdla", "theme": "places", "upstream_release": RELEASE,
        "license": CDLA, "file": data.name, "bytes": data.stat().st_size, "sha256": digest(data),
        "attribution": "Overture Maps Foundation; CDLA-Permissive-2.0; " + ", ".join(sorted(providers)),
        "source_url": BASE + "theme=places/type=place/",
        "extraction": {
            "profile_region": region, "bbox": box, "records": count,
            "source_mentions": dict(providers), "pyarrow": pa.__version__,
            "license_policy": "Every source explicitly CDLA-Permissive-2.0 with dataset",
            "stac": INDEX, "stac_sha256": INDEX_SHA256, "partitions": partitions,
        },
    }
    save(folder / "spec.json", [spec])
    return spec


def column_bounds(group):
    extent = {}
    begin, end = 2**64, 0
    for i in range(group.num_columns):
        col = group.column(i)
        if col.path_in_schema.startswith("bbox."):
            name = col.path_in_schema.split(".")[1]
            stats = col.statistics
            require(stats and stats.has_min_max and stats.null_count == 0,
                    "incomplete row group bounds")
            extent[name] = stats.min if name.endswith("min") else stats.max
        offset = col.dictionary_page_offset if col.has_dictionary_page else col.data_page_offset
        begin = min(begin, offset)
        end = max(end, offset + col.total_compressed_size)
    require(set(extent) == set(BBOX), "unknown bbox schema")
    return extent, begin, end


def subgroups(pf, box):
    for number in range(pf.num_row_groups):
        extent, start, end = column_bounds(pf.metadata.row_group(number))
        if hits(extent, box):
            yield number, start, end


def check_catalog(raw):
    require(hashlib.sha256(raw).hexdigest() == INDEX_SHA256, "STAC index changed")
    rows = pq.read_table(pa.BufferReader(raw), use_threads=False).to_pylist()
    for kind, count in (("place", 16), ("building", 512), ("address", 64)):
        files = [r for r in rows if r["collection"] == kind]
        require(len(files) == count and len({r["id"] for r in files}) == count,
                "unexpected partition inventory")
    return rows


def partitions(rows, kind, box):
    for r in rows:
        if r["collection"] != kind or not hits(r["bbox"], box):
            continue
        source = r["assets"]["azure"]
        theme = {"place": "places", "building": "buildings", "address": "addresses"}[kind]
        prefix = BASE + f"theme={theme}/type={kind}/"
        require(source["href"].startswith(prefix)
                and re.fullmatch(r"part-[a-z0-9.-]+\.parquet", source["href"][len(prefix):])
                and 4 * MIB < source["file:size"] <= 2 * 1024 * MIB,
                "unexpected Overture asset or size")
        yield r


class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        raise ValueError("unexpected redirect from pinned source")


def fetch(url, section=None):
    headers = {"Accept-Encoding": "identity", "User-Agent": "SpectorMaps/18 region preparation"}
    if section:
        begin, end, length = section
        headers["Range"] = f"bytes={begin}-{end-1}"
    request = urllib.request.Request(url, headers=headers)
    for attempt in range(3):
        try:
            with urllib.request.build_opener(NoRedirect).open(request, timeout=60) as response:
                if section:
                    require(response.status == 206 and response.headers.get("Content-Range")
                            == f"bytes {begin}-{end-1}/{length}", "unverified HTTP range")
                    data = response.read(end - begin + 1)
                    require(len(data) == end - begin, "short or oversized range")
                    return data, response.headers.get("ETag")
                require(response.status == 200, "invalid STAC response")
                return response.read(8 * MIB + 1), None
        except (TimeoutError, urllib.error.URLError):
            if attempt == 2:
                raise
            time.sleep(1 << attempt)


def stage_partition(r, path, box):
    """Use a sparse scratch file, retaining the GeoParquet metadata and selected groups."""
    src = r["assets"]["azure"]
    length = src["file:size"]
    url = src["href"]
    footer, tag = fetch(url, (length - 4 * MIB, length, length))
    require(tag and footer[-4:] == b"PAR1" and 0 < int.from_bytes(footer[-8:-4], "little")
            <= len(footer) - 8, "unverifiable or large footer")
    with path.open("xb") as f:
        f.write(b"PAR1")
        f.seek(length - len(footer))
        f.write(footer)
    with pq.ParquetFile(path) as pf:
        require(pf.metadata.num_rows == r["num_rows"] and pf.num_row_groups == r["num_row_groups"],
                "partition metadata does not match catalog")
        chunks = []
        for _, start, end in subgroups(pf, box):
            require(4 <= start < end <= length and end - start <= 32 * MIB, "invalid range")
            if chunks and 0 <= start - chunks[-1][1] < 20000 and end - chunks[-1][0] <= 24 * MIB:
                chunks[-1][1] = end
            else:
                chunks.append([start, end])
    with path.open("r+b") as f:
        for begin, end in chunks:
            data, current = fetch(url, (begin, end, length))
            require(current == tag, "asset changed during extraction")
            f.seek(begin)
            f.write(data)


def groups(rows, kind, box, stage=stage_partition):
    for r in partitions(rows, kind, box):
        with tempfile.TemporaryDirectory(prefix="maps18-") as folder:
            path = Path(folder) / "input.parquet"
            stage(r, path, box)
            with pq.ParquetFile(path, page_checksum_verification=True) as pf, path.open("rb") as raw:
                record = {"url": r["assets"]["azure"]["href"], "groups": []}
                # Preserve the metadata-only check even when all row groups were pruned.
                yield record, None
                for number, start, end in subgroups(pf, box):
                    raw.seek(start)
                    checksum = hashlib.sha256(raw.read(end-start)).hexdigest()
                    record["groups"].append({"group": number, "sha256": checksum})
                    yield record, pf.read_row_group(number, use_threads=False)


def inspect_buildings(folder, region, rows, stage=stage_partition):
    data = folder / "buildings-odbl.parquet"
    box = REGIONS[region]
    stats = collections.Counter()
    providers = collections.Counter()
    sources = []
    writer = None
    try:
        for record, part in groups(rows, "building", box, stage):
            if part is None:
                sources.append(record)
                continue
            part = clipped(part, box)
            if not part.num_rows:
                continue
            geo = json.loads(part.schema.metadata[b"geo"])
            column = geo["columns"]["geometry"]
            require(column["encoding"] == "WKB" and "crs" not in column
                    and geo["primary_column"] == "geometry" and geo["version"].startswith("1."),
                    "unsupported building geometry")
            # Source partition extent would be inaccurate after clipping.
            column.pop("bbox", None)
            part = part.replace_schema_metadata({b"geo": json.dumps(geo, sort_keys=True).encode()})
            part = part.append_column("theme", pa.repeat("buildings", part.num_rows))
            part = part.append_column("type", pa.repeat("building", part.num_rows))
            require(not part["id"].null_count and not part["geometry"].null_count,
                    "missing building ID or WKB")
            src = pc.list_flatten(part["sources"])
            for item in pc.value_counts(pc.struct_field(src, "dataset")).to_pylist():
                providers[item["values"] or "unknown"] += item["counts"]
            stats["rows"] += part.num_rows
            for key in ("height", "num_floors"):
                stats[key + "_positive"] += pc.sum(pc.greater(part[key], 0)).as_py() or 0
            stats["primary_name"] += pc.count(pc.struct_field(part["names"], "primary")).as_py()
            if writer is None:
                writer = pq.ParquetWriter(data, part.schema, compression="zstd",
                                          write_page_checksum=True)
            writer.write_table(part, row_group_size=8192)
    finally:
        if writer is not None:
            writer.close()
    require(stats["rows"] > 0, f"no buildings in {region}")
    with pq.ParquetFile(data, page_checksum_verification=True) as pf:
        require(sum(b.num_rows for b in pf.iter_batches(batch_size=8192, use_threads=False))
                == stats["rows"], "failed building round-trip")
    require(set(providers) == {"Microsoft ML Buildings", "OpenStreetMap"},
            "building providers changed, review attribution before use")
    spec = {
        "dataset": "overture-buildings", "theme": "buildings", "upstream_release": RELEASE,
        "license": "ODbL-1.0", "file": data.name, "bytes": data.stat().st_size, "sha256": digest(data),
        "attribution": "Overture Maps Foundation; © OpenStreetMap contributors; "
                       "Microsoft Global ML Building Footprints; ODbL 1.0; "
                       "https://docs.overturemaps.org/attribution/",
        "source_url": BASE + "theme=buildings/type=building/",
        "extraction": {
            "profile_region": region, "bbox": box, "counts": dict(stats),
            "selection": "Source bbox overlaps urban bbox, no merging or clipping of polygons",
            "source_mentions": dict(providers), "pyarrow": pa.__version__,
            "stac": INDEX, "stac_sha256": INDEX_SHA256, "partitions": sources,
        },
    }
    save(folder / "buildings-spec.json", [spec])
    return spec


def place_stats(path):
    # A nonempty freeform POI field is not evidence of an authoritative address point.
    table = pq.read_table(path, columns=["addresses", "phones", "websites"],
                          page_checksum_verification=True, use_threads=False)
    addresses = pc.list_flatten(table["addresses"])
    text = pc.struct_field(addresses, "freeform")
    present = pc.greater(pc.utf8_length(pc.utf8_trim_whitespace(text)), 0)
    ids = pc.filter(pc.list_parent_indices(table["addresses"]), present)
    counters = {"places": table.num_rows, "freeform_address": pc.count_distinct(ids).as_py()}
    for key in ("phones", "websites"):
        counters[key + "_nonempty_list"] = pc.sum(pc.greater(
            pc.list_value_length(table[key]), 0)).as_py() or 0
    return counters


def inventory(folder, region, rows, stage=stage_partition):
    box = REGIONS[region]
    addresses = 0
    sources = []
    for record, part in groups(rows, "address", box, stage):
        if part is None:
            sources.append(record)
            continue
        addresses += sum(in_box(point, box) for point in clipped(part, box)["geometry"].to_pylist())
    buildings = inspect_buildings(folder, region, rows, stage)
    result = {
        "region": region, "release": RELEASE, "bbox": box,
        "stac_sha256": INDEX_SHA256, "stac": INDEX,
        "places_raw_attribute_counts": place_stats(folder / "places-cdla.parquet"),
        "building_bbox_overlaps": buildings["extraction"]["counts"],
        "building_sha256": buildings["sha256"],
        "addresses": {"status": "scan_complete", "points": addresses,
                      "partitions": sources, "included_in_spec": False},
        "scope": "Overture theme counts only. No completeness estimate or OSM deduplication.",
    }
    save(folder / "coverage.json", result)
    return result


def prepare(folder, region, rows, places_only=False, stage=stage_partition):
    box = REGIONS[region]
    folder.mkdir()
    tables, sources = [], []
    for record, part in groups(rows, "place", box, stage):
        if part is None:
            sources.append(record)
            continue
        selected = select_places(part, box)
        if selected.num_rows:
            tables.append(selected)
    spec = write_places(folder, region, tables, sources)
    del tables
    if not places_only:
        inventory(folder, region, rows, stage)
    return {"region": region, "places": spec["extraction"]["records"], "sha256": spec["sha256"]}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--region", choices=sorted(REGIONS), help="Default: both regions")
    parser.add_argument("--output-dir", type=Path, required=True)
    parser.add_argument("--places-only", action="store_true", help="Skip the separate coverage inventory")
    args = parser.parse_args()
    out = args.output_dir.absolute()
    require(not out.exists() and not out.is_symlink(), "use a new output directory")
    out.parent.mkdir(parents=True, exist_ok=True)
    rows = check_catalog(fetch(INDEX)[0])
    with tempfile.TemporaryDirectory(dir=out.parent) as tmp:
        dest = Path(tmp) / "extract"
        dest.mkdir()
        results = [prepare(dest / key, key, rows, args.places_only)
                   for key in ([args.region] if args.region else REGIONS)]
        require(not out.exists() and not out.is_symlink(), "destination appeared")
        dest.rename(out)
    print(json.dumps(results))


if __name__ == "__main__":
    main()
