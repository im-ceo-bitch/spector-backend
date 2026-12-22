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
        let q = plan.request.query(&trip)?;
        if plan.schema_version != SCHEMA
            || plan.policy != POLICY
            || plan.considered != plan.unreachable + plan.above_pickup_limit + plan.ranked.len()
            || plan.considered > plan.request.candidate_limit as usize
            || (plan.disposition == Disposition::Ranked) != (!plan.ranked.is_empty())
        {
            return Err(DispatchError::Internal);
        }
        let now = clock(&mut tx).await?;
        if plan.evaluated_at_ms <= 0
            || !(0..=PLAN_TTL_MS).contains(&now.saturating_sub(plan.evaluated_at_ms))
        {
            return Err(DispatchError::SupplyChanged);
        }
        let (trip, command, committed_at_ms) = if let Some(index) = selected_index {
            if index >= MAX_CLAIM_ATTEMPTS {
                return Err(DispatchError::Internal);
            }
            let selected = plan.ranked.get(index).ok_or(DispatchError::Internal)?;
            let (candidate, now) = locked_trip_candidate(
                &mut tx,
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
            // Existing trip uniqueness indexes are authoritative. The early
            // claim check avoids a failed SQL write in the common race case.
            let claimed:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM spector_trips WHERE tenant_id=$1 AND state IN ('assigned','accepted','arrived','in_progress') AND (driver_id=$2 OR vehicle_id=$3 OR session_id=$4))")
                .bind(t).bind(candidate.driver_id).bind(candidate.vehicle_id).bind(candidate.session_id)
                .fetch_one(&mut *tx).await.map_err(error)?;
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
            persist_transition(&mut tx, t, &next, &command)
                .await
                .map_err(|e| match e {
                    TripError::Conflict => DispatchError::SupplyChanged,
                    other => other.into(),
                })?;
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
            .bind(Json(&decision)).bind(committed_at_ms).execute(&mut *tx).await.map_err(error)?;
        tx.commit().await.map_err(error)?;
        Ok(Outcome {
            decision,
            replayed: false,
        })
    }
    async fn dispatch_ready(&self) -> Result<(), DispatchError> {
        sqlx::query("SELECT 1 FROM spector_dispatch_decisions LIMIT 1")
            .execute(&self.pool)
            .await
            .map_err(error)?;
        Ok(())
    }
}
