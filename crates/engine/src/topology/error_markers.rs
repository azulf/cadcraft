//! Reference-only cleansing error marker overlay on layer `TL_CLEAN_ERRORS`.

use cadcraft_color::Color;
use cadcraft_doc::{Circle, Common, Drawing, EntityKind, Handle, Line, MAX_XDATA_STRING, Point, RawTag, Space, set_xdata_app, xdata_of};
use cadcraft_geom::Vec3;
use cadcraft_topology::{ERROR_MARKER_LAYER, ErrorMarker, XDATA_APP_ERR};

const POINT_MARKER_RADIUS: f64 = 0.15;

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

/// Remove all existing cleansing error markers from model space.
pub fn clear_error_markers(doc: &mut Drawing) -> usize {
    let to_remove: Vec<Handle> = doc
        .model
        .iter()
        .filter(|e| e.common.layer.eq_ignore_ascii_case(ERROR_MARKER_LAYER) || xdata_of(&e.common.xdata, XDATA_APP_ERR).is_some())
        .map(|e| e.handle)
        .collect();
    let count = to_remove.len();
    for h in to_remove {
        doc.remove_entity(h);
    }
    count
}

fn ensure_error_layer(doc: &mut Drawing) {
    doc.ensure_layer(ERROR_MARKER_LAYER);
    if let Some(layer) = doc.layer_mut(ERROR_MARKER_LAYER) {
        layer.color = Color::Index(1); // Red
        layer.plot = false;
        layer.description = "Topology cleansing error markers (reference only)".into();
    }
}

fn marker_common(marker: &ErrorMarker) -> Common {
    let mut common = Common { layer: ERROR_MARKER_LAYER.into(), color: Color::Index(1), ..Common::default() };
    let tags = [
        RawTag { code: 1000, value: sanitize_xdata_string(marker.kind.key()) },
        RawTag { code: 1000, value: sanitize_xdata_string(&marker.detail) },
    ];
    set_xdata_app(&mut common.xdata, XDATA_APP_ERR, Some(&tags));
    common
}

/// Replace any existing error markers with `markers` on `TL_CLEAN_ERRORS`.
pub fn write_error_markers(doc: &mut Drawing, markers: &[ErrorMarker]) -> usize {
    clear_error_markers(doc);
    if markers.is_empty() {
        return 0;
    }
    ensure_error_layer(doc);
    let mut written = 0usize;
    for marker in markers {
        let p = Vec3::new(marker.position.x, marker.position.y, 0.0);
        let common = marker_common(marker);
        if let Some(end) = marker.end {
            let b = Vec3::new(end.x, end.y, 0.0);
            if doc.add(&Space::Model, common, EntityKind::Line(Line { a: p, b })).is_ok() {
                written = written.saturating_add(1);
            }
        } else {
            let _ = doc.add(&Space::Model, common.clone(), EntityKind::Circle(Circle { center: p, radius: POINT_MARKER_RADIUS }));
            if doc.add(&Space::Model, common, EntityKind::Point(Point { p, angle: 0.0 })).is_ok() {
                written = written.saturating_add(1);
            }
        }
    }
    written
}
