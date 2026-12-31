//! Integration tests for `cadcraft-topology`.

use cadcraft_topology::{
    ATR_PRESETS, CleanErrorKind, CleanProgress, CleaningConfig, CleaningSession, HashCleanWorker, LayerTargetMode, Point2, Polyline2, ProgressTone,
    SdoGeometry, TextSeed, TopologyEngine, TopologyOutcome, find_atr_preset, point_in_ring,
};

fn rect(id: u64, layer: &str, x0: f64, y0: f64, x1: f64, y1: f64) -> Polyline2 {
    Polyline2::new(
        id,
        layer,
        vec![Point2::new(x0, y0), Point2::new(x1, y0), Point2::new(x1, y1), Point2::new(x0, y1)],
        true,
    )
}

#[test]
fn presets_contain_expected_atr_bpn_entries() {
    assert_eq!(ATR_PRESETS.len(), 16);
    let bidang = find_atr_preset("020100").expect("bidang preset");
    assert_eq!(bidang.text_layer, Some("080201"));

    let resolved = LayerTargetMode::AtrPreset { code: "lb_rincikan".into() }.resolve();
    assert_eq!(resolved.geometry_layer.as_deref(), Some("lb_rincikan"));
    assert_eq!(resolved.text_layer, "tn_rincikan");

    let all = LayerTargetMode::AllLayers.resolve();
    assert!(all.geometry_layer.is_none());
}

#[test]
fn detects_and_repairs_short_entity_and_short_segment() {
    let cfg = CleaningConfig::default();
    let polys = vec![
        Polyline2::new(1, "020100", vec![Point2::new(0.0, 0.0), Point2::new(0.02, 0.0)], false),
        Polyline2::new(
            2,
            "020100",
            vec![Point2::new(10.0, 0.0), Point2::new(10.005, 0.0), Point2::new(20.0, 0.0)],
            false,
        ),
    ];

    let report = HashCleanWorker::analyze(&polys, &cfg);
    assert_eq!(report.summary.short_entities, 1);
    assert_eq!(report.summary.short_segments, 1);
    assert_eq!(report.diagnostics.len(), 10);

    let (cleaned, changes) = HashCleanWorker::clean_once(polys, &cfg);
    assert!(changes >= 2);
    assert_eq!(cleaned.len(), 1);
    assert_eq!(cleaned[0].vertices.len(), 2);
}

#[test]
fn detects_and_merges_clusters_and_duplicates() {
    let cfg = CleaningConfig::default();
    let polys = vec![
        Polyline2::new(1, "020100", vec![Point2::new(0.0, 0.0), Point2::new(10.0, 0.0)], false),
        // Reversed duplicate
        Polyline2::new(2, "020100", vec![Point2::new(10.0, 0.0), Point2::new(0.0, 0.0)], false),
        // Cluster within 0.05m of (10, 0)
        Polyline2::new(3, "020100", vec![Point2::new(10.02, 0.01), Point2::new(10.0, 10.0)], false),
    ];

    let report = HashCleanWorker::analyze(&polys, &cfg);
    assert_eq!(report.summary.duplicates, 1);
    assert_eq!(report.summary.clusters, 1);

    let mut session = CleaningSession::new(polys, cfg);
    let final_report = session.clean_automatically();
    assert_eq!(final_report.summary.duplicates, 0);
    assert_eq!(final_report.summary.clusters, 0);
}

#[test]
fn detects_and_fixes_crosses_and_anti_pseudonodes() {
    let cfg = CleaningConfig::default();
    let polys = vec![
        Polyline2::new(1, "020100", vec![Point2::new(0.0, 5.0), Point2::new(10.0, 5.0)], false),
        Polyline2::new(2, "020100", vec![Point2::new(5.0, 0.0), Point2::new(5.0, 10.0)], false),
        Polyline2::new(3, "020100", vec![Point2::new(2.0, 5.0), Point2::new(2.0, 12.0)], false),
    ];

    let report = HashCleanWorker::analyze(&polys, &cfg);
    assert_eq!(report.summary.crosses, 1);
    assert_eq!(report.summary.anti_pseudonodes, 1);

    let (cleaned, changes) = HashCleanWorker::clean_once(polys, &cfg);
    assert!(changes >= 2);
    let after = HashCleanWorker::analyze(&cleaned, &cfg);
    assert_eq!(after.summary.crosses, 0);
    assert_eq!(after.summary.anti_pseudonodes, 0);
}

#[test]
fn detects_and_fixes_overlap_undershoot_dangle_and_pseudonode() {
    let cfg = CleaningConfig::default();
    let overlap_pair = vec![
        Polyline2::new(1, "020100", vec![Point2::new(0.0, 0.0), Point2::new(10.0, 0.0)], false),
        Polyline2::new(2, "020100", vec![Point2::new(4.0, 0.0), Point2::new(14.0, 0.0)], false),
    ];
    assert_eq!(HashCleanWorker::analyze(&overlap_pair, &cfg).summary.overlaps, 1);
    let (ov_clean, _) = HashCleanWorker::clean_once(overlap_pair, &cfg);
    assert_eq!(HashCleanWorker::analyze(&ov_clean, &cfg).summary.overlaps, 0);

    let undershoot_pair = vec![
        Polyline2::new(1, "020100", vec![Point2::new(0.0, 0.0), Point2::new(10.0, 0.0)], false),
        Polyline2::new(2, "020100", vec![Point2::new(5.0, 0.03), Point2::new(5.0, 10.0)], false),
    ];
    assert_eq!(HashCleanWorker::analyze(&undershoot_pair, &cfg).summary.undershoot_segments, 1);
    let (us_clean, _) = HashCleanWorker::clean_once(undershoot_pair, &cfg);
    assert_eq!(HashCleanWorker::analyze(&us_clean, &cfg).summary.undershoot_segments, 0);

    let dangle_set = vec![
        rect(1, "020100", 0.0, 0.0, 10.0, 10.0),
        Polyline2::new(2, "020100", vec![Point2::new(10.0, 5.0), Point2::new(10.03, 5.0)], false),
    ];
    let mut no_us = cfg;
    no_us.flags.undershoot_segments = false;
    no_us.flags.anti_pseudonodes = false;
    no_us.flags.short_entities = false;
    assert_eq!(HashCleanWorker::analyze(&dangle_set, &no_us).summary.dangles, 1);
    let (dg_clean, _) = HashCleanWorker::clean_once(dangle_set, &no_us);
    assert_eq!(HashCleanWorker::analyze(&dg_clean, &no_us).summary.dangles, 0);

    let pseudo_pair = vec![
        Polyline2::new(1, "020100", vec![Point2::new(0.0, 0.0), Point2::new(5.0, 0.0)], false),
        Polyline2::new(2, "020100", vec![Point2::new(5.0, 0.0), Point2::new(10.0, 0.0)], false),
    ];
    assert_eq!(HashCleanWorker::analyze(&pseudo_pair, &cfg).summary.pseudonodes, 1);
    let (ps_clean, _) = HashCleanWorker::clean_once(pseudo_pair, &cfg);
    assert_eq!(HashCleanWorker::analyze(&ps_clean, &cfg).summary.pseudonodes, 0);
    assert_eq!(ps_clean.len(), 1);
}

#[test]
fn cleaning_session_emits_progress_and_converges() {
    let cfg = CleaningConfig::default();
    let polys = vec![
        Polyline2::new(1, "020100", vec![Point2::new(0.0, 0.0), Point2::new(10.0, 0.0)], false),
        Polyline2::new(2, "020100", vec![Point2::new(10.0, 0.0), Point2::new(10.0, 10.0)], false),
        Polyline2::new(3, "020100", vec![Point2::new(10.0, 10.0), Point2::new(0.0, 10.0)], false),
        Polyline2::new(4, "020100", vec![Point2::new(0.0, 10.0), Point2::new(0.0, 0.0)], false),
        // Short stray entity
        Polyline2::new(5, "020100", vec![Point2::new(20.0, 20.0), Point2::new(20.01, 20.0)], false),
    ];

    let mut events: Vec<CleanProgress> = Vec::new();
    let mut session = CleaningSession::new(polys, cfg);
    let report = session.clean_automatically_with_progress(|p| events.push(p));

    assert!(report.summary.is_clean());
    assert!(report.converged);
    assert_eq!(report.progress.tone, ProgressTone::CleanSuccess);
    assert!(events.len() >= 2);
    assert_eq!(events.first().map(|p| p.percent), Some(0));
    assert_eq!(events.last().map(|p| p.percent), Some(100));
    assert_eq!(session.polylines().len(), 1);
    assert!(session.polylines()[0].closed);
}

#[test]
fn topology_prevalidation_blocks_dirty_and_builds_clean_adjacent_parcels() {
    let cfg = CleaningConfig::default();
    let dirty = vec![
        Polyline2::new(1, "020100", vec![Point2::new(0.0, 5.0), Point2::new(10.0, 5.0)], false),
        Polyline2::new(2, "020100", vec![Point2::new(5.0, 0.0), Point2::new(5.0, 10.0)], false),
    ];
    let blocked = TopologyEngine::generate_with_prevalidation(&dirty, &[], &cfg, false);
    match blocked {
        TopologyOutcome::Blocked { pre_validation, .. } => {
            assert!(!pre_validation.passed);
            assert_eq!(pre_validation.report.progress.tone, ProgressTone::ValidationError);
            assert_eq!(pre_validation.report.summary.count_for(CleanErrorKind::Cross), 1);
        }
        TopologyOutcome::Built { .. } => panic!("expected pre-validation to block dirty geometry"),
    }

    // Two adjacent 10x10 parcels sharing edge x=10: auto-clean deduplicates the shared edge
    let overlapping_parcels = vec![rect(1, "020100", 0.0, 0.0, 10.0, 10.0), rect(2, "020100", 10.0, 0.0, 20.0, 10.0)];
    let mut session = CleaningSession::new(overlapping_parcels, cfg);
    let cleaned_report = session.clean_automatically();
    assert!(cleaned_report.summary.is_clean(), "expected clean adjacent parcels, got {:?}", cleaned_report.summary);
    let clean = session.into_polylines();

    let seeds = vec![TextSeed { id: 10, layer: "080201".into(), position: Point2::new(5.0, 5.0), content: "NIB-001".into() }];
    let built = TopologyEngine::generate_with_prevalidation(&clean, &seeds, &cfg, false);
    match built {
        TopologyOutcome::Built { faces, sdo_points, sdo_polygons, .. } => {
            assert_eq!(faces.len(), 2);
            assert_eq!(sdo_points.len(), 2);
            assert_eq!(sdo_polygons.len(), 2);
            assert!(faces.iter().all(|f| (f.net_area - 100.0).abs() < 1e-6));
            assert!(faces.iter().any(|f| f.label == "NIB-001"));
            assert!(faces.iter().any(|f| f.label == "-"));
            assert!(faces.iter().all(|f| point_in_ring(f.centroid, &f.outer_ring)));
        }
        TopologyOutcome::Blocked { message, .. } => panic!("expected built outcome, got blocked: {message}"),
    }
}

#[test]
fn l_shape_centroid_stays_strictly_inside_polygon() {
    let cfg = CleaningConfig::default();
    let l_shape = Polyline2::new(
        1,
        "020100",
        vec![
            Point2::new(0.0, 0.0),
            Point2::new(10.0, 0.0),
            Point2::new(10.0, 2.0),
            Point2::new(2.0, 2.0),
            Point2::new(2.0, 10.0),
            Point2::new(0.0, 10.0),
        ],
        true,
    );
    let outcome = TopologyEngine::generate_with_prevalidation(&[l_shape], &[], &cfg, false);
    match outcome {
        TopologyOutcome::Built { faces, .. } => {
            assert_eq!(faces.len(), 1);
            let f = &faces[0];
            assert!((f.net_area - 36.0).abs() < 1e-6);
            assert!(point_in_ring(f.centroid, &f.outer_ring), "centroid {:?} must be inside L-shape", f.centroid);
        }
        TopologyOutcome::Blocked { message, .. } => panic!("unexpected block: {message}"),
    }
}

#[test]
fn island_hole_subtracts_area_and_keeps_outer_centroid_outside_hole() {
    let cfg = CleaningConfig::default();
    let outer = rect(1, "020100", 0.0, 0.0, 20.0, 20.0);
    let inner = rect(2, "020100", 6.0, 6.0, 14.0, 14.0);
    let outcome = TopologyEngine::generate_with_prevalidation(&[outer, inner], &[], &cfg, false);
    match outcome {
        TopologyOutcome::Built { faces, sdo_polygons, .. } => {
            assert_eq!(faces.len(), 2);
            let outer_face = faces.iter().find(|f| f.gross_area > 300.0).expect("outer face");
            let inner_face = faces.iter().find(|f| f.gross_area < 100.0).expect("inner face");
            assert_eq!(outer_face.holes.len(), 1);
            assert!((outer_face.gross_area - 400.0).abs() < 1e-6);
            assert!((outer_face.net_area - 336.0).abs() < 1e-6);
            assert!(point_in_ring(outer_face.centroid, &outer_face.outer_ring));
            assert!(!point_in_ring(outer_face.centroid, &outer_face.holes[0]));
            assert!(point_in_ring(inner_face.centroid, &inner_face.outer_ring));

            let sdo = sdo_polygons.iter().find(|g| g.elem_info.len() == 6).expect("polygon with hole");
            assert_eq!(sdo.gtype, 2003);
            assert_eq!(sdo.elem_info[1], 1003);
            assert_eq!(sdo.elem_info[4], 2003);
            assert!(sdo.to_sql().contains("MDSYS.SDO_GEOMETRY(2003"));
        }
        TopologyOutcome::Blocked { message, .. } => panic!("unexpected block: {message}"),
    }

    let pt_sql = SdoGeometry::point_2001(Point2::new(1.5, 2.5), Some(4326)).to_sql();
    assert!(pt_sql.contains("MDSYS.SDO_GEOMETRY(2001, 4326"));
}

#[test]
fn crossing_and_t_junction_split_into_separate_entities_and_trim_short_overshoot() {
    let cfg = CleaningConfig::default();

    // Two crossing lines split into 4 separate 2-vertex entities meeting at (5, 5).
    let cross_pair = vec![
        Polyline2::new(1, "0", vec![Point2::new(0.0, 5.0), Point2::new(10.0, 5.0)], false),
        Polyline2::new(2, "0", vec![Point2::new(5.0, 0.0), Point2::new(5.0, 10.0)], false),
    ];
    let mut cross_session = CleaningSession::new(cross_pair, cfg);
    let cross_report = cross_session.clean_automatically();
    assert_eq!(cross_report.summary.crosses, 0);
    assert_eq!(cross_report.summary.pseudonodes, 0);
    assert_eq!(cross_session.polylines().len(), 4);
    assert!(cross_session.polylines().iter().all(|pl| !pl.closed && pl.vertices.len() == 2));

    // Closed rectangle crossed by a line with a 2m left overshoot and a 0.03m short right overshoot:
    // - Short 0.03m right overshoot is automatically trimmed away.
    // - Long 2m left overshoot (-2, 5) -> (0, 5) stays as its own separate deletable entity.
    // - Rectangle splits at (0, 5) and (10, 5) into separate top & bottom entities.
    let rect_and_line = vec![
        rect(1, "020100", 0.0, 0.0, 10.0, 10.0),
        Polyline2::new(2, "020100", vec![Point2::new(-2.0, 5.0), Point2::new(10.03, 5.0)], false),
    ];
    let mut rect_session = CleaningSession::new(rect_and_line, cfg);
    let rect_report = rect_session.clean_automatically();
    assert_eq!(rect_report.summary.crosses, 0);
    assert_eq!(rect_report.summary.dangles, 0);
    assert_eq!(rect_report.summary.short_entities, 0);

    let polys = rect_session.polylines();
    let has_left_overshoot = polys.iter().any(|pl| {
        !pl.closed
            && pl.vertices.len() == 2
            && ((pl.vertices[0].dist(Point2::new(-2.0, 5.0)) < 1e-6 && pl.vertices[1].dist(Point2::new(0.0, 5.0)) < 1e-6)
                || (pl.vertices[1].dist(Point2::new(-2.0, 5.0)) < 1e-6 && pl.vertices[0].dist(Point2::new(0.0, 5.0)) < 1e-6))
    });
    assert!(has_left_overshoot, "expected separate left overshoot entity (-2,5)->(0,5), got {polys:?}");
    let has_right_overshoot = polys.iter().any(|pl| pl.vertices.iter().any(|v| v.x > 10.01));
    assert!(!has_right_overshoot, "short right overshoot should be trimmed away, got {polys:?}");
    assert!(polys.len() >= 4, "expected rectangle top/bottom, interior chord, and left overshoot; got {polys:?}");
}

#[test]
fn centroid_stays_centered_on_wide_tapered_and_concave_u_shapes() {
    let cfg = CleaningConfig::default();

    // 1. Wide slightly-tapered trapezoid: centroid must stay dead-center (not drift to ~75% X).
    let trap = Polyline2::new(
        1,
        "0",
        vec![Point2::new(0.0, 0.0), Point2::new(10.0, 0.0), Point2::new(10.0, 4.2), Point2::new(0.0, 3.8)],
        true,
    );
    match TopologyEngine::generate_with_prevalidation(&[trap], &[], &cfg, false) {
        TopologyOutcome::Built { faces, .. } => {
            let c = faces[0].centroid;
            assert!(c.x > 4.5 && c.x < 5.5, "trapezoid centroid X drifted: {c:?}");
            assert!(c.y > 1.7 && c.y < 2.3, "trapezoid centroid Y drifted: {c:?}");
        }
        TopologyOutcome::Blocked { message, .. } => panic!("unexpected block: {message}"),
    }

    // 2. Concave U-shape: centroid must stay inside the solid U (never in empty middle bay (3..7, 3..10)).
    let u_shape = Polyline2::new(
        2,
        "0",
        vec![
            Point2::new(0.0, 0.0),
            Point2::new(10.0, 0.0),
            Point2::new(10.0, 10.0),
            Point2::new(7.0, 10.0),
            Point2::new(7.0, 3.0),
            Point2::new(3.0, 3.0),
            Point2::new(3.0, 10.0),
            Point2::new(0.0, 10.0),
        ],
        true,
    );
    match TopologyEngine::generate_with_prevalidation(&[u_shape], &[], &cfg, false) {
        TopologyOutcome::Built { faces, .. } => {
            let f = &faces[0];
            assert!(point_in_ring(f.centroid, &f.outer_ring), "U-shape centroid {:?} must be inside polygon", f.centroid);
            let in_bay = f.centroid.x > 3.0 && f.centroid.x < 7.0 && f.centroid.y > 3.0;
            assert!(!in_bay, "U-shape centroid {:?} must not sit inside the open bay", f.centroid);
        }
        TopologyOutcome::Blocked { message, .. } => panic!("unexpected block: {message}"),
    }

    // 3. Pinched hourglass (two 4x4 lobes connected by a thin 0.2m neck): centroid must sit in a wide lobe.
    let hourglass = Polyline2::new(
        3,
        "0",
        vec![
            Point2::new(0.0, 0.0),
            Point2::new(4.0, 0.0),
            Point2::new(4.0, 1.9),
            Point2::new(5.0, 1.9),
            Point2::new(5.0, 0.0),
            Point2::new(9.0, 0.0),
            Point2::new(9.0, 4.0),
            Point2::new(5.0, 4.0),
            Point2::new(5.0, 2.1),
            Point2::new(4.0, 2.1),
            Point2::new(4.0, 4.0),
            Point2::new(0.0, 4.0),
        ],
        true,
    );
    match TopologyEngine::generate_with_prevalidation(&[hourglass], &[], &cfg, false) {
        TopologyOutcome::Built { faces, .. } => {
            let c = faces[0].centroid;
            assert!(point_in_ring(c, &faces[0].outer_ring), "hourglass centroid {c:?} must be inside polygon");
            assert!(c.x < 4.0 || c.x > 5.0, "hourglass centroid {c:?} should sit in a wide lobe, not the thin neck");
        }
        TopologyOutcome::Blocked { message, .. } => panic!("unexpected block: {message}"),
    }
}
