//! Atomic rolling traffic publication and consistent multi-edge reads.
use crate::{db_error, PostgresStore};
use async_trait::async_trait;
use spector_core::{DomainError, TenantId};
use spector_traffic::{
    Observation, Snapshot, SnapshotMeta, SnapshotSlice, TrafficStore, MAX_INPUT, MAX_QUERY_EDGES,
    MIN_VEHICLES,
};
use sqlx::{types::Json, FromRow, Postgres, QueryBuilder};
use std::collections::BTreeMap;

impl PostgresStore {
    /// Only called by a trusted local operator process. No HTTP publish route.
    /// Newer windows replace older ones in a single transaction; equal or older
    /// windows return false and never roll back the active generation.
    pub async fn publish_traffic(&self, snapshot: &Snapshot) -> Result<bool, DomainError> {
        let meta = snapshot.meta();
        let tenant = snapshot.tenant().as_uuid();
        let graph = &meta.graph_sha256;
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let changed = sqlx::query(
            "INSERT INTO spector_traffic_snapshots (tenant_id,graph_sha256,as_of_ms,meta)
             VALUES ($1,$2,$3,$4)
             ON CONFLICT (tenant_id,graph_sha256) DO UPDATE
                 SET as_of_ms=EXCLUDED.as_of_ms,meta=EXCLUDED.meta
                 WHERE spector_traffic_snapshots.as_of_ms < EXCLUDED.as_of_ms",
        )
        .bind(tenant)
        .bind(graph)
        .bind(meta.as_of_ms)
        .bind(Json(meta))
        .execute(&mut *tx)
        .await
        .map_err(db_error)?
        .rows_affected();
        if changed == 0 {
            tx.rollback().await.map_err(db_error)?;
            return Ok(false);
        }
        sqlx::query("DELETE FROM spector_traffic_edges WHERE tenant_id=$1 AND graph_sha256=$2")
            .bind(tenant)
            .bind(graph)
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
        // SQLx's parameterized QueryBuilder; bounded batches below PostgreSQL's
        // bind limit. No tenant IDs interpolated into generated SQL strings.
        let mut iter = snapshot.observations().iter();
        loop {
            let batch: Vec<_> = iter.by_ref().take(1000).collect();
            if batch.is_empty() {
                break;
            }
            let mut query = QueryBuilder::<Postgres>::new(
                "INSERT INTO spector_traffic_edges (tenant_id,graph_sha256,edge_id,speed_kmh,distinct_vehicles,sample_pairs) ",
            );
            query.push_values(batch, |mut row, (id, obs)| {
                row.push_bind(tenant)
                    .push_bind(graph)
                    .push_bind(i64::from(*id))
                    .push_bind(obs.speed_kmh)
                    .push_bind(obs.distinct_vehicles as i32)
                    .push_bind(obs.sample_pairs as i32);
            });
            query.build().execute(&mut *tx).await.map_err(db_error)?;
        }
        tx.commit().await.map_err(db_error)?;
        Ok(true)
    }
}

#[derive(FromRow)]
struct TrafficRow {
    as_of_ms: i64,
    meta: Json<SnapshotMeta>,
    edge_id: Option<i64>,
    speed_kmh: Option<f64>,
    distinct_vehicles: Option<i32>,
    sample_pairs: Option<i32>,
}

#[async_trait]
impl TrafficStore for PostgresStore {
    async fn traffic_read(
        &self,
        tenant: TenantId,
        graph_sha: &str,
        edge_ids: &[u32],
    ) -> Result<Option<SnapshotSlice>, DomainError> {
        if edge_ids.len() > MAX_QUERY_EDGES
            || graph_sha.len() != 64
            || !graph_sha
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(DomainError::Invalid(
                "invalid traffic graph or query budget",
            ));
        }
        let ids: Vec<i64> = edge_ids.iter().map(|v| i64::from(*v)).collect();
        // One MVCC statement: a reader cannot see metadata from one generation
        // and edges from another. An empty ID array loads the manifest only.
        let rows = sqlx::query_as::<_, TrafficRow>(
            "SELECT s.as_of_ms,s.meta,e.edge_id,e.speed_kmh,e.distinct_vehicles,e.sample_pairs
             FROM spector_traffic_snapshots s
             LEFT JOIN spector_traffic_edges e ON e.tenant_id=s.tenant_id
                AND e.graph_sha256=s.graph_sha256 AND e.edge_id=ANY($3)
             WHERE s.tenant_id=$1 AND s.graph_sha256=$2",
        )
        .bind(tenant.as_uuid())
        .bind(graph_sha)
        .bind(&ids)
        .fetch_all(&self.pool)
        .await
        .map_err(db_error)?;
        let Some(first) = rows.first() else {
            return Ok(None);
        };
        let meta = first.meta.0.clone();
        let mut observations = BTreeMap::new();
        for row in rows {
            if row.as_of_ms != meta.as_of_ms || row.meta.0 != meta {
                return Err(DomainError::Internal);
            }
            if let Some(edge_id) = row.edge_id {
                let id = u32::try_from(edge_id).map_err(|_| DomainError::Internal)?;
                let distinct_vehicles =
                    u32::try_from(row.distinct_vehicles.ok_or(DomainError::Internal)?)
                        .map_err(|_| DomainError::Internal)?;
                let sample_pairs = u32::try_from(row.sample_pairs.ok_or(DomainError::Internal)?)
                    .map_err(|_| DomainError::Internal)?;
                let obs = Observation {
                    speed_kmh: row.speed_kmh.ok_or(DomainError::Internal)?,
                    distinct_vehicles,
                    sample_pairs,
                };
                if observations.insert(id, obs).is_some() {
                    return Err(DomainError::Internal);
                }
            }
        }
        Ok(Some(SnapshotSlice { meta, observations }))
    }
    async fn traffic_generation(
        &self,
        tenant: TenantId,
        graph_sha: &str,
    ) -> Result<Option<SnapshotSlice>, DomainError> {
        if graph_sha.len() != 64
            || !graph_sha
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(DomainError::Invalid("invalid traffic graph"));
        }
        // One statement with bounded lateral subquery. The metadata is
        // transferred once rather than duplicated per edge. A missing row
        // or generation beyond the aggregation bound fails closed.
        let row = sqlx::query_as::<_, (i64, Json<SnapshotMeta>, Json<BTreeMap<u32, Observation>>)>(
            "SELECT s.as_of_ms,s.meta,COALESCE(a.observations,'{}'::jsonb)
             FROM spector_traffic_snapshots s
             CROSS JOIN LATERAL (
                 SELECT jsonb_object_agg(e.edge_id::text,jsonb_build_object(
                    'speed_kmh',e.speed_kmh,'distinct_vehicles',e.distinct_vehicles,'sample_pairs',e.sample_pairs)) AS observations
                 FROM (SELECT edge_id,speed_kmh,distinct_vehicles,sample_pairs
                       FROM spector_traffic_edges
                       WHERE tenant_id=s.tenant_id AND graph_sha256=s.graph_sha256
                       LIMIT $3) e
             ) a WHERE s.tenant_id=$1 AND s.graph_sha256=$2",
        )
        .bind(tenant.as_uuid()).bind(graph_sha).bind((MAX_INPUT / MIN_VEHICLES + 1) as i64)
        .fetch_optional(&self.pool).await.map_err(db_error)?;
        let Some((as_of, Json(meta), Json(observations))) = row else {
            return Ok(None);
        };
        if as_of != meta.as_of_ms
            || observations.len() > MAX_INPUT / MIN_VEHICLES
            || observations.len() != meta.observed_edges as usize
        {
            return Err(DomainError::Internal);
        }
        Ok(Some(SnapshotSlice { meta, observations }))
    }
    async fn traffic_ready(&self) -> Result<(), DomainError> {
        for table in [
            "SELECT 1 FROM spector_traffic_snapshots LIMIT 1",
            "SELECT 1 FROM spector_traffic_edges LIMIT 1",
        ] {
            sqlx::query(table)
                .execute(&self.pool)
                .await
                .map_err(db_error)?;
        }
        Ok(())
    }
}
