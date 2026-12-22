//! Durable PostgreSQL event journal, scoped by authenticated tenant.
mod dispatch;
mod fleet;
mod telemetry;
mod traffic;
mod trip;
use async_trait::async_trait;
use serde_json::Value;
use spector_core::{
    AppendOutcome, DomainError, Event, EventPage, EventQuery, EventStore, NewEvent, RuntimeMode,
    TenantId,
};
use sqlx::{postgres::PgPoolOptions, FromRow, PgPool};
use std::time::Duration;
pub use telemetry::PruneResult;
use time::OffsetDateTime;
use uuid::Uuid;

static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("./migrations");

#[derive(Clone)]
pub struct PostgresStore {
    pool: PgPool,
}

#[derive(FromRow)]
struct EventRow {
    tenant_id: Uuid,
    sequence: i64,
    event_id: Uuid,
    occurred_at: OffsetDateTime,
    kind: String,
    idempotency_key: String,
    payload: Value,
}

impl TryFrom<EventRow> for Event {
    type Error = DomainError;
    fn try_from(row: EventRow) -> Result<Self, Self::Error> {
        Ok(Self {
            tenant_id: TenantId::new(row.tenant_id).map_err(|_| DomainError::Internal)?,
            sequence: row.sequence,
            event_id: row.event_id,
            occurred_at: row.occurred_at,
            kind: row.kind,
            idempotency_key: row.idempotency_key,
            payload: row.payload,
        })
    }
}

fn db_error(error: sqlx::Error) -> DomainError {
    // Do not log SQL parameters or connection strings.
    let kind = match &error {
        sqlx::Error::PoolTimedOut | sqlx::Error::PoolClosed | sqlx::Error::Io(_) => "connection",
        sqlx::Error::Database(_) => "database",
        _ => "other",
    };
    tracing::warn!(category = kind, "storage operation failed");
    DomainError::Unavailable
}

#[derive(Debug, thiserror::Error)]
pub enum InitError {
    #[error("database connection failed")]
    Connection,
    #[error("database migration failed")]
    Migration,
}

impl PostgresStore {
    pub async fn connect(url: &str, max_connections: u32) -> Result<Self, InitError> {
        let pool = PgPoolOptions::new()
            .max_connections(max_connections)
            .acquire_timeout(Duration::from_secs(5))
            .connect(url)
            .await
            .map_err(|_| InitError::Connection)?;
        Ok(Self { pool })
    }
    /// Persist an environment marker once. A mode mismatch fails closed before
    /// serving requests. Production requires an empty or already marked DB.
    pub async fn bind_runtime_mode(&self, mode: RuntimeMode) -> Result<(), DomainError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        // Coordinate first initialization even when two replicas start together.
        sqlx::query("LOCK TABLE spector_runtime_identity IN EXCLUSIVE MODE")
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
        let previous: Option<String> =
            sqlx::query_scalar("SELECT mode FROM spector_runtime_identity WHERE singleton=true")
                .fetch_optional(&mut *tx)
                .await
                .map_err(db_error)?;
        match previous {
            Some(previous) if previous != mode.as_str() => return Err(DomainError::Conflict),
            Some(_) => {}
            None => {
                if mode == RuntimeMode::Production {
                    let populated:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM spector_events) OR EXISTS(SELECT 1 FROM spector_fleet_registry) OR EXISTS(SELECT 1 FROM spector_telemetry_samples) OR EXISTS(SELECT 1 FROM spector_trips) OR EXISTS(SELECT 1 FROM spector_telemetry_vehicles) OR EXISTS(SELECT 1 FROM spector_traffic_snapshots) OR EXISTS(SELECT 1 FROM spector_tenant_sequences)")
                        .fetch_one(&mut *tx).await.map_err(db_error)?;
                    if populated {
                        return Err(DomainError::Conflict);
                    }
                }
                sqlx::query("INSERT INTO spector_runtime_identity(singleton,mode) VALUES(true,$1)")
                    .bind(mode.as_str())
                    .execute(&mut *tx)
                    .await
                    .map_err(db_error)?;
            }
        }
        tx.commit().await.map_err(db_error)?;
        Ok(())
    }
    pub async fn migrate(&self) -> Result<(), InitError> {
        MIGRATOR
            .run(&self.pool)
            .await
            .map_err(|_| InitError::Migration)
    }
    pub async fn close(&self) {
        self.pool.close().await;
    }
}

#[async_trait]
impl EventStore for PostgresStore {
    async fn append(
        &self,
        tenant: TenantId,
        event: NewEvent,
    ) -> Result<AppendOutcome, DomainError> {
        event.validate()?;
        let t = tenant.as_uuid();
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        sqlx::query(
            "INSERT INTO spector_tenant_sequences (tenant_id) VALUES ($1) ON CONFLICT DO NOTHING",
        )
        .bind(t)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
        // Serialize only appends of this tenant. Pollers never observe reordered commits.
        sqlx::query_scalar::<_, i64>(
            "SELECT last_sequence FROM spector_tenant_sequences WHERE tenant_id = $1 FOR UPDATE",
        )
        .bind(t)
        .fetch_one(&mut *tx)
        .await
        .map_err(db_error)?;
        if let Some(row) = sqlx::query_as::<_, EventRow>(
            "SELECT tenant_id, sequence, event_id, occurred_at, kind, idempotency_key, payload FROM spector_events WHERE tenant_id = $1 AND idempotency_key = $2"
        ).bind(t).bind(&event.idempotency_key).fetch_optional(&mut *tx).await.map_err(db_error)? {
            if row.kind != event.kind || row.payload != event.payload {
                return Err(DomainError::Conflict);
            }
            let event = row.try_into()?;
            tx.commit().await.map_err(db_error)?;
            return Ok(AppendOutcome { event, created: false });
        }
        let sequence: i64 = sqlx::query_scalar(
            "UPDATE spector_tenant_sequences SET last_sequence = last_sequence + 1 WHERE tenant_id = $1 RETURNING last_sequence"
        ).bind(t).fetch_one(&mut *tx).await.map_err(db_error)?;
        let row = sqlx::query_as::<_, EventRow>(
            "INSERT INTO spector_events (tenant_id, sequence, event_id, kind, idempotency_key, payload) VALUES ($1,$2,$3,$4,$5,$6) RETURNING tenant_id, sequence, event_id, occurred_at, kind, idempotency_key, payload"
        ).bind(t).bind(sequence).bind(Uuid::new_v4()).bind(event.kind).bind(event.idempotency_key).bind(event.payload)
            .fetch_one(&mut *tx).await.map_err(db_error)?;
        let event = row.try_into()?;
        tx.commit().await.map_err(db_error)?;
        Ok(AppendOutcome {
            event,
            created: true,
        })
    }

    async fn list(&self, tenant: TenantId, query: EventQuery) -> Result<EventPage, DomainError> {
        let query = query.validate()?;
        let rows = sqlx::query_as::<_, EventRow>(
            "SELECT tenant_id, sequence, event_id, occurred_at, kind, idempotency_key, payload FROM spector_events WHERE tenant_id = $1 AND sequence > $2 ORDER BY sequence LIMIT $3"
        ).bind(tenant.as_uuid()).bind(query.after).bind(i64::from(query.limit) + 1)
            .fetch_all(&self.pool).await.map_err(db_error)?;
        let has_more = rows.len() > query.limit as usize;
        let events: Vec<Event> = rows
            .into_iter()
            .take(query.limit as usize)
            .map(Event::try_from)
            .collect::<Result<_, _>>()?;
        let next_after = events.last().map_or(query.after, |event| event.sequence);
        Ok(EventPage {
            events,
            next_after,
            has_more,
        })
    }

    async fn ready(&self) -> Result<(), DomainError> {
        // Validate schema accessibility, not merely a TCP connection.
        sqlx::query("SELECT 1 FROM spector_events LIMIT 1")
            .execute(&self.pool)
            .await
            .map_err(db_error)?;
        Ok(())
    }
}
