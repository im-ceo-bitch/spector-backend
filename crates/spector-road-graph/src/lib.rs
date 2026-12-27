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
