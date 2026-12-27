//! Tenant-scoped coverage and analysis over a consistent PostgreSQL MVCC snapshot.
mod positioning;
use crate::{db_error, fleet::census_at, PostgresStore};
use async_trait::async_trait;
use spector_core::{DomainError, RuntimeMode, TenantId};
use spector_demand::*;
use spector_fleet::FleetError;
use spector_telemetry::Coordinate;
use sqlx::{types::Json, PgConnection};

async fn now_ms(conn: &mut PgConnection) -> Result<i64, DomainError> {
    sqlx::query_scalar("SELECT floor(extract(epoch FROM transaction_timestamp())*1000)::bigint")
        .fetch_one(conn)
        .await
        .map_err(db_error)
}
async fn mode_check(conn: &mut PgConnection, mode: RuntimeMode) -> Result<(), DomainError> {
    let bound: Option<String> =
        sqlx::query_scalar("SELECT mode FROM spector_runtime_identity WHERE singleton=true")
            .fetch_optional(conn)
            .await
            .map_err(db_error)?;
    if bound.as_deref() != Some(mode.as_str()) {
        return Err(DomainError::Conflict);
    }
    Ok(())
}
async fn complete(
    conn: &mut PgConnection,
    tenant: TenantId,
    start: i64,
    mode: RuntimeMode,
) -> Result<bool, DomainError> {
    let m: Option<String> = sqlx::query_scalar(
        "SELECT mode FROM spector_demand_coverage WHERE tenant_id=$1 AND slot_start_ms=$2",
    )
    .bind(tenant.as_uuid())
    .bind(start)
    .fetch_optional(conn)
    .await
    .map_err(db_error)?;
    match m {
        Some(m) if m == mode.as_str() => Ok(true),
        Some(_) => Err(DomainError::Conflict),
        None => Ok(false),
    }
}
async fn counts(
    conn: &mut PgConnection,
    tenant: TenantId,
    req: &AnalysisRequest,
    window: Window,
) -> Result<Vec<u32>, DomainError> {
    // Bounded rows for an entire tenant/class/slot; never silently subsample.
    // Only pickup coordinates are inspected; no identities leave the database layer.
    let points:Vec<Json<Coordinate>>=sqlx::query_scalar(
        "SELECT request->'pickup' FROM spector_trips
         WHERE tenant_id=$1 AND request->>'service_class'=$2 AND created_at_ms >= $3 AND created_at_ms < $4
         ORDER BY created_at_ms,id LIMIT $5")
        .bind(tenant.as_uuid()).bind(req.service_class.as_str()).bind(window.start_ms).bind(window.end_ms)
        .bind((MAX_REQUESTS_PER_SLOT+1) as i64).fetch_all(conn).await.map_err(db_error)?;
    if points.len() > MAX_REQUESTS_PER_SLOT {
        return Err(DomainError::Invalid("demand slot request budget exceeded"));
    }
    let mut result = vec![0; req.zones.len()];
    for Json(p) in points {
        if p.validate().is_err() || !p.in_saudi_envelope() {
            return Err(DomainError::Internal);
        }
        if let Some(i) = req.zones.iter().position(|z| z.contains(p)) {
            result[i] += 1;
        }
    }
    Ok(result)
}

#[async_trait]
impl DemandStore for PostgresStore {
    async fn demand_coverage(
        &self,
        tenant: TenantId,
        req: CoverageRequest,
        mode: RuntimeMode,
    ) -> Result<CoverageReceipt, DomainError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        mode_check(&mut tx, mode).await?;
        let now = now_ms(&mut tx).await?;
        req.validate(now)?;
        let inserted=sqlx::query("INSERT INTO spector_demand_coverage(tenant_id,slot_start_ms,evidence_ref,mode,recorded_at_ms) VALUES($1,$2,$3,$4,$5) ON CONFLICT DO NOTHING")
            .bind(tenant.as_uuid()).bind(req.slot_start_ms).bind(&req.evidence_ref).bind(mode.as_str()).bind(now)
            .execute(&mut *tx).await.map_err(db_error)?.rows_affected()==1;
        let (reference,stored_mode,recorded_at_ms):(String,String,i64)=sqlx::query_as("SELECT evidence_ref,mode,recorded_at_ms FROM spector_demand_coverage WHERE tenant_id=$1 AND slot_start_ms=$2")
            .bind(tenant.as_uuid()).bind(req.slot_start_ms).fetch_one(&mut *tx).await.map_err(db_error)?;
        if reference != req.evidence_ref || stored_mode != mode.as_str() {
            return Err(DomainError::Conflict);
        }
        tx.commit().await.map_err(db_error)?;
        Ok(CoverageReceipt {
            slot_start_ms: req.slot_start_ms,
            evidence_ref: reference,
            recorded_at_ms,
            runtime_mode: mode,
            replayed: !inserted,
        })
    }
    async fn demand_analysis(
        &self,
        tenant: TenantId,
        req: AnalysisRequest,
        mode: RuntimeMode,
    ) -> Result<Analysis, DomainError> {
        req.validate()?;
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
        mode_check(&mut tx, mode).await?;
        let now = now_ms(&mut tx).await?;
        let windows = schedule(now)?;
        let previous_complete = complete(&mut tx, tenant, windows.previous.start_ms, mode).await?;
        let previous = counts(&mut tx, tenant, &req, windows.previous).await?;
        let current = counts(&mut tx, tenant, &req, windows.current_observed).await?;
        let mut inputs: Vec<_> = previous
            .into_iter()
            .zip(current)
            .map(|(p, c)| ZoneInput {
                previous_requests: p,
                previous_complete,
                current_requests: c,
                comparable_requests: [None; 4],
                available_vehicles: None,
                supply_censored: false,
            })
            .collect();
        for (i, w) in windows.comparable.into_iter().enumerate() {
            if complete(&mut tx, tenant, w.start_ms, mode).await? {
                for (input, n) in inputs
                    .iter_mut()
                    .zip(counts(&mut tx, tenant, &req, w).await?)
                {
                    input.comparable_requests[i] = Some(n);
                }
            }
        }
        for (zone, input) in req.zones.iter().zip(inputs.iter_mut()) {
            match census_at(
                &mut tx,
                tenant,
                zone.candidate_query(req.service_class),
                now,
            )
            .await
            {
                Ok(result) => {
                    input.available_vehicles = Some(
                        result
                            .candidates
                            .iter()
                            .filter(|c| zone.contains(c.coordinate))
                            .count() as u32,
                    );
                }
                Err(FleetError::Budget) => input.supply_censored = true,
                Err(FleetError::Internal) => return Err(DomainError::Internal),
                Err(_) => return Err(DomainError::Unavailable),
            }
        }
        tx.commit().await.map_err(db_error)?;
        analyze(req, mode, now, inputs)
    }
    async fn positioning_publish(
        &self,
        t: TenantId,
        p: PositioningPolicy,
        mode: RuntimeMode,
    ) -> Result<PolicyReceipt, DomainError> {
        positioning::publish(self, t, p, mode).await
    }
    async fn positioning_offline(
        &self,
        t: TenantId,
        o: OfflineObservation,
        mode: RuntimeMode,
    ) -> Result<OfflineReceipt, DomainError> {
        positioning::offline(self, t, o, mode).await
    }
    async fn positioning_input(
        &self,
        t: TenantId,
        r: PolicyRef,
        mode: RuntimeMode,
    ) -> Result<PositioningInput, DomainError> {
        positioning::input(self, t, r, mode).await
    }
    async fn positioning_supply(
        &self,
        t: TenantId,
        r: PolicyRef,
        mode: RuntimeMode,
    ) -> Result<(i64, PositioningPolicy, Vec<ZoneSupply>), DomainError> {
        positioning::refresh(self, t, r, mode).await
    }
    async fn market_balance_input(
        &self,
        t: TenantId,
        r: PolicyRef,
        mode: RuntimeMode,
    ) -> Result<MarketBalanceInput, DomainError> {
        positioning::market_balance(self, t, r, mode).await
    }
    async fn demand_ready(&self) -> Result<(), DomainError> {
        sqlx::query("SELECT 1 FROM spector_demand_coverage LIMIT 1")
            .execute(&self.pool)
            .await
            .map_err(db_error)?;
        sqlx::query("SELECT 1 FROM spector_positioning_policies LIMIT 1")
            .execute(&self.pool)
            .await
            .map_err(db_error)?;
        sqlx::query("SELECT 1 FROM spector_offline_demand LIMIT 1")
            .execute(&self.pool)
            .await
            .map_err(db_error)?;
        Ok(())
    }
}
