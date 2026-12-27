//! Persist a dispatch decision and reuse the trip engine's atomic claim.
use crate::{
    fleet::locked_trip_candidate,
    trip::{clock, load, persist_transition},
    PostgresStore,
};
use async_trait::async_trait;
use spector_core::TenantId;
use spector_dispatch::*;
use spector_trip::{Action, Assignment, Command, TripError};
use sqlx::{types::Json, FromRow, PgConnection};
use uuid::Uuid;

fn error(e: sqlx::Error) -> DispatchError {
    crate::db_error(e);
    DispatchError::Unavailable
}
#[derive(FromRow)]
struct Row {
    request: Json<DispatchRequest>,
    decision: Json<Decision>,
}
async fn lookup(
    conn: &mut PgConnection,
    tenant: Uuid,
    trip: Uuid,
    dispatch: Uuid,
) -> Result<Option<Decision>, DispatchError> {
    let row=sqlx::query_as::<_,Row>("SELECT request,decision FROM spector_dispatch_decisions WHERE tenant_id=$1 AND trip_id=$2 AND dispatch_id=$3")
        .bind(tenant).bind(trip).bind(dispatch).fetch_optional(conn).await.map_err(error)?;
    row.map(|r| {
        if r.decision.plan.request != r.request.0
            || r.decision.plan.trip_id != trip
            || r.decision.trip.request.id != trip
            || r.request.dispatch_id != dispatch
        {
            return Err(DispatchError::Internal);
        }
        Ok(r.decision.0)
    })
    .transpose()
}
mod queue;

async fn persist_plan(
    conn: &mut PgConnection,
    t: Uuid,
    trip: spector_trip::Trip,
    plan: &Plan,
    selected_index: Option<usize>,
    source: AssignmentSource,
) -> Result<Decision, DispatchError> {
    let q = plan.request.query(&trip)?;
    if plan.schema_version != SCHEMA
        || plan.policy != POLICY
        || plan.considered != plan.unreachable + plan.above_pickup_limit + plan.ranked.len()
        || plan.considered > plan.request.candidate_limit as usize
        || (plan.disposition == Disposition::Ranked) != (!plan.ranked.is_empty())
    {
        return Err(DispatchError::Internal);
    }
    let now = clock(&mut *conn).await?;
    if plan.evaluated_at_ms <= 0
        || !(0..=PLAN_TTL_MS).contains(&now.saturating_sub(plan.evaluated_at_ms))
    {
        return Err(DispatchError::SupplyChanged);
    }
    plan.validate_eta_commit(now)?;
    let (trip, command, committed_at_ms) = if let Some(index) = selected_index {
        let selected = plan.ranked.get(index).ok_or(DispatchError::Internal)?;
        let (candidate, now) = locked_trip_candidate(
            &mut *conn,
            t,
            selected.session_id,
            selected.session_revision,
            q,
        )
        .await?;
        if !selected.matches(&candidate)
            || !(0..=PLAN_TTL_MS).contains(&now.saturating_sub(plan.evaluated_at_ms))
        {
            return Err(DispatchError::SupplyChanged);
        }
        plan.validate_eta_commit(now)?;
        // Existing trip uniqueness indexes are authoritative. The early
        // claim check avoids a failed SQL write in the common race case.
        let claimed:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM spector_trips WHERE tenant_id=$1 AND state IN ('assigned','accepted','arrived','in_progress') AND (driver_id=$2 OR vehicle_id=$3 OR session_id=$4))")
                .bind(t).bind(candidate.driver_id).bind(candidate.vehicle_id).bind(candidate.session_id)
                .fetch_one(&mut *conn).await.map_err(error)?;
        if claimed {
            return Err(DispatchError::SupplyChanged);
        }
        let command = Command {
            command_id: Uuid::new_v4(),
            expected_revision: trip.revision,
            transition: Action::Assign {
                session_id: candidate.session_id,
                expected_session_revision: candidate.session_revision,
                max_pickup_distance_m: f64::from(plan.request.radius_m),
            },
        };
        let next = trip.transition(
            &command,
            now,
            Some(Assignment {
                session_id: candidate.session_id,
                session_revision: candidate.session_revision,
                fleet_id: candidate.fleet_id,
                driver_id: candidate.driver_id,
                vehicle_id: candidate.vehicle_id,
            }),
        )?;
        persist_transition(&mut *conn, t, &next, &command)
            .await
            .map_err(|e| match e {
                TripError::Conflict => DispatchError::SupplyChanged,
                other => other.into(),
            })?;
        crate::eta_decisions::attach_promise(conn, t, &next, plan, index, source, None).await?;
        (next, Some(command), now)
    } else {
        if !plan.ranked.is_empty() || plan.disposition == Disposition::Ranked {
            return Err(DispatchError::Internal);
        }
        (trip, None, now)
    };
    let decision = Decision {
        plan: plan.clone(),
        selected_index,
        trip,
        command,
        committed_at_ms,
    };
    sqlx::query("INSERT INTO spector_dispatch_decisions(tenant_id,trip_id,dispatch_id,request,decision,committed_at_ms) VALUES($1,$2,$3,$4,$5,$6)")
            .bind(t).bind(plan.trip_id).bind(plan.request.dispatch_id).bind(Json(&plan.request))
            .bind(Json(&decision)).bind(committed_at_ms).execute(&mut *conn).await.map_err(error)?;
    Ok(decision)
}

#[async_trait]
impl DispatchStore for PostgresStore {
    async fn dispatch_lookup(
        &self,
        tenant: TenantId,
        trip_id: Uuid,
        dispatch_id: Uuid,
    ) -> Result<Option<Decision>, DispatchError> {
        if trip_id.is_nil() || dispatch_id.is_nil() {
            return Err(DispatchError::Invalid("nil trip or dispatch ID"));
        }
        let mut conn = self.pool.acquire().await.map_err(error)?;
        lookup(&mut conn, tenant.as_uuid(), trip_id, dispatch_id).await
    }
    async fn dispatch_commit(
        &self,
        tenant: TenantId,
        plan: &Plan,
        selected_index: Option<usize>,
    ) -> Result<Outcome, DispatchError> {
        plan.request.validate()?;
        let t = tenant.as_uuid();
        let mut tx = self.pool.begin().await.map_err(error)?;
        let trip = load(&mut tx, t, plan.trip_id, true).await?;
        if let Some(decision) = lookup(&mut tx, t, plan.trip_id, plan.request.dispatch_id).await? {
            if decision.plan.request != plan.request {
                return Err(DispatchError::Conflict);
            }
            tx.commit().await.map_err(error)?;
            return Ok(Outcome {
                decision,
                replayed: true,
            });
        }
        if selected_index.is_some_and(|i| i >= MAX_CLAIM_ATTEMPTS) {
            return Err(DispatchError::Internal);
        }
        let decision = persist_plan(
            &mut tx,
            t,
            trip,
            plan,
            selected_index,
            AssignmentSource::Direct,
        )
        .await?;
        tx.commit().await.map_err(error)?;
        Ok(Outcome {
            decision,
            replayed: false,
        })
    }
    async fn queue_enroll(
        &self,
        tenant: TenantId,
        trip: Uuid,
        request: QueueRequest,
    ) -> Result<QueueView, DispatchError> {
        queue::enroll(self, tenant, trip, request).await
    }
    async fn queue_view(&self, tenant: TenantId, trip: Uuid) -> Result<QueueView, DispatchError> {
        queue::view(self, tenant, trip).await
    }
    async fn queue_toggle(
        &self,
        tenant: TenantId,
        trip: Uuid,
        toggle: QueueToggle,
    ) -> Result<QueueView, DispatchError> {
        queue::toggle(self, tenant, trip, toggle).await
    }
    async fn queue_history(
        &self,
        tenant: TenantId,
        trip: Uuid,
        query: QueueHistoryQuery,
    ) -> Result<QueueHistory, DispatchError> {
        queue::history(self, tenant, trip, query).await
    }
    async fn queue_claim(&self, limit: u32) -> Result<Option<WorkBatch>, DispatchError> {
        queue::claim(self, limit).await
    }
    async fn queue_finish(
        &self,
        tenant: TenantId,
        completion: QueueCompletion,
    ) -> Result<QueueAttempt, DispatchError> {
        queue::finish(self, tenant, completion).await
    }
    async fn eta_state(&self, t: TenantId, id: Uuid) -> Result<EtaState, DispatchError> {
        crate::eta_decisions::state(self, t, id).await
    }
    async fn eta_report(&self, t: TenantId, q: EtaReportQuery) -> Result<EtaReport, DispatchError> {
        crate::eta_decisions::calibration_report(self, t, q).await
    }
    async fn dispatch_ready(&self) -> Result<(), DispatchError> {
        for table in [
            "SELECT 1 FROM spector_dispatch_decisions LIMIT 1",
            "SELECT 1 FROM spector_dispatch_queue LIMIT 1",
            "SELECT 1 FROM spector_dispatch_queue_attempts LIMIT 1",
            "SELECT 1 FROM spector_eta_observations LIMIT 1",
        ] {
            sqlx::query(table)
                .execute(&self.pool)
                .await
                .map_err(error)?;
        }
        Ok(())
    }
}
