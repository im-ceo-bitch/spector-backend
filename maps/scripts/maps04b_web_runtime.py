#!/usr/bin/env python3
"""Bundle the pinned renderer for a single-file map. Downloads are explicit."""
from __future__ import annotations

import argparse
import base64
import hashlib
import io
import json
from pathlib import Path
import tarfile
import urllib.request

WEB = Path(__file__).resolve().parents[1] / "web"
PACKAGES = json.loads((WEB / "runtime.lock.json").read_text(encoding="utf-8"))


def encoded(data: bytes) -> str:
    return base64.b64encode(data).decode("ascii")


def verify(member: dict, data: bytes) -> bytes:
    if hashlib.sha256(data).hexdigest() != member["sha256"]:
        raise ValueError(f"Unexpected contents of {member['filename']}")
    return data


def fetch_dependencies(deps_dir: Path) -> None:
    """Fetch only locked npm tarballs. Never run npm hooks or unpack arbitrary paths."""
    deps_dir.mkdir(parents=True, exist_ok=True)
    for package in PACKAGES:
        with urllib.request.urlopen(package["url"], timeout=90) as response:
            data = response.read(64 * 1024 * 1024)
        if "sha512-" + encoded(hashlib.sha512(data).digest()) != package["integrity"]:
            raise ValueError(f"Archive integrity check failed for {package['name']}")
        with tarfile.open(fileobj=io.BytesIO(data), mode="r:gz") as archive:
            for path, member in package["members"].items():
                item = archive.getmember(path)
                if not item.isfile():
                    raise ValueError(f"Not a regular file: {path}")
                with archive.extractfile(item) as source:
                    body = verify(member, source.read())
                (deps_dir / member["filename"]).write_bytes(body)


def build_runtime(deps_dir: Path) -> str:
    """Return embeddable markup. Await window.maplibreReady before registering protocols."""
    assets = {}
    for package in PACKAGES:
        for member in package["members"].values():
            key = member["filename"]
            assets[key] = verify(member, (deps_dir / key).read_bytes())

    licenses = "\n\n".join(assets[key].decode() for key in assets if ".LICENSE." in key)
    css = assets["maplibre-gl.css"].decode()
    # ICU receives a local Response instead of resolving a relative WASM URL.
    rtl = assets["rtl.js"].decode() + """
const bytes = Uint8Array.from(atob('__WASM__'), ch => ch.charCodeAt(0));
const module = await createRTL(new Response(bytes, {headers:{'Content-Type':'application/wasm'}}));
self.registerRTLTextPlugin(module);
""".replace("__WASM__", encoded(assets["mapbox-gl-rtl-text.wasm"]))
    script = (WEB / "runtime.js").read_text(encoding="utf-8")
    script = script.replace("__MAIN__", encoded(assets["maplibre-gl.mjs"]))
    script = script.replace("__WORKER__", encoded(assets["maplibre-gl-worker.mjs"]))
    script = script.replace("__RTL__", encoded(rtl.encode()))
    if "</script" in (licenses + script).lower() or "</style" in css.lower():
        raise ValueError("Unexpected HTML terminator in renderer")
    return (
        f'<script type="text/plain" id="maplibre-licenses">{licenses}</script>\n'
        f"<style>{css}</style>\n<script>{script}</script>\n"
    )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--fetch", type=Path, required=True, metavar="PATH")
    args = parser.parse_args()
    fetch_dependencies(args.fetch)
    print(f"Verified renderer ({len(build_runtime(args.fetch)):,} embedded characters)")
