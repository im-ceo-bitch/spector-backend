#!/usr/bin/env python3
"""Regression checks for release operations. Test archive uses fake members, not real binaries."""
import hashlib
import importlib.util
import json
import pathlib
import stat
import subprocess
import sys
import tempfile
import uuid
import zipfile

ROOT = pathlib.Path(__file__).resolve().parent.parent
spec = importlib.util.spec_from_file_location("package_release", ROOT / "scripts/package-native-release.py")
pkg = importlib.util.module_from_spec(spec)
spec.loader.exec_module(pkg)

with tempfile.TemporaryDirectory() as d:
    root = pathlib.Path(d)
    cmd = [sys.executable, str(ROOT / "scripts/operator-credential.py"), "--tenant", str(uuid.uuid4()),
           "--registry", str(root / "keys.json"), "--client-secret", str(root / "token")]
    output = subprocess.check_output(cmd, text=True)
    token = (root / "token").read_text().strip()
    registry = json.loads((root / "keys.json").read_text())
    assert token not in output and token not in (root / "keys.json").read_text()
    assert registry[0]["token_sha256"] == hashlib.sha256(token.encode()).hexdigest()
    for path in (root / "keys.json", root / "token"):
        assert stat.S_IMODE(path.stat().st_mode) == 0o600
    assert subprocess.run(cmd, capture_output=True).returncode != 0
    assert (root / "token").read_text().strip() == token

    # Exercise the package verifier on a small fixture matching the exact
    # allowlist. No test binary enters the final source or release archive.
    members = {"bin/" + name for name in pkg.PACKAGES.values()} | set(pkg.DOCS) | {"Cargo.lock"}
    contents = {name: ("fixture:" + name).encode() for name in members}
    manifest = {"schema_version": 1, "build_profile": "release", "files": {
        name: {"bytes": len(blob), "sha256": hashlib.sha256(blob).hexdigest()} for name, blob in contents.items()
    }}
    for broken in (False, True):
        archive = root / ("tampered.zip" if broken else "fixture.zip")
        with zipfile.ZipFile(archive, "w") as z:
            for name, blob in contents.items():
                z.writestr(name, b"x" + blob[1:] if broken and name == "Cargo.lock" else blob)
            z.writestr("release-manifest.json", json.dumps(manifest))
        try:
            pkg.verify(archive)
        except SystemExit:
            assert broken, "valid fixture rejected"
        else:
            assert not broken, "tampered fixture accepted"
print("Credential generation/overwrite protection and package integrity/tamper fixture: pass")
