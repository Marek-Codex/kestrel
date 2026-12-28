//! Pluggable vision tracking backends powered by dynamic ONNX Runtime + DirectML.

pub mod body_backend;
pub mod fast_backend;
pub mod gnm_backend;
pub mod model_manager;
pub mod ort_dyn;
pub mod ssd_anchors;
pub mod synthetic;

pub use fast_backend::FastOnnxBackend;
pub use gnm_backend::GnmProBackend;
pub use model_manager::{
    download_body_pack, download_fast_pack, download_gnm_pack, download_gnm_pack_with_progress,
    download_pack_with_progress, gnm_pack_total_bytes, inspect_models, models_dir,
    redact_user_paths, verify_installed_models, ModelStatus, GNM_MODEL_ASSETS,
};
pub use ort_dyn::{probe_runtime, OrtRuntimeInfo, OrtSession};
pub use synthetic::SyntheticBackend;

use kestrel_capture::CapturedFrame;
use kestrel_signal::RawTrackingSample;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EngineKind {
    Synthetic = 0,
    FastOnnx = 1,
    GnmPro = 2,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GpuPreset {
    Economy = 0,
    Balanced = 1,
    Performance = 2,
    Adaptive = 3,
}

impl GpuPreset {
    pub fn from_u8(v: u8) -> Self {
        match v {
            0 => Self::Economy,
            2 => Self::Performance,
            3 => Self::Adaptive,
            _ => Self::Balanced,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Economy => "Eco",
            Self::Balanced => "Bal",
            Self::Performance => "Perf",
            Self::Adaptive => "Auto",
        }
    }
}

/// Normalized `[0..1]` image-space tracking geometry for the live Direct2D HUD overlay.
/// Internal to the desktop studio; `KestrelFrame` C ABI remains untouched.
#[derive(Clone, Debug, Default)]
pub struct VisualOverlay {
    pub has_face_2d: bool,
    pub face_pts_norm: Vec<[f32; 2]>,
    pub roi_center_norm: [f32; 2],
    pub roi_size_norm: [f32; 2],
    pub roi_angle_rad: f32,
    pub pose_2d_valid: bool,
    pub pose_pts_norm: [[f32; 2]; 11],
    pub left_hand_2d_valid: bool,
    pub left_hand_pts_norm: [[f32; 2]; 21],
    pub right_hand_2d_valid: bool,
    pub right_hand_pts_norm: [[f32; 2]; 21],
}

pub trait TrackerBackend: Send {
    fn name(&self) -> &'static str;
    fn using_gpu(&self) -> bool;
    fn set_body_hands_enabled(&mut self, _enabled: bool) {}
    fn set_gpu_preset(&mut self, _preset: GpuPreset) {}
    fn set_hand_calibration(
        &mut self,
        _cal: kestrel_signal::HandCalibration,
        _reach_scale: f32,
        _depth_offset_m: f32,
    ) {
    }
    fn visual_overlay(&self) -> Option<VisualOverlay> {
        None
    }
    fn degraded_warning(&self) -> Option<&str> {
        None
    }
    fn infer(&mut self, frame: Option<&CapturedFrame>, dt_sec: f32) -> RawTrackingSample;
}
