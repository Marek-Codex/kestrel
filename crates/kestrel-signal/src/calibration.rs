//! Calibration profile persistence and 5-step guided auto-calibration wizard.

use kestrel_proto::{ArKitBlendshape, ARKIT_COUNT};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub const CALIBRATION_SCHEMA_VERSION: u32 = 2;

fn default_profile_name() -> String {
    "Profile 1".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CalibrationProfile {
    #[serde(default)]
    pub schema_version: u32,
    #[serde(default = "default_profile_name")]
    pub profile_name: String,
    pub is_calibrated: bool,
    pub neutral_head_pos: [f32; 3],
    pub neutral_head_euler_deg: [f32; 3],
    pub baseline: Vec<f32>,
    pub peak: Vec<f32>,
    /// Eyelid blink bias per degree of downward head pitch (positive = looking down raises blink).
    pub pitch_eye_slope: f32,
}

impl Default for CalibrationProfile {
    fn default() -> Self {
        Self {
            schema_version: CALIBRATION_SCHEMA_VERSION,
            profile_name: default_profile_name(),
            is_calibrated: false,
            neutral_head_pos: [0.0; 3],
            neutral_head_euler_deg: [0.0; 3],
            baseline: vec![0.0; ARKIT_COUNT],
            peak: vec![1.0; ARKIT_COUNT],
            pitch_eye_slope: 0.0085,
        }
    }
}

impl CalibrationProfile {
    pub fn normalize_channel(&self, idx: usize, raw: f32) -> f32 {
        let base = self
            .baseline
            .get(idx)
            .copied()
            .unwrap_or(0.0)
            .clamp(0.0, 0.28);
        let peak = self.peak.get(idx).copied().unwrap_or(1.0).clamp(0.0, 1.0);
        let span = (peak - base).max(0.38);
        ((raw - base) / span).clamp(0.0, 1.35)
    }

    pub fn slot_path(slot: usize) -> Option<PathBuf> {
        let filename = match slot {
            0 => "calibration.json",
            1 => "calibration_p2.json",
            _ => "calibration_p3.json",
        };
        std::env::var_os("APPDATA").map(|ad| {
            PathBuf::from(ad)
                .join("PlexusForge")
                .join("Kestrel")
                .join(filename)
        })
    }

    pub fn default_path() -> Option<PathBuf> {
        Self::slot_path(0)
    }

    pub fn default_slot_name(slot: usize) -> String {
        format!("Profile {}", slot.min(2) + 1)
    }

    pub fn from_json_checked(txt: &str, slot: usize) -> Self {
        let mut p: Self = match serde_json::from_str(txt) {
            Ok(v) => v,
            Err(_) => {
                return Self {
                    profile_name: Self::default_slot_name(slot),
                    ..Default::default()
                };
            }
        };
        // Auto-heal pre-v2 profiles that could contain synthetic demo contamination.
        if p.is_calibrated && p.schema_version < CALIBRATION_SCHEMA_VERSION {
            return Self {
                profile_name: Self::default_slot_name(slot),
                ..Default::default()
            };
        }
        p.baseline.resize(ARKIT_COUNT, 0.0);
        p.peak.resize(ARKIT_COUNT, 1.0);
        if p.profile_name.trim().is_empty() {
            p.profile_name = Self::default_slot_name(slot);
        }
        p
    }

    pub fn load_slot(slot: usize) -> Self {
        let Some(path) = Self::slot_path(slot) else {
            return Self {
                profile_name: Self::default_slot_name(slot),
                ..Default::default()
            };
        };
        let Ok(txt) = std::fs::read_to_string(&path) else {
            return Self {
                profile_name: Self::default_slot_name(slot),
                ..Default::default()
            };
        };
        Self::from_json_checked(&txt, slot)
    }

    pub fn load_default() -> Self {
        Self::load_slot(0)
    }

    pub fn save_slot(&self, slot: usize) -> Result<PathBuf, String> {
        let path = Self::slot_path(slot).ok_or_else(|| "APPDATA env var missing".to_string())?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("create_dir_all({}) failed: {e}", parent.display()))?;
        }
        let mut to_save = self.clone();
        to_save.schema_version = CALIBRATION_SCHEMA_VERSION;
        let json = serde_json::to_string_pretty(&to_save).map_err(|e| e.to_string())?;
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, json).map_err(|e| format!("write tmp failed: {e}"))?;
        std::fs::rename(&tmp, &path).map_err(|e| format!("rename failed: {e}"))?;
        Ok(path)
    }

    pub fn save_default(&self) -> Result<PathBuf, String> {
        self.save_slot(0)
    }

    pub fn reset_slot(slot: usize) -> Self {
        if let Some(path) = Self::slot_path(slot) {
            let _ = std::fs::remove_file(path);
        }
        Self {
            profile_name: Self::default_slot_name(slot),
            ..Default::default()
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CalibrationStep {
    Neutral = 0,
    Blink = 1,
    Smile = 2,
    OpenMouth = 3,
    LookAround = 4,
    Done = 5,
}

impl CalibrationStep {
    pub fn prompt(self) -> &'static str {
        match self {
            Self::Neutral => "1/5  Look straight ahead with a relaxed face",
            Self::Blink => "2/5  Close your eyes naturally (don't squeeze hard)",
            Self::Smile => "3/5  Hold a comfortable big smile",
            Self::OpenMouth => "4/5  Open your mouth wide like saying 'Ah'",
            Self::LookAround => "5/5  Tilt head slightly down, up, left, and right",
            Self::Done => "Calibration complete!",
        }
    }

    pub fn duration_sec(self) -> f32 {
        match self {
            Self::Done => 0.0,
            _ => 2.0,
        }
    }

    fn next(self) -> Self {
        match self {
            Self::Neutral => Self::Blink,
            Self::Blink => Self::Smile,
            Self::Smile => Self::OpenMouth,
            Self::OpenMouth => Self::LookAround,
            Self::LookAround | Self::Done => Self::Done,
        }
    }
}

/// 5-step (10-second total) guided auto-calibration wizard.
#[derive(Debug, Clone)]
pub struct CalibrationWizard {
    active: bool,
    step: CalibrationStep,
    step_elapsed: f32,
    neutral_count: u32,
    neutral_pos_sum: [f32; 3],
    neutral_euler_sum: [f32; 3],
    neutral_bs_sum: [f32; ARKIT_COUNT],
    peak_bs: [f32; ARKIT_COUNT],
    pitch_samples: Vec<(f32, f32)>,
}

impl Default for CalibrationWizard {
    fn default() -> Self {
        Self::new()
    }
}

impl CalibrationWizard {
    pub fn new() -> Self {
        Self {
            active: false,
            step: CalibrationStep::Neutral,
            step_elapsed: 0.0,
            neutral_count: 0,
            neutral_pos_sum: [0.0; 3],
            neutral_euler_sum: [0.0; 3],
            neutral_bs_sum: [0.0; ARKIT_COUNT],
            peak_bs: [0.0; ARKIT_COUNT],
            pitch_samples: Vec::new(),
        }
    }

    pub fn start(&mut self) {
        *self = Self::new();
        self.active = true;
    }

    pub fn cancel(&mut self) {
        self.active = false;
    }

    pub fn is_active(&self) -> bool {
        self.active
    }

    pub fn step(&self) -> CalibrationStep {
        self.step
    }

    pub fn prompt(&self) -> &'static str {
        self.step.prompt()
    }

    /// Overall wizard progress in `[0.0, 1.0]`.
    pub fn progress(&self) -> f32 {
        if !self.active {
            return if self.step == CalibrationStep::Done {
                1.0
            } else {
                0.0
            };
        }
        let step_idx = self.step as usize as f32;
        let dur = self.step.duration_sec().max(0.1);
        ((step_idx + (self.step_elapsed / dur).clamp(0.0, 1.0)) / 5.0).clamp(0.0, 1.0)
    }

    /// Feeds one raw tracking sample; returns `Some(CalibrationProfile)` once all 5 steps complete.
    pub fn feed(
        &mut self,
        head_pos: [f32; 3],
        head_euler_deg: [f32; 3],
        raw_arkit: &[f32; ARKIT_COUNT],
        dt_sec: f32,
    ) -> Option<CalibrationProfile> {
        if !self.active {
            return None;
        }
        let dt = dt_sec.clamp(0.0, 0.25);

        match self.step {
            CalibrationStep::Neutral => {
                self.neutral_count += 1;
                for i in 0..3 {
                    self.neutral_pos_sum[i] += head_pos[i];
                    self.neutral_euler_sum[i] += head_euler_deg[i];
                }
                for (i, &v) in raw_arkit.iter().enumerate() {
                    self.neutral_bs_sum[i] += v;
                }
            }
            CalibrationStep::Blink => {
                for &idx in &[
                    ArKitBlendshape::EyeBlinkLeft.index(),
                    ArKitBlendshape::EyeBlinkRight.index(),
                ] {
                    self.peak_bs[idx] = self.peak_bs[idx].max(raw_arkit[idx]);
                }
            }
            CalibrationStep::Smile => {
                for &idx in &[
                    ArKitBlendshape::MouthSmileLeft.index(),
                    ArKitBlendshape::MouthSmileRight.index(),
                    ArKitBlendshape::CheekSquintLeft.index(),
                    ArKitBlendshape::CheekSquintRight.index(),
                ] {
                    self.peak_bs[idx] = self.peak_bs[idx].max(raw_arkit[idx]);
                }
            }
            CalibrationStep::OpenMouth => {
                for &idx in &[
                    ArKitBlendshape::JawOpen.index(),
                    ArKitBlendshape::MouthLowerDownLeft.index(),
                    ArKitBlendshape::MouthLowerDownRight.index(),
                ] {
                    self.peak_bs[idx] = self.peak_bs[idx].max(raw_arkit[idx]);
                }
            }
            CalibrationStep::LookAround => {
                let n = self.neutral_count.max(1) as f32;
                let base_pitch = self.neutral_euler_sum[0] / n;
                let rel_pitch = head_euler_deg[0] - base_pitch;
                let blink_avg = 0.5
                    * (raw_arkit[ArKitBlendshape::EyeBlinkLeft.index()]
                        + raw_arkit[ArKitBlendshape::EyeBlinkRight.index()]);
                // Ignore actual blinks while collecting pitch-to-eyelid slope samples.
                if blink_avg < 0.45 && rel_pitch.abs() > 2.0 {
                    let base_blink = 0.5
                        * (self.neutral_bs_sum[ArKitBlendshape::EyeBlinkLeft.index()]
                            + self.neutral_bs_sum[ArKitBlendshape::EyeBlinkRight.index()])
                        / n;
                    self.pitch_samples.push((rel_pitch, blink_avg - base_blink));
                }
            }
            CalibrationStep::Done => return None,
        }

        self.step_elapsed += dt;
        if self.step_elapsed >= self.step.duration_sec() {
            self.step_elapsed = 0.0;
            self.step = self.step.next();
            if self.step == CalibrationStep::Done {
                self.active = false;
                return Some(self.finalize());
            }
        }
        None
    }

    fn finalize(&self) -> CalibrationProfile {
        let n = self.neutral_count.max(1) as f32;
        let neutral_head_pos = [
            self.neutral_pos_sum[0] / n,
            self.neutral_pos_sum[1] / n,
            self.neutral_pos_sum[2] / n,
        ];
        let neutral_head_euler_deg = [
            self.neutral_euler_sum[0] / n,
            self.neutral_euler_sum[1] / n,
            self.neutral_euler_sum[2] / n,
        ];

        let mut baseline = vec![0.0f32; ARKIT_COUNT];
        let mut peak = vec![1.0f32; ARKIT_COUNT];
        for i in 0..ARKIT_COUNT {
            baseline[i] = (self.neutral_bs_sum[i] / n).clamp(0.0, 0.28);
            let min_peak = (baseline[i] + 0.40).min(1.0);
            if self.peak_bs[i] > baseline[i] + 0.12 {
                peak[i] = self.peak_bs[i].clamp(min_peak, 1.0);
            } else {
                peak[i] = (baseline[i] + 0.85).clamp(min_peak, 1.0);
            }
        }

        // Estimate linear slope (eyelid delta per degree of pitch).
        let mut num = 0.0f32;
        let mut den = 0.0f32;
        for &(dp, db) in &self.pitch_samples {
            if dp < 0.0 && db > 0.0 {
                // downward pitch is negative -> store positive slope for |down_pitch|
                num += (-dp) * db;
                den += dp * dp;
            }
        }
        let pitch_eye_slope = if den > 10.0 {
            (num / den).clamp(0.0, 0.025)
        } else {
            0.0085
        };

        CalibrationProfile {
            schema_version: CALIBRATION_SCHEMA_VERSION,
            profile_name: default_profile_name(),
            is_calibrated: true,
            neutral_head_pos,
            neutral_head_euler_deg,
            baseline,
            peak,
            pitch_eye_slope,
        }
    }
}
