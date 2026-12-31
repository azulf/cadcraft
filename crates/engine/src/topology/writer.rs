//! Commit cleaned polylines and centered topology centroid `TEXT` entities with XDATA.

use cadcraft_doc::{
    Common, Drawing, EntityKind, HAlign, Handle, Line, LwPolyline, MAX_XDATA_STRING, RawTag, Space, Text, VAlign, set_xdata_app, xdata_of,
};
use cadcraft_geom::{PolyVertex, Vec2, Vec3};
use cadcraft_topology::{Point2, PolygonFace, Polyline2, Segment2, XDATA_APP_TOPO};

fn sanitize_xdata_string(input: &str) -> String {
    let cleaned: String = input.chars().filter(|&c| c != '\n' && c != '\r').collect();
    if cleaned.len() <= MAX_XDATA_STRING {
        return cleaned;
    }
    let mut end = MAX_XDATA_STRING;
    while end > 0 && !cleaned.is_char_boundary(end) {
        end -= 1;
    }
    cleaned[..end].to_string()
}

/// Replace `original_handles` in model space with `cleaned` polylines/lines.
pub fn commit_cleaned_polylines(doc: &mut Drawing, original_handles: &[Handle], cleaned: &[Polyline2]) -> usize {
    for &h in original_handles {
        doc.remove_entity(h);
    }
    let mut written = 0usize;
    for pl in cleaned {
        if pl.vertices.len() < 2 {
            continue;
        }
        doc.ensure_layer(&pl.layer);
        let common = Common { layer: pl.layer.clone(), ..Common::default() };
        let kind = if !pl.closed && pl.vertices.len() == 2 {
            let (Some(a), Some(b)) = (pl.vertices.first(), pl.vertices.get(1)) else { continue };
            EntityKind::Line(Line { a: Vec3::new(a.x, a.y, 0.0), b: Vec3::new(b.x, b.y, 0.0) })
        } else {
            let vertices: Vec<PolyVertex> = pl.vertices.iter().map(|p| PolyVertex::new(Vec2::new(p.x, p.y))).collect();
            EntityKind::LwPolyline(LwPolyline { vertices, closed: pl.closed, const_width: 0.0, elevation: 0.0, plinegen: false })
        };
        if doc.add(&Space::Model, common, kind).is_ok() {
            written = written.saturating_add(1);
        }
    }
    written
}

fn fit_centroid_text_height(face: &PolygonFace, requested: f64) -> f64 {
    let base = if requested.is_finite() && requested > 0.01 { requested } else { 1.0 };
    if face.outer_ring.is_empty() {
        return base;
    }
    let (mut min_x, mut min_y) = (f64::INFINITY, f64::INFINITY);
    let (mut max_x, mut max_y) = (f64::NEG_INFINITY, f64::NEG_INFINITY);
    for p in &face.outer_ring {
        min_x = min_x.min(p.x);
        min_y = min_y.min(p.y);
        max_x = max_x.max(p.x);
        max_y = max_y.max(p.y);
    }
    let min_dim = (max_x - min_x).min(max_y - min_y);
    let mut clearance = f64::INFINITY;
    for ring in std::iter::once(&face.outer_ring).chain(face.holes.iter()) {
        let n = ring.len();
        for i in 0..n {
            if let (Some(&a), Some(&b)) = (ring.get(i), ring.get((i + 1) % n)) {
                let (d, _) = Segment2::new(a, b).point_distance_and_t(Point2::new(face.centroid.x, face.centroid.y));
                clearance = clearance.min(d);
            }
        }
    }
    let max_fit = (clearance * 0.9).min(min_dim * 0.25);
    if max_fit.is_finite() && max_fit > 0.0 { base.min(max_fit).max(0.02) } else { base }
}

/// Write centered centroid `TEXT` entities with `TATALETAK_TOPO` XDATA (`AREA`, `HOLES`, `CHILDREN`).
/// Removes prior generated centroids on `text_layer` carrying `TATALETAK_TOPO` so rebuilds stay clean.
pub fn commit_topology_centroids(doc: &mut Drawing, faces: &[PolygonFace], text_layer: &str, text_height: f64) -> usize {
    doc.ensure_layer(text_layer);

    let old: Vec<Handle> = doc
        .model
        .iter()
        .filter(|e| e.common.layer.eq_ignore_ascii_case(text_layer) && xdata_of(&e.common.xdata, XDATA_APP_TOPO).is_some())
        .map(|e| e.handle)
        .collect();
    for h in old {
        doc.remove_entity(h);
    }

    let mut written = 0usize;
    for face in faces {
        let pt3 = Vec3::new(face.centroid.x, face.centroid.y, 0.0);
        let children = face.child_ids.iter().map(ToString::to_string).collect::<Vec<_>>().join(",");
        let mut common = Common { layer: text_layer.into(), ..Common::default() };
        let tags = [
            RawTag { code: 1000, value: "AREA".into() },
            RawTag { code: 1040, value: format!("{:.6}", face.net_area) },
            RawTag { code: 1000, value: "HOLES".into() },
            RawTag { code: 1070, value: face.holes.len().min(i16::MAX as usize).to_string() },
            RawTag { code: 1000, value: "CHILDREN".into() },
            RawTag { code: 1000, value: sanitize_xdata_string(&children) },
        ];
        set_xdata_app(&mut common.xdata, XDATA_APP_TOPO, Some(&tags));

        let text = Text {
            insert: pt3,
            align_pt: Some(pt3),
            height: fit_centroid_text_height(face, text_height),
            value: face.label.clone(),
            rotation: 0.0,
            width_factor: 1.0,
            oblique: 0.0,
            style: "Standard".into(),
            halign: HAlign::Middle,
            valign: VAlign::Middle,
            backwards: false,
            upside_down: false,
        };
        if doc.add(&Space::Model, common, EntityKind::Text(text)).is_ok() {
            written = written.saturating_add(1);
        }
    }
    written
}
