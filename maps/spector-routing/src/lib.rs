//! Block 04: immutable, direction- and turn-aware Saudi taxi route search.
//! A* is supplied by pathfinding; this crate adapts the verified road graph,
//! endpoint snaps, taxi policy and static objectives to an edge-state search.
pub mod model;
mod router;
pub use router::{fleet, navigation, trace};
pub use router::{
    PreparedTargets, RouteError, Router, SpeedOverlay, TargetCell, TargetMetrics, TargetRow,
};

pub mod matching;
