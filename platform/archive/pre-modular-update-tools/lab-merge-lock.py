#!/usr/bin/env python3
"""Merge only the Lab package entry into a compatible Maps/Core Cargo.lock.
No registry version resolution; cargo --locked on combined source is required.
"""
from pathlib import Path
import re
import tomllib

path = Path("Cargo.lock")
text = path.read_text()
packages = tomllib.loads(text)["package"]
required = ["anyhow", "axum 0.8.9", "serde", "serde_json", "sha2", "spector-road-graph", "spector-simulation", "sqlx", "subtle", "tokio", "tokio-util", "tower 0.5.3", "tracing", "tracing-subscriber", "uuid"]
for dep in required:
    name, *version = dep.split()
    found = [p for p in packages if p["name"] == name and (not version or p["version"] == version[0])]
    if len(found) != 1:
        raise SystemExit(f"Dependency mismatch: {dep}; regenerate/review Cargo.lock on combined branch.")
existing = [p for p in packages if p["name"] == "spector-lab"]
legacy = [d for d in required if d != "spector-road-graph"]
block = '[[package]]\nname = "spector-lab"\nversion = "0.1.0"\ndependencies = [\n' + ''.join(f' "{d}",\n' for d in required) + ']\n\n'
if existing:
    if len(existing) != 1 or existing[0]["version"] != "0.1.0" or existing[0].get("dependencies") not in (legacy,required):
        raise SystemExit("Existing Lab entry differs, do not overwrite; regenerate/review lock.")
    if existing[0]["dependencies"] == required:
        print("Lab package already present")
        raise SystemExit(0)
    old = re.search(r'^\[\[package\]\]\nname = "spector-lab"\n.*?(?=^\[\[package\]\]|\Z)', text, re.M|re.S)
    if not old: raise SystemExit("Lab entry not found")
    merged = text[:old.start()] + block + text[old.end():]
else:
    marker = re.search(r'^\[\[package\]\]\nname = "spector-map-data"$', text, re.M)
    if not marker: raise SystemExit("Base workspace layout changed; regenerate/review lock.")
    merged = text[:marker.start()] + block + text[marker.start():]
tomllib.loads(merged)
path.write_text(merged)
print("Merged Lab package; validate cargo --locked on combined target.")
