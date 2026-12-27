//! Replay trusted journal rows with the existing Trip state machine.
//! The adapter is responsible for tenant isolation, provenance and completeness.
use crate::{DispatchError, PLAN_TTL_MS};
use spector_core::contracts::valid_utc_ms;
use spector_trip::{Action, Assignment, JournalEntry, ReleaseReason, Trip, TripState};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

const MAX_ENTRIES: usize = 64;
// CORE-03 assigned state timeout, before any shorter original deadline.
const OFFER_TIMEOUT_MS: i64 = 45_000;

/// Replay every receipt, including creation. Reject truncated prefixes, reordered
/// commands and any observation after the reporting cutoff. A valid sequence
/// can end on an open trip. Only the storage adapter can attest to its currency.
pub(super) fn validate(
    entries: &[JournalEntry],
    trip_id: Uuid,
    as_of_ms: i64,
) -> Result<(), DispatchError> {
    if trip_id.is_nil() || !valid_utc_ms(as_of_ms) || !(1..=MAX_ENTRIES).contains(&entries.len()) {
        return Err(DispatchError::Invalid("invalid journal bounds or identity"));
    }
    let first = &entries[0];
    if first.command.is_some()
        || first.revision != 1
        || first.result.request.id != trip_id
        || !valid_utc_ms(first.occurred_at_ms)
        || first.occurred_at_ms > as_of_ms
    {
        return Err(DispatchError::Conflict);
    }
    first.result.request.validate()?;
    let mut current = Trip::new(first.result.request.clone(), first.occurred_at_ms)?;
    if current != first.result {
        return Err(DispatchError::Conflict);
    }

    let mut commands = BTreeSet::new();
    let mut sessions = BTreeMap::new();
    for row in &entries[1..] {
        let command = row.command.as_ref().ok_or(DispatchError::Conflict)?;
        if !(current.updated_at_ms..=as_of_ms).contains(&row.occurred_at_ms)
            || !commands.insert(command.command_id)
        {
            return Err(DispatchError::Conflict);
        }
        let eligible = if matches!(command.transition, Action::Assign { .. }) {
            let a = row.result.assignment.ok_or(DispatchError::Conflict)?;
            // An assignment receipt carries the vehicle binding. The command
            // itself identifies only the session and its revision.
            if sessions.insert(a.session_id, a).is_some_and(|prev| {
                prev.fleet_id != a.fleet_id
                    || prev.driver_id != a.driver_id
                    || prev.vehicle_id != a.vehicle_id
                    || prev.session_revision > a.session_revision
            }) {
                return Err(DispatchError::Conflict);
            }
            Some(a)
        } else {
            None
        };
        current = current.transition(command, row.occurred_at_ms, eligible)?;
        if row.revision != current.revision || row.result != current {
            return Err(DispatchError::Conflict);
        }
    }
    Ok(())
}

/// Use only after validate(). The observed sequence must start at the reviewed
/// acceptance. A later coincidental match cannot repair a failed first offer.
/// Agreement with a recommendation does not establish attribution or savings.
pub(super) fn matched_replacement(
    entries: &[JournalEntry],
    accepted_revision: i64,
    review_ms: i64,
    backup: Assignment,
) -> bool {
    let Some([accepted, released, assigned, confirmed]) = entries
        .windows(4)
        .find(|window| window[0].revision == accepted_revision)
    else {
        return false;
    };
    let Some(incumbent) = accepted.result.assignment else {
        return false;
    };
    fn action(row: &JournalEntry) -> Option<&Action> {
        row.command.as_ref().map(|c| &c.transition)
    }
    let expires = review_ms.saturating_add(PLAN_TTL_MS);
    valid_utc_ms(review_ms)
        && accepted.result.state == TripState::Accepted
        && accepted.occurred_at_ms <= review_ms
        && incumbent.session_id != backup.session_id
        && incumbent.driver_id != backup.driver_id
        && incumbent.vehicle_id != backup.vehicle_id
        && matches!(
            action(released),
            Some(Action::Release {
                reason: ReleaseReason::OperatorReassign
            })
        )
        && (review_ms..=expires).contains(&released.occurred_at_ms)
        && matches!(action(assigned), Some(Action::Assign { .. }))
        && assigned.result.assignment == Some(backup)
        && (released.occurred_at_ms..=expires).contains(&assigned.occurred_at_ms)
        && matches!(action(confirmed), Some(Action::Accept))
        && confirmed.result.assignment == Some(backup)
        && (0..OFFER_TIMEOUT_MS).contains(
            &confirmed
                .occurred_at_ms
                .saturating_sub(assigned.occurred_at_ms),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use spector_fleet::ServiceClass;
    use spector_telemetry::Coordinate;
    use spector_trip::{Command, NewTrip};

    const REVIEW: i64 = 1_800_000_000_000;
    const END: i64 = REVIEW + 100_000;
    const ID: Uuid = Uuid::from_u128(1);

    fn car(n: u128) -> Assignment {
        Assignment {
            session_id: Uuid::from_u128(100 + n),
            session_revision: 3,
            fleet_id: Uuid::from_u128(200),
            driver_id: Uuid::from_u128(300 + n),
            vehicle_id: Uuid::from_u128(400 + n),
        }
    }

    fn push(rows: &mut Vec<JournalEntry>, at: i64, action: Action, eligible: Option<Assignment>) {
        let prior = &rows.last().unwrap().result;
        let cmd = Command {
            command_id: Uuid::from_u128(1_000 + rows.len() as u128),
            expected_revision: prior.revision,
            transition: action,
        };
        let result = prior.transition(&cmd, at, eligible).unwrap();
        rows.push(JournalEntry {
            revision: result.revision,
            occurred_at_ms: at,
            command: Some(cmd),
            result,
        });
    }

    fn assign(rows: &mut Vec<JournalEntry>, at: i64, a: Assignment) {
        push(
            rows,
            at,
            Action::Assign {
                session_id: a.session_id,
                expected_session_revision: a.session_revision,
                max_pickup_distance_m: 3000.,
            },
            Some(a),
        );
    }

    fn chain(release: i64, offer: i64, accept: i64) -> Vec<JournalEntry> {
        let at = REVIEW - 180_000;
        let trip = Trip::new(
            NewTrip {
                id: ID,
                external_ref: "example".into(),
                pickup: Coordinate {
                    lon: 46.67,
                    lat: 24.7,
                },
                dropoff: Coordinate {
                    lon: 46.7,
                    lat: 24.7,
                },
                service_class: ServiceClass::Comfort,
                passenger_count: 1,
                wheelchair_accessible: false,
            },
            at,
        )
        .unwrap();
        let mut rows = vec![JournalEntry {
            revision: 1,
            occurred_at_ms: at,
            command: None,
            result: trip,
        }];
        assign(&mut rows, at, car(1));
        push(&mut rows, at + 1, Action::Accept, None);
        push(
            &mut rows,
            REVIEW + release,
            Action::Release {
                reason: ReleaseReason::OperatorReassign,
            },
            None,
        );
        assign(&mut rows, REVIEW + offer, car(2));
        push(&mut rows, REVIEW + accept, Action::Accept, None);
        rows
    }

    #[test]
    fn cutoff_inclusive_and_atomic_same_time_release_assign_are_valid() {
        let rows = chain(0, 0, 1);
        validate(&rows, ID, REVIEW + 1).unwrap();
        assert!(matched_replacement(&rows, 3, REVIEW, car(2)));
        assert!(validate(&rows, ID, REVIEW).is_err());
        validate(&rows[..5], ID, REVIEW).unwrap();
        assert!(!matched_replacement(&rows[..5], 3, REVIEW, car(2)));
        assert!(!matched_replacement(&rows, 2, REVIEW, car(2)));
        assert!(!matched_replacement(&rows, i64::MAX, REVIEW, car(2)));
        assert!(!matched_replacement(&rows, 3, i64::MAX, car(2)));
    }

    #[test]
    fn review_and_offer_have_different_expiry_boundaries() {
        let ttl = PLAN_TTL_MS;
        for (release, offer, accept, expected) in [
            (ttl, ttl, ttl + 44_999, true),
            (0, ttl, ttl + 45_000, false),
            (0, ttl + 1, ttl + 2, false),
            (ttl + 1, ttl + 1, ttl + 1, false),
            (-1, 0, 1, false),
            (0, 1, 1, true),
        ] {
            let rows = chain(release, offer, accept);
            validate(&rows, ID, END).unwrap();
            assert_eq!(matched_replacement(&rows, 3, REVIEW, car(2)), expected);
        }
    }

    #[test]
    fn require_the_entire_backup_binding_and_operator_reason() {
        let mut rows = chain(0, 1, 2);
        for i in 0..5 {
            let mut backup = car(2);
            match i {
                0 => backup.session_revision += 1,
                1 => backup.session_id = car(3).session_id,
                2 => backup.driver_id = car(3).driver_id,
                3 => backup.vehicle_id = car(3).vehicle_id,
                _ => backup.fleet_id = Uuid::from_u128(999),
            }
            assert!(!matched_replacement(&rows, 3, REVIEW, backup));
        }
        rows[3].command.as_mut().unwrap().transition = Action::Release {
            reason: ReleaseReason::DriverUnavailable,
        };
        validate(&rows, ID, END).unwrap();
        assert!(!matched_replacement(&rows, 3, REVIEW, car(2)));
    }

    #[test]
    fn later_matching_offer_cannot_replace_failed_first_one_in_metrics() {
        let mut rows = chain(0, 1, 2);
        rows.truncate(4);
        assign(&mut rows, REVIEW + 1, car(3));
        push(
            &mut rows,
            REVIEW + 2,
            Action::Release {
                reason: ReleaseReason::DriverDeclined,
            },
            None,
        );
        assign(&mut rows, REVIEW + 3, car(2));
        push(&mut rows, REVIEW + 4, Action::Accept, None);
        validate(&rows, ID, END).unwrap();
        assert!(!matched_replacement(&rows, 3, REVIEW, car(2)));
        assert!(!matched_replacement(&rows, 3, REVIEW, car(3)));
    }

    #[test]
    fn reject_inconsistent_receipts_commands_and_identity() {
        for i in 0..16 {
            let mut rows = chain(0, 1, 2);
            match i {
                0 => rows[0].revision = 0,
                1 => rows[0].command = rows[1].command.clone(),
                2 => rows[0].result.created_at_ms += 1,
                3 => rows[3].result.request.id = Uuid::nil(),
                4 => rows[1].result.request.passenger_count += 1,
                5 => rows[2].occurred_at_ms += 1,
                6 => rows[2].revision += 1,
                7 => rows[3].result.revision += 1,
                8 => rows[4].command.as_mut().unwrap().expected_revision = 2,
                9 => rows[3].command = None,
                10 => {
                    rows[4].command.as_mut().unwrap().command_id =
                        rows[1].command.as_ref().unwrap().command_id
                }
                11 => rows[2].result.assignment = Some(car(2)),
                12 => rows[2].command.as_mut().unwrap().transition = Action::Complete,
                13 => rows[5].occurred_at_ms = REVIEW,
                14 => rows[5].command.as_mut().unwrap().command_id = Uuid::nil(),
                _ => rows.swap(1, 2),
            }
            assert!(validate(&rows, ID, END).is_err(), "case {i}");
        }
    }

    #[test]
    fn reject_gaps_unbound_ids_recycled_sessions_and_oversized_histories() {
        let mut rows = chain(0, 1, 2);
        assert!(validate(&[], ID, END).is_err());
        assert!(validate(&rows[1..], ID, END).is_err());
        assert!(validate(&rows, Uuid::from_u128(12), END).is_err());
        assert!(validate(&rows, ID, i64::MAX).is_err());
        rows.truncate(4);
        assign(
            &mut rows,
            REVIEW,
            Assignment {
                session_id: car(1).session_id,
                ..car(2)
            },
        );
        assert!(validate(&rows, ID, END).is_err());
        rows.truncate(4);
        for _ in 0..30 {
            assign(&mut rows, REVIEW, car(2));
            push(
                &mut rows,
                REVIEW,
                Action::Release {
                    reason: ReleaseReason::DriverDeclined,
                },
                None,
            );
        }
        assert_eq!(rows.len(), MAX_ENTRIES);
        validate(&rows, ID, END).unwrap();
        assign(&mut rows, REVIEW, car(2));
        assert!(validate(&rows, ID, END).is_err());
    }
}
