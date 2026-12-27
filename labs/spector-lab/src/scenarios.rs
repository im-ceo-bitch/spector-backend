//! LAB-02: a versioned, bounded synthetic scenario compiler.
//! All weights, anchors, fares and travel assumptions are illustrative.
//! The simulator alone samples individual requests and computes outcomes.
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use spector_simulation::{
    Flow, Leg, Phase, RouteInput, Scenario, Zone, MAX_FLEET, MAX_REQUESTS, MAX_SCENARIO_BYTES,
};
use std::collections::BTreeSet;

pub const GENERATOR_VERSION: &str = "spector-saudi-scenario-v1";
const CATALOG: &str = include_str!("../data/saudi-catalog-v1.json");
const TEMPLATE: &str = include_str!("../../../labs/examples/simulation/jeddah-makkah.json");
// An arbitrary fixed model day at 00:00 Asia/Riyadh; never a claim of a
// religious event's actual date. All profiles reuse the same anchor.
const MODEL_START_MS: i64 = 1_798_059_600_000;
const ASSUMPTIONS: [&str; 5] = [
    "Authored synthetic hourly demand and fleet distribution; not observed taxi statistics.",
    "Approximate model anchors; directed distance/time assumptions, not navigable roads or airport access rules.",
    "Profile changes redistribute the supplied total; no actual holiday calendar, pilgrimage volume or prayer-time schedule is asserted.",
    "Synthetic national fare and cost assumptions copied from the versioned Lab fixture; not operator-approved prices.",
    "OD weights are relative sampling weights; realized OD frequencies come from the seeded simulation.",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Catalog {
    pub schema_version: u32,
    pub dataset_id: String,
    pub data_mode: String,
    pub license: String,
    pub source_note: String,
    pub regions: Vec<Region>,
    pub profiles: Vec<Profile>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Region {
    pub id: String,
    pub name_en: String,
    pub name_ar: String,
    pub pilgrimage_profile: bool,
    pub zones: Vec<ZoneSpec>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ZoneSpec {
    pub id: String,
    pub name: String,
    pub lat_e6: i32,
    pub lon_e6: i32,
    pub home: u32,
    pub jobs: u32,
    pub visitor: u32,
    pub airport: u32,
    pub fleet: u32,
    pub local_m: u32,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub id: String,
    pub name_en: String,
    pub name_ar: String,
    pub hour_weights: Vec<u32>,
    pub traffic: Vec<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct GenerationInput {
    pub region: String,
    pub profile: String,
    pub seed: u64,
    pub requests: u32,
    pub fleet: u32,
    pub traffic_scale_bps: u32,
    pub name: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct GenerationRef {
    pub generator_version: String,
    pub catalog_sha256: String,
    pub input: GenerationInput,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct GenerationManifest {
    pub reference: GenerationRef,
    pub scenario_sha256: String,
    pub dataset_id: String,
    pub data_mode: String,
    pub route_method: String,
    pub license: String,
    pub assumptions: Vec<String>,
}
#[derive(Debug, Serialize)]
pub struct Generated {
    pub scenario: Scenario,
    pub generation: GenerationManifest,
}

fn hex(data: impl AsRef<[u8]>) -> String {
    data.as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

pub fn catalog_sha256() -> String {
    // Pin both authored catalog and the exact synthetic fare/cost fixture.
    let mut h = Sha256::new();
    for bytes in [
        GENERATOR_VERSION.as_bytes(),
        CATALOG.as_bytes(),
        TEMPLATE.as_bytes(),
    ] {
        h.update((bytes.len() as u64).to_be_bytes());
        h.update(bytes);
    }
    hex(h.finalize())
}

pub fn catalog() -> Result<Catalog, &'static str> {
    let c: Catalog = serde_json::from_str(CATALOG).map_err(|_| "invalid embedded catalog")?;
    if c.schema_version != 1
        || c.data_mode != "synthetic"
        || c.regions.len() != 4
        || c.profiles.len() != 5
    {
        return Err("invalid embedded catalog identity");
    }
    let mut region_ids = BTreeSet::new();
    for r in &c.regions {
        let mut zone_ids = BTreeSet::new();
        if !region_ids.insert(&r.id) || !(2..=8).contains(&r.zones.len()) {
            return Err("invalid region catalog");
        }
        for z in &r.zones {
            if !zone_ids.insert(&z.id)
                || ![z.home, z.jobs, z.visitor, z.airport, z.fleet]
                    .iter()
                    .all(|&v| v <= 100)
                || z.fleet == 0
                || !(1000..=12000).contains(&z.local_m)
                || !(16_000_000..=33_000_000).contains(&z.lat_e6)
                || !(34_000_000..=56_000_000).contains(&z.lon_e6)
            {
                return Err("invalid zone catalog");
            }
        }
    }
    let mut ids = BTreeSet::new();
    for p in &c.profiles {
        if !ids.insert(&p.id)
            || p.hour_weights.len() != 24
            || p.traffic.len() != 24
            || p.hour_weights.iter().any(|v| !(1..=100).contains(v))
            || p.traffic.iter().any(|v| !(8000..=16000).contains(v))
        {
            return Err("invalid hourly catalog");
        }
    }
    Ok(c)
}

/// Largest-remainder allocation, stable tie break by original index.
pub fn allocate(weights: &[u64], total: u32) -> Result<Vec<u32>, &'static str> {
    if weights.is_empty() || weights.len() > 24 || weights.iter().any(|w| *w > 1_000_000) {
        return Err("allocation weights out of bounds");
    }
    let sum: u64 = weights.iter().sum();
    if sum == 0 || total > 1_000_000 {
        return Err("allocation total out of bounds");
    }
    let mut pieces: Vec<(usize, u64, u64)> = weights
        .iter()
        .enumerate()
        .map(|(i, w)| {
            let n = w * u64::from(total);
            (i, n / sum, n % sum)
        })
        .collect();
    let assigned = pieces.iter().map(|p| p.1).sum::<u64>();
    pieces.sort_by_key(|p| (std::cmp::Reverse(p.2), p.0));
    for p in pieces
        .iter_mut()
        .take((u64::from(total) - assigned) as usize)
    {
        p.1 += 1;
    }
    pieces.sort_by_key(|p| p.0);
    Ok(pieces.into_iter().map(|p| p.1 as u32).collect())
}

fn jitter(seed: u64, domain: u8, hour: u8, from: u8, to: u8) -> u64 {
    let mut h = Sha256::new();
    h.update(seed.to_be_bytes());
    h.update([domain, hour, from, to]);
    let bytes = h.finalize();
    90 + (u16::from_be_bytes([bytes[0], bytes[1]]) % 21) as u64
}

fn matrix_leg(a: &ZoneSpec, b: &ZoneSpec, i: usize, j: usize) -> Leg {
    // Integer, approximate planar distances: 111km per latitude degree and
    // 100km per longitude degree. Explicitly not a map/road calculation.
    let y = u64::from(a.lat_e6.abs_diff(b.lat_e6)) * 111 / 1000;
    let x = u64::from(a.lon_e6.abs_diff(b.lon_e6)) * 100 / 1000;
    let planar = (x * x + y * y).isqrt();
    let meters = (planar * (125 + ((i * 17 + j * 11) % 16) as u64) / 100).max(1000);
    let speed = if meters >= 35_000 { 65 } else { 38 };
    let seconds = (meters * 3600).div_ceil(speed * 1000).max(60);
    Leg {
        meters: meters as u32,
        seconds: seconds as u32,
    }
}

fn attraction(z: &ZoneSpec, hour: usize, profile: &str, origin: bool) -> u64 {
    let (mut home, mut jobs, mut visitor, mut airport) = (2u64, 2u64, 2u64, 1u64);
    match profile {
        "weekday" if (6..10).contains(&hour) => {
            if origin {
                home = 5;
                jobs = 1;
            } else {
                home = 1;
                jobs = 5;
            }
        }
        "weekday" if (15..20).contains(&hour) => {
            if origin {
                home = 1;
                jobs = 5;
            } else {
                home = 5;
                jobs = 1;
            }
        }
        "weekend" => {
            visitor = 5;
            jobs = 1;
        }
        "airport_peak" => {
            airport = if (4..9).contains(&hour) && !origin || (17..23).contains(&hour) && origin {
                9
            } else {
                4
            };
        }
        "ramadan_night" => {
            if !(6..18).contains(&hour) {
                visitor = 6;
                home = 3;
                jobs = 1;
            }
        }
        "pilgrimage_stress" => {
            visitor = 8;
            airport = 4;
            jobs = 1;
        }
        _ => {}
    }
    10 + home * u64::from(z.home)
        + jobs * u64::from(z.jobs)
        + visitor * u64::from(z.visitor)
        + airport * u64::from(z.airport)
}

pub fn generate(input: &GenerationInput) -> Result<Generated, &'static str> {
    if input.seed > 9_007_199_254_740_991
        || !(1..=MAX_REQUESTS).contains(&u64::from(input.requests))
        || !(1..=MAX_FLEET).contains(&input.fleet)
        || !(7500..=15000).contains(&input.traffic_scale_bps)
        || input.name.trim().is_empty()
        || input.name.len() > 120
        || input.name.chars().any(char::is_control)
    {
        return Err("generation input outside bounds");
    }
    let c = catalog()?;
    let region = c
        .regions
        .iter()
        .find(|r| r.id == input.region)
        .ok_or("unknown region")?;
    let profile = c
        .profiles
        .iter()
        .find(|p| p.id == input.profile)
        .ok_or("unknown profile")?;
    if profile.id == "pilgrimage_stress" && !region.pilgrimage_profile {
        return Err("pilgrimage profile limited to western corridor and Madinah model");
    }
    let mut scenario: Scenario =
        serde_json::from_str(TEMPLATE).map_err(|_| "invalid fare fixture")?;
    let fleet = allocate(
        &region
            .zones
            .iter()
            .map(|z| u64::from(z.fleet))
            .collect::<Vec<_>>(),
        input.fleet,
    )?;
    let counts = allocate(
        &profile
            .hour_weights
            .iter()
            .enumerate()
            .map(|(h, w)| u64::from(*w) * jitter(input.seed, 1, h as u8, 0, 0))
            .collect::<Vec<_>>(),
        input.requests,
    )?;
    let center_template = scenario.zones.first().ok_or("missing zone fixture")?.center;
    scenario.name = input.name.clone();
    scenario.seed = input.seed;
    scenario.start_at_ms = MODEL_START_MS;
    scenario.zones = region
        .zones
        .iter()
        .zip(fleet)
        .map(|(z, n)| {
            let mut center = center_template;
            center.lat = f64::from(z.lat_e6) / 1_000_000.0;
            center.lon = f64::from(z.lon_e6) / 1_000_000.0;
            Zone {
                id: z.id.clone(),
                name: z.name.clone(),
                center,
                initial_vehicles: n,
                local_pickup: Leg {
                    meters: (z.local_m / 4).max(1000),
                    seconds: 180,
                },
                local_ride: Leg {
                    meters: z.local_m,
                    seconds: (u64::from(z.local_m) * 3600).div_ceil(32_000) as u32,
                },
            }
        })
        .collect();
    let n = region.zones.len();
    let rows: Vec<Vec<Option<Leg>>> = (0..n)
        .map(|i| {
            (0..n)
                .map(|j| {
                    if i == j {
                        None
                    } else {
                        Some(matrix_leg(&region.zones[i], &region.zones[j], i, j))
                    }
                })
                .collect()
        })
        .collect();
    let mut phases = Vec::with_capacity(24);
    for (hour, requests) in counts.into_iter().enumerate() {
        let traffic_bps =
            (u64::from(profile.traffic[hour]) * u64::from(input.traffic_scale_bps) / 10_000) as u32;
        let mut flows = Vec::with_capacity(n * n);
        for (i, row) in rows.iter().enumerate() {
            for (j, leg) in row.iter().enumerate() {
                let distance_penalty = 1 + u64::from(leg.map_or(0, |l| l.meters)) / 20_000;
                let weight = (attraction(&region.zones[i], hour, &profile.id, true)
                    * attraction(&region.zones[j], hour, &profile.id, false)
                    * jitter(input.seed, 2, hour as u8, i as u8, j as u8)
                    / (100 * distance_penalty * 20))
                    .clamp(1, 1_000_000);
                flows.push(Flow {
                    from: i,
                    to: j,
                    weight: weight as u32,
                });
            }
        }
        phases.push(Phase {
            name: format!("{hour:02}:00–{:02}:00 AST", hour + 1),
            duration_seconds: 3600,
            requests,
            traffic_bps,
            flows,
        });
    }
    scenario.phases = phases;
    scenario.routes = RouteInput::Assumed { rows };
    scenario
        .validate()
        .map_err(|_| "generated scenario violates engine constraints")?;
    if scenario.total_requests() != u64::from(input.requests)
        || scenario.fleet_size() != input.fleet
        || scenario.horizon() != 86_400
        || serde_json::to_vec(&scenario)
            .map_err(|_| "encoding failed")?
            .len()
            > MAX_SCENARIO_BYTES
    {
        return Err("generated accounting invariant failed");
    }
    let scenario_sha256 = scenario.fingerprint().map_err(|_| "fingerprint failed")?;
    let generation = GenerationManifest {
        reference: GenerationRef {
            generator_version: GENERATOR_VERSION.into(),
            catalog_sha256: catalog_sha256(),
            input: input.clone(),
        },
        scenario_sha256,
        dataset_id: c.dataset_id,
        data_mode: "synthetic".into(),
        route_method: "assumed_integer_planar_detour_v1".into(),
        license: c.license,
        assumptions: ASSUMPTIONS.iter().map(|s| (*s).into()).collect(),
    };
    Ok(Generated {
        scenario,
        generation,
    })
}

/// Reproduce on the server rather than trusting provenance asserted by a client.
pub fn attest(
    reference: &GenerationRef,
    fingerprint: &str,
) -> Result<GenerationManifest, &'static str> {
    if reference.generator_version != GENERATOR_VERSION
        || reference.catalog_sha256 != catalog_sha256()
    {
        return Err("generator/catalog version mismatch; regenerate or submit as manual synthetic");
    }
    let generated = generate(&reference.input)?;
    if generated.generation.scenario_sha256 != fingerprint {
        return Err("scenario differs from generated reference");
    }
    Ok(generated.generation)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn input(region: &str, profile: &str, requests: u32, fleet: u32) -> GenerationInput {
        GenerationInput {
            region: region.into(),
            profile: profile.into(),
            requests,
            fleet,
            seed: 42,
            traffic_scale_bps: 10000,
            name: "Lab scenario".into(),
        }
    }
    #[test]
    fn stable_allocation() {
        assert_eq!(allocate(&[1, 1, 1], 2).unwrap(), vec![1, 1, 0]);
        for n in 1..1000 {
            assert_eq!(
                allocate(&[13, 44, 9, 0, 3], n).unwrap().iter().sum::<u32>(),
                n
            );
        }
        assert!(allocate(&[0, 0], 1).is_err());
    }
    #[test]
    fn all_supported_profiles_account_for_minimum_and_maximum_workload() {
        let c = catalog().unwrap();
        let mut validated = 0;
        for r in &c.regions {
            for p in &c.profiles {
                if p.id == "pilgrimage_stress" && !r.pilgrimage_profile {
                    continue;
                }
                for (requests, fleet, traffic) in [(1, 1, 7500), (1_000_000, 100_000, 15000)] {
                    let mut i = input(&r.id, &p.id, requests, fleet);
                    i.traffic_scale_bps = traffic;
                    let g = generate(&i).unwrap();
                    assert_eq!(g.scenario.total_requests(), u64::from(requests));
                    assert_eq!(g.scenario.fleet_size(), fleet);
                    assert_eq!(g.scenario.phases.len(), 24);
                    assert_eq!(g.scenario.horizon(), 86400);
                    assert_eq!(
                        g.scenario.fingerprint().unwrap(),
                        g.generation.scenario_sha256
                    );
                    assert!(g
                        .scenario
                        .phases
                        .iter()
                        .all(|p| p.flows.len() == r.zones.len().pow(2)));
                    validated += 1;
                }
            }
        }
        assert_eq!(validated, 36);
    }
    #[test]
    fn repeat_and_attest() {
        let i = input("riyadh", "weekday", 1000, 200);
        let a = generate(&i).unwrap();
        let b = generate(&i).unwrap();
        assert_eq!(a.scenario, b.scenario);
        assert_eq!(a.generation, b.generation);
        let roundtrip: Scenario =
            serde_json::from_slice(&serde_json::to_vec(&a.scenario).unwrap()).unwrap();
        assert_eq!(
            roundtrip.fingerprint().unwrap(),
            a.generation.scenario_sha256
        );
        assert_eq!(
            attest(&a.generation.reference, &a.generation.scenario_sha256).unwrap(),
            a.generation
        );
        let mut changed = i.clone();
        changed.seed += 1;
        let c = generate(&changed).unwrap();
        assert_ne!(a.scenario.phases, c.scenario.phases);
        assert!(attest(&a.generation.reference, &c.generation.scenario_sha256).is_err());
        let mut tampered = a.generation.reference;
        tampered.catalog_sha256 = "0".repeat(64);
        assert!(attest(&tampered, &a.generation.scenario_sha256).is_err());
        assert!(generate(&input("riyadh", "pilgrimage_stress", 1000, 200)).is_err());
    }
    #[test]
    fn small_real_engine_workload_reproducible() {
        let g = generate(&input("madinah", "pilgrimage_stress", 120, 40)).unwrap();
        let a = spector_simulation::run(&g.scenario, None, &Default::default()).unwrap();
        let b = spector_simulation::run(&g.scenario, None, &Default::default()).unwrap();
        // Compare deterministic workload and strategies, not runtime performance.
        let a = serde_json::to_value(a).unwrap();
        let b = serde_json::to_value(b).unwrap();
        for field in [
            "workload_sha256",
            "scenario_sha256",
            "baseline",
            "spector",
            "delta",
        ] {
            assert_eq!(a[field], b[field]);
        }
    }
}
