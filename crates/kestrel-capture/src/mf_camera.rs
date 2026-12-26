//! Native Windows Media Foundation 60 fps webcam enumeration and BGRA frame capture.

use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use windows::core::{GUID, PCWSTR};
use windows::Win32::Media::MediaFoundation::{
    IMFActivate, IMFMediaSource, IMFMediaType, IMFSourceReader, MFCreateAttributes,
    MFCreateMediaType, MFCreateSourceReaderFromMediaSource, MFEnumDeviceSources, MFMediaType_Video,
    MFShutdown, MFStartup, MFVideoFormat_ARGB32, MFVideoFormat_D16, MFVideoFormat_I420,
    MFVideoFormat_IYUV, MFVideoFormat_L8, MFVideoFormat_MJPG, MFVideoFormat_NV12,
    MFVideoFormat_RGB24, MFVideoFormat_RGB32, MFVideoFormat_UYVY, MFVideoFormat_YUY2,
    MFVideoFormat_YV12, MFSTARTUP_NOSOCKET, MF_API_VERSION, MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME,
    MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE, MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID,
    MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK, MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE,
    MF_MT_MAJOR_TYPE, MF_MT_SUBTYPE, MF_SOURCE_READERF_ENDOFSTREAM, MF_SOURCE_READERF_ERROR,
    MF_SOURCE_READERF_STREAMTICK, MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING,
    MF_SOURCE_READER_FIRST_VIDEO_STREAM,
};
use windows::Win32::System::Com::{
    CoInitializeEx, CoTaskMemFree, CoUninitialize, COINIT_MULTITHREADED,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CameraDevice {
    pub index: usize,
    pub name: String,
    pub symbolic_link: String,
}

#[derive(Debug, Clone)]
pub struct CapturedFrame {
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    /// BGRA32 top-down tightly packed (`height * stride` bytes; stride = width * 4).
    pub bgra: Vec<u8>,
    pub frame_number: u64,
    pub timestamp_100ns: i64,
}

fn read_attr_string(attr: &IMFActivate, key: &GUID) -> String {
    unsafe {
        let mut ptr = windows::core::PWSTR::null();
        let mut len = 0u32;
        if attr.GetAllocatedString(key, &mut ptr, &mut len).is_ok() && !ptr.is_null() {
            let slice = std::slice::from_raw_parts(ptr.0, len as usize);
            let s = String::from_utf16_lossy(slice);
            CoTaskMemFree(Some(ptr.0 as *const _));
            s
        } else {
            String::new()
        }
    }
}

struct ComMfGuard {
    com_init: bool,
    mf_init: bool,
}

impl ComMfGuard {
    fn new() -> Result<Self, String> {
        unsafe {
            let com_hr = CoInitializeEx(None, COINIT_MULTITHREADED);
            let com_init = com_hr.is_ok();
            MFStartup(MF_API_VERSION, MFSTARTUP_NOSOCKET)
                .map_err(|e| format!("MFStartup failed: {e}"))?;
            Ok(Self {
                com_init,
                mf_init: true,
            })
        }
    }
}

impl Drop for ComMfGuard {
    fn drop(&mut self) {
        unsafe {
            if self.mf_init {
                let _ = MFShutdown();
            }
            if self.com_init {
                CoUninitialize();
            }
        }
    }
}

fn enum_raw_activates() -> Result<Vec<IMFActivate>, String> {
    unsafe {
        let mut attrs = None;
        MFCreateAttributes(&mut attrs, 1).map_err(|e| format!("MFCreateAttributes failed: {e}"))?;
        let attrs = attrs.ok_or_else(|| "MFCreateAttributes returned null".to_string())?;
        attrs
            .SetGUID(
                &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE,
                &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID,
            )
            .map_err(|e| format!("SetGUID VIDCAP failed: {e}"))?;

        let mut list_ptr: *mut Option<IMFActivate> = std::ptr::null_mut();
        let mut count = 0u32;
        MFEnumDeviceSources(&attrs, &mut list_ptr, &mut count)
            .map_err(|e| format!("MFEnumDeviceSources failed: {e}"))?;

        let mut out = Vec::with_capacity(count as usize);
        if !list_ptr.is_null() {
            let slice = std::slice::from_raw_parts_mut(list_ptr, count as usize);
            for item in slice.iter_mut() {
                if let Some(a) = item.take() {
                    out.push(a);
                }
            }
            CoTaskMemFree(Some(list_ptr as *const _));
        }
        Ok(out)
    }
}

/// Enumerates all available video capture devices on Windows via Media Foundation.
pub fn enumerate_cameras() -> Result<Vec<CameraDevice>, String> {
    let _guard = ComMfGuard::new()?;
    let acts = enum_raw_activates()?;
    let mut devices = Vec::with_capacity(acts.len());
    for (index, a) in acts.iter().enumerate() {
        devices.push(CameraDevice {
            index,
            name: read_attr_string(a, &MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME),
            symbolic_link: read_attr_string(
                a,
                &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK,
            ),
        });
    }
    Ok(devices)
}

#[inline]
fn unpack_u64(v: u64) -> (u32, u32) {
    ((v >> 32) as u32, (v & 0xFFFF_FFFF) as u32)
}

fn score_mode(w: u32, h: u32, fps: f32) -> i32 {
    let mut s = 0i32;
    if fps >= 58.0 {
        s += 10_000;
    } else if fps >= 29.0 {
        s += 4_000;
    }
    // Prefer 1280x720@60 for crisp tracking with low USB/decode latency.
    if w == 1280 && h == 720 {
        s += 2_000;
    } else if w == 1920 && h == 1080 {
        s += 1_500;
    } else if w == 640 && h == 480 {
        s += 1_000;
    } else if w >= 640 && h >= 360 {
        s += 500;
    }
    s
}

fn classify_subtype(sub: &GUID) -> (&'static str, i32) {
    if *sub == MFVideoFormat_NV12 {
        ("NV12", 700)
    } else if *sub == MFVideoFormat_YUY2 {
        ("YUY2", 680)
    } else if *sub == MFVideoFormat_RGB32
        || *sub == MFVideoFormat_ARGB32
        || *sub == MFVideoFormat_RGB24
    {
        ("RGB", 660)
    } else if *sub == MFVideoFormat_UYVY
        || *sub == MFVideoFormat_I420
        || *sub == MFVideoFormat_IYUV
        || *sub == MFVideoFormat_YV12
    {
        ("YUV", 640)
    } else if *sub == MFVideoFormat_MJPG {
        ("MJPG", 200)
    } else if *sub == MFVideoFormat_L8 || *sub == MFVideoFormat_D16 {
        ("IR/DEPTH", -50_000)
    } else {
        ("OTHER", -10_000)
    }
}

struct ModeCandidate {
    idx: u32,
    tag: &'static str,
    w: u32,
    h: u32,
    fps: f32,
    score: i32,
}

fn negotiate_best_mode(reader: &IMFSourceReader, debug_mf: bool) -> (u32, u32, f32) {
    let stream = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
    let mut best_info = (640u32, 480u32, 30.0f32);
    let mut candidates: Vec<ModeCandidate> = Vec::new();
    let mut seen = std::collections::HashSet::new();

    unsafe {
        let mut idx = 0u32;
        while let Ok(mt) = reader.GetNativeMediaType(stream, idx) {
            let cur_idx = idx;
            idx += 1;
            let Ok(fs) = mt.GetUINT64(&MF_MT_FRAME_SIZE) else {
                continue;
            };
            let (w, h) = unpack_u64(fs);
            let (fn_, fd) = mt
                .GetUINT64(&MF_MT_FRAME_RATE)
                .map(unpack_u64)
                .unwrap_or((30, 1));
            let fps = if fd > 0 { fn_ as f32 / fd as f32 } else { 30.0 };
            let (tag, sub_bonus) = mt
                .GetGUID(&MF_MT_SUBTYPE)
                .map(|g| classify_subtype(&g))
                .unwrap_or(("OTHER", -10_000));
            let score = score_mode(w, h, fps) + sub_bonus;
            if score < 0 {
                continue;
            }
            if seen.insert((w, h, fps.round() as u32, tag)) {
                candidates.push(ModeCandidate {
                    idx: cur_idx,
                    tag,
                    w,
                    h,
                    fps,
                    score,
                });
            }
        }

        candidates.sort_by_key(|a| std::cmp::Reverse(a.score));

        if debug_mf {
            for c in candidates.iter().take(8) {
                eprintln!(
                    "[kestrel-mf] cand idx={} {} {}x{}@{:.1} score={}",
                    c.idx, c.tag, c.w, c.h, c.fps, c.score
                );
            }
        }

        let mut negotiated = false;
        for c in candidates.iter().take(8) {
            let Ok(native) = reader.GetNativeMediaType(stream, c.idx) else {
                continue;
            };
            if reader.SetCurrentMediaType(stream, None, &native).is_err() {
                continue;
            }
            let Ok(out_mt) = MFCreateMediaType() else {
                continue;
            };
            let _ = out_mt.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video);
            let _ = out_mt.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32);
            if reader.SetCurrentMediaType(stream, None, &out_mt).is_err() {
                continue;
            }
            let (mut cw, mut ch, mut cfps) = (c.w, c.h, c.fps);
            if let Ok(cur) = reader.GetCurrentMediaType(stream) {
                if let Ok(fs) = cur.GetUINT64(&MF_MT_FRAME_SIZE) {
                    let (w, h) = unpack_u64(fs);
                    if w > 0 && h > 0 {
                        cw = w;
                        ch = h;
                    }
                }
                if let Ok(fr) = cur.GetUINT64(&MF_MT_FRAME_RATE) {
                    let (fn_, fd) = unpack_u64(fr);
                    if fd > 0 {
                        cfps = fn_ as f32 / fd as f32;
                    }
                }
            }
            if (cw == c.w && ch == c.h) || cw >= 640 {
                best_info = (cw, ch, cfps);
                negotiated = true;
                if debug_mf {
                    eprintln!(
                        "[kestrel-mf] selected idx={} {} -> RGB32 {}x{}@{:.1}",
                        c.idx, c.tag, cw, ch, cfps
                    );
                }
                break;
            }
        }

        if !negotiated {
            if let Ok(fallback_mt) = MFCreateMediaType() {
                let _ = fallback_mt.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video);
                let _ = fallback_mt.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32);
                let _ = reader.SetCurrentMediaType(stream, None, &fallback_mt);
            }
            if let Ok(cur) = reader.GetCurrentMediaType(stream) {
                if let Ok(fs) = cur.GetUINT64(&MF_MT_FRAME_SIZE) {
                    let (w, h) = unpack_u64(fs);
                    if w > 0 && h > 0 {
                        best_info.0 = w;
                        best_info.1 = h;
                    }
                }
                if let Ok(fr) = cur.GetUINT64(&MF_MT_FRAME_RATE) {
                    let (fn_, fd) = unpack_u64(fr);
                    if fd > 0 {
                        best_info.2 = fn_ as f32 / fd as f32;
                    }
                }
            }
        }
    }
    best_info
}

/// Checks if a given IMFMediaType produces RGB32 (sanity helper kept minimal).
#[allow(dead_code)]
fn _is_rgb32(mt: &IMFMediaType) -> bool {
    unsafe {
        mt.GetGUID(&MF_MT_SUBTYPE)
            .is_ok_and(|g| g == MFVideoFormat_RGB32)
    }
}

pub struct CameraCapture {
    stop: Arc<AtomicBool>,
    disconnected: Arc<AtomicBool>,
    latest: Arc<Mutex<Option<CapturedFrame>>>,
    error: Arc<Mutex<Option<String>>>,
    info: Arc<Mutex<(u32, u32, f32, String)>>,
    thread: Option<JoinHandle<()>>,
}

impl CameraCapture {
    /// Opens camera by `index` (or matching `symbolic_link` if non-empty) on a dedicated thread.
    pub fn open(index: usize, symbolic_link: Option<&str>) -> Result<Self, String> {
        let stop = Arc::new(AtomicBool::new(false));
        let disconnected = Arc::new(AtomicBool::new(false));
        let latest = Arc::new(Mutex::new(None));
        let error = Arc::new(Mutex::new(None));
        let info = Arc::new(Mutex::new((0, 0, 0.0, String::new())));

        let stop_c = stop.clone();
        let disc_c = disconnected.clone();
        let latest_c = latest.clone();
        let error_c = error.clone();
        let info_c = info.clone();
        let sym_owned = symbolic_link.map(|s| s.to_string());

        let (ready_tx, ready_rx) =
            std::sync::mpsc::channel::<Result<(u32, u32, f32, String), String>>();

        let handle = thread::Builder::new()
            .name("kestrel-mf-camera".to_string())
            .spawn(move || {
                let _guard = match ComMfGuard::new() {
                    Ok(g) => g,
                    Err(e) => {
                        let _ = ready_tx.send(Err(e.clone()));
                        *error_c.lock().unwrap() = Some(e);
                        return;
                    }
                };

                let debug_mf = std::env::var_os("KESTREL_MF_DEBUG").is_some();
                let t_start = std::time::Instant::now();
                let dbg_log = |step: &str, t0: std::time::Instant| {
                    if debug_mf {
                        eprintln!(
                            "[kestrel-mf] {step}: {:.1} ms (total {:.1} ms)",
                            t0.elapsed().as_secs_f32() * 1000.0,
                            t_start.elapsed().as_secs_f32() * 1000.0
                        );
                    }
                };

                let t_enum = std::time::Instant::now();
                let acts = match enum_raw_activates() {
                    Ok(v) if !v.is_empty() => v,
                    Ok(_) => {
                        let e = "No video capture devices found.".to_string();
                        let _ = ready_tx.send(Err(e.clone()));
                        *error_c.lock().unwrap() = Some(e);
                        return;
                    }
                    Err(e) => {
                        let _ = ready_tx.send(Err(e.clone()));
                        *error_c.lock().unwrap() = Some(e);
                        return;
                    }
                };
                dbg_log("enum", t_enum);

                let links: Vec<String> = acts
                    .iter()
                    .map(|a| {
                        read_attr_string(
                            a,
                            &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK,
                        )
                    })
                    .collect();
                let chosen_idx = match select_camera_index(&links, index, sym_owned.as_deref()) {
                    Ok(i) => i,
                    Err(msg) => {
                        let _ = ready_tx.send(Err(msg.clone()));
                        *error_c.lock().unwrap() = Some(msg);
                        return;
                    }
                };

                let act = &acts[chosen_idx];
                let dev_name = read_attr_string(act, &MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME);

                let (source, reader, w, h, fps) = unsafe {
                    let t_act = std::time::Instant::now();
                    let source: IMFMediaSource = match act.ActivateObject() {
                        Ok(s) => s,
                        Err(e) => {
                            let msg = format!("ActivateObject('{dev_name}') failed: {e}");
                            let _ = ready_tx.send(Err(msg.clone()));
                            *error_c.lock().unwrap() = Some(msg);
                            return;
                        }
                    };
                    dbg_log("activate", t_act);

                    let t_rdr = std::time::Instant::now();
                    let mut attrs = None;
                    let _ = MFCreateAttributes(&mut attrs, 1);
                    if let Some(ref a) = attrs {
                        let _ = a.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1);
                    }
                    let reader: IMFSourceReader =
                        match MFCreateSourceReaderFromMediaSource(&source, attrs.as_ref()) {
                            Ok(r) => r,
                            Err(e) => {
                                let _ = source.Shutdown();
                                let msg = format!("MFCreateSourceReader failed: {e}");
                                let _ = ready_tx.send(Err(msg.clone()));
                                *error_c.lock().unwrap() = Some(msg);
                                return;
                            }
                        };
                    dbg_log("create_reader", t_rdr);

                    let t_neg = std::time::Instant::now();
                    let (w, h, fps) = negotiate_best_mode(&reader, debug_mf);
                    dbg_log("negotiate", t_neg);
                    (source, reader, w, h, fps)
                };

                *info_c.lock().unwrap() = (w, h, fps, dev_name.clone());
                let _ = ready_tx.send(Ok((w, h, fps, dev_name)));

                let expected_stride = w * 4;
                let mut frame_no = 0u64;
                let mut consecutive_errs = 0u32;
                let t_first = std::time::Instant::now();
                let mut logged_first = false;
                while !stop_c.load(Ordering::Acquire) {
                    unsafe {
                        let mut stream_idx = 0u32;
                        let mut flags = 0u32;
                        let mut ts = 0i64;
                        let mut sample = None;
                        let hr = reader.ReadSample(
                            MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32,
                            0,
                            Some(&mut stream_idx),
                            Some(&mut flags),
                            Some(&mut ts),
                            Some(&mut sample),
                        );
                        let fatal_flag = (flags & MF_SOURCE_READERF_ERROR.0 as u32) != 0;
                        let eos_flag = (flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32) != 0;
                        if hr.is_err() || fatal_flag || eos_flag {
                            consecutive_errs = consecutive_errs.saturating_add(1);
                            if fatal_flag || consecutive_errs >= 25 {
                                *error_c.lock().unwrap() =
                                    Some("Camera stream disconnected".to_string());
                                disc_c.store(true, Ordering::Release);
                                break;
                            }
                            thread::sleep(std::time::Duration::from_millis(10));
                            continue;
                        }
                        if (flags & MF_SOURCE_READERF_STREAMTICK.0 as u32) != 0 {
                            continue;
                        }
                        let Some(sample) = sample else {
                            thread::sleep(std::time::Duration::from_millis(1));
                            continue;
                        };
                        let Ok(buf) = sample.ConvertToContiguousBuffer() else {
                            continue;
                        };
                        let mut data_ptr: *mut u8 = std::ptr::null_mut();
                        let mut max_len = 0u32;
                        let mut cur_len = 0u32;
                        if buf
                            .Lock(&mut data_ptr, Some(&mut max_len), Some(&mut cur_len))
                            .is_ok()
                            && !data_ptr.is_null()
                            && cur_len > 0
                        {
                            let need = (expected_stride * h) as usize;
                            let copy_len = need.min(cur_len as usize);
                            let mut bgra = vec![0u8; need];
                            std::ptr::copy_nonoverlapping(data_ptr, bgra.as_mut_ptr(), copy_len);
                            let _ = buf.Unlock();

                            // Force alpha=255 for clean Direct2D/Laminar display (RGB32 leaves alpha undefined/0).
                            for px in bgra.as_chunks_mut::<4>().0 {
                                px[3] = 255;
                            }

                            consecutive_errs = 0;
                            frame_no = frame_no.wrapping_add(1);
                            if !logged_first {
                                dbg_log("first_frame", t_first);
                                logged_first = true;
                            }
                            *latest_c.lock().unwrap() = Some(CapturedFrame {
                                width: w,
                                height: h,
                                stride: expected_stride,
                                bgra,
                                frame_number: frame_no,
                                timestamp_100ns: ts,
                            });
                        }
                    }
                }
                drop(reader);
                unsafe {
                    let _ = source.Shutdown();
                }
            })
            .map_err(|e| format!("Failed to spawn camera thread: {e}"))?;

        match ready_rx.recv_timeout(std::time::Duration::from_secs(12)) {
            Ok(Ok(_)) => Ok(Self {
                stop,
                disconnected,
                latest,
                error,
                info,
                thread: Some(handle),
            }),
            Ok(Err(e)) => {
                stop.store(true, Ordering::Release);
                let _ = handle.join();
                Err(e)
            }
            Err(_) => {
                stop.store(true, Ordering::Release);
                let _ = handle.join();
                Err("Timed out opening camera".to_string())
            }
        }
    }

    pub fn format_info(&self) -> (u32, u32, f32, String) {
        self.info.lock().unwrap().clone()
    }

    pub fn take_latest(&self) -> Option<CapturedFrame> {
        self.latest.lock().unwrap().take()
    }

    pub fn last_error(&self) -> Option<String> {
        self.error.lock().unwrap().clone()
    }

    pub fn is_disconnected(&self) -> bool {
        self.disconnected.load(Ordering::Acquire)
    }
}

impl Drop for CameraCapture {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(h) = self.thread.take() {
            let _ = h.join();
        }
    }
}

/// Resolves a camera index strictly honoring `symbolic_link` when provided.
/// Never falls back to a different device index if the selected USB camera disappeared.
fn select_camera_index(
    links: &[String],
    index: usize,
    symbolic_link: Option<&str>,
) -> Result<usize, String> {
    if links.is_empty() {
        return Err("No video capture devices found.".to_string());
    }
    if let Some(sym) = symbolic_link {
        if !sym.is_empty() {
            return links.iter().position(|l| l == sym).ok_or_else(|| {
                "Selected camera disconnected (waiting for matching device)".to_string()
            });
        }
    }
    Ok(index.min(links.len() - 1))
}

/// Helper to keep PCWSTR import warm for future symbolic-link device activation.
#[allow(dead_code)]
fn _pcwstr_unused(_: PCWSTR) {}

#[cfg(test)]
mod tests {
    use super::select_camera_index;

    #[test]
    fn select_camera_index_never_falls_back_when_symbolic_link_missing() {
        let links = vec![
            r"\\?\usb#room_cam".to_string(),
            r"\\?\usb#logitech_brio".to_string(),
        ];
        assert_eq!(
            select_camera_index(&links, 0, Some(r"\\?\usb#logitech_brio")),
            Ok(1)
        );
        assert!(select_camera_index(&links, 0, Some(r"\\?\usb#unplugged_cam")).is_err());
        assert_eq!(select_camera_index(&links, 5, None), Ok(1));
        assert!(select_camera_index(&[], 0, None).is_err());
    }
}
