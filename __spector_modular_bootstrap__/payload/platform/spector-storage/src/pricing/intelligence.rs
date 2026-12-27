//! CORE-07: immutable statements + externally attested receipt reconciliation.
//! Every write serializes on the existing canonical trip row; database unique
//! constraints additionally prevent cross-trip re-use of provider receipts.
use super::*;
use spector_trip::{Command, JournalEntry, Trip, TripState};

async fn existing(
    conn: &mut PgConnection,
    t: Uuid,
    trip: Uuid,
) -> Result<Option<Statement>, FareError> {
    Ok(sqlx::query_scalar::<_, Json<Statement>>(
        "SELECT statement FROM spector_fare_statements WHERE tenant_id=$1 AND trip_id=$2",
    )
    .bind(t)
    .bind(trip)
    .fetch_optional(conn)
    .await
    .map_err(error)?
    .map(|v| v.0))
}
#[derive(FromRow)]
struct Journal {
    revision: i64,
    occurred_at_ms: i64,
    command: Option<Json<Command>>,
    result: Json<Trip>,
}
async fn tail(
    conn: &mut PgConnection,
    t: Uuid,
    trip: Uuid,
) -> Result<Vec<JournalEntry>, FareError> {
    Ok(sqlx::query_as::<_,Journal>("SELECT revision,occurred_at_ms,command,result FROM spector_trip_journal WHERE tenant_id=$1 AND trip_id=$2 ORDER BY revision DESC LIMIT 3")
        .bind(t).bind(trip).fetch_all(conn).await.map_err(error)?.into_iter().map(|r|JournalEntry{
        revision:r.revision,occurred_at_ms:r.occurred_at_ms,command:r.command.map(|v|v.0),result:r.result.0
    }).collect())
}
async fn events(
    conn: &mut PgConnection,
    t: Uuid,
    trip: Uuid,
) -> Result<Vec<SettlementEvent>, FareError> {
    let rows=sqlx::query_scalar::<_,Json<SettlementEvent>>("SELECT event FROM spector_fare_settlements WHERE tenant_id=$1 AND trip_id=$2 ORDER BY sequence LIMIT 129")
        .bind(t).bind(trip).fetch_all(conn).await.map_err(error)?;
    if rows.len() > MAX_SETTLEMENT_EVENTS {
        return Err(FareError::Internal);
    }
    Ok(rows.into_iter().map(|v| v.0).collect())
}
pub(super) async fn make_statement(
    store: &PostgresStore,
    tenant: TenantId,
    id: Uuid,
    req: StatementRequest,
) -> Result<Outcome<Statement>, FareError> {
    valid(id)?;
    valid(req.quote_id)?;
    let t = tenant.as_uuid();
    let mut tx = store.pool.begin().await.map_err(error)?;
    let trip = load(&mut tx, t, id, true).await?;
    if let Some(old) = existing(&mut tx, t, id).await? {
        if old.request != req {
            return Err(FareError::Conflict);
        }
        tx.commit().await.map_err(error)?;
        return Ok(Outcome {
            item: old,
            replayed: true,
        });
    }
    let q = quote(&mut tx, t, id, req.quote_id)
        .await?
        .ok_or(FareError::NotFound)?;
    let a = agreement(&mut tx, t, id).await?;
    // No tariff retirement check here: the immutable terms promised at
    // acceptance survive retirement; quote-only meter observations aren't promises.
    let mode = mode(&mut tx).await?;
    let now = clock(&mut tx).await?;
    let journal = tail(&mut tx, t, id).await?;
    let item = spector_pricing::statement(
        &trip,
        req,
        &q,
        a.as_ref().map(|x| &x.accepted),
        &journal,
        mode,
        now,
    )?;
    if let Some(a) = a.as_ref() {
        if trip.state == TripState::Completed {
            let f = finalize(
                &trip,
                FinalizeRequest {
                    expected_revision: trip.revision,
                },
                &a.accepted,
                now,
            )?;
            if let Some(old) = &a.finalized {
                if old.request != f.request
                    || old.breakdown != f.breakdown
                    || old.quote_id != f.quote_id
                    || old.trip_id != id
                    || old.currency != CURRENCY
                {
                    return Err(FareError::Internal);
                }
            } else {
                sqlx::query("UPDATE spector_fare_agreements SET finalized=$3 WHERE tenant_id=$1 AND trip_id=$2 AND finalized IS NULL")
                    .bind(t).bind(id).bind(Json(&f)).execute(&mut *tx).await.map_err(error)?;
            }
        } else if a.finalized.is_some() {
            return Err(FareError::Internal);
        }
    }
    let (meter_adapter, meter_ref) = item
        .request
        .meter
        .as_ref()
        .map(|m| (Some(m.adapter_id.as_str()), Some(m.external_ref.as_str())))
        .unwrap_or((None, None));
    let stored=sqlx::query_scalar::<_,Json<Statement>>("INSERT INTO spector_fare_statements(tenant_id,trip_id,quote_id,trip_revision,created_at_ms,statement,meter_adapter_id,meter_external_ref) VALUES($1,$2,$3,$4,$5,$6,$7,$8) RETURNING statement")
        .bind(t).bind(id).bind(item.request.quote_id).bind(trip.revision).bind(now).bind(Json(&item)).bind(meter_adapter).bind(meter_ref)
        .fetch_one(&mut *tx).await.map_err(error)?.0;
    tx.commit().await.map_err(error)?;
    Ok(Outcome {
        item: stored,
        replayed: false,
    })
}
pub(super) async fn append(
    store: &PostgresStore,
    tenant: TenantId,
    id: Uuid,
    req: SettlementRequest,
) -> Result<Outcome<SettlementEvent>, FareError> {
    valid(id)?;
    valid(req.event_id)?;
    let t = tenant.as_uuid();
    let mut tx = store.pool.begin().await.map_err(error)?;
    let trip = load(&mut tx, t, id, true).await?;
    let s = existing(&mut tx, t, id).await?.ok_or(FareError::NotFound)?;
    if !trip.state.terminal() || trip.revision != s.request.expected_revision {
        return Err(FareError::Conflict);
    }
    if let Some(old) = sqlx::query_scalar::<_, Json<SettlementEvent>>(
        "SELECT event FROM spector_fare_settlements WHERE tenant_id=$1 AND event_id=$2",
    )
    .bind(t)
    .bind(req.event_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(error)?
    {
        if old.trip_id != id || old.request != req {
            return Err(FareError::Conflict);
        }
        tx.commit().await.map_err(error)?;
        return Ok(Outcome {
            item: old.0,
            replayed: true,
        });
    }
    let q = quote(&mut tx, t, id, s.request.quote_id)
        .await?
        .ok_or(FareError::Internal)?;
    let m = mode(&mut tx).await?;
    let now = clock(&mut tx).await?;
    // Receipts may be received before completion, but not before the original quote.
    if req.observed_at_ms < q.issued_at_ms {
        return Err(FareError::Invalid("receipt predates original quote"));
    }
    let history = events(&mut tx, t, id).await?;
    let item = record_settlement(&s, &q.tariff, req, &history, m, now)?;
    let stored=sqlx::query_scalar::<_,Json<SettlementEvent>>("INSERT INTO spector_fare_settlements(tenant_id,trip_id,sequence,event_id,adapter_id,external_ref,recorded_at_ms,event) VALUES($1,$2,$3,$4,$5,$6,$7,$8) RETURNING event")
        .bind(t).bind(id).bind(i32::try_from(item.sequence).map_err(|_|FareError::Internal)?).bind(item.request.event_id)
        .bind(&item.request.adapter_id).bind(&item.request.external_ref).bind(now).bind(Json(&item))
        .fetch_one(&mut *tx).await.map_err(error)?.0;
    tx.commit().await.map_err(error)?;
    Ok(Outcome {
        item: stored,
        replayed: false,
    })
}
pub(super) async fn view(
    store: &PostgresStore,
    tenant: TenantId,
    id: Uuid,
) -> Result<Reconciliation, FareError> {
    valid(id)?;
    let t = tenant.as_uuid();
    let mut tx = store.pool.begin().await.map_err(error)?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *tx)
        .await
        .map_err(error)?;
    let s = existing(&mut tx, t, id).await?.ok_or(FareError::NotFound)?;
    let events = events(&mut tx, t, id).await?;
    let report = reconcile(s, events)?;
    tx.commit().await.map_err(error)?;
    Ok(report)
}
