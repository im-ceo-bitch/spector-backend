use spector_core::RuntimeMode;
use spector_fleet::*;
use uuid::Uuid;

const NOW: i64 = 1_800_000_000_000;
fn shift() -> OpenSession {
    OpenSession {
        id: Uuid::new_v4(),
        fleet_id: Uuid::new_v4(),
        driver_id: Uuid::new_v4(),
        vehicle_id: Uuid::new_v4(),
    }
}
fn event(rev: i64, ts: i64, action: ChannelAction) -> ChannelEvent {
    ChannelEvent {
        schema_version: HYBRID_SCHEMA,
        event_id: Uuid::new_v4(),
        expected_revision: rev,
        source: ChannelSource::Synthetic,
        source_id: "fixture".into(),
        observed_at_ms: ts,
        action,
    }
}
fn apply(
    p: Option<&ChannelSnapshot>,
    i: OpenSession,
    e: ChannelEvent,
    live: bool,
) -> Result<ChannelSnapshot, FleetError> {
    project_channel(p, i, &e, NOW, live, RuntimeMode::Sandbox)
}
#[test]
fn freshness_is_half_open_and_unknown_not_available() {
    let i = shift();
    let first = apply(None, i, event(0, NOW - 100, ChannelAction::Available), true).unwrap();
    assert_eq!(first.block_reason(i, NOW), None);
    assert_eq!(
        first.block_reason(i, first.signal_until_ms),
        Some(AvailabilityReason::SignalExpired)
    );
    assert_eq!(
        first.block_reason(i, NOW - 1),
        Some(AvailabilityReason::SignalExpired)
    );
    assert!(apply(
        None,
        i,
        event(0, NOW - SIGNAL_LEASE_MS, ChannelAction::Available),
        true
    )
    .is_err());
    assert!(apply(None, i, event(0, NOW + 1, ChannelAction::Available), true).is_err());
}
#[test]
fn claim_survives_unknown_and_requires_exact_release() {
    let i = shift();
    let c = Uuid::new_v4();
    let a = apply(None, i, event(0, NOW - 5, ChannelAction::Available), true).unwrap();
    let b = apply(
        Some(&a),
        i,
        event(
            1,
            NOW - 4,
            ChannelAction::Claim {
                claim_id: c,
                channel: ExternalChannel::StreetHail,
            },
        ),
        true,
    )
    .unwrap();
    let u = apply(
        Some(&b),
        i,
        event(2, NOW - 3, ChannelAction::Unknown),
        false,
    )
    .unwrap();
    assert_eq!(u.claim.unwrap().claim_id, c);
    assert_eq!(
        u.block_reason(i, NOW + 10 * SIGNAL_LEASE_MS),
        Some(AvailabilityReason::ExternalClaim)
    );
    assert!(apply(
        Some(&u),
        i,
        event(3, NOW - 2, ChannelAction::Available),
        false
    )
    .is_err());
    assert!(apply(
        Some(&u),
        i,
        event(
            3,
            NOW - 2,
            ChannelAction::Release {
                claim_id: Uuid::new_v4()
            }
        ),
        false
    )
    .is_err());
    let r = apply(
        Some(&u),
        i,
        event(3, NOW - 2, ChannelAction::Release { claim_id: c }),
        false,
    )
    .unwrap();
    assert_eq!(
        r.block_reason(i, NOW),
        Some(AvailabilityReason::ExternalUnknown)
    );
    let a = apply(
        Some(&r),
        i,
        event(4, NOW - 1, ChannelAction::Available),
        false,
    )
    .unwrap();
    assert!(a.claim.is_none());
}
#[test]
fn strict_revision_source_clock_and_shift_rebinding() {
    let i = shift();
    let new = OpenSession {
        id: Uuid::new_v4(),
        ..i
    };
    let a = apply(None, i, event(0, NOW - 3, ChannelAction::Unknown), true).unwrap();
    assert!(apply(
        Some(&a),
        new,
        event(1, NOW - 2, ChannelAction::Available),
        true
    )
    .is_err());
    assert!(apply(
        Some(&a),
        i,
        event(1, NOW - 3, ChannelAction::Available),
        true
    )
    .is_err());
    assert!(apply(
        Some(&a),
        i,
        event(0, NOW - 2, ChannelAction::Available),
        true
    )
    .is_err());
    let mut changed = event(1, NOW - 2, ChannelAction::Available);
    changed.source_id = "different".into();
    assert!(apply(Some(&a), i, changed, true).is_err());
    let b = apply(
        Some(&a),
        i,
        event(1, NOW - 2, ChannelAction::Available),
        false,
    )
    .unwrap();
    assert_eq!(
        b.block_reason(new, NOW),
        Some(AvailabilityReason::BindingChanged)
    );
    let c = apply(
        Some(&b),
        new,
        event(2, NOW - 1, ChannelAction::Available),
        true,
    )
    .unwrap();
    assert_eq!(c.block_reason(new, NOW), None);
}
#[test]
fn rejects_invalid_provenance_and_unenrolled_claim() {
    let mut e = event(0, NOW - 1, ChannelAction::Available);
    assert!(e.validate(RuntimeMode::Production).is_err());
    e.source = ChannelSource::OperatorAttested;
    assert!(e.validate(RuntimeMode::Production).is_ok());
    e.source_id = "spaces not allowed".into();
    assert!(e.validate(RuntimeMode::Sandbox).is_err());
    assert!(apply(
        None,
        shift(),
        event(
            0,
            NOW - 1,
            ChannelAction::Claim {
                claim_id: Uuid::new_v4(),
                channel: ExternalChannel::IntercityReservation
            }
        ),
        true
    )
    .is_err());
}
