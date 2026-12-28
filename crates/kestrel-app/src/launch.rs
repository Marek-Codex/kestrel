//! Command-line launch argument parsing, strict camera identity matching, and startup toasts.

use crate::settings::AppSettings;
use kestrel_capture::CameraDevice;
use kestrel_inference::EngineKind;

pub fn engine_from_u8(v: u8) -> EngineKind {
    match v {
        1 => EngineKind::FastOnnx,
        2 => EngineKind::GnmPro,
        _ => EngineKind::Synthetic,
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LaunchOptions {
    pub background: bool,
    pub warudo_managed: bool,
    pub warudo_port: Option<u16>,
    pub camera_name: Option<String>,
}

pub fn parse_launch_args<I: IntoIterator<Item = String>>(args: I) -> LaunchOptions {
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

pub fn match_camera_by_name(cameras: &[CameraDevice], query: &str) -> Option<usize> {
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

/// Matches a camera by unique exact friendly name (excluding `WarudoCam*`) for legacy
/// name-only recovery. Never uses substring matching, and returns `None` if zero or two+
/// physical devices share the exact same name so Kestrel waits instead of guessing.
pub fn resolve_unique_exact_camera_by_name<'a>(
    cameras: &'a [CameraDevice],
    expected_name: &str,
) -> Option<&'a CameraDevice> {
    let trimmed = expected_name.trim();
    if trimmed.is_empty() || trimmed.to_ascii_lowercase().starts_with("warudocam") {
        return None;
    }
    let mut exact_cs = cameras.iter().filter(|c| {
        !c.name.to_ascii_lowercase().starts_with("warudocam") && c.name.trim() == trimmed
    });
    if let Some(first) = exact_cs.next() {
        return exact_cs.next().is_none().then_some(first);
    }
    let mut exact_ci = cameras.iter().filter(|c| {
        !c.name.to_ascii_lowercase().starts_with("warudocam")
            && c.name.trim().eq_ignore_ascii_case(trimmed)
    });
    let first = exact_ci.next()?;
    exact_ci.next().is_none().then_some(first)
}

pub fn resolve_saved_camera(settings: &AppSettings, cameras: &[CameraDevice]) -> Option<usize> {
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
            return resolve_unique_exact_camera_by_name(cameras, name).map(|c| c.index);
        }
    }
    None
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StartupCameraPlan {
    pub selected_camera: Option<usize>,
    pub selected_camera_sym: Option<String>,
    pub selected_camera_name: Option<String>,
    pub waiting_for_saved: bool,
}

pub fn has_saved_camera_identity(settings: &AppSettings) -> bool {
    !settings.use_synthetic_source
        && (settings
            .camera_symbolic_link
            .as_deref()
            .is_some_and(|s| !s.is_empty())
            || settings
                .camera_name
                .as_deref()
                .is_some_and(|s| !s.is_empty()))
}

pub fn first_physical_camera(cameras: &[CameraDevice]) -> Option<&CameraDevice> {
    cameras
        .iter()
        .find(|c| !c.name.to_ascii_lowercase().starts_with("warudocam"))
}

/// Resolves the startup camera identity using strict 3-way semantics:
/// 1. Explicit `--camera-name` override (while preserving a recorded symlink when names match).
/// 2. Previously saved camera identity in `settings.json` (waits if unplugged; never switches cams).
/// 3. First install (`!has_saved_camera_identity`): auto-picks first non-`WarudoCam` in background mode.
pub fn resolve_startup_camera(
    settings: &AppSettings,
    launch_opts: &LaunchOptions,
    cameras: &[CameraDevice],
) -> StartupCameraPlan {
    let has_saved = has_saved_camera_identity(settings);
    let saved_sym = settings
        .camera_symbolic_link
        .clone()
        .filter(|s| !s.is_empty());
    let saved_name = settings.camera_name.clone().filter(|s| !s.is_empty());

    if let Some(req_raw) = launch_opts.camera_name.as_deref() {
        let req = req_raw.trim();
        if !req.is_empty() && !req.to_ascii_lowercase().starts_with("warudocam") {
            let matches_saved_name_with_sym = has_saved
                && saved_sym.is_some()
                && saved_name
                    .as_deref()
                    .is_some_and(|n| n.eq_ignore_ascii_case(req));
            if !matches_saved_name_with_sym {
                if let Some(idx) = match_camera_by_name(cameras, req) {
                    if let Some(cam) = cameras.iter().find(|c| c.index == idx) {
                        return StartupCameraPlan {
                            selected_camera: Some(cam.index),
                            selected_camera_sym: Some(cam.symbolic_link.clone()),
                            selected_camera_name: Some(cam.name.clone()),
                            waiting_for_saved: false,
                        };
                    }
                }
                return StartupCameraPlan {
                    selected_camera: Some(0),
                    selected_camera_sym: None,
                    selected_camera_name: Some(req.to_string()),
                    waiting_for_saved: true,
                };
            }
        }
    }

    if has_saved {
        if let Some(idx) = resolve_saved_camera(settings, cameras) {
            if let Some(cam) = cameras.iter().find(|c| c.index == idx) {
                return StartupCameraPlan {
                    selected_camera: Some(cam.index),
                    selected_camera_sym: Some(cam.symbolic_link.clone()),
                    selected_camera_name: Some(cam.name.clone()),
                    waiting_for_saved: false,
                };
            }
        }
        return StartupCameraPlan {
            selected_camera: Some(0),
            selected_camera_sym: saved_sym,
            selected_camera_name: saved_name,
            waiting_for_saved: true,
        };
    }

    if launch_opts.background || launch_opts.warudo_managed {
        if let Some(cam) = first_physical_camera(cameras) {
            return StartupCameraPlan {
                selected_camera: Some(cam.index),
                selected_camera_sym: Some(cam.symbolic_link.clone()),
                selected_camera_name: Some(cam.name.clone()),
                waiting_for_saved: false,
            };
        }
    }

    StartupCameraPlan {
        selected_camera: None,
        selected_camera_sym: None,
        selected_camera_name: None,
        waiting_for_saved: false,
    }
}

pub fn startup_toast(hotkey_conflicts: &[&str]) -> (String, u64) {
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

    #[test]
    fn startup_camera_first_install_picks_first_physical_non_warudocam() {
        let cameras = vec![
            cam(0, "WarudoCam #0", r"\\?\root#warudo"),
            cam(1, "Logitech BRIO", r"\\?\usb#brio"),
            cam(2, "Room Cam", r"\\?\usb#room"),
        ];
        let settings = AppSettings::default();
        let bg = LaunchOptions {
            background: true,
            warudo_managed: true,
            ..Default::default()
        };
        let plan = resolve_startup_camera(&settings, &bg, &cameras);
        assert_eq!(
            plan,
            StartupCameraPlan {
                selected_camera: Some(1),
                selected_camera_sym: Some(r"\\?\usb#brio".to_string()),
                selected_camera_name: Some("Logitech BRIO".to_string()),
                waiting_for_saved: false,
            }
        );

        let interactive = resolve_startup_camera(&settings, &LaunchOptions::default(), &cameras);
        assert_eq!(interactive.selected_camera, None);
        assert!(!interactive.waiting_for_saved);
    }

    #[test]
    fn startup_camera_waits_for_unplugged_saved_device_in_background_mode() {
        let cameras = vec![
            cam(0, "Room Cam", r"\\?\usb#room"),
            cam(1, "Logitech BRIO", r"\\?\usb#other_brio"),
        ];
        let bg = LaunchOptions {
            background: true,
            warudo_managed: true,
            ..Default::default()
        };

        // Symlink-pinned camera missing (even though another Logitech BRIO is present).
        let settings_sym = AppSettings {
            use_synthetic_source: false,
            camera_symbolic_link: Some(r"\\?\usb#saved_brio".to_string()),
            camera_name: Some("Logitech BRIO".to_string()),
            ..Default::default()
        };
        let plan_sym = resolve_startup_camera(&settings_sym, &bg, &cameras);
        assert_eq!(
            plan_sym,
            StartupCameraPlan {
                selected_camera: Some(0),
                selected_camera_sym: Some(r"\\?\usb#saved_brio".to_string()),
                selected_camera_name: Some("Logitech BRIO".to_string()),
                waiting_for_saved: true,
            }
        );

        // Legacy name-only saved camera missing.
        let settings_name = AppSettings {
            use_synthetic_source: false,
            camera_symbolic_link: None,
            camera_name: Some("Desk Cam".to_string()),
            ..Default::default()
        };
        let plan_name = resolve_startup_camera(&settings_name, &bg, &cameras);
        assert_eq!(
            plan_name,
            StartupCameraPlan {
                selected_camera: Some(0),
                selected_camera_sym: None,
                selected_camera_name: Some("Desk Cam".to_string()),
                waiting_for_saved: true,
            }
        );
    }

    #[test]
    fn startup_camera_explicit_cli_camera_name_opens_or_waits_for_requested() {
        let cameras = vec![
            cam(0, "Room Cam", r"\\?\usb#room"),
            cam(1, "Logitech BRIO", r"\\?\usb#brio"),
        ];
        let settings = AppSettings {
            use_synthetic_source: false,
            camera_symbolic_link: Some(r"\\?\usb#room".to_string()),
            camera_name: Some("Room Cam".to_string()),
            ..Default::default()
        };

        let present = LaunchOptions {
            background: true,
            warudo_managed: true,
            camera_name: Some("Logitech BRIO".to_string()),
            ..Default::default()
        };
        assert_eq!(
            resolve_startup_camera(&settings, &present, &cameras),
            StartupCameraPlan {
                selected_camera: Some(1),
                selected_camera_sym: Some(r"\\?\usb#brio".to_string()),
                selected_camera_name: Some("Logitech BRIO".to_string()),
                waiting_for_saved: false,
            }
        );

        let missing = LaunchOptions {
            background: true,
            warudo_managed: true,
            camera_name: Some("Unplugged Cam".to_string()),
            ..Default::default()
        };
        assert_eq!(
            resolve_startup_camera(&settings, &missing, &cameras),
            StartupCameraPlan {
                selected_camera: Some(0),
                selected_camera_sym: None,
                selected_camera_name: Some("Unplugged Cam".to_string()),
                waiting_for_saved: true,
            }
        );
    }

    #[test]
    fn unique_exact_camera_name_rejects_partial_cousins_and_ambiguous_duplicates() {
        let cousins = vec![
            cam(0, "Logitech BRIO 4K", r"\\?\usb#brio4k"),
            cam(1, "Logitech BRIO Stream", r"\\?\usb#briostream"),
        ];
        assert_eq!(
            resolve_unique_exact_camera_by_name(&cousins, "Logitech BRIO").map(|c| c.index),
            None
        );

        let legacy_brio = AppSettings {
            use_synthetic_source: false,
            camera_symbolic_link: None,
            camera_name: Some("Logitech BRIO".to_string()),
            ..Default::default()
        };
        let bg = LaunchOptions {
            background: true,
            warudo_managed: true,
            ..Default::default()
        };
        assert_eq!(resolve_saved_camera(&legacy_brio, &cousins), None);
        assert!(resolve_startup_camera(&legacy_brio, &bg, &cousins).waiting_for_saved);

        let dupes = vec![
            cam(0, "Logitech BRIO", r"\\?\usb#brio_a"),
            cam(1, "Logitech BRIO", r"\\?\usb#brio_b"),
        ];
        assert_eq!(
            resolve_unique_exact_camera_by_name(&dupes, "Logitech BRIO").map(|c| c.index),
            None
        );
        assert_eq!(resolve_saved_camera(&legacy_brio, &dupes), None);
        assert!(resolve_startup_camera(&legacy_brio, &bg, &dupes).waiting_for_saved);

        let exact_with_cousin = vec![
            cam(0, "Logitech BRIO 4K", r"\\?\usb#brio4k"),
            cam(1, "Logitech BRIO", r"\\?\usb#brio_exact"),
        ];
        assert_eq!(
            resolve_unique_exact_camera_by_name(&exact_with_cousin, "Logitech BRIO")
                .map(|c| c.index),
            Some(1)
        );
        assert_eq!(
            resolve_saved_camera(&legacy_brio, &exact_with_cousin),
            Some(1)
        );
    }
}
