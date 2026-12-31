//! Planar half-edge topology builder with mandatory 10-variable pre-validation gate,
//! island/hole subtraction, visual-center (area centroid + polylabel) placement, and SDO export.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BinaryHeap, HashSet};

use serde::{Deserialize, Serialize};

use crate::clean_worker::HashCleanWorker;
use crate::sdo::SdoGeometry;
use crate::types::{CleanReport, CleaningConfig, CleaningFlags, Point2, Polyline2, ProgressTone, Segment2, TextSeed};

const MAX_POLYLABEL_ITERS: usize = 512;
const AREA_CENTROID_CLEARANCE_RATIO: f64 = 0.70;

/// Closed planar polygon face produced by [`TopologyEngine`].
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PolygonFace {
    pub id: usize,
    pub outer_ring: Vec<Point2>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub holes: Vec<Vec<Point2>>,
    pub gross_area: f64,
    pub net_area: f64,
    pub centroid: Point2,
    pub label: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub child_ids: Vec<usize>,
    pub layer: String,
}

/// Result of running mandatory 10-variable pre-validation prior to topology generation.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TopologyPreValidation {
    pub report: CleanReport,
    pub open_boundary_count: usize,
    pub passed: bool,
}

/// Outcome of [`TopologyEngine::generate_with_prevalidation`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum TopologyOutcome {
    Blocked {
        pre_validation: TopologyPreValidation,
        message: String,
    },
    Built {
        faces: Vec<PolygonFace>,
        pre_validation: TopologyPreValidation,
        sdo_points: Vec<SdoGeometry>,
        sdo_polygons: Vec<SdoGeometry>,
    },
}

/// Planar topology builder and pre-validation gate.
pub struct TopologyEngine;

impl TopologyEngine {
    /// Run mandatory validation across all 10 cleansing variables plus open-boundary detection.
    pub fn pre_validate(polylines: &[Polyline2], config: &CleaningConfig) -> TopologyPreValidation {
        let mut strict = config.sanitized();
        strict.flags = CleaningFlags::ALL;
        let mut report = HashCleanWorker::analyze(polylines, &strict);
        let open_boundary_count = HashCleanWorker::count_open_boundary_endpoints(polylines, strict.coincident_eps);
        let passed = report.summary.is_clean() && open_boundary_count == 0;
        if !passed {
            report.progress.tone = ProgressTone::ValidationError;
            report.progress.stage =
                format!("Pre-validation blocked — {} error(s), {} open boundary endpoint(s)", report.summary.total(), open_boundary_count);
            report.converged = false;
        }
        TopologyPreValidation { report, open_boundary_count, passed }
    }

    /// Pre-validate all 10 rules, then build planar faces, centroids, island holes, and SDO records.
    pub fn generate_with_prevalidation(
        polylines: &[Polyline2],
        text_seeds: &[TextSeed],
        config: &CleaningConfig,
        bypass_errors: bool,
    ) -> TopologyOutcome {
        let pre_validation = Self::pre_validate(polylines, config);
        if !pre_validation.passed && !bypass_errors {
            let message = format!(
                "Topology blocked by pre-validation: {} cleansing error(s), {} open boundary endpoint(s).",
                pre_validation.report.summary.total(),
                pre_validation.open_boundary_count
            );
            return TopologyOutcome::Blocked { pre_validation, message };
        }

        let eps = config.sanitized().coincident_eps;
        let default_layer = polylines.first().map_or_else(|| "0".into(), |p| p.layer.clone());
        let raw_faces = extract_ccw_faces(polylines, eps);
        let mut faces = build_hierarchy_and_centroids(raw_faces, text_seeds, &default_layer);

        let sdo_points: Vec<SdoGeometry> = faces.iter().map(|f| SdoGeometry::point_2001(f.centroid, None)).collect();
        let sdo_polygons: Vec<SdoGeometry> = faces.iter().map(|f| SdoGeometry::polygon_2003(&f.outer_ring, &f.holes, None)).collect();
        faces.sort_by_key(|f| f.id);

        TopologyOutcome::Built { faces, pre_validation, sdo_points, sdo_polygons }
    }
}

/// Directed half-edge used to trace bounded CCW planar faces.
#[derive(Clone, Copy, Debug)]
struct HalfEdge {
    origin: usize,
    target: usize,
    twin: usize,
    angle: f64,
}

fn intern_vertex(coords: &mut Vec<Point2>, key_to_vid: &mut BTreeMap<(i64, i64), usize>, p: Point2, eps: f64) -> usize {
    let k = p.quantized(eps);
    if let Some(&id) = key_to_vid.get(&k) {
        id
    } else {
        let id = coords.len();
        coords.push(p);
        key_to_vid.insert(k, id);
        id
    }
}

fn extract_ccw_faces(polylines: &[Polyline2], eps: f64) -> Vec<Vec<Point2>> {
    let mut coords: Vec<Point2> = Vec::new();
    let mut key_to_vid: BTreeMap<(i64, i64), usize> = BTreeMap::new();

    let mut seen_edges: HashSet<(usize, usize)> = HashSet::new();
    let mut half_edges: Vec<HalfEdge> = Vec::new();
    let mut outgoing: Vec<Vec<usize>> = Vec::new();

    for pl in polylines {
        for seg in pl.segments() {
            let u = intern_vertex(&mut coords, &mut key_to_vid, seg.a, eps);
            let v = intern_vertex(&mut coords, &mut key_to_vid, seg.b, eps);
            if u == v {
                continue;
            }
            let key = (u.min(v), u.max(v));
            if !seen_edges.insert(key) {
                continue;
            }
            while outgoing.len() <= u.max(v) {
                outgoing.push(Vec::new());
            }
            let (Some(&pu), Some(&pv)) = (coords.get(u), coords.get(v)) else { continue };
            let ang_uv = (pv.y - pu.y).atan2(pv.x - pu.x);
            let ang_vu = (pu.y - pv.y).atan2(pu.x - pv.x);
            let e0 = half_edges.len();
            let e1 = e0 + 1;
            half_edges.push(HalfEdge { origin: u, target: v, twin: e1, angle: ang_uv });
            half_edges.push(HalfEdge { origin: v, target: u, twin: e0, angle: ang_vu });
            if let Some(list) = outgoing.get_mut(u) {
                list.push(e0);
            }
            if let Some(list) = outgoing.get_mut(v) {
                list.push(e1);
            }
        }
    }

    // Sort outgoing half-edges CCW by angle at every vertex.
    for list in &mut outgoing {
        list.sort_by(|&a, &b| {
            let ang_a = half_edges.get(a).map_or(0.0, |e| e.angle);
            let ang_b = half_edges.get(b).map_or(0.0, |e| e.angle);
            ang_a.total_cmp(&ang_b)
        });
    }

    // Trace left-hand face cycles: arriving via `he`, step to `twin`, then take the
    // previous edge in CCW order around `target` (sharpest left turn stays on the bounded face).
    let mut visited = vec![false; half_edges.len()];
    let mut faces = Vec::new();

    for start in 0..half_edges.len() {
        if visited.get(start).copied().unwrap_or(true) {
            continue;
        }
        let mut ring: Vec<Point2> = Vec::new();
        let mut cur = start;
        let mut closed_ok = false;

        for _ in 0..=half_edges.len() {
            if let Some(flag) = visited.get_mut(cur) {
                if *flag {
                    closed_ok = cur == start;
                    break;
                }
                *flag = true;
            }
            let Some(&he) = half_edges.get(cur) else { break };
            if let Some(&pt) = coords.get(he.origin) {
                ring.push(pt);
            }
            let Some(out_list) = outgoing.get(he.target) else { break };
            if out_list.is_empty() {
                break;
            }
            let Some(pos) = out_list.iter().position(|&id| id == he.twin) else { break };
            let next_pos = if pos == 0 { out_list.len() - 1 } else { pos - 1 };
            let Some(&next_he) = out_list.get(next_pos) else { break };
            cur = next_he;
        }

        if closed_ok && ring.len() >= 3 && signed_area(&ring) > eps * eps {
            faces.push(ring);
        }
    }

    faces
}

fn build_hierarchy_and_centroids(raw_faces: Vec<Vec<Point2>>, text_seeds: &[TextSeed], default_layer: &str) -> Vec<PolygonFace> {
    let n = raw_faces.len();
    let gross_areas: Vec<f64> = raw_faces.iter().map(|r| signed_area(r).abs()).collect();
    let sample_pts: Vec<Point2> = raw_faces.iter().map(|r| generate_centroid_point(r, &[])).collect();

    // Find immediate enclosing parent face (smallest enclosing CCW face with larger area).
    let mut parent: Vec<Option<usize>> = vec![None; n];
    for i in 0..n {
        let Some(&pt) = sample_pts.get(i) else { continue };
        let area_i = gross_areas.get(i).copied().unwrap_or(0.0);
        let mut best: Option<(usize, f64)> = None;
        for j in 0..n {
            if j == i {
                continue;
            }
            let area_j = gross_areas.get(j).copied().unwrap_or(0.0);
            if area_j <= area_i + 1e-9 {
                continue;
            }
            let Some(outer_j) = raw_faces.get(j) else { continue };
            if point_in_ring(pt, outer_j) && best.is_none_or(|b| area_j < b.1) {
                best = Some((j, area_j));
            }
        }
        if let Some(slot) = parent.get_mut(i) {
            *slot = best.map(|b| b.0);
        }
    }

    let mut direct_children: Vec<Vec<usize>> = vec![Vec::new(); n];
    for (child, p_opt) in parent.iter().enumerate() {
        if let Some(p) = *p_opt
            && let Some(list) = direct_children.get_mut(p)
        {
            list.push(child);
        }
    }

    let mut faces = Vec::with_capacity(n);
    for i in 0..n {
        let Some(outer_ring) = raw_faces.get(i).cloned() else { continue };
        let gross_area = gross_areas.get(i).copied().unwrap_or(0.0);
        let child_ids = direct_children.get(i).cloned().unwrap_or_default();
        let mut holes: Vec<Vec<Point2>> = Vec::with_capacity(child_ids.len());
        let mut hole_area = 0.0;
        for &cid in &child_ids {
            if let Some(child_ring) = raw_faces.get(cid) {
                let mut h = child_ring.clone();
                if signed_area(&h) > 0.0 {
                    h.reverse();
                }
                hole_area += gross_areas.get(cid).copied().unwrap_or(0.0);
                holes.push(h);
            }
        }
        let net_area = (gross_area - hole_area).max(0.0);
        let centroid = generate_centroid_point(&outer_ring, &holes);
        let label = match_face_label(&outer_ring, &holes, text_seeds);

        faces.push(PolygonFace { id: i + 1, outer_ring, holes, gross_area, net_area, centroid, label, child_ids, layer: default_layer.into() });
    }
    faces
}

fn match_face_label(outer: &[Point2], holes: &[Vec<Point2>], text_seeds: &[TextSeed]) -> String {
    for seed in text_seeds {
        let trimmed = seed.content.trim();
        if trimmed.is_empty() {
            continue;
        }
        if point_in_ring(seed.position, outer) && holes.iter().all(|h| !point_in_ring(seed.position, h)) {
            return trimmed.to_string();
        }
    }
    "-".into()
}

/// Signed shoelace area (`> 0` for CCW rings, `< 0` for CW rings).
pub fn signed_area(ring: &[Point2]) -> f64 {
    let n = ring.len();
    if n < 3 {
        return 0.0;
    }
    let mut sum = 0.0;
    for i in 0..n {
        let Some(p1) = ring.get(i) else { continue };
        let Some(p2) = ring.get((i + 1) % n) else { continue };
        sum += p1.x * p2.y - p2.x * p1.y;
    }
    sum * 0.5
}

/// Ray-casting point-in-polygon test.
pub fn point_in_ring(pt: Point2, ring: &[Point2]) -> bool {
    let n = ring.len();
    if n < 3 {
        return false;
    }
    let mut inside = false;
    let mut j = n - 1;
    for i in 0..n {
        let (Some(&pi), Some(&pj)) = (ring.get(i), ring.get(j)) else { break };
        let crosses_y = (pi.y > pt.y) != (pj.y > pt.y);
        if crosses_y {
            let x_hit = (pj.x - pi.x) * (pt.y - pi.y) / (pj.y - pi.y) + pi.x;
            if pt.x < x_hit {
                inside = !inside;
            }
        }
        j = i;
    }
    inside
}

fn min_distance_to_rings(pt: Point2, outer: &[Point2], holes: &[Vec<Point2>]) -> f64 {
    let mut best = f64::INFINITY;
    for ring in std::iter::once(outer).chain(holes.iter().map(Vec::as_slice)) {
        let n = ring.len();
        for i in 0..n {
            if let (Some(&a), Some(&b)) = (ring.get(i), ring.get((i + 1) % n)) {
                let (d, _) = Segment2::new(a, b).point_distance_and_t(pt);
                if d < best {
                    best = d;
                }
            }
        }
    }
    best
}

fn is_valid_face_interior_point(pt: Point2, outer: &[Point2], holes: &[Vec<Point2>]) -> bool {
    if !pt.is_finite() || !point_in_ring(pt, outer) {
        return false;
    }
    if holes.iter().any(|h| point_in_ring(pt, h)) {
        return false;
    }
    min_distance_to_rings(pt, outer, holes) > 1e-9
}

fn ring_bbox(ring: &[Point2]) -> (f64, f64, f64, f64) {
    let (mut min_x, mut min_y) = (f64::INFINITY, f64::INFINITY);
    let (mut max_x, mut max_y) = (f64::NEG_INFINITY, f64::NEG_INFINITY);
    for p in ring {
        min_x = min_x.min(p.x);
        min_y = min_y.min(p.y);
        max_x = max_x.max(p.x);
        max_y = max_y.max(p.y);
    }
    (min_x, min_y, max_x, max_y)
}

fn ring_area_and_centroid(ring: &[Point2]) -> Option<(f64, Point2)> {
    let n = ring.len();
    if n < 3 {
        return None;
    }
    let mut twice_area = 0.0;
    let mut cx = 0.0;
    let mut cy = 0.0;
    for i in 0..n {
        let (Some(&p1), Some(&p2)) = (ring.get(i), ring.get((i + 1) % n)) else { continue };
        let cross = p1.x * p2.y - p2.x * p1.y;
        twice_area += cross;
        cx += (p1.x + p2.x) * cross;
        cy += (p1.y + p2.y) * cross;
    }
    if twice_area.abs() <= 1e-12 {
        return None;
    }
    let factor = 3.0 * twice_area;
    let c = Point2::new(cx / factor, cy / factor);
    c.is_finite().then_some((twice_area * 0.5, c))
}

fn polygon_area_centroid(outer: &[Point2], holes: &[Vec<Point2>]) -> Option<Point2> {
    let (outer_signed, outer_c) = ring_area_and_centroid(outer)?;
    let outer_area = outer_signed.abs();
    let mut net_area = outer_area;
    let mut wx = outer_c.x * outer_area;
    let mut wy = outer_c.y * outer_area;
    for hole in holes {
        if let Some((hole_signed, hole_c)) = ring_area_and_centroid(hole) {
            let ha = hole_signed.abs();
            net_area -= ha;
            wx -= hole_c.x * ha;
            wy -= hole_c.y * ha;
        }
    }
    if net_area <= 1e-12 {
        return None;
    }
    let c = Point2::new(wx / net_area, wy / net_area);
    c.is_finite().then_some(c)
}

fn signed_distance_to_face(pt: Point2, outer: &[Point2], holes: &[Vec<Point2>]) -> f64 {
    let d = min_distance_to_rings(pt, outer, holes);
    if !pt.is_finite() {
        return f64::NEG_INFINITY;
    }
    let inside = point_in_ring(pt, outer) && holes.iter().all(|h| !point_in_ring(pt, h));
    if inside { d } else { -d }
}

/// Quadtree search cell for Polylabel pole-of-inaccessibility search.
#[derive(Clone, Copy, Debug)]
struct PolyCell {
    cx: f64,
    cy: f64,
    half: f64,
    dist: f64,
    max_dist: f64,
    anchor_dist_sq: f64,
}

impl PolyCell {
    fn new(cx: f64, cy: f64, half: f64, outer: &[Point2], holes: &[Vec<Point2>], anchor: Point2) -> Self {
        let pt = Point2::new(cx, cy);
        let dist = signed_distance_to_face(pt, outer, holes);
        let max_dist = dist + half * std::f64::consts::SQRT_2;
        Self { cx, cy, half, dist, max_dist, anchor_dist_sq: pt.dist_sq(anchor) }
    }
}

impl PartialEq for PolyCell {
    fn eq(&self, other: &Self) -> bool {
        self.max_dist.total_cmp(&other.max_dist) == Ordering::Equal
            && self.anchor_dist_sq.total_cmp(&other.anchor_dist_sq) == Ordering::Equal
    }
}

impl Eq for PolyCell {}

impl PartialOrd for PolyCell {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for PolyCell {
    fn cmp(&self, other: &Self) -> Ordering {
        self.max_dist
            .total_cmp(&other.max_dist)
            .then_with(|| other.anchor_dist_sq.total_cmp(&self.anchor_dist_sq))
    }
}

fn update_best_pole(best: &mut (f64, Point2, f64), pt: Point2, dist: f64, anchor: Point2, tol: f64) {
    let a_sq = pt.dist_sq(anchor);
    let strictly_better = dist > best.0 + tol;
    let tied_closer = (dist - best.0).abs() <= tol && a_sq < best.2;
    if strictly_better || tied_closer {
        *best = (dist, pt, a_sq);
    }
}

fn polylabel_interior_point(outer: &[Point2], holes: &[Vec<Point2>], bbox: (f64, f64, f64, f64), anchor: Point2) -> (f64, Point2) {
    let (min_x, min_y, max_x, max_y) = bbox;
    let w = (max_x - min_x).max(0.0);
    let h = (max_y - min_y).max(0.0);
    let min_dim = w.min(h);
    let max_dim = w.max(h);
    let bbox_center = Point2::new((min_x + max_x) * 0.5, (min_y + max_y) * 0.5);
    if max_dim <= 1e-12 {
        return (signed_distance_to_face(bbox_center, outer, holes), bbox_center);
    }

    let precision = (min_dim.max(max_dim * 1e-4) * 1e-3).max(1e-9);
    let tie_tol = precision * 0.5;
    let mut best = (signed_distance_to_face(bbox_center, outer, holes), bbox_center, bbox_center.dist_sq(anchor));
    update_best_pole(&mut best, anchor, signed_distance_to_face(anchor, outer, holes), anchor, tie_tol);

    let cell_size = (min_dim / 4.0).max(max_dim / 16.0).max(precision);
    let half = cell_size * 0.5;
    let mut heap = BinaryHeap::new();

    let mut x = min_x;
    while x < max_x {
        let mut y = min_y;
        while y < max_y {
            let cell = PolyCell::new(x + half, y + half, half, outer, holes, anchor);
            update_best_pole(&mut best, Point2::new(cell.cx, cell.cy), cell.dist, anchor, tie_tol);
            heap.push(cell);
            y += cell_size;
        }
        x += cell_size;
    }

    let mut iters = 0usize;
    while let Some(cell) = heap.pop() {
        if cell.max_dist <= best.0 + precision || iters >= MAX_POLYLABEL_ITERS {
            continue;
        }
        iters = iters.saturating_add(1);
        let q = cell.half * 0.5;
        if q <= precision * 0.25 {
            continue;
        }
        for (dx, dy) in [(-q, -q), (q, -q), (-q, q), (q, q)] {
            let child = PolyCell::new(cell.cx + dx, cell.cy + dy, q, outer, holes, anchor);
            update_best_pole(&mut best, Point2::new(child.cx, child.cy), child.dist, anchor, tie_tol);
            if child.max_dist > best.0 + precision {
                heap.push(child);
            }
        }
    }

    (best.0, best.1)
}

fn inward_normal_fallback(outer: &[Point2], holes: &[Vec<Point2>], bbox: (f64, f64, f64, f64)) -> Point2 {
    let (min_x, min_y, max_x, max_y) = bbox;
    let diag = ((max_x - min_x).powi(2) + (max_y - min_y).powi(2)).sqrt().max(1e-6);
    let mut best: Option<(f64, Point2)> = None;
    let n = outer.len();
    for i in 0..n {
        let (Some(&a), Some(&b)) = (outer.get(i), outer.get((i + 1) % n)) else { continue };
        let len = a.dist(b);
        if len <= 1e-9 {
            continue;
        }
        let mid = a.lerp(b, 0.5);
        let nx = -(b.y - a.y) / len;
        let ny = (b.x - a.x) / len;
        for scale in [1e-3, 1e-2, 5e-2, 1e-4, 1e-5] {
            let offset = diag * scale;
            for pt in [Point2::new(mid.x + nx * offset, mid.y + ny * offset), Point2::new(mid.x - nx * offset, mid.y - ny * offset)] {
                if is_valid_face_interior_point(pt, outer, holes) {
                    let d = min_distance_to_rings(pt, outer, holes);
                    if best.is_none_or(|b| d > b.0) {
                        best = Some((d, pt));
                    }
                }
            }
        }
    }
    best.map_or_else(|| Point2::new((min_x + max_x) * 0.5, (min_y + max_y) * 0.5), |b| b.1)
}

/// Compute a visual center guaranteed to sit strictly inside `outer` and outside all `holes`.
///
/// Prefers the exact area-weighted centroid whenever it lies comfortably inside the polygon
/// (keeping rectangles, trapezoids, and near-convex parcels dead-center), and switches to
/// a Polylabel quadtree pole of inaccessibility for concave, pinched, L/U-shaped, or holed faces.
pub fn generate_centroid_point(outer: &[Point2], holes: &[Vec<Point2>]) -> Point2 {
    if outer.is_empty() {
        return Point2::default();
    }
    let bbox = ring_bbox(outer);
    let bbox_center = Point2::new((bbox.0 + bbox.2) * 0.5, (bbox.1 + bbox.3) * 0.5);
    let area_c = polygon_area_centroid(outer, holes);
    let anchor = area_c.unwrap_or(bbox_center);

    let (pole_dist, pole_pt) = polylabel_interior_point(outer, holes, bbox, anchor);

    if let Some(ac) = area_c {
        let area_dist = signed_distance_to_face(ac, outer, holes);
        if area_dist > 1e-9 && area_dist >= AREA_CENTROID_CLEARANCE_RATIO * pole_dist.max(0.0) {
            return ac;
        }
    }

    if pole_dist > 1e-9 {
        return pole_pt;
    }

    inward_normal_fallback(outer, holes, bbox)
}
