//! Document adapter and per-drawing state bridging `cadcraft-doc` and `cadcraft-topology`.

pub mod entity_io;
pub mod error_markers;
pub mod writer;

use cadcraft_topology::{CleanReport, CleaningConfig, LayerTargetMode, ResolvedLayerTarget};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::Result;
use crate::cmd::bad;

/// Summary of the most recent planar topology build on a drawing.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TopologyBuildSummary {
    pub blocked: bool,
    pub message: String,
    pub face_count: usize,
    pub total_net_area: f64,
    pub open_boundary_count: usize,
    pub sdo_preview: String,
}

/// Per-drawing topology cleansing state stored on [`crate::DocState`].
#[derive(Clone, Debug, Default)]
pub struct TopologyDocState {
    pub target: LayerTargetMode,
    pub config: CleaningConfig,
    pub last_report: Option<CleanReport>,
    pub last_build: Option<TopologyBuildSummary>,
}

/// Parse a [`LayerTargetMode`] from command JSON parameters, falling back to `fallback` or default.
pub fn parse_target_mode(cmd: &str, p: &Value, fallback: Option<&LayerTargetMode>) -> Result<LayerTargetMode> {
    if let Some(target_val) = p.get("target")
        && !target_val.is_null()
    {
        return serde_json::from_value(target_val.clone()).map_err(|e| bad(cmd, format!("invalid `target`: {e}")));
    }
    if let Some(preset) = p.get("preset").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
        return Ok(LayerTargetMode::AtrPreset { code: preset.to_string() });
    }
    if p.get("allLayers").and_then(Value::as_bool) == Some(true) {
        return Ok(LayerTargetMode::AllLayers);
    }
    if let Some(layer) = p.get("layer").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
        let text_layer = p.get("textLayer").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
        return Ok(if layer == "*" { LayerTargetMode::AllLayers } else { LayerTargetMode::Custom { layer: layer.to_string(), text_layer } });
    }
    Ok(fallback.cloned().unwrap_or_default())
}

/// Parse a [`CleaningConfig`] from command JSON parameters, merging onto `fallback` or default.
pub fn parse_config(cmd: &str, p: &Value, fallback: Option<&CleaningConfig>) -> Result<CleaningConfig> {
    let mut cfg = fallback.copied().unwrap_or_default();
    if let Some(cfg_val) = p.get("config")
        && !cfg_val.is_null()
    {
        cfg = serde_json::from_value(cfg_val.clone()).map_err(|e| bad(cmd, format!("invalid `config`: {e}")))?;
    }
    if let Some(max_iter) = p.get("maxIterations").and_then(Value::as_u64) {
        cfg.max_iterations = (max_iter as usize).clamp(1, 256);
    }
    Ok(cfg.sanitized())
}

/// Convenience helper returning both the target mode and its resolved geometry/text layers.
pub fn resolve_target(cmd: &str, p: &Value, fallback: Option<&LayerTargetMode>) -> Result<(LayerTargetMode, ResolvedLayerTarget)> {
    let mode = parse_target_mode(cmd, p, fallback)?;
    let resolved = mode.resolve();
    Ok((mode, resolved))
}
