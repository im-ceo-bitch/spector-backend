#![cfg(feature = "external-db-tests")]
//! Opt-in test against a disposable database named spector_lab_test.
//! Never writes to the main Spector database. Run serially with --ignored.
use spector_lab::{
    model::Submit,
    scenarios::{generate, GenerationInput},
    store::{Store, StoreError, WORKER_LOCK},
    worker,
};
use spector_simulation::Scenario;
use sqlx::{
    postgres::{PgConnectOptions, PgPoolOptions},
    Connection, PgConnection,
};
use std::time::Duration;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

fn request() -> Submit {
    let mut scenario: Scenario = serde_json::from_str(include_str!(
        "../../../labs/examples/simulation/riyadh-airport.json"
    ))
    .unwrap();
    for phase in &mut scenario.phases {
        phase.requests = 100;
    }
    Submit {
        run_id: Uuid::new_v4(),
        scenario,
        generation: None,
        twin: None,
        spatial: None,
        benchmark: None,
        commercial: None,
    }
}
async fn terminal(store: &Store, id: Uuid) -> spector_lab::model::Detail {
    tokio::time::timeout(Duration::from_secs(60), async {
        loop {
            let d = store.get(id).await.unwrap();
            if matches!(d.run.status.as_str(), "completed" | "failed" | "cancelled") {
                return d;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("job did not reach terminal state")
}

#[tokio::test]
#[ignore = "requires explicit disposable spector_lab_test PostgreSQL database"]
async fn admission_recovery_and_execution() {
    let url =
        std::env::var("SPECTOR_LAB_TEST_DATABASE_URL").expect("explicit test DB URL required");
    let options: PgConnectOptions = url.parse().unwrap();
    let pool = PgPoolOptions::new()
        .max_connections(4)
        .connect_with(options.clone())
        .await
        .unwrap();
    let db: String = sqlx::query_scalar("SELECT current_database()")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(db, "spector_lab_test", "refusing non-test database");
    sqlx::raw_sql(include_str!("../db/001-foundation.sql"))
        .execute(&pool)
        .await
        .unwrap();
    // Ensure the schema upgrade preserves a former v1 row without claiming
    // generated provenance. Test database must be disposable and empty.
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM spector_lab.runs")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(count, 0, "use an empty disposable database");
    let legacy = request();
    let legacy_hash = legacy.scenario.fingerprint().unwrap();
    sqlx::query("INSERT INTO spector_lab.runs (run_id,scenario,scenario_sha256,scenario_name,seed,fleet_size,total_requests,submitted_build,status,cancellation_requested,finished_at_ms) VALUES ($1,$2,$3,$4,$5,$6,$7,'v1-test','cancelled',true,1735000000000)")
        .bind(legacy.run_id).bind(sqlx::types::Json(&legacy.scenario)).bind(legacy_hash)
        .bind(&legacy.scenario.name).bind(legacy.scenario.seed as i64).bind(legacy.scenario.fleet_size() as i32).bind(legacy.scenario.total_requests() as i64)
        .execute(&pool).await.unwrap();
    sqlx::raw_sql(include_str!("../db/002-scenario-provenance.sql"))
        .execute(&pool)
        .await
        .unwrap();
    sqlx::raw_sql(include_str!("../db/002-scenario-provenance.sql"))
        .execute(&pool)
        .await
        .unwrap();
    sqlx::raw_sql(include_str!("../db/003-hybrid-twin.sql"))
        .execute(&pool)
        .await
        .unwrap();
    sqlx::raw_sql(include_str!("../db/003-hybrid-twin.sql"))
        .execute(&pool)
        .await
        .unwrap();
    sqlx::raw_sql(include_str!("../db/004-spatial-network.sql"))
        .execute(&pool)
        .await
        .unwrap();
    sqlx::raw_sql(include_str!("../db/004-spatial-network.sql"))
        .execute(&pool)
        .await
        .unwrap();
    for _ in 0..2 {
        sqlx::raw_sql(include_str!("../db/005-paired-benchmark.sql"))
            .execute(&pool)
            .await
            .unwrap();
        // LAB-06 migration is applied after both v5 idempotency checks.
    }
    for _ in 0..2 {
        sqlx::raw_sql(include_str!("../db/006-commercial.sql"))
            .execute(&pool)
            .await
            .unwrap();
    }
    let store = Store(pool);
    store.verify_schema().await.unwrap();
    assert!(store
        .get(legacy.run_id)
        .await
        .unwrap()
        .run
        .generation
        .is_none());
    assert!(store.get(legacy.run_id).await.unwrap().run.twin.is_none());
    assert!(store
        .get(legacy.run_id)
        .await
        .unwrap()
        .run
        .commercial
        .is_none());
    store.delete(legacy.run_id).await.unwrap();
    assert!(store.list().await.unwrap().is_empty());

    let one = request();
    let id = one.run_id;
    let scenario = one.scenario.clone();
    assert_eq!(store.submit(one).await.unwrap().0.status, "queued");
    assert!(
        store
            .submit(Submit {
                run_id: id,
                scenario: scenario.clone(),
                generation: None,
                twin: None,
                spatial: None,
                benchmark: None,
                commercial: None,
            })
            .await
            .unwrap()
            .1
    );
    let mut changed = scenario.clone();
    changed.seed += 1;
    assert!(matches!(
        store
            .submit(Submit {
                run_id: id,
                scenario: changed,
                generation: None,
                twin: None,
                spatial: None,
                benchmark: None,
                commercial: None,
            })
            .await,
        Err(StoreError::Conflict)
    ));
    let cancel = request();
    let cancel_id = cancel.run_id;
    store.submit(cancel).await.unwrap();
    assert_eq!(store.cancel(cancel_id).await.unwrap().status, "cancelled");
    assert_eq!(store.cancel(cancel_id).await.unwrap().status, "cancelled");

    // Simulate a dead worker after durable claim; its session lock is released.
    let mut conn = PgConnection::connect_with(&options).await.unwrap();
    let ok: bool = sqlx::query_scalar("SELECT pg_try_advisory_lock($1)")
        .bind(WORKER_LOCK)
        .fetch_one(&mut conn)
        .await
        .unwrap();
    assert!(ok);
    let claimed = Store::claim(&mut conn).await.unwrap().unwrap();
    assert_eq!(claimed.run_id, id);
    let mut contender = PgConnection::connect_with(&options).await.unwrap();
    let second: bool = sqlx::query_scalar("SELECT pg_try_advisory_lock($1)")
        .bind(WORKER_LOCK)
        .fetch_one(&mut contender)
        .await
        .unwrap();
    assert!(!second);
    assert!(matches!(store.delete(id).await, Err(StoreError::Conflict)));
    conn.close().await.unwrap();

    let generated = generate(&GenerationInput {
        region: "madinah".into(),
        profile: "ramadan_night".into(),
        seed: 42,
        requests: 300,
        fleet: 40,
        traffic_scale_bps: 10000,
        name: "LAB-02 PG test".into(),
    })
    .unwrap();
    let queued_id = Uuid::new_v4();
    let expected = generated.generation.clone();
    let invalid = Submit {
        run_id: Uuid::new_v4(),
        scenario: request().scenario,
        generation: Some(expected.reference.clone()),
        twin: None,
        spatial: None,
        benchmark: None,
        commercial: None,
    };
    assert!(matches!(
        store.submit(invalid).await,
        Err(StoreError::Invalid(_))
    ));
    let queued = Submit {
        run_id: queued_id,
        scenario: generated.scenario.clone(),
        generation: Some(expected.reference.clone()),
        twin: None,
        spatial: None,
        benchmark: None,
        commercial: None,
    };
    let (stored, replayed) = store.submit(queued).await.unwrap();
    assert!(!replayed);
    assert_eq!(stored.generation.unwrap().0, expected);
    assert!(
        store
            .submit(Submit {
                run_id: queued_id,
                scenario: generated.scenario.clone(),
                generation: Some(expected.reference.clone()),
                twin: None,
                spatial: None,
                benchmark: None,
                commercial: None,
            })
            .await
            .unwrap()
            .1
    );
    assert!(matches!(
        store
            .submit(Submit {
                run_id: queued_id,
                scenario: generated.scenario,
                generation: None,
                twin: None,
                spatial: None,
                benchmark: None,
                commercial: None,
            })
            .await,
        Err(StoreError::Conflict)
    ));

    let mut queued_ids = vec![queued_id];
    for _ in 0..6 {
        let req = request();
        queued_ids.push(req.run_id);
        store.submit(req).await.unwrap();
    }
    assert!(matches!(
        store.submit(request()).await,
        Err(StoreError::Capacity)
    ));
    // Leave only one real CPU job pending.
    for &q in queued_ids.iter().skip(1) {
        store.cancel(q).await.unwrap();
    }
    let stop = CancellationToken::new();
    let service = tokio::spawn(worker::serve(options.clone(), stop.clone()));
    let recovered = terminal(&store, id).await;
    assert_eq!(recovered.run.status, "failed");
    assert_eq!(
        recovered.run.error_code.as_deref(),
        Some("interrupted_worker")
    );
    assert!(Store::progress(&mut contender, id, claimed.attempt, 1)
        .await
        .unwrap()
        .is_none());
    let completed = terminal(&store, queued_id).await;
    let mut twin = request();
    let twin_id = twin.run_id;
    let scenario = twin.scenario.clone();
    twin.twin = Some(spector_simulation::TwinConfig::default());
    store.submit(twin).await.unwrap();
    assert!(matches!(
        store
            .submit(Submit {
                run_id: twin_id,
                scenario: scenario.clone(),
                generation: None,
                twin: None,
                spatial: None,
                benchmark: None,
                commercial: None,
            })
            .await,
        Err(StoreError::Conflict)
    ));
    assert!(
        store
            .submit(Submit {
                run_id: twin_id,
                scenario,
                generation: None,
                twin: Some(spector_simulation::TwinConfig::default()),
                spatial: None,
                benchmark: None,
                commercial: None,
            })
            .await
            .unwrap()
            .1
    );
    let twin_result = terminal(&store, twin_id).await;
    assert_eq!(twin_result.run.status, "completed");
    assert_eq!(twin_result.report.unwrap().0["report_kind"], "hybrid_twin");
    let mut multi = request();
    let bench_id = multi.run_id;
    let base = multi.scenario.clone();
    let plan = spector_simulation::BenchmarkPlan {
        version: 1,
        repetitions: 3,
        demand_bps: Some(15000),
        traffic_bps: None,
    };
    let work = plan.total_requests(&base).unwrap();
    multi.benchmark = Some(plan.clone());
    multi.commercial = Some(spector_simulation::CommercialPlan::default());
    let (admitted, replayed) = store.submit(multi).await.unwrap();
    assert_eq!(admitted.total_requests, work as i64);
    assert!(!replayed);
    let duplicate = Submit {
        run_id: bench_id,
        scenario: base.clone(),
        generation: None,
        twin: None,
        spatial: None,
        benchmark: Some(plan.clone()),
        commercial: Some(spector_simulation::CommercialPlan::default()),
    };
    assert!(store.submit(duplicate).await.unwrap().1);
    let mut changed = plan;
    changed.repetitions = 4;
    assert!(matches!(
        store
            .submit(Submit {
                run_id: bench_id,
                scenario: base,
                generation: None,
                twin: None,
                spatial: None,
                benchmark: Some(changed),
                commercial: Some(spector_simulation::CommercialPlan::default()),
            })
            .await,
        Err(StoreError::Conflict)
    ));
    let bench = terminal(&store, bench_id).await;
    assert_eq!(bench.run.status, "completed");
    assert_eq!(bench.run.processed_requests, work as i64);
    assert_eq!(
        bench.report.as_ref().unwrap().0["report_kind"],
        "paired_benchmark"
    );
    assert_eq!(
        bench.report.as_ref().unwrap().0["variants"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        bench.report.as_ref().unwrap().0["variants"][0]["pairs"][0]["commercial"]["baseline"]
            ["ledger"]["completed"],
        bench.report.as_ref().unwrap().0["variants"][0]["pairs"][0]["baseline"]["completed"]
    );
    let mut economic = request();
    economic.commercial = Some(spector_simulation::CommercialPlan::default());
    let id = economic.run_id;
    let scenario = economic.scenario.clone();
    let (admitted, replayed) = store.submit(economic).await.unwrap();
    assert!(!replayed && admitted.commercial.is_some());
    let mut changed_cost = spector_simulation::CommercialPlan::default();
    changed_cost.fleet_per_hour_halalas += 1;
    assert!(matches!(
        store
            .submit(Submit {
                run_id: id,
                scenario,
                generation: None,
                twin: None,
                spatial: None,
                benchmark: None,
                commercial: Some(changed_cost)
            })
            .await,
        Err(StoreError::Conflict)
    ));
    let result = terminal(&store, id).await;
    assert_eq!(result.run.status, "completed");
    let report = result.report.unwrap().0;
    assert_eq!(report["commercial"]["snapshot"]["currency"], "SAR");
    assert_eq!(
        report["commercial"]["pair"]["baseline"]["ledger"],
        report["baseline"]["metrics"]["horizon_ledger"]
    );
    stop.cancel();
    service.await.unwrap();
    let mut stale = request();
    stale.benchmark = Some(spector_simulation::BenchmarkPlan {
        version: 1,
        repetitions: 3,
        demand_bps: None,
        traffic_bps: None,
    });
    let stale_id = stale.run_id;
    store.submit(stale).await.unwrap();
    sqlx::query("UPDATE spector_lab.runs SET submitted_build='different-release' WHERE run_id=$1")
        .bind(stale_id)
        .execute(&store.0)
        .await
        .unwrap();
    let mut cancelled = request();
    cancelled.benchmark = Some(spector_simulation::BenchmarkPlan {
        version: 1,
        repetitions: 3,
        demand_bps: None,
        traffic_bps: None,
    });
    let cancelled_id = cancelled.run_id;
    store.submit(cancelled).await.unwrap();
    assert_eq!(
        store.cancel(cancelled_id).await.unwrap().status,
        "cancelled"
    );
    let second_stop = CancellationToken::new();
    let second_worker = tokio::spawn(worker::serve(options.clone(), second_stop.clone()));
    let stale_result = terminal(&store, stale_id).await;
    assert_eq!(
        stale_result.run.error_code.as_deref(),
        Some("benchmark_build_changed")
    );
    assert!(stale_result.report.is_none());
    assert!(store.get(cancelled_id).await.unwrap().report.is_none());
    second_stop.cancel();
    second_worker.await.unwrap();
    assert_eq!(completed.run.status, "completed");
    assert_eq!(completed.run.processed_requests, 300);
    assert_eq!(completed.run.generation.as_ref().unwrap().0, expected);
    let report = completed.report.unwrap().0;
    assert_eq!(
        report["scenario_sha256"].as_str(),
        Some(completed.run.scenario_sha256.as_str())
    );
    assert_eq!(report["synthetic"].as_bool(), Some(true));
    // Reread using a new pool/service instance to prove durability.
    let reread = Store(PgPoolOptions::new().connect_with(options).await.unwrap());
    assert_eq!(reread.get(queued_id).await.unwrap().run.status, "completed");
    assert_eq!(
        reread.get(bench_id).await.unwrap().run.processed_requests,
        work as i64
    );
    for entry in reread.list().await.unwrap() {
        reread.delete(entry.run_id).await.unwrap();
    }
    assert!(reread.list().await.unwrap().is_empty());
}
