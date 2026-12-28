//! Background verified model pack download orchestration for Kestrel Studio.

use crate::AppState;
use kestrel_inference::{
    download_body_pack, download_fast_pack, download_gnm_pack_with_progress, gnm_pack_total_bytes,
    inspect_models, EngineKind,
};
use std::sync::atomic::Ordering;
use std::thread;

pub(crate) type DownloadResult = Result<Vec<(String, u64)>, String>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PendingCalKind {
    Face,
    Phonetics,
    Hands,
}

impl AppState {
    pub(crate) fn start_fast_download(&mut self) {
        if self.downloading_fast {
            return;
        }
        self.downloading_fast = true;
        self.set_toast("Downloading verified Fast ONNX pack...");
        let (tx, rx) = std::sync::mpsc::channel();
        self.download_fast_rx = Some(rx);
        thread::spawn(move || {
            let _ = tx.send(download_fast_pack());
        });
    }

    pub(crate) fn start_body_download(&mut self) {
        if self.downloading_body {
            return;
        }
        self.downloading_body = true;
        self.set_toast("Downloading verified Body & Hands pack...");
        let (tx, rx) = std::sync::mpsc::channel();
        self.download_body_rx = Some(rx);
        thread::spawn(move || {
            let _ = tx.send(download_body_pack());
        });
    }

    pub(crate) fn start_gnm_download(&mut self) {
        if self.downloading_gnm {
            return;
        }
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

    pub(crate) fn poll_downloads(&mut self) {
        if let Some(ref rx) = self.download_fast_rx {
            if let Ok(res) = rx.try_recv() {
                self.downloading_fast = false;
                self.download_fast_rx = None;
                self.model_status = inspect_models();
                match res {
                    Ok(files) => {
                        self.set_toast(format!("Fast pack verified ({} files)", files.len()));
                        if self.model_status.fast_ready && self.ctrl_ui.selected_camera.is_some() {
                            if self.ctrl_ui.engine == EngineKind::Synthetic {
                                self.ctrl_ui.engine = EngineKind::FastOnnx;
                            }
                            self.ctrl_ui.backend_reload_seq =
                                self.ctrl_ui.backend_reload_seq.wrapping_add(1);
                            self.sync_control();
                            self.persist_settings();
                        }
                        self.try_launch_pending_cal();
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
                        self.ctrl_ui.backend_reload_seq =
                            self.ctrl_ui.backend_reload_seq.wrapping_add(1);
                        self.sync_control();
                        self.try_launch_pending_cal();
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
                            self.ctrl_ui.backend_reload_seq =
                                self.ctrl_ui.backend_reload_seq.wrapping_add(1);
                            self.sync_control();
                            self.persist_settings();
                        }
                        self.try_launch_pending_cal();
                    }
                    Err(e) => self.set_toast(format!("GNM Pro download error: {e}")),
                }
            }
        }
    }
}
