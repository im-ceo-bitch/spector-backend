//! Reproduce from the backend root, with CITIES pointing to a trusted
//! MAPS-18 release containing uz-tashkent/ and sa-riyadh-ruh/.
//!
//! To prepare a new directory from the pinned release, run
//! `python3 maps/scripts/maps18_ci.py /path/to/cities`. Hosted CI does this
//! in a temporary directory when CITIES is unset.
//!
//! CITIES=/path/to/cities cargo test --release --locked -p spector-routing \
//!   --test matching_regional -- --ignored --nocapture
//!
//! Synthetic observations on real graph edges. No field accuracy claim.
//! Both algorithms see the same fixes. The nearest baseline uses only
//! spatial distance, including the graph's deterministic direction tie
//! break. Count opposite directions separately from wrong road segments.
use serde::Serialize;
use serde_json::{json, Value};
use spector_road_graph::{model::Coordinate, storage, RoadGraph};
use spector_routing::{
    matching::{Fix, Matcher},
    model::{Route, RouteRequest, SearchLimits},
    Router,
};
use std::{collections::BTreeMap, fs, path::PathBuf};

#[derive(Default, Serialize)]
struct Scores {
    correct_directed: usize,
    opposite_direction: usize,
    other_segment: usize,
    unresolved: usize,
}
impl Scores {
    fn record(&mut self, graph: &RoadGraph, truth: u32, actual: Option<u32>) {
        let Some(edge) = actual else {
            self.unresolved += 1;
            return;
        };
        let a = graph.edge(truth).unwrap();
        let b = graph.edge(edge).unwrap();
        if edge == truth {
            self.correct_directed += 1;
        } else if a.osm_way == b.osm_way && a.segment == b.segment && a.direction != b.direction {
            self.opposite_direction += 1;
        } else {
            self.other_segment += 1;
        }
    }
    fn total(&self) -> usize {
        self.correct_directed + self.opposite_direction + self.other_segment + self.unresolved
    }
}

#[derive(Default, Serialize)]
struct Report {
    all_fixes: usize,
    exact_vertex_unscored: usize,
    within_two_metres_of_vertex: usize,
    nearest: Scores,
    sequential: Scores,
    states: BTreeMap<String, usize>,
}

impl Report {
    fn simulate(
        &mut self,
        graph: &RoadGraph,
        r: &Router<'_>,
        route: &Route,
        interval: f64,
        accuracy: f64,
    ) {
        let mut matcher = Matcher::new(r);
        let mut begin = 0.;
        let mut time = 0.37;
        let mut sample = 0;
        for segment in &route.segments {
            let end = begin + segment.baseline_duration_s;
            let heading = segment.from.bearing_deg(segment.to);
            let bearing = heading.to_radians();
            while time < end {
                let f: f64 = (time - begin) / segment.baseline_duration_s;
                let truth = segment.from.between(segment.to, f).unwrap();
                let n = sample as f64;
                let noise = accuracy * (0.87 * (2.37 * n).sin() + 0.2 * (0.71 * n).cos());
                let p = Coordinate::new(
                    truth.lon + noise * bearing.cos() / (111_320. * truth.lat.to_radians().cos()),
                    truth.lat - noise * bearing.sin() / 111_320.,
                )
                .unwrap();
                let fix = Fix {
                    p,
                    t_ms: (time * 1000.).round() as u64,
                    accuracy_m: accuracy,
                    speed_mps: Some(
                        segment.baseline_speed_kmh / 3.6 * (1. + 0.06 * (0.41 * n).sin()),
                    ),
                    course_deg: if sample % 5 == 0 {
                        None
                    } else {
                        Some((heading + 12. * (1.7 * n).sin()).rem_euclid(360.))
                    },
                };
                let result = matcher.update(r, fix).unwrap();
                let state = serde_json::to_value(result.state).unwrap();
                *self
                    .states
                    .entry(state.as_str().unwrap().to_owned())
                    .or_default() += 1;
                self.all_fixes += 1;
                let offset =
                    segment.from_fraction + f * (segment.to_fraction - segment.from_fraction);
                let from_end =
                    offset.min(1. - offset) * graph.edge(segment.edge_id).unwrap().length_m;
                if from_end < 0.001 {
                    // An exact node can have several valid directed labels.
                    self.exact_vertex_unscored += 1;
                } else {
                    self.within_two_metres_of_vertex += usize::from(from_end <= 2.);
                    let nearest = graph.snap(p, (2. * accuracy).max(5.), 1).unwrap();
                    self.nearest
                        .record(graph, segment.edge_id, nearest.first().map(|c| c.edge_id));
                    self.sequential
                        .record(graph, segment.edge_id, result.point.map(|c| c.edge_id));
                }
                sample += 1;
                time += interval;
            }
            begin = end;
        }
        assert!(sample > 0);
        assert_eq!(self.nearest.total(), self.sequential.total());
        assert_eq!(
            self.all_fixes,
            self.sequential.total() + self.exact_vertex_unscored
        );
        assert_eq!(self.all_fixes, self.states.values().sum::<usize>());
    }
}

#[test]
#[ignore = "requires the two pinned MAPS-18 regional extracts"]
fn compare_nearest_and_causal_matching() {
    let scratch;
    let cities = if let Some(path) = std::env::var_os("CITIES") {
        PathBuf::from(path)
    } else if std::env::var("GITHUB_ACTIONS").as_deref() == Ok("true") {
        scratch = tempfile::tempdir().unwrap();
        let cities = scratch.path().join("cities");
        let script =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../scripts/maps18_ci.py");
        assert!(
            std::process::Command::new("python3")
                .arg(script)
                .arg(&cities)
                .status()
                .expect("start MAPS-18 fixture preparation")
                .success(),
            "could not download and verify the pinned MAPS-18 regional inputs"
        );
        cities
    } else {
        panic!("set CITIES to the MAPS-18 directory containing uz-tashkent and sa-riyadh-ruh");
    };
    let anchors: Value =
        serde_json::from_str(include_str!("../../regions/maps18/route-anchors.json")).unwrap();
    let approaches: Value =
        serde_json::from_str(include_str!("../../regions/maps18/airport-approaches.json")).unwrap();
    for (id, expected_graph, keys, approach) in [
        (
            "uz-tashkent",
            "70978b574c66fba295e2d2534b69e75627d67199b0e70ca040497f9423702e80",
            [
                "oybek",
                "chorsu",
                "yunusabad",
                "central-station",
                "buyuk-ipak-yoli",
                "dustlik",
                "chilanzar",
                "amir-temur",
                "beruniy",
            ],
            "TAS access road",
        ),
        (
            "sa-riyadh-ruh",
            "e148581274859491ed9ca6551e1ecaf5532656a6e75eb8b1a4df27aa644e6acf",
            [
                "olaya",
                "riyadh-gallery",
                "malaz",
                "batha",
                "diriyah",
                "khurais",
                "kafd",
                "king-abdullah",
                "murabba",
            ],
            "RUH terminal 1 approach",
        ),
    ] {
        let directory = cities.join(id);
        let manifest: Value =
            serde_json::from_slice(&fs::read(directory.join("city.json")).unwrap()).unwrap();
        let graph = storage::load(&directory.join("objects/graph.zst")).unwrap();
        let r = Router::new(&graph).unwrap();
        assert_eq!(id, graph.artifact().source.region);
        assert_eq!(
            expected_graph,
            r.graph_sha256(),
            "{id}: wrong MAPS-18 graph"
        );
        assert_eq!(manifest["pin"]["graph_sha256"], r.graph_sha256());
        let point = |key: &str| {
            let x = &anchors[id][key];
            Coordinate::new(x[0].as_f64().unwrap(), x[1].as_f64().unwrap()).unwrap()
        };
        let road = approaches[id]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["area"] == approach)
            .unwrap();
        let airport =
            Coordinate::new(road["lon"].as_f64().unwrap(), road["lat"].as_f64().unwrap()).unwrap();
        let mut clear = Report::default();
        let mut sparse = Report::default();
        let mut pairs = Vec::new();
        for key in keys
            .windows(2)
            .chain(std::iter::once([keys[0], approach].as_slice()))
        {
            let q = RouteRequest {
                origin: point(key[0]),
                destination: if key[1] == approach {
                    airport
                } else {
                    point(key[1])
                },
                options: Default::default(),
            };
            let limits = SearchLimits {
                max_expanded: 600_000,
                max_examined: 4_000_000,
                max_segments: 12_000,
            };
            match r.route_with_limits(q, limits) {
                Ok(route) => {
                    pairs.push(json!([key[0], key[1], route.distance_m.round() as u64]));
                    clear.simulate(&graph, &r, &route, 1.4, 2.8);
                    sparse.simulate(&graph, &r, &route, 3.8, 7.);
                }
                Err(error) => pairs.push(json!([key[0], key[1], error.to_string()])),
            }
        }
        println!(
            "MATCHING_REPORT {}",
            json!({"synthetic":true,"region":id,"graph_sha256":r.graph_sha256(),"requested_pairs_with_metres_or_error":pairs,"interval_1_4s_accuracy_2_8m":clear,"interval_3_8s_accuracy_7m":sparse})
        );
        for report in [clear, sparse] {
            assert!(report.sequential.correct_directed > 0);
            assert!(report.sequential.unresolved > 0);
        }
    }
}
