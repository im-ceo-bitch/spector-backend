//! Durable opt-in dispatch queue; one bounded lease per trip. Transactions
//! always take the trip row before queue row when both must be locked.
//! Planning is outside the claim transaction and uses an immutable supply snapshot.
use super::*;
use crate::fleet::census_at;
use spector_mobility::Policy;
use spector_trip::{Trip, TripState};

#[derive(FromRow)]
struct QueueRow {
    request: Json<QueueRequest>,
    enabled: bool,
    enqueued_at_ms: i64,
    next_at_ms: i64,
    attempt_count: i64,
    attempt_id: Option<Uuid>,
    batch_id: Option<Uuid>,
    lease_until_ms: Option<i64>,
    last_result: Option<Json<QueueResult>>,
}
impl QueueRow {
    fn view(self, trip: &Trip) -> QueueView {
        QueueView {
            trip_id: trip.request.id,
            request: self.request.0,
            enabled: self.enabled,
            trip_state: trip.state,
            trip_revision: trip.revision,
            enqueued_at_ms: self.enqueued_at_ms,
            next_at_ms: self.next_at_ms,
            attempt_count: self.attempt_count,
            lease_until_ms: self.lease_until_ms,
            last_result: self.last_result.map(|v| v.0),
        }
    }
}
async fn row(
    conn: &mut PgConnection,
    t: Uuid,
    id: Uuid,
    lock: bool,
) -> Result<QueueRow, DispatchError> {
    let q = if lock {
        "SELECT * FROM spector_dispatch_queue WHERE tenant_id=$1 AND trip_id=$2 FOR UPDATE"
    } else {
        "SELECT * FROM spector_dispatch_queue WHERE tenant_id=$1 AND trip_id=$2"
    };
    sqlx::query_as(q)
        .bind(t)
        .bind(id)
        .fetch_optional(conn)
        .await
        .map_err(error)?
        .ok_or(DispatchError::NotFound)
}

async fn airport_policies(
    conn: &mut PgConnection,
    t: Uuid,
    now: i64,
) -> Result<Vec<Policy>, DispatchError> {
    let policies: Vec<Json<Policy>> = sqlx::query_scalar(
        "SELECT policy FROM spector_mobility_policies WHERE tenant_id=$1 AND retired_at_ms IS NULL
        AND valid_from_ms<=$2 AND valid_until_ms>$2 AND policy->'service'->>'kind'='airport_queue' LIMIT 257")
        .bind(t).bind(now).fetch_all(conn).await.map_err(error)?;
    if policies.len() > 256 {
        return Err(DispatchError::Unavailable);
    }
    Ok(policies.into_iter().map(|p| p.0).collect())
}
async fn is_airport(
    conn: &mut PgConnection,
    t: Uuid,
    trip: &Trip,
    policies: &[Policy],
) -> Result<bool, DispatchError> {
    for p in policies {
        if p.airport()
            .map_err(|_| DispatchError::Internal)?
            .pickup
            .contains(trip.request.pickup)
        {
            return Ok(true);
        }
    }
    // After a FIFO assignment is released, the same trip stays on FIFO.
    let claimed: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM spector_airport_claims WHERE tenant_id=$1 AND trip_id=$2)",
    )
    .bind(t)
    .bind(trip.request.id)
    .fetch_one(conn)
    .await
    .map_err(error)?;
    Ok(claimed)
}

pub(super) async fn enroll(
    store: &PostgresStore,
    tenant: TenantId,
    id: Uuid,
    request: QueueRequest,
) -> Result<QueueView, DispatchError> {
    request.validate()?;
    if id.is_nil() {
        return Err(DispatchError::Invalid("nil trip ID"));
    }
    let t = tenant.as_uuid();
    let mut tx = store.pool.begin().await.map_err(error)?;
    // Serialized admission per tenant, not a global lock or solver lock.
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1::text,904))")
        .bind(t)
        .execute(&mut *tx)
        .await
        .map_err(error)?;
    let trip = load(&mut tx, t, id, true).await?;
    match row(&mut tx, t, id, true).await {
        Ok(existing) => {
            if existing.request.0 != request {
                return Err(DispatchError::Conflict);
            }
            let v = existing.view(&trip);
            tx.commit().await.map_err(error)?;
            return Ok(v);
        }
        Err(DispatchError::NotFound) => {}
        Err(e) => return Err(e),
    }
    request
        .dispatch(request.queue_id, request.expected_revision)
        .query(&trip)?;
    let now = clock(&mut tx).await?;
    let policies = airport_policies(&mut tx, t, now).await?;
    if is_airport(&mut tx, t, &trip, &policies).await? {
        return Err(DispatchError::Invalid(
            "airport pickup requires FIFO mobility dispatch",
        ));
    }
    let deadline_ok: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM spector_trip_control WHERE tenant_id=$1 AND trip_id=$2 AND assignment_attempts<3 AND request_deadline_ms>$3)")
        .bind(t).bind(id).bind(now).fetch_one(&mut *tx).await.map_err(error)?;
    if !deadline_ok {
        return Err(DispatchError::Conflict);
    }
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM spector_dispatch_queue q JOIN spector_trips t ON t.tenant_id=q.tenant_id AND t.id=q.trip_id WHERE q.tenant_id=$1 AND q.enabled AND t.state IN ('requested','assigned','accepted','arrived','in_progress')")
        .bind(t).fetch_one(&mut *tx).await.map_err(error)?;
    if n >= QUEUE_MAX_PENDING {
        return Err(DispatchError::Unavailable);
    }
    let changed = sqlx::query("INSERT INTO spector_dispatch_queue(tenant_id,trip_id,queue_id,region,graph_sha256,request,enqueued_at_ms,next_at_ms) VALUES($1,$2,$3,$4,$5,$6,$7,$7) ON CONFLICT DO NOTHING")
        .bind(t).bind(id).bind(request.queue_id).bind(&request.region).bind(&request.graph_sha256).bind(Json(&request)).bind(now)
        .execute(&mut *tx).await.map_err(error)?.rows_affected();
    if changed != 1 {
        return Err(DispatchError::Conflict);
    }
    let result = row(&mut tx, t, id, false).await?.view(&trip);
    tx.commit().await.map_err(error)?;
    Ok(result)
}
pub(super) async fn view(
    store: &PostgresStore,
    tenant: TenantId,
    id: Uuid,
) -> Result<QueueView, DispatchError> {
    let t = tenant.as_uuid();
    let mut tx = store.pool.begin().await.map_err(error)?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *tx)
        .await
        .map_err(error)?;
    let trip = load(&mut tx, t, id, false).await?;
    let v = row(&mut tx, t, id, false).await?.view(&trip);
    tx.commit().await.map_err(error)?;
    Ok(v)
}
pub(super) async fn toggle(
    store: &PostgresStore,
    tenant: TenantId,
    id: Uuid,
    toggle: QueueToggle,
) -> Result<QueueView, DispatchError> {
    let t = tenant.as_uuid();
    let mut tx = store.pool.begin().await.map_err(error)?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1::text,904))")
        .bind(t)
        .execute(&mut *tx)
        .await
        .map_err(error)?;
    let trip = load(&mut tx, t, id, true).await?;
    let current = row(&mut tx, t, id, true).await?;
    if current.request.queue_id != toggle.queue_id {
        return Err(DispatchError::Conflict);
    }
    if current.enabled != toggle.enabled {
        // Resume cannot bypass the original cap/deadline; pause invalidates
        // any in-flight planner's lease, not the active trip assignment.
        if toggle.enabled {
            if trip.state.terminal() {
                return Err(DispatchError::Conflict);
            }
            let n:i64=sqlx::query_scalar("SELECT count(*) FROM spector_dispatch_queue q JOIN spector_trips t ON t.tenant_id=q.tenant_id AND t.id=q.trip_id WHERE q.tenant_id=$1 AND q.enabled AND t.state IN ('requested','assigned','accepted','arrived','in_progress')")
                .bind(t).fetch_one(&mut *tx).await.map_err(error)?;
            if n >= QUEUE_MAX_PENDING {
                return Err(DispatchError::Unavailable);
            }
            let now = clock(&mut tx).await?;
            let policies = airport_policies(&mut tx, t, now).await?;
            if is_airport(&mut tx, t, &trip, &policies).await? {
                return Err(DispatchError::Invalid(
                    "airport pickup requires FIFO mobility dispatch",
                ));
            }
        }
        sqlx::query("UPDATE spector_dispatch_queue SET enabled=$3,attempt_id=NULL,batch_id=NULL,lease_until_ms=NULL,next_at_ms=$4 WHERE tenant_id=$1 AND trip_id=$2")
            .bind(t).bind(id).bind(toggle.enabled).bind(clock(&mut tx).await?).execute(&mut *tx).await.map_err(error)?;
    }
    let v = row(&mut tx, t, id, false).await?.view(&trip);
    tx.commit().await.map_err(error)?;
    Ok(v)
}
pub(super) async fn history(
    store: &PostgresStore,
    tenant: TenantId,
    id: Uuid,
    q: QueueHistoryQuery,
) -> Result<QueueHistory, DispatchError> {
    let after = q.after_sequence.unwrap_or(0);
    if after < 0 || !(1..=100).contains(&q.limit) {
        return Err(DispatchError::Invalid("invalid queue history cursor"));
    }
    let t = tenant.as_uuid();
    let mut conn = store.pool.acquire().await.map_err(error)?;
    row(&mut conn, t, id, false).await?;
    let mut items:Vec<(i64,Json<QueueAttempt>)>=sqlx::query_as("SELECT sequence,result FROM spector_dispatch_queue_attempts WHERE tenant_id=$1 AND trip_id=$2 AND sequence>$3 ORDER BY sequence LIMIT $4")
        .bind(t).bind(id).bind(after).bind(i64::from(q.limit)+1).fetch_all(&mut *conn).await.map_err(error)?;
    let has_more = items.len() > q.limit as usize;
    items.truncate(q.limit as usize);
    let next_after_sequence = if has_more {
        items.last().map(|r| r.0)
    } else {
        None
    };
    Ok(QueueHistory {
        items: items.into_iter().map(|r| r.1 .0).collect(),
        next_after_sequence,
        has_more,
    })
}

// One region/graph/tenant per batch. Oldest ready request first, bounded
// retry backoff lets a later ready request progress if older ones lack supply.
pub(super) async fn claim(
    store: &PostgresStore,
    limit: u32,
) -> Result<Option<WorkBatch>, DispatchError> {
    if !(1..=QUEUE_MAX_BATCH).contains(&limit) {
        return Err(DispatchError::Invalid("invalid queue batch limit"));
    }
    let mut tx = store.pool.begin().await.map_err(error)?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ")
        .execute(&mut *tx)
        .await
        .map_err(error)?;
    let now = clock(&mut tx).await?;
    let first:Option<(Uuid,String,String)>=sqlx::query_as(
        "SELECT q.tenant_id,q.region,q.graph_sha256 FROM spector_dispatch_queue q
         JOIN spector_trips t ON t.tenant_id=q.tenant_id AND t.id=q.trip_id
         JOIN spector_trip_control c ON c.tenant_id=q.tenant_id AND c.trip_id=q.trip_id
         WHERE q.enabled AND q.pending AND q.next_at_ms <= $1 AND (q.lease_until_ms IS NULL OR q.lease_until_ms <= $1)
           AND t.state='requested' AND c.request_deadline_ms>$1 AND c.assignment_attempts<3
         ORDER BY q.next_at_ms,q.enqueued_at_ms,q.tenant_id,q.trip_id LIMIT 1 FOR UPDATE OF q SKIP LOCKED")
         .bind(now).fetch_optional(&mut *tx).await.map_err(error)?;
    let Some((t, region, graph)) = first else {
        tx.commit().await.map_err(error)?;
        return Ok(None);
    };
    let tenant = TenantId::new(t).map_err(|_| DispatchError::Internal)?;
    let ids:Vec<Uuid>=sqlx::query_scalar(
        "SELECT q.trip_id FROM spector_dispatch_queue q JOIN spector_trips t ON t.tenant_id=q.tenant_id AND t.id=q.trip_id
         JOIN spector_trip_control c ON c.tenant_id=q.tenant_id AND c.trip_id=q.trip_id
         WHERE q.tenant_id=$1 AND q.region=$2 AND q.graph_sha256=$3 AND q.enabled AND q.pending AND q.next_at_ms<=$4
           AND (q.lease_until_ms IS NULL OR q.lease_until_ms<=$4)
           AND t.state='requested' AND c.request_deadline_ms>$4 AND c.assignment_attempts<3
         ORDER BY q.enqueued_at_ms,q.trip_id LIMIT $5 FOR UPDATE OF q SKIP LOCKED")
        .bind(t).bind(region).bind(graph).bind(now).bind(i64::from(limit)).fetch_all(&mut *tx).await.map_err(error)?;
    let batch_id = Uuid::new_v4();
    let policies = airport_policies(&mut tx, t, now).await?;
    let mut items = Vec::with_capacity(ids.len());
    for id in ids {
        let q = row(&mut tx, t, id, false).await?;
        let request = q.request.0;
        let trip = load(&mut tx, t, id, false).await?;
        let attempt_id = Uuid::new_v4();
        let mut prior_offer_exclusions = 0;
        let (candidates, blocked) = if is_airport(&mut tx, t, &trip, &policies).await? {
            (None, Some(QueueResult::AirportPolicy))
        } else {
            let query = request.dispatch(attempt_id, trip.revision).query(&trip)?;
            match census_at(&mut tx, tenant, query, now).await {
                Ok(mut c) => {
                    // Don't repeatedly offer the same booking to a driver
                    // that already declined, timed out or was released.
                    let offered: Vec<Uuid> = sqlx::query_scalar(
                        "SELECT DISTINCT (result->'assignment'->>'driver_id')::uuid FROM spector_trip_journal
                         WHERE tenant_id=$1 AND trip_id=$2 AND command->'transition'->>'action'='assign'")
                        .bind(t).bind(id).fetch_all(&mut *tx).await.map_err(error)?;
                    let before = c.candidates.len();
                    c.candidates
                        .retain(|candidate| !offered.contains(&candidate.driver_id));
                    prior_offer_exclusions = before - c.candidates.len();
                    c.candidates.truncate(query.limit as usize);
                    (Some(c), None)
                }
                Err(spector_fleet::FleetError::Budget) => {
                    (None, Some(QueueResult::PlanningUnavailable))
                }
                Err(e) => return Err(e.into()),
            }
        };
        sqlx::query("UPDATE spector_dispatch_queue SET attempt_id=$3,batch_id=$4,lease_until_ms=$5,attempt_count=attempt_count+1 WHERE tenant_id=$1 AND trip_id=$2")
            .bind(t).bind(id).bind(attempt_id).bind(batch_id).bind(now+QUEUE_LEASE_MS).execute(&mut *tx).await.map_err(error)?;
        items.push(WorkItem {
            request,
            attempt_id,
            trip,
            candidates,
            blocked,
            prior_offer_exclusions,
        });
    }
    tx.commit().await.map_err(error)?;
    Ok(Some(WorkBatch {
        tenant,
        batch_id,
        evaluated_at_ms: now,
        items,
    }))
}

pub(super) async fn finish(
    store: &PostgresStore,
    tenant: TenantId,
    c: QueueCompletion,
) -> Result<QueueAttempt, DispatchError> {
    let t = tenant.as_uuid();
    let id = c.trip_id;
    let mut tx = store.pool.begin().await.map_err(error)?;
    let trip = load(&mut tx, t, id, true).await?;
    let q = row(&mut tx, t, id, true).await?;
    // A committed retry returns the original audit record, including if the
    // caller lost its response. Attempt UUID is minted by the worker.
    if let Some(Json(old))=sqlx::query_scalar::<_,Json<QueueAttempt>>("SELECT result FROM spector_dispatch_queue_attempts WHERE tenant_id=$1 AND trip_id=$2 AND attempt_id=$3")
        .bind(t).bind(id).bind(c.attempt_id).fetch_optional(&mut *tx).await.map_err(error)? {
        tx.commit().await.map_err(error)?;return Ok(old)
    }
    let now = clock(&mut tx).await?;
    if !q.enabled
        || q.attempt_id != Some(c.attempt_id)
        || q.batch_id != Some(c.batch_id)
        || q.lease_until_ms.is_none_or(|e| e <= now)
    {
        return Err(DispatchError::Conflict);
    }
    let mut result = c.result;
    let mut selected = c.selected_index;
    if trip.state != TripState::Requested || trip.revision != c.expected_revision {
        result = QueueResult::TripChanged;
        selected = None;
    }
    if selected.is_some() {
        if result != QueueResult::Assigned {
            return Err(DispatchError::Internal);
        }
        let policies = airport_policies(&mut tx, t, now).await?;
        if is_airport(&mut tx, t, &trip, &policies).await? {
            result = QueueResult::AirportPolicy;
            selected = None;
        }
    }
    if let Some(plan) = &c.plan {
        if plan.trip_id != id
            || plan.request != q.request.dispatch(c.attempt_id, c.expected_revision)
            || plan.evaluated_at_ms != c.evaluated_at_ms
        {
            return Err(DispatchError::Internal);
        }
    }
    if result == QueueResult::Assigned {
        let plan = c.plan.as_ref().ok_or(DispatchError::Internal)?;
        if selected.is_none() {
            return Err(DispatchError::Internal);
        }
        // Same authoritative guard/claim/journal/outbox as legacy single dispatch.
        persist_plan(&mut tx, t, trip, plan, selected, AssignmentSource::Queue).await?;
    } else if let Some(plan) = &c.plan {
        if plan.ranked.is_empty() && result == QueueResult::from(plan.disposition) {
            persist_plan(&mut tx, t, trip, plan, None, AssignmentSource::Queue).await?;
        }
    }
    let committed = clock(&mut tx).await?;
    let attempt = QueueAttempt {
        sequence: q.attempt_count,
        attempt_id: c.attempt_id,
        batch_id: c.batch_id,
        trip_id: id,
        trip_revision: c.expected_revision,
        graph_sha256: q.request.graph_sha256.clone(),
        policy: QUEUE_POLICY.into(),
        evaluated_at_ms: c.evaluated_at_ms,
        committed_at_ms: committed,
        result: result.clone(),
        plan: c.plan,
        selected_index: selected,
        prior_offer_exclusions: c.prior_offer_exclusions,
        batch: c.batch,
    };
    sqlx::query("INSERT INTO spector_dispatch_queue_attempts(tenant_id,trip_id,attempt_id,sequence,result) VALUES($1,$2,$3,$4,$5)")
        .bind(t).bind(id).bind(c.attempt_id).bind(q.attempt_count).bind(Json(&attempt)).execute(&mut *tx).await.map_err(error)?;
    sqlx::query("UPDATE spector_dispatch_queue SET attempt_id=NULL,batch_id=NULL,lease_until_ms=NULL,last_result=$3,next_at_ms=$4 WHERE tenant_id=$1 AND trip_id=$2")
        .bind(t).bind(id).bind(Json(&result)).bind(committed+result.retry_delay_ms(q.attempt_count)).execute(&mut *tx).await.map_err(error)?;
    tx.commit().await.map_err(error)?;
    Ok(attempt)
}
