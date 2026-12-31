//! Core geometry, configuration, diagnostic, and progress types.

use serde::{Deserialize, Serialize};

use crate::constants::{
    DEFAULT_ANTI_PSEUDONODE_TOLERANCE, DEFAULT_CLUSTER_THRESHOLD, DEFAULT_COINCIDENT_EPS, DEFAULT_DANGLE_THRESHOLD,
    DEFAULT_OVERLAP_PROXIMITY_THRESHOLD, DEFAULT_SHORT_ENTITY_THRESHOLD, DEFAULT_SHORT_SEGMENT_THRESHOLD, DEFAULT_UNDERSHOOT_THRESHOLD,
    MAX_AUTO_CLEAN_ITERATIONS,
};

/// Planar 2D coordinate.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Point2 {
    pub x: f64,
    pub y: f64,
}

impl Point2 {
    pub const fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }

    pub fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite()
    }

    pub fn dist_sq(self, other: Self) -> f64 {
        let dx = self.x - other.x;
        let dy = self.y - other.y;
        dx * dx + dy * dy
    }

    pub fn dist(self, other: Self) -> f64 {
        self.dist_sq(other).sqrt()
    }

    pub fn lerp(self, other: Self, t: f64) -> Self {
        Self { x: self.x + (other.x - self.x) * t, y: self.y + (other.y - self.y) * t }
    }

    /// Quantize coordinates to an integer lattice with step `eps` for hashing.
    pub fn quantized(self, eps: f64) -> (i64, i64) {
        let step = if eps.is_finite() && eps > 0.0 { eps } else { DEFAULT_COINCIDENT_EPS };
        let q = |v: f64| -> i64 {
            let k = (v / step).round();
            if k.is_finite() { k.clamp(-9e15, 9e15) as i64 } else { 0 }
        };
        (q(self.x), q(self.y))
    }
}

/// Directed 2D line segment.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Segment2 {
    pub a: Point2,
    pub b: Point2,
}

impl Segment2 {
    pub const fn new(a: Point2, b: Point2) -> Self {
        Self { a, b }
    }

    pub fn length(self) -> f64 {
        self.a.dist(self.b)
    }

    pub fn midpoint(self) -> Point2 {
        Point2::new((self.a.x + self.b.x) * 0.5, (self.a.y + self.b.y) * 0.5)
    }

    /// Axis-aligned bounding box `(min_x, min_y, max_x, max_y)`.
    pub fn bbox(self) -> (f64, f64, f64, f64) {
        (self.a.x.min(self.b.x), self.a.y.min(self.b.y), self.a.x.max(self.b.x), self.a.y.max(self.b.y))
    }

    /// Shortest distance from `p` to this segment and clamped parameter `t` in `[0, 1]`.
    pub fn point_distance_and_t(self, p: Point2) -> (f64, f64) {
        let dx = self.b.x - self.a.x;
        let dy = self.b.y - self.a.y;
        let len_sq = dx * dx + dy * dy;
        if len_sq <= f64::EPSILON {
            return (p.dist(self.a), 0.0);
        }
        let t = (((p.x - self.a.x) * dx + (p.y - self.a.y) * dy) / len_sq).clamp(0.0, 1.0);
        let proj = Point2::new(self.a.x + dx * t, self.a.y + dy * t);
        (p.dist(proj), t)
    }
}

/// 2D polyline entity detached from any CAD document representation.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Polyline2 {
    pub id: u64,
    pub layer: String,
    pub vertices: Vec<Point2>,
    pub closed: bool,
}

impl Polyline2 {
    pub fn new(id: u64, layer: impl Into<String>, vertices: Vec<Point2>, closed: bool) -> Self {
        Self { id, layer: layer.into(), vertices, closed }
    }

    pub fn segments(&self) -> Vec<Segment2> {
        let n = self.vertices.len();
        if n < 2 {
            return Vec::new();
        }
        let mut segs = Vec::with_capacity(if self.closed { n } else { n - 1 });
        for pair in self.vertices.windows(2) {
            if let [a, b] = pair {
                segs.push(Segment2::new(*a, *b));
            }
        }
        if self.closed
            && n >= 2
            && let (Some(last), Some(first)) = (self.vertices.last(), self.vertices.first())
            && last.dist(*first) > 0.0
        {
            segs.push(Segment2::new(*last, *first));
        }
        segs
    }

    pub fn total_length(&self) -> f64 {
        self.segments().into_iter().map(Segment2::length).sum()
    }

    pub fn is_empty_or_degenerate(&self) -> bool {
        self.vertices.len() < 2
    }
}

/// Existing text label candidate for matching topology faces.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct TextSeed {
    pub id: u64,
    pub layer: String,
    pub position: Point2,
    pub content: String,
}

/// Enables or disables each of the 10 cleansing validation variables.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct CleaningFlags {
    pub short_entities: bool,
    pub pseudonodes: bool,
    pub anti_pseudonodes: bool,
    pub dangles: bool,
    pub undershoot_segments: bool,
    pub duplicates: bool,
    pub short_segments: bool,
    pub clusters: bool,
    pub overlaps: bool,
    pub crosses: bool,
}

impl CleaningFlags {
    pub const ALL: Self = Self {
        short_entities: true,
        pseudonodes: true,
        anti_pseudonodes: true,
        dangles: true,
        undershoot_segments: true,
        duplicates: true,
        short_segments: true,
        clusters: true,
        overlaps: true,
        crosses: true,
    };

    pub const NONE: Self = Self {
        short_entities: false,
        pseudonodes: false,
        anti_pseudonodes: false,
        dangles: false,
        undershoot_segments: false,
        duplicates: false,
        short_segments: false,
        clusters: false,
        overlaps: false,
        crosses: false,
    };

    pub fn is_enabled(self, kind: CleanErrorKind) -> bool {
        match kind {
            CleanErrorKind::ShortEntity => self.short_entities,
            CleanErrorKind::Pseudonode => self.pseudonodes,
            CleanErrorKind::AntiPseudonode => self.anti_pseudonodes,
            CleanErrorKind::Dangle => self.dangles,
            CleanErrorKind::UndershootSegment => self.undershoot_segments,
            CleanErrorKind::Duplicate => self.duplicates,
            CleanErrorKind::ShortSegment => self.short_segments,
            CleanErrorKind::Cluster => self.clusters,
            CleanErrorKind::Overlap => self.overlaps,
            CleanErrorKind::Cross => self.crosses,
        }
    }
}

impl Default for CleaningFlags {
    fn default() -> Self {
        Self::ALL
    }
}

/// Parameters controlling cleansing detection and repair tolerances.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct CleaningConfig {
    pub flags: CleaningFlags,
    pub short_entity_threshold: f64,
    pub dangle_threshold: f64,
    pub undershoot_threshold: f64,
    pub short_segment_threshold: f64,
    pub cluster_threshold: f64,
    pub overlap_proximity_threshold: f64,
    pub anti_pseudonode_tolerance: f64,
    pub coincident_eps: f64,
    pub max_iterations: usize,
}

impl Default for CleaningConfig {
    fn default() -> Self {
        Self {
            flags: CleaningFlags::ALL,
            short_entity_threshold: DEFAULT_SHORT_ENTITY_THRESHOLD,
            dangle_threshold: DEFAULT_DANGLE_THRESHOLD,
            undershoot_threshold: DEFAULT_UNDERSHOOT_THRESHOLD,
            short_segment_threshold: DEFAULT_SHORT_SEGMENT_THRESHOLD,
            cluster_threshold: DEFAULT_CLUSTER_THRESHOLD,
            overlap_proximity_threshold: DEFAULT_OVERLAP_PROXIMITY_THRESHOLD,
            anti_pseudonode_tolerance: DEFAULT_ANTI_PSEUDONODE_TOLERANCE,
            coincident_eps: DEFAULT_COINCIDENT_EPS,
            max_iterations: MAX_AUTO_CLEAN_ITERATIONS,
        }
    }
}

impl CleaningConfig {
    /// Clamp invalid or non-finite numbers into safe positive values.
    pub fn sanitized(mut self) -> Self {
        let pos = |v: f64, fallback: f64| if v.is_finite() && v > 0.0 { v } else { fallback };
        self.short_entity_threshold = pos(self.short_entity_threshold, DEFAULT_SHORT_ENTITY_THRESHOLD);
        self.dangle_threshold = pos(self.dangle_threshold, DEFAULT_DANGLE_THRESHOLD);
        self.undershoot_threshold = pos(self.undershoot_threshold, DEFAULT_UNDERSHOOT_THRESHOLD);
        self.short_segment_threshold = pos(self.short_segment_threshold, DEFAULT_SHORT_SEGMENT_THRESHOLD);
        self.cluster_threshold = pos(self.cluster_threshold, DEFAULT_CLUSTER_THRESHOLD);
        self.overlap_proximity_threshold = pos(self.overlap_proximity_threshold, DEFAULT_OVERLAP_PROXIMITY_THRESHOLD);
        self.anti_pseudonode_tolerance = pos(self.anti_pseudonode_tolerance, DEFAULT_ANTI_PSEUDONODE_TOLERANCE);
        self.coincident_eps = pos(self.coincident_eps, DEFAULT_COINCIDENT_EPS);
        self.max_iterations = self.max_iterations.clamp(1, 256);
        self
    }

    pub fn threshold_display(&self, kind: CleanErrorKind) -> String {
        match kind {
            CleanErrorKind::ShortEntity => format!("{:.3} m", self.short_entity_threshold),
            CleanErrorKind::Pseudonode => "degree = 2".into(),
            CleanErrorKind::AntiPseudonode => format!("{:.5} m", self.anti_pseudonode_tolerance),
            CleanErrorKind::Dangle => format!("{:.3} m", self.dangle_threshold),
            CleanErrorKind::UndershootSegment => format!("{:.3} m", self.undershoot_threshold),
            CleanErrorKind::Duplicate => "Exact / Reversed".into(),
            CleanErrorKind::ShortSegment => format!("{:.3} m", self.short_segment_threshold),
            CleanErrorKind::Cluster => format!("{:.3} m", self.cluster_threshold),
            CleanErrorKind::Overlap => format!("{:.3} m", self.overlap_proximity_threshold),
            CleanErrorKind::Cross => "Intersection".into(),
        }
    }
}

/// The 10 canonical topology cleansing error variables.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CleanErrorKind {
    ShortEntity,
    Pseudonode,
    AntiPseudonode,
    Dangle,
    UndershootSegment,
    Duplicate,
    ShortSegment,
    Cluster,
    Overlap,
    Cross,
}

impl CleanErrorKind {
    pub const ALL: [Self; 10] = [
        Self::ShortEntity,
        Self::Pseudonode,
        Self::AntiPseudonode,
        Self::Dangle,
        Self::UndershootSegment,
        Self::Duplicate,
        Self::ShortSegment,
        Self::Cluster,
        Self::Overlap,
        Self::Cross,
    ];

    pub const fn key(self) -> &'static str {
        match self {
            Self::ShortEntity => "shortEntities",
            Self::Pseudonode => "pseudonodes",
            Self::AntiPseudonode => "antiPseudonodes",
            Self::Dangle => "dangles",
            Self::UndershootSegment => "undershootSegments",
            Self::Duplicate => "duplicates",
            Self::ShortSegment => "shortSegments",
            Self::Cluster => "clusters",
            Self::Overlap => "overlaps",
            Self::Cross => "crosses",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::ShortEntity => "Short Entities",
            Self::Pseudonode => "Pseudonodes",
            Self::AntiPseudonode => "Anti-Pseudonodes",
            Self::Dangle => "Dangles",
            Self::UndershootSegment => "Undershoot Segments",
            Self::Duplicate => "Duplicates",
            Self::ShortSegment => "Short Segments",
            Self::Cluster => "Clusters",
            Self::Overlap => "Overlaps",
            Self::Cross => "Crosses",
        }
    }

    pub const fn description(self) -> &'static str {
        match self {
            Self::ShortEntity => "Polyline shorter than short entity threshold",
            Self::Pseudonode => "Degree-2 node splitting two open polylines on same layer",
            Self::AntiPseudonode => "Endpoint touching another segment interior (T-junction)",
            Self::Dangle => "Free degree-1 terminal segment shorter than threshold",
            Self::UndershootSegment => "Free endpoint stopping short of a nearby segment",
            Self::Duplicate => "Duplicate polyline matching exact or reversed vertex order",
            Self::ShortSegment => "Internal segment shorter than short segment threshold",
            Self::Cluster => "Distinct nearby vertices within cluster merge radius",
            Self::Overlap => "Nearly collinear segments overlapping within proximity",
            Self::Cross => "Segments crossing without a shared topological node",
        }
    }
}

/// Visual location marker for a detected cleansing error.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ErrorMarker {
    pub kind: CleanErrorKind,
    pub position: Point2,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<Point2>,
    pub detail: String,
}

/// Error count summary across all 10 cleansing variables.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct CleanErrorSummary {
    pub short_entities: usize,
    pub pseudonodes: usize,
    pub anti_pseudonodes: usize,
    pub dangles: usize,
    pub undershoot_segments: usize,
    pub duplicates: usize,
    pub short_segments: usize,
    pub clusters: usize,
    pub overlaps: usize,
    pub crosses: usize,
}

impl CleanErrorSummary {
    pub const fn total(self) -> usize {
        self.short_entities
            + self.pseudonodes
            + self.anti_pseudonodes
            + self.dangles
            + self.undershoot_segments
            + self.duplicates
            + self.short_segments
            + self.clusters
            + self.overlaps
            + self.crosses
    }

    pub const fn is_clean(self) -> bool {
        self.total() == 0
    }

    pub const fn count_for(self, kind: CleanErrorKind) -> usize {
        match kind {
            CleanErrorKind::ShortEntity => self.short_entities,
            CleanErrorKind::Pseudonode => self.pseudonodes,
            CleanErrorKind::AntiPseudonode => self.anti_pseudonodes,
            CleanErrorKind::Dangle => self.dangles,
            CleanErrorKind::UndershootSegment => self.undershoot_segments,
            CleanErrorKind::Duplicate => self.duplicates,
            CleanErrorKind::ShortSegment => self.short_segments,
            CleanErrorKind::Cluster => self.clusters,
            CleanErrorKind::Overlap => self.overlaps,
            CleanErrorKind::Cross => self.crosses,
        }
    }

    pub fn add(&mut self, kind: CleanErrorKind, delta: usize) {
        match kind {
            CleanErrorKind::ShortEntity => self.short_entities = self.short_entities.saturating_add(delta),
            CleanErrorKind::Pseudonode => self.pseudonodes = self.pseudonodes.saturating_add(delta),
            CleanErrorKind::AntiPseudonode => self.anti_pseudonodes = self.anti_pseudonodes.saturating_add(delta),
            CleanErrorKind::Dangle => self.dangles = self.dangles.saturating_add(delta),
            CleanErrorKind::UndershootSegment => self.undershoot_segments = self.undershoot_segments.saturating_add(delta),
            CleanErrorKind::Duplicate => self.duplicates = self.duplicates.saturating_add(delta),
            CleanErrorKind::ShortSegment => self.short_segments = self.short_segments.saturating_add(delta),
            CleanErrorKind::Cluster => self.clusters = self.clusters.saturating_add(delta),
            CleanErrorKind::Overlap => self.overlaps = self.overlaps.saturating_add(delta),
            CleanErrorKind::Cross => self.crosses = self.crosses.saturating_add(delta),
        }
    }
}

/// One row of the 6-column diagnostic report table.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanVariableDiagnostic {
    pub variable: String,
    pub count: usize,
    pub threshold: String,
    pub status: String,
    pub sample_location: String,
    pub description: String,
}

/// Telemetry counters for an analyzed geometry set.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct CleanGeometryStats {
    pub entities: usize,
    pub vertices: usize,
    pub segments: usize,
    pub error_markers: usize,
}

/// Semantic tone for progress bar rendering.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ProgressTone {
    #[default]
    Idle,
    Running,
    CleanSuccess,
    RemainingWarnings,
    ValidationError,
}

/// Progress snapshot emitted during analysis and auto-clean loops.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct CleanProgress {
    pub percent: u8,
    pub iteration: usize,
    pub stage: String,
    pub remaining_errors: usize,
    pub tone: ProgressTone,
}

/// Complete output of a cleansing analysis or cleaning pass.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct CleanReport {
    pub summary: CleanErrorSummary,
    pub diagnostics: Vec<CleanVariableDiagnostic>,
    pub stats: CleanGeometryStats,
    pub markers: Vec<ErrorMarker>,
    pub iterations_run: usize,
    pub converged: bool,
    pub progress: CleanProgress,
}
