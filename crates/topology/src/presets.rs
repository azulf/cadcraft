//! ATR/BPN (GeoKKP) cadastral layer presets and flexible target-layer resolution.

use serde::{Deserialize, Serialize};

/// Definition of a standard Indonesian ATR/BPN layer preset.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AtrPreset {
    pub code: &'static str,
    pub name: &'static str,
    pub geometry_layer: &'static str,
    pub text_layer: Option<&'static str>,
    pub category: &'static str,
}

/// 16 standard ATR/BPN GeoKKP geometry presets and their companion text layers.
pub const ATR_PRESETS: &[AtrPreset] = &[
    AtrPreset { code: "020100", name: "Bidang Tanah", geometry_layer: "020100", text_layer: Some("080201"), category: "Persil" },
    AtrPreset { code: "020200", name: "Bidang Hak Pengelolaan", geometry_layer: "020200", text_layer: Some("080202"), category: "Persil" },
    AtrPreset { code: "020300", name: "Bidang Tanah Wakaf", geometry_layer: "020300", text_layer: Some("080203"), category: "Persil" },
    AtrPreset { code: "020400", name: "Bidang Tanah Milik Adat", geometry_layer: "020400", text_layer: Some("080204"), category: "Persil" },
    AtrPreset { code: "020500", name: "Bidang Tanah Negara", geometry_layer: "020500", text_layer: Some("080205"), category: "Persil" },
    AtrPreset { code: "020600", name: "Bidang Tanah Kas Desa", geometry_layer: "020600", text_layer: Some("080206"), category: "Persil" },
    AtrPreset { code: "021000", name: "Apartemen / Denah Sarusun", geometry_layer: "021000", text_layer: Some("080210"), category: "Bangunan" },
    AtrPreset { code: "070100", name: "Bangunan", geometry_layer: "070100", text_layer: Some("080701"), category: "Bangunan" },
    AtrPreset { code: "lb_rincikan", name: "Bidang Rincikan", geometry_layer: "lb_rincikan", text_layer: Some("tn_rincikan"), category: "Persil" },
    AtrPreset { code: "040100", name: "Tepi Jalan", geometry_layer: "040100", text_layer: Some("080401"), category: "Transportasi" },
    AtrPreset { code: "030100", name: "Hidrologi / Sungai", geometry_layer: "030100", text_layer: Some("080301"), category: "Perairan" },
    AtrPreset { code: "010100", name: "Batas Administrasi Desa", geometry_layer: "010100", text_layer: Some("080101"), category: "Administrasi" },
    AtrPreset { code: "010200", name: "Batas Administrasi Kecamatan", geometry_layer: "010200", text_layer: Some("080102"), category: "Administrasi" },
    AtrPreset {
        code: "010300",
        name: "Batas Administrasi Kabupaten/Kota",
        geometry_layer: "010300",
        text_layer: Some("080103"),
        category: "Administrasi",
    },
    AtrPreset { code: "050100", name: "Rel Kereta Api", geometry_layer: "050100", text_layer: Some("080501"), category: "Transportasi" },
    AtrPreset { code: "060100", name: "Kontur / Topografi", geometry_layer: "060100", text_layer: None, category: "Topografi" },
];

/// Look up an ATR/BPN preset by code or geometry layer name (case-insensitive).
pub fn find_atr_preset(code: &str) -> Option<&'static AtrPreset> {
    let key = code.trim();
    ATR_PRESETS.iter().find(|p| p.code.eq_ignore_ascii_case(key) || p.geometry_layer.eq_ignore_ascii_case(key))
}

/// How target geometry and companion centroid text layers are selected.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "camelCase")]
pub enum LayerTargetMode {
    AtrPreset {
        code: String,
    },
    DrawingLayer {
        layer: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text_layer: Option<String>,
    },
    Custom {
        layer: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text_layer: Option<String>,
    },
    AllLayers,
}

impl Default for LayerTargetMode {
    fn default() -> Self {
        Self::AtrPreset { code: "020100".into() }
    }
}

/// Concrete resolved target layer specification used by adapters and commands.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedLayerTarget {
    /// `None` means all visible non-marker layers (`*`).
    pub geometry_layer: Option<String>,
    pub text_layer: String,
    pub label: String,
}

impl LayerTargetMode {
    pub fn resolve(&self) -> ResolvedLayerTarget {
        match self {
            Self::AtrPreset { code } => {
                if let Some(p) = find_atr_preset(code) {
                    let text_layer = p.text_layer.map(str::to_string).unwrap_or_else(|| format!("{}_TOPO_TEXT", p.geometry_layer));
                    ResolvedLayerTarget {
                        geometry_layer: Some(p.geometry_layer.to_string()),
                        text_layer,
                        label: format!("{} ({})", p.name, p.code),
                    }
                } else {
                    let clean = code.trim();
                    let geom = if clean.is_empty() { "020100" } else { clean };
                    ResolvedLayerTarget {
                        geometry_layer: Some(geom.to_string()),
                        text_layer: format!("{geom}_TOPO_TEXT"),
                        label: format!("Preset {geom}"),
                    }
                }
            }
            Self::DrawingLayer { layer, text_layer } | Self::Custom { layer, text_layer } => {
                let geom = layer.trim();
                if geom.is_empty() || geom == "*" {
                    let txt = text_layer.as_deref().map(str::trim).filter(|s| !s.is_empty()).unwrap_or("TL_TOPO_TEXT");
                    return ResolvedLayerTarget { geometry_layer: None, text_layer: txt.to_string(), label: "All Layers (*)".into() };
                }
                let txt = text_layer
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .or_else(|| find_atr_preset(geom).and_then(|p| p.text_layer.map(str::to_string)))
                    .unwrap_or_else(|| format!("{geom}_TOPO_TEXT"));
                ResolvedLayerTarget { geometry_layer: Some(geom.to_string()), text_layer: txt, label: format!("Layer {geom}") }
            }
            Self::AllLayers => ResolvedLayerTarget { geometry_layer: None, text_layer: "TL_TOPO_TEXT".into(), label: "All Layers (*)".into() },
        }
    }
}
