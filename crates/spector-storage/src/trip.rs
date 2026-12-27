//! PostgreSQL transaction adapter. All trip writes lock the trip row before
//! taking fleet hierarchy locks, append a journal revision and commit together.
use crate::{
    db_error,
    fleet::{locked_trip_candidate, locked_trip_live_session},
    PostgresStore,
};
use async_trait::async_trait;
use spector_core::TenantId;
use spector_fleet::FleetError;
use spector_trip::*;
use sqlx::{types::Json, FromRow, PgConnection};
use uuid::Uuid;
mod recovery;

pub(crate) fn error(e: sqlx::Error) -> TripError {
    if let Some(db) = e.as_database_error() {
        match db.code().as_deref() {
            Some("23505") => return TripError::Conflict,
            Some("23503") => return TripError::NotFound,
            _ => {}
        }
    }
    db_error(e);
    TripError::Unavailable
}
fn fleet_error(e: FleetError) -> TripError {
    match e {
        FleetError::Conflict => TripError::Conflict,
        FleetError::NotFound => TripError::NotFound,
        FleetError::Disabled | FleetError::Inactive => TripError::SupplyUnavailable,
        FleetError::Invalid(s) => TripError::Invalid(s),
        FleetError::Unavailable | FleetError::Budget => TripError::Unavailable,
        FleetError::Internal => TripError::Internal,
    }
}
#[derive(FromRow)]
struct TripRow {
    id: Uuid,
    external_ref: String,
    request: Json<NewTrip>,
    state: String,
    revision: i64,
    session_id: Option<Uuid>,
    session_revision: Option<i64>,
    fleet_id: Option<Uuid>,
    driver_id: Option<Uuid>,
    vehicle_id: Option<Uuid>,
    terminal_reason: Option<String>,
    created_at_ms: i64,
    updated_at_ms: i64,
}
impl TripRow {
    fn trip(self) -> Result<Trip, TripError> {
        if self.request.id != self.id || self.request.external_ref != self.external_ref {
            return Err(TripError::Internal);
        }
        self.request.validate().map_err(|_| TripError::Internal)?;
        let assignment = match (
            self.session_id,
            self.session_revision,
            self.fleet_id,
            self.driver_id,
            self.vehicle_id,
        ) {
            (None, None, None, None, None) => None,
            (
                Some(session_id),
                Some(session_revision),
                Some(fleet_id),
                Some(driver_id),
                Some(vehicle_id),
            ) => Some(Assignment {
                session_id,
                session_revision,
                fleet_id,
                driver_id,
                vehicle_id,
            }),
            _ => return Err(TripError::Internal),
        };
        Ok(Trip {
            request: self.request.0,
            state: TripState::parse(&self.state)?,
            revision: self.revision,
            assignment,
            terminal_reason: self
                .terminal_reason
                .as_deref()
                .map(CancellationReason::parse)
                .transpose()?,
            created_at_ms: self.created_at_ms,
            updated_at_ms: self.updated_at_ms,
        })
    }
}
#[derive(FromRow)]
struct JournalRow {
    revision: i64,
    occurred_at_ms: i64,
    command: Option<Json<Command>>,
    result: Json<Trip>,
}
impl JournalRow {
    fn entry(self) -> JournalEntry {
        JournalEntry {
            revision: self.revision,
            occurred_at_ms: self.occurred_at_ms,
            command: self.command.map(|x| x.0),
            result: self.result.0,
        }
    }
}
pub(crate) async fn clock(conn: &mut PgConnection) -> Result<i64, TripError> {
    sqlx::query_scalar("SELECT floor(extract(epoch FROM clock_timestamp())*1000)::bigint")
        .fetch_one(conn)
        .await
        .map_err(error)
}
pub(crate) async fn load(
    conn: &mut PgConnection,
    tenant: Uuid,
    id: Uuid,
    lock: bool,
) -> Result<Trip, TripError> {
    let sql = if lock {
        "SELECT * FROM spector_trips WHERE tenant_id=$1 AND id=$2 FOR UPDATE"
    } else {
        "SELECT * FROM spector_trips WHERE tenant_id=$1 AND id=$2"
    };
    sqlx::query_as::<_, TripRow>(sql)
        .bind(tenant)
        .bind(id)
        .fetch_optional(conn)
        .await
        .map_err(error)?
        .ok_or(TripError::NotFound)?
        .trip()
}
pub(crate) async fn journal(
    conn: &mut PgConnection,
    tenant: Uuid,
    trip: &Trip,
    command: Option<&Command>,
) -> Result<(), TripError> {
    sqlx::query("INSERT INTO spector_trip_journal(tenant_id,trip_id,revision,command_id,command,result,occurred_at_ms)
       VALUES($1,$2,$3,$4,$5,$6,$7)")
        .bind(tenant).bind(trip.request.id).bind(trip.revision).bind(command.map(|c|c.command_id))
        .bind(command.map(Json)).bind(Json(trip)).bind(trip.updated_at_ms).execute(conn).await.map_err(error)?;
    Ok(())
}
/// Write an already validated domain transition and its journal entry in the
/// caller's transaction. The caller must hold the locked current trip row.
pub(crate) async fn persist_transition(
    conn: &mut PgConnection,
    tenant: Uuid,
    next: &Trip,
    command: &Command,
) -> Result<(), TripError> {
    // This common commit path covers dispatch, airport and direct commands.
    // Recheck with the database clock after acquiring all required locks.
    if matches!(command.transition, Action::Assign { .. } | Action::Accept) {
        let current = load(conn, tenant, next.request.id, false).await?;
        let control = recovery::control(conn, tenant, next.request.id, true).await?;
        control.guard(&current, &command.transition, clock(conn).await?)?;
    }
    let a = next.assignment;
    sqlx::query("UPDATE spector_trips SET state=$3,revision=$4,session_id=$5,session_revision=$6,fleet_id=$7,driver_id=$8,vehicle_id=$9,terminal_reason=$10,updated_at_ms=$11 WHERE tenant_id=$1 AND id=$2")
            .bind(tenant).bind(next.request.id).bind(next.state.as_str()).bind(next.revision)
            .bind(a.map(|a|a.session_id)).bind(a.map(|a|a.session_revision)).bind(a.map(|a|a.fleet_id))
            .bind(a.map(|a|a.driver_id)).bind(a.map(|a|a.vehicle_id)).bind(next.terminal_reason.map(CancellationReason::as_str)).bind(next.updated_at_ms)
            .execute(&mut *conn).await.map_err(error)?;
    journal(conn, tenant, next, Some(command)).await?;
    crate::eta_decisions::capture_transition(conn, tenant, next, command).await?;
    Ok(())
}
fn valid_id(id: Uuid) -> Result<(), TripError> {
    if id.is_nil() {
        Err(TripError::Invalid("trip ID must not be nil"))
    } else {
        Ok(())
    }
}
#[async_trait]
impl TripStore for PostgresStore {
    async fn create_trip(
        &self,
        tenant: TenantId,
        request: NewTrip,
    ) -> Result<CreateOutcome, TripError> {
        request.validate()?;
        let mut tx = self.pool.begin().await.map_err(error)?;
        let t = tenant.as_uuid();
        let now = clock(&mut tx).await?;
        let new = Trip::new(request.clone(), now)?;
        let created=sqlx::query("INSERT INTO spector_trips(tenant_id,id,external_ref,request,state,revision,created_at_ms,updated_at_ms)
             VALUES($1,$2,$3,$4,'requested',1,$5,$5) ON CONFLICT(tenant_id,id) DO NOTHING")
            .bind(t).bind(request.id).bind(&request.external_ref).bind(Json(&request)).bind(now)
            .execute(&mut *tx).await.map_err(error)?.rows_affected()==1;
        let trip = if created {
            journal(&mut tx, t, &new, None).await?;
            new
        } else {
            let existing = load(&mut tx, t, request.id, true).await?;
            if existing.request != request {
                return Err(TripError::Conflict);
            }
            existing
        };
        tx.commit().await.map_err(error)?;
        Ok(CreateOutcome { trip, created })
    }
    async fn trip_get(&self, tenant: TenantId, id: Uuid) -> Result<Trip, TripError> {
        valid_id(id)?;
        let mut conn = self.pool.acquire().await.map_err(error)?;
        load(&mut conn, tenant.as_uuid(), id, false).await
    }
    async fn trip_list(&self, tenant: TenantId, query: TripQuery) -> Result<TripPage, TripError> {
        let q = query.validate()?;
        let mut items=sqlx::query_as::<_,TripRow>("SELECT * FROM spector_trips WHERE tenant_id=$1 AND ($2::text IS NULL OR state=$2) AND id>$3 ORDER BY id LIMIT $4")
            .bind(tenant.as_uuid()).bind(q.state.map(TripState::as_str)).bind(q.after_id.unwrap_or(Uuid::nil())).bind(i64::from(q.limit)+1)
            .fetch_all(&self.pool).await.map_err(error)?.into_iter().map(TripRow::trip).collect::<Result<Vec<_>,_>>()?;
        let has_more = items.len() > q.limit as usize;
        items.truncate(q.limit as usize);
        let next_after_id = if has_more {
            items.last().map(|t| t.request.id)
        } else {
            None
        };
        Ok(TripPage {
            items,
            next_after_id,
            has_more,
        })
    }
    async fn trip_command(
        &self,
        tenant: TenantId,
        id: Uuid,
        command: Command,
    ) -> Result<CommandOutcome, TripError> {
        valid_id(id)?;
        command.validate()?;
        let t = tenant.as_uuid();
        let mut tx = self.pool.begin().await.map_err(error)?;
        let trip = load(&mut tx, t, id, true).await?;
        if let Some(entry)=sqlx::query_as::<_,JournalRow>("SELECT revision,occurred_at_ms,command,result FROM spector_trip_journal WHERE tenant_id=$1 AND trip_id=$2 AND command_id=$3")
            .bind(t).bind(id).bind(command.command_id).fetch_optional(&mut *tx).await.map_err(error)?{
            let entry=entry.entry();
            if entry.command.as_ref()!=Some(&command){return Err(TripError::Conflict);}
            tx.commit().await.map_err(error)?;
            return Ok(CommandOutcome{trip:entry.result,replayed:true});
        }
        if trip.revision != command.expected_revision {
            return Err(TripError::Conflict);
        }
        let (eligible, now) = if let Action::Assign {
            session_id,
            expected_session_revision,
            max_pickup_distance_m,
        } = &command.transition
        {
            if trip.state != TripState::Requested {
                return Err(TripError::IllegalTransition);
            }
            let (candidate, now) = locked_trip_candidate(
                &mut tx,
                t,
                *session_id,
                *expected_session_revision,
                trip.request.eligibility_query(*max_pickup_distance_m),
            )
            .await
            .map_err(fleet_error)?;
            (
                Some(Assignment {
                    session_id: candidate.session_id,
                    session_revision: candidate.session_revision,
                    fleet_id: candidate.fleet_id,
                    driver_id: candidate.driver_id,
                    vehicle_id: candidate.vehicle_id,
                }),
                now,
            )
        } else if matches!(
            (&command.transition, trip.state),
            (Action::Accept, TripState::Assigned)
                | (Action::Arrive, TripState::Accepted)
                | (Action::Start, TripState::Arrived)
        ) {
            let assigned = trip.assignment.ok_or(TripError::Internal)?;
            (
                None,
                locked_trip_live_session(&mut tx, t, assigned.session_id)
                    .await
                    .map_err(fleet_error)?,
            )
        } else {
            (None, clock(&mut tx).await?)
        };
        let next = trip.transition(&command, now, eligible)?;
        persist_transition(&mut tx, t, &next, &command).await?;
        tx.commit().await.map_err(error)?;
        Ok(CommandOutcome {
            trip: next,
            replayed: false,
        })
    }
    async fn trip_journal(
        &self,
        tenant: TenantId,
        id: Uuid,
        query: JournalQuery,
    ) -> Result<JournalPage, TripError> {
        valid_id(id)?;
        let q = query.validate()?;
        let t = tenant.as_uuid();
        let mut conn = self.pool.acquire().await.map_err(error)?;
        load(&mut conn, t, id, false).await?;
        let mut items=sqlx::query_as::<_,JournalRow>("SELECT revision,occurred_at_ms,command,result FROM spector_trip_journal WHERE tenant_id=$1 AND trip_id=$2 AND revision>$3 ORDER BY revision LIMIT $4")
            .bind(t).bind(id).bind(q.after_revision).bind(i64::from(q.limit)+1)
            .fetch_all(&mut *conn).await.map_err(error)?.into_iter().map(JournalRow::entry).collect::<Vec<_>>();
        let has_more = items.len() > q.limit as usize;
        items.truncate(q.limit as usize);
        let next_after_revision = if has_more {
            items.last().map(|e| e.revision)
        } else {
            None
        };
        Ok(JournalPage {
            items,
            next_after_revision,
            has_more,
        })
    }
    async fn trip_receipt(
        &self,
        tenant: TenantId,
        id: Uuid,
        command_id: Uuid,
    ) -> Result<Option<JournalEntry>, TripError> {
        valid_id(id)?;
        valid_id(command_id)?;
        let mut conn = self.pool.acquire().await.map_err(error)?;
        load(&mut conn, tenant.as_uuid(), id, false).await?;
        Ok(sqlx::query_as::<_,JournalRow>("SELECT revision,occurred_at_ms,command,result FROM spector_trip_journal WHERE tenant_id=$1 AND trip_id=$2 AND command_id=$3")
            .bind(tenant.as_uuid()).bind(id).bind(command_id).fetch_optional(&mut *conn).await.map_err(error)?.map(JournalRow::entry))
    }
    async fn recovery_view(&self, tenant: TenantId, id: Uuid) -> Result<RecoveryView, TripError> {
        recovery::view(self, tenant, id).await
    }
    async fn recovery_events(
        &self,
        tenant: TenantId,
        id: Uuid,
        query: RecoveryQuery,
    ) -> Result<RecoveryPage, TripError> {
        recovery::events(self, tenant, id, query).await
    }
    async fn recovery_resolve(
        &self,
        tenant: TenantId,
        id: Uuid,
        command: RecoveryCommand,
    ) -> Result<RecoveryOutcome, TripError> {
        recovery::resolve(self, tenant, id, command).await
    }
    async fn trip_ready(&self) -> Result<(), TripError> {
        for query in [
            "SELECT 1 FROM spector_trips LIMIT 1",
            "SELECT 1 FROM spector_trip_journal LIMIT 1",
            "SELECT 1 FROM spector_trip_control LIMIT 1",
            "SELECT 1 FROM spector_trip_recovery_events LIMIT 1",
        ] {
            sqlx::query(query)
                .execute(&self.pool)
                .await
                .map_err(error)?;
        }
        Ok(())
    }
}
