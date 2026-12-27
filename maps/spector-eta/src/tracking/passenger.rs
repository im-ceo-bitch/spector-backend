//! Projection for a trusted adapter after re-reading passenger permissions.
//! No raw identifier, edge history, internal route or pre-assignment fix
//! enters the serializable output. The server wraps it with opaque cursors.
use super::*;

/// Values from the authoritative read immediately before publication.
/// A failed access/position/graph read must not be turned into a Read.
/// None for traffic means confirmed absence. On a failed traffic read
/// withhold the estimate explicitly.
#[derive(Clone, Copy)]
pub struct Read<'a> {
    pub scope: Scope,
    pub graph_sha256: &'a str,
    pub latest: &'a Cursor,
    pub known: Option<&'a Cursor>,
    pub traffic_as_of_ms: Option<i64>,
    pub now_ms: i64,
}

#[derive(Debug, Serialize)]
pub struct Frame<'a> {
    pub observed: Observed,
    pub matching: Status,
    pub arrival: Option<Arrival>,
    pub playback: Option<DisplayChain<'a>>,
}

#[derive(Debug, Serialize)]
pub struct Observed {
    pub coordinate: Coordinate,
    pub accuracy_m: f64,
    pub recorded_at_ms: i64,
    pub valid_until_ms: i64,
}

#[derive(Debug, Serialize)]
pub struct Arrival {
    pub estimated_arrival_at_ms: i64,
    pub valid_until_ms: i64,
}

#[derive(Debug, Serialize)]
pub struct DisplayChain<'a> {
    pub start_before_ms: i64,
    pub intervals: Vec<DisplayInterval<'a>>,
}

/// Interpolation along this geometry is for rendering only.
#[derive(Debug, Serialize)]
pub struct DisplayInterval<'a> {
    pub from_ms: i64,
    pub to_ms: i64,
    pub geometry: &'a [Coordinate],
    pub cumulative_m: &'a [f64],
}

impl Tracker {
    /// The caller verifies the viewer, current plan, traffic ownership and
    /// service area. Revalidate them after any await. A new position can
    /// outlive its ETA and its animation window. Never extend a deadline.
    pub fn passenger_frame(
        &self,
        read: Read<'_>,
        estimate: Option<&live::Estimate>,
    ) -> Option<Frame<'_>> {
        let current = self.last.as_ref()?;
        let fix = &current.location.record.fix;
        let valid_until_ms = fix.recorded_at_ms.checked_add(FRESH_MS)?;
        if current.scope() != Some(read.scope)
            || current.cursor() != read.latest
            || self.graph != read.graph_sha256
            || !(current.evaluated_at_ms..valid_until_ms).contains(&read.now_ms)
        {
            return None;
        }
        let arrival = estimate.and_then(|e| {
            if current.matched.is_none()
                || e.context.graph_sha256 != self.graph
                || e.recorded_at_ms != fix.recorded_at_ms
                || e.received_at_ms != current.location.record.received_at_ms
                || e.context.traffic_snapshot.as_ref().map(|m| m.as_of_ms) != read.traffic_as_of_ms
            {
                return None;
            }
            let at = e.passenger_at(read.scope, fix.sample_id, read.now_ms)?;
            Some(Arrival {
                estimated_arrival_at_ms: at,
                valid_until_ms: e.refresh_at_ms.min(valid_until_ms).min(at),
            })
        });
        let playback = read.known.and_then(|known| {
            let chain = self.playback_after(known, read.latest, read.now_ms)?;
            Some(DisplayChain {
                start_before_ms: chain.valid_until_ms,
                intervals: chain
                    .intervals
                    .into_iter()
                    .map(|m| DisplayInterval {
                        from_ms: m.from.recorded_at_ms,
                        to_ms: m.to.recorded_at_ms,
                        geometry: &m.geometry,
                        cumulative_m: &m.cumulative_m,
                    })
                    .collect(),
            })
        });
        Some(Frame {
            observed: Observed {
                coordinate: fix.coordinate,
                accuracy_m: fix.accuracy_m,
                recorded_at_ms: fix.recorded_at_ms,
                valid_until_ms,
            },
            matching: current.status,
            arrival,
            playback,
        })
    }
}
