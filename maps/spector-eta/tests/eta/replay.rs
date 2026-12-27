//! Synthetic eastbound arrival on way 100. Exercise the real probe aggregation,
//! directed routing and publication decision together. No field observations.
use super::*;
use spector_eta::accuracy::{compare, Arrival, Prediction};
use spector_eta::live::{Decision, Leg, Scope, Update};
use spector_routing::model::JourneyPriority;

const PICKUP: f64 = 46.67095;

fn replay(sustained: bool) -> Result<(Vec<Prediction>, Vec<Prediction>)> {
    let (g, e) = prepared()?;
    let scope = Scope {
        tenant_id: Uuid::from_u128(1),
        trip_id: Uuid::from_u128(2),
        assignment_id: Uuid::from_u128(3),
        vehicle_id: Uuid::from_u128(4),
        trip_revision: 1,
        route_revision: 1,
        started_at_ms: NOW - 1_000,
        leg: Leg::Pickup,
    };
    let stops = DirectedStops {
        pickup: eastbound(&g, 100, PICKUP),
        priority: JourneyPriority::PickupFirst,
        ..stops(&g)
    };
    let mut session = e.live_session(scope, request(&e, PICKUP, 46.6718), stops)?;

    // Three probes travel ~45 m in 20 s. At t=8 s four slower probes
    // (~15 m in 20 s) tip the median. At t=12 s two more normal probes
    // restore the original majority in the transient case only.
    let mut probes = Vec::new();
    for (end_s, count, to) in [(-1, 3, 46.67065), (7, 4, 46.67035), (11, 2, 46.67065)] {
        if sustained && end_s == 11 {
            break;
        }
        for _ in 0..count {
            let id = Uuid::new_v4();
            let end = NOW + end_s * 1000;
            probes.push(record(id, end - 20_000, 46.6702));
            probes.push(record(id, end, to));
        }
    }

    let mut raw = Vec::new();
    let mut passenger = Vec::new();
    for tick in 0..10 {
        let fix_ms = NOW + tick * 4_000;
        let now_ms = fix_ms + 100;
        let available = probes
            .iter()
            .filter(|r| r.received_at_ms <= now_ms)
            .cloned()
            .collect();
        let snapshot = g.build(TenantId::new(scope.tenant_id)?, now_ms, available)?;
        assert_eq!(snapshot.meta().observed_edges, 1);
        let generation = SnapshotSlice {
            meta: snapshot.meta().clone(),
            observations: snapshot.observations().clone(),
        };

        // Travel at 90 microdegrees per tick, with ~1 m GPS scatter.
        // In the sustained case the next fix advances at a third of that rate.
        let offset = if sustained && tick == 3 {
            210
        } else {
            90 * tick + [0, 10, 0, -10][tick as usize % 4]
        };
        let lon = 46.67005 + offset as f64 * 1e-6;
        let loc = Location::at(record(scope.vehicle_id, fix_ms, lon), now_ms);
        let result = session.update(
            &e,
            Update {
                scope,
                now_ms,
                location: &loc,
                driver: MatchedDriver {
                    point: eastbound(&g, 100, lon),
                    ..driver(&g, &loc)
                },
                generation: Some(generation),
            },
            |_, _| true,
        )?;
        let forecast = Prediction {
            assignment_id: scope.assignment_id,
            leg: scope.leg,
            evaluated_at_ms: now_ms,
            latest_input_at_ms: now_ms,
            arrival_at_ms: Some(result.raw.estimated_arrival_at_ms),
        };
        raw.push(forecast);
        passenger.push(Prediction {
            arrival_at_ms: result.passenger_arrival_at_ms,
            ..forecast
        });
        if tick == 2 {
            assert_eq!(result.decision, Decision::AwaitingConfirmation);
            assert!(result.passenger_arrival_at_ms.is_none());
        } else if sustained && tick == 3 {
            assert_eq!(result.decision, Decision::ConfirmedChange);
            assert_eq!(result.passenger_arrival_at_ms, forecast.arrival_at_ms);
            break;
        } else {
            assert!(result.passenger_arrival_at_ms.is_some());
        }
    }
    Ok((raw, passenger))
}

#[test]
fn synthetic_replay_keeps_a_single_traffic_spike_out_of_the_countdown() -> Result<()> {
    let (raw, passenger) = replay(false)?;
    // The simulated driver covers 900 microdegrees in 10 steps of 4 s.
    // Ground truth is supplied for scoring only, after generating both streams.
    let actual = Arrival {
        assignment_id: raw[0].assignment_id,
        leg: Leg::Pickup,
        actual_at_ms: NOW + 40_000,
    };
    let paired = compare(actual, &raw, &passenger, 30_000)?;
    assert_eq!(
        (paired.samples, paired.matched, paired.comparable_shifts),
        (10, 9, 7)
    );
    assert_eq!((paired.baseline_missing, paired.candidate_missing), (0, 1));
    let baseline = paired.baseline.unwrap();
    let filtered = paired.candidate.unwrap();
    assert_eq!((baseline.shifts, filtered.shifts), (0, 0));
    assert!(baseline.p95_abs_ms <= 2_000 && filtered.p95_abs_ms <= 2_000);
    // Count the two raw jumps separately. The withheld tick creates a
    // gap and neither surrounding transition counts in the paired metrics.
    let all_raw = compare(actual, &raw, &raw, 30_000)?.baseline.unwrap();
    assert_eq!(all_raw.shifts, 2);
    println!(
        "Synthetic replay, availability raw 10/10 vs passenger 9/10. Missing {} vs {}. \
         All raw: {:?}. Paired {} ticks, {} transitions: raw {:?}, passenger {:?}",
        paired.baseline_missing,
        paired.candidate_missing,
        all_raw,
        paired.matched,
        paired.comparable_shifts,
        baseline,
        filtered
    );
    Ok(())
}

#[test]
fn synthetic_replay_publishes_a_sustained_slowdown_on_the_next_fix() -> Result<()> {
    let (raw, passenger) = replay(true)?;
    assert_eq!(raw.len(), 4);
    assert!(passenger[3].arrival_at_ms.unwrap() - passenger[1].arrival_at_ms.unwrap() >= 60_000);
    Ok(())
}
