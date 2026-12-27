//! Tenant-scoped fares. Trip row is the serialization point for issue,
//! acceptance and finalization; tariff rows serialize retirement/issuance.
use crate::{
    trip::{clock, load},
    PostgresStore,
};
use async_trait::async_trait;
use spector_core::{RuntimeMode, TenantId};
use spector_pricing::*;
use sqlx::{types::Json, FromRow, PgConnection};
use uuid::Uuid;

mod intelligence;

fn error(e: sqlx::Error) -> FareError {
    if e.as_database_error()
        .is_some_and(|e| e.code().as_deref() == Some("23505"))
    {
        return FareError::Conflict;
    }
    crate::db_error(e);
    FareError::Unavailable
}
fn valid(id: Uuid) -> Result<(), FareError> {
    if id.is_nil() {
        Err(FareError::Invalid("nil fare ID"))
    } else {
        Ok(())
    }
}
pub(crate) async fn mode(conn: &mut PgConnection) -> Result<RuntimeMode, FareError> {
    let v: Option<String> =
        sqlx::query_scalar("SELECT mode FROM spector_runtime_identity WHERE singleton=true")
            .fetch_optional(conn)
            .await
            .map_err(error)?;
    v.ok_or(FareError::Unavailable)?
        .parse()
        .map_err(|_| FareError::Internal)
}
#[derive(FromRow)]
struct TariffRow {
    tariff: Json<Tariff>,
    retired_at_ms: Option<i64>,
}
impl TariffRow {
    fn record(self) -> TariffRecord {
        TariffRecord {
            tariff: self.tariff.0,
            retired_at_ms: self.retired_at_ms,
        }
    }
}
pub(crate) async fn tariff(
    conn: &mut PgConnection,
    t: Uuid,
    id: Uuid,
    lock: bool,
) -> Result<TariffRecord, FareError> {
    valid(id)?;
    let q = if lock {
        "SELECT tariff,retired_at_ms FROM spector_fare_tariffs WHERE tenant_id=$1 AND id=$2 FOR SHARE"
    } else {
        "SELECT tariff,retired_at_ms FROM spector_fare_tariffs WHERE tenant_id=$1 AND id=$2"
    };
    let record = sqlx::query_as::<_, TariffRow>(q)
        .bind(t)
        .bind(id)
        .fetch_optional(conn)
        .await
        .map_err(error)?
        .ok_or(FareError::NotFound)?
        .record();
    if record.tariff.id != id {
        return Err(FareError::Internal);
    }
    Ok(record)
}
async fn quote(
    conn: &mut PgConnection,
    t: Uuid,
    trip: Uuid,
    id: Uuid,
) -> Result<Option<Quote>, FareError> {
    valid(trip)?;
    valid(id)?;
    let q = sqlx::query_scalar::<_, Json<Quote>>(
        "SELECT quote FROM spector_fare_quotes WHERE tenant_id=$1 AND trip_id=$2 AND quote_id=$3",
    )
    .bind(t)
    .bind(trip)
    .bind(id)
    .fetch_optional(conn)
    .await
    .map_err(error)?
    .map(|v| v.0);
    if q.as_ref()
        .is_some_and(|q| q.trip_id != trip || q.request.quote_id != id)
    {
        return Err(FareError::Internal);
    }
    Ok(q)
}
#[derive(FromRow)]
struct AgreementRow {
    acceptance: Json<Acceptance>,
    finalized: Option<Json<FinalFare>>,
}
async fn agreement(
    conn: &mut PgConnection,
    t: Uuid,
    trip: Uuid,
) -> Result<Option<Agreement>, FareError> {
    valid(trip)?;
    let r=sqlx::query_as::<_,AgreementRow>("SELECT acceptance,finalized FROM spector_fare_agreements WHERE tenant_id=$1 AND trip_id=$2")
        .bind(t).bind(trip).fetch_optional(conn).await.map_err(error)?;
    Ok(r.map(|r| Agreement {
        accepted: r.acceptance.0,
        finalized: r.finalized.map(|f| f.0),
    }))
}
#[async_trait]
impl FareStore for PostgresStore {
    async fn fare_tariff_publish(
        &self,
        tenant: TenantId,
        policy: Tariff,
    ) -> Result<Outcome<TariffRecord>, FareError> {
        let t = tenant.as_uuid();
        let mut tx = self.pool.begin().await.map_err(error)?;
        policy.validate(mode(&mut tx).await?)?;
        // Publication is rare: serialize across publishers, without an external
        // coordination service or extra extension. Quotes use row share locks.
        sqlx::query("LOCK TABLE spector_fare_tariffs IN SHARE ROW EXCLUSIVE MODE")
            .execute(&mut *tx)
            .await
            .map_err(error)?;
        match tariff(&mut tx, t, policy.id, false).await {
            Ok(record) => {
                if record.tariff != policy {
                    return Err(FareError::Conflict);
                }
                tx.commit().await.map_err(error)?;
                return Ok(Outcome {
                    item: record,
                    replayed: true,
                });
            }
            Err(FareError::NotFound) => {}
            Err(e) => return Err(e),
        }
        let conflict:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM spector_fare_tariffs WHERE tenant_id=$1 AND code=$2 AND (version >= $3 OR (valid_from_ms < $5 AND LEAST(valid_until_ms,COALESCE(retired_at_ms,valid_until_ms)) > $4)))")
            .bind(t).bind(&policy.code).bind(i64::from(policy.version)).bind(policy.valid_from_ms).bind(policy.valid_until_ms)
            .fetch_one(&mut *tx).await.map_err(error)?;
        if conflict {
            return Err(FareError::Conflict);
        }
        sqlx::query("INSERT INTO spector_fare_tariffs(tenant_id,id,code,version,valid_from_ms,valid_until_ms,tariff) VALUES($1,$2,$3,$4,$5,$6,$7)")
            .bind(t).bind(policy.id).bind(&policy.code).bind(i64::from(policy.version)).bind(policy.valid_from_ms).bind(policy.valid_until_ms).bind(Json(&policy))
            .execute(&mut *tx).await.map_err(error)?;
        tx.commit().await.map_err(error)?;
        Ok(Outcome {
            item: TariffRecord {
                tariff: policy,
                retired_at_ms: None,
            },
            replayed: false,
        })
    }
    async fn fare_tariff(&self, tenant: TenantId, id: Uuid) -> Result<TariffRecord, FareError> {
        let mut conn = self.pool.acquire().await.map_err(error)?;
        tariff(&mut conn, tenant.as_uuid(), id, false).await
    }
    async fn fare_tariff_retire(
        &self,
        tenant: TenantId,
        id: Uuid,
    ) -> Result<Outcome<TariffRecord>, FareError> {
        valid(id)?;
        let t = tenant.as_uuid();
        let mut tx = self.pool.begin().await.map_err(error)?;
        let row=sqlx::query_as::<_,TariffRow>("SELECT tariff,retired_at_ms FROM spector_fare_tariffs WHERE tenant_id=$1 AND id=$2 FOR UPDATE")
            .bind(t).bind(id).fetch_optional(&mut *tx).await.map_err(error)?.ok_or(FareError::NotFound)?;
        let mut record = row.record();
        let replayed = record.retired_at_ms.is_some();
        if !replayed {
            let now = clock(&mut tx).await?;
            sqlx::query(
                "UPDATE spector_fare_tariffs SET retired_at_ms=$3 WHERE tenant_id=$1 AND id=$2",
            )
            .bind(t)
            .bind(id)
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(error)?;
            record.retired_at_ms = Some(now);
        }
        tx.commit().await.map_err(error)?;
        Ok(Outcome {
            item: record,
            replayed,
        })
    }
    async fn fare_tariffs(
        &self,
        tenant: TenantId,
        after: Option<Uuid>,
        limit: u32,
    ) -> Result<TariffPage, FareError> {
        if !(1..=100).contains(&limit) || after.is_some_and(|v| v.is_nil()) {
            return Err(FareError::Invalid("invalid tariff page"));
        }
        let mut items=sqlx::query_as::<_,TariffRow>("SELECT tariff,retired_at_ms FROM spector_fare_tariffs WHERE tenant_id=$1 AND id>$2 ORDER BY id LIMIT $3")
            .bind(tenant.as_uuid()).bind(after.unwrap_or(Uuid::nil())).bind(i64::from(limit)+1)
            .fetch_all(&self.pool).await.map_err(error)?.into_iter().map(TariffRow::record).collect::<Vec<_>>();
        let more = items.len() > limit as usize;
        items.truncate(limit as usize);
        let next_after_id = if more {
            items.last().map(|r| r.tariff.id)
        } else {
            None
        };
        Ok(TariffPage {
            items,
            next_after_id,
            has_more: more,
        })
    }
    async fn fare_quote_lookup(
        &self,
        tenant: TenantId,
        trip: Uuid,
        id: Uuid,
    ) -> Result<Option<Quote>, FareError> {
        let mut conn = self.pool.acquire().await.map_err(error)?;
        quote(&mut conn, tenant.as_uuid(), trip, id).await
    }
    async fn fare_issue(
        &self,
        tenant: TenantId,
        trip_id: Uuid,
        request: QuoteRequest,
        evidence: Evidence,
    ) -> Result<Outcome<Quote>, FareError> {
        request.validate()?;
        let t = tenant.as_uuid();
        let mut tx = self.pool.begin().await.map_err(error)?;
        let trip = load(&mut tx, t, trip_id, true).await?;
        if let Some(q) = quote(&mut tx, t, trip_id, request.quote_id).await? {
            if q.request != request {
                return Err(FareError::Conflict);
            }
            tx.commit().await.map_err(error)?;
            return Ok(Outcome {
                item: q,
                replayed: true,
            });
        }
        // Once accepted, the price is locked; no quote substitution.
        if agreement(&mut tx, t, trip_id).await?.is_some() {
            return Err(FareError::Conflict);
        }
        let record = tariff(&mut tx, t, request.tariff_id, true).await?;
        let mode = mode(&mut tx).await?;
        let now = clock(&mut tx).await?;
        record.active(mode, now)?;
        let proposed = issue(&trip, request, record.tariff, evidence, mode, now)?;
        let stored=sqlx::query_scalar::<_,Json<Quote>>("INSERT INTO spector_fare_quotes(tenant_id,trip_id,quote_id,tariff_id,issued_at_ms,expires_at_ms,quote) VALUES($1,$2,$3,$4,$5,$6,$7) RETURNING quote")
            .bind(t).bind(trip_id).bind(request.quote_id).bind(request.tariff_id).bind(proposed.issued_at_ms).bind(proposed.expires_at_ms).bind(Json(&proposed))
            .fetch_one(&mut *tx).await.map_err(error)?.0;
        tx.commit().await.map_err(error)?;
        Ok(Outcome {
            item: stored,
            replayed: false,
        })
    }
    async fn fare_accept(
        &self,
        tenant: TenantId,
        trip_id: Uuid,
        request: AcceptRequest,
    ) -> Result<Outcome<Acceptance>, FareError> {
        let t = tenant.as_uuid();
        let mut tx = self.pool.begin().await.map_err(error)?;
        let trip = load(&mut tx, t, trip_id, true).await?;
        if let Some(old) = agreement(&mut tx, t, trip_id).await? {
            if old.accepted.request != request {
                return Err(FareError::Conflict);
            }
            tx.commit().await.map_err(error)?;
            return Ok(Outcome {
                item: old.accepted,
                replayed: true,
            });
        }
        let q = quote(&mut tx, t, trip_id, request.quote_id)
            .await?
            .ok_or(FareError::NotFound)?;
        let policy = tariff(&mut tx, t, q.request.tariff_id, true).await?;
        let mode = mode(&mut tx).await?;
        let now = clock(&mut tx).await?;
        policy.active(mode, now)?;
        if policy.tariff != q.tariff {
            return Err(FareError::Internal);
        }
        let item = accept(&trip, request, q, mode, now)?;
        let stored=sqlx::query_scalar::<_,Json<Acceptance>>("INSERT INTO spector_fare_agreements(tenant_id,trip_id,quote_id,acceptance) VALUES($1,$2,$3,$4) RETURNING acceptance")
            .bind(t).bind(trip_id).bind(request.quote_id).bind(Json(&item)).fetch_one(&mut *tx).await.map_err(error)?.0;
        tx.commit().await.map_err(error)?;
        Ok(Outcome {
            item: stored,
            replayed: false,
        })
    }
    async fn fare_finalize(
        &self,
        tenant: TenantId,
        trip_id: Uuid,
        request: FinalizeRequest,
    ) -> Result<Outcome<FinalFare>, FareError> {
        let t = tenant.as_uuid();
        let mut tx = self.pool.begin().await.map_err(error)?;
        let trip = load(&mut tx, t, trip_id, true).await?;
        let current = agreement(&mut tx, t, trip_id)
            .await?
            .ok_or(FareError::NotFound)?;
        if let Some(old) = current.finalized {
            if old.request != request {
                return Err(FareError::Conflict);
            }
            tx.commit().await.map_err(error)?;
            return Ok(Outcome {
                item: old,
                replayed: true,
            });
        }
        let now = clock(&mut tx).await?;
        // Accepted upfront terms remain immutable after retirement/expiry.
        let item = finalize(&trip, request, &current.accepted, now)?;
        let stored=sqlx::query_scalar::<_,Json<FinalFare>>("UPDATE spector_fare_agreements SET finalized=$3 WHERE tenant_id=$1 AND trip_id=$2 RETURNING finalized")
            .bind(t).bind(trip_id).bind(Json(&item)).fetch_one(&mut *tx).await.map_err(error)?.0;
        tx.commit().await.map_err(error)?;
        Ok(Outcome {
            item: stored,
            replayed: false,
        })
    }
    async fn fare_agreement(&self, tenant: TenantId, trip: Uuid) -> Result<Agreement, FareError> {
        let mut conn = self.pool.acquire().await.map_err(error)?;
        agreement(&mut conn, tenant.as_uuid(), trip)
            .await?
            .ok_or(FareError::NotFound)
    }
    async fn fare_statement(
        &self,
        tenant: TenantId,
        trip: Uuid,
        request: StatementRequest,
    ) -> Result<Outcome<Statement>, FareError> {
        intelligence::make_statement(self, tenant, trip, request).await
    }
    async fn fare_settlement(
        &self,
        tenant: TenantId,
        trip: Uuid,
        request: SettlementRequest,
    ) -> Result<Outcome<SettlementEvent>, FareError> {
        intelligence::append(self, tenant, trip, request).await
    }
    async fn fare_reconciliation(
        &self,
        tenant: TenantId,
        trip: Uuid,
    ) -> Result<Reconciliation, FareError> {
        intelligence::view(self, tenant, trip).await
    }
    async fn fare_ready(&self) -> Result<(), FareError> {
        for q in [
            "SELECT 1 FROM spector_fare_tariffs LIMIT 1",
            "SELECT 1 FROM spector_fare_quotes LIMIT 1",
            "SELECT 1 FROM spector_fare_agreements LIMIT 1",
            "SELECT 1 FROM spector_fare_statements LIMIT 1",
            "SELECT 1 FROM spector_fare_settlements LIMIT 1",
        ] {
            sqlx::query(q).execute(&self.pool).await.map_err(error)?;
        }
        Ok(())
    }
}
