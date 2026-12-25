//! Durable pull/ack connector delivery and narrow, owned-trip intake.
//! Connector row lock serializes credential rotation/revocation with use,
//! pending delivery creation/ack, and imports. Domain event capture is deferred
//! until commit by migration 0010.
use crate::{
    trip::{clock, journal, load, persist_transition},
    PostgresStore,
};
use async_trait::async_trait;
use serde_json::Value;
use spector_core::{RuntimeMode, TenantId};
use spector_enterprise::*;
use spector_trip::{Command, Trip, TripState};
use sqlx::{types::Json, FromRow, PgConnection};
use uuid::Uuid;

fn error(e: sqlx::Error) -> EnterpriseError {
    if e.as_database_error()
        .is_some_and(|e| matches!(e.code().as_deref(), Some("23505") | Some("23503")))
    {
        return EnterpriseError::Conflict;
    }
    crate::db_error(e);
    EnterpriseError::Unavailable
}
async fn mode(conn: &mut PgConnection) -> Result<RuntimeMode, EnterpriseError> {
    let value: Option<String> =
        sqlx::query_scalar("SELECT mode FROM spector_runtime_identity WHERE singleton=true")
            .fetch_optional(conn)
            .await
            .map_err(error)?;
    value
        .ok_or(EnterpriseError::Internal)?
        .parse()
        .map_err(|_| EnterpriseError::Internal)
}
#[derive(FromRow)]
struct ConnectorRow {
    config: Json<ConnectorConfig>,
    mode: String,
    revision: i64,
    created_at_ms: i64,
    updated_at_ms: i64,
    revoked_at_ms: Option<i64>,
    acknowledged_through: i64,
}
impl ConnectorRow {
    fn record(self) -> Result<Connector, EnterpriseError> {
        Ok(Connector {
            config: self.config.0,
            runtime_mode: self.mode.parse().map_err(|_| EnterpriseError::Internal)?,
            revision: self.revision,
            created_at_ms: self.created_at_ms,
            updated_at_ms: self.updated_at_ms,
            revoked_at_ms: self.revoked_at_ms,
            acknowledged_through: self.acknowledged_through,
        })
    }
}
async fn connector(
    conn: &mut PgConnection,
    t: Uuid,
    c: Uuid,
    lock: bool,
) -> Result<ConnectorRow, EnterpriseError> {
    id(c)?;
    let q = if lock {
        "SELECT * FROM spector_enterprise_connectors WHERE tenant_id=$1 AND id=$2 FOR UPDATE"
    } else {
        "SELECT * FROM spector_enterprise_connectors WHERE tenant_id=$1 AND id=$2"
    };
    sqlx::query_as(q)
        .bind(t)
        .bind(c)
        .fetch_optional(conn)
        .await
        .map_err(error)?
        .ok_or(EnterpriseError::NotFound)
}
async fn authenticate(
    conn: &mut PgConnection,
    key: CredentialDigest,
) -> Result<(Uuid, Connector), EnterpriseError> {
    // First find the owner; then lock that connector and re-read active
    // credentials. A rotation committed while we waited cannot authorize a
    // stale digest from the first statement's snapshot.
    let owner: Option<(Uuid, Uuid)> = sqlx::query_as(
        "SELECT tenant_id,connector_id FROM spector_enterprise_credentials WHERE digest=$1",
    )
    .bind(key.as_bytes())
    .fetch_optional(&mut *conn)
    .await
    .map_err(error)?;
    let (t, c) = owner.ok_or(EnterpriseError::Unauthenticated)?;
    let row = connector(conn, t, c, true).await.map_err(|e| {
        if matches!(e, EnterpriseError::NotFound) {
            EnterpriseError::Unauthenticated
        } else {
            e
        }
    })?;
    let active:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM spector_enterprise_credentials WHERE tenant_id=$1 AND connector_id=$2 AND digest=$3 AND revoked_at_ms IS NULL AND revision=$4)")
        .bind(t).bind(c).bind(key.as_bytes()).bind(row.revision).fetch_one(&mut *conn).await.map_err(error)?;
    if row.revoked_at_ms.is_some() || !active {
        return Err(EnterpriseError::Unauthenticated);
    }
    let record = row.record()?;
    if record.runtime_mode != mode(conn).await? {
        return Err(EnterpriseError::Unauthenticated);
    }
    Ok((t, record))
}
async fn insert_credential(
    conn: &mut PgConnection,
    t: Uuid,
    c: Uuid,
    rev: i64,
    d: CredentialDigest,
    now: i64,
) -> Result<(), EnterpriseError> {
    sqlx::query("INSERT INTO spector_enterprise_credentials(digest,tenant_id,connector_id,revision,created_at_ms) VALUES($1,$2,$3,$4,$5)")
        .bind(d.as_bytes()).bind(t).bind(c).bind(rev).bind(now).execute(conn).await.map_err(error)?;
    Ok(())
}
async fn historical_credential(
    conn: &mut PgConnection,
    t: Uuid,
    c: Uuid,
    rev: i64,
    d: CredentialDigest,
) -> Result<bool, EnterpriseError> {
    sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM spector_enterprise_credentials WHERE tenant_id=$1 AND connector_id=$2 AND revision=$3 AND digest=$4)")
        .bind(t).bind(c).bind(rev).bind(d.as_bytes()).fetch_one(conn).await.map_err(error)
}
async fn high_water(conn: &mut PgConnection, t: Uuid) -> Result<i64, EnterpriseError> {
    Ok(sqlx::query_scalar(
        "SELECT last_sequence FROM spector_enterprise_sequences WHERE tenant_id=$1",
    )
    .bind(t)
    .fetch_optional(conn)
    .await
    .map_err(error)?
    .unwrap_or(0))
}
#[derive(FromRow)]
struct EventRow {
    sequence: i64,
    topic: String,
    kind: String,
    entity_id: Uuid,
    occurred_at_ms: i64,
    snapshot: bool,
    payload: Value,
}
impl EventRow {
    fn event(self) -> Result<EnterpriseEvent, EnterpriseError> {
        Ok(EnterpriseEvent {
            schema_version: SCHEMA,
            sequence: self.sequence,
            topic: Topic::parse(&self.topic)?,
            kind: self.kind,
            entity_id: self.entity_id,
            occurred_at_ms: self.occurred_at_ms,
            snapshot: self.snapshot,
            payload: self.payload,
        })
    }
}
#[derive(FromRow)]
struct DeliveryRow {
    id: Uuid,
    from_sequence: i64,
    through_sequence: i64,
    event_count: i32,
    issued_at_ms: i64,
    acknowledged_at_ms: Option<i64>,
}
impl DeliveryRow {
    fn delivery(self) -> Result<Delivery, EnterpriseError> {
        Ok(Delivery {
            id: self.id,
            from_sequence: self.from_sequence,
            through_sequence: self.through_sequence,
            event_count: u32::try_from(self.event_count).map_err(|_| EnterpriseError::Internal)?,
            issued_at_ms: self.issued_at_ms,
            acknowledged_at_ms: self.acknowledged_at_ms,
        })
    }
}
async fn pending(
    conn: &mut PgConnection,
    t: Uuid,
    c: Uuid,
) -> Result<Option<Delivery>, EnterpriseError> {
    sqlx::query_as::<_,DeliveryRow>("SELECT id,from_sequence,through_sequence,event_count,issued_at_ms,acknowledged_at_ms FROM spector_enterprise_deliveries WHERE tenant_id=$1 AND connector_id=$2 AND acknowledged_at_ms IS NULL")
        .bind(t).bind(c).fetch_optional(conn).await.map_err(error)?.map(DeliveryRow::delivery).transpose()
}
async fn events(
    conn: &mut PgConnection,
    t: Uuid,
    c: &Connector,
    after: i64,
    through: Option<i64>,
    limit: u32,
) -> Result<Vec<EnterpriseEvent>, EnterpriseError> {
    let topics: Vec<String> = c
        .config
        .topics
        .iter()
        .map(|t| t.as_str().to_owned())
        .collect();
    // An own-trips connector cannot receive any other trip or fare. Its
    // immutable mapping is committed before corresponding feed visibility.
    sqlx::query_as::<_,EventRow>("SELECT e.sequence,e.topic,e.kind,e.entity_id,e.occurred_at_ms,e.snapshot,e.payload
        FROM spector_enterprise_events e
        WHERE e.tenant_id=$1 AND e.sequence>$2 AND ($3::bigint IS NULL OR e.sequence<=$3)
        AND e.topic=ANY($4) AND ($5 OR EXISTS(SELECT 1 FROM spector_enterprise_imports i WHERE i.tenant_id=e.tenant_id AND i.trip_id=e.entity_id AND i.connector_id=$6))
        ORDER BY e.sequence LIMIT $7")
        .bind(t).bind(after).bind(through).bind(topics).bind(c.config.visibility==Visibility::Tenant).bind(c.config.id).bind(i64::from(limit))
        .fetch_all(conn).await.map_err(error)?.into_iter().map(EventRow::event).collect()
}
async fn imported(
    conn: &mut PgConnection,
    t: Uuid,
    c: Uuid,
    ext: &str,
) -> Result<Option<(Uuid, i64)>, EnterpriseError> {
    sqlx::query_as("SELECT trip_id,created_at_ms FROM spector_enterprise_imports WHERE tenant_id=$1 AND connector_id=$2 AND external_id=$3")
        .bind(t).bind(c).bind(ext).fetch_optional(conn).await.map_err(error)
}
fn require_intake(c: &Connector) -> Result<(), EnterpriseError> {
    if !c.config.trip_intake {
        Err(EnterpriseError::Forbidden)
    } else {
        Ok(())
    }
}
fn receipt(mode: RuntimeMode, ext: String, trip: Uuid, now: i64) -> ImportReceipt {
    ImportReceipt {
        schema_version: SCHEMA,
        runtime_mode: mode,
        external_id: ext,
        trip_id: trip,
        initial_revision: 1,
        created_at_ms: now,
    }
}

#[async_trait]
impl EnterpriseStore for PostgresStore {
    async fn enterprise_provision(
        &self,
        t: TenantId,
        mut req: ProvisionRequest,
    ) -> Result<Outcome<Connector>, EnterpriseError> {
        req.config.validate()?;
        let digest = CredentialDigest::from_hex(&req.secret_sha256)?;
        let t = t.as_uuid();
        let c = req.config.id;
        let mut tx = self.pool.begin().await.map_err(error)?;
        let m = mode(&mut tx).await?;
        // Serialize only rare connector provisioning per tenant. No other
        // connector or business path acquires this advisory transaction lock.
        sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1::uuid::text,17017))")
            .bind(t)
            .execute(&mut *tx)
            .await
            .map_err(error)?;
        match connector(&mut tx, t, c, true).await {
            Ok(row) => {
                if row.config.0 != req.config
                    || !historical_credential(&mut tx, t, c, 1, digest).await?
                {
                    return Err(EnterpriseError::Conflict);
                }
                let item = row.record()?;
                tx.commit().await.map_err(error)?;
                return Ok(Outcome {
                    item,
                    replayed: true,
                });
            }
            Err(EnterpriseError::NotFound) => {}
            Err(e) => return Err(e),
        }
        let count:i64=sqlx::query_scalar("SELECT count(*) FROM spector_enterprise_connectors WHERE tenant_id=$1 AND revoked_at_ms IS NULL")
            .bind(t).fetch_one(&mut *tx).await.map_err(error)?;
        if count >= MAX_ACTIVE_CONNECTORS {
            return Err(EnterpriseError::Invalid("active connector limit reached"));
        }
        let cursor = match req.config.start_at {
            StartAt::Earliest => 0,
            StartAt::Latest => high_water(&mut tx, t).await?,
        };
        let now = clock(&mut tx).await?;
        let row=sqlx::query_as::<_,ConnectorRow>("INSERT INTO spector_enterprise_connectors(tenant_id,id,config,mode,revision,created_at_ms,updated_at_ms,acknowledged_through) VALUES($1,$2,$3,$4,1,$5,$5,$6) RETURNING *")
            .bind(t).bind(c).bind(Json(&req.config)).bind(m.as_str()).bind(now).bind(cursor).fetch_one(&mut *tx).await.map_err(error)?;
        insert_credential(&mut tx, t, c, 1, digest, now).await?;
        let item = row.record()?;
        tx.commit().await.map_err(error)?;
        Ok(Outcome {
            item,
            replayed: false,
        })
    }
    async fn enterprise_connector(
        &self,
        t: TenantId,
        c: Uuid,
    ) -> Result<Connector, EnterpriseError> {
        let mut conn = self.pool.acquire().await.map_err(error)?;
        connector(&mut conn, t.as_uuid(), c, false).await?.record()
    }
    async fn enterprise_connectors(
        &self,
        t: TenantId,
        after: Option<Uuid>,
        limit: u32,
    ) -> Result<ConnectorPage, EnterpriseError> {
        if !(1..=MAX_PAGE).contains(&limit) {
            return Err(EnterpriseError::Invalid("page limit must be 1..100"));
        }
        let mut items=sqlx::query_as::<_,ConnectorRow>("SELECT * FROM spector_enterprise_connectors WHERE tenant_id=$1 AND id>$2 ORDER BY id LIMIT $3")
            .bind(t.as_uuid()).bind(after.unwrap_or(Uuid::nil())).bind(i64::from(limit)+1).fetch_all(&self.pool).await.map_err(error)?;
        let has_more = items.len() > limit as usize;
        items.truncate(limit as usize);
        let next_after_id = if has_more {
            items.last().map(|r| r.config.id)
        } else {
            None
        };
        Ok(ConnectorPage {
            items: items
                .into_iter()
                .map(ConnectorRow::record)
                .collect::<Result<_, _>>()?,
            next_after_id,
        })
    }
    async fn enterprise_rotate(
        &self,
        t: TenantId,
        c: Uuid,
        req: RotateRequest,
    ) -> Result<Outcome<Connector>, EnterpriseError> {
        revision(req.expected_revision)?;
        let digest = CredentialDigest::from_hex(&req.secret_sha256)?;
        let t = t.as_uuid();
        let mut tx = self.pool.begin().await.map_err(error)?;
        let row = connector(&mut tx, t, c, true).await?;
        let next = req.expected_revision + 1;
        if row.revision >= next && historical_credential(&mut tx, t, c, next, digest).await? {
            let item = row.record()?;
            tx.commit().await.map_err(error)?;
            return Ok(Outcome {
                item,
                replayed: true,
            });
        }
        if row.revoked_at_ms.is_some() || row.revision != req.expected_revision {
            return Err(EnterpriseError::Conflict);
        }
        let now = clock(&mut tx).await?.max(row.updated_at_ms);
        let revoked=sqlx::query("UPDATE spector_enterprise_credentials SET revoked_at_ms=GREATEST(created_at_ms,$3) WHERE tenant_id=$1 AND connector_id=$2 AND revoked_at_ms IS NULL")
            .bind(t).bind(c).bind(now).execute(&mut *tx).await.map_err(error)?.rows_affected();
        if revoked != 1 {
            return Err(EnterpriseError::Internal);
        }
        insert_credential(&mut tx, t, c, next, digest, now).await?;
        let row=sqlx::query_as::<_,ConnectorRow>("UPDATE spector_enterprise_connectors SET revision=$3,updated_at_ms=$4 WHERE tenant_id=$1 AND id=$2 RETURNING *")
            .bind(t).bind(c).bind(next).bind(now).fetch_one(&mut *tx).await.map_err(error)?;
        let item = row.record()?;
        tx.commit().await.map_err(error)?;
        Ok(Outcome {
            item,
            replayed: false,
        })
    }
    async fn enterprise_revoke(
        &self,
        t: TenantId,
        c: Uuid,
        req: RevokeRequest,
    ) -> Result<Outcome<Connector>, EnterpriseError> {
        revision(req.expected_revision)?;
        let t = t.as_uuid();
        let mut tx = self.pool.begin().await.map_err(error)?;
        let row = connector(&mut tx, t, c, true).await?;
        if row.revoked_at_ms.is_some() && row.revision == req.expected_revision + 1 {
            let item = row.record()?;
            tx.commit().await.map_err(error)?;
            return Ok(Outcome {
                item,
                replayed: true,
            });
        }
        if row.revoked_at_ms.is_some() || row.revision != req.expected_revision {
            return Err(EnterpriseError::Conflict);
        }
        let now = clock(&mut tx).await?.max(row.updated_at_ms);
        let n=sqlx::query("UPDATE spector_enterprise_credentials SET revoked_at_ms=GREATEST(created_at_ms,$3) WHERE tenant_id=$1 AND connector_id=$2 AND revoked_at_ms IS NULL")
            .bind(t).bind(c).bind(now).execute(&mut *tx).await.map_err(error)?.rows_affected();
        if n != 1 {
            return Err(EnterpriseError::Internal);
        }
        let row=sqlx::query_as::<_,ConnectorRow>("UPDATE spector_enterprise_connectors SET revision=revision+1,updated_at_ms=$3,revoked_at_ms=$3 WHERE tenant_id=$1 AND id=$2 RETURNING *")
            .bind(t).bind(c).bind(now).fetch_one(&mut *tx).await.map_err(error)?;
        let item = row.record()?;
        tx.commit().await.map_err(error)?;
        Ok(Outcome {
            item,
            replayed: false,
        })
    }
    async fn enterprise_pull(
        &self,
        key: CredentialDigest,
        req: PullRequest,
    ) -> Result<FeedBatch, EnterpriseError> {
        req.validate()?;
        let mut tx = self.pool.begin().await.map_err(error)?;
        let (t, c) = authenticate(&mut tx, key).await?;
        let (delivery, items, replayed) = if let Some(d) = pending(&mut tx, t, c.config.id).await? {
            if d.from_sequence != c.acknowledged_through || d.event_count > MAX_BATCH {
                return Err(EnterpriseError::Internal);
            }
            let items = events(
                &mut tx,
                t,
                &c,
                d.from_sequence,
                Some(d.through_sequence),
                d.event_count,
            )
            .await?;
            if items.len() != d.event_count as usize
                || items.last().map(|e| e.sequence) != Some(d.through_sequence)
            {
                return Err(EnterpriseError::Internal);
            }
            (Some(d), items, true)
        } else {
            let items = events(&mut tx, t, &c, c.acknowledged_through, None, req.limit).await?;
            if let Some(last) = items.last() {
                let now = clock(&mut tx).await?;
                let row=sqlx::query_as::<_,DeliveryRow>("INSERT INTO spector_enterprise_deliveries(tenant_id,connector_id,id,from_sequence,through_sequence,event_count,issued_at_ms) VALUES($1,$2,$3,$4,$5,$6,$7) RETURNING *")
                    .bind(t).bind(c.config.id).bind(Uuid::new_v4()).bind(c.acknowledged_through).bind(last.sequence).bind(items.len() as i32).bind(now).fetch_one(&mut *tx).await.map_err(error)?;
                (Some(row.delivery()?), items, false)
            } else {
                (None, items, false)
            }
        };
        tx.commit().await.map_err(error)?;
        Ok(FeedBatch {
            schema_version: SCHEMA,
            runtime_mode: c.runtime_mode,
            connector_id: c.config.id,
            acknowledged_through: c.acknowledged_through,
            delivery,
            events: items,
            replayed,
        })
    }
    async fn enterprise_ack(
        &self,
        key: CredentialDigest,
        req: AckRequest,
    ) -> Result<AckReceipt, EnterpriseError> {
        req.validate()?;
        let mut tx = self.pool.begin().await.map_err(error)?;
        let (t, c) = authenticate(&mut tx, key).await?;
        let mut d=sqlx::query_as::<_,DeliveryRow>("SELECT * FROM spector_enterprise_deliveries WHERE tenant_id=$1 AND connector_id=$2 AND id=$3")
            .bind(t).bind(c.config.id).bind(req.delivery_id).fetch_optional(&mut *tx).await.map_err(error)?.ok_or(EnterpriseError::NotFound)?.delivery()?;
        if req.through_sequence != d.through_sequence {
            return Err(EnterpriseError::Conflict);
        }
        if d.acknowledged_at_ms.is_some() {
            tx.commit().await.map_err(error)?;
            return Ok(AckReceipt {
                delivery: d,
                acknowledged_through: c.acknowledged_through,
                replayed: true,
            });
        }
        if d.from_sequence != c.acknowledged_through {
            return Err(EnterpriseError::Conflict);
        }
        let now = clock(&mut tx).await?.max(d.issued_at_ms);
        sqlx::query("UPDATE spector_enterprise_deliveries SET acknowledged_at_ms=$4 WHERE tenant_id=$1 AND connector_id=$2 AND id=$3")
            .bind(t).bind(c.config.id).bind(d.id).bind(now).execute(&mut *tx).await.map_err(error)?;
        sqlx::query("UPDATE spector_enterprise_connectors SET acknowledged_through=$3 WHERE tenant_id=$1 AND id=$2")
            .bind(t).bind(c.config.id).bind(d.through_sequence).execute(&mut *tx).await.map_err(error)?;
        d.acknowledged_at_ms = Some(now);
        let acknowledged_through = d.through_sequence;
        tx.commit().await.map_err(error)?;
        Ok(AckReceipt {
            delivery: d,
            acknowledged_through,
            replayed: false,
        })
    }
    async fn enterprise_import(
        &self,
        key: CredentialDigest,
        req: ImportRequest,
    ) -> Result<Outcome<ImportReceipt>, EnterpriseError> {
        external_id(&req.external_id)?;
        let mut tx = self.pool.begin().await.map_err(error)?;
        let (t, c) = authenticate(&mut tx, key).await?;
        require_intake(&c)?;
        if let Some((trip_id, at)) = imported(&mut tx, t, c.config.id, &req.external_id).await? {
            let trip = load(&mut tx, t, trip_id, false).await?;
            if trip.request != req.trip_request(trip_id)? {
                return Err(EnterpriseError::Conflict);
            }
            tx.commit().await.map_err(error)?;
            return Ok(Outcome {
                item: receipt(c.runtime_mode, req.external_id, trip_id, at),
                replayed: true,
            });
        }
        let trip_id = Uuid::new_v4();
        let request = req.trip_request(trip_id)?;
        let now = clock(&mut tx).await?;
        let trip = Trip::new(request.clone(), now)?;
        sqlx::query("INSERT INTO spector_trips(tenant_id,id,external_ref,request,state,revision,created_at_ms,updated_at_ms) VALUES($1,$2,$3,$4,'requested',1,$5,$5)")
            .bind(t).bind(trip_id).bind(&request.external_ref).bind(Json(&request)).bind(now).execute(&mut *tx).await.map_err(error)?;
        journal(&mut tx, t, &trip, None).await?;
        sqlx::query("INSERT INTO spector_enterprise_imports(tenant_id,connector_id,external_id,trip_id,created_at_ms) VALUES($1,$2,$3,$4,$5)")
            .bind(t).bind(c.config.id).bind(&req.external_id).bind(trip_id).bind(now).execute(&mut *tx).await.map_err(error)?;
        tx.commit().await.map_err(error)?;
        Ok(Outcome {
            item: receipt(c.runtime_mode, req.external_id, trip_id, now),
            replayed: false,
        })
    }
    async fn enterprise_status(
        &self,
        key: CredentialDigest,
        ext: String,
    ) -> Result<ImportStatus, EnterpriseError> {
        external_id(&ext)?;
        let mut tx = self.pool.begin().await.map_err(error)?;
        let (t, c) = authenticate(&mut tx, key).await?;
        require_intake(&c)?;
        let (trip_id, _) = imported(&mut tx, t, c.config.id, &ext)
            .await?
            .ok_or(EnterpriseError::NotFound)?;
        let trip = load(&mut tx, t, trip_id, false).await?;
        let item = ImportStatus::new(c.runtime_mode, ext, &trip);
        tx.commit().await.map_err(error)?;
        Ok(item)
    }
    async fn enterprise_cancel(
        &self,
        key: CredentialDigest,
        ext: String,
        req: CancelRequest,
    ) -> Result<Outcome<ImportStatus>, EnterpriseError> {
        external_id(&ext)?;
        let command = req.command()?;
        let mut tx = self.pool.begin().await.map_err(error)?;
        let (t, c) = authenticate(&mut tx, key).await?;
        require_intake(&c)?;
        let (trip_id, _) = imported(&mut tx, t, c.config.id, &ext)
            .await?
            .ok_or(EnterpriseError::NotFound)?;
        let trip = load(&mut tx, t, trip_id, true).await?;
        let prior:Option<(Json<Command>,Json<Trip>)>=sqlx::query_as("SELECT command,result FROM spector_trip_journal WHERE tenant_id=$1 AND trip_id=$2 AND command_id=$3")
            .bind(t).bind(trip_id).bind(command.command_id).fetch_optional(&mut *tx).await.map_err(error)?;
        if let Some((old, result)) = prior {
            if old.0 != command {
                return Err(EnterpriseError::Conflict);
            }
            let item = ImportStatus::new(c.runtime_mode, ext, &result.0);
            tx.commit().await.map_err(error)?;
            return Ok(Outcome {
                item,
                replayed: true,
            });
        }
        // Partner cancellation is intentionally narrower than the operator
        // API. Once assigned, normal operator workflow owns cancellation.
        if trip.state != TripState::Requested {
            return Err(EnterpriseError::Conflict);
        }
        let next = trip.transition(&command, clock(&mut tx).await?, None)?;
        persist_transition(&mut tx, t, &next, &command).await?;
        let item = ImportStatus::new(c.runtime_mode, ext, &next);
        tx.commit().await.map_err(error)?;
        Ok(Outcome {
            item,
            replayed: false,
        })
    }
    async fn enterprise_ready(&self) -> Result<(), EnterpriseError> {
        sqlx::query("SELECT 1 FROM spector_enterprise_events LIMIT 1")
            .execute(&self.pool)
            .await
            .map_err(error)?;
        sqlx::query("SELECT 1 FROM spector_enterprise_connectors LIMIT 1")
            .execute(&self.pool)
            .await
            .map_err(error)?;
        sqlx::query("SELECT 1 FROM spector_enterprise_credentials LIMIT 1")
            .execute(&self.pool)
            .await
            .map_err(error)?;
        sqlx::query("SELECT 1 FROM spector_enterprise_deliveries LIMIT 1")
            .execute(&self.pool)
            .await
            .map_err(error)?;
        sqlx::query("SELECT 1 FROM spector_enterprise_imports LIMIT 1")
            .execute(&self.pool)
            .await
            .map_err(error)?;
        Ok(())
    }
}
