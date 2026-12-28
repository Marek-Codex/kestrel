//! Calm, natural deterministic synthetic face/hand/pose rig for zero-camera demos & CI testing.

use crate::TrackerBackend;
use kestrel_capture::CapturedFrame;
use kestrel_proto::{now_ns, ArKitBlendshape as A};
use kestrel_signal::RawTrackingSample;
use std::f32::consts::PI;

pub struct SyntheticBackend {
    time_sec: f32,
}

impl Default for SyntheticBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl SyntheticBackend {
    pub fn new() -> Self {
        Self { time_sec: 0.0 }
    }
}

#[inline]
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0).max(1e-4)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

impl TrackerBackend for SyntheticBackend {
    fn name(&self) -> &'static str {
        "Synthetic Demo Rig"
    }

    fn using_gpu(&self) -> bool {
        false
    }

    fn infer(&mut self, _frame: Option<&CapturedFrame>, dt_sec: f32) -> RawTrackingSample {
        self.time_sec += dt_sec.clamp(0.0, 0.1);
        let t = self.time_sec;

        let mut s = RawTrackingSample {
            face_valid: true,
            left_hand_valid: true,
            right_hand_valid: true,
            pose_valid: true,
            is_gnm_engine: false,
            has_native_openxr: false,
            timestamp_ns: now_ns(),
            confidence: 0.99,
            inference_ms: 0.12,
            ..Default::default()
        };

        // Calm breathing + poised idle head drift (slow organic frequencies).
        let breath = (t * 0.25 * 2.0 * PI).sin();
        s.head_pos = [(t * 0.24).sin() * 0.018, breath * 0.008, 0.0];
        s.head_euler_deg = [
            (t * 0.36).sin() * 4.8 + breath * 1.1,
            (t * 0.28).sin() * 10.5,
            (t * 0.22).cos() * 3.2,
        ];

        // Smoothstepped natural gaze holds (~1.8 s per fixation target).
        const GAZE_TARGETS: [(f32, f32); 5] = [
            (0.0, 0.0),
            (7.5, 2.0),
            (0.0, -1.0),
            (-8.0, 1.5),
            (2.0, -3.5),
        ];
        let seg_dur = 1.8;
        let seg_f = t / seg_dur;
        let idx = (seg_f.floor() as usize) % GAZE_TARGETS.len();
        let nxt = (idx + 1) % GAZE_TARGETS.len();
        let u = smoothstep(0.0, 0.22, seg_f.fract());
        let gx = GAZE_TARGETS[idx].0 + (GAZE_TARGETS[nxt].0 - GAZE_TARGETS[idx].0) * u;
        let gy = GAZE_TARGETS[idx].1 + (GAZE_TARGETS[nxt].1 - GAZE_TARGETS[idx].1) * u;
        s.left_eye_euler_deg = [gy, gx];
        s.right_eye_euler_deg = [gy, gx];

        // Relaxed natural blink every 3.8 seconds.
        let blink_phase = t % 3.8;
        let blink = if blink_phase < 0.19 {
            let bp = blink_phase / 0.19;
            (bp * PI).sin().powf(1.6)
        } else {
            0.0
        };
        s.arkit[A::EyeBlinkLeft.index()] = blink;
        s.arkit[A::EyeBlinkRight.index()] = blink;

        // Phrase-gated conversational cadence: 2.4 s gentle speech, 2.4 s calm closed-lip pause.
        let phrase_p = t % 4.8;
        let env = if phrase_p < 2.4 {
            smoothstep(0.0, 0.35, phrase_p) * (1.0 - smoothstep(2.0, 2.4, phrase_p))
        } else {
            0.0
        };
        let syllable = (0.5 + 0.5 * (t * 2.1 * PI).sin()) * (0.55 + 0.45 * (t * 0.85 * PI).cos());
        let talk = env * syllable;
        s.arkit[A::JawOpen.index()] = talk * 0.36;
        s.arkit[A::MouthFunnel.index()] = env * (0.5 + 0.5 * (t * 1.4).cos()) * 0.22;
        s.arkit[A::MouthPucker.index()] = env * (0.5 + 0.5 * (t * 1.1 + 1.0).sin()) * 0.14;
        let smile = 0.22 + 0.16 * (0.5 + 0.5 * (t * 0.32).sin());
        s.arkit[A::MouthSmileLeft.index()] = smile;
        s.arkit[A::MouthSmileRight.index()] = smile;
        s.arkit[A::CheekSquintLeft.index()] = smile * 0.30;
        s.arkit[A::CheekSquintRight.index()] = smile * 0.30;
        s.arkit[A::BrowInnerUp.index()] = env * 0.20 + (0.5 + 0.5 * (t * 0.42).sin()) * 0.10;

        // Eye look channels matching anatomical gaze angles (+gx looks toward +X = anatomical Left).
        s.arkit[A::EyeLookOutLeft.index()] = (gx / 15.0).clamp(0.0, 1.0);
        s.arkit[A::EyeLookInLeft.index()] = (-gx / 15.0).clamp(0.0, 1.0);
        s.arkit[A::EyeLookInRight.index()] = (gx / 15.0).clamp(0.0, 1.0);
        s.arkit[A::EyeLookOutRight.index()] = (-gx / 15.0).clamp(0.0, 1.0);
        s.arkit[A::EyeLookUpLeft.index()] = (gy / 12.0).clamp(0.0, 1.0);
        s.arkit[A::EyeLookUpRight.index()] = (gy / 12.0).clamp(0.0, 1.0);
        s.arkit[A::EyeLookDownLeft.index()] = (-gy / 12.0).clamp(0.0, 1.0);
        s.arkit[A::EyeLookDownRight.index()] = (-gy / 12.0).clamp(0.0, 1.0);

        // Relaxed 3D hands with gentle anatomical finger arc and subtle breathing drift.
        for side in 0..2 {
            let sign = if side == 0 { -1.0f32 } else { 1.0f32 };
            let wx = sign * 0.28 + (t * 0.31 + side as f32).sin() * 0.012;
            let wy = -0.26 + breath * 0.012 + (t * 0.44 + side as f32 * 1.4).sin() * 0.014;
            let wz = -0.10;
            let hand = if side == 0 {
                &mut s.left_hand
            } else {
                &mut s.right_hand
            };
            hand[0] = [wx, wy, wz];
            for finger in 0..5 {
                let (base_x, base_y, curl) = match finger {
                    0 => (0.028 * -sign, 0.028, 0.28),  // thumb angled inward
                    1 => (0.020 * -sign, 0.055, 0.22),  // index
                    2 => (0.004 * -sign, 0.060, 0.26),  // middle
                    3 => (-0.013 * -sign, 0.054, 0.30), // ring
                    _ => (-0.028 * -sign, 0.044, 0.34), // pinky
                };
                let seg_len = if finger == 0 { 0.022 } else { 0.020 };
                let mut px = wx + base_x;
                let mut py = wy + base_y;
                let mut pz = wz;
                let mut ang = 0.0f32;
                for joint in 0..4 {
                    let i = 1 + finger * 4 + joint;
                    hand[i] = [px, py, pz];
                    ang += curl + (t * 0.6 + finger as f32 * 0.4).sin() * 0.06;
                    let step = seg_len * if joint == 0 { 1.1 } else { 0.85 };
                    px += (finger as f32 - 2.0) * 0.003 * -sign;
                    py += step * ang.cos();
                    pz += step * ang.sin() * 0.65;
                }
            }
        }

        // Upper-body skeleton anchors.
        s.pose_upper[0] = [s.head_pos[0], s.head_pos[1], s.head_pos[2]];
        s.pose_upper[1] = [-0.19, -0.18 + breath * 0.005, 0.0];
        s.pose_upper[2] = [0.19, -0.18 + breath * 0.005, 0.0];
        s.pose_upper[3] = [-0.27, -0.35 + breath * 0.006, -0.04];
        s.pose_upper[4] = [0.27, -0.35 + breath * 0.006, -0.04];
        s.pose_upper[5] = s.left_hand[0];
        s.pose_upper[6] = s.right_hand[0];
        s.pose_upper[7] = [-0.12, -0.52, 0.0];
        s.pose_upper[8] = [0.12, -0.52, 0.0];
        s.pose_upper[9] = [0.0, -0.14 + breath * 0.005, 0.0];
        s.pose_upper[10] = [0.0, -0.36, 0.0];
        s
    }
}
