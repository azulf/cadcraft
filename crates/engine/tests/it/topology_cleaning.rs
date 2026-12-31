//! End-to-end integration tests for topology cleansing, pre-validation,
//! ATR/BPN presets, centroid generation, XDATA, and undo support.

use cadcraft_doc::{Common, Drawing, EntityKind, HAlign, Line, Space, VAlign, xdata_of};
use cadcraft_engine::Session;
use cadcraft_geom::Vec3;
use cadcraft_topology::{ERROR_MARKER_LAYER, XDATA_APP_TOPO};
use serde_json::json;

fn add_line(doc: &mut Drawing, layer: &str, a: (f64, f64), b: (f64, f64)) {
    doc.ensure_layer(layer);
    let common = Common { layer: layer.into(), ..Common::default() };
    let line = Line { a: Vec3::new(a.0, a.1, 0.0), b: Vec3::new(b.0, b.1, 0.0) };
    doc.add(&Space::Model, common, EntityKind::Line(line)).expect("add line");
}

#[test]
fn end_to_end_analyze_block_autoclean_undo_build_and_clear() {
    let mut doc = Drawing::new_metric();
    // 10x10 square on ATR/BPN layer 020100 with a small gap (undershoot 0.03m) and a stray short line
    add_line(&mut doc, "020100", (0.0, 0.0), (10.0, 0.0));
    add_line(&mut doc, "020100", (10.0, 0.0), (10.0, 10.0));
    add_line(&mut doc, "020100", (10.0, 10.0), (0.0, 10.0));
    add_line(&mut doc, "020100", (0.0, 10.0), (0.0, 0.03)); // undershoot gap
    add_line(&mut doc, "020100", (20.0, 20.0), (20.02, 20.0)); // short entity

    let mut session = Session::new();
    session.open_drawing(doc, "ParcelTest", None);

    // 1. Analyze detects errors and writes markers on TL_CLEAN_ERRORS
    let analyze = session.execute("topoanalyze", &json!({ "preset": "020100" })).expect("topoanalyze");
    assert!(analyze["report"]["summary"]["shortEntities"].as_u64().unwrap_or(0) >= 1);
    assert!(analyze["markersWritten"].as_u64().unwrap_or(0) >= 1);
    let marker_count = session
        .doc()
        .expect("doc")
        .model
        .iter()
        .filter(|e| e.common.layer.eq_ignore_ascii_case(ERROR_MARKER_LAYER))
        .count();
    assert!(marker_count >= 1);

    // 2. Build Topology is blocked by pre-validation gate
    let blocked = session.execute("topobuild", &json!({ "preset": "020100" })).expect("topobuild blocked");
    assert_eq!(blocked["blocked"], true);

    // 3. Auto clean repairs geometry and records an undoable step
    let before_count = session.doc().expect("doc").model.len();
    let cleaned = session.execute("topoautoclean", &json!({ "preset": "020100" })).expect("topoautoclean");
    assert_eq!(cleaned["report"]["summary"]["shortEntities"], 0);
    assert_eq!(cleaned["report"]["summary"]["undershootSegments"], 0);
    assert!(session.doc().expect("doc").model.len() < before_count);

    // Undo restores the pre-clean drawing, redo re-applies it
    session.execute("undo", &json!({})).expect("undo");
    assert_eq!(session.doc().expect("doc").model.len(), before_count);
    session.execute("redo", &json!({})).expect("redo");

    // 4. Build Topology succeeds and writes centered TEXT with TATALETAK_TOPO XDATA on 080201
    let built = session.execute("topobuild", &json!({ "preset": "020100", "textHeight": 1.2 })).expect("topobuild");
    assert_eq!(built["blocked"], false);
    assert_eq!(built["faceCount"], 1);
    let area = built["totalNetArea"].as_f64().unwrap_or(0.0);
    assert!((area - 100.0).abs() < 0.5, "expected ~100 m2 area, got {area}");
    assert_eq!(built["sdoPolygons"].as_array().map(Vec::len), Some(1));

    let centroid_texts: Vec<_> = session
        .doc()
        .expect("doc")
        .model
        .iter()
        .filter(|e| e.common.layer == "080201" && xdata_of(&e.common.xdata, XDATA_APP_TOPO).is_some())
        .collect();
    assert_eq!(centroid_texts.len(), 1);
    if let EntityKind::Text(t) = &centroid_texts[0].kind {
        assert_eq!(t.halign, HAlign::Middle);
        assert_eq!(t.valign, VAlign::Middle);
        assert_eq!(t.value, "-");
    } else {
        panic!("expected TEXT centroid entity");
    }

    // 5. Clear markers leaves zero entities on TL_CLEAN_ERRORS
    session.execute("topoclearmarkers", &json!({})).expect("topoclearmarkers");
    let left = session
        .doc()
        .expect("doc")
        .model
        .iter()
        .filter(|e| e.common.layer.eq_ignore_ascii_case(ERROR_MARKER_LAYER))
        .count();
    assert_eq!(left, 0);
}

#[test]
fn crossing_lines_commit_as_separate_selectable_line_entities() {
    let mut doc = Drawing::new_metric();
    add_line(&mut doc, "0", (0.0, 5.0), (10.0, 5.0));
    add_line(&mut doc, "0", (5.0, 0.0), (5.0, 10.0));

    let mut session = Session::new();
    session.open_drawing(doc, "CrossSplitTest", None);

    let res = session.execute("topoautoclean", &json!({ "layer": "0" })).expect("topoautoclean");
    assert_eq!(res["report"]["summary"]["crosses"], 0);

    let lines: Vec<_> = session
        .doc()
        .expect("doc")
        .model
        .iter()
        .filter(|e| e.common.layer == "0" && matches!(e.kind, EntityKind::Line(_)))
        .collect();
    assert_eq!(lines.len(), 4, "expected 4 separate LINE entities split at (5, 5)");
}

#[test]
fn grid_2x2_small_boxes_keep_all_four_centroids_centered_inside_each_box() {
    let mut doc = Drawing::new_metric();
    // 2x2 grid of 2x1 boxes: [0..2]x[0..1], [2..4]x[0..1], [0..2]x[1..2], [2..4]x[1..2]
    add_line(&mut doc, "0", (0.0, 0.0), (4.0, 0.0));
    add_line(&mut doc, "0", (0.0, 1.0), (4.0, 1.0));
    add_line(&mut doc, "0", (0.0, 2.0), (4.0, 2.0));
    add_line(&mut doc, "0", (0.0, 0.0), (0.0, 2.0));
    add_line(&mut doc, "0", (2.0, 0.0), (2.0, 2.0));
    add_line(&mut doc, "0", (4.0, 0.0), (4.0, 2.0));

    let mut session = Session::new();
    session.open_drawing(doc, "Grid2x2Test", None);

    session.execute("topoautoclean", &json!({ "layer": "0" })).expect("topoautoclean");
    let built = session.execute("topobuild", &json!({ "layer": "0", "textHeight": 1.0 })).expect("topobuild");
    assert_eq!(built["blocked"], false);
    assert_eq!(built["faceCount"], 4);

    let texts: Vec<_> = session
        .doc()
        .expect("doc")
        .model
        .iter()
        .filter_map(|e| match &e.kind {
            EntityKind::Text(t) if xdata_of(&e.common.xdata, XDATA_APP_TOPO).is_some() => Some(t),
            _ => None,
        })
        .collect();
    assert_eq!(texts.len(), 4);
    for t in &texts {
        assert_eq!(t.halign, HAlign::Middle);
        assert_eq!(t.valign, VAlign::Middle);
        assert!(t.height <= 0.45, "expected auto-fitted height <= 0.45, got {}", t.height);
    }

    let boxes = [(0.0, 0.0, 2.0, 1.0), (2.0, 0.0, 4.0, 1.0), (0.0, 1.0, 2.0, 2.0), (2.0, 1.0, 4.0, 2.0)];
    for (x0, y0, x1, y1) in boxes {
        let count = texts
            .iter()
            .filter(|t| {
                let p = t.justify_point();
                p.x > x0 && p.x < x1 && p.y > y0 && p.y < y1
            })
            .count();
        assert_eq!(count, 1, "expected exactly 1 centroid inside ({x0},{y0})-({x1},{y1})");
    }
}
