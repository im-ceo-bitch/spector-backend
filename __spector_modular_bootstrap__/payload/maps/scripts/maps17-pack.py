#!/usr/bin/env python3
"""Offline signer for MAPS-17. Only signs explicitly selected local files.
Uses OpenSSL 3 Ed25519. Keep the private key off the service host."""
import argparse
import datetime
import hashlib
import json
import os
from pathlib import Path
import subprocess
import tempfile

MAX_BYTES = 128 * 1024

def sha(data):
    return hashlib.sha256(data).hexdigest()

def openssl(*args):
    return subprocess.check_output(["openssl", *map(str, args)])

def public(key):
    der = openssl("pkey", "-in", key, "-pubout", "-outform", "DER")
    if len(der) != 44 or der[:-32].hex() != "302a300506032b6570032100":
        raise ValueError("expected an Ed25519 signing key")
    return der[-32:]

def verify(path, key):
    if path.is_symlink() or not path.is_file() or path.stat().st_size > MAX_BYTES:
        raise ValueError("invalid selection")
    raw = path.read_bytes()
    with tempfile.TemporaryDirectory() as d:
        signature = Path(d) / "sig"
        message = Path(d) / "document"
        signature.write_bytes(raw[:64])
        message.write_bytes(raw[64:])
        openssl("pkeyutl", "-verify", "-rawin", "-inkey", key, "-sigfile", signature, "-in", message)
    return json.loads(raw[64:]), sha(raw[64:])

def sign(document, key):
    body = json.dumps(document, sort_keys=True, separators=(",", ":"), allow_nan=False).encode()
    if len(body) + 64 > MAX_BYTES:
        raise ValueError("manifest exceeds limit")
    with tempfile.TemporaryDirectory() as d:
        message = Path(d) / "document"
        message.write_bytes(body)
        signature = openssl("pkeyutl", "-sign", "-rawin", "-inkey", key, "-in", message)
    if len(signature) != 64:
        raise ValueError("expected an Ed25519 signature")
    return signature + body

def snapshot(root, selection):
    if not selection.get("files") or "graph" not in selection["files"]:
        raise ValueError("graph required")
    files = {}
    for role, name in selection["files"].items():
        path = root / name
        if not path.is_file() or path.resolve() != path or not path.is_relative_to(root):
            raise ValueError("all artifacts must be regular files below the immutable root")
        with path.open("rb") as file:
            h = hashlib.sha256()
            for block in iter(lambda: file.read(1024 * 1024), b""):
                h.update(block)
            files[role] = {"path": str(path.relative_to(root)), "bytes": file.tell(), "sha256": h.hexdigest()}
    return dict(selection, files=files)

def prepare(action, root, state, key, spec=None):
    key = key.resolve(strict=True)
    if key.is_relative_to(root) or key.is_relative_to(state) or key.stat().st_mode & 0o077:
        raise ValueError("use a private signing key outside release and state roots")
    if root.is_relative_to(state) or state.is_relative_to(root):
        raise ValueError("separate root and state directories required")
    public_key = public(key)
    current = state / "active.pack"
    generation, parent = 1, None
    if action == "init":
        if current.exists() or current.is_symlink():
            raise ValueError("already initialized")
    else:
        old, parent = verify(current, key)
        generation = old["generation"] + 1
    if action in ("init", "activate"):
        bundle = snapshot(root, json.loads(spec.read_text(encoding="utf8")))
    elif action == "rollback":
        parent_hash = old["parent_sha256"]
        if not parent_hash or len(parent_hash) != 64 or not all(c in "0123456789abcdef" for c in parent_hash):
            raise ValueError("no rollback parent")
        previous, prev_hash = verify(state / f"history-{parent_hash}.pack", key)
        if old["parent_sha256"] != prev_hash:
            raise ValueError("rollback pointer is not the signed parent")
        bundle = previous["bundle"]
    else:
        bundle = None
    doc = dict(schema_version=2, min_runtime=2, max_runtime=2, generation=generation,
               publisher_key_id=sha(public_key), parent_sha256=parent,
               created_at=datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
               action="activate" if bundle is not None else "retire", bundle=bundle)
    raw = sign(doc, key)
    target = current if action == "init" else state / "next.pack"
    with tempfile.TemporaryDirectory(dir=state) as d:
        temp = Path(d) / "selection"
        with temp.open("xb") as f:
            f.write(raw)
            f.flush()
            os.fsync(f.fileno())
        if action == "init":
            os.link(temp, target)
        else:
            os.replace(temp, target)
        fd = os.open(state, os.O_RDONLY)
        try:
            os.fsync(fd)
        finally:
            os.close(fd)
    return {"public_key_hex": public_key.hex(), "generation": generation,
            "release_sha256": sha(raw[64:]), "selection": target.name}

def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("command", choices=["init", "activate", "retire", "rollback"])
    for name in ["root", "state", "key", "spec"]:
        p.add_argument("--"+name, type=Path, required=name != "spec")
    a = p.parse_args()
    if (a.command in ("init", "activate")) != bool(a.spec):
        p.error("provide --spec only for init or activate")
    print(json.dumps(prepare(a.command, a.root.resolve(strict=True), a.state.resolve(strict=True), a.key, a.spec)))

if __name__ == "__main__":
    main()
