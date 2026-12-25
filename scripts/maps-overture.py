#!/usr/bin/env python3
"""Operator-side Overture places extractor. DuckDB is a build-time tool only.

Install duckdb==2.0.1 and its signed httpfs/spatial extensions before use.
The output intentionally excludes sources with Apache/CC0/unknown licenses.
No whole-country query, no latest pointers, no credentials in manifests.
"""
from __future__ import annotations
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import sys
import tempfile


def sql_string(value):
    return "'" + str(value).replace("'", "''") + "'"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--profile", type=Path, required=True)
    parser.add_argument("--release", required=True)
    parser.add_argument("--output-dir", type=Path, required=True)
    parser.add_argument("--ca-cert-file", type=Path)
    parser.add_argument("--spatial-extension", type=Path, help="Optional installed signed extension path")
    a = parser.parse_args()
    if not re.fullmatch(r"\d{4}-\d{2}-\d{2}\.\d+", a.release):
        raise ValueError("pin an Overture release YYYY-MM-DD.N")
    if a.profile.stat().st_size > 1024**2:
        raise ValueError("profile too large")
    profile = json.loads(a.profile.read_text())
    from math import isfinite
    w, s, e, n = profile["bbox"]
    if not (all(type(v) in (int, float) and isfinite(v) for v in (w,s,e,n))
            and -180 <= w < e <= 180 and -90 <= s < n <= 90 and e-w <= 3 and n-s <= 3):
        raise ValueError("invalid bounded region")
    out = a.output_dir.resolve()
    out.parent.mkdir(parents=True, exist_ok=True)
    if out.exists():
        raise ValueError("output already exists; preserve the pinned extract")
    import duckdb
    if duckdb.__version__ != "2.0.1":
        raise ValueError("expected tested DuckDB 2.0.1")
    prefix = f"overturemaps-us-west-2/release/{a.release}/theme=places/type=place/"
    with tempfile.TemporaryDirectory(prefix=".overture-", dir=out.parent) as td:
        d = Path(td)
        data = d/"places-cdla.parquet"
        con = duckdb.connect()
        try:
            con.execute("LOAD httpfs")
            con.execute("LOAD "+(sql_string(a.spatial_extension.resolve()) if a.spatial_extension else "spatial"))
            con.execute("SET enable_server_cert_verification=true; SET s3_region='us-west-2'; "
                        "SET threads=2; SET memory_limit='1GB'; SET http_timeout=60; "
                        "SET max_temp_directory_size='2GB'; SET preserve_insertion_order=false")
            ca = a.ca_cert_file or os.environ.get("SSL_CERT_FILE")
            if ca:
                con.execute("SET ca_cert_file="+sql_string(ca))
            con.execute("SET temp_directory="+sql_string(d/"spill"))
            query = f"""
               SELECT *
               FROM read_parquet('s3://{prefix}*.parquet', hive_partitioning=1)
               WHERE bbox.xmin <= {e} AND bbox.xmax >= {w}
                 AND bbox.ymin <= {n} AND bbox.ymax >= {s}
                 AND len(sources) > 0
                 AND len(list_filter(sources, lambda src:
                     src.license IS NULL OR src.license != 'CDLA-Permissive-2.0')) = 0
            """
            con.execute("COPY ("+query+") TO "+sql_string(data)+
                        " (FORMAT PARQUET, COMPRESSION ZSTD, ROW_GROUP_SIZE 8192)")
            count = con.execute("SELECT count(*) FROM read_parquet("+sql_string(data)+")").fetchone()[0]
            if not count:
                raise ValueError("no CDLA-licensed POIs intersect region; do not publish an empty source")
        finally:
            con.close()
        if (d/"spill").exists():
            shutil.rmtree(d/"spill")
        with data.open("rb") as f:
            sha = hashlib.file_digest(f, "sha256").hexdigest()
        spec = [{"dataset": "overture-places-cdla", "theme": "places", "upstream_release": a.release,
                 "license": "CDLA-Permissive-2.0",
                 "attribution": "Overture Maps Foundation; source attribution per feature; CDLA-Permissive-2.0 sources only",
                 "source_url": "https://"+prefix.split("/",1)[0]+".s3.us-west-2.amazonaws.com/"+
                               prefix.split("/",1)[1],
                 "bytes": data.stat().st_size, "sha256": sha, "file": data.name,
                 "extraction": {"profile_region": profile["region"], "bbox": [w,s,e,n],
                                "query": query.strip(), "duckdb": duckdb.__version__,
                                "records": count, "license_policy": "all sources explicitly CDLA-Permissive-2.0"}}]
        (d/"spec.json").write_text(json.dumps(spec, indent=2)+"\n")
        if out.exists():
            raise ValueError("output directory appeared")
        os.rename(d, out)
    print(json.dumps({"status": "prepared", "rows": count, "sha256": sha, "output": str(out)}))


if __name__ == "__main__":
    try:
        main()
    except (ValueError, OSError, KeyError, ImportError) as exc:
        sys.exit(f"MAPS-01 Overture: {exc}")
