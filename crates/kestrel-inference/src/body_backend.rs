//! Seated-first Upper-Body Pose (BlazePose Full) + Palm-Detected 21-point Left/Right Hand tracker
//! with 2-bone analytical elbow IK so raising a hand to scratch your forehead works cleanly even
//! when elbows and hips are outside the webcam frame.

use crate::model_manager::models_dir;
use crate::ort_dyn::OrtSession;
use crate::ssd_anchors::{
    decode_best_detection, decode_top_detections, gen_ssd_anchors, normalize_angle,
    project_crop_point, sample_letterbox_rgb, sample_rotated_rgb, sigmoid, RotatedRect,
};
use kestrel_capture::CapturedFrame;
use kestrel_proto::{HAND_LANDMARK_COUNT, POSE_UPPER_COUNT};

const POSE_DET_SIZE: usize = 224;
const POSE_LM_SIZE: usize = 256;
const HAND_DET_SIZE: usize = 192;
const HAND_LM_SIZE: usize = 224;

#[derive(Debug, Clone, Copy)]
pub struct FaceBodyHint {
    pub face_rect: RotatedRect,
    pub head_pos: [f32; 3],
}

#[derive(Clone, Default)]
pub struct BodyHandResult {
    pub pose_valid: bool,
    /// True only when BlazePose itself observed the 2D upper-body overlay (false for IK scaffold).
    pub pose_2d_valid: bool,
    pub left_hand_valid: bool,
    pub right_hand_valid: bool,
    pub pose_upper: [[f32; 3]; POSE_UPPER_COUNT],
    pub left_hand: [[f32; 3]; HAND_LANDMARK_COUNT],
    pub right_hand: [[f32; 3]; HAND_LANDMARK_COUNT],
    pub pose_2d_norm: [[f32; 2]; POSE_UPPER_COUNT],
    pub left_hand_2d_norm: [[f32; 2]; HAND_LANDMARK_COUNT],
    pub right_hand_2d_norm: [[f32; 2]; HAND_LANDMARK_COUNT],
}

/// Computes the crop rotation angle in radians for a hand vector `(dx, dy)` pointing from wrist
/// to knuckles in Y-down image coordinates (`0.0` = upright, `+PI/2` = right, `-PI/2` = left).
#[inline]
pub fn hand_roi_angle_rad(dx: f32, dy: f32) -> f32 {
    normalize_angle(dx.atan2(-dy))
}

#[inline]
fn dot3(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

#[inline]
fn sub3(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

#[inline]
fn len3(v: [f32; 3]) -> f32 {
    dot3(v, v).sqrt()
}

#[inline]
fn norm3_or(v: [f32; 3], fallback: [f32; 3]) -> [f32; 3] {
    let l = len3(v);
    if l < 1e-6 {
        fallback
    } else {
        [v[0] / l, v[1] / l, v[2] / l]
    }
}

/// Analytical 2-bone elbow IK solver in right-handed camera coordinates (`+X` right, `+Y` up, `+Z` viewer).
pub fn solve_two_bone_arm_ik(
    shoulder: [f32; 3],
    wrist: [f32; 3],
    upper_len: f32,
    fore_len: f32,
    pole_dir: [f32; 3],
) -> [f32; 3] {
    let l1 = upper_len.max(0.05);
    let l2 = fore_len.max(0.05);
    let to_w = sub3(wrist, shoulder);
    let raw_d = len3(to_w);
    let min_d = (l1 - l2).abs().max(0.06);
    let max_d = (l1 + l2) * 0.995;
    let d = raw_d.clamp(min_d, max_d);
    let dir = norm3_or(to_w, [0.0, -1.0, 0.0]);

    let cos_a = ((l1 * l1 + d * d - l2 * l2) / (2.0 * l1 * d)).clamp(-1.0, 1.0);
    let sin_a = (1.0 - cos_a * cos_a).max(0.0).sqrt();

    let proj = dot3(pole_dir, dir);
    let raw_perp = [
        pole_dir[0] - dir[0] * proj,
        pole_dir[1] - dir[1] * proj,
        pole_dir[2] - dir[2] * proj,
    ];
    let pole_perp = if len3(raw_perp) > 1e-4 {
        norm3_or(raw_perp, [0.0, -1.0, 0.0])
    } else {
        // Fallback perpendicular axis when wrist aligns nearly collinearly with pole_dir.
        let alt = if dir[1].abs() < 0.9 {
            [0.0, -1.0, 0.0]
        } else {
            [1.0, 0.0, 0.0]
        };
        let ap = dot3(alt, dir);
        norm3_or(
            [
                alt[0] - dir[0] * ap,
                alt[1] - dir[1] * ap,
                alt[2] - dir[2] * ap,
            ],
            [0.0, 0.0, -1.0],
        )
    };

    [
        shoulder[0] + dir[0] * (l1 * cos_a) + pole_perp[0] * (l1 * sin_a),
        shoulder[1] + dir[1] * (l1 * cos_a) + pole_perp[1] * (l1 * sin_a),
        shoulder[2] + dir[2] * (l1 * cos_a) + pole_perp[2] * (l1 * sin_a),
    ]
}

fn hand_landmarks_to_roi(hp_px: &[[f32; 2]; HAND_LANDMARK_COUNT], fw: f32, fh: f32) -> RotatedRect {
    let wrist = hp_px[0];
    let mid_mcp = [
        0.25 * (hp_px[5][0] + 2.0 * hp_px[9][0] + hp_px[13][0]),
        0.25 * (hp_px[5][1] + 2.0 * hp_px[9][1] + hp_px[13][1]),
    ];
    let dx = mid_mcp[0] - wrist[0];
    let dy = mid_mcp[1] - wrist[1];
    let angle_rad = hand_roi_angle_rad(dx, dy);

    let (mut min_x, mut max_x) = (hp_px[0][0], hp_px[0][0]);
    let (mut min_y, mut max_y) = (hp_px[0][1], hp_px[0][1]);
    for p in hp_px.iter().skip(1) {
        min_x = min_x.min(p[0]);
        max_x = max_x.max(p[0]);
        min_y = min_y.min(p[1]);
        max_y = max_y.max(p[1]);
    }
    let span = (max_x - min_x).max(max_y - min_y).max(28.0);
    let side = (span * 2.05).clamp(72.0, fw.min(fh) * 0.95);
    let cx = 0.5 * (min_x + max_x) + side * 0.05 * angle_rad.sin();
    let cy = 0.5 * (min_y + max_y) - side * 0.05 * angle_rad.cos();
    RotatedRect {
        cx,
        cy,
        side,
        angle_rad,
    }
}

struct TrackedHandSample {
    rect: RotatedRect,
    px: [[f32; 2]; HAND_LANDMARK_COUNT],
    norm_2d: [[f32; 2]; HAND_LANDMARK_COUNT],
    world_raw: [[f32; 3]; HAND_LANDMARK_COUNT],
}

/// Progressive idle palm-discovery schedule:
/// - Both hands tracked -> disabled
/// - One hand tracked -> ~7.5 Hz (`body_tick % 4 == 0` at 30 Hz body cadence)
/// - No hands tracked -> instant wakeup on visible wrist, else 30 Hz (<3s) -> 10 Hz (3-15s) -> 5 Hz (15s+)
pub fn should_run_palm_discovery(
    active_count: usize,
    body_tick: u32,
    no_hands_ticks: u32,
    wrist_entering_frame: bool,
) -> bool {
    if active_count >= 2 {
        return false;
    }
    if active_count == 1 {
        return body_tick.is_multiple_of(4);
    }
    if wrist_entering_frame || no_hands_ticks < 90 {
        return true;
    }
    if no_hands_ticks < 450 {
        return body_tick.is_multiple_of(3);
    }
    body_tick.is_multiple_of(6)
}

/// Converts raw MediaPipe `hand_landmarks.onnx` handedness (`0 = Left`, `1 = Right` on unmirrored
/// frames) into an anatomical Left score in `[0, 1]` (`>= 0.5` => anatomical Left slot `0`,
/// `< 0.5` => anatomical Right slot `1`). Uses midline/wrist proximity only as a tie-breaker when
/// neural confidence is ambiguous so genuine cross-face reaches are never overridden.
pub fn classify_anatomical_left_score(
    raw_handedness: f32,
    wrist_px_x: f32,
    midline_and_span: Option<(f32, f32)>,
    near_bp_left: bool,
    near_bp_right: bool,
) -> f32 {
    let mut score = 1.0 - raw_handedness.clamp(0.0, 1.0);
    if (0.28..=0.72).contains(&score) {
        if let Some((mid_x, span)) = midline_and_span {
            if span >= 48.0 {
                if wrist_px_x > mid_x + 0.30 * span {
                    score += 0.18;
                } else if wrist_px_x < mid_x - 0.30 * span {
                    score -= 0.18;
                }
            }
        }
    }
    if (0.25..=0.75).contains(&score) {
        if near_bp_left && !near_bp_right {
            score += 0.22;
        } else if near_bp_right && !near_bp_left {
            score -= 0.22;
        }
    }
    score.clamp(0.0, 1.0)
}

/// Validates that BlazePose returned a genuinely visible, front-facing upper-body skeleton
/// matching the tracked face (rejects 180-deg flips, chair backrests, and off-screen crops).
#[allow(clippy::too_many_arguments)]
pub fn is_valid_front_upper_pose(
    pose_conf: f32,
    nose_px: [f32; 2],
    l_sh_px: [f32; 2],
    l_sh_vis: f32,
    r_sh_px: [f32; 2],
    r_sh_vis: f32,
    fw: f32,
    fh: f32,
    face_rect: Option<RotatedRect>,
) -> bool {
    if pose_conf < 0.72 || l_sh_vis < 0.72 || r_sh_vis < 0.72 {
        return false;
    }
    let in_frame = |p: [f32; 2]| {
        p[0].is_finite()
            && p[1].is_finite()
            && p[0] >= fw * 0.04
            && p[0] <= fw * 0.96
            && p[1] >= fh * 0.12
            && p[1] <= fh * 0.92
    };
    if !in_frame(l_sh_px) || !in_frame(r_sh_px) {
        return false;
    }
    let sh_dx = l_sh_px[0] - r_sh_px[0];
    let sh_dy = (l_sh_px[1] - r_sh_px[1]).abs();
    let span = (sh_dx * sh_dx + sh_dy * sh_dy).sqrt();
    if sh_dx < 56.0 || span > fw * 0.92 || sh_dy > sh_dx * 0.55 {
        return false;
    }
    if let Some(fr) = face_rect {
        let nose_dist = ((nose_px[0] - fr.cx).powi(2) + (nose_px[1] - fr.cy).powi(2)).sqrt();
        if nose_dist > fr.side * 0.65 {
            return false;
        }
        let sh_mid_y = 0.5 * (l_sh_px[1] + r_sh_px[1]);
        if sh_mid_y < fr.cy + fr.side * 0.30 {
            return false;
        }
    }
    true
}

pub struct BodyHandTracker {
    pose_det: Option<OrtSession>,
    pose_lm: Option<OrtSession>,
    hand_det: Option<OrtSession>,
    hand_lm: OrtSession,

    pose_anchors: Vec<[f32; 2]>,
    hand_anchors: Vec<[f32; 2]>,

    p_det_box_idx: usize,
    p_det_score_idx: usize,
    p_lm_screen_idx: usize,
    p_lm_flag_idx: usize,
    p_lm_world_idx: usize,

    h_det_box_idx: usize,
    h_det_score_idx: usize,
    h_lm_screen_idx: usize,
    h_lm_flag_idx: usize,
    h_lm_handed_idx: usize,
    h_lm_world_idx: usize,

    p_det_buf: Vec<f32>,
    p_box_buf: Vec<f32>,
    p_score_buf: Vec<f32>,
    p_in_buf: Vec<f32>,
    p_screen_buf: Vec<f32>,
    p_flag_buf: [f32; 4],
    p_world_buf: Vec<f32>,

    h_det_buf: Vec<f32>,
    h_box_buf: Vec<f32>,
    h_score_buf: Vec<f32>,
    h_in_buf: Vec<f32>,
    h_screen_buf: Vec<f32>,
    h_flag_buf: [f32; 4],
    h_handed_buf: [f32; 4],
    h_world_buf: Vec<f32>,

    pose_roi: Option<RotatedRect>,
    pose_probe_cooldown: u32,
    /// Temporal tracking slots: `[0]` = anatomical Left, `[1]` = anatomical Right.
    hand_slots: [Option<RotatedRect>; 2],
    slot_mismatch_streak: [u8; 2],
    cached: BodyHandResult,
    cadence_div: u32,
    tick_counter: u32,
    body_ticks: u32,
    no_hands_ticks: u32,
}

impl BodyHandTracker {
    pub fn load_default() -> Result<Self, String> {
        let dir = models_dir().join("body");
        let pd_path = dir.join("pose_detector.onnx");
        let pl_path = dir.join("pose_landmarks.onnx");
        let hd_path = dir.join("hand_detector.onnx");
        let hl_path = dir.join("hand_landmarks.onnx");
        if !hl_path.is_file() {
            return Err("Body & Hands pack missing (hand_landmarks.onnx)".to_string());
        }

        let hand_lm = OrtSession::load(&hl_path, true, 0)?;
        let hand_det = if hd_path.is_file() {
            OrtSession::load(&hd_path, true, 0).ok()
        } else {
            None
        };
        let pose_det = if pd_path.is_file() {
            OrtSession::load(&pd_path, true, 0).ok()
        } else {
            None
        };
        let pose_lm = if pl_path.is_file() {
            OrtSession::load(&pl_path, true, 0).ok()
        } else {
            None
        };

        let mut p_det_box_idx = 0;
        let mut p_det_score_idx = 1;
        if let Some(ref s) = pose_det {
            for i in 0..s.output_count() {
                let e = s.output_elems(i);
                if e == 2254 * 12 {
                    p_det_box_idx = i;
                } else if e == 2254 {
                    p_det_score_idx = i;
                }
            }
        }

        let mut p_lm_screen_idx = 0;
        let mut p_lm_flag_idx = 1;
        let mut p_lm_world_idx = 0;
        if let Some(ref s) = pose_lm {
            p_lm_world_idx = s.output_count().saturating_sub(1);
            for i in 0..s.output_count() {
                match s.output_elems(i) {
                    195 => p_lm_screen_idx = i,
                    1 => p_lm_flag_idx = i,
                    117 => p_lm_world_idx = i,
                    _ => {}
                }
            }
        }

        let mut h_det_box_idx = 0;
        let mut h_det_score_idx = 1;
        if let Some(ref s) = hand_det {
            for i in 0..s.output_count() {
                let e = s.output_elems(i);
                if e == 2016 * 18 {
                    h_det_box_idx = i;
                } else if e == 2016 {
                    h_det_score_idx = i;
                }
            }
        }

        let mut h_lm_screen_idx = 0;
        let mut h_lm_flag_idx = 1;
        let mut h_lm_handed_idx = 2.min(hand_lm.output_count().saturating_sub(1));
        let mut h_lm_world_idx = hand_lm.output_count().saturating_sub(1);
        let mut first_63 = false;
        let mut first_flag = false;
        for i in 0..hand_lm.output_count() {
            match hand_lm.output_elems(i) {
                63 if !first_63 => {
                    first_63 = true;
                    h_lm_screen_idx = i;
                }
                63 => {
                    h_lm_world_idx = i;
                }
                1 if !first_flag => {
                    first_flag = true;
                    h_lm_flag_idx = i;
                }
                1 => {
                    h_lm_handed_idx = i;
                }
                _ => {}
            }
        }

        Ok(Self {
            pose_det,
            pose_lm,
            hand_det,
            hand_lm,
            pose_anchors: gen_ssd_anchors(POSE_DET_SIZE as u32, &[8, 16, 32, 32, 32]),
            hand_anchors: gen_ssd_anchors(HAND_DET_SIZE as u32, &[8, 16, 16, 16]),
            p_det_box_idx,
            p_det_score_idx,
            p_lm_screen_idx,
            p_lm_flag_idx,
            p_lm_world_idx,
            h_det_box_idx,
            h_det_score_idx,
            h_lm_screen_idx,
            h_lm_flag_idx,
            h_lm_handed_idx,
            h_lm_world_idx,
            p_det_buf: vec![0.0; POSE_DET_SIZE * POSE_DET_SIZE * 3],
            p_box_buf: vec![0.0; 2254 * 12 + 16],
            p_score_buf: vec![0.0; 2254 + 16],
            p_in_buf: vec![0.0; POSE_LM_SIZE * POSE_LM_SIZE * 3],
            p_screen_buf: vec![0.0; 256],
            p_flag_buf: [0.0; 4],
            p_world_buf: vec![0.0; 128],
            h_det_buf: vec![0.0; HAND_DET_SIZE * HAND_DET_SIZE * 3],
            h_box_buf: vec![0.0; 2016 * 18 + 16],
            h_score_buf: vec![0.0; 2016 + 16],
            h_in_buf: vec![0.0; HAND_LM_SIZE * HAND_LM_SIZE * 3],
            h_screen_buf: vec![0.0; 80],
            h_flag_buf: [0.0; 4],
            h_handed_buf: [0.0; 4],
            h_world_buf: vec![0.0; 80],
            pose_roi: None,
            pose_probe_cooldown: 0,
            hand_slots: [None, None],
            slot_mismatch_streak: [0, 0],
            cached: BodyHandResult::default(),
            cadence_div: 2,
            tick_counter: 0,
            body_ticks: 0,
            no_hands_ticks: 0,
        })
    }

    pub fn has_hand_detector(&self) -> bool {
        self.hand_det.is_some()
    }

    pub fn set_cadence_div(&mut self, div: u32) {
        self.cadence_div = div.clamp(1, 4);
    }

    fn run_hand_landmarks(
        &mut self,
        frame: &CapturedFrame,
        rect: RotatedRect,
        min_conf: f32,
    ) -> Option<(TrackedHandSample, f32)> {
        let fw = frame.width as f32;
        let fh = frame.height as f32;
        sample_rotated_rgb(frame, rect, HAND_LM_SIZE, false, &mut self.h_in_buf);
        let (hs_n, hf_n, hh_n, hw_n) = self
            .hand_lm
            .run_f32_quad(
                &self.h_in_buf,
                &[1, HAND_LM_SIZE as i64, HAND_LM_SIZE as i64, 3],
                self.h_lm_screen_idx,
                &mut self.h_screen_buf,
                self.h_lm_flag_idx,
                &mut self.h_flag_buf,
                self.h_lm_handed_idx,
                &mut self.h_handed_buf,
                self.h_lm_world_idx,
                &mut self.h_world_buf,
            )
            .ok()?;
        let h_conf = if hf_n >= 1 { self.h_flag_buf[0] } else { 0.0 };
        if h_conf < min_conf || hw_n < HAND_LANDMARK_COUNT * 3 || hs_n < HAND_LANDMARK_COUNT * 3 {
            return None;
        }
        let handedness = if hh_n >= 1 {
            self.h_handed_buf[0].clamp(0.0, 1.0)
        } else {
            0.5
        };
        let h_scr_scale = if self.h_screen_buf[0].abs() > 2.0 || self.h_screen_buf[1].abs() > 2.0 {
            1.0 / HAND_LM_SIZE as f32
        } else {
            1.0
        };
        let (hsa, hca) = rect.angle_rad.sin_cos();
        let w0 = [
            self.h_world_buf[0],
            self.h_world_buf[1],
            self.h_world_buf[2],
        ];
        let mut px = [[0.0f32; 2]; HAND_LANDMARK_COUNT];
        let mut norm_2d = [[0.0f32; 2]; HAND_LANDMARK_COUNT];
        let mut world_raw = [[0.0f32; 3]; HAND_LANDMARK_COUNT];
        for j in 0..HAND_LANDMARK_COUNT {
            let hx = self.h_screen_buf[j * 3] * h_scr_scale;
            let hy = self.h_screen_buf[j * 3 + 1] * h_scr_scale;
            let hp = project_crop_point([hx, hy], rect);
            px[j] = hp;
            norm_2d[j] = [hp[0] / fw.max(1.0), hp[1] / fh.max(1.0)];

            let lx = self.h_world_buf[j * 3] - w0[0];
            let ly = self.h_world_buf[j * 3 + 1] - w0[1];
            let lz = self.h_world_buf[j * 3 + 2] - w0[2];
            world_raw[j] = [lx * hca - ly * hsa, -(lx * hsa + ly * hca), -lz];
        }
        let next_rect = hand_landmarks_to_roi(&px, fw, fh);
        Some((
            TrackedHandSample {
                rect: next_rect,
                px,
                norm_2d,
                world_raw,
            },
            handedness,
        ))
    }

    pub fn update(
        &mut self,
        frame: &CapturedFrame,
        face_hint: Option<FaceBodyHint>,
    ) -> BodyHandResult {
        let run_now = self.tick_counter.is_multiple_of(self.cadence_div);
        self.tick_counter = self.tick_counter.wrapping_add(1);
        if !run_now {
            return self.cached.clone();
        }
        let bt = self.body_ticks;
        self.body_ticks = self.body_ticks.wrapping_add(1);

        let fw = frame.width as f32;
        let fh = frame.height as f32;
        let mut res = BodyHandResult::default();

        // Optional BlazePose wrists/elbows cached for hand seeding & arm IK blending.
        let mut bp_l_wrist: Option<([f32; 2], f32)> = None;
        let mut bp_r_wrist: Option<([f32; 2], f32)> = None;
        let mut bp_l_elbow: Option<([f32; 3], f32)> = None;
        let mut bp_r_elbow: Option<([f32; 3], f32)> = None;
        let mut bp_wrist_cands: Vec<RotatedRect> = Vec::new();
        let mut sh_mid_px: Option<[f32; 2]> = None;
        let mut shoulder_span_px: f32 = 0.0;

        // ---------------------------------------------------------------------
        // A. Seated-First Upper-Body BlazePose (never chases off-screen hips)
        // ---------------------------------------------------------------------
        if self.pose_roi.is_none() {
            if self.pose_probe_cooldown > 0 {
                self.pose_probe_cooldown -= 1;
            } else if let Some(ref mut p_det) = self.pose_det {
                let pad = sample_letterbox_rgb(frame, POSE_DET_SIZE, true, &mut self.p_det_buf);
                let mut found_det = false;
                if let Ok((nb, ns)) = p_det.run_f32_pair(
                    &self.p_det_buf,
                    &[1, POSE_DET_SIZE as i64, POSE_DET_SIZE as i64, 3],
                    self.p_det_box_idx,
                    &mut self.p_box_buf,
                    self.p_det_score_idx,
                    &mut self.p_score_buf,
                ) {
                    if let Some(det) = decode_best_detection(
                        &self.p_box_buf[..nb],
                        &self.p_score_buf[..ns],
                        &self.pose_anchors,
                        POSE_DET_SIZE as f32,
                        12,
                        4,
                        pad,
                        0.62,
                    ) {
                        found_det = true;
                        let hip_y = det.keypoints[0][1];
                        if hip_y > 0.12 && hip_y < 0.84 {
                            // Full torso / standing view: hips comfortably visible inside frame.
                            let cx = det.keypoints[0][0] * fw;
                            let cy = hip_y * fh;
                            let dx = det.keypoints[1][0] * fw - cx;
                            let dy = det.keypoints[1][1] * fh - cy;
                            let rad = (dx * dx + dy * dy).sqrt().clamp(48.0, fh * 0.85);
                            let angle_rad = dx.atan2(-dy).clamp(-0.65, 0.65);
                            self.pose_roi = Some(RotatedRect {
                                cx: cx.clamp(fw * 0.08, fw * 0.92),
                                cy: cy.clamp(fh * 0.10, fh * 0.92),
                                side: (rad * 2.5).clamp(120.0, fw.max(fh) * 1.4),
                                angle_rad,
                            });
                        } else {
                            // Seated desk view: anchor ROI on upper-body shoulder midpoint (kp[2], kp[3]).
                            let sh_x = det.keypoints[2][0] * fw;
                            let sh_y = det.keypoints[2][1] * fh;
                            let dx = det.keypoints[3][0] * fw - sh_x;
                            let dy = det.keypoints[3][1] * fh - sh_y;
                            let rad = (dx * dx + dy * dy).sqrt().clamp(fh * 0.22, fh * 0.75);
                            let angle_rad = dx.atan2(-dy).clamp(-0.55, 0.55);
                            self.pose_roi = Some(RotatedRect {
                                cx: sh_x.clamp(fw * 0.10, fw * 0.90),
                                cy: (sh_y + rad * 0.18).clamp(fh * 0.20, fh * 0.86),
                                side: (rad * 2.8).clamp(fh * 0.75, fw.max(fh) * 1.35),
                                angle_rad,
                            });
                        }
                    }
                }
                if !found_det {
                    self.pose_probe_cooldown = 45;
                }
            }
        }

        if let (Some(rect), Some(ref mut p_lm)) = (self.pose_roi, self.pose_lm.as_mut()) {
            sample_rotated_rgb(frame, rect, POSE_LM_SIZE, false, &mut self.p_in_buf);
            if let Ok((n_scr, n_flg, n_wld)) = p_lm.run_f32_triple(
                &self.p_in_buf,
                &[1, POSE_LM_SIZE as i64, POSE_LM_SIZE as i64, 3],
                self.p_lm_screen_idx,
                &mut self.p_screen_buf,
                self.p_lm_flag_idx,
                &mut self.p_flag_buf,
                self.p_lm_world_idx,
                &mut self.p_world_buf,
            ) {
                let pose_conf = if n_flg >= 1 { self.p_flag_buf[0] } else { 0.0 };
                if pose_conf >= 0.72 && n_scr >= 33 * 5 && n_wld >= 33 * 3 {
                    let inv_lm = 1.0 / POSE_LM_SIZE as f32;
                    let scr_px = |i: usize| -> ([f32; 2], f32) {
                        let x = self.p_screen_buf[i * 5] * inv_lm;
                        let y = self.p_screen_buf[i * 5 + 1] * inv_lm;
                        let vis = sigmoid(self.p_screen_buf[i * 5 + 3]);
                        (project_crop_point([x, y], rect), vis)
                    };
                    let (nose_px, _) = scr_px(0);
                    let (l_sh_px, l_sh_vis) = scr_px(11);
                    let (r_sh_px, r_sh_vis) = scr_px(12);
                    let sh_dx = r_sh_px[0] - l_sh_px[0];
                    let sh_dy = r_sh_px[1] - l_sh_px[1];
                    let span = (sh_dx * sh_dx + sh_dy * sh_dy).sqrt();

                    if is_valid_front_upper_pose(
                        pose_conf,
                        nose_px,
                        l_sh_px,
                        l_sh_vis,
                        r_sh_px,
                        r_sh_vis,
                        fw,
                        fh,
                        face_hint.map(|h| h.face_rect),
                    ) {
                        shoulder_span_px = span;
                        let sh_cx = 0.5 * (l_sh_px[0] + r_sh_px[0]);
                        let sh_cy = 0.5 * (l_sh_px[1] + r_sh_px[1]);
                        sh_mid_px = Some([sh_cx, sh_cy]);

                        // Re-origin world coordinates around neck midpoint so hip jitter never bounces torso.
                        let (sa, ca) = rect.angle_rad.sin_cos();
                        let wpt_raw = |i: usize| -> [f32; 3] {
                            let x = self.p_world_buf[i * 3];
                            let y = self.p_world_buf[i * 3 + 1];
                            let z = self.p_world_buf[i * 3 + 2];
                            [x * ca - y * sa, -(x * sa + y * ca), -z]
                        };
                        let l_sh_r = wpt_raw(11);
                        let r_sh_r = wpt_raw(12);
                        let neck_r = [
                            0.5 * (l_sh_r[0] + r_sh_r[0]),
                            0.5 * (l_sh_r[1] + r_sh_r[1]),
                            0.5 * (l_sh_r[2] + r_sh_r[2]),
                        ];
                        let neck_anchor = face_hint
                            .map(|h| [h.head_pos[0], h.head_pos[1] - 0.19, h.head_pos[2] - 0.03])
                            .unwrap_or([0.0, 0.15, 0.0]);
                        let wpt = |i: usize| -> [f32; 3] {
                            let r = wpt_raw(i);
                            [
                                r[0] - neck_r[0] + neck_anchor[0],
                                r[1] - neck_r[1] + neck_anchor[1],
                                r[2] - neck_r[2] + neck_anchor[2],
                            ]
                        };

                        let l_sh = wpt(11);
                        let r_sh = wpt(12);
                        let (lh_px, lh_vis) = scr_px(23);
                        let (rh_px, rh_vis) = scr_px(24);
                        let hips_visible = lh_vis >= 0.78
                            && rh_vis >= 0.78
                            && (lh_px[0] - rh_px[0]) >= 32.0
                            && lh_px[1] > sh_cy + span * 0.55
                            && lh_px[1] < fh * 0.90
                            && rh_px[1] < fh * 0.90;

                        let (l_hip, r_hip, spine) = if hips_visible {
                            let lh = wpt(23);
                            let rh = wpt(24);
                            let mid_hip = [
                                0.5 * (lh[0] + rh[0]),
                                0.5 * (lh[1] + rh[1]),
                                0.5 * (lh[2] + rh[2]),
                            ];
                            let sp = [
                                0.5 * (neck_anchor[0] + mid_hip[0]),
                                0.5 * (neck_anchor[1] + mid_hip[1]),
                                0.5 * (neck_anchor[2] + mid_hip[2]),
                            ];
                            (lh, rh, sp)
                        } else {
                            // Calm seated torso scaffold: never read hallucinated off-screen hips.
                            let sh_tilt_x = ((l_sh[1] - r_sh[1]) * 0.30).clamp(-0.05, 0.05);
                            let base_x = neck_anchor[0] * 0.55 - sh_tilt_x;
                            let base_y = neck_anchor[1] - 0.44;
                            let base_z = neck_anchor[2] * 0.55 - 0.01;
                            (
                                [base_x + 0.12, base_y, base_z],
                                [base_x - 0.12, base_y, base_z],
                                [
                                    0.5 * (neck_anchor[0] + base_x),
                                    0.5 * (neck_anchor[1] + base_y),
                                    0.5 * (neck_anchor[2] + base_z),
                                ],
                            )
                        };

                        // Relaxed seated rest defaults when elbows are cropped below the desk/camera.
                        let (l_el_px, l_el_vis) = scr_px(13);
                        let (r_el_px, r_el_vis) = scr_px(14);
                        let in_inner = |p: [f32; 2]| {
                            p[0] >= fw * 0.03
                                && p[0] <= fw * 0.97
                                && p[1] >= fh * 0.05
                                && p[1] <= fh * 0.93
                        };
                        let l_el_in = l_el_vis >= 0.72 && in_inner(l_el_px);
                        let r_el_in = r_el_vis >= 0.72 && in_inner(r_el_px);

                        let (l_elbow, l_wrist) = if l_el_in {
                            let el = wpt(13);
                            bp_l_elbow = Some((el, l_el_vis));
                            (el, wpt(15))
                        } else {
                            let el = [l_sh[0] + 0.06, l_sh[1] - 0.26, l_sh[2] + 0.03];
                            (el, [el[0] - 0.03, el[1] - 0.18, el[2] + 0.12])
                        };
                        let (r_elbow, r_wrist) = if r_el_in {
                            let el = wpt(14);
                            bp_r_elbow = Some((el, r_el_vis));
                            (el, wpt(16))
                        } else {
                            let el = [r_sh[0] - 0.06, r_sh[1] - 0.26, r_sh[2] + 0.03];
                            (el, [el[0] + 0.03, el[1] - 0.18, el[2] + 0.12])
                        };

                        res.pose_valid = true;
                        res.pose_2d_valid = true;
                        res.pose_upper = [
                            wpt(0),
                            l_sh,
                            r_sh,
                            l_elbow,
                            r_elbow,
                            l_wrist,
                            r_wrist,
                            l_hip,
                            r_hip,
                            neck_anchor,
                            spine,
                        ];

                        const INVALID_2D: [f32; 2] = [-1.0, -1.0];
                        let to_norm = |p: [f32; 2]| [p[0] / fw.max(1.0), p[1] / fh.max(1.0)];
                        let (lw_px, lw_vis) = scr_px(15);
                        let (rw_px, rw_vis) = scr_px(16);
                        let neck_2d = [sh_cx, sh_cy];
                        let mid_hip_2d = [0.5 * (lh_px[0] + rh_px[0]), 0.5 * (lh_px[1] + rh_px[1])];
                        let spine_2d = [
                            0.5 * (neck_2d[0] + mid_hip_2d[0]),
                            0.5 * (neck_2d[1] + mid_hip_2d[1]),
                        ];
                        res.pose_2d_norm = [
                            to_norm(nose_px),
                            to_norm(l_sh_px),
                            to_norm(r_sh_px),
                            if l_el_in {
                                to_norm(l_el_px)
                            } else {
                                INVALID_2D
                            },
                            if r_el_in {
                                to_norm(r_el_px)
                            } else {
                                INVALID_2D
                            },
                            if lw_vis >= 0.72 && in_inner(lw_px) {
                                to_norm(lw_px)
                            } else {
                                INVALID_2D
                            },
                            if rw_vis >= 0.72 && in_inner(rw_px) {
                                to_norm(rw_px)
                            } else {
                                INVALID_2D
                            },
                            if hips_visible {
                                to_norm(lh_px)
                            } else {
                                INVALID_2D
                            },
                            if hips_visible {
                                to_norm(rh_px)
                            } else {
                                INVALID_2D
                            },
                            to_norm(neck_2d),
                            if hips_visible {
                                to_norm(spine_2d)
                            } else {
                                INVALID_2D
                            },
                        ];

                        bp_l_wrist = Some((lw_px, lw_vis));
                        bp_r_wrist = Some((rw_px, rw_vis));

                        // Fallback wrist candidates only when dedicated Palm Detector is absent.
                        if self.hand_det.is_none() {
                            for (w_px, w_vis, pi, ii) in [
                                (lw_px, lw_vis, 17usize, 19usize),
                                (rw_px, rw_vis, 18usize, 20usize),
                            ] {
                                if w_vis >= 0.40
                                    && w_px[0] >= 0.0
                                    && w_px[0] <= fw
                                    && w_px[1] >= 0.0
                                    && w_px[1] <= fh
                                {
                                    let (p_px, _) = scr_px(pi);
                                    let (i_px, _) = scr_px(ii);
                                    let mid_x = 0.5 * (p_px[0] + i_px[0]);
                                    let mid_y = 0.5 * (p_px[1] + i_px[1]);
                                    let dx = mid_x - w_px[0];
                                    let dy = mid_y - w_px[1];
                                    let dist = (dx * dx + dy * dy).sqrt().max(12.0);
                                    bp_wrist_cands.push(RotatedRect {
                                        cx: w_px[0] * 0.35 + mid_x * 0.65,
                                        cy: w_px[1] * 0.35 + mid_y * 0.65,
                                        side: (dist * 3.2)
                                            .max(span * 0.55)
                                            .clamp(72.0, fw.min(fh) * 0.92),
                                        angle_rad: hand_roi_angle_rad(dx, dy),
                                    });
                                }
                            }
                        }

                        // Next-frame ROI: stay locked to shoulders + nose when seated (hips absent/clipped).
                        if hips_visible {
                            let ncx = mid_hip_2d[0];
                            let ncy = mid_hip_2d[1];
                            let pdx = sh_cx - ncx;
                            let pdy = sh_cy - ncy;
                            let prad = (pdx * pdx + pdy * pdy).sqrt().max(60.0);
                            let new_angle = pdx.atan2(-pdy).clamp(-0.65, 0.65);
                            self.pose_roi = Some(RotatedRect {
                                cx: (rect.cx * 0.65 + ncx * 0.35).clamp(fw * 0.08, fw * 0.92),
                                cy: (rect.cy * 0.65 + ncy * 0.35).clamp(fh * 0.10, fh * 0.92),
                                side: (rect.side * 0.70 + (prad * 2.5) * 0.30)
                                    .clamp(120.0, fw.max(fh) * 1.4),
                                angle_rad: new_angle,
                            });
                        } else {
                            let ncx = sh_cx;
                            let ncy = (sh_cy + span * 0.35).clamp(fh * 0.20, fh * 0.86);
                            let target_side = (span * 3.1).clamp(fh * 0.78, fw.max(fh) * 1.35);
                            let new_angle = (nose_px[0] - sh_cx)
                                .atan2(-(nose_px[1] - sh_cy))
                                .clamp(-0.50, 0.50);
                            self.pose_roi = Some(RotatedRect {
                                cx: (rect.cx * 0.65 + ncx * 0.35).clamp(fw * 0.10, fw * 0.90),
                                cy: (rect.cy * 0.65 + ncy * 0.35).clamp(fh * 0.20, fh * 0.86),
                                side: rect.side * 0.70 + target_side * 0.30,
                                angle_rad: rect.angle_rad * 0.65 + new_angle * 0.35,
                            });
                        }
                    } else {
                        self.pose_roi = None;
                        self.pose_probe_cooldown = 45;
                    }
                } else {
                    self.pose_roi = None;
                    self.pose_probe_cooldown = 45;
                }
            } else {
                self.pose_roi = None;
                self.pose_probe_cooldown = 45;
            }
        }

        // ---------------------------------------------------------------------
        // B. Dedicated Palm Detection + Dual-Slot Temporal 21-Point Hand Track
        // ---------------------------------------------------------------------
        let mut tracked: [Option<TrackedHandSample>; 2] = [None, None];
        for (slot_idx, tracked_slot) in tracked.iter_mut().enumerate() {
            if let Some(h_rect) = self.hand_slots[slot_idx] {
                if let Some((sample, raw_handed)) = self.run_hand_landmarks(frame, h_rect, 0.45) {
                    self.hand_slots[slot_idx] = Some(sample.rect);
                    let anat_left = 1.0 - raw_handed;
                    let strongly_wrong = if slot_idx == 0 {
                        anat_left < 0.22
                    } else {
                        anat_left > 0.78
                    };
                    if strongly_wrong {
                        self.slot_mismatch_streak[slot_idx] =
                            self.slot_mismatch_streak[slot_idx].saturating_add(1);
                    } else {
                        self.slot_mismatch_streak[slot_idx] = 0;
                    }
                    *tracked_slot = Some(sample);
                } else {
                    self.hand_slots[slot_idx] = None;
                    self.slot_mismatch_streak[slot_idx] = 0;
                }
            } else {
                self.slot_mismatch_streak[slot_idx] = 0;
            }
        }

        // Deduplicate colliding temporal slots and self-heal persistent handedness swaps.
        if let (Some(ref t0), Some(ref t1)) = (&tracked[0], &tracked[1]) {
            let dx = t0.rect.cx - t1.rect.cx;
            let dy = t0.rect.cy - t1.rect.cy;
            let thresh = 0.35 * t0.rect.side.max(t1.rect.side);
            if dx * dx + dy * dy < thresh * thresh {
                let drop_idx =
                    usize::from(self.slot_mismatch_streak[0] <= self.slot_mismatch_streak[1]);
                tracked[drop_idx] = None;
                self.hand_slots[drop_idx] = None;
                self.slot_mismatch_streak[drop_idx] = 0;
            }
        }
        if self.slot_mismatch_streak[0] >= 2 && self.slot_mismatch_streak[1] >= 2 {
            tracked.swap(0, 1);
            self.hand_slots.swap(0, 1);
            self.slot_mismatch_streak = [0, 0];
        } else if self.slot_mismatch_streak[0] >= 2 && tracked[1].is_none() {
            tracked[1] = tracked[0].take();
            self.hand_slots[1] = self.hand_slots[0].take();
            self.slot_mismatch_streak = [0, 0];
        } else if self.slot_mismatch_streak[1] >= 2 && tracked[0].is_none() {
            tracked[0] = tracked[1].take();
            self.hand_slots[0] = self.hand_slots[1].take();
            self.slot_mismatch_streak = [0, 0];
        }

        let active_count = usize::from(tracked[0].is_some()) + usize::from(tracked[1].is_some());
        let wrist_entering_frame =
            [bp_l_wrist, bp_r_wrist]
                .into_iter()
                .flatten()
                .any(|(wp, wv)| {
                    wv >= 0.42 && wp[0] >= 0.0 && wp[0] <= fw && wp[1] >= 0.0 && wp[1] <= fh
                });
        let run_discovery =
            should_run_palm_discovery(active_count, bt, self.no_hands_ticks, wrist_entering_frame);
        if active_count > 0 || wrist_entering_frame {
            self.no_hands_ticks = 0;
        } else {
            self.no_hands_ticks = self.no_hands_ticks.saturating_add(1);
        }
        if run_discovery {
            let mut candidates: Vec<RotatedRect> = Vec::new();
            if let Some(ref mut h_det) = self.hand_det {
                let pad = sample_letterbox_rgb(frame, HAND_DET_SIZE, false, &mut self.h_det_buf);
                if let Ok((nb, ns)) = h_det.run_f32_pair(
                    &self.h_det_buf,
                    &[1, HAND_DET_SIZE as i64, HAND_DET_SIZE as i64, 3],
                    self.h_det_box_idx,
                    &mut self.h_box_buf,
                    self.h_det_score_idx,
                    &mut self.h_score_buf,
                ) {
                    let dets = decode_top_detections(
                        &self.h_box_buf[..nb],
                        &self.h_score_buf[..ns],
                        &self.hand_anchors,
                        HAND_DET_SIZE as f32,
                        18,
                        7,
                        pad,
                        0.48,
                        2,
                        0.30,
                    );
                    for det in dets {
                        let [bx, by, bw, bh] = det.box_norm;
                        let palm_side = (bw * fw).max(bh * fh).max(24.0);
                        let dx = (det.keypoints[2][0] - det.keypoints[0][0]) * fw;
                        let dy = (det.keypoints[2][1] - det.keypoints[0][1]) * fh;
                        let angle_rad = hand_roi_angle_rad(dx, dy);
                        let cx = (bx + bw * 0.5) * fw + 0.5 * palm_side * angle_rad.sin();
                        let cy = (by + bh * 0.5) * fh - 0.5 * palm_side * angle_rad.cos();
                        let side = (palm_side * 2.6).clamp(72.0, fw.min(fh) * 0.92);
                        candidates.push(RotatedRect {
                            cx,
                            cy,
                            side,
                            angle_rad,
                        });
                    }
                }
            } else {
                candidates = bp_wrist_cands;
            }

            for cand in candidates {
                let dup = tracked.iter().flatten().any(|t| {
                    let dx = cand.cx - t.rect.cx;
                    let dy = cand.cy - t.rect.cy;
                    let thresh = 0.38 * t.rect.side.max(cand.side);
                    dx * dx + dy * dy < thresh * thresh
                });
                if dup {
                    continue;
                }
                let Some((sample, handedness)) = self.run_hand_landmarks(frame, cand, 0.50) else {
                    continue;
                };
                let midline_and_span = face_hint
                    .map(|h| (h.face_rect.cx, h.face_rect.side.max(64.0)))
                    .or_else(|| sh_mid_px.map(|sp| (sp[0], shoulder_span_px.max(64.0))));
                let (mut near_l, mut near_r) = (false, false);
                if shoulder_span_px >= 56.0 {
                    let w = sample.px[0];
                    let prox = 0.55 * shoulder_span_px;
                    near_l = bp_l_wrist.is_some_and(|(lp, lv)| {
                        lv >= 0.50
                            && ((w[0] - lp[0]).powi(2) + (w[1] - lp[1]).powi(2)).sqrt() < prox
                    });
                    near_r = bp_r_wrist.is_some_and(|(rp, rv)| {
                        rv >= 0.50
                            && ((w[0] - rp[0]).powi(2) + (w[1] - rp[1]).powi(2)).sqrt() < prox
                    });
                }
                let anat_left_score = classify_anatomical_left_score(
                    handedness,
                    sample.px[0][0],
                    midline_and_span,
                    near_l,
                    near_r,
                );
                let pref = if anat_left_score >= 0.5 { 0 } else { 1 };
                let other = 1 - pref;
                let slot = if tracked[pref].is_none() {
                    Some(pref)
                } else if tracked[other].is_none() && (0.32..=0.68).contains(&anat_left_score) {
                    Some(other)
                } else {
                    None
                };
                if let Some(s) = slot {
                    self.hand_slots[s] = Some(sample.rect);
                    self.slot_mismatch_streak[s] = 0;
                    tracked[s] = Some(sample);
                    self.no_hands_ticks = 0;
                }
            }
        }

        // ---------------------------------------------------------------------
        // C. Metric 3D Hand Placement & 2-Bone Analytical Elbow IK
        // ---------------------------------------------------------------------
        if !res.pose_valid && (tracked[0].is_some() || tracked[1].is_some()) {
            if let Some(fh_hint) = face_hint {
                let neck = [
                    fh_hint.head_pos[0],
                    fh_hint.head_pos[1] - 0.19,
                    fh_hint.head_pos[2] - 0.03,
                ];
                let l_sh = [neck[0] + 0.17, neck[1] - 0.03, neck[2] - 0.01];
                let r_sh = [neck[0] - 0.17, neck[1] - 0.03, neck[2] - 0.01];
                let l_el = [l_sh[0] + 0.06, l_sh[1] - 0.26, l_sh[2] + 0.03];
                let r_el = [r_sh[0] - 0.06, r_sh[1] - 0.26, r_sh[2] + 0.03];
                res.pose_valid = true;
                res.pose_2d_valid = false;
                res.pose_upper = [
                    fh_hint.head_pos,
                    l_sh,
                    r_sh,
                    l_el,
                    r_el,
                    [l_el[0] - 0.03, l_el[1] - 0.18, l_el[2] + 0.12],
                    [r_el[0] + 0.03, r_el[1] - 0.18, r_el[2] + 0.12],
                    [neck[0] + 0.12, neck[1] - 0.44, neck[2] - 0.01],
                    [neck[0] - 0.12, neck[1] - 0.44, neck[2] - 0.01],
                    neck,
                    [neck[0], neck[1] - 0.22, neck[2] - 0.01],
                ];
            }
        }

        let anchor_ref = if let Some(fh_hint) = face_hint {
            Some((
                [fh_hint.face_rect.cx, fh_hint.face_rect.cy],
                fh_hint.head_pos,
                0.22 / fh_hint.face_rect.side.max(64.0),
            ))
        } else {
            sh_mid_px.map(|sp| (sp, res.pose_upper[9], 0.34 / shoulder_span_px.max(60.0)))
        };

        for (slot_idx, opt_hand) in tracked.into_iter().enumerate() {
            let Some(hand) = opt_hand else {
                continue;
            };
            let is_left = slot_idx == 0;
            let (sh_idx, el_idx, wr_idx, bp_el_opt) = if is_left {
                (1usize, 3usize, 5usize, bp_l_elbow)
            } else {
                (2usize, 4usize, 6usize, bp_r_elbow)
            };

            let wrist_3d = if let Some((ref_px, ref_3d, m_per_px)) = anchor_ref {
                let wx = ref_3d[0] + (hand.px[0][0] - ref_px[0]) * m_per_px;
                let wy = ref_3d[1] - (hand.px[0][1] - ref_px[1]) * m_per_px;
                let palm_px = ((hand.px[9][0] - hand.px[0][0]).powi(2)
                    + (hand.px[9][1] - hand.px[0][1]).powi(2))
                .sqrt();
                let wz = ref_3d[2] + 0.12 + ((palm_px * m_per_px - 0.085) * 1.4).clamp(-0.10, 0.22);
                [wx, wy, wz]
            } else {
                res.pose_upper[wr_idx]
            };

            if res.pose_valid {
                res.pose_upper[wr_idx] = wrist_3d;
                if res.pose_2d_valid {
                    res.pose_2d_norm[wr_idx] = hand.norm_2d[0];
                }
                let pole = [if is_left { 0.35 } else { -0.35 }, -1.0, -0.18];
                let ik_el =
                    solve_two_bone_arm_ik(res.pose_upper[sh_idx], wrist_3d, 0.27, 0.25, pole);
                res.pose_upper[el_idx] = match bp_el_opt {
                    Some((bp_el, vis)) if vis >= 0.60 => [
                        bp_el[0] * 0.40 + ik_el[0] * 0.60,
                        bp_el[1] * 0.40 + ik_el[1] * 0.60,
                        bp_el[2] * 0.40 + ik_el[2] * 0.60,
                    ],
                    _ => ik_el,
                };
            }

            let (valid_flag, dst, dst_2d) = if is_left {
                (
                    &mut res.left_hand_valid,
                    &mut res.left_hand,
                    &mut res.left_hand_2d_norm,
                )
            } else {
                (
                    &mut res.right_hand_valid,
                    &mut res.right_hand,
                    &mut res.right_hand_2d_norm,
                )
            };
            *valid_flag = true;
            *dst_2d = hand.norm_2d;
            for j in 0..HAND_LANDMARK_COUNT {
                dst[j] = [
                    wrist_3d[0] + hand.world_raw[j][0],
                    wrist_3d[1] + hand.world_raw[j][1],
                    wrist_3d[2] + hand.world_raw[j][2],
                ];
            }
        }

        self.cached = res.clone();
        res
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::FRAC_PI_2;

    #[test]
    fn upright_hand_roi_angle_is_zero_not_inverted_pi() {
        // Upright hand in Y-down image coords: wrist=(100,200), knuckles=(100,150) => dx=0, dy=-50
        let up = hand_roi_angle_rad(0.0, -50.0);
        assert!(up.abs() < 1e-5, "expected 0.0 rad, got {up}");

        let right = hand_roi_angle_rad(50.0, 0.0);
        assert!(
            (right - FRAC_PI_2).abs() < 1e-5,
            "expected +PI/2, got {right}"
        );

        let left = hand_roi_angle_rad(-50.0, 0.0);
        assert!(
            (left - (-FRAC_PI_2)).abs() < 1e-5,
            "expected -PI/2, got {left}"
        );
    }

    #[test]
    fn two_bone_arm_ik_places_elbow_at_exact_link_lengths_when_scratching_forehead() {
        let shoulder = [0.17f32, -0.04, -0.04];
        let forehead_wrist = [0.08f32, 0.24, 0.09];
        let l1 = 0.27f32;
        let l2 = 0.25f32;
        let elbow = solve_two_bone_arm_ik(shoulder, forehead_wrist, l1, l2, [0.35, -1.0, -0.18]);

        let d_upper = len3(sub3(elbow, shoulder));
        let d_fore = len3(sub3(forehead_wrist, elbow));
        assert!(
            (d_upper - l1).abs() < 1e-4,
            "upper arm len {d_upper} != {l1}"
        );
        assert!((d_fore - l2).abs() < 1e-4, "forearm len {d_fore} != {l2}");
        assert!(
            elbow[1] < shoulder[1] + 0.20,
            "elbow should stay comfortably below forehead"
        );
    }

    #[test]
    fn progressive_palm_discovery_throttles_when_idle_and_wakes_on_wrist() {
        // Both hands tracked -> never run discovery.
        assert!(!should_run_palm_discovery(2, 0, 0, true));
        // One hand tracked -> every 4th tick.
        assert!(should_run_palm_discovery(1, 4, 0, false));
        assert!(!should_run_palm_discovery(1, 5, 0, false));
        // Recently lost (< 3s / < 90 ticks) -> every tick.
        assert!(should_run_palm_discovery(0, 1, 10, false));
        // Idle 3-15s (90..450 ticks) -> every 3rd tick.
        assert!(should_run_palm_discovery(0, 9, 120, false));
        assert!(!should_run_palm_discovery(0, 10, 120, false));
        // Deep idle 15s+ (450+ ticks) -> every 6th tick.
        assert!(should_run_palm_discovery(0, 12, 600, false));
        assert!(!should_run_palm_discovery(0, 13, 600, false));
        // Instant wakeup when BlazePose spots a wrist entering frame.
        assert!(should_run_palm_discovery(0, 13, 600, true));
    }

    #[test]
    fn unmirrored_right_hand_scores_as_anatomical_right_not_left() {
        // MediaPipe hand_landmarks.onnx: 0 = Left, 1 = Right on unmirrored webcam images.
        let right_score =
            classify_anatomical_left_score(0.96, 220.0, Some((640.0, 260.0)), false, true);
        assert!(
            right_score < 0.1,
            "physical Right hand (raw=0.96) must route to anatomical Right (<0.5), got {right_score}"
        );
        let left_score =
            classify_anatomical_left_score(0.04, 1020.0, Some((640.0, 260.0)), true, false);
        assert!(
            left_score > 0.9,
            "physical Left hand (raw=0.04) must route to anatomical Left (>=0.5), got {left_score}"
        );

        // Ambiguous neural prediction falls back to spatial midline side.
        let amb_right =
            classify_anatomical_left_score(0.50, 320.0, Some((640.0, 260.0)), false, false);
        assert!(
            amb_right < 0.5,
            "ambiguous image-left should bias Right: {amb_right}"
        );
        let amb_left =
            classify_anatomical_left_score(0.50, 960.0, Some((640.0, 260.0)), false, false);
        assert!(
            amb_left > 0.5,
            "ambiguous image-right should bias Left: {amb_left}"
        );

        // High-confidence cross-face reach is never overridden by spatial side.
        let cross_right =
            classify_anatomical_left_score(0.95, 960.0, Some((640.0, 260.0)), true, false);
        assert!(
            cross_right < 0.2,
            "confident Right hand crossing to image-right must stay Right, got {cross_right}"
        );
    }

    #[test]
    fn front_upper_pose_gate_rejects_flipped_shoulders_and_chair_false_positives() {
        let face = RotatedRect {
            cx: 640.0,
            cy: 260.0,
            side: 220.0,
            angle_rad: 0.0,
        };
        // Valid front-facing seated shoulders (anatomical Left has larger image X than Right).
        assert!(is_valid_front_upper_pose(
            0.92,
            [640.0, 265.0],
            [810.0, 440.0],
            0.94,
            [470.0, 445.0],
            0.95,
            1280.0,
            720.0,
            Some(face),
        ));
        // 180-deg flipped shoulders (l_sh_px.x < r_sh_px.x) must be rejected.
        assert!(!is_valid_front_upper_pose(
            0.92,
            [640.0, 265.0],
            [470.0, 440.0],
            0.94,
            [810.0, 445.0],
            0.95,
            1280.0,
            720.0,
            Some(face),
        ));
        // Low visibility shoulder must be rejected.
        assert!(!is_valid_front_upper_pose(
            0.92,
            [640.0, 265.0],
            [810.0, 440.0],
            0.55,
            [470.0, 445.0],
            0.95,
            1280.0,
            720.0,
            Some(face),
        ));
        // Hallucinated nose mismatched against face_rect (e.g., chair backrest) must be rejected.
        assert!(!is_valid_front_upper_pose(
            0.92,
            [300.0, 265.0],
            [810.0, 440.0],
            0.94,
            [470.0, 445.0],
            0.95,
            1280.0,
            720.0,
            Some(face),
        ));
    }
}
