//! A single CPU worker across Lab processes. The dedicated (non-pooled)
//! PostgreSQL session owns the advisory lock and performs every claim/progress/
//! terminal write. If it disconnects, its writes fail; a replacement session
//! can recover the interrupted record, and stale attempts cannot publish.
use crate::{
    model::{Claimed, BUILD_ID},
    spatial::SharedNetwork,
    store::{Store, WORKER_LOCK},
};
use spector_simulation::{Control, RouteInput, SimulationError};
use sqlx::{postgres::PgConnectOptions, Connection, PgConnection};
use std::{sync::Arc, time::Duration};
use tokio_util::sync::CancellationToken;

mod performance;

// Validate before exposing a listener. Embedders that call serve_with_spatial
// directly are protected by the same check below.
pub fn validate_performance_config() -> anyhow::Result<()> {
    performance::Settings::read().map(|_| ())
}

pub async fn serve(options: PgConnectOptions, stop: CancellationToken) {
    serve_with_spatial(options, stop, None).await
}
pub async fn serve_with_spatial(
    options: PgConnectOptions,
    stop: CancellationToken,
    network: SharedNetwork,
) {
    let Ok(settings) = performance::Settings::read() else {
        tracing::error!("Invalid Lab worker resource settings");
        return;
    };
    while !stop.is_cancelled() {
        if let Err(error) = session(&options, &stop, &network, &settings).await {
            // Do not log database URLs, scenario contents, bound values, or tokens.
            tracing::warn!(
                kind = if error.is::<sqlx::Error>() {
                    "database"
                } else {
                    "worker"
                },
                "Lab worker session ended; retrying"
            );
        }
        tokio::select! {
            _ = stop.cancelled() => break,
            _ = tokio::time::sleep(Duration::from_secs(2)) => {}
        }
    }
}

async fn session(
    options: &PgConnectOptions,
    stop: &CancellationToken,
    network: &SharedNetwork,
    settings: &performance::Settings,
) -> anyhow::Result<()> {
    let mut conn =
        tokio::time::timeout(Duration::from_secs(5), PgConnection::connect_with(options)).await??;
    sqlx::query("SET statement_timeout = '5s'")
        .execute(&mut conn)
        .await?;
    sqlx::query("SET lock_timeout = '3s'")
        .execute(&mut conn)
        .await?;
    let acquired: bool = sqlx::query_scalar("SELECT pg_try_advisory_lock($1)")
        .bind(WORKER_LOCK)
        .fetch_one(&mut conn)
        .await?;
    if !acquired {
        return Ok(());
    }
    Store::recover_interrupted(&mut conn).await?;
    while !stop.is_cancelled() {
        if let Some(job) = Store::claim(&mut conn).await? {
            execute(&mut conn, job, stop, network.clone(), settings).await?;
        } else {
            tokio::select! {
                _ = stop.cancelled() => break,
                _ = tokio::time::sleep(Duration::from_millis(500)) => {}
            }
        }
    }
    // Dropping this direct connection also releases the lock on any error.
    let _: bool = sqlx::query_scalar("SELECT pg_advisory_unlock($1)")
        .bind(WORKER_LOCK)
        .fetch_one(&mut conn)
        .await?;
    Ok(())
}

async fn execute(
    conn: &mut PgConnection,
    job: Claimed,
    stop: &CancellationToken,
    network: SharedNetwork,
    settings: &performance::Settings,
) -> anyhow::Result<()> {
    let id = job.run_id;
    let attempt = job.attempt;
    let scenario = job.scenario.0;
    let twin = job.twin.map(|v| v.0);
    let spatial = job.spatial.map(|v| v.0);
    let benchmark = job.benchmark.map(|v| v.0);
    let commercial = job.commercial.map(|v| v.0);
    if (benchmark.is_some() || commercial.is_some()) && job.submitted_build != BUILD_ID {
        return Store::finish(
            conn,
            id,
            attempt,
            0,
            false,
            None,
            Some(if benchmark.is_some() {
                "benchmark_build_changed"
            } else {
                "commercial_build_changed"
            }),
        )
        .await;
    }
    let valid =
        job.generation.as_ref().is_none_or(|g| {
            g.0.data_mode == "synthetic" && g.0.scenario_sha256 == job.scenario_sha256
        }) && twin.as_ref().is_none_or(|t| t.validate().is_ok())
            && commercial.as_ref().is_none_or(|p| p.validate().is_ok())
            && scenario.fingerprint().ok().as_deref() == Some(job.scenario_sha256.as_str())
            && matches!(
                (&scenario.routes, &spatial),
                (RouteInput::Assumed { .. }, None) | (RouteInput::PinnedGraph, Some(_))
            )
            && (spatial.is_none() || job.generation.is_none())
            && match &benchmark {
                Some(b) => b.total_requests(&scenario).ok() == Some(job.total_requests as u64),
                None => scenario.total_requests() as i64 == job.total_requests,
            };
    if !valid {
        return Store::finish(
            conn,
            id,
            attempt,
            0,
            false,
            None,
            Some("stored_scenario_invalid"),
        )
        .await;
    }
    if let Some(plan) = &spatial {
        let Some(n) = network.as_deref() else {
            return Store::finish(conn, id, attempt, 0, false, None, Some("graph_unavailable"))
                .await;
        };
        if n.verify_scenario(&scenario, plan).is_err() {
            return Store::finish(
                conn,
                id,
                attempt,
                0,
                false,
                None,
                Some("spatial_pin_mismatch"),
            )
            .await;
        }
    }
    let control = Arc::new(Control::default());
    if stop.is_cancelled() {
        control.cancel();
    }
    let engine_control = control.clone();
    let run_engine = move || {
        if let Some(b) = benchmark {
            let pinned = match spatial.as_ref() {
                Some(p) => Some((
                    network
                        .as_deref()
                        .ok_or(SimulationError::GraphUnavailable)?,
                    p,
                )),
                None => None,
            };
            let report = spector_simulation::run_benchmark_commercial(
                &scenario,
                &b,
                twin.as_ref(),
                pinned,
                commercial.as_ref(),
                &engine_control,
            )?;
            let value = serde_json::to_value(report).map_err(|_| SimulationError::Internal)?;
            // JSONB textual output adds whitespace. Leave generous margin below DB cap.
            if serde_json::to_vec(&value)
                .map_err(|_| SimulationError::Internal)?
                .len()
                > 400_000
            {
                return Err(SimulationError::Invalid(
                    "benchmark report exceeds retention budget",
                ));
            }
            return Ok(value);
        }
        use spector_simulation::{CommercialPair, CommercialSnapshot, Report, TwinReport};
        let attach = |mut value: serde_json::Value,
                      pair: Option<CommercialPair>|
         -> Result<serde_json::Value, SimulationError> {
            if let (Some(plan), Some(pair)) = (&commercial, pair) {
                value["commercial"] = serde_json::json!({"snapshot":CommercialSnapshot::new(&scenario,plan)?,"pair":pair});
            }
            Ok(value)
        };
        let coarse = |r: Report| -> Result<serde_json::Value, SimulationError> {
            let pair = commercial
                .as_ref()
                .map(|p| {
                    CommercialPair::value(
                        r.baseline
                            .metrics
                            .horizon_ledger
                            .as_ref()
                            .ok_or(SimulationError::Internal)?,
                        r.spector
                            .metrics
                            .horizon_ledger
                            .as_ref()
                            .ok_or(SimulationError::Internal)?,
                        p,
                    )
                })
                .transpose()?;
            attach(
                serde_json::to_value(r).map_err(|_| SimulationError::Internal)?,
                pair,
            )
        };
        let detailed = |r: TwinReport| -> Result<serde_json::Value, SimulationError> {
            let pair = commercial
                .as_ref()
                .map(|p| {
                    CommercialPair::value(&r.baseline.horizon_ledger, &r.spector.horizon_ledger, p)
                })
                .transpose()?;
            let mut value = attach(
                serde_json::to_value(&r).map_err(|_| SimulationError::Internal)?,
                pair,
            )?;
            for (key, replay) in [
                ("baseline", &r.baseline.replay),
                ("spector", &r.spector.replay),
            ] {
                value[key]["replay"] =
                    serde_json::to_value(replay).map_err(|_| SimulationError::Internal)?;
            }
            retain_bounded_replay(&mut value)?;
            Ok(value)
        };
        match (twin, spatial) {
            (Some(config), Some(plan)) => detailed(spector_simulation::run_twin_spatial(
                &scenario,
                &config,
                network
                    .as_deref()
                    .ok_or(SimulationError::GraphUnavailable)?,
                &plan,
                &engine_control,
            )?),
            (None, Some(plan)) => coarse(spector_simulation::run_spatial(
                &scenario,
                network
                    .as_deref()
                    .ok_or(SimulationError::GraphUnavailable)?,
                &plan,
                &engine_control,
            )?),
            (Some(config), None) => detailed(spector_simulation::run_twin(
                &scenario,
                &config,
                None,
                &engine_control,
            )?),
            (None, None) => coarse(spector_simulation::run(&scenario, None, &engine_control)?),
        }
    };
    let monitor = settings.clone();
    let observed = control.clone();
    let mut task = tokio::task::spawn_blocking(move || monitor.measure(&observed, run_engine));
    let mut stopping = stop.is_cancelled();
    let mut expired = false;
    // Hard admission bounds live in Scenario::validate. Additionally cap wall
    // time cooperatively: the original engine checks Control each batch/tick.
    let deadline = tokio::time::sleep(Duration::from_secs(settings.time_limit_s));
    tokio::pin!(deadline);
    let result = loop {
        tokio::select! {
            result = &mut task => break result,
            _ = stop.cancelled(), if !stopping => {
                stopping = true;
                control.cancel();
            }
            _ = &mut deadline, if !expired => {
                expired = true;
                control.cancel();
            }
            _ = tokio::time::sleep(Duration::from_millis(250)) => {
                let p = control.processed() as i64;
                match Store::progress(conn, id, attempt, p).await {
                    Ok(Some(true)) => control.cancel(),
                    Ok(Some(false)) => {}
                    // Stop CPU work before attempting a replacement session.
                    Ok(None) => {
                        control.cancel();
                        let _ = task.await;
                        anyhow::bail!("worker claim lost");
                    }
                    Err(e) => {
                        control.cancel();
                        let _ = task.await;
                        return Err(e.into());
                    }
                }
            }
        }
    };
    let processed = control.processed() as i64;
    let (result, observation) = match result {
        Ok((result, observation)) => (Ok(result), observation),
        Err(e) => (Err(e), performance::Observation::default()),
    };
    let budget_error = if expired || observation.elapsed_us >= settings.time_limit_s * 1_000_000 {
        Some("time_budget_exceeded")
    } else {
        observation.violation
    };
    let cancelled = stop.is_cancelled()
        || (budget_error.is_none()
            && (control.is_cancelled() || matches!(&result, Ok(Err(SimulationError::Cancelled)))));
    let (report, error) = if cancelled {
        (None, None)
    } else if budget_error.is_some() {
        (None, budget_error)
    } else {
        match result {
            Ok(Ok(report)) => (Some(report), None),
            Ok(Err(SimulationError::Invalid(_))) => (None, Some("invalid_scenario")),
            Ok(Err(SimulationError::GraphUnavailable)) => (None, Some("graph_unavailable")),
            Ok(Err(SimulationError::Matrix)) => (None, Some("matrix_failed")),
            Ok(Err(_)) => (None, Some("simulation_failed")),
            Err(_) => (None, Some("worker_failed")),
        }
    };
    // SQL handles a cancellation committed between the last progress and finish.
    let save_profile = settings.profiling() && report.is_some();
    Store::finish(conn, id, attempt, processed, cancelled, report, error).await?;
    if save_profile {
        // A cancellation may have committed during the final update. Check
        // the actual persisted attempt and fail closed if it cannot be read.
        let persisted = sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS (SELECT 1 FROM spector_lab.runs WHERE run_id = $1 AND attempt = $2 AND status = 'completed')"
        ).bind(id).bind(attempt).fetch_one(&mut *conn).await;
        if matches!(persisted, Ok(true)) {
            let sink = settings.clone();
            let written = tokio::task::spawn_blocking(move || {
                sink.publish(observation, id, job.scenario_sha256, job.total_requests)
            })
            .await;
            if !matches!(written, Ok(Ok(()))) {
                tracing::warn!("Lab profile archive full or unavailable, measurement skipped");
            }
        }
    }
    Ok(())
}

// Reserve room for jsonb::text spacing under the unchanged 512 KiB storage
// constraint. Preserve the full canonical report if optional playback would
// exceed that budget. Never return a one-sided or truncated replay.
fn retain_bounded_replay(value: &mut serde_json::Value) -> Result<(), SimulationError> {
    if serde_json::to_vec(&value)
        .map_err(|_| SimulationError::Internal)?
        .len()
        > 400_000
    {
        for key in ["baseline", "spector"] {
            value[key]
                .as_object_mut()
                .ok_or(SimulationError::Internal)?
                .remove("replay");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replay_retention_keeps_both_policies_or_drops_only_optional_observations() {
        let rows = serde_json::json!({
            "version":1,
            "frames":vec![vec![1_000_000;26]; 265],
            "legs":vec![[1_000_000;7];512],
        });
        let mut report = serde_json::json!({
            "baseline":{"replay":rows,"event_count":1},
            "spector":{"replay":rows,"event_count":2}
        });
        let original = report.clone();
        retain_bounded_replay(&mut report).unwrap();
        assert_eq!(report, original);
        report["other"] = serde_json::Value::String("x".repeat(300_000));
        retain_bounded_replay(&mut report).unwrap();
        assert_eq!(report["baseline"], serde_json::json!({"event_count":1}));
        assert_eq!(report["spector"], serde_json::json!({"event_count":2}));
        assert_eq!(report["other"].as_str().unwrap().len(), 300_000);
    }
}
