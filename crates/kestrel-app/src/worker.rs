//! Dedicated real-time tracking, signal conditioning, calibration, and output publishing worker.

use crate::launch::resolve_unique_exact_camera_by_name;
use kestrel_capture::{
    AudioVoiceProfile, CameraCapture, CapturedFrame, LaminarPassthrough, WasapiMicAnalyzer,
};
use kestrel_inference::{
    redact_user_paths, EngineKind, FastOnnxBackend, GnmProBackend, GpuPreset, SyntheticBackend,
    TrackerBackend, VisualOverlay,
};
use kestrel_net::{
    IFacialMocapSender, RigSolveOptions, VmcBlendMode, VmcSender, VrchatOscSender, VtsClient,
    WarudoSender,
};
use kestrel_proto::{now_ns, KestrelFrame, SharedPublisher};
use kestrel_signal::{
    AudioLipSample, CalibrationProfile, CalibrationWizard, PhoneticCalibration, PhoneticStep,
    RawTrackingSample, SignalConfig, SignalProcessor,
};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

/// Safe inert backend used when Fast/GNM fails to load — never spoofs live motion with demo data.
struct DisabledBackend {
    label: &'static str,
}

impl TrackerBackend for DisabledBackend {
    fn name(&self) -> &'static str {
        self.label
    }

    fn using_gpu(&self) -> bool {
        false
    }

    fn infer(&mut self, _frame: Option<&CapturedFrame>, _dt_sec: f32) -> RawTrackingSample {
        RawTrackingSample {
            face_valid: false,
            timestamp_ns: now_ns(),
            ..Default::default()
        }
    }
}

/// Per-output health code: `0 = off, 1 = healthy, 2 = connecting, 3 = error`.
#[derive(Clone, Copy, Debug, Default)]
pub struct OutputHealth {
    pub shm: u8,
    pub warudo: u8,
    pub ifacial: u8,
    pub vmc: u8,
    pub vts: u8,
    pub vrchat: u8,
    pub laminar: u8,
    pub net_error_count: u64,
}

#[derive(Clone)]
pub struct SharedControl {
    /// `None` = Synthetic Demo Rig, `Some(index)` = Media Foundation camera index.
    pub selected_camera: Option<usize>,
    pub selected_camera_sym: Option<String>,
    pub selected_camera_name: Option<String>,
    pub engine: EngineKind,
    pub gpu_preset: GpuPreset,
    pub body_hands_enabled: bool,
    pub preview_enabled: bool,
    pub ui_visible: bool,
    pub profile_slot: usize,
    pub signal_cfg: SignalConfig,
    pub out_shm: bool,
    pub out_warudo: bool,
    pub out_ifacial: bool,
    pub out_vmc: bool,
    pub out_vts: bool,
    pub out_vrchat: bool,
    pub out_laminar: bool,
    pub warudo_addr: String,
    pub ifacial_addr: String,
    pub vmc_addr: String,
    pub vts_ws_url: String,
    pub vrchat_addr: String,
    pub recenter_req: bool,
    pub calibrate_req: bool,
    pub calibrate_phonetics_req: bool,
    pub phonetic_trigger_req: bool,
    pub phonetic_skip_req: bool,
    pub calibrate_hands_req: bool,
    pub hand_trigger_req: bool,
    pub cancel_cal_req: bool,
    pub reset_cal_req: bool,
    pub cfg_seq: u64,
    pub reload_seq: u64,
    pub backend_reload_seq: u64,
}

#[derive(Clone)]
pub struct SharedSnapshot {
    pub frame: KestrelFrame,
    pub overlay: Option<VisualOverlay>,
    pub backend_name: String,
    pub using_gpu: bool,
    pub camera_info: String,
    pub engine_error: Option<String>,
    pub cal_active: bool,
    pub cal_phonetics_active: bool,
    pub cal_phonetics_recording: bool,
    pub cal_phonetic_sound: String,
    pub cal_hands_active: bool,
    pub cal_hands_recording: bool,
    pub cal_hands_ready: bool,
    pub cal_hands_on_image_right: bool,
    pub cal_prompt: String,
    pub cal_progress: f32,
    pub face_calibrated: bool,
    pub phonetics_calibrated: bool,
    pub hands_calibrated: bool,
    pub status_note: String,
    pub backend_degraded: bool,
    pub mic_rms: f32,
    pub mic_speaking: bool,
    pub health: OutputHealth,
    pub latest_cam: Option<Arc<CapturedFrame>>,
}

impl Default for SharedSnapshot {
    fn default() -> Self {
        Self {
            frame: KestrelFrame::default(),
            overlay: None,
            backend_name: "Synthetic Demo Rig".to_string(),
            using_gpu: false,
            camera_info: "Synthetic Demo Rig".to_string(),
            engine_error: None,
            cal_active: false,
            cal_phonetics_active: false,
            cal_phonetics_recording: false,
            cal_phonetic_sound: String::new(),
            cal_hands_active: false,
            cal_hands_recording: false,
            cal_hands_ready: false,
            cal_hands_on_image_right: false,
            cal_prompt: String::new(),
            cal_progress: 0.0,
            face_calibrated: false,
            phonetics_calibrated: false,
            hands_calibrated: false,
            status_note: String::new(),
            backend_degraded: false,
            mic_rms: 0.0,
            mic_speaking: false,
            health: OutputHealth::default(),
            latest_cam: None,
        }
    }
}

pub struct WorkerHandle {
    pub stop: Arc<AtomicBool>,
    pub control: Arc<Mutex<SharedControl>>,
    pub snapshot: Arc<Mutex<SharedSnapshot>>,
    thread: Option<JoinHandle<()>>,
}

impl WorkerHandle {
    pub fn spawn(initial_ctrl: SharedControl, initial_cal: CalibrationProfile) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let cfg = initial_ctrl.signal_cfg.clone();
        let control = Arc::new(Mutex::new(initial_ctrl));
        let snapshot = Arc::new(Mutex::new(SharedSnapshot::default()));

        let stop_c = stop.clone();
        let ctrl_c = control.clone();
        let snap_c = snapshot.clone();

        let thread = thread::Builder::new()
            .name("kestrel-tracker".to_string())
            .spawn(move || {
                run_worker(stop_c, ctrl_c, snap_c, cfg, initial_cal);
            })
            .expect("spawn kestrel-tracker thread");

        Self {
            stop,
            control,
            snapshot,
            thread: Some(thread),
        }
    }

    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(h) = self.thread.take() {
            let _ = h.join();
        }
    }
}

impl Drop for WorkerHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

fn build_backend(
    kind: EngineKind,
    body_hands: bool,
    preset: GpuPreset,
) -> (Box<dyn TrackerBackend>, Option<String>) {
    let (mut b, err): (Box<dyn TrackerBackend>, Option<String>) = match kind {
        EngineKind::Synthetic => (Box::new(SyntheticBackend::new()), None),
        EngineKind::FastOnnx => match FastOnnxBackend::load_default() {
            Ok(b) => (Box::new(b), None),
            Err(e) => (
                Box::new(DisabledBackend {
                    label: "Fast ONNX (Unavailable)",
                }),
                Some(format!("Fast ONNX unavailable: {e}")),
            ),
        },
        EngineKind::GnmPro => match GnmProBackend::load_default() {
            Ok(b) => (Box::new(b), None),
            Err(e) => (
                Box::new(DisabledBackend {
                    label: "GNM Pro (Unavailable)",
                }),
                Some(format!("GNM Pro unavailable: {e}")),
            ),
        },
    };
    b.set_body_hands_enabled(body_hands);
    b.set_gpu_preset(preset);
    (b, err)
}

fn voice_profile_from_phonetics(ph: &PhoneticCalibration) -> AudioVoiceProfile {
    AudioVoiceProfile {
        calibrated: ph.audio_calibrated,
        silence_calibrated: ph.silence_calibrated,
        silence_rms_ref: ph.silence_rms_ref,
        voice_rms_ref: ph.voice_rms_ref,
        ah_f1_ref: ph.ah_f1_ref,
        ee_f2_f1_ratio: ph.ee_f2_f1_ratio,
        oo_f1_frac: ph.oo_f1_frac,
        sss_sib_frac: ph.sss_sib_frac,
    }
}

fn run_worker(
    stop: Arc<AtomicBool>,
    control: Arc<Mutex<SharedControl>>,
    snapshot: Arc<Mutex<SharedSnapshot>>,
    initial_cfg: SignalConfig,
    initial_cal: CalibrationProfile,
) {
    let mut sig = SignalProcessor::new(initial_cfg, initial_cal);
    let mut wiz = CalibrationWizard::new();
    let mut backend: Box<dyn TrackerBackend> = Box::new(SyntheticBackend::new());
    let mut camera: Option<CameraCapture> = None;
    let mut last_cam_frame: Option<Arc<CapturedFrame>> = None;
    let mut laminar: Option<LaminarPassthrough> = None;
    let mut vts_client: Option<VtsClient> = None;
    let mut vts_bound_url = String::new();
    let mut mic: Option<WasapiMicAnalyzer> = None;

    let shm = SharedPublisher::create(None).ok();
    let mut warudo_addr = String::new();
    let mut warudo: Option<WarudoSender> = None;
    let mut ifacial_addr = String::new();
    let mut ifacial: Option<IFacialMocapSender> = None;
    let mut vmc_addr = String::new();
    let mut vmc: Option<VmcSender> = None;
    let mut vrchat_addr = String::new();
    let mut vrchat: Option<VrchatOscSender> = None;

    let mut applied_seq = 0u64;
    let mut applied_backend_seq = 0u64;
    let mut applied_cfg_seq = 0u64;
    let mut last_cam_sel: Option<usize> = None;
    let mut last_cam_sym: Option<String> = None;
    let mut last_cam_name: Option<String> = None;
    let mut last_engine = EngineKind::Synthetic;
    let mut last_body = false;
    let mut last_preset = GpuPreset::Balanced;
    let mut last_slot = 0usize;
    let mut engine_error: Option<String> = None;
    let mut last_degraded_warn: Option<String> = None;
    let mut status_note = String::new();
    let mut last_raw_status = String::new();
    let mut cached_redacted_status = String::new();
    let mut last_raw_err: Option<String> = None;
    let mut cached_redacted_err: Option<String> = None;
    let mut cam_info = "Synthetic Demo Rig".to_string();
    let mut last_tick = Instant::now();
    let mut next_synth_deadline = Instant::now();
    let mut last_cam_emit = Instant::now();
    let mut last_idle_emit = Instant::now();
    let mut last_reconnect_try = Instant::now() - Duration::from_secs(5);
    let mut was_privacy = false;
    let mut net_error_count = 0u64;

    while !stop.load(Ordering::Acquire) {
        let ctrl = {
            let mut g = control.lock().unwrap();
            let c = g.clone();
            g.recenter_req = false;
            g.calibrate_req = false;
            g.calibrate_phonetics_req = false;
            g.phonetic_trigger_req = false;
            g.phonetic_skip_req = false;
            g.calibrate_hands_req = false;
            g.hand_trigger_req = false;
            g.cancel_cal_req = false;
            g.reset_cal_req = false;
            c
        };

        let sync_rig_options = |backend: &mut Box<dyn TrackerBackend>,
                                vmc: &mut Option<VmcSender>,
                                warudo: &mut Option<WarudoSender>,
                                cal: &CalibrationProfile,
                                cfg: &SignalConfig| {
            backend.set_hand_calibration(cal.hands, cfg.hand_reach_scale, cfg.hand_depth_offset_m);
            if let Some(ref mut v) = vmc {
                v.set_rig_options(RigSolveOptions {
                    spine_lean_scale: cfg.torso_lean_scale,
                    finger_curl_gain: cfg.finger_curl_gain,
                    open_mcp_bias_rad: cal.hands.open_mcp_bias_rad,
                });
            }
            if let Some(ref mut w) = warudo {
                w.set_rig_options(RigSolveOptions {
                    spine_lean_scale: 0.45,
                    finger_curl_gain: cfg.finger_curl_gain,
                    open_mcp_bias_rad: cal.hands.open_mcp_bias_rad,
                });
            }
        };

        if ctrl.cfg_seq != applied_cfg_seq {
            applied_cfg_seq = ctrl.cfg_seq;
            sig.set_config(ctrl.signal_cfg.clone());
            sync_rig_options(
                &mut backend,
                &mut vmc,
                &mut warudo,
                sig.calibration(),
                &ctrl.signal_cfg,
            );
        }

        if ctrl.profile_slot != last_slot {
            last_slot = ctrl.profile_slot;
            wiz.cancel();
            let loaded = CalibrationProfile::load_slot(last_slot);
            if let Some(ref m) = mic {
                m.set_voice_profile(voice_profile_from_phonetics(&loaded.phonetics));
            }
            sig.set_calibration(loaded.clone());
            sync_rig_options(
                &mut backend,
                &mut vmc,
                &mut warudo,
                &loaded,
                &ctrl.signal_cfg,
            );
            status_note = format!("Loaded calibration slot P{}", last_slot + 1);
        }

        if ctrl.recenter_req {
            sig.recenter_now();
            status_note = "Recentered neutral head pose".to_string();
        }
        if ctrl.reset_cal_req {
            wiz.cancel();
            let fresh = CalibrationProfile::reset_slot(ctrl.profile_slot);
            if let Some(ref m) = mic {
                m.set_voice_profile(voice_profile_from_phonetics(&fresh.phonetics));
            }
            sig.set_calibration(fresh.clone());
            sync_rig_options(
                &mut backend,
                &mut vmc,
                &mut warudo,
                &fresh,
                &ctrl.signal_cfg,
            );
            status_note = format!("Reset calibration slot P{}", ctrl.profile_slot + 1);
        }
        if ctrl.calibrate_req {
            if ctrl.engine == EngineKind::Synthetic || ctrl.selected_camera.is_none() {
                status_note = "Select a real camera + Fast/GNM before calibrating".to_string();
            } else {
                wiz.start();
                status_note = format!(
                    "Auto-calibration started for P{} (10s)",
                    ctrl.profile_slot + 1
                );
            }
        }
        if ctrl.calibrate_phonetics_req {
            if ctrl.engine == EngineKind::Synthetic || ctrl.selected_camera.is_none() {
                status_note = "Select a real camera + Fast/GNM before phonetics".to_string();
            } else {
                wiz.start_phonetics();
                status_note = if wiz.phonetic_step() == PhoneticStep::Silence {
                    format!(
                        "Phonetics P{}: close mouth & stay quiet, then press Start / Space",
                        ctrl.profile_slot + 1
                    )
                } else {
                    format!(
                        "Phonetics P{}: shape '{}' then press Start / Space",
                        ctrl.profile_slot + 1,
                        wiz.phonetic_sound_label()
                    )
                };
            }
        }
        if ctrl.phonetic_trigger_req
            && wiz.is_active()
            && wiz.is_phonetics_mode()
            && !wiz.is_phonetics_recording()
        {
            wiz.trigger_phonetic_capture();
            status_note = format!("Capturing '{}'...", wiz.phonetic_sound_label());
        }
        if ctrl.phonetic_skip_req {
            let existing = sig.calibration().clone();
            if let Some(mut new_cal) = wiz.skip_phonetic_step(&existing) {
                new_cal.profile_name = CalibrationProfile::default_slot_name(ctrl.profile_slot);
                if let Some(ref m) = mic {
                    m.set_voice_profile(voice_profile_from_phonetics(&new_cal.phonetics));
                }
                sig.set_calibration(new_cal.clone());
                match new_cal.save_slot(ctrl.profile_slot) {
                    Ok(_) => {
                        status_note = format!(
                            "Phonetics P{} saved{}!",
                            ctrl.profile_slot + 1,
                            if new_cal.phonetics.audio_calibrated {
                                " (face+mic)"
                            } else {
                                " (face)"
                            }
                        );
                    }
                    Err(e) => {
                        status_note =
                            format!("Calibration P{} save failed: {e}", ctrl.profile_slot + 1);
                    }
                }
            } else if wiz.is_active() && wiz.is_phonetics_mode() {
                status_note = format!("Skipped — ready for '{}'", wiz.phonetic_sound_label());
            }
        }
        if ctrl.calibrate_hands_req {
            if ctrl.engine == EngineKind::Synthetic || ctrl.selected_camera.is_none() {
                status_note = "Select a real camera + Fast/GNM before hand calibration".to_string();
            } else {
                wiz.start_hands();
                status_note = format!(
                    "Hand Cal P{}: hold open palm beside ear, then press Start / Space",
                    ctrl.profile_slot + 1
                );
            }
        }
        if ctrl.hand_trigger_req
            && wiz.is_active()
            && wiz.is_hands_mode()
            && !wiz.is_hands_recording()
        {
            wiz.trigger_hand_capture();
            status_note = "Capturing open palm beside ear...".to_string();
        }
        if ctrl.cancel_cal_req {
            wiz.cancel();
            status_note = "Auto-calibration cancelled".to_string();
        }

        let privacy_on = ctrl.signal_cfg.privacy_rest_mode;
        if privacy_on {
            if !was_privacy {
                was_privacy = true;
                wiz.cancel();
                camera = None;
                last_cam_frame = None;
                mic = None;
                laminar = None;
                cam_info = "Privacy Mode (Camera & Mic Off)".to_string();
                status_note = "Privacy Mode ON — camera, mic & Laminar released".to_string();
            }
        } else if was_privacy {
            was_privacy = false;
            last_reconnect_try = Instant::now() - Duration::from_secs(5);
            if ctrl.engine == EngineKind::Synthetic || ctrl.selected_camera.is_none() {
                cam_info = "Synthetic Demo Rig".to_string();
                next_synth_deadline = Instant::now();
            } else {
                cam_info = "Reopening camera...".to_string();
            }
            status_note = "Privacy Mode OFF — resuming tracking".to_string();
        }

        // On-demand WASAPI microphone analyzer (open while Audio Lips is ON or during Phonetic cal).
        let need_mic = !privacy_on
            && (ctrl.signal_cfg.audio_lips_enabled || (wiz.is_active() && wiz.is_phonetics_mode()));
        if need_mic && mic.is_none() {
            let m = WasapiMicAnalyzer::start();
            m.set_voice_profile(voice_profile_from_phonetics(&sig.calibration().phonetics));
            mic = Some(m);
        } else if !need_mic && mic.is_some() {
            mic = None;
        }

        // Network endpoints
        if ctrl.warudo_addr != warudo_addr {
            warudo_addr = ctrl.warudo_addr.clone();
            warudo = WarudoSender::new(&warudo_addr).ok();
            sync_rig_options(
                &mut backend,
                &mut vmc,
                &mut warudo,
                sig.calibration(),
                &ctrl.signal_cfg,
            );
        }
        if ctrl.ifacial_addr != ifacial_addr {
            ifacial_addr = ctrl.ifacial_addr.clone();
            ifacial = IFacialMocapSender::new(&ifacial_addr).ok();
        }
        if ctrl.vmc_addr != vmc_addr {
            vmc_addr = ctrl.vmc_addr.clone();
            vmc = VmcSender::new(&vmc_addr, VmcBlendMode::BothArKitAndVrm).ok();
            sync_rig_options(
                &mut backend,
                &mut vmc,
                &mut warudo,
                sig.calibration(),
                &ctrl.signal_cfg,
            );
        }
        if ctrl.vrchat_addr != vrchat_addr {
            vrchat_addr = ctrl.vrchat_addr.clone();
            vrchat = VrchatOscSender::new(&vrchat_addr).ok();
        }

        // Source switches
        if ctrl.reload_seq != applied_seq {
            applied_seq = ctrl.reload_seq;
            if ctrl.selected_camera != last_cam_sel
                || ctrl.selected_camera_sym != last_cam_sym
                || ctrl.selected_camera_name != last_cam_name
            {
                camera = None;
                last_cam_frame = None;
                last_cam_sel = ctrl.selected_camera;
                last_cam_sym = ctrl.selected_camera_sym.clone();
                last_cam_name = ctrl.selected_camera_name.clone();
                last_reconnect_try = Instant::now() - Duration::from_secs(5);
                if ctrl.selected_camera.is_none() {
                    cam_info = "Synthetic Demo Rig".to_string();
                    status_note = "Switched to Synthetic Demo Rig".to_string();
                    next_synth_deadline = Instant::now();
                }
            }
        }

        // Engine switches & explicit backend reloads (e.g. after model pack downloads finish)
        if ctrl.engine != last_engine || ctrl.backend_reload_seq != applied_backend_seq {
            last_engine = ctrl.engine;
            applied_backend_seq = ctrl.backend_reload_seq;
            let (b, err) = build_backend(ctrl.engine, ctrl.body_hands_enabled, ctrl.gpu_preset);
            backend = b;
            sync_rig_options(
                &mut backend,
                &mut vmc,
                &mut warudo,
                sig.calibration(),
                &ctrl.signal_cfg,
            );
            last_body = ctrl.body_hands_enabled;
            last_preset = ctrl.gpu_preset;
            engine_error = err.clone();
            if let Some(e) = err {
                status_note = e;
            } else {
                status_note = format!("Engine: {}", backend.name());
            }
            if ctrl.engine == EngineKind::Synthetic {
                wiz.cancel();
                next_synth_deadline = Instant::now();
            }
        }

        if ctrl.body_hands_enabled != last_body {
            last_body = ctrl.body_hands_enabled;
            backend.set_body_hands_enabled(last_body);
        }
        if ctrl.gpu_preset != last_preset {
            last_preset = ctrl.gpu_preset;
            backend.set_gpu_preset(last_preset);
        }

        // Laminar & VTS connections (release Laminar while Privacy Mode is active)
        if !privacy_on && ctrl.out_laminar && laminar.is_none() {
            match LaminarPassthrough::try_create("Kestrel Camera") {
                Ok(l) => {
                    laminar = Some(l);
                    status_note = "Laminar passthrough active".to_string();
                }
                Err(e) => {
                    status_note = format!("Laminar off: {e}");
                }
            }
        } else if (privacy_on || !ctrl.out_laminar) && laminar.is_some() {
            laminar = None;
        }

        if ctrl.out_vts && (vts_client.is_none() || vts_bound_url != ctrl.vts_ws_url) {
            vts_bound_url = ctrl.vts_ws_url.clone();
            match VtsClient::spawn(&vts_bound_url) {
                Ok(v) => {
                    vts_client = Some(v);
                    status_note = "VTube Studio connecting...".to_string();
                }
                Err(e) => {
                    vts_client = None;
                    status_note = format!("VTS error: {e}");
                }
            }
        } else if !ctrl.out_vts && vts_client.is_some() {
            vts_client = None;
            vts_bound_url.clear();
        }

        // Automatic camera open / reconnect when running a live vision engine (paused in Privacy Mode).
        if !privacy_on && ctrl.engine != EngineKind::Synthetic {
            if let Some(idx) = ctrl.selected_camera {
                if camera.is_none() && last_reconnect_try.elapsed() >= Duration::from_secs(2) {
                    last_reconnect_try = Instant::now();
                    let sym_non_empty = ctrl
                        .selected_camera_sym
                        .as_deref()
                        .filter(|s| !s.is_empty());
                    let open_target: Result<(usize, Option<String>), String> = if let Some(sym) =
                        sym_non_empty
                    {
                        Ok((idx, Some(sym.to_string())))
                    } else if let Some(expected_name) = ctrl
                        .selected_camera_name
                        .as_deref()
                        .filter(|s| !s.trim().is_empty())
                    {
                        let cams = kestrel_capture::enumerate_cameras().unwrap_or_default();
                        if let Some(cam) = resolve_unique_exact_camera_by_name(&cams, expected_name)
                        {
                            let sym_opt =
                                (!cam.symbolic_link.is_empty()).then(|| cam.symbolic_link.clone());
                            Ok((cam.index, sym_opt))
                        } else {
                            Err(format!("Waiting for camera '{expected_name}'..."))
                        }
                    } else {
                        Ok((idx, None))
                    };

                    match open_target.and_then(|(open_idx, open_sym)| {
                        CameraCapture::open(open_idx, open_sym.as_deref())
                    }) {
                        Ok(c) => {
                            let (w, h, fps, name) = c.format_info();
                            cam_info = format!("{name}  {w}x{h}@{fps:.0}");
                            status_note = format!("Opened {name}");
                            camera = Some(c);
                            last_cam_emit = Instant::now();
                        }
                        Err(e) => {
                            cam_info = "Camera offline (retrying)".to_string();
                            status_note = format!("Camera error: {e}");
                        }
                    }
                }
            }
        }

        // Frame pacing:
        // - Synthetic mode ALWAYS uses the strict 60 Hz monotonic deadline clock.
        // - Live mode ONLY runs ONNX inference on brand-new camera frames (zero stale spin).
        let mut run_inference_now = false;
        if privacy_on {
            if last_idle_emit.elapsed() < Duration::from_millis(33) {
                thread::sleep(Duration::from_millis(8));
                continue;
            }
            last_idle_emit = Instant::now();
        } else if ctrl.engine == EngineKind::Synthetic {
            let now = Instant::now();
            if now + Duration::from_millis(50) < next_synth_deadline {
                next_synth_deadline = now;
            }
            if now < next_synth_deadline {
                thread::sleep((next_synth_deadline - now).max(Duration::from_millis(1)));
                continue;
            }
            next_synth_deadline += Duration::from_micros(16_667);
            if next_synth_deadline + Duration::from_millis(50) < now {
                next_synth_deadline = now + Duration::from_micros(16_667);
            }
            run_inference_now = true;
        } else if let Some(ref cam) = camera {
            if cam.is_disconnected() || last_cam_emit.elapsed() > Duration::from_millis(1500) {
                camera = None;
                last_cam_frame = None;
                cam_info = "Camera lost (reconnecting...)".to_string();
                status_note = "Camera disconnected — retrying...".to_string();
                last_reconnect_try = Instant::now();
            } else if let Some(f) = cam.take_latest() {
                if let Some(ref lam) = laminar {
                    let _ = lam.submit_bgra(
                        &f.bgra,
                        f.width,
                        f.height,
                        f.stride,
                        f.timestamp_100ns as u64 * 100,
                    );
                }
                last_cam_frame = Some(Arc::new(f));
                last_cam_emit = Instant::now();
                run_inference_now = true;
            } else if last_cam_emit.elapsed() < Duration::from_millis(60) {
                thread::sleep(Duration::from_millis(2));
                continue;
            } else if last_idle_emit.elapsed() < Duration::from_millis(33) {
                thread::sleep(Duration::from_millis(4));
                continue;
            } else {
                last_idle_emit = Instant::now();
            }
        } else if last_idle_emit.elapsed() < Duration::from_millis(33) {
            thread::sleep(Duration::from_millis(5));
            continue;
        } else {
            last_idle_emit = Instant::now();
        }

        let dt = last_tick.elapsed().as_secs_f32().clamp(0.001, 0.1);
        last_tick = Instant::now();

        let mut raw = if run_inference_now {
            backend.infer(last_cam_frame.as_deref(), dt)
        } else {
            RawTrackingSample {
                face_valid: false,
                timestamp_ns: now_ns(),
                ..Default::default()
            }
        };

        // Attach local WASAPI microphone formant sample when enabled (or capture bands for Phonetics).
        let (mic_rms, mic_speaking, mic_bands) = if let Some(ref m) = mic {
            let mf = m.latest();
            if ctrl.signal_cfg.audio_lips_enabled {
                raw.audio_lips = Some(AudioLipSample {
                    speaking: mf.speaking,
                    jaw_open: mf.jaw_open,
                    mouth_funnel: mf.mouth_funnel,
                    mouth_pucker: mf.mouth_pucker,
                    mouth_stretch: mf.mouth_stretch,
                    consonant_press: mf.consonant_press,
                });
            } else {
                raw.audio_lips = None;
            }
            (
                mf.rms_level,
                mf.speaking,
                Some([mf.raw_rms, mf.r_f1, mf.r_f2, mf.r_sib]),
            )
        } else {
            raw.audio_lips = None;
            (0.0, false, None)
        };

        // Hard-block calibration from synthetic/demo data so real profiles stay spotless.
        if wiz.is_active()
            && raw.face_valid
            && ctrl.engine != EngineKind::Synthetic
            && ctrl.selected_camera.is_some()
        {
            let existing = sig.calibration().clone();
            if let Some(mut new_cal) = wiz.feed_full(
                raw.head_pos,
                raw.head_euler_deg,
                &raw.arkit,
                mic_bands,
                raw.hand_cal,
                &existing,
                dt,
            ) {
                let was_ph = wiz.is_phonetics_mode();
                let was_hands = wiz.is_hands_mode();
                new_cal.profile_name = CalibrationProfile::default_slot_name(ctrl.profile_slot);
                if let Some(ref m) = mic {
                    m.set_voice_profile(voice_profile_from_phonetics(&new_cal.phonetics));
                }
                sig.set_calibration(new_cal.clone());
                sync_rig_options(
                    &mut backend,
                    &mut vmc,
                    &mut warudo,
                    &new_cal,
                    &ctrl.signal_cfg,
                );
                match new_cal.save_slot(ctrl.profile_slot) {
                    Ok(_) => {
                        status_note = if was_hands {
                            format!(
                                "Hand calibration P{} saved! (palm/face {:.2})",
                                ctrl.profile_slot + 1,
                                new_cal.hands.palm_to_face_ratio
                            )
                        } else if was_ph {
                            format!(
                                "Phonetics P{} saved{}!",
                                ctrl.profile_slot + 1,
                                if new_cal.phonetics.audio_calibrated {
                                    " (face+mic)"
                                } else {
                                    " (face)"
                                }
                            )
                        } else {
                            format!("Calibration P{} saved!", ctrl.profile_slot + 1)
                        };
                    }
                    Err(e) => {
                        status_note =
                            format!("Calibration P{} save failed: {e}", ctrl.profile_slot + 1);
                    }
                }
            }
        }

        let mut out = sig.process(&raw, dt);
        let degraded_warn = if !privacy_on && ctrl.engine != EngineKind::Synthetic {
            backend.degraded_warning()
        } else {
            None
        };
        if let Some(warn) = degraded_warn {
            out.flags |= kestrel_proto::KESTREL_FLAG_TRACKING_DEGRADED;
            if last_degraded_warn.as_deref() != Some(warn) {
                last_degraded_warn = Some(warn.to_string());
                status_note = warn.to_string();
            }
        } else if last_degraded_warn.is_some() {
            last_degraded_warn = None;
        }
        let backend_degraded = degraded_warn.is_some();

        // Publish outputs and track live transmission health.
        let mut health = OutputHealth {
            shm: if ctrl.out_shm {
                if shm.is_some() {
                    1
                } else {
                    3
                }
            } else {
                0
            },
            warudo: 0,
            ifacial: 0,
            vmc: 0,
            vts: 0,
            vrchat: 0,
            laminar: if ctrl.out_laminar && !privacy_on {
                if laminar.is_some() {
                    1
                } else {
                    3
                }
            } else {
                0
            },
            net_error_count,
        };

        if ctrl.out_shm {
            if let Some(ref s) = shm {
                s.publish(&out);
            }
        }
        if ctrl.out_warudo {
            match warudo.as_ref().map(|s| s.send(&out)) {
                Some(Ok(_)) => health.warudo = 1,
                Some(Err(e)) => {
                    health.warudo = 3;
                    net_error_count = net_error_count.saturating_add(1);
                    if net_error_count == 1 || net_error_count.is_multiple_of(120) {
                        status_note = format!("Warudo UDP error: {e}");
                    }
                }
                None => health.warudo = 3,
            }
        }
        if ctrl.out_ifacial {
            match ifacial.as_ref().map(|s| s.send(&out)) {
                Some(Ok(_)) => health.ifacial = 1,
                Some(Err(e)) => {
                    health.ifacial = 3;
                    net_error_count = net_error_count.saturating_add(1);
                    if net_error_count == 1 || net_error_count.is_multiple_of(120) {
                        status_note = format!("iFacialMocap send error: {e}");
                    }
                }
                None => health.ifacial = 3,
            }
        }
        if ctrl.out_vmc {
            match vmc.as_ref().map(|s| s.send(&out)) {
                Some(Ok(_)) => health.vmc = 1,
                Some(Err(e)) => {
                    health.vmc = 3;
                    net_error_count = net_error_count.saturating_add(1);
                    if net_error_count == 1 || net_error_count.is_multiple_of(120) {
                        status_note = format!("VMC send error: {e}");
                    }
                }
                None => health.vmc = 3,
            }
        }
        if ctrl.out_vrchat {
            match vrchat.as_ref().map(|s| s.send(&out)) {
                Some(Ok(_)) => health.vrchat = 1,
                Some(Err(e)) => {
                    health.vrchat = 3;
                    net_error_count = net_error_count.saturating_add(1);
                    if net_error_count == 1 || net_error_count.is_multiple_of(120) {
                        status_note = format!("VRChat OSC error: {e}");
                    }
                }
                None => health.vrchat = 3,
            }
        }
        if ctrl.out_vts {
            if let Some(ref v) = vts_client {
                v.send(&out);
                health.vts = if v.is_authenticated() {
                    1
                } else if v.last_error().is_some() {
                    3
                } else {
                    2
                };
            } else {
                health.vts = 3;
            }
        }
        health.net_error_count = net_error_count;

        let overlay =
            if ctrl.ui_visible && ctrl.engine != EngineKind::Synthetic && run_inference_now {
                backend.visual_overlay()
            } else {
                None
            };

        if engine_error != last_raw_err {
            last_raw_err = engine_error.clone();
            cached_redacted_err = engine_error.as_deref().map(redact_user_paths);
        }
        if status_note != last_raw_status {
            last_raw_status.clone_from(&status_note);
            cached_redacted_status = redact_user_paths(&status_note);
        }

        {
            let mut snap = snapshot.lock().unwrap();
            snap.frame = out;
            if run_inference_now || ctrl.engine == EngineKind::Synthetic {
                snap.overlay = overlay;
            }
            snap.backend_name = backend.name().to_string();
            snap.using_gpu = backend.using_gpu();
            snap.camera_info = cam_info.clone();
            snap.engine_error = cached_redacted_err.clone();
            let (hand_ready, hand_right) = wiz.hand_target_ready();
            snap.cal_active = wiz.is_active();
            snap.cal_phonetics_active = wiz.is_active() && wiz.is_phonetics_mode();
            snap.cal_phonetics_recording = wiz.is_phonetics_recording();
            snap.cal_phonetic_sound = wiz.phonetic_sound_label().to_string();
            snap.cal_hands_active = wiz.is_active() && wiz.is_hands_mode();
            snap.cal_hands_recording = wiz.is_hands_recording();
            snap.cal_hands_ready = hand_ready;
            snap.cal_hands_on_image_right = hand_right;
            snap.cal_prompt = wiz.prompt().to_string();
            snap.cal_progress = wiz.progress();
            snap.face_calibrated = sig.calibration().is_calibrated;
            snap.phonetics_calibrated = sig.calibration().phonetics.calibrated;
            snap.hands_calibrated = sig.calibration().hands.calibrated;
            snap.status_note = cached_redacted_status.clone();
            snap.backend_degraded = backend_degraded;
            snap.mic_rms = mic_rms;
            snap.mic_speaking = mic_speaking;
            snap.health = health;
            snap.latest_cam = if !privacy_on
                && ctrl.ui_visible
                && ctrl.preview_enabled
                && ctrl.engine != EngineKind::Synthetic
            {
                last_cam_frame.clone()
            } else {
                None
            };
        }
    }
}
