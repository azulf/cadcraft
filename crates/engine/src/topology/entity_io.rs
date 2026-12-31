//! Read model-space CAD entities into detached `cadcraft-topology` primitives.

use cadcraft_doc::{Drawing, Entity, EntityKind, Handle, xdata_of};
use cadcraft_geom::{Arc as GArc, Polyline, Segment, Vec2};
use cadcraft_topology::{DEFAULT_ARC_CHORD_SEGMENTS, ERROR_MARKER_LAYER, Point2, Polyline2, ResolvedLayerTarget, TextSeed, XDATA_APP_ERR};

const TWO_PI: f64 = std::f64::consts::TAU;

fn to_pt(v: Vec2) -> Point2 {
    Point2::new(v.x, v.y)
}

fn layer_matches(entity_layer: &str, target_layer: Option<&str>) -> bool {
    match target_layer {
        None => true,
        Some(want) => entity_layer.eq_ignore_ascii_case(want),
    }
}

fn is_error_marker_entity(e: &Entity) -> bool {
    e.common.layer.eq_ignore_ascii_case(ERROR_MARKER_LAYER) || xdata_of(&e.common.xdata, XDATA_APP_ERR).is_some()
}

fn sample_arc_points(arc: &GArc, chord_segments: usize) -> Vec<Point2> {
    let segs = chord_segments.max(4);
    let mut sweep = arc.end - arc.start;
    if sweep <= 0.0 {
        sweep += TWO_PI;
    }
    let mut pts = Vec::with_capacity(segs + 1);
    for i in 0..=segs {
        let ang = arc.start + sweep * (i as f64 / segs as f64);
        pts.push(Point2::new(arc.center.x + arc.radius * ang.cos(), arc.center.y + arc.radius * ang.sin()));
    }
    pts
}

fn sample_circle_points(center: Vec2, radius: f64, chord_segments: usize) -> Vec<Point2> {
    let segs = chord_segments.max(8) * 2;
    let mut pts = Vec::with_capacity(segs);
    for i in 0..segs {
        let ang = TWO_PI * (i as f64 / segs as f64);
        pts.push(Point2::new(center.x + radius * ang.cos(), center.y + radius * ang.sin()));
    }
    pts
}

fn sample_ellipse_points(center: Vec2, major: Vec2, ratio: f64, start: f64, end: f64, chord_segments: usize) -> (Vec<Point2>, bool) {
    let mut sweep = end - start;
    let closed = (sweep.abs() - TWO_PI).abs() < 1e-4 || sweep.abs() < 1e-9;
    if closed {
        sweep = TWO_PI;
    } else if sweep < 0.0 {
        sweep += TWO_PI;
    }
    let segs = if closed { chord_segments.max(8) * 2 } else { chord_segments.max(4) };
    let minor = Vec2::new(-major.y * ratio, major.x * ratio);
    let count = if closed { segs } else { segs + 1 };
    let mut pts = Vec::with_capacity(count);
    for i in 0..count {
        let t = start + sweep * (i as f64 / segs as f64);
        let p = Vec2::new(center.x + major.x * t.cos() + minor.x * t.sin(), center.y + major.y * t.cos() + minor.y * t.sin());
        pts.push(to_pt(p));
    }
    (pts, closed)
}

fn lwpolyline_to_points(pl: &cadcraft_doc::LwPolyline) -> Vec<Point2> {
    let geom_pl = Polyline { vertices: pl.vertices.clone(), closed: pl.closed };
    let mut pts = Vec::new();
    for seg in geom_pl.segments() {
        match seg {
            Segment::Line(line) => {
                if pts.is_empty() {
                    pts.push(to_pt(line.a));
                }
                pts.push(to_pt(line.b));
            }
            Segment::Arc { arc, ccw } => {
                let mut arc_pts = sample_arc_points(&arc, DEFAULT_ARC_CHORD_SEGMENTS);
                if !ccw {
                    arc_pts.reverse();
                }
                if !pts.is_empty() && !arc_pts.is_empty() {
                    arc_pts.remove(0);
                }
                pts.extend(arc_pts);
            }
        }
    }
    if pl.closed
        && pts.len() > 2
        && let (Some(first), Some(last)) = (pts.first().copied(), pts.last().copied())
        && first.dist(last) <= 1e-9
    {
        pts.pop();
    }
    pts
}

fn convert_entity_geometry(e: &Entity) -> Option<Polyline2> {
    let layer = e.common.layer.clone();
    let id = e.handle.0;
    match &e.kind {
        EntityKind::Line(l) => Some(Polyline2::new(id, layer, vec![to_pt(l.a.xy()), to_pt(l.b.xy())], false)),
        EntityKind::LwPolyline(p) => {
            let pts = lwpolyline_to_points(p);
            (pts.len() >= 2).then(|| Polyline2::new(id, layer, pts, p.closed))
        }
        EntityKind::Polyline3d(p) => {
            let pts: Vec<Point2> = p.points.iter().map(|v| to_pt(v.xy())).collect();
            (pts.len() >= 2).then(|| Polyline2::new(id, layer, pts, p.closed))
        }
        EntityKind::Arc(a) => {
            let arc = GArc::new(a.center.xy(), a.radius, a.start, a.end);
            let pts = sample_arc_points(&arc, DEFAULT_ARC_CHORD_SEGMENTS);
            (pts.len() >= 2).then(|| Polyline2::new(id, layer, pts, false))
        }
        EntityKind::Circle(c) => {
            let pts = sample_circle_points(c.center.xy(), c.radius, DEFAULT_ARC_CHORD_SEGMENTS);
            (pts.len() >= 3).then(|| Polyline2::new(id, layer, pts, true))
        }
        EntityKind::Ellipse(el) => {
            let (pts, closed) = sample_ellipse_points(el.center.xy(), el.major.xy(), el.ratio, el.start, el.end, DEFAULT_ARC_CHORD_SEGMENTS);
            (pts.len() >= 2).then(|| Polyline2::new(id, layer, pts, closed))
        }
        _ => None,
    }
}

/// Extract model-space boundary polylines, their source handles, and companion text seeds.
pub fn read_model_geometry(doc: &Drawing, target: &ResolvedLayerTarget) -> (Vec<Polyline2>, Vec<Handle>, Vec<TextSeed>) {
    let mut polylines = Vec::new();
    let mut handles = Vec::new();
    let mut text_seeds = Vec::new();

    for e in doc.model.iter() {
        if !doc.is_visible(e) || is_error_marker_entity(e) {
            continue;
        }
        if layer_matches(&e.common.layer, target.geometry_layer.as_deref())
            && let Some(pl) = convert_entity_geometry(e)
        {
            handles.push(e.handle);
            polylines.push(pl);
            continue;
        }
        if e.common.layer.eq_ignore_ascii_case(&target.text_layer) {
            match &e.kind {
                EntityKind::Text(t) if !t.value.trim().is_empty() => {
                    text_seeds.push(TextSeed {
                        id: e.handle.0,
                        layer: e.common.layer.clone(),
                        position: to_pt(t.justify_point()),
                        content: t.value.clone(),
                    });
                }
                EntityKind::MText(m) if !m.contents.trim().is_empty() => {
                    text_seeds.push(TextSeed {
                        id: e.handle.0,
                        layer: e.common.layer.clone(),
                        position: to_pt(m.insert.xy()),
                        content: m.contents.clone(),
                    });
                }
                _ => {}
            }
        }
    }

    (polylines, handles, text_seeds)
}
