//! Fast 60 fps MediaPipe-compatible ONNX backend running on DirectML (NVIDIA, AMD, Intel).
//! Pipeline:
//!   1. BlazeFace SSD `face_detector.onnx` (`128x128`) on acquisition / tracking loss
//!   2. Roll-aligned rotated crop into `face_landmarks.onnx` (478 3D points + presence logit)
//!   3. Projected 146-landmark subset into `face_blendshapes.onnx` (52 alphabetical ARKit scores)
//!   4. Optional alternating-frame (30 Hz) Upper-Body Pose + 21-point Left/Right Hand tracker

use crate::body_backend::{BodyHandTracker, FaceBodyHint};
use crate::model_manager::{inspect_models, models_dir};
use crate::ort_dyn::OrtSession;
use crate::ssd_anchors::{
    decode_best_detection, gen_ssd_anchors, normalize_angle, project_crop_point,
    sample_letterbox_rgb, sample_rotated_rgb, sigmoid, RotatedRect,
};
use crate::{GpuPreset, TrackerBackend, VisualOverlay};
use kestrel_capture::CapturedFrame;
use kestrel_proto::{
    math::{avg3, cross3, norm3_or, sub3},
    now_ns, ArKitBlendshape as A, ARKIT_COUNT,
};
use kestrel_signal::{HandCalibration, RawTrackingSample};
use std::path::Path;
use std::time::{Duration, Instant};

const FACE_DET_SIZE: usize = 128;

/// Canonical 146 MediaPipe landmark indices fed into `face_blendshapes.onnx` (1x146x2).
const BLENDSHAPE_LANDMARK_IDS: [usize; 146] = [
    0, 1, 4, 5, 6, 7, 8, 10, 13, 14, 17, 21, 33, 37, 39, 40, 46, 52, 53, 54, 55, 58, 61, 63, 65,
    66, 67, 70, 78, 80, 81, 82, 84, 87, 88, 91, 93, 95, 103, 105, 107, 109, 127, 132, 133, 136,
    144, 145, 146, 148, 149, 150, 152, 153, 154, 155, 157, 158, 159, 160, 161, 162, 163, 168, 172,
    173, 176, 178, 181, 185, 191, 195, 197, 234, 246, 249, 251, 263, 267, 269, 270, 276, 282, 283,
    284, 285, 288, 291, 293, 295, 296, 297, 300, 308, 310, 311, 312, 314, 317, 318, 321, 323, 324,
    332, 334, 336, 338, 356, 361, 362, 365, 373, 374, 375, 377, 378, 379, 380, 381, 382, 384, 385,
    386, 387, 388, 389, 390, 397, 398, 400, 402, 405, 409, 415, 454, 466, 468, 469, 470, 471, 472,
    473, 474, 475, 476, 477,
];

/// Exact output order of MediaPipe Face Landmarker's MLP-Mixer blendshape head
/// (`_neutral` followed by 51 ARKit blendshapes in strict alphabetical order).
const MEDIAPIPE_BLENDSHAPE_MAP: [Option<A>; 52] = [
    None, // 0: _neutral
    Some(A::BrowDownLeft),
    Some(A::BrowDownRight),
    Some(A::BrowInnerUp),
    Some(A::BrowOuterUpLeft),
    Some(A::BrowOuterUpRight),
    Some(A::CheekPuff),
    Some(A::CheekSquintLeft),
    Some(A::CheekSquintRight),
    Some(A::EyeBlinkLeft),
    Some(A::EyeBlinkRight),
    Some(A::EyeLookDownLeft),
    Some(A::EyeLookDownRight),
    Some(A::EyeLookInLeft),
    Some(A::EyeLookInRight),
    Some(A::EyeLookOutLeft),
    Some(A::EyeLookOutRight),
    Some(A::EyeLookUpLeft),
    Some(A::EyeLookUpRight),
    Some(A::EyeSquintLeft),
    Some(A::EyeSquintRight),
    Some(A::EyeWideLeft),
    Some(A::EyeWideRight),
    Some(A::JawForward),
    Some(A::JawLeft),
    Some(A::JawOpen),
    Some(A::JawRight),
    Some(A::MouthClose),
    Some(A::MouthDimpleLeft),
    Some(A::MouthDimpleRight),
    Some(A::MouthFrownLeft),
    Some(A::MouthFrownRight),
    Some(A::MouthFunnel),
    Some(A::MouthLeft),
    Some(A::MouthLowerDownLeft),
    Some(A::MouthLowerDownRight),
    Some(A::MouthPressLeft),
    Some(A::MouthPressRight),
    Some(A::MouthPucker),
    Some(A::MouthRight),
    Some(A::MouthRollLower),
    Some(A::MouthRollUpper),
    Some(A::MouthShrugLower),
    Some(A::MouthShrugUpper),
    Some(A::MouthSmileLeft),
    Some(A::MouthSmileRight),
    Some(A::MouthStretchLeft),
    Some(A::MouthStretchRight),
    Some(A::MouthUpperUpLeft),
    Some(A::MouthUpperUpRight),
    Some(A::NoseSneerLeft),
    Some(A::NoseSneerRight),
];

/// Per-channel perceptual gain compensating for MediaPipe `face_blendshapes.onnx` MLP-Mixer's
/// compressed raw webcam dynamic range on eyebrows and secondary facial muscles.
#[inline]
pub fn fast_blendshape_perceptual_gain(bs: A) -> f32 {
    match bs {
        A::BrowDownLeft | A::BrowDownRight => 1.85,
        A::BrowInnerUp | A::BrowOuterUpLeft | A::BrowOuterUpRight => 1.70,
        A::EyeWideLeft | A::EyeWideRight => 1.55,
        A::CheekPuff | A::NoseSneerLeft | A::NoseSneerRight => 1.60,
        A::MouthFrownLeft | A::MouthFrownRight => 1.50,
        A::MouthSmileLeft | A::MouthSmileRight | A::CheekSquintLeft | A::CheekSquintRight => 1.22,
        A::MouthFunnel | A::MouthPucker | A::MouthStretchLeft | A::MouthStretchRight => 1.20,
        A::JawLeft | A::JawRight | A::MouthLeft | A::MouthRight => 1.35,
        _ => 1.0,
    }
}

pub struct FastOnnxBackend {
    face_det: Option<OrtSession>,
    det_box_idx: usize,
    det_score_idx: usize,
    face_anchors: Vec<[f32; 2]>,
    det_in_buf: Vec<f32>,
    det_box_buf: Vec<f32>,
    det_score_buf: Vec<f32>,

    face_lm: OrtSession,
    face_bs: Option<OrtSession>,
    lm_out_idx: usize,
    presence_out_idx: Option<usize>,
    in_size: usize,
    is_nchw: bool,
    using_gpu: bool,
    input_buf: Vec<f32>,
    lm_out: Vec<f32>,
    bs_in: Vec<f32>,
    bs_out: Vec<f32>,

    roi_rect: Option<RotatedRect>,
    body_enabled: bool,
    body_tracker: Option<BodyHandTracker>,
    body_load_attempted_full: Option<bool>,
    body_load_failures: u8,
    body_load_cooldown_until: Option<Instant>,
    body_last_error: Option<String>,
    gpu_preset: GpuPreset,
    hand_cal: HandCalibration,
    hand_reach_scale: f32,
    hand_depth_offset_m: f32,
    frame_tick: u64,
    adaptive_ms_ema: f32,
    cached_face_sample: Option<RawTrackingSample>,
    last_overlay: Option<VisualOverlay>,
}

/// Solves rigid upper-cranium Euler angles `[pitch, yaw, roll]` in degrees from 3D camera-space
/// landmarks (`+X` image right, `+Y` image up, `+Z` toward camera). Uses only orbital corners
/// (`33,133,263,362`), forehead (`10,151`), and nasal base (`2,168`) so jaw movement and blinks
/// never pollute head pitch.
pub fn solve_rigid_head_euler_deg(pts_cam3d: &[[f32; 3]]) -> [f32; 3] {
    if pts_cam3d.len() < 363 {
        return [0.0, 0.0, 0.0];
    }
    let right_orb = avg3(pts_cam3d[33], pts_cam3d[133]);
    let left_orb = avg3(pts_cam3d[263], pts_cam3d[362]);
    let v_x = norm3_or(sub3(left_orb, right_orb), [0.0, 0.0, 1.0]);
    let upper_forehead = avg3(pts_cam3d[10], pts_cam3d[151]);
    let nasal_base = avg3(pts_cam3d[2], pts_cam3d[168]);
    let v_up_raw = sub3(upper_forehead, nasal_base);
    let v_z = norm3_or(cross3(v_x, v_up_raw), [0.0, 0.0, 1.0]);
    let pitch = v_z[1]
        .clamp(-1.0, 1.0)
        .asin()
        .to_degrees()
        .clamp(-55.0, 55.0);
    let yaw = v_z[0].atan2(v_z[2]).to_degrees().clamp(-70.0, 70.0);
    let roll = (-v_x[1]).atan2(v_x[0]).to_degrees().clamp(-60.0, 60.0);
    [pitch, yaw, roll]
}

impl FastOnnxBackend {
    pub fn load_default() -> Result<Self, String> {
        let dir = models_dir().join("fast");
        Self::load_from_dir(&dir)
    }

    pub fn load_from_dir(dir: &Path) -> Result<Self, String> {
        let lm_path = dir.join("face_landmarks.onnx");
        if !lm_path.is_file() {
            return Err(format!(
                "Missing Fast engine model '{}'. Click 'Download Models' or place MediaPipe ONNX models there.",
                lm_path.display()
            ));
        }
        let face_lm = OrtSession::load(&lm_path, true, 0)?;
        let dims = face_lm.input_dims();
        let (is_nchw, in_size) = if dims.len() == 4 && dims[1] == 3 {
            (true, dims[2].max(128) as usize)
        } else if dims.len() == 4 && dims[3] == 3 {
            (false, dims[1].max(128) as usize)
        } else {
            (false, 256)
        };

        let out_n = face_lm.output_count();
        let mut lm_out_idx = 0usize;
        let mut found_lm = false;
        for i in 0..out_n {
            if face_lm.output_elems(i) >= 468 * 3 {
                lm_out_idx = i;
                found_lm = true;
                break;
            }
        }
        let mut presence_out_idx = None;
        for i in 0..out_n {
            if (!found_lm || i != lm_out_idx) && face_lm.output_elems(i) == 1 {
                presence_out_idx = Some(i);
                break;
            }
        }

        let bs_path = dir.join("face_blendshapes.onnx");
        let face_bs = if bs_path.is_file() {
            Some(OrtSession::load(&bs_path, false, 0).map_err(|e| {
                format!(
                    "Failed to load blendshape model '{}': {e}",
                    bs_path.display()
                )
            })?)
        } else {
            None
        };

        // Optional BlazeFace short-range detector for robust acquisition & roll-aligned ROI.
        let det_path = dir.join("face_detector.onnx");
        let mut det_box_idx = 0usize;
        let mut det_score_idx = 1usize;
        let face_det = if det_path.is_file() {
            OrtSession::load(&det_path, false, 0).ok().inspect(|s| {
                for i in 0..s.output_count() {
                    let e = s.output_elems(i);
                    if e == 896 * 16 {
                        det_box_idx = i;
                    } else if e == 896 {
                        det_score_idx = i;
                    }
                }
            })
        } else {
            None
        };

        let using_gpu = face_lm.using_dml();
        Ok(Self {
            face_det,
            det_box_idx,
            det_score_idx,
            face_anchors: gen_ssd_anchors(FACE_DET_SIZE as u32, &[8, 16, 16, 16]),
            det_in_buf: vec![0.0; FACE_DET_SIZE * FACE_DET_SIZE * 3],
            det_box_buf: vec![0.0; 896 * 16 + 16],
            det_score_buf: vec![0.0; 896 + 16],
            face_lm,
            face_bs,
            lm_out_idx,
            presence_out_idx,
            in_size,
            is_nchw,
            using_gpu,
            input_buf: vec![0.0; 3 * in_size * in_size],
            lm_out: vec![0.0; 478 * 3 + 16],
            bs_in: vec![0.0; 146 * 2],
            bs_out: vec![0.0; ARKIT_COUNT + 8],
            roi_rect: None,
            body_enabled: false,
            body_tracker: None,
            body_load_attempted_full: None,
            body_load_failures: 0,
            body_load_cooldown_until: None,
            body_last_error: None,
            gpu_preset: GpuPreset::Balanced,
            hand_cal: HandCalibration::default(),
            hand_reach_scale: 1.0,
            hand_depth_offset_m: 0.0,
            frame_tick: 0,
            adaptive_ms_ema: 6.0,
            cached_face_sample: None,
            last_overlay: None,
        })
    }

    pub fn has_detector(&self) -> bool {
        self.face_det.is_some()
    }

    fn detect_face_roi(&mut self, frame: &CapturedFrame) -> Option<RotatedRect> {
        let det = self.face_det.as_mut()?;
        let pad = sample_letterbox_rgb(frame, FACE_DET_SIZE, true, &mut self.det_in_buf);
        let (nb, ns) = det
            .run_f32_pair(
                &self.det_in_buf,
                &[1, FACE_DET_SIZE as i64, FACE_DET_SIZE as i64, 3],
                self.det_box_idx,
                &mut self.det_box_buf,
                self.det_score_idx,
                &mut self.det_score_buf,
            )
            .ok()?;
        let best = decode_best_detection(
            &self.det_box_buf[..nb],
            &self.det_score_buf[..ns],
            &self.face_anchors,
            FACE_DET_SIZE as f32,
            16,
            6,
            pad,
            0.50,
        )?;
        let fw = frame.width as f32;
        let fh = frame.height as f32;
        let [bx, by, bw, bh] = best.box_norm;
        let cx = (bx + bw * 0.5) * fw;
        let cy = (by + bh * 0.5) * fh;
        let dx = (best.keypoints[1][0] - best.keypoints[0][0]) * fw;
        let dy = (best.keypoints[1][1] - best.keypoints[0][1]) * fh;
        let angle_rad = normalize_angle(-(-dy).atan2(dx));
        let side = ((bw * fw).max(bh * fh) * 1.55).clamp(96.0, fw.max(fh) * 1.3);
        Some(RotatedRect {
            cx,
            cy,
            side,
            angle_rad,
        })
    }

    fn default_center_rect(frame: &CapturedFrame) -> RotatedRect {
        let fw = frame.width as f32;
        let fh = frame.height as f32;
        RotatedRect {
            cx: fw * 0.5,
            cy: fh * 0.46,
            side: fw.min(fh) * 0.78,
            angle_rad: 0.0,
        }
    }

    fn current_cadence(&self) -> (u64, u32) {
        match self.gpu_preset {
            GpuPreset::Economy => (2, 4),
            GpuPreset::Balanced => (1, 2),
            GpuPreset::Performance => (1, 1),
            GpuPreset::Adaptive => {
                if self.adaptive_ms_ema > 15.5 {
                    (2, 4)
                } else if self.adaptive_ms_ema < 7.5 {
                    (1, 1)
                } else {
                    (1, 2)
                }
            }
        }
    }

    fn apply_body_hands(
        &mut self,
        frame: &CapturedFrame,
        sample: &mut RawTrackingSample,
        overlay: &mut VisualOverlay,
        body_div: u32,
        face_rect: Option<RotatedRect>,
    ) -> bool {
        if !self.body_enabled {
            return false;
        }
        let has_tracker = self.body_tracker.is_some();
        let has_palm = self
            .body_tracker
            .as_ref()
            .is_some_and(BodyHandTracker::has_hand_detector);
        if !has_tracker || !has_palm {
            let body_ready = inspect_models().body_ready;
            let in_cooldown = self
                .body_load_cooldown_until
                .is_some_and(|until| Instant::now() < until);
            if should_attempt_body_load(
                has_tracker,
                has_palm,
                body_ready,
                self.body_load_attempted_full,
                self.body_load_failures,
                in_cooldown,
            ) && models_dir()
                .join("body")
                .join("hand_landmarks.onnx")
                .is_file()
            {
                match BodyHandTracker::load_default() {
                    Ok(bt) => {
                        let palm_failed = bt.hand_detector_load_failed();
                        let palm_warn = bt.hand_detector_error().map(str::to_string);
                        let state_changed = self.body_load_attempted_full != Some(body_ready);
                        self.body_tracker = Some(bt);
                        self.body_load_attempted_full = Some(body_ready);
                        if palm_failed {
                            self.body_load_failures = if state_changed {
                                1
                            } else {
                                self.body_load_failures.saturating_add(1)
                            };
                            self.body_load_cooldown_until =
                                Some(Instant::now() + Duration::from_secs(10));
                        } else {
                            self.body_load_failures = 0;
                            self.body_load_cooldown_until = None;
                        }
                        self.body_last_error = palm_warn;
                    }
                    Err(e) => {
                        if self.body_load_attempted_full != Some(body_ready) {
                            self.body_load_failures = 1;
                        } else {
                            self.body_load_failures = self.body_load_failures.saturating_add(1);
                        }
                        self.body_load_attempted_full = Some(body_ready);
                        self.body_load_cooldown_until =
                            Some(Instant::now() + Duration::from_secs(10));
                        self.body_last_error = Some(format!("Body tracking unavailable — {e}"));
                    }
                }
            }
        }
        let face_hint = if sample.face_valid {
            face_rect.map(|fr| FaceBodyHint {
                face_rect: fr,
                head_pos: sample.head_pos,
                head_euler_deg: sample.head_euler_deg,
            })
        } else {
            None
        };
        if let Some(ref mut bt) = self.body_tracker {
            bt.set_cadence_div(body_div);
            bt.set_hand_calibration(
                self.hand_cal,
                self.hand_reach_scale,
                self.hand_depth_offset_m,
            );
            let bh = bt.update(frame, face_hint);
            sample.hand_cal = bh.hand_cal_sample;
            if bh.pose_valid {
                sample.pose_valid = true;
                sample.pose_upper = bh.pose_upper;
                overlay.pose_2d_valid = bh.pose_2d_valid;
                overlay.pose_pts_norm = bh.pose_2d_norm;
            }
            if bh.left_hand_valid {
                sample.left_hand_valid = true;
                sample.left_hand = bh.left_hand;
                overlay.left_hand_2d_valid = true;
                overlay.left_hand_pts_norm = bh.left_hand_2d_norm;
            }
            if bh.right_hand_valid {
                sample.right_hand_valid = true;
                sample.right_hand = bh.right_hand;
                overlay.right_hand_2d_valid = true;
                overlay.right_hand_pts_norm = bh.right_hand_2d_norm;
            }
            return bh.did_infer;
        }
        false
    }
}

impl TrackerBackend for FastOnnxBackend {
    fn name(&self) -> &'static str {
        if self.using_gpu {
            "Kestrel Fast (ONNX DirectML)"
        } else {
            "Kestrel Fast (ONNX CPU)"
        }
    }

    fn using_gpu(&self) -> bool {
        self.using_gpu
    }

    fn set_body_hands_enabled(&mut self, enabled: bool) {
        self.body_enabled = enabled;
        self.body_load_attempted_full = None;
        self.body_load_failures = 0;
        self.body_load_cooldown_until = None;
        self.body_last_error = None;
        if !enabled {
            self.body_tracker = None;
        }
    }

    fn set_gpu_preset(&mut self, preset: GpuPreset) {
        self.gpu_preset = preset;
    }

    fn set_hand_calibration(
        &mut self,
        cal: HandCalibration,
        reach_scale: f32,
        depth_offset_m: f32,
    ) {
        self.hand_cal = cal;
        self.hand_reach_scale = reach_scale.clamp(0.5, 2.0);
        self.hand_depth_offset_m = depth_offset_m.clamp(-0.20, 0.25);
        if let Some(ref mut bt) = self.body_tracker {
            bt.set_hand_calibration(
                self.hand_cal,
                self.hand_reach_scale,
                self.hand_depth_offset_m,
            );
        }
    }

    fn visual_overlay(&self) -> Option<VisualOverlay> {
        self.last_overlay.clone()
    }

    fn degraded_warning(&self) -> Option<&str> {
        if self.body_enabled {
            self.body_last_error.as_deref()
        } else {
            None
        }
    }

    fn infer(&mut self, frame: Option<&CapturedFrame>, _dt_sec: f32) -> RawTrackingSample {
        let Some(frame) = frame else {
            self.last_overlay = None;
            return RawTrackingSample {
                timestamp_ns: now_ns(),
                ..Default::default()
            };
        };

        let (face_div, body_div) = self.current_cadence();
        let tick = self.frame_tick;
        self.frame_tick = self.frame_tick.wrapping_add(1);
        if face_div > 1 && !tick.is_multiple_of(face_div) {
            if let Some(mut cached) = self.cached_face_sample.clone() {
                cached.timestamp_ns = now_ns();
                let mut ov = self.last_overlay.clone().unwrap_or_default();
                let t_skip = Instant::now();
                let ran_body =
                    self.apply_body_hands(frame, &mut cached, &mut ov, body_div, self.roi_rect);
                if ran_body {
                    cached.cached_tick = false;
                    cached.inference_ms = t_skip.elapsed().as_secs_f32() * 1000.0;
                } else {
                    cached.cached_tick = true;
                }
                self.last_overlay = Some(ov);
                return cached;
            }
        }

        let t0 = Instant::now();
        let fw = frame.width as f32;
        let fh = frame.height as f32;
        let mut overlay = VisualOverlay::default();

        // Acquire ROI via BlazeFace detector when tracking is cold or lost.
        let rect = if let Some(r) = self.roi_rect {
            r
        } else if self.face_det.is_some() {
            match self.detect_face_roi(frame) {
                Some(r) => {
                    self.roi_rect = Some(r);
                    r
                }
                None => {
                    let mut miss = RawTrackingSample {
                        face_valid: false,
                        timestamp_ns: now_ns(),
                        confidence: 0.0,
                        ..Default::default()
                    };
                    self.apply_body_hands(frame, &mut miss, &mut overlay, body_div, None);
                    self.last_overlay = Some(overlay);
                    miss.inference_ms = t0.elapsed().as_secs_f32() * 1000.0;
                    self.cached_face_sample = Some(miss.clone());
                    return miss;
                }
            }
        } else {
            Self::default_center_rect(frame)
        };

        sample_rotated_rgb(frame, rect, self.in_size, self.is_nchw, &mut self.input_buf);
        let sz = self.in_size as i64;
        let dims = if self.is_nchw {
            [1i64, 3, sz, sz]
        } else {
            [1i64, sz, sz, 3]
        };

        let (written, presence) = if let Some(p_idx) = self.presence_out_idx {
            let mut presence_buf = [0.0f32; 4];
            let Ok((lm_n, p_n)) = self.face_lm.run_f32_pair(
                &self.input_buf,
                &dims,
                self.lm_out_idx,
                &mut self.lm_out,
                p_idx,
                &mut presence_buf,
            ) else {
                self.roi_rect = None;
                self.last_overlay = None;
                return RawTrackingSample {
                    timestamp_ns: now_ns(),
                    inference_ms: t0.elapsed().as_secs_f32() * 1000.0,
                    ..Default::default()
                };
            };
            let conf = if p_n >= 1 {
                sigmoid(presence_buf[0])
            } else {
                0.92
            };
            (lm_n, conf)
        } else {
            let Ok(lm_n) =
                self.face_lm
                    .run_f32(&self.input_buf, &dims, self.lm_out_idx, &mut self.lm_out)
            else {
                self.roi_rect = None;
                self.last_overlay = None;
                return RawTrackingSample {
                    timestamp_ns: now_ns(),
                    inference_ms: t0.elapsed().as_secs_f32() * 1000.0,
                    ..Default::default()
                };
            };
            (lm_n, 0.92)
        };

        if presence < 0.45 {
            self.roi_rect = None;
            let mut miss = RawTrackingSample {
                face_valid: false,
                timestamp_ns: now_ns(),
                confidence: presence,
                ..Default::default()
            };
            self.apply_body_hands(frame, &mut miss, &mut overlay, body_div, None);
            self.last_overlay = Some(overlay);
            miss.inference_ms = t0.elapsed().as_secs_f32() * 1000.0;
            self.cached_face_sample = Some(miss.clone());
            return miss;
        }

        let n_pts = written / 3;
        if n_pts < 468 {
            self.roi_rect = None;
            self.last_overlay = None;
            return RawTrackingSample {
                timestamp_ns: now_ns(),
                confidence: presence,
                inference_ms: t0.elapsed().as_secs_f32() * 1000.0,
                ..Default::default()
            };
        }

        let scale = if self.lm_out[0].abs() > 2.0 || self.lm_out[1].abs() > 2.0 {
            1.0 / self.in_size as f32
        } else {
            1.0
        };

        // Normalized crop-space landmark [0..1]
        let crop_pt = |idx: usize| -> [f32; 3] {
            if idx >= n_pts {
                return [0.5, 0.5, 0.0];
            }
            [
                self.lm_out[idx * 3] * scale,
                self.lm_out[idx * 3 + 1] * scale,
                self.lm_out[idx * 3 + 2] * scale,
            ]
        };

        // Projected full-image pixel coordinate [px, py]
        let img_pt = |idx: usize| -> [f32; 2] {
            let p = crop_pt(idx);
            project_crop_point([p[0], p[1]], rect)
        };

        // Build full projected 2D normalized overlay + 3D metric right-handed camera landmarks.
        let keep_n = n_pts.min(478);
        let mut face_pts_norm = Vec::with_capacity(keep_n);
        let mut pts_cam3d = Vec::with_capacity(468);
        let (mut min_x, mut max_x, mut min_y, mut max_y) = (fw, 0.0f32, fh, 0.0f32);
        for i in 0..keep_n {
            let c = crop_pt(i);
            let px = project_crop_point([c[0], c[1]], rect);
            face_pts_norm.push([px[0] / fw.max(1.0), px[1] / fh.max(1.0)]);
            if i < 468 {
                pts_cam3d.push([px[0], -px[1], -c[2] * rect.side]);
                min_x = min_x.min(px[0]);
                max_x = max_x.max(px[0]);
                min_y = min_y.min(px[1]);
                max_y = max_y.max(px[1]);
            }
        }

        let p_nose_px = img_pt(1);
        let p_le_px = img_pt(33);
        let p_re_px = img_pt(263);
        let eye_dx_px = p_re_px[0] - p_le_px[0];
        let eye_dy_px = p_re_px[1] - p_le_px[1];
        let [pitch, yaw, roll] = solve_rigid_head_euler_deg(&pts_cam3d);

        let c_forehead = crop_pt(10);
        let c_chin = crop_pt(152);
        let c_le = crop_pt(33);
        let c_re = crop_pt(263);
        let c_eye_dx = (c_re[0] - c_le[0]).abs().max(0.05);
        let face_h = (c_chin[1] - c_forehead[1]).abs().max(0.05);

        let mut sample = RawTrackingSample {
            face_valid: true,
            timestamp_ns: now_ns(),
            confidence: presence,
            head_pos: [
                (p_nose_px[0] / fw - 0.5) * 0.45,
                (0.5 - p_nose_px[1] / fh) * 0.35,
                // Positive +Z moves toward the viewer (larger face ROI = closer to webcam).
                (rect.side / fw.min(fh) - 0.52) * 0.40,
            ],
            head_euler_deg: [pitch, yaw, roll],
            ..Default::default()
        };

        // Update roll-aligned ROI smoothly from full 468-point bounding box.
        let ncx = (min_x + max_x) * 0.5;
        let ncy = (min_y + max_y) * 0.5;
        let nside = ((max_x - min_x).max(max_y - min_y) * 1.45).clamp(96.0, fw.max(fh) * 1.3);
        let target_ang = normalize_angle(-(-eye_dy_px).atan2(eye_dx_px));
        let ang_delta = normalize_angle(target_ang - rect.angle_rad);
        self.roi_rect = Some(RotatedRect {
            cx: rect.cx * 0.72 + ncx * 0.28,
            cy: rect.cy * 0.72 + ncy * 0.28,
            side: rect.side * 0.78 + nside * 0.22,
            angle_rad: normalize_angle(rect.angle_rad + ang_delta * 0.35),
        });

        overlay.has_face_2d = true;
        overlay.face_pts_norm = face_pts_norm;
        overlay.roi_center_norm = [ncx / fw.max(1.0), ncy / fh.max(1.0)];
        overlay.roi_size_norm = [
            ((max_x - min_x) * 1.12) / fw.max(1.0),
            ((max_y - min_y) * 1.12) / fh.max(1.0),
        ];
        overlay.roi_angle_rad = eye_dy_px.atan2(eye_dx_px.max(1e-3));

        // Feed derotated roll-aligned crop coordinates (scaled to 256 px) into face_blendshapes.onnx.
        if let Some(ref mut bs_sess) = self.face_bs {
            let res_ang = (c_re[1] - c_le[1]).atan2((c_re[0] - c_le[0]).max(1e-3));
            let (s_neg, c_neg) = (-res_ang).sin_cos();
            for (slot, &lm_id) in BLENDSHAPE_LANDMARK_IDS.iter().enumerate() {
                let p = crop_pt(lm_id);
                let dx = p[0] - 0.5;
                let dy = p[1] - 0.5;
                self.bs_in[slot * 2] = (dx * c_neg - dy * s_neg + 0.5) * 256.0;
                self.bs_in[slot * 2 + 1] = (dx * s_neg + dy * c_neg + 0.5) * 256.0;
            }
            if let Ok(bw_n) = bs_sess.run_f32(&self.bs_in, &[1, 146, 2], 0, &mut self.bs_out) {
                for (i, target) in MEDIAPIPE_BLENDSHAPE_MAP
                    .iter()
                    .enumerate()
                    .take(bw_n.min(MEDIAPIPE_BLENDSHAPE_MAP.len()))
                {
                    if let Some(bs) = target {
                        // MediaPipe face_blendshapes.onnx uses selfie-mirrored L/R labels on
                        // unmirrored frames; remap into canonical anatomical subject L/R space.
                        let anat_bs = kestrel_proto::swap_arkit_lr(*bs);
                        sample.arkit[anat_bs.index()] = (self.bs_out[i]
                            * fast_blendshape_perceptual_gain(anat_bs))
                        .clamp(0.0, 1.0);
                    }
                }
            }
        } else {
            // Image-left eye (145/159) = anatomical Right; image-right eye (374/386) = anatomical Left.
            let img_left_open = (crop_pt(145)[1] - crop_pt(159)[1]).abs() / c_eye_dx;
            let img_right_open = (crop_pt(374)[1] - crop_pt(386)[1]).abs() / c_eye_dx;
            sample.arkit[A::EyeBlinkRight.index()] = (1.0 - img_left_open * 9.5).clamp(0.0, 1.0);
            sample.arkit[A::EyeBlinkLeft.index()] = (1.0 - img_right_open * 9.5).clamp(0.0, 1.0);
            let m_open = (crop_pt(14)[1] - crop_pt(13)[1]).abs() / face_h;
            sample.arkit[A::JawOpen.index()] = (m_open * 4.2).clamp(0.0, 1.0);
        }

        // Independent binocular iris gaze in roll-aligned crop space:
        // Image-left eye (468 inside 33..133, 159..145) = anatomical right eye.
        // Image-right eye (473 inside 362..263, 386..374) = anatomical left eye.
        if n_pts >= 478 {
            let eye_gaze = |iris_i: usize,
                            outer_i: usize,
                            inner_i: usize,
                            up_i: usize,
                            lo_i: usize|
             -> [f32; 2] {
                let iris = crop_pt(iris_i);
                let p_out = crop_pt(outer_i);
                let p_in = crop_pt(inner_i);
                let p_up = crop_pt(up_i);
                let p_lo = crop_pt(lo_i);
                let ew = (p_in[0] - p_out[0]).abs().max(1e-3);
                let eh = (p_lo[1] - p_up[1]).abs().max(ew * 0.25);
                let gx = ((iris[0] - 0.5 * (p_in[0] + p_out[0])) / ew * 42.0).clamp(-28.0, 28.0);
                let gy = ((0.5 * (p_up[1] + p_lo[1]) - iris[1]) / eh * 28.0).clamp(-22.0, 22.0);
                [gy, gx]
            };
            sample.right_eye_euler_deg = eye_gaze(468, 33, 133, 159, 145);
            sample.left_eye_euler_deg = eye_gaze(473, 263, 362, 386, 374);
        }

        self.apply_body_hands(frame, &mut sample, &mut overlay, body_div, Some(rect));
        self.last_overlay = Some(overlay);
        let ms = t0.elapsed().as_secs_f32() * 1000.0;
        self.adaptive_ms_ema = self.adaptive_ms_ema * 0.85 + ms * 0.15;
        sample.inference_ms = ms;
        self.cached_face_sample = Some(sample.clone());
        sample
    }
}

const MAX_BODY_LOAD_FAILURES: u8 = 3;

/// Pure retry-latch policy preventing per-frame ONNX reload storms when a model pack is present
/// with expected size but fails `OrtSession::load`, while allowing bounded retries after cooldown.
fn should_attempt_body_load(
    has_tracker: bool,
    has_palm: bool,
    body_ready: bool,
    last_attempted_full: Option<bool>,
    failure_count: u8,
    in_cooldown: bool,
) -> bool {
    if in_cooldown || (has_tracker && has_palm) {
        return false;
    }
    let readiness_changed = if has_tracker {
        body_ready && last_attempted_full != Some(true)
    } else {
        last_attempted_full != Some(body_ready)
    };
    if readiness_changed {
        return true;
    }
    !has_palm && failure_count > 0 && failure_count < MAX_BODY_LOAD_FAILURES
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn mediapipe_blendshape_map_covers_all_51_non_tongue_arkit_channels() {
        assert!(MEDIAPIPE_BLENDSHAPE_MAP[0].is_none());
        let mut seen = HashSet::new();
        let mut prev_name: Option<&str> = None;
        for slot in &MEDIAPIPE_BLENDSHAPE_MAP[1..] {
            let bs = slot.expect("expected ARKit blendshape after _neutral");
            assert_ne!(bs, A::TongueOut);
            assert!(seen.insert(bs), "duplicate entry: {bs:?}");
            let name = bs.name();
            if let Some(prev) = prev_name {
                assert!(
                    prev < name,
                    "expected strict alphabetical order: {prev} < {name}"
                );
            }
            prev_name = Some(name);
        }
        assert_eq!(seen.len(), 51);
    }

    #[test]
    fn fast_perceptual_gain_boosts_eyebrows_without_altering_blinks_or_jaw() {
        assert!(fast_blendshape_perceptual_gain(A::BrowDownLeft) > 1.5);
        assert!(fast_blendshape_perceptual_gain(A::BrowDownRight) > 1.5);
        assert!(fast_blendshape_perceptual_gain(A::BrowInnerUp) > 1.5);
        assert!(fast_blendshape_perceptual_gain(A::BrowOuterUpLeft) > 1.5);
        assert!(fast_blendshape_perceptual_gain(A::BrowOuterUpRight) > 1.5);
        assert!(fast_blendshape_perceptual_gain(A::EyeWideLeft) > 1.3);
        assert!(fast_blendshape_perceptual_gain(A::MouthFrownLeft) > 1.3);
        assert_eq!(fast_blendshape_perceptual_gain(A::EyeBlinkLeft), 1.0);
        assert_eq!(fast_blendshape_perceptual_gain(A::EyeBlinkRight), 1.0);
        assert_eq!(fast_blendshape_perceptual_gain(A::JawOpen), 1.0);
    }

    #[test]
    fn rigid_3d_head_pose_decouples_jaw_open_from_pitch() {
        let make_skull = |pitch_deg: f32, yaw_deg: f32, roll_deg: f32, chin_drop: f32| {
            let mut pts = vec![[0.0f32; 3]; 468];
            let (sp, cp) = pitch_deg.to_radians().sin_cos();
            let (sy, cy) = yaw_deg.to_radians().sin_cos();
            let (sr, cr) = roll_deg.to_radians().sin_cos();
            let xform = |p: [f32; 3]| -> [f32; 3] {
                // Roll around Z, pitch around X (+pitch looks up: tilts forward normal +Z toward +Y), yaw around Y.
                let x1 = p[0] * cr - p[1] * sr;
                let y1 = p[0] * sr + p[1] * cr;
                let z1 = p[2];
                let y2 = y1 * cp + z1 * sp;
                let z2 = -y1 * sp + z1 * cp;
                let x3 = x1 * cy + z2 * sy;
                let z3 = -x1 * sy + z2 * cy;
                [x3, y2, z3]
            };
            pts[33] = xform([-0.45, 0.15, 0.0]);
            pts[133] = xform([-0.20, 0.15, 0.0]);
            pts[362] = xform([0.20, 0.15, 0.0]);
            pts[263] = xform([0.45, 0.15, 0.0]);
            pts[10] = xform([0.0, 0.70, 0.0]);
            pts[151] = xform([0.0, 0.50, 0.0]);
            pts[2] = xform([0.0, -0.05, 0.0]);
            pts[168] = xform([0.0, 0.25, 0.0]);
            pts[152] = xform([0.0, -0.80 - chin_drop, 0.0]);
            pts
        };

        let closed = solve_rigid_head_euler_deg(&make_skull(0.0, 0.0, 0.0, 0.0));
        let open_jaw = solve_rigid_head_euler_deg(&make_skull(0.0, 0.0, 0.0, 0.65));
        assert!((closed[0] - open_jaw[0]).abs() < 1e-4);
        assert!(closed[0].abs() < 1e-3 && closed[1].abs() < 1e-3 && closed[2].abs() < 1e-3);

        let yaw_p = solve_rigid_head_euler_deg(&make_skull(0.0, 22.0, 0.0, 0.0));
        assert!((yaw_p[1] - 22.0).abs() < 0.5, "yaw got {:?}", yaw_p);

        let pitch_p = solve_rigid_head_euler_deg(&make_skull(18.0, 0.0, 0.0, 0.0));
        assert!((pitch_p[0] - 18.0).abs() < 0.5, "pitch got {:?}", pitch_p);

        let roll_p = solve_rigid_head_euler_deg(&make_skull(0.0, 0.0, 15.0, 0.0));
        assert!((roll_p[2] - (-15.0)).abs() < 0.5, "roll got {:?}", roll_p);
    }

    #[test]
    fn body_load_latch_prevents_per_frame_reload_storm() {
        // Initial cold load attempts once.
        assert!(should_attempt_body_load(false, false, true, None, 0, false));
        // Transient failures retry after cooldown expires up to MAX_BODY_LOAD_FAILURES.
        assert!(should_attempt_body_load(
            false,
            false,
            true,
            Some(true),
            1,
            false
        ));
        assert!(should_attempt_body_load(
            false,
            false,
            true,
            Some(true),
            2,
            false
        ));
        // Cooldown blocks retries even below the retry cap.
        assert!(!should_attempt_body_load(
            false,
            false,
            true,
            Some(true),
            1,
            true
        ));
        // Exhausting the bounded retry budget stops further automatic reloads.
        assert!(!should_attempt_body_load(
            false,
            false,
            true,
            Some(true),
            MAX_BODY_LOAD_FAILURES,
            false
        ));
        // Loaded tracker with missing palm detector retries once when body_ready flips false -> true.
        assert!(should_attempt_body_load(
            true,
            false,
            true,
            Some(false),
            0,
            false
        ));
        // If that full upgrade still lacks palm detector, do NOT reload again on every frame.
        assert!(!should_attempt_body_load(
            true,
            false,
            true,
            Some(true),
            0,
            false
        ));
        // Cooldown blocks retries even on state change.
        assert!(!should_attempt_body_load(
            true,
            false,
            true,
            Some(false),
            0,
            true
        ));
        // Partial load where palm detector failed to load retries after cooldown up to cap.
        assert!(should_attempt_body_load(
            true,
            false,
            true,
            Some(true),
            1,
            false
        ));
        assert!(should_attempt_body_load(
            true,
            false,
            true,
            Some(true),
            2,
            false
        ));
        assert!(!should_attempt_body_load(
            true,
            false,
            true,
            Some(true),
            1,
            true
        ));
        assert!(!should_attempt_body_load(
            true,
            false,
            true,
            Some(true),
            MAX_BODY_LOAD_FAILURES,
            false
        ));
        // Fully loaded tracker with palm detector never reloads.
        assert!(!should_attempt_body_load(true, true, true, None, 0, false));
    }

    #[test]
    fn raw_blendshape_remap_and_forward_depth_convention() {
        assert_eq!(
            kestrel_proto::swap_arkit_lr(A::EyeBlinkLeft),
            A::EyeBlinkRight
        );
        assert_eq!(
            kestrel_proto::swap_arkit_lr(A::MouthSmileLeft),
            A::MouthSmileRight
        );
        assert_eq!(
            kestrel_proto::swap_arkit_lr(A::EyeLookOutLeft),
            A::EyeLookOutRight
        );
        assert_eq!(kestrel_proto::swap_arkit_lr(A::JawOpen), A::JawOpen);
        assert_eq!(kestrel_proto::swap_arkit_lr(A::BrowInnerUp), A::BrowInnerUp);

        // Leaning closer to camera (larger face ROI) produces more positive +Z.
        let far_z = (0.40f32 - 0.52) * 0.40;
        let near_z = (0.68f32 - 0.52) * 0.40;
        assert!(near_z > far_z && near_z > 0.0 && far_z < 0.0);
    }
}
