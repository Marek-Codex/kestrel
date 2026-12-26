//! Google Apache-2.0 GNM Pro backend (`gmr_v4.onnx` 252x252 + `gnm_openxr_mapper_v4.onnx`).
//! Outputs native 68 OpenXR blendshapes (63 facial + 5 tongue channels) mapped cleanly to 52 ARKit.
//! Automatically pairs with `FastOnnxBackend` when installed for 6DoF head pose, iris gaze, and
//! optional upper-body/hand landmarks.

use crate::fast_backend::FastOnnxBackend;
use crate::model_manager::models_dir;
use crate::ort_dyn::OrtSession;
use crate::TrackerBackend;
use crate::{GpuPreset, VisualOverlay};
use kestrel_capture::CapturedFrame;
use kestrel_proto::{
    map_arkit_to_openxr, map_openxr_to_arkit, now_ns, ArKitBlendshape as A, OPENXR_COUNT,
};
use kestrel_signal::RawTrackingSample;
use std::path::Path;
use std::time::Instant;

const GMR_SIZE: usize = 252;
const GNM_EXPR_COUNT: usize = 383;

pub struct GnmProBackend {
    gmr: OrtSession,
    mapper: OrtSession,
    expr_out_idx: usize,
    companion: Option<FastOnnxBackend>,
    using_gpu: bool,
    input_buf: Vec<f32>,
    expr_buf: Vec<f32>,
    openxr_buf: Vec<f32>,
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
            return Err(format!(
                "Missing GNM Pro ONNX models in '{}'. Place exported gmr_v4.onnx and gnm_openxr_mapper_v4.onnx (Apache 2.0, google/gnm-v4) there.",
                dir.display()
            ));
        }
        let gmr = OrtSession::load(&gmr_path, true, 0)?;
        let expr_out_idx = (0..gmr.output_count())
            .find(|&i| gmr.output_elems(i) == GNM_EXPR_COUNT)
            .unwrap_or(0);
        let mapper = OrtSession::load(&map_path, false, 0)?;
        let companion = FastOnnxBackend::load_default().ok();
        let using_gpu = gmr.using_dml();
        Ok(Self {
            gmr,
            mapper,
            expr_out_idx,
            companion,
            using_gpu,
            input_buf: vec![0.0; 3 * GMR_SIZE * GMR_SIZE],
            expr_buf: vec![0.0; 1024],
            openxr_buf: vec![0.0; OPENXR_COUNT + 8],
        })
    }

    fn preprocess_center_crop(&mut self, frame: &CapturedFrame) {
        let side = (frame.width.min(frame.height) as f32 * 0.78).max(64.0);
        let x0 = frame.width as f32 * 0.5 - side * 0.5;
        let y0 = frame.height as f32 * 0.45 - side * 0.5;
        let step = side / GMR_SIZE as f32;
        for y in 0..GMR_SIZE {
            let sy = ((y0 + y as f32 * step) as i32).clamp(0, frame.height as i32 - 1) as usize;
            let row_off = sy * frame.stride as usize;
            for x in 0..GMR_SIZE {
                let sx = ((x0 + x as f32 * step) as i32).clamp(0, frame.width as i32 - 1) as usize;
                let idx = row_off + sx * 4;
                let o = (y * GMR_SIZE + x) * 3;
                self.input_buf[o] = frame.bgra[idx + 2] as f32 / 255.0;
                self.input_buf[o + 1] = frame.bgra[idx + 1] as f32 / 255.0;
                self.input_buf[o + 2] = frame.bgra[idx] as f32 / 255.0;
            }
        }
    }
}

impl TrackerBackend for GnmProBackend {
    fn name(&self) -> &'static str {
        if self.using_gpu {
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
        if let Some(ref mut c) = self.companion {
            c.set_gpu_preset(preset);
        }
    }

    fn visual_overlay(&self) -> Option<VisualOverlay> {
        self.companion.as_ref().and_then(|c| c.visual_overlay())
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
        self.preprocess_center_crop(frame);
        let dims = [1i64, GMR_SIZE as i64, GMR_SIZE as i64, 3];
        let Ok(n_expr) = self.gmr.run_f32(
            &self.input_buf,
            &dims,
            self.expr_out_idx,
            &mut self.expr_buf,
        ) else {
            return RawTrackingSample {
                timestamp_ns: now_ns(),
                is_gnm_engine: true,
                inference_ms: t0.elapsed().as_secs_f32() * 1000.0,
                ..Default::default()
            };
        };

        let expr_slice = &self.expr_buf[..n_expr.min(GNM_EXPR_COUNT)];
        let mut expr383 = [0.0f32; GNM_EXPR_COUNT];
        expr383[..expr_slice.len()].copy_from_slice(expr_slice);

        let mut sample = RawTrackingSample {
            face_valid: true,
            is_gnm_engine: true,
            has_native_openxr: true,
            timestamp_ns: now_ns(),
            confidence: 0.96,
            ..Default::default()
        };

        if let Ok(n_ox) = self.mapper.run_f32(
            &expr383,
            &[1, GNM_EXPR_COUNT as i64],
            0,
            &mut self.openxr_buf,
        ) {
            for i in 0..OPENXR_COUNT.min(n_ox) {
                sample.openxr[i] = self.openxr_buf[i].clamp(0.0, 1.0);
            }
            sample.arkit = map_openxr_to_arkit(&sample.openxr);
        }

        // Hybrid pose: pull 6DoF head, eye gaze, and optional hands/pose from companion Fast engine.
        if let Some(ref mut comp) = self.companion {
            let c_sample = comp.infer(Some(frame), dt_sec);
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
        }

        sample.inference_ms = t0.elapsed().as_secs_f32() * 1000.0;
        sample
    }
}
