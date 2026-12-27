//! Durable deadline worker and operator review commands. All writes acquire
//! the trip row first, then its control row. Existing journal and enterprise
//! outbox are committed with the transition; no network exactly-once claim.
use super::*;

#[derive(FromRow)]
struct ControlRow {
    policy_version: i32,
    trip_revision: i64,
    assignment_attempts: i64,
    request_deadline_ms: i64,
    due_at_ms: Option<i64>,
    review_reason: Option<String>,
    review_since_ms: Option<i64>,
}
impl ControlRow {
    fn control(self) -> Result<TripControl, TripError> {
        Ok(TripControl {
            policy_version: u32::try_from(self.policy_version).map_err(|_| TripError::Internal)?,
            trip_revision: self.trip_revision,
            assignment_attempts: self.assignment_attempts,
            request_deadline_ms: self.request_deadline_ms,
            due_at_ms: self.due_at_ms,
            review_reason: self
                .review_reason
                .as_deref()
                .map(ReviewReason::parse)
                .transpose()?,
            review_since_ms: self.review_since_ms,
        })
    }
}
pub(super) async fn control(
    conn: &mut PgConnection,
    t: Uuid,
    id: Uuid,
    lock: bool,
) -> Result<TripControl, TripError> {
    let q = if lock {
        "SELECT * FROM spector_trip_control WHERE tenant_id=$1 AND trip_id=$2 FOR UPDATE"
    } else {
        "SELECT * FROM spector_trip_control WHERE tenant_id=$1 AND trip_id=$2"
    };
    sqlx::query_as::<_, ControlRow>(q)
        .bind(t)
        .bind(id)
        .fetch_optional(conn)
        .await
        .map_err(error)?
        .ok_or(TripError::Internal)?
        .control()
}

async fn next_sequence(conn: &mut PgConnection, t: Uuid, id: Uuid) -> Result<i64, TripError> {
    let n:i64=sqlx::query_scalar("SELECT coalesce(max(sequence),0) FROM spector_trip_recovery_events WHERE tenant_id=$1 AND trip_id=$2")
        .bind(t).bind(id).fetch_one(conn).await.map_err(error)?;
    n.checked_add(1).ok_or(TripError::Internal)
}
async fn record(conn: &mut PgConnection, t: Uuid, event: &RecoveryEvent) -> Result<(), TripError> {
    sqlx::query("INSERT INTO spector_trip_recovery_events(tenant_id,trip_id,sequence,event_id,occurred_at_ms,result) VALUES($1,$2,$3,$4,$5,$6)")
        .bind(t).bind(event.trip.request.id).bind(event.sequence).bind(event.event_id).bind(event.occurred_at_ms).bind(Json(event))
        .execute(conn).await.map_err(error)?;
    Ok(())
}

pub(super) async fn view(
    store: &PostgresStore,
    tenant: TenantId,
    id: Uuid,
) -> Result<RecoveryView, TripError> {
    valid_id(id)?;
    let t = tenant.as_uuid();
    let mut tx = store.pool.begin().await.map_err(error)?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *tx)
        .await
        .map_err(error)?;
    let trip = load(&mut tx, t, id, false).await?;
    let c = control(&mut tx, t, id, false).await?;
    c.validate(&trip)?;
    let now = clock(&mut tx).await?;
    tx.commit().await.map_err(error)?;
    Ok(RecoveryView {
        schema_version: RECOVERY_SCHEMA,
        evaluated_at_ms: now,
        trip,
        control: c,
    })
}
pub(super) async fn events(
    store: &PostgresStore,
    tenant: TenantId,
    id: Uuid,
    q: RecoveryQuery,
) -> Result<RecoveryPage, TripError> {
    valid_id(id)?;
    let q = q.validate()?;
    let t = tenant.as_uuid();
    let mut conn = store.pool.acquire().await.map_err(error)?;
    load(&mut conn, t, id, false).await?;
    let mut items:Vec<RecoveryEvent>=sqlx::query_scalar::<_,Json<RecoveryEvent>>("SELECT result FROM spector_trip_recovery_events WHERE tenant_id=$1 AND trip_id=$2 AND sequence>$3 ORDER BY sequence LIMIT $4")
        .bind(t).bind(id).bind(q.after_sequence).bind(i64::from(q.limit)+1).fetch_all(&mut *conn).await.map_err(error)?
        .into_iter().map(|j|j.0).collect();
    let has_more = items.len() > q.limit as usize;
    items.truncate(q.limit as usize);
    let next_after_sequence = if has_more {
        items.last().map(|v| v.sequence)
    } else {
        None
    };
    Ok(RecoveryPage {
        items,
        next_after_sequence,
        has_more,
    })
}
pub(super) async fn resolve(
    store: &PostgresStore,
    tenant: TenantId,
    id: Uuid,
    request: RecoveryCommand,
) -> Result<RecoveryOutcome, TripError> {
    valid_id(id)?;
    request.validate()?;
    let t = tenant.as_uuid();
    let mut tx = store.pool.begin().await.map_err(error)?;
    let trip = load(&mut tx, t, id, true).await?;
    let prior:Option<Json<RecoveryEvent>>=sqlx::query_scalar("SELECT result FROM spector_trip_recovery_events WHERE tenant_id=$1 AND trip_id=$2 AND event_id=$3")
        .bind(t).bind(id).bind(request.command_id).fetch_optional(&mut *tx).await.map_err(error)?;
    if let Some(Json(event)) = prior {
        if event.operator_command.as_ref() != Some(&request) {
            return Err(TripError::Conflict);
        }
        tx.commit().await.map_err(error)?;
        return Ok(RecoveryOutcome {
            event,
            replayed: true,
        });
    }
    let c = control(&mut tx, t, id, true).await?;
    let now = clock(&mut tx).await?;
    let (kind, command) = request.resolve(&trip, &c, now)?;
    let next = trip.transition(&command, now, None)?;
    persist_transition(&mut tx, t, &next, &command).await?;
    let c = control(&mut tx, t, id, false).await?;
    c.validate(&next)?;
    let event = RecoveryEvent {
        schema_version: RECOVERY_SCHEMA,
        event_id: request.command_id,
        sequence: next_sequence(&mut tx, t, id).await?,
        kind,
        occurred_at_ms: now,
        previous_revision: trip.revision,
        operator_command: Some(request),
        trip: next,
        control: c,
    };
    record(&mut tx, t, &event).await?;
    tx.commit().await.map_err(error)?;
    Ok(RecoveryOutcome {
        event,
        replayed: false,
    })
}

impl PostgresStore {
    /// Internal only: multi-replica-safe bounded automatic recovery. One
    /// transaction per due trip; a crashed process releases row locks and
    /// the still-due durable row will be retried. No external side effects.
    pub async fn recover_due_trips(&self, limit: u32) -> Result<u32, TripError> {
        if !(1..=RECOVERY_BATCH).contains(&limit) {
            return Err(TripError::Invalid("invalid recovery batch limit"));
        }
        let mut processed = 0;
        for _ in 0..limit {
            let mut tx = self.pool.begin().await.map_err(error)?;
            let due: Option<(Uuid, Uuid)> = sqlx::query_as(
                "SELECT t.tenant_id,t.id FROM spector_trip_control c
                JOIN spector_trips t ON t.tenant_id=c.tenant_id AND t.id=c.trip_id
                WHERE c.due_at_ms<=floor(extract(epoch FROM statement_timestamp())*1000)::bigint
                ORDER BY c.due_at_ms,c.tenant_id,c.trip_id LIMIT 1 FOR UPDATE OF t SKIP LOCKED",
            )
            .fetch_optional(&mut *tx)
            .await
            .map_err(error)?;
            let Some((t, id)) = due else {
                tx.commit().await.map_err(error)?;
                break;
            };
            let trip = load(&mut tx, t, id, true).await?;
            let c = control(&mut tx, t, id, true).await?;
            let now = clock(&mut tx).await?;
            let Some(decision) = due_decision(&trip, &c, now)? else {
                tx.commit().await.map_err(error)?;
                continue;
            };
            let event_id = Uuid::new_v4();
            let previous_revision = trip.revision;
            let (kind, next) = match decision {
                RecoveryDecision::Transition { kind, action } => {
                    let command = Command {
                        command_id: event_id,
                        expected_revision: trip.revision,
                        transition: action,
                    };
                    let next = trip.transition(&command, now, None)?;
                    persist_transition(&mut tx, t, &next, &command).await?;
                    (kind, next)
                }
                RecoveryDecision::Review { kind, reason } => {
                    sqlx::query("UPDATE spector_trip_control SET due_at_ms=NULL,review_reason=$3,review_since_ms=$4 WHERE tenant_id=$1 AND trip_id=$2")
                        .bind(t).bind(id).bind(reason.as_str()).bind(now).execute(&mut *tx).await.map_err(error)?;
                    // Existing enterprise outbox, safe allowlisted metadata.
                    // No PII, coordinates, or operator evidence reference.
                    sqlx::query("SELECT spector_enterprise_emit($1,'trip','trip.recovery_review',$2,$3,$4)")
                        .bind(t).bind(id).bind(now).bind(Json(serde_json::json!({"revision":trip.revision,"review_reason":reason,"policy_version":RECOVERY_SCHEMA})))
                        .execute(&mut *tx).await.map_err(error)?;
                    (kind, trip)
                }
            };
            let c = control(&mut tx, t, id, false).await?;
            c.validate(&next)?;
            let event = RecoveryEvent {
                schema_version: RECOVERY_SCHEMA,
                event_id,
                sequence: next_sequence(&mut tx, t, id).await?,
                kind,
                occurred_at_ms: now,
                previous_revision,
                operator_command: None,
                trip: next,
                control: c,
            };
            record(&mut tx, t, &event).await?;
            tx.commit().await.map_err(error)?;
            processed += 1;
        }
        Ok(processed)
    }
}
