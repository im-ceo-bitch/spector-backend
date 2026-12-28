#!/usr/bin/env python3
"""Optional offline check of the iOS project's Swift AtlasIndex on a host.

Uses the same 256 raw source expectations as maps20_search.py. The index
only accepts text, so structured addresses are explicitly sent as text.
No simulator or device measurements are implied. See maps20_search.md.
"""
import argparse
from hashlib import sha256
import json
import os
from pathlib import Path
import re
import shlex
import sqlite3
import subprocess
import sys
import tempfile

from maps20_search import VERSION, corpus, load, negatives, require, sha, stats, write

# The adapter runs headless against the actual read-only Swift implementation.
# Nothing from the hit cards or the original queries is printed.
DRIVER = r"""
import Foundation

struct Probe: Decodable {
    let query: String
    let expected_id, number: String?
}
struct Row: Encodable {
    let hits: Int
    let rank: Int?
    let wrongNumber: Bool?
    let ms: Double
}
struct Report: Encodable {
    let rows: [Row]
    let rss: Int
}
@main struct Driver {
    static func main() async throws {
        let args = CommandLine.arguments
        let catalog = try AtlasCatalog(root: URL(fileURLWithPath: args[1], isDirectory: true))
        guard let region = catalog.regions.first(where: { $0.id == args[2] }) else {
            throw AtlasFailure.catalog
        }
        let index = try AtlasIndex(catalog: catalog, region: region)
        try await index.validate()
        let data = FileHandle.standardInput.readDataToEndOfFile()
        let probes = try JSONDecoder().decode([Probe].self, from: data)
        var rows = [Row]()
        for probe in probes {
            let t = DispatchTime.now().uptimeNanoseconds
            let hits = try await index.search(probe.query)
            let ms = Double(DispatchTime.now().uptimeNanoseconds - t) / 1_000_000
            guard hits.count <= 12, hits.allSatisfy({ region.contains($0.point) }) else {
                throw AtlasFailure.index
            }
            let rank = hits.prefix(5).firstIndex { $0.id == probe.expected_id }.map { $0 + 1 }
            let wrongNumber = hits.first.flatMap { hit in
                probe.number.map { hit.number?.lowercased() != $0.lowercased() }
            }
            rows.append(Row(hits: hits.count, rank: rank, wrongNumber: wrongNumber, ms: ms))
        }
        var usage = rusage()
        #if os(Linux)
        let code = getrusage(RUSAGE_SELF.rawValue, &usage)
        #else
        let code = getrusage(RUSAGE_SELF, &usage)
        #endif
        guard code == 0 else { throw AtlasFailure.index }
        let report = Report(rows: rows, rss: Int(usage.ru_maxrss))
        FileHandle.standardOutput.write(try JSONEncoder().encode(report))
    }
}
"""


def build(ios, tmp):
    core = ios / "Spector/Core"
    # Use just the bounded coordinate type. The rest of Models.swift pulls in
    # unrelated ride-order and app-session dependencies.
    models = (core / "Models.swift").read_text(encoding="utf-8")
    point = re.search(r"^struct GeoPoint:.*?^\}", models, re.S | re.M)
    require(point is not None, "GeoPoint definition not found")
    source = tmp / "Probe.swift"
    source.write_text(DRIVER + "\n" + point.group() + "\n", encoding="utf-8")
    binary = tmp / "probe"
    flags = shlex.split(os.environ.get("SWIFT_SQLITE_FLAGS", ""))
    if sys.platform.startswith("linux"):
        flags.append("-use-ld=lld")
    app = [core / "AtlasCatalog.swift", core / "AtlasIndex.swift"]
    subprocess.run([os.environ.get("SWIFTC", "swiftc"), "-j", "1", "-O", "-swift-version", "5",
                    "-parse-as-library", "-module-cache-path", tmp / "modules", *flags, *app,
                    source, "-lsqlite3", "-o", binary], check=True)
    return binary, {p.name: sha(p) for p in [*app, source]}


def availability(database, cases):
    """Inspect presence after timing. Never use it to choose or remove probes."""
    from maps19_native_pack_index import normalize as fold
    present = indexed = 0
    db = sqlite3.connect(database.as_uri() + "?mode=ro&immutable=1", uri=True)
    try:
        for case in cases:
            found = db.execute("SELECT rid FROM cards WHERE id=?", (case["expected_id"],)).fetchone()
            if found is None:
                continue
            present += 1
            exists = db.execute("""SELECT 1 FROM terms
                WHERE term >= ?1 AND term < (?1||char(1114111)) AND card = ?2 LIMIT 1""",
                                (fold(case["query"]), found[0])).fetchone()
            indexed += int(exists is not None)
    finally:
        db.close()
    return dict(count=len(cases), card_present=present, card_missing=len(cases)-present,
                present_without_prefix_key=present-indexed, has_prefix_key=indexed)


def measure(folder, ios):
    pin = load(folder / "city.json")["pin"]
    region = pin["region_id"]
    atlas = ios.resolve() / "Spector/Resources/SpectorAtlas"
    entry, = [item for item in load(atlas / "atlas.json")["regions"] if item["id"] == region]
    require(entry["graph_sha256"] == pin["graph_sha256"]
            and entry["mbtiles_sha256"] == sha(atlas / region / "map.mbtiles"), "Atlas scope mismatch")
    with tempfile.TemporaryDirectory() as work:
        binary, sources = build(ios, Path(work))
        # Launch before parsing the PBF. Linux may include a parent's initial
        # resident set in the child's maximum across exec().
        with subprocess.Popen([binary, atlas, region], stdin=subprocess.PIPE, stdout=subprocess.PIPE) as proc:
            cases, labels, digest = corpus(folder)
            cases_hash = sha256(json.dumps(cases, ensure_ascii=False, sort_keys=True).encode()).hexdigest()
            warm = labels[:10]
            controls = [req for req, status in negatives(region) if status == "OK"]
            data = [{key: c.get(key) for key in ("query", "expected_id", "number")}
                    for c in warm + cases + controls]
            output, _ = proc.communicate(input=json.dumps(data).encode())
            require(proc.returncode == 0, "Swift search failed")
            result = json.loads(output)
    require(len(result["rows"]) == len(data), "missing Swift output")
    rows = []
    for i, (case, row) in enumerate(zip(cases, result["rows"][len(warm):])):
        task = case["task"]
        if task == "address_structured":
            task = "structured_as_text"
        rows.append(dict(index=i, task=task, input_locale=case["request"]["language"], status="OK",
                         rank=row.get("rank"), hits=row["hits"], ms=round(row["ms"], 4),
                         different_or_missing_first_number=row.get("wrongNumber")))
    numbers = [r["different_or_missing_first_number"] for r in rows
               if r["different_or_missing_first_number"] is not None]
    summary = stats(rows)
    summary["availability"] = availability(atlas / region / "map.mbtiles", cases)
    summary["by_task"] = {t: stats([r for r in rows if r["task"] == t]) for t in sorted({r["task"] for r in rows})}
    summary["first_house_number_among_nonempty"] = dict(checked=len(numbers), different_or_missing=sum(numbers))
    return dict(schema=1, version=VERSION, pin=pin, runtime="Swift AtlasIndex host", sources=sources,
                mbtiles_sha256=entry["mbtiles_sha256"], source_pbf_sha256=digest, corpus_sha256=cases_hash,
                host_peak_mib=round(result["rss"] / (1048576 if sys.platform == "darwin" else 1024), 2),
                source_identity=summary, field_verified=False, user_queries=0, rows=rows,
                negatives=[dict(passed=r["hits"] == 0) for r in result["rows"][-len(controls):]])


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--city", type=Path, required=True)
    parser.add_argument("--ios", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    require(not args.output.exists() and not args.output.is_symlink(), "choose a new Atlas report")
    report = measure(args.city, args.ios)
    args.output.parent.mkdir(parents=True, exist_ok=True)
    write(args.output, report)
    print(json.dumps({key: value for key, value in report.items() if key != "rows"}, indent=2))
    require(all(c["passed"] for c in report["negatives"]), "negative controls failed")
