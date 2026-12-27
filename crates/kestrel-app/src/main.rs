#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! Kestrel Studio — frameless Win11 Direct2D + DirectWrite desktop tracker & calibration hub.
//! Styled after the PlexusOS "Smoke" design system (`#0B0C0E` ink, `#3CA0FF` accent).

mod overlay_hud;
mod settings;
mod ui_d2d;

use kestrel_capture::{
    enumerate_cameras, AudioVoiceProfile, CameraCapture, CameraDevice, CapturedFrame,
    LaminarPassthrough, WasapiMicAnalyzer,
};
use kestrel_inference::{
    download_body_pack, download_fast_pack, download_gnm_pack_with_progress, gnm_pack_total_bytes,
    inspect_models, probe_runtime, redact_user_paths, EngineKind, FastOnnxBackend, GnmProBackend,
    GpuPreset, ModelStatus, OrtRuntimeInfo, SyntheticBackend, TrackerBackend, VisualOverlay,
};
use kestrel_net::{
    warudo_ctrl_port_from_addr, IFacialMocapSender, VmcBlendMode, VmcSender, VrchatOscSender,
    VtsClient, WarudoControlMsg, WarudoControlReceiver, WarudoSender,
};
use kestrel_proto::{
    now_ns, ArKitBlendshape as A, KestrelFrame, SharedPublisher, VrmExpression as V,
    KESTREL_FLAG_AUDIO_LIPS, KESTREL_FLAG_BLINK_LOCKED, KESTREL_FLAG_CALIBRATED,
    KESTREL_FLAG_FACE_VALID, KESTREL_FLAG_FROZEN, KESTREL_FLAG_TRACKING_DEGRADED,
};
use kestrel_signal::{
    AudioLipSample, CalibrationProfile, CalibrationWizard, PhoneticCalibration, PhoneticStep,
    RawTrackingSample, SignalConfig, SignalProcessor,
};
use overlay_hud::{draw_3d_synthetic_rig, draw_live_camera_overlay, OverlayMode};
use settings::AppSettings;
use std::cell::RefCell;
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use ui_d2d::{
    rgba, Align, D2dUi, RectF, COL_ACCENT, COL_ACCENT_HOVER, COL_ACCENT_INK, COL_ACCENT_TINT,
    COL_AMBER, COL_CRIMSON, COL_EMBER, COL_EMERALD, COL_HI, COL_LINE, COL_LINE_STRONG, COL_LO,
    COL_MID, COL_NAV_ACTIVE, COL_PANEL, COL_RAISED, COL_VIOLET_TEXT, COL_VIOLET_TINT, COL_WASH,
    COL_WASH_HOVER,
};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmExtendFrameIntoClientArea, DwmSetWindowAttribute, DWMWA_BORDER_COLOR,
    DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, GetMonitorInfoW, InvalidateRect, MonitorFromWindow, ScreenToClient,
    MONITORINFO, MONITOR_DEFAULTTONEAREST, PAINTSTRUCT,
};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::HiDpi::{
    GetDpiForWindow, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, TrackMouseEvent, UnregisterHotKey, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT,
    TME_LEAVE, TRACKMOUSEEVENT, VK_ESCAPE, VK_F5, VK_F8, VK_F9, VK_RETURN, VK_SPACE,
};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DispatchMessageW,
    FindWindowW, GetClientRect, GetCursorPos, GetSystemMetrics, IsIconic, IsWindowVisible,
    IsZoomed, LoadCursorW, LoadIconW, LoadImageW, PeekMessageW, PostMessageW, PostQuitMessage,
    RegisterClassExW, SetCursor, SetForegroundWindow, SetWindowPos, ShowWindow, TrackPopupMenu,
    TranslateMessage, CS_HREDRAW, CS_VREDRAW, HICON, HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT,
    HTCAPTION, HTCLIENT, HTLEFT, HTRIGHT, HTTOP, HTTOPLEFT, HTTOPRIGHT, HWND_TOP, IDC_ARROW,
    IDC_HAND, IDI_APPLICATION, IMAGE_ICON, LR_DEFAULTCOLOR, MF_STRING, MINMAXINFO, MSG,
    NCCALCSIZE_PARAMS, PM_REMOVE, SM_CXICON, SM_CXSMICON, SM_CYICON, SM_CYSMICON, SWP_FRAMECHANGED,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SW_HIDE, SW_MAXIMIZE, SW_MINIMIZE,
    SW_RESTORE, SW_SHOW, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_RETURNCMD, WINDOW_EX_STYLE, WM_APP,
    WM_CLOSE, WM_DESTROY, WM_DPICHANGED, WM_ERASEBKGND, WM_GETMINMAXINFO, WM_HOTKEY, WM_KEYDOWN,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_NCCALCSIZE, WM_NCHITTEST, WM_PAINT, WM_QUIT,
    WM_RBUTTONUP, WM_SIZE, WNDCLASSEXW, WS_CLIPCHILDREN, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
};

const WM_MOUSELEAVE_MSG: u32 = 0x02A3;
const WM_TRAYICON: u32 = WM_APP + 1;
const WM_SHOW_STUDIO: u32 = WM_APP + 2;
const HOTKEY_RECENTER_ID: i32 = 1;
const HOTKEY_FREEZE_ID: i32 = 2;
const TRAY_ICON_ID: u32 = 1001;
const TRAY_CMD_OPEN: u32 = 1;
const TRAY_CMD_RECENTER: u32 = 2;
const TRAY_CMD_FREEZE: u32 = 3;
const TRAY_CMD_EXIT: u32 = 4;

const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

const TITLEBAR_H: f32 = 40.0;
const CAPTION_BTN_W: f32 = 44.0;
const SIDEBAR_W: f32 = 276.0;
const BOTTOM_H: f32 = 128.0;
const PANEL_RADIUS: f32 = 16.0;
const RESIZE_BORDER: f32 = 6.0;

fn wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

unsafe fn load_app_icon(hinst: HINSTANCE, small: bool) -> HICON {
    let (cx_metric, cy_metric) = if small {
        (SM_CXSMICON, SM_CYSMICON)
    } else {
        (SM_CXICON, SM_CYICON)
    };
    let cx = GetSystemMetrics(cx_metric);
    let cy = GetSystemMetrics(cy_metric);
    if let Ok(handle) = LoadImageW(
        hinst,
        PCWSTR(std::ptr::without_provenance::<u16>(1)),
        IMAGE_ICON,
        cx,
        cy,
        LR_DEFAULTCOLOR,
    ) {
        if !handle.0.is_null() {
            return HICON(handle.0);
        }
    }
    LoadIconW(hinst, PCWSTR(std::ptr::without_provenance::<u16>(1)))
        .or_else(|_| LoadIconW(None, IDI_APPLICATION))
        .unwrap_or_default()
}

fn engine_from_u8(v: u8) -> EngineKind {
    match v {
        1 => EngineKind::FastOnnx,
        2 => EngineKind::GnmPro,
        _ => EngineKind::Synthetic,
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct LaunchOptions {
    background: bool,
    warudo_managed: bool,
    warudo_port: Option<u16>,
    camera_name: Option<String>,
}

fn parse_launch_args<I: IntoIterator<Item = String>>(args: I) -> LaunchOptions {
    let mut opts = LaunchOptions::default();
    let mut iter = args.into_iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--background" | "--tray" => opts.background = true,
            "--warudo-managed" => opts.warudo_managed = true,
            "--warudo-port" => {
                if let Some(val) = iter.next() {
                    if let Ok(port) = val.parse::<u16>() {
                        if port > 0 {
                            opts.warudo_port = Some(port);
                        }
                    }
                }
            }
            "--camera-name" => {
                if let Some(val) = iter.next() {
                    let trimmed = val.trim();
                    if !trimmed.is_empty() {
                        opts.camera_name = Some(trimmed.to_string());
                    }
                }
            }
            other => {
                if let Some(val) = other.strip_prefix("--warudo-port=") {
                    if let Ok(port) = val.parse::<u16>() {
                        if port > 0 {
                            opts.warudo_port = Some(port);
                        }
                    }
                } else if let Some(val) = other.strip_prefix("--camera-name=") {
                    let trimmed = val.trim();
                    if !trimmed.is_empty() {
                        opts.camera_name = Some(trimmed.to_string());
                    }
                }
            }
        }
    }
    opts
}

fn match_camera_by_name(cameras: &[CameraDevice], query: &str) -> Option<usize> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return None;
    }
    let q_lower = trimmed.to_ascii_lowercase();
    if q_lower.starts_with("warudocam") {
        return None;
    }
    if let Some(c) = cameras.iter().find(|c| c.name == trimmed) {
        return Some(c.index);
    }
    if let Some(c) = cameras
        .iter()
        .find(|c| c.name.to_ascii_lowercase() == q_lower)
    {
        return Some(c.index);
    }
    cameras
        .iter()
        .find(|c| {
            let n = c.name.to_ascii_lowercase();
            n.contains(&q_lower) || q_lower.contains(&n)
        })
        .map(|c| c.index)
}

fn resolve_saved_camera(settings: &AppSettings, cameras: &[CameraDevice]) -> Option<usize> {
    if settings.use_synthetic_source || cameras.is_empty() {
        return None;
    }
    if let Some(ref sym) = settings.camera_symbolic_link {
        if !sym.is_empty() {
            // Strict identity matching: never fall back to camera_name when a symbolic link
            // was recorded, preventing accidental selection of a second identical-model webcam.
            return cameras
                .iter()
                .find(|c| c.symbolic_link == *sym)
                .map(|c| c.index);
        }
    }
    if let Some(ref name) = settings.camera_name {
        if !name.is_empty() {
            return cameras.iter().find(|c| c.name == *name).map(|c| c.index);
        }
    }
    None
}

fn startup_toast(hotkey_conflicts: &[&str]) -> (String, u64) {
    if !hotkey_conflicts.is_empty() {
        (
            format!(
                "Global hotkey conflict ({} in use) — F8/F9 still work when focused",
                hotkey_conflicts.join(", ")
            ),
            9,
        )
    } else {
        (
            "F8 Recenter · F9 Freeze/Privacy · F5 Refresh Cameras".to_string(),
            5,
        )
    }
}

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
struct OutputHealth {
    shm: u8,
    warudo: u8,
    ifacial: u8,
    vmc: u8,
    vts: u8,
    vrchat: u8,
    laminar: u8,
    net_error_count: u64,
}

#[derive(Clone)]
struct SharedControl {
    /// `None` = Synthetic Demo Rig, `Some(index)` = Media Foundation camera index.
    selected_camera: Option<usize>,
    selected_camera_sym: Option<String>,
    engine: EngineKind,
    gpu_preset: GpuPreset,
    body_hands_enabled: bool,
    preview_enabled: bool,
    ui_visible: bool,
    profile_slot: usize,
    signal_cfg: SignalConfig,
    out_shm: bool,
    out_warudo: bool,
    out_ifacial: bool,
    out_vmc: bool,
    out_vts: bool,
    out_vrchat: bool,
    out_laminar: bool,
    warudo_addr: String,
    ifacial_addr: String,
    vmc_addr: String,
    vts_ws_url: String,
    vrchat_addr: String,
    recenter_req: bool,
    calibrate_req: bool,
    calibrate_phonetics_req: bool,
    phonetic_trigger_req: bool,
    phonetic_skip_req: bool,
    cancel_cal_req: bool,
    reset_cal_req: bool,
    cfg_seq: u64,
    reload_seq: u64,
}

#[derive(Clone)]
struct SharedSnapshot {
    frame: KestrelFrame,
    overlay: Option<VisualOverlay>,
    backend_name: String,
    using_gpu: bool,
    camera_info: String,
    engine_error: Option<String>,
    cal_active: bool,
    cal_phonetics_active: bool,
    cal_phonetics_recording: bool,
    cal_phonetic_sound: String,
    cal_prompt: String,
    cal_progress: f32,
    phonetics_calibrated: bool,
    status_note: String,
    mic_rms: f32,
    mic_speaking: bool,
    health: OutputHealth,
    latest_cam: Option<Arc<CapturedFrame>>,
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
            cal_prompt: String::new(),
            cal_progress: 0.0,
            phonetics_calibrated: false,
            status_note: String::new(),
            mic_rms: 0.0,
            mic_speaking: false,
            health: OutputHealth::default(),
            latest_cam: None,
        }
    }
}

struct WorkerHandle {
    stop: Arc<AtomicBool>,
    control: Arc<Mutex<SharedControl>>,
    snapshot: Arc<Mutex<SharedSnapshot>>,
    thread: Option<JoinHandle<()>>,
}

impl WorkerHandle {
    fn spawn(initial_ctrl: SharedControl, initial_cal: CalibrationProfile) -> Self {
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

    fn stop(&mut self) {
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
    let mut applied_cfg_seq = 0u64;
    let mut last_cam_sel: Option<usize> = None;
    let mut last_engine = EngineKind::Synthetic;
    let mut last_body = false;
    let mut last_preset = GpuPreset::Balanced;
    let mut last_slot = 0usize;
    let mut engine_error: Option<String> = None;
    let mut status_note = String::new();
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
            g.cancel_cal_req = false;
            g.reset_cal_req = false;
            c
        };

        if ctrl.cfg_seq != applied_cfg_seq {
            applied_cfg_seq = ctrl.cfg_seq;
            sig.set_config(ctrl.signal_cfg.clone());
        }

        if ctrl.profile_slot != last_slot {
            last_slot = ctrl.profile_slot;
            wiz.cancel();
            let loaded = CalibrationProfile::load_slot(last_slot);
            if let Some(ref m) = mic {
                m.set_voice_profile(voice_profile_from_phonetics(&loaded.phonetics));
            }
            sig.set_calibration(loaded);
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
            sig.set_calibration(fresh);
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
        }
        if ctrl.ifacial_addr != ifacial_addr {
            ifacial_addr = ctrl.ifacial_addr.clone();
            ifacial = IFacialMocapSender::new(&ifacial_addr).ok();
        }
        if ctrl.vmc_addr != vmc_addr {
            vmc_addr = ctrl.vmc_addr.clone();
            vmc = VmcSender::new(&vmc_addr, VmcBlendMode::BothArKitAndVrm).ok();
        }
        if ctrl.vrchat_addr != vrchat_addr {
            vrchat_addr = ctrl.vrchat_addr.clone();
            vrchat = VrchatOscSender::new(&vrchat_addr).ok();
        }

        // Source / engine switches
        if ctrl.reload_seq != applied_seq {
            applied_seq = ctrl.reload_seq;
            if ctrl.selected_camera != last_cam_sel {
                camera = None;
                last_cam_frame = None;
                last_cam_sel = ctrl.selected_camera;
                last_reconnect_try = Instant::now() - Duration::from_secs(5);
                if ctrl.selected_camera.is_none() {
                    cam_info = "Synthetic Demo Rig".to_string();
                    status_note = "Switched to Synthetic Demo Rig".to_string();
                    next_synth_deadline = Instant::now();
                }
            }

            if ctrl.engine != last_engine {
                last_engine = ctrl.engine;
                let (b, err) = build_backend(ctrl.engine, ctrl.body_hands_enabled, ctrl.gpu_preset);
                backend = b;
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
                    match CameraCapture::open(idx, ctrl.selected_camera_sym.as_deref()) {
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
                let rem = next_synth_deadline - now;
                if rem > Duration::from_millis(2) {
                    thread::sleep(rem - Duration::from_micros(1500));
                } else {
                    std::hint::spin_loop();
                }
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
            if let Some(mut new_cal) = wiz.feed_ext(
                raw.head_pos,
                raw.head_euler_deg,
                &raw.arkit,
                mic_bands,
                &existing,
                dt,
            ) {
                let was_ph = wiz.is_phonetics_mode();
                new_cal.profile_name = CalibrationProfile::default_slot_name(ctrl.profile_slot);
                if let Some(ref m) = mic {
                    m.set_voice_profile(voice_profile_from_phonetics(&new_cal.phonetics));
                }
                sig.set_calibration(new_cal.clone());
                match new_cal.save_slot(ctrl.profile_slot) {
                    Ok(_) => {
                        status_note = if was_ph {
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

        let out = sig.process(&raw, dt);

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

        {
            let mut snap = snapshot.lock().unwrap();
            snap.frame = out;
            if run_inference_now || ctrl.engine == EngineKind::Synthetic {
                snap.overlay = overlay;
            }
            snap.backend_name = backend.name().to_string();
            snap.using_gpu = backend.using_gpu();
            snap.camera_info = cam_info.clone();
            snap.engine_error = engine_error.as_ref().map(|s| redact_user_paths(s));
            snap.cal_active = wiz.is_active();
            snap.cal_phonetics_active = wiz.is_active() && wiz.is_phonetics_mode();
            snap.cal_phonetics_recording = wiz.is_phonetics_recording();
            snap.cal_phonetic_sound = wiz.phonetic_sound_label().to_string();
            snap.cal_prompt = wiz.prompt().to_string();
            snap.cal_progress = wiz.progress();
            snap.phonetics_calibrated = sig.calibration().phonetics.calibrated;
            snap.status_note = redact_user_paths(&status_note);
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum HitAction {
    HideToTray,
    Minimize,
    Maximize,
    Close,
    SelectSource(Option<usize>),
    RefreshCameras,
    CycleMoreCameras,
    SelectEngine(EngineKind),
    SelectGpuPreset(GpuPreset),
    DownloadFastModels,
    DownloadBodyModels,
    DownloadGnmModels,
    ToggleBodyHands,
    ToggleAudioLips,
    TogglePreview,
    SelectProfile(usize),
    StartCalibrate,
    StartPhoneticCal,
    TriggerPhoneticCapture,
    SkipPhoneticStep,
    Recenter,
    ResetCalibration,
    ToggleBlinkLock,
    ToggleDriftGuard,
    ToggleLossRecovery,
    ToggleLimiter,
    ToggleMirror,
    SliderSmoothing,
    SliderExpressive,
    ToggleOutShm,
    ToggleOutWarudo,
    ToggleOutIfacial,
    ToggleOutVmc,
    ToggleOutVts,
    ToggleOutVrchat,
    ToggleOutLaminar,
    CycleOverlayMode,
    ToggleFreeze,
}

#[derive(Clone, Copy)]
struct HitZone {
    rect: RectF,
    action: HitAction,
}

type DownloadResult = Result<Vec<(String, u64)>, String>;

struct AppState {
    hwnd: HWND,
    d2d: D2dUi,
    worker: WorkerHandle,
    cameras: Vec<CameraDevice>,
    cam_page_offset: usize,
    rt_info: OrtRuntimeInfo,
    model_status: ModelStatus,
    settings: AppSettings,
    ctrl_ui: SharedControl,
    snap_ui: SharedSnapshot,
    overlay_mode: OverlayMode,
    last_cam_sent_no: u64,
    tray_active: bool,
    warudo_managed: bool,
    force_exit: bool,
    warudo_ctrl: Option<WarudoControlReceiver>,
    hit_zones: Vec<HitZone>,
    hover_action: Option<HitAction>,
    drag_slider: Option<(HitAction, RectF)>,
    tracking_leave: bool,
    downloading_fast: bool,
    downloading_body: bool,
    downloading_gnm: bool,
    download_fast_rx: Option<std::sync::mpsc::Receiver<DownloadResult>>,
    download_body_rx: Option<std::sync::mpsc::Receiver<DownloadResult>>,
    download_gnm_rx: Option<std::sync::mpsc::Receiver<DownloadResult>>,
    gnm_dl_done: Arc<AtomicU64>,
    gnm_dl_total: Arc<AtomicU64>,
    toast_text: String,
    toast_until: Option<Instant>,
    dpi: f32,
    client_w_px: i32,
    client_h_px: i32,
}

fn health_color(code: u8) -> windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F {
    match code {
        1 => COL_EMERALD,
        2 => COL_AMBER,
        3 => COL_EMBER,
        _ => rgba(0x7C, 0x80, 0x88, 0.35),
    }
}

impl AppState {
    fn dpi_scale(&self) -> f32 {
        (self.dpi / 96.0).max(0.5)
    }

    fn cw(&self) -> f32 {
        self.client_w_px as f32 / self.dpi_scale()
    }

    fn ch(&self) -> f32 {
        self.client_h_px as f32 / self.dpi_scale()
    }

    fn set_toast(&mut self, msg: impl Into<String>) {
        self.toast_text = redact_user_paths(&msg.into());
        self.toast_until = Some(Instant::now() + Duration::from_secs(4));
    }

    fn active_toast(&self) -> Option<&str> {
        if let Some(until) = self.toast_until {
            if Instant::now() < until {
                return Some(self.toast_text.as_str());
            }
        }
        None
    }

    fn add_tray_icon(&mut self) {
        if self.tray_active {
            return;
        }
        unsafe {
            let mut nid = NOTIFYICONDATAW {
                cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: self.hwnd,
                uID: TRAY_ICON_ID,
                uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
                uCallbackMessage: WM_TRAYICON,
                hIcon: load_app_icon(GetModuleHandleW(None).unwrap_or_default().into(), true),
                ..Default::default()
            };
            let tip = wide(if self.warudo_managed {
                "Kestrel Tracker (Background) — Click to open Studio"
            } else {
                "Kestrel Studio — Click to open"
            });
            for (dst, &ch) in nid.szTip.iter_mut().zip(tip.iter()) {
                *dst = ch;
            }
            if Shell_NotifyIconW(NIM_ADD, &nid).as_bool() {
                self.tray_active = true;
            }
        }
    }

    fn remove_tray_icon(&mut self) {
        if !self.tray_active {
            return;
        }
        unsafe {
            let nid = NOTIFYICONDATAW {
                cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: self.hwnd,
                uID: TRAY_ICON_ID,
                ..Default::default()
            };
            let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
        }
        self.tray_active = false;
    }

    fn restore_from_tray(&mut self) {
        if !self.ctrl_ui.ui_visible {
            self.ctrl_ui.ui_visible = true;
            self.sync_control();
        }
        unsafe {
            let cmd = if IsIconic(self.hwnd).as_bool() {
                SW_RESTORE
            } else {
                SW_SHOW
            };
            let _ = ShowWindow(self.hwnd, cmd);
            let _ = SetForegroundWindow(self.hwnd);
            let _ = InvalidateRect(self.hwnd, None, false);
        }
    }

    fn hide_to_background(&mut self) {
        self.add_tray_icon();
        self.ctrl_ui.ui_visible = false;
        self.d2d.clear_camera_bitmap();
        self.last_cam_sent_no = 0;
        self.sync_control();
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
    }

    fn drain_warudo_control(&mut self) -> bool {
        let mut msgs = Vec::new();
        if let Some(ref rx) = self.warudo_ctrl {
            for _ in 0..16 {
                match rx.try_recv() {
                    Some(m) => msgs.push(m),
                    None => break,
                }
            }
        }
        for msg in msgs {
            match msg {
                WarudoControlMsg::ShowStudio => {
                    self.restore_from_tray();
                }
                WarudoControlMsg::HideStudio => {
                    self.hide_to_background();
                }
                WarudoControlMsg::Recenter => {
                    self.worker.control.lock().unwrap().recenter_req = true;
                    self.set_toast("Recentered neutral pose (Warudo)");
                }
                WarudoControlMsg::Shutdown => {
                    self.force_exit = true;
                    unsafe {
                        let _ = PostMessageW(self.hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
                    }
                    return true;
                }
                WarudoControlMsg::SyncConfig(cfg) => {
                    let mut changed = false;
                    let mut cfg_changed = false;
                    let mut reload_changed = false;

                    if let Some(ref cam_name) = cfg.camera_name {
                        let already_selected = self
                            .ctrl_ui
                            .selected_camera
                            .and_then(|idx| self.cameras.iter().find(|c| c.index == idx))
                            .map(|c| c.name.eq_ignore_ascii_case(cam_name.trim()))
                            .unwrap_or(false);
                        if !already_selected && !cam_name.trim().is_empty() {
                            let mut matched = match_camera_by_name(&self.cameras, cam_name);
                            if matched.is_none() {
                                self.cameras = enumerate_cameras().unwrap_or_default();
                                matched = match_camera_by_name(&self.cameras, cam_name);
                            }
                            if let Some(idx) = matched {
                                self.ctrl_ui.selected_camera = Some(idx);
                                self.ctrl_ui.selected_camera_sym = self
                                    .cameras
                                    .iter()
                                    .find(|c| c.index == idx)
                                    .map(|c| c.symbolic_link.clone());
                                if self.ctrl_ui.engine == EngineKind::Synthetic {
                                    if self.model_status.fast_ready {
                                        self.ctrl_ui.engine = EngineKind::FastOnnx;
                                    } else if !self.downloading_fast {
                                        self.handle_action(HitAction::DownloadFastModels);
                                    }
                                }
                                reload_changed = true;
                                changed = true;
                            }
                        }
                    }

                    if let Some(eng_u8) = cfg.engine {
                        let target_eng = engine_from_u8(eng_u8);
                        if target_eng != EngineKind::Synthetic {
                            if target_eng == EngineKind::FastOnnx
                                && !self.model_status.fast_ready
                                && !self.downloading_fast
                            {
                                self.handle_action(HitAction::DownloadFastModels);
                            } else if target_eng == EngineKind::GnmPro
                                && !self.model_status.gnm_ready
                                && !self.downloading_gnm
                            {
                                self.ctrl_ui.engine = EngineKind::GnmPro;
                                self.handle_action(HitAction::DownloadGnmModels);
                                reload_changed = true;
                                changed = true;
                            } else if self.ctrl_ui.engine != target_eng {
                                self.ctrl_ui.engine = target_eng;
                                if self.ctrl_ui.selected_camera.is_none() {
                                    if let Some(first) = self.cameras.first() {
                                        self.ctrl_ui.selected_camera = Some(first.index);
                                        self.ctrl_ui.selected_camera_sym =
                                            Some(first.symbolic_link.clone());
                                    }
                                }
                                reload_changed = true;
                                changed = true;
                            }
                        }
                    }

                    if let Some(preset_u8) = cfg.gpu_preset {
                        let p = GpuPreset::from_u8(preset_u8);
                        if self.ctrl_ui.gpu_preset != p {
                            self.ctrl_ui.gpu_preset = p;
                            changed = true;
                        }
                    }

                    if let Some(slot_u8) = cfg.profile_slot {
                        let slot = (slot_u8 as usize).min(2);
                        if self.ctrl_ui.profile_slot != slot {
                            self.ctrl_ui.profile_slot = slot;
                            changed = true;
                        }
                    }

                    if let Some(body_on) = cfg.body_hands_enabled {
                        if body_on && !self.model_status.body_ready && !self.downloading_body {
                            self.handle_action(HitAction::DownloadBodyModels);
                        }
                        if self.ctrl_ui.body_hands_enabled != body_on {
                            self.ctrl_ui.body_hands_enabled = body_on;
                            changed = true;
                        }
                    }

                    if let Some(audio_on) = cfg.audio_lips_enabled {
                        if self.ctrl_ui.signal_cfg.audio_lips_enabled != audio_on {
                            self.ctrl_ui.signal_cfg.audio_lips_enabled = audio_on;
                            cfg_changed = true;
                            changed = true;
                        }
                    }

                    if let Some(freeze_on) = cfg.freeze_privacy {
                        if self.ctrl_ui.signal_cfg.privacy_rest_mode != freeze_on {
                            self.ctrl_ui.signal_cfg.privacy_rest_mode = freeze_on;
                            cfg_changed = true;
                            changed = true;
                        }
                    }

                    if changed {
                        if reload_changed {
                            self.ctrl_ui.reload_seq = self.ctrl_ui.reload_seq.wrapping_add(1);
                            self.last_cam_sent_no = 0;
                        }
                        if cfg_changed {
                            self.ctrl_ui.cfg_seq = self.ctrl_ui.cfg_seq.wrapping_add(1);
                        }
                        self.sync_control();
                        self.persist_settings();
                    }
                }
            }
        }
        false
    }

    fn persist_settings(&mut self) {
        self.settings.use_synthetic_source = self.ctrl_ui.selected_camera.is_none();
        if let Some(idx) = self.ctrl_ui.selected_camera {
            if let Some(c) = self.cameras.iter().find(|c| c.index == idx) {
                self.settings.camera_symbolic_link = Some(c.symbolic_link.clone());
                self.settings.camera_name = Some(c.name.clone());
            }
        }
        self.settings.engine = self.ctrl_ui.engine as u8;
        self.settings.gpu_preset = self.ctrl_ui.gpu_preset as u8;
        self.settings.overlay_mode = self.overlay_mode as u8;
        self.settings.profile_slot = self.ctrl_ui.profile_slot as u8;
        self.settings.body_hands_enabled = self.ctrl_ui.body_hands_enabled;
        self.settings.preview_enabled = self.ctrl_ui.preview_enabled;
        self.settings.signal_cfg = self.ctrl_ui.signal_cfg.clone();
        self.settings.out_shm = self.ctrl_ui.out_shm;
        self.settings.out_warudo = self.ctrl_ui.out_warudo;
        self.settings.out_ifacial = self.ctrl_ui.out_ifacial;
        self.settings.out_vmc = self.ctrl_ui.out_vmc;
        self.settings.out_vts = self.ctrl_ui.out_vts;
        self.settings.out_vrchat = self.ctrl_ui.out_vrchat;
        self.settings.out_laminar = self.ctrl_ui.out_laminar;
        let _ = self.settings.save_default();
    }

    fn sync_control(&mut self) {
        let mut g = self.worker.control.lock().unwrap();
        let rec = g.recenter_req;
        let cal = g.calibrate_req;
        let cph = g.calibrate_phonetics_req;
        let ptr = g.phonetic_trigger_req;
        let psk = g.phonetic_skip_req;
        let ccl = g.cancel_cal_req;
        let rst = g.reset_cal_req;
        *g = self.ctrl_ui.clone();
        g.recenter_req = rec;
        g.calibrate_req = cal;
        g.calibrate_phonetics_req = cph;
        g.phonetic_trigger_req = ptr;
        g.phonetic_skip_req = psk;
        g.cancel_cal_req = ccl;
        g.reset_cal_req = rst;
    }

    fn bump_cfg_and_sync(&mut self) {
        self.ctrl_ui.cfg_seq = self.ctrl_ui.cfg_seq.wrapping_add(1);
        self.sync_control();
    }

    fn refresh_cameras(&mut self) {
        self.cameras = enumerate_cameras().unwrap_or_default();
        self.cam_page_offset = 0;
        self.model_status = inspect_models();
        self.set_toast(format!("Found {} camera(s)", self.cameras.len()));
    }

    fn apply_slider_at(&mut self, action: HitAction, rect: RectF, x: f32) {
        let norm = ((x - rect.left) / rect.width().max(1.0)).clamp(0.0, 1.0);
        match action {
            HitAction::SliderSmoothing => {
                self.ctrl_ui.signal_cfg.smoothing = norm;
            }
            HitAction::SliderExpressive => {
                self.ctrl_ui.signal_cfg.expressiveness_gain = 0.5 + norm * 1.5;
            }
            _ => return,
        }
        self.bump_cfg_and_sync();
    }

    fn handle_action(&mut self, action: HitAction) {
        match action {
            HitAction::HideToTray => {
                self.hide_to_background();
                return;
            }
            HitAction::Minimize => unsafe {
                let _ = ShowWindow(self.hwnd, SW_MINIMIZE);
                return;
            },
            HitAction::Maximize => unsafe {
                let zoomed = IsZoomed(self.hwnd).as_bool();
                let _ = ShowWindow(self.hwnd, if zoomed { SW_RESTORE } else { SW_MAXIMIZE });
                return;
            },
            HitAction::Close => unsafe {
                let _ = PostMessageW(self.hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
                return;
            },
            HitAction::SelectSource(sel) => {
                self.ctrl_ui.selected_camera = sel;
                self.ctrl_ui.selected_camera_sym = sel.and_then(|idx| {
                    self.cameras
                        .iter()
                        .find(|c| c.index == idx)
                        .map(|c| c.symbolic_link.clone())
                });
                if sel.is_none() {
                    self.ctrl_ui.engine = EngineKind::Synthetic;
                } else if self.ctrl_ui.engine == EngineKind::Synthetic
                    && self.model_status.fast_ready
                {
                    self.ctrl_ui.engine = EngineKind::FastOnnx;
                }
                self.ctrl_ui.reload_seq = self.ctrl_ui.reload_seq.wrapping_add(1);
                self.last_cam_sent_no = 0;
                self.sync_control();
                self.persist_settings();
            }
            HitAction::RefreshCameras => {
                self.refresh_cameras();
            }
            HitAction::CycleMoreCameras => {
                if self.cameras.len() > 2 {
                    self.cam_page_offset = (self.cam_page_offset + 2) % self.cameras.len();
                }
            }
            HitAction::SelectEngine(kind) => {
                self.ctrl_ui.engine = kind;
                if kind == EngineKind::Synthetic {
                    self.ctrl_ui.selected_camera = None;
                    self.ctrl_ui.selected_camera_sym = None;
                } else if self.ctrl_ui.selected_camera.is_none() {
                    if let Some(first) = self.cameras.first() {
                        self.ctrl_ui.selected_camera = Some(first.index);
                        self.ctrl_ui.selected_camera_sym = Some(first.symbolic_link.clone());
                    }
                }
                self.ctrl_ui.reload_seq = self.ctrl_ui.reload_seq.wrapping_add(1);
                self.sync_control();
                self.persist_settings();
            }
            HitAction::SelectGpuPreset(preset) => {
                self.ctrl_ui.gpu_preset = preset;
                self.sync_control();
                self.persist_settings();
            }
            HitAction::DownloadFastModels => {
                if !self.downloading_fast {
                    self.downloading_fast = true;
                    self.set_toast("Downloading verified Fast ONNX pack...");
                    let (tx, rx) = std::sync::mpsc::channel();
                    self.download_fast_rx = Some(rx);
                    thread::spawn(move || {
                        let _ = tx.send(download_fast_pack());
                    });
                }
            }
            HitAction::DownloadBodyModels => {
                if !self.downloading_body {
                    self.downloading_body = true;
                    self.set_toast("Downloading verified Body & Hands pack...");
                    let (tx, rx) = std::sync::mpsc::channel();
                    self.download_body_rx = Some(rx);
                    thread::spawn(move || {
                        let _ = tx.send(download_body_pack());
                    });
                }
            }
            HitAction::DownloadGnmModels => {
                if !self.downloading_gnm {
                    let total_bytes = gnm_pack_total_bytes();
                    self.gnm_dl_done.store(0, Ordering::Relaxed);
                    self.gnm_dl_total.store(total_bytes, Ordering::Relaxed);
                    self.downloading_gnm = true;
                    self.set_toast(format!(
                        "Downloading GNM Pro pack (~{} MB)...",
                        (total_bytes / (1024 * 1024)).max(1)
                    ));
                    let need_fast = !self.model_status.fast_ready;
                    let done_c = self.gnm_dl_done.clone();
                    let total_c = self.gnm_dl_total.clone();
                    let (tx, rx) = std::sync::mpsc::channel();
                    self.download_gnm_rx = Some(rx);
                    thread::spawn(move || {
                        let res = (|| -> DownloadResult {
                            if need_fast {
                                let _ = download_fast_pack()?;
                            }
                            download_gnm_pack_with_progress(|done, total| {
                                done_c.store(done, Ordering::Relaxed);
                                total_c.store(total, Ordering::Relaxed);
                            })
                        })();
                        let _ = tx.send(res);
                    });
                }
            }
            HitAction::ToggleBodyHands => {
                self.ctrl_ui.body_hands_enabled = !self.ctrl_ui.body_hands_enabled;
                self.sync_control();
                self.persist_settings();
            }
            HitAction::ToggleAudioLips => {
                self.ctrl_ui.signal_cfg.audio_lips_enabled =
                    !self.ctrl_ui.signal_cfg.audio_lips_enabled;
                let on = self.ctrl_ui.signal_cfg.audio_lips_enabled;
                self.bump_cfg_and_sync();
                self.persist_settings();
                self.set_toast(if on {
                    "Audio-assisted lip sync enabled (local only)"
                } else {
                    "Audio-assisted lip sync disabled"
                });
            }
            HitAction::TogglePreview => {
                self.ctrl_ui.preview_enabled = !self.ctrl_ui.preview_enabled;
                self.sync_control();
                self.persist_settings();
            }
            HitAction::SelectProfile(slot) => {
                self.ctrl_ui.profile_slot = slot.min(2);
                self.sync_control();
                self.persist_settings();
                self.set_toast(format!(
                    "Calibration slot P{}",
                    self.ctrl_ui.profile_slot + 1
                ));
            }
            HitAction::StartCalibrate => {
                if self.ctrl_ui.engine == EngineKind::Synthetic
                    || self.ctrl_ui.selected_camera.is_none()
                {
                    self.set_toast("Select a camera + Fast/GNM before calibrating");
                } else {
                    let mut g = self.worker.control.lock().unwrap();
                    if self.snap_ui.cal_active && !self.snap_ui.cal_phonetics_active {
                        g.cancel_cal_req = true;
                    } else {
                        g.calibrate_req = true;
                    }
                }
            }
            HitAction::StartPhoneticCal => {
                if self.ctrl_ui.engine == EngineKind::Synthetic
                    || self.ctrl_ui.selected_camera.is_none()
                {
                    self.set_toast("Select a camera + Fast/GNM before phonetics");
                } else {
                    let mut g = self.worker.control.lock().unwrap();
                    if self.snap_ui.cal_phonetics_active {
                        g.cancel_cal_req = true;
                    } else {
                        g.calibrate_phonetics_req = true;
                    }
                }
            }
            HitAction::TriggerPhoneticCapture => {
                if self.snap_ui.cal_phonetics_active && !self.snap_ui.cal_phonetics_recording {
                    self.worker.control.lock().unwrap().phonetic_trigger_req = true;
                }
            }
            HitAction::SkipPhoneticStep => {
                if self.snap_ui.cal_phonetics_active {
                    self.worker.control.lock().unwrap().phonetic_skip_req = true;
                }
            }
            HitAction::Recenter => {
                self.worker.control.lock().unwrap().recenter_req = true;
                self.set_toast("Recentered neutral pose");
            }
            HitAction::ResetCalibration => {
                self.worker.control.lock().unwrap().reset_cal_req = true;
                self.set_toast(format!(
                    "Cleared calibration slot P{}",
                    self.ctrl_ui.profile_slot + 1
                ));
            }
            HitAction::ToggleBlinkLock => {
                self.ctrl_ui.signal_cfg.blink_lock_enabled =
                    !self.ctrl_ui.signal_cfg.blink_lock_enabled;
                self.bump_cfg_and_sync();
                self.persist_settings();
            }
            HitAction::ToggleDriftGuard => {
                self.ctrl_ui.signal_cfg.auto_drift_enabled =
                    !self.ctrl_ui.signal_cfg.auto_drift_enabled;
                self.bump_cfg_and_sync();
                self.persist_settings();
            }
            HitAction::ToggleLossRecovery => {
                self.ctrl_ui.signal_cfg.tracking_loss_recovery =
                    !self.ctrl_ui.signal_cfg.tracking_loss_recovery;
                self.bump_cfg_and_sync();
                self.persist_settings();
            }
            HitAction::ToggleLimiter => {
                self.ctrl_ui.signal_cfg.anatomical_limiter =
                    !self.ctrl_ui.signal_cfg.anatomical_limiter;
                self.bump_cfg_and_sync();
                self.persist_settings();
            }
            HitAction::ToggleMirror => {
                self.ctrl_ui.signal_cfg.mirror_x = !self.ctrl_ui.signal_cfg.mirror_x;
                self.bump_cfg_and_sync();
                self.persist_settings();
            }
            HitAction::ToggleOutShm => {
                self.ctrl_ui.out_shm = !self.ctrl_ui.out_shm;
                self.sync_control();
                self.persist_settings();
            }
            HitAction::ToggleOutWarudo => {
                self.ctrl_ui.out_warudo = !self.ctrl_ui.out_warudo;
                self.sync_control();
                self.persist_settings();
            }
            HitAction::ToggleOutIfacial => {
                self.ctrl_ui.out_ifacial = !self.ctrl_ui.out_ifacial;
                self.sync_control();
                self.persist_settings();
            }
            HitAction::ToggleOutVmc => {
                self.ctrl_ui.out_vmc = !self.ctrl_ui.out_vmc;
                self.sync_control();
                self.persist_settings();
            }
            HitAction::ToggleOutVts => {
                self.ctrl_ui.out_vts = !self.ctrl_ui.out_vts;
                self.sync_control();
                self.persist_settings();
            }
            HitAction::ToggleOutVrchat => {
                self.ctrl_ui.out_vrchat = !self.ctrl_ui.out_vrchat;
                self.sync_control();
                self.persist_settings();
            }
            HitAction::ToggleOutLaminar => {
                self.ctrl_ui.out_laminar = !self.ctrl_ui.out_laminar;
                self.sync_control();
                self.persist_settings();
            }
            HitAction::CycleOverlayMode => {
                self.overlay_mode = self.overlay_mode.next();
                self.persist_settings();
            }
            HitAction::ToggleFreeze => {
                self.ctrl_ui.signal_cfg.privacy_rest_mode =
                    !self.ctrl_ui.signal_cfg.privacy_rest_mode;
                let frozen = self.ctrl_ui.signal_cfg.privacy_rest_mode;
                self.bump_cfg_and_sync();
                self.persist_settings();
                self.set_toast(if frozen {
                    "Privacy rest mode ON (Ctrl+Shift+F9)"
                } else {
                    "Tracking resumed"
                });
            }
            HitAction::SliderSmoothing | HitAction::SliderExpressive => {}
        }
        unsafe {
            let _ = InvalidateRect(self.hwnd, None, false);
        }
    }

    fn tick(&mut self) {
        if self.drain_warudo_control() {
            return;
        }
        if let Some(ref rx) = self.download_fast_rx {
            if let Ok(res) = rx.try_recv() {
                self.downloading_fast = false;
                self.download_fast_rx = None;
                self.model_status = inspect_models();
                match res {
                    Ok(files) => {
                        self.set_toast(format!("Fast pack verified ({} files)", files.len()));
                        if self.model_status.fast_ready && self.ctrl_ui.selected_camera.is_some() {
                            self.ctrl_ui.engine = EngineKind::FastOnnx;
                            self.ctrl_ui.reload_seq = self.ctrl_ui.reload_seq.wrapping_add(1);
                            self.sync_control();
                            self.persist_settings();
                        }
                    }
                    Err(e) => self.set_toast(format!("Fast pack error: {e}")),
                }
            }
        }
        if let Some(ref rx) = self.download_body_rx {
            if let Ok(res) = rx.try_recv() {
                self.downloading_body = false;
                self.download_body_rx = None;
                self.model_status = inspect_models();
                match res {
                    Ok(files) => {
                        self.set_toast(format!("Body & Hands verified ({} files)", files.len()));
                        self.ctrl_ui.reload_seq = self.ctrl_ui.reload_seq.wrapping_add(1);
                        self.sync_control();
                    }
                    Err(e) => self.set_toast(format!("Body pack error: {e}")),
                }
            }
        }
        if let Some(ref rx) = self.download_gnm_rx {
            if let Ok(res) = rx.try_recv() {
                self.downloading_gnm = false;
                self.download_gnm_rx = None;
                self.model_status = inspect_models();
                match res {
                    Ok(_) => {
                        self.set_toast("GNM Pro pack verified & active!");
                        if self.model_status.gnm_ready && self.ctrl_ui.selected_camera.is_some() {
                            self.ctrl_ui.engine = EngineKind::GnmPro;
                            self.ctrl_ui.reload_seq = self.ctrl_ui.reload_seq.wrapping_add(1);
                            self.sync_control();
                            self.persist_settings();
                        }
                    }
                    Err(e) => self.set_toast(format!("GNM Pro download error: {e}")),
                }
            }
        }

        // Skip UI bitmap uploads and repaints while hidden in tray or minimized (~0% UI overhead).
        if unsafe { !IsWindowVisible(self.hwnd).as_bool() || IsIconic(self.hwnd).as_bool() } {
            return;
        }

        self.snap_ui = self.worker.snapshot.lock().unwrap().clone();
        if self.ctrl_ui.signal_cfg.privacy_rest_mode {
            self.d2d.clear_camera_bitmap();
            self.last_cam_sent_no = 0;
        } else if self.ctrl_ui.preview_enabled && self.ctrl_ui.engine != EngineKind::Synthetic {
            if let Some(ref cf) = self.snap_ui.latest_cam {
                if cf.frame_number != self.last_cam_sent_no {
                    self.d2d
                        .update_camera_bgra(cf.width, cf.height, cf.stride, &cf.bgra);
                    self.last_cam_sent_no = cf.frame_number;
                }
            }
        }
        unsafe {
            let _ = InvalidateRect(self.hwnd, None, false);
        }
    }

    fn render(&mut self) {
        if self.client_w_px <= 0 || self.client_h_px <= 0 {
            return;
        }
        if self
            .d2d
            .ensure_target(self.hwnd, self.client_w_px as u32, self.client_h_px as u32)
            .is_err()
        {
            return;
        }
        if !self.d2d.begin_draw() {
            return;
        }

        self.hit_zones.clear();
        let cw = self.cw();
        let ch = self.ch();
        let is_max = unsafe { IsZoomed(self.hwnd).as_bool() };
        let hov = self.hover_action;

        // ----- Frameless Title Bar -----
        self.d2d.draw_app_icon(14.0, 9.0, 22.0);
        self.d2d.draw_text(
            "KESTREL STUDIO",
            RectF::new(44.0, 0.0, 175.0, TITLEBAR_H),
            COL_HI,
            &self.d2d.fonts.title_bar,
            Align::Left,
        );
        self.d2d.draw_chip(
            RectF::new(166.0, 11.0, 214.0, 29.0),
            &format!("v{APP_VERSION}"),
            COL_ACCENT_TINT,
            COL_ACCENT,
        );

        let rt_badge = if self.rt_info.directml_available {
            "DirectML GPU"
        } else if self.rt_info.loaded {
            "ONNX CPU"
        } else {
            "Synthetic"
        };
        self.d2d.draw_chip(
            RectF::new(222.0, 11.0, 316.0, 29.0),
            rt_badge,
            if self.rt_info.directml_available {
                COL_VIOLET_TINT
            } else {
                COL_WASH
            },
            if self.rt_info.directml_available {
                COL_VIOLET_TEXT
            } else {
                COL_MID
            },
        );

        if let Some(toast) = self.active_toast() {
            self.d2d.draw_text(
                toast,
                RectF::new(
                    330.0,
                    0.0,
                    (cw - CAPTION_BTN_W * 4.0 - 12.0).max(330.0),
                    TITLEBAR_H,
                ),
                COL_ACCENT,
                &self.d2d.fonts.small,
                Align::Right,
            );
        }

        let tray_r = RectF::new(
            cw - CAPTION_BTN_W * 4.0,
            0.0,
            cw - CAPTION_BTN_W * 3.0,
            TITLEBAR_H,
        );
        let min_r = RectF::new(
            cw - CAPTION_BTN_W * 3.0,
            0.0,
            cw - CAPTION_BTN_W * 2.0,
            TITLEBAR_H,
        );
        let max_r = RectF::new(
            cw - CAPTION_BTN_W * 2.0,
            0.0,
            cw - CAPTION_BTN_W,
            TITLEBAR_H,
        );
        let cls_r = RectF::new(cw - CAPTION_BTN_W, 0.0, cw, TITLEBAR_H);
        let cap_hov = match hov {
            Some(HitAction::HideToTray) => Some(3),
            Some(HitAction::Minimize) => Some(0),
            Some(HitAction::Maximize) => Some(1),
            Some(HitAction::Close) => Some(2),
            _ => None,
        };
        self.d2d
            .draw_caption_icons(tray_r, min_r, max_r, cls_r, is_max, cap_hov);
        self.hit_zones.push(HitZone {
            rect: tray_r,
            action: HitAction::HideToTray,
        });
        self.hit_zones.push(HitZone {
            rect: min_r,
            action: HitAction::Minimize,
        });
        self.hit_zones.push(HitZone {
            rect: max_r,
            action: HitAction::Maximize,
        });
        self.hit_zones.push(HitZone {
            rect: cls_r,
            action: HitAction::Close,
        });

        // ----- Left Sidebar -----
        let sb_x = 12.0;
        let sb_w = SIDEBAR_W - 24.0;
        let mut y = TITLEBAR_H + 4.0;

        // SOURCE
        self.d2d.draw_text(
            "SOURCE",
            RectF::new(sb_x, y, sb_x + 110.0, y + 17.0),
            COL_LO,
            &self.d2d.fonts.section,
            Align::Left,
        );
        let ref_r = RectF::new(sb_x + sb_w - 54.0, y - 1.0, sb_x + sb_w, y + 18.0);
        self.d2d.fill_and_stroke_round_rect(
            ref_r,
            6.0,
            if hov == Some(HitAction::RefreshCameras) {
                COL_WASH_HOVER
            } else {
                COL_RAISED
            },
            COL_LINE,
        );
        self.d2d.draw_text(
            "Refresh",
            ref_r,
            COL_MID,
            &self.d2d.fonts.small,
            Align::Center,
        );
        self.hit_zones.push(HitZone {
            rect: ref_r,
            action: HitAction::RefreshCameras,
        });
        if self.cameras.len() > 2 {
            let more_r = RectF::new(sb_x + sb_w - 106.0, y - 1.0, sb_x + sb_w - 58.0, y + 18.0);
            self.d2d.fill_and_stroke_round_rect(
                more_r,
                6.0,
                if hov == Some(HitAction::CycleMoreCameras) {
                    COL_WASH_HOVER
                } else {
                    COL_RAISED
                },
                COL_LINE,
            );
            self.d2d.draw_text(
                "More",
                more_r,
                COL_MID,
                &self.d2d.fonts.small,
                Align::Center,
            );
            self.hit_zones.push(HitZone {
                rect: more_r,
                action: HitAction::CycleMoreCameras,
            });
        }
        y += 20.0;

        let syn_sel = self.ctrl_ui.selected_camera.is_none();
        let syn_r = RectF::new(sb_x, y, sb_x + sb_w, y + 23.0);
        self.d2d.fill_and_stroke_round_rect(
            syn_r,
            6.0,
            if syn_sel {
                COL_ACCENT_TINT
            } else if hov == Some(HitAction::SelectSource(None)) {
                COL_WASH_HOVER
            } else {
                COL_WASH
            },
            if syn_sel { COL_ACCENT } else { COL_LINE },
        );
        self.d2d.draw_text(
            "Synthetic Demo Rig",
            RectF::new(
                syn_r.left + 10.0,
                syn_r.top,
                syn_r.right - 8.0,
                syn_r.bottom,
            ),
            if syn_sel { COL_ACCENT } else { COL_MID },
            &self.d2d.fonts.body,
            Align::Left,
        );
        self.hit_zones.push(HitZone {
            rect: syn_r,
            action: HitAction::SelectSource(None),
        });
        y += 26.0;

        for cam in self.cameras.iter().skip(self.cam_page_offset).take(2) {
            let sel = self.ctrl_ui.selected_camera == Some(cam.index);
            let act = HitAction::SelectSource(Some(cam.index));
            let r = RectF::new(sb_x, y, sb_x + sb_w, y + 23.0);
            self.d2d.fill_and_stroke_round_rect(
                r,
                6.0,
                if sel {
                    COL_ACCENT_TINT
                } else if hov == Some(act) {
                    COL_WASH_HOVER
                } else {
                    COL_WASH
                },
                if sel { COL_ACCENT } else { COL_LINE },
            );
            self.d2d.draw_text(
                &cam.name,
                RectF::new(r.left + 10.0, r.top, r.right - 8.0, r.bottom),
                if sel { COL_ACCENT } else { COL_HI },
                &self.d2d.fonts.body,
                Align::Left,
            );
            self.hit_zones.push(HitZone {
                rect: r,
                action: act,
            });
            y += 26.0;
        }

        y += 4.0;
        // ENGINE & GPU BUDGET
        self.d2d.draw_text(
            "ENGINE",
            RectF::new(sb_x, y, sb_x + sb_w, y + 16.0),
            COL_LO,
            &self.d2d.fonts.section,
            Align::Left,
        );
        y += 17.0;

        let eng_w = (sb_w - 8.0) / 3.0;
        for (i, (label, kind)) in [
            ("Demo", EngineKind::Synthetic),
            ("Fast", EngineKind::FastOnnx),
            ("GNM Pro", EngineKind::GnmPro),
        ]
        .iter()
        .enumerate()
        {
            let ex = sb_x + i as f32 * (eng_w + 4.0);
            let er = RectF::new(ex, y, ex + eng_w, y + 22.0);
            let sel = self.ctrl_ui.engine == *kind;
            let act = HitAction::SelectEngine(*kind);
            self.d2d.fill_and_stroke_round_rect(
                er,
                6.0,
                if sel {
                    COL_NAV_ACTIVE
                } else if hov == Some(act) {
                    COL_WASH_HOVER
                } else {
                    COL_WASH
                },
                if sel { COL_ACCENT } else { COL_LINE },
            );
            self.d2d.draw_text(
                label,
                er,
                if sel { COL_HI } else { COL_MID },
                &self.d2d.fonts.small,
                Align::Center,
            );
            self.hit_zones.push(HitZone {
                rect: er,
                action: act,
            });
        }
        y += 25.0;

        // GPU Budget Preset row
        self.d2d.draw_text(
            "GPU",
            RectF::new(sb_x, y, sb_x + 34.0, y + 20.0),
            COL_LO,
            &self.d2d.fonts.small,
            Align::Left,
        );
        let gp_x0 = sb_x + 36.0;
        let gp_w = (sb_w - 36.0 - 9.0) / 4.0;
        for (i, preset) in [
            GpuPreset::Economy,
            GpuPreset::Balanced,
            GpuPreset::Performance,
            GpuPreset::Adaptive,
        ]
        .iter()
        .enumerate()
        {
            let px = gp_x0 + i as f32 * (gp_w + 3.0);
            let pr = RectF::new(px, y, px + gp_w, y + 20.0);
            let sel = self.ctrl_ui.gpu_preset == *preset;
            let act = HitAction::SelectGpuPreset(*preset);
            self.d2d.fill_and_stroke_round_rect(
                pr,
                5.0,
                if sel {
                    COL_ACCENT_TINT
                } else if hov == Some(act) {
                    COL_WASH_HOVER
                } else {
                    COL_WASH
                },
                if sel { COL_ACCENT } else { COL_LINE },
            );
            self.d2d.draw_text(
                preset.label(),
                pr,
                if sel { COL_ACCENT } else { COL_MID },
                &self.d2d.fonts.small,
                Align::Center,
            );
            self.hit_zones.push(HitZone {
                rect: pr,
                action: act,
            });
        }
        y += 24.0;

        if !self.model_status.fast_ready || !self.model_status.face_detector_ready {
            let dl_r = RectF::new(sb_x, y, sb_x + sb_w, y + 22.0);
            self.d2d.fill_and_stroke_round_rect(
                dl_r,
                6.0,
                if hov == Some(HitAction::DownloadFastModels) {
                    COL_ACCENT_HOVER
                } else {
                    COL_ACCENT_TINT
                },
                COL_ACCENT,
            );
            let lbl = if self.downloading_fast {
                "Downloading Fast Pack..."
            } else if !self.model_status.fast_ready {
                "Download Fast ONNX Pack"
            } else {
                "Download Face Detector"
            };
            self.d2d.draw_text(
                lbl,
                dl_r,
                if hov == Some(HitAction::DownloadFastModels) {
                    COL_ACCENT_INK
                } else {
                    COL_ACCENT
                },
                &self.d2d.fonts.small,
                Align::Center,
            );
            self.hit_zones.push(HitZone {
                rect: dl_r,
                action: HitAction::DownloadFastModels,
            });
            y += 25.0;
        }

        if (self.ctrl_ui.engine == EngineKind::GnmPro && !self.model_status.gnm_ready)
            || self.downloading_gnm
        {
            let dl_r = RectF::new(sb_x, y, sb_x + sb_w, y + 22.0);
            let done_b = self.gnm_dl_done.load(Ordering::Relaxed);
            let total_b = self
                .gnm_dl_total
                .load(Ordering::Relaxed)
                .max(gnm_pack_total_bytes())
                .max(1);
            let total_mb = (total_b as f64 / (1024.0 * 1024.0)).round() as u64;
            let done_mb = (done_b as f64 / (1024.0 * 1024.0)).floor() as u64;
            let frac = (done_b as f32 / total_b as f32).clamp(0.0, 1.0);
            self.d2d.fill_and_stroke_round_rect(
                dl_r,
                6.0,
                if hov == Some(HitAction::DownloadGnmModels) && !self.downloading_gnm {
                    COL_ACCENT_HOVER
                } else {
                    COL_ACCENT_TINT
                },
                COL_ACCENT,
            );
            if self.downloading_gnm && frac > 0.005 {
                let fill_r = RectF::new(
                    dl_r.left + 1.0,
                    dl_r.top + 1.0,
                    dl_r.left + 1.0 + (dl_r.width() - 2.0) * frac,
                    dl_r.bottom - 1.0,
                );
                self.d2d
                    .fill_round_rect(fill_r, 5.0, rgba(0x3C, 0xA0, 0xFF, 0.35));
            }
            let lbl = if self.downloading_gnm {
                format!("GNM Pro: {done_mb} / {total_mb} MB ({:.0}%)", frac * 100.0)
            } else {
                format!("Download GNM Pro Pack (~{total_mb} MB)")
            };
            self.d2d.draw_text(
                &lbl,
                dl_r,
                if hov == Some(HitAction::DownloadGnmModels) && !self.downloading_gnm {
                    COL_ACCENT_INK
                } else {
                    COL_ACCENT
                },
                &self.d2d.fonts.small,
                Align::Center,
            );
            self.hit_zones.push(HitZone {
                rect: dl_r,
                action: HitAction::DownloadGnmModels,
            });
            y += 25.0;
        }

        for (label, on, act) in [
            (
                "Body & Hands (3D)",
                self.ctrl_ui.body_hands_enabled,
                HitAction::ToggleBodyHands,
            ),
            (
                "Audio-Assisted Lips",
                self.ctrl_ui.signal_cfg.audio_lips_enabled,
                HitAction::ToggleAudioLips,
            ),
            (
                "Camera Preview",
                self.ctrl_ui.preview_enabled,
                HitAction::TogglePreview,
            ),
        ] {
            let rr = RectF::new(sb_x, y, sb_x + sb_w, y + 21.0);
            self.d2d.draw_text(
                label,
                RectF::new(sb_x, y, sb_x + sb_w - 40.0, y + 21.0),
                COL_MID,
                &self.d2d.fonts.body,
                Align::Left,
            );
            self.d2d
                .draw_switch(sb_x + sb_w - 34.0, y + 1.5, on, hov == Some(act));
            self.hit_zones.push(HitZone {
                rect: rr,
                action: act,
            });
            y += 21.0;
        }

        if self.ctrl_ui.body_hands_enabled && !self.model_status.body_ready {
            let dl_r = RectF::new(sb_x, y + 1.0, sb_x + sb_w, y + 22.0);
            self.d2d.fill_and_stroke_round_rect(
                dl_r,
                6.0,
                if hov == Some(HitAction::DownloadBodyModels) {
                    COL_ACCENT_HOVER
                } else {
                    COL_VIOLET_TINT
                },
                COL_VIOLET_TEXT,
            );
            let lbl = if self.downloading_body {
                "Downloading Body Pack..."
            } else {
                "Download Body & Hands Pack"
            };
            self.d2d.draw_text(
                lbl,
                dl_r,
                if hov == Some(HitAction::DownloadBodyModels) {
                    COL_ACCENT_INK
                } else {
                    COL_VIOLET_TEXT
                },
                &self.d2d.fonts.small,
                Align::Center,
            );
            self.hit_zones.push(HitZone {
                rect: dl_r,
                action: HitAction::DownloadBodyModels,
            });
            y += 25.0;
        }

        y += 5.0;
        // CALIBRATION & PROFILES
        self.d2d.draw_text(
            "CALIBRATION",
            RectF::new(sb_x, y, sb_x + 110.0, y + 17.0),
            COL_LO,
            &self.d2d.fonts.section,
            Align::Left,
        );
        for slot in 0..3usize {
            let sx = sb_x + sb_w - (3 - slot) as f32 * 31.0;
            let pr = RectF::new(sx, y - 1.0, sx + 28.0, y + 17.0);
            let sel = self.ctrl_ui.profile_slot == slot;
            let act = HitAction::SelectProfile(slot);
            self.d2d.fill_and_stroke_round_rect(
                pr,
                5.0,
                if sel {
                    COL_ACCENT_TINT
                } else if hov == Some(act) {
                    COL_WASH_HOVER
                } else {
                    COL_WASH
                },
                if sel { COL_ACCENT } else { COL_LINE },
            );
            self.d2d.draw_text(
                &format!("P{}", slot + 1),
                pr,
                if sel { COL_ACCENT } else { COL_MID },
                &self.d2d.fonts.small,
                Align::Center,
            );
            self.hit_zones.push(HitZone {
                rect: pr,
                action: act,
            });
        }
        y += 19.0;

        let std_cal_active = self.snap_ui.cal_active && !self.snap_ui.cal_phonetics_active;
        let cal_r = RectF::new(sb_x, y, sb_x + 76.0, y + 25.0);
        let cal_lbl = if std_cal_active {
            "Cancel"
        } else {
            "Calibrate"
        };
        self.d2d.fill_round_rect(
            cal_r,
            6.0,
            if std_cal_active {
                COL_CRIMSON
            } else if self.ctrl_ui.engine == EngineKind::Synthetic {
                COL_RAISED
            } else if hov == Some(HitAction::StartCalibrate) {
                COL_ACCENT_HOVER
            } else {
                COL_ACCENT
            },
        );
        self.d2d.draw_text(
            cal_lbl,
            cal_r,
            if std_cal_active {
                COL_HI
            } else if self.ctrl_ui.engine == EngineKind::Synthetic {
                COL_LO
            } else {
                COL_ACCENT_INK
            },
            &self.d2d.fonts.small,
            Align::Center,
        );
        self.hit_zones.push(HitZone {
            rect: cal_r,
            action: HitAction::StartCalibrate,
        });

        let ph_active = self.snap_ui.cal_phonetics_active;
        let ph_r = RectF::new(sb_x + 80.0, y, sb_x + 152.0, y + 25.0);
        let ph_lbl = if ph_active {
            "Cancel"
        } else if self.snap_ui.phonetics_calibrated {
            "Phonetics ✓"
        } else {
            "Phonetics"
        };
        self.d2d.fill_and_stroke_round_rect(
            ph_r,
            6.0,
            if ph_active {
                COL_CRIMSON
            } else if hov == Some(HitAction::StartPhoneticCal) {
                COL_WASH_HOVER
            } else if self.snap_ui.phonetics_calibrated {
                COL_VIOLET_TINT
            } else {
                COL_RAISED
            },
            if ph_active {
                COL_CRIMSON
            } else if self.snap_ui.phonetics_calibrated {
                COL_VIOLET_TEXT
            } else {
                COL_LINE_STRONG
            },
        );
        self.d2d.draw_text(
            ph_lbl,
            ph_r,
            if ph_active {
                COL_HI
            } else if self.ctrl_ui.engine == EngineKind::Synthetic {
                COL_LO
            } else if self.snap_ui.phonetics_calibrated {
                COL_VIOLET_TEXT
            } else {
                COL_HI
            },
            &self.d2d.fonts.small,
            Align::Center,
        );
        self.hit_zones.push(HitZone {
            rect: ph_r,
            action: HitAction::StartPhoneticCal,
        });

        let rec_r = RectF::new(sb_x + 156.0, y, sb_x + 212.0, y + 25.0);
        self.d2d.fill_and_stroke_round_rect(
            rec_r,
            6.0,
            if hov == Some(HitAction::Recenter) {
                COL_WASH_HOVER
            } else {
                COL_RAISED
            },
            COL_LINE_STRONG,
        );
        self.d2d.draw_text(
            "Recenter",
            rec_r,
            COL_HI,
            &self.d2d.fonts.small,
            Align::Center,
        );
        self.hit_zones.push(HitZone {
            rect: rec_r,
            action: HitAction::Recenter,
        });

        let rst_r = RectF::new(sb_x + 216.0, y, sb_x + sb_w, y + 25.0);
        self.d2d.fill_and_stroke_round_rect(
            rst_r,
            6.0,
            if hov == Some(HitAction::ResetCalibration) {
                COL_WASH_HOVER
            } else {
                COL_RAISED
            },
            COL_LINE,
        );
        self.d2d.draw_text(
            "Reset",
            rst_r,
            COL_MID,
            &self.d2d.fonts.small,
            Align::Center,
        );
        self.hit_zones.push(HitZone {
            rect: rst_r,
            action: HitAction::ResetCalibration,
        });
        y += 29.0;

        for (label, on, act) in [
            (
                "Blink Lock",
                self.ctrl_ui.signal_cfg.blink_lock_enabled,
                HitAction::ToggleBlinkLock,
            ),
            (
                "RBF Drift Guard",
                self.ctrl_ui.signal_cfg.auto_drift_enabled,
                HitAction::ToggleDriftGuard,
            ),
            (
                "Loss Recovery",
                self.ctrl_ui.signal_cfg.tracking_loss_recovery,
                HitAction::ToggleLossRecovery,
            ),
            (
                "Anatomical Limiter",
                self.ctrl_ui.signal_cfg.anatomical_limiter,
                HitAction::ToggleLimiter,
            ),
            (
                "Mirror View",
                self.ctrl_ui.signal_cfg.mirror_x,
                HitAction::ToggleMirror,
            ),
        ] {
            let rr = RectF::new(sb_x, y, sb_x + sb_w, y + 20.5);
            self.d2d.draw_text(
                label,
                RectF::new(sb_x, y, sb_x + sb_w - 40.0, y + 20.5),
                COL_MID,
                &self.d2d.fonts.body,
                Align::Left,
            );
            self.d2d
                .draw_switch(sb_x + sb_w - 34.0, y + 1.2, on, hov == Some(act));
            self.hit_zones.push(HitZone {
                rect: rr,
                action: act,
            });
            y += 21.0;
        }

        y += 2.0;
        let sm_norm = self.ctrl_ui.signal_cfg.smoothing;
        self.d2d.draw_text(
            &format!("Smoothing  {:.0}%", sm_norm * 100.0),
            RectF::new(sb_x, y, sb_x + sb_w, y + 14.0),
            COL_MID,
            &self.d2d.fonts.small,
            Align::Left,
        );
        y += 13.0;
        let sm_r = RectF::new(sb_x, y, sb_x + sb_w, y + 14.0);
        self.d2d
            .draw_slider(sm_r, sm_norm, hov == Some(HitAction::SliderSmoothing));
        self.hit_zones.push(HitZone {
            rect: sm_r,
            action: HitAction::SliderSmoothing,
        });
        y += 16.0;

        let ex_val = self.ctrl_ui.signal_cfg.expressiveness_gain;
        let ex_norm = ((ex_val - 0.5) / 1.5).clamp(0.0, 1.0);
        self.d2d.draw_text(
            &format!("Expressive  {ex_val:.2}x"),
            RectF::new(sb_x, y, sb_x + sb_w, y + 14.0),
            COL_MID,
            &self.d2d.fonts.small,
            Align::Left,
        );
        y += 13.0;
        let ex_r = RectF::new(sb_x, y, sb_x + sb_w, y + 14.0);
        self.d2d
            .draw_slider(ex_r, ex_norm, hov == Some(HitAction::SliderExpressive));
        self.hit_zones.push(HitZone {
            rect: ex_r,
            action: HitAction::SliderExpressive,
        });
        y += 19.0;

        // OUTPUTS
        if y + 80.0 < ch - 4.0 {
            self.d2d.draw_text(
                "OUTPUTS",
                RectF::new(sb_x, y, sb_x + sb_w, y + 16.0),
                COL_LO,
                &self.d2d.fonts.section,
                Align::Left,
            );
            y += 17.0;
            let h = self.snap_ui.health;
            for (label, on, h_code, act) in [
                (
                    "SDK Shared Mem",
                    self.ctrl_ui.out_shm,
                    h.shm,
                    HitAction::ToggleOutShm,
                ),
                (
                    "Warudo Tracker :49990",
                    self.ctrl_ui.out_warudo,
                    h.warudo,
                    HitAction::ToggleOutWarudo,
                ),
                (
                    "iFacialMocap :49983",
                    self.ctrl_ui.out_ifacial,
                    h.ifacial,
                    HitAction::ToggleOutIfacial,
                ),
                (
                    "VMC OSC :39539",
                    self.ctrl_ui.out_vmc,
                    h.vmc,
                    HitAction::ToggleOutVmc,
                ),
                (
                    "VTube Studio :8001",
                    self.ctrl_ui.out_vts,
                    h.vts,
                    HitAction::ToggleOutVts,
                ),
                (
                    "VRChat OSC :9000",
                    self.ctrl_ui.out_vrchat,
                    h.vrchat,
                    HitAction::ToggleOutVrchat,
                ),
                (
                    "Laminar Passthrough",
                    self.ctrl_ui.out_laminar,
                    h.laminar,
                    HitAction::ToggleOutLaminar,
                ),
            ] {
                if y + 19.0 > ch - 3.0 {
                    break;
                }
                let rr = RectF::new(sb_x, y, sb_x + sb_w, y + 19.0);
                self.d2d
                    .fill_circle(sb_x + 4.0, y + 9.5, 2.8, health_color(h_code));
                self.d2d.draw_text(
                    label,
                    RectF::new(sb_x + 12.0, y, sb_x + sb_w - 40.0, y + 19.0),
                    COL_MID,
                    &self.d2d.fonts.body,
                    Align::Left,
                );
                self.d2d
                    .draw_switch(sb_x + sb_w - 34.0, y + 0.5, on, hov == Some(act));
                self.hit_zones.push(HitZone {
                    rect: rr,
                    action: act,
                });
                y += 19.5;
            }
        }

        // ----- Main Workspace Panel (`rounded-tl-2xl`) -----
        let panel_r = RectF::new(SIDEBAR_W, TITLEBAR_H, cw, ch);
        self.d2d
            .draw_rounded_tl_panel(panel_r, PANEL_RADIUS, COL_PANEL, COL_LINE);

        let vp_r = RectF::new(
            panel_r.left + 16.0,
            panel_r.top + 16.0,
            panel_r.right - 16.0,
            (panel_r.bottom - BOTTOM_H - 10.0).max(panel_r.top + 60.0),
        );
        self.d2d
            .fill_and_stroke_round_rect(vp_r, 12.0, COL_RAISED, COL_LINE);

        let f = &self.snap_ui.frame;
        let is_live_engine = self.ctrl_ui.engine != EngineKind::Synthetic;
        let show_cam = is_live_engine
            && self.ctrl_ui.preview_enabled
            && self.ctrl_ui.selected_camera.is_some();

        let drawn_cam_rect = if show_cam {
            self.d2d
                .draw_camera_bitmap(vp_r, self.ctrl_ui.signal_cfg.mirror_x, 0.90)
        } else {
            None
        };

        if let (Some(cam_r), Some(ref ov)) = (drawn_cam_rect, &self.snap_ui.overlay) {
            draw_live_camera_overlay(
                &self.d2d,
                cam_r,
                vp_r,
                ov,
                f,
                self.ctrl_ui.signal_cfg.mirror_x,
                self.overlay_mode,
            );
        } else {
            let live_missing = is_live_engine && self.snap_ui.engine_error.is_some();
            draw_3d_synthetic_rig(&self.d2d, vp_r, f, live_missing, self.overlay_mode);
        }

        // Diagnostic card when live engine is unavailable, downloading GNM Pro, or camera offline.
        if is_live_engine
            && (self.snap_ui.engine_error.is_some()
                || self.ctrl_ui.selected_camera.is_none()
                || (self.downloading_gnm && self.ctrl_ui.engine == EngineKind::GnmPro))
        {
            let is_gnm_dl = self.downloading_gnm && self.ctrl_ui.engine == EngineKind::GnmPro;
            let msg_owned: String;
            let msg = if is_gnm_dl {
                let done_b = self.gnm_dl_done.load(Ordering::Relaxed);
                let total_b = self
                    .gnm_dl_total
                    .load(Ordering::Relaxed)
                    .max(gnm_pack_total_bytes())
                    .max(1);
                let pct = (done_b as f64 / total_b as f64 * 100.0).clamp(0.0, 100.0);
                msg_owned = format!(
                    "Downloading verified Google GNM Pro v4 pack... {} / {} MB ({pct:.0}%)",
                    done_b / (1024 * 1024),
                    (total_b as f64 / (1024.0 * 1024.0)).round() as u64
                );
                msg_owned.as_str()
            } else if let Some(ref e) = self.snap_ui.engine_error {
                e.as_str()
            } else {
                "No camera selected — pick a webcam on the left or switch to Demo"
            };
            let card_w = (vp_r.width() - 80.0).clamp(240.0, 580.0);
            let card_r = RectF::new(
                (vp_r.left + vp_r.right - card_w) * 0.5,
                vp_r.bottom - 54.0,
                (vp_r.left + vp_r.right + card_w) * 0.5,
                vp_r.bottom - 14.0,
            );
            self.d2d.fill_and_stroke_round_rect(
                card_r,
                8.0,
                rgba(0x0B, 0x0C, 0x0E, 0.90),
                if is_gnm_dl { COL_ACCENT } else { COL_EMBER },
            );
            self.d2d.draw_text(
                msg,
                RectF::new(
                    card_r.left + 12.0,
                    card_r.top,
                    card_r.right - 12.0,
                    card_r.bottom,
                ),
                COL_HI,
                &self.d2d.fonts.small,
                Align::Center,
            );
        }

        if self.snap_ui.cal_active {
            if self.snap_ui.cal_phonetics_active {
                let recording = self.snap_ui.cal_phonetics_recording;
                let border = if recording { COL_EMERALD } else { COL_ACCENT };
                let ov = RectF::new(
                    vp_r.left + 20.0,
                    vp_r.bottom - 78.0,
                    vp_r.right - 96.0,
                    vp_r.bottom - 14.0,
                );
                self.d2d
                    .fill_and_stroke_round_rect(ov, 10.0, rgba(0x0B, 0x0C, 0x0E, 0.94), border);
                let btn_area_w = 196.0;
                let text_right = (ov.right - btn_area_w - 10.0).max(ov.left + 120.0);
                self.d2d.draw_text(
                    &self.snap_ui.cal_prompt,
                    RectF::new(ov.left + 14.0, ov.top + 8.0, text_right, ov.top + 36.0),
                    COL_HI,
                    &self.d2d.fonts.body_bold,
                    Align::Left,
                );
                let bar = RectF::new(
                    ov.left + 16.0,
                    ov.bottom - 16.0,
                    text_right,
                    ov.bottom - 9.0,
                );
                self.d2d.draw_meter(bar, self.snap_ui.cal_progress, border);

                let start_r = RectF::new(
                    ov.right - 190.0,
                    ov.top + 14.0,
                    ov.right - 58.0,
                    ov.bottom - 14.0,
                );
                if recording {
                    self.d2d.fill_and_stroke_round_rect(
                        start_r,
                        7.0,
                        rgba(0x34, 0xD3, 0x99, 0.18),
                        COL_EMERALD,
                    );
                    self.d2d.draw_text(
                        "Capturing...",
                        start_r,
                        COL_EMERALD,
                        &self.d2d.fonts.small,
                        Align::Center,
                    );
                } else {
                    self.d2d.fill_round_rect(
                        start_r,
                        7.0,
                        if hov == Some(HitAction::TriggerPhoneticCapture) {
                            COL_ACCENT_HOVER
                        } else {
                            COL_ACCENT
                        },
                    );
                    self.d2d.draw_text(
                        &format!("Start '{}' (Space)", self.snap_ui.cal_phonetic_sound),
                        start_r,
                        COL_ACCENT_INK,
                        &self.d2d.fonts.small,
                        Align::Center,
                    );
                    self.hit_zones.push(HitZone {
                        rect: start_r,
                        action: HitAction::TriggerPhoneticCapture,
                    });
                }

                let skip_r = RectF::new(
                    ov.right - 52.0,
                    ov.top + 14.0,
                    ov.right - 12.0,
                    ov.bottom - 14.0,
                );
                self.d2d.fill_and_stroke_round_rect(
                    skip_r,
                    7.0,
                    if hov == Some(HitAction::SkipPhoneticStep) {
                        COL_WASH_HOVER
                    } else {
                        COL_RAISED
                    },
                    COL_LINE_STRONG,
                );
                self.d2d.draw_text(
                    "Skip",
                    skip_r,
                    COL_MID,
                    &self.d2d.fonts.small,
                    Align::Center,
                );
                self.hit_zones.push(HitZone {
                    rect: skip_r,
                    action: HitAction::SkipPhoneticStep,
                });
            } else {
                let ov = RectF::new(
                    vp_r.left + 20.0,
                    vp_r.bottom - 58.0,
                    vp_r.right - 96.0,
                    vp_r.bottom - 14.0,
                );
                self.d2d.fill_and_stroke_round_rect(
                    ov,
                    10.0,
                    rgba(0x0B, 0x0C, 0x0E, 0.92),
                    COL_ACCENT,
                );
                self.d2d.draw_text(
                    &self.snap_ui.cal_prompt,
                    RectF::new(ov.left + 14.0, ov.top + 4.0, ov.right - 14.0, ov.top + 26.0),
                    COL_HI,
                    &self.d2d.fonts.body_bold,
                    Align::Center,
                );
                let bar = RectF::new(
                    ov.left + 16.0,
                    ov.bottom - 14.0,
                    ov.right - 16.0,
                    ov.bottom - 8.0,
                );
                self.d2d
                    .draw_meter(bar, self.snap_ui.cal_progress, COL_ACCENT);
            }
        }

        // Top-left backend/camera info chip
        let info_chip = RectF::new(
            vp_r.left + 12.0,
            vp_r.top + 12.0,
            (vp_r.left + 360.0)
                .min(vp_r.right - 290.0)
                .max(vp_r.left + 160.0),
            vp_r.top + 36.0,
        );
        self.d2d.fill_and_stroke_round_rect(
            info_chip,
            7.0,
            rgba(0x0B, 0x0C, 0x0E, 0.80),
            COL_LINE_STRONG,
        );
        self.d2d.draw_text(
            &format!(
                "{}  ·  {}",
                self.snap_ui.backend_name, self.snap_ui.camera_info
            ),
            RectF::new(
                info_chip.left + 10.0,
                info_chip.top,
                info_chip.right - 10.0,
                info_chip.bottom,
            ),
            COL_HI,
            &self.d2d.fonts.mono_small,
            Align::Left,
        );

        // Top-right clickable HUD mode & Freeze pills + live state badge
        let freeze_r = RectF::new(
            vp_r.right - 98.0,
            vp_r.top + 12.0,
            vp_r.right - 12.0,
            vp_r.top + 35.0,
        );
        let frozen = self.ctrl_ui.signal_cfg.privacy_rest_mode;
        self.d2d.fill_and_stroke_round_rect(
            freeze_r,
            6.0,
            if frozen {
                rgba(0xF0, 0xB3, 0x5A, 0.25)
            } else if hov == Some(HitAction::ToggleFreeze) {
                COL_WASH_HOVER
            } else {
                rgba(0x0B, 0x0C, 0x0E, 0.80)
            },
            if frozen { COL_AMBER } else { COL_LINE_STRONG },
        );
        self.d2d.draw_text(
            if frozen { "FROZEN (F9)" } else { "Freeze (F9)" },
            freeze_r,
            if frozen { COL_AMBER } else { COL_MID },
            &self.d2d.fonts.small,
            Align::Center,
        );
        self.hit_zones.push(HitZone {
            rect: freeze_r,
            action: HitAction::ToggleFreeze,
        });

        let hud_r = RectF::new(
            vp_r.right - 196.0,
            vp_r.top + 12.0,
            vp_r.right - 104.0,
            vp_r.top + 35.0,
        );
        self.d2d.fill_and_stroke_round_rect(
            hud_r,
            6.0,
            if hov == Some(HitAction::CycleOverlayMode) {
                COL_WASH_HOVER
            } else {
                rgba(0x0B, 0x0C, 0x0E, 0.80)
            },
            COL_LINE_STRONG,
        );
        self.d2d.draw_text(
            self.overlay_mode.label(),
            hud_r,
            COL_ACCENT,
            &self.d2d.fonts.small,
            Align::Center,
        );
        self.hit_zones.push(HitZone {
            rect: hud_r,
            action: HitAction::CycleOverlayMode,
        });

        // Live tracking state badge
        let blink_locked = (f.flags & KESTREL_FLAG_BLINK_LOCKED) != 0;
        let degraded = (f.flags & KESTREL_FLAG_TRACKING_DEGRADED) != 0;
        let audio_lips = (f.flags & KESTREL_FLAG_AUDIO_LIPS) != 0;
        let badge_r = RectF::new(
            vp_r.right - 304.0,
            vp_r.top + 12.0,
            vp_r.right - 202.0,
            vp_r.top + 35.0,
        );
        if (f.flags & KESTREL_FLAG_FROZEN) != 0 {
            self.d2d.draw_chip(
                badge_r,
                "PRIVACY REST",
                rgba(0xF0, 0xB3, 0x5A, 0.22),
                COL_AMBER,
            );
        } else if degraded && (f.flags & KESTREL_FLAG_FACE_VALID) == 0 {
            self.d2d
                .draw_chip(badge_r, "DEGRADED", rgba(0xF0, 0x56, 0x6B, 0.20), COL_EMBER);
        } else if audio_lips {
            self.d2d
                .draw_chip(badge_r, "AUDIO LIPS", COL_VIOLET_TINT, COL_VIOLET_TEXT);
        } else if blink_locked {
            self.d2d.draw_chip(
                badge_r,
                "BLINK LOCK",
                rgba(0xF0, 0xB3, 0x5A, 0.22),
                COL_AMBER,
            );
        } else if (f.flags & KESTREL_FLAG_CALIBRATED) != 0 {
            self.d2d.draw_chip(
                badge_r,
                &format!("CAL P{}", self.ctrl_ui.profile_slot + 1),
                rgba(0x34, 0xD3, 0x99, 0.18),
                COL_EMERALD,
            );
        }

        // ----- Bottom Telemetry & Live Expression Meters -----
        let bot_top = panel_r.bottom - BOTTOM_H;
        self.d2d.fill_rect(
            RectF::new(panel_r.left, bot_top, panel_r.right, bot_top + 1.0),
            COL_LINE,
        );

        let sx = panel_r.left + 18.0;
        self.d2d.draw_text(
            &format!(
                "{:.1} FPS  ·  {:.2} ms  ·  Conf {:.0}%",
                f.fps,
                f.inference_ms,
                f.confidence * 100.0
            ),
            RectF::new(sx, bot_top + 13.0, sx + 260.0, bot_top + 33.0),
            COL_HI,
            &self.d2d.fonts.mono,
            Align::Left,
        );
        self.d2d.draw_text(
            &format!(
                "Head  P {:+.1}°  Y {:+.1}°  R {:+.1}°",
                f.head_euler_deg[0], f.head_euler_deg[1], f.head_euler_deg[2]
            ),
            RectF::new(sx, bot_top + 35.0, sx + 260.0, bot_top + 53.0),
            COL_MID,
            &self.d2d.fonts.mono_small,
            Align::Left,
        );
        let h = self.snap_ui.health;
        let sym = |code: u8| match code {
            1 => "●",
            2 => "◐",
            3 => "×",
            _ => "○",
        };
        let active_outs = format!(
            "SHM{} WAR{} iFM{} VMC{} VTS{} VRC{} LAM{}",
            sym(h.shm),
            sym(h.warudo),
            sym(h.ifacial),
            sym(h.vmc),
            sym(h.vts),
            sym(h.vrchat),
            sym(h.laminar),
        );
        self.d2d.draw_text(
            &active_outs,
            RectF::new(sx, bot_top + 56.0, sx + 268.0, bot_top + 74.0),
            if h.net_error_count > 0
                && (h.warudo == 3 || h.ifacial == 3 || h.vmc == 3 || h.vrchat == 3 || h.vts == 3)
            {
                COL_EMBER
            } else {
                COL_ACCENT
            },
            &self.d2d.fonts.mono_small,
            Align::Left,
        );
        if self.ctrl_ui.signal_cfg.audio_lips_enabled {
            self.d2d.draw_text(
                "MIC",
                RectF::new(sx, bot_top + 77.0, sx + 30.0, bot_top + 92.0),
                if self.snap_ui.mic_speaking {
                    COL_VIOLET_TEXT
                } else {
                    COL_LO
                },
                &self.d2d.fonts.mono_small,
                Align::Left,
            );
            self.d2d.draw_meter(
                RectF::new(sx + 32.0, bot_top + 81.0, sx + 250.0, bot_top + 88.0),
                self.snap_ui.mic_rms,
                if self.snap_ui.mic_speaking {
                    COL_VIOLET_TEXT
                } else {
                    COL_ACCENT
                },
            );
            self.d2d.draw_text(
                &self.snap_ui.status_note,
                RectF::new(sx, bot_top + 95.0, sx + 260.0, bot_top + 115.0),
                COL_LO,
                &self.d2d.fonts.small,
                Align::Left,
            );
        } else {
            self.d2d.draw_text(
                &self.snap_ui.status_note,
                RectF::new(sx, bot_top + 80.0, sx + 260.0, bot_top + 108.0),
                COL_LO,
                &self.d2d.fonts.small,
                Align::Left,
            );
        }

        let mx0 = sx + 274.0;
        let avail_w = (panel_r.right - mx0 - 18.0).max(160.0);
        let col_w = (avail_w - 20.0) * 0.5;
        let smile =
            0.5 * (f.arkit[A::MouthSmileLeft.index()] + f.arkit[A::MouthSmileRight.index()]);
        let meters_left = [
            ("Blink L", f.arkit[A::EyeBlinkLeft.index()], COL_AMBER),
            ("Blink R", f.arkit[A::EyeBlinkRight.index()], COL_AMBER),
            ("Jaw Open", f.arkit[A::JawOpen.index()], COL_ACCENT),
            ("Smile", smile, COL_EMERALD),
            ("Brow Up", f.arkit[A::BrowInnerUp.index()], COL_VIOLET_TEXT),
        ];
        let meters_right = [
            ("VRM A", f.vrm[V::A as usize], COL_ACCENT),
            ("VRM I", f.vrm[V::I as usize], COL_ACCENT),
            ("VRM U", f.vrm[V::U as usize], COL_ACCENT),
            ("VRM E", f.vrm[V::E as usize], COL_ACCENT),
            ("VRM O", f.vrm[V::O as usize], COL_ACCENT),
        ];
        for (idx, (lbl, val, col)) in meters_left.iter().enumerate() {
            let my = bot_top + 14.0 + idx as f32 * 20.0;
            self.d2d.draw_text(
                lbl,
                RectF::new(mx0, my, mx0 + 62.0, my + 16.0),
                COL_MID,
                &self.d2d.fonts.mono_small,
                Align::Left,
            );
            self.d2d.draw_meter(
                RectF::new(mx0 + 64.0, my + 4.0, mx0 + col_w, my + 12.0),
                *val,
                *col,
            );
        }
        let mx1 = mx0 + col_w + 20.0;
        for (idx, (lbl, val, col)) in meters_right.iter().enumerate() {
            let my = bot_top + 14.0 + idx as f32 * 20.0;
            self.d2d.draw_text(
                lbl,
                RectF::new(mx1, my, mx1 + 52.0, my + 16.0),
                COL_MID,
                &self.d2d.fonts.mono_small,
                Align::Left,
            );
            self.d2d.draw_meter(
                RectF::new(mx1 + 54.0, my + 4.0, mx1 + col_w, my + 12.0),
                *val,
                *col,
            );
        }

        if !is_max {
            self.d2d
                .stroke_round_rect(RectF::new(0.0, 0.0, cw, ch), 0.0, COL_LINE_STRONG, 1.0);
        }

        self.d2d.end_draw();
    }
}

thread_local! {
    static STATE: RefCell<Option<AppState>> = const { RefCell::new(None) };
}

fn hit_test_action(zones: &[HitZone], x: f32, y: f32) -> Option<(HitAction, RectF)> {
    zones
        .iter()
        .rev()
        .find(|z| z.rect.contains(x, y))
        .map(|z| (z.action, z.rect))
}

unsafe fn show_tray_menu(hwnd: HWND) {
    let Ok(menu) = CreatePopupMenu() else {
        return;
    };
    let s_open = wide("Open Kestrel Studio");
    let s_rec = wide("Recenter Pose (F8)");
    let s_frz = wide("Toggle Freeze / Privacy (F9)");
    let s_exit = wide("Exit Kestrel");
    let _ = AppendMenuW(
        menu,
        MF_STRING,
        TRAY_CMD_OPEN as usize,
        PCWSTR(s_open.as_ptr()),
    );
    let _ = AppendMenuW(
        menu,
        MF_STRING,
        TRAY_CMD_RECENTER as usize,
        PCWSTR(s_rec.as_ptr()),
    );
    let _ = AppendMenuW(
        menu,
        MF_STRING,
        TRAY_CMD_FREEZE as usize,
        PCWSTR(s_frz.as_ptr()),
    );
    let _ = AppendMenuW(
        menu,
        MF_STRING,
        TRAY_CMD_EXIT as usize,
        PCWSTR(s_exit.as_ptr()),
    );

    let mut pt = POINT::default();
    let _ = GetCursorPos(&mut pt);
    let _ = SetForegroundWindow(hwnd);
    let cmd = TrackPopupMenu(
        menu,
        TPM_RETURNCMD | TPM_LEFTALIGN | TPM_BOTTOMALIGN,
        pt.x,
        pt.y,
        0,
        hwnd,
        None,
    );
    let _ = DestroyMenu(menu);

    match cmd.0 as u32 {
        TRAY_CMD_OPEN => {
            STATE.with(|cell| {
                if let Some(ref mut st) = *cell.borrow_mut() {
                    st.restore_from_tray();
                }
            });
        }
        TRAY_CMD_RECENTER => {
            STATE.with(|cell| {
                if let Some(ref mut st) = *cell.borrow_mut() {
                    st.handle_action(HitAction::Recenter);
                }
            });
        }
        TRAY_CMD_FREEZE => {
            STATE.with(|cell| {
                if let Some(ref mut st) = *cell.borrow_mut() {
                    st.handle_action(HitAction::ToggleFreeze);
                }
            });
        }
        TRAY_CMD_EXIT => {
            STATE.with(|cell| {
                if let Some(ref mut st) = *cell.borrow_mut() {
                    st.force_exit = true;
                }
            });
            let _ = PostMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
        }
        _ => {}
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => return LRESULT(1),
        WM_TRAYICON => {
            let ev = (lparam.0 & 0xFFFF) as u32;
            if ev == WM_LBUTTONDOWN || ev == WM_LBUTTONUP {
                STATE.with(|cell| {
                    if let Some(ref mut st) = *cell.borrow_mut() {
                        st.restore_from_tray();
                    }
                });
            } else if ev == WM_RBUTTONUP {
                show_tray_menu(hwnd);
            }
            return LRESULT(0);
        }
        WM_SHOW_STUDIO => {
            STATE.with(|cell| {
                if let Some(ref mut st) = *cell.borrow_mut() {
                    st.restore_from_tray();
                }
            });
            return LRESULT(0);
        }
        WM_NCCALCSIZE => {
            if wparam.0 != 0 {
                let is_max = IsZoomed(hwnd).as_bool();
                if is_max {
                    let params = &mut *(lparam.0 as *mut NCCALCSIZE_PARAMS);
                    let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
                    let mut mi = MONITORINFO {
                        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                        ..Default::default()
                    };
                    if GetMonitorInfoW(mon, &mut mi).as_bool() {
                        params.rgrc[0] = mi.rcWork;
                    }
                }
                return LRESULT(0);
            }
        }
        WM_GETMINMAXINFO => {
            let mmi = &mut *(lparam.0 as *mut MINMAXINFO);
            mmi.ptMinTrackSize.x = 980;
            mmi.ptMinTrackSize.y = 720;
            return LRESULT(0);
        }
        WM_NCHITTEST => {
            let mut pt = POINT {
                x: (lparam.0 & 0xFFFF) as i16 as i32,
                y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
            };
            let _ = ScreenToClient(hwnd, &mut pt);
            let mut rc = RECT::default();
            let _ = GetClientRect(hwnd, &mut rc);
            let is_max = IsZoomed(hwnd).as_bool();
            let res = STATE.with(|cell| {
                let st_opt = cell.borrow();
                let Some(ref st) = *st_opt else {
                    return HTCLIENT;
                };
                let s = st.dpi_scale();
                let bx = (RESIZE_BORDER * s) as i32;
                if !is_max {
                    let left = pt.x < bx;
                    let right = pt.x >= rc.right - bx;
                    let top = pt.y < bx;
                    let bottom = pt.y >= rc.bottom - bx;
                    if top && left {
                        return HTTOPLEFT;
                    }
                    if top && right {
                        return HTTOPRIGHT;
                    }
                    if bottom && left {
                        return HTBOTTOMLEFT;
                    }
                    if bottom && right {
                        return HTBOTTOMRIGHT;
                    }
                    if left {
                        return HTLEFT;
                    }
                    if right {
                        return HTRIGHT;
                    }
                    if top {
                        return HTTOP;
                    }
                    if bottom {
                        return HTBOTTOM;
                    }
                }
                let dx = pt.x as f32 / s;
                let dy = pt.y as f32 / s;
                if dy < TITLEBAR_H && dx < st.cw() - CAPTION_BTN_W * 4.0 {
                    return HTCAPTION;
                }
                HTCLIENT
            });
            return LRESULT(res as isize);
        }
        WM_SIZE => {
            let w = (lparam.0 & 0xFFFF) as i32;
            let h = ((lparam.0 >> 16) & 0xFFFF) as i32;
            STATE.with(|cell| {
                if let Some(ref mut st) = *cell.borrow_mut() {
                    st.client_w_px = w;
                    st.client_h_px = h;
                }
            });
            return LRESULT(0);
        }
        WM_DPICHANGED => {
            let dpi = (wparam.0 & 0xFFFF) as f32;
            let suggested = &*(lparam.0 as *const RECT);
            STATE.with(|cell| {
                if let Some(ref mut st) = *cell.borrow_mut() {
                    st.dpi = dpi;
                    st.d2d.set_dpi(dpi);
                }
            });
            let _ = SetWindowPos(
                hwnd,
                HWND_TOP,
                suggested.left,
                suggested.top,
                suggested.right - suggested.left,
                suggested.bottom - suggested.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            return LRESULT(0);
        }
        WM_MOUSEMOVE => {
            let px = (lparam.0 & 0xFFFF) as i16 as f32;
            let py = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            STATE.with(|cell| {
                if let Some(ref mut st) = *cell.borrow_mut() {
                    let s = st.dpi_scale();
                    let dx = px / s;
                    let dy = py / s;
                    if !st.tracking_leave {
                        let mut tme = TRACKMOUSEEVENT {
                            cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                            dwFlags: TME_LEAVE,
                            hwndTrack: hwnd,
                            dwHoverTime: 0,
                        };
                        let _ = TrackMouseEvent(&mut tme);
                        st.tracking_leave = true;
                    }
                    if let Some((act, rect)) = st.drag_slider {
                        st.apply_slider_at(act, rect, dx);
                    } else {
                        let new_hov = hit_test_action(&st.hit_zones, dx, dy).map(|x| x.0);
                        if new_hov != st.hover_action {
                            st.hover_action = new_hov;
                            let _ = InvalidateRect(hwnd, None, false);
                        }
                    }
                    if let Ok(cur) = LoadCursorW(
                        None,
                        if st.hover_action.is_some() || st.drag_slider.is_some() {
                            IDC_HAND
                        } else {
                            IDC_ARROW
                        },
                    ) {
                        SetCursor(cur);
                    }
                }
            });
            return LRESULT(0);
        }
        WM_MOUSELEAVE_MSG => {
            STATE.with(|cell| {
                if let Some(ref mut st) = *cell.borrow_mut() {
                    st.tracking_leave = false;
                    st.hover_action = None;
                    let _ = InvalidateRect(hwnd, None, false);
                }
            });
            return LRESULT(0);
        }
        WM_LBUTTONDOWN => {
            let px = (lparam.0 & 0xFFFF) as i16 as f32;
            let py = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            STATE.with(|cell| {
                if let Some(ref mut st) = *cell.borrow_mut() {
                    let s = st.dpi_scale();
                    let dx = px / s;
                    let dy = py / s;
                    if let Some((act, rect)) = hit_test_action(&st.hit_zones, dx, dy) {
                        if matches!(
                            act,
                            HitAction::SliderSmoothing | HitAction::SliderExpressive
                        ) {
                            st.drag_slider = Some((act, rect));
                            st.apply_slider_at(act, rect, dx);
                        } else {
                            st.handle_action(act);
                        }
                    }
                }
            });
            return LRESULT(0);
        }
        WM_LBUTTONUP => {
            STATE.with(|cell| {
                if let Some(ref mut st) = *cell.borrow_mut() {
                    if st.drag_slider.take().is_some() {
                        st.persist_settings();
                    }
                }
            });
            return LRESULT(0);
        }
        WM_HOTKEY => {
            let id = wparam.0 as i32;
            if id == HOTKEY_RECENTER_ID {
                STATE.with(|cell| {
                    if let Some(ref mut st) = *cell.borrow_mut() {
                        st.handle_action(HitAction::Recenter);
                    }
                });
                return LRESULT(0);
            } else if id == HOTKEY_FREEZE_ID {
                STATE.with(|cell| {
                    if let Some(ref mut st) = *cell.borrow_mut() {
                        st.handle_action(HitAction::ToggleFreeze);
                    }
                });
                return LRESULT(0);
            }
        }
        WM_KEYDOWN => {
            let vk = wparam.0 as u16;
            STATE.with(|cell| {
                if let Some(ref mut st) = *cell.borrow_mut() {
                    if vk == VK_F8.0 {
                        st.handle_action(HitAction::Recenter);
                    } else if vk == VK_F9.0 {
                        st.handle_action(HitAction::ToggleFreeze);
                    } else if vk == VK_F5.0 {
                        st.handle_action(HitAction::RefreshCameras);
                    } else if (vk == VK_SPACE.0 || vk == VK_RETURN.0)
                        && st.snap_ui.cal_phonetics_active
                        && !st.snap_ui.cal_phonetics_recording
                    {
                        st.handle_action(HitAction::TriggerPhoneticCapture);
                    } else if vk == VK_ESCAPE.0 && st.snap_ui.cal_active {
                        st.worker.control.lock().unwrap().cancel_cal_req = true;
                    }
                }
            });
            return LRESULT(0);
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let _ = BeginPaint(hwnd, &mut ps);
            STATE.with(|cell| {
                if let Some(ref mut st) = *cell.borrow_mut() {
                    st.render();
                }
            });
            let _ = EndPaint(hwnd, &ps);
            return LRESULT(0);
        }
        WM_CLOSE => {
            let hide_instead = STATE.with(|cell| {
                if let Some(ref mut st) = *cell.borrow_mut() {
                    if st.warudo_managed && !st.force_exit && IsWindowVisible(hwnd).as_bool() {
                        st.hide_to_background();
                        return true;
                    }
                }
                false
            });
            if hide_instead {
                return LRESULT(0);
            }
            let _ = UnregisterHotKey(hwnd, HOTKEY_RECENTER_ID);
            let _ = UnregisterHotKey(hwnd, HOTKEY_FREEZE_ID);
            STATE.with(|cell| {
                if let Some(mut st) = cell.borrow_mut().take() {
                    st.remove_tray_icon();
                    st.persist_settings();
                    st.worker.stop();
                }
            });
            PostQuitMessage(0);
            return LRESULT(0);
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            return LRESULT(0);
        }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

fn main() {
    let launch_opts = parse_launch_args(std::env::args().skip(1));
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);

        let hinstance: HINSTANCE = GetModuleHandleW(None).unwrap().into();
        let class_name = wide("KestrelStudioWnd");

        // Single-instance check: wake existing window if launched interactively; exit quietly if --background.
        if let Ok(existing) = FindWindowW(PCWSTR(class_name.as_ptr()), None) {
            if !existing.0.is_null() {
                if !launch_opts.background {
                    let _ = PostMessageW(existing, WM_SHOW_STUDIO, WPARAM(0), LPARAM(0));
                }
                return;
            }
        }

        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wnd_proc),
            hInstance: hinstance,
            hIcon: load_app_icon(hinstance, false),
            hIconSm: load_app_icon(hinstance, true),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: PCWSTR(class_name.as_ptr()),
            ..Default::default()
        };
        RegisterClassExW(&wc);

        let title = wide("Kestrel Studio");
        let mut wnd_style = WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN;
        if !launch_opts.background {
            wnd_style |= WS_VISIBLE;
        }
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(class_name.as_ptr()),
            PCWSTR(title.as_ptr()),
            wnd_style,
            100,
            50,
            1260,
            820,
            None,
            None,
            hinstance,
            None,
        )
        .expect("CreateWindowExW failed");

        let dark: u32 = 1;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &dark as *const _ as *const _,
            4,
        );
        let corner = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &corner as *const _ as *const _,
            std::mem::size_of_val(&corner) as u32,
        );
        let border_col: u32 = 0x0024201E;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR,
            &border_col as *const _ as *const _,
            4,
        );
        let margins = MARGINS {
            cxLeftWidth: 1,
            cxRightWidth: 1,
            cyTopHeight: 1,
            cyBottomHeight: 1,
        };
        let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);
        let _ = SetWindowPos(
            hwnd,
            HWND_TOP,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED,
        );

        let dpi = GetDpiForWindow(hwnd).max(96) as f32;
        let d2d = D2dUi::new(dpi).expect("Direct2D init failed");
        let settings = AppSettings::load_default();
        let profile_slot = (settings.profile_slot as usize).min(2);
        let cal = CalibrationProfile::load_slot(profile_slot);
        let cameras = enumerate_cameras().unwrap_or_default();
        let model_status = inspect_models();
        let mut selected_camera = resolve_saved_camera(&settings, &cameras);
        let mut out_warudo = settings.out_warudo;
        let mut warudo_addr = settings.warudo_addr.clone();
        let mut auto_download_fast = false;

        if let Some(port) = launch_opts.warudo_port {
            warudo_addr = format!("127.0.0.1:{port}");
            out_warudo = true;
        }
        if launch_opts.background || launch_opts.warudo_managed {
            out_warudo = true;
            if let Some(ref req_cam) = launch_opts.camera_name {
                if let Some(idx) = match_camera_by_name(&cameras, req_cam) {
                    selected_camera = Some(idx);
                }
            }
            if selected_camera.is_none() {
                if let Some(first) = cameras.first() {
                    selected_camera = Some(first.index);
                }
            }
        }

        let selected_camera_sym = selected_camera.and_then(|idx| {
            cameras
                .iter()
                .find(|c| c.index == idx)
                .map(|c| c.symbolic_link.clone())
        });
        let mut init_engine = if selected_camera.is_none() {
            EngineKind::Synthetic
        } else {
            engine_from_u8(settings.engine)
        };
        if (launch_opts.background || launch_opts.warudo_managed)
            && selected_camera.is_some()
            && init_engine == EngineKind::Synthetic
        {
            if model_status.fast_ready {
                init_engine = EngineKind::FastOnnx;
            } else {
                auto_download_fast = true;
            }
        }

        let mut hotkey_conflicts: Vec<&'static str> = Vec::new();
        if settings.global_hotkey_enabled {
            if RegisterHotKey(
                hwnd,
                HOTKEY_RECENTER_ID,
                MOD_CONTROL | MOD_SHIFT | MOD_NOREPEAT,
                VK_F8.0 as u32,
            )
            .is_err()
            {
                hotkey_conflicts.push("Ctrl+Shift+F8");
            }
            if RegisterHotKey(
                hwnd,
                HOTKEY_FREEZE_ID,
                MOD_CONTROL | MOD_SHIFT | MOD_NOREPEAT,
                VK_F9.0 as u32,
            )
            .is_err()
            {
                hotkey_conflicts.push("Ctrl+Shift+F9");
            }
        }
        let (init_toast_text, init_toast_secs) = startup_toast(&hotkey_conflicts);

        let ctrl_ui = SharedControl {
            selected_camera,
            selected_camera_sym,
            engine: init_engine,
            gpu_preset: GpuPreset::from_u8(settings.gpu_preset),
            body_hands_enabled: settings.body_hands_enabled,
            preview_enabled: settings.preview_enabled,
            ui_visible: !launch_opts.background,
            profile_slot,
            signal_cfg: settings.signal_cfg.clone(),
            out_shm: settings.out_shm,
            out_warudo,
            out_ifacial: settings.out_ifacial,
            out_vmc: settings.out_vmc,
            out_vts: settings.out_vts,
            out_vrchat: settings.out_vrchat,
            out_laminar: settings.out_laminar,
            warudo_addr: warudo_addr.clone(),
            ifacial_addr: settings.ifacial_addr.clone(),
            vmc_addr: settings.vmc_addr.clone(),
            vts_ws_url: settings.vts_ws_url.clone(),
            vrchat_addr: settings.vrchat_addr.clone(),
            recenter_req: false,
            calibrate_req: false,
            calibrate_phonetics_req: false,
            phonetic_trigger_req: false,
            phonetic_skip_req: false,
            cancel_cal_req: false,
            reset_cal_req: false,
            cfg_seq: 1,
            reload_seq: 1,
        };

        let worker = WorkerHandle::spawn(ctrl_ui.clone(), cal);
        let rt_info = probe_runtime();
        let warudo_ctrl =
            WarudoControlReceiver::bind_loopback(warudo_ctrl_port_from_addr(&warudo_addr)).ok();
        let overlay_mode = OverlayMode::from_u8(settings.overlay_mode);
        let mut rc = RECT::default();
        let _ = GetClientRect(hwnd, &mut rc);
        let init_w = if rc.right - rc.left > 0 {
            rc.right - rc.left
        } else {
            1260
        };
        let init_h = if rc.bottom - rc.top > 0 {
            rc.bottom - rc.top
        } else {
            820
        };

        STATE.with(|cell| {
            *cell.borrow_mut() = Some(AppState {
                hwnd,
                d2d,
                worker,
                cameras,
                cam_page_offset: 0,
                rt_info,
                model_status,
                settings,
                ctrl_ui,
                snap_ui: SharedSnapshot::default(),
                overlay_mode,
                last_cam_sent_no: 0,
                tray_active: false,
                warudo_managed: launch_opts.warudo_managed,
                force_exit: false,
                warudo_ctrl,
                hit_zones: Vec::new(),
                hover_action: None,
                drag_slider: None,
                tracking_leave: false,
                downloading_fast: false,
                downloading_body: false,
                downloading_gnm: false,
                download_fast_rx: None,
                download_body_rx: None,
                download_gnm_rx: None,
                gnm_dl_done: Arc::new(AtomicU64::new(0)),
                gnm_dl_total: Arc::new(AtomicU64::new(gnm_pack_total_bytes())),
                toast_text: init_toast_text,
                toast_until: Some(Instant::now() + Duration::from_secs(init_toast_secs)),
                dpi,
                client_w_px: init_w,
                client_h_px: init_h,
            });
            if let Some(ref mut st) = *cell.borrow_mut() {
                if launch_opts.background {
                    st.add_tray_icon();
                }
                if auto_download_fast {
                    st.handle_action(HitAction::DownloadFastModels);
                }
            }
        });

        let mut msg = MSG::default();
        let mut last_tick = Instant::now();
        loop {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_QUIT {
                    return;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            if last_tick.elapsed() >= Duration::from_millis(16) {
                last_tick = Instant::now();
                STATE.with(|cell| {
                    if let Some(ref mut st) = *cell.borrow_mut() {
                        st.tick();
                    }
                });
            } else {
                thread::sleep(Duration::from_millis(2));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cam(index: usize, name: &str, sym: &str) -> CameraDevice {
        CameraDevice {
            index,
            name: name.to_string(),
            symbolic_link: sym.to_string(),
        }
    }

    #[test]
    fn resolve_saved_camera_matches_exact_symbolic_link() {
        let cameras = vec![
            cam(0, "Logitech BRIO", r"\\?\usb#cam_a"),
            cam(1, "Logitech BRIO", r"\\?\usb#cam_b"),
        ];
        let settings = AppSettings {
            use_synthetic_source: false,
            camera_symbolic_link: Some(r"\\?\usb#cam_b".to_string()),
            camera_name: Some("Logitech BRIO".to_string()),
            ..Default::default()
        };
        assert_eq!(resolve_saved_camera(&settings, &cameras), Some(1));
    }

    #[test]
    fn resolve_saved_camera_does_not_fallback_to_identical_name_when_symlink_missing() {
        let cameras = vec![
            cam(0, "Logitech BRIO", r"\\?\usb#cam_a"),
            cam(1, "Logitech BRIO", r"\\?\usb#cam_other"),
        ];
        let settings = AppSettings {
            use_synthetic_source: false,
            camera_symbolic_link: Some(r"\\?\usb#cam_unplugged".to_string()),
            camera_name: Some("Logitech BRIO".to_string()),
            ..Default::default()
        };
        assert_eq!(resolve_saved_camera(&settings, &cameras), None);
    }

    #[test]
    fn resolve_saved_camera_uses_name_for_legacy_settings_without_symlink() {
        let cameras = vec![
            cam(0, "Room Cam", r"\\?\usb#room"),
            cam(1, "Logitech BRIO", r"\\?\usb#brio"),
        ];
        let settings = AppSettings {
            use_synthetic_source: false,
            camera_symbolic_link: None,
            camera_name: Some("Logitech BRIO".to_string()),
            ..Default::default()
        };
        assert_eq!(resolve_saved_camera(&settings, &cameras), Some(1));
    }

    #[test]
    fn startup_toast_reports_hotkey_conflicts() {
        let (ok_msg, ok_secs) = startup_toast(&[]);
        assert!(ok_msg.contains("F8 Recenter"));
        assert_eq!(ok_secs, 5);

        let (warn_msg, warn_secs) = startup_toast(&["Ctrl+Shift+F8", "Ctrl+Shift+F9"]);
        assert!(warn_msg.contains("Ctrl+Shift+F8"));
        assert!(warn_msg.contains("Ctrl+Shift+F9"));
        assert!(warn_msg.contains("conflict"));
        assert_eq!(warn_secs, 9);
    }

    #[test]
    fn parse_launch_args_handles_background_warudo_flags() {
        let opts = parse_launch_args(vec![
            "--background".to_string(),
            "--warudo-managed".to_string(),
            "--warudo-port".to_string(),
            "49994".to_string(),
            "--camera-name=Logitech BRIO".to_string(),
        ]);
        assert_eq!(
            opts,
            LaunchOptions {
                background: true,
                warudo_managed: true,
                warudo_port: Some(49994),
                camera_name: Some("Logitech BRIO".to_string()),
            }
        );

        let tray = parse_launch_args(vec![
            "--tray".to_string(),
            "--warudo-port=49990".to_string(),
        ]);
        assert!(tray.background);
        assert_eq!(tray.warudo_port, Some(49990));
        assert!(!tray.warudo_managed);
    }

    #[test]
    fn match_camera_by_name_matches_friendly_names_and_ignores_warudocam() {
        let cameras = vec![
            cam(0, "Integrated Webcam", r"\\?\usb#int"),
            cam(1, "Logitech BRIO", r"\\?\usb#brio"),
        ];
        assert_eq!(match_camera_by_name(&cameras, "Logitech BRIO"), Some(1));
        assert_eq!(match_camera_by_name(&cameras, "logitech brio"), Some(1));
        assert_eq!(match_camera_by_name(&cameras, "BRIO"), Some(1));
        assert_eq!(match_camera_by_name(&cameras, "WarudoCam"), None);
        assert_eq!(match_camera_by_name(&cameras, "WarudoCam #0"), None);
        assert_eq!(match_camera_by_name(&cameras, ""), None);
    }
}
