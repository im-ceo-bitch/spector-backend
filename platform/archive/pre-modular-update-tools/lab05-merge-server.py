#!/usr/bin/env python3
"""Opt-in, exact-version merge of the sole CORE-05 / MAPS-04 shared file.

Run from the repository root *after* both source overlays. By default only
report state; --apply uses the patch matching the exact input SHA-256, checks
the output before writing, and does not touch newer/custom source.
"""
import argparse,hashlib,subprocess,sys,tempfile
from pathlib import Path
CORE="408d66384cb0a0c1001bddc63d9f96ca8d621b03543f986fdf4413f05c4bcc75"
MAPS="cab58725864a05999d3d4027d9159355492f874e3016139ed4bf1ee6086715c9"
MERGED="63d1766cd30be4ce1e33fb2c7336f2c3e67a006a99f98bcfcb5f0203c951fbab"
REL=Path("crates/spector-server/src/main.rs")
def sha(p):return hashlib.sha256(p.read_bytes()).hexdigest()
def main():
    ap=argparse.ArgumentParser(description=__doc__);ap.add_argument("--apply",action="store_true");a=ap.parse_args()
    root=Path.cwd()
    target=root/REL
    if not target.is_file() or target.is_symlink():raise SystemExit("Run from the repository root with a normal server source file.")
    actual=sha(target)
    if actual==MERGED:
        print("Exact CORE-05 / MAPS-04 server merge already present.");return 0
    side={CORE:"core",MAPS:"maps"}.get(actual)
    if not side:
        print("Unknown or newer server source; no changes made. Resolve the Core/Maps integration manually.",file=sys.stderr);return 2
    patch=root/"docs/mobility-lab/lab-05-integration"/f"server-from-{side}.patch"
    if not patch.is_file():raise SystemExit("Integration patch missing.")
    if not a.apply:
        print(f"Exact {side.upper()} input detected; merge required. Run with --apply after reviewing the patch.");return 2
    # Verify patch output in a new temporary directory before touching source.
    with tempfile.TemporaryDirectory(prefix="spector-lab05-merge-") as tmp:
        scratch=Path(tmp);dst=scratch/REL;dst.parent.mkdir(parents=True);dst.write_bytes(target.read_bytes())
        subprocess.run(["git","apply","--check",str(patch)],cwd=scratch,check=True)
        subprocess.run(["git","apply",str(patch)],cwd=scratch,check=True)
        if sha(dst)!=MERGED:raise SystemExit("Patch result hash differs; no changes made.")
        if sha(target)!=actual:raise SystemExit("Source changed during preflight; no changes made.")
        # Apply via git, retaining file mode and refusing failed context.
        subprocess.run(["git","apply","--check",str(patch)],cwd=root,check=True)
        subprocess.run(["git","apply",str(patch)],cwd=root,check=True)
    if sha(target)!=MERGED:raise SystemExit("Final SHA-256 differs; review the source.")
    print("Merged exactly: map assets + Core mobile batch, recovery and scheduler. No other files changed.")
    return 0
if __name__=="__main__":sys.exit(main())
