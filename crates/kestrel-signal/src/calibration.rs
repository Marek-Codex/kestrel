//! Calibration profile persistence and guided auto-calibration wizards
//! (standard 5-step face/head + optional 5-step visual/audio phonetic vowels).

use kestrel_proto::{ArKitBlendshape, ARKIT_COUNT};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub const CALIBRATION_SCHEMA_VERSION: u32 = 2;

fn default_profile_name() -> String {
    "Profile 1".to_string()
}

fn default_voice_rms_ref() -> f32 {
    0.12
}
fn default_ah_f1_ref() -> f32 {
    0.14
}
fn default_ee_f2_f1_ratio() -> f32 {
    1.35
}
fn default_oo_f1_frac() -> f32 {
    0.68
}
fn default_sss_sib_frac() -> f32 {
    0.52
}
fn default_vowel_gain() -> [f32; 5] {
    [1.0; 5]
}

/// Personalized visual + voice formant calibration for `Ah · Ee · Oo · Oh · Sss`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct PhoneticCalibration {
    pub calibrated: bool,
    pub audio_calibrated: bool,
    #[serde(default = "default_voice_rms_ref")]
    pub voice_rms_ref: f32,
    #[serde(default = "default_ah_f1_ref")]
    pub ah_f1_ref: f32,
    #[serde(default = "default_ee_f2_f1_ratio")]
    pub ee_f2_f1_ratio: f32,
    #[serde(default = "default_oo_f1_frac")]
    pub oo_f1_frac: f32,
    #[serde(default = "default_sss_sib_frac")]
    pub sss_sib_frac: f32,
    /// Per-vowel VRM gain multipliers `[A, I, U, E, O]`.
    #[serde(default = "default_vowel_gain")]
    pub vrm_vowel_gain: [f32; 5],
}

impl Default for PhoneticCalibration {
    fn default() -> Self {
        Self {
            calibrated: false,
            audio_calibrated: false,
            voice_rms_ref: default_voice_rms_ref(),
            ah_f1_ref: default_ah_f1_ref(),
            ee_f2_f1_ratio: default_ee_f2_f1_ratio(),
            oo_f1_frac: default_oo_f1_frac(),
            sss_sib_frac: default_sss_sib_frac(),
            vrm_vowel_gain: default_vowel_gain(),
        }
    }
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
    #[serde(default)]
    pub phonetics: PhoneticCalibration,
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
            phonetics: PhoneticCalibration::default(),
        }
    }
}

const PHONETIC_MOUTH_CHANNELS: &[usize] = &[
    ArKitBlendshape::MouthFunnel as usize,
    ArKitBlendshape::MouthPucker as usize,
    ArKitBlendshape::MouthStretchLeft as usize,
    ArKitBlendshape::MouthStretchRight as usize,
    ArKitBlendshape::MouthClose as usize,
    ArKitBlendshape::MouthPressLeft as usize,
    ArKitBlendshape::MouthPressRight as usize,
];

impl CalibrationProfile {
    pub fn normalize_channel(&self, idx: usize, raw: f32) -> f32 {
        let base = self
            .baseline
            .get(idx)
            .copied()
            .unwrap_or(0.0)
            .clamp(0.0, 0.28);
        let peak = self.peak.get(idx).copied().unwrap_or(1.0).clamp(0.0, 1.0);
        let min_span = if PHONETIC_MOUTH_CHANNELS.contains(&idx) && peak > base + 0.10 {
            0.20
        } else {
            0.38
        };
        let span = (peak - base).max(min_span);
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

    pub fn phonetic_prompt(self) -> &'static str {
        match self {
            Self::Neutral => "1/5  Phonetics: Say & hold 'Ahhh' (open mouth)",
            Self::Blink => "2/5  Phonetics: Say & hold 'Eeee' (wide grin)",
            Self::Smile => "3/5  Phonetics: Say & hold 'Oooo' (pucker lips)",
            Self::OpenMouth => "4/5  Phonetics: Say & hold 'Ohhh' (rounded open)",
            Self::LookAround => "5/5  Phonetics: Say 'Mmmm' then hiss 'Ssss'",
            Self::Done => "Phonetic calibration complete!",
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WizardMode {
    Standard,
    Phonetics,
}

/// 5-step (10-second total) guided auto-calibration wizard supporting both
/// Standard Face/Head calibration and Visual + Audio Phonetic calibration.
#[derive(Debug, Clone)]
pub struct CalibrationWizard {
    active: bool,
    mode: WizardMode,
    step: CalibrationStep,
    step_elapsed: f32,
    neutral_count: u32,
    neutral_pos_sum: [f32; 3],
    neutral_euler_sum: [f32; 3],
    neutral_bs_sum: [f32; ARKIT_COUNT],
    peak_bs: [f32; ARKIT_COUNT],
    pitch_samples: Vec<(f32, f32)>,

    // Phonetic mic formant accumulators (`[raw_rms, r_f1, r_f2, r_sib]`)
    ph_voiced_samples: u32,
    ph_rms_sum: f32,
    ph_rms_count: u32,
    ph_ah_f1_sum: f32,
    ph_ah_count: u32,
    ph_ee_ratio_sum: f32,
    ph_ee_count: u32,
    ph_oo_f1_frac_sum: f32,
    ph_oo_count: u32,
    ph_sss_frac_sum: f32,
    ph_sss_count: u32,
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
            mode: WizardMode::Standard,
            step: CalibrationStep::Neutral,
            step_elapsed: 0.0,
            neutral_count: 0,
            neutral_pos_sum: [0.0; 3],
            neutral_euler_sum: [0.0; 3],
            neutral_bs_sum: [0.0; ARKIT_COUNT],
            peak_bs: [0.0; ARKIT_COUNT],
            pitch_samples: Vec::new(),
            ph_voiced_samples: 0,
            ph_rms_sum: 0.0,
            ph_rms_count: 0,
            ph_ah_f1_sum: 0.0,
            ph_ah_count: 0,
            ph_ee_ratio_sum: 0.0,
            ph_ee_count: 0,
            ph_oo_f1_frac_sum: 0.0,
            ph_oo_count: 0,
            ph_sss_frac_sum: 0.0,
            ph_sss_count: 0,
        }
    }

    pub fn start(&mut self) {
        *self = Self::new();
        self.mode = WizardMode::Standard;
        self.active = true;
    }

    pub fn start_phonetics(&mut self) {
        *self = Self::new();
        self.mode = WizardMode::Phonetics;
        self.active = true;
    }

    pub fn cancel(&mut self) {
        self.active = false;
    }

    pub fn is_active(&self) -> bool {
        self.active
    }

    pub fn is_phonetics_mode(&self) -> bool {
        self.mode == WizardMode::Phonetics
    }

    pub fn step(&self) -> CalibrationStep {
        self.step
    }

    pub fn prompt(&self) -> &'static str {
        match self.mode {
            WizardMode::Standard => self.step.prompt(),
            WizardMode::Phonetics => self.step.phonetic_prompt(),
        }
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
        self.feed_ext(
            head_pos,
            head_euler_deg,
            raw_arkit,
            None,
            &CalibrationProfile::default(),
            dt_sec,
        )
    }

    /// Extended feed supporting optional mic formant bands `[raw_rms, r_f1, r_f2, r_sib]` and
    /// preserving existing calibration data across Standard <-> Phonetic runs.
    pub fn feed_ext(
        &mut self,
        head_pos: [f32; 3],
        head_euler_deg: [f32; 3],
        raw_arkit: &[f32; ARKIT_COUNT],
        mic_bands: Option<[f32; 4]>,
        existing: &CalibrationProfile,
        dt_sec: f32,
    ) -> Option<CalibrationProfile> {
        if !self.active {
            return None;
        }
        let dt = dt_sec.clamp(0.0, 0.25);

        match self.mode {
            WizardMode::Standard => self.feed_standard(head_pos, head_euler_deg, raw_arkit),
            WizardMode::Phonetics => self.feed_phonetics(raw_arkit, mic_bands),
        }

        self.step_elapsed += dt;
        if self.step_elapsed >= self.step.duration_sec() {
            self.step_elapsed = 0.0;
            self.step = self.step.next();
            if self.step == CalibrationStep::Done {
                self.active = false;
                return Some(match self.mode {
                    WizardMode::Standard => self.finalize_standard(existing),
                    WizardMode::Phonetics => self.finalize_phonetics(existing),
                });
            }
        }
        None
    }

    fn feed_standard(
        &mut self,
        head_pos: [f32; 3],
        head_euler_deg: [f32; 3],
        raw_arkit: &[f32; ARKIT_COUNT],
    ) {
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
            CalibrationStep::Done => {}
        }
    }

    fn feed_phonetics(&mut self, raw_arkit: &[f32; ARKIT_COUNT], mic_bands: Option<[f32; 4]>) {
        let mut record_mic = |step: CalibrationStep| {
            let Some([rms, r_f1, r_f2, r_sib]) = mic_bands else {
                return;
            };
            if rms < 0.015 {
                return;
            }
            let total = (r_f1 + r_f2 + r_sib).max(1e-5);
            self.ph_voiced_samples += 1;
            self.ph_rms_sum += rms;
            self.ph_rms_count += 1;
            match step {
                CalibrationStep::Neutral => {
                    // 'Ahhh'
                    self.ph_ah_f1_sum += r_f1;
                    self.ph_ah_count += 1;
                }
                CalibrationStep::Blink => {
                    // 'Eeee'
                    self.ph_ee_ratio_sum += r_f2 / (r_f1 + 1e-4);
                    self.ph_ee_count += 1;
                }
                CalibrationStep::Smile => {
                    // 'Oooo'
                    self.ph_oo_f1_frac_sum += r_f1 / total;
                    self.ph_oo_count += 1;
                }
                CalibrationStep::OpenMouth => {
                    // 'Ohhh' (blended softly with 'Ah' F1 ref)
                    self.ph_ah_f1_sum += r_f1 * 0.85;
                    self.ph_ah_count += 1;
                }
                CalibrationStep::LookAround => {
                    // 'Mmmm' / 'Ssss'
                    let frac_sib = r_sib / total;
                    if frac_sib > 0.20 {
                        self.ph_sss_frac_sum += frac_sib;
                        self.ph_sss_count += 1;
                    }
                }
                CalibrationStep::Done => {}
            }
        };

        record_mic(self.step);
        match self.step {
            CalibrationStep::Neutral => {
                // 'Ahhh'
                for &idx in &[
                    ArKitBlendshape::JawOpen.index(),
                    ArKitBlendshape::MouthLowerDownLeft.index(),
                    ArKitBlendshape::MouthLowerDownRight.index(),
                ] {
                    self.peak_bs[idx] = self.peak_bs[idx].max(raw_arkit[idx]);
                }
            }
            CalibrationStep::Blink => {
                // 'Eeee'
                for &idx in &[
                    ArKitBlendshape::MouthStretchLeft.index(),
                    ArKitBlendshape::MouthStretchRight.index(),
                    ArKitBlendshape::MouthSmileLeft.index(),
                    ArKitBlendshape::MouthSmileRight.index(),
                ] {
                    self.peak_bs[idx] = self.peak_bs[idx].max(raw_arkit[idx]);
                }
            }
            CalibrationStep::Smile => {
                // 'Oooo'
                let idx = ArKitBlendshape::MouthPucker.index();
                self.peak_bs[idx] = self.peak_bs[idx].max(raw_arkit[idx]);
            }
            CalibrationStep::OpenMouth => {
                // 'Ohhh'
                let idx = ArKitBlendshape::MouthFunnel.index();
                self.peak_bs[idx] = self.peak_bs[idx].max(raw_arkit[idx]);
            }
            CalibrationStep::LookAround => {
                // 'Mmmm' / 'Ssss'
                for &idx in &[
                    ArKitBlendshape::MouthClose.index(),
                    ArKitBlendshape::MouthPressLeft.index(),
                    ArKitBlendshape::MouthPressRight.index(),
                ] {
                    self.peak_bs[idx] = self.peak_bs[idx].max(raw_arkit[idx]);
                }
            }
            CalibrationStep::Done => {}
        }
    }

    fn finalize_standard(&self, existing: &CalibrationProfile) -> CalibrationProfile {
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
            } else if existing.phonetics.calibrated && PHONETIC_MOUTH_CHANNELS.contains(&i) {
                peak[i] = existing
                    .peak
                    .get(i)
                    .copied()
                    .unwrap_or(1.0)
                    .clamp(0.15, 1.0);
            } else {
                peak[i] = (baseline[i] + 0.85).clamp(min_peak, 1.0);
            }
        }

        // Estimate linear slope (eyelid delta per degree of pitch).
        let mut num = 0.0f32;
        let mut den = 0.0f32;
        for &(dp, db) in &self.pitch_samples {
            if dp < 0.0 && db > 0.0 {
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
            profile_name: existing.profile_name.clone(),
            is_calibrated: true,
            neutral_head_pos,
            neutral_head_euler_deg,
            baseline,
            peak,
            pitch_eye_slope,
            phonetics: existing.phonetics.clone(),
        }
    }

    fn finalize_phonetics(&self, existing: &CalibrationProfile) -> CalibrationProfile {
        let mut prof = existing.clone();
        prof.schema_version = CALIBRATION_SCHEMA_VERSION;
        prof.is_calibrated = true;
        prof.baseline.resize(ARKIT_COUNT, 0.0);
        prof.peak.resize(ARKIT_COUNT, 1.0);

        let update_peak = |prof: &mut CalibrationProfile, idx: usize, measured: f32, floor: f32| {
            let base = prof.baseline[idx].clamp(0.0, 0.28);
            if measured > base + 0.10 {
                prof.peak[idx] = measured.clamp((base + floor).min(1.0), 1.0);
            }
        };

        for &idx in &[
            ArKitBlendshape::JawOpen.index(),
            ArKitBlendshape::MouthLowerDownLeft.index(),
            ArKitBlendshape::MouthLowerDownRight.index(),
        ] {
            update_peak(&mut prof, idx, self.peak_bs[idx], 0.38);
        }
        for &idx in &[
            ArKitBlendshape::MouthStretchLeft.index(),
            ArKitBlendshape::MouthStretchRight.index(),
            ArKitBlendshape::MouthSmileLeft.index(),
            ArKitBlendshape::MouthSmileRight.index(),
            ArKitBlendshape::MouthPucker.index(),
            ArKitBlendshape::MouthFunnel.index(),
            ArKitBlendshape::MouthClose.index(),
            ArKitBlendshape::MouthPressLeft.index(),
            ArKitBlendshape::MouthPressRight.index(),
        ] {
            update_peak(&mut prof, idx, self.peak_bs[idx], 0.22);
        }

        // Gentle per-vowel VRM gain compensation for naturally subtle mouth movement.
        let mut vrm_gain = [1.0f32; 5];
        let soft_gain = |peak: f32, target: f32| -> f32 {
            if peak > 0.12 && peak < target {
                (target / peak).clamp(1.0, 1.45)
            } else {
                1.0
            }
        };
        vrm_gain[0] = soft_gain(self.peak_bs[ArKitBlendshape::JawOpen.index()], 0.72); // A
        let ee_peak = 0.5
            * (self.peak_bs[ArKitBlendshape::MouthStretchLeft.index()]
                + self.peak_bs[ArKitBlendshape::MouthStretchRight.index()]);
        vrm_gain[1] = soft_gain(ee_peak, 0.55); // I
        vrm_gain[2] = soft_gain(self.peak_bs[ArKitBlendshape::MouthPucker.index()], 0.62); // U
        vrm_gain[3] = soft_gain(
            0.5 * (ee_peak + self.peak_bs[ArKitBlendshape::JawOpen.index()]),
            0.62,
        ); // E
        vrm_gain[4] = soft_gain(self.peak_bs[ArKitBlendshape::MouthFunnel.index()], 0.62); // O

        let mut ph = prof.phonetics.clone();
        ph.calibrated = true;
        ph.vrm_vowel_gain = vrm_gain;
        if self.ph_voiced_samples >= 8 {
            ph.audio_calibrated = true;
            if self.ph_rms_count > 0 {
                ph.voice_rms_ref = (self.ph_rms_sum / self.ph_rms_count as f32).clamp(0.03, 0.35);
            }
            if self.ph_ah_count > 0 {
                ph.ah_f1_ref = (self.ph_ah_f1_sum / self.ph_ah_count as f32).clamp(0.03, 0.35);
            }
            if self.ph_ee_count > 0 {
                ph.ee_f2_f1_ratio =
                    (self.ph_ee_ratio_sum / self.ph_ee_count as f32).clamp(0.45, 3.0);
            }
            if self.ph_oo_count > 0 {
                ph.oo_f1_frac =
                    (self.ph_oo_f1_frac_sum / self.ph_oo_count as f32).clamp(0.25, 0.95);
            }
            if self.ph_sss_count > 0 {
                ph.sss_sib_frac =
                    (self.ph_sss_frac_sum / self.ph_sss_count as f32).clamp(0.22, 0.90);
            }
        }
        prof.phonetics = ph;
        prof
    }
}
