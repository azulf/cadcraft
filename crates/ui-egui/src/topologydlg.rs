//! Floating pop-up window for Topology Cleansing, 10-Variable Pre-Validation,
//! ATR/BPN Presets, Planar Topology Building, and SDO Preview.
//!
//! All drawing mutations execute strictly through registered engine commands
//! (`app.run("topo*", ...)`) so headless CLI, MCP, and GUI share identical behavior.

use cadcraft_topology::{
    ATR_PRESETS, CleanErrorKind, CleanReport, CleanVariableDiagnostic, CleaningConfig, DEFAULT_CENTROID_TEXT_HEIGHT, ERROR_MARKER_LAYER,
    LayerTargetMode, ProgressTone, find_atr_preset,
};
use egui::{Color32, RichText, Stroke, vec2};
use serde_json::{Value, json};

use crate::CadApp;
use crate::theme::Tokens;

/// Target layer selection tab inside the pop-up dialog.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TargetKind {
    #[default]
    AtrPreset,
    DrawingLayer,
    Custom,
    AllLayers,
}

/// UI state for the floating Topology Clean & Build dialog.
#[derive(Clone, Debug)]
pub struct State {
    pub target_kind: TargetKind,
    pub selected_preset_code: String,
    pub selected_drawing_layer: String,
    pub custom_layer: String,
    pub custom_text_layer: String,
    pub config: CleaningConfig,
    pub bypass_pre_validation: bool,
    pub centroid_text_height: f64,
    pub drawing_layers: Vec<String>,
    pub last_report: Option<CleanReport>,
    pub last_build_message: Option<String>,
    pub last_face_count: usize,
    pub last_total_area: f64,
    pub last_sdo_preview: String,
    pub last_blocked: bool,
    pub last_doc_uid: Option<u64>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            target_kind: TargetKind::AtrPreset,
            selected_preset_code: "020100".into(),
            selected_drawing_layer: "0".into(),
            custom_layer: "020100".into(),
            custom_text_layer: "080201".into(),
            config: CleaningConfig::default(),
            bypass_pre_validation: false,
            centroid_text_height: DEFAULT_CENTROID_TEXT_HEIGHT,
            drawing_layers: vec!["0".into()],
            last_report: None,
            last_build_message: None,
            last_face_count: 0,
            last_total_area: 0.0,
            last_sdo_preview: String::new(),
            last_blocked: false,
            last_doc_uid: None,
        }
    }
}

impl State {
    fn target_mode(&self) -> LayerTargetMode {
        match self.target_kind {
            TargetKind::AtrPreset => LayerTargetMode::AtrPreset { code: self.selected_preset_code.clone() },
            TargetKind::DrawingLayer => LayerTargetMode::DrawingLayer { layer: self.selected_drawing_layer.clone(), text_layer: None },
            TargetKind::Custom => {
                let text = self.custom_text_layer.trim();
                LayerTargetMode::Custom {
                    layer: self.custom_layer.clone(),
                    text_layer: if text.is_empty() { None } else { Some(text.to_string()) },
                }
            }
            TargetKind::AllLayers => LayerTargetMode::AllLayers,
        }
    }

    fn command_params(&self, include_build_opts: bool) -> Value {
        let mut obj = json!({
            "target": self.target_mode(),
            "config": self.config.sanitized(),
        });
        if include_build_opts {
            obj["bypassPreValidation"] = json!(self.bypass_pre_validation);
            obj["textHeight"] = json!(self.centroid_text_height);
        }
        obj
    }

    fn apply_doc_snapshot(&mut self, doc_uid: u64, doc_state: Option<&cadcraft_engine::topology::TopologyDocState>) {
        if self.last_doc_uid == Some(doc_uid) {
            return;
        }
        self.last_doc_uid = Some(doc_uid);
        self.last_report = doc_state.and_then(|s| s.last_report.clone());
        if let Some(build) = doc_state.and_then(|s| s.last_build.as_ref()) {
            self.last_blocked = build.blocked;
            self.last_build_message = Some(build.message.clone());
            self.last_face_count = build.face_count;
            self.last_total_area = build.total_net_area;
            self.last_sdo_preview = build.sdo_preview.clone();
        } else {
            self.last_blocked = false;
            self.last_build_message = None;
            self.last_face_count = 0;
            self.last_total_area = 0.0;
            self.last_sdo_preview.clear();
        }
    }
}

/// Refresh available non-marker layers from the active drawing into dialog state.
pub fn sync_layers(app: &mut CadApp) {
    if let Ok(doc) = app.session.doc() {
        let mut layers: Vec<String> =
            doc.layers.iter().map(|l| l.name.clone()).filter(|n| !n.eq_ignore_ascii_case(ERROR_MARKER_LAYER)).collect();
        if layers.is_empty() {
            layers.push("0".into());
        }
        if !layers.iter().any(|l| l == &app.topology_dlg.selected_drawing_layer)
            && let Some(first) = layers.first()
        {
            app.topology_dlg.selected_drawing_layer = first.clone();
        }
        app.topology_dlg.drawing_layers = layers;
    }
    if let Ok(st) = app.session.state() {
        let uid = st.uid;
        let topo = st.topology.clone();
        app.topology_dlg.apply_doc_snapshot(uid, topo.as_ref());
    }
}

fn pull_result_state(app: &mut CadApp) {
    if let Ok(st) = app.session.state()
        && let Some(topo) = &st.topology
    {
        app.topology_dlg.last_doc_uid = Some(st.uid);
        app.topology_dlg.last_report = topo.last_report.clone();
        if let Some(build) = &topo.last_build {
            app.topology_dlg.last_blocked = build.blocked;
            app.topology_dlg.last_build_message = Some(build.message.clone());
            app.topology_dlg.last_face_count = build.face_count;
            app.topology_dlg.last_total_area = build.total_net_area;
            app.topology_dlg.last_sdo_preview = build.sdo_preview.clone();
        }
    }
}

/// Draw the floating `Topology Clean & Build` pop-up window.
pub fn dialog(app: &mut CadApp, ctx: &egui::Context, open: &mut bool) {
    if let Ok(st) = app.session.state() {
        let uid = st.uid;
        let topo = st.topology.clone();
        app.topology_dlg.apply_doc_snapshot(uid, topo.as_ref());
    }

    let other_layers_have_entities = app.session.doc().is_ok_and(|doc| {
        doc.model.iter().any(|e| doc.is_visible(e) && !e.common.layer.eq_ignore_ascii_case(ERROR_MARKER_LAYER))
    });
    let tokens = Tokens::get();
    let mut pending_action: Option<&'static str> = None;
    let mut do_sync = false;

    egui::Window::new(crate::tl!("Topology Clean & Build"))
        .id(egui::Id::unique("Topology Clean & Build"))
        .default_width(760.0)
        .min_width(580.0)
        .resizable(true)
        .open(open)
        .show(ctx, |ui| {
            egui::ScrollArea::vertical().max_height((ctx.content_rect().height() - 90.0).max(260.0)).show(ui, |ui| {
                draw_target_section(ui, &mut app.topology_dlg, &mut do_sync);
                ui.separator();
                draw_rules_section(ui, &mut app.topology_dlg);
                ui.separator();
                draw_progress_section(ui, &app.topology_dlg, other_layers_have_entities, tokens);
                ui.add_space(6.0);
                draw_actions_row(ui, &mut pending_action, &mut do_sync);
                ui.separator();
                draw_diagnostics_table(ui, &app.topology_dlg, tokens);
                draw_build_result(ui, &app.topology_dlg, tokens);
            });
        });

    if do_sync {
        sync_layers(app);
    }
    if let Some(cmd) = pending_action {
        let params = if cmd == "topoclearmarkers" {
            json!({})
        } else {
            app.topology_dlg.command_params(cmd == "topobuild")
        };
        let _ = app.run(cmd, params);
        pull_result_state(app);
        sync_layers(app);
    }
}

fn draw_target_section(ui: &mut egui::Ui, state: &mut State, do_sync: &mut bool) {
    ui.heading(crate::tl!("Target Layer"));
    ui.horizontal_wrapped(|ui| {
        ui.radio_value(&mut state.target_kind, TargetKind::AtrPreset, crate::tl!("ATR/BPN Preset"));
        ui.radio_value(&mut state.target_kind, TargetKind::DrawingLayer, crate::tl!("Drawing Layer"));
        ui.radio_value(&mut state.target_kind, TargetKind::Custom, crate::tl!("Custom Layer"));
        ui.radio_value(&mut state.target_kind, TargetKind::AllLayers, crate::tl!("All Layers (*)"));
    });

    match state.target_kind {
        TargetKind::AtrPreset => {
            let current = find_atr_preset(&state.selected_preset_code);
            let selected_label = current.map_or_else(
                || state.selected_preset_code.clone(),
                |p| format!("{} — {} ({})", p.code, p.name, p.text_layer.unwrap_or("no text")),
            );
            ui.horizontal(|ui| {
                let lbl = ui.label(crate::tl!("Preset"));
                let combo = egui::ComboBox::from_id_salt("topo_atr_preset").width(360.0).selected_text(selected_label).show_ui(ui, |ui| {
                    for p in ATR_PRESETS {
                        let text = format!("{} — {} [{}]", p.code, p.name, p.category);
                        ui.selectable_value(&mut state.selected_preset_code, p.code.into(), text);
                    }
                });
                combo.response.labelled_by(lbl.id);
            });
        }
        TargetKind::DrawingLayer => {
            ui.horizontal(|ui| {
                let lbl = ui.label(crate::tl!("Layer"));
                let combo = egui::ComboBox::from_id_salt("topo_drawing_layer")
                    .width(260.0)
                    .selected_text(&state.selected_drawing_layer)
                    .show_ui(ui, |ui| {
                        for name in &state.drawing_layers {
                            ui.selectable_value(&mut state.selected_drawing_layer, name.clone(), name);
                        }
                    });
                combo.response.labelled_by(lbl.id);
                if ui.button(crate::tl!("Sync Layers")).clicked() {
                    *do_sync = true;
                }
            });
        }
        TargetKind::Custom => {
            ui.horizontal(|ui| {
                let g_lbl = ui.label(crate::tl!("Geometry Layer"));
                ui.add(egui::TextEdit::singleline(&mut state.custom_layer).desired_width(160.0)).labelled_by(g_lbl.id);
                let t_lbl = ui.label(crate::tl!("Text Layer"));
                ui.add(egui::TextEdit::singleline(&mut state.custom_text_layer).desired_width(160.0)).labelled_by(t_lbl.id);
            });
        }
        TargetKind::AllLayers => {
            ui.label(crate::tl!("All visible non-marker model-space layers (*) will be processed."));
        }
    }
}

fn draw_rules_section(ui: &mut egui::Ui, state: &mut State) {
    egui::CollapsingHeader::new(crate::tl!("10-Variable Cleansing Rules & Tolerances")).default_open(false).show(ui, |ui| {
        let f = &mut state.config.flags;
        egui::Grid::new("topo_flags_grid").num_columns(2).spacing([20.0, 4.0]).show(ui, |ui| {
            ui.checkbox(&mut f.short_entities, crate::tl!("Short Entities"));
            ui.checkbox(&mut f.duplicates, crate::tl!("Duplicates"));
            ui.checkbox(&mut f.pseudonodes, crate::tl!("Pseudonodes"));
            ui.checkbox(&mut f.short_segments, crate::tl!("Short Segments"));
            ui.checkbox(&mut f.anti_pseudonodes, crate::tl!("Anti-Pseudonodes (T-junction)"));
            ui.checkbox(&mut f.clusters, crate::tl!("Clusters"));
            ui.checkbox(&mut f.dangles, crate::tl!("Dangles"));
            ui.checkbox(&mut f.overlaps, crate::tl!("Overlaps"));
            ui.checkbox(&mut f.undershoot_segments, crate::tl!("Undershoot Segments"));
            ui.checkbox(&mut f.crosses, crate::tl!("Crosses"));
        });
        ui.add_space(6.0);
        let c = &mut state.config;
        egui::Grid::new("topo_tol_grid").num_columns(4).spacing([10.0, 4.0]).show(ui, |ui| {
            add_tol_field(ui, crate::tl!("Short Entity"), &mut c.short_entity_threshold);
            add_tol_field(ui, crate::tl!("Short Segment"), &mut c.short_segment_threshold);
            ui.end_row();
            add_tol_field(ui, crate::tl!("Dangle"), &mut c.dangle_threshold);
            add_tol_field(ui, crate::tl!("Cluster"), &mut c.cluster_threshold);
            ui.end_row();
            add_tol_field(ui, crate::tl!("Undershoot"), &mut c.undershoot_threshold);
            add_tol_field(ui, crate::tl!("Overlap Prox."), &mut c.overlap_proximity_threshold);
            ui.end_row();
            add_tol_field(ui, crate::tl!("Centroid Height"), &mut state.centroid_text_height);
            ui.label(crate::tl!("Max Passes"));
            ui.add(egui::DragValue::new(&mut c.max_iterations).range(1..=256));
        });
        ui.checkbox(&mut state.bypass_pre_validation, crate::tl!("Bypass Pre-Validation Errors when building topology"));
    });
}

fn add_tol_field(ui: &mut egui::Ui, label: &str, value: &mut f64) {
    let lbl = ui.label(label);
    ui.add(egui::DragValue::new(value).speed(0.005).range(0.0001..=1000.0).fixed_decimals(4)).labelled_by(lbl.id);
}

fn progress_color(tone: ProgressTone, tokens: Tokens) -> Color32 {
    match tone {
        ProgressTone::Idle => tokens.control,
        ProgressTone::Running => tokens.accent,
        ProgressTone::CleanSuccess => tokens.snap,
        ProgressTone::RemainingWarnings => tokens.warn,
        ProgressTone::ValidationError => tokens.grip_hot,
    }
}

fn draw_progress_section(ui: &mut egui::Ui, state: &State, other_layers_have_entities: bool, tokens: Tokens) {
    let (pct, stage, tone, entities, vertices, segments, markers) = match &state.last_report {
        Some(r) => (
            r.progress.percent,
            r.progress.stage.as_str(),
            r.progress.tone,
            r.stats.entities,
            r.stats.vertices,
            r.stats.segments,
            r.stats.error_markers,
        ),
        None => (0, "Idle — run Analyze to validate geometry", ProgressTone::Idle, 0, 0, 0, 0),
    };

    let bar_color = progress_color(tone, tokens);
    let desired = vec2(ui.available_width().max(200.0), 20.0);
    let (rect, _) = ui.allocate_exact_size(desired, egui::Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, 3.0, tokens.field);
    let fill_w = rect.width() * (f32::from(pct.min(100)) / 100.0);
    if fill_w > 0.0 {
        let fill_rect = egui::Rect::from_min_size(rect.min, vec2(fill_w, rect.height()));
        painter.rect_filled(fill_rect, 3.0, bar_color);
    }
    painter.rect_stroke(rect, 3.0, Stroke::new(1.0, tokens.border), egui::StrokeKind::Inside);
    painter.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        format!("{pct}% — {stage}"),
        egui::FontId::proportional(11.5),
        tokens.text,
    );

    let gate_label = if state.last_report.is_none() {
        "IDLE"
    } else if state.last_blocked {
        "BLOCKED"
    } else if state.last_report.as_ref().is_some_and(|r| r.summary.is_clean()) {
        "PASSED"
    } else {
        "NEEDS CLEAN"
    };
    ui.add_space(4.0);
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(format!("Entities: {entities}")).small().color(tokens.text_dim));
        ui.label(RichText::new(format!("Vertices: {vertices}")).small().color(tokens.text_dim));
        ui.label(RichText::new(format!("Segments: {segments}")).small().color(tokens.text_dim));
        ui.label(RichText::new(format!("Error Markers: {markers}")).small().color(tokens.text_dim));
        ui.label(RichText::new(format!("Pre-Validation Gate: {gate_label}")).small().strong().color(bar_color));
    });
    if state.last_report.is_some() && entities == 0 && other_layers_have_entities {
        ui.label(
            RichText::new(crate::tl!("0 entities on selected target layer — switch Target Layer to Drawing Layer or All Layers (*)"))
                .small()
                .color(tokens.warn),
        );
    }
}

fn draw_actions_row(ui: &mut egui::Ui, pending_action: &mut Option<&'static str>, do_sync: &mut bool) {
    ui.horizontal_wrapped(|ui| {
        if ui.button(crate::tl!("Analyze")).clicked() {
            *pending_action = Some("topoanalyze");
        }
        if ui.button(crate::tl!("Reclean")).clicked() {
            *pending_action = Some("toporeclean");
        }
        if ui.button(crate::tl!("Auto Clean")).clicked() {
            *pending_action = Some("topoautoclean");
        }
        if ui.button(crate::tl!("Build Topology")).clicked() {
            *pending_action = Some("topobuild");
        }
        if ui.button(crate::tl!("Clear Markers")).clicked() {
            *pending_action = Some("topoclearmarkers");
        }
        if ui.button(crate::tl!("Sync Layers")).clicked() {
            *do_sync = true;
        }
    });
}

fn default_idle_diagnostics(cfg: &CleaningConfig) -> Vec<CleanVariableDiagnostic> {
    CleanErrorKind::ALL
        .into_iter()
        .map(|k| CleanVariableDiagnostic {
            variable: k.key().into(),
            count: 0,
            threshold: cfg.threshold_display(k),
            status: "Idle".into(),
            sample_location: "-".into(),
            description: k.description().into(),
        })
        .collect()
}

fn draw_diagnostics_table(ui: &mut egui::Ui, state: &State, tokens: Tokens) {
    ui.label(RichText::new(crate::tl!("10-Variable Diagnostic Report")).strong());
    let rows = state.last_report.as_ref().map_or_else(|| default_idle_diagnostics(&state.config), |r| r.diagnostics.clone());
    egui::Grid::new("topo_diag_table").striped(true).num_columns(6).spacing([12.0, 4.0]).show(ui, |ui| {
        for header in ["Variable", "Count", "Threshold", "Status", "Sample / Location", "Description"] {
            ui.label(RichText::new(header).strong().color(tokens.text_dim));
        }
        ui.end_row();
        for row in rows {
            let status_color = match row.status.as_str() {
                "OK" => tokens.snap,
                "Error" => tokens.grip_hot,
                "Skipped" => tokens.text_faint,
                _ => tokens.text_dim,
            };
            ui.label(RichText::new(&row.variable).monospace().small());
            ui.label(RichText::new(row.count.to_string()).small());
            ui.label(RichText::new(&row.threshold).small());
            ui.label(RichText::new(&row.status).small().strong().color(status_color));
            ui.label(RichText::new(&row.sample_location).monospace().small());
            ui.label(RichText::new(&row.description).small().color(tokens.text_dim));
            ui.end_row();
        }
    });
}

fn draw_build_result(ui: &mut egui::Ui, state: &State, tokens: Tokens) {
    let Some(msg) = &state.last_build_message else { return };
    ui.separator();
    let color = if state.last_blocked { tokens.grip_hot } else { tokens.snap };
    ui.label(RichText::new(msg).strong().color(color));
    if !state.last_blocked && state.last_face_count > 0 {
        ui.label(format!("Faces: {}  |  Total Net Area: {:.3} m²", state.last_face_count, state.last_total_area));
        if !state.last_sdo_preview.is_empty() {
            egui::CollapsingHeader::new(crate::tl!("SDO_GEOMETRY Preview (First Face)")).default_open(false).show(ui, |ui| {
                ui.add(egui::TextEdit::multiline(&mut state.last_sdo_preview.as_str()).desired_width(f32::INFINITY).font(egui::TextStyle::Monospace));
            });
        }
    }
}
