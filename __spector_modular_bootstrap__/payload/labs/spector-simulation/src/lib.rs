//! Deterministic, bounded, zone-based discrete-event mobility sandbox.
//! No production stores, credentials, GPS, passenger records or wall-clock
//! timing enter the simulation. Live dispatch's assignment and fare arithmetic
//! are shared; only the synthetic workload and virtual fleet are modeled here.
mod engine;
mod model;
pub use engine::{run, Control};
pub use model::*;

mod twin;
pub use twin::{run_twin, TwinConfig, TwinReport};

mod spatial;
pub use spatial::{
    build_spatial_network, run_spatial, run_twin_spatial, Anchor, CorridorStress, SpatialCell,
    SpatialData, SpatialNetwork, SpatialPhase, SpatialPlan,
};

mod benchmark;
pub use benchmark::*;

mod commercial;
pub use commercial::*;
