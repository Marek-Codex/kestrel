//! Google Apache-2.0 GNM Pro backend (`gmr_v4.onnx` 252x252 + `gnm_openxr_mapper_v4.onnx`).
//! Outputs native 68 OpenXR blendshapes (63 facial + 5 tongue channels) mapped cleanly to 52 ARKit.
//! Runs the ViT-L regressor on a dedicated background worker thread while `FastOnnxBackend` runs
//! synchronously every frame (~1.5 ms) for locked 60 FPS head pose, iris gaze, blinks, HUD, and
//! optional upper-body/hand landmarks.

use crate::fast_backend::FastOnnxBackend;
use crate::model_manager::{models_dir, redact_user_paths};
use crate::ort_dyn::OrtSession;
use crate::{GpuPreset, TrackerBackend, VisualOverlay};
use kestrel_capture::CapturedFrame;
use kestrel_proto::{
    map_arkit_to_openxr, map_openxr_to_arkit, now_ns, ArKitBlendshape as A, OPENXR_COUNT,
};
use kestrel_signal::RawTrackingSample;
use std::path::Path;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const GMR_SIZE: usize = 252;
const GMR_INPUT_LEN: usize = 3 * GMR_SIZE * GMR_SIZE;
const GNM_EXPR_COUNT: usize = 383;
const GNM_RESULT_MAX_AGE: Duration = Duration::from_millis(500);
const GNM_MAX_CONSECUTIVE_FAILURES: u32 = 3;

/// Crops a roll-aligned square RGB face ROI (`[0.0, 1.0]`, NHWC `252x252x3`) with replicate
/// border clamping matching Google's `gmr_head` `metadata.json`.
pub fn crop_face_roi_252_rgb(
    frame: &CapturedFrame,
    center_norm: [f32; 2],
    size_norm: [f32; 2],
    angle_rad: f32,
    dst_rgb: &mut [f32],
) {
    debug_assert_eq!(dst_rgb.len(), GMR_INPUT_LEN);
    let fw = frame.width as f32;
    let fh = frame.height as f32;
    let max_x = frame.width.saturating_sub(1) as i32;
    let max_y = frame.height.saturating_sub(1) as i32;
    let stride = frame.stride as usize;

    let cx = center_norm[0] * fw;
    let cy = center_norm[1] * fh;
    let side = (size_norm[0] * fw)
        .max(size_norm[1] * fh)
        .mul_add(1.15, 0.0)
        .max(64.0);
    let cos_a = angle_rad.cos();
    let sin_a = angle_rad.sin();
    let inv_size = 1.0 / GMR_SIZE as f32;

    for y in 0..GMR_SIZE {
        let ny = (y as f32 + 0.5) * inv_size - 0.5;
        let ly = ny * side;
        for x in 0..GMR_SIZE {
            let nx = (x as f32 + 0.5) * inv_size - 0.5;
            let lx = nx * side;
            let sx = (cx + lx * cos_a - ly * sin_a).round() as i32;
            let sy = (cy + lx * sin_a + ly * cos_a).round() as i32;
            let sx_c = sx.clamp(0, max_x) as usize;
            let sy_c = sy.clamp(0, max_y) as usize;
            let idx = sy_c * stride + sx_c * 4;
            let o = (y * GMR_SIZE + x) * 3;
            dst_rgb[o] = frame.bgra[idx + 2] as f32 * (1.0 / 255.0);
            dst_rgb[o + 1] = frame.bgra[idx + 1] as f32 * (1.0 / 255.0);
            dst_rgb[o + 2] = frame.bgra[idx] as f32 * (1.0 / 255.0);
        }
    }
}

struct GnmWorkerState {
    stop: bool,
    busy: bool,
    has_job: bool,
    job_buf: Vec<f32>,
    result_at: Option<Instant>,
    consecutive_failures: u32,
    latest_openxr: [f32; OPENXR_COUNT],
    last_gnm_ms: f32,
}

fn fresh_gnm_result(
    latest_openxr: &[f32; OPENXR_COUNT],
    result_at: Option<Instant>,
    now: Instant,
    max_age: Duration,
) -> Option<[f32; OPENXR_COUNT]> {
    result_at
        .filter(|t| now.saturating_duration_since(*t) <= max_age)
        .map(|_| *latest_openxr)
}

struct GnmWorker {
    shared: Arc<(Mutex<GnmWorkerState>, Condvar)>,
    handle: Option<JoinHandle<()>>,
    using_gpu: bool,
}

impl GnmWorker {
    fn spawn(mut gmr: OrtSession, mut mapper: OrtSession, expr_out_idx: usize) -> Self {
        let using_gpu = gmr.using_dml();
        let shared = Arc::new((
            Mutex::new(GnmWorkerState {
                stop: false,
                busy: false,
                has_job: false,
                job_buf: vec![0.0; GMR_INPUT_LEN],
                result_at: None,
                consecutive_failures: 0,
                latest_openxr: [0.0; OPENXR_COUNT],
                last_gnm_ms: 30.0,
            }),
            Condvar::new(),
        ));
        let shared_c = shared.clone();
        let handle = thread::Builder::new()
            .name("kestrel-gnm-vit".to_string())
            .spawn(move || {
                let mut local_in = vec![0.0f32; GMR_INPUT_LEN];
                let mut expr_buf = vec![0.0f32; 1024];
                let mut openxr_buf = vec![0.0f32; OPENXR_COUNT + 8];
                let dims = [1i64, GMR_SIZE as i64, GMR_SIZE as i64, 3];

                loop {
                    {
                        let (ref mtx, ref cv) = *shared_c;
                        let mut st = mtx.lock().unwrap();
                        while !st.stop && !st.has_job {
                            st = cv.wait(st).unwrap();
                        }
                        if st.stop {
                            return;
                        }
                        local_in.copy_from_slice(&st.job_buf);
                        st.has_job = false;
                        st.busy = true;
                    }

                    let t0 = Instant::now();
                    let ok = if let Ok(n_expr) =
                        gmr.run_f32(&local_in, &dims, expr_out_idx, &mut expr_buf)
                    {
                        let mut expr383 = [0.0f32; GNM_EXPR_COUNT];
                        let take = n_expr.min(GNM_EXPR_COUNT);
                        expr383[..take].copy_from_slice(&expr_buf[..take]);
                        if let Ok(n_ox) = mapper.run_f32(
                            &expr383,
                            &[1, GNM_EXPR_COUNT as i64],
                            0,
                            &mut openxr_buf,
                        ) {
                            let mut ox = [0.0f32; OPENXR_COUNT];
                            for i in 0..OPENXR_COUNT.min(n_ox) {
                                let v = openxr_buf[i];
                                ox[i] = if v.is_finite() {
                                    v.clamp(0.0, 1.0)
                                } else {
                                    0.0
                                };
                            }
                            Some(ox)
                        } else {
                            None
                        }
                    } else {
                        None
                    };
                    let elapsed_ms = t0.elapsed().as_secs_f32() * 1000.0;

                    let (ref mtx, _) = *shared_c;
                    let mut st = mtx.lock().unwrap();
                    if let Some(ox) = ok {
                        st.latest_openxr = ox;
                        st.result_at = Some(Instant::now());
                        st.consecutive_failures = 0;
                        st.last_gnm_ms = elapsed_ms;
                    } else {
                        st.consecutive_failures = st.consecutive_failures.saturating_add(1);
                        if st.consecutive_failures >= GNM_MAX_CONSECUTIVE_FAILURES {
                            st.result_at = None;
                        }
                    }
                    st.busy = false;
                }
            })
            .expect("spawn kestrel-gnm-vit thread");

        Self {
            shared,
            handle: Some(handle),
            using_gpu,
        }
    }

    fn try_submit(&self, crop_rgb: &[f32]) -> bool {
        let (ref mtx, ref cv) = *self.shared;
        let Ok(mut st) = mtx.try_lock() else {
            return false;
        };
        if st.busy || st.has_job {
            return false;
        }
        st.job_buf.copy_from_slice(crop_rgb);
        st.has_job = true;
        cv.notify_one();
        true
    }

    fn latest(&self) -> (Option<[f32; OPENXR_COUNT]>, f32) {
        let (ref mtx, _) = *self.shared;
        let st = mtx.lock().unwrap();
        let fresh = fresh_gnm_result(
            &st.latest_openxr,
            st.result_at,
            Instant::now(),
            GNM_RESULT_MAX_AGE,
        );
        (fresh, st.last_gnm_ms)
    }
}

impl Drop for GnmWorker {
    fn drop(&mut self) {
        {
            let (ref mtx, ref cv) = *self.shared;
            let mut st = mtx.lock().unwrap();
            st.stop = true;
            cv.notify_all();
        }
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

pub struct GnmProBackend {
    worker: GnmWorker,
    companion: Option<FastOnnxBackend>,
    using_gpu: bool,
    preset: GpuPreset,
    crop_scratch: Vec<f32>,
    last_submit: Option<Instant>,
}

impl GnmProBackend {
    pub fn load_default() -> Result<Self, String> {
        let dir = models_dir().join("gnm");
        Self::load_from_dir(&dir)
    }

    pub fn load_from_dir(dir: &Path) -> Result<Self, String> {
        let gmr_path = dir.join("gmr_v4.onnx");
        let map_path = dir.join("gnm_openxr_mapper_v4.onnx");
        if !gmr_path.is_file() || !map_path.is_file() {
            return Err(
                "GNM Pro pack not installed — click 'Download GNM Pro Pack' on the left (or run kestrel-cli download-models --gnm)"
                    .to_string(),
            );
        }
        let gmr = OrtSession::load(&gmr_path, true, 0).map_err(|e| redact_user_paths(&e))?;
        let expr_out_idx = (0..gmr.output_count())
            .find(|&i| gmr.output_elems(i) == GNM_EXPR_COUNT)
            .unwrap_or(0);
        let mapper = OrtSession::load(&map_path, false, 0).map_err(|e| redact_user_paths(&e))?;
        let companion = FastOnnxBackend::load_default().ok();
        let using_gpu = gmr.using_dml();
        let worker = GnmWorker::spawn(gmr, mapper, expr_out_idx);
        Ok(Self {
            worker,
            companion,
            using_gpu,
            preset: GpuPreset::Balanced,
            crop_scratch: vec![0.0; GMR_INPUT_LEN],
            last_submit: None,
        })
    }

    fn min_cadence_ms(&self, last_gnm_ms: f32) -> f32 {
        match self.preset {
            GpuPreset::Performance => 0.0,
            GpuPreset::Balanced => 30.0,
            GpuPreset::Economy => 62.0,
            GpuPreset::Adaptive => (last_gnm_ms * 1.15).clamp(16.0, 66.0),
        }
    }
}

impl TrackerBackend for GnmProBackend {
    fn name(&self) -> &'static str {
        if self.using_gpu && self.worker.using_gpu {
            "Kestrel GNM Pro (OpenXR 68, DirectML)"
        } else {
            "Kestrel GNM Pro (OpenXR 68, CPU)"
        }
    }

    fn using_gpu(&self) -> bool {
        self.using_gpu
    }

    fn set_body_hands_enabled(&mut self, enabled: bool) {
        if let Some(ref mut c) = self.companion {
            c.set_body_hands_enabled(enabled);
        }
    }

    fn set_gpu_preset(&mut self, preset: GpuPreset) {
        self.preset = preset;
        if let Some(ref mut c) = self.companion {
            c.set_gpu_preset(preset);
        }
    }

    fn set_hand_calibration(
        &mut self,
        cal: kestrel_signal::HandCalibration,
        reach_scale: f32,
        depth_offset_m: f32,
    ) {
        if let Some(ref mut c) = self.companion {
            c.set_hand_calibration(cal, reach_scale, depth_offset_m);
        }
    }

    fn visual_overlay(&self) -> Option<VisualOverlay> {
        self.companion.as_ref().and_then(|c| c.visual_overlay())
    }

    fn degraded_warning(&self) -> Option<&str> {
        self.companion.as_ref().and_then(|c| c.degraded_warning())
    }

    fn infer(&mut self, frame: Option<&CapturedFrame>, dt_sec: f32) -> RawTrackingSample {
        let Some(frame) = frame else {
            return RawTrackingSample {
                timestamp_ns: now_ns(),
                is_gnm_engine: true,
                ..Default::default()
            };
        };

        let t0 = Instant::now();
        let (latest_ox, last_gnm_ms) = self.worker.latest();
        let min_ms = self.min_cadence_ms(last_gnm_ms);
        let cadence_ok = self
            .last_submit
            .is_none_or(|t| t.elapsed().as_secs_f32() * 1000.0 >= min_ms);

        // Run Fast companion synchronously every frame for locked 60 FPS head, gaze, blinks & hands.
        let companion_sample = self
            .companion
            .as_mut()
            .map(|c| c.infer(Some(frame), dt_sec));
        let face_detected = companion_sample.as_ref().is_none_or(|s| s.face_valid);

        if face_detected && cadence_ok {
            let (center, size, angle) = self
                .companion
                .as_ref()
                .and_then(|c| c.visual_overlay())
                .filter(|ov| ov.has_face_2d && ov.roi_size_norm[0] > 0.02)
                .map(|ov| (ov.roi_center_norm, ov.roi_size_norm, ov.roi_angle_rad))
                .unwrap_or(([0.5, 0.45], [0.55, 0.78], 0.0));
            crop_face_roi_252_rgb(frame, center, size, angle, &mut self.crop_scratch);
            if self.worker.try_submit(&self.crop_scratch) {
                self.last_submit = Some(Instant::now());
            }
        }

        let mut sample = RawTrackingSample {
            face_valid: face_detected && (latest_ox.is_some() || companion_sample.is_some()),
            is_gnm_engine: true,
            has_native_openxr: latest_ox.is_some(),
            timestamp_ns: now_ns(),
            confidence: if latest_ox.is_some() { 0.96 } else { 0.85 },
            ..Default::default()
        };

        if let Some(ox) = latest_ox {
            sample.openxr = ox;
            sample.arkit = map_openxr_to_arkit(&ox);
        } else if let Some(ref c) = companion_sample {
            sample.arkit = c.arkit;
            sample.openxr = map_arkit_to_openxr(&c.arkit);
        }

        if let Some(c_sample) = companion_sample {
            if c_sample.face_valid {
                sample.head_pos = c_sample.head_pos;
                sample.head_euler_deg = c_sample.head_euler_deg;
                sample.left_eye_euler_deg = c_sample.left_eye_euler_deg;
                sample.right_eye_euler_deg = c_sample.right_eye_euler_deg;
                // GNM v4.0 OpenXR mapper masks the 8 eyes_look_* channels (14..=21) to 0.0.
                for bs in [
                    A::EyeLookDownLeft,
                    A::EyeLookInLeft,
                    A::EyeLookOutLeft,
                    A::EyeLookUpLeft,
                    A::EyeLookDownRight,
                    A::EyeLookInRight,
                    A::EyeLookOutRight,
                    A::EyeLookUpRight,
                ] {
                    sample.arkit[bs.index()] = c_sample.arkit[bs.index()];
                }
                let eye_ox = map_arkit_to_openxr(&c_sample.arkit);
                sample.openxr[14..=21].copy_from_slice(&eye_ox[14..=21]);
                // Keep 60 Hz blink responsiveness between ViT-L passes.
                sample.arkit[A::EyeBlinkLeft.index()] = sample.arkit[A::EyeBlinkLeft.index()]
                    .max(c_sample.arkit[A::EyeBlinkLeft.index()]);
                sample.arkit[A::EyeBlinkRight.index()] = sample.arkit[A::EyeBlinkRight.index()]
                    .max(c_sample.arkit[A::EyeBlinkRight.index()]);
            }
            if c_sample.pose_valid {
                sample.pose_valid = true;
                sample.pose_upper = c_sample.pose_upper;
            }
            if c_sample.left_hand_valid {
                sample.left_hand_valid = true;
                sample.left_hand = c_sample.left_hand;
            }
            if c_sample.right_hand_valid {
                sample.right_hand_valid = true;
                sample.right_hand = c_sample.right_hand;
            }
            sample.hand_cal = c_sample.hand_cal;
        }

        sample.inference_ms = t0.elapsed().as_secs_f32() * 1000.0;
        sample
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crop_face_roi_252_rgb_replicates_out_of_bounds_edges_cleanly() {
        let w = 16u32;
        let h = 16u32;
        let stride = (w * 4) as usize;
        let mut bgra = vec![0u8; stride * h as usize];
        for y in 0..h as usize {
            for x in 0..w as usize {
                let i = y * stride + x * 4;
                bgra[i] = 10; // B
                bgra[i + 1] = 200; // G
                bgra[i + 2] = 250; // R
                bgra[i + 3] = 255;
            }
        }
        let frame = CapturedFrame {
            width: w,
            height: h,
            stride: stride as u32,
            bgra,
            timestamp_100ns: 0,
            frame_number: 1,
        };
        let mut out = vec![0.0f32; GMR_INPUT_LEN];
        // Center near top-left edge so half the 64px ROI falls outside the frame.
        crop_face_roi_252_rgb(&frame, [0.0, 0.0], [1.0, 1.0], 0.0, &mut out);
        assert!((out[0] - (250.0 / 255.0)).abs() < 1e-5);
        assert!((out[1] - (200.0 / 255.0)).abs() < 1e-5);
        assert!((out[2] - (10.0 / 255.0)).abs() < 1e-5);
        assert!(out.iter().all(|v| v.is_finite() && *v >= 0.0 && *v <= 1.0));
    }

    #[test]
    fn stale_gnm_openxr_result_expires_after_max_age() {
        let mut ox = [0.0f32; OPENXR_COUNT];
        ox[0] = 0.75;
        let base = Instant::now();

        assert_eq!(fresh_gnm_result(&ox, None, base, GNM_RESULT_MAX_AGE), None);
        assert_eq!(
            fresh_gnm_result(
                &ox,
                Some(base),
                base + Duration::from_millis(120),
                GNM_RESULT_MAX_AGE
            ),
            Some(ox)
        );
        assert_eq!(
            fresh_gnm_result(
                &ox,
                Some(base),
                base + Duration::from_millis(500),
                GNM_RESULT_MAX_AGE
            ),
            Some(ox)
        );
        assert_eq!(
            fresh_gnm_result(
                &ox,
                Some(base),
                base + Duration::from_millis(501),
                GNM_RESULT_MAX_AGE
            ),
            None
        );
    }
}
