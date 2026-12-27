//! Versioned HTTP and gRPC transports over the same application service.
mod demand;
mod dispatch;
mod enterprise;
mod eta;
mod eta_decisions;
mod fleet;
pub mod grpc;
pub mod http;
mod mobile;
mod mobility;
mod pricing;
pub mod reliability;
mod simulation;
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
use spector_demand::DemandStore;
use spector_dispatch::DispatchStore;
use spector_enterprise::EnterpriseStore;
use spector_eta::EtaEngine;
use spector_fleet::FleetStore;
use spector_mobility::MobilityStore;
use spector_pricing::FareStore;
use spector_telemetry::{
    Batch, HistoryPage, HistoryQuery, IngestResult, Location, NearbyQuery, NearbyResult,
    TelemetryStore,
};
use spector_traffic::{TrafficGraph, TrafficReport, TrafficStore};
use spector_trip::TripStore;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::Semaphore;
use uuid::Uuid;

#[derive(Clone)]
pub struct App {
    store: Arc<dyn EventStore>,
    telemetry: Option<Arc<dyn TelemetryStore>>,
    fleet: Option<Arc<dyn FleetStore>>,
    trip: Option<Arc<dyn TripStore>>,
    dispatch: Option<Arc<dyn DispatchStore>>,
    fare: Option<Arc<dyn FareStore>>,
    demand: Option<Arc<dyn DemandStore>>,
    mobility: Option<Arc<dyn MobilityStore>>,
    enterprise: Option<Arc<dyn EnterpriseStore>>,
    simulation: Option<Arc<simulation::Manager>>,
    runtime_mode: RuntimeMode,
    mobile_geocoding: Option<Arc<spector_geocoding::Engine<'static>>>,
    mobile_map: Option<serde_json::Value>,
    mobile_scenario: Option<Arc<spector_simulation::Scenario>>,
    mobile_batch_dispatch: bool,
    mobile: Option<(Arc<mobile::Registry>, Arc<dyn spector_mobile::MobileStore>)>,
    traffic: Option<(Arc<TrafficGraph>, Arc<dyn TrafficStore>)>,
    eta: Option<Arc<EtaEngine>>,
    eta_permits: Arc<Semaphore>,
    eta_decision_cache: Arc<tokio::sync::Mutex<eta_decisions::Cache>>,
    cpu_workers: usize,
    auth: AuthRegistry,
    permits: Arc<Semaphore>,
    timeout: Duration,
    reliability: reliability::Reliability,
    readiness: Arc<tokio::sync::Mutex<Option<(Instant, bool)>>>,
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
            fare: None,
            demand: None,
            mobility: None,
            enterprise: None,
            simulation: None,
            runtime_mode: RuntimeMode::Sandbox,
            mobile_batch_dispatch: false,
            mobile: None,
            mobile_geocoding: None,
            mobile_map: None,
            mobile_scenario: None,
            traffic: None,
            eta: None,
            eta_decision_cache: Arc::default(),
            eta_permits: Arc::new(Semaphore::new(concurrency_limit.min(4))),
            cpu_workers: concurrency_limit.min(4),
            auth,
            permits: Arc::new(Semaphore::new(concurrency_limit)),
            timeout,
            reliability: reliability::Reliability::new(concurrency_limit),
            readiness: Arc::new(tokio::sync::Mutex::new(None)),
        }
    }
    /// Set before any clone is exposed to serving tasks.
    pub fn with_cpu_workers(mut self, workers: usize) -> Self {
        self.cpu_workers = workers.max(1);
        self.eta_permits = Arc::new(Semaphore::new(self.cpu_workers));
        self
    }

    pub fn reliability(&self) -> &reliability::Reliability {
        &self.reliability
    }

    pub fn reliability_snapshot(&self) -> serde_json::Value {
        let mut snapshot = self.reliability.snapshot();
        snapshot["cpu_workers"] = self.cpu_workers.into();
        snapshot["cpu_workers_available"] = self.eta_permits.available_permits().into();
        snapshot["operation_slots_available"] = self.permits.available_permits().into();
        snapshot
    }

    /// Reject all new work before signalling transport shutdown.
    pub fn begin_draining(&self) {
        self.reliability.close();
        self.cancel_simulations();
    }

    pub async fn wait_for_simulations(&self) {
        if let Some(manager) = &self.simulation {
            manager.wait_idle().await;
        }
    }
    /// Sandbox-only. The registry contains token digests, never raw tokens.
    pub fn with_mobile(
        mut self,
        registry_json: &str,
        store: Arc<dyn spector_mobile::MobileStore>,
    ) -> Result<Self, DomainError> {
        if self.runtime_mode != RuntimeMode::Sandbox {
            return Err(DomainError::Forbidden);
        }
        self.mobile = Some((Arc::new(mobile::Registry::parse(registry_json)?), store));
        Ok(self)
    }
    /// Opt-in sandbox migration from immediate booking response to async
    /// requested -> assigned. Production mobile origin remains disabled.
    pub fn with_mobile_batch_dispatch(mut self, enabled: bool) -> Self {
        self.mobile_batch_dispatch = enabled;
        self
    }
    pub fn with_mobile_maps(
        mut self,
        engine: spector_geocoding::Engine<'static>,
        release: serde_json::Value,
    ) -> Self {
        self.mobile_geocoding = Some(Arc::new(engine));
        self.mobile_map = Some(release);
        self
    }
    pub fn with_mobile_scenario(
        mut self,
        scenario: spector_simulation::Scenario,
    ) -> Result<Self, spector_simulation::SimulationError> {
        scenario.validate()?;
        self.mobile_scenario = Some(Arc::new(scenario));
        Ok(self)
    }
    pub fn with_fleet(mut self, store: Arc<dyn FleetStore>) -> Self {
        self.fleet = Some(store);
        self
    }
    pub fn with_runtime_mode(mut self, mode: RuntimeMode) -> Self {
        self.runtime_mode = mode;
        self
    }
    pub fn with_simulation(mut self) -> Self {
        self.simulation = Some(Arc::new(simulation::Manager::default()));
        self
    }
    pub fn cancel_simulations(&self) {
        if let Some(manager) = &self.simulation {
            manager.shutdown();
        }
    }
    pub fn with_enterprise(mut self, store: Arc<dyn EnterpriseStore>) -> Self {
        self.enterprise = Some(store);
        self
    }
    pub fn with_mobility(mut self, store: Arc<dyn MobilityStore>) -> Self {
        self.mobility = Some(store);
        self
    }
    pub fn with_demand(mut self, store: Arc<dyn DemandStore>) -> Self {
        self.demand = Some(store);
        self
    }
    pub fn with_fare(mut self, store: Arc<dyn FareStore>) -> Self {
        self.fare = Some(store);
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
    /// Runtime discovery is metadata only. Authorization is enforced by the
    /// operator router; the manifest does not grant permission or readiness.
    pub fn contract_manifest(
        &self,
    ) -> Result<spector_core::contracts::ContractManifest, DomainError> {
        let graph = self
            .traffic
            .as_ref()
            .map(|(graph, _)| spector_core::contracts::Sha256Hex::parse(graph.sha()))
            .transpose()
            .map_err(|_| DomainError::Internal)?;
        Ok(spector_core::contracts::ContractManifest::new(
            self.runtime_mode,
            graph,
        ))
    }
    pub fn info(&self) -> Info {
        let mut result = info();
        result.capabilities.push("bounded_admission_v1");
        result
            .capabilities
            .push(spector_core::contracts::CAPABILITY);
        result.runtime_mode = self.runtime_mode;
        if self.runtime_mode == RuntimeMode::Sandbox && self.mobile.is_some() && self.eta.is_some()
        {
            result.capabilities.push("mobile_passenger_sandbox_rest_v1");
        }
        if self.runtime_mode == RuntimeMode::Sandbox && self.simulation.is_some() {
            result.capabilities.push("simulation_sandbox_rest_v1");
        }
        if self.enterprise.is_some() {
            result.capabilities.push("enterprise_integration_rest_v1");
        }
        if self.mobility.is_some() {
            result
                .capabilities
                .push("airport_regional_mobility_rest_v1");
        }
        if self.demand.is_some() {
            result.capabilities.push("demand_intelligence_rest_v1");
            result
                .capabilities
                .push(spector_demand::POSITIONING_CAPABILITY);
        }
        if self.demand.is_some() && self.eta.is_some() && self.traffic.is_some() {
            result
                .capabilities
                .push(spector_demand::MARKET_BALANCE_CAPABILITY);
        }
        if self.fare.is_some()
            && self.trip.is_some()
            && self.eta.is_some()
            && self.traffic.is_some()
        {
            result.capabilities.push("pricing_fare_rest_v1");
            result
                .capabilities
                .push("pricing_fare_intelligence_rest_v2");
        }
        if self.dispatch.is_some() {
            result
                .capabilities
                .push(spector_dispatch::ETA_DECISION_CAPABILITY);
        }
        if self.dispatch.is_some() && self.eta.is_some() && self.traffic.is_some() {
            result.capabilities.push(spector_dispatch::QUEUE_CAPABILITY);
        }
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
            result.capabilities.push(spector_trip::RECOVERY_CAPABILITY);
        }
        if self.fleet.is_some() {
            result.capabilities.push("hybrid_fleet_rest_v1");
            result.capabilities.push(spector_fleet::HYBRID_CAPABILITY);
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
        if self.reliability.draining() {
            return Err(DomainError::Unavailable);
        }
        // One probe at a time, cache both success and failure briefly. Probes
        // never queue behind a slow DB check and never report readiness while draining.
        let mut cached = self
            .readiness
            .try_lock()
            .map_err(|_| DomainError::Unavailable)?;
        let healthy = match *cached {
            Some((at, healthy)) if at.elapsed() < Duration::from_secs(1) => healthy,
            _ => {
                let healthy = self.probe_dependencies().await.is_ok();
                *cached = Some((Instant::now(), healthy));
                healthy
            }
        };
        if healthy && !self.reliability.draining() {
            Ok(())
        } else {
            Err(DomainError::Unavailable)
        }
    }

    async fn probe_dependencies(&self) -> Result<(), DomainError> {
        tokio::time::timeout(Duration::from_secs(2), async {
            self.store.ready().await?;
            if let Some(store) = &self.enterprise {
                store
                    .enterprise_ready()
                    .await
                    .map_err(|_| DomainError::Unavailable)?;
            }
            if let Some(store) = &self.mobility {
                store
                    .mobility_ready()
                    .await
                    .map_err(|_| DomainError::Unavailable)?;
            }
            if let Some(store) = &self.demand {
                store.demand_ready().await?;
            }
            if let Some(store) = &self.fare {
                store
                    .fare_ready()
                    .await
                    .map_err(|_| DomainError::Unavailable)?;
            }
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
