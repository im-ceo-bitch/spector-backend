//! Operator-only signed selection. A release binds every independent layer to one graph.
//! The immutable objects and the signing key must not be writable by the API process.
use anyhow::{ensure, Context, Result};
use ring::signature::{UnparsedPublicKey, ED25519};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use spector_geocoding::Engine;
use spector_maps_delivery::{assets::Assets, pack::Pack, service};
use spector_road_graph::region::in_bounds;
use spector_route_matrix::{
    region::{read_bounded, ActiveRegion, GraphEntry, Registry, ReleasePin, V2_SCHEMA},
    spatial::{SpatialEngine, MAX_CATALOG_BYTES},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    io::{self, Write},
    path::{Component, Path, PathBuf},
    sync::Arc,
};
use uuid::Uuid;

const LIMIT: usize = 128 * 1024;
const ABI: u32 = 2;
#[derive(Clone)]
pub(super) struct Config {
    pub root: PathBuf,
    pub state: PathBuf,
    pub key: [u8; 32],
    pub origin: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Object {
    path: PathBuf,
    bytes: u64,
    sha256: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Bundle {
    pin: ReleasePin,
    country_iso: String,
    bounds: [f64; 4],
    source_manifest_sha256: String,
    files: BTreeMap<String, Object>,
    tenants: BTreeSet<Uuid>,
    policy_start_ms: i64,
    policy_end_ms: i64,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Document {
    schema_version: u32,
    min_runtime: u32,
    max_runtime: u32,
    generation: u64,
    parent_sha256: Option<String>,
    publisher_key_id: String,
    created_at: String,
    action: String,
    bundle: Option<Bundle>,
}
pub(super) struct Selection {
    raw: Vec<u8>,
    doc: Document,
    pub hash: String,
}
pub(super) struct Runtime {
    pub bounds: [f64; 4],
    pub active: ActiveRegion,
    pub eta: spector_eta::EtaEngine,
    pub search: Option<Engine<'static>>,
    pub content: Option<axum::Router>,
    pub zones: Option<SpatialEngine<'static>>,
    pub public: Value,
}
pub(super) struct Slot {
    pub selected: Selection,
    pub runtime: Option<Runtime>,
}
fn digest(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}
fn object_path(root: &Path, rel: &Path) -> Result<PathBuf> {
    ensure!(
        !rel.as_os_str().is_empty() && rel.components().all(|c| matches!(c, Component::Normal(_))),
        "unsafe package path"
    );
    let mut p = root.to_owned();
    for part in rel.components() {
        p.push(part);
        ensure!(!p.symlink_metadata()?.is_symlink(), "symlink in release");
    }
    ensure!(
        p.is_file() && p.canonicalize()?.starts_with(root),
        "not a local regular file"
    );
    Ok(p)
}
impl Bundle {
    fn registry(&self) -> Result<Registry> {
        let entry = GraphEntry {
            pin: self.pin.clone(),
            graph_file: self
                .files
                .get("graph")
                .context("graph required")?
                .path
                .clone(),
        };
        let registry = Registry {
            schema_version: V2_SCHEMA,
            entries: vec![entry],
        };
        registry.validate()?;
        Ok(registry)
    }
    fn check_files(&self, root: &Path) -> Result<()> {
        self.registry()?;
        ensure!(
            (1..=256).contains(&self.tenants.len()) && !self.tenants.contains(&Uuid::nil()),
            "tenant allowlist"
        );
        ensure!(
            self.policy_start_ms >= 0 && self.policy_start_ms < self.policy_end_ms,
            "invalid policy dates"
        );
        let now = spector_telemetry::now_ms();
        ensure!(
            (self.policy_start_ms..self.policy_end_ms).contains(&now),
            "policy not in force"
        );
        let has = |s: &str| self.files.contains_key(s);
        ensure!(
            has("tiles") == has("gazetteer")
                && (has("tiles") || !(has("assets") || has("access") || has("overlay"))),
            "incomplete visual release"
        );
        let mut paths = BTreeSet::new();
        for (role, f) in &self.files {
            let limit: u64 = match role.as_str() {
                "graph" | "gazetteer" => 2048 * 1024 * 1024,
                "tiles" => 8 * 1024 * 1024 * 1024,
                "overlay" | "access" => 512 * 1024 * 1024,
                "zones" => MAX_CATALOG_BYTES as u64,
                "assets" => 512 * 1024,
                _ => anyhow::bail!("unsupported layer"),
            };
            ensure!(
                paths.insert(&f.path) && (1..=limit).contains(&f.bytes),
                "invalid layer size or duplicate path"
            );
            let mut file = File::open(object_path(root, &f.path)?)?;
            ensure!(file.metadata()?.len() == f.bytes, "layer length mismatch");
            let mut hash = Sha256::new();
            ensure!(
                io::copy(&mut file, &mut hash)? == f.bytes
                    && hex::encode(hash.finalize()) == f.sha256,
                "layer hash mismatch"
            );
        }
        Ok(())
    }
    fn runtime(&self, cfg: &Config) -> Result<Runtime> {
        let root = &cfg.root;
        let pin = &self.pin;
        let path = |r: &str| root.join(&self.files[r].path);
        let active = self.registry()?.load_scoped(
            root,
            &pin.region_id,
            &pin.map_release,
            Some(self.bounds),
        )?;
        let graph = active.shared_graph();
        let a = graph.artifact();
        let ctx = graph.region();
        let country = ctx.policy().map_or("SA", |p| p.country_iso.as_str());
        ensure!(
            self.country_iso == country && a.source.manifest_sha256 == self.source_manifest_sha256,
            "source or policy mismatch"
        );
        let [w, s, e, n] = self.bounds;
        let point = |lon, lat| spector_road_graph::model::Coordinate { lon, lat };
        ensure!(
            w < e
                && s < n
                && ctx.graph_contains(point(w, s))
                && ctx.graph_contains(point(e, n))
                && a.nodes.iter().any(|n| in_bounds(n.coordinate, self.bounds)),
            "invalid release bounds"
        );
        if let Some(policy) = ctx.policy() {
            ensure!(
                policy
                    .coverage
                    .iter()
                    .flatten()
                    .flatten()
                    .all(|&p| in_bounds(p, self.bounds)),
                "release cuts service coverage"
            );
        }
        let eta = spector_eta::EtaEngine::from_prepared(
            Arc::new(spector_traffic::TrafficGraph::from_shared(graph.clone())?),
            active.matrix().router().clone(),
        )?;
        ensure!(eta.graph_sha() == pin.graph_sha256, "ETA graph mismatch");
        let mut capabilities = vec!["snap", "route", "matrix", "eta"];
        let zones = if let Some(z) = self.files.get("zones") {
            let data = read_bounded(&path("zones"), MAX_CATALOG_BYTES)?;
            capabilities.extend(["zones/lookup", "zones/matrix"]);
            Some(SpatialEngine::from_active(
                &active,
                &data,
                &z.sha256,
                self.bounds,
            )?)
        } else {
            None
        };
        let mut visual = Value::Null;
        let (search, content) = if let Some(tile) = self.files.get("tiles") {
            let gaz = spector_geocoding::storage::load(&path("gazetteer"))?;
            let gaz_sha = spector_geocoding::storage::fingerprint(&gaz)?;
            let pack = Pack::open(&path("tiles"), &tile.sha256)?;
            let m = &pack.manifest;
            ensure!(
                m.graph_sha256 == pin.graph_sha256
                    && m.gazetteer_sha256 == gaz_sha
                    && m.source == a.source
                    && m.region_policy == a.region_policy
                    && m.bounds == self.bounds,
                "cartography mismatch"
            );
            let assets = if let Some(file) = self.files.get("assets") {
                ensure!(file.path.ends_with("assets.json"), "asset manifest name");
                Some(Assets::open(
                    path("assets").parent().context("asset directory")?,
                    &file.sha256,
                )?)
            } else {
                None
            };
            let access = if let Some(f) = self.files.get("access") {
                let idx =
                    spector_geocoding::access::load(&path("access"), &f.sha256, &gaz, &graph)?;
                ensure!(idx.data().bounds == self.bounds, "access coverage mismatch");
                Some(idx)
            } else {
                None
            };
            let mut engine = if let Some(f) = self.files.get("overlay") {
                let overlay = spector_geocoding::overlay::load(&path("overlay"), &f.sha256, &gaz)?;
                ensure!(
                    overlay.data().bounds == self.bounds
                        && m.fusion.as_ref() == Some(&overlay.data().fusion),
                    "overlay mismatch"
                );
                Engine::from_shared_with_overlay(gaz, graph.clone(), overlay)?
            } else {
                ensure!(m.fusion.is_none(), "missing fusion overlay");
                Engine::from_shared(gaz, graph.clone())?
            };
            if let Some(idx) = access {
                engine = engine.with_access(idx)?;
            }
            engine = engine
                .with_service_bounds(self.bounds)?
                .with_matrix(active.matrix().clone())?;
            capabilities.extend(["search", "reverse", "tiles"]);
            if !ctx.motorcar() {
                capabilities.push("pickup");
            }
            visual = json!({"version":pack.sha256,"min_zoom":m.min_zoom,"max_zoom":m.max_zoom,
                "gazetteer_sha256":gaz_sha,"assets_sha256":assets.as_ref().map(|a|&a.sha256),
                "search_version":engine.artifact().search_version(),"access_sha256":engine.access_sha256(),
                "search_overlay_sha256":engine.overlay_sha256(),"attribution":m.attribution(),
                "labels_available":assets.is_some()});
            let router = service::content_router_with_assets(pack, &cfg.origin, None, 8, assets)?;
            (Some(engine), Some(router))
        } else {
            (None, None)
        };
        let policy = ctx.policy();
        let public = json!({"schema_version":V2_SCHEMA,"pin":pin,"graph_schema":a.schema_version,
            "country_iso":country,"bounds":self.bounds,"source":a.source,"policy":policy,
            "policy_start_ms":self.policy_start_ms,"policy_end_ms":self.policy_end_ms,
            "timezone":policy.map_or("Asia/Riyadh",|p|p.timezone.as_str()),
            "locales":policy.map_or_else(||json!(["ar","en"]),|p|json!(p.locales)),
            "mode":if ctx.motorcar(){"motorcar"}else{"taxi"},"cost_model":active.cost_model(),
            "traffic":"not_enabled","cross_region":false,"quality":"engineering_only",
            "zones":zones.as_ref().map(|z|z.pin()),"visual":visual,"capabilities":capabilities});
        Ok(Runtime {
            bounds: self.bounds,
            active,
            eta,
            search,
            content,
            zones,
            public,
        })
    }
}
impl Selection {
    fn read(cfg: &Config, name: &str) -> Result<Self> {
        let raw = read_bounded(&object_path(&cfg.state, Path::new(name))?, LIMIT)?;
        Self::verify(raw, &cfg.key)
    }
    fn verify(raw: Vec<u8>, key: &[u8; 32]) -> Result<Self> {
        ensure!(
            raw.len() > 64 && raw.len() <= LIMIT,
            "invalid signed release length"
        );
        let (sig, data) = raw.split_at(64);
        UnparsedPublicKey::new(&ED25519, key)
            .verify(data, sig)
            .map_err(|_| anyhow::anyhow!("untrusted release signature"))?;
        let doc: Document = serde_json::from_slice(data)?;
        ensure!(
            doc.schema_version == V2_SCHEMA
                && doc.min_runtime <= ABI
                && ABI <= doc.max_runtime
                && doc.generation > 0
                && doc.publisher_key_id == digest(key),
            "incompatible release"
        );
        ensure!(
            doc.created_at.ends_with('Z') && doc.created_at.parse::<jiff::Timestamp>().is_ok(),
            "bad release timestamp"
        );
        ensure!(
            matches!(
                (doc.action.as_str(), &doc.bundle),
                ("activate", Some(_)) | ("retire", None)
            ),
            "invalid action"
        );
        Ok(Self {
            hash: digest(data),
            raw,
            doc,
        })
    }
    fn follows(&self, old: &Selection) -> Result<()> {
        ensure!(
            old.doc.generation.checked_add(1) == Some(self.doc.generation)
                && self.doc.parent_sha256.as_ref() == Some(&old.hash),
            "stale release or incorrect parent"
        );
        Ok(())
    }
    fn preflight(&self, cfg: &Config) -> Result<()> {
        if let Some(b) = &self.doc.bundle {
            b.check_files(&cfg.root)?;
        }
        Ok(())
    }
    fn load(&self, cfg: &Config) -> Result<Option<Runtime>> {
        self.doc.bundle.as_ref().map(|b| b.runtime(cfg)).transpose()
    }
    pub fn permits(&self, tenant: Uuid) -> bool {
        self.doc
            .bundle
            .as_ref()
            .is_some_and(|b| b.tenants.contains(&tenant))
    }
    pub fn retired(&self) -> bool {
        self.doc.bundle.is_none()
    }
    pub fn in_force(&self) -> bool {
        self.doc.bundle.as_ref().is_some_and(|b| {
            (b.policy_start_ms..b.policy_end_ms).contains(&spector_telemetry::now_ms())
        })
    }
}
fn persist(state: &Path, name: &str, bytes: &[u8]) -> Result<()> {
    let mut temp = tempfile::NamedTempFile::new_in(state)?;
    temp.write_all(bytes)?;
    temp.as_file().sync_all()?;
    temp.persist(state.join(name))?;
    // Rename has committed. Never restore stale memory after a successful rename.
    if File::open(state).and_then(|f| f.sync_all()).is_err() {
        tracing::error!("directory fsync failed after activation");
    }
    Ok(())
}
impl Slot {
    pub fn open(cfg: &Config) -> Result<Self> {
        let selected = Selection::read(cfg, "active.pack")?;
        // A sleeping laptop can miss an expiry. Retain the authenticated
        // generation without serving stale data so a valid successor can load.
        let runtime = if selected.in_force() {
            selected.preflight(cfg)?;
            let loaded = selected.load(cfg)?;
            loaded.filter(|_| selected.in_force())
        } else {
            None
        };
        Ok(Self { selected, runtime })
    }
    pub fn next(cfg: &Config) -> Result<Selection> {
        let next = Selection::read(cfg, "next.pack")?;
        next.preflight(cfg)?;
        Ok(next)
    }
    /// Called only after draining all request leases. Reload the old release
    /// on late semantic failure. If restoration also fails, fail closed.
    pub fn replace(&mut self, cfg: &Config, next: Selection) -> Result<()> {
        next.follows(&self.selected)?;
        // Keep the signed parent by digest. A rejected update or a crash
        // before the atomic commit cannot overwrite the last rollback point.
        let previous = format!("history-{}.pack", self.selected.hash);
        persist(&cfg.state, &previous, &self.selected.raw)?;
        drop(self.runtime.take());
        let candidate = next.load(cfg).and_then(|rt| {
            if next.doc.bundle.is_some() {
                ensure!(next.in_force(), "policy expired during loading");
            }
            persist(&cfg.state, "active.pack", &next.raw)?;
            Ok(rt)
        });
        match candidate {
            Ok(rt) => {
                self.selected = next;
                self.runtime = rt;
                Ok(())
            }
            Err(err) => {
                if self.selected.in_force() {
                    self.selected.preflight(cfg)?;
                    self.runtime = self
                        .selected
                        .load(cfg)?
                        .filter(|_| self.selected.in_force());
                }
                Err(err)
            }
        }
    }
    pub fn manifest(&self) -> Option<Value> {
        let mut info = self.runtime.as_ref()?.public.clone();
        info["release_sha256"] = json!(self.selected.hash);
        info["generation"] = json!(self.selected.doc.generation);
        info["created_at"] = json!(self.selected.doc.created_at);
        info["publisher_key_id"] = json!(self.selected.doc.publisher_key_id);
        Some(info)
    }
}
