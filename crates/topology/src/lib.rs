//! Pure-Rust 2D geometry cleansing, 10-variable pre-validation diagnostics,
//! planar topology builder, ATR/BPN layer presets, and SDO serializer.
//!
//! This crate has zero workspace dependencies and is WASM-safe.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

pub mod clean_worker;
pub mod cleaning;
pub mod constants;
pub mod presets;
pub mod sdo;
pub mod topology;
pub mod types;
pub mod union_find;

pub use clean_worker::HashCleanWorker;
pub use cleaning::CleaningSession;
pub use constants::{
    DEFAULT_ANTI_PSEUDONODE_TOLERANCE, DEFAULT_ARC_CHORD_SEGMENTS, DEFAULT_CENTROID_TEXT_HEIGHT, DEFAULT_CLUSTER_THRESHOLD, DEFAULT_COINCIDENT_EPS,
    DEFAULT_DANGLE_THRESHOLD, DEFAULT_OVERLAP_PROXIMITY_THRESHOLD, DEFAULT_SHORT_ENTITY_THRESHOLD, DEFAULT_SHORT_SEGMENT_THRESHOLD,
    DEFAULT_UNDERSHOOT_THRESHOLD, ERROR_MARKER_LAYER, MAX_AUTO_CLEAN_ITERATIONS, XDATA_APP_ERR, XDATA_APP_TOPO,
};
pub use presets::{ATR_PRESETS, AtrPreset, LayerTargetMode, ResolvedLayerTarget, find_atr_preset};
pub use sdo::SdoGeometry;
pub use topology::{PolygonFace, TopologyEngine, TopologyOutcome, TopologyPreValidation, generate_centroid_point, point_in_ring, signed_area};
pub use types::{
    CleanErrorKind, CleanErrorSummary, CleanGeometryStats, CleanProgress, CleanReport, CleanVariableDiagnostic, CleaningConfig, CleaningFlags,
    ErrorMarker, Point2, Polyline2, ProgressTone, Segment2, TextSeed,
};
pub use union_find::UnionFind;
