//! Direct2D Studio workspace rendering, hit-testing, and Smoke UI layout.

use crate::overlay_hud::{draw_3d_synthetic_rig, draw_live_camera_overlay, HandCalHudGuide};
use crate::ui_d2d::{
    rgba, Align, RectF, COL_ACCENT, COL_ACCENT_HOVER, COL_ACCENT_INK, COL_ACCENT_TINT, COL_AMBER,
    COL_CRIMSON, COL_EMBER, COL_EMERALD, COL_HI, COL_LINE, COL_LINE_STRONG, COL_LO, COL_MID,
    COL_NAV_ACTIVE, COL_PANEL, COL_RAISED, COL_VIOLET_TEXT, COL_VIOLET_TINT, COL_WASH,
    COL_WASH_HOVER,
};
use crate::{AppState, APP_VERSION, BOTTOM_H, CAPTION_BTN_W, PANEL_RADIUS, SIDEBAR_W, TITLEBAR_H};
use kestrel_inference::{gnm_pack_total_bytes, EngineKind, GpuPreset};
use kestrel_proto::{
    ArKitBlendshape as A, VrmExpression as V, KESTREL_FLAG_AUDIO_LIPS, KESTREL_FLAG_BLINK_LOCKED,
    KESTREL_FLAG_CALIBRATED, KESTREL_FLAG_FACE_VALID, KESTREL_FLAG_FROZEN,
    KESTREL_FLAG_TRACKING_DEGRADED,
};
use std::sync::atomic::Ordering;
use windows::Win32::Foundation::RECT;
use windows::Win32::UI::WindowsAndMessaging::{GetClientRect, IsZoomed};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum HitAction {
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
    StartHandCal,
    TriggerHandCapture,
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
pub(crate) struct HitZone {
    pub(crate) rect: RectF,
    pub(crate) action: HitAction,
}

pub(crate) fn hit_test_action(zones: &[HitZone], x: f32, y: f32) -> Option<(HitAction, RectF)> {
    zones
        .iter()
        .rev()
        .find(|z| z.rect.contains(x, y))
        .map(|z| (z.action, z.rect))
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
    pub(crate) fn render(&mut self) {
        if self.client_w_px <= 0 || self.client_h_px <= 0 {
            let mut rc = RECT::default();
            if unsafe { GetClientRect(self.hwnd, &mut rc).is_ok() } {
                self.client_w_px = rc.right - rc.left;
                self.client_h_px = rc.bottom - rc.top;
            }
        }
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
            let sel = self.is_camera_device_selected(cam);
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

        let std_cal_active = self.snap_ui.cal_active
            && !self.snap_ui.cal_phonetics_active
            && !self.snap_ui.cal_hands_active;
        let cal_bw = (sb_w - 8.0) / 3.0;
        let cal_r = RectF::new(sb_x, y, sb_x + cal_bw, y + 24.0);
        let cal_lbl = if std_cal_active {
            "Cancel"
        } else if self.snap_ui.face_calibrated {
            "Face ✓"
        } else {
            "Face Cal"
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
        let ph_r = RectF::new(sb_x + cal_bw + 4.0, y, sb_x + cal_bw * 2.0 + 4.0, y + 24.0);
        let ph_lbl = if ph_active {
            "Cancel"
        } else if self.snap_ui.phonetics_calibrated {
            "Voice ✓"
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

        let hand_active = self.snap_ui.cal_hands_active;
        let hand_r = RectF::new(sb_x + cal_bw * 2.0 + 8.0, y, sb_x + sb_w, y + 24.0);
        let hand_lbl = if hand_active {
            "Cancel"
        } else if self.snap_ui.hands_calibrated {
            "Hands ✓"
        } else {
            "Hands"
        };
        self.d2d.fill_and_stroke_round_rect(
            hand_r,
            6.0,
            if hand_active {
                COL_CRIMSON
            } else if hov == Some(HitAction::StartHandCal) {
                COL_WASH_HOVER
            } else if self.snap_ui.hands_calibrated {
                rgba(0x34, 0xD3, 0x99, 0.16)
            } else {
                COL_RAISED
            },
            if hand_active {
                COL_CRIMSON
            } else if self.snap_ui.hands_calibrated {
                COL_EMERALD
            } else {
                COL_LINE_STRONG
            },
        );
        self.d2d.draw_text(
            hand_lbl,
            hand_r,
            if hand_active {
                COL_HI
            } else if self.ctrl_ui.engine == EngineKind::Synthetic {
                COL_LO
            } else if self.snap_ui.hands_calibrated {
                COL_EMERALD
            } else {
                COL_HI
            },
            &self.d2d.fonts.small,
            Align::Center,
        );
        self.hit_zones.push(HitZone {
            rect: hand_r,
            action: HitAction::StartHandCal,
        });
        y += 27.0;

        let rec_r = RectF::new(sb_x, y, sb_x + (sb_w - 4.0) * 0.62, y + 21.0);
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
            "Recenter (F8)",
            rec_r,
            COL_HI,
            &self.d2d.fonts.small,
            Align::Center,
        );
        self.hit_zones.push(HitZone {
            rect: rec_r,
            action: HitAction::Recenter,
        });

        let rst_r = RectF::new(rec_r.right + 4.0, y, sb_x + sb_w, y + 21.0);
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
            "Reset Slot",
            rst_r,
            COL_MID,
            &self.d2d.fonts.small,
            Align::Center,
        );
        self.hit_zones.push(HitZone {
            rect: rst_r,
            action: HitAction::ResetCalibration,
        });
        y += 24.5;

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

        let hand_guide = self.snap_ui.cal_hands_active.then(|| {
            let mirror = self.ctrl_ui.signal_cfg.mirror_x;
            HandCalHudGuide {
                recording: self.snap_ui.cal_hands_recording,
                ready: self.snap_ui.cal_hands_ready,
                ready_on_screen_right: if mirror {
                    !self.snap_ui.cal_hands_on_image_right
                } else {
                    self.snap_ui.cal_hands_on_image_right
                },
                progress: self.snap_ui.cal_progress,
            }
        });

        if let (Some(cam_r), Some(ref ov)) = (drawn_cam_rect, &self.snap_ui.overlay) {
            draw_live_camera_overlay(
                &self.d2d,
                cam_r,
                vp_r,
                ov,
                f,
                self.ctrl_ui.signal_cfg.mirror_x,
                self.overlay_mode,
                hand_guide,
            );
        } else {
            let live_missing = is_live_engine && self.snap_ui.engine_error.is_some();
            draw_3d_synthetic_rig(
                &self.d2d,
                vp_r,
                f,
                live_missing,
                self.overlay_mode,
                hand_guide,
            );
        }

        // Diagnostic card when live engine is unavailable, downloading models, or camera offline.
        if is_live_engine
            && (self.snap_ui.engine_error.is_some()
                || self.ctrl_ui.selected_camera.is_none()
                || self.downloading_fast
                || self.downloading_body
                || (self.downloading_gnm && self.ctrl_ui.engine == EngineKind::GnmPro))
        {
            let is_gnm_dl = self.downloading_gnm && self.ctrl_ui.engine == EngineKind::GnmPro;
            let is_any_dl = is_gnm_dl || self.downloading_fast || self.downloading_body;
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
            } else if self.downloading_fast {
                "Downloading verified Fast ONNX pack..."
            } else if self.downloading_body {
                "Downloading verified Body & Hands pack (~15.5 MB)..."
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
                if is_any_dl { COL_ACCENT } else { COL_EMBER },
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
            if self.snap_ui.cal_hands_active {
                let recording = self.snap_ui.cal_hands_recording;
                let ready = self.snap_ui.cal_hands_ready;
                let border = if recording || ready {
                    COL_EMERALD
                } else {
                    COL_ACCENT
                };
                let ov = RectF::new(
                    vp_r.left + 20.0,
                    vp_r.bottom - 78.0,
                    vp_r.right - 96.0,
                    vp_r.bottom - 14.0,
                );
                self.d2d
                    .fill_and_stroke_round_rect(ov, 10.0, rgba(0x0B, 0x0C, 0x0E, 0.94), border);
                let btn_area_w = 166.0;
                let text_right = (ov.right - btn_area_w - 10.0).max(ov.left + 120.0);
                self.d2d.draw_text(
                    &self.snap_ui.cal_prompt,
                    RectF::new(ov.left + 14.0, ov.top + 8.0, text_right, ov.top + 38.0),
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
                    ov.right - 160.0,
                    ov.top + 14.0,
                    ov.right - 12.0,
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
                        "Capturing Palm...",
                        start_r,
                        COL_EMERALD,
                        &self.d2d.fonts.small,
                        Align::Center,
                    );
                } else {
                    self.d2d.fill_round_rect(
                        start_r,
                        7.0,
                        if ready {
                            COL_EMERALD
                        } else if hov == Some(HitAction::TriggerHandCapture) {
                            COL_ACCENT_HOVER
                        } else {
                            COL_ACCENT
                        },
                    );
                    self.d2d.draw_text(
                        "Start Hand Cal (Space)",
                        start_r,
                        COL_ACCENT_INK,
                        &self.d2d.fonts.small,
                        Align::Center,
                    );
                    self.hit_zones.push(HitZone {
                        rect: start_r,
                        action: HitAction::TriggerHandCapture,
                    });
                }
            } else if self.snap_ui.cal_phonetics_active {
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
        } else if degraded
            && ((f.flags & KESTREL_FLAG_FACE_VALID) == 0 || self.snap_ui.backend_degraded)
        {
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
