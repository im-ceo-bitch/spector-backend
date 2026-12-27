//! All writes participate in the trip's existing journal transaction.
use crate::{
    trip::{clock, load},
    PostgresStore,
};
use spector_core::TenantId;
use spector_dispatch::*;
use spector_trip::{Action, Command, Trip, TripError, TripState};
use sqlx::{types::Json, FromRow, PgConnection};
use time::{OffsetDateTime, UtcOffset, Weekday};
use uuid::Uuid;

fn error(e: sqlx::Error) -> DispatchError {
    crate::db_error(e);
    DispatchError::Unavailable
}
fn cohort(trip: &Trip, at: i64) -> Result<Cohort, TripError> {
    let date = OffsetDateTime::from_unix_timestamp_nanos(i128::from(at) * 1_000_000)
        .map_err(|_| TripError::Internal)?
        .to_offset(UtcOffset::from_hms(3, 0, 0).map_err(|_| TripError::Internal)?);
    Ok(Cohort {
        lat_cell: (trip.request.pickup.lat * 20.).floor() as i32,
        lon_cell: (trip.request.pickup.lon * 20.).floor() as i32,
        saudi_slot: date.hour() / 4,
        weekend: matches!(date.weekday(), Weekday::Friday | Weekday::Saturday),
    })
}
#[derive(FromRow)]
struct Row {
    assignment_revision: i64,
    source: String,
    lat_cell: i32,
    lon_cell: i32,
    saudi_slot: i16,
    weekend: bool,
    requested_at_ms: i64,
    assigned_at_ms: i64,
    accepted_at_ms: Option<i64>,
    arrived_at_ms: Option<i64>,
    started_at_ms: Option<i64>,
    completed_at_ms: Option<i64>,
    closed_at_ms: Option<i64>,
    close_state: Option<String>,
    airport_driver_queue_ms: Option<i64>,
    promise: Option<Json<PickupPromise>>,
}
impl Row {
    fn observation(self) -> Result<EtaObservation, DispatchError> {
        Ok(EtaObservation {
            assignment_revision: self.assignment_revision,
            source: AssignmentSource::parse(&self.source)?,
            cohort: Cohort {
                lat_cell: self.lat_cell,
                lon_cell: self.lon_cell,
                saudi_slot: u8::try_from(self.saudi_slot).map_err(|_| DispatchError::Internal)?,
                weekend: self.weekend,
            }
            .validate()?,
            requested_at_ms: self.requested_at_ms,
            assigned_at_ms: self.assigned_at_ms,
            accepted_at_ms: self.accepted_at_ms,
            arrived_at_ms: self.arrived_at_ms,
            started_at_ms: self.started_at_ms,
            completed_at_ms: self.completed_at_ms,
            closed_at_ms: self.closed_at_ms,
            close_state: self.close_state,
            airport_driver_queue_ms: self.airport_driver_queue_ms,
            promise: self.promise.map(|p| p.0),
        })
    }
}
pub(crate) async fn capture_transition(
    conn: &mut PgConnection,
    t: Uuid,
    next: &Trip,
    cmd: &Command,
) -> Result<(), TripError> {
    let at = next.updated_at_ms;
    if matches!(cmd.transition, Action::Assign { .. }) {
        let c = cohort(next, at)?;
        sqlx::query("INSERT INTO spector_eta_observations(tenant_id,trip_id,assignment_revision,source,lat_cell,lon_cell,saudi_slot,weekend,requested_at_ms,assigned_at_ms) VALUES($1,$2,$3,'manual',$4,$5,$6,$7,$8,$9)")
            .bind(t).bind(next.request.id).bind(next.revision).bind(c.lat_cell).bind(c.lon_cell).bind(i16::from(c.saudi_slot)).bind(c.weekend).bind(next.created_at_ms).bind(at)
            .execute(&mut *conn).await.map_err(crate::trip::error)?;
        return Ok(());
    }
    // Old assignments without CORE-05 records intentionally remain unknown.
    sqlx::query("UPDATE spector_eta_observations SET
        accepted_at_ms=CASE WHEN $4='accepted' THEN $3 ELSE accepted_at_ms END,
        arrived_at_ms=CASE WHEN $4='arrived' THEN $3 ELSE arrived_at_ms END,
        started_at_ms=CASE WHEN $4='in_progress' THEN $3 ELSE started_at_ms END,
        completed_at_ms=CASE WHEN $4='completed' THEN $3 ELSE completed_at_ms END,
        closed_at_ms=CASE WHEN $4 IN ('requested','completed','cancelled','aborted') THEN $3 ELSE closed_at_ms END,
        close_state=CASE WHEN $4 IN ('requested','completed','cancelled','aborted') THEN $4 ELSE close_state END
        WHERE tenant_id=$1 AND trip_id=$2 AND closed_at_ms IS NULL")
        .bind(t).bind(next.request.id).bind(at).bind(next.state.as_str()).execute(conn).await.map_err(crate::trip::error)?;
    Ok(())
}
pub(crate) async fn attach_promise(
    conn: &mut PgConnection,
    t: Uuid,
    trip: &Trip,
    plan: &Plan,
    index: usize,
    source: AssignmentSource,
    airport_queue: Option<i64>,
) -> Result<(), DispatchError> {
    let e = plan.validate_eta_commit(clock(conn).await?)?;
    let c = cohort(trip, trip.updated_at_ms)?;
    let residuals:Vec<i64>=sqlx::query_scalar("SELECT arrived_at_ms-assigned_at_ms-road_pickup_ms FROM spector_eta_observations
        WHERE tenant_id=$1 AND source=$2 AND lat_cell=$3 AND lon_cell=$4 AND saudi_slot=$5 AND weekend=$6
        AND graph_sha256=$7 AND eta_policy=$8 AND eta_schema=$9 AND promise IS NOT NULL
        AND arrived_at_ms >= $10 AND arrived_at_ms < $11 AND arrived_at_ms-assigned_at_ms BETWEEN 0 AND 86400000
        ORDER BY arrived_at_ms DESC,trip_id,assignment_revision LIMIT $12")
        .bind(t).bind(source.as_str()).bind(c.lat_cell).bind(c.lon_cell).bind(i16::from(c.saudi_slot)).bind(c.weekend)
        .bind(e.graph_sha256.as_str()).bind(&e.policy.id).bind(i32::try_from(e.policy.schema_version).map_err(|_|DispatchError::Internal)?)
        .bind(plan.evaluated_at_ms.saturating_sub(CALIBRATION_HISTORY_MS)).bind(plan.evaluated_at_ms).bind(CALIBRATION_MAX as i64)
        .fetch_all(&mut *conn).await.map_err(error)?;
    let p = promise(
        plan,
        index,
        trip,
        source,
        calibrate(residuals, plan.evaluated_at_ms)?,
    )?;
    if sqlx::query("UPDATE spector_eta_observations SET source=$4,graph_sha256=$5,eta_policy=$6,eta_schema=$7,road_pickup_ms=$8,promise=$9,airport_driver_queue_ms=$10
        WHERE tenant_id=$1 AND trip_id=$2 AND assignment_revision=$3 AND promise IS NULL AND closed_at_ms IS NULL")
        .bind(t).bind(trip.request.id).bind(trip.revision).bind(source.as_str()).bind(e.graph_sha256.as_str()).bind(&e.policy.id)
        .bind(i32::try_from(e.policy.schema_version).map_err(|_|DispatchError::Internal)?).bind(p.pickup_road_ms).bind(Json(&p)).bind(airport_queue)
        .execute(&mut *conn).await.map_err(error)?.rows_affected()!=1{return Err(DispatchError::Internal);}
    plan.validate_eta_commit(clock(conn).await?)?;
    Ok(())
}
pub(crate) async fn state(
    store: &PostgresStore,
    t: TenantId,
    id: Uuid,
) -> Result<EtaState, DispatchError> {
    if id.is_nil() {
        return Err(DispatchError::Invalid("nil trip ID"));
    }
    let mut tx = store.pool.begin().await.map_err(error)?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *tx)
        .await
        .map_err(error)?;
    let trip = load(&mut tx, t.as_uuid(), id, false).await?;
    let current = if trip.state == TripState::Requested {
        None
    } else {
        sqlx::query_as::<_,Row>("SELECT * FROM spector_eta_observations WHERE tenant_id=$1 AND trip_id=$2 AND ($3 OR closed_at_ms IS NULL)
            ORDER BY assignment_revision DESC LIMIT 1").bind(t.as_uuid()).bind(id).bind(trip.state.terminal())
            .fetch_optional(&mut *tx).await.map_err(error)?.map(Row::observation).transpose()?
    };
    tx.commit().await.map_err(error)?;
    Ok(EtaState { trip, current })
}
pub(crate) async fn calibration_report(
    store: &PostgresStore,
    t: TenantId,
    q: EtaReportQuery,
) -> Result<EtaReport, DispatchError> {
    let q = q.validate()?;
    let mut rows=sqlx::query_as::<_,Row>("SELECT * FROM spector_eta_observations WHERE tenant_id=$1 AND assigned_at_ms >= $2 AND assigned_at_ms < $3
        ORDER BY assigned_at_ms DESC,trip_id,assignment_revision LIMIT $4")
        .bind(t.as_uuid()).bind(q.from_ms).bind(q.to_ms).bind((REPORT_MAX_ROWS+1) as i64)
        .fetch_all(&store.pool).await.map_err(error)?;
    let truncated = rows.len() > REPORT_MAX_ROWS;
    rows.truncate(REPORT_MAX_ROWS);
    Ok(report(
        q,
        rows.into_iter()
            .map(Row::observation)
            .collect::<Result<Vec<_>, _>>()?,
        truncated,
    ))
}
