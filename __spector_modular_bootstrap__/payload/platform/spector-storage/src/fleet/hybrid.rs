//! External channel journal and the read-only effective availability view.
//! The provider/driver/vehicle locks are shared by ALL existing assignment
//! paths. External commands take exclusive driver+vehicle locks, then the
//! session row. Never lock trip/ticket rows here: their writers lock fleet
//! identities after their own rows, so a reverse lock order would deadlock.
use super::*;
use spector_core::RuntimeMode;
use sqlx::types::Json;

async fn mode(conn: &mut PgConnection) -> Result<RuntimeMode, FleetError> {
    let row: Option<String> =
        sqlx::query_scalar("SELECT mode FROM spector_runtime_identity WHERE singleton=true")
            .fetch_optional(conn)
            .await
            .map_err(error)?;
    match row.as_deref() {
        // Bare disposable test stores do not bind the marker; server boot does.
        None | Some("sandbox") => Ok(RuntimeMode::Sandbox),
        Some("production") => Ok(RuntimeMode::Production),
        _ => Err(FleetError::Internal),
    }
}

async fn previous(
    conn: &mut PgConnection,
    tenant: Uuid,
    vehicle: Uuid,
) -> Result<Option<ChannelSnapshot>, FleetError> {
    let row: Option<Json<ChannelSnapshot>> = sqlx::query_scalar(
        "SELECT snapshot FROM spector_fleet_channel_states WHERE tenant_id=$1 AND vehicle_id=$2",
    )
    .bind(tenant)
    .bind(vehicle)
    .fetch_optional(conn)
    .await
    .map_err(error)?;
    Ok(row.map(|v| v.0))
}

async fn replay_event(
    conn: &mut PgConnection,
    tenant: Uuid,
    session_id: Uuid,
    event: &ChannelEvent,
) -> Result<Option<ChannelSnapshot>, FleetError> {
    let row: Option<(Uuid, Json<ChannelEvent>, Json<ChannelSnapshot>)> = sqlx::query_as(
        "SELECT session_id,request,result FROM spector_fleet_channel_events WHERE tenant_id=$1 AND event_id=$2")
        .bind(tenant).bind(event.event_id).fetch_optional(conn).await.map_err(error)?;
    match row {
        Some((s, Json(request), Json(result))) if s == session_id && request == *event => {
            Ok(Some(result))
        }
        Some(_) => Err(FleetError::Conflict),
        None => Ok(None),
    }
}

pub(super) async fn blocked(
    conn: &mut PgConnection,
    tenant: Uuid,
    identity: OpenSession,
    now: i64,
) -> Result<bool, FleetError> {
    sqlx::query_scalar("SELECT spector_fleet_channel_blocked($1,$2,$3,$4,$5)")
        .bind(tenant)
        .bind(identity.driver_id)
        .bind(identity.vehicle_id)
        .bind(identity.id)
        .bind(now)
        .fetch_one(conn)
        .await
        .map_err(error)
}

async fn digital(
    conn: &mut PgConnection,
    tenant: Uuid,
    identity: OpenSession,
) -> Result<Option<Uuid>, FleetError> {
    sqlx::query_scalar("SELECT id FROM spector_trips WHERE tenant_id=$1 AND state IN ('assigned','accepted','arrived','in_progress') AND (driver_id=$2 OR vehicle_id=$3) ORDER BY id LIMIT 1")
        .bind(tenant).bind(identity.driver_id).bind(identity.vehicle_id).fetch_optional(conn).await.map_err(error)
}

async fn airport(
    conn: &mut PgConnection,
    tenant: Uuid,
    identity: OpenSession,
    now: i64,
) -> Result<Option<Uuid>, FleetError> {
    sqlx::query_scalar("SELECT aq.id FROM spector_airport_tickets aq JOIN spector_mobility_policies mp ON mp.tenant_id=aq.tenant_id AND mp.id=aq.policy_id
        WHERE aq.tenant_id=$1 AND aq.state='waiting' AND aq.expires_at_ms>$2 AND mp.retired_at_ms IS NULL AND mp.valid_from_ms<=$2 AND mp.valid_until_ms>$2
        AND (aq.driver_id=$3 OR aq.vehicle_id=$4 OR aq.session_id=$5) ORDER BY aq.id LIMIT 1")
        .bind(tenant).bind(now).bind(identity.driver_id).bind(identity.vehicle_id).bind(identity.id)
        .fetch_optional(conn).await.map_err(error)
}

pub(super) async fn submit(
    store: &PostgresStore,
    tenant: TenantId,
    id: Uuid,
    event: ChannelEvent,
) -> Result<Mutation<ChannelSnapshot>, FleetError> {
    valid_id(id)?;
    let t = tenant.as_uuid();
    let mut tx = store.pool.begin().await.map_err(error)?;
    let runtime = mode(&mut tx).await?;
    event.validate(runtime)?;
    if let Some(item) = replay_event(&mut tx, t, id, &event).await? {
        tx.commit().await.map_err(error)?;
        return Ok(Mutation {
            item,
            created: false,
        });
    }
    let initial = session(&mut tx, t, id, false)
        .await?
        .ok_or(FleetError::NotFound)?;
    let enabled = parents(&mut tx, t, initial.identity, Lock::Update).await?;
    let current = session(&mut tx, t, id, true)
        .await?
        .ok_or(FleetError::NotFound)?;
    // Second read after serialization handles simultaneous idempotent delivery.
    if let Some(item) = replay_event(&mut tx, t, id, &event).await? {
        tx.commit().await.map_err(error)?;
        return Ok(Mutation {
            item,
            created: false,
        });
    }
    let now = clock(&mut tx).await?;
    let i = current.identity;
    let old = previous(&mut tx, t, i.vehicle_id).await?;
    let next = project_channel(
        old.as_ref(),
        i,
        &event,
        now,
        enabled
            && current.state != SessionState::Closed
            && current.updated_at_ms <= now
            && current.lease_until_ms > now,
        runtime,
    )?;
    if matches!(event.action, ChannelAction::Claim { .. }) {
        // No external allocation while a digital trip or live airport ticket
        // owns either identity. Other current external claims/unknown signals
        // also block this driver; do not consult a cached shortlist.
        let other_block: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM spector_fleet_channel_states WHERE tenant_id=$1 AND vehicle_id<>$2 AND driver_id=$3 AND (claim_id IS NOT NULL OR state<>'available'))")
            .bind(t).bind(i.vehicle_id).bind(i.driver_id).fetch_one(&mut *tx).await.map_err(error)?;
        if other_block
            || digital(&mut tx, t, i).await?.is_some()
            || airport(&mut tx, t, i, now).await?.is_some()
        {
            return Err(FleetError::Conflict);
        }
    }
    let snapshot = Json(&next);
    sqlx::query("INSERT INTO spector_fleet_channel_states(tenant_id,vehicle_id,driver_id,session_id,fleet_id,revision,state,observed_at_ms,received_at_ms,signal_until_ms,claim_id,snapshot)
        VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12)
        ON CONFLICT(tenant_id,vehicle_id) DO UPDATE SET driver_id=excluded.driver_id,session_id=excluded.session_id,fleet_id=excluded.fleet_id,
        revision=excluded.revision,state=excluded.state,observed_at_ms=excluded.observed_at_ms,received_at_ms=excluded.received_at_ms,
        signal_until_ms=excluded.signal_until_ms,claim_id=excluded.claim_id,snapshot=excluded.snapshot")
        .bind(t).bind(i.vehicle_id).bind(i.driver_id).bind(i.id).bind(i.fleet_id).bind(next.revision)
        .bind(next.state.as_str()).bind(next.observed_at_ms).bind(next.received_at_ms).bind(next.signal_until_ms)
        .bind(next.claim.map(|v| v.claim_id)).bind(snapshot).execute(&mut *tx).await.map_err(error)?;
    sqlx::query("INSERT INTO spector_fleet_channel_events(tenant_id,event_id,vehicle_id,session_id,revision,request,result) VALUES($1,$2,$3,$4,$5,$6,$7)")
        .bind(t).bind(event.event_id).bind(i.vehicle_id).bind(id).bind(next.revision).bind(Json(&event)).bind(Json(&next))
        .execute(&mut *tx).await.map_err(error)?;
    tx.commit().await.map_err(error)?;
    Ok(Mutation {
        item: next,
        created: true,
    })
}

pub(super) async fn view(
    store: &PostgresStore,
    tenant: TenantId,
    id: Uuid,
) -> Result<AvailabilityView, FleetError> {
    valid_id(id)?;
    let t = tenant.as_uuid();
    let mut tx = store.pool.begin().await.map_err(error)?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *tx)
        .await
        .map_err(error)?;
    let s = session(&mut tx, t, id, false)
        .await?
        .ok_or(FleetError::NotFound)?;
    let i = s.identity;
    let now = clock(&mut tx).await?;
    let mut external = previous(&mut tx, t, i.vehicle_id).await?;
    let other: Option<Json<ChannelSnapshot>> = sqlx::query_scalar("SELECT snapshot FROM spector_fleet_channel_states WHERE tenant_id=$1 AND driver_id=$2 AND vehicle_id<>$3 AND (state<>'available' OR claim_id IS NOT NULL) ORDER BY (claim_id IS NOT NULL) DESC,vehicle_id LIMIT 1")
        .bind(t).bind(i.driver_id).bind(i.vehicle_id).fetch_optional(&mut *tx).await.map_err(error)?;
    // Surface a conflicting prior shift if the current vehicle is independently free.
    if external
        .as_ref()
        .is_none_or(|e| e.block_reason(i, now).is_none())
    {
        if let Some(Json(held)) = other {
            external = Some(held);
        }
    }
    let digital_trip_id = digital(&mut tx, t, i).await?;
    let airport_ticket_id = airport(&mut tx, t, i, now).await?;
    let mut enabled = true;
    for (kind, key) in [
        (RegistryKind::Provider, i.fleet_id),
        (RegistryKind::Driver, i.driver_id),
        (RegistryKind::Vehicle, i.vehicle_id),
    ] {
        enabled &= registry(&mut tx, t, kind, key, Lock::None).await?.enabled;
    }
    let reason = if !enabled {
        AvailabilityReason::Disabled
    } else if !s.is_available(now) {
        AvailabilityReason::SessionInactive
    } else if digital_trip_id.is_some() {
        AvailabilityReason::DigitalTrip
    } else if airport_ticket_id.is_some() {
        AvailabilityReason::AirportQueue
    } else if let Some(reason) = external.as_ref().and_then(|v| v.block_reason(i, now)) {
        reason
    } else {
        let row = candidate_row(&mut tx, t, id).await?;
        // Reuse the actual fleet GPS/capacity predicate, not a separate heuristic.
        let good = if let Some(row) = row {
            let coord = Coordinate {
                lon: row.lon,
                lat: row.lat,
            };
            let q = CandidateQuery {
                lon: coord.lon,
                lat: coord.lat,
                radius_m: 100.,
                fleet_id: None,
                provider_kind: None,
                service_class: None,
                min_seats: 1,
                require_wheelchair_accessible: false,
                limit: 1,
            };
            q.validate().is_ok()
                && !rank_candidates(q, now, vec![row.input()?])?
                    .candidates
                    .is_empty()
        } else {
            false
        };
        if good {
            AvailabilityReason::Available
        } else {
            AvailabilityReason::GpsUnqualified
        }
    };
    tx.commit().await.map_err(error)?;
    Ok(AvailabilityView {
        schema_version: HYBRID_SCHEMA,
        evaluated_at_ms: now,
        identity: i,
        session_revision: s.revision,
        session_lease_until_ms: s.lease_until_ms,
        reason,
        eligible_for_digital: reason == AvailabilityReason::Available,
        external,
        digital_trip_id,
        airport_ticket_id,
    })
}
