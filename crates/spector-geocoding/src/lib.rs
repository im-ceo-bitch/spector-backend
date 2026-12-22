//! Block 06: Saudi regional geocoding and evidence-based pickup intelligence.
mod build;
pub mod model;
pub mod normalize;
mod pickup;
mod search;
pub mod storage;
pub use build::{build, relation_geometry, way_polygon};
pub use search::Engine;
