//! Anti-jank signal conditioning pipeline:
//! 1. Optional selfie mirror_x remap
//! 2. Recenter & gentle resting posture drift guard (slouching never causes RBF)
//! 3. Pitch-compensated eyelid / frown baseline correction
//! 4. Calibration normalization + deadzone + expressiveness gain
//! 5. Blink lock: freezes gaze & dampens blink-induced head-pitch spikes
//! 6. Anatomical mutual-exclusion + C1 soft-knee limiter (no eyelid-through-cheek clipping)
//! 7. 1-Euro adaptive smoothing on pose, gaze, and blendshapes
//! 8. VRM 11-expression vowel solver (A/I/U/E/O + Blink/Joy/Angry/Sorrow/Fun)

use crate::calibration::{CalibrationProfile, HandCalSample};
use crate::config::SignalConfig;
use crate::one_euro::{OneEuroQuat, OneEuroScalar, OneEuroVec3};
use kestrel_proto::{
    euler_deg_to_quat, map_arkit_to_openxr,
    math::{build_seated_upper_scaffold, solve_two_bone_ik},
    quat_to_euler_deg, ArKitBlendshape as A, KestrelFrame, VrmExpression as V, ARKIT_COUNT,
    ARKIT_LR_PAIRS, HAND_LANDMARK_COUNT, KESTREL_FLAG_AUDIO_LIPS, KESTREL_FLAG_BLINK_LOCKED,
    KESTREL_FLAG_CALIBRATED, KESTREL_FLAG_FACE_VALID, KESTREL_FLAG_FROZEN, KESTREL_FLAG_GNM_ENGINE,
    KESTREL_FLAG_LEFT_HAND_VALID, KESTREL_FLAG_MIRRORED, KESTREL_FLAG_POSE_VALID,
    KESTREL_FLAG_RIGHT_HAND_VALID, KESTREL_FLAG_TRACKING_DEGRADED, OPENXR_COUNT, OPENXR_LR_PAIRS,
    POSE_UPPER_COUNT, VRM_COUNT,
};

/// Lightweight microphone formant snapshot fused into lip/jaw channels when enabled.
#[derive(Debug, Clone, Copy, Default)]
pub struct AudioLipSample {
    pub speaking: bool,
    pub jaw_open: f32,
    pub mouth_funnel: f32,
    pub mouth_pucker: f32,
    pub mouth_stretch: f32,
    pub consonant_press: f32,
}

#[derive(Debug, Clone)]
pub struct RawTrackingSample {
    pub face_valid: bool,
    pub left_hand_valid: bool,
    pub right_hand_valid: bool,
    pub pose_valid: bool,
    pub is_gnm_engine: bool,
    pub has_native_openxr: bool,
    pub timestamp_ns: u64,
    pub confidence: f32,
    pub inference_ms: f32,
    pub head_pos: [f32; 3],
    pub head_euler_deg: [f32; 3],
    pub left_eye_euler_deg: [f32; 2],
    pub right_eye_euler_deg: [f32; 2],
    pub arkit: [f32; ARKIT_COUNT],
    pub openxr: [f32; OPENXR_COUNT],
    pub left_hand: [[f32; 3]; HAND_LANDMARK_COUNT],
    pub right_hand: [[f32; 3]; HAND_LANDMARK_COUNT],
    pub pose_upper: [[f32; 3]; POSE_UPPER_COUNT],
    pub audio_lips: Option<AudioLipSample>,
    pub hand_cal: Option<HandCalSample>,
    pub cached_tick: bool,
}

impl Default for RawTrackingSample {
    fn default() -> Self {
        Self {
            face_valid: false,
            left_hand_valid: false,
            right_hand_valid: false,
            pose_valid: false,
            is_gnm_engine: false,
            has_native_openxr: false,
            timestamp_ns: 0,
            confidence: 0.0,
            inference_ms: 0.0,
            head_pos: [0.0; 3],
            head_euler_deg: [0.0; 3],
            left_eye_euler_deg: [0.0; 2],
            right_eye_euler_deg: [0.0; 2],
            arkit: [0.0; ARKIT_COUNT],
            openxr: [0.0; OPENXR_COUNT],
            left_hand: [[0.0; 3]; HAND_LANDMARK_COUNT],
            right_hand: [[0.0; 3]; HAND_LANDMARK_COUNT],
            pose_upper: [[0.0; 3]; POSE_UPPER_COUNT],
            audio_lips: None,
            hand_cal: None,
            cached_tick: false,
        }
    }
}

/// C1-continuous soft-knee limiter mapping `[0, +inf)` smoothly into `[0, 1]`.
#[inline]
pub fn soft_knee_01(x: f32, knee_start: f32) -> f32 {
    if !x.is_finite() || x <= 0.0 {
        return 0.0;
    }
    let k = knee_start.clamp(0.4, 0.98);
    if x <= k {
        return x;
    }
    let headroom = (1.0 - k).max(1e-4);
    let excess = (x - k) / headroom;
    (k + headroom * excess.tanh()).clamp(0.0, 1.0)
}

/// Solves 11 standard VRM 0.x/1.0 expressions from 52 ARKit blendshapes.
pub fn solve_vrm_expressions(arkit: &[f32; ARKIT_COUNT]) -> [f32; VRM_COUNT] {
    let jaw = arkit[A::JawOpen.index()].clamp(0.0, 1.0);
    let funnel = arkit[A::MouthFunnel.index()].clamp(0.0, 1.0);
    let pucker = arkit[A::MouthPucker.index()].clamp(0.0, 1.0);
    let stretch = 0.5 * (arkit[A::MouthStretchLeft.index()] + arkit[A::MouthStretchRight.index()]);
    let smile = 0.5 * (arkit[A::MouthSmileLeft.index()] + arkit[A::MouthSmileRight.index()]);
    let cheek_sq = 0.5 * (arkit[A::CheekSquintLeft.index()] + arkit[A::CheekSquintRight.index()]);
    let frown = 0.5 * (arkit[A::MouthFrownLeft.index()] + arkit[A::MouthFrownRight.index()]);
    let brow_dn = 0.5 * (arkit[A::BrowDownLeft.index()] + arkit[A::BrowDownRight.index()]);
    let brow_in = arkit[A::BrowInnerUp.index()].clamp(0.0, 1.0);
    let press = 0.5 * (arkit[A::MouthPressLeft.index()] + arkit[A::MouthPressRight.index()]);

    let roundness = (pucker.max(funnel)).clamp(0.0, 1.0);
    let a = (jaw * (1.0 - 0.65 * roundness)).clamp(0.0, 1.0);
    let i = ((stretch * 0.75 + smile * 0.45) * (1.0 - 0.7 * roundness) * (1.0 - 0.45 * jaw))
        .clamp(0.0, 1.0);
    let u = (pucker * (1.0 - 0.55 * jaw)).clamp(0.0, 1.0);
    let e = ((jaw * 0.55 + 0.25) * (stretch * 0.6 + smile * 0.4) * (1.0 - 0.6 * roundness))
        .clamp(0.0, 1.0);
    let o = (funnel * 0.85 + jaw * funnel * 0.45 + pucker * jaw * 0.25).clamp(0.0, 1.0);

    let mut out = [0.0f32; VRM_COUNT];
    out[V::A as usize] = a;
    out[V::I as usize] = i;
    out[V::U as usize] = u;
    out[V::E as usize] = e;
    out[V::O as usize] = o;
    out[V::BlinkL as usize] = arkit[A::EyeBlinkLeft.index()].clamp(0.0, 1.0);
    out[V::BlinkR as usize] = arkit[A::EyeBlinkRight.index()].clamp(0.0, 1.0);
    out[V::Joy as usize] = (smile * 0.85 + cheek_sq * 0.35).clamp(0.0, 1.0);
    out[V::Angry as usize] = (brow_dn * 0.85 + press * 0.30).clamp(0.0, 1.0);
    out[V::Sorrow as usize] = (frown * 0.75 + brow_in * 0.40).clamp(0.0, 1.0);
    out[V::Fun as usize] = (smile * 0.65 + cheek_sq * 0.50).clamp(0.0, 1.0);
    out
}

const EYE_LOOK_INDICES: &[usize] = &[
    A::EyeLookDownLeft as usize,
    A::EyeLookInLeft as usize,
    A::EyeLookOutLeft as usize,
    A::EyeLookUpLeft as usize,
    A::EyeLookDownRight as usize,
    A::EyeLookInRight as usize,
    A::EyeLookOutRight as usize,
    A::EyeLookUpRight as usize,
];

pub struct SignalProcessor {
    cfg: SignalConfig,
    cal: CalibrationProfile,
    pos_filter: OneEuroVec3,
    quat_filter: OneEuroQuat,
    eye_l_filter: [OneEuroScalar; 2],
    eye_r_filter: [OneEuroScalar; 2],
    arkit_filters: [OneEuroScalar; ARKIT_COUNT],
    openxr_filters: [OneEuroScalar; OPENXR_COUNT],

    frame_counter: u64,
    fps_ema: f32,
    pending_recenter: bool,
    neutral_pos: [f32; 3],
    neutral_euler: [f32; 3],
    has_neutral: bool,

    // Held states during blink lock
    held_eye_l: [f32; 2],
    held_eye_r: [f32; 2],
    held_eye_look: [f32; 8],
    held_head_pitch: f32,
    prev_blink_locked: bool,
    last_head_euler: [f32; 3],
    has_prev_pose: bool,

    // Tracking-loss recovery & graceful degradation
    face_seen_ever: bool,
    face_loss_sec: f32,
    face_blend: f32,
    idle_clock_sec: f32,
    last_valid_pos: [f32; 3],
    last_valid_euler: [f32; 3],
    last_valid_eye_l: [f32; 2],
    last_valid_eye_r: [f32; 2],
    last_valid_arkit: [f32; ARKIT_COUNT],
    left_hand_blend: f32,
    right_hand_blend: f32,
    last_left_hand: [[f32; 3]; HAND_LANDMARK_COUNT],
    last_right_hand: [[f32; 3]; HAND_LANDMARK_COUNT],

    // 1-Euro smoothing & outlier jump damping for upper-body pose and both hands
    pose_filters: [OneEuroVec3; POSE_UPPER_COUNT],
    left_hand_filters: [OneEuroVec3; HAND_LANDMARK_COUNT],
    right_hand_filters: [OneEuroVec3; HAND_LANDMARK_COUNT],
    prev_pose_valid: bool,
    prev_left_hand_valid: bool,
    prev_right_hand_valid: bool,
    last_pose_filt: [[f32; 3]; POSE_UPPER_COUNT],
    last_left_hand_filt: [[f32; 3]; HAND_LANDMARK_COUNT],
    last_right_hand_filt: [[f32; 3]; HAND_LANDMARK_COUNT],
}

impl Default for SignalProcessor {
    fn default() -> Self {
        Self::new(SignalConfig::default(), CalibrationProfile::default())
    }
}

impl SignalProcessor {
    pub fn new(cfg: SignalConfig, cal: CalibrationProfile) -> Self {
        let (b_mc, b_beta, b_dc) = cfg.blendshape_euro_params();
        let (p_mc, p_beta, p_dc) = cfg.pose_euro_params();
        let has_neutral = cal.is_calibrated;
        let neutral_pos = cal.neutral_head_pos;
        let neutral_euler = cal.neutral_head_euler_deg;
        Self {
            cfg,
            cal,
            pos_filter: OneEuroVec3::new(p_mc, p_beta, p_dc),
            quat_filter: OneEuroQuat::new(p_mc, p_beta, p_dc),
            eye_l_filter: [OneEuroScalar::new(b_mc, b_beta, b_dc); 2],
            eye_r_filter: [OneEuroScalar::new(b_mc, b_beta, b_dc); 2],
            arkit_filters: [OneEuroScalar::new(b_mc, b_beta, b_dc); ARKIT_COUNT],
            openxr_filters: [OneEuroScalar::new(b_mc, b_beta, b_dc); OPENXR_COUNT],
            frame_counter: 0,
            fps_ema: 60.0,
            pending_recenter: false,
            neutral_pos,
            neutral_euler,
            has_neutral,
            held_eye_l: [0.0; 2],
            held_eye_r: [0.0; 2],
            held_eye_look: [0.0; 8],
            held_head_pitch: 0.0,
            prev_blink_locked: false,
            last_head_euler: [0.0; 3],
            has_prev_pose: false,
            face_seen_ever: false,
            face_loss_sec: 0.0,
            face_blend: 0.0,
            idle_clock_sec: 0.0,
            last_valid_pos: [0.0; 3],
            last_valid_euler: [0.0; 3],
            last_valid_eye_l: [0.0; 2],
            last_valid_eye_r: [0.0; 2],
            last_valid_arkit: [0.0; ARKIT_COUNT],
            left_hand_blend: 0.0,
            right_hand_blend: 0.0,
            last_left_hand: [[0.0; 3]; HAND_LANDMARK_COUNT],
            last_right_hand: [[0.0; 3]; HAND_LANDMARK_COUNT],
            pose_filters: [OneEuroVec3::new(p_mc, p_beta, p_dc); POSE_UPPER_COUNT],
            left_hand_filters: [OneEuroVec3::new(p_mc * 1.25, p_beta * 1.25, p_dc);
                HAND_LANDMARK_COUNT],
            right_hand_filters: [OneEuroVec3::new(p_mc * 1.25, p_beta * 1.25, p_dc);
                HAND_LANDMARK_COUNT],
            prev_pose_valid: false,
            prev_left_hand_valid: false,
            prev_right_hand_valid: false,
            last_pose_filt: [[0.0; 3]; POSE_UPPER_COUNT],
            last_left_hand_filt: [[0.0; 3]; HAND_LANDMARK_COUNT],
            last_right_hand_filt: [[0.0; 3]; HAND_LANDMARK_COUNT],
        }
    }

    pub fn config(&self) -> &SignalConfig {
        &self.cfg
    }

    pub fn set_config(&mut self, cfg: SignalConfig) {
        self.cfg = cfg;
        let (b_mc, b_beta, b_dc) = self.cfg.blendshape_euro_params();
        let (p_mc, p_beta, p_dc) = self.cfg.pose_euro_params();
        self.pos_filter.set_params(p_mc, p_beta, p_dc);
        self.quat_filter.set_params(p_mc, p_beta, p_dc);
        for f in &mut self.eye_l_filter {
            f.set_params(b_mc, b_beta, b_dc);
        }
        for f in &mut self.eye_r_filter {
            f.set_params(b_mc, b_beta, b_dc);
        }
        for f in &mut self.arkit_filters {
            f.set_params(b_mc, b_beta, b_dc);
        }
        for f in &mut self.openxr_filters {
            f.set_params(b_mc, b_beta, b_dc);
        }
        for f in &mut self.pose_filters {
            f.set_params(p_mc, p_beta, p_dc);
        }
        for f in &mut self.left_hand_filters {
            f.set_params(p_mc * 1.25, p_beta * 1.25, p_dc);
        }
        for f in &mut self.right_hand_filters {
            f.set_params(p_mc * 1.25, p_beta * 1.25, p_dc);
        }
    }

    pub fn calibration(&self) -> &CalibrationProfile {
        &self.cal
    }

    pub fn set_calibration(&mut self, cal: CalibrationProfile) {
        self.neutral_pos = cal.neutral_head_pos;
        self.neutral_euler = cal.neutral_head_euler_deg;
        self.has_neutral = cal.is_calibrated;
        self.cal = cal;
    }

    pub fn recenter_now(&mut self) {
        self.pending_recenter = true;
    }

    pub fn process(&mut self, raw: &RawTrackingSample, dt_sec: f32) -> KestrelFrame {
        let dt = dt_sec.clamp(1.0 / 500.0, 0.25);
        self.frame_counter = self.frame_counter.wrapping_add(1);
        self.idle_clock_sec += dt;
        let inst_fps = (1.0 / dt).clamp(1.0, 240.0);
        self.fps_ema = self.fps_ema * 0.9 + inst_fps * 0.1;

        let mut out = KestrelFrame {
            version: kestrel_proto::KESTREL_PROTO_VERSION,
            frame_number: self.frame_counter,
            timestamp_ns: raw.timestamp_ns,
            confidence: raw.confidence.clamp(0.0, 1.0),
            inference_ms: raw.inference_ms.max(0.0),
            fps: self.fps_ema,
            ..Default::default()
        };

        if self.cal.is_calibrated {
            out.flags |= KESTREL_FLAG_CALIBRATED;
        }
        if raw.is_gnm_engine {
            out.flags |= KESTREL_FLAG_GNM_ENGINE;
        }

        // Privacy / freeze rest mode: smoothly park avatar in calm neutral pose, ignore cam & mic.
        if self.cfg.privacy_rest_mode {
            out.flags |= KESTREL_FLAG_FROZEN | KESTREL_FLAG_TRACKING_DEGRADED;
            if self.cfg.mirror_x {
                out.flags |= KESTREL_FLAG_MIRRORED;
            }
            self.face_blend *= (-dt / 0.25).exp();
            self.left_hand_blend *= (-dt / 0.25).exp();
            self.right_hand_blend *= (-dt / 0.25).exp();
            let mut arkit = [0.0f32; ARKIT_COUNT];
            if self.cfg.procedural_idle_blink {
                let b = idle_blink_pulse(self.idle_clock_sec);
                arkit[A::EyeBlinkLeft.index()] = b;
                arkit[A::EyeBlinkRight.index()] = b;
            }
            let pos = self.pos_filter.filter([0.0; 3], dt);
            let q = self.quat_filter.filter([0.0, 0.0, 0.0, 1.0], dt);
            let e = quat_to_euler_deg(q);
            out.head_pos = pos;
            out.head_quat = q;
            out.head_euler_deg = e;
            out.left_eye_euler_deg = [
                self.eye_l_filter[0].filter(0.0, dt),
                self.eye_l_filter[1].filter(0.0, dt),
            ];
            out.right_eye_euler_deg = [
                self.eye_r_filter[0].filter(0.0, dt),
                self.eye_r_filter[1].filter(0.0, dt),
            ];
            for i in 0..ARKIT_COUNT {
                out.arkit[i] = self.arkit_filters[i].filter(arkit[i], dt).clamp(0.0, 1.0);
            }
            let ox = map_arkit_to_openxr(&out.arkit);
            for i in 0..OPENXR_COUNT {
                out.openxr[i] = self.openxr_filters[i].filter(ox[i], dt).clamp(0.0, 1.0);
            }
            out.vrm = solve_vrm_expressions(&out.arkit);
            return out;
        }

        if raw.face_valid {
            out.flags |= KESTREL_FLAG_FACE_VALID;
        }

        // Work in canonical anatomical (unmirrored) space for recenter, calibration, and drift
        // guard so CalibrationProfile values recorded from raw frames always match 1:1 regardless
        // of mirror_x.
        let mut head_pos = raw.head_pos;
        let head_euler = raw.head_euler_deg;
        let mut eye_l = raw.left_eye_euler_deg;
        let mut eye_r = raw.right_eye_euler_deg;
        let mut arkit = raw.arkit;
        let mut raw_openxr = raw.openxr;
        let mut left_hand = raw.left_hand;
        let mut right_hand = raw.right_hand;
        let mut left_hand_valid = raw.left_hand_valid;
        let mut right_hand_valid = raw.right_hand_valid;
        let mut pose_upper = raw.pose_upper;

        // 1. Recenter & gentle resting posture drift guard (canonical unmirrored space).
        if self.pending_recenter || (!self.has_neutral && raw.face_valid) {
            self.neutral_pos = head_pos;
            self.neutral_euler = head_euler;
            self.has_neutral = true;
            self.pending_recenter = false;
        }

        let mut rel_pos = [
            head_pos[0] - self.neutral_pos[0],
            head_pos[1] - self.neutral_pos[1],
            head_pos[2] - self.neutral_pos[2],
        ];
        let mut rel_euler = [
            head_euler[0] - self.neutral_euler[0],
            head_euler[1] - self.neutral_euler[1],
            head_euler[2] - self.neutral_euler[2],
        ];

        // 2. Calibration normalization + pitch compensation (prevents RBF when looking down).
        let down_pitch_deg = (-rel_euler[0]).max(0.0);
        let eye_pitch_comp =
            down_pitch_deg * self.cal.pitch_eye_slope * self.cfg.pitch_compensation.clamp(0.0, 1.0);
        let frown_pitch_comp = down_pitch_deg * 0.004 * self.cfg.pitch_compensation.clamp(0.0, 1.0);

        let deadzone = self.cfg.deadzone.clamp(0.0, 0.25);
        let gain = self.cfg.expressiveness_gain.clamp(0.5, 2.0);
        for (i, v) in arkit.iter_mut().enumerate() {
            let mut val = if self.cal.is_calibrated {
                self.cal.normalize_channel(i, *v)
            } else {
                v.clamp(0.0, 1.35)
            };

            if i == A::EyeBlinkLeft.index() || i == A::EyeBlinkRight.index() {
                val = (val - eye_pitch_comp).max(0.0);
            } else if i == A::MouthFrownLeft.index() || i == A::MouthFrownRight.index() {
                val = (val - frown_pitch_comp).max(0.0);
            }

            if val <= deadzone {
                val = 0.0;
            } else if deadzone > 0.0 {
                val = (val - deadzone) / (1.0 - deadzone).max(0.2);
            }
            *v = (val * gain).max(0.0);
        }
        // Apply unified eyebrow sensitivity gain across all downstream protocols.
        let brow_gain = self.cfg.eyebrow_gain.clamp(0.5, 2.5);
        for bi in [
            A::BrowDownLeft.index(),
            A::BrowDownRight.index(),
            A::BrowInnerUp.index(),
            A::BrowOuterUpLeft.index(),
            A::BrowOuterUpRight.index(),
        ] {
            arkit[bi] = (arkit[bi] * brow_gain).max(0.0);
        }

        // Gentle slouch drift adaptation only when user is calm & centered (unmirrored space).
        let raw_rel_euler = rel_euler;
        if raw.face_valid && self.cfg.auto_drift_enabled && self.has_prev_pose {
            let speed = (raw_rel_euler[0] - self.last_head_euler[0]).abs()
                + (raw_rel_euler[1] - self.last_head_euler[1]).abs()
                + (raw_rel_euler[2] - self.last_head_euler[2]).abs();
            let blink_avg =
                0.5 * (arkit[A::EyeBlinkLeft.index()] + arkit[A::EyeBlinkRight.index()]);
            let jaw = arkit[A::JawOpen.index()];
            if speed < 1.2 && blink_avg < 0.25 && jaw < 0.15 {
                let tau = self.cfg.drift_tau_sec.clamp(2.0, 60.0);
                let k = (dt / tau).clamp(0.0, 0.05);
                for i in 0..3 {
                    self.neutral_pos[i] += (head_pos[i] - self.neutral_pos[i]) * k;
                    self.neutral_euler[i] += (head_euler[i] - self.neutral_euler[i]) * k * 0.35;
                }
            }
        }

        // 3. Optional mirror_x transform for natural selfie preview feel (tags KESTREL_FLAG_MIRRORED).
        if self.cfg.mirror_x {
            out.flags |= KESTREL_FLAG_MIRRORED;
            head_pos[0] = -head_pos[0];
            rel_pos[0] = -rel_pos[0];
            rel_euler[1] = -rel_euler[1];
            rel_euler[2] = -rel_euler[2];
            let orig_l = eye_l;
            eye_l = [eye_r[0], -eye_r[1]];
            eye_r = [orig_l[0], -orig_l[1]];
            for &(l, r) in &ARKIT_LR_PAIRS {
                arkit.swap(l.index(), r.index());
            }
            if raw.has_native_openxr {
                for &(l, r) in &OPENXR_LR_PAIRS {
                    raw_openxr.swap(l, r);
                }
            }
            for p in &mut left_hand {
                p[0] = -p[0];
            }
            for p in &mut right_hand {
                p[0] = -p[0];
            }
            std::mem::swap(&mut left_hand, &mut right_hand);
            std::mem::swap(&mut left_hand_valid, &mut right_hand_valid);
            for p in &mut pose_upper {
                p[0] = -p[0];
            }
            pose_upper.swap(1, 2); // L/R shoulders
            pose_upper.swap(3, 4); // L/R elbows
            pose_upper.swap(5, 6); // L/R wrists
            pose_upper.swap(7, 8); // L/R hips
        }

        // Optional independent hand/arm L/R swap without mirroring head yaw or face blendshapes.
        if self.cfg.swap_hands {
            let cx = pose_upper[0][0];
            for p in &mut left_hand {
                p[0] = 2.0 * cx - p[0];
            }
            for p in &mut right_hand {
                p[0] = 2.0 * cx - p[0];
            }
            std::mem::swap(&mut left_hand, &mut right_hand);
            std::mem::swap(&mut left_hand_valid, &mut right_hand_valid);
            for p in pose_upper.iter_mut().take(7).skip(1) {
                p[0] = 2.0 * cx - p[0];
            }
            pose_upper.swap(1, 2); // L/R shoulders
            pose_upper.swap(3, 4); // L/R elbows
            pose_upper.swap(5, 6); // L/R wrists
        }

        // 3b. Graceful tracking-loss recovery & low-confidence damping.
        if self.cfg.tracking_loss_recovery {
            if raw.face_valid {
                if !self.face_seen_ever {
                    self.face_blend = 1.0;
                } else {
                    self.face_blend = 1.0 - (1.0 - self.face_blend) * (-dt / 0.14).exp();
                }
                self.face_seen_ever = true;
                self.face_loss_sec = 0.0;
                let conf_scale = if raw.confidence > 0.0 && raw.confidence < 0.65 {
                    out.flags |= KESTREL_FLAG_TRACKING_DEGRADED;
                    (raw.confidence / 0.65).clamp(0.35, 1.0)
                } else {
                    1.0
                };
                let b = self.face_blend;
                for i in 0..3 {
                    rel_pos[i] = self.last_valid_pos[i] * (1.0 - b) + rel_pos[i] * b;
                    rel_euler[i] = self.last_valid_euler[i] * (1.0 - b) + rel_euler[i] * b;
                }
                for i in 0..2 {
                    eye_l[i] = self.last_valid_eye_l[i] * (1.0 - b) + eye_l[i] * b;
                    eye_r[i] = self.last_valid_eye_r[i] * (1.0 - b) + eye_r[i] * b;
                }
                for (i, v) in arkit.iter_mut().enumerate() {
                    let target = *v * conf_scale;
                    *v = self.last_valid_arkit[i] * (1.0 - b) + target * b;
                }
                self.last_valid_pos = rel_pos;
                self.last_valid_euler = rel_euler;
                self.last_valid_eye_l = eye_l;
                self.last_valid_eye_r = eye_r;
                self.last_valid_arkit = arkit;
            } else if self.face_seen_ever {
                self.face_loss_sec += dt;
                out.flags |= KESTREL_FLAG_TRACKING_DEGRADED;
                if self.face_loss_sec > 0.10 {
                    let decay = (-dt / 0.42).exp();
                    self.face_blend *= decay;
                    for i in 0..3 {
                        self.last_valid_pos[i] *= decay;
                        self.last_valid_euler[i] *= decay;
                    }
                    for i in 0..2 {
                        self.last_valid_eye_l[i] *= decay;
                        self.last_valid_eye_r[i] *= decay;
                    }
                    for v in &mut self.last_valid_arkit {
                        *v *= decay;
                    }
                }
                rel_pos = self.last_valid_pos;
                rel_euler = self.last_valid_euler;
                eye_l = self.last_valid_eye_l;
                eye_r = self.last_valid_eye_r;
                arkit = self.last_valid_arkit;
                if self.cfg.procedural_idle_blink && self.face_loss_sec > 0.6 {
                    let ib = idle_blink_pulse(self.idle_clock_sec);
                    arkit[A::EyeBlinkLeft.index()] = arkit[A::EyeBlinkLeft.index()].max(ib);
                    arkit[A::EyeBlinkRight.index()] = arkit[A::EyeBlinkRight.index()].max(ib);
                }
            }
        } else if raw.face_valid {
            self.face_seen_ever = true;
            self.face_loss_sec = 0.0;
            self.face_blend = 1.0;
            self.last_valid_pos = rel_pos;
            self.last_valid_euler = rel_euler;
            self.last_valid_eye_l = eye_l;
            self.last_valid_eye_r = eye_r;
            self.last_valid_arkit = arkit;
        }

        // Ensure a calm seated upper-body scaffold whenever either hand is tracked OR smoothly
        // lowering during recovery, eliminating horizontal T-pose flashes when pose drops out.
        let left_recovering =
            !left_hand_valid && self.cfg.tracking_loss_recovery && self.left_hand_blend > 0.05;
        let right_recovering =
            !right_hand_valid && self.cfg.tracking_loss_recovery && self.right_hand_blend > 0.05;
        let mut pose_active = raw.pose_valid;
        if !pose_active
            && (left_hand_valid || right_hand_valid || left_recovering || right_recovering)
        {
            let anchor_head = if raw.face_valid {
                head_pos
            } else {
                let nx = if self.cfg.mirror_x {
                    -self.neutral_pos[0]
                } else {
                    self.neutral_pos[0]
                };
                [
                    nx + rel_pos[0],
                    self.neutral_pos[1] + rel_pos[1],
                    self.neutral_pos[2] + rel_pos[2],
                ]
            };
            pose_upper = build_seated_upper_scaffold(anchor_head, rel_euler);
            pose_active = true;
        }
        if pose_active {
            out.flags |= KESTREL_FLAG_POSE_VALID;
        }

        // Smoothly lower & 1-Euro filter hands with outlier slew clamp and coherent 2-bone elbow IK.
        let max_step = 4.0 * dt;
        let clamp_step = |prev: [f32; 3], cur: [f32; 3]| -> [f32; 3] {
            let dx = cur[0] - prev[0];
            let dy = cur[1] - prev[1];
            let dz = cur[2] - prev[2];
            let dist = (dx * dx + dy * dy + dz * dz).sqrt();
            if dist > max_step {
                let s = max_step / dist;
                [prev[0] + dx * s, prev[1] + dy * s, prev[2] + dz * s]
            } else {
                cur
            }
        };

        for (
            is_left,
            sh_idx,
            el_idx,
            wr_idx,
            valid,
            blend,
            last,
            cur,
            filters,
            prev_valid,
            last_filt,
            flag,
        ) in [
            (
                true,
                1usize,
                3usize,
                5usize,
                left_hand_valid,
                &mut self.left_hand_blend,
                &mut self.last_left_hand,
                &mut left_hand,
                &mut self.left_hand_filters,
                &mut self.prev_left_hand_valid,
                &mut self.last_left_hand_filt,
                KESTREL_FLAG_LEFT_HAND_VALID,
            ),
            (
                false,
                2usize,
                4usize,
                6usize,
                right_hand_valid,
                &mut self.right_hand_blend,
                &mut self.last_right_hand,
                &mut right_hand,
                &mut self.right_hand_filters,
                &mut self.prev_right_hand_valid,
                &mut self.last_right_hand_filt,
                KESTREL_FLAG_RIGHT_HAND_VALID,
            ),
        ] {
            let side_sign = if is_left { 1.0f32 } else { -1.0f32 };
            if valid {
                if !*prev_valid && *blend <= 0.06 {
                    for f in filters.iter_mut() {
                        f.reset();
                    }
                    *last_filt = *cur;
                }
                for j in 0..HAND_LANDMARK_COUNT {
                    let target = if *prev_valid {
                        clamp_step(last_filt[j], cur[j])
                    } else {
                        cur[j]
                    };
                    let sm = filters[j].filter(target, dt);
                    cur[j] = sm;
                    last_filt[j] = sm;
                }
                if pose_active {
                    pose_upper[wr_idx] = cur[0];
                    let pole = kestrel_proto::math::seated_armrest_pole(is_left);
                    pose_upper[el_idx] =
                        solve_two_bone_ik(pose_upper[sh_idx], cur[0], 0.27, 0.25, pole);
                }
                *blend = 1.0;
                *last = *cur;
                *prev_valid = true;
                out.flags |= flag;
            } else if self.cfg.tracking_loss_recovery && *blend > 0.05 {
                *blend *= (-dt / 0.28).exp();
                let b = *blend;
                let sh = pose_upper[sh_idx];
                let rest_wrist = [sh[0] + side_sign * 0.04, sh[1] - 0.44, sh[2] + 0.11];
                let w_cur = [
                    rest_wrist[0] * (1.0 - b) + last[0][0] * b,
                    rest_wrist[1] * (1.0 - b) + last[0][1] * b,
                    rest_wrist[2] * (1.0 - b) + last[0][2] * b,
                ];
                // Keep palm/finger relative vectors rigid so palm basis orthonormalization never degenerates.
                for (dst, src) in cur.iter_mut().zip(last.iter()) {
                    *dst = [
                        w_cur[0] + (src[0] - last[0][0]),
                        w_cur[1] + (src[1] - last[0][1]),
                        w_cur[2] + (src[2] - last[0][2]),
                    ];
                }
                if pose_active {
                    pose_upper[wr_idx] = w_cur;
                    let pole = kestrel_proto::math::seated_armrest_pole(is_left);
                    pose_upper[el_idx] = solve_two_bone_ik(sh, w_cur, 0.27, 0.25, pole);
                }
                *prev_valid = false;
                if b > 0.05 {
                    out.flags |= flag;
                }
            } else {
                *blend = 0.0;
                *prev_valid = false;
            }
        }

        // Smooth & slew-limit upper-body pose landmarks.
        if pose_active {
            if !self.prev_pose_valid {
                for f in &mut self.pose_filters {
                    f.reset();
                }
                self.last_pose_filt = pose_upper;
            }
            for j in 0..POSE_UPPER_COUNT {
                let target = if self.prev_pose_valid {
                    clamp_step(self.last_pose_filt[j], pose_upper[j])
                } else {
                    pose_upper[j]
                };
                let sm = self.pose_filters[j].filter(target, dt);
                pose_upper[j] = sm;
                self.last_pose_filt[j] = sm;
            }
            self.prev_pose_valid = true;
        } else {
            self.prev_pose_valid = false;
        }

        // 3c. Optional audio-assisted lip tracking fusion (poor lighting / obscured mouth).
        if self.cfg.audio_lips_enabled {
            if let Some(aud) = raw.audio_lips {
                if aud.speaking {
                    let vis_conf = if raw.face_valid {
                        raw.confidence.clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    let w = (self.cfg.audio_lips_weight.clamp(0.0, 1.0)
                        * if raw.face_valid {
                            1.0 - 0.35 * vis_conf
                        } else {
                            1.0
                        })
                    .clamp(0.0, 1.0);
                    let jaw_i = A::JawOpen.index();
                    let jaw_mix = arkit[jaw_i] * (1.0 - w) + aud.jaw_open * w;
                    arkit[jaw_i] = arkit[jaw_i].max(jaw_mix) * (1.0 - 0.35 * aud.consonant_press);
                    let fun_i = A::MouthFunnel.index();
                    arkit[fun_i] = arkit[fun_i].max(aud.mouth_funnel * w);
                    let puk_i = A::MouthPucker.index();
                    arkit[puk_i] = arkit[puk_i].max(aud.mouth_pucker * w);
                    for si in [A::MouthStretchLeft.index(), A::MouthStretchRight.index()] {
                        arkit[si] = arkit[si].max(aud.mouth_stretch * w * 0.85);
                    }
                    let cons_add = aud.consonant_press * 0.35 * w;
                    arkit[A::MouthClose.index()] += cons_add;
                    arkit[A::MouthPressLeft.index()] += cons_add;
                    arkit[A::MouthPressRight.index()] += cons_add;
                    out.flags |= KESTREL_FLAG_AUDIO_LIPS;
                }
            }
        }

        // 4. Blink lock: freezes gaze angles/blendshapes and clamps blink-induced pitch spikes.
        let blink_max = arkit[A::EyeBlinkLeft.index()].max(arkit[A::EyeBlinkRight.index()]);
        let blink_locked = self.cfg.blink_lock_enabled
            && raw.face_valid
            && blink_max >= self.cfg.blink_threshold.clamp(0.25, 0.90);

        if blink_locked {
            out.flags |= KESTREL_FLAG_BLINK_LOCKED;
            if !self.prev_blink_locked {
                // Capture pre-blink pose right as blink begins if not already warm.
                if !self.has_prev_pose {
                    self.held_eye_l = eye_l;
                    self.held_eye_r = eye_r;
                    for (slot, &idx) in EYE_LOOK_INDICES.iter().enumerate() {
                        self.held_eye_look[slot] = arkit[idx];
                    }
                    self.held_head_pitch = rel_euler[0];
                }
            }
            eye_l = self.held_eye_l;
            eye_r = self.held_eye_r;
            for (slot, &idx) in EYE_LOOK_INDICES.iter().enumerate() {
                arkit[idx] = self.held_eye_look[slot];
            }
            let pitch_delta = rel_euler[0] - self.held_head_pitch;
            rel_euler[0] = self.held_head_pitch + pitch_delta.clamp(-2.0, 2.0);
        } else {
            self.held_eye_l = eye_l;
            self.held_eye_r = eye_r;
            for (slot, &idx) in EYE_LOOK_INDICES.iter().enumerate() {
                self.held_eye_look[slot] = arkit[idx];
            }
            self.held_head_pitch = rel_euler[0];
        }
        self.prev_blink_locked = blink_locked;
        self.last_head_euler = raw_rel_euler;
        self.has_prev_pose = raw.face_valid;

        // 5. Anatomical mutual exclusion & C1 soft-knee limiter (no eyelids through cheeks).
        let knee = self.cfg.soft_knee_start;
        for (i, v) in arkit.iter_mut().enumerate() {
            if self.cfg.anatomical_limiter {
                *v = soft_knee_01(*v, knee);
            } else {
                *v = v.clamp(0.0, 1.0);
            }
            let _ = i;
        }
        if self.cfg.anatomical_limiter {
            for (blink_i, squint_i, cheek_i, wide_i) in [
                (
                    A::EyeBlinkLeft.index(),
                    A::EyeSquintLeft.index(),
                    A::CheekSquintLeft.index(),
                    A::EyeWideLeft.index(),
                ),
                (
                    A::EyeBlinkRight.index(),
                    A::EyeSquintRight.index(),
                    A::CheekSquintRight.index(),
                    A::EyeWideRight.index(),
                ),
            ] {
                let b = arkit[blink_i];
                let sq = arkit[squint_i];
                let ch = arkit[cheek_i];
                // Suppress eyeWide whenever eyelid is closing.
                arkit[wide_i] *= (1.0 - b * 0.92).clamp(0.0, 1.0);
                // Enforce eyelid travel budget: blink + 0.5*squint + 0.35*cheek <= 1.0.
                let budget = b + 0.5 * sq + 0.35 * ch;
                if budget > 1.0 {
                    let rem = (1.0 - b).max(0.0);
                    let extra = (0.5 * sq + 0.35 * ch).max(1e-4);
                    let scale = (rem / extra).clamp(0.0, 1.0);
                    arkit[squint_i] = sq * scale;
                    arkit[cheek_i] = ch * scale;
                }
            }
        }

        // 6. 1-Euro adaptive smoothing.
        let filt_pos = self.pos_filter.filter(rel_pos, dt);
        let q_raw = euler_deg_to_quat(rel_euler);
        let filt_quat = self.quat_filter.filter(q_raw, dt);
        let filt_euler = quat_to_euler_deg(filt_quat);

        let filt_eye_l = [
            self.eye_l_filter[0].filter(eye_l[0], dt),
            self.eye_l_filter[1].filter(eye_l[1], dt),
        ];
        let filt_eye_r = [
            self.eye_r_filter[0].filter(eye_r[0], dt),
            self.eye_r_filter[1].filter(eye_r[1], dt),
        ];

        for i in 0..ARKIT_COUNT {
            out.arkit[i] = self.arkit_filters[i].filter(arkit[i], dt).clamp(0.0, 1.0);
        }

        // Native OpenXR passthrough when GNM Pro supplies it; otherwise map from conditioned ARKit.
        let openxr_src = if raw.has_native_openxr {
            raw_openxr
        } else {
            map_arkit_to_openxr(&out.arkit)
        };
        for i in 0..OPENXR_COUNT {
            let v = if self.cfg.anatomical_limiter {
                soft_knee_01(openxr_src[i], knee)
            } else {
                openxr_src[i].clamp(0.0, 1.0)
            };
            out.openxr[i] = self.openxr_filters[i].filter(v, dt).clamp(0.0, 1.0);
        }

        out.head_pos = filt_pos;
        out.head_quat = filt_quat;
        out.head_euler_deg = filt_euler;
        out.left_eye_euler_deg = filt_eye_l;
        out.right_eye_euler_deg = filt_eye_r;
        out.vrm = solve_vrm_expressions(&out.arkit);
        if self.cal.phonetics.calibrated {
            for i in 0..5 {
                let g = self.cal.phonetics.vrm_vowel_gain[i].clamp(0.75, 1.85);
                out.vrm[i] = (out.vrm[i] * g).clamp(0.0, 1.0);
            }
        }
        out.left_hand = left_hand;
        out.right_hand = right_hand;
        out.pose_upper = pose_upper;
        out
    }
}

#[inline]
fn idle_blink_pulse(clock_sec: f32) -> f32 {
    let phase = clock_sec % 4.2;
    if phase < 0.18 {
        let u = phase / 0.18;
        (u * std::f32::consts::PI).sin().powf(1.6)
    } else {
        0.0
    }
}
