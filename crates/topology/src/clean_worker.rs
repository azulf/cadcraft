//! Spatial-hash geometry cleansing engine covering the 10 canonical variables.
//!
//! All detections and repairs operate cleanly on detached [`Polyline2`] records
//! without touching any CAD document or UI layer.

use std::collections::{BTreeMap, HashMap, HashSet};

use crate::types::{
    CleanErrorKind, CleanErrorSummary, CleanGeometryStats, CleanProgress, CleanReport, CleanVariableDiagnostic, CleaningConfig, ErrorMarker, Point2,
    Polyline2, ProgressTone, Segment2,
};
use crate::union_find::UnionFind;

/// Hard upper bound on grid cells inserted for a single segment to avoid blowup
/// when a coordinate spans millions of cell widths.
const MAX_CELLS_PER_SEG: i64 = 64;

/// Uniform spatial hash grid over segment bounding boxes.
struct SpatialGrid {
    cell_size: f64,
    cells: HashMap<(i64, i64), Vec<usize>>,
}

impl SpatialGrid {
    fn new(cell_size: f64) -> Self {
        let size = if cell_size.is_finite() && cell_size > 1e-4 { cell_size } else { 1.0 };
        Self { cell_size: size, cells: HashMap::new() }
    }

    fn cell_coord(&self, v: f64) -> i64 {
        let k = (v / self.cell_size).floor();
        if k.is_finite() { k.clamp(-9e15, 9e15) as i64 } else { 0 }
    }

    fn insert_bbox(&mut self, id: usize, bbox: (f64, f64, f64, f64), pad: f64) {
        let x0 = self.cell_coord(bbox.0 - pad);
        let y0 = self.cell_coord(bbox.1 - pad);
        let x1 = self.cell_coord(bbox.2 + pad);
        let y1 = self.cell_coord(bbox.3 + pad);
        let span_x = (x1 - x0).saturating_add(1);
        let span_y = (y1 - y0).saturating_add(1);
        if span_x > MAX_CELLS_PER_SEG || span_y > MAX_CELLS_PER_SEG {
            self.cells.entry((x0, y0)).or_default().push(id);
            self.cells.entry((x1, y1)).or_default().push(id);
            return;
        }
        for cx in x0..=x1 {
            for cy in y0..=y1 {
                self.cells.entry((cx, cy)).or_default().push(id);
            }
        }
    }

    fn query_bbox(&self, bbox: (f64, f64, f64, f64), pad: f64) -> Vec<usize> {
        let x0 = self.cell_coord(bbox.0 - pad);
        let y0 = self.cell_coord(bbox.1 - pad);
        let x1 = self.cell_coord(bbox.2 + pad);
        let y1 = self.cell_coord(bbox.3 + pad);
        let mut out = Vec::new();
        let span_x = (x1 - x0).saturating_add(1);
        let span_y = (y1 - y0).saturating_add(1);
        if span_x > MAX_CELLS_PER_SEG || span_y > MAX_CELLS_PER_SEG {
            for list in self.cells.values() {
                out.extend_from_slice(list);
            }
        } else {
            for cx in x0..=x1 {
                for cy in y0..=y1 {
                    if let Some(list) = self.cells.get(&(cx, cy)) {
                        out.extend_from_slice(list);
                    }
                }
            }
        }
        out.sort_unstable();
        out.dedup();
        out
    }
}

/// Flattened segment pointing back to its owning polyline and segment index.
#[derive(Clone, Copy, Debug)]
struct FlatSeg {
    poly_idx: usize,
    seg_idx: usize,
    seg: Segment2,
}

/// Reference to a vertex inside `polylines`.
#[derive(Clone, Copy, Debug)]
struct VertRef {
    poly_idx: usize,
    vert_idx: usize,
    pt: Point2,
}

/// Endpoint incidence record used by degree-1/degree-2 checks.
#[derive(Clone, Copy, Debug)]
struct EndpointRef {
    poly_idx: usize,
    at_start: bool,
    pt: Point2,
}

/// Pure-Rust spatial-hash geometry cleaner and analyzer.
pub struct HashCleanWorker;

impl HashCleanWorker {
    /// Analyze all enabled cleansing rules and build a 10-variable diagnostic report.
    pub fn analyze(polylines: &[Polyline2], config: &CleaningConfig) -> CleanReport {
        let cfg = config.sanitized();
        let stats_base = compute_stats(polylines, 0);
        let flat = flatten_segments(polylines);
        let grid = build_segment_grid(&flat, &cfg);
        let endpoint_map = build_endpoint_map(polylines, cfg.coincident_eps);
        let vertex_degree = build_vertex_degree_map(polylines, cfg.coincident_eps);

        let mut summary = CleanErrorSummary::default();
        let mut markers = Vec::new();

        if cfg.flags.short_entities {
            detect_short_entities(polylines, cfg.short_entity_threshold, &mut summary, &mut markers);
        }
        if cfg.flags.short_segments {
            detect_short_segments(polylines, cfg.short_segment_threshold, &mut summary, &mut markers);
        }
        if cfg.flags.clusters {
            detect_clusters(polylines, &cfg, &mut summary, &mut markers);
        }
        if cfg.flags.duplicates {
            detect_duplicates(polylines, cfg.coincident_eps, &mut summary, &mut markers);
        }
        if cfg.flags.crosses {
            detect_crosses(&flat, &grid, cfg.coincident_eps, &mut summary, &mut markers);
        }
        if cfg.flags.anti_pseudonodes {
            detect_anti_pseudonodes(&flat, &grid, &cfg, &mut summary, &mut markers);
        }
        if cfg.flags.overlaps {
            detect_overlaps(&flat, &grid, &cfg, &mut summary, &mut markers);
        }
        let undershoot_keys = if cfg.flags.undershoot_segments {
            detect_undershoots(
                polylines,
                &flat,
                &grid,
                &TopologyMaps { endpoints: &endpoint_map, degrees: &vertex_degree },
                &cfg,
                &mut summary,
                &mut markers,
            )
        } else {
            HashSet::new()
        };
        if cfg.flags.dangles {
            detect_dangles(
                polylines,
                &TopologyMaps { endpoints: &endpoint_map, degrees: &vertex_degree },
                &undershoot_keys,
                &cfg,
                &mut summary,
                &mut markers,
            );
        }
        if cfg.flags.pseudonodes {
            detect_pseudonodes(
                polylines,
                &TopologyMaps { endpoints: &endpoint_map, degrees: &vertex_degree },
                &mut summary,
                &mut markers,
            );
        }

        let diagnostics = detailed_diagnostics(&summary, &markers, &cfg);
        let total = summary.total();
        let stats = CleanGeometryStats { error_markers: markers.len(), ..stats_base };
        let tone = if total == 0 { ProgressTone::CleanSuccess } else { ProgressTone::RemainingWarnings };
        let stage = if total == 0 { "Clean — 0 errors detected".into() } else { format!("Analysis found {total} error(s)") };

        CleanReport {
            summary,
            diagnostics,
            stats,
            markers,
            iterations_run: 0,
            converged: total == 0,
            progress: CleanProgress { percent: 100, iteration: 0, stage, remaining_errors: total, tone },
        }
    }

    /// Execute one deterministic cleansing pass across all enabled rules.
    /// Returns the updated polylines and the total count of repairs performed.
    pub fn clean_once(mut polylines: Vec<Polyline2>, config: &CleaningConfig) -> (Vec<Polyline2>, usize) {
        let cfg = config.sanitized();
        let mut changes = 0usize;

        if cfg.flags.short_segments {
            changes = changes.saturating_add(fix_short_segments(&mut polylines, cfg.short_segment_threshold));
        }
        if cfg.flags.short_entities {
            changes = changes.saturating_add(fix_short_entities(&mut polylines, cfg.short_entity_threshold));
        }
        if cfg.flags.clusters {
            changes = changes.saturating_add(fix_clusters(&mut polylines, &cfg));
        }
        if cfg.flags.duplicates {
            changes = changes.saturating_add(fix_duplicates(&mut polylines, cfg.coincident_eps));
        }
        if cfg.flags.crosses {
            changes = changes.saturating_add(fix_crosses(&mut polylines, &cfg));
        }
        if cfg.flags.anti_pseudonodes {
            changes = changes.saturating_add(fix_anti_pseudonodes(&mut polylines, &cfg));
        }
        if cfg.flags.overlaps {
            changes = changes.saturating_add(fix_overlaps(&mut polylines, &cfg));
        }
        if cfg.flags.undershoot_segments {
            changes = changes.saturating_add(fix_undershoots(&mut polylines, &cfg));
        }
        changes = changes.saturating_add(split_at_branch_nodes(&mut polylines, cfg.coincident_eps));
        if cfg.flags.dangles {
            changes = changes.saturating_add(fix_dangles(&mut polylines, &cfg));
        }
        if cfg.flags.pseudonodes {
            changes = changes.saturating_add(fix_pseudonodes(&mut polylines, cfg.coincident_eps));
        }
        if cfg.flags.duplicates {
            changes = changes.saturating_add(fix_duplicates(&mut polylines, cfg.coincident_eps));
        }
        if cfg.flags.short_entities {
            changes = changes.saturating_add(fix_short_entities(&mut polylines, cfg.short_entity_threshold));
        }

        (polylines, changes)
    }

    /// Count degree-1 open boundary endpoints across all polylines.
    pub fn count_open_boundary_endpoints(polylines: &[Polyline2], coincident_eps: f64) -> usize {
        let degrees = build_vertex_degree_map(polylines, coincident_eps);
        degrees.values().filter(|&&deg| deg == 1).count()
    }
}

fn build_vertex_degree_map(polylines: &[Polyline2], eps: f64) -> BTreeMap<(i64, i64), usize> {
    let mut degrees: BTreeMap<(i64, i64), usize> = BTreeMap::new();
    for pl in polylines {
        for seg in pl.segments() {
            if seg.length() <= 0.0 {
                continue;
            }
            *degrees.entry(seg.a.quantized(eps)).or_default() += 1;
            *degrees.entry(seg.b.quantized(eps)).or_default() += 1;
        }
    }
    degrees
}

fn compute_stats(polylines: &[Polyline2], error_markers: usize) -> CleanGeometryStats {
    let mut vertices = 0usize;
    let mut segments = 0usize;
    for pl in polylines {
        vertices = vertices.saturating_add(pl.vertices.len());
        segments = segments.saturating_add(pl.segments().len());
    }
    CleanGeometryStats { entities: polylines.len(), vertices, segments, error_markers }
}

fn flatten_segments(polylines: &[Polyline2]) -> Vec<FlatSeg> {
    let mut out = Vec::new();
    for (poly_idx, pl) in polylines.iter().enumerate() {
        for (seg_idx, seg) in pl.segments().into_iter().enumerate() {
            if seg.length() > 0.0 {
                out.push(FlatSeg { poly_idx, seg_idx, seg });
            }
        }
    }
    out
}

fn cell_size_for(flat: &[FlatSeg], cfg: &CleaningConfig) -> f64 {
    let mut min_span = cfg
        .cluster_threshold
        .max(cfg.undershoot_threshold)
        .max(cfg.overlap_proximity_threshold)
        .max(cfg.anti_pseudonode_tolerance)
        .max(0.05);
    if !flat.is_empty() {
        let total_len: f64 = flat.iter().map(|f| f.seg.length()).sum();
        let avg = total_len / flat.len() as f64;
        if avg.is_finite() && avg > min_span {
            min_span = avg.min(min_span * 100.0);
        }
    }
    min_span
}

fn build_segment_grid(flat: &[FlatSeg], cfg: &CleaningConfig) -> SpatialGrid {
    let pad = cfg.undershoot_threshold.max(cfg.overlap_proximity_threshold).max(cfg.anti_pseudonode_tolerance).max(cfg.coincident_eps);
    let mut grid = SpatialGrid::new(cell_size_for(flat, cfg));
    for (idx, fs) in flat.iter().enumerate() {
        grid.insert_bbox(idx, fs.seg.bbox(), pad);
    }
    grid
}

fn build_endpoint_map(polylines: &[Polyline2], eps: f64) -> BTreeMap<(i64, i64), Vec<EndpointRef>> {
    let mut map: BTreeMap<(i64, i64), Vec<EndpointRef>> = BTreeMap::new();
    for (poly_idx, pl) in polylines.iter().enumerate() {
        if pl.closed || pl.vertices.len() < 2 {
            continue;
        }
        if let Some(&start) = pl.vertices.first() {
            map.entry(start.quantized(eps)).or_default().push(EndpointRef { poly_idx, at_start: true, pt: start });
        }
        if let Some(&end) = pl.vertices.last() {
            map.entry(end.quantized(eps)).or_default().push(EndpointRef { poly_idx, at_start: false, pt: end });
        }
    }
    map
}

fn detailed_diagnostics(summary: &CleanErrorSummary, markers: &[ErrorMarker], cfg: &CleaningConfig) -> Vec<CleanVariableDiagnostic> {
    CleanErrorKind::ALL
        .into_iter()
        .map(|kind| {
            let count = summary.count_for(kind);
            let status = if !cfg.flags.is_enabled(kind) {
                "Skipped"
            } else if count == 0 {
                "OK"
            } else {
                "Error"
            };
            let sample_location = markers
                .iter()
                .find(|m| m.kind == kind)
                .map_or_else(|| "-".into(), |m| format!("{:.3}, {:.3}", m.position.x, m.position.y));
            CleanVariableDiagnostic {
                variable: kind.key().into(),
                count,
                threshold: cfg.threshold_display(kind),
                status: status.into(),
                sample_location,
                description: kind.description().into(),
            }
        })
        .collect()
}

// ---------------------------------------------------------------------------
// 1. Short entities
// ---------------------------------------------------------------------------

fn is_short_entity(pl: &Polyline2, threshold: f64) -> bool {
    if pl.vertices.len() < 2 {
        return true;
    }
    if pl.closed && pl.vertices.len() < 3 {
        return true;
    }
    pl.total_length() < threshold
}

fn detect_short_entities(polylines: &[Polyline2], threshold: f64, summary: &mut CleanErrorSummary, markers: &mut Vec<ErrorMarker>) {
    for pl in polylines {
        if is_short_entity(pl, threshold) {
            let pos = pl.vertices.first().copied().unwrap_or_default();
            let end = pl.vertices.last().copied().filter(|p| p.dist(pos) > 0.0);
            summary.add(CleanErrorKind::ShortEntity, 1);
            markers.push(ErrorMarker {
                kind: CleanErrorKind::ShortEntity,
                position: pos,
                end,
                detail: format!("length {:.4} < {:.4}", pl.total_length(), threshold),
            });
        }
    }
}

fn fix_short_entities(polylines: &mut Vec<Polyline2>, threshold: f64) -> usize {
    let before = polylines.len();
    polylines.retain(|pl| !is_short_entity(pl, threshold));
    before.saturating_sub(polylines.len())
}

// ---------------------------------------------------------------------------
// 2. Short segments
// ---------------------------------------------------------------------------

fn detect_short_segments(polylines: &[Polyline2], threshold: f64, summary: &mut CleanErrorSummary, markers: &mut Vec<ErrorMarker>) {
    for pl in polylines {
        if pl.vertices.len() < 3 && !pl.closed {
            continue;
        }
        for seg in pl.segments() {
            let len = seg.length();
            if len > 0.0 && len < threshold {
                summary.add(CleanErrorKind::ShortSegment, 1);
                markers.push(ErrorMarker {
                    kind: CleanErrorKind::ShortSegment,
                    position: seg.a,
                    end: Some(seg.b),
                    detail: format!("segment {:.4} < {:.4}", len, threshold),
                });
            }
        }
    }
}

fn fix_short_segments(polylines: &mut [Polyline2], threshold: f64) -> usize {
    let mut removed = 0usize;
    for pl in polylines {
        if pl.vertices.len() < 3 && !pl.closed {
            continue;
        }
        let mut next: Vec<Point2> = Vec::with_capacity(pl.vertices.len());
        for &pt in &pl.vertices {
            if let Some(&prev) = next.last()
                && prev.dist(pt) < threshold
            {
                removed = removed.saturating_add(1);
                continue;
            }
            next.push(pt);
        }
        if pl.closed
            && next.len() > 2
            && let (Some(&first), Some(&last)) = (next.first(), next.last())
            && first.dist(last) < threshold
        {
            next.pop();
            removed = removed.saturating_add(1);
        }
        pl.vertices = next;
    }
    removed
}

// ---------------------------------------------------------------------------
// 3. Clusters (Union-Find)
// ---------------------------------------------------------------------------

struct ClusterGroup {
    centroid: Point2,
    refs: Vec<VertRef>,
}

fn compute_clusters(polylines: &[Polyline2], cfg: &CleaningConfig) -> Vec<ClusterGroup> {
    let mut uniq_pts: Vec<Point2> = Vec::new();
    let mut key_to_idx: HashMap<(i64, i64), usize> = HashMap::new();
    let mut refs: Vec<(usize, VertRef)> = Vec::new();

    for (poly_idx, pl) in polylines.iter().enumerate() {
        for (vert_idx, &pt) in pl.vertices.iter().enumerate() {
            let key = pt.quantized(cfg.coincident_eps);
            let id = match key_to_idx.get(&key) {
                Some(&existing) => existing,
                None => {
                    let next = uniq_pts.len();
                    uniq_pts.push(pt);
                    key_to_idx.insert(key, next);
                    next
                }
            };
            refs.push((id, VertRef { poly_idx, vert_idx, pt }));
        }
    }

    if uniq_pts.len() < 2 {
        return Vec::new();
    }

    let r = cfg.cluster_threshold;
    let mut grid = SpatialGrid::new(r.max(0.05));
    for (i, p) in uniq_pts.iter().enumerate() {
        grid.insert_bbox(i, (p.x, p.y, p.x, p.y), r);
    }

    let mut uf = UnionFind::new(uniq_pts.len());
    for (i, &p) in uniq_pts.iter().enumerate() {
        for j in grid.query_bbox((p.x, p.y, p.x, p.y), r) {
            if j <= i {
                continue;
            }
            if let Some(&q) = uniq_pts.get(j)
                && p.dist(q) <= r
            {
                uf.union(i, j);
            }
        }
    }

    let mut root_refs: HashMap<usize, Vec<VertRef>> = HashMap::new();
    let mut root_uniq_count: HashMap<usize, usize> = HashMap::new();
    for i in 0..uniq_pts.len() {
        *root_uniq_count.entry(uf.find(i)).or_default() += 1;
    }
    for (id, vref) in refs {
        let root = uf.find(id);
        if root_uniq_count.get(&root).copied().unwrap_or(0) >= 2 {
            root_refs.entry(root).or_default().push(vref);
        }
    }

    let mut groups: Vec<ClusterGroup> = root_refs
        .into_values()
        .map(|grefs| {
            let n = grefs.len().max(1) as f64;
            let sx: f64 = grefs.iter().map(|v| v.pt.x).sum();
            let sy: f64 = grefs.iter().map(|v| v.pt.y).sum();
            ClusterGroup { centroid: Point2::new(sx / n, sy / n), refs: grefs }
        })
        .collect();
    groups.sort_by(|a, b| a.centroid.x.total_cmp(&b.centroid.x).then_with(|| a.centroid.y.total_cmp(&b.centroid.y)));
    groups
}

fn detect_clusters(polylines: &[Polyline2], cfg: &CleaningConfig, summary: &mut CleanErrorSummary, markers: &mut Vec<ErrorMarker>) {
    for group in compute_clusters(polylines, cfg) {
        summary.add(CleanErrorKind::Cluster, 1);
        markers.push(ErrorMarker {
            kind: CleanErrorKind::Cluster,
            position: group.centroid,
            end: None,
            detail: format!("{} vertices within {:.3} m", group.refs.len(), cfg.cluster_threshold),
        });
    }
}

fn fix_clusters(polylines: &mut [Polyline2], cfg: &CleaningConfig) -> usize {
    let groups = compute_clusters(polylines, cfg);
    let mut snapped = 0usize;
    for group in groups {
        for vref in group.refs {
            if let Some(pt) = polylines.get_mut(vref.poly_idx).and_then(|pl| pl.vertices.get_mut(vref.vert_idx))
                && pt.dist(group.centroid) > cfg.coincident_eps * 0.5
            {
                *pt = group.centroid;
                snapped = snapped.saturating_add(1);
            }
        }
    }
    snapped
}

// ---------------------------------------------------------------------------
// 4. Duplicates (exact / reversed, rotation-invariant for closed rings)
// ---------------------------------------------------------------------------

fn canonical_poly_key(pl: &Polyline2, eps: f64) -> (String, bool, Vec<(i64, i64)>) {
    let mut fwd: Vec<(i64, i64)> = pl.vertices.iter().map(|p| p.quantized(eps)).collect();
    if pl.closed && fwd.len() > 2 && fwd.first() == fwd.last() {
        fwd.pop();
    }
    let mut rev = fwd.clone();
    rev.reverse();

    if pl.closed && !fwd.is_empty() {
        let rotate_min = |mut seq: Vec<(i64, i64)>| {
            if let Some((min_i, _)) = seq.iter().enumerate().min_by_key(|&(_, k)| k) {
                seq.rotate_left(min_i);
            }
            seq
        };
        let rf = rotate_min(fwd);
        let rr = rotate_min(rev);
        return (pl.layer.to_ascii_lowercase(), true, rf.min(rr));
    }

    (pl.layer.to_ascii_lowercase(), pl.closed, fwd.min(rev))
}

fn detect_duplicates(polylines: &[Polyline2], eps: f64, summary: &mut CleanErrorSummary, markers: &mut Vec<ErrorMarker>) {
    let mut seen: HashSet<(String, bool, Vec<(i64, i64)>)> = HashSet::new();
    for pl in polylines {
        if pl.vertices.len() < 2 {
            continue;
        }
        let key = canonical_poly_key(pl, eps);
        if !seen.insert(key) {
            let pos = pl.vertices.first().copied().unwrap_or_default();
            let end = pl.vertices.last().copied().filter(|p| p.dist(pos) > 0.0);
            summary.add(CleanErrorKind::Duplicate, 1);
            markers.push(ErrorMarker { kind: CleanErrorKind::Duplicate, position: pos, end, detail: format!("duplicate on layer {}", pl.layer) });
        }
    }
}

fn fix_duplicates(polylines: &mut Vec<Polyline2>, eps: f64) -> usize {
    let mut seen: HashSet<(String, bool, Vec<(i64, i64)>)> = HashSet::new();
    let before = polylines.len();
    polylines.retain(|pl| {
        if pl.vertices.len() < 2 {
            return true;
        }
        seen.insert(canonical_poly_key(pl, eps))
    });
    before.saturating_sub(polylines.len())
}

// ---------------------------------------------------------------------------
// 5. Crosses (proper interior intersections)
// ---------------------------------------------------------------------------

fn proper_intersection(a: Segment2, b: Segment2, eps: f64) -> Option<(Point2, f64, f64)> {
    let r = (a.b.x - a.a.x, a.b.y - a.a.y);
    let s = (b.b.x - b.a.x, b.b.y - b.a.y);
    let denom = r.0 * s.1 - r.1 * s.0;
    let scale = a.length() * b.length();
    if scale <= eps * eps || denom.abs() <= scale * 1e-8 {
        return None;
    }
    let qp = (b.a.x - a.a.x, b.a.y - a.a.y);
    let t = (qp.0 * s.1 - qp.1 * s.0) / denom;
    let u = (qp.0 * r.1 - qp.1 * r.0) / denom;
    let ta_eps = (eps / a.length().max(eps)).min(0.49);
    let ub_eps = (eps / b.length().max(eps)).min(0.49);
    if t > ta_eps && t < 1.0 - ta_eps && u > ub_eps && u < 1.0 - ub_eps {
        Some((Point2::new(a.a.x + t * r.0, a.a.y + t * r.1), t, u))
    } else {
        None
    }
}

fn find_crossings(flat: &[FlatSeg], grid: &SpatialGrid, eps: f64) -> Vec<(usize, usize, Point2, f64, f64)> {
    let mut hits = Vec::new();
    for (i, fs_a) in flat.iter().enumerate() {
        for j in grid.query_bbox(fs_a.seg.bbox(), eps) {
            if j <= i {
                continue;
            }
            let Some(fs_b) = flat.get(j) else { continue };
            if fs_a.poly_idx == fs_b.poly_idx && (fs_a.seg_idx.abs_diff(fs_b.seg_idx) <= 1) {
                continue;
            }
            if let Some((pt, t, u)) = proper_intersection(fs_a.seg, fs_b.seg, eps) {
                hits.push((i, j, pt, t, u));
            }
        }
    }
    hits
}

fn detect_crosses(flat: &[FlatSeg], grid: &SpatialGrid, eps: f64, summary: &mut CleanErrorSummary, markers: &mut Vec<ErrorMarker>) {
    for (_, _, pt, _, _) in find_crossings(flat, grid, eps) {
        summary.add(CleanErrorKind::Cross, 1);
        markers.push(ErrorMarker { kind: CleanErrorKind::Cross, position: pt, end: None, detail: "proper segment crossing".into() });
    }
}

fn fix_crosses(polylines: &mut Vec<Polyline2>, cfg: &CleaningConfig) -> usize {
    let flat = flatten_segments(polylines);
    let grid = build_segment_grid(&flat, cfg);
    let hits = find_crossings(&flat, &grid, cfg.coincident_eps);
    if hits.is_empty() {
        return 0;
    }
    let mut splits: HashMap<(usize, usize), Vec<(f64, Point2)>> = HashMap::new();
    for (i, j, pt, t, u) in &hits {
        if let Some(fs_a) = flat.get(*i) {
            splits.entry((fs_a.poly_idx, fs_a.seg_idx)).or_default().push((*t, *pt));
        }
        if let Some(fs_b) = flat.get(*j) {
            splits.entry((fs_b.poly_idx, fs_b.seg_idx)).or_default().push((*u, *pt));
        }
    }
    split_polylines_at_points(polylines, &splits, cfg.coincident_eps).max(hits.len())
}

fn push_piece(out: &mut Vec<Polyline2>, next_id: &mut u64, layer: &str, verts: Vec<Point2>, closed: bool, eps: f64) {
    let pl = Polyline2::new(*next_id, layer, verts, closed);
    if !pl.is_empty_or_degenerate() && pl.total_length() > eps {
        out.push(pl);
        *next_id = next_id.saturating_add(1);
    }
}

fn build_augmented_vertices(
    poly_idx: usize,
    pl: &Polyline2,
    splits: &HashMap<(usize, usize), Vec<(f64, Point2)>>,
    eps: f64,
) -> (Vec<Point2>, Vec<usize>) {
    let segs = pl.segments();
    let mut verts: Vec<Point2> = Vec::with_capacity(pl.vertices.len() + 4);
    let mut split_indices: Vec<usize> = Vec::new();
    if let Some(&first) = pl.vertices.first() {
        verts.push(first);
    }
    for (seg_idx, seg) in segs.iter().enumerate() {
        if let Some(list) = splits.get(&(poly_idx, seg_idx)) {
            let mut sorted = list.clone();
            sorted.sort_by(|a, b| a.0.total_cmp(&b.0));
            for (_, pt) in sorted {
                if verts.last().is_none_or(|last| last.dist(pt) > eps) && pt.dist(seg.b) > eps {
                    split_indices.push(verts.len());
                    verts.push(pt);
                }
            }
        }
        if seg_idx + 1 < pl.vertices.len()
            && let Some(&end) = pl.vertices.get(seg_idx + 1)
            && verts.last().is_none_or(|last| last.dist(end) > eps)
        {
            verts.push(end);
        }
    }
    (verts, split_indices)
}

fn emit_split_open(out: &mut Vec<Polyline2>, next_id: &mut u64, layer: &str, verts: &[Point2], split_indices: &[usize], eps: f64) {
    let last = verts.len().saturating_sub(1);
    let mut start = 0usize;
    for &idx in split_indices {
        if idx > start && idx < last {
            push_piece(out, next_id, layer, verts[start..=idx].to_vec(), false, eps);
            start = idx;
        }
    }
    push_piece(out, next_id, layer, verts[start..].to_vec(), false, eps);
}

fn emit_split_closed(out: &mut Vec<Polyline2>, next_id: &mut u64, layer: &str, verts: &[Point2], split_indices: &[usize], eps: f64) {
    let mut ring = verts.to_vec();
    if ring.len() > 2
        && let (Some(&f), Some(&l)) = (ring.first(), ring.last())
        && f.dist(l) <= eps
    {
        ring.pop();
    }
    let n = ring.len();
    let mut cuts: Vec<usize> = split_indices.iter().copied().filter(|&i| i < n).collect();
    cuts.sort_unstable();
    cuts.dedup();

    match cuts.as_slice() {
        [] => push_piece(out, next_id, layer, ring, true, eps),
        [s0] => {
            ring.rotate_left(*s0);
            push_piece(out, next_id, layer, ring, true, eps);
        }
        _ => {
            for pos in 0..cuts.len() {
                let s = cuts.get(pos).copied().unwrap_or(0);
                let e = cuts.get((pos + 1) % cuts.len()).copied().unwrap_or(0);
                let mut piece = Vec::new();
                let mut i = s;
                piece.push(ring.get(i).copied().unwrap_or_default());
                while i != e {
                    i = (i + 1) % n;
                    piece.push(ring.get(i).copied().unwrap_or_default());
                }
                push_piece(out, next_id, layer, piece, false, eps);
            }
        }
    }
}

/// Split polylines into separate `Polyline2` entities at the specified segment split points.
fn split_polylines_at_points(polylines: &mut Vec<Polyline2>, splits: &HashMap<(usize, usize), Vec<(f64, Point2)>>, eps: f64) -> usize {
    let mut next_id = polylines.iter().map(|p| p.id).max().unwrap_or(0).saturating_add(1);
    let mut out: Vec<Polyline2> = Vec::with_capacity(polylines.len() + splits.len());
    let mut split_count = 0usize;

    for (poly_idx, pl) in polylines.iter().enumerate() {
        let touched = (0..pl.segments().len()).any(|s| splits.contains_key(&(poly_idx, s)));
        if !touched {
            out.push(pl.clone());
            continue;
        }
        let (verts, split_indices) = build_augmented_vertices(poly_idx, pl, splits, eps);
        if split_indices.is_empty() {
            out.push(pl.clone());
            continue;
        }
        split_count = split_count.saturating_add(split_indices.len());
        if pl.closed {
            emit_split_closed(&mut out, &mut next_id, &pl.layer, &verts, &split_indices, eps);
        } else {
            emit_split_open(&mut out, &mut next_id, &pl.layer, &verts, &split_indices, eps);
        }
    }

    if split_count > 0 {
        *polylines = out;
    }
    split_count
}

/// Split any polyline passing through a topological branch vertex (`degree >= 3`)
/// into separate entities meeting at that node.
fn split_at_branch_nodes(polylines: &mut Vec<Polyline2>, eps: f64) -> usize {
    let degrees = build_vertex_degree_map(polylines, eps);
    let mut next_id = polylines.iter().map(|p| p.id).max().unwrap_or(0).saturating_add(1);
    let mut out: Vec<Polyline2> = Vec::with_capacity(polylines.len());
    let mut changes = 0usize;

    for pl in polylines.iter() {
        let n = pl.vertices.len();
        if n < 3 {
            out.push(pl.clone());
            continue;
        }
        let is_branch = |p: Point2| degrees.get(&p.quantized(eps)).copied().unwrap_or(0) >= 3;
        if pl.closed {
            let cuts: Vec<usize> = pl.vertices.iter().enumerate().filter(|&(_, &p)| is_branch(p)).map(|(i, _)| i).collect();
            if cuts.len() >= 2 {
                emit_split_closed(&mut out, &mut next_id, &pl.layer, &pl.vertices, &cuts, eps);
                changes = changes.saturating_add(cuts.len());
            } else {
                out.push(pl.clone());
            }
        } else {
            let cuts: Vec<usize> = (1..n - 1).filter(|&i| pl.vertices.get(i).is_some_and(|&p| is_branch(p))).collect();
            if !cuts.is_empty() {
                emit_split_open(&mut out, &mut next_id, &pl.layer, &pl.vertices, &cuts, eps);
                changes = changes.saturating_add(cuts.len());
            } else {
                out.push(pl.clone());
            }
        }
    }

    if changes > 0 {
        *polylines = out;
    }
    changes
}

// ---------------------------------------------------------------------------
// 6. Anti-pseudonodes (T-junction: endpoint lying on another segment interior)
// ---------------------------------------------------------------------------

struct TJunction {
    host_flat_idx: usize,
    t: f64,
    pt: Point2,
}

fn find_anti_pseudonodes(flat: &[FlatSeg], grid: &SpatialGrid, cfg: &CleaningConfig) -> Vec<TJunction> {
    let tol = cfg.anti_pseudonode_tolerance;
    let eps = cfg.coincident_eps;
    let mut seen: HashSet<(usize, usize, (i64, i64))> = HashSet::new();
    let mut out = Vec::new();

    for (i, fs) in flat.iter().enumerate() {
        for end_pt in [fs.seg.a, fs.seg.b] {
            for j in grid.query_bbox((end_pt.x, end_pt.y, end_pt.x, end_pt.y), tol) {
                if j == i {
                    continue;
                }
                let Some(host) = flat.get(j) else { continue };
                let (dist, t) = host.seg.point_distance_and_t(end_pt);
                if dist > tol {
                    continue;
                }
                if end_pt.dist(host.seg.a) <= tol.max(eps) || end_pt.dist(host.seg.b) <= tol.max(eps) {
                    continue;
                }
                let proj = host.seg.a.lerp(host.seg.b, t);
                let key = (host.poly_idx, host.seg_idx, proj.quantized(tol.max(eps)));
                if seen.insert(key) {
                    out.push(TJunction { host_flat_idx: j, t, pt: proj });
                }
            }
        }
    }
    out
}

fn detect_anti_pseudonodes(flat: &[FlatSeg], grid: &SpatialGrid, cfg: &CleaningConfig, summary: &mut CleanErrorSummary, markers: &mut Vec<ErrorMarker>) {
    for tj in find_anti_pseudonodes(flat, grid, cfg) {
        summary.add(CleanErrorKind::AntiPseudonode, 1);
        markers.push(ErrorMarker { kind: CleanErrorKind::AntiPseudonode, position: tj.pt, end: None, detail: "T-junction without host vertex".into() });
    }
}

fn fix_anti_pseudonodes(polylines: &mut Vec<Polyline2>, cfg: &CleaningConfig) -> usize {
    let flat = flatten_segments(polylines);
    let grid = build_segment_grid(&flat, cfg);
    let hits = find_anti_pseudonodes(&flat, &grid, cfg);
    if hits.is_empty() {
        return 0;
    }
    let mut splits: HashMap<(usize, usize), Vec<(f64, Point2)>> = HashMap::new();
    for tj in &hits {
        if let Some(host) = flat.get(tj.host_flat_idx) {
            splits.entry((host.poly_idx, host.seg_idx)).or_default().push((tj.t, tj.pt));
        }
    }
    split_polylines_at_points(polylines, &splits, cfg.coincident_eps).max(hits.len())
}

// ---------------------------------------------------------------------------
// 7. Overlaps (nearly collinear segments with overlapping 1D spans)
// ---------------------------------------------------------------------------

struct OverlapHit {
    a_idx: usize,
    b_idx: usize,
    start: Point2,
    end: Point2,
}

fn overlap_between(a: Segment2, b: Segment2, prox: f64, eps: f64) -> Option<(Point2, Point2)> {
    let la = a.length();
    let lb = b.length();
    if la <= eps || lb <= eps {
        return None;
    }
    let ua = ((a.b.x - a.a.x) / la, (a.b.y - a.a.y) / la);
    let ub = ((b.b.x - b.a.x) / lb, (b.b.y - b.a.y) / lb);
    let cross = (ua.0 * ub.1 - ua.1 * ub.0).abs();
    if cross > 0.025 {
        return None;
    }
    let proj_b1 = (b.a.x - a.a.x) * ua.0 + (b.a.y - a.a.y) * ua.1;
    let proj_b2 = (b.b.x - a.a.x) * ua.0 + (b.b.y - a.a.y) * ua.1;
    let perp_b1 = ((b.a.x - a.a.x) * ua.1 - (b.a.y - a.a.y) * ua.0).abs();
    let perp_b2 = ((b.b.x - a.a.x) * ua.1 - (b.b.y - a.a.y) * ua.0).abs();
    if perp_b1.max(perp_b2) > prox {
        return None;
    }
    let lo = proj_b1.min(proj_b2).max(0.0);
    let hi = proj_b1.max(proj_b2).min(la);
    if hi - lo <= eps * 2.0 {
        return None;
    }
    Some((Point2::new(a.a.x + ua.0 * lo, a.a.y + ua.1 * lo), Point2::new(a.a.x + ua.0 * hi, a.a.y + ua.1 * hi)))
}

fn find_overlaps(flat: &[FlatSeg], grid: &SpatialGrid, cfg: &CleaningConfig) -> Vec<OverlapHit> {
    let mut hits = Vec::new();
    for (i, fs_a) in flat.iter().enumerate() {
        for j in grid.query_bbox(fs_a.seg.bbox(), cfg.overlap_proximity_threshold) {
            if j <= i {
                continue;
            }
            let Some(fs_b) = flat.get(j) else { continue };
            if fs_a.poly_idx == fs_b.poly_idx && fs_a.seg_idx == fs_b.seg_idx {
                continue;
            }
            if let Some((start, end)) = overlap_between(fs_a.seg, fs_b.seg, cfg.overlap_proximity_threshold, cfg.coincident_eps) {
                hits.push(OverlapHit { a_idx: i, b_idx: j, start, end });
            }
        }
    }
    hits
}

fn detect_overlaps(flat: &[FlatSeg], grid: &SpatialGrid, cfg: &CleaningConfig, summary: &mut CleanErrorSummary, markers: &mut Vec<ErrorMarker>) {
    for hit in find_overlaps(flat, grid, cfg) {
        summary.add(CleanErrorKind::Overlap, 1);
        markers.push(ErrorMarker {
            kind: CleanErrorKind::Overlap,
            position: hit.start,
            end: Some(hit.end),
            detail: format!("overlap length {:.4} m", hit.start.dist(hit.end)),
        });
    }
}

fn fix_overlaps(polylines: &mut Vec<Polyline2>, cfg: &CleaningConfig) -> usize {
    let flat = flatten_segments(polylines);
    let grid = build_segment_grid(&flat, cfg);
    let hits = find_overlaps(&flat, &grid, cfg);
    if hits.is_empty() {
        return 0;
    }

    let mut split_pts: HashMap<(usize, usize), Vec<(f64, Point2)>> = HashMap::new();
    for hit in &hits {
        if let Some(fs_a) = flat.get(hit.a_idx) {
            for p in [hit.start, hit.end] {
                let (_, t) = fs_a.seg.point_distance_and_t(p);
                if t > 1e-6 && t < 1.0 - 1e-6 {
                    split_pts.entry((fs_a.poly_idx, fs_a.seg_idx)).or_default().push((t, fs_a.seg.a.lerp(fs_a.seg.b, t)));
                }
            }
        }
        if let Some(fs_b) = flat.get(hit.b_idx) {
            for p in [hit.start, hit.end] {
                let (_, t) = fs_b.seg.point_distance_and_t(p);
                if t > 1e-6 && t < 1.0 - 1e-6 {
                    split_pts.entry((fs_b.poly_idx, fs_b.seg_idx)).or_default().push((t, fs_b.seg.a.lerp(fs_b.seg.b, t)));
                }
            }
        }
    }

    let mut next_id = polylines.iter().map(|p| p.id).max().unwrap_or(0).saturating_add(1);
    let mut out: Vec<Polyline2> = Vec::new();
    let mut seen_segs: HashSet<(String, (i64, i64), (i64, i64))> = HashSet::new();
    let mut removed = 0usize;

    let touched_polys: HashSet<usize> = hits
        .iter()
        .flat_map(|h| [flat.get(h.a_idx).map(|f| f.poly_idx), flat.get(h.b_idx).map(|f| f.poly_idx)])
        .flatten()
        .collect();

    for (poly_idx, pl) in polylines.iter().enumerate() {
        if !touched_polys.contains(&poly_idx) {
            out.push(pl.clone());
            continue;
        }
        for (seg_idx, seg) in pl.segments().into_iter().enumerate() {
            let mut pts = vec![seg.a, seg.b];
            if let Some(extra) = split_pts.get(&(poly_idx, seg_idx)) {
                let mut sorted = extra.clone();
                sorted.sort_by(|a, b| a.0.total_cmp(&b.0));
                pts.truncate(1);
                for (_, p) in sorted {
                    if pts.last().is_none_or(|last| last.dist(p) > cfg.coincident_eps) {
                        pts.push(p);
                    }
                }
                if pts.last().is_none_or(|last| last.dist(seg.b) > cfg.coincident_eps) {
                    pts.push(seg.b);
                }
            }
            for pair in pts.windows(2) {
                if let [p1, p2] = pair
                    && p1.dist(*p2) > cfg.coincident_eps
                {
                    let k1 = p1.quantized(cfg.overlap_proximity_threshold.max(cfg.coincident_eps));
                    let k2 = p2.quantized(cfg.overlap_proximity_threshold.max(cfg.coincident_eps));
                    let key = (pl.layer.to_ascii_lowercase(), k1.min(k2), k1.max(k2));
                    if seen_segs.insert(key) {
                        out.push(Polyline2::new(next_id, pl.layer.clone(), vec![*p1, *p2], false));
                        next_id = next_id.saturating_add(1);
                    } else {
                        removed = removed.saturating_add(1);
                    }
                }
            }
        }
    }

    *polylines = out;
    removed.max(hits.len())
}

// ---------------------------------------------------------------------------
// 8. Undershoot segments
// ---------------------------------------------------------------------------

/// Shared endpoint incidence and true vertex degree maps.
struct TopologyMaps<'a> {
    endpoints: &'a BTreeMap<(i64, i64), Vec<EndpointRef>>,
    degrees: &'a BTreeMap<(i64, i64), usize>,
}

struct UndershootHit {
    end_ref: EndpointRef,
    host_flat_idx: usize,
    target: Point2,
    host_t: f64,
    key: (i64, i64),
}

fn find_undershoots(
    polylines: &[Polyline2],
    flat: &[FlatSeg],
    grid: &SpatialGrid,
    maps: &TopologyMaps<'_>,
    cfg: &CleaningConfig,
) -> Vec<UndershootHit> {
    let max_gap = cfg.undershoot_threshold;
    let min_gap = cfg.anti_pseudonode_tolerance.max(cfg.coincident_eps);
    let mut hits = Vec::new();

    for (&key, refs) in maps.endpoints {
        if refs.len() != 1 || maps.degrees.get(&key).copied().unwrap_or(0) != 1 {
            continue;
        }
        let Some(&eref) = refs.first() else { continue };
        let Some(pl) = polylines.get(eref.poly_idx) else { continue };
        if pl.vertices.len() < 2 {
            continue;
        }

        let mut best: Option<(f64, usize, Point2, f64)> = None;
        for j in grid.query_bbox((eref.pt.x, eref.pt.y, eref.pt.x, eref.pt.y), max_gap) {
            let Some(host) = flat.get(j) else { continue };
            if host.poly_idx == eref.poly_idx {
                continue;
            }
            let (dist, t) = host.seg.point_distance_and_t(eref.pt);
            if dist <= min_gap || dist > max_gap {
                continue;
            }
            let target = host.seg.a.lerp(host.seg.b, t);
            if best.is_none_or(|b| dist < b.0) {
                best = Some((dist, j, target, t));
            }
        }

        if let Some((_, host_flat_idx, target, host_t)) = best {
            hits.push(UndershootHit { end_ref: eref, host_flat_idx, target, host_t, key });
        }
    }
    hits
}

fn detect_undershoots(
    polylines: &[Polyline2],
    flat: &[FlatSeg],
    grid: &SpatialGrid,
    maps: &TopologyMaps<'_>,
    cfg: &CleaningConfig,
    summary: &mut CleanErrorSummary,
    markers: &mut Vec<ErrorMarker>,
) -> HashSet<(i64, i64)> {
    let mut keys = HashSet::new();
    for hit in find_undershoots(polylines, flat, grid, maps, cfg) {
        keys.insert(hit.key);
        summary.add(CleanErrorKind::UndershootSegment, 1);
        markers.push(ErrorMarker {
            kind: CleanErrorKind::UndershootSegment,
            position: hit.end_ref.pt,
            end: Some(hit.target),
            detail: format!("gap {:.4} m <= {:.4} m", hit.end_ref.pt.dist(hit.target), cfg.undershoot_threshold),
        });
    }
    keys
}

fn fix_undershoots(polylines: &mut Vec<Polyline2>, cfg: &CleaningConfig) -> usize {
    let flat = flatten_segments(polylines);
    let grid = build_segment_grid(&flat, cfg);
    let endpoint_map = build_endpoint_map(polylines, cfg.coincident_eps);
    let vertex_degree = build_vertex_degree_map(polylines, cfg.coincident_eps);
    let hits = find_undershoots(
        polylines,
        &flat,
        &grid,
        &TopologyMaps { endpoints: &endpoint_map, degrees: &vertex_degree },
        cfg,
    );
    if hits.is_empty() {
        return 0;
    }

    let mut splits: HashMap<(usize, usize), Vec<(f64, Point2)>> = HashMap::new();
    for hit in &hits {
        if let Some(pl) = polylines.get_mut(hit.end_ref.poly_idx) {
            if hit.end_ref.at_start {
                if let Some(first) = pl.vertices.first_mut() {
                    *first = hit.target;
                }
            } else if let Some(last) = pl.vertices.last_mut() {
                *last = hit.target;
            }
        }
        if let Some(host) = flat.get(hit.host_flat_idx)
            && hit.host_t > 1e-6
            && hit.host_t < 1.0 - 1e-6
        {
            splits.entry((host.poly_idx, host.seg_idx)).or_default().push((hit.host_t, hit.target));
        }
    }
    split_polylines_at_points(polylines, &splits, cfg.coincident_eps).max(hits.len())
}

// ---------------------------------------------------------------------------
// 9. Dangles
// ---------------------------------------------------------------------------

fn terminal_segment_length(pl: &Polyline2, at_start: bool) -> Option<(f64, Point2, Point2)> {
    if pl.vertices.len() < 2 {
        return None;
    }
    if at_start {
        let a = *pl.vertices.first()?;
        let b = *pl.vertices.get(1)?;
        Some((a.dist(b), a, b))
    } else {
        let a = *pl.vertices.last()?;
        let b = *pl.vertices.get(pl.vertices.len() - 2)?;
        Some((a.dist(b), a, b))
    }
}

fn detect_dangles(
    polylines: &[Polyline2],
    maps: &TopologyMaps<'_>,
    undershoot_keys: &HashSet<(i64, i64)>,
    cfg: &CleaningConfig,
    summary: &mut CleanErrorSummary,
    markers: &mut Vec<ErrorMarker>,
) {
    let mut seen_segs: HashSet<(usize, usize)> = HashSet::new();
    for (&key, refs) in maps.endpoints {
        if refs.len() != 1 || maps.degrees.get(&key).copied().unwrap_or(0) != 1 || undershoot_keys.contains(&key) {
            continue;
        }
        let Some(&eref) = refs.first() else { continue };
        let Some(pl) = polylines.get(eref.poly_idx) else { continue };
        let seg_idx = if eref.at_start { 0 } else { pl.vertices.len().saturating_sub(2) };
        if !seen_segs.insert((eref.poly_idx, seg_idx)) {
            continue;
        }
        if let Some((len, a, b)) = terminal_segment_length(pl, eref.at_start)
            && len < cfg.dangle_threshold
        {
            summary.add(CleanErrorKind::Dangle, 1);
            markers.push(ErrorMarker {
                kind: CleanErrorKind::Dangle,
                position: a,
                end: Some(b),
                detail: format!("dangle {:.4} m < {:.4} m", len, cfg.dangle_threshold),
            });
        }
    }
}

fn fix_dangles(polylines: &mut Vec<Polyline2>, cfg: &CleaningConfig) -> usize {
    let endpoint_map = build_endpoint_map(polylines, cfg.coincident_eps);
    let vertex_degree = build_vertex_degree_map(polylines, cfg.coincident_eps);
    let mut trim_start: HashSet<usize> = HashSet::new();
    let mut trim_end: HashSet<usize> = HashSet::new();

    for (&key, refs) in &endpoint_map {
        if refs.len() != 1 || vertex_degree.get(&key).copied().unwrap_or(0) != 1 {
            continue;
        }
        let Some(&eref) = refs.first() else { continue };
        let Some(pl) = polylines.get(eref.poly_idx) else { continue };
        if let Some((len, _, _)) = terminal_segment_length(pl, eref.at_start)
            && len < cfg.dangle_threshold
        {
            if eref.at_start {
                trim_start.insert(eref.poly_idx);
            } else {
                trim_end.insert(eref.poly_idx);
            }
        }
    }

    let mut pruned = 0usize;
    for (idx, pl) in polylines.iter_mut().enumerate() {
        if trim_start.contains(&idx) && pl.vertices.len() >= 2 {
            pl.vertices.remove(0);
            pruned = pruned.saturating_add(1);
        }
        if trim_end.contains(&idx) && pl.vertices.len() >= 2 {
            pl.vertices.pop();
            pruned = pruned.saturating_add(1);
        }
    }
    polylines.retain(|pl| pl.vertices.len() >= 2);
    pruned
}

// ---------------------------------------------------------------------------
// 10. Pseudonodes (degree-2 joint between two open polylines on same layer)
// ---------------------------------------------------------------------------

fn find_pseudonodes(polylines: &[Polyline2], maps: &TopologyMaps<'_>) -> Vec<(EndpointRef, EndpointRef)> {
    let mut pairs = Vec::new();
    for (&key, refs) in maps.endpoints {
        if refs.len() != 2 || maps.degrees.get(&key).copied().unwrap_or(0) != 2 {
            continue;
        }
        let (Some(&a), Some(&b)) = (refs.first(), refs.get(1)) else { continue };
        if a.poly_idx == b.poly_idx {
            continue;
        }
        let (Some(pa), Some(pb)) = (polylines.get(a.poly_idx), polylines.get(b.poly_idx)) else { continue };
        if pa.layer.eq_ignore_ascii_case(&pb.layer) {
            pairs.push((a, b));
        }
    }
    pairs
}

fn detect_pseudonodes(
    polylines: &[Polyline2],
    maps: &TopologyMaps<'_>,
    summary: &mut CleanErrorSummary,
    markers: &mut Vec<ErrorMarker>,
) {
    for (a, _) in find_pseudonodes(polylines, maps) {
        summary.add(CleanErrorKind::Pseudonode, 1);
        markers.push(ErrorMarker { kind: CleanErrorKind::Pseudonode, position: a.pt, end: None, detail: "degree-2 pseudonode".into() });
    }
}

fn fix_pseudonodes(polylines: &mut Vec<Polyline2>, eps: f64) -> usize {
    let endpoint_map = build_endpoint_map(polylines, eps);
    let vertex_degree = build_vertex_degree_map(polylines, eps);
    let pairs = find_pseudonodes(polylines, &TopologyMaps { endpoints: &endpoint_map, degrees: &vertex_degree });
    if pairs.is_empty() {
        return 0;
    }

    let mut consumed: HashSet<usize> = HashSet::new();
    let mut touched: HashSet<usize> = HashSet::new();
    let mut merged = 0usize;
    for (ea, eb) in pairs {
        if touched.contains(&ea.poly_idx) || touched.contains(&eb.poly_idx) {
            continue;
        }
        let Some(pa) = polylines.get(ea.poly_idx).cloned() else { continue };
        let Some(pb) = polylines.get(eb.poly_idx).cloned() else { continue };
        if pa.closed || pb.closed {
            continue;
        }

        let mut va = pa.vertices;
        let mut vb = pb.vertices;
        // Orient va so shared node is at the END, and vb so shared node is at the START.
        if ea.at_start {
            va.reverse();
        }
        if !eb.at_start {
            vb.reverse();
        }
        if !vb.is_empty() {
            vb.remove(0);
        }
        va.extend(vb);

        let closed = va.len() >= 3 && va.first().zip(va.last()).is_some_and(|(f, l)| f.dist(*l) <= eps);
        if closed {
            va.pop();
        }

        if let Some(slot) = polylines.get_mut(ea.poly_idx) {
            slot.vertices = va;
            slot.closed = closed;
        }
        touched.insert(ea.poly_idx);
        touched.insert(eb.poly_idx);
        consumed.insert(eb.poly_idx);
        merged = merged.saturating_add(1);
    }

    if !consumed.is_empty() {
        let mut kept = Vec::with_capacity(polylines.len().saturating_sub(consumed.len()));
        for (i, pl) in polylines.drain(..).enumerate() {
            if !consumed.contains(&i) {
                kept.push(pl);
            }
        }
        *polylines = kept;
    }
    merged
}
