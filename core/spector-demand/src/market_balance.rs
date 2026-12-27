//! CORE-07.1 trusted, tenant-scoped market evidence. No price or dispatch mutation.
use super::*;
use spector_fleet::Candidate;

pub const MARKET_BALANCE_CAPABILITY: &str = "market_balance_rest_v1";
pub const MARKET_BALANCE_SCHEMA: u32 = 1;
pub const PICKUP_HORIZONS_SECONDS: [u32; 4] = [300, 600, 900, 1800];
pub const MAX_BALANCE_PENDING: usize = 32;
pub const MAX_BALANCE_VEHICLES: usize = 128;
pub const MAX_BALANCE_CELLS: usize = 512;

/// Private projection of the canonical requested trip. Never serialized publicly.
#[derive(Debug, Clone, PartialEq)]
pub struct PendingPickup {
    pub id: String,
    pub revision: i64,
    pub zone_index: usize,
    pub created_at_ms: i64,
    pub pickup: Coordinate,
    pub dropoff: Coordinate,
    pub passenger_count: u8,
    pub wheelchair_accessible: bool,
    pub request_deadline_ms: i64,
    pub assignment_attempts: i64,
    pub previously_offered_driver_ids: Vec<String>,
}
impl PendingPickup {
    pub fn open(&self, now: i64) -> bool {
        self.created_at_ms <= now && self.request_deadline_ms > now && self.assignment_attempts < 3
    }
    pub fn eligible(&self, c: &Candidate) -> bool {
        c.passenger_seats >= self.passenger_count
            && (!self.wheelchair_accessible || c.wheelchair_accessible)
            && !self
                .previously_offered_driver_ids
                .contains(&c.driver_id.to_string())
    }
}

#[derive(Debug, Clone)]
pub struct MarketBalanceInput {
    pub as_of_ms: i64,
    pub policy: PositioningPolicy,
    pub supply: Vec<ZoneSupply>,
    /// None denotes censored census or too many open requests. Never an empty census.
    /// Includes all open requests in nonprotected policy zones when Some.
    pub open_pickups: Option<Vec<PendingPickup>>,
    /// Open counts by zone may remain known when exact pickups are over the solver cap.
    pub open_counts: Option<Vec<u32>>,
    /// Observed canonical creates in trailing 5, 15 and 30 minutes.
    /// No rate extrapolation and no coverage claim about street hails.
    pub recent_online_arrivals: Option<Vec<[u32; 3]>>,
}
impl MarketBalanceInput {
    /// Compare all route-relevant evidence, not just the selected cars or the row counts.
    pub fn unchanged(&self, newer: &Self) -> bool {
        fn same_candidate(a: &Candidate, b: &Candidate) -> bool {
            a.session_id == b.session_id
                && a.session_revision == b.session_revision
                && a.vehicle_id == b.vehicle_id
                && a.driver_id == b.driver_id
                && a.fleet_id == b.fleet_id
                && a.provider_kind == b.provider_kind
                && a.service_class == b.service_class
                && a.passenger_seats == b.passenger_seats
                && a.wheelchair_accessible == b.wheelchair_accessible
                && a.coordinate == b.coordinate
                && a.fix_recorded_at_ms == b.fix_recorded_at_ms
                && a.accuracy_m == b.accuracy_m
                && a.lease_until_ms == b.lease_until_ms
        }
        self.policy == newer.policy
            && self.open_pickups == newer.open_pickups
            && self.open_counts == newer.open_counts
            && self.recent_online_arrivals == newer.recent_online_arrivals
            && self.supply.len() == newer.supply.len()
            && self.supply.iter().zip(&newer.supply).all(|(a, b)| {
                a.censored == b.censored
                    && a.protected == b.protected
                    && a.pending_requests == b.pending_requests
                    && a.candidates.len() == b.candidates.len()
                    && a.candidates
                        .iter()
                        .zip(&b.candidates)
                        .all(|(a, b)| same_candidate(a, b))
            })
    }
}
