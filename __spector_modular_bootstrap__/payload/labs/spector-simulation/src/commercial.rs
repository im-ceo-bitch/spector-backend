//! LAB-06: synthetic horizon accrual, deliberately separate from legacy
//! projected full-trip economics. All money is integer SAR halalas.
use crate::{model::hex, Leg, Scenario, SimulationError};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use spector_pricing::{Breakdown, Tariff};

pub const COMMERCIAL_VERSION: u32 = 1;
const MAX_RATE: u32 = 100_000;
const MAX_SAFE: u128 = 9_007_199_254_740_991;
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommercialPlan {
    pub version: u32,
    pub distance_per_km_halalas: u32,
    pub busy_per_hour_halalas: u32,
    pub fleet_per_hour_halalas: u32,
    pub platform_per_completed_halalas: u32,
    pub low_cost_bps: u32,
    pub high_cost_bps: u32,
}
impl Default for CommercialPlan {
    fn default() -> Self {
        Self {
            version: 1,
            distance_per_km_halalas: 65,
            busy_per_hour_halalas: 1800,
            fleet_per_hour_halalas: 400,
            platform_per_completed_halalas: 50,
            low_cost_bps: 8000,
            high_cost_bps: 12000,
        }
    }
}
impl CommercialPlan {
    pub fn validate(&self) -> Result<(), SimulationError> {
        if self.version != COMMERCIAL_VERSION
            || [
                self.distance_per_km_halalas,
                self.busy_per_hour_halalas,
                self.fleet_per_hour_halalas,
                self.platform_per_completed_halalas,
            ]
            .iter()
            .any(|&v| v > MAX_RATE)
            || !(5000..=10000).contains(&self.low_cost_bps)
            || !(10000..=20000).contains(&self.high_cost_bps)
        {
            return Err(SimulationError::Invalid(
                "invalid commercial cost assumptions",
            ));
        }
        Ok(())
    }
}
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Revenue {
    pub gross_halalas: u64,
    pub net_halalas: u64,
    pub vat_halalas: u64,
    pub supplier_halalas: u64,
    pub platform_halalas: u64,
}
impl From<&Breakdown> for Revenue {
    fn from(f: &Breakdown) -> Self {
        Self {
            gross_halalas: f.total_halalas,
            net_halalas: f.net_halalas,
            vat_halalas: f.vat_halalas,
            supplier_halalas: f.indicative_supplier_halalas,
            platform_halalas: f.indicative_platform_halalas,
        }
    }
}
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HorizonLedger {
    pub completed: u64,
    pub empty_meters: u64,
    pub occupied_meters: u64,
    pub busy_seconds: u64,
    pub occupied_seconds: u64,
    pub fleet_seconds: u64,
    pub revenue: Revenue,
}
fn checked_add(dest: &mut u64, n: u64) -> Result<(), SimulationError> {
    *dest = dest.checked_add(n).ok_or(SimulationError::Internal)?;
    Ok(())
}
impl HorizonLedger {
    // Uniform progress over the scheduled segment, floor to whole metre.
    // Called exactly once on departure, including legs unfinished at horizon.
    pub(crate) fn movement(
        &mut self,
        leg: Leg,
        at: u32,
        horizon: u32,
        occupied: bool,
    ) -> Result<(), SimulationError> {
        if leg.seconds == 0 {
            return Err(SimulationError::Internal);
        }
        let secs = u64::from(horizon.saturating_sub(at).min(leg.seconds));
        let metres = u64::from(leg.meters) * secs / u64::from(leg.seconds);
        if occupied {
            checked_add(&mut self.occupied_meters, metres)?;
            checked_add(&mut self.occupied_seconds, secs)?;
        } else {
            checked_add(&mut self.empty_meters, metres)?;
        }
        Ok(())
    }
    pub(crate) fn complete(&mut self, f: Revenue) -> Result<(), SimulationError> {
        checked_add(&mut self.completed, 1)?;
        for (dest, n) in [
            (&mut self.revenue.gross_halalas, f.gross_halalas),
            (&mut self.revenue.net_halalas, f.net_halalas),
            (&mut self.revenue.vat_halalas, f.vat_halalas),
            (&mut self.revenue.supplier_halalas, f.supplier_halalas),
            (&mut self.revenue.platform_halalas, f.platform_halalas),
        ] {
            checked_add(dest, n)?;
        }
        Ok(())
    }
    pub(crate) fn finish(
        &mut self,
        s: &Scenario,
        busy: u64,
        completed: u64,
    ) -> Result<(), SimulationError> {
        self.busy_seconds = busy;
        self.fleet_seconds = u64::from(s.fleet_size()) * u64::from(s.horizon());
        if self.completed != completed {
            return Err(SimulationError::Internal);
        }
        self.validate()
    }
    fn validate(&self) -> Result<(), SimulationError> {
        if self.fleet_seconds == 0
            || self.occupied_seconds > self.busy_seconds
            || self.busy_seconds > self.fleet_seconds
            || (self.completed == 0 && self.revenue.gross_halalas != 0)
            || self
                .revenue
                .net_halalas
                .checked_add(self.revenue.vat_halalas)
                != Some(self.revenue.gross_halalas)
            || self
                .revenue
                .supplier_halalas
                .checked_add(self.revenue.platform_halalas)
                != Some(self.revenue.net_halalas)
        {
            return Err(SimulationError::Internal);
        }
        for n in [
            self.completed,
            self.empty_meters,
            self.occupied_meters,
            self.busy_seconds,
            self.occupied_seconds,
            self.fleet_seconds,
            self.revenue.gross_halalas,
        ] {
            bounded(u128::from(n))?;
        }
        Ok(())
    }
}
fn bounded(n: u128) -> Result<u64, SimulationError> {
    if n > MAX_SAFE {
        return Err(SimulationError::Invalid(
            "commercial amount exceeds exact JSON range",
        ));
    }
    Ok(n as u64)
}
fn cost(n: u64, r: u32, den: u64, bps: u32) -> Result<u64, SimulationError> {
    // Single rounding per category on the aggregate, after cost multiplier.
    let den = u128::from(den) * 10000;
    bounded((u128::from(n) * u128::from(r) * u128::from(bps) + den / 2) / den)
}
fn ratio(n: u64, d: u64, scale: u64) -> Option<u64> {
    if d == 0 {
        None
    } else {
        Some((u128::from(n) * u128::from(scale) / u128::from(d)) as u64)
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CostCase {
    pub cost_bps: u32,
    pub distance_halalas: u64,
    pub busy_halalas: u64,
    pub fleet_halalas: u64,
    pub platform_cost_halalas: u64,
    pub supplier_contribution_halalas: i64,
    pub platform_contribution_halalas: i64,
    pub combined_contribution_halalas: i64,
}
fn revalue(l: &HorizonLedger, p: &CommercialPlan, bps: u32) -> Result<CostCase, SimulationError> {
    let distance_halalas = cost(
        l.empty_meters
            .checked_add(l.occupied_meters)
            .ok_or(SimulationError::Internal)?,
        p.distance_per_km_halalas,
        1000,
        bps,
    )?;
    let busy_halalas = cost(l.busy_seconds, p.busy_per_hour_halalas, 3600, bps)?;
    let fleet_halalas = cost(l.fleet_seconds, p.fleet_per_hour_halalas, 3600, bps)?;
    let platform_cost_halalas = cost(l.completed, p.platform_per_completed_halalas, 1, bps)?;
    let total = bounded(
        u128::from(distance_halalas)
            + u128::from(busy_halalas)
            + u128::from(fleet_halalas)
            + u128::from(platform_cost_halalas),
    )?;
    let supplier_contribution_halalas =
        l.revenue.supplier_halalas as i64 - (total - platform_cost_halalas) as i64;
    let platform_contribution_halalas =
        l.revenue.platform_halalas as i64 - platform_cost_halalas as i64;
    Ok(CostCase {
        cost_bps: bps,
        distance_halalas,
        busy_halalas,
        fleet_halalas,
        platform_cost_halalas,
        supplier_contribution_halalas,
        platform_contribution_halalas,
        combined_contribution_halalas: supplier_contribution_halalas
            + platform_contribution_halalas,
    })
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CommercialPolicy {
    pub ledger: HorizonLedger,
    pub empty_share_bps: Option<u64>,
    pub utilization_bps: Option<u64>,
    pub occupied_share_bps: Option<u64>,
    pub gross_per_completed_halalas: Option<u64>,
    /// Three conditional revaluations of the same workload: low/base/high costs.
    pub cases: [CostCase; 3],
}
impl CommercialPolicy {
    pub fn value(l: &HorizonLedger, p: &CommercialPlan) -> Result<Self, SimulationError> {
        p.validate()?;
        l.validate()?;
        Ok(Self {
            ledger: l.clone(),
            empty_share_bps: ratio(
                l.empty_meters,
                l.empty_meters
                    .checked_add(l.occupied_meters)
                    .ok_or(SimulationError::Internal)?,
                10000,
            ),
            utilization_bps: ratio(l.busy_seconds, l.fleet_seconds, 10000),
            occupied_share_bps: ratio(l.occupied_seconds, l.fleet_seconds, 10000),
            gross_per_completed_halalas: ratio(l.revenue.gross_halalas, l.completed, 1),
            cases: [
                revalue(l, p, p.low_cost_bps)?,
                revalue(l, p, 10000)?,
                revalue(l, p, p.high_cost_bps)?,
            ],
        })
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CommercialPair {
    pub baseline: CommercialPolicy,
    pub spector: CommercialPolicy,
}
impl CommercialPair {
    pub fn value(
        a: &HorizonLedger,
        b: &HorizonLedger,
        p: &CommercialPlan,
    ) -> Result<Self, SimulationError> {
        Ok(Self {
            baseline: CommercialPolicy::value(a, p)?,
            spector: CommercialPolicy::value(b, p)?,
        })
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CommercialSnapshot {
    pub version: u32,
    pub currency: &'static str,
    pub basis: &'static str,
    pub synthetic: bool,
    pub plan: CommercialPlan,
    pub plan_sha256: String,
    pub tariff: Tariff,
    pub tariff_sha256: String,
}
fn digest(v: &impl Serialize) -> Result<String, SimulationError> {
    Ok(hex(Sha256::digest(
        serde_json::to_vec(v).map_err(|_| SimulationError::Internal)?,
    )))
}
impl CommercialSnapshot {
    pub fn new(s: &Scenario, p: &CommercialPlan) -> Result<Self, SimulationError> {
        p.validate()?;
        Ok(Self {
            version: COMMERCIAL_VERSION,
            currency: "SAR",
            basis: "synthetic_horizon_completion_v1",
            synthetic: true,
            plan: p.clone(),
            plan_sha256: digest(p)?,
            tariff: s.tariff.clone(),
            tariff_sha256: digest(&s.tariff)?,
        })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn horizon_movement_and_completion_accounting() {
        let mut l = HorizonLedger {
            fleet_seconds: 3600,
            busy_seconds: 1800,
            ..Default::default()
        };
        l.movement(
            Leg {
                meters: 1001,
                seconds: 100,
            },
            50,
            100,
            false,
        )
        .unwrap();
        l.movement(
            Leg {
                meters: 2000,
                seconds: 100,
            },
            80,
            100,
            true,
        )
        .unwrap();
        l.complete(Revenue {
            gross_halalas: 1150,
            net_halalas: 1000,
            vat_halalas: 150,
            supplier_halalas: 800,
            platform_halalas: 200,
        })
        .unwrap();
        assert_eq!(
            (l.empty_meters, l.occupied_meters, l.occupied_seconds),
            (500, 400, 20)
        );
        let p = CommercialPlan {
            distance_per_km_halalas: 100,
            busy_per_hour_halalas: 200,
            fleet_per_hour_halalas: 400,
            platform_per_completed_halalas: 50,
            ..Default::default()
        };
        let r = CommercialPolicy::value(&l, &p).unwrap();
        let c = &r.cases[1];
        assert_eq!(
            (
                c.distance_halalas,
                c.busy_halalas,
                c.fleet_halalas,
                c.platform_cost_halalas
            ),
            (90, 100, 400, 50)
        );
        assert_eq!(
            (
                c.supplier_contribution_halalas,
                c.platform_contribution_halalas,
                c.combined_contribution_halalas
            ),
            (210, 150, 360)
        );
        assert!(
            r.cases[0].combined_contribution_halalas >= 360
                && r.cases[2].combined_contribution_halalas <= 360
        );
    }
    #[test]
    fn no_completed_trips_still_cost_money() {
        let l = HorizonLedger {
            fleet_seconds: 3600,
            ..Default::default()
        };
        let v = CommercialPolicy::value(&l, &CommercialPlan::default()).unwrap();
        assert_eq!(v.gross_per_completed_halalas, None);
        assert_eq!(v.empty_share_bps, None);
        assert_eq!(v.cases[1].combined_contribution_halalas, -400);
        let p = CommercialPlan {
            high_cost_bps: 9999,
            ..Default::default()
        };
        assert!(p.validate().is_err());
    }
}
