#!/usr/bin/env python3
"""Download the four pinned matching fixtures into a new CITIES directory."""
import argparse
import hashlib
from pathlib import Path
import subprocess
import tempfile

BASE = ("https://github.com/im-ceo-bitch/spector-backend/releases/download/"
        "maps18-matching-2026-12-27-r1")
FILES = [
    ("uz-tashkent", "city.json", 1869,
     "f55fff7d44f6415cc2bb8626460234f39352e8e726614ce8d380920b4830b4d5"),
    ("uz-tashkent", "objects/graph.zst", 14319914,
     "d91930bf1e0262b9b1ccb2939059d1696c53781546e6227e5be049fbd04fb962"),
    ("sa-riyadh-ruh", "city.json", 1870,
     "8c388f7a671b931a879a66736603acf05a028ebf4f74abd8c319ed49978517a0"),
    ("sa-riyadh-ruh", "objects/graph.zst", 22120317,
     "9e7c55676475012071cdd92da392983c876e1e5ed336f8d32106b7e6ce06613b"),
]


def prepare(dest):
    if dest.exists():
        raise SystemExit(f"Choose a new CITIES directory: {dest}")
    with tempfile.TemporaryDirectory(dir=dest.parent) as tmp:
        stage = Path(tmp) / "cities"
        for region, name, size, expected in FILES:
            path = stage / region / name
            path.parent.mkdir(parents=True, exist_ok=True)
            url = f"{BASE}/{region}.{path.name}"
            subprocess.run(["curl", "--fail", "--silent", "--show-error", "--location",
                            "--proto", "=https", "--proto-redir", "=https", "--retry", "3",
                            "--max-time", "120", "--max-filesize", str(size),
                            "--output", path, url], check=True)
            if path.stat().st_size != size or hashlib.sha256(path.read_bytes()).hexdigest() != expected:
                raise SystemExit(f"MAPS-18 fixture mismatch: {region}/{name}")
        stage.rename(dest)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("cities", type=Path)
    prepare(parser.parse_args().cities)
