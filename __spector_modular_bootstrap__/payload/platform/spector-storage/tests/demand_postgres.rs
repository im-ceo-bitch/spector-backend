//! Real PostgreSQL; backdated synthetic creation fixtures are inserted only in tests.
use spector_core::{DomainError, RuntimeMode, TenantId};
use spector_demand::*;
use spector_fleet::*;
use spector_storage::PostgresStore;
use spector_telemetry::{now_ms, Batch, Coordinate, Fix, TelemetryStore};
use spector_trip::*;
use sqlx::PgPool;
use uuid::Uuid;

fn id() -> Uuid {
    Uuid::new_v4()
}
fn req() -> AnalysisRequest {
    AnalysisRequest {
        market: "riyadh-demo".into(),
        service_class: ServiceClass::Comfort,
        zones: vec![
            Zone {
                id: "west".into(),
                west: 46.65,
                east: 46.67,
                south: 24.69,
                north: 24.71,
            },
            Zone {
                id: "east".into(),
                west: 46.67,
                east: 46.69,
                south: 24.69,
                north: 24.71,
            },
        ],
        trips_per_vehicle: 1,
        reserve_vehicles_per_zone: 0,
    }
}
async fn fixture(db: &PgPool, t: TenantId, ts: i64, lon: f64, class: ServiceClass) {
    let trip = NewTrip {
        id: id(),
        external_ref: id().to_string(),
        pickup: Coordinate { lon, lat: 24.7 },
        dropoff: Coordinate {
            lon: 46.68,
            lat: 24.705,
        },
        service_class: class,
        passenger_count: 1,
        wheelchair_accessible: false,
    };
    sqlx::query("INSERT INTO spector_trips(tenant_id,id,external_ref,request,state,revision,created_at_ms,updated_at_ms) VALUES($1,$2,$3,$4,'requested',1,$5,$5)")
        .bind(t.as_uuid()).bind(trip.id).bind(&trip.external_ref).bind(sqlx::types::Json(&trip)).bind(ts).execute(db).await.unwrap();
}
#[tokio::test]
#[ignore = "requires disposable PostgreSQL in TEST_DATABASE_URL"]
async fn coverage_counts_mode_and_tenant_isolation() {
    let url = std::env::var("TEST_DATABASE_URL").unwrap();
    let s = PostgresStore::connect(&url, 8).await.unwrap();
    s.migrate().await.unwrap();
    s.bind_runtime_mode(RuntimeMode::Sandbox).await.unwrap();
    let db = PgPool::connect(&url).await.unwrap();
    let (t, other) = (TenantId::new(id()).unwrap(), TenantId::new(id()).unwrap());
    let now: i64 =
        sqlx::query_scalar("SELECT floor(extract(epoch FROM clock_timestamp())*1000)::bigint")
            .fetch_one(&db)
            .await
            .unwrap();
    let w = schedule(now).unwrap();
    for (i, slot) in w.comparable.iter().enumerate() {
        // Fourth weekly slot deliberately lacks coverage even though it has a trip.
        if i < 3 {
            let value = CoverageRequest {
                slot_start_ms: slot.start_ms,
                evidence_ref: format!("fixture-{i}"),
            };
            assert!(
                !s.demand_coverage(t, value.clone(), RuntimeMode::Sandbox)
                    .await
                    .unwrap()
                    .replayed
            );
            assert!(
                s.demand_coverage(t, value.clone(), RuntimeMode::Sandbox)
                    .await
                    .unwrap()
                    .replayed
            );
            assert!(matches!(
                s.demand_coverage(
                    t,
                    CoverageRequest {
                        evidence_ref: "different".into(),
                        ..value
                    },
                    RuntimeMode::Sandbox
                )
                .await,
                Err(DomainError::Conflict)
            ));
        }
        for _ in 0..i {
            fixture(&db, t, slot.start_ms + 1, 46.675, ServiceClass::Comfort).await;
        }
        fixture(&db, other, slot.start_ms + 1, 46.675, ServiceClass::Comfort).await;
        fixture(&db, t, slot.start_ms + 2, 46.675, ServiceClass::Economy).await;
    }
    // Previous completed slot without attestation still exposes observed requests.
    fixture(
        &db,
        t,
        w.previous.start_ms + 1,
        46.67,
        ServiceClass::Comfort,
    )
    .await;
    let trip = NewTrip {
        id: id(),
        external_ref: id().to_string(),
        pickup: Coordinate {
            lon: 46.66,
            lat: 24.7,
        },
        dropoff: Coordinate {
            lon: 46.68,
            lat: 24.705,
        },
        service_class: ServiceClass::Comfort,
        passenger_count: 1,
        wheelchair_accessible: false,
    };
    s.create_trip(t, trip.clone()).await.unwrap();
    s.create_trip(t, trip.clone()).await.unwrap();
    s.trip_command(
        t,
        trip.id,
        Command {
            command_id: id(),
            expected_revision: 1,
            transition: Action::Cancel {
                reason: CancellationReason::NoSupply,
            },
        },
    )
    .await
    .unwrap();
    let (provider, driver, vehicle, session) = (id(), id(), id(), id());
    for registration in [
        Registration::Provider {
            id: provider,
            external_ref: provider.to_string(),
            label: "Synthetic Riyadh".into(),
            provider_kind: ProviderKind::Partner,
        },
        Registration::Driver {
            id: driver,
            fleet_id: provider,
            external_ref: driver.to_string(),
        },
        Registration::Vehicle {
            id: vehicle,
            fleet_id: provider,
            external_ref: vehicle.to_string(),
            service_class: ServiceClass::Comfort,
            passenger_seats: 4,
            wheelchair_accessible: false,
        },
    ] {
        s.register(t, registration.clone()).await.unwrap();
        s.set_status(
            t,
            registration.kind(),
            registration.id(),
            StatusChange {
                expected_revision: 1,
                enabled: true,
            },
        )
        .await
        .unwrap();
    }
    s.open_session(
        t,
        OpenSession {
            id: session,
            fleet_id: provider,
            driver_id: driver,
            vehicle_id: vehicle,
        },
    )
    .await
    .unwrap();
    let fix_now = now_ms();
    s.ingest(
        t,
        Batch {
            vehicle_id: vehicle,
            fixes: vec![Fix {
                sample_id: id(),
                recorded_at_ms: fix_now - 100,
                coordinate: Coordinate {
                    lon: 46.66,
                    lat: 24.7,
                },
                accuracy_m: 5.,
                speed_mps: None,
                heading_deg: None,
            }],
        },
        fix_now,
    )
    .await
    .unwrap();
    // Ensure the creation timestamp falls strictly before the analysis snapshot.
    tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    let r = s
        .demand_analysis(t, req(), RuntimeMode::Sandbox)
        .await
        .unwrap();
    // Test runs across an occasional slot rollover should not claim historical data
    // for a shifted slot. Our fixture asserts the same target and fails visibly otherwise.
    assert_eq!(r.schedule.forecast.start_ms, w.forecast.start_ms);
    assert_eq!(r.zones[0].current_requests, 1);
    assert_eq!(r.zones[1].previous_requests, 1);
    assert!(!r.zones[1].previous_complete);
    assert_eq!(
        r.zones[1].comparable_requests,
        [Some(0), Some(1), Some(2), None]
    );
    assert_eq!(r.zones[1].expected_requests_milli, Some(778));
    assert_eq!(r.zones[0].expected_requests_milli, Some(0));
    assert_eq!(r.zones[1].available_vehicles, Some(0));
    assert_eq!(r.zones[0].available_vehicles, Some(1));
    assert_eq!(r.advisory_transfers.len(), 1);
    assert_eq!(r.advisory_transfers[0].from_zone, "west");
    assert_eq!(r.advisory_transfers[0].to_zone, "east");
    assert_eq!(r.advisory_transfers[0].vehicle_count, 1);
    assert_eq!(r.zones[1].projected_remaining_deficit, Some(0));
    // Analysis was only advisory; repeating still sees the same free vehicle.
    assert_eq!(
        s.demand_analysis(t, req(), RuntimeMode::Sandbox)
            .await
            .unwrap()
            .zones[0]
            .available_vehicles,
        Some(1)
    );
    let o = s
        .demand_analysis(other, req(), RuntimeMode::Sandbox)
        .await
        .unwrap();
    assert_eq!(o.zones[1].comparable_requests, [None; 4]);
    assert_eq!(o.zones[0].current_requests, 0);
    assert_eq!(o.zones[1].expected_requests_milli, None);
    assert!(matches!(
        s.demand_analysis(t, req(), RuntimeMode::Production).await,
        Err(DomainError::Conflict)
    ));
    assert!(matches!(
        s.demand_coverage(
            t,
            CoverageRequest {
                slot_start_ms: w.previous.start_ms,
                evidence_ref: "fixture".into()
            },
            RuntimeMode::Production
        )
        .await,
        Err(DomainError::Conflict)
    ));
}
