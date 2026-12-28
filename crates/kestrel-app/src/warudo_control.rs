//! Loopback Warudo control handling and calibration launch coordination.

use crate::downloads::PendingCalKind;
use crate::launch::{engine_from_u8, first_physical_camera, match_camera_by_name};
use crate::studio_ui::HitAction;
use crate::AppState;
use kestrel_capture::enumerate_cameras;
use kestrel_inference::{EngineKind, GpuPreset};
use kestrel_net::WarudoControlMsg;
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE};

impl AppState {
    pub(crate) fn drain_warudo_control(&mut self) -> bool {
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
                WarudoControlMsg::CalibrateFace => {
                    self.restore_from_tray();
                    self.request_warudo_calibration(PendingCalKind::Face);
                }
                WarudoControlMsg::CalibrateHands => {
                    self.restore_from_tray();
                    self.request_warudo_calibration(PendingCalKind::Hands);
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
                    let mut backend_changed = false;

                    if let Some(ref cam_name) = cfg.camera_name {
                        let req = cam_name.trim();
                        if !req.is_empty() && !req.to_ascii_lowercase().starts_with("warudocam") {
                            let already_selected = self
                                .ctrl_ui
                                .selected_camera_name
                                .as_deref()
                                .is_some_and(|n| n.eq_ignore_ascii_case(req));
                            if !already_selected {
                                let mut matched = match_camera_by_name(&self.cameras, req);
                                if matched.is_none() {
                                    self.cameras = enumerate_cameras().unwrap_or_default();
                                    matched = match_camera_by_name(&self.cameras, req);
                                }
                                if let Some(idx) = matched {
                                    if let Some(cam) = self.cameras.iter().find(|c| c.index == idx)
                                    {
                                        self.ctrl_ui.selected_camera = Some(cam.index);
                                        self.ctrl_ui.selected_camera_sym =
                                            Some(cam.symbolic_link.clone());
                                        self.ctrl_ui.selected_camera_name = Some(cam.name.clone());
                                    }
                                } else {
                                    // Requested camera is currently offline: wait for it strictly.
                                    self.ctrl_ui.selected_camera = Some(0);
                                    self.ctrl_ui.selected_camera_sym = None;
                                    self.ctrl_ui.selected_camera_name = Some(req.to_string());
                                }
                                if self.ctrl_ui.engine == EngineKind::Synthetic {
                                    if self.model_status.fast_ready {
                                        self.ctrl_ui.engine = EngineKind::FastOnnx;
                                        backend_changed = true;
                                    } else if !self.downloading_fast {
                                        self.restore_from_tray();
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
                                self.restore_from_tray();
                                self.handle_action(HitAction::DownloadFastModels);
                            } else if target_eng == EngineKind::GnmPro
                                && !self.model_status.gnm_ready
                                && !self.downloading_gnm
                            {
                                self.ctrl_ui.engine = EngineKind::GnmPro;
                                self.restore_from_tray();
                                self.handle_action(HitAction::DownloadGnmModels);
                                backend_changed = true;
                                changed = true;
                            } else if self.ctrl_ui.engine != target_eng {
                                self.ctrl_ui.engine = target_eng;
                                if self.ctrl_ui.selected_camera.is_none() {
                                    if let Some(first) = first_physical_camera(&self.cameras) {
                                        self.ctrl_ui.selected_camera = Some(first.index);
                                        self.ctrl_ui.selected_camera_sym =
                                            Some(first.symbolic_link.clone());
                                        self.ctrl_ui.selected_camera_name =
                                            Some(first.name.clone());
                                        reload_changed = true;
                                    }
                                }
                                backend_changed = true;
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
                            self.restore_from_tray();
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

                    if let Some(reach) = cfg.hand_reach_scale {
                        let r = reach.clamp(0.5, 2.0);
                        if (self.ctrl_ui.signal_cfg.hand_reach_scale - r).abs() > 0.001 {
                            self.ctrl_ui.signal_cfg.hand_reach_scale = r;
                            cfg_changed = true;
                            changed = true;
                        }
                    }

                    if let Some(depth) = cfg.hand_depth_offset_m {
                        let d = depth.clamp(-0.20, 0.25);
                        if (self.ctrl_ui.signal_cfg.hand_depth_offset_m - d).abs() > 0.001 {
                            self.ctrl_ui.signal_cfg.hand_depth_offset_m = d;
                            cfg_changed = true;
                            changed = true;
                        }
                    }

                    if changed {
                        if reload_changed {
                            self.ctrl_ui.reload_seq = self.ctrl_ui.reload_seq.wrapping_add(1);
                            self.last_cam_sent_no = 0;
                        }
                        if backend_changed {
                            self.ctrl_ui.backend_reload_seq =
                                self.ctrl_ui.backend_reload_seq.wrapping_add(1);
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

    pub(crate) fn ensure_live_camera_and_models_for_cal(
        &mut self,
        kind: PendingCalKind,
        from_warudo: bool,
    ) -> bool {
        if self.ctrl_ui.selected_camera.is_none() {
            if self.cameras.is_empty() {
                self.cameras = enumerate_cameras().unwrap_or_default();
            }
            if from_warudo {
                if let Some(cam) = first_physical_camera(&self.cameras)
                    .or_else(|| self.cameras.first())
                    .cloned()
                {
                    self.ctrl_ui.selected_camera = Some(cam.index);
                    self.ctrl_ui.selected_camera_sym = Some(cam.symbolic_link);
                    self.ctrl_ui.selected_camera_name = Some(cam.name);
                    self.ctrl_ui.reload_seq = self.ctrl_ui.reload_seq.wrapping_add(1);
                    self.last_cam_sent_no = 0;
                    self.sync_control();
                    self.persist_settings();
                }
            }
        }
        if self.ctrl_ui.selected_camera.is_none() {
            self.set_toast("No webcam found — connect a camera and click Refresh");
            return false;
        }
        if self.ctrl_ui.engine == EngineKind::Synthetic {
            self.ctrl_ui.engine = EngineKind::FastOnnx;
            self.ctrl_ui.backend_reload_seq = self.ctrl_ui.backend_reload_seq.wrapping_add(1);
            self.sync_control();
            self.persist_settings();
        }
        if kind == PendingCalKind::Hands && !self.ctrl_ui.body_hands_enabled {
            self.ctrl_ui.body_hands_enabled = true;
            self.sync_control();
            self.persist_settings();
        }
        if !self.model_status.fast_ready {
            self.pending_cal_after_dl = Some(kind);
            if !self.downloading_fast {
                self.handle_action(HitAction::DownloadFastModels);
            }
            self.set_toast("Downloading Fast ONNX pack — calibration will start automatically...");
            return false;
        }
        if self.ctrl_ui.engine == EngineKind::GnmPro && !self.model_status.gnm_ready {
            self.pending_cal_after_dl = Some(kind);
            if !self.downloading_gnm {
                self.handle_action(HitAction::DownloadGnmModels);
            }
            self.set_toast("Downloading GNM Pro pack — calibration will start automatically...");
            return false;
        }
        if kind == PendingCalKind::Hands && !self.model_status.body_ready {
            self.pending_cal_after_dl = Some(kind);
            if !self.downloading_body {
                self.handle_action(HitAction::DownloadBodyModels);
            }
            self.set_toast("Downloading Body & Hands pack — Hand Cal will start automatically...");
            return false;
        }
        self.pending_cal_after_dl = None;
        true
    }

    pub(crate) fn try_launch_pending_cal(&mut self) {
        let Some(kind) = self.pending_cal_after_dl else {
            return;
        };
        if !self.model_status.fast_ready {
            return;
        }
        if self.ctrl_ui.engine == EngineKind::GnmPro && !self.model_status.gnm_ready {
            return;
        }
        if kind == PendingCalKind::Hands && !self.model_status.body_ready {
            if !self.downloading_body {
                self.handle_action(HitAction::DownloadBodyModels);
            }
            return;
        }
        self.pending_cal_after_dl = None;
        let mut g = self.worker.control.lock().unwrap();
        match kind {
            PendingCalKind::Face => g.calibrate_req = true,
            PendingCalKind::Phonetics => g.calibrate_phonetics_req = true,
            PendingCalKind::Hands => g.calibrate_hands_req = true,
        }
    }

    pub(crate) fn request_warudo_calibration(&mut self, kind: PendingCalKind) {
        let already_in_mode = match kind {
            PendingCalKind::Face => {
                self.snap_ui.cal_active
                    && !self.snap_ui.cal_phonetics_active
                    && !self.snap_ui.cal_hands_active
            }
            PendingCalKind::Phonetics => self.snap_ui.cal_phonetics_active,
            PendingCalKind::Hands => self.snap_ui.cal_hands_active,
        };
        if already_in_mode {
            return;
        }
        if self.ensure_live_camera_and_models_for_cal(kind, true) {
            let mut g = self.worker.control.lock().unwrap();
            match kind {
                PendingCalKind::Face => g.calibrate_req = true,
                PendingCalKind::Phonetics => g.calibrate_phonetics_req = true,
                PendingCalKind::Hands => g.calibrate_hands_req = true,
            }
        }
    }

    pub(crate) fn start_hand_cal_flow(&mut self) {
        if self.snap_ui.cal_hands_active || self.pending_cal_after_dl == Some(PendingCalKind::Hands)
        {
            self.pending_cal_after_dl = None;
            self.worker.control.lock().unwrap().cancel_cal_req = true;
            return;
        }
        if self.ensure_live_camera_and_models_for_cal(PendingCalKind::Hands, false) {
            self.worker.control.lock().unwrap().calibrate_hands_req = true;
        }
    }
}
