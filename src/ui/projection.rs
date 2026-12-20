//! Read-only product values. Action tokens are opaque decimal strings, never JS numbers.
use crate::domain::{
    capture::{FrameRate, FrameSize},
    render::{DitherMode, RendererSettings, ScalerChoice, ScalerKernel},
};
use crate::media::{
    frame_generation::{FrameGenerationMode, FrameGenerationStatus, FrameGenerationUnavailable},
    render_catalog::{self, RendererCapabilities, RendererCatalogError},
};
use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub(crate) enum SessionKind {
    #[serde(rename = "capture")]
    Capture,
    #[serde(rename = "qualification-video")]
    QualificationVideo,
}
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Snapshot {
    pub schema: u32,
    #[serde(rename = "session_kind")]
    pub session_kind: SessionKind,
    pub state_token: String,
    pub generation: String,
    pub product_phase: String,
    pub gate_phase: String,
    pub paused: bool,
    pub opening: bool,
    pub closing: bool,
    pub can_edit_selection: bool,
    pub can_restart: bool,
    pub can_reconnect: bool,
    pub can_toggle_pause: bool,
    pub can_set_gain: bool,
    pub selection_revision: String,
    pub selection: Option<Selection>,
    pub applied: Option<Selection>,
    pub last_valid: Option<Selection>,
    pub live: Live,
    pub stream_stats: Option<StreamStats>,
    pub catalog: Catalog,
    pub renderer: Renderer,
    pub output: Output,
    pub recovery: Recovery,
    pub settings: Settings,
    pub frame_generation: FrameGeneration,
    pub diagnostics: Diagnostics,
    pub intent_error: Option<IntentError>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FrameGeneration {
    pub state_token: String,
    pub probe_generation: String,
    pub probing: bool,
    pub requested: FrameGenerationMode,
    pub performance: bool,
    pub upscaling: bool,
    /// Both profile switches require the same verified capture and probe.
    pub performance_enabled: bool,
    pub status: FrameGenerationStatus,
    pub rows: Vec<FrameGenerationRow>,
    pub gpu_selector: Option<FrameGenerationGpuSelector>,
    pub install: RifeInstall,
}

pub(crate) const FRAME_GENERATION_GPU_OFF_HINT: &str =
    "Set Frame generation to Off before changing the Vulkan GPU.";

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FrameGenerationGpuSelector {
    pub candidates: Vec<FrameGenerationGpu>,
    pub selected: Option<[u8; 16]>,
    pub enabled: bool,
    pub requires_off: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct FrameGenerationGpu {
    pub uuid: [u8; 16],
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub(crate) enum RifeInstall {
    Checking,
    Available { error: Option<String> },
    Installing,
    Installed,
    Unavailable { error: Option<String> },
}

impl Default for RifeInstall {
    fn default() -> Self {
        Self::Unavailable { error: None }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FrameGenerationRow {
    pub mode: FrameGenerationMode,
    pub enabled: bool,
    pub gpu_name: Option<String>,
    pub unavailable: Option<FrameGenerationUnavailable>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Diagnostics {
    pub status: &'static str,
    pub path: String,
    pub message: &'static str,
    pub has_problem: bool,
    pub dropped_events: String,
    pub oversized_records: String,
    pub oversized_reports: String,
    pub folder_state: &'static str,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Selection {
    pub source_key: String,
    pub source_label: String,
    pub source_available: bool,
    pub size: Option<Size>,
    pub rate: Option<Rate>,
    pub format_policy: &'static str,
    pub manual_format_key: String,
    pub requested_format_label: String,
    pub resolved_format_label: String,
    pub audio_enabled: bool,
    pub audio_input_key: String,
    pub audio_input_label: String,
    pub renderer: RendererSettings,
}
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct StreamStats {
    pub live_fps: Option<f64>,
    pub identity_text: String,
    pub input_policy: String,
    pub size: Size,
    pub rate: Rate,
    pub resolved_input: String,
    pub audio_enabled: bool,
    pub audio_input_label: String,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct Size {
    pub width: u32,
    pub height: u32,
}
impl From<FrameSize> for Size {
    fn from(value: FrameSize) -> Self {
        Self {
            width: value.width(),
            height: value.height(),
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct Rate {
    pub numerator: u32,
    pub denominator: u32,
    pub text: String,
}
impl From<FrameRate> for Rate {
    fn from(value: FrameRate) -> Self {
        Self {
            numerator: value.numerator(),
            denominator: value.denominator(),
            text: format!("{}/{}", value.numerator(), value.denominator()),
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct Rational {
    pub numerator: u32,
    pub denominator: u32,
}
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Catalog {
    pub revision: String,
    pub busy: bool,
    pub error: String,
    pub source_rows: Vec<SourceRow>,
    pub selected_source_key: String,
    pub format_rows: Vec<FormatRow>,
    pub size_rows: Vec<SizeRow>,
    pub rate_rows: Vec<RateRow>,
    pub size_ranges: Vec<SizeRange>,
    pub interval_ranges: Vec<IntervalRange>,
    pub audio_input_rows: Vec<AudioInputRow>,
    pub selected_audio_input_key: String,
    pub capability_status: String,
    pub capability_reason: String,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SourceRow {
    pub key: String,
    pub label: String,
    pub detail: String,
    pub eligible: bool,
    pub reason: String,
    pub vendor_id: String,
    pub product_id: String,
    pub topology: String,
    pub serial: Option<String>,
    pub node_label: String,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct FormatRow {
    pub key: String,
    pub label: String,
    pub fourcc: String,
    pub eligible: bool,
    pub reason: String,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct SizeRow {
    pub key: String,
    pub label: String,
    pub width: u32,
    pub height: u32,
    pub eligible: bool,
    pub reason: String,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct RateRow {
    pub key: String,
    pub label: String,
    pub numerator: u32,
    pub denominator: u32,
    pub exact: String,
    pub eligible: bool,
    pub reason: String,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SizeRange {
    pub format_key: String,
    pub kind: &'static str,
    pub min: Size,
    pub max: Size,
    pub step_width: Option<u32>,
    pub step_height: Option<u32>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct IntervalRange {
    pub format_key: String,
    pub kind: &'static str,
    pub min: Rational,
    pub max: Rational,
    pub step: Option<Rational>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct AudioInputRow {
    pub key: String,
    pub label: String,
    pub eligible: bool,
    pub reason: String,
}
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Live {
    pub source_label: String,
    pub size_label: String,
    pub rate_label: String,
    pub format_label: String,
    pub audio_status: String,
    pub audio_diagnostic: String,
    pub playback_status: String,
    pub volume_percent: i32,
    pub muted: bool,
}
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub(crate) struct Renderer {
    pub available: bool,
    pub error: String,
    pub fields: Vec<RenderFieldRow>,
    pub notice: String,
}
#[derive(Clone, Debug, PartialEq, Serialize)]
pub(crate) struct RenderFieldRow {
    pub key: &'static str,
    pub label: String,
    #[serde(rename = "type")]
    pub field_type: &'static str,
    pub choices: Vec<Choice>,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub step: Option<f64>,
    pub notice: String,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct Choice {
    pub key: String,
    pub label: String,
    pub eligible: bool,
    pub reason: String,
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Output {
    pub revision: String,
    pub rows: Vec<OutputRow>,
    pub selected_key: String,
    pub selected_label: String,
    pub effective_label: String,
    pub status: String,
    pub needs_action: bool,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct OutputRow {
    pub key: String,
    pub label: String,
    pub name: String,
    pub eligible: bool,
    pub reason: String,
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct Recovery {
    pub evidence: String,
    pub stage: String,
    pub candidates: Vec<RecoveryRow>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct RecoveryRow {
    pub key: String,
    pub label: String,
    pub detail: String,
    pub eligible: bool,
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Settings {
    pub status: String,
    pub attention: String,
    pub path: String,
    pub refused: bool,
    pub startup_reason: String,
    pub close_dialog: String,
    pub reset_token: String,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct IntentError {
    pub code: &'static str,
    pub action: &'static str,
    pub field: &'static str,
    pub message: String,
}

pub(super) fn treatments(
    capabilities: &Result<RendererCapabilities, RendererCatalogError>,
) -> Renderer {
    let available = capabilities.is_ok();
    let error = capabilities
        .as_ref()
        .err()
        .map(ToString::to_string)
        .unwrap_or_default();
    let mut fields = Vec::new();
    for (key, label) in [
        ("scale", "Upscaling"),
        ("cscale", "Chroma"),
        ("dscale", "Downscaling"),
    ] {
        let mut choices = Vec::new();
        if key != "scale" {
            choices.push(Choice {
                key: "auto".into(),
                label: "Auto · inherit".into(),
                eligible: available,
                reason: error.clone(),
            });
        }
        for kernel in ScalerKernel::ALL {
            let mut values = RendererSettings::default().values();
            match key {
                "scale" => values.scale = *kernel,
                "cscale" => values.cscale = ScalerChoice::Kernel(*kernel),
                _ => values.dscale = ScalerChoice::Kernel(*kernel),
            }
            let settings = RendererSettings::new(values).expect("validated kernel");
            let result = capabilities
                .as_ref()
                .map_err(ToString::to_string)
                .and_then(|caps| {
                    render_catalog::compile_renderer(&settings, caps)
                        .map(|_| ())
                        .map_err(|e| e.to_string())
                });
            choices.push(Choice {
                key: kernel.as_str().into(),
                label: kernel.as_str().into(),
                eligible: result.is_ok(),
                reason: result.err().unwrap_or_default(),
            });
        }
        fields.push(RenderFieldRow {
            key,
            label: label.into(),
            field_type: "choice",
            choices,
            min: None,
            max: None,
            step: None,
            notice: String::new(),
        });
    }
    fields.push(RenderFieldRow {
        key: "dither",
        label: "Dithering".into(),
        field_type: "choice",
        choices: DitherMode::ALL
            .iter()
            .map(|mode| Choice {
                key: mode.as_str().into(),
                label: mode.as_str().into(),
                eligible: available,
                reason: error.clone(),
            })
            .collect(),
        min: None,
        max: None,
        step: None,
        notice: String::new(),
    });
    for (key, label, field_type, min, max, step) in [
        (
            "scale_antiring",
            "Anti-ringing",
            "number",
            Some(0.0),
            Some(1.0),
            Some(0.05),
        ),
        ("deband", "Debanding", "boolean", None, None, None),
        (
            "deband_iterations",
            "Iterations",
            "integer",
            Some(0.0),
            Some(16.0),
            Some(1.0),
        ),
        (
            "deband_grain",
            "Grain",
            "number",
            Some(0.0),
            Some(4096.0),
            Some(1.0),
        ),
        (
            "interpolation",
            "Interpolation",
            "boolean",
            None,
            None,
            None,
        ),
    ] {
        fields.push(RenderFieldRow { key, label: label.into(), field_type, choices: Vec::new(), min, max, step, notice: if key == "interpolation" { "Setting preserved and applied, but inactive with the current low-latency synchronization.".into() } else { String::new() } });
    }
    Renderer {
        available,
        error,
        fields,
        notice:
            "Interpolation preserved but inactive with the current low-latency synchronization."
                .into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renderer_invalid_values_never_replace_the_typed_value() {
        for value in [f64::NAN, f64::INFINITY, -0.1, 1.1] {
            let mut values = RendererSettings::default().values();
            values.scale_antiring = value;
            assert!(RendererSettings::new(values).is_err());
        }
    }
}
