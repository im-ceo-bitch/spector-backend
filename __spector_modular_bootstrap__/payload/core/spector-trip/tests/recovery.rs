use spector_fleet::ServiceClass;
use spector_telemetry::Coordinate;
use spector_trip::*;
use uuid::Uuid;

const NOW: i64 = 1_800_000_000_000;
fn trip(state: TripState) -> Trip {
    let mut t = Trip::new(
        NewTrip {
            id: Uuid::new_v4(),
            external_ref: "synthetic".into(),
            pickup: Coordinate {
                lon: 46.67,
                lat: 24.7,
            },
            dropoff: Coordinate {
                lon: 46.68,
                lat: 24.71,
            },
            service_class: ServiceClass::Comfort,
            passenger_count: 1,
            wheelchair_accessible: false,
        },
        NOW - 1000,
    )
    .unwrap();
    t.state = state;
    if state.active_claim() {
        t.assignment = Some(Assignment {
            session_id: Uuid::new_v4(),
            session_revision: 1,
            fleet_id: Uuid::new_v4(),
            driver_id: Uuid::new_v4(),
            vehicle_id: Uuid::new_v4(),
        });
        t.revision = 2;
    }
    t
}
fn control(t: &Trip, due: i64, attempts: i64) -> TripControl {
    TripControl {
        policy_version: RECOVERY_SCHEMA,
        trip_revision: t.revision,
        assignment_attempts: attempts,
        request_deadline_ms: NOW + 10000,
        due_at_ms: Some(due),
        review_reason: None,
        review_since_ms: None,
    }
}
#[test]
fn offer_timeout_half_open_and_retry_budget() {
    let t = trip(TripState::Assigned);
    let mut c = control(&t, NOW, 1);
    assert!(due_decision(&t, &c, NOW - 1).unwrap().is_none());
    assert!(c.guard(&t, &Action::Accept, NOW - 1).is_ok());
    assert!(c.guard(&t, &Action::Accept, NOW).is_err());
    assert_eq!(
        due_decision(&t, &c, NOW).unwrap(),
        Some(RecoveryDecision::Transition {
            kind: RecoveryKind::OfferTimeout,
            action: Action::Release {
                reason: ReleaseReason::DriverUnavailable
            }
        })
    );
    c.assignment_attempts = 3;
    assert_eq!(
        due_decision(&t, &c, NOW).unwrap(),
        Some(RecoveryDecision::Transition {
            kind: RecoveryKind::AttemptsExhausted,
            action: Action::Cancel {
                reason: CancellationReason::NoSupply
            }
        })
    );
}
#[test]
fn request_expiry_fail_closed() {
    let t = trip(TripState::Requested);
    let mut c = control(&t, NOW, 0);
    c.request_deadline_ms = NOW;
    assert_eq!(
        due_decision(&t, &c, NOW).unwrap(),
        Some(RecoveryDecision::Transition {
            kind: RecoveryKind::RequestExpired,
            action: Action::Cancel {
                reason: CancellationReason::NoSupply
            }
        })
    );
    assert!(c
        .guard(
            &t,
            &Action::Assign {
                session_id: Uuid::new_v4(),
                expected_session_revision: 1,
                max_pickup_distance_m: 100.
            },
            NOW
        )
        .is_err());
    c.trip_revision += 1;
    assert!(due_decision(&t, &c, NOW).is_err());
}
#[test]
fn never_automatically_releases_acknowledged_or_in_progress() {
    for (state, reason, kind) in [
        (
            TripState::Accepted,
            ReviewReason::PickupDelay,
            RecoveryKind::PickupReview,
        ),
        (
            TripState::Arrived,
            ReviewReason::NoShow,
            RecoveryKind::NoShowReview,
        ),
        (
            TripState::InProgress,
            ReviewReason::LongRide,
            RecoveryKind::LongRideReview,
        ),
    ] {
        let t = trip(state);
        let c = control(&t, NOW, 1);
        assert_eq!(
            due_decision(&t, &c, NOW).unwrap(),
            Some(RecoveryDecision::Review { kind, reason })
        );
    }
}
#[test]
fn no_show_requires_expiry_attestation_and_current_assignment() {
    let t = trip(TripState::Arrived);
    let c = control(&t, NOW, 1);
    let mut cmd = RecoveryCommand {
        command_id: Uuid::new_v4(),
        expected_revision: t.revision,
        resolution: OperatorResolution::ConfirmNoShow,
        expected_session_id: t.assignment.map(|a| a.session_id),
        passenger_not_onboard: true,
        evidence_ref: "operator-case-123".into(),
    };
    assert!(cmd.resolve(&t, &c, NOW - 1).is_err());
    assert_eq!(
        cmd.resolve(&t, &c, NOW).unwrap().0,
        RecoveryKind::OperatorNoShow
    );
    cmd.passenger_not_onboard = false;
    assert!(cmd.resolve(&t, &c, NOW).is_err());
    cmd.passenger_not_onboard = true;
    cmd.expected_session_id = Some(Uuid::new_v4());
    assert!(cmd.resolve(&t, &c, NOW).is_err());
    let active = trip(TripState::InProgress);
    let c = control(&active, NOW, 1);
    cmd.expected_revision = active.revision;
    cmd.expected_session_id = active.assignment.map(|a| a.session_id);
    cmd.resolution = OperatorResolution::Reassign;
    assert!(cmd.resolve(&active, &c, NOW).is_err());
}
