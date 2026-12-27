//! Spector Maps Block 03 — immutable Saudi taxi road graph and spatial lookup.
//! Routing/pathfinding, traffic, geocoding and ETA belong to subsequent blocks.
mod builder;
pub mod model;
mod path_rules;
mod policy;
pub mod region;
mod restriction;
mod runtime;
pub mod storage;
pub use builder::{build, build_regional};
pub use runtime::{RoadGraph, Snap};

/// Revision of the OSM way-to-edge compiler, independent of the graph wire
/// schema. Record it with the pinned graph hash when promoting a new build.
/// Old files do not gain new semantics by being loaded by a newer reader.
pub const WAY_POLICY_VERSION: &str = "osm-directed-access-tolls-v2";
