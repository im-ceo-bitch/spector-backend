#!/usr/bin/env python3
"""Prepare the two MAPS-18 matching fixtures on a fresh GitHub-hosted Linux runner."""
import json
import os
from pathlib import Path
import subprocess
import sys

import maps18_city as city

HERE = Path(__file__).resolve().parent
RELEASE = "2026-12-27-m18r1"


def main(dest, bins):
    # Read only the regional build tools from the checkout. All inputs and
    # generated catalog files are disposable, outside the working tree.
    work = dest.parent
    subprocess.run([
        "docker", "run", "--rm", "--mount", f"type=bind,src={HERE},dst=/scripts,readonly",
        "--mount", f"type=bind,src={work},dst=/work", "debian:trixie-slim",
        "sh", "-ec", """
            apt-get -qq update
            apt-get -qq install -y --no-install-recommends ca-certificates python3 osmium-tool=1.18.0-1
            for region in uz-tashkent sa-riyadh-ruh; do
                python3 /scripts/maps18_osm.py --region "$region" --output-dir /work/osm
            done
            chown -R "$1:$2" /work/osm
        """, "sh", str(os.getuid()), str(os.getgid()),
    ], check=True)
    subprocess.run([sys.executable, "-m", "venv", work / "venv"], check=True)
    python = work / "venv/bin/python"
    subprocess.run([python, "-m", "pip", "install", "--only-binary=:all:", "pyarrow==25.0.1"], check=True)
    subprocess.run([python, HERE / "maps18_overture.py", "--places-only",
                    "--output-dir", work / "places"], check=True)
    for region in city.CITIES:
        folder = dest / region
        inputs = folder / "inputs"
        manifest = city.prepare(region, work / "osm", work / "places", RELEASE, inputs)
        catalog = work / "catalog"
        subprocess.run([bins / "spector-map-data", "--root", catalog,
                        "sync", inputs / "manifest.json"], check=True)
        graph = folder / "objects/graph.zst"
        graph.parent.mkdir()
        result = subprocess.check_output([
            bins / "spector-road-graph", "build", "--map-root", catalog, "--region", region,
            "--release", RELEASE, "--dataset", manifest["inputs"][0]["dataset"],
            "--region-policy", inputs / "policy.json", "--output", graph,
        ])
        # The test independently checks the canonical graph digest against
        # the reference release, including the embedded source manifest.
        (folder / "city.json").write_text(json.dumps({"pin": {"graph_sha256": json.loads(result)["sha256"]}}))


if __name__ == "__main__":
    main(Path(sys.argv[1]), Path(sys.argv[2]))
