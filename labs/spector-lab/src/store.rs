use crate::model::{Claimed, Detail, Run, Submit, BUILD_ID, MAX_PENDING, MAX_RETAINED, RUN_FIELDS};
use sqlx::{types::Json, PgConnection, PgPool};
use uuid::Uuid;

const CLOCK: &str = "(extract(epoch FROM clock_timestamp())*1000)::bigint";
// Independent lock namespaces: submit serializes admission; worker serializes CPU.
const ADMISSION_LOCK: i64 = 0x5350_4c41_4201;
pub const WORKER_LOCK: i64 = 0x5350_4c41_4202;

#[derive(Debug)]
pub enum StoreError {
    Db(sqlx::Error),
    Invalid(&'static str),
    Conflict,
    Capacity,
    NotFound,
}
impl From<sqlx::Error> for StoreError {
    fn from(e: sqlx::Error) -> Self {
        Self::Db(e)
    }
}
pub type Result<T> = std::result::Result<T, StoreError>;

#[derive(Clone)]
pub struct Store(pub PgPool);

impl Store {
    pub async fn verify_schema(&self) -> anyhow::Result<()> {
        let version: i32 =
            sqlx::query_scalar("SELECT version FROM spector_lab.schema_version WHERE singleton")
                .fetch_one(&self.0)
                .await?;
        anyhow::ensure!(version == 6, "unsupported Lab schema version");
        Ok(())
    }

    pub async fn submit(&self, req: Submit) -> Result<(Run, bool)> {
        self.submit_with_network(req, None).await
    }
    pub async fn submit_with_network(
        &self,
        req: Submit,
        network: Option<&spector_simulation::SpatialNetwork>,
    ) -> Result<(Run, bool)> {
        let fingerprint = req.validate().map_err(StoreError::Invalid)?;
        let mut tx = self.0.begin().await?;
        sqlx::query("SELECT pg_advisory_xact_lock($1)")
            .bind(ADMISSION_LOCK)
            .execute(&mut *tx)
            .await?;
        let sql = format!("SELECT {RUN_FIELDS} FROM spector_lab.runs WHERE run_id=$1");
        if let Some(existing) = sqlx::query_as::<_, Run>(&sql)
            .bind(req.run_id)
            .fetch_optional(&mut *tx)
            .await?
        {
            if existing.scenario_sha256 != fingerprint
                || existing.generation.as_ref().map(|g| &g.0.reference) != req.generation.as_ref()
                || existing.twin.as_ref().map(|t| &t.0) != req.twin.as_ref()
                || existing.spatial.as_ref().map(|v| &v.0) != req.spatial.as_ref()
                || existing.benchmark.as_ref().map(|v| &v.0) != req.benchmark.as_ref()
                || existing.commercial.as_ref().map(|v| &v.0) != req.commercial.as_ref()
            {
                return Err(StoreError::Conflict);
            }
            tx.commit().await?;
            return Ok((existing, true));
        }
        if let Some(plan) = &req.spatial {
            let n = network.ok_or(StoreError::Invalid("pinned spatial network is unavailable"))?;
            n.verify_scenario(&req.scenario, plan)
                .map_err(|_| StoreError::Invalid("scenario differs from pinned spatial network"))?;
            if let Some(b) = &req.benchmark {
                for (_, variant) in b
                    .variants(&req.scenario)
                    .map_err(|_| StoreError::Invalid("invalid benchmark variants"))?
                {
                    n.verify_scenario(&variant, plan).map_err(|_| {
                        StoreError::Invalid("benchmark variant differs from pinned spatial network")
                    })?;
                }
            }
        }
        let generation = req
            .verified_generation(&fingerprint)
            .map_err(StoreError::Invalid)?;
        let (retained, pending): (i64, i64) = sqlx::query_as(
            "SELECT count(*), count(*) FILTER (WHERE status IN ('queued','running')) FROM spector_lab.runs"
        ).fetch_one(&mut *tx).await?;
        if retained >= MAX_RETAINED || pending >= MAX_PENDING {
            return Err(StoreError::Capacity);
        }
        let total = req.total_requests().map_err(StoreError::Invalid)?;
        let sql = format!("INSERT INTO spector_lab.runs (run_id,scenario,scenario_sha256,scenario_name,seed,fleet_size,total_requests,submitted_build,generation,twin,spatial,benchmark,commercial) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13) RETURNING {RUN_FIELDS}");
        let run = sqlx::query_as::<_, Run>(&sql)
            .bind(req.run_id)
            .bind(Json(&req.scenario))
            .bind(fingerprint)
            .bind(&req.scenario.name)
            .bind(req.scenario.seed as i64)
            .bind(req.scenario.fleet_size() as i32)
            .bind(total as i64)
            .bind(BUILD_ID)
            .bind(generation.map(Json))
            .bind(req.twin.map(Json))
            .bind(req.spatial.map(Json))
            .bind(req.benchmark.map(Json))
            .bind(req.commercial.map(Json))
            .fetch_one(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok((run, false))
    }

    pub async fn list(&self) -> Result<Vec<Run>> {
        let sql = format!("SELECT {RUN_FIELDS} FROM spector_lab.runs ORDER BY created_at_ms DESC,run_id LIMIT {MAX_RETAINED}");
        Ok(sqlx::query_as(&sql).fetch_all(&self.0).await?)
    }
    pub async fn get(&self, id: Uuid) -> Result<Detail> {
        let sql =
            format!("SELECT {RUN_FIELDS},scenario,report FROM spector_lab.runs WHERE run_id=$1");
        sqlx::query_as(&sql)
            .bind(id)
            .fetch_optional(&self.0)
            .await?
            .ok_or(StoreError::NotFound)
    }
    pub async fn cancel(&self, id: Uuid) -> Result<Run> {
        // Queued jobs become terminal immediately. Running jobs keep their slot
        // until cooperative cancellation has actually completed.
        let sql = format!(
            "UPDATE spector_lab.runs SET
            cancellation_requested=TRUE,
            status=CASE WHEN status='queued' THEN 'cancelled' ELSE status END,
            finished_at_ms=CASE WHEN status='queued' THEN {CLOCK} ELSE finished_at_ms END
            WHERE run_id=$1 AND status IN ('queued','running') RETURNING {RUN_FIELDS}"
        );
        if let Some(run) = sqlx::query_as::<_, Run>(&sql)
            .bind(id)
            .fetch_optional(&self.0)
            .await?
        {
            return Ok(run);
        }
        Ok(self.get(id).await?.run) // idempotent for terminal records
    }
    pub async fn delete(&self, id: Uuid) -> Result<()> {
        let n = sqlx::query("DELETE FROM spector_lab.runs WHERE run_id=$1 AND status IN ('completed','failed','cancelled')")
            .bind(id).execute(&self.0).await?.rows_affected();
        if n == 1 {
            return Ok(());
        }
        match self.get(id).await {
            Ok(_) => Err(StoreError::Conflict),
            Err(e) => Err(e),
        }
    }

    // Only call under the worker advisory lock. A previous process may have
    // died after claim; do not pretend to resume its in-memory simulation.
    pub async fn recover_interrupted(conn: &mut PgConnection) -> sqlx::Result<()> {
        let sql = format!(
            "UPDATE spector_lab.runs SET
          status=CASE WHEN cancellation_requested THEN 'cancelled' ELSE 'failed' END,
          error_code=CASE WHEN cancellation_requested THEN NULL ELSE 'interrupted_worker' END,
          finished_at_ms={CLOCK},report=NULL
          WHERE status='running'"
        );
        sqlx::query(&sql).execute(&mut *conn).await?;
        Ok(())
    }
    pub async fn claim(conn: &mut PgConnection) -> sqlx::Result<Option<Claimed>> {
        let sql = format!("UPDATE spector_lab.runs SET status='running',attempt=$1,started_at_ms={CLOCK},execution_build=$2
          WHERE run_id=(SELECT run_id FROM spector_lab.runs WHERE status='queued' ORDER BY created_at_ms,run_id LIMIT 1 FOR UPDATE SKIP LOCKED)
            AND status='queued'
          RETURNING run_id,attempt,scenario,scenario_sha256,total_requests,generation,twin,spatial,benchmark,commercial,submitted_build");
        sqlx::query_as(&sql)
            .bind(Uuid::new_v4())
            .bind(BUILD_ID)
            .fetch_optional(&mut *conn)
            .await
    }
    // Fenced update. A superseded worker cannot publish into a newer execution.
    pub async fn progress(
        conn: &mut PgConnection,
        id: Uuid,
        attempt: Uuid,
        processed: i64,
    ) -> sqlx::Result<Option<bool>> {
        sqlx::query_scalar("UPDATE spector_lab.runs SET processed_requests=GREATEST(processed_requests,LEAST(total_requests,$3))
          WHERE run_id=$1 AND attempt=$2 AND status='running' RETURNING cancellation_requested")
            .bind(id).bind(attempt).bind(processed).fetch_optional(&mut *conn).await
    }
    pub async fn finish(
        conn: &mut PgConnection,
        id: Uuid,
        attempt: Uuid,
        processed: i64,
        cancelled: bool,
        report: Option<serde_json::Value>,
        error: Option<&str>,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(
            cancelled || (report.is_some() ^ error.is_some()),
            "invalid terminal result"
        );
        let report = report.map(Json);
        let sql = format!("UPDATE spector_lab.runs SET
          status=CASE WHEN cancellation_requested OR $4 THEN 'cancelled' WHEN $5::jsonb IS NOT NULL THEN 'completed' ELSE 'failed' END,
          processed_requests=CASE WHEN NOT cancellation_requested AND NOT $4 AND $5::jsonb IS NOT NULL THEN total_requests ELSE GREATEST(processed_requests,LEAST(total_requests,$3)) END,
          cancellation_requested=cancellation_requested OR $4,
          report=CASE WHEN cancellation_requested OR $4 THEN NULL ELSE $5::jsonb END,
          error_code=CASE WHEN cancellation_requested OR $4 THEN NULL ELSE $6 END,
          finished_at_ms={CLOCK}
          WHERE run_id=$1 AND attempt=$2 AND status='running'");
        let n = sqlx::query(&sql)
            .bind(id)
            .bind(attempt)
            .bind(processed)
            .bind(cancelled)
            .bind(report)
            .bind(error)
            .execute(&mut *conn)
            .await?
            .rows_affected();
        anyhow::ensure!(n == 1, "worker claim lost");
        Ok(())
    }
}
