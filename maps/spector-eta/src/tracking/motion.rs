//! Bounded, historical display data. Never feed interpolation back into GPS,
//! routing, billing, ETA, arrival detection or matching.
use super::*;

/// Pilot publication bounds. The endpoint must be recent even if both fixes
/// remain valid for the road estimator.
const MAX_END_AGE_MS: i64 = 3000;

#[derive(Clone, Debug)]
pub struct Motion {
    pub from: Cursor,
    pub to: Cursor,
    pub measured_from: Coordinate,
    pub measured_to: Coordinate,
    pub accuracy_from_m: f64,
    pub accuracy_to_m: f64,
    /// Road projections and intervening nodes, with no invented GPS connectors.
    pub geometry: Vec<Coordinate>,
    pub edges: Vec<u32>,
    pub distance_m: f64,
    pub cumulative_m: Vec<f64>,
}

/// A render-only projection, including at the endpoints. Has no GPS identity.
#[derive(Debug, Clone, Copy)]
pub struct DisplayPoint {
    pub projected: Coordinate,
    pub bearing_deg: f64,
}

impl Motion {
    pub(super) fn new(a: &Observation, b: &Observation, path: Path) -> Self {
        let mut cumulative_m = Vec::with_capacity(path.geometry.len());
        let mut length = 0.;
        cumulative_m.push(0.);
        for pair in path.geometry.windows(2) {
            length += pair[0].distance_m(pair[1]);
            cumulative_m.push(length);
        }
        let start = &a.location.record.fix;
        let end = &b.location.record.fix;
        Self {
            from: a.cursor.clone(),
            to: b.cursor.clone(),
            measured_from: start.coordinate,
            measured_to: end.coordinate,
            accuracy_from_m: start.accuracy_m,
            accuracy_to_m: end.accuracy_m,
            edges: path.edges,
            geometry: path.geometry,
            distance_m: length,
            cumulative_m,
        }
    }

    /// Arc-length interpolation for historical replay. The travel speed
    /// between fixes is a display assumption, not a measured speed.
    pub fn display_at(&self, recorded_at_ms: i64) -> Option<DisplayPoint> {
        let a = self.from.recorded_at_ms;
        let b = self.to.recorded_at_ms;
        let n = self.geometry.len();
        if n < 2
            || self.cumulative_m.len() != n
            || !(a..=b).contains(&recorded_at_ms)
            || a <= 0
            || b <= a
        {
            return None;
        }
        let distance = self.distance_m * ((recorded_at_ms - a) as f64 / (b - a) as f64);
        let i = self
            .cumulative_m
            .partition_point(|&m| m <= distance)
            .clamp(1, n - 1);
        let left = self.geometry[i - 1];
        let right = self.geometry[i];
        let fraction = (distance - self.cumulative_m[i - 1])
            / (self.cumulative_m[i] - self.cumulative_m[i - 1]);
        let projected = if recorded_at_ms == a {
            self.geometry[0]
        } else if recorded_at_ms == b {
            self.geometry[n - 1]
        } else {
            left.between(right, fraction)?
        };
        Some(DisplayPoint {
            projected,
            bearing_deg: left.bearing_deg(right),
        })
    }
}

/// All intervals since the consumer's exact cursor or none. No partial suffix.
#[derive(Debug)]
pub struct Playback<'a> {
    pub intervals: Vec<&'a Motion>,
    pub valid_until_ms: i64,
}
impl Tracker {
    /// Server must authenticate the consumer and recheck the latest cursor,
    /// active scope, permissions and graph immediately before serialization.
    /// On None send only the fresh observed position if still authorized.
    pub fn playback_after(
        &self,
        known: &Cursor,
        latest: &Cursor,
        now_ms: i64,
    ) -> Option<Playback<'_>> {
        let last = self.last.as_ref()?;
        if latest != last.cursor()
            || known.source != self.source
            || !matches!(self.source, Source::Assigned(_))
            || known.graph_sha256 != self.graph
            || known.sequence >= latest.sequence
            || known.recorded_at_ms <= 0
            || latest.recorded_at_ms - known.recorded_at_ms > MAX_GAP_MS
            || now_ms < last.evaluated_at_ms
        {
            return None;
        }
        let valid_until_ms = latest
            .recorded_at_ms
            .checked_add(MAX_END_AGE_MS)?
            .min(known.recorded_at_ms.checked_add(FRESH_MS)?);
        if now_ms >= valid_until_ms {
            return None;
        }
        let index = self.intervals.iter().position(|m| &m.from == known)?;
        let mut expected = known;
        let mut intervals = Vec::new();
        let mut length = 0.;
        for part in self.intervals.iter().skip(index) {
            length += part.distance_m;
            if length > 150. {
                return None;
            }
            if &part.from != expected {
                return None;
            }
            expected = &part.to;
            intervals.push(part.as_ref());
        }
        (expected == latest).then_some(Playback {
            intervals,
            valid_until_ms,
        })
    }
}
