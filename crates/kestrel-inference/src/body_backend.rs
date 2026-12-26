//! Optional webcam Upper-Body Pose (BlazePose full) + 21-point Left/Right Hand tracker.
//! Runs on alternating frames (30 Hz cadence) and caches landmarks for 60 Hz output frames.

use crate::model_manager::models_dir;
use crate::ort_dyn::OrtSession;
use crate::ssd_anchors::{
    decode_best_detection, gen_ssd_anchors, normalize_angle, project_crop_point,
    sample_letterbox_rgb, sample_rotated_rgb, sigmoid, RotatedRect,
};
use kestrel_capture::CapturedFrame;
use kestrel_proto::{HAND_LANDMARK_COUNT, POSE_UPPER_COUNT};
use std::f32::consts::PI;

const POSE_DET_SIZE: usize = 224;
const POSE_LM_SIZE: usize = 256;
const HAND_LM_SIZE: usize = 224;

#[derive(Clone, Default)]
pub struct BodyHandResult {
    pub pose_valid: bool,
    pub left_hand_valid: bool,
    pub right_hand_valid: bool,
    pub pose_upper: [[f32; 3]; POSE_UPPER_COUNT],
    pub left_hand: [[f32; 3]; HAND_LANDMARK_COUNT],
    pub right_hand: [[f32; 3]; HAND_LANDMARK_COUNT],
    pub pose_2d_norm: [[f32; 2]; POSE_UPPER_COUNT],
    pub left_hand_2d_norm: [[f32; 2]; HAND_LANDMARK_COUNT],
    pub right_hand_2d_norm: [[f32; 2]; HAND_LANDMARK_COUNT],
}

pub struct BodyHandTracker {
    pose_det: OrtSession,
    pose_lm: OrtSession,
    hand_lm: OrtSession,
    pose_anchors: Vec<[f32; 2]>,
    p_det_box_idx: usize,
    p_det_score_idx: usize,
    p_lm_screen_idx: usize,
    p_lm_flag_idx: usize,
    p_lm_world_idx: usize,
    h_lm_screen_idx: usize,
    h_lm_flag_idx: usize,
    h_lm_world_idx: usize,

    det_buf: Vec<f32>,
    p_box_buf: Vec<f32>,
    p_score_buf: Vec<f32>,
    p_in_buf: Vec<f32>,
    p_screen_buf: Vec<f32>,
    p_flag_buf: [f32; 4],
    p_world_buf: Vec<f32>,
    h_in_buf: Vec<f32>,
    h_screen_buf: Vec<f32>,
    h_flag_buf: [f32; 4],
    h_world_buf: Vec<f32>,

    pose_roi: Option<RotatedRect>,
    cached: BodyHandResult,
    cadence_div: u32,
    tick_counter: u32,
}

impl BodyHandTracker {
    pub fn load_default() -> Result<Self, String> {
        let dir = models_dir().join("body");
        let pd_path = dir.join("pose_detector.onnx");
        let pl_path = dir.join("pose_landmarks.onnx");
        let hl_path = dir.join("hand_landmarks.onnx");
        if !pd_path.is_file() || !pl_path.is_file() || !hl_path.is_file() {
            return Err("Body & Hands pack missing".to_string());
        }

        let pose_det = OrtSession::load(&pd_path, true, 0)?;
        let pose_lm = OrtSession::load(&pl_path, true, 0)?;
        let hand_lm = OrtSession::load(&hl_path, true, 0)?;

        let mut p_det_box_idx = 0;
        let mut p_det_score_idx = 1;
        for i in 0..pose_det.output_count() {
            let e = pose_det.output_elems(i);
            if e == 2254 * 12 {
                p_det_box_idx = i;
            } else if e == 2254 {
                p_det_score_idx = i;
            }
        }

        let mut p_lm_screen_idx = 0;
        let mut p_lm_flag_idx = 1;
        let mut p_lm_world_idx = pose_lm.output_count().saturating_sub(1);
        for i in 0..pose_lm.output_count() {
            match pose_lm.output_elems(i) {
                195 => p_lm_screen_idx = i,
                1 => p_lm_flag_idx = i,
                117 => p_lm_world_idx = i,
                _ => {}
            }
        }

        let mut h_lm_screen_idx = 0;
        let mut h_lm_flag_idx = 1;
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
                _ => {}
            }
        }

        Ok(Self {
            pose_det,
            pose_lm,
            hand_lm,
            pose_anchors: gen_ssd_anchors(POSE_DET_SIZE as u32, &[8, 16, 32, 32, 32]),
            p_det_box_idx,
            p_det_score_idx,
            p_lm_screen_idx,
            p_lm_flag_idx,
            p_lm_world_idx,
            h_lm_screen_idx,
            h_lm_flag_idx,
            h_lm_world_idx,
            det_buf: vec![0.0; POSE_DET_SIZE * POSE_DET_SIZE * 3],
            p_box_buf: vec![0.0; 2254 * 12 + 16],
            p_score_buf: vec![0.0; 2254 + 16],
            p_in_buf: vec![0.0; POSE_LM_SIZE * POSE_LM_SIZE * 3],
            p_screen_buf: vec![0.0; 256],
            p_flag_buf: [0.0; 4],
            p_world_buf: vec![0.0; 128],
            h_in_buf: vec![0.0; HAND_LM_SIZE * HAND_LM_SIZE * 3],
            h_screen_buf: vec![0.0; 80],
            h_flag_buf: [0.0; 4],
            h_world_buf: vec![0.0; 80],
            pose_roi: None,
            cached: BodyHandResult::default(),
            cadence_div: 2,
            tick_counter: 0,
        })
    }

    pub fn set_cadence_div(&mut self, div: u32) {
        self.cadence_div = div.clamp(1, 4);
    }

    pub fn update(&mut self, frame: &CapturedFrame) -> BodyHandResult {
        // Configurable GPU-budget cadence (1=60Hz, 2=30Hz, 4=15Hz).
        let run_now = self.tick_counter.is_multiple_of(self.cadence_div);
        self.tick_counter = self.tick_counter.wrapping_add(1);
        if !run_now {
            return self.cached.clone();
        }

        let fw = frame.width as f32;
        let fh = frame.height as f32;

        if self.pose_roi.is_none() {
            let pad = sample_letterbox_rgb(frame, POSE_DET_SIZE, true, &mut self.det_buf);
            let ok = self
                .pose_det
                .run_f32_pair(
                    &self.det_buf,
                    &[1, POSE_DET_SIZE as i64, POSE_DET_SIZE as i64, 3],
                    self.p_det_box_idx,
                    &mut self.p_box_buf,
                    self.p_det_score_idx,
                    &mut self.p_score_buf,
                )
                .ok();
            if let Some((nb, ns)) = ok {
                if let Some(det) = decode_best_detection(
                    &self.p_box_buf[..nb],
                    &self.p_score_buf[..ns],
                    &self.pose_anchors,
                    POSE_DET_SIZE as f32,
                    12,
                    4,
                    pad,
                    0.5,
                ) {
                    let cx = det.keypoints[0][0] * fw;
                    let cy = det.keypoints[0][1] * fh;
                    let dx = det.keypoints[1][0] * fw - cx;
                    let dy = det.keypoints[1][1] * fh - cy;
                    let rad = (dx * dx + dy * dy).sqrt().max(48.0);
                    let angle_rad = normalize_angle(PI * 0.5 - (-dy).atan2(dx));
                    self.pose_roi = Some(RotatedRect {
                        cx,
                        cy,
                        side: (rad * 2.5).clamp(120.0, fw.max(fh) * 1.4),
                        angle_rad,
                    });
                }
            }
        }

        let Some(rect) = self.pose_roi else {
            self.cached = BodyHandResult::default();
            return self.cached.clone();
        };

        sample_rotated_rgb(frame, rect, POSE_LM_SIZE, false, &mut self.p_in_buf);
        let Ok((n_scr, n_flg, n_wld)) = self.pose_lm.run_f32_triple(
            &self.p_in_buf,
            &[1, POSE_LM_SIZE as i64, POSE_LM_SIZE as i64, 3],
            self.p_lm_screen_idx,
            &mut self.p_screen_buf,
            self.p_lm_flag_idx,
            &mut self.p_flag_buf,
            self.p_lm_world_idx,
            &mut self.p_world_buf,
        ) else {
            self.pose_roi = None;
            self.cached = BodyHandResult::default();
            return self.cached.clone();
        };

        let pose_conf = if n_flg >= 1 { self.p_flag_buf[0] } else { 0.0 };
        if pose_conf < 0.45 || n_scr < 33 * 5 || n_wld < 33 * 3 {
            self.pose_roi = None;
            self.cached = BodyHandResult::default();
            return self.cached.clone();
        }

        // Convert screen landmarks to pixel coordinates.
        let inv_lm = 1.0 / POSE_LM_SIZE as f32;
        let scr_px = |i: usize| -> ([f32; 2], f32) {
            let x = self.p_screen_buf[i * 5] * inv_lm;
            let y = self.p_screen_buf[i * 5 + 1] * inv_lm;
            let vis = sigmoid(self.p_screen_buf[i * 5 + 3]);
            (project_crop_point([x, y], rect), vis)
        };

        // Rotate world landmarks by rect angle and convert to Kestrel axes (+X right, +Y up, +Z toward viewer).
        let (sa, ca) = rect.angle_rad.sin_cos();
        let wpt = |i: usize| -> [f32; 3] {
            let x = self.p_world_buf[i * 3];
            let y = self.p_world_buf[i * 3 + 1];
            let z = self.p_world_buf[i * 3 + 2];
            [x * ca - y * sa, -(x * sa + y * ca), -z]
        };

        let mut res = BodyHandResult {
            pose_valid: true,
            ..Default::default()
        };
        let l_sh = wpt(11);
        let r_sh = wpt(12);
        let l_hip = wpt(23);
        let r_hip = wpt(24);
        let neck = [
            0.5 * (l_sh[0] + r_sh[0]),
            0.5 * (l_sh[1] + r_sh[1]),
            0.5 * (l_sh[2] + r_sh[2]),
        ];
        let mid_hip = [
            0.5 * (l_hip[0] + r_hip[0]),
            0.5 * (l_hip[1] + r_hip[1]),
            0.5 * (l_hip[2] + r_hip[2]),
        ];
        let spine = [
            0.5 * (neck[0] + mid_hip[0]),
            0.5 * (neck[1] + mid_hip[1]),
            0.5 * (neck[2] + mid_hip[2]),
        ];

        res.pose_upper[0] = wpt(0);
        res.pose_upper[1] = l_sh;
        res.pose_upper[2] = r_sh;
        res.pose_upper[3] = wpt(13);
        res.pose_upper[4] = wpt(14);
        res.pose_upper[5] = wpt(15);
        res.pose_upper[6] = wpt(16);
        res.pose_upper[7] = l_hip;
        res.pose_upper[8] = r_hip;
        res.pose_upper[9] = neck;
        res.pose_upper[10] = spine;

        let to_norm = |p: [f32; 2]| [p[0] / fw.max(1.0), p[1] / fh.max(1.0)];
        let (lh_px_2d, _) = scr_px(23);
        let (rh_px_2d, _) = scr_px(24);
        let (l_sh_px_2d, _) = scr_px(11);
        let (r_sh_px_2d, _) = scr_px(12);
        let neck_2d = [
            0.5 * (l_sh_px_2d[0] + r_sh_px_2d[0]),
            0.5 * (l_sh_px_2d[1] + r_sh_px_2d[1]),
        ];
        let mid_hip_2d = [
            0.5 * (lh_px_2d[0] + rh_px_2d[0]),
            0.5 * (lh_px_2d[1] + rh_px_2d[1]),
        ];
        let spine_2d = [
            0.5 * (neck_2d[0] + mid_hip_2d[0]),
            0.5 * (neck_2d[1] + mid_hip_2d[1]),
        ];
        res.pose_2d_norm = [
            to_norm(scr_px(0).0),
            to_norm(l_sh_px_2d),
            to_norm(r_sh_px_2d),
            to_norm(scr_px(13).0),
            to_norm(scr_px(14).0),
            to_norm(scr_px(15).0),
            to_norm(scr_px(16).0),
            to_norm(lh_px_2d),
            to_norm(rh_px_2d),
            to_norm(neck_2d),
            to_norm(spine_2d),
        ];

        // Track left & right hands using BlazePose wrist + pinky/index keypoints.
        let (l_sh_px, _) = scr_px(11);
        let (r_sh_px, _) = scr_px(12);
        let sh_dx = r_sh_px[0] - l_sh_px[0];
        let sh_dy = r_sh_px[1] - l_sh_px[1];
        let shoulder_span_px = (sh_dx * sh_dx + sh_dy * sh_dy).sqrt().max(60.0);

        for (is_left, wi, pi, ii, anchor_idx) in [
            (true, 15usize, 17usize, 19usize, 5usize),
            (false, 16usize, 18usize, 20usize, 6usize),
        ] {
            let (w_px, w_vis) = scr_px(wi);
            if w_vis < 0.40 || w_px[0] < 0.0 || w_px[0] > fw || w_px[1] < 0.0 || w_px[1] > fh {
                continue;
            }
            let (p_px, _) = scr_px(pi);
            let (i_px, _) = scr_px(ii);
            let mid_x = 0.5 * (p_px[0] + i_px[0]);
            let mid_y = 0.5 * (p_px[1] + i_px[1]);
            let dx = mid_x - w_px[0];
            let dy = mid_y - w_px[1];
            let dist = (dx * dx + dy * dy).sqrt().max(12.0);
            let h_rect = RotatedRect {
                cx: w_px[0] * 0.35 + mid_x * 0.65,
                cy: w_px[1] * 0.35 + mid_y * 0.65,
                side: (dist * 3.2)
                    .max(shoulder_span_px * 0.55)
                    .clamp(72.0, fw.min(fh) * 0.9),
                angle_rad: normalize_angle(-PI * 0.5 - (-dy).atan2(dx)),
            };

            sample_rotated_rgb(frame, h_rect, HAND_LM_SIZE, false, &mut self.h_in_buf);
            let Ok((hs_n, hf_n, hw_n)) = self.hand_lm.run_f32_triple(
                &self.h_in_buf,
                &[1, HAND_LM_SIZE as i64, HAND_LM_SIZE as i64, 3],
                self.h_lm_screen_idx,
                &mut self.h_screen_buf,
                self.h_lm_flag_idx,
                &mut self.h_flag_buf,
                self.h_lm_world_idx,
                &mut self.h_world_buf,
            ) else {
                continue;
            };
            let h_conf = if hf_n >= 1 { self.h_flag_buf[0] } else { 0.0 };
            if h_conf < 0.45 || hw_n < HAND_LANDMARK_COUNT * 3 {
                continue;
            }
            let (hsa, hca) = h_rect.angle_rad.sin_cos();
            let anchor = res.pose_upper[anchor_idx];
            let w0 = [
                self.h_world_buf[0],
                self.h_world_buf[1],
                self.h_world_buf[2],
            ];
            let h_scr_scale = if hs_n >= 2
                && (self.h_screen_buf[0].abs() > 2.0 || self.h_screen_buf[1].abs() > 2.0)
            {
                1.0 / HAND_LM_SIZE as f32
            } else {
                1.0
            };
            let (dst, dst_2d) = if is_left {
                res.left_hand_valid = true;
                (&mut res.left_hand, &mut res.left_hand_2d_norm)
            } else {
                res.right_hand_valid = true;
                (&mut res.right_hand, &mut res.right_hand_2d_norm)
            };
            for j in 0..HAND_LANDMARK_COUNT {
                let lx = self.h_world_buf[j * 3] - w0[0];
                let ly = self.h_world_buf[j * 3 + 1] - w0[1];
                let lz = self.h_world_buf[j * 3 + 2] - w0[2];
                let rx = lx * hca - ly * hsa;
                let ry = -(lx * hsa + ly * hca);
                dst[j] = [anchor[0] + rx, anchor[1] + ry, anchor[2] - lz];
                if hs_n >= (j + 1) * 3 {
                    let hx = self.h_screen_buf[j * 3] * h_scr_scale;
                    let hy = self.h_screen_buf[j * 3 + 1] * h_scr_scale;
                    let hp = project_crop_point([hx, hy], h_rect);
                    dst_2d[j] = [hp[0] / fw.max(1.0), hp[1] / fh.max(1.0)];
                }
            }
        }

        // Update pose ROI from hip midpoint + shoulder distance for the next frame.
        let (lh_px, _) = scr_px(23);
        let (rh_px, _) = scr_px(24);
        let ncx = 0.5 * (lh_px[0] + rh_px[0]);
        let ncy = 0.5 * (lh_px[1] + rh_px[1]);
        let sh_cx = 0.5 * (l_sh_px[0] + r_sh_px[0]);
        let sh_cy = 0.5 * (l_sh_px[1] + r_sh_px[1]);
        let pdx = sh_cx - ncx;
        let pdy = sh_cy - ncy;
        let prad = (pdx * pdx + pdy * pdy).sqrt().max(60.0);
        let new_angle = normalize_angle(PI * 0.5 - (-pdy).atan2(pdx));
        self.pose_roi = Some(RotatedRect {
            cx: rect.cx * 0.65 + ncx * 0.35,
            cy: rect.cy * 0.65 + ncy * 0.35,
            side: (rect.side * 0.70 + (prad * 2.5) * 0.30).clamp(120.0, fw.max(fh) * 1.4),
            angle_rad: new_angle,
        });

        self.cached = res.clone();
        res
    }
}
