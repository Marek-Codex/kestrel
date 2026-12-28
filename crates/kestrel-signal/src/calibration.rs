//! Calibration profile persistence and guided auto-calibration wizards
//! (standard 5-step face/head + optional 6-step visual/audio phonetic silence & vowels).

use kestrel_proto::{ArKitBlendshape, ARKIT_COUNT};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub const CALIBRATION_SCHEMA_VERSION: u32 = 2;

fn default_profile_name() -> String {
    "Profile 1".to_string()
}

fn default_silence_rms_ref() -> f32 {
    0.004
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

/// Personalized visual + voice formant calibration for `Silence · Ah · Ee · Oo · Eh · Oh`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct PhoneticCalibration {
    pub calibrated: bool,
    pub audio_calibrated: bool,
    #[serde(default)]
    pub silence_calibrated: bool,
    #[serde(default = "default_silence_rms_ref")]
    pub silence_rms_ref: f32,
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
            silence_calibrated: false,
            silence_rms_ref: default_silence_rms_ref(),
            voice_rms_ref: default_voice_rms_ref(),
            ah_f1_ref: default_ah_f1_ref(),
            ee_f2_f1_ratio: default_ee_f2_f1_ratio(),
            oo_f1_frac: default_oo_f1_frac(),
            sss_sib_frac: default_sss_sib_frac(),
            vrm_vowel_gain: default_vowel_gain(),
        }
    }
}

fn default_palm_to_face_ratio() -> f32 {
    0.085 / 0.22
}
fn default_face_metric_m() -> f32 {
    0.22
}

/// Personalized hand-to-face metric calibration captured beside the user's ear.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HandCalibration {
    pub calibrated: bool,
    #[serde(default = "default_palm_to_face_ratio")]
    pub palm_to_face_ratio: f32,
    #[serde(default = "default_face_metric_m")]
    pub face_metric_m: f32,
    #[serde(default)]
    pub open_mcp_bias_rad: [f32; 5],
}

impl Default for HandCalibration {
    fn default() -> Self {
        Self {
            calibrated: false,
            palm_to_face_ratio: default_palm_to_face_ratio(),
            face_metric_m: default_face_metric_m(),
            open_mcp_bias_rad: [0.0; 5],
        }
    }
}

/// Instantaneous open-palm observation emitted by the body/hand backend during Hand Calibration.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct HandCalSample {
    pub palm_to_face_ratio: f32,
    pub ear_dx_ratio: f32,
    pub ear_dy_ratio: f32,
    pub open_mcp_angles_rad: [f32; 5],
    pub in_target_zone: bool,
    pub is_anatomical_left: bool,
    pub on_image_right: bool,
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
    #[serde(default)]
    pub hands: HandCalibration,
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
            hands: HandCalibration::default(),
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

/// Steps for the 6-step manual visual + audio phonetic calibration wizard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PhoneticStep {
    Silence = 0,
    Ah = 1,
    Ee = 2,
    Oo = 3,
    Eh = 4,
    Oh = 5,
    Done = 6,
}

impl PhoneticStep {
    pub fn sound_label(self) -> &'static str {
        match self {
            Self::Silence => "Silence",
            Self::Ah => "Ah",
            Self::Ee => "Ee",
            Self::Oo => "Oo",
            Self::Eh => "Eh",
            Self::Oh => "Oh",
            Self::Done => "",
        }
    }

    pub fn ready_prompt(self) -> &'static str {
        match self {
            Self::Silence => {
                "1/6  Keep mouth closed & stay silent (room noise baseline) — press Start / Space"
            }
            Self::Ah => {
                "2/6  Shape & hold 'Ah' (open mouth, like \"father\") — press Start / Space"
            }
            Self::Ee => "3/6  Shape & hold 'Ee' (wide grin, like \"see\") — press Start / Space",
            Self::Oo => "4/6  Shape & hold 'Oo' (pucker lips, like \"you\") — press Start / Space",
            Self::Eh => {
                "5/6  Shape & hold 'Eh' (mid-open smile, like \"bed\") — press Start / Space"
            }
            Self::Oh => {
                "6/6  Shape & hold 'Oh' (rounded funnel, like \"go\") — press Start / Space"
            }
            Self::Done => "Phonetic calibration complete!",
        }
    }

    pub fn capturing_prompt(self) -> &'static str {
        match self {
            Self::Silence => "1/6  Capturing 'Silence'... stay quiet with mouth closed!",
            Self::Ah => "2/6  Capturing 'Ah'... keep holding steady!",
            Self::Ee => "3/6  Capturing 'Ee'... keep holding steady!",
            Self::Oo => "4/6  Capturing 'Oo'... keep holding steady!",
            Self::Eh => "5/6  Capturing 'Eh'... keep holding steady!",
            Self::Oh => "6/6  Capturing 'Oh'... keep holding steady!",
            Self::Done => "Phonetic calibration complete!",
        }
    }

    fn next(self) -> Self {
        match self {
            Self::Silence => Self::Ah,
            Self::Ah => Self::Ee,
            Self::Ee => Self::Oo,
            Self::Oo => Self::Eh,
            Self::Eh => Self::Oh,
            Self::Oh | Self::Done => Self::Done,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WizardMode {
    Standard,
    Phonetics,
    Hands,
}

/// Grace period after pressing Start / Space before capturing so click/prep jitter is ignored.
pub const PHONETIC_SETTLE_SEC: f32 = 0.15;
/// Steady-hold capture duration per vowel sound.
pub const PHONETIC_CAPTURE_SEC: f32 = 1.20;
/// Grace period after pressing Start / Space during Hand Calibration.
pub const HAND_SETTLE_SEC: f32 = 0.15;
/// Steady-hold capture duration beside the ear during Hand Calibration.
pub const HAND_CAPTURE_SEC: f32 = 0.95;

/// Guided auto-calibration wizard supporting 5-step Standard Face/Head calibration,
/// 6-step manual Visual + Audio Phonetic calibration (`Silence · Ah · Ee · Oo · Eh · Oh`),
/// and guided ear-side Hand Calibration.
#[derive(Debug, Clone)]
pub struct CalibrationWizard {
    active: bool,
    mode: WizardMode,
    step: CalibrationStep,
    phonetic_step: PhoneticStep,
    step_elapsed: f32,
    phonetic_recording: bool,
    neutral_count: u32,
    neutral_pos_sum: [f32; 3],
    neutral_euler_sum: [f32; 3],
    neutral_bs_sum: [f32; ARKIT_COUNT],
    peak_bs: [f32; ARKIT_COUNT],
    pitch_samples: Vec<(f32, f32)>,

    // Phonetic silence baseline accumulators (acoustic room noise + closed-mouth visual rest)
    ph_silence_rms_sum: f32,
    ph_silence_rms_max: f32,
    ph_silence_mic_count: u32,
    ph_silence_bs_sum: [f32; ARKIT_COUNT],
    ph_silence_vis_count: u32,

    // Phonetic visual steady-hold mean accumulators per vowel
    ph_bs_sum: [f32; ARKIT_COUNT],
    ph_bs_count: [u32; ARKIT_COUNT],
    ph_ah_jaw_sum: f32,
    ph_ah_vis_count: u32,
    ph_ee_str_sum: f32,
    ph_ee_vis_count: u32,
    ph_oo_puk_sum: f32,
    ph_oo_vis_count: u32,
    ph_eh_jaw_sum: f32,
    ph_eh_str_sum: f32,
    ph_eh_vis_count: u32,
    ph_oh_fun_sum: f32,
    ph_oh_vis_count: u32,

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

    // Guided ear-side Hand Calibration state & accumulators
    hand_recording: bool,
    hand_retry_needed: bool,
    last_hand_ready: bool,
    last_hand_on_image_right: bool,
    hand_ratio_sum: f32,
    hand_ear_dx_sum: f32,
    hand_open_mcp_sum: [f32; 5],
    hand_sample_count: u32,
    hand_done: bool,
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
            phonetic_step: PhoneticStep::Silence,
            step_elapsed: 0.0,
            phonetic_recording: false,
            neutral_count: 0,
            neutral_pos_sum: [0.0; 3],
            neutral_euler_sum: [0.0; 3],
            neutral_bs_sum: [0.0; ARKIT_COUNT],
            peak_bs: [0.0; ARKIT_COUNT],
            pitch_samples: Vec::new(),
            ph_silence_rms_sum: 0.0,
            ph_silence_rms_max: 0.0,
            ph_silence_mic_count: 0,
            ph_silence_bs_sum: [0.0; ARKIT_COUNT],
            ph_silence_vis_count: 0,
            ph_bs_sum: [0.0; ARKIT_COUNT],
            ph_bs_count: [0; ARKIT_COUNT],
            ph_ah_jaw_sum: 0.0,
            ph_ah_vis_count: 0,
            ph_ee_str_sum: 0.0,
            ph_ee_vis_count: 0,
            ph_oo_puk_sum: 0.0,
            ph_oo_vis_count: 0,
            ph_eh_jaw_sum: 0.0,
            ph_eh_str_sum: 0.0,
            ph_eh_vis_count: 0,
            ph_oh_fun_sum: 0.0,
            ph_oh_vis_count: 0,
            ph_voiced_samples: 0,
            ph_rms_sum: 0.0,
            ph_rms_count: 0,
            ph_ah_f1_sum: 0.0,
            ph_ah_count: 0,
            ph_ee_ratio_sum: 0.0,
            ph_ee_count: 0,
            ph_oo_f1_frac_sum: 0.0,
            ph_oo_count: 0,
            hand_recording: false,
            hand_retry_needed: false,
            last_hand_ready: false,
            last_hand_on_image_right: false,
            hand_ratio_sum: 0.0,
            hand_ear_dx_sum: 0.0,
            hand_open_mcp_sum: [0.0; 5],
            hand_sample_count: 0,
            hand_done: false,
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
        self.phonetic_step = PhoneticStep::Silence;
        self.phonetic_recording = false;
        self.active = true;
    }

    pub fn start_hands(&mut self) {
        *self = Self::new();
        self.mode = WizardMode::Hands;
        self.hand_recording = false;
        self.active = true;
    }

    pub fn cancel(&mut self) {
        self.active = false;
        self.phonetic_recording = false;
        self.hand_recording = false;
    }

    pub fn is_active(&self) -> bool {
        self.active
    }

    pub fn is_phonetics_mode(&self) -> bool {
        self.mode == WizardMode::Phonetics
    }

    pub fn is_phonetics_recording(&self) -> bool {
        self.active && self.mode == WizardMode::Phonetics && self.phonetic_recording
    }

    pub fn is_hands_mode(&self) -> bool {
        self.mode == WizardMode::Hands
    }

    pub fn is_hands_recording(&self) -> bool {
        self.active && self.mode == WizardMode::Hands && self.hand_recording
    }

    pub fn hand_target_ready(&self) -> (bool, bool) {
        (self.last_hand_ready, self.last_hand_on_image_right)
    }

    pub fn trigger_hand_capture(&mut self) {
        if self.active && self.mode == WizardMode::Hands && !self.hand_recording {
            self.hand_recording = true;
            self.hand_retry_needed = false;
            self.step_elapsed = 0.0;
            self.hand_ratio_sum = 0.0;
            self.hand_ear_dx_sum = 0.0;
            self.hand_open_mcp_sum = [0.0; 5];
            self.hand_sample_count = 0;
        }
    }

    pub fn phonetic_step(&self) -> PhoneticStep {
        self.phonetic_step
    }

    pub fn phonetic_sound_label(&self) -> &'static str {
        self.phonetic_step.sound_label()
    }

    pub fn trigger_phonetic_capture(&mut self) {
        if self.active && self.mode == WizardMode::Phonetics && !self.phonetic_recording {
            self.phonetic_recording = true;
            self.step_elapsed = 0.0;
        }
    }

    pub fn skip_phonetic_step(
        &mut self,
        existing: &CalibrationProfile,
    ) -> Option<CalibrationProfile> {
        if !self.active || self.mode != WizardMode::Phonetics {
            return None;
        }
        self.phonetic_recording = false;
        self.step_elapsed = 0.0;
        self.phonetic_step = self.phonetic_step.next();
        if self.phonetic_step == PhoneticStep::Done {
            self.active = false;
            return Some(self.finalize_phonetics(existing));
        }
        None
    }

    pub fn step(&self) -> CalibrationStep {
        self.step
    }

    pub fn prompt(&self) -> &'static str {
        match self.mode {
            WizardMode::Standard => self.step.prompt(),
            WizardMode::Phonetics => {
                if self.phonetic_recording {
                    self.phonetic_step.capturing_prompt()
                } else {
                    self.phonetic_step.ready_prompt()
                }
            }
            WizardMode::Hands => {
                if self.hand_recording {
                    "Hold open palm steady beside your ear..."
                } else if self.last_hand_ready {
                    "Palm locked in guide! Hold open palm steady beside your ear & press Start (Space)"
                } else if self.hand_retry_needed {
                    "Open palm not detected — hold upright open hand beside your ear & press Start (Space)"
                } else {
                    "Hand Cal: Raise one open hand beside your ear (palm facing camera), then press Start (Space)"
                }
            }
        }
    }

    /// Overall wizard progress in `[0.0, 1.0]`.
    pub fn progress(&self) -> f32 {
        if !self.active {
            return match self.mode {
                WizardMode::Standard => {
                    if self.step == CalibrationStep::Done {
                        1.0
                    } else {
                        0.0
                    }
                }
                WizardMode::Phonetics => {
                    if self.phonetic_step == PhoneticStep::Done {
                        1.0
                    } else {
                        0.0
                    }
                }
                WizardMode::Hands => {
                    if self.hand_done {
                        1.0
                    } else {
                        0.0
                    }
                }
            };
        }
        match self.mode {
            WizardMode::Standard => {
                let step_idx = self.step as usize as f32;
                let frac = (self.step_elapsed / self.step.duration_sec().max(0.1)).clamp(0.0, 1.0);
                ((step_idx + frac) / 5.0).clamp(0.0, 1.0)
            }
            WizardMode::Phonetics => {
                let step_idx = self.phonetic_step as usize as f32;
                let frac = if self.phonetic_recording {
                    (self.step_elapsed / (PHONETIC_SETTLE_SEC + PHONETIC_CAPTURE_SEC))
                        .clamp(0.0, 1.0)
                } else {
                    0.0
                };
                ((step_idx + frac) / 6.0).clamp(0.0, 1.0)
            }
            WizardMode::Hands => {
                if self.hand_recording {
                    (self.step_elapsed / (HAND_SETTLE_SEC + HAND_CAPTURE_SEC)).clamp(0.0, 1.0)
                } else {
                    0.0
                }
            }
        }
    }

    /// Feeds one raw tracking sample; returns `Some(CalibrationProfile)` once all 5 steps complete.
    pub fn feed(
        &mut self,
        head_pos: [f32; 3],
        head_euler_deg: [f32; 3],
        raw_arkit: &[f32; ARKIT_COUNT],
        dt_sec: f32,
    ) -> Option<CalibrationProfile> {
        self.feed_full(
            head_pos,
            head_euler_deg,
            raw_arkit,
            None,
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
        self.feed_full(
            head_pos,
            head_euler_deg,
            raw_arkit,
            mic_bands,
            None,
            existing,
            dt_sec,
        )
    }

    /// Full feed supporting optional mic formant bands and ear-side open-palm observations.
    #[allow(clippy::too_many_arguments)]
    pub fn feed_full(
        &mut self,
        head_pos: [f32; 3],
        head_euler_deg: [f32; 3],
        raw_arkit: &[f32; ARKIT_COUNT],
        mic_bands: Option<[f32; 4]>,
        hand_cal: Option<HandCalSample>,
        existing: &CalibrationProfile,
        dt_sec: f32,
    ) -> Option<CalibrationProfile> {
        if !self.active {
            return None;
        }
        let dt = dt_sec.clamp(0.0, 0.25);

        match self.mode {
            WizardMode::Standard => {
                self.feed_standard(head_pos, head_euler_deg, raw_arkit);
                self.step_elapsed += dt;
                if self.step_elapsed >= self.step.duration_sec() {
                    self.step_elapsed = 0.0;
                    self.step = self.step.next();
                    if self.step == CalibrationStep::Done {
                        self.active = false;
                        return Some(self.finalize_standard(existing));
                    }
                }
            }
            WizardMode::Phonetics => {
                // Wait cleanly for manual Start / Space trigger before capturing any frames.
                if !self.phonetic_recording {
                    return None;
                }
                self.step_elapsed += dt;
                if self.step_elapsed >= PHONETIC_SETTLE_SEC {
                    self.feed_phonetics(raw_arkit, mic_bands);
                }
                if self.step_elapsed >= PHONETIC_SETTLE_SEC + PHONETIC_CAPTURE_SEC {
                    self.phonetic_recording = false;
                    self.step_elapsed = 0.0;
                    self.phonetic_step = self.phonetic_step.next();
                    if self.phonetic_step == PhoneticStep::Done {
                        self.active = false;
                        return Some(self.finalize_phonetics(existing));
                    }
                }
            }
            WizardMode::Hands => {
                if let Some(hc) = hand_cal {
                    self.last_hand_ready = hc.in_target_zone;
                    self.last_hand_on_image_right = hc.on_image_right;
                } else {
                    self.last_hand_ready = false;
                }
                if !self.hand_recording {
                    return None;
                }
                self.step_elapsed += dt;
                if self.step_elapsed >= HAND_SETTLE_SEC {
                    if let Some(hc) = hand_cal {
                        if hc.palm_to_face_ratio.is_finite() && hc.palm_to_face_ratio > 0.12 {
                            self.hand_ratio_sum += hc.palm_to_face_ratio;
                            self.hand_ear_dx_sum += hc.ear_dx_ratio.abs();
                            for (dst, &v) in self
                                .hand_open_mcp_sum
                                .iter_mut()
                                .zip(hc.open_mcp_angles_rad.iter())
                            {
                                *dst += if v.is_finite() { v.max(0.0) } else { 0.0 };
                            }
                            self.hand_sample_count += 1;
                        }
                    }
                }
                if self.step_elapsed >= HAND_SETTLE_SEC + HAND_CAPTURE_SEC {
                    self.hand_recording = false;
                    self.step_elapsed = 0.0;
                    if self.hand_sample_count < 5 {
                        self.hand_retry_needed = true;
                        return None;
                    }
                    self.active = false;
                    self.hand_done = true;
                    return Some(self.finalize_hands(existing));
                }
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
                    ArKitBlendshape::BrowDownLeft.index(),
                    ArKitBlendshape::BrowDownRight.index(),
                    ArKitBlendshape::BrowInnerUp.index(),
                    ArKitBlendshape::BrowOuterUpLeft.index(),
                    ArKitBlendshape::BrowOuterUpRight.index(),
                ] {
                    self.peak_bs[idx] = self.peak_bs[idx].max(raw_arkit[idx]);
                }
            }
            CalibrationStep::OpenMouth => {
                for &idx in &[
                    ArKitBlendshape::JawOpen.index(),
                    ArKitBlendshape::MouthLowerDownLeft.index(),
                    ArKitBlendshape::MouthLowerDownRight.index(),
                    ArKitBlendshape::BrowDownLeft.index(),
                    ArKitBlendshape::BrowDownRight.index(),
                    ArKitBlendshape::BrowInnerUp.index(),
                    ArKitBlendshape::BrowOuterUpLeft.index(),
                    ArKitBlendshape::BrowOuterUpRight.index(),
                ] {
                    self.peak_bs[idx] = self.peak_bs[idx].max(raw_arkit[idx]);
                }
            }
            CalibrationStep::LookAround => {
                for &idx in &[
                    ArKitBlendshape::BrowDownLeft.index(),
                    ArKitBlendshape::BrowDownRight.index(),
                    ArKitBlendshape::BrowInnerUp.index(),
                    ArKitBlendshape::BrowOuterUpLeft.index(),
                    ArKitBlendshape::BrowOuterUpRight.index(),
                ] {
                    self.peak_bs[idx] = self.peak_bs[idx].max(raw_arkit[idx]);
                }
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

    fn measured_silence_ref(&self) -> Option<f32> {
        if self.ph_silence_mic_count >= 3 {
            let mean = self.ph_silence_rms_sum / self.ph_silence_mic_count as f32;
            Some(((mean * 1.35).max(self.ph_silence_rms_max * 0.85)).clamp(0.0005, 0.08))
        } else {
            None
        }
    }

    fn feed_phonetics(&mut self, raw_arkit: &[f32; ARKIT_COUNT], mic_bands: Option<[f32; 4]>) {
        if self.phonetic_step == PhoneticStep::Silence {
            if let Some([rms, _, _, _]) = mic_bands {
                if rms.is_finite() && rms >= 0.0 {
                    self.ph_silence_rms_sum += rms;
                    self.ph_silence_rms_max = self.ph_silence_rms_max.max(rms);
                    self.ph_silence_mic_count += 1;
                }
            }
            for (i, &v) in raw_arkit.iter().enumerate() {
                self.ph_silence_bs_sum[i] += v;
            }
            self.ph_silence_vis_count += 1;
            return;
        }

        let voiced_gate = self
            .measured_silence_ref()
            .map(|s| (s * 2.4).clamp(0.004, 0.09))
            .unwrap_or(0.015);
        if let Some([rms, r_f1, r_f2, r_sib]) = mic_bands {
            if rms >= voiced_gate {
                let total = (r_f1 + r_f2 + r_sib).max(1e-5);
                self.ph_voiced_samples += 1;
                self.ph_rms_sum += rms;
                self.ph_rms_count += 1;
                match self.phonetic_step {
                    PhoneticStep::Ah => {
                        self.ph_ah_f1_sum += r_f1;
                        self.ph_ah_count += 1;
                    }
                    PhoneticStep::Ee => {
                        self.ph_ee_ratio_sum += r_f2 / (r_f1 + 1e-4);
                        self.ph_ee_count += 1;
                    }
                    PhoneticStep::Oo => {
                        self.ph_oo_f1_frac_sum += r_f1 / total;
                        self.ph_oo_count += 1;
                    }
                    PhoneticStep::Eh => {
                        // 'Eh' (blended softly with 'Ee' ratio)
                        self.ph_ee_ratio_sum += (r_f2 / (r_f1 + 1e-4)) * 0.5;
                        self.ph_ee_count += 1;
                    }
                    PhoneticStep::Oh => {
                        // 'Oh' (blended softly with 'Oo' roundness & 'Ah' F1)
                        self.ph_oo_f1_frac_sum += r_f1 / total;
                        self.ph_oo_count += 1;
                        self.ph_ah_f1_sum += r_f1 * 0.85;
                        self.ph_ah_count += 1;
                    }
                    PhoneticStep::Silence | PhoneticStep::Done => {}
                }
            }
        }

        let mut add_bs = |idx: usize| {
            self.ph_bs_sum[idx] += raw_arkit[idx];
            self.ph_bs_count[idx] += 1;
        };

        match self.phonetic_step {
            PhoneticStep::Ah => {
                self.ph_ah_jaw_sum += raw_arkit[ArKitBlendshape::JawOpen.index()];
                self.ph_ah_vis_count += 1;
                add_bs(ArKitBlendshape::JawOpen.index());
                add_bs(ArKitBlendshape::MouthLowerDownLeft.index());
                add_bs(ArKitBlendshape::MouthLowerDownRight.index());
            }
            PhoneticStep::Ee => {
                let stretch = 0.5
                    * (raw_arkit[ArKitBlendshape::MouthStretchLeft.index()]
                        + raw_arkit[ArKitBlendshape::MouthStretchRight.index()]);
                self.ph_ee_str_sum += stretch;
                self.ph_ee_vis_count += 1;
                add_bs(ArKitBlendshape::MouthStretchLeft.index());
                add_bs(ArKitBlendshape::MouthStretchRight.index());
                add_bs(ArKitBlendshape::MouthSmileLeft.index());
                add_bs(ArKitBlendshape::MouthSmileRight.index());
            }
            PhoneticStep::Oo => {
                let idx = ArKitBlendshape::MouthPucker.index();
                self.ph_oo_puk_sum += raw_arkit[idx];
                self.ph_oo_vis_count += 1;
                add_bs(idx);
            }
            PhoneticStep::Eh => {
                let stretch = 0.5
                    * (raw_arkit[ArKitBlendshape::MouthStretchLeft.index()]
                        + raw_arkit[ArKitBlendshape::MouthStretchRight.index()]);
                self.ph_eh_jaw_sum += raw_arkit[ArKitBlendshape::JawOpen.index()];
                self.ph_eh_str_sum += stretch;
                self.ph_eh_vis_count += 1;
                add_bs(ArKitBlendshape::MouthStretchLeft.index());
                add_bs(ArKitBlendshape::MouthStretchRight.index());
                add_bs(ArKitBlendshape::MouthSmileLeft.index());
                add_bs(ArKitBlendshape::MouthSmileRight.index());
            }
            PhoneticStep::Oh => {
                let idx = ArKitBlendshape::MouthFunnel.index();
                self.ph_oh_fun_sum += raw_arkit[idx];
                self.ph_oh_vis_count += 1;
                add_bs(idx);
            }
            PhoneticStep::Silence | PhoneticStep::Done => {}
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
                peak[i] = (baseline[i] + 0.72).clamp(min_peak, 1.0);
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
            hands: existing.hands,
        }
    }

    fn finalize_hands(&self, existing: &CalibrationProfile) -> CalibrationProfile {
        let mut prof = existing.clone();
        prof.schema_version = CALIBRATION_SCHEMA_VERSION;
        prof.baseline.resize(ARKIT_COUNT, 0.0);
        prof.peak.resize(ARKIT_COUNT, 1.0);
        let inv_n = 1.0 / self.hand_sample_count.max(1) as f32;
        let mean_ratio = (self.hand_ratio_sum * inv_n).clamp(0.18, 0.78);
        let mean_ear_dx = self.hand_ear_dx_sum * inv_n;
        let face_metric_m = if (0.42..=1.45).contains(&mean_ear_dx) {
            (0.45 * 0.22 + 0.55 * (0.19 / mean_ear_dx).clamp(0.16, 0.30)).clamp(0.16, 0.30)
        } else {
            0.22
        };
        let mut open_mcp_bias_rad = [0.0f32; 5];
        for (dst, &sum) in open_mcp_bias_rad
            .iter_mut()
            .zip(self.hand_open_mcp_sum.iter())
        {
            *dst = (sum * inv_n * 0.75).clamp(0.0, 0.26);
        }
        prof.hands = HandCalibration {
            calibrated: true,
            palm_to_face_ratio: mean_ratio,
            face_metric_m,
            open_mcp_bias_rad,
        };
        prof
    }

    fn finalize_phonetics(&self, existing: &CalibrationProfile) -> CalibrationProfile {
        let mut prof = existing.clone();
        prof.schema_version = CALIBRATION_SCHEMA_VERSION;
        prof.is_calibrated = true;
        prof.baseline.resize(ARKIT_COUNT, 0.0);
        prof.peak.resize(ARKIT_COUNT, 1.0);

        if self.ph_silence_vis_count > 0 {
            let inv_n = 1.0 / self.ph_silence_vis_count as f32;
            for &idx in &[
                ArKitBlendshape::JawOpen.index(),
                ArKitBlendshape::MouthLowerDownLeft.index(),
                ArKitBlendshape::MouthLowerDownRight.index(),
                ArKitBlendshape::MouthFunnel.index(),
                ArKitBlendshape::MouthPucker.index(),
                ArKitBlendshape::MouthStretchLeft.index(),
                ArKitBlendshape::MouthStretchRight.index(),
            ] {
                let rest = (self.ph_silence_bs_sum[idx] * inv_n).clamp(0.0, 0.28);
                prof.baseline[idx] = rest;
                prof.peak[idx] = prof.peak[idx].max((rest + 0.22).min(1.0));
            }
        }

        let update_peak = |prof: &mut CalibrationProfile, idx: usize, measured: f32, floor: f32| {
            let base = prof.baseline[idx].clamp(0.0, 0.28);
            if measured > base + 0.10 {
                prof.peak[idx] = measured.clamp((base + floor).min(1.0), 1.0);
            }
        };

        let mean_bs = |idx: usize| -> f32 {
            let c = self.ph_bs_count[idx];
            if c > 0 {
                self.ph_bs_sum[idx] / c as f32
            } else {
                0.0
            }
        };

        for &idx in &[
            ArKitBlendshape::JawOpen.index(),
            ArKitBlendshape::MouthLowerDownLeft.index(),
            ArKitBlendshape::MouthLowerDownRight.index(),
        ] {
            update_peak(&mut prof, idx, mean_bs(idx), 0.38);
        }
        for &idx in &[
            ArKitBlendshape::MouthStretchLeft.index(),
            ArKitBlendshape::MouthStretchRight.index(),
            ArKitBlendshape::MouthSmileLeft.index(),
            ArKitBlendshape::MouthSmileRight.index(),
            ArKitBlendshape::MouthPucker.index(),
            ArKitBlendshape::MouthFunnel.index(),
        ] {
            update_peak(&mut prof, idx, mean_bs(idx), 0.22);
        }

        // Gentle per-vowel VRM gain compensation from steady-hold vowel averages.
        let mut vrm_gain = [1.0f32; 5];
        let soft_gain = |measured: f32, target: f32| -> f32 {
            if measured > 0.12 && measured < target {
                (target / measured).clamp(1.0, 1.45)
            } else {
                1.0
            }
        };
        let ah_mean = if self.ph_ah_vis_count > 0 {
            self.ph_ah_jaw_sum / self.ph_ah_vis_count as f32
        } else {
            0.0
        };
        let ee_mean = if self.ph_ee_vis_count > 0 {
            self.ph_ee_str_sum / self.ph_ee_vis_count as f32
        } else {
            0.0
        };
        let oo_mean = if self.ph_oo_vis_count > 0 {
            self.ph_oo_puk_sum / self.ph_oo_vis_count as f32
        } else {
            0.0
        };
        let eh_mean = if self.ph_eh_vis_count > 0 {
            0.5 * (self.ph_eh_jaw_sum + self.ph_eh_str_sum) / self.ph_eh_vis_count as f32
        } else {
            0.5 * (ee_mean + ah_mean)
        };
        let oh_mean = if self.ph_oh_vis_count > 0 {
            self.ph_oh_fun_sum / self.ph_oh_vis_count as f32
        } else {
            0.0
        };
        vrm_gain[0] = soft_gain(ah_mean, 0.72); // A
        vrm_gain[1] = soft_gain(ee_mean, 0.55); // I
        vrm_gain[2] = soft_gain(oo_mean, 0.62); // U
        vrm_gain[3] = soft_gain(eh_mean, 0.60); // E
        vrm_gain[4] = soft_gain(oh_mean, 0.62); // O

        let mut ph = prof.phonetics.clone();
        ph.calibrated = true;
        ph.vrm_vowel_gain = vrm_gain;
        if let Some(sil_ref) = self.measured_silence_ref() {
            ph.silence_calibrated = true;
            ph.silence_rms_ref = sil_ref;
        }
        if self.ph_voiced_samples >= 5 {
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
        }
        prof.phonetics = ph;
        prof
    }
}
