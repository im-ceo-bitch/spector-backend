"""Run the Maps consumer against this workspace's locked Rust libraries.

Compile the acceptance program in a temporary directory. The two public
libraries remain independent, and Cargo.toml and Cargo.lock stay unchanged.
No network services, environment credentials or database are used for replay.
"""
import json
from pathlib import Path
import subprocess
import tempfile

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
MODULES = {
    "anyhow", "serde_json", "uuid", "spector_core", "spector_geocoding",
    "spector_eta", "spector_map_data", "spector_road_graph", "spector_telemetry",
    "spector_traffic",
}


def build(output):
    # Follow Cargo's reported artifacts, never stale files found by globbing.
    result = subprocess.run(
        ["cargo", "build", "--locked", "--lib", "-p", "spector-eta",
         "-p", "spector-geocoding", "--message-format=json-render-diagnostics"],
        cwd=ROOT, check=True, text=True, stdout=subprocess.PIPE)
    modules = {}
    paths = set()
    for line in result.stdout.splitlines():
        event = json.loads(line)
        if event["reason"] == "build-script-executed":
            paths.update(event["linked_paths"])
        if event["reason"] != "compiler-artifact":
            continue
        name = event["target"]["name"]
        for filename in event["filenames"]:
            path = Path(filename)
            if path.suffix in (".rlib", ".so", ".dylib", ".dll"):
                paths.add("dependency=" + str(path.parent))
            if path.suffix == ".rlib" and name in MODULES:
                if modules.setdefault(name, filename) != filename:
                    raise RuntimeError("ambiguous dependency " + name)
    if MODULES != set(modules):
        raise RuntimeError("missing artifacts " + str(MODULES - set(modules)))
    args = ["rustc", "--edition=2021", "-Dwarnings", "-Funsafe_code",
            str(HERE / "replay.rs"), "-o", str(output)]
    for directory in sorted(paths):
        args.extend(["-L", directory])
    for name, filename in sorted(modules.items()):
        args.extend(["--extern", name + "=" + filename])
    subprocess.run(args, cwd=ROOT, check=True)


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="spector-replay-") as temp:
        binary = Path(temp) / "maps-replay"
        build(binary)
        subprocess.run([str(binary), temp], cwd=ROOT, check=True)
