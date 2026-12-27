//! Durable PostgreSQL event journal, scoped by authenticated tenant.
mod demand;
mod dispatch;
mod enterprise;
mod eta_decisions;
mod fleet;
mod mobile;
mod mobility;
mod pricing;
mod telemetry;
mod traffic;
mod trip;
use async_trait::async_trait;
use serde_json::Value;
use spector_core::{
    AppendOutcome, DomainError, Event, EventPage, EventQuery, EventStore, NewEvent, RuntimeMode,
    TenantId,
};
use sqlx::{
    postgres::{PgConnectOptions, PgPoolOptions, PgSslMode},
    FromRow, PgPool,
};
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
    #[error("production database requires a named local database or remote TLS verify-full")]
    ProductionTransport,
    #[error("database migrations do not exactly match this release")]
    SchemaMismatch,
    #[error("production serving role is privileged or has an unsafe search path")]
    UnsafeRole,
}

impl PostgresStore {
    /// Use SQLx's own parser, not string matching against a connection URI.
    /// Literal loopback/Unix sockets may use local OS transport; remote targets
    /// must verify the CA and hostname. Never include the URI in errors.
    pub fn validate_production_url(url: &str) -> Result<(), InitError> {
        let options: PgConnectOptions = url.parse().map_err(|_| InitError::ProductionTransport)?;
        let local = options.get_socket().is_some_and(|p| p.is_absolute())
            || options
                .get_host()
                .parse::<std::net::IpAddr>()
                .is_ok_and(|ip| ip.is_loopback());
        if options.get_database().is_none_or(str::is_empty)
            || options.get_options().is_some()
            || (!local && !matches!(options.get_ssl_mode(), PgSslMode::VerifyFull))
        {
            return Err(InitError::ProductionTransport);
        }
        Ok(())
    }

    /// Run before migrations, since a mismatch must not mutate the wrong DB.
    /// A production bootstrap requires a fresh dedicated DB or an existing
    /// production marker; an unmarked legacy DB must be reviewed by its DBA.
    pub async fn preflight_migration(&self, mode: RuntimeMode) -> Result<(), DomainError> {
        let public_schema: bool =
            sqlx::query_scalar("SELECT current_schemas(false)=ARRAY['public']::name[]")
                .fetch_one(&self.pool)
                .await
                .map_err(db_error)?;
        if !public_schema {
            return Err(DomainError::Conflict);
        }
        let marker: bool =
            sqlx::query_scalar("SELECT to_regclass('public.spector_runtime_identity') IS NOT NULL")
                .fetch_one(&self.pool)
                .await
                .map_err(db_error)?;
        if marker {
            let prior: Option<String> = sqlx::query_scalar(
                "SELECT mode FROM public.spector_runtime_identity WHERE singleton=true",
            )
            .fetch_optional(&self.pool)
            .await
            .map_err(db_error)?;
            if let Some(prior) = prior {
                return if prior == mode.as_str() {
                    Ok(())
                } else {
                    Err(DomainError::Conflict)
                };
            }
        }
        if mode == RuntimeMode::Production {
            let existing: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM pg_catalog.pg_class c JOIN pg_catalog.pg_namespace n ON n.oid=c.relnamespace WHERE n.nspname='public' AND c.relkind IN ('r','p') AND left(c.relname,8)='spector_')",
            ).fetch_one(&self.pool).await.map_err(db_error)?;
            if existing {
                return Err(DomainError::Conflict);
            }
        }
        Ok(())
    }

    /// Serving/maintenance checks do not lock or rewrite the deployment marker.
    pub async fn verify_runtime_mode(&self, mode: RuntimeMode) -> Result<(), DomainError> {
        let prior: Option<String> = sqlx::query_scalar(
            "SELECT mode FROM public.spector_runtime_identity WHERE singleton=true",
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(db_error)?;
        if prior.as_deref() == Some(mode.as_str()) {
            Ok(())
        } else {
            Err(DomainError::Conflict)
        }
    }

    /// Verify every applied SQLx migration (version, success and SHA-384).
    /// No DDL or migration-table writes from the serving role.
    pub async fn verify_schema(&self) -> Result<(), InitError> {
        let applied: Vec<(i64, bool, Vec<u8>)> = sqlx::query_as(
            "SELECT version, success, checksum FROM public._sqlx_migrations ORDER BY version",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(|_| InitError::SchemaMismatch)?;
        let expected: Vec<_> = MIGRATOR
            .iter()
            .filter(|m| m.migration_type.is_up_migration())
            .collect();
        if applied.len() != expected.len()
            || !applied
                .iter()
                .zip(expected)
                .all(|((version, success, checksum), migration)| {
                    *version == migration.version
                        && *success
                        && checksum.as_slice() == migration.checksum.as_ref()
                })
        {
            return Err(InitError::SchemaMismatch);
        }
        Ok(())
    }

    /// The release serving profile uses direct DML grants, never the migration
    /// owner, a superuser, inherited admin roles, or schema creation rights.
    pub async fn verify_production_role(&self) -> Result<(), InitError> {
        let restricted: bool = sqlx::query_scalar(
            "SELECT current_user=session_user AND current_schemas(false)=ARRAY['public']::name[]
             AND NOT (r.rolsuper OR r.rolcreaterole OR r.rolcreatedb OR r.rolreplication OR r.rolbypassrls)
             AND NOT EXISTS (SELECT 1 FROM pg_catalog.pg_roles parent WHERE parent.oid<>r.oid AND pg_has_role(r.oid,parent.oid,'MEMBER'))
             AND NOT has_schema_privilege(current_user,'public','CREATE')
             AND NOT has_database_privilege(current_user,current_database(),'CREATE')
             AND NOT has_table_privilege(current_user,'public.spector_runtime_identity','INSERT,UPDATE,DELETE,TRUNCATE,TRIGGER,REFERENCES')
             AND NOT has_table_privilege(current_user,'public._sqlx_migrations','INSERT,UPDATE,DELETE,TRUNCATE,TRIGGER,REFERENCES')
             AND NOT EXISTS (SELECT 1 FROM pg_catalog.pg_class c JOIN pg_catalog.pg_namespace n ON n.oid=c.relnamespace WHERE n.nspname='public' AND c.relowner=r.oid)
             FROM pg_catalog.pg_roles r WHERE r.rolname=current_user"
        ).fetch_one(&self.pool).await.map_err(|_| InitError::UnsafeRole)?;
        if !restricted {
            return Err(InitError::UnsafeRole);
        }
        Ok(())
    }

    pub async fn connect(url: &str, max_connections: u32) -> Result<Self, InitError> {
        let pool = PgPoolOptions::new()
            .max_connections(max_connections)
            .acquire_timeout(Duration::from_secs(5))
            .connect(url)
            .await
            .map_err(|_| InitError::Connection)?;
        Ok(Self { pool })
    }
    /// Serving pool only: PostgreSQL itself bounds abandoned statements and
    /// locks, even when an HTTP/gRPC caller disconnects. migrations/maintenance
    /// use the separate ordinary pool and are not constrained by these deadlines.
    pub async fn connect_serving(
        url: &str,
        max_connections: u32,
        request_timeout: Duration,
    ) -> Result<Self, InitError> {
        let statement_ms = request_timeout.as_millis().clamp(1, 120_000);
        let lock_ms = (statement_ms / 2).clamp(1, 2_000);
        let idle_ms = statement_ms.saturating_mul(2);
        let pool = PgPoolOptions::new()
            .max_connections(max_connections)
            .acquire_timeout(request_timeout.min(Duration::from_secs(5)))
            .after_connect(move |connection, _| {
                Box::pin(async move {
                    sqlx::query(
                        "SELECT set_config('statement_timeout', $1, false),                          set_config('lock_timeout', $2, false),                          set_config('idle_in_transaction_session_timeout', $3, false)",
                    )
                    .bind(statement_ms.to_string())
                    .bind(lock_ms.to_string())
                    .bind(idle_ms.to_string())
                    .execute(connection)
                    .await?;
                    Ok(())
                })
            })
            .connect(url)
            .await
            .map_err(|_| InitError::Connection)?;
        Ok(Self { pool })
    }

    pub fn pool_stats(&self) -> (u32, usize) {
        (self.pool.size(), self.pool.num_idle())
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
                    let populated:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM spector_events) OR EXISTS(SELECT 1 FROM spector_fleet_registry) OR EXISTS(SELECT 1 FROM spector_telemetry_samples) OR EXISTS(SELECT 1 FROM spector_trips) OR EXISTS(SELECT 1 FROM spector_telemetry_vehicles) OR EXISTS(SELECT 1 FROM spector_traffic_snapshots) OR EXISTS(SELECT 1 FROM spector_tenant_sequences) OR EXISTS(SELECT 1 FROM spector_fare_tariffs) OR EXISTS(SELECT 1 FROM spector_demand_coverage) OR EXISTS(SELECT 1 FROM spector_mobility_policies) OR EXISTS(SELECT 1 FROM spector_enterprise_events) OR EXISTS(SELECT 1 FROM spector_enterprise_connectors)")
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

#[cfg(test)]
mod reliability_tests {
    use super::*;

    #[test]
    fn production_dsn_checks_actual_sqlx_options() {
        assert!(PostgresStore::validate_production_url("postgres://r@127.0.0.1/db").is_ok());
        assert!(PostgresStore::validate_production_url(
            "postgres://r@db.example.test/db?sslmode=verify-full"
        )
        .is_ok());
        assert!(PostgresStore::validate_production_url(
            "postgres://r@db.example.test/db?sslmode=require"
        )
        .is_err());
        assert!(PostgresStore::validate_production_url(
            "postgres://r@db.example.test/db?sslmode=verify-ca"
        )
        .is_err());
        assert!(PostgresStore::validate_production_url(
            "postgres://r@db.example.test/db?sslmode=disable"
        )
        .is_err());
        assert!(PostgresStore::validate_production_url(
            "postgres://r@127.0.0.1/db?host=db.example.test&sslmode=disable"
        )
        .is_err());
    }

    #[tokio::test]
    #[ignore = "requires disposable PostgreSQL in TEST_DATABASE_URL"]
    async fn serving_pool_bounds_queries_and_locks() {
        let url = std::env::var("TEST_DATABASE_URL").expect("test database required");
        let store = PostgresStore::connect_serving(&url, 2, Duration::from_secs(1))
            .await
            .unwrap();
        let statement: String = sqlx::query_scalar("SHOW statement_timeout")
            .fetch_one(&store.pool)
            .await
            .unwrap();
        let locks: String = sqlx::query_scalar("SHOW lock_timeout")
            .fetch_one(&store.pool)
            .await
            .unwrap();
        let idle: String = sqlx::query_scalar("SHOW idle_in_transaction_session_timeout")
            .fetch_one(&store.pool)
            .await
            .unwrap();
        assert_eq!(statement, "1s");
        assert_eq!(locks, "500ms");
        assert_eq!(idle, "2s");
        let error = sqlx::query("SELECT pg_sleep(3)")
            .execute(&store.pool)
            .await
            .unwrap_err();
        assert_eq!(
            error.as_database_error().unwrap().code().as_deref(),
            Some("57014")
        );
        let value: i32 = sqlx::query_scalar("SELECT 1")
            .fetch_one(&store.pool)
            .await
            .unwrap();
        assert_eq!(value, 1);
        store.close().await;
    }
}
