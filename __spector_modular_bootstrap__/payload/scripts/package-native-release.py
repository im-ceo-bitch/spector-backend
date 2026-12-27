#!/usr/bin/env python3
"""Build and package a native Spector release with a per-member SHA-256 manifest."""
import argparse
import hashlib
import json
import os
import pathlib
import platform
import subprocess
import tempfile
import zipfile

ROOT = pathlib.Path(__file__).resolve().parent.parent
PACKAGES = {
    "spector-server": "spector-backend",
    "spector-map-data": "spector-map-data",
    "spector-road-graph": "spector-road-graph",
    "spector-routing": "spector-routing",
    "spector-route-matrix": "spector-route-matrix",
    "spector-geocoding": "spector-geocoding",
    "spector-maps-delivery": "spector-maps-delivery",
    "spector-simulation": "spector-simulation",
}
DOCS = [
    "docs/PRODUCTION_RELEASE.md", "docs/PRODUCTION_VALIDATION.md", "docs/RELIABILITY.md", "docs/MOBILE_INTEGRATION.md", "docs/API.md", "core/docs/ENTERPRISE.md",
    "ops/production/runtime-grants.sql", "scripts/operator-credential.py",
    "scripts/database-backup.py", "scripts/reliability-bench.py",
]
def digest(path):
    h = hashlib.sha256()
    with path.open("rb") as f:
        for block in iter(lambda: f.read(1024 * 1024), b""):
            h.update(block)
    return h.hexdigest()


def package(args):
    out = args.output.resolve()
    target = args.target_dir.resolve()
    if out.exists() or not out.parent.is_dir():
        raise SystemExit("choose a new release ZIP in an existing directory")
    if platform.system() not in ("Darwin", "Linux"):
        raise SystemExit("native packaging is supported on Linux and macOS")
    env = os.environ.copy()
    env.setdefault("CARGO_BUILD_JOBS", "2")
    command = ["cargo", "build", "--locked", "--release", "--target-dir", str(target)]
    for name in PACKAGES:
        command += ["-p", name]
    subprocess.run(command, cwd=ROOT, env=env, check=True)
    with tempfile.TemporaryDirectory(dir=out.parent) as work:
        staging = pathlib.Path(work)
        files = {}
        for name in PACKAGES.values():
            files["bin/" + name] = target / "release" / name
        files.update({p: ROOT / p for p in DOCS})
        files["Cargo.lock"] = ROOT / "Cargo.lock"
        manifest = {
            "schema_version": 1, "release": "spector-mobility-block-20",
            "platform": platform.system(), "architecture": platform.machine(),
            "rustc": subprocess.check_output(["rustc", "--version"], text=True).strip(),
            "build_profile": "release",
            "files": {p: {"sha256": digest(f), "bytes": f.stat().st_size} for p, f in sorted(files.items())},
        }
        temp = staging / "release.zip"
        with zipfile.ZipFile(temp, "x", zipfile.ZIP_DEFLATED, compresslevel=6) as z:
            for p, f in sorted(files.items()):
                z.write(f, p)
            z.writestr("release-manifest.json", json.dumps(manifest, indent=2) + "\n")
        verify(temp)
        os.link(temp, out)
    print(json.dumps({"path": str(out), "sha256": digest(out), "bytes": out.stat().st_size}))


def verify(path):
    with zipfile.ZipFile(path) as z:
        names = z.namelist()
        if len(set(names)) != len(names):
            raise SystemExit("duplicate archive paths")
        if z.getinfo("release-manifest.json").file_size > 65536:
            raise SystemExit("manifest exceeds size limit")
        manifest = json.loads(z.read("release-manifest.json"))
        allowed = {"bin/" + b for b in PACKAGES.values()} | set(DOCS) | {"Cargo.lock"}
        if set(manifest["files"]) != allowed or set(names) != allowed | {"release-manifest.json"}:
            raise SystemExit("unexpected or missing package members")
        if manifest["schema_version"] != 1 or manifest["build_profile"] != "release":
            raise SystemExit("unexpected manifest profile")
        for name, meta in manifest["files"].items():
            if z.getinfo(name).file_size != meta["bytes"]:
                raise SystemExit("member size mismatch")
            with z.open(name) as stream:
                h = hashlib.sha256()
                for block in iter(lambda: stream.read(1024 * 1024), b""):
                    h.update(block)
            if h.hexdigest() != meta["sha256"]:
                raise SystemExit("member checksum mismatch")
    return manifest


def main():
    p = argparse.ArgumentParser(description=__doc__)
    actions = p.add_subparsers(dest="action", required=True)
    build = actions.add_parser("build")
    build.add_argument("--target-dir", type=pathlib.Path, default=ROOT / "target")
    build.add_argument("--output", type=pathlib.Path, required=True)
    check = actions.add_parser("verify")
    check.add_argument("file", type=pathlib.Path)
    args = p.parse_args()
    if args.action == "build":
        package(args)
    else:
        verify(args.file)
        print("Release member integrity verified. Verify the archive digest from a trusted channel separately.")

if __name__ == "__main__":
    main()
