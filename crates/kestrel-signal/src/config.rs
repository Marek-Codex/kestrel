//! Configuration for Kestrel's anti-jank signal conditioning pipeline.

use serde::{Deserialize, Serialize};

fn default_eyebrow_gain() -> f32 {
    1.15
}
fn default_torso_lean_scale() -> f32 {
    0.15
}
fn default_finger_curl_gain() -> f32 {
    1.05
}
fn default_hand_reach_scale() -> f32 {
    1.0
}
fn default_hand_depth_offset_m() -> f32 {
    0.0
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct SignalConfig {
    /// Global smoothing slider in `[0.0, 1.0]` (`0` = ultra-raw, `1` = ultra-smooth).
    pub smoothing: f32,
    /// Freeze gaze and suppress blink-induced brow/head-pitch jitter when blinking.
    pub blink_lock_enabled: bool,
    /// Normalized blink threshold `[0.25, 0.90]` that triggers blink lock.
    pub blink_threshold: f32,
    /// Compensates resting eyelid & mouth-frown baselines when looking down (`[0.0, 1.0]`).
    pub pitch_compensation: f32,
    /// Slowly adapts resting head pose & neutral expressions while relaxed (prevents slouch RBF).
    pub auto_drift_enabled: bool,
    /// Time constant (seconds) for resting posture drift adaptation.
    pub drift_tau_sec: f32,
    /// Mutual-exclusion & soft-knee anatomical clamping (prevents eyelids clipping through cheeks).
    pub anatomical_limiter: bool,
    /// Threshold where the soft-knee compressor begins gently rolling off towards `1.0`.
    pub soft_knee_start: f32,
    /// Suppresses tiny webcam noise near zero.
    pub deadzone: f32,
    /// Global blendshape expressiveness multiplier (`[0.5, 2.0]`).
    pub expressiveness_gain: f32,
    /// Multiplier for the 5 ARKit eyebrow channels (`[0.5, 2.5]`) applied across all outputs.
    #[serde(default = "default_eyebrow_gain")]
    pub eyebrow_gain: f32,
    /// Spine torso lean intensity for non-Warudo outputs such as VMC (`[0.0, 1.0]`).
    #[serde(default = "default_torso_lean_scale")]
    pub torso_lean_scale: f32,
    /// Finger joint curl multiplier (`[0.0, 2.0]`) applied across VMC & Warudo outputs.
    #[serde(default = "default_finger_curl_gain")]
    pub finger_curl_gain: f32,
    /// Hand X/Y reach scale around the head/ear anchor (`[0.5, 2.0]`).
    #[serde(default = "default_hand_reach_scale")]
    pub hand_reach_scale: f32,
    /// Fine hand depth offset in meters relative to calibrated head plane (`[-0.20, 0.25]`).
    #[serde(default = "default_hand_depth_offset_m")]
    pub hand_depth_offset_m: f32,
    /// Swaps Left and Right arm/hand mapping independently of head tracking.
    #[serde(default)]
    pub swap_hands: bool,
    /// Mirrors head yaw/roll, gaze X, and L/R channels for selfie webcam preview feel.
    pub mirror_x: bool,
    /// Smoothly decays pose, gaze, hands, and expressions to neutral when tracking drops.
    pub tracking_loss_recovery: bool,
    /// Emits gentle natural blinks during extended tracking loss or privacy rest mode.
    pub procedural_idle_blink: bool,
    /// Fuses optional local WASAPI microphone formant analysis into lip/jaw channels.
    pub audio_lips_enabled: bool,
    /// Blend strength of audio-assisted lip tracking (`[0.0, 1.0]`).
    pub audio_lips_weight: f32,
    /// Privacy/freeze hotkey mode: smoothly parks avatar in neutral rest pose and ignores mic/cam.
    pub privacy_rest_mode: bool,
}

impl Default for SignalConfig {
    fn default() -> Self {
        Self {
            smoothing: 0.45,
            blink_lock_enabled: true,
            blink_threshold: 0.58,
            pitch_compensation: 0.75,
            auto_drift_enabled: true,
            drift_tau_sec: 16.0,
            anatomical_limiter: true,
            soft_knee_start: 0.82,
            deadzone: 0.03,
            expressiveness_gain: 1.0,
            eyebrow_gain: default_eyebrow_gain(),
            torso_lean_scale: default_torso_lean_scale(),
            finger_curl_gain: default_finger_curl_gain(),
            hand_reach_scale: default_hand_reach_scale(),
            hand_depth_offset_m: default_hand_depth_offset_m(),
            swap_hands: false,
            mirror_x: true,
            tracking_loss_recovery: true,
            procedural_idle_blink: true,
            audio_lips_enabled: false,
            audio_lips_weight: 0.55,
            privacy_rest_mode: false,
        }
    }
}

impl SignalConfig {
    /// Maps normalized `smoothing` `[0..1]` to `(min_cutoff, beta, d_cutoff)` for blendshapes.
    pub fn blendshape_euro_params(&self) -> (f32, f32, f32) {
        let s = self.smoothing.clamp(0.0, 1.0);
        let min_cutoff = 4.2 - s * 3.1; // 4.2 Hz (snappy) -> 1.1 Hz (silky)
        let beta = 1.6 - s * 1.15; // adaptive speed responsiveness
        (min_cutoff, beta.max(0.25), 1.5)
    }

    /// Maps normalized `smoothing` `[0..1]` to `(min_cutoff, beta, d_cutoff)` for head pose.
    pub fn pose_euro_params(&self) -> (f32, f32, f32) {
        let s = self.smoothing.clamp(0.0, 1.0);
        let min_cutoff = 3.2 - s * 2.4; // 3.2 Hz -> 0.8 Hz
        let beta = 0.85 - s * 0.55;
        (min_cutoff, beta.max(0.15), 1.2)
    }
}
