//! Consistent tenant-scoped aggregate history, policy and eligible supply.
use super::*;
use spector_mobility::Policy as MobilityPolicy;
use sqlx::FromRow;

#[derive(FromRow)]
struct PolicyRow {
    policy: Json<PositioningPolicy>,
    mode: String,
    published_at_ms: i64,
}
async fn latest(
    conn: &mut PgConnection,
    t: TenantId,
    reference: &PolicyRef,
    mode: RuntimeMode,
    now: i64,
) -> Result<PositioningPolicy, DomainError> {
    reference.validate()?;
    let row=sqlx::query_as::<_,PolicyRow>("SELECT policy,mode,published_at_ms FROM spector_positioning_policies WHERE tenant_id=$1 AND policy_id=$2 ORDER BY version DESC LIMIT 1")
        .bind(t.as_uuid()).bind(&reference.policy_id).fetch_optional(conn).await.map_err(db_error)?.ok_or(DomainError::Conflict)?;
    if row.mode != mode.as_str() || row.policy.reference != *reference {
        return Err(DomainError::Conflict);
    }
    row.policy.active(mode, now)?;
    Ok(row.policy.0)
}
pub(super) async fn publish(
    store: &PostgresStore,
    t: TenantId,
    policy: PositioningPolicy,
    mode: RuntimeMode,
) -> Result<PolicyReceipt, DomainError> {
    policy.validate(mode)?;
    let mut tx = store.pool.begin().await.map_err(db_error)?;
    mode_check(&mut tx, mode).await?;
    // Serialize versions of one tenant-owned policy; unrelated policies do not block.
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1,0))")
        .bind(format!(
            "demand-policy:{}:{}",
            t.as_uuid(),
            policy.reference.policy_id
        ))
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
    let now = now_ms(&mut tx).await?;
    let old=sqlx::query_as::<_,PolicyRow>("SELECT policy,mode,published_at_ms FROM spector_positioning_policies WHERE tenant_id=$1 AND policy_id=$2 AND version=$3")
        .bind(t.as_uuid()).bind(&policy.reference.policy_id).bind(i64::from(policy.reference.version)).fetch_optional(&mut *tx).await.map_err(db_error)?;
    if let Some(row) = old {
        if row.mode != mode.as_str() || row.policy.0 != policy {
            return Err(DomainError::Conflict);
        }
        tx.commit().await.map_err(db_error)?;
        return Ok(PolicyReceipt {
            policy,
            replayed: true,
            published_at_ms: row.published_at_ms,
        });
    }
    let max: Option<i64> = sqlx::query_scalar(
        "SELECT MAX(version) FROM spector_positioning_policies WHERE tenant_id=$1 AND policy_id=$2",
    )
    .bind(t.as_uuid())
    .bind(&policy.reference.policy_id)
    .fetch_one(&mut *tx)
    .await
    .map_err(db_error)?;
    if i64::from(policy.reference.version) != max.unwrap_or(0) + 1 || policy.valid_until_ms <= now {
        return Err(DomainError::Conflict);
    }
    sqlx::query("INSERT INTO spector_positioning_policies(tenant_id,policy_id,version,mode,policy,published_at_ms) VALUES($1,$2,$3,$4,$5,$6)")
        .bind(t.as_uuid()).bind(&policy.reference.policy_id).bind(i64::from(policy.reference.version)).bind(mode.as_str()).bind(Json(&policy)).bind(now)
        .execute(&mut *tx).await.map_err(db_error)?;
    tx.commit().await.map_err(db_error)?;
    Ok(PolicyReceipt {
        policy,
        replayed: false,
        published_at_ms: now,
    })
}
fn coverage_name(c: OfflineCoverage) -> &'static str {
    match c {
        OfflineCoverage::CompleteRequests => "complete_requests",
        OfflineCoverage::ServedOnly => "served_only",
    }
}
fn parse_coverage(s: &str) -> Result<OfflineCoverage, DomainError> {
    match s {
        "complete_requests" => Ok(OfflineCoverage::CompleteRequests),
        "served_only" => Ok(OfflineCoverage::ServedOnly),
        _ => Err(DomainError::Internal),
    }
}
#[derive(FromRow)]
struct OfflineRow {
    zone_id: String,
    zone: Json<Zone>,
    mode: String,
    coverage: String,
    observed_count: i32,
    evidence_ref: String,
    policy_id: String,
    version: i64,
    recorded_at_ms: i64,
}
pub(super) async fn offline(
    store: &PostgresStore,
    t: TenantId,
    o: OfflineObservation,
    mode: RuntimeMode,
) -> Result<OfflineReceipt, DomainError> {
    let mut tx = store.pool.begin().await.map_err(db_error)?;
    mode_check(&mut tx, mode).await?;
    // Coordinate with publish so a superseded policy cannot submit new observations.
    o.policy.validate()?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1,0))")
        .bind(format!(
            "demand-policy:{}:{}",
            t.as_uuid(),
            o.policy.policy_id
        ))
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
    let now = now_ms(&mut tx).await?;
    o.validate(now)?;
    let p = latest(&mut tx, t, &o.policy, mode, now).await?;
    let zone = p
        .analysis
        .zones
        .iter()
        .find(|z| z.id == o.zone_id)
        .ok_or(DomainError::Invalid("unknown offline zone"))?;
    let inserted=sqlx::query("INSERT INTO spector_offline_demand(tenant_id,market,service_class,zone_id,slot_start_ms,mode,zone,coverage,observed_count,evidence_ref,policy_id,version,recorded_at_ms) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13) ON CONFLICT DO NOTHING")
        .bind(t.as_uuid()).bind(&p.analysis.market).bind(p.analysis.service_class.as_str()).bind(&o.zone_id).bind(o.slot_start_ms)
        .bind(mode.as_str()).bind(Json(zone)).bind(coverage_name(o.coverage)).bind(o.count as i32).bind(&o.evidence_ref)
        .bind(&o.policy.policy_id).bind(i64::from(o.policy.version)).bind(now).execute(&mut *tx).await.map_err(db_error)?.rows_affected()==1;
    let row=sqlx::query_as::<_,OfflineRow>("SELECT zone_id,zone,mode,coverage,observed_count,evidence_ref,policy_id,version,recorded_at_ms FROM spector_offline_demand
        WHERE tenant_id=$1 AND market=$2 AND service_class=$3 AND zone_id=$4 AND slot_start_ms=$5")
        .bind(t.as_uuid()).bind(&p.analysis.market).bind(p.analysis.service_class.as_str()).bind(&o.zone_id).bind(o.slot_start_ms).fetch_one(&mut *tx).await.map_err(db_error)?;
    if row.zone.0 != *zone
        || row.mode != mode.as_str()
        || row.coverage != coverage_name(o.coverage)
        || row.observed_count != o.count as i32
        || row.evidence_ref != o.evidence_ref
        || row.policy_id != o.policy.policy_id
        || row.version != i64::from(o.policy.version)
    {
        return Err(DomainError::Conflict);
    }
    tx.commit().await.map_err(db_error)?;
    Ok(OfflineReceipt {
        observation: o,
        runtime_mode: mode,
        recorded_at_ms: row.recorded_at_ms,
        replayed: !inserted,
    })
}
async fn offline_counts(
    conn: &mut PgConnection,
    t: TenantId,
    p: &PositioningPolicy,
    start: i64,
    mode: RuntimeMode,
) -> Result<Vec<Option<OfflineCount>>, DomainError> {
    // Only exact approved geometry identities can be reused in later policy versions.
    let ids: Vec<_> = p.analysis.zones.iter().map(|z| z.id.clone()).collect();
    let rows=sqlx::query_as::<_,OfflineRow>("SELECT zone_id,zone,mode,coverage,observed_count,evidence_ref,policy_id,version,recorded_at_ms FROM spector_offline_demand
        WHERE tenant_id=$1 AND market=$2 AND service_class=$3 AND slot_start_ms=$4 AND zone_id=ANY($5)")
        .bind(t.as_uuid()).bind(&p.analysis.market).bind(p.analysis.service_class.as_str()).bind(start).bind(&ids)
        .fetch_all(conn).await.map_err(db_error)?;
    let mut result = vec![None; p.analysis.zones.len()];
    for r in rows {
        if r.mode != mode.as_str() {
            return Err(DomainError::Conflict);
        }
        let i = p
            .analysis
            .zones
            .iter()
            .position(|z| z.id == r.zone_id)
            .ok_or(DomainError::Internal)?;
        if r.zone.0 == p.analysis.zones[i] {
            result[i] = Some(OfflineCount {
                coverage: parse_coverage(&r.coverage)?,
                count: u32::try_from(r.observed_count).map_err(|_| DomainError::Internal)?,
            });
        }
    }
    Ok(result)
}
async fn supply(
    conn: &mut PgConnection,
    t: TenantId,
    p: &PositioningPolicy,
    mode: RuntimeMode,
    now: i64,
) -> Result<Vec<ZoneSupply>, DomainError> {
    // Airport FIFO policies are authoritative even with zero currently waiting cars.
    // Consider all classes/fleets: the conservative no-positioning exclusion is geometric.
    let policies:Vec<Json<MobilityPolicy>>=sqlx::query_scalar("SELECT policy FROM spector_mobility_policies WHERE tenant_id=$1 AND retired_at_ms IS NULL AND valid_from_ms<=$2 AND valid_until_ms>$2 AND policy->'service'->>'kind'='airport_queue' LIMIT 257")
        .bind(t.as_uuid()).bind(now).fetch_all(&mut *conn).await.map_err(db_error)?;
    if policies.len() > 256 {
        return Err(DomainError::Unavailable);
    }
    let mut circles = vec![];
    for Json(a) in policies {
        if !a.allowed_mode(mode) || a.validate().is_err() {
            return Err(DomainError::Conflict);
        }
        let a = a.airport().map_err(|_| DomainError::Internal)?;
        circles.extend([
            (a.pickup.center, a.pickup.radius_m),
            (a.staging.center, a.staging.radius_m),
        ]);
    }
    // Protect *all* unresolved requested trips, even if a recovery deadline
    // has elapsed but the lifecycle has not yet closed them. Never let a
    // forecast move idle cars away from outstanding local passengers.
    let pending:Vec<Json<Coordinate>>=sqlx::query_scalar("SELECT request->'pickup' FROM spector_trips WHERE tenant_id=$1 AND request->>'service_class'=$2 AND state='requested' ORDER BY id LIMIT $3")
        .bind(t.as_uuid()).bind(p.analysis.service_class.as_str()).bind((MAX_REQUESTS_PER_SLOT+1) as i64)
        .fetch_all(&mut *conn).await.map_err(db_error)?;
    let mut pending_counts = vec![0u32; p.analysis.zones.len()];
    let pending_censored = pending.len() > MAX_REQUESTS_PER_SLOT;
    if !pending_censored {
        for Json(a) in pending {
            if a.validate().is_err() || !a.in_saudi_envelope() {
                return Err(DomainError::Internal);
            }
            if let Some(i) = p.analysis.zones.iter().position(|z| z.contains(a)) {
                pending_counts[i] += 1;
            }
        }
    }
    let mut results = vec![];
    for (i, z) in p.analysis.zones.iter().enumerate() {
        let pending_requests = (!pending_censored).then_some(pending_counts[i]);
        let protected = protected_zone(p, z, &circles);
        match census_at(conn, t, z.candidate_query(p.analysis.service_class), now).await {
            Ok(r) => results.push(ZoneSupply {
                candidates: r
                    .candidates
                    .into_iter()
                    .filter(|c| z.contains(c.coordinate))
                    .collect(),
                censored: false,
                protected,
                pending_requests,
            }),
            Err(FleetError::Budget) => results.push(ZoneSupply {
                candidates: vec![],
                censored: true,
                protected,
                pending_requests,
            }),
            Err(FleetError::Internal) => return Err(DomainError::Internal),
            Err(_) => return Err(DomainError::Unavailable),
        }
    }
    Ok(results)
}
/// Rows are bounded twice (per slot and total); no silent truncation/sampling.
/// Destination only requested for two recent windows. No raw traces serialized.
async fn count_slot(
    conn: &mut PgConnection,
    t: TenantId,
    p: &PositioningPolicy,
    w: Window,
    with_flows: bool,
    complete: bool,
    budget: &mut usize,
) -> Result<(Vec<u32>, FlowWindow), DomainError> {
    let limit = (*budget).min(MAX_REQUESTS_PER_SLOT);
    let rows:Vec<(Json<Coordinate>,Option<Json<Coordinate>>)>=sqlx::query_as("SELECT request->'pickup',CASE WHEN $6 THEN request->'dropoff' ELSE NULL END FROM spector_trips 
        WHERE tenant_id=$1 AND request->>'service_class'=$2 AND created_at_ms >= $3 AND created_at_ms < $4 ORDER BY created_at_ms,id LIMIT $5")
        .bind(t.as_uuid()).bind(p.analysis.service_class.as_str()).bind(w.start_ms).bind(w.end_ms).bind((limit+1) as i64).bind(with_flows)
        .fetch_all(conn).await.map_err(db_error)?;
    if rows.len() > limit {
        return Err(DomainError::Unavailable);
    }
    *budget -= rows.len();
    let n = p.analysis.zones.len();
    let mut counts = vec![0; n];
    let mut flows = vec![vec![0u32; n + 1]; n];
    for (Json(a), b) in rows {
        if a.validate().is_err() || !a.in_saudi_envelope() {
            return Err(DomainError::Internal);
        }
        if let Some(i) = p.analysis.zones.iter().position(|z| z.contains(a)) {
            counts[i] += 1;
            if let Some(Json(b)) = b {
                if b.validate().is_err() || !b.in_saudi_envelope() {
                    return Err(DomainError::Internal);
                }
                let j = p
                    .analysis
                    .zones
                    .iter()
                    .position(|z| z.contains(b))
                    .unwrap_or(n);
                flows[i][j] += 1;
            } else if with_flows {
                return Err(DomainError::Internal);
            }
        }
    }
    let mut published = vec![];
    let mut suppressed_cells = 0;
    if with_flows {
        for (i, row) in flows.into_iter().enumerate() {
            for (j, requests) in row.into_iter().enumerate() {
                if requests >= MIN_FLOW_COUNT {
                    published.push(DestinationFlow {
                        from_zone: p.analysis.zones[i].id.clone(),
                        to_zone: p.analysis.zones.get(j).map(|z| z.id.clone()),
                        requests,
                    })
                } else if requests > 0 {
                    suppressed_cells += 1;
                }
            }
        }
    }
    Ok((
        counts,
        FlowWindow {
            window: w,
            complete,
            flows: published,
            suppressed_cells,
        },
    ))
}
async fn read_tx(
    store: &PostgresStore,
) -> Result<sqlx::Transaction<'_, sqlx::Postgres>, DomainError> {
    let mut tx = store.pool.begin().await.map_err(db_error)?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
    Ok(tx)
}
pub(super) async fn input(
    store: &PostgresStore,
    t: TenantId,
    r: PolicyRef,
    mode: RuntimeMode,
) -> Result<PositioningInput, DomainError> {
    let mut tx = read_tx(store).await?;
    mode_check(&mut tx, mode).await?;
    let now = now_ms(&mut tx).await?;
    let p = latest(&mut tx, t, &r, mode, now).await?;
    let sched = schedule(now)?;
    let mut budget = MAX_HISTORY_ROWS;
    let prior_complete = complete(&mut tx, t, sched.previous.start_ms, mode).await?;
    let (previous, previous_flow) = count_slot(
        &mut tx,
        t,
        &p,
        sched.previous,
        true,
        prior_complete,
        &mut budget,
    )
    .await?;
    let (current, current_flow) = count_slot(
        &mut tx,
        t,
        &p,
        sched.current_observed,
        true,
        false,
        &mut budget,
    )
    .await?;
    let prior_offline = offline_counts(&mut tx, t, &p, sched.previous.start_ms, mode).await?;
    let mut histories =
        vec![[[HistoryCount::default(); HISTORY_WEEKS]; HISTORY_SLOTS]; p.analysis.zones.len()];
    for (i, starts) in historical_starts(now)?.into_iter().enumerate() {
        for (j, start) in starts.into_iter().enumerate() {
            let covered = complete(&mut tx, t, start, mode).await?;
            let counts = if covered {
                Some(
                    count_slot(
                        &mut tx,
                        t,
                        &p,
                        Window {
                            start_ms: start,
                            end_ms: start + SLOT_MS,
                        },
                        false,
                        true,
                        &mut budget,
                    )
                    .await?
                    .0,
                )
            } else {
                None
            };
            let offline = offline_counts(&mut tx, t, &p, start, mode).await?;
            for (k, h) in histories.iter_mut().enumerate() {
                h[i][j] = HistoryCount {
                    online: counts.as_ref().map(|x| x[k]),
                    offline: offline[k],
                };
            }
        }
    }
    let supply = supply(&mut tx, t, &p, mode, now).await?;
    let zones = histories
        .into_iter()
        .zip(supply)
        .enumerate()
        .map(|(i, (history, supply))| ZoneEvidence {
            history,
            previous_online: previous[i],
            previous_online_complete: prior_complete,
            previous_offline: prior_offline[i],
            current_online: current[i],
            supply,
        })
        .collect();
    tx.commit().await.map_err(db_error)?;
    snapshot(p, mode, now, zones, previous_flow, current_flow)
}
pub(super) async fn refresh(
    store: &PostgresStore,
    t: TenantId,
    r: PolicyRef,
    mode: RuntimeMode,
) -> Result<(i64, PositioningPolicy, Vec<ZoneSupply>), DomainError> {
    let mut tx = read_tx(store).await?;
    mode_check(&mut tx, mode).await?;
    let now = now_ms(&mut tx).await?;
    let p = latest(&mut tx, t, &r, mode, now).await?;
    let s = supply(&mut tx, t, &p, mode, now).await?;
    tx.commit().await.map_err(db_error)?;
    Ok((now, p, s))
}

#[derive(FromRow)]
struct MarketPendingRow {
    request: Json<spector_trip::NewTrip>,
    revision: i64,
    created_at_ms: i64,
    request_deadline_ms: Option<i64>,
    assignment_attempts: Option<i64>,
}

/// No forecast queries on the hot path. Both supply and pending requests share
/// a repeatable-read snapshot, the latest policy, authoritative mode and clock.
pub(super) async fn market_balance(
    store: &PostgresStore,
    t: TenantId,
    r: PolicyRef,
    mode: RuntimeMode,
) -> Result<MarketBalanceInput, DomainError> {
    let mut tx = read_tx(store).await?;
    mode_check(&mut tx, mode).await?;
    let now = now_ms(&mut tx).await?;
    let policy = latest(&mut tx, t, &r, mode, now).await?;
    let mut supply = supply(&mut tx, t, &policy, mode, now).await?;
    for zone in &mut supply {
        zone.candidates.sort_by_key(|c| c.session_id);
    }
    // Include canonical lifecycle deadline/attempts. Operator review/expired
    // requests remain visible in pending totals, not in open dispatch demand.
    let rows: Vec<MarketPendingRow> = sqlx::query_as(
        "SELECT t.request,t.revision,t.created_at_ms,c.request_deadline_ms,c.assignment_attempts
             FROM spector_trips t LEFT JOIN spector_trip_control c
             ON c.tenant_id=t.tenant_id AND c.trip_id=t.id
             WHERE t.tenant_id=$1 AND t.request->>'service_class'=$2
             AND t.state='requested' ORDER BY t.created_at_ms,t.id LIMIT $3",
    )
    .bind(t.as_uuid())
    .bind(policy.analysis.service_class.as_str())
    .bind((MAX_REQUESTS_PER_SLOT + 1) as i64)
    .fetch_all(&mut *tx)
    .await
    .map_err(db_error)?;
    let (open_pickups, open_counts) = if rows.len() > MAX_REQUESTS_PER_SLOT {
        (None, None)
    } else {
        let mut counts = vec![0u32; supply.len()];
        let mut pickups = Vec::new();
        let mut overflow = false;
        for MarketPendingRow {
            request: Json(trip),
            revision,
            created_at_ms,
            request_deadline_ms: deadline,
            assignment_attempts: attempts,
        } in rows
        {
            trip.validate().map_err(|_| DomainError::Internal)?;
            let Some(zone_index) = policy
                .analysis
                .zones
                .iter()
                .position(|z| z.contains(trip.pickup))
            else {
                continue;
            };
            let mut p = PendingPickup {
                id: trip.id.to_string(),
                revision,
                zone_index,
                created_at_ms,
                pickup: trip.pickup,
                dropoff: trip.dropoff,
                passenger_count: trip.passenger_count,
                wheelchair_accessible: trip.wheelchair_accessible,
                request_deadline_ms: deadline.ok_or(DomainError::Internal)?,
                assignment_attempts: attempts.ok_or(DomainError::Internal)?,
                previously_offered_driver_ids: vec![],
            };
            if p.open(now) {
                counts[zone_index] += 1;
                if !supply[zone_index].protected {
                    if pickups.len() == MAX_BALANCE_PENDING {
                        overflow = true;
                    } else {
                        // Same exclusion used by the durable dispatch queue.
                        // There are at most three automatic assignment attempts.
                        let prior: Vec<String> = sqlx::query_scalar(
                            "SELECT DISTINCT result->'assignment'->>'driver_id'
                             FROM spector_trip_journal WHERE tenant_id=$1 AND trip_id=$2
                             AND command->'transition'->>'action'='assign'
                             ORDER BY 1 LIMIT 4",
                        )
                        .bind(t.as_uuid())
                        .bind(trip.id)
                        .fetch_all(&mut *tx)
                        .await
                        .map_err(db_error)?;
                        if prior.len() > 3 {
                            return Err(DomainError::Unavailable);
                        }
                        p.previously_offered_driver_ids = prior;
                        pickups.push(p);
                    }
                }
            }
        }
        ((!overflow).then_some(pickups), Some(counts))
    };
    let arrivals: Vec<(Json<Coordinate>, i64)> = sqlx::query_as(
        "SELECT request->'pickup',created_at_ms FROM spector_trips
         WHERE tenant_id=$1 AND request->>'service_class'=$2
         AND created_at_ms > $3 AND created_at_ms <= $4
         ORDER BY created_at_ms,id LIMIT $5",
    )
    .bind(t.as_uuid())
    .bind(policy.analysis.service_class.as_str())
    .bind(now - 30 * 60_000)
    .bind(now)
    .bind((MAX_REQUESTS_PER_SLOT + 1) as i64)
    .fetch_all(&mut *tx)
    .await
    .map_err(db_error)?;
    let recent_online_arrivals = if arrivals.len() > MAX_REQUESTS_PER_SLOT {
        None
    } else {
        let mut counts = vec![[0u32; 3]; supply.len()];
        for (Json(point), created) in arrivals {
            if point.validate().is_err() || !point.in_saudi_envelope() {
                return Err(DomainError::Internal);
            }
            if let Some(i) = policy.analysis.zones.iter().position(|z| z.contains(point)) {
                for (j, window) in [5, 15, 30].into_iter().enumerate() {
                    if created > now - window * 60_000 {
                        counts[i][j] += 1;
                    }
                }
            }
        }
        Some(counts)
    };
    tx.commit().await.map_err(db_error)?;
    Ok(MarketBalanceInput {
        as_of_ms: now,
        policy,
        supply,
        open_pickups,
        open_counts,
        recent_online_arrivals,
    })
}
