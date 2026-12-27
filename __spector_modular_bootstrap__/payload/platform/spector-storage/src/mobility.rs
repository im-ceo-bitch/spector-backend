//! Atomic airport queue, trip assignment and audit. Lock order:
//! policy row -> trip (when applicable) -> fleet hierarchy/session -> ticket.
use crate::{
    fleet::{locked_airport_candidate, locked_trip_candidate},
    trip::{clock, load, persist_transition},
    PostgresStore,
};
use async_trait::async_trait;
use spector_core::{RuntimeMode, TenantId};
use spector_dispatch::{Disposition, Plan, PLAN_TTL_MS};
use spector_fleet::{Candidate, CandidateResult};
use spector_mobility::*;
use spector_trip::{Action, Assignment, Command};
use sqlx::{types::Json, FromRow, PgConnection};
use uuid::Uuid;

fn error(e: sqlx::Error) -> MobilityError {
    if e.as_database_error()
        .is_some_and(|e| matches!(e.code().as_deref(), Some("23505") | Some("23503")))
    {
        return MobilityError::Conflict;
    }
    crate::db_error(e);
    MobilityError::Unavailable
}
async fn mode(conn: &mut PgConnection) -> Result<RuntimeMode, MobilityError> {
    let m: Option<String> =
        sqlx::query_scalar("SELECT mode FROM spector_runtime_identity WHERE singleton=true")
            .fetch_optional(conn)
            .await
            .map_err(error)?;
    m.ok_or(MobilityError::Inactive)?
        .parse()
        .map_err(|_| MobilityError::Internal)
}
#[derive(FromRow)]
struct PolicyRow {
    policy: Json<Policy>,
    published_at_ms: i64,
    retired_at_ms: Option<i64>,
}
impl PolicyRow {
    fn record(self) -> PolicyRecord {
        PolicyRecord {
            policy: self.policy.0,
            published_at_ms: self.published_at_ms,
            retired_at_ms: self.retired_at_ms,
        }
    }
}
async fn policy(
    conn: &mut PgConnection,
    t: Uuid,
    id: Uuid,
    lock: bool,
) -> Result<PolicyRecord, MobilityError> {
    valid_id(id)?;
    let sql = if lock {
        "SELECT policy,published_at_ms,retired_at_ms FROM spector_mobility_policies WHERE tenant_id=$1 AND id=$2 FOR UPDATE"
    } else {
        "SELECT policy,published_at_ms,retired_at_ms FROM spector_mobility_policies WHERE tenant_id=$1 AND id=$2"
    };
    let row = sqlx::query_as::<_, PolicyRow>(sql)
        .bind(t)
        .bind(id)
        .fetch_optional(conn)
        .await
        .map_err(error)?
        .ok_or(MobilityError::NotFound)?;
    Ok(row.record())
}
#[derive(FromRow)]
struct TicketRow {
    id: Uuid,
    policy_id: Uuid,
    session_id: Uuid,
    fleet_id: Uuid,
    driver_id: Uuid,
    vehicle_id: Uuid,
    admission: Json<JoinRequest>,
    joined_at_ms: i64,
    expires_at_ms: i64,
    updated_at_ms: i64,
    state: String,
    claimed_trip_id: Option<Uuid>,
}
impl TicketRow {
    fn ticket(&self, now: i64) -> Result<Ticket, MobilityError> {
        let mut state = TicketState::parse(&self.state)?;
        let mut updated = self.updated_at_ms;
        if state == TicketState::Waiting && self.expires_at_ms <= now {
            state = TicketState::Expired;
            updated = self.expires_at_ms;
        }
        Ok(Ticket {
            id: self.id,
            policy_id: self.policy_id,
            session_id: self.session_id,
            joined_at_ms: self.joined_at_ms,
            expires_at_ms: self.expires_at_ms,
            state,
            updated_at_ms: updated,
            claimed_trip_id: self.claimed_trip_id,
        })
    }
    fn matches(&self, c: &Candidate) -> bool {
        self.session_id == c.session_id
            && self.fleet_id == c.fleet_id
            && self.driver_id == c.driver_id
            && self.vehicle_id == c.vehicle_id
    }
}
async fn ticket(
    conn: &mut PgConnection,
    t: Uuid,
    id: Uuid,
) -> Result<Option<TicketRow>, MobilityError> {
    sqlx::query_as::<_, TicketRow>(
        "SELECT * FROM spector_airport_tickets WHERE tenant_id=$1 AND id=$2",
    )
    .bind(t)
    .bind(id)
    .fetch_optional(conn)
    .await
    .map_err(error)
}
async fn head(
    conn: &mut PgConnection,
    t: Uuid,
    p: Uuid,
    now: i64,
) -> Result<TicketRow, MobilityError> {
    sqlx::query_as::<_,TicketRow>("SELECT * FROM spector_airport_tickets WHERE tenant_id=$1 AND policy_id=$2 AND state='waiting' AND expires_at_ms>$3 ORDER BY fifo_seq LIMIT 1")
        .bind(t).bind(p).bind(now).fetch_optional(conn).await.map_err(error)?.ok_or(MobilityError::SupplyChanged)
}
async fn unclaimed(conn: &mut PgConnection, t: Uuid, c: &Candidate) -> Result<(), MobilityError> {
    let taken:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM spector_trips WHERE tenant_id=$1 AND state IN ('assigned','accepted','arrived','in_progress') AND (driver_id=$2 OR vehicle_id=$3 OR session_id=$4))")
        .bind(t).bind(c.driver_id).bind(c.vehicle_id).bind(c.session_id).fetch_one(conn).await.map_err(error)?;
    if taken {
        Err(MobilityError::SupplyChanged)
    } else {
        Ok(())
    }
}
async fn lookup(
    conn: &mut PgConnection,
    t: Uuid,
    p: Uuid,
    id: Uuid,
) -> Result<Option<ClaimDecision>, MobilityError> {
    let row:Option<Json<ClaimDecision>>=sqlx::query_scalar("SELECT decision FROM spector_airport_claims WHERE tenant_id=$1 AND policy_id=$2 AND claim_id=$3")
        .bind(t).bind(p).bind(id).fetch_optional(conn).await.map_err(error)?;
    Ok(row.map(|v| v.0))
}
async fn current_revision(
    conn: &mut PgConnection,
    t: Uuid,
    id: Uuid,
) -> Result<i64, MobilityError> {
    sqlx::query_scalar("SELECT revision FROM spector_fleet_sessions WHERE tenant_id=$1 AND id=$2")
        .bind(t)
        .bind(id)
        .fetch_optional(conn)
        .await
        .map_err(error)?
        .ok_or(MobilityError::SupplyChanged)
}
async fn expire_identity(
    conn: &mut PgConnection,
    t: Uuid,
    c: &Candidate,
    now: i64,
) -> Result<(), MobilityError> {
    // Only expired tickets of this identity are garbage-collected synchronously;
    // do not mutate still-live tickets in a different queue.
    sqlx::query("UPDATE spector_airport_tickets SET state='expired',updated_at_ms=expires_at_ms WHERE tenant_id=$1 AND state='waiting' AND expires_at_ms<=$2 AND (session_id=$3 OR driver_id=$4 OR vehicle_id=$5)")
        .bind(t).bind(now).bind(c.session_id).bind(c.driver_id).bind(c.vehicle_id).execute(conn).await.map_err(error)?;
    Ok(())
}

#[async_trait]
impl MobilityStore for PostgresStore {
    async fn mobility_publish(
        &self,
        t: TenantId,
        p: Policy,
    ) -> Result<Outcome<PolicyRecord>, MobilityError> {
        p.validate()?;
        let t = t.as_uuid();
        let mut tx = self.pool.begin().await.map_err(error)?;
        if !p.allowed_mode(mode(&mut tx).await?) {
            return Err(MobilityError::Inactive);
        }
        // Rare policy publications serialize code/version/validity checks.
        sqlx::query("LOCK TABLE spector_mobility_policies IN SHARE ROW EXCLUSIVE MODE")
            .execute(&mut *tx)
            .await
            .map_err(error)?;
        match policy(&mut tx, t, p.id, false).await {
            Ok(prev) => {
                if prev.policy != p {
                    return Err(MobilityError::Conflict);
                }
                tx.commit().await.map_err(error)?;
                return Ok(Outcome {
                    item: prev,
                    replayed: true,
                });
            }
            Err(MobilityError::NotFound) => {}
            Err(e) => return Err(e),
        }
        let conflict:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM spector_mobility_policies WHERE tenant_id=$1 AND code=$2 AND (version >= $3 OR (valid_from_ms<$5 AND LEAST(valid_until_ms,COALESCE(retired_at_ms,valid_until_ms))>$4)))")
            .bind(t).bind(&p.code).bind(p.version).bind(p.valid_from_ms).bind(p.valid_until_ms).fetch_one(&mut *tx).await.map_err(error)?;
        if conflict {
            return Err(MobilityError::Conflict);
        }
        if let Service::AirportQueue(a) = &p.service {
            let n:i64=sqlx::query_scalar("SELECT count(*) FROM spector_fleet_registry WHERE tenant_id=$1 AND kind='provider' AND id=ANY($2)")
                .bind(t).bind(&a.fleet_ids).fetch_one(&mut *tx).await.map_err(error)?;
            if n != a.fleet_ids.len() as i64 {
                return Err(MobilityError::Invalid(
                    "fleet allowlist contains unknown provider",
                ));
            }
        }
        let now = clock(&mut tx).await?;
        if p.valid_until_ms <= now {
            return Err(MobilityError::Inactive);
        }
        sqlx::query("INSERT INTO spector_mobility_policies(tenant_id,id,code,version,valid_from_ms,valid_until_ms,published_at_ms,policy) VALUES($1,$2,$3,$4,$5,$6,$7,$8)")
            .bind(t).bind(p.id).bind(&p.code).bind(p.version).bind(p.valid_from_ms).bind(p.valid_until_ms).bind(now).bind(Json(&p)).execute(&mut *tx).await.map_err(error)?;
        tx.commit().await.map_err(error)?;
        Ok(Outcome {
            item: PolicyRecord {
                policy: p,
                published_at_ms: now,
                retired_at_ms: None,
            },
            replayed: false,
        })
    }
    async fn mobility_policy(&self, t: TenantId, id: Uuid) -> Result<PolicyRecord, MobilityError> {
        let mut c = self.pool.acquire().await.map_err(error)?;
        policy(&mut c, t.as_uuid(), id, false).await
    }
    async fn mobility_policies(
        &self,
        t: TenantId,
        after: Option<Uuid>,
        limit: u32,
    ) -> Result<PolicyPage, MobilityError> {
        if !(1..=100).contains(&limit) {
            return Err(MobilityError::Invalid("limit must be 1..100"));
        }
        let mut items=sqlx::query_as::<_,PolicyRow>("SELECT policy,published_at_ms,retired_at_ms FROM spector_mobility_policies WHERE tenant_id=$1 AND id>$2 ORDER BY id LIMIT $3")
            .bind(t.as_uuid()).bind(after.unwrap_or(Uuid::nil())).bind(i64::from(limit)+1).fetch_all(&self.pool).await.map_err(error)?;
        let has_more = items.len() > limit as usize;
        items.truncate(limit as usize);
        let next_after_id = if has_more {
            items.last().map(|r| r.policy.id)
        } else {
            None
        };
        Ok(PolicyPage {
            items: items.into_iter().map(PolicyRow::record).collect(),
            next_after_id,
        })
    }
    async fn mobility_retire(
        &self,
        t: TenantId,
        id: Uuid,
    ) -> Result<Outcome<PolicyRecord>, MobilityError> {
        let t = t.as_uuid();
        let mut tx = self.pool.begin().await.map_err(error)?;
        let mut p = policy(&mut tx, t, id, true).await?;
        let replayed = p.retired_at_ms.is_some();
        if !replayed {
            let now = clock(&mut tx).await?.max(p.published_at_ms);
            sqlx::query("UPDATE spector_mobility_policies SET retired_at_ms=$3 WHERE tenant_id=$1 AND id=$2").bind(t).bind(id).bind(now).execute(&mut *tx).await.map_err(error)?;
            p.retired_at_ms = Some(now);
            // Retiring a queue releases every still-waiting ticket; claimed
            // trips and historical decisions remain untouched.
            sqlx::query("UPDATE spector_airport_tickets SET state=CASE WHEN expires_at_ms<=$3 THEN 'expired' ELSE 'withdrawn' END,updated_at_ms=LEAST(expires_at_ms,GREATEST(joined_at_ms,$3)) WHERE tenant_id=$1 AND policy_id=$2 AND state='waiting'")
                .bind(t).bind(id).bind(now).execute(&mut *tx).await.map_err(error)?;
        }
        tx.commit().await.map_err(error)?;
        Ok(Outcome { item: p, replayed })
    }
    async fn mobility_join(
        &self,
        t: TenantId,
        id: Uuid,
        req: JoinRequest,
    ) -> Result<Outcome<Ticket>, MobilityError> {
        req.validate()?;
        let t = t.as_uuid();
        let mut tx = self.pool.begin().await.map_err(error)?;
        let p = policy(&mut tx, t, id, true).await?;
        let a = p.policy.airport()?;
        if let Some(row) = ticket(&mut tx, t, req.ticket_id).await? {
            if row.policy_id != id || row.admission.0 != req {
                return Err(MobilityError::Conflict);
            }
            let item = row.ticket(clock(&mut tx).await?)?;
            tx.commit().await.map_err(error)?;
            return Ok(Outcome {
                item,
                replayed: true,
            });
        }
        p.active(mode(&mut tx).await?, clock(&mut tx).await?)?;
        let (c, now) = locked_trip_candidate(
            &mut tx,
            t,
            req.session_id,
            req.expected_session_revision,
            a.staging_query(),
        )
        .await?;
        p.active(mode(&mut tx).await?, now)?;
        if !a.admits(&c) {
            return Err(MobilityError::SupplyChanged);
        }
        unclaimed(&mut tx, t, &c).await?;
        expire_identity(&mut tx, t, &c, now).await?;
        let count:i64=sqlx::query_scalar("SELECT count(*) FROM spector_airport_tickets WHERE tenant_id=$1 AND policy_id=$2 AND state='waiting' AND expires_at_ms>$3")
            .bind(t).bind(id).bind(now).fetch_one(&mut *tx).await.map_err(error)?;
        if count >= i64::from(a.capacity) {
            return Err(MobilityError::Full);
        }
        let expires = (now + i64::from(a.ticket_ttl_seconds) * 1000).min(p.policy.valid_until_ms);
        let row=sqlx::query_as::<_,TicketRow>("INSERT INTO spector_airport_tickets(tenant_id,id,policy_id,session_id,fleet_id,driver_id,vehicle_id,admission,joined_at_ms,expires_at_ms,updated_at_ms,state) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$9,'waiting') RETURNING *")
            .bind(t).bind(req.ticket_id).bind(id).bind(c.session_id).bind(c.fleet_id).bind(c.driver_id).bind(c.vehicle_id).bind(Json(&req)).bind(now).bind(expires).fetch_one(&mut *tx).await.map_err(error)?;
        let item = row.ticket(now)?;
        tx.commit().await.map_err(error)?;
        Ok(Outcome {
            item,
            replayed: false,
        })
    }
    async fn mobility_withdraw(
        &self,
        t: TenantId,
        id: Uuid,
        tid: Uuid,
    ) -> Result<Outcome<Ticket>, MobilityError> {
        valid_id(tid)?;
        let t = t.as_uuid();
        let mut tx = self.pool.begin().await.map_err(error)?;
        policy(&mut tx, t, id, true).await?.policy.airport()?;
        let now = clock(&mut tx).await?;
        let row = ticket(&mut tx, t, tid)
            .await?
            .filter(|r| r.policy_id == id)
            .ok_or(MobilityError::NotFound)?;
        let item = row.ticket(now)?;
        if item.state == TicketState::Claimed {
            return Err(MobilityError::Conflict);
        }
        if item.state != TicketState::Waiting {
            tx.commit().await.map_err(error)?;
            return Ok(Outcome {
                item,
                replayed: true,
            });
        }
        let row=sqlx::query_as::<_,TicketRow>("UPDATE spector_airport_tickets SET state='withdrawn',updated_at_ms=GREATEST(joined_at_ms,$3) WHERE tenant_id=$1 AND id=$2 RETURNING *")
            .bind(t).bind(tid).bind(now).fetch_one(&mut *tx).await.map_err(error)?;
        let item = row.ticket(now)?;
        tx.commit().await.map_err(error)?;
        Ok(Outcome {
            item,
            replayed: false,
        })
    }
    async fn mobility_queue(&self, t: TenantId, id: Uuid) -> Result<QueueSnapshot, MobilityError> {
        let t = t.as_uuid();
        let mut tx = self.pool.begin().await.map_err(error)?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx)
            .await
            .map_err(error)?;
        let p = policy(&mut tx, t, id, false).await?;
        let a = p.policy.airport()?;
        let now = clock(&mut tx).await?;
        p.active(mode(&mut tx).await?, now)?;
        let rows=sqlx::query_as::<_,TicketRow>("SELECT * FROM spector_airport_tickets WHERE tenant_id=$1 AND policy_id=$2 AND state='waiting' AND expires_at_ms>$3 ORDER BY fifo_seq LIMIT $4")
            .bind(t).bind(id).bind(now).bind(i64::from(a.capacity)+1).fetch_all(&mut *tx).await.map_err(error)?;
        if rows.len() > a.capacity as usize {
            return Err(MobilityError::Internal);
        }
        let waiting = rows
            .iter()
            .map(|r| r.ticket(now))
            .collect::<Result<Vec<_>, _>>()?;
        tx.commit().await.map_err(error)?;
        Ok(QueueSnapshot {
            schema_version: SCHEMA,
            policy_id: id,
            as_of_ms: now,
            capacity: a.capacity,
            waiting,
        })
    }
    async fn mobility_claim_lookup(
        &self,
        t: TenantId,
        id: Uuid,
        claim: Uuid,
    ) -> Result<Option<ClaimDecision>, MobilityError> {
        valid_id(id)?;
        valid_id(claim)?;
        let mut c = self.pool.acquire().await.map_err(error)?;
        lookup(&mut c, t.as_uuid(), id, claim).await
    }
    async fn mobility_prepare(
        &self,
        t: TenantId,
        id: Uuid,
        req: &ClaimRequest,
    ) -> Result<ClaimContext, MobilityError> {
        req.validate()?;
        let t = t.as_uuid();
        let mut tx = self.pool.begin().await.map_err(error)?;
        let p = policy(&mut tx, t, id, true).await?;
        let a = p.policy.airport()?;
        let now = clock(&mut tx).await?;
        p.active(mode(&mut tx).await?, now)?;
        let trip = load(&mut tx, t, req.trip_id, true).await?;
        a.validate_trip(&trip)?;
        let q = req.dispatch_request(&p.policy)?.query(&trip)?;
        let h = head(&mut tx, t, id, now).await?;
        if h.id != req.expected_ticket_id {
            return Err(MobilityError::SupplyChanged);
        }
        let rev = current_revision(&mut tx, t, h.session_id).await?;
        let (c, now) = locked_airport_candidate(&mut tx, t, h.session_id, rev, q, h.id).await?;
        p.active(mode(&mut tx).await?, now)?;
        if h.expires_at_ms <= now || !h.matches(&c) || !a.admits(&c) {
            return Err(MobilityError::SupplyChanged);
        }
        unclaimed(&mut tx, t, &c).await?;
        let ticket = h.ticket(now)?;
        let candidates = CandidateResult {
            schema_version: spector_fleet::SCHEMA,
            evaluated_at_ms: now,
            candidates: vec![c],
        };
        tx.commit().await.map_err(error)?;
        Ok(ClaimContext {
            policy: p,
            ticket,
            trip,
            candidates,
        })
    }
    async fn mobility_commit(
        &self,
        t: TenantId,
        id: Uuid,
        req: &ClaimRequest,
        plan: &Plan,
    ) -> Result<Outcome<ClaimDecision>, MobilityError> {
        req.validate()?;
        let t = t.as_uuid();
        let mut tx = self.pool.begin().await.map_err(error)?;
        let p = policy(&mut tx, t, id, true).await?;
        if let Some(old) = lookup(&mut tx, t, id, req.claim_id).await? {
            if &old.request != req {
                return Err(MobilityError::Conflict);
            }
            tx.commit().await.map_err(error)?;
            return Ok(Outcome {
                item: old,
                replayed: true,
            });
        }
        let a = p.policy.airport()?;
        let now = clock(&mut tx).await?;
        p.active(mode(&mut tx).await?, now)?;
        let trip = load(&mut tx, t, req.trip_id, true).await?;
        a.validate_trip(&trip)?;
        let expected = req.dispatch_request(&p.policy)?;
        let q = expected.query(&trip)?;
        if plan.request != expected
            || plan.trip_id != req.trip_id
            || plan.schema_version != spector_dispatch::SCHEMA
            || plan.policy != spector_dispatch::POLICY
            || plan.considered != 1
            || plan.disposition != Disposition::Ranked
            || plan.ranked.len() != 1
            || plan.unreachable != 0
            || plan.above_pickup_limit != 0
        {
            return Err(MobilityError::NoRoute);
        }
        let ranked = &plan.ranked[0];
        if ranked.quote.pickup_seconds > u64::from(a.max_pickup_seconds) {
            return Err(MobilityError::NoRoute);
        }
        let h = head(&mut tx, t, id, now).await?;
        if h.id != req.expected_ticket_id || h.session_id != ranked.session_id {
            return Err(MobilityError::SupplyChanged);
        }
        let (c, now) =
            locked_airport_candidate(&mut tx, t, h.session_id, ranked.session_revision, q, h.id)
                .await?;
        p.active(mode(&mut tx).await?, now)?;
        if h.expires_at_ms <= now
            || !h.matches(&c)
            || !a.admits(&c)
            || !ranked.matches(&c)
            || plan.evaluated_at_ms <= 0
            || !(0..=PLAN_TTL_MS).contains(&now.saturating_sub(plan.evaluated_at_ms))
        {
            return Err(MobilityError::SupplyChanged);
        }
        plan.validate_eta_commit(now)?;
        unclaimed(&mut tx, t, &c).await?;
        let cmd = Command {
            command_id: req.claim_id,
            expected_revision: req.expected_trip_revision,
            transition: Action::Assign {
                session_id: c.session_id,
                expected_session_revision: c.session_revision,
                max_pickup_distance_m: f64::from(a.max_pickup_radius_m),
            },
        };
        let next = trip.transition(
            &cmd,
            now,
            Some(Assignment {
                session_id: c.session_id,
                session_revision: c.session_revision,
                fleet_id: c.fleet_id,
                driver_id: c.driver_id,
                vehicle_id: c.vehicle_id,
            }),
        )?;
        persist_transition(&mut tx, t, &next, &cmd).await?;
        crate::eta_decisions::attach_promise(
            &mut tx,
            t,
            &next,
            plan,
            0,
            spector_dispatch::AssignmentSource::Airport,
            Some(now.saturating_sub(h.joined_at_ms)),
        )
        .await?;
        let row=sqlx::query_as::<_,TicketRow>("UPDATE spector_airport_tickets SET state='claimed',claimed_trip_id=$3,updated_at_ms=GREATEST(joined_at_ms,$4) WHERE tenant_id=$1 AND id=$2 AND state='waiting' RETURNING *")
            .bind(t).bind(h.id).bind(req.trip_id).bind(now).fetch_one(&mut *tx).await.map_err(error)?;
        let decision = ClaimDecision {
            schema_version: SCHEMA,
            policy_id: id,
            request: req.clone(),
            ticket: row.ticket(now)?,
            trip: next,
            plan: plan.clone(),
            committed_at_ms: now,
        };
        sqlx::query("INSERT INTO spector_airport_claims(tenant_id,policy_id,claim_id,ticket_id,trip_id,request,decision,committed_at_ms) VALUES($1,$2,$3,$4,$5,$6,$7,$8)")
            .bind(t).bind(id).bind(req.claim_id).bind(h.id).bind(req.trip_id).bind(Json(req)).bind(Json(&decision)).bind(now).execute(&mut *tx).await.map_err(error)?;
        tx.commit().await.map_err(error)?;
        Ok(Outcome {
            item: decision,
            replayed: false,
        })
    }
    async fn mobility_ready(&self) -> Result<(), MobilityError> {
        sqlx::query("SELECT 1 FROM spector_mobility_policies LIMIT 1")
            .execute(&self.pool)
            .await
            .map_err(error)?;
        sqlx::query("SELECT 1 FROM spector_airport_tickets LIMIT 1")
            .execute(&self.pool)
            .await
            .map_err(error)?;
        sqlx::query("SELECT 1 FROM spector_airport_claims LIMIT 1")
            .execute(&self.pool)
            .await
            .map_err(error)?;
        Ok(())
    }
}
