use spector_fleet::ServiceClass;
use spector_telemetry::Coordinate;
use spector_trip::*;
use uuid::Uuid;
fn id(n: u128) -> Uuid {
    Uuid::from_u128(n)
}
fn request() -> NewTrip {
    NewTrip {
        id: id(1),
        external_ref: "riyadh-01".into(),
        pickup: Coordinate {
            lon: 46.67,
            lat: 24.7,
        },
        dropoff: Coordinate {
            lon: 46.68,
            lat: 24.71,
        },
        service_class: ServiceClass::Comfort,
        passenger_count: 2,
        wheelchair_accessible: false,
    }
}
fn supply() -> Assignment {
    Assignment {
        session_id: id(2),
        session_revision: 7,
        fleet_id: id(3),
        driver_id: id(4),
        vehicle_id: id(5),
    }
}
fn cmd(revision: i64, action: Action) -> Command {
    Command {
        command_id: id(revision as u128 + 100),
        expected_revision: revision,
        transition: action,
    }
}
fn assign() -> Action {
    Action::Assign {
        session_id: id(2),
        expected_session_revision: 7,
        max_pickup_distance_m: 1000.,
    }
}
fn transition(trip: Trip, action: Action) -> Trip {
    let a = if matches!(action, Action::Assign { .. }) {
        Some(supply())
    } else {
        None
    };
    trip.transition(&cmd(trip.revision, action), trip.updated_at_ms + 1, a)
        .unwrap()
}
#[test]
fn deterministic_happy_path_and_terminal_history() {
    let mut t = Trip::new(request(), 1000).unwrap();
    for (a, s) in [
        (assign(), TripState::Assigned),
        (Action::Accept, TripState::Accepted),
        (Action::Arrive, TripState::Arrived),
        (Action::Start, TripState::InProgress),
        (Action::Complete, TripState::Completed),
    ] {
        t = transition(t, a);
        assert_eq!(t.state, s);
    }
    assert_eq!(t.revision, 6);
    assert_eq!(t.assignment, Some(supply()));
    assert!(!t.state.active_claim() && t.state.terminal());
    assert!(matches!(
        t.transition(&cmd(6, Action::Complete), 1010, None),
        Err(TripError::IllegalTransition)
    ));
}
#[test]
fn no_skipped_states_stale_revision_or_injected_assignment() {
    let t = Trip::new(request(), 1000).unwrap();
    assert!(matches!(
        t.transition(&cmd(1, Action::Start), 1001, None),
        Err(TripError::IllegalTransition)
    ));
    assert!(matches!(
        t.transition(&cmd(2, assign()), 1001, Some(supply())),
        Err(TripError::Conflict)
    ));
    assert!(matches!(
        t.transition(&cmd(1, assign()), 1001, None),
        Err(TripError::SupplyUnavailable)
    ));
    let mut s = supply();
    s.session_revision = 8;
    assert!(matches!(
        t.transition(&cmd(1, assign()), 1001, Some(s)),
        Err(TripError::Conflict)
    ));
    assert!(matches!(
        t.transition(&cmd(1, assign()), 999, Some(supply())),
        Err(TripError::Unavailable)
    ));
}
#[test]
fn reassign_cancel_abort_preserve_distinct_terminal_semantics() {
    let t = transition(Trip::new(request(), 1000).unwrap(), assign());
    let released = transition(
        t.clone(),
        Action::Release {
            reason: ReleaseReason::DriverDeclined,
        },
    );
    assert_eq!(released.state, TripState::Requested);
    assert_eq!(released.assignment, None);
    let cancelled = transition(
        released,
        Action::Cancel {
            reason: CancellationReason::NoSupply,
        },
    );
    assert_eq!(
        cancelled.terminal_reason,
        Some(CancellationReason::NoSupply)
    );
    assert_eq!(cancelled.assignment, None);
    let t = transition(
        transition(transition(t, Action::Accept), Action::Arrive),
        Action::Start,
    );
    assert!(matches!(
        t.transition(
            &cmd(
                t.revision,
                Action::Cancel {
                    reason: CancellationReason::RiderCancelled
                }
            ),
            2000,
            None
        ),
        Err(TripError::IllegalTransition)
    ));
    let t = transition(
        t,
        Action::Abort {
            reason: CancellationReason::ServiceInterrupted,
        },
    );
    assert_eq!(t.state, TripState::Aborted);
    assert_eq!(t.assignment, Some(supply()));
}
#[test]
fn invalid_input_and_assignment_radius_fail_closed() {
    let mut r = request();
    r.pickup.lat = 51.;
    assert!(r.validate().is_err());
    r = request();
    r.passenger_count = 0;
    assert!(r.validate().is_err());
    r = request();
    r.external_ref = "a b".into();
    assert!(r.validate().is_err());
    assert!(cmd(
        1,
        Action::Assign {
            session_id: id(2),
            expected_session_revision: 1,
            max_pickup_distance_m: f64::NAN
        }
    )
    .validate()
    .is_err());
    assert!(cmd(
        1,
        Action::Assign {
            session_id: id(2),
            expected_session_revision: 0,
            max_pickup_distance_m: 10.
        }
    )
    .validate()
    .is_err());
}

#[test]
fn reproducible_logical_clock_without_network_or_wall_clock() {
    fn run(seed: u128) -> Vec<Trip> {
        let mut r = request();
        r.id = id(seed + 1000);
        r.external_ref = format!("fixture-{seed}");
        let mut trace = vec![Trip::new(r, 1000).unwrap()];
        for action in [
            assign(),
            Action::Accept,
            Action::Arrive,
            Action::Start,
            Action::Complete,
        ] {
            trace.push(transition(trace.last().unwrap().clone(), action));
        }
        trace
    }
    for seed in 1..=1000 {
        let a = run(seed);
        assert_eq!(a, run(seed));
        assert_eq!(a.last().unwrap().updated_at_ms, 1005);
        assert_eq!(a.last().unwrap().state, TripState::Completed);
    }
}
