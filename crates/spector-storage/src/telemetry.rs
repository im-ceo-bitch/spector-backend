//! PostgreSQL telemetry adapter. Tenant/vehicle row locks provide atomic ordered
//! updates across server replicas; no process-local authority or global journal lock.
use crate::{db_error, PostgresStore};
use async_trait::async_trait;
use spector_core::{DomainError, TenantId};
use spector_telemetry::{
    classify, now_ms, rank_nearby, Batch, Coordinate, Disposition, Fix, HistoryCursor, HistoryPage,
    HistoryQuery, IngestResult, Location, NearbyQuery, NearbyResult, Receipt, Record,
    TelemetryStore, MAX_NEARBY_CANDIDATES,
};
use sqlx::{FromRow, Postgres, Transaction};
use uuid::Uuid;

#[derive(FromRow)]
struct SampleRow {
    vehicle_id: Uuid,
    sample_id: Uuid,
    recorded_at_ms: i64,
    received_at_ms: i64,
    lon: f64,
    lat: f64,
    accuracy_m: f64,
    speed_mps: Option<f64>,
    heading_deg: Option<f64>,
    disposition: String,
    inferred_speed_mps: Option<f64>,
}
impl SampleRow {
    fn into_record(self) -> Result<Record, DomainError> {
        let fix = Fix {
            sample_id: self.sample_id,
            recorded_at_ms: self.recorded_at_ms,
            coordinate: Coordinate {
                lon: self.lon,
                lat: self.lat,
            },
            accuracy_m: self.accuracy_m,
            speed_mps: self.speed_mps,
            heading_deg: self.heading_deg,
        };
        fix.validate().map_err(|_| DomainError::Internal)?;
        let disposition = Disposition::parse(&self.disposition)?;
        Ok(Record {
            vehicle_id: self.vehicle_id,
            fix,
            received_at_ms: self.received_at_ms,
            disposition,
            inferred_speed_mps: self.inferred_speed_mps,
        })
    }
}
const LATEST_SQL: &str = "SELECT s.* FROM spector_telemetry_vehicles v
    JOIN spector_telemetry_samples s ON s.tenant_id=v.tenant_id AND s.vehicle_id=v.vehicle_id AND s.sample_id=v.latest_sample_id
    WHERE v.tenant_id=$1 AND v.vehicle_id=$2";
fn check_vehicle(vehicle_id: Uuid) -> Result<(), DomainError> {
    if vehicle_id.is_nil() {
        Err(DomainError::Invalid("vehicle ID must not be nil"))
    } else {
        Ok(())
    }
}
async fn load_latest_tx(
    tx: &mut Transaction<'_, Postgres>,
    tenant: Uuid,
    vehicle: Uuid,
) -> Result<Option<Record>, DomainError> {
    sqlx::query_as::<_, SampleRow>(LATEST_SQL)
        .bind(tenant)
        .bind(vehicle)
        .fetch_optional(&mut **tx)
        .await
        .map_err(db_error)?
        .map(SampleRow::into_record)
        .transpose()
}
async fn insert_sample(
    tx: &mut Transaction<'_, Postgres>,
    tenant: Uuid,
    r: &Record,
) -> Result<(), DomainError> {
    sqlx::query("INSERT INTO spector_telemetry_samples
        (tenant_id,vehicle_id,sample_id,recorded_at_ms,received_at_ms,lon,lat,accuracy_m,speed_mps,heading_deg,disposition,inferred_speed_mps)
        VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12)")
        .bind(tenant).bind(r.vehicle_id).bind(r.fix.sample_id).bind(r.fix.recorded_at_ms)
        .bind(r.received_at_ms).bind(r.fix.coordinate.lon).bind(r.fix.coordinate.lat)
        .bind(r.fix.accuracy_m).bind(r.fix.speed_mps).bind(r.fix.heading_deg)
        .bind(r.disposition.as_str()).bind(r.inferred_speed_mps)
        .execute(&mut **tx).await.map_err(db_error)?;
    Ok(())
}

#[async_trait]
impl TelemetryStore for PostgresStore {
    async fn ingest(
        &self,
        tenant: TenantId,
        batch: Batch,
        received_at_ms: i64,
    ) -> Result<IngestResult, DomainError> {
        batch.validate()?;
        if received_at_ms <= 0 {
            return Err(DomainError::Internal);
        }
        let tenant = tenant.as_uuid();
        let vehicle = batch.vehicle_id;
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        sqlx::query("INSERT INTO spector_telemetry_vehicles (tenant_id,vehicle_id) VALUES ($1,$2) ON CONFLICT DO NOTHING")
            .bind(tenant).bind(vehicle).execute(&mut *tx).await.map_err(db_error)?;
        // One transaction/vehicle, across all replicas. Independent vehicles never share a row lock.
        sqlx::query("SELECT 1 FROM spector_telemetry_vehicles WHERE tenant_id=$1 AND vehicle_id=$2 FOR UPDATE")
            .bind(tenant).bind(vehicle).fetch_one(&mut *tx).await.map_err(db_error)?;
        let mut latest = load_latest_tx(&mut tx, tenant, vehicle).await?;
        let mut receipts = Vec::with_capacity(batch.fixes.len());
        let mut changed = false;
        for index in batch.chronological_order() {
            let fix = &batch.fixes[index];
            let existing=sqlx::query_as::<_,SampleRow>("SELECT * FROM spector_telemetry_samples WHERE tenant_id=$1 AND vehicle_id=$2 AND sample_id=$3")
                .bind(tenant).bind(vehicle).bind(fix.sample_id)
                .fetch_optional(&mut *tx).await.map_err(db_error)?;
            if let Some(row) = existing {
                let record = row.into_record()?;
                if &record.fix != fix {
                    return Err(DomainError::Conflict);
                }
                receipts.push((
                    index,
                    Receipt {
                        record,
                        created: false,
                    },
                ));
                continue;
            }
            fix.validate_time(received_at_ms)?;
            let record = classify(vehicle, fix.clone(), received_at_ms, latest.as_ref());
            insert_sample(&mut tx, tenant, &record).await?;
            if record.disposition == Disposition::Published {
                latest = Some(record.clone());
                changed = true;
            }
            receipts.push((
                index,
                Receipt {
                    record,
                    created: true,
                },
            ));
        }
        if changed {
            let r = latest.as_ref().ok_or(DomainError::Internal)?;
            sqlx::query("UPDATE spector_telemetry_vehicles SET latest_sample_id=$3,
                latest_recorded_at_ms=$4, latest_position=point($5,$6) WHERE tenant_id=$1 AND vehicle_id=$2")
                .bind(tenant).bind(vehicle).bind(r.fix.sample_id).bind(r.fix.recorded_at_ms)
                .bind(r.fix.coordinate.lon).bind(r.fix.coordinate.lat)
                .execute(&mut *tx).await.map_err(db_error)?;
        }
        tx.commit().await.map_err(db_error)?;
        receipts.sort_by_key(|(index, _)| *index);
        Ok(IngestResult {
            vehicle_id: vehicle,
            receipts: receipts.into_iter().map(|(_, r)| r).collect(),
            latest: latest.map(|r| Location::at(r, received_at_ms)),
        })
    }

    async fn latest(
        &self,
        tenant: TenantId,
        vehicle_id: Uuid,
        now: i64,
    ) -> Result<Option<Location>, DomainError> {
        check_vehicle(vehicle_id)?;
        let row = sqlx::query_as::<_, SampleRow>(LATEST_SQL)
            .bind(tenant.as_uuid())
            .bind(vehicle_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_error)?;
        row.map(|r| r.into_record().map(|record| Location::at(record, now)))
            .transpose()
    }

    async fn history(
        &self,
        tenant: TenantId,
        vehicle_id: Uuid,
        query: HistoryQuery,
    ) -> Result<HistoryPage, DomainError> {
        let q = query.validate(vehicle_id)?;
        let c = q.cursor().unwrap_or(HistoryCursor {
            recorded_at_ms: 0,
            sample_id: Uuid::nil(),
        });
        let rows = sqlx::query_as::<_, SampleRow>(
            "SELECT * FROM spector_telemetry_samples
            WHERE tenant_id=$1 AND vehicle_id=$2 AND recorded_at_ms >= $3 AND recorded_at_ms < $4
            AND (recorded_at_ms,sample_id)>($5,$6) ORDER BY recorded_at_ms,sample_id LIMIT $7",
        )
        .bind(tenant.as_uuid())
        .bind(vehicle_id)
        .bind(q.from_ms)
        .bind(q.to_ms)
        .bind(c.recorded_at_ms)
        .bind(c.sample_id)
        .bind(i64::from(q.limit) + 1)
        .fetch_all(&self.pool)
        .await
        .map_err(db_error)?;
        let has_more = rows.len() > q.limit as usize;
        let records = rows
            .into_iter()
            .take(q.limit as usize)
            .map(SampleRow::into_record)
            .collect::<Result<Vec<_>, _>>()?;
        let next_after = records.last().map(|r| HistoryCursor {
            recorded_at_ms: r.fix.recorded_at_ms,
            sample_id: r.fix.sample_id,
        });
        Ok(HistoryPage {
            records,
            next_after,
            has_more,
        })
    }

    async fn nearby(
        &self,
        tenant: TenantId,
        query: NearbyQuery,
        now: i64,
    ) -> Result<NearbyResult, DomainError> {
        let q = query.validate()?;
        let [west, south, east, north] = q.bounds();
        // Native PostgreSQL point/GiST prefilter: no PostGIS extension or external provider.
        // Exact WGS84 filtering and sorting happen in the shared Rust domain.
        let rows=sqlx::query_as::<_,SampleRow>("SELECT s.* FROM spector_telemetry_vehicles v
            JOIN spector_telemetry_samples s ON s.tenant_id=v.tenant_id AND s.vehicle_id=v.vehicle_id AND s.sample_id=v.latest_sample_id
            WHERE v.tenant_id=$1 AND v.latest_sample_id IS NOT NULL AND v.latest_recorded_at_ms >= $2
              AND v.latest_position <@ box(point($3,$4),point($5,$6)) LIMIT $7")
            .bind(tenant.as_uuid()).bind(q.cutoff_ms(now)).bind(west).bind(south).bind(east).bind(north)
            .bind((MAX_NEARBY_CANDIDATES+1) as i64).fetch_all(&self.pool).await.map_err(db_error)?;
        let rows = rows
            .into_iter()
            .map(SampleRow::into_record)
            .collect::<Result<Vec<_>, _>>()?;
        rank_nearby(q, now, rows)
    }

    async fn telemetry_ready(&self) -> Result<(), DomainError> {
        sqlx::query("SELECT 1 FROM spector_telemetry_vehicles LIMIT 1")
            .execute(&self.pool)
            .await
            .map_err(db_error)?;
        sqlx::query("SELECT 1 FROM spector_telemetry_samples LIMIT 1")
            .execute(&self.pool)
            .await
            .map_err(db_error)?;
        Ok(())
    }
}

#[derive(Debug)]
pub struct PruneResult {
    pub cutoff_ms: i64,
    pub cleared_locations: u64,
    pub deleted_samples: u64,
}
impl PostgresStore {
    /// Explicit local maintenance only. No tenant-wide API deletion and no implicit purge.
    /// Bounded repeatable batches. Old latest pointers are cleared before sample deletion;
    /// the FK prevents orphan pointers. New ingestion cannot be older than 24 hours.
    pub async fn prune_telemetry(
        &self,
        retention_days: u32,
        batch_limit: u32,
    ) -> Result<PruneResult, DomainError> {
        if !(2..=90).contains(&retention_days) || !(1..=10_000).contains(&batch_limit) {
            return Err(DomainError::Invalid(
                "retention must be 2..90 days and batch 1..10000",
            ));
        }
        let cutoff_ms = now_ms() - i64::from(retention_days) * 86_400_000;
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let cleared_locations=sqlx::query("WITH stale AS (
             SELECT tenant_id,vehicle_id FROM spector_telemetry_vehicles WHERE latest_sample_id IS NOT NULL
             AND latest_recorded_at_ms < $1 ORDER BY latest_recorded_at_ms,tenant_id,vehicle_id
             LIMIT $2 FOR UPDATE SKIP LOCKED)
             UPDATE spector_telemetry_vehicles v SET latest_sample_id=NULL,latest_recorded_at_ms=NULL,latest_position=NULL
             FROM stale WHERE v.tenant_id=stale.tenant_id AND v.vehicle_id=stale.vehicle_id")
            .bind(cutoff_ms).bind(i64::from(batch_limit)).execute(&mut *tx).await.map_err(db_error)?.rows_affected();
        let deleted_samples=sqlx::query("WITH stale AS (
             SELECT s.tenant_id,s.vehicle_id,s.sample_id FROM spector_telemetry_samples s
             WHERE s.recorded_at_ms < $1 AND s.received_at_ms < $1
             AND NOT EXISTS (SELECT 1 FROM spector_telemetry_vehicles v WHERE v.tenant_id=s.tenant_id
                 AND v.vehicle_id=s.vehicle_id AND v.latest_sample_id=s.sample_id)
             ORDER BY s.recorded_at_ms,s.tenant_id,s.vehicle_id,s.sample_id LIMIT $2 FOR UPDATE OF s SKIP LOCKED)
             DELETE FROM spector_telemetry_samples s USING stale
             WHERE s.tenant_id=stale.tenant_id AND s.vehicle_id=stale.vehicle_id AND s.sample_id=stale.sample_id")
            .bind(cutoff_ms).bind(i64::from(batch_limit)).execute(&mut *tx).await.map_err(db_error)?.rows_affected();
        tx.commit().await.map_err(db_error)?;
        Ok(PruneResult {
            cutoff_ms,
            cleared_locations,
            deleted_samples,
        })
    }
}

impl PostgresStore {
    /// Consistent statement snapshot with hard budget. Never return a truncated
    /// window: omitted records could conceal anomalies or bias aggregation.
    pub async fn traffic_records(
        &self,
        tenant: TenantId,
        as_of_ms: i64,
    ) -> Result<Vec<Record>, DomainError> {
        use spector_traffic::{MAX_INPUT, WINDOW_MS};
        let start = as_of_ms
            .checked_sub(WINDOW_MS)
            .filter(|v| *v > 0)
            .ok_or(DomainError::Invalid("invalid traffic window"))?;
        let rows = sqlx::query_as::<_, SampleRow>(
            "SELECT * FROM spector_telemetry_samples
             WHERE tenant_id=$1 AND recorded_at_ms >= $2 AND recorded_at_ms < $3
                 AND received_at_ms <= $3
             ORDER BY recorded_at_ms,vehicle_id,sample_id LIMIT $4",
        )
        .bind(tenant.as_uuid())
        .bind(start)
        .bind(as_of_ms)
        .bind((MAX_INPUT + 1) as i64)
        .fetch_all(&self.pool)
        .await
        .map_err(db_error)?;
        if rows.len() > MAX_INPUT {
            return Err(DomainError::Invalid(
                "traffic input budget exceeded; no partial snapshot published",
            ));
        }
        rows.into_iter().map(SampleRow::into_record).collect()
    }
}
