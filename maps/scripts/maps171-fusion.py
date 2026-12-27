#!/usr/bin/env python3
"""Reproducible fusion publisher for local, previously imported maps. No remote deployment."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
HISTORIC = ("sa-riyadh-ruh", "2026-12-24-map01")
HISTORIC_SHA = "cdce9cb7752efeb97373d8479c70d1dcafdf1b0c4d22fd896d8ce73ed543c07d"


def sha(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def require(valid, reason):
    if not valid:
        raise ValueError(reason)


def build(destination, legacy):
    toolchain = subprocess.check_output(["rustc", "-V"], cwd=ROOT, text=True).strip()
    require(toolchain.startswith("rustc 1.100.1 "), "use the approved Rust 1.100.1 toolchain")
    cmd = ["cargo", "build", "--locked", "--release", "-p", "spector-map-data",
           "--bin", "spector-map-data", "--message-format=json-render-diagnostics"]
    if not legacy:
        cmd += ["--features", "serde_json/float_roundtrip"]
    profile = {"CARGO_PROFILE_RELEASE_LTO": "off", "CARGO_PROFILE_RELEASE_OPT_LEVEL": "2",
               "CARGO_PROFILE_RELEASE_CODEGEN_UNITS": "16"}
    process = subprocess.run(cmd, cwd=ROOT, env={**os.environ, **profile},
                             stdout=subprocess.PIPE, check=True)
    features, binaries = [], []
    for line in process.stdout.splitlines():
        entry = json.loads(line)
        if entry["reason"] != "compiler-artifact":
            continue
        name = entry["target"]["name"]
        if name == "serde_json" and "lib" in entry["target"]["kind"]:
            features.append(sorted(entry["features"]))
        if name == "spector-map-data" and entry.get("executable"):
            binaries.append(Path(entry["executable"]))
    require(features and all(("float_roundtrip" in f) != legacy for f in features),
            "unexpected serde_json feature configuration")
    require(len(binaries) == 1, "missing or ambiguous importer")
    # Pin a private executable before releasing any data. Concurrent compilation
    # against the same Cargo target directory is unsupported during publication.
    shutil.copy2(binaries[0], destination)
    return {"recipe": "riyadh-replay-v1" if legacy else "region-policy-v1",
            "command": cmd, "rustc": toolchain, "profile": profile,
            "cargo_lock_sha256": sha(ROOT / "Cargo.lock"),
            "serde_json_features": features, "importer_sha256": sha(destination)}


def publish(args):
    output = args.output.absolute()
    require(not output.exists() and not output.is_symlink(), "destination already exists")
    require(args.catalog.is_dir(), "catalog not found")
    if args.legacy_riyadh:
        require((args.region, args.release) == HISTORIC, "legacy recipe only for the frozen release")
    output.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=output.parent) as tmp:
        scratch = Path(tmp)
        staged = scratch / "payload"
        staged.mkdir()
        executable = scratch / "importer"
        provenance = build(executable, args.legacy_riyadh)
        cmd = [executable, "--root", args.catalog, "fuse", args.region, "--release", args.release]
        if args.policy:
            policy = scratch / "policy.json"
            with args.policy.open("rb") as stream:
                raw = stream.read(2 * 1024 * 1024 + 1)
            require(len(raw) <= 2 * 1024 * 1024, "policy too large")
            policy.write_bytes(raw)
            provenance["policy_sha256"] = sha(policy)
            cmd += ["--region-policy", policy]
        artifact = staged / "fusion.json"
        receipt = staged / "receipt.json"
        for path in (artifact, scratch / "repeat.json"):
            raw = subprocess.check_output([*cmd, "--output", path])
            data = json.loads(raw)
            require(data["artifact_sha256"] == sha(path), "invalid artifact digest")
            if path == artifact:
                receipt.write_bytes(raw)
            else:
                require(sha(artifact) == sha(path) and data == json.loads(receipt.read_bytes()),
                        "non-repeatable fusion build")
        if args.legacy_riyadh:
            require(sha(artifact) == HISTORIC_SHA, "Saudi replay differs from frozen release")
        else:
            require("fusion_policy_sha256" in data["report"], "missing regional binding")
        subprocess.run([sys.executable, HERE / "maps-fusion-verify.py", artifact, receipt],
                       check=True, stdout=subprocess.DEVNULL)
        provenance.update(region=args.region, release=args.release,
                          fusion_sha256=sha(artifact), receipt_sha256=sha(receipt))
        (staged / "build.json").write_text(json.dumps(provenance, indent=2) + "\n")
        require(not output.exists() and not output.is_symlink(), "destination changed")
        staged.rename(output)
        print(json.dumps(provenance, indent=2))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--catalog", required=True, type=Path)
    parser.add_argument("--region", required=True)
    parser.add_argument("--release", required=True)
    parser.add_argument("--output", required=True, type=Path)
    choice = parser.add_mutually_exclusive_group(required=True)
    choice.add_argument("--policy", type=Path)
    choice.add_argument("--legacy-riyadh", action="store_true")
    publish(parser.parse_args())
