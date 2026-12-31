//! Topology cleansing, mandatory 10-variable pre-validation, planar topology build,
//! and ATR/BPN preset commands (headless & GUI accessible via `Session::execute`).

use std::sync::Arc;

use cadcraft_topology::{
    ATR_PRESETS, CleaningSession, DEFAULT_CENTROID_TEXT_HEIGHT, ERROR_MARKER_LAYER, HashCleanWorker, LayerTargetMode, TopologyEngine,
    TopologyOutcome,
};
use serde_json::{Value, json};

use super::{CommandSpec, bool_or, f64_or};
use crate::topology::{TopologyBuildSummary, TopologyDocState, entity_io, error_markers, parse_config, resolve_target, writer};
use crate::{Result, Session};

const MENU_ROOT: &str = "Tools";
const MENU_GROUP: &str = "Topology";

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::new("topoclean", "Topology Clean & Build...", run_topoclean_info)
            .menu(&[MENU_ROOT, MENU_GROUP, "Topology Clean & Build..."])
            .alias(&["tl_panel", "tl_clean"])
            .params("{} → {presets, layers, state}")
            .report_only(),
        CommandSpec::new("topoanalyze", "Analyze Geometry", run_analyze)
            .menu(&[MENU_ROOT, MENU_GROUP, "Analyze Geometry"])
            .alias(&["tl_analyze"])
            .params("{target?, preset?, layer?, textLayer?, allLayers?, config?} → {target, report, markersWritten}")
            .report_only(),
        CommandSpec::new("toporeclean", "Reclean (1 Step)", run_reclean)
            .menu(&[MENU_ROOT, MENU_GROUP, "Reclean (1 Step)"])
            .alias(&["tl_reclean"])
            .params("{target?, preset?, layer?, textLayer?, allLayers?, config?} → {target, changes, report}"),
        CommandSpec::new("topoautoclean", "Auto Clean", run_autoclean)
            .menu(&[MENU_ROOT, MENU_GROUP, "Auto Clean"])
            .alias(&["tl_autoclean"])
            .params("{target?, preset?, layer?, textLayer?, allLayers?, config?, maxIterations?} → {target, report}"),
        CommandSpec::new("topobuild", "Build Topology", run_build)
            .menu(&[MENU_ROOT, MENU_GROUP, "Build Topology"])
            .alias(&["tl_topology"])
            .params(
                "{target?, preset?, layer?, textLayer?, allLayers?, config?, bypassPreValidation?: bool, textHeight?: f64} → {blocked, message?, target, faceCount?, totalNetArea?, faces?, preValidation, sdoPoints?, sdoPolygons?}",
            ),
        CommandSpec::new("topoclearmarkers", "Clear Error Markers", run_clear_markers)
            .menu(&[MENU_ROOT, MENU_GROUP, "Clear Error Markers"])
            .alias(&["tl_clear_markers"])
            .params("{} → {removed}"),
        CommandSpec::new("topopresets", "Topology ATR/BPN Presets", run_presets)
            .alias(&["tl_presets", "tl_refresh_layers"])
            .params("{} → {presets, layers}")
            .report_only(),
        // Quick ATR/BPN cleansing presets
        CommandSpec::new("topocleanall", "Auto Clean All Layers", |s, p| run_autoclean_preset(s, p, LayerTargetMode::AllLayers))
            .alias(&["tl_clean_all"]),
        CommandSpec::new("topocleanbidang", "Auto Clean Bidang Tanah", |s, p| {
            run_autoclean_preset(s, p, LayerTargetMode::AtrPreset { code: "020100".into() })
        })
        .alias(&["tl_clean_bidang"]),
        CommandSpec::new("topocleandenah", "Auto Clean Denah / Apartemen", |s, p| {
            run_autoclean_preset(s, p, LayerTargetMode::AtrPreset { code: "021000".into() })
        })
        .alias(&["tl_clean_denah"]),
        CommandSpec::new("topocleanbangunan", "Auto Clean Bangunan", |s, p| {
            run_autoclean_preset(s, p, LayerTargetMode::AtrPreset { code: "070100".into() })
        })
        .alias(&["tl_clean_bangunan"]),
        CommandSpec::new("topocleanrincikan", "Auto Clean Bidang Rincikan", |s, p| {
            run_autoclean_preset(s, p, LayerTargetMode::AtrPreset { code: "lb_rincikan".into() })
        })
        .alias(&["tl_clean_rincikan"]),
        CommandSpec::new("topocleanjalan", "Auto Clean Tepi Jalan", |s, p| {
            run_autoclean_preset(s, p, LayerTargetMode::AtrPreset { code: "040100".into() })
        })
        .alias(&["tl_clean_jalan"]),
        CommandSpec::new("topocleanhidro", "Auto Clean Hidrologi", |s, p| {
            run_autoclean_preset(s, p, LayerTargetMode::AtrPreset { code: "030100".into() })
        })
        .alias(&["tl_clean_hidro"]),
        // Quick ATR/BPN build topology presets
        CommandSpec::new("topobuildbidang", "Build Topology Bidang Tanah", |s, p| {
            run_build_preset(s, p, LayerTargetMode::AtrPreset { code: "020100".into() })
        })
        .alias(&["tl_topo_bidang"]),
        CommandSpec::new("topobuilddenah", "Build Topology Denah / Apartemen", |s, p| {
            run_build_preset(s, p, LayerTargetMode::AtrPreset { code: "021000".into() })
        })
        .alias(&["tl_topo_denah"]),
        CommandSpec::new("topobuildbangunan", "Build Topology Bangunan", |s, p| {
            run_build_preset(s, p, LayerTargetMode::AtrPreset { code: "070100".into() })
        })
        .alias(&["tl_topo_bangunan"]),
        CommandSpec::new("topobuildrincikan", "Build Topology Bidang Rincikan", |s, p| {
            run_build_preset(s, p, LayerTargetMode::AtrPreset { code: "lb_rincikan".into() })
        })
        .alias(&["tl_topo_rincikan"]),
    ]
}

fn drawing_layers(s: &Session) -> Result<Vec<String>> {
    let doc = s.doc()?;
    Ok(doc.layers.iter().map(|l| l.name.clone()).filter(|n| !n.eq_ignore_ascii_case(ERROR_MARKER_LAYER)).collect())
}

fn run_presets(s: &mut Session, _p: &Value) -> Result<Value> {
    let layers = drawing_layers(s)?;
    Ok(json!({ "presets": ATR_PRESETS, "layers": layers }))
}

fn run_topoclean_info(s: &mut Session, _p: &Value) -> Result<Value> {
    let layers = drawing_layers(s)?;
    let state = s.state()?.topology.clone().unwrap_or_default();
    Ok(json!({
        "presets": ATR_PRESETS,
        "layers": layers,
        "target": state.target,
        "config": state.config,
        "lastReport": state.last_report,
        "lastBuild": state.last_build,
    }))
}

fn run_analyze(s: &mut Session, p: &Value) -> Result<Value> {
    let prev = s.state()?.topology.clone();
    let (mode, target) = resolve_target("topoanalyze", p, prev.as_ref().map(|t| &t.target))?;
    let config = parse_config("topoanalyze", p, prev.as_ref().map(|t| &t.config))?;

    let (polylines, _, _) = entity_io::read_model_geometry(s.doc()?, &target);
    let report = HashCleanWorker::analyze(&polylines, &config);

    let markers_written = {
        let st = s.state_mut()?;
        let doc = Arc::make_mut(&mut st.doc);
        let written = error_markers::write_error_markers(doc, &report.markers);
        st.topology = Some(TopologyDocState {
            target: mode,
            config,
            last_report: Some(report.clone()),
            last_build: prev.and_then(|t| t.last_build),
        });
        written
    };

    s.echo(format!("Topology analyze ({}): {} error(s) across {} entity(ies).", target.label, report.summary.total(), report.stats.entities));
    Ok(json!({ "target": target, "report": report, "markersWritten": markers_written }))
}

fn run_reclean(s: &mut Session, p: &Value) -> Result<Value> {
    let prev = s.state()?.topology.clone();
    let (mode, target) = resolve_target("toporeclean", p, prev.as_ref().map(|t| &t.target))?;
    let config = parse_config("toporeclean", p, prev.as_ref().map(|t| &t.config))?;

    let (polylines, handles, _) = entity_io::read_model_geometry(s.doc()?, &target);
    let mut session = CleaningSession::new(polylines, config);
    let (report, changes) = session.step_clean();
    let cleaned = session.into_polylines();

    {
        let st = s.state_mut()?;
        let doc = Arc::make_mut(&mut st.doc);
        if changes > 0 {
            writer::commit_cleaned_polylines(doc, &handles, &cleaned);
        }
        error_markers::write_error_markers(doc, &report.markers);
        st.topology = Some(TopologyDocState {
            target: mode,
            config,
            last_report: Some(report.clone()),
            last_build: prev.and_then(|t| t.last_build),
        });
    }

    s.echo(format!("Topology reclean ({}): {changes} fix(es), {} remaining.", target.label, report.summary.total()));
    Ok(json!({ "target": target, "changes": changes, "report": report }))
}

fn run_autoclean(s: &mut Session, p: &Value) -> Result<Value> {
    let prev = s.state()?.topology.clone();
    let (mode, target) = resolve_target("topoautoclean", p, prev.as_ref().map(|t| &t.target))?;
    let config = parse_config("topoautoclean", p, prev.as_ref().map(|t| &t.config))?;
    execute_autoclean(s, mode, target, config, prev.and_then(|t| t.last_build))
}

fn run_autoclean_preset(s: &mut Session, p: &Value, mode: LayerTargetMode) -> Result<Value> {
    let prev = s.state()?.topology.clone();
    let config = parse_config("topoautoclean", p, prev.as_ref().map(|t| &t.config))?;
    let target = mode.resolve();
    execute_autoclean(s, mode, target, config, prev.and_then(|t| t.last_build))
}

fn execute_autoclean(
    s: &mut Session,
    mode: LayerTargetMode,
    target: cadcraft_topology::ResolvedLayerTarget,
    config: cadcraft_topology::CleaningConfig,
    last_build: Option<TopologyBuildSummary>,
) -> Result<Value> {
    let (polylines, handles, _) = entity_io::read_model_geometry(s.doc()?, &target);
    let mut session = CleaningSession::new(polylines, config);
    let report = session.clean_automatically();
    let cleaned = session.into_polylines();

    {
        let st = s.state_mut()?;
        let doc = Arc::make_mut(&mut st.doc);
        writer::commit_cleaned_polylines(doc, &handles, &cleaned);
        error_markers::write_error_markers(doc, &report.markers);
        st.topology = Some(TopologyDocState { target: mode, config, last_report: Some(report.clone()), last_build });
    }

    s.echo(format!("Topology auto clean ({}): {} remaining after {} pass(es).", target.label, report.summary.total(), report.iterations_run));
    Ok(json!({ "target": target, "report": report }))
}

fn run_build(s: &mut Session, p: &Value) -> Result<Value> {
    let prev = s.state()?.topology.clone();
    let (mode, target) = resolve_target("topobuild", p, prev.as_ref().map(|t| &t.target))?;
    let config = parse_config("topobuild", p, prev.as_ref().map(|t| &t.config))?;
    let bypass = bool_or(p, "bypassPreValidation", false);
    let text_height = f64_or(p, "textHeight", DEFAULT_CENTROID_TEXT_HEIGHT);
    execute_build(s, mode, target, config, bypass, text_height)
}

fn run_build_preset(s: &mut Session, p: &Value, mode: LayerTargetMode) -> Result<Value> {
    let prev = s.state()?.topology.clone();
    let config = parse_config("topobuild", p, prev.as_ref().map(|t| &t.config))?;
    let bypass = bool_or(p, "bypassPreValidation", false);
    let text_height = f64_or(p, "textHeight", DEFAULT_CENTROID_TEXT_HEIGHT);
    let target = mode.resolve();
    execute_build(s, mode, target, config, bypass, text_height)
}

fn execute_build(
    s: &mut Session,
    mode: LayerTargetMode,
    target: cadcraft_topology::ResolvedLayerTarget,
    config: cadcraft_topology::CleaningConfig,
    bypass: bool,
    text_height: f64,
) -> Result<Value> {
    let (polylines, _, text_seeds) = entity_io::read_model_geometry(s.doc()?, &target);
    let outcome = TopologyEngine::generate_with_prevalidation(&polylines, &text_seeds, &config, bypass);

    match outcome {
        TopologyOutcome::Blocked { pre_validation, message } => {
            let markers_written = {
                let st = s.state_mut()?;
                let doc = Arc::make_mut(&mut st.doc);
                let written = error_markers::write_error_markers(doc, &pre_validation.report.markers);
                let summary = TopologyBuildSummary {
                    blocked: true,
                    message: message.clone(),
                    face_count: 0,
                    total_net_area: 0.0,
                    open_boundary_count: pre_validation.open_boundary_count,
                    sdo_preview: String::new(),
                };
                st.topology =
                    Some(TopologyDocState { target: mode, config, last_report: Some(pre_validation.report.clone()), last_build: Some(summary) });
                written
            };
            s.echo(message.clone());
            Ok(json!({
                "blocked": true,
                "message": message,
                "target": target,
                "markersWritten": markers_written,
                "preValidation": pre_validation,
            }))
        }
        TopologyOutcome::Built { faces, pre_validation, sdo_points, sdo_polygons } => {
            let total_net_area: f64 = faces.iter().map(|f| f.net_area).sum();
            let sdo_preview = sdo_polygons.first().map(|g| g.to_sql()).unwrap_or_default();
            let message = format!("Built {} face(s), total net area {:.3} m².", faces.len(), total_net_area);

            {
                let st = s.state_mut()?;
                let doc = Arc::make_mut(&mut st.doc);
                error_markers::clear_error_markers(doc);
                writer::commit_topology_centroids(doc, &faces, &target.text_layer, text_height);
                let summary = TopologyBuildSummary {
                    blocked: false,
                    message: message.clone(),
                    face_count: faces.len(),
                    total_net_area,
                    open_boundary_count: pre_validation.open_boundary_count,
                    sdo_preview,
                };
                st.topology =
                    Some(TopologyDocState { target: mode, config, last_report: Some(pre_validation.report.clone()), last_build: Some(summary) });
            }

            s.echo(format!("Topology build ({}): {message}", target.label));
            Ok(json!({
                "blocked": false,
                "message": message,
                "target": target,
                "faceCount": faces.len(),
                "totalNetArea": total_net_area,
                "faces": faces,
                "preValidation": pre_validation,
                "sdoPoints": sdo_points,
                "sdoPolygons": sdo_polygons,
            }))
        }
    }
}

fn run_clear_markers(s: &mut Session, _p: &Value) -> Result<Value> {
    let removed = {
        let st = s.state_mut()?;
        let doc = Arc::make_mut(&mut st.doc);
        error_markers::clear_error_markers(doc)
    };
    s.echo(format!("Cleared {removed} topology error marker(s)."));
    Ok(json!({ "removed": removed }))
}
