//! Seated-first Head-Anchored Upper-Body + Palm-Detected 21-point Left/Right Hand tracker.
//! Mirrors proven webcam tracker architecture: derives calm shoulder/spine follow directly from
//! head motion (no jittery standing pose inference on desk webcams) and solves elbows via exact
//! 2-bone analytical IK, fortified with 5% frame-edge wrist cutoff, 2D ordered-collinearity finger
//! depth stabilization, and smooth chest forward Z clearance.

use crate::model_manager::models_dir;
use crate::ort_dyn::OrtSession;
use crate::ssd_anchors::{
    decode_top_detections, gen_ssd_anchors, normalize_angle, project_crop_point,
    sample_letterbox_rgb, sample_rotated_rgb, RotatedRect,
};
use kestrel_capture::CapturedFrame;
pub use kestrel_proto::math::solve_two_bone_ik as solve_two_bone_arm_ik;
use kestrel_proto::math::{
    build_seated_upper_scaffold, dot3, len3, norm3_or, seated_armrest_pole, sub3,
};
use kestrel_proto::{HAND_LANDMARK_COUNT, POSE_UPPER_COUNT};
use kestrel_signal::{HandCalSample, HandCalibration};
use std::time::{Duration, Instant};

const HAND_DET_SIZE: usize = 192;
const HAND_LM_SIZE: usize = 224;

#[derive(Debug, Clone, Copy)]
pub struct FaceBodyHint {
    pub face_rect: RotatedRect,
    pub head_pos: [f32; 3],
    pub head_euler_deg: [f32; 3],
}

#[derive(Clone, Default)]
pub struct BodyHandResult {
    pub did_infer: bool,
    pub pose_valid: bool,
    /// True only when a 2D upper-body skeleton overlay should be drawn on the webcam feed.
    pub pose_2d_valid: bool,
    pub left_hand_valid: bool,
    pub right_hand_valid: bool,
    pub pose_upper: [[f32; 3]; POSE_UPPER_COUNT],
    pub left_hand: [[f32; 3]; HAND_LANDMARK_COUNT],
    pub right_hand: [[f32; 3]; HAND_LANDMARK_COUNT],
    pub pose_2d_norm: [[f32; 2]; POSE_UPPER_COUNT],
    pub left_hand_2d_norm: [[f32; 2]; HAND_LANDMARK_COUNT],
    pub right_hand_2d_norm: [[f32; 2]; HAND_LANDMARK_COUNT],
    pub hand_cal_sample: Option<HandCalSample>,
}

/// Computes the crop rotation angle in radians for a hand vector `(dx, dy)` pointing from wrist
/// to knuckles in Y-down image coordinates (`0.0` = upright, `+PI/2` = right, `-PI/2` = left).
#[inline]
pub fn hand_roi_angle_rad(dx: f32, dy: f32) -> f32 {
    normalize_angle(dx.atan2(-dy))
}

/// Rejects partial frame-edge hand crops (outer 5% bottom border & excessive off-frame landmarks)
/// before squashed border estimates spike wrist positions during lowering.
pub fn is_hand_in_usable_bounds(norm_2d: &[[f32; 2]; HAND_LANDMARK_COUNT]) -> bool {
    let mut oob = 0usize;
    for p in norm_2d {
        if !p[0].is_finite() || !p[1].is_finite() {
            return false;
        }
        if !(-0.04..=1.04).contains(&p[0]) || !(-0.04..=0.98).contains(&p[1]) {
            oob += 1;
        }
    }
    let w = norm_2d[0];
    if !(0.02..=0.98).contains(&w[0]) || !(0.04..=0.95).contains(&w[1]) {
        return false;
    }
    oob <= 6
}

/// Measures 2D ordered collinearity in `[0, 1]` across four consecutive finger joints `(a, b, c, d)`.
/// Straight open fingers return near `1.0`; bent or folded joints return sharply lower values.
#[inline]
pub fn ordered_collinearity_2d(a: [f32; 2], b: [f32; 2], c: [f32; 2], d: [f32; 2]) -> f32 {
    let norm2 = |p: [f32; 2], q: [f32; 2]| -> Option<[f32; 2]> {
        let dx = q[0] - p[0];
        let dy = q[1] - p[1];
        let l = (dx * dx + dy * dy).sqrt();
        (l >= 1e-4).then_some([dx / l, dy / l])
    };
    let (Some(u0), Some(u1), Some(u2)) = (norm2(a, b), norm2(b, c), norm2(c, d)) else {
        return 0.0;
    };
    let d01 = (u0[0] * u1[0] + u0[1] * u1[1]).clamp(-1.0, 1.0);
    let d12 = (u1[0] * u2[0] + u1[1] * u2[1]).clamp(-1.0, 1.0);
    (((d01 + 1.0) * 0.5) * ((d12 + 1.0) * 0.5)).clamp(0.0, 1.0)
}

/// Stabilizes monocular 3D depth jitter on straight open fingers facing the camera without
/// flattening bent fists or foreshortened fingers pointing directly toward the lens.
pub fn dampen_collinear_finger_z(
    px: &[[f32; 2]; HAND_LANDMARK_COUNT],
    world_raw: &mut [[f32; 3]; HAND_LANDMARK_COUNT],
) {
    let palm_2d = ((px[9][0] - px[0][0]).powi(2) + (px[9][1] - px[0][1]).powi(2)).sqrt();
    if palm_2d < 12.0 {
        return;
    }
    const CHAINS: [([usize; 4], f32); 5] = [
        ([1, 2, 3, 4], 0.48),
        ([5, 6, 7, 8], 0.68),
        ([9, 10, 11, 12], 0.68),
        ([13, 14, 15, 16], 0.68),
        ([17, 18, 19, 20], 0.65),
    ];
    for (chain, min_ext) in CHAINS {
        let col = ordered_collinearity_2d(px[chain[0]], px[chain[1]], px[chain[2]], px[chain[3]]);
        let ext = ((px[chain[3]][0] - px[chain[0]][0]).powi(2)
            + (px[chain[3]][1] - px[chain[0]][1]).powi(2))
        .sqrt()
            / palm_2d;
        if col > 0.88 && ext > min_ext {
            let w = (((col - 0.88) / 0.10).clamp(0.0, 1.0)
                * ((ext - min_ext) / 0.18).clamp(0.0, 1.0))
                * 0.88;
            let z0 = world_raw[chain[0]][2];
            for &idx in &chain[1..] {
                world_raw[idx][2] = world_raw[idx][2] * (1.0 - w) + z0 * w;
            }
        }
    }
}

#[inline]
fn smooth01(t: f32) -> f32 {
    let c = t.clamp(0.0, 1.0);
    c * c * (3.0 - 2.0 * c)
}

/// Computes palm scale in pixels compensated for out-of-plane pitch/yaw tilt so rotating the hand
/// edge-on or in front of the mouth does not shrink apparent palm length and pull the hand into the face.
#[inline]
pub fn compensated_palm_scale_px(
    px: &[[f32; 2]; HAND_LANDMARK_COUNT],
    world_raw: &[[f32; 3]; HAND_LANDMARK_COUNT],
) -> f32 {
    let palm_2d = ((px[9][0] - px[0][0]).powi(2) + (px[9][1] - px[0][1]).powi(2)).sqrt();
    let v_palm = sub3(world_raw[9], world_raw[0]);
    let l3 = len3(v_palm);
    if l3 > 0.02 {
        let l2 = (v_palm[0] * v_palm[0] + v_palm[1] * v_palm[1]).sqrt();
        let cos_tilt = (l2 / l3).clamp(0.52, 1.0);
        palm_2d / cos_tilt
    } else {
        palm_2d
    }
}

/// Smoothly nudges hands forward in `+Z` when crossing in front of the face/chin/beard protrusion
/// zone or below chin height in front of the chest, without pushing ear-side waves forward.
#[inline]
pub fn anterior_body_clearance_m(wrist_xy: [f32; 2], palm_max_y: f32, head_pos: [f32; 3]) -> f32 {
    let dx = (wrist_xy[0] - head_pos[0]).abs();

    // Continuous face / chin / beard shield (zero push at ear-side |dx| >= 0.165 m).
    let face_x = smooth01(1.0 - dx / 0.165);
    let y_lo = wrist_xy[1].min(palm_max_y);
    let y_hi = wrist_xy[1].max(palm_max_y);
    let face_center_y = head_pos[1] - 0.04;
    let closest_y = face_center_y.clamp(y_lo, y_hi);
    let face_y = smooth01(1.0 - (closest_y - face_center_y).abs() / 0.16);
    let face_push = 0.12 * face_x * face_y;

    // Torso / chest shield below chin height.
    let below = smooth01((head_pos[1] - 0.10 - wrist_xy[1]) / 0.26);
    let chest_x = smooth01(1.0 - dx / 0.26);
    let chest_push = 0.12 * below * chest_x;

    face_push.max(chest_push)
}

/// Smoothly nudges hands slightly forward in `+Z` when below chin height in front of the chest
/// so relaxed hands avoid clipping into the avatar's torso.
#[inline]
pub fn chest_depth_clearance_m(wrist_xy: [f32; 2], head_pos: [f32; 3]) -> f32 {
    anterior_body_clearance_m(wrist_xy, wrist_xy[1], head_pos)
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

/// Wall-clock progressive idle palm-discovery schedule so all GPU presets share identical rates:
/// - Both hands tracked -> disabled
/// - One hand tracked -> ~10 Hz (`100 ms`)
/// - No hands tracked -> ~30 Hz (<3s) -> ~10 Hz (3-15s) -> ~5 Hz (15s+)
pub fn palm_discovery_interval(active_count: usize, idle_for: Duration) -> Option<Duration> {
    if active_count >= 2 {
        return None;
    }
    if active_count == 1 {
        return Some(Duration::from_millis(100));
    }
    if idle_for < Duration::from_secs(3) {
        return Some(Duration::from_millis(33));
    }
    if idle_for < Duration::from_secs(15) {
        return Some(Duration::from_millis(100));
    }
    Some(Duration::from_millis(200))
}

pub fn should_run_palm_discovery(
    active_count: usize,
    idle_for: Duration,
    since_last_discovery: Option<Duration>,
) -> bool {
    let Some(interval) = palm_discovery_interval(active_count, idle_for) else {
        return false;
    };
    since_last_discovery.is_none_or(|elapsed| elapsed >= interval)
}

/// Converts raw MediaPipe `hand_landmarks.onnx` handedness (`0 = Left`, `1 = Right` on unmirrored
/// frames) into an anatomical Left score in `[0, 1]` (`>= 0.5` => anatomical Left slot `0`,
/// `< 0.5` => anatomical Right slot `1`). Uses face midline only as a tie-breaker when neural
/// confidence is ambiguous so genuine cross-face reaches are never overridden.
pub fn classify_anatomical_left_score(
    raw_handedness: f32,
    wrist_px_x: f32,
    midline_and_span: Option<(f32, f32)>,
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
    score.clamp(0.0, 1.0)
}

pub struct BodyHandTracker {
    hand_det: Option<OrtSession>,
    hand_det_error: Option<String>,
    hand_det_load_failed: bool,
    hand_lm: OrtSession,
    hand_anchors: Vec<[f32; 2]>,

    h_det_box_idx: usize,
    h_det_score_idx: usize,
    h_lm_screen_idx: usize,
    h_lm_flag_idx: usize,
    h_lm_handed_idx: usize,
    h_lm_world_idx: usize,

    h_det_buf: Vec<f32>,
    h_box_buf: Vec<f32>,
    h_score_buf: Vec<f32>,
    h_in_buf: Vec<f32>,
    h_screen_buf: Vec<f32>,
    h_flag_buf: [f32; 4],
    h_handed_buf: [f32; 4],
    h_world_buf: Vec<f32>,

    /// Temporal tracking slots: `[0]` = anatomical Left, `[1]` = anatomical Right.
    hand_slots: [Option<RotatedRect>; 2],
    slot_mismatch_streak: [u8; 2],
    cached: BodyHandResult,
    cadence_div: u32,
    tick_counter: u32,
    hands_lost_since: Option<Instant>,
    last_discovery_at: Option<Instant>,
    hand_cal: HandCalibration,
    reach_scale: f32,
    depth_offset_m: f32,
}

impl BodyHandTracker {
    pub fn load_default() -> Result<Self, String> {
        let dir = models_dir().join("body");
        let hd_path = dir.join("hand_detector.onnx");
        let hl_path = dir.join("hand_landmarks.onnx");
        if !hl_path.is_file() {
            return Err("Body & Hands pack missing (hand_landmarks.onnx)".to_string());
        }

        let hand_lm = OrtSession::load(&hl_path, true, 0)?;
        let (hand_det, hand_det_error, hand_det_load_failed) = if hd_path.is_file() {
            match OrtSession::load(&hd_path, true, 0) {
                Ok(s) => (Some(s), None, false),
                Err(e) => (
                    None,
                    Some(format!(
                        "Body tracking active — palm detector unavailable ({e}). Using head-side fallback."
                    )),
                    true,
                ),
            }
        } else {
            (
                None,
                Some(
                    "Body tracking active — palm detector missing. Using head-side fallback."
                        .to_string(),
                ),
                false,
            )
        };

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
            hand_det,
            hand_det_error,
            hand_det_load_failed,
            hand_lm,
            hand_anchors: gen_ssd_anchors(HAND_DET_SIZE as u32, &[8, 16, 16, 16]),
            h_det_box_idx,
            h_det_score_idx,
            h_lm_screen_idx,
            h_lm_flag_idx,
            h_lm_handed_idx,
            h_lm_world_idx,
            h_det_buf: vec![0.0; HAND_DET_SIZE * HAND_DET_SIZE * 3],
            h_box_buf: vec![0.0; 2016 * 18 + 16],
            h_score_buf: vec![0.0; 2016 + 16],
            h_in_buf: vec![0.0; HAND_LM_SIZE * HAND_LM_SIZE * 3],
            h_screen_buf: vec![0.0; 80],
            h_flag_buf: [0.0; 4],
            h_handed_buf: [0.0; 4],
            h_world_buf: vec![0.0; 80],
            hand_slots: [None, None],
            slot_mismatch_streak: [0, 0],
            cached: BodyHandResult::default(),
            cadence_div: 2,
            tick_counter: 0,
            hands_lost_since: None,
            last_discovery_at: None,
            hand_cal: HandCalibration::default(),
            reach_scale: 1.0,
            depth_offset_m: 0.0,
        })
    }

    pub fn has_hand_detector(&self) -> bool {
        self.hand_det.is_some()
    }

    pub fn hand_detector_error(&self) -> Option<&str> {
        self.hand_det_error.as_deref()
    }

    pub fn hand_detector_load_failed(&self) -> bool {
        self.hand_det_load_failed
    }

    fn try_acquire_hand_candidates(
        &mut self,
        frame: &CapturedFrame,
        candidates: &[RotatedRect],
        face_hint: Option<FaceBodyHint>,
        min_conf: f32,
        tracked: &mut [Option<TrackedHandSample>; 2],
    ) {
        for &cand in candidates {
            let dup = tracked.iter().flatten().any(|t| {
                let dx = cand.cx - t.rect.cx;
                let dy = cand.cy - t.rect.cy;
                let thresh = 0.38 * t.rect.side.max(cand.side);
                dx * dx + dy * dy < thresh * thresh
            });
            if dup {
                continue;
            }
            let Some((sample, handedness)) = self.run_hand_landmarks(frame, cand, min_conf) else {
                continue;
            };
            let midline_and_span = face_hint.map(|h| (h.face_rect.cx, h.face_rect.side.max(64.0)));
            let anat_left_score =
                classify_anatomical_left_score(handedness, sample.px[0][0], midline_and_span);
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
                self.hands_lost_since = None;
            }
        }
    }

    pub fn set_cadence_div(&mut self, div: u32) {
        self.cadence_div = div.clamp(1, 4);
    }

    pub fn set_hand_calibration(
        &mut self,
        cal: HandCalibration,
        reach_scale: f32,
        depth_offset_m: f32,
    ) {
        self.hand_cal = cal;
        self.reach_scale = reach_scale.clamp(0.5, 2.0);
        self.depth_offset_m = depth_offset_m.clamp(-0.20, 0.25);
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
        if !is_hand_in_usable_bounds(&norm_2d) {
            return None;
        }
        dampen_collinear_finger_z(&px, &mut world_raw);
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
        let now = Instant::now();

        let fw = frame.width as f32;
        let fh = frame.height as f32;
        let mut res = BodyHandResult {
            did_infer: true,
            ..Default::default()
        };

        // ---------------------------------------------------------------------
        // A. Dedicated Palm Detection + Dual-Slot Temporal 21-Point Hand Track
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
        let idle_for = if active_count > 0 {
            self.hands_lost_since = None;
            Duration::ZERO
        } else {
            let lost_at = *self.hands_lost_since.get_or_insert(now);
            now.saturating_duration_since(lost_at)
        };
        let since_disc = self
            .last_discovery_at
            .map(|t| now.saturating_duration_since(t));
        let run_discovery = should_run_palm_discovery(active_count, idle_for, since_disc);
        if run_discovery {
            self.last_discovery_at = Some(now);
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
                    let mut candidates = Vec::with_capacity(dets.len());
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
                    self.try_acquire_hand_candidates(
                        frame,
                        &candidates,
                        face_hint,
                        0.50,
                        &mut tracked,
                    );
                }
            } else if let Some(fh_hint) = face_hint {
                let side = (fh_hint.face_rect.side * 1.45).clamp(96.0, fw.min(fh) * 0.85);
                let candidates = [
                    RotatedRect {
                        cx: fh_hint.face_rect.cx - 1.05 * fh_hint.face_rect.side,
                        cy: fh_hint.face_rect.cy,
                        side,
                        angle_rad: 0.0,
                    },
                    RotatedRect {
                        cx: fh_hint.face_rect.cx + 1.05 * fh_hint.face_rect.side,
                        cy: fh_hint.face_rect.cy,
                        side,
                        angle_rad: 0.0,
                    },
                ];
                self.try_acquire_hand_candidates(frame, &candidates, face_hint, 0.52, &mut tracked);
            }
        }

        // ---------------------------------------------------------------------
        // B. Head-Anchored Seated Scaffold, Metric 3D Hand Placement & 2-Bone IK
        // ---------------------------------------------------------------------
        if let Some(fh_hint) = face_hint {
            res.pose_valid = true;
            res.pose_2d_valid = false;
            res.pose_upper = build_seated_upper_scaffold(fh_hint.head_pos, fh_hint.head_euler_deg);
        } else if tracked[0].is_some() || tracked[1].is_some() {
            res.pose_valid = true;
            res.pose_2d_valid = false;
            res.pose_upper = build_seated_upper_scaffold([0.0, 0.16, 0.0], [0.0; 3]);
        }

        let anchor_ref = if let Some(fh_hint) = face_hint {
            let face_side = fh_hint.face_rect.side.max(64.0);
            let base_face_m = self.hand_cal.face_metric_m.clamp(0.15, 0.34);
            let reach_m_per_px = (base_face_m * self.reach_scale.clamp(0.5, 2.0)) / face_side;
            Some((
                [fh_hint.face_rect.cx, fh_hint.face_rect.cy],
                fh_hint.head_pos,
                reach_m_per_px,
                Some(face_side),
            ))
        } else {
            let fallback_scale = (0.34 * self.reach_scale.clamp(0.5, 2.0)) / (fh * 0.45).max(120.0);
            Some((
                [fw * 0.5, fh * 0.42],
                res.pose_upper[9],
                fallback_scale,
                None,
            ))
        };

        let mut best_cal_sample: Option<(bool, HandCalSample)> = None;
        for (slot_idx, opt_hand) in tracked.into_iter().enumerate() {
            let Some(hand) = opt_hand else {
                continue;
            };
            let is_left = slot_idx == 0;
            let (sh_idx, el_idx, wr_idx) = if is_left {
                (1usize, 3usize, 5usize)
            } else {
                (2usize, 4usize, 6usize)
            };

            let palm_px = ((hand.px[9][0] - hand.px[0][0]).powi(2)
                + (hand.px[9][1] - hand.px[0][1]).powi(2))
            .sqrt();

            // Measure open-palm readiness against face ROI for guided Hand Calibration.
            if let Some(fh_hint) = face_hint {
                let face_side = fh_hint.face_rect.side.max(64.0);
                let palm_cx = 0.5 * (hand.px[0][0] + hand.px[9][0]);
                let palm_cy = 0.5 * (hand.px[0][1] + hand.px[9][1]);
                let ear_dx_ratio = (palm_cx - fh_hint.face_rect.cx) / face_side;
                let ear_dy_ratio = (palm_cy - fh_hint.face_rect.cy) / face_side;
                let palm_to_face_ratio = palm_px / face_side;
                let upright = (hand.px[0][1] - hand.px[9][1]) > palm_px * 0.55;
                let palm_facing = (hand.px[5][0] - hand.px[17][0]).abs() > palm_px * 0.42;
                let finger_tips = [4usize, 8, 12, 16, 20];
                let finger_mcps = [2usize, 5, 9, 13, 17];
                let mut open_mcp_angles_rad = [0.0f32; 5];
                let p_dir = norm3_or(sub3(hand.world_raw[9], hand.world_raw[0]), [0.0, 1.0, 0.0]);
                let mut extended_count = 0usize;
                for fi in 0..5 {
                    let tip_d = ((hand.px[finger_tips[fi]][0] - hand.px[0][0]).powi(2)
                        + (hand.px[finger_tips[fi]][1] - hand.px[0][1]).powi(2))
                    .sqrt();
                    let mcp_d = ((hand.px[finger_mcps[fi]][0] - hand.px[0][0]).powi(2)
                        + (hand.px[finger_mcps[fi]][1] - hand.px[0][1]).powi(2))
                    .sqrt();
                    if tip_d > mcp_d * 1.18 {
                        extended_count += 1;
                    }
                    let base_seg = if fi == 0 {
                        sub3(hand.world_raw[2], hand.world_raw[1])
                    } else {
                        sub3(
                            hand.world_raw[finger_mcps[fi] + 1],
                            hand.world_raw[finger_mcps[fi]],
                        )
                    };
                    let seg_dir = norm3_or(base_seg, p_dir);
                    open_mcp_angles_rad[fi] = dot3(p_dir, seg_dir).clamp(-1.0, 1.0).acos();
                }
                let in_target_zone = upright
                    && palm_facing
                    && extended_count >= 4
                    && (0.42..=1.55).contains(&ear_dx_ratio.abs())
                    && (-0.85..=0.85).contains(&ear_dy_ratio);
                let sample = HandCalSample {
                    palm_to_face_ratio,
                    ear_dx_ratio,
                    ear_dy_ratio,
                    open_mcp_angles_rad,
                    in_target_zone,
                    is_anatomical_left: is_left,
                    on_image_right: ear_dx_ratio >= 0.0,
                };
                if best_cal_sample
                    .as_ref()
                    .is_none_or(|(prev_ok, _)| in_target_zone && !*prev_ok)
                {
                    best_cal_sample = Some((in_target_zone, sample));
                }
            }

            let wrist_3d = if let Some((ref_px, ref_3d, reach_m_per_px, face_side_opt)) = anchor_ref
            {
                let comp_palm_px = compensated_palm_scale_px(&hand.px, &hand.world_raw);
                let live_ratio_opt = face_side_opt.map(|fs| comp_palm_px / fs);
                let ref_ratio = self.hand_cal.palm_to_face_ratio.clamp(0.18, 0.78);
                let persp_div = live_ratio_opt
                    .map(|lr| (lr / ref_ratio).clamp(0.75, 1.45).powf(0.35))
                    .unwrap_or(1.0);
                let eff_reach = reach_m_per_px / persp_div;
                let wx = ref_3d[0] + (hand.px[0][0] - ref_px[0]) * eff_reach;
                let wy = ref_3d[1] - (hand.px[0][1] - ref_px[1]) * eff_reach;
                let knuckle_dy = [0usize, 5, 9, 13, 17]
                    .into_iter()
                    .map(|i| hand.world_raw[i][1])
                    .fold(0.0f32, f32::max);
                let palm_max_y = wy + knuckle_dy;
                let body_push = anterior_body_clearance_m([wx, wy], palm_max_y, ref_3d);
                let wz = if let Some(live_ratio) = live_ratio_opt {
                    let base_z = if self.hand_cal.calibrated { 0.08 } else { 0.11 };
                    let depth_delta = ((live_ratio / ref_ratio) - 1.0) * 0.15;
                    ref_3d[2]
                        + base_z
                        + body_push
                        + self.depth_offset_m.clamp(-0.20, 0.25)
                        + depth_delta.clamp(-0.06, 0.20)
                } else {
                    ref_3d[2]
                        + 0.12
                        + body_push
                        + self.depth_offset_m.clamp(-0.20, 0.25)
                        + ((comp_palm_px * eff_reach - 0.085) * 1.1).clamp(-0.06, 0.20)
                };
                [wx, wy, wz]
            } else {
                res.pose_upper[wr_idx]
            };

            if res.pose_valid {
                res.pose_upper[wr_idx] = wrist_3d;
                let pole = seated_armrest_pole(is_left);
                res.pose_upper[el_idx] =
                    solve_two_bone_arm_ik(res.pose_upper[sh_idx], wrist_3d, 0.27, 0.25, pole);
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

        res.hand_cal_sample = best_cal_sample.map(|(_, s)| s);
        let mut cached = res.clone();
        cached.did_infer = false;
        self.cached = cached;
        res
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kestrel_proto::math::len3;
    use std::f32::consts::FRAC_PI_2;

    #[test]
    fn upright_hand_roi_angle_is_zero_not_inverted_pi() {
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
        let elbow =
            solve_two_bone_arm_ik(shoulder, forehead_wrist, 0.27, 0.25, [0.35, -1.0, -0.18]);
        assert!((len3(sub3(elbow, shoulder)) - 0.27).abs() < 1e-4);
        assert!((len3(sub3(forehead_wrist, elbow)) - 0.25).abs() < 1e-4);
        assert!(elbow[1] < shoulder[1] + 0.20);
    }

    #[test]
    fn usable_bounds_rejects_bottom_edge_wrist_and_excess_oob() {
        let mut hand = [[0.5f32, 0.5]; HAND_LANDMARK_COUNT];
        assert!(is_hand_in_usable_bounds(&hand));

        // Wrist entering outer 5% bottom edge must be dropped immediately.
        hand[0] = [0.5, 0.96];
        assert!(!is_hand_in_usable_bounds(&hand));

        // Non-finite landmark must be rejected.
        hand[0] = [0.5, 0.5];
        hand[8] = [f32::NAN, 0.4];
        assert!(!is_hand_in_usable_bounds(&hand));

        // >6 landmarks outside frame margin must be rejected.
        hand = [[0.5, 0.5]; HAND_LANDMARK_COUNT];
        for p in hand.iter_mut().take(8).skip(1) {
            *p = [1.08, 0.5];
        }
        assert!(!is_hand_in_usable_bounds(&hand));
    }

    #[test]
    fn collinear_finger_z_dampener_flattens_open_fingers_without_affecting_bent_or_pointing() {
        let mut px = [[500.0f32, 500.0]; HAND_LANDMARK_COUNT];
        px[0] = [500.0, 620.0];
        px[9] = [500.0, 500.0]; // palm_2d = 120 px

        // Index finger straight vertical upright in 2D (extended ~1.0x palm_2d).
        px[5] = [470.0, 500.0];
        px[6] = [470.0, 460.0];
        px[7] = [470.0, 420.0];
        px[8] = [470.0, 380.0];

        // Middle finger bent sharply in 2D.
        px[10] = [500.0, 460.0];
        px[11] = [530.0, 465.0];
        px[12] = [535.0, 505.0];

        // Ring finger collinear in 2D but heavily foreshortened (pointing toward camera).
        px[13] = [530.0, 500.0];
        px[14] = [530.0, 488.0];
        px[15] = [530.0, 476.0];
        px[16] = [530.0, 464.0]; // ext = 36/120 = 0.30 < 0.68

        let mut w = [[0.0f32; 3]; HAND_LANDMARK_COUNT];
        w[5][2] = 0.0;
        w[6][2] = 0.03;
        w[7][2] = -0.04;
        w[8][2] = 0.05;
        w[10][2] = 0.03;
        w[11][2] = 0.06;
        w[12][2] = 0.08;
        w[14][2] = 0.03;
        w[15][2] = 0.06;
        w[16][2] = 0.09;

        dampen_collinear_finger_z(&px, &mut w);
        assert!(
            w[8][2].abs() < 0.01,
            "flat open index Z noise should flatten: {}",
            w[8][2]
        );
        assert!(
            (w[12][2] - 0.08).abs() < 1e-5,
            "bent middle Z must stay untouched"
        );
        assert!(
            (w[16][2] - 0.09).abs() < 1e-5,
            "foreshortened ring Z must stay untouched"
        );
    }

    #[test]
    fn chest_depth_clearance_pushes_forward_only_below_chin_near_torso() {
        let head = [0.0f32, 0.25, 0.0];
        assert_eq!(chest_depth_clearance_m([0.40, -0.10], head), 0.0);
        let ear_push = anterior_body_clearance_m([0.22, head[1]], head[1] + 0.08, head);
        assert_eq!(ear_push, 0.0);
        let push = chest_depth_clearance_m([0.0, -0.18], head);
        assert!(
            push > 0.10 && push <= 0.12,
            "expected ~0.12 m torso push, got {push}"
        );
    }

    #[test]
    fn compensated_palm_scale_stays_stable_under_45_deg_pitch_tilt() {
        let base_px = 100.0f32;
        let angle = 45.0_f32.to_radians();
        let (s, c) = angle.sin_cos();

        let mut px = [[0.0f32; 2]; HAND_LANDMARK_COUNT];
        px[0] = [300.0, 400.0];
        px[9] = [300.0, 400.0 - base_px * c];

        let mut world_raw = [[0.0f32; 3]; HAND_LANDMARK_COUNT];
        world_raw[0] = [0.0, 0.0, 0.0];
        world_raw[9] = [0.0, 0.08 * c, 0.08 * s];

        let recovered = compensated_palm_scale_px(&px, &world_raw);
        let err = (recovered - base_px).abs() / base_px;
        assert!(
            err < 0.02,
            "expected ~{base_px} px after 45 deg pitch compensation, got {recovered}"
        );
    }

    #[test]
    fn anterior_body_clearance_protects_chin_and_mouth_without_pushing_ear_waves() {
        let head = [0.0f32, 0.25, 0.0];
        let chin_push = anterior_body_clearance_m([0.0, head[1] - 0.13], head[1] - 0.03, head);
        assert!(
            chin_push > 0.10,
            "expected > 0.10 m chin/mouth clearance, got {chin_push}"
        );
        let ear_push = anterior_body_clearance_m([0.22, head[1]], head[1] + 0.09, head);
        assert_eq!(
            ear_push, 0.0,
            "ear-side wave must not be pushed forward: {ear_push}"
        );
    }

    #[test]
    fn progressive_palm_discovery_throttles_when_idle() {
        assert!(!should_run_palm_discovery(2, Duration::ZERO, None));
        assert!(!should_run_palm_discovery(
            2,
            Duration::from_secs(30),
            Some(Duration::from_secs(10))
        ));
        assert!(should_run_palm_discovery(1, Duration::ZERO, None));
        assert!(!should_run_palm_discovery(
            1,
            Duration::ZERO,
            Some(Duration::from_millis(99))
        ));
        assert!(should_run_palm_discovery(
            1,
            Duration::ZERO,
            Some(Duration::from_millis(100))
        ));
        // No hands < 3s: ~30 Hz (33 ms)
        assert!(!should_run_palm_discovery(
            0,
            Duration::from_secs(1),
            Some(Duration::from_millis(32))
        ));
        assert!(should_run_palm_discovery(
            0,
            Duration::from_secs(1),
            Some(Duration::from_millis(33))
        ));
        // No hands 3..15s: ~10 Hz (100 ms)
        assert!(!should_run_palm_discovery(
            0,
            Duration::from_secs(5),
            Some(Duration::from_millis(99))
        ));
        assert!(should_run_palm_discovery(
            0,
            Duration::from_secs(5),
            Some(Duration::from_millis(100))
        ));
        // No hands >= 15s: ~5 Hz (200 ms)
        assert!(!should_run_palm_discovery(
            0,
            Duration::from_secs(15),
            Some(Duration::from_millis(199))
        ));
        assert!(should_run_palm_discovery(
            0,
            Duration::from_secs(15),
            Some(Duration::from_millis(200))
        ));
    }

    #[test]
    fn unmirrored_right_hand_scores_as_anatomical_right_not_left() {
        let right_score = classify_anatomical_left_score(0.96, 220.0, Some((640.0, 260.0)));
        assert!(right_score < 0.1);
        let left_score = classify_anatomical_left_score(0.04, 1020.0, Some((640.0, 260.0)));
        assert!(left_score > 0.9);
        assert!(classify_anatomical_left_score(0.50, 320.0, Some((640.0, 260.0))) < 0.5);
        assert!(classify_anatomical_left_score(0.50, 960.0, Some((640.0, 260.0))) > 0.5);
        assert!(classify_anatomical_left_score(0.95, 960.0, Some((640.0, 260.0))) < 0.2);
    }
}
