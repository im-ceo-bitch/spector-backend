use spector_core::TenantId;
use spector_fleet::ServiceClass;
use spector_telemetry::Coordinate;
use spector_trip::{rescue::*, *};
use uuid::Uuid;
const NOW: i64 = 1_800_000_000_000;
fn id(v: u128) -> Uuid {
    Uuid::from_u128(v)
}
fn vehicle(n: u128) -> Assignment {
    Assignment {
        session_id: id(n),
        session_revision: 1,
        fleet_id: id(4),
        driver_id: id(n + 1),
        vehicle_id: id(n + 2),
    }
}
struct Case {
    t: Trip,
    c: TripControl,
    f: Vec<Fix>,
    b: Option<Alternative>,
}
impl Case {
    fn new() -> Self {
        let mut t = Trip::new(
            NewTrip {
                id: id(2),
                external_ref: "rr-pilot".into(),
                pickup: Coordinate {
                    lat: 24.7,
                    lon: 46.67,
                },
                dropoff: Coordinate {
                    lat: 24.71,
                    lon: 46.68,
                },
                service_class: ServiceClass::Comfort,
                passenger_count: 1,
                wheelchair_accessible: false,
            },
            NOW - 180000,
        )
        .unwrap();
        t.state = TripState::Accepted;
        t.revision = 3;
        t.assignment = Some(vehicle(10));
        t.updated_at_ms = NOW - 130000;
        let c = TripControl {
            policy_version: RECOVERY_SCHEMA,
            trip_revision: t.revision,
            assignment_attempts: 1,
            request_deadline_ms: NOW + 720000,
            due_at_ms: Some(NOW + 1070000),
            review_reason: None,
            review_since_ms: None,
        };
        let scope = Scope {
            tenant: TenantId::new(id(1)).unwrap(),
            trip_id: t.request.id,
            revision: t.revision,
            assignment: vehicle(10),
            graph: [1; 32],
        };
        let f = (0..5)
            .map(|i| Fix {
                scope,
                at_ms: NOW - 120000 + i * 30000,
                accuracy_m: 10,
                remaining_m: 2000,
                eta_s: 420,
                road: Road::Clear,
                reliable_match: true,
            })
            .collect();
        let b = Some(Alternative {
            scope,
            vehicle: vehicle(20),
            at_ms: NOW,
            eta_s: 120,
        });
        Self { t, c, f, b }
    }
    fn run(&self) -> Result<Advice, TripError> {
        assess(
            TenantId::new(id(1)).unwrap(),
            [1; 32],
            &self.t,
            &self.c,
            NOW,
            &self.f,
            self.b,
        )
    }
    fn expect(&self, a: Advice) {
        assert_eq!(self.run().unwrap(), a)
    }
}
#[test]
fn stalled_before_deadline() {
    let mut x = Case::new();
    let original = x.t.clone();
    assert!(due_decision(&x.t, &x.c, NOW).unwrap().is_none());
    x.expect(Advice::ReviewAlternative {
        session_id: id(20),
        net_gain_s: 240,
    });
    assert_eq!(original, x.t);
    x.b = None;
    x.expect(Advice::CheckDriver);
}
#[test]
fn net_saving_boundary() {
    let mut x = Case::new();
    x.b.as_mut().unwrap().eta_s = 240;
    x.expect(Advice::ReviewAlternative {
        session_id: id(20),
        net_gain_s: 120,
    });
    x.b.as_mut().unwrap().eta_s = 241;
    x.expect(Advice::CheckDriver);
}
#[test]
fn excludes_traffic_and_unknown() {
    let mut x = Case::new();
    x.f[2].road = Road::Unknown;
    x.expect(Advice::CheckTraffic);
    x.f[1].road = Road::Congested;
    x.expect(Advice::TrafficDelay);
}
#[test]
fn fixes_are_not_poll_ticks() {
    let mut x = Case::new();
    x.f[1].at_ms = x.f[0].at_ms;
    assert!(x.run().is_err());
    x.f.remove(1);
    x.expect(Advice::RefreshTracking);
    x.f.clear();
    x.expect(Advice::InsufficientHistory)
}
#[test]
fn rejects_mixed_sources() {
    for i in 0..6 {
        let mut x = Case::new();
        let s = &mut x.f[2].scope;
        match i {
            0 => s.tenant = TenantId::new(id(80)).unwrap(),
            1 => s.trip_id = id(66),
            2 => s.revision += 1,
            3 => s.assignment = vehicle(90),
            4 => s.graph = [2; 32],
            _ => x.b.as_mut().unwrap().scope.revision -= 1,
        }
        assert!(matches!(x.run(), Err(TripError::Conflict)));
    }
}
#[test]
fn freshness_and_accuracy() {
    let mut x = Case::new();
    x.f[4].at_ms += 1;
    assert!(x.run().is_err());
    x.f.pop();
    x.expect(Advice::RefreshTracking);
    let mut x = Case::new();
    x.f[2].accuracy_m = 26;
    x.expect(Advice::RefreshTracking);
    x.f[2].accuracy_m = 5;
    x.f[2].reliable_match = false;
    x.expect(Advice::RefreshTracking);
}
#[test]
fn short_window_and_old_fix() {
    let mut x = Case::new();
    x.f[0].at_ms += 1;
    x.expect(Advice::InsufficientHistory);
    x.f[0].at_ms = NOW - 130001;
    assert!(x.run().is_err());
}
#[test]
fn driver_movement_or_detour() {
    let mut x = Case::new();
    x.f[4].remaining_m -= 40;
    x.expect(Advice::Progress);
    x.f[4].remaining_m = 2100;
    x.expect(Advice::ChangingApproach);
    x.f[4].remaining_m = 100;
    x.expect(Advice::NearPickup)
}
#[test]
fn no_release_at_limit() {
    let mut x = Case::new();
    x.c.assignment_attempts = MAX_ASSIGNMENT_ATTEMPTS;
    x.expect(Advice::CheckDriver);
    x.c.assignment_attempts = 1;
    x.c.request_deadline_ms = NOW + 60000;
    x.expect(Advice::CheckDriver);
}
#[test]
fn no_second_lifecycle() {
    let mut x = Case::new();
    x.c.due_at_ms = Some(NOW);
    x.expect(Advice::ExistingReview);
    x.c.due_at_ms = None;
    for s in [
        TripState::Requested,
        TripState::Assigned,
        TripState::Arrived,
        TripState::InProgress,
        TripState::Completed,
        TripState::Aborted,
        TripState::Cancelled,
    ] {
        x.t.state = s;
        x.expect(Advice::NotAccepted)
    }
}
#[test]
fn ineligible_backups() {
    for i in 0..5 {
        let mut x = Case::new();
        let b = x.b.as_mut().unwrap();
        match i {
            0 => b.at_ms -= 15001,
            1 => b.at_ms += 1,
            2 => b.vehicle.driver_id = id(11),
            3 => b.vehicle.vehicle_id = id(12),
            _ => b.vehicle.session_id = id(10),
        }
        x.expect(Advice::CheckDriver)
    }
}
#[test]
fn stale_seconds_reduce_advantage() {
    let mut x = Case::new();
    x.b.as_mut().unwrap().eta_s = 240;
    for f in &mut x.f {
        f.at_ms -= 1;
    }
    x.expect(Advice::CheckDriver);
}
#[test]
fn old_noise_outside_window_is_ignored() {
    let mut x = Case::new();
    let mut old = x.f[0];
    old.at_ms -= 5000;
    old.reliable_match = false;
    x.f.insert(0, old);
    x.expect(Advice::ReviewAlternative {
        session_id: id(20),
        net_gain_s: 240,
    });
}
#[test]
fn approaching_eta_and_missing_tracking() {
    let mut x = Case::new();
    x.f[4].eta_s = 360;
    x.expect(Advice::ChangingApproach);
    x.f[4].eta_s = 0;
    x.expect(Advice::RefreshTracking);
}

#[test]
fn a_single_bad_eta_cannot_create_a_switch() {
    let mut x = Case::new();
    x.f[4].eta_s = 900;
    x.expect(Advice::ChangingApproach);
    x.f[4].eta_s = 465;
    x.b.as_mut().unwrap().eta_s = 241;
    x.expect(Advice::CheckDriver);
}

#[test]
fn pickup_perimeter_accounts_for_noise_and_recent_near_fixes() {
    let mut x = Case::new();
    for fix in &mut x.f {
        fix.remaining_m = 126;
        fix.accuracy_m = 25;
    }
    x.f[3].remaining_m = 125;
    x.expect(Advice::NearPickup);
    x.f[3].remaining_m = 126;
    x.expect(Advice::ReviewAlternative {
        session_id: id(20),
        net_gain_s: 240,
    });
}

#[test]
fn reassign_cannot_spend_expired_or_exhausted_budget_on_either_path() {
    let mut x = Case::new();
    let cmd = RecoveryCommand {
        command_id: id(500),
        expected_revision: x.t.revision,
        resolution: OperatorResolution::Reassign,
        expected_session_id: Some(vehicle(10).session_id),
        passenger_not_onboard: true,
        evidence_ref: "rr-authorized".into(),
    };
    let (_, action) = cmd.resolve(&x.t, &x.c, NOW).unwrap();
    for (attempts, deadline) in [(3, NOW + 1), (0, NOW + 1), (1, NOW), (2, NOW - 1)] {
        x.c.assignment_attempts = attempts;
        x.c.request_deadline_ms = deadline;
        assert!(cmd.resolve(&x.t, &x.c, NOW).is_err());
        assert!(x.c.guard(&x.t, &action.transition, NOW).is_err());
        x.c.guard(
            &x.t,
            &Action::Release {
                reason: ReleaseReason::DriverUnavailable,
            },
            NOW,
        )
        .unwrap();
    }
}
