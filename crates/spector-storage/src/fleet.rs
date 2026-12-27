//! Transactional fleet repository. Lock order: provider, driver, vehicle,
//! session. Partial unique indexes enforce exclusivity across backend replicas.
use crate::{db_error, PostgresStore};
use async_trait::async_trait;
use spector_core::TenantId;
use spector_fleet::*;
use spector_telemetry::{Coordinate, FRESH_MS, MAX_NEARBY_CANDIDATES};
use sqlx::{FromRow, PgConnection};
use uuid::Uuid;
mod hybrid;

fn error(e: sqlx::Error) -> FleetError {
    if let Some(db) = e.as_database_error() {
        match db.code().as_deref() {
            Some("23505") => return FleetError::Conflict,
            Some("23503") => return FleetError::NotFound,
            _ => {}
        }
    }
    db_error(e);
    FleetError::Unavailable
}

#[derive(FromRow)]
struct RegistryRow {
    id: Uuid,
    kind: String,
    fleet_id: Uuid,
    external_ref: String,
    label: Option<String>,
    provider_kind: Option<String>,
    service_class: Option<String>,
    passenger_seats: Option<i16>,
    wheelchair_accessible: Option<bool>,
    enabled: bool,
    revision: i64,
    created_at_ms: i64,
    updated_at_ms: i64,
}
impl RegistryRow {
    fn entry(self) -> Result<RegistryEntry, FleetError> {
        let registration = match RegistryKind::parse(&self.kind)? {
            RegistryKind::Provider => Registration::Provider {
                id: self.id,
                external_ref: self.external_ref,
                label: self.label.ok_or(FleetError::Internal)?,
                provider_kind: ProviderKind::parse(
                    &self.provider_kind.ok_or(FleetError::Internal)?,
                )?,
            },
            RegistryKind::Driver => Registration::Driver {
                id: self.id,
                fleet_id: self.fleet_id,
                external_ref: self.external_ref,
            },
            RegistryKind::Vehicle => Registration::Vehicle {
                id: self.id,
                fleet_id: self.fleet_id,
                external_ref: self.external_ref,
                service_class: ServiceClass::parse(
                    &self.service_class.ok_or(FleetError::Internal)?,
                )?,
                passenger_seats: u8::try_from(self.passenger_seats.ok_or(FleetError::Internal)?)
                    .map_err(|_| FleetError::Internal)?,
                wheelchair_accessible: self.wheelchair_accessible.ok_or(FleetError::Internal)?,
            },
        };
        registration.validate().map_err(|_| FleetError::Internal)?;
        Ok(RegistryEntry {
            registration,
            enabled: self.enabled,
            revision: self.revision,
            created_at_ms: self.created_at_ms,
            updated_at_ms: self.updated_at_ms,
        })
    }
}
#[derive(FromRow)]
struct SessionRow {
    id: Uuid,
    fleet_id: Uuid,
    driver_id: Uuid,
    vehicle_id: Uuid,
    state: String,
    revision: i64,
    opened_at_ms: i64,
    updated_at_ms: i64,
    lease_until_ms: i64,
    closed_at_ms: Option<i64>,
    close_reason: Option<String>,
}
impl SessionRow {
    fn session(self) -> Result<Session, FleetError> {
        Ok(Session {
            identity: OpenSession {
                id: self.id,
                fleet_id: self.fleet_id,
                driver_id: self.driver_id,
                vehicle_id: self.vehicle_id,
            },
            state: SessionState::parse(&self.state)?,
            revision: self.revision,
            opened_at_ms: self.opened_at_ms,
            updated_at_ms: self.updated_at_ms,
            lease_until_ms: self.lease_until_ms,
            closed_at_ms: self.closed_at_ms,
            close_reason: self
                .close_reason
                .as_deref()
                .map(CloseReason::parse)
                .transpose()?,
        })
    }
}
#[derive(Clone, Copy)]
enum Lock {
    None,
    Share,
    Update,
}
async fn registry(
    conn: &mut PgConnection,
    tenant: Uuid,
    kind: RegistryKind,
    id: Uuid,
    lock: Lock,
) -> Result<RegistryEntry, FleetError> {
    let sql = match lock {
        Lock::None => "SELECT * FROM spector_fleet_registry WHERE tenant_id=$1 AND kind=$2 AND id=$3",
        Lock::Share => "SELECT * FROM spector_fleet_registry WHERE tenant_id=$1 AND kind=$2 AND id=$3 FOR SHARE",
        Lock::Update => "SELECT * FROM spector_fleet_registry WHERE tenant_id=$1 AND kind=$2 AND id=$3 FOR UPDATE",
    };
    sqlx::query_as::<_, RegistryRow>(sql)
        .bind(tenant)
        .bind(kind.as_str())
        .bind(id)
        .fetch_optional(conn)
        .await
        .map_err(error)?
        .ok_or(FleetError::NotFound)?
        .entry()
}
async fn session(
    conn: &mut PgConnection,
    tenant: Uuid,
    id: Uuid,
    lock: bool,
) -> Result<Option<Session>, FleetError> {
    let sql = if lock {
        "SELECT * FROM spector_fleet_sessions WHERE tenant_id=$1 AND id=$2 FOR UPDATE"
    } else {
        "SELECT * FROM spector_fleet_sessions WHERE tenant_id=$1 AND id=$2"
    };
    sqlx::query_as::<_, SessionRow>(sql)
        .bind(tenant)
        .bind(id)
        .fetch_optional(conn)
        .await
        .map_err(error)?
        .map(SessionRow::session)
        .transpose()
}
async fn clock(conn: &mut PgConnection) -> Result<i64, FleetError> {
    sqlx::query_scalar("SELECT floor(extract(epoch FROM clock_timestamp())*1000)::bigint")
        .fetch_one(conn)
        .await
        .map_err(error)
}
async fn parents(
    conn: &mut PgConnection,
    tenant: Uuid,
    identity: OpenSession,
    lock: Lock,
) -> Result<bool, FleetError> {
    let p = registry(
        conn,
        tenant,
        RegistryKind::Provider,
        identity.fleet_id,
        Lock::Share,
    )
    .await?;
    let d = registry(conn, tenant, RegistryKind::Driver, identity.driver_id, lock).await?;
    let v = registry(
        conn,
        tenant,
        RegistryKind::Vehicle,
        identity.vehicle_id,
        lock,
    )
    .await?;
    if d.registration.fleet_id() != identity.fleet_id
        || v.registration.fleet_id() != identity.fleet_id
    {
        return Err(FleetError::NotFound);
    }
    Ok(p.enabled && d.enabled && v.enabled)
}
fn replay(existing: Session, request: OpenSession) -> Result<Mutation<Session>, FleetError> {
    if existing.identity != request {
        return Err(FleetError::Conflict);
    }
    Ok(Mutation {
        item: existing,
        created: false,
    })
}
#[derive(FromRow)]
struct CandidateRow {
    #[sqlx(flatten)]
    session: SessionRow,
    provider_kind: String,
    service_class: String,
    passenger_seats: i16,
    wheelchair_accessible: bool,
    lon: f64,
    lat: f64,
    recorded_at_ms: i64,
    received_at_ms: i64,
    accuracy_m: f64,
}
impl CandidateRow {
    fn input(self) -> Result<CandidateInput, FleetError> {
        Ok(CandidateInput {
            session: self.session.session()?,
            provider_kind: ProviderKind::parse(&self.provider_kind)?,
            service_class: ServiceClass::parse(&self.service_class)?,
            passenger_seats: u8::try_from(self.passenger_seats)
                .map_err(|_| FleetError::Internal)?,
            wheelchair_accessible: self.wheelchair_accessible,
            coordinate: Coordinate {
                lon: self.lon,
                lat: self.lat,
            },
            recorded_at_ms: self.recorded_at_ms,
            received_at_ms: self.received_at_ms,
            accuracy_m: self.accuracy_m,
        })
    }
}

/// Lock the same provider/driver/vehicle/session hierarchy used for fleet
/// writes. Return a fresh, exact eligibility decision inside the caller's
/// transaction. Existing ranking/accuracy/age policy is reused.
pub(crate) async fn locked_trip_candidate(
    conn: &mut PgConnection,
    tenant: Uuid,
    id: Uuid,
    revision: i64,
    query: CandidateQuery,
) -> Result<(Candidate, i64), FleetError> {
    locked_candidate(conn, tenant, id, revision, query, None).await
}

/// Only the airport transaction may use a specific valid FIFO ticket.
pub(crate) async fn locked_airport_candidate(
    conn: &mut PgConnection,
    tenant: Uuid,
    id: Uuid,
    revision: i64,
    query: CandidateQuery,
    ticket: Uuid,
) -> Result<(Candidate, i64), FleetError> {
    locked_candidate(conn, tenant, id, revision, query, Some(ticket)).await
}
async fn locked_candidate(
    conn: &mut PgConnection,
    tenant: Uuid,
    id: Uuid,
    revision: i64,
    query: CandidateQuery,
    allowed_ticket: Option<Uuid>,
) -> Result<(Candidate, i64), FleetError> {
    let initial = session(conn, tenant, id, false)
        .await?
        .ok_or(FleetError::NotFound)?;
    if !parents(conn, tenant, initial.identity, Lock::Share).await? {
        return Err(FleetError::Disabled);
    }
    let locked = session(conn, tenant, id, true)
        .await?
        .ok_or(FleetError::NotFound)?;
    if locked.revision != revision {
        return Err(FleetError::Conflict);
    }
    let now = clock(conn).await?;
    if !locked.is_available(now) {
        return Err(FleetError::Inactive);
    }
    // Fleet session row lock serializes this check with queue admission.
    // Do not let generic trip/dispatch consume airport-reserved supply.
    let reserved: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM spector_airport_tickets aq
        JOIN spector_mobility_policies mp ON mp.tenant_id=aq.tenant_id AND mp.id=aq.policy_id
        WHERE aq.tenant_id=$1 AND aq.state='waiting' AND aq.expires_at_ms>$2
          AND mp.retired_at_ms IS NULL AND mp.valid_from_ms<=$2 AND mp.valid_until_ms>$2
          AND (aq.driver_id=$3 OR aq.vehicle_id=$4 OR aq.session_id=$5)
          AND ($6::uuid IS NULL OR aq.id<>$6))",
    )
    .bind(tenant)
    .bind(now)
    .bind(locked.identity.driver_id)
    .bind(locked.identity.vehicle_id)
    .bind(id)
    .bind(allowed_ticket)
    .fetch_one(&mut *conn)
    .await
    .map_err(error)?;
    if reserved {
        return Err(FleetError::Inactive);
    }
    if hybrid::blocked(conn, tenant, locked.identity, now).await? {
        return Err(FleetError::Inactive);
    }
    let row = candidate_row(conn, tenant, id)
        .await?
        .ok_or(FleetError::Inactive)?;
    let candidate = rank_candidates(query, now, vec![row.input()?])?
        .candidates
        .into_iter()
        .next()
        .ok_or(FleetError::Inactive)?;
    Ok((candidate, now))
}

async fn candidate_row(
    conn: &mut PgConnection,
    tenant: Uuid,
    id: Uuid,
) -> Result<Option<CandidateRow>, FleetError> {
    sqlx::query_as::<_, CandidateRow>("SELECT s.*,p.provider_kind,v.service_class,v.passenger_seats,v.wheelchair_accessible,t.lon,t.lat,t.recorded_at_ms,t.received_at_ms,t.accuracy_m
        FROM spector_fleet_sessions s
        JOIN spector_fleet_registry p ON p.tenant_id=s.tenant_id AND p.id=s.fleet_id
        JOIN spector_fleet_registry v ON v.tenant_id=s.tenant_id AND v.id=s.vehicle_id
        JOIN spector_telemetry_vehicles tv ON tv.tenant_id=s.tenant_id AND tv.vehicle_id=s.vehicle_id
        JOIN spector_telemetry_samples t ON t.tenant_id=tv.tenant_id AND t.vehicle_id=tv.vehicle_id AND t.sample_id=tv.latest_sample_id
        WHERE s.tenant_id=$1 AND s.id=$2 AND t.disposition='published'")
        .bind(tenant).bind(id).fetch_optional(&mut *conn).await.map_err(error)
}

/// Before pickup, require a still-live shift. Pausing offers is allowed for
/// an already assigned driver. Closing/expiry/disable requires operator
/// release or cancellation, not silent resurrection of the assignment.
pub(crate) async fn locked_trip_live_session(
    conn: &mut PgConnection,
    tenant: Uuid,
    id: Uuid,
) -> Result<i64, FleetError> {
    let initial = session(conn, tenant, id, false)
        .await?
        .ok_or(FleetError::NotFound)?;
    if !parents(conn, tenant, initial.identity, Lock::Share).await? {
        return Err(FleetError::Disabled);
    }
    let locked = session(conn, tenant, id, true)
        .await?
        .ok_or(FleetError::NotFound)?;
    let now = clock(conn).await?;
    if locked.state == SessionState::Closed
        || locked.updated_at_ms > now
        || locked.lease_until_ms <= now
    {
        return Err(FleetError::Inactive);
    }
    Ok(now)
}

#[async_trait]
impl FleetStore for PostgresStore {
    async fn register(
        &self,
        tenant: TenantId,
        registration: Registration,
    ) -> Result<Mutation<RegistryEntry>, FleetError> {
        registration.validate()?;
        let t = tenant.as_uuid();
        let mut tx = self.pool.begin().await.map_err(error)?;
        if registration.kind() != RegistryKind::Provider {
            registry(
                &mut tx,
                t,
                RegistryKind::Provider,
                registration.fleet_id(),
                Lock::Share,
            )
            .await?;
        }
        let (label, provider, class, seats, wheelchair) = match &registration {
            Registration::Provider {
                label,
                provider_kind,
                ..
            } => (
                Some(label.as_str()),
                Some(provider_kind.as_str()),
                None,
                None,
                None,
            ),
            Registration::Driver { .. } => (None, None, None, None, None),
            Registration::Vehicle {
                service_class,
                passenger_seats,
                wheelchair_accessible,
                ..
            } => (
                None,
                None,
                Some(service_class.as_str()),
                Some(i16::from(*passenger_seats)),
                Some(*wheelchair_accessible),
            ),
        };
        let now = clock(&mut tx).await?;
        let created=sqlx::query("INSERT INTO spector_fleet_registry (tenant_id,id,kind,fleet_id,external_ref,label,provider_kind,service_class,passenger_seats,wheelchair_accessible,created_at_ms,updated_at_ms)
            VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$11) ON CONFLICT (tenant_id,id) DO NOTHING")
            .bind(t).bind(registration.id()).bind(registration.kind().as_str()).bind(registration.fleet_id()).bind(registration.external_ref()).bind(label).bind(provider).bind(class).bind(seats).bind(wheelchair).bind(now)
            .execute(&mut *tx).await.map_err(error)?.rows_affected()==1;
        let row = sqlx::query_as::<_, RegistryRow>(
            "SELECT * FROM spector_fleet_registry WHERE tenant_id=$1 AND id=$2",
        )
        .bind(t)
        .bind(registration.id())
        .fetch_one(&mut *tx)
        .await
        .map_err(error)?
        .entry()?;
        if row.registration != registration {
            return Err(FleetError::Conflict);
        }
        tx.commit().await.map_err(error)?;
        Ok(Mutation { item: row, created })
    }
    async fn registry_get(
        &self,
        tenant: TenantId,
        kind: RegistryKind,
        id: Uuid,
    ) -> Result<RegistryEntry, FleetError> {
        valid_id(id)?;
        let mut conn = self.pool.acquire().await.map_err(error)?;
        registry(&mut conn, tenant.as_uuid(), kind, id, Lock::None).await
    }
    async fn registry_list(
        &self,
        tenant: TenantId,
        query: RegistryQuery,
    ) -> Result<Page<RegistryEntry>, FleetError> {
        let q = query.validate()?;
        let items=sqlx::query_as::<_,RegistryRow>("SELECT * FROM spector_fleet_registry WHERE tenant_id=$1 AND kind=$2 AND ($3::uuid IS NULL OR fleet_id=$3) AND id>$4 ORDER BY id LIMIT $5")
            .bind(tenant.as_uuid()).bind(q.kind.as_str()).bind(q.fleet_id).bind(q.after_id.unwrap_or(Uuid::nil())).bind(i64::from(q.limit)+1)
            .fetch_all(&self.pool).await.map_err(error)?.into_iter().map(RegistryRow::entry).collect::<Result<Vec<_>,_>>()?;
        Ok(page(items, q.limit, |r| r.registration.id()))
    }
    async fn set_status(
        &self,
        tenant: TenantId,
        kind: RegistryKind,
        id: Uuid,
        change: StatusChange,
    ) -> Result<RegistryEntry, FleetError> {
        valid_id(id)?;
        let change = change.validate()?;
        let t = tenant.as_uuid();
        let mut tx = self.pool.begin().await.map_err(error)?;
        if kind != RegistryKind::Provider {
            let member = registry(&mut tx, t, kind, id, Lock::None).await?;
            registry(
                &mut tx,
                t,
                RegistryKind::Provider,
                member.registration.fleet_id(),
                Lock::Share,
            )
            .await?;
        }
        let entry = registry(&mut tx, t, kind, id, Lock::Update).await?;
        if entry.revision != change.expected_revision {
            return Err(FleetError::Conflict);
        }
        if entry.enabled == change.enabled {
            tx.commit().await.map_err(error)?;
            return Ok(entry);
        }
        let now = clock(&mut tx).await?;
        let entry=sqlx::query_as::<_,RegistryRow>("UPDATE spector_fleet_registry SET enabled=$3,revision=revision+1,updated_at_ms=greatest(updated_at_ms,$4) WHERE tenant_id=$1 AND id=$2 RETURNING *")
            .bind(t).bind(id).bind(change.enabled).bind(now).fetch_one(&mut *tx).await.map_err(error)?.entry()?;
        if !change.enabled {
            let (field, reason) = match kind {
                RegistryKind::Provider => ("fleet_id", CloseReason::ProviderDisabled),
                RegistryKind::Driver => ("driver_id", CloseReason::DriverDisabled),
                RegistryKind::Vehicle => ("vehicle_id", CloseReason::VehicleDisabled),
            };
            // Field names come only from the closed enum above, not from requests.
            let sql=format!("WITH locked AS (SELECT id FROM spector_fleet_sessions WHERE tenant_id=$1 AND {field}=$2 AND state<>'closed' ORDER BY id FOR UPDATE)
                UPDATE spector_fleet_sessions s SET state='closed',revision=s.revision+1,updated_at_ms=greatest(s.updated_at_ms,$3),closed_at_ms=greatest(s.updated_at_ms,$3),close_reason=$4
                FROM locked WHERE s.tenant_id=$1 AND s.id=locked.id");
            sqlx::query(&sql)
                .bind(t)
                .bind(id)
                .bind(now)
                .bind(reason.as_str())
                .execute(&mut *tx)
                .await
                .map_err(error)?;
        }
        tx.commit().await.map_err(error)?;
        Ok(entry)
    }
    async fn open_session(
        &self,
        tenant: TenantId,
        request: OpenSession,
    ) -> Result<Mutation<Session>, FleetError> {
        let request = request.validate()?;
        let t = tenant.as_uuid();
        let mut tx = self.pool.begin().await.map_err(error)?;
        if let Some(existing) = session(&mut tx, t, request.id, false).await? {
            tx.commit().await.map_err(error)?;
            return replay(existing, request);
        }
        let enabled = parents(&mut tx, t, request, Lock::Update).await?;
        if let Some(existing) = session(&mut tx, t, request.id, false).await? {
            tx.commit().await.map_err(error)?;
            return replay(existing, request);
        }
        if !enabled {
            return Err(FleetError::Disabled);
        }
        let now = clock(&mut tx).await?;
        sqlx::query("WITH expired AS (SELECT id FROM spector_fleet_sessions WHERE tenant_id=$1 AND state<>'closed' AND (driver_id=$2 OR vehicle_id=$3) AND lease_until_ms<=$4 ORDER BY id FOR UPDATE)
            UPDATE spector_fleet_sessions s SET state='closed',revision=s.revision+1,updated_at_ms=$4,closed_at_ms=$4,close_reason='lease_expired'
            FROM expired WHERE s.tenant_id=$1 AND s.id=expired.id")
            .bind(t).bind(request.driver_id).bind(request.vehicle_id).bind(now).execute(&mut *tx).await.map_err(error)?;
        let next = Session::new(request, now)?;
        let created=sqlx::query("INSERT INTO spector_fleet_sessions (tenant_id,id,fleet_id,driver_id,vehicle_id,state,revision,opened_at_ms,updated_at_ms,lease_until_ms)
            VALUES($1,$2,$3,$4,$5,'available',1,$6,$6,$7) ON CONFLICT (tenant_id,id) DO NOTHING")
            .bind(t).bind(request.id).bind(request.fleet_id).bind(request.driver_id).bind(request.vehicle_id).bind(now).bind(next.lease_until_ms)
            .execute(&mut *tx).await.map_err(error)?.rows_affected()==1;
        let result = session(&mut tx, t, request.id, false)
            .await?
            .ok_or(FleetError::Internal)?;
        let mut result = replay(result, request)?;
        result.created = created;
        tx.commit().await.map_err(error)?;
        Ok(result)
    }
    async fn session_get(&self, tenant: TenantId, id: Uuid) -> Result<Session, FleetError> {
        valid_id(id)?;
        let mut conn = self.pool.acquire().await.map_err(error)?;
        session(&mut conn, tenant.as_uuid(), id, false)
            .await?
            .ok_or(FleetError::NotFound)
    }
    async fn session_list(
        &self,
        tenant: TenantId,
        query: SessionQuery,
    ) -> Result<Page<Session>, FleetError> {
        let q = query.validate()?;
        let items=sqlx::query_as::<_,SessionRow>("SELECT * FROM spector_fleet_sessions WHERE tenant_id=$1 AND ($2::uuid IS NULL OR fleet_id=$2) AND id>$3 AND (NOT $4 OR state<>'closed') ORDER BY id LIMIT $5")
            .bind(tenant.as_uuid()).bind(q.fleet_id).bind(q.after_id.unwrap_or(Uuid::nil())).bind(q.open_only).bind(i64::from(q.limit)+1)
            .fetch_all(&self.pool).await.map_err(error)?.into_iter().map(SessionRow::session).collect::<Result<Vec<_>,_>>()?;
        Ok(page(items, q.limit, |s| s.identity.id))
    }
    async fn session_transition(
        &self,
        tenant: TenantId,
        id: Uuid,
        command: SessionCommand,
    ) -> Result<Session, FleetError> {
        valid_id(id)?;
        let command = command.validate()?;
        let t = tenant.as_uuid();
        let mut tx = self.pool.begin().await.map_err(error)?;
        let initial = session(&mut tx, t, id, false)
            .await?
            .ok_or(FleetError::NotFound)?;
        let enabled = parents(&mut tx, t, initial.identity, Lock::Share).await?;
        let current = session(&mut tx, t, id, true)
            .await?
            .ok_or(FleetError::NotFound)?;
        let now = clock(&mut tx).await?;
        let next = current.transition(command, now, enabled)?;
        if next != current {
            sqlx::query("UPDATE spector_fleet_sessions SET state=$3,revision=$4,updated_at_ms=$5,lease_until_ms=$6,closed_at_ms=$7,close_reason=$8 WHERE tenant_id=$1 AND id=$2")
                .bind(t).bind(id).bind(next.state.as_str()).bind(next.revision).bind(next.updated_at_ms).bind(next.lease_until_ms).bind(next.closed_at_ms).bind(next.close_reason.map(CloseReason::as_str))
                .execute(&mut *tx).await.map_err(error)?;
        }
        tx.commit().await.map_err(error)?;
        Ok(next)
    }
    async fn candidates(
        &self,
        tenant: TenantId,
        query: CandidateQuery,
    ) -> Result<CandidateResult, FleetError> {
        let q = query.validate()?;
        let mut conn = self.pool.acquire().await.map_err(error)?;
        let now = clock(&mut conn).await?;
        let mut result = census_at(&mut conn, tenant, q, now).await?;
        result.candidates.truncate(q.limit as usize);
        Ok(result)
    }
    async fn channel_event(
        &self,
        tenant: TenantId,
        session_id: Uuid,
        event: ChannelEvent,
    ) -> Result<Mutation<ChannelSnapshot>, FleetError> {
        hybrid::submit(self, tenant, session_id, event).await
    }
    async fn availability(
        &self,
        tenant: TenantId,
        session_id: Uuid,
    ) -> Result<AvailabilityView, FleetError> {
        hybrid::view(self, tenant, session_id).await
    }
    async fn fleet_ready(&self) -> Result<(), FleetError> {
        for sql in [
            "SELECT 1 FROM spector_fleet_registry LIMIT 1",
            "SELECT 1 FROM spector_fleet_sessions LIMIT 1",
            "SELECT 1 FROM spector_fleet_channel_states LIMIT 1",
            "SELECT 1 FROM spector_fleet_channel_events LIMIT 1",
        ] {
            sqlx::query(sql).execute(&self.pool).await.map_err(error)?;
        }
        Ok(())
    }
}

/// Shared GPS-qualified supply query; permits one repeatable-read analysis snapshot.
pub(crate) async fn census_at(
    conn: &mut PgConnection,
    tenant: TenantId,
    q: CandidateQuery,
    now: i64,
) -> Result<CandidateResult, FleetError> {
    let q = q.validate()?;
    let [west, south, east, north] = q.nearby().bounds();
    let rows=sqlx::query_as::<_,CandidateRow>("SELECT s.*,p.provider_kind,v.service_class,v.passenger_seats,v.wheelchair_accessible,t.lon,t.lat,t.recorded_at_ms,t.received_at_ms,t.accuracy_m
            FROM spector_telemetry_vehicles tv
            JOIN spector_telemetry_samples t ON t.tenant_id=tv.tenant_id AND t.vehicle_id=tv.vehicle_id AND t.sample_id=tv.latest_sample_id
            JOIN spector_fleet_sessions s ON s.tenant_id=tv.tenant_id AND s.vehicle_id=tv.vehicle_id
            JOIN spector_fleet_registry p ON p.tenant_id=s.tenant_id AND p.id=s.fleet_id AND p.kind='provider'
            JOIN spector_fleet_registry d ON d.tenant_id=s.tenant_id AND d.id=s.driver_id AND d.kind='driver'
            JOIN spector_fleet_registry v ON v.tenant_id=s.tenant_id AND v.id=s.vehicle_id AND v.kind='vehicle'
            WHERE tv.tenant_id=$1 AND tv.latest_sample_id IS NOT NULL AND tv.latest_recorded_at_ms BETWEEN $2 AND $3
             AND tv.latest_position <@ box(point($4,$5),point($6,$7))
             AND s.state='available' AND s.lease_until_ms>$3 AND s.updated_at_ms<=$3
             AND p.enabled AND d.enabled AND v.enabled AND t.disposition='published' AND t.received_at_ms<=$3 AND t.accuracy_m<=$8
             AND NOT spector_fleet_channel_blocked(s.tenant_id,s.driver_id,s.vehicle_id,s.id,$3)
             AND NOT EXISTS (SELECT 1 FROM spector_trips tr WHERE tr.tenant_id=s.tenant_id
               AND tr.state IN ('assigned','accepted','arrived','in_progress')
               AND (tr.driver_id=s.driver_id OR tr.vehicle_id=s.vehicle_id))
             AND NOT EXISTS (SELECT 1 FROM spector_airport_tickets aq
               JOIN spector_mobility_policies mp ON mp.tenant_id=aq.tenant_id AND mp.id=aq.policy_id
               WHERE aq.tenant_id=s.tenant_id AND aq.state='waiting' AND aq.expires_at_ms>$3
                 AND mp.retired_at_ms IS NULL AND mp.valid_from_ms<=$3 AND mp.valid_until_ms>$3
                 AND (aq.driver_id=s.driver_id OR aq.vehicle_id=s.vehicle_id OR aq.session_id=s.id))
             AND ($9::uuid IS NULL OR s.fleet_id=$9) AND ($10::text IS NULL OR p.provider_kind=$10)
             AND ($11::text IS NULL OR v.service_class=$11) AND v.passenger_seats >= $12 AND (NOT $13 OR v.wheelchair_accessible)
             LIMIT $14")
            .bind(tenant.as_uuid()).bind(now.saturating_sub(FRESH_MS)).bind(now).bind(west).bind(south).bind(east).bind(north)
            .bind(MAX_FIX_ACCURACY_M).bind(q.fleet_id).bind(q.provider_kind.map(ProviderKind::as_str)).bind(q.service_class.map(ServiceClass::as_str))
            .bind(i16::from(q.min_seats)).bind(q.require_wheelchair_accessible).bind((MAX_NEARBY_CANDIDATES+1) as i64)
            .fetch_all(&mut *conn).await.map_err(error)?;
    census_candidates(
        q,
        now,
        rows.into_iter()
            .map(CandidateRow::input)
            .collect::<Result<Vec<_>, _>>()?,
    )
}
