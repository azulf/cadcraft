//! Default tolerances, limits, layer names, and XDATA identifiers for topology cleansing.

/// Minimum total polyline length before it is flagged as a short entity.
pub const DEFAULT_SHORT_ENTITY_THRESHOLD: f64 = 0.050;
/// Maximum terminal segment length for a degree-1 free end to be flagged as a dangle.
pub const DEFAULT_DANGLE_THRESHOLD: f64 = 0.050;
/// Maximum gap for extending a free end to meet a nearby segment interior.
pub const DEFAULT_UNDERSHOOT_THRESHOLD: f64 = 0.050;
/// Minimum internal segment length between consecutive vertices.
pub const DEFAULT_SHORT_SEGMENT_THRESHOLD: f64 = 0.010;
/// Maximum distance between distinct vertices to merge into a cluster centroid.
pub const DEFAULT_CLUSTER_THRESHOLD: f64 = 0.050;
/// Maximum perpendicular separation between nearly collinear overlapping segments.
pub const DEFAULT_OVERLAP_PROXIMITY_THRESHOLD: f64 = 0.020;
/// Tolerance for detecting a T-junction (endpoint lying on another segment interior).
pub const DEFAULT_ANTI_PSEUDONODE_TOLERANCE: f64 = 1e-5;
/// Exact-coincidence epsilon used for coordinate hashing and deduplication.
pub const DEFAULT_COINCIDENT_EPS: f64 = 1e-6;
/// Default number of chord segments when approximating circular/elliptical arcs.
pub const DEFAULT_ARC_CHORD_SEGMENTS: usize = 16;
/// Default height for generated centroid TEXT entities.
pub const DEFAULT_CENTROID_TEXT_HEIGHT: f64 = 1.0;
/// Safety ceiling on automatic cleaning iterations.
pub const MAX_AUTO_CLEAN_ITERATIONS: usize = 64;

/// Dedicated non-plotting layer for reference-only cleansing error markers.
pub const ERROR_MARKER_LAYER: &str = "TL_CLEAN_ERRORS";
/// XDATA application name attached to generated error markers.
pub const XDATA_APP_ERR: &str = "TATALETAK_ERR";
/// XDATA application name attached to generated topology centroid TEXT entities.
pub const XDATA_APP_TOPO: &str = "TATALETAK_TOPO";
