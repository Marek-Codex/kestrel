#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! Kestrel Studio — frameless Win11 Direct2D + DirectWrite desktop tracker & calibration hub.
//! Styled after the PlexusOS "Smoke" design system (#0B0C0E ink, #3CA0FF accent).

mod downloads;
mod launch;
mod overlay_hud;
mod settings;
mod studio_ui;
mod tray_win32;
mod ui_d2d;
mod warudo_control;
mod worker;

use downloads::{DownloadResult, PendingCalKind};
use kestrel_capture::{enumerate_cameras, CameraDevice};
use kestrel_inference::{
    gnm_pack_total_bytes, inspect_models, probe_runtime, redact_user_paths, EngineKind, GpuPreset,
    ModelStatus, OrtRuntimeInfo,
};
use kestrel_net::{warudo_ctrl_port_from_addr, WarudoControlReceiver};
use kestrel_signal::CalibrationProfile;
use launch::{
    engine_from_u8, first_physical_camera, parse_launch_args, resolve_startup_camera, startup_toast,
};
use overlay_hud::OverlayMode;
use settings::AppSettings;
use std::cell::RefCell;
use std::sync::atomic::AtomicU64;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};
use studio_ui::{hit_test_action, HitAction, HitZone};
use tray_win32::{
    add_tray_icon_win32, apply_dwm_smoke_frame, execute_window_op_win32, load_app_icon,
    popup_tray_menu_win32, remove_tray_icon_win32, wide, WindowOp, HOTKEY_FREEZE_ID,
    HOTKEY_RECENTER_ID, TRAY_CMD_EXIT, TRAY_CMD_FREEZE, TRAY_CMD_OPEN, TRAY_CMD_RECENTER,
    WM_MOUSELEAVE_MSG, WM_SHOW_STUDIO, WM_TRAYICON,
};
use ui_d2d::{D2dUi, RectF};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, GetMonitorInfoW, InvalidateRect, MonitorFromWindow, ScreenToClient,
    MONITORINFO, MONITOR_DEFAULTTONEAREST, PAINTSTRUCT,
};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{
    GetDpiForWindow, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, TrackMouseEvent, UnregisterHotKey, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT,
    TME_LEAVE, TRACKMOUSEEVENT, VK_ESCAPE, VK_F5, VK_F8, VK_F9, VK_RETURN, VK_SPACE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, FindWindowW, GetClientRect, IsIconic,
    IsWindowVisible, IsZoomed, LoadCursorW, PeekMessageW, PostMessageW, PostQuitMessage,
    RegisterClassExW, SetCursor, SetWindowPos, ShowWindow, TranslateMessage, CS_HREDRAW,
    CS_VREDRAW, HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT, HTCAPTION, HTCLIENT, HTLEFT, HTRIGHT, HTTOP,
    HTTOPLEFT, HTTOPRIGHT, HWND_TOP, IDC_ARROW, IDC_HAND, MINMAXINFO, MSG, NCCALCSIZE_PARAMS,
    PM_REMOVE, SWP_NOACTIVATE, SWP_NOZORDER, SW_HIDE, WINDOW_EX_STYLE, WM_CLOSE, WM_DESTROY,
    WM_DPICHANGED, WM_ERASEBKGND, WM_GETMINMAXINFO, WM_HOTKEY, WM_KEYDOWN, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MOUSEMOVE, WM_NCCALCSIZE, WM_NCHITTEST, WM_PAINT, WM_QUIT, WM_RBUTTONUP,
    WM_SIZE, WNDCLASSEXW, WS_CLIPCHILDREN, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
};
use worker::{SharedControl, SharedSnapshot, WorkerHandle};

pub(crate) const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

pub(crate) const TITLEBAR_H: f32 = 40.0;
pub(crate) const CAPTION_BTN_W: f32 = 44.0;
pub(crate) const SIDEBAR_W: f32 = 276.0;
pub(crate) const BOTTOM_H: f32 = 128.0;
pub(crate) const PANEL_RADIUS: f32 = 16.0;
const RESIZE_BORDER: f32 = 6.0;

pub(crate) struct AppState {
    pub(crate) hwnd: HWND,
    pub(crate) d2d: D2dUi,
    pub(crate) worker: WorkerHandle,
    pub(crate) cameras: Vec<CameraDevice>,
    pub(crate) cam_page_offset: usize,
    pub(crate) rt_info: OrtRuntimeInfo,
    pub(crate) model_status: ModelStatus,
    pub(crate) settings: AppSettings,
    pub(crate) ctrl_ui: SharedControl,
    pub(crate) snap_ui: SharedSnapshot,
    pub(crate) overlay_mode: OverlayMode,
    pub(crate) last_cam_sent_no: u64,
    pub(crate) tray_active: bool,
    pub(crate) warudo_managed: bool,
    pub(crate) force_exit: bool,
    pub(crate) warudo_ctrl: Option<WarudoControlReceiver>,
    pub(crate) hit_zones: Vec<HitZone>,
    pub(crate) hover_action: Option<HitAction>,
    pub(crate) drag_slider: Option<(HitAction, RectF)>,
    pub(crate) tracking_leave: bool,
    pub(crate) downloading_fast: bool,
    pub(crate) downloading_body: bool,
    pub(crate) downloading_gnm: bool,
    pub(crate) download_fast_rx: Option<std::sync::mpsc::Receiver<DownloadResult>>,
    pub(crate) download_body_rx: Option<std::sync::mpsc::Receiver<DownloadResult>>,
    pub(crate) download_gnm_rx: Option<std::sync::mpsc::Receiver<DownloadResult>>,
    pub(crate) pending_cal_after_dl: Option<PendingCalKind>,
    pub(crate) gnm_dl_done: Arc<AtomicU64>,
    pub(crate) gnm_dl_total: Arc<AtomicU64>,
    pub(crate) toast_text: String,
    pub(crate) toast_until: Option<Instant>,
    pub(crate) dpi: f32,
    pub(crate) client_w_px: i32,
    pub(crate) client_h_px: i32,
    pub(crate) pending_wnd_ops: Vec<WindowOp>,
}

impl AppState {
    pub(crate) fn dpi_scale(&self) -> f32 {
        (self.dpi / 96.0).max(0.5)
    }

    pub(crate) fn cw(&self) -> f32 {
        self.client_w_px as f32 / self.dpi_scale()
    }

    pub(crate) fn ch(&self) -> f32 {
        self.client_h_px as f32 / self.dpi_scale()
    }

    pub(crate) fn is_camera_device_selected(&self, cam: &CameraDevice) -> bool {
        if self.ctrl_ui.selected_camera.is_none() {
            return false;
        }
        if let Some(ref sym) = self.ctrl_ui.selected_camera_sym {
            if !sym.is_empty() {
                return cam.symbolic_link == *sym;
            }
        }
        if let Some(ref name) = self.ctrl_ui.selected_camera_name {
            if !name.is_empty() {
                return launch::resolve_unique_exact_camera_by_name(&self.cameras, name)
                    .is_some_and(|u| u.index == cam.index);
            }
        }
        self.ctrl_ui.selected_camera == Some(cam.index)
    }

    pub(crate) fn set_toast(&mut self, msg: impl Into<String>) {
        self.toast_text = redact_user_paths(&msg.into());
        self.toast_until = Some(Instant::now() + Duration::from_secs(4));
    }

    pub(crate) fn active_toast(&self) -> Option<&str> {
        if let Some(until) = self.toast_until {
            if Instant::now() < until {
                return Some(self.toast_text.as_str());
            }
        }
        None
    }

    pub(crate) fn add_tray_icon(&mut self) {
        if self.tray_active {
            return;
        }
        if add_tray_icon_win32(self.hwnd, self.warudo_managed) {
            self.tray_active = true;
        }
    }

    pub(crate) fn remove_tray_icon(&mut self) {
        if !self.tray_active {
            return;
        }
        remove_tray_icon_win32(self.hwnd);
        self.tray_active = false;
    }

    pub(crate) fn restore_from_tray(&mut self) {
        if !self.ctrl_ui.ui_visible {
            self.ctrl_ui.ui_visible = true;
            self.sync_control();
        }
        self.pending_wnd_ops.push(WindowOp::RestoreForeground);
    }

    pub(crate) fn hide_to_background(&mut self) {
        self.add_tray_icon();
        self.ctrl_ui.ui_visible = false;
        self.d2d.clear_camera_bitmap();
        self.last_cam_sent_no = 0;
        self.sync_control();
        self.pending_wnd_ops.push(WindowOp::Hide);
    }

    pub(crate) fn persist_settings(&mut self) {
        self.settings.use_synthetic_source = self.ctrl_ui.selected_camera.is_none();
        if self.ctrl_ui.selected_camera.is_some() {
            if let Some(ref sym) = self.ctrl_ui.selected_camera_sym {
                if !sym.is_empty() {
                    self.settings.camera_symbolic_link = Some(sym.clone());
                }
            }
            if let Some(ref name) = self.ctrl_ui.selected_camera_name {
                if !name.is_empty() {
                    self.settings.camera_name = Some(name.clone());
                }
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

    pub(crate) fn sync_control(&mut self) {
        let mut g = self.worker.control.lock().unwrap();
        let rec = g.recenter_req;
        let cal = g.calibrate_req;
        let cph = g.calibrate_phonetics_req;
        let ptr = g.phonetic_trigger_req;
        let psk = g.phonetic_skip_req;
        let chn = g.calibrate_hands_req;
        let htr = g.hand_trigger_req;
        let ccl = g.cancel_cal_req;
        let rst = g.reset_cal_req;
        *g = self.ctrl_ui.clone();
        g.recenter_req = rec;
        g.calibrate_req = cal;
        g.calibrate_phonetics_req = cph;
        g.phonetic_trigger_req = ptr;
        g.phonetic_skip_req = psk;
        g.calibrate_hands_req = chn;
        g.hand_trigger_req = htr;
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
        if self.ctrl_ui.selected_camera.is_some() {
            let rebound = self
                .cameras
                .iter()
                .find(|c| self.is_camera_device_selected(c))
                .cloned();
            if let Some(cam) = rebound {
                if self.ctrl_ui.selected_camera != Some(cam.index)
                    || self.ctrl_ui.selected_camera_sym.as_deref()
                        != Some(cam.symbolic_link.as_str())
                {
                    self.ctrl_ui.selected_camera = Some(cam.index);
                    self.ctrl_ui.selected_camera_sym = Some(cam.symbolic_link);
                    self.ctrl_ui.selected_camera_name = Some(cam.name);
                    self.ctrl_ui.reload_seq = self.ctrl_ui.reload_seq.wrapping_add(1);
                    self.last_cam_sent_no = 0;
                    self.sync_control();
                }
            }
        }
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

    pub(crate) fn handle_action(&mut self, action: HitAction) {
        match action {
            HitAction::HideToTray => {
                self.hide_to_background();
                return;
            }
            HitAction::Minimize => {
                self.pending_wnd_ops.push(WindowOp::Minimize);
                return;
            }
            HitAction::Maximize => {
                self.pending_wnd_ops.push(WindowOp::ToggleMaximize);
                return;
            }
            HitAction::Close => unsafe {
                let _ = PostMessageW(self.hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
                return;
            },
            HitAction::SelectSource(sel) => {
                let chosen = sel.and_then(|idx| self.cameras.iter().find(|c| c.index == idx));
                self.ctrl_ui.selected_camera = chosen.map(|c| c.index);
                self.ctrl_ui.selected_camera_sym = chosen.map(|c| c.symbolic_link.clone());
                self.ctrl_ui.selected_camera_name = chosen.map(|c| c.name.clone());
                if sel.is_none() {
                    self.ctrl_ui.engine = EngineKind::Synthetic;
                    self.ctrl_ui.backend_reload_seq =
                        self.ctrl_ui.backend_reload_seq.wrapping_add(1);
                } else if self.ctrl_ui.engine == EngineKind::Synthetic
                    && self.model_status.fast_ready
                {
                    self.ctrl_ui.engine = EngineKind::FastOnnx;
                    self.ctrl_ui.backend_reload_seq =
                        self.ctrl_ui.backend_reload_seq.wrapping_add(1);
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
                    self.ctrl_ui.selected_camera_name = None;
                } else if self.ctrl_ui.selected_camera.is_none() {
                    if let Some(first) = first_physical_camera(&self.cameras) {
                        self.ctrl_ui.selected_camera = Some(first.index);
                        self.ctrl_ui.selected_camera_sym = Some(first.symbolic_link.clone());
                        self.ctrl_ui.selected_camera_name = Some(first.name.clone());
                    }
                }
                self.ctrl_ui.reload_seq = self.ctrl_ui.reload_seq.wrapping_add(1);
                self.ctrl_ui.backend_reload_seq = self.ctrl_ui.backend_reload_seq.wrapping_add(1);
                self.sync_control();
                self.persist_settings();
            }
            HitAction::SelectGpuPreset(preset) => {
                self.ctrl_ui.gpu_preset = preset;
                self.sync_control();
                self.persist_settings();
            }
            HitAction::DownloadFastModels => {
                self.start_fast_download();
            }
            HitAction::DownloadBodyModels => {
                self.start_body_download();
            }
            HitAction::DownloadGnmModels => {
                self.start_gnm_download();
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
                if (self.snap_ui.cal_active
                    && !self.snap_ui.cal_phonetics_active
                    && !self.snap_ui.cal_hands_active)
                    || self.pending_cal_after_dl == Some(PendingCalKind::Face)
                {
                    self.pending_cal_after_dl = None;
                    self.worker.control.lock().unwrap().cancel_cal_req = true;
                } else if self.ensure_live_camera_and_models_for_cal(PendingCalKind::Face, false) {
                    self.worker.control.lock().unwrap().calibrate_req = true;
                }
            }
            HitAction::StartPhoneticCal => {
                if self.snap_ui.cal_phonetics_active
                    || self.pending_cal_after_dl == Some(PendingCalKind::Phonetics)
                {
                    self.pending_cal_after_dl = None;
                    self.worker.control.lock().unwrap().cancel_cal_req = true;
                } else if self
                    .ensure_live_camera_and_models_for_cal(PendingCalKind::Phonetics, false)
                {
                    self.worker.control.lock().unwrap().calibrate_phonetics_req = true;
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
            HitAction::StartHandCal => {
                self.start_hand_cal_flow();
            }
            HitAction::TriggerHandCapture => {
                if self.snap_ui.cal_hands_active && !self.snap_ui.cal_hands_recording {
                    self.worker.control.lock().unwrap().hand_trigger_req = true;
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
        self.poll_downloads();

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
}

thread_local! {
    static STATE: RefCell<Option<AppState>> = const { RefCell::new(None) };
}

/// Runs `f` against the global `AppState` using `try_borrow_mut` and executes any queued
/// synchronous Win32 window operations only after releasing the `RefCell` borrow.
fn with_app_state<R>(f: impl FnOnce(&mut AppState) -> R) -> Option<R> {
    let (out, hwnd, ops) = STATE.with(|cell| {
        let Ok(mut guard) = cell.try_borrow_mut() else {
            return (None, HWND::default(), Vec::new());
        };
        let Some(ref mut st) = *guard else {
            return (None, HWND::default(), Vec::new());
        };
        let r = f(st);
        let ops = std::mem::take(&mut st.pending_wnd_ops);
        (Some(r), st.hwnd, ops)
    });
    for op in ops {
        execute_window_op_win32(hwnd, op);
    }
    out
}

unsafe fn show_tray_menu(hwnd: HWND) {
    match popup_tray_menu_win32(hwnd) {
        TRAY_CMD_OPEN => {
            with_app_state(|st| st.restore_from_tray());
        }
        TRAY_CMD_RECENTER => {
            with_app_state(|st| st.handle_action(HitAction::Recenter));
        }
        TRAY_CMD_FREEZE => {
            with_app_state(|st| st.handle_action(HitAction::ToggleFreeze));
        }
        TRAY_CMD_EXIT => {
            with_app_state(|st| st.force_exit = true);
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
                with_app_state(|st| st.restore_from_tray());
            } else if ev == WM_RBUTTONUP {
                show_tray_menu(hwnd);
            }
            return LRESULT(0);
        }
        WM_SHOW_STUDIO => {
            with_app_state(|st| st.restore_from_tray());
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
            let (s, cw) = STATE.with(|cell| {
                if let Ok(st_opt) = cell.try_borrow() {
                    if let Some(ref st) = *st_opt {
                        return (st.dpi_scale(), st.cw());
                    }
                }
                let fallback_s = (GetDpiForWindow(hwnd).max(96) as f32 / 96.0).max(0.5);
                let fallback_cw = (rc.right - rc.left) as f32 / fallback_s;
                (fallback_s, fallback_cw)
            });
            let bx = (RESIZE_BORDER * s) as i32;
            let res = if !is_max {
                let left = pt.x < bx;
                let right = pt.x >= rc.right - bx;
                let top = pt.y < bx;
                let bottom = pt.y >= rc.bottom - bx;
                if top && left {
                    HTTOPLEFT
                } else if top && right {
                    HTTOPRIGHT
                } else if bottom && left {
                    HTBOTTOMLEFT
                } else if bottom && right {
                    HTBOTTOMRIGHT
                } else if left {
                    HTLEFT
                } else if right {
                    HTRIGHT
                } else if top {
                    HTTOP
                } else if bottom {
                    HTBOTTOM
                } else {
                    let dx = pt.x as f32 / s;
                    let dy = pt.y as f32 / s;
                    if dy < TITLEBAR_H && dx < cw - CAPTION_BTN_W * 4.0 {
                        HTCAPTION
                    } else {
                        HTCLIENT
                    }
                }
            } else {
                let dx = pt.x as f32 / s;
                let dy = pt.y as f32 / s;
                if dy < TITLEBAR_H && dx < cw - CAPTION_BTN_W * 4.0 {
                    HTCAPTION
                } else {
                    HTCLIENT
                }
            };
            return LRESULT(res as isize);
        }
        WM_SIZE => {
            let w = (lparam.0 & 0xFFFF) as i32;
            let h = ((lparam.0 >> 16) & 0xFFFF) as i32;
            with_app_state(|st| {
                st.client_w_px = w;
                st.client_h_px = h;
            });
            return LRESULT(0);
        }
        WM_DPICHANGED => {
            let dpi = (wparam.0 & 0xFFFF) as f32;
            let suggested = &*(lparam.0 as *const RECT);
            with_app_state(|st| {
                st.dpi = dpi;
                st.d2d.set_dpi(dpi);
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
            with_app_state(|st| {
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
            });
            return LRESULT(0);
        }
        WM_MOUSELEAVE_MSG => {
            with_app_state(|st| {
                st.tracking_leave = false;
                st.hover_action = None;
                let _ = InvalidateRect(hwnd, None, false);
            });
            return LRESULT(0);
        }
        WM_LBUTTONDOWN => {
            let px = (lparam.0 & 0xFFFF) as i16 as f32;
            let py = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            with_app_state(|st| {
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
            });
            return LRESULT(0);
        }
        WM_LBUTTONUP => {
            with_app_state(|st| {
                if st.drag_slider.take().is_some() {
                    st.persist_settings();
                }
            });
            return LRESULT(0);
        }
        WM_HOTKEY => {
            let id = wparam.0 as i32;
            if id == HOTKEY_RECENTER_ID {
                with_app_state(|st| st.handle_action(HitAction::Recenter));
                return LRESULT(0);
            } else if id == HOTKEY_FREEZE_ID {
                with_app_state(|st| st.handle_action(HitAction::ToggleFreeze));
                return LRESULT(0);
            }
        }
        WM_KEYDOWN => {
            let vk = wparam.0 as u16;
            with_app_state(|st| {
                if vk == VK_F8.0 {
                    st.handle_action(HitAction::Recenter);
                } else if vk == VK_F9.0 {
                    st.handle_action(HitAction::ToggleFreeze);
                } else if vk == VK_F5.0 {
                    st.handle_action(HitAction::RefreshCameras);
                } else if (vk == VK_SPACE.0 || vk == VK_RETURN.0)
                    && st.snap_ui.cal_hands_active
                    && !st.snap_ui.cal_hands_recording
                {
                    st.handle_action(HitAction::TriggerHandCapture);
                } else if (vk == VK_SPACE.0 || vk == VK_RETURN.0)
                    && st.snap_ui.cal_phonetics_active
                    && !st.snap_ui.cal_phonetics_recording
                {
                    st.handle_action(HitAction::TriggerPhoneticCapture);
                } else if vk == VK_ESCAPE.0 && st.snap_ui.cal_active {
                    st.worker.control.lock().unwrap().cancel_cal_req = true;
                }
            });
            return LRESULT(0);
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let _ = BeginPaint(hwnd, &mut ps);
            with_app_state(|st| st.render());
            let _ = EndPaint(hwnd, &ps);
            return LRESULT(0);
        }
        WM_CLOSE => {
            let hide_instead = with_app_state(|st| {
                if st.warudo_managed && !st.force_exit && IsWindowVisible(hwnd).as_bool() {
                    st.hide_to_background();
                    return true;
                }
                false
            })
            .unwrap_or(false);
            if hide_instead {
                return LRESULT(0);
            }
            let _ = UnregisterHotKey(hwnd, HOTKEY_RECENTER_ID);
            let _ = UnregisterHotKey(hwnd, HOTKEY_FREEZE_ID);
            let taken = STATE.with(|cell| cell.try_borrow_mut().ok().and_then(|mut g| g.take()));
            if let Some(mut st) = taken {
                st.remove_tray_icon();
                st.persist_settings();
                st.worker.stop();
            }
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

        if launch_opts.background {
            // Consume Win32's one-time STARTUPINFO.wShowWindow override immediately at boot
            // so the first restore_from_tray() ShowWindow call is never swallowed as SW_HIDE.
            let _ = ShowWindow(hwnd, SW_HIDE);
        }

        apply_dwm_smoke_frame(hwnd);

        let dpi = GetDpiForWindow(hwnd).max(96) as f32;
        let d2d = D2dUi::new(dpi).expect("Direct2D init failed");
        let settings = AppSettings::load_default();
        let profile_slot = (settings.profile_slot as usize).min(2);
        let cal = CalibrationProfile::load_slot(profile_slot);
        let cameras = enumerate_cameras().unwrap_or_default();
        let model_status = inspect_models();
        let cam_plan = resolve_startup_camera(&settings, &launch_opts, &cameras);
        let mut out_warudo = settings.out_warudo;
        let mut warudo_addr = settings.warudo_addr.clone();
        let mut auto_download_fast = false;

        if let Some(port) = launch_opts.warudo_port {
            warudo_addr = format!("127.0.0.1:{port}");
            out_warudo = true;
        }
        if launch_opts.background || launch_opts.warudo_managed {
            out_warudo = true;
        }

        let mut init_engine = if cam_plan.selected_camera.is_none() {
            EngineKind::Synthetic
        } else {
            engine_from_u8(settings.engine)
        };
        if (launch_opts.background || launch_opts.warudo_managed)
            && cam_plan.selected_camera.is_some()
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
            selected_camera: cam_plan.selected_camera,
            selected_camera_sym: cam_plan.selected_camera_sym,
            selected_camera_name: cam_plan.selected_camera_name,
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
            calibrate_hands_req: false,
            hand_trigger_req: false,
            cancel_cal_req: false,
            reset_cal_req: false,
            cfg_seq: 1,
            reload_seq: 1,
            backend_reload_seq: 1,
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
            if let Ok(mut guard) = cell.try_borrow_mut() {
                *guard = Some(AppState {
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
                    pending_cal_after_dl: None,
                    gnm_dl_done: Arc::new(AtomicU64::new(0)),
                    gnm_dl_total: Arc::new(AtomicU64::new(gnm_pack_total_bytes())),
                    toast_text: init_toast_text,
                    toast_until: Some(Instant::now() + Duration::from_secs(init_toast_secs)),
                    dpi,
                    client_w_px: init_w,
                    client_h_px: init_h,
                    pending_wnd_ops: Vec::new(),
                });
            }
        });
        with_app_state(|st| {
            if launch_opts.background {
                st.add_tray_icon();
            }
            if auto_download_fast {
                st.handle_action(HitAction::DownloadFastModels);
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
                with_app_state(|st| st.tick());
            } else {
                thread::sleep(Duration::from_millis(2));
            }
        }
    }
}
