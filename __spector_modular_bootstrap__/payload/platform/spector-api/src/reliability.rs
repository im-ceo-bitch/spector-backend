//! Bounded process-local admission and transport observations. Tokio owns the
//! permits; no queues, per-tenant labels, payloads, or credentials are retained.
use serde::Serialize;
use std::{
    sync::{Arc, Mutex, MutexGuard},
    time::Instant,
};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

const BOUNDS_MS: [u64; 12] = [5, 10, 25, 50, 100, 250, 500, 1000, 2500, 5000, 10000, 30000];

#[derive(Clone, Copy, Debug)]
pub(crate) enum Transport {
    Operator = 0,
    Passenger = 1,
    Grpc = 2,
    Maps = 3,
}
impl Transport {
    const ALL: [Self; 4] = [Self::Operator, Self::Passenger, Self::Grpc, Self::Maps];

    fn name(self) -> &'static str {
        match self {
            Self::Operator => "operator_http",
            Self::Passenger => "passenger_http",
            Self::Grpc => "grpc",
            Self::Maps => "map_http",
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Outcome {
    Success,
    ClientError,
    Unavailable,
    ServerError,
    Timeout,
    Cancelled,
}
#[derive(Clone, Default, Serialize)]
struct Counts {
    admitted: u64,
    rejected: u64,
    in_flight: u64,
    success: u64,
    client_error: u64,
    unavailable: u64,
    server_error: u64,
    timeout: u64,
    cancelled: u64,
    // Disjoint buckets: <= each upper bound, plus overflow in the last bin.
    latency_bins: [u64; BOUNDS_MS.len() + 1],
    latency_sum_ms: u64,
}
impl Counts {
    fn finish(&mut self, outcome: Outcome, ms: u64) {
        self.in_flight -= 1;
        let counter = match outcome {
            Outcome::Success => &mut self.success,
            Outcome::ClientError => &mut self.client_error,
            Outcome::Unavailable => &mut self.unavailable,
            Outcome::ServerError => &mut self.server_error,
            Outcome::Timeout => &mut self.timeout,
            Outcome::Cancelled => &mut self.cancelled,
        };
        *counter = counter.saturating_add(1);
        let bin = BOUNDS_MS.partition_point(|bound| *bound < ms);
        self.latency_bins[bin] = self.latency_bins[bin].saturating_add(1);
        self.latency_sum_ms = self.latency_sum_ms.saturating_add(ms);
    }
}

struct Inner {
    business: Arc<Semaphore>,
    maps: Arc<Semaphore>,
    business_limit: usize,
    map_limit: usize,
    started: Instant,
    counts: Mutex<[Counts; 4]>,
}

/// REST and gRPC share a finite front-door budget. Map tile/style responses
/// have a separate pool, so tile bursts cannot consume ride admission slots.
#[derive(Clone)]
pub struct Reliability(Arc<Inner>);

impl Reliability {
    pub(crate) fn new(limit: usize) -> Self {
        let map_limit = 8;
        Self(Arc::new(Inner {
            business: Arc::new(Semaphore::new(limit)),
            maps: Arc::new(Semaphore::new(map_limit)),
            business_limit: limit,
            map_limit,
            started: Instant::now(),
            counts: Mutex::new(std::array::from_fn(|_| Counts::default())),
        }))
    }

    fn counts(&self) -> MutexGuard<'_, [Counts; 4]> {
        // Critical sections only update fixed-size counters and never await.
        self.0.counts.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn admit(&self, transport: Transport) -> Option<Guard> {
        let pool = match transport {
            Transport::Maps => &self.0.maps,
            _ => &self.0.business,
        };
        let mut counts = self.counts();
        let c = &mut counts[transport as usize];
        match pool.clone().try_acquire_owned() {
            Ok(permit) => {
                c.admitted = c.admitted.saturating_add(1);
                c.in_flight += 1;
                Some(Guard {
                    reliability: self.clone(),
                    transport,
                    start: Instant::now(),
                    outcome: Outcome::Cancelled,
                    _permit: permit,
                })
            }
            Err(_) => {
                c.rejected = c.rejected.saturating_add(1);
                None
            }
        }
    }

    pub(crate) fn close(&self) {
        self.0.business.close();
        self.0.maps.close();
    }

    pub(crate) fn draining(&self) -> bool {
        self.0.business.is_closed()
    }

    pub fn snapshot(&self) -> serde_json::Value {
        let counts = self.counts().clone();
        let transports = Transport::ALL.map(|transport| {
            serde_json::json!({
                "transport": transport.name(),
                "counts": counts[transport as usize],
            })
        });
        serde_json::json!({
            "schema_version": 1,
            "uptime_seconds": self.0.started.elapsed().as_secs(),
            "draining": self.draining(),
            "business_limit": self.0.business_limit,
            "map_limit": self.0.map_limit,
            "latency_upper_bounds_ms": BOUNDS_MS,
            "transports": transports,
        })
    }
}

pub(crate) struct Guard {
    reliability: Reliability,
    transport: Transport,
    start: Instant,
    outcome: Outcome,
    _permit: OwnedSemaphorePermit,
}
impl Guard {
    pub(crate) fn finish(mut self, outcome: Outcome) {
        self.outcome = outcome;
    }
}
impl Drop for Guard {
    fn drop(&mut self) {
        let ms = u64::try_from(self.start.elapsed().as_millis()).unwrap_or(u64::MAX);
        self.reliability.counts()[self.transport as usize].finish(self.outcome, ms);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_capacity_ring_fenced_maps_and_drain() {
        let r = Reliability::new(1);
        let a = r.admit(Transport::Operator).unwrap();
        assert!(r.admit(Transport::Passenger).is_none());
        assert!(r.admit(Transport::Grpc).is_none());
        let tile = r.admit(Transport::Maps).unwrap();
        a.finish(Outcome::Success);
        let b = r.admit(Transport::Grpc).unwrap();
        drop(b);
        tile.finish(Outcome::Timeout);
        r.close();
        assert!(r.admit(Transport::Passenger).is_none());
        assert!(r.admit(Transport::Maps).is_none());
        let report = r.snapshot();
        assert_eq!(report["draining"], true);
        assert_eq!(report["transports"][0]["counts"]["success"], 1);
        assert_eq!(report["transports"][1]["counts"]["rejected"], 2);
        assert_eq!(report["transports"][2]["counts"]["cancelled"], 1);
        assert_eq!(report["transports"][3]["counts"]["timeout"], 1);
        for transport in report["transports"].as_array().unwrap() {
            assert_eq!(transport["counts"]["in_flight"], 0);
        }
    }

    #[test]
    fn histogram_boundaries_and_accounting() {
        let mut c = Counts {
            in_flight: 3,
            ..Counts::default()
        };
        c.finish(Outcome::Success, 5);
        c.finish(Outcome::ServerError, 6);
        c.finish(Outcome::ClientError, 30001);
        assert_eq!(c.latency_bins[0], 1);
        assert_eq!(c.latency_bins[1], 1);
        assert_eq!(c.latency_bins[BOUNDS_MS.len()], 1);
        assert_eq!(c.latency_sum_ms, 30012);
        assert_eq!(c.in_flight, 0);
    }
}
