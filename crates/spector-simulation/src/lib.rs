//! Deterministic, bounded, zone-based discrete-event mobility sandbox.
//! No production stores, credentials, GPS, passenger records or wall-clock
//! timing enter the simulation. Live dispatch's assignment and fare arithmetic
//! are shared; only the synthetic workload and virtual fleet are modeled here.
mod engine;
mod model;
pub use engine::{run, Control};
pub use model::*;
