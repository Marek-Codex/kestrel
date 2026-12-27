//! Persistent application settings stored at `%APPDATA%\PlexusForge\Kestrel\settings.json`.

use kestrel_net::{
    DEFAULT_IFACIAL_ADDR, DEFAULT_VMC_ADDR, DEFAULT_VRC_ADDR, DEFAULT_VTS_WS_URL,
    DEFAULT_WARUDO_ADDR,
};
use kestrel_signal::SignalConfig;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub use_synthetic_source: bool,
    pub camera_symbolic_link: Option<String>,
    pub camera_name: Option<String>,
    /// `0 = Synthetic, 1 = FastOnnx, 2 = GnmPro`
    pub engine: u8,
    /// `0 = Economy, 1 = Balanced, 2 = Performance, 3 = Adaptive`
    pub gpu_preset: u8,
    /// `0 = Mesh, 1 = Contours, 2 = Minimal, 3 = Off`
    pub overlay_mode: u8,
    /// Named calibration slot `0..=2` (`P1`, `P2`, `P3`).
    pub profile_slot: u8,
    pub body_hands_enabled: bool,
    pub preview_enabled: bool,
    pub global_hotkey_enabled: bool,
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
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            use_synthetic_source: true,
            camera_symbolic_link: None,
            camera_name: None,
            engine: 0,
            gpu_preset: 1,
            overlay_mode: 0,
            profile_slot: 0,
            body_hands_enabled: false,
            preview_enabled: true,
            global_hotkey_enabled: true,
            signal_cfg: SignalConfig::default(),
            out_shm: true,
            out_warudo: true,
            out_ifacial: true,
            out_vmc: true,
            out_vts: false,
            out_vrchat: false,
            out_laminar: false,
            warudo_addr: DEFAULT_WARUDO_ADDR.to_string(),
            ifacial_addr: DEFAULT_IFACIAL_ADDR.to_string(),
            vmc_addr: DEFAULT_VMC_ADDR.to_string(),
            vts_ws_url: DEFAULT_VTS_WS_URL.to_string(),
            vrchat_addr: DEFAULT_VRC_ADDR.to_string(),
        }
    }
}

impl AppSettings {
    pub fn default_path() -> Option<PathBuf> {
        std::env::var_os("APPDATA").map(|ad| {
            PathBuf::from(ad)
                .join("PlexusForge")
                .join("Kestrel")
                .join("settings.json")
        })
    }

    pub fn load_default() -> Self {
        let Some(path) = Self::default_path() else {
            return Self::default();
        };
        let Ok(txt) = std::fs::read_to_string(&path) else {
            return Self::default();
        };
        serde_json::from_str(&txt).unwrap_or_default()
    }

    pub fn save_default(&self) -> Result<PathBuf, String> {
        let path = Self::default_path().ok_or_else(|| "APPDATA env var missing".to_string())?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("create_dir_all({}) failed: {e}", parent.display()))?;
        }
        let json = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, json).map_err(|e| format!("write tmp failed: {e}"))?;
        std::fs::rename(&tmp, &path).map_err(|e| format!("rename failed: {e}"))?;
        Ok(path)
    }
}
