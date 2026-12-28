//! Regional, reproducible engineering benchmark. No GPS or field ground truth.
//! cargo run --release --locked -p spector-routing --example road_acceptance -- \
//!     --cities /path/to/cities --out /path/to/fresh/report.json
//! One graph resident at a time. Sampling cannot see routing outcomes.
use anyhow::{ensure, Context, Result};
use clap::Parser;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use spector_road_graph::{
    model::{Coordinate, ForbiddenTurn},
    storage, RoadGraph,
};
use spector_routing::{
    model::{DirectedPoint, JourneyRequest, Route},
    navigation::replay::limits,
    RouteError, Router,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Write,
    path::{Path, PathBuf},
    time::Instant,
};

#[derive(Parser)]
struct Args {
    #[arg(long)]
    cities: PathBuf,
    #[arg(long)]
    out: PathBuf,
    #[arg(long, default_value_t = 62026)]
    seed: u64,
    /// Classify failures in a previous report without modifying its timings.
    #[arg(long)]
    diagnose: Option<PathBuf>,
}
#[derive(Deserialize)]
struct City {
    bounds: [f64; 4],
    pin: Pin,
}
#[derive(Deserialize)]
struct Pin {
    graph_sha256: String,
    region_id: String,
    map_release: String,
    graph_profile: String,
}
#[derive(Clone, Copy)]
struct Pair {
    stratum: &'static str,
    from: DirectedPoint,
    to: DirectedPoint,
    cell: usize,
}
struct Prng(u64);
impl Prng {
    fn choose<'a, T>(&mut self, s: &'a [T]) -> &'a T {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        &s[((self.0 >> 16) % (s.len() as u64)) as usize]
    }
}
fn cell(p: Coordinate, [w, s, e, n]: [f64; 4]) -> Option<usize> {
    if !(w..=e).contains(&p.lon) || !(s..=n).contains(&p.lat) {
        return None;
    }
    let x = (((p.lon - w) * 8. / (e - w)) as usize).min(7);
    let y = (((p.lat - s) * 8. / (n - s)) as usize).min(7);
    Some(8 * y + x)
}
/// A directed midpoint is sampled before any connectivity check. Exclude short
/// edges and shared-node snaps so the requested direction is well defined.
fn corpus(g: &RoadGraph, bounds: [f64; 4], seed: u64) -> Result<Vec<Pair>> {
    let mut rng = Prng(seed);
    let mut buckets = vec![Vec::new(); 64];
    let mut links = Vec::new();
    let mut near_airport = Vec::new();
    let airport = match g.artifact().source.region.as_str() {
        "uz-tashkent" => Coordinate::new(69.2658485, 41.2642196)?,
        "sa-riyadh-ruh" => Coordinate::new(46.7005984, 24.9628409)?,
        _ => anyhow::bail!("unrecognized region"),
    };
    let nodes = &g.artifact().nodes;
    for (i, e) in g.artifact().edges.iter().enumerate() {
        if e.length_m < 10. {
            continue;
        }
        let a = nodes[e.from as usize].coordinate;
        let b = nodes[e.to as usize].coordinate;
        let p = Coordinate::new((a.lon + b.lon) * 0.5, (a.lat + b.lat) * 0.5)?;
        let Some(idx) = cell(p, bounds) else { continue };
        let pin = DirectedPoint {
            edge_id: i as u32,
            coordinate: p,
        };
        buckets[idx].push(pin);
        if e.link
            && !g
                .outgoing(e.to)?
                .any(|(_, b)| b.to == e.from && b.osm_way == e.osm_way && b.segment == e.segment)
        {
            links.push(pin)
        }
        if (p.lon - airport.lon).abs() < 0.03
            && (p.lat - airport.lat).abs() < 0.03
            && p.distance_m(airport) <= 2000.
        {
            near_airport.push(pin)
        }
    }
    let cells: Vec<usize> = (0..64).filter(|&i| !buckets[i].is_empty()).collect();
    ensure!(
        !cells.is_empty() && !links.is_empty() && !near_airport.is_empty(),
        "empty sampling stratum"
    );
    let mut unique = BTreeSet::new();
    let mut pairs = Vec::new();
    for (label, count, low, high) in [
        ("local", 224, 200., 2000.),
        ("medium", 152, 2000., 7000.),
        ("cross", 72, 7000., 16000.),
        ("long", 32, 16000., 90000.),
        ("one_way_link", 32, 600., 12000.),
        ("airport_zone", 32, 1500., 36000.),
    ] {
        for _ in 0..count {
            let mut accepted = None;
            for attempt in 0..16000 {
                let i = cells[(pairs.len() + attempt / 200) % cells.len()];
                let src = match label {
                    "one_way_link" => &links,
                    "airport_zone" => &near_airport,
                    _ => &buckets[i],
                };
                let a = *rng.choose(src);
                let j = if label == "local" && attempt % 2 == 0 {
                    i
                } else {
                    *rng.choose(&cells)
                };
                let b = *rng.choose(&buckets[j]);
                let gap = a.coordinate.distance_m(b.coordinate);
                if !(low..high).contains(&gap) {
                    continue;
                }
                let (from, to) = if label == "airport_zone" && pairs.len() % 2 == 0 {
                    (b, a)
                } else {
                    (a, b)
                };
                if unique.insert((from.edge_id, to.edge_id)) {
                    accepted = Some(Pair {
                        stratum: label,
                        from,
                        to,
                        cell: cell(from.coordinate, bounds).context("outside cell")?,
                    });
                    break;
                }
            }
            pairs.push(accepted.context("exhausted sampling attempts")?)
        }
    }
    Ok(pairs)
}

/// Independent postcondition checker over the raw artifact. No calls to the
/// router restriction automaton, snapper or speed/weight cache. Via-only rules
/// require every next edge while an observed prefix is active.
fn verify(g: &RoadGraph, p: Pair, r: &Route) -> Result<()> {
    let a = g.artifact();
    ensure!(
        r.graph_sha256 == g.fingerprint() && r.source == a.source && r.graph_profile == a.profile,
        "pin"
    );
    ensure!(
        r.requested_origin == p.from.coordinate && r.requested_destination == p.to.coordinate,
        "request"
    );
    let n = r.segments.len();
    ensure!(n > 0 && n + 1 == r.geometry.len(), "cardinality");
    for (q, s, i, j) in [
        (p.from, &r.origin_snap, 0, 0),
        (p.to, &r.destination_snap, n, n - 1),
    ] {
        ensure!(
            q.edge_id == s.edge_id
                && s.edge_id == r.segments[j].edge_id
                && r.geometry[i] == s.coordinate
                && q.coordinate.distance_m(s.coordinate) <= 1.,
            "endpoint"
        );
    }
    let ids: Vec<_> = r.segments.iter().map(|s| s.edge_id).collect();
    for rule in &a.path_restrictions {
        for (i, &id) in ids.iter().enumerate() {
            if id != rule.edges[0] {
                continue;
            }
            let len = (n - i).min(rule.edges.len());
            let equal = ids[i..i + len] == rule.edges[..len];
            ensure!(
                if rule.only {
                    equal
                } else {
                    len < rule.edges.len() || !equal
                },
                "via-way restriction"
            )
        }
    }
    let mut metres = 0.;
    let mut seconds = 0.;
    for (i, s) in r.segments.iter().enumerate() {
        let e = g.edge(s.edge_id).context("unknown edge")?;
        ensure!(
            e.direction == s.direction && e.osm_way == s.osm_way && e.segment == s.osm_segment,
            "edge identity"
        );
        ensure!(
            s.from_fraction >= 0. && s.to_fraction <= 1. && s.from_fraction < s.to_fraction,
            "fraction"
        );
        ensure!(
            s.from == r.geometry[i] && s.to == r.geometry[i + 1],
            "geometry"
        );
        if i > 0 {
            let prior = &a.edges[ids[i - 1] as usize];
            ensure!(
                prior.to == e.from
                    && a.nodes[e.from as usize].coordinate == s.from
                    && s.from_fraction == 0.,
                "discontinuity"
            );
            ensure!(
                a.forbidden_turns
                    .binary_search(&ForbiddenTurn {
                        incoming: ids[i - 1],
                        outgoing: ids[i]
                    })
                    .is_err(),
                "mapped turn"
            );
            ensure!(
                !(prior.osm_way == e.osm_way && prior.segment == e.segment && prior.from == e.to),
                "reversal"
            );
        }
        if i < n - 1 {
            ensure!(
                s.to_fraction == 1. && s.to == a.nodes[e.to as usize].coordinate,
                "partial interior"
            )
        }
        let d = s.from.distance_m(s.to);
        let t = d * 3.6 / e.baseline_speed_kmh;
        ensure!(
            d > 0.
                && (d - s.distance_m).abs() < 0.001
                && (t - s.baseline_duration_s).abs() < 0.001
                && (t - s.estimated_duration_s).abs() < 0.001,
            "static segment"
        );
        metres += d;
        seconds += t;
    }
    ensure!(
        (r.distance_m - metres).abs() < 0.01
            && (r.baseline_duration_s - seconds).abs() < 0.01
            && (r.estimated_duration_s - seconds).abs() < 0.01,
        "totals"
    );
    Ok(())
}

#[derive(Serialize)]
struct Row {
    index: usize,
    group: &'static str,
    origin_cell: usize,
    from: u32,
    to: u32,
    straight_m: u64,
    status: &'static str,
    elapsed_us: u64,
    segments: usize,
    distance_m: Option<f64>,
    static_seconds: Option<f64>,
    reason: Option<String>,
}
fn measure(g: &RoadGraph, r: &Router<'_>, index: usize, p: Pair) -> Row {
    let req = JourneyRequest {
        graph_sha256: g.fingerprint(),
        driver: None,
        pickup: p.from,
        dropoff: p.to,
        preceding_edges: &[],
    };
    let start = Instant::now();
    let res = r.directed_journey(req, Default::default(), limits(), None);
    let elapsed_us = start.elapsed().as_micros() as u64;
    let mut row = Row {
        index,
        group: p.stratum,
        origin_cell: p.cell,
        from: p.from.edge_id,
        to: p.to.edge_id,
        straight_m: p.from.coordinate.distance_m(p.to.coordinate).round() as u64,
        status: "ok",
        elapsed_us,
        segments: 0,
        distance_m: None,
        static_seconds: None,
        reason: None,
    };
    match res {
        Ok(d) => {
            let route = d.trip;
            row.segments = route.segments.len();
            row.distance_m = Some(route.distance_m);
            row.static_seconds = Some(route.baseline_duration_s);
            if let Err(err) = verify(g, p, &route) {
                row.status = "invalid_output";
                row.reason = Some(err.to_string())
            }
        }
        Err(err) => {
            row.status = match err {
                RouteError::NoRoute => "no_route",
                RouteError::NoSnap(_) => "no_snap",
                RouteError::SearchBudget => "search_budget",
                RouteError::OutputBudget => "output_budget",
                _ => "internal_error",
            };
            row.reason = Some(err.to_string())
        }
    }
    row
}
fn latency(mut samples: Vec<u64>) -> Value {
    if samples.is_empty() {
        return Value::Null;
    }
    samples.sort_unstable();
    let q = |p: usize| samples[(p * samples.len()).div_ceil(100) - 1] as f64 / 1000.;
    json!({"p50_ms":q(50),"p95_ms":q(95),"p99_ms":q(99),"max_ms":q(100)})
}
fn summary(rows: &[Row]) -> Value {
    let mut counts = BTreeMap::new();
    for r in rows {
        *counts.entry(r.status).or_insert(0usize) += 1;
    }
    let ok: Vec<_> = rows.iter().filter(|r| r.status == "ok").collect();
    json!({"attempted":rows.len(),"statuses":counts,"verified":ok.len(),"checked_segments":ok.iter().map(|r|r.segments).sum::<usize>(),
   "all":latency(rows.iter().map(|r|r.elapsed_us).collect()),"success":latency(ok.iter().map(|r|r.elapsed_us).collect())})
}
fn kib(field: &str) -> Option<u64> {
    let status = fs::read_to_string("/proc/self/status").ok()?;
    status
        .lines()
        .find_map(|line| line.strip_prefix(field))?
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}
fn run(cities: &Path, id: &str, seed: u64) -> Result<Value> {
    let start = Instant::now();
    let dir = cities.join(id);
    let city: City = serde_json::from_slice(&fs::read(dir.join("city.json"))?)?;
    let graph = storage::load(&dir.join("objects/graph.zst"))?.with_snap_bounds(city.bounds)?;
    let g = &graph;
    ensure!(
        g.fingerprint() == city.pin.graph_sha256
            && city.pin.region_id == id
            && g.artifact().source.region == id
            && g.artifact().source.map_release == city.pin.map_release
            && city.pin.graph_profile == g.artifact().profile,
        "release mismatch"
    );
    let router = Router::new(g)?;
    let r = &router;
    let load_ms = start.elapsed().as_millis() as u64;
    let pairs = corpus(g, city.bounds, seed)?;
    for (i, &p) in pairs.iter().take(8).enumerate() {
        let _ = measure(g, r, i, p);
    }
    let mut rows = vec![];
    eprintln!(
        "{id} starting {} timed pairs, load {load_ms} ms",
        pairs.len()
    );
    for (i, &p) in pairs.iter().enumerate() {
        rows.push(measure(g, r, i, p));
        if rows.len() % 100 == 0 {
            eprintln!(
                "{id} {} measured, {} s elapsed",
                rows.len(),
                start.elapsed().as_secs()
            );
        }
    }
    let sub: Vec<_> = pairs.iter().copied().enumerate().step_by(9).collect();
    let begin = Instant::now();
    let mut load = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..2)
            .map(|worker| {
                let inputs = &sub;
                scope.spawn(move || {
                    inputs
                        .iter()
                        .skip(worker)
                        .step_by(2)
                        .map(|&(i, p)| measure(g, r, i, p))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        let mut values = Vec::new();
        for h in handles {
            values.extend(h.join().expect("load worker failed"))
        }
        values
    });
    let wall = begin.elapsed().as_secs_f64();
    load.sort_by_key(|r| r.index);
    let mismatches = load
        .iter()
        .filter(|r| {
            let a = &rows[r.index];
            a.status != r.status
                || a.distance_m != r.distance_m
                || a.static_seconds != r.static_seconds
        })
        .count();
    let total = summary(&rows);
    eprintln!("{id} {total}");
    let cells = rows
        .iter()
        .map(|x| x.origin_cell)
        .collect::<BTreeSet<_>>()
        .len();
    let mut groups = BTreeMap::new();
    for row in &rows {
        groups
            .entry(row.group)
            .or_insert_with(Vec::new)
            .push(row.elapsed_us);
    }
    let groups: BTreeMap<_, _> = groups.into_iter().map(|(k, v)| (k, latency(v))).collect();
    Ok(
        json!({"region":id,"pin":g.fingerprint(),"release":city.pin.map_release,"bounds":city.bounds,"load_ms":load_ms,"rss_kib":kib("VmRSS:"),"process_peak_kib":kib("VmHWM:"),"origin_cells":cells,"all_cells":64,"serial":total,"latency_by_group":groups,
 "parallel":{"workers":2,"wall_seconds":wall,"requests_per_second_including_verification":load.len() as f64/wall,"differences":mismatches,"summary":summary(&load),"rows":load},"rows":rows}),
    )
}
/// Verify a necessary condition for reachability independently of A*.
/// A failed unconstrained directed walk proves that a legal path is impossible.
/// A successful walk proves nothing about legal access or turn restrictions.
fn walk(adjacency: &[Vec<u32>], from: u32, to: u32) -> bool {
    let mut seen = vec![false; adjacency.len()];
    let mut stack = vec![from];
    seen[from as usize] = true;
    while let Some(i) = stack.pop() {
        if i == to {
            return true;
        }
        for &j in &adjacency[i as usize] {
            if !seen[j as usize] {
                seen[j as usize] = true;
                stack.push(j)
            }
        }
    }
    false
}
/// Exact reverse traversal over raw edge IDs. Uses neither router flags nor
/// runtime adjacency. Omit via-way history: a failed walk still proves the
/// default directed policy has no legal route.
fn edge_walk(g: &RoadGraph, incoming: &[Vec<u32>], first: u32, last: u32) -> bool {
    let a = g.artifact();
    let mut seen = vec![false; a.edges.len()];
    let mut stack = vec![last];
    seen[last as usize] = true;
    while let Some(outgoing) = stack.pop() {
        if outgoing == first {
            return true;
        }
        let out = &a.edges[outgoing as usize];
        for &id in &incoming[out.from as usize] {
            let prev = &a.edges[id as usize];
            if seen[id as usize]
                || (prev.osm_way == out.osm_way
                    && prev.segment == out.segment
                    && prev.from == out.to)
                || a.forbidden_turns
                    .binary_search(&ForbiddenTurn {
                        incoming: id,
                        outgoing,
                    })
                    .is_ok()
            {
                continue;
            }
            seen[id as usize] = true;
            stack.push(id);
        }
    }
    false
}

fn diagnose(root: &Path, path: &Path) -> Result<Value> {
    let source: Value = serde_json::from_slice(&fs::read(path)?)?;
    ensure!(
        source["schema"] == 1 && source["field_truth"] == false,
        "expected engine benchmark"
    );
    let seed = source["seed"].as_u64().context("seed")?;
    let mut reports = Vec::new();
    for region in ["uz-tashkent", "sa-riyadh-ruh"] {
        let block = source["regions"]
            .as_array()
            .context("regions")?
            .iter()
            .find(|s| s["region"] == region)
            .context("missing region")?;
        let path = root.join(region);
        let g = storage::load(&path.join("objects/graph.zst"))?;
        let city: City = serde_json::from_slice(&fs::read(path.join("city.json"))?)?;
        ensure!(
            block["pin"] == g.fingerprint()
                && city.pin.graph_sha256 == g.fingerprint()
                && g.artifact().source.region == region,
            "pin changed"
        );
        let pairs = corpus(&g, city.bounds, seed)?;
        let rows = block["rows"].as_array().context("rows")?;
        ensure!(pairs.len() == rows.len(), "missing cases");
        let mut adj = vec![vec![]; g.artifact().nodes.len()];
        let mut incoming = vec![vec![]; g.artifact().nodes.len()];
        for (id, edge) in g.artifact().edges.iter().enumerate() {
            adj[edge.from as usize].push(edge.to);
            incoming[edge.to as usize].push(id as u32);
        }
        let mut totals = BTreeMap::new();
        let mut cases = Vec::new();
        let mut groups = BTreeMap::<&str, BTreeMap<&str, usize>>::new();
        for (idx, (pair, row)) in pairs.iter().zip(rows).enumerate() {
            ensure!(
                row["index"] == idx
                    && row["from"] == pair.from.edge_id
                    && row["to"] == pair.to.edge_id
                    && row["group"] == pair.stratum,
                "wrong corpus identity"
            );
            let a = &g.artifact().edges[pair.from.edge_id as usize];
            let b = &g.artifact().edges[pair.to.edge_id as usize];
            let class = match row["status"].as_str().context("status")? {
                "ok" => "route",
                "no_route" if g.weak_component(a.to) != g.weak_component(b.from) => {
                    "distinct_weak_components"
                }
                "no_route" if !walk(&adj, a.to, b.from) => "no_directed_walk",
                "no_route" if !edge_walk(&g, &incoming, pair.from.edge_id, pair.to.edge_id) => {
                    "no_walk_with_turn_and_reversal_policy"
                }
                "no_route" => "requires_via_way_or_policy_review",
                "search_budget" => "search_budget",
                _ => "other_failure",
            };
            *totals.entry(class).or_insert(0usize) += 1;
            *groups
                .entry(pair.stratum)
                .or_default()
                .entry(class)
                .or_insert(0usize) += 1;
            if class != "route" {
                cases.push(json!({"index":idx,"class":class}));
            }
        }
        reports.push(json!({"region":region,"pin":g.fingerprint(),"counts":totals,"strata":groups,"unrouted":cases}));
    }
    Ok(
        json!({"schema":1,"seed":seed,"field_truth":false,"regions":reports,
        "method":"Recreate exact ordered edge pairs from seed. For each NoRoute, test weak connectivity, directed node DFS and finally reverse edge DFS with raw forbidden turns and the default immediate reversal ban. A walk may still violate via-way rules."}),
    )
}
fn main() -> Result<()> {
    let a = Args::parse();
    let mut out = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&a.out)?;
    if let Some(source) = a.diagnose {
        out.write_all(&serde_json::to_vec_pretty(&diagnose(&a.cities, &source)?)?)?;
        return Ok(());
    }
    let mut regions = Vec::new();
    for id in ["uz-tashkent", "sa-riyadh-ruh"] {
        regions.push(run(&a.cities, id, a.seed)?);
    }
    let report = json!({"schema":1,"field_truth":false,"seed":a.seed,"rust_arch":std::env::consts::ARCH,"os":std::env::consts::OS,"available_threads":std::thread::available_parallelism()?.get(),"warmup":8,
 "method":"Pinned directed_journey static road midpoints, min edge length 10 m. 8x8 rotating occupied origin cells. Quotas by straight distance in km [0.2,2), [2,7), [7,16), [16,90), plus one-way connectors and airports within 2 km of terminal approach, both directions. No prefilter by connectivity. Times cover in-process Rust directed_journey including reachability checks and A* when required, with fixed edges and static costs, excluding verification, load, HTTP, map matching and rendering. Nearest-rank percentiles. Concurrent repeat of every ninth pair. Peak process memory is cumulative on Linux.",
 "regions":regions});
    out.write_all(&serde_json::to_vec_pretty(&report)?)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use spector_map_data::Catalog;
    use spector_road_graph::{build, model::BuildLimits};
    use spector_routing::model::RouteRequest;

    #[test]
    fn walk_preserves_one_way_and_handles_cycles() {
        let adj = vec![vec![1], vec![0, 2], vec![]];
        assert!(walk(&adj, 0, 2));
        assert!(!walk(&adj, 2, 0));
        assert!(walk(&adj, 1, 1));
    }
    #[test]
    fn nearest_rank_latency_and_grid_borders() {
        assert!(latency(vec![]).is_null());
        let data = latency((1..=100).rev().map(|x| 1000 * x).collect());
        assert_eq!(data["p95_ms"].as_f64(), Some(95.));
        assert_eq!(data["p99_ms"].as_f64(), Some(99.));
        assert_eq!(
            cell(Coordinate { lon: 47., lat: 25. }, [46., 24., 47., 25.]),
            Some(63)
        );
        assert_eq!(
            cell(
                Coordinate {
                    lon: 47.01,
                    lat: 25.
                },
                [46., 24., 47., 25.]
            ),
            None
        );
    }

    #[test]
    fn checker_rejects_wrong_endpoint_geometry_time_or_pin() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let catalog = Catalog::new(dir.path().join("maps"));
        catalog.sync(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("../examples/road-graph/manifest.json"),
            true,
        )?;
        let g = RoadGraph::new(build(
            &catalog.open("saudi-synthetic", Some("v1"))?,
            "osm",
            BuildLimits::default(),
        )?)?;
        let request = RouteRequest {
            origin: Coordinate::new(46.6702, 24.7)?,
            destination: Coordinate::new(46.6718, 24.7)?,
            options: Default::default(),
        };
        let route = Router::new(&g)?.route(request)?;
        let p = Pair {
            stratum: "test",
            cell: 0,
            from: DirectedPoint {
                edge_id: route.origin_snap.edge_id,
                coordinate: request.origin,
            },
            to: DirectedPoint {
                edge_id: route.destination_snap.edge_id,
                coordinate: request.destination,
            },
        };
        verify(&g, p, &route)?;
        let mut incoming = vec![vec![]; g.artifact().nodes.len()];
        for (id, edge) in g.artifact().edges.iter().enumerate() {
            incoming[edge.to as usize].push(id as u32);
        }
        assert!(edge_walk(&g, &incoming, p.from.edge_id, p.to.edge_id));
        assert!(g
            .artifact()
            .edges
            .iter()
            .enumerate()
            .any(|(i, _)| { !edge_walk(&g, &incoming, p.from.edge_id, i as u32) }));
        let mut broken = route.clone();
        broken.graph_sha256.clear();
        assert!(verify(&g, p, &broken).is_err());
        let mut broken = route.clone();
        broken.segments[0].baseline_duration_s += 1.;
        assert!(verify(&g, p, &broken).is_err());
        let mut broken = route.clone();
        broken.geometry[1] = request.destination;
        assert!(verify(&g, p, &broken).is_err());
        let mut changed = p;
        changed.from.edge_id = p.to.edge_id;
        assert!(verify(&g, changed, &route).is_err());
        Ok(())
    }
}
