//! MAPS-17: immutable regional graph policy. Legacy artifacts keep their bytes.
//! Policy values are estimates, not legal speed limits or permission to drive.
use crate::model::{Artifact, Coordinate, RoadClass, GRAPH_SCHEMA, PROFILE};
use anyhow::{ensure, Result};
use geo::{algorithm::Validation, Contains, Intersects, LineString, MultiPolygon, Polygon};
use serde::{Deserialize, Serialize};
use std::{fs::File, io::Read, path::Path};

pub const REGIONAL_SOURCE_NODES: usize = 3_000_000;
pub const INTERNATIONAL_SCHEMA: u32 = 2;
pub const MOTORCAR_PROFILE: &str = "regional-motorcar-mapped-v2";
pub const INTERNATIONAL_PROFILE: &str = "regional-taxi-mapped-v2";
pub const LEGACY_ENVELOPE: [f64; 4] = [33., 15., 57., 34.];
pub const MAX_POLICY_BYTES: u64 = 2 * 1024 * 1024;
const MERCATOR_LIMIT: f64 = 85.05112878;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DrivingSide {
    Left,
    Right,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RegionPolicy {
    pub schema_version: u32,
    pub region_id: String,
    pub country_iso: String,
    pub revision: String,
    pub timezone: String,
    pub locales: Vec<String>,
    pub driving_side: DrivingSide,
    /// Conservative taxi or private motorcar semantics. Conditional access is quarantined.
    pub access_model: String,
    /// Explicit non-wrapping graph extent; not an official country border.
    pub graph_bounds: [f64; 4],
    /// Multipolygon: polygons -> rings -> points. Exterior then holes.
    pub coverage: Vec<Vec<Vec<Coordinate>>>,
    /// In RoadClass order: motorway, trunk, primary, secondary, tertiary,
    /// unclassified, residential, living street, service, link.
    pub speed_priors_kmh: [u16; 10],
    /// Source references for policy review, no assertion that they were independently verified.
    pub policy_sources: Vec<String>,
}
fn safe_token(s: &str) -> bool {
    (1..=128).contains(&s.len())
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.'))
}
pub fn in_bounds(p: Coordinate, b: [f64; 4]) -> bool {
    p.validate().is_ok() && p.lon >= b[0] && p.lon <= b[2] && p.lat >= b[1] && p.lat <= b[3]
}
pub fn legacy_contains(p: Coordinate) -> bool {
    in_bounds(p, LEGACY_ENVELOPE)
}
impl RegionPolicy {
    pub fn read(path: &Path) -> Result<Self> {
        let mut bytes = Vec::new();
        File::open(path)?
            .take(MAX_POLICY_BYTES + 1)
            .read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() as u64 <= MAX_POLICY_BYTES,
            "region policy exceeds byte budget"
        );
        let policy: Self = serde_json::from_slice(&bytes)?;
        RegionContext::new(Some(policy.clone()))?;
        Ok(policy)
    }
}
#[derive(Clone)]
pub struct RegionContext {
    policy: Option<RegionPolicy>,
    coverage: Option<MultiPolygon<f64>>,
}
impl RegionContext {
    pub fn legacy() -> Self {
        Self {
            policy: None,
            coverage: None,
        }
    }
    pub fn new(policy: Option<RegionPolicy>) -> Result<Self> {
        let Some(p) = policy else {
            return Ok(Self::legacy());
        };
        let b = p.graph_bounds;
        ensure!(
            p.schema_version == 1
                && spector_map_data::model::safe_name(&p.region_id)
                && safe_token(&p.revision)
                && p.country_iso.len() == 2
                && p.country_iso.bytes().all(|c| c.is_ascii_uppercase()),
            "invalid region policy identity"
        );
        ensure!(
            matches!(
                p.access_model.as_str(),
                "osm-taxi-conservative-v1" | "osm-motorcar-conservative-v1"
            ),
            "unsupported access model; conditional rules are not evaluated"
        );
        ensure!(
            p.timezone.len() <= 128
                && p.timezone.contains('/')
                && jiff::tz::TimeZone::get(&p.timezone)
                    .is_ok_and(|tz| tz.iana_name() == Some(&p.timezone)),
            "unknown/noncanonical IANA timezone"
        );
        ensure!(
            (1..=16).contains(&p.locales.len())
                && p.locales.iter().all(|s| (2..=35).contains(&s.len())
                    && s.parse::<icu_locale_core::Locale>()
                        .is_ok_and(|locale| locale.to_string() == *s))
                && p.locales
                    .iter()
                    .collect::<std::collections::BTreeSet<_>>()
                    .len()
                    == p.locales.len(),
            "invalid or duplicate locale identifiers"
        );
        ensure!(
            (1..=32).contains(&p.policy_sources.len())
                && p.policy_sources
                    .iter()
                    .all(|s| (1..=2048).contains(&s.len()) && !s.chars().any(char::is_control)),
            "policy sources required"
        );
        ensure!(
            p.speed_priors_kmh.iter().all(|n| (1..=250).contains(n)),
            "invalid road speed prior"
        );
        ensure!(
            b.iter().all(|n| n.is_finite())
                && b[0] >= -180.
                && b[2] <= 180.
                && b[1] >= -MERCATOR_LIMIT
                && b[3] <= MERCATOR_LIMIT
                && b[0] < b[2]
                && b[1] < b[3]
                && b[2] - b[0] < 180.,
            "unsupported graph extent: split antimeridian / polar packages"
        );
        ensure!(
            (1..=128).contains(&p.coverage.len()),
            "coverage polygon budget"
        );
        let mut total = 0usize;
        let mut polygons = Vec::new();
        for polygon in &p.coverage {
            ensure!((1..=32).contains(&polygon.len()), "coverage ring budget");
            let mut rings = Vec::new();
            for ring in polygon {
                total = total
                    .checked_add(ring.len())
                    .ok_or_else(|| anyhow::anyhow!("coverage vertex overflow"))?;
                ensure!(
                    total <= 50_000
                        && (4..=8192).contains(&ring.len())
                        && ring.first() == ring.last()
                        && ring.iter().all(|&c| in_bounds(c, b)),
                    "invalid coverage ring or vertex budget"
                );
                rings.push(LineString::from(
                    ring.iter().map(|c| (c.lon, c.lat)).collect::<Vec<_>>(),
                ));
            }
            let polygon = Polygon::new(rings.remove(0), rings);
            ensure!(polygon.is_valid(), "invalid coverage polygon");
            polygons.push(polygon);
        }
        let coverage = MultiPolygon::new(polygons);
        ensure!(
            coverage.is_valid(),
            "invalid or overlapping coverage multipolygon"
        );
        Ok(Self {
            policy: Some(p),
            coverage: Some(coverage),
        })
    }
    pub fn for_artifact(a: &Artifact) -> Result<Self> {
        match (a.schema_version, a.profile.as_str(), &a.region_policy) {
            (GRAPH_SCHEMA, PROFILE, None) => Ok(Self::legacy()),
            (INTERNATIONAL_SCHEMA, profile, Some(p)) if p.region_id == a.source.region => {
                let ctx = Self::new(Some(p.clone()))?;
                ensure!(
                    profile == ctx.profile(),
                    "profile does not match access policy"
                );
                Ok(ctx)
            }
            _ => anyhow::bail!("unsupported graph / region policy combination"),
        }
    }
    /// Convert a trusted UTC observation using the graph's pinned IANA zone.
    /// Returns (YYYYMMDD, hour). A repeated DST hour is one local time bin,
    /// while event ordering always uses UTC. Legacy graphs carry no zone.
    pub fn local_day_and_hour(&self, utc_ms: i64) -> Option<(i32, u8)> {
        if utc_ms <= 0 {
            return None;
        }
        let t = jiff::Timestamp::from_millisecond(utc_ms)
            .ok()?
            .in_tz(&self.policy()?.timezone)
            .ok()?;
        Some((
            i32::from(t.year()) * 10000 + i32::from(t.month()) * 100 + i32::from(t.day()),
            t.hour() as u8,
        ))
    }
    pub fn motorcar(&self) -> bool {
        self.policy
            .as_ref()
            .is_some_and(|p| p.access_model == "osm-motorcar-conservative-v1")
    }
    pub fn profile(&self) -> &'static str {
        if self.is_legacy() {
            PROFILE
        } else if self.motorcar() {
            MOTORCAR_PROFILE
        } else {
            INTERNATIONAL_PROFILE
        }
    }
    pub fn policy(&self) -> Option<&RegionPolicy> {
        self.policy.as_ref()
    }
    pub fn is_legacy(&self) -> bool {
        self.policy.is_none()
    }
    /// Limits are for the offline compiler. A city extract includes completed
    /// ways beyond the service boundary. Runtime query budgets are independent.
    pub fn source_node_limit(&self) -> usize {
        if self.is_legacy() {
            2_000_000
        } else {
            REGIONAL_SOURCE_NODES
        }
    }
    pub fn source_way_limit(&self) -> usize {
        if self.is_legacy() {
            300_000
        } else {
            600_000
        }
    }
    pub fn graph_contains(&self, p: Coordinate) -> bool {
        in_bounds(
            p,
            self.policy
                .as_ref()
                .map_or(LEGACY_ENVELOPE, |r| r.graph_bounds),
        )
    }
    pub fn contains(&self, p: Coordinate) -> bool {
        self.graph_contains(p)
            && self
                .coverage
                .as_ref()
                .is_none_or(|g| g.intersects(&p.point()))
    }
    pub fn contains_polygon(&self, polygon: &Polygon<f64>) -> bool {
        self.coverage
            .as_ref()
            .is_none_or(|coverage| coverage.contains(polygon))
    }
    pub fn baseline_kmh(&self, class: RoadClass, link: bool) -> u16 {
        self.policy.as_ref().map_or_else(
            || class.baseline_kmh(link),
            |p| {
                p.speed_priors_kmh[if link {
                    9
                } else {
                    match class {
                        RoadClass::Motorway => 0,
                        RoadClass::Trunk => 1,
                        RoadClass::Primary => 2,
                        RoadClass::Secondary => 3,
                        RoadClass::Tertiary => 4,
                        RoadClass::Unclassified => 5,
                        RoadClass::Residential => 6,
                        RoadClass::LivingStreet => 7,
                        RoadClass::Service => 8,
                    }
                }]
            },
        )
    }
}
