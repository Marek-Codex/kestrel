//! Clean-room MediaPipe SSD anchor generator, weighted NMS decoder, letterbox,
//! and rotated-ROI bilinear affine crop / projection helpers.

use kestrel_capture::CapturedFrame;
use std::f32::consts::PI;

#[derive(Debug, Clone, Copy)]
pub struct RotatedRect {
    /// Center X in source image pixels.
    pub cx: f32,
    /// Center Y in source image pixels.
    pub cy: f32,
    /// Square crop side length in source image pixels.
    pub side: f32,
    /// Rotation angle in radians (CCW-positive in Y-down image coords: `R(a) = [[c,-s],[s,c]]`).
    pub angle_rad: f32,
}

#[derive(Debug, Clone, Copy)]
pub struct SsdDetection {
    pub score: f32,
    /// Normalized unletterboxed box `[x, y, w, h]`.
    pub box_norm: [f32; 4],
    /// Up to 7 normalized unletterboxed keypoints `[x, y]`.
    pub keypoints: [[f32; 2]; 7],
}

#[inline]
pub fn normalize_angle(a: f32) -> f32 {
    a - 2.0 * PI * ((a + PI) / (2.0 * PI)).floor()
}

#[inline]
pub fn sigmoid(x: f32) -> f32 {
    let c = x.clamp(-40.0, 40.0);
    1.0 / (1.0 + (-c).exp())
}

/// Generates MediaPipe `SsdAnchorsCalculator` centers (aspect_ratio = 1.0).
pub fn gen_ssd_anchors(input_size: u32, strides: &[u32]) -> Vec<[f32; 2]> {
    let min_scale = 0.148_437_5_f32;
    let max_scale = 0.75_f32;
    let anchor_offset = 0.5_f32;
    let n = strides.len();

    let scale_for = |i: usize| -> f32 {
        if n <= 1 {
            (min_scale + max_scale) * 0.5
        } else {
            min_scale + (max_scale - min_scale) * (i as f32) / ((n - 1) as f32)
        }
    };

    let mut anchors = Vec::new();
    let mut layer = 0;
    while layer < n {
        let mut last = layer;
        let mut scales = Vec::new();
        while last < n && strides[last] == strides[layer] {
            let s = scale_for(last);
            scales.push(s);
            let nxt = if last + 1 == n {
                1.0
            } else {
                scale_for(last + 1)
            };
            scales.push((s * nxt).sqrt());
            last += 1;
        }
        let stride = strides[layer] as f32;
        let fm = (input_size as f32 / stride).ceil() as usize;
        let fm_f = fm as f32;
        for y in 0..fm {
            for x in 0..fm {
                let ax = (x as f32 + anchor_offset) / fm_f;
                let ay = (y as f32 + anchor_offset) / fm_f;
                for _ in &scales {
                    anchors.push([ax, ay]);
                }
            }
        }
        layer = last;
    }
    anchors
}

/// Samples a centered keep-aspect letterboxed RGB NHWC buffer (`BORDER_ZERO`).
/// Returns `(pad_x, pad_y, fx, fy)` for `unletterbox_pt`.
pub fn sample_letterbox_rgb(
    frame: &CapturedFrame,
    out_size: usize,
    range_neg1_to_1: bool,
    dst: &mut [f32],
) -> (f32, f32, f32, f32) {
    let fw = frame.width as f32;
    let fh = frame.height as f32;
    let os = out_size as f32;
    let scale = os / fw.max(fh);
    let ox = (os - fw * scale) * 0.5;
    let oy = (os - fh * scale) * 0.5;
    let inv_s = 1.0 / scale.max(1e-6);
    let stride = frame.stride as usize;
    let w_i = frame.width as i32;
    let h_i = frame.height as i32;

    for v in 0..out_size {
        let sy_f = (v as f32 + 0.5 - oy) * inv_s - 0.5;
        let sy = sy_f.round() as i32;
        for u in 0..out_size {
            let sx_f = (u as f32 + 0.5 - ox) * inv_s - 0.5;
            let sx = sx_f.round() as i32;
            let o = (v * out_size + u) * 3;
            if sx < 0 || sy < 0 || sx >= w_i || sy >= h_i {
                let z = if range_neg1_to_1 { -1.0 } else { 0.0 };
                dst[o] = z;
                dst[o + 1] = z;
                dst[o + 2] = z;
            } else {
                let idx = (sy as usize) * stride + (sx as usize) * 4;
                let mut b = frame.bgra[idx] as f32 / 255.0;
                let mut g = frame.bgra[idx + 1] as f32 / 255.0;
                let mut r = frame.bgra[idx + 2] as f32 / 255.0;
                if range_neg1_to_1 {
                    r = r * 2.0 - 1.0;
                    g = g * 2.0 - 1.0;
                    b = b * 2.0 - 1.0;
                }
                dst[o] = r;
                dst[o + 1] = g;
                dst[o + 2] = b;
            }
        }
    }
    (ox / os, oy / os, (fw * scale) / os, (fh * scale) / os)
}

#[inline]
fn sample_bilinear_rgb01(frame: &CapturedFrame, sx: f32, sy: f32) -> [f32; 3] {
    let w = frame.width as i32;
    let h = frame.height as i32;
    if sx < -0.5 || sy < -0.5 || sx > (w as f32 - 0.5) || sy > (h as f32 - 0.5) {
        return [0.0, 0.0, 0.0];
    }
    let sx = sx.clamp(0.0, (w - 1) as f32);
    let sy = sy.clamp(0.0, (h - 1) as f32);
    let x0 = sx.floor() as i32;
    let y0 = sy.floor() as i32;
    let x1 = (x0 + 1).min(w - 1);
    let y1 = (y0 + 1).min(h - 1);
    let fx = sx - x0 as f32;
    let fy = sy - y0 as f32;

    let stride = frame.stride as usize;
    let load = |x: i32, y: i32| -> [f32; 3] {
        let i = (y as usize) * stride + (x as usize) * 4;
        [
            frame.bgra[i + 2] as f32,
            frame.bgra[i + 1] as f32,
            frame.bgra[i] as f32,
        ]
    };
    let p00 = load(x0, y0);
    let p10 = load(x1, y0);
    let p01 = load(x0, y1);
    let p11 = load(x1, y1);

    let inv255 = 1.0 / 255.0;
    let mut out = [0.0f32; 3];
    for c in 0..3 {
        let top = p00[c] + (p10[c] - p00[c]) * fx;
        let bot = p01[c] + (p11[c] - p01[c]) * fx;
        out[c] = (top + (bot - top) * fy) * inv255;
    }
    out
}

/// Samples a rotated square crop into `dst` (RGB in `[0, 1]`, bilinear, `BORDER_ZERO`).
pub fn sample_rotated_rgb(
    frame: &CapturedFrame,
    rect: RotatedRect,
    out_size: usize,
    is_nchw: bool,
    dst: &mut [f32],
) {
    let (sa, ca) = rect.angle_rad.sin_cos();
    let os = out_size as f32;
    let scale = rect.side / os;
    let half = os * 0.5;
    let plane = out_size * out_size;

    for v in 0..out_size {
        let dy = (v as f32 + 0.5 - half) * scale;
        for u in 0..out_size {
            let dx = (u as f32 + 0.5 - half) * scale;
            let sx = rect.cx + dx * ca - dy * sa;
            let sy = rect.cy + dx * sa + dy * ca;
            let rgb = sample_bilinear_rgb01(frame, sx, sy);
            if is_nchw {
                let o = v * out_size + u;
                dst[o] = rgb[0];
                dst[plane + o] = rgb[1];
                dst[plane * 2 + o] = rgb[2];
            } else {
                let o = (v * out_size + u) * 3;
                dst[o] = rgb[0];
                dst[o + 1] = rgb[1];
                dst[o + 2] = rgb[2];
            }
        }
    }
}

/// Projects normalized `[0..1]` crop coordinates back to full-image pixel coordinates.
#[inline]
pub fn project_crop_point(norm_xy: [f32; 2], rect: RotatedRect) -> [f32; 2] {
    let dx = (norm_xy[0] - 0.5) * rect.side;
    let dy = (norm_xy[1] - 0.5) * rect.side;
    let (sa, ca) = rect.angle_rad.sin_cos();
    [rect.cx + dx * ca - dy * sa, rect.cy + dx * sa + dy * ca]
}

fn iou(a: [f32; 4], b: [f32; 4]) -> f32 {
    let x1 = a[0].max(b[0]);
    let y1 = a[1].max(b[1]);
    let x2 = (a[0] + a[2]).min(b[0] + b[2]);
    let y2 = (a[1] + a[3]).min(b[1] + b[3]);
    let inter = (x2 - x1).max(0.0) * (y2 - y1).max(0.0);
    let union = a[2] * a[3] + b[2] * b[3] - inter;
    if union > 0.0 {
        inter / union
    } else {
        0.0
    }
}

/// Decodes up to `max_detections` SSD boxes/scores with MediaPipe weighted NMS and unletterboxes
/// into `[0..1]` frame coords.
#[allow(clippy::too_many_arguments)]
pub fn decode_top_detections(
    raw_boxes: &[f32],
    raw_scores: &[f32],
    anchors: &[[f32; 2]],
    input_size: f32,
    box_stride: usize,
    num_kps: usize,
    pad: (f32, f32, f32, f32),
    min_score: f32,
    max_detections: usize,
    iou_thresh: f32,
) -> Vec<SsdDetection> {
    let n = anchors
        .len()
        .min(raw_scores.len())
        .min(raw_boxes.len() / box_stride);
    let mut cands: Vec<SsdDetection> = Vec::new();
    let (pad_x, pad_y, fx, fy) = pad;
    let unlb =
        |x: f32, y: f32| -> [f32; 2] { [(x - pad_x) / fx.max(1e-4), (y - pad_y) / fy.max(1e-4)] };

    for (i, anc) in anchors.iter().enumerate().take(n) {
        let score = sigmoid(raw_scores[i]);
        if score < min_score {
            continue;
        }
        let b = &raw_boxes[i * box_stride..(i + 1) * box_stride];
        let cx = b[0] / input_size + anc[0];
        let cy = b[1] / input_size + anc[1];
        let w = b[2] / input_size;
        let h = b[3] / input_size;
        let p0 = unlb(cx - w * 0.5, cy - h * 0.5);
        let p1 = unlb(cx + w * 0.5, cy + h * 0.5);
        let mut keypoints = [[0.0f32; 2]; 7];
        let kmax = num_kps.min(7);
        for (k, kp_slot) in keypoints.iter_mut().enumerate().take(kmax) {
            let kx = b[4 + k * 2] / input_size + anc[0];
            let ky = b[4 + k * 2 + 1] / input_size + anc[1];
            *kp_slot = unlb(kx, ky);
        }
        cands.push(SsdDetection {
            score,
            box_norm: [p0[0], p0[1], p1[0] - p0[0], p1[1] - p0[1]],
            keypoints,
        });
    }

    if cands.is_empty() || max_detections == 0 {
        return Vec::new();
    }

    cands.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });

    let mut remaining = cands;
    let mut out = Vec::with_capacity(max_detections);
    while !remaining.is_empty() && out.len() < max_detections {
        let best = remaining[0];
        let mut total_w = 0.0f32;
        let mut box_sum = [0.0f32; 4];
        let mut kp_sum = [[0.0f32; 2]; 7];
        for c in &remaining {
            if iou(c.box_norm, best.box_norm) > iou_thresh {
                total_w += c.score;
                for j in 0..4 {
                    box_sum[j] += c.score * c.box_norm[j];
                }
                for k in 0..7 {
                    kp_sum[k][0] += c.score * c.keypoints[k][0];
                    kp_sum[k][1] += c.score * c.keypoints[k][1];
                }
            }
        }
        if total_w <= 1e-6 {
            out.push(best);
        } else {
            for v in &mut box_sum {
                *v /= total_w;
            }
            for kp in &mut kp_sum {
                kp[0] /= total_w;
                kp[1] /= total_w;
            }
            out.push(SsdDetection {
                score: best.score,
                box_norm: box_sum,
                keypoints: kp_sum,
            });
        }
        remaining.retain(|c| iou(c.box_norm, best.box_norm) <= iou_thresh);
    }
    out
}

/// Decodes the highest-scoring SSD detection with MediaPipe weighted NMS.
#[allow(clippy::too_many_arguments)]
pub fn decode_best_detection(
    raw_boxes: &[f32],
    raw_scores: &[f32],
    anchors: &[[f32; 2]],
    input_size: f32,
    box_stride: usize,
    num_kps: usize,
    pad: (f32, f32, f32, f32),
    min_score: f32,
) -> Option<SsdDetection> {
    decode_top_detections(
        raw_boxes, raw_scores, anchors, input_size, box_stride, num_kps, pad, min_score, 1, 0.30,
    )
    .into_iter()
    .next()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ssd_anchor_counts_match_mediapipe_face_pose_and_palm() {
        let face_anc = gen_ssd_anchors(128, &[8, 16, 16, 16]);
        assert_eq!(face_anc.len(), 896);
        let pose_anc = gen_ssd_anchors(224, &[8, 16, 32, 32, 32]);
        assert_eq!(pose_anc.len(), 2254);
        let palm_anc = gen_ssd_anchors(192, &[8, 16, 16, 16]);
        assert_eq!(palm_anc.len(), 2016);
    }

    #[test]
    fn decode_top_detections_separates_two_non_overlapping_palms() {
        let anchors = [[0.25f32, 0.5], [0.255, 0.5], [0.75, 0.5]];
        let mut raw_boxes = vec![0.0f32; 3 * 18];
        // Box 0 (left palm) + overlapping neighbor
        raw_boxes[2] = 40.0;
        raw_boxes[3] = 40.0;
        raw_boxes[18 + 2] = 40.0;
        raw_boxes[18 + 3] = 40.0;
        // Box 2 (right palm)
        raw_boxes[36 + 2] = 40.0;
        raw_boxes[36 + 3] = 40.0;
        raw_boxes[36 + 4 + 12] = 10.0; // kp[6] X
        let raw_scores = [2.5f32, 1.8, 2.0];
        let dets = decode_top_detections(
            &raw_boxes,
            &raw_scores,
            &anchors,
            192.0,
            18,
            7,
            (0.0, 0.0, 1.0, 1.0),
            0.5,
            2,
            0.30,
        );
        assert_eq!(dets.len(), 2);
        assert!(dets[0].box_norm[0] < 0.3);
        assert!(dets[1].box_norm[0] > 0.6);
        assert!((dets[1].keypoints[6][0] - (0.75 + 10.0 / 192.0)).abs() < 1e-4);
    }

    #[test]
    fn rotated_projection_round_trip() {
        let rect = RotatedRect {
            cx: 320.0,
            cy: 240.0,
            side: 200.0,
            angle_rad: 0.45,
        };
        let p_center = project_crop_point([0.5, 0.5], rect);
        assert!((p_center[0] - 320.0).abs() < 1e-4);
        assert!((p_center[1] - 240.0).abs() < 1e-4);

        let p_right = project_crop_point([1.0, 0.5], rect);
        let dx = p_right[0] - rect.cx;
        let dy = p_right[1] - rect.cy;
        assert!(((dx * dx + dy * dy).sqrt() - 100.0).abs() < 1e-3);
        assert!((dy.atan2(dx) - rect.angle_rad).abs() < 1e-4);
    }
}
