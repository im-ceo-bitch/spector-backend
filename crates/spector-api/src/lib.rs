//! Versioned HTTP and gRPC transports over the same application service.
mod dispatch;
mod eta;
mod fleet;
pub mod grpc;
pub mod http;
mod telemetry;
mod traffic;
mod trip;
// Tonic generates public RPC methods returning tonic::Status by value.
#[allow(clippy::result_large_err)]
pub mod proto {
    tonic::include_proto!("spector.core.v1");
}

use serde::Serialize;
use spector_config::AuthRegistry;
use spector_core::{
    AppendOutcome, DomainError, EventPage, EventQuery, EventStore, NewEvent, Principal,
    RuntimeMode, API_VERSION,
};
use spector_dispatch::DispatchStore;
use spector_eta::EtaEngine;
use spector_fleet::FleetStore;
use spector_telemetry::{
    Batch, HistoryPage, HistoryQuery, IngestResult, Location, NearbyQuery, NearbyResult,
    TelemetryStore,
};
use spector_traffic::{TrafficGraph, TrafficReport, TrafficStore};
use spector_trip::TripStore;
use std::{sync::Arc, time::Duration};
use tokio::sync::Semaphore;
use uuid::Uuid;

#[derive(Clone)]
pub struct App {
    store: Arc<dyn EventStore>,
    telemetry: Option<Arc<dyn TelemetryStore>>,
    fleet: Option<Arc<dyn FleetStore>>,
    trip: Option<Arc<dyn TripStore>>,
    dispatch: Option<Arc<dyn DispatchStore>>,
    runtime_mode: RuntimeMode,
    traffic: Option<(Arc<TrafficGraph>, Arc<dyn TrafficStore>)>,
    eta: Option<Arc<EtaEngine>>,
    eta_permits: Arc<Semaphore>,
    auth: AuthRegistry,
    permits: Arc<Semaphore>,
    timeout: Duration,
}

#[derive(Serialize)]
pub struct Info {
    pub name: &'static str,
    pub version: &'static str,
    pub api_version: &'static str,
    pub capabilities: Vec<&'static str>,
    pub runtime_mode: RuntimeMode,
}

pub fn info() -> Info {
    Info {
        name: "spector-backend",
        version: env!("CARGO_PKG_VERSION"),
        api_version: API_VERSION,
        runtime_mode: RuntimeMode::Sandbox,
        capabilities: vec!["tenant_credentials", "event_journal", "rest_v1", "grpc_v1"],
    }
}

impl App {
    pub fn new(
        store: Arc<dyn EventStore>,
        auth: AuthRegistry,
        concurrency_limit: usize,
        timeout: Duration,
    ) -> Self {
        Self {
            store,
            telemetry: None,
            fleet: None,
            trip: None,
            dispatch: None,
            runtime_mode: RuntimeMode::Sandbox,
            traffic: None,
            eta: None,
            eta_permits: Arc::new(Semaphore::new(concurrency_limit.min(4))),
            auth,
            permits: Arc::new(Semaphore::new(concurrency_limit)),
            timeout,
        }
    }
    pub fn with_fleet(mut self, store: Arc<dyn FleetStore>) -> Self {
        self.fleet = Some(store);
        self
    }
    pub fn with_runtime_mode(mut self, mode: RuntimeMode) -> Self {
        self.runtime_mode = mode;
        self
    }
    pub fn with_dispatch(mut self, store: Arc<dyn DispatchStore>) -> Self {
        self.dispatch = Some(store);
        self
    }
    pub fn with_trip(mut self, store: Arc<dyn TripStore>) -> Self {
        self.trip = Some(store);
        self
    }
    pub fn with_telemetry(mut self, store: Arc<dyn TelemetryStore>) -> Self {
        self.telemetry = Some(store);
        self
    }
    pub fn with_traffic(mut self, graph: Arc<TrafficGraph>, store: Arc<dyn TrafficStore>) -> Self {
        self.traffic = Some((graph, store));
        self
    }
    pub fn with_eta(mut self, engine: Arc<EtaEngine>) -> Self {
        self.eta = Some(engine);
        self
    }
    pub fn info(&self) -> Info {
        let mut result = info();
        result.runtime_mode = self.runtime_mode;
        if self.dispatch.is_some()
            && self.fleet.is_some()
            && self.trip.is_some()
            && self.eta.is_some()
            && self.traffic.is_some()
        {
            result.capabilities.push("dispatch_rest_v1");
        }
        if self.trip.is_some() {
            result.capabilities.push("trip_lifecycle_rest_v1");
        }
        if self.fleet.is_some() {
            result.capabilities.push("hybrid_fleet_rest_v1");
        }
        if self.telemetry.is_some() {
            result.capabilities.push("location_telemetry_rest_v1");
        }
        if self.traffic.is_some() {
            result.capabilities.push("traffic_intelligence_rest_v1");
        }
        if self.eta.is_some() {
            result.capabilities.push("eta_planning_rest_v1");
        }
        result
    }
    pub async fn traffic_report(
        &self,
        principal: Principal,
        expected_graph: Option<&str>,
        ids: &[u32],
    ) -> Result<TrafficReport, DomainError> {
        let (graph, store) = self.traffic.as_ref().ok_or(DomainError::Unavailable)?;
        if (!ids.is_empty() && expected_graph.is_none())
            || expected_graph.is_some_and(|sha| sha != graph.sha())
        {
            return Err(DomainError::Invalid(
                "traffic edge IDs require the active graph_sha256",
            ));
        }
        graph.validate_ids(ids)?;
        let _permit = self
            .permits
            .try_acquire()
            .map_err(|_| DomainError::Unavailable)?;
        let snapshot = tokio::time::timeout(
            self.timeout,
            store.traffic_read(principal.tenant, graph.sha(), ids),
        )
        .await
        .map_err(|_| DomainError::Unavailable)??;
        graph.report(ids, spector_telemetry::now_ms(), snapshot)
    }
    pub async fn ingest_telemetry(
        &self,
        principal: Principal,
        batch: Batch,
    ) -> Result<IngestResult, DomainError> {
        principal.require_write()?;
        batch.validate()?;
        let store = self.telemetry.as_ref().ok_or(DomainError::Unavailable)?;
        let _permit = self
            .permits
            .try_acquire()
            .map_err(|_| DomainError::Unavailable)?;
        tokio::time::timeout(
            self.timeout,
            store.ingest(principal.tenant, batch, spector_telemetry::now_ms()),
        )
        .await
        .map_err(|_| DomainError::Unavailable)?
    }
    pub async fn latest_location(
        &self,
        principal: Principal,
        vehicle_id: Uuid,
    ) -> Result<Option<Location>, DomainError> {
        let store = self.telemetry.as_ref().ok_or(DomainError::Unavailable)?;
        let _permit = self
            .permits
            .try_acquire()
            .map_err(|_| DomainError::Unavailable)?;
        tokio::time::timeout(
            self.timeout,
            store.latest(principal.tenant, vehicle_id, spector_telemetry::now_ms()),
        )
        .await
        .map_err(|_| DomainError::Unavailable)?
    }
    pub async fn location_history(
        &self,
        principal: Principal,
        vehicle_id: Uuid,
        query: HistoryQuery,
    ) -> Result<HistoryPage, DomainError> {
        let query = query.validate(vehicle_id)?;
        let store = self.telemetry.as_ref().ok_or(DomainError::Unavailable)?;
        let _permit = self
            .permits
            .try_acquire()
            .map_err(|_| DomainError::Unavailable)?;
        tokio::time::timeout(
            self.timeout,
            store.history(principal.tenant, vehicle_id, query),
        )
        .await
        .map_err(|_| DomainError::Unavailable)?
    }
    pub async fn nearby_locations(
        &self,
        principal: Principal,
        query: NearbyQuery,
    ) -> Result<NearbyResult, DomainError> {
        let query = query.validate()?;
        let store = self.telemetry.as_ref().ok_or(DomainError::Unavailable)?;
        let _permit = self
            .permits
            .try_acquire()
            .map_err(|_| DomainError::Unavailable)?;
        tokio::time::timeout(
            self.timeout,
            store.nearby(principal.tenant, query, spector_telemetry::now_ms()),
        )
        .await
        .map_err(|_| DomainError::Unavailable)?
    }
    pub fn authenticate(&self, header: Option<&str>) -> Result<Principal, DomainError> {
        self.auth.authenticate(header)
    }
    pub async fn append(
        &self,
        principal: Principal,
        event: NewEvent,
    ) -> Result<AppendOutcome, DomainError> {
        principal.require_write()?;
        event.validate()?;
        let _permit = self
            .permits
            .try_acquire()
            .map_err(|_| DomainError::Unavailable)?;
        tokio::time::timeout(self.timeout, self.store.append(principal.tenant, event))
            .await
            .map_err(|_| DomainError::Unavailable)?
    }
    pub async fn list(
        &self,
        principal: Principal,
        query: EventQuery,
    ) -> Result<EventPage, DomainError> {
        let query = query.validate()?;
        let _permit = self
            .permits
            .try_acquire()
            .map_err(|_| DomainError::Unavailable)?;
        tokio::time::timeout(self.timeout, self.store.list(principal.tenant, query))
            .await
            .map_err(|_| DomainError::Unavailable)?
    }
    pub async fn ready(&self) -> Result<(), DomainError> {
        tokio::time::timeout(Duration::from_secs(2), async {
            self.store.ready().await?;
            if let Some(store) = &self.dispatch {
                store
                    .dispatch_ready()
                    .await
                    .map_err(|_| DomainError::Unavailable)?;
            }
            if let Some(store) = &self.trip {
                store
                    .trip_ready()
                    .await
                    .map_err(|_| DomainError::Unavailable)?;
            }
            if let Some(store) = &self.fleet {
                store
                    .fleet_ready()
                    .await
                    .map_err(|_| DomainError::Unavailable)?;
            }
            if let Some(store) = &self.telemetry {
                store.telemetry_ready().await?;
            }
            if let Some((_, store)) = &self.traffic {
                store.traffic_ready().await?;
            }
            Ok(())
        })
        .await
        .map_err(|_| DomainError::Unavailable)?
    }
}
