#!/usr/bin/env python3
"""Run the existing Rust simulator on exactly one million synthetic requests."""
import argparse
import json
import pathlib
import platform
import resource
import subprocess
import time

ROOT = pathlib.Path(__file__).resolve().parents[2]

def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--binary", type=pathlib.Path, default=ROOT / "target/release/spector-simulation")
    p.add_argument("--timeout", type=int, default=900)
    a = p.parse_args()
    if not 1 <= a.timeout <= 3600:
        p.error("timeout must be 1..3600 seconds")
    start = time.perf_counter()
    result = subprocess.run([str(a.binary.resolve()), "--scenario",
                             str(ROOT / "labs/examples/simulation/million-requests.json")],
                            check=True, capture_output=True, timeout=a.timeout)
    wall = time.perf_counter() - start
    report = json.loads(result.stdout)
    if not (report["synthetic"] and report["runtime_mode"] == "sandbox" and
            report["total_requests"] == 1000000 and
            all(report[policy]["metrics"]["counts"]["requests"] == 1000000
                for policy in ("baseline", "spector"))):
        raise SystemExit("invalid/incomplete million-request simulation")
    rss = resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss
    # macOS uses bytes; Linux uses KiB. Don't claim portable units elsewhere.
    peak = rss / (1024 ** 2) if platform.system() == "Darwin" else (
        rss / 1024 if platform.system() == "Linux" else None)
    print(json.dumps({
        "schema_version": 1, "measurement": "offline_synthetic_simulation",
        "platform": platform.system() + " " + platform.machine(),
        "scenario_sha256": report["scenario_sha256"],
        "workload_sha256": report["workload_sha256"],
        "logical_requests": report["total_requests"],
        "strategies": 2,
        "wall_seconds": round(wall, 6),
        "logical_requests_per_second": round(report["total_requests"] / max(wall, 1e-9), 2),
        "child_peak_rss_mib": round(peak, 2) if peak is not None else None,
        "baseline_counts": report["baseline"]["metrics"]["counts"],
        "spector_counts": report["spector"]["metrics"]["counts"],
        "route_evidence": report["route_evidence"],
    }, indent=2))

if __name__ == "__main__":
    main()
