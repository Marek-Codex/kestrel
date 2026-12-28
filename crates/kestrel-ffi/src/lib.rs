//! Stable C ABI (`kestrel.dll`) for Unity, Warudo, Unreal, Godot, Blender, C/C++, C#, and Python.

#![allow(clippy::missing_safety_doc)]

use kestrel_capture::enumerate_cameras;
use kestrel_inference::{inspect_models, probe_runtime};
use kestrel_proto::{
    now_ns, KestrelFrame, PollResult, SharedPublisher, SharedSubscriber, ARKIT_NAMES, OPENXR_NAMES,
    VRM_NAMES,
};
use kestrel_signal::{CalibrationProfile, RawTrackingSample, SignalConfig, SignalProcessor};
use std::ffi::{c_char, CStr, CString};
use std::sync::OnceLock;

const VERSION_C: &[u8] = concat!(env!("CARGO_PKG_VERSION"), "\0").as_bytes();

fn cstr_opt<'a>(ptr: *const c_char) -> Option<&'a str> {
    if ptr.is_null() {
        return None;
    }
    unsafe { CStr::from_ptr(ptr).to_str().ok() }
}

fn alloc_cstring(s: String) -> *mut c_char {
    CString::new(s.replace('\0', ""))
        .map(|c| c.into_raw())
        .unwrap_or(std::ptr::null_mut())
}

#[no_mangle]
pub extern "C" fn kestrel_version() -> *const c_char {
    VERSION_C.as_ptr() as *const c_char
}

#[no_mangle]
pub extern "C" fn kestrel_now_ns() -> u64 {
    now_ns()
}

#[no_mangle]
pub extern "C" fn kestrel_arkit_name(index: u32) -> *const c_char {
    static NAMES: OnceLock<Vec<CString>> = OnceLock::new();
    let list = NAMES.get_or_init(|| {
        ARKIT_NAMES
            .iter()
            .map(|s| CString::new(*s).unwrap_or_default())
            .collect()
    });
    list.get(index as usize)
        .map(|s| s.as_ptr())
        .unwrap_or(std::ptr::null())
}

#[no_mangle]
pub extern "C" fn kestrel_openxr_name(index: u32) -> *const c_char {
    static NAMES: OnceLock<Vec<CString>> = OnceLock::new();
    let list = NAMES.get_or_init(|| {
        OPENXR_NAMES
            .iter()
            .map(|s| CString::new(*s).unwrap_or_default())
            .collect()
    });
    list.get(index as usize)
        .map(|s| s.as_ptr())
        .unwrap_or(std::ptr::null())
}

#[no_mangle]
pub extern "C" fn kestrel_vrm_name(index: u32) -> *const c_char {
    static NAMES: OnceLock<Vec<CString>> = OnceLock::new();
    let list = NAMES.get_or_init(|| {
        VRM_NAMES
            .iter()
            .map(|s| CString::new(*s).unwrap_or_default())
            .collect()
    });
    list.get(index as usize)
        .map(|s| s.as_ptr())
        .unwrap_or(std::ptr::null())
}

#[no_mangle]
pub unsafe extern "C" fn kestrel_free_string(ptr: *mut c_char) {
    if !ptr.is_null() {
        drop(CString::from_raw(ptr));
    }
}

/* -------------------- Shared Memory Subscriber -------------------- */

#[no_mangle]
pub unsafe extern "C" fn kestrel_subscriber_create(
    channel_utf8: *const c_char,
) -> *mut SharedSubscriber {
    Box::into_raw(Box::new(SharedSubscriber::new(cstr_opt(channel_utf8))))
}

#[no_mangle]
pub unsafe extern "C" fn kestrel_subscriber_poll(
    sub: *mut SharedSubscriber,
    out_frame: *mut KestrelFrame,
) -> i32 {
    if sub.is_null() || out_frame.is_null() {
        return PollResult::Disconnected as i32;
    }
    (*sub).poll(&mut *out_frame) as i32
}

#[no_mangle]
pub unsafe extern "C" fn kestrel_subscriber_destroy(sub: *mut SharedSubscriber) {
    if !sub.is_null() {
        drop(Box::from_raw(sub));
    }
}

/* -------------------- Shared Memory Publisher -------------------- */

#[no_mangle]
pub unsafe extern "C" fn kestrel_publisher_create(
    channel_utf8: *const c_char,
) -> *mut SharedPublisher {
    match SharedPublisher::create(cstr_opt(channel_utf8)) {
        Ok(p) => Box::into_raw(Box::new(p)),
        Err(_) => std::ptr::null_mut(),
    }
}

#[no_mangle]
pub unsafe extern "C" fn kestrel_publisher_submit(
    publisher: *mut SharedPublisher,
    frame: *const KestrelFrame,
) -> i32 {
    if publisher.is_null() || frame.is_null() {
        return 0;
    }
    (*publisher).publish(&*frame);
    1
}

#[no_mangle]
pub unsafe extern "C" fn kestrel_publisher_destroy(publisher: *mut SharedPublisher) {
    if !publisher.is_null() {
        drop(Box::from_raw(publisher));
    }
}

/* -------------------- Standalone Anti-Jank Signal Processor -------------------- */

#[no_mangle]
pub extern "C" fn kestrel_signal_create() -> *mut SignalProcessor {
    Box::into_raw(Box::new(SignalProcessor::new(
        SignalConfig::default(),
        CalibrationProfile::default(),
    )))
}

#[no_mangle]
pub unsafe extern "C" fn kestrel_signal_set_config_json(
    sig: *mut SignalProcessor,
    json_utf8: *const c_char,
) -> i32 {
    if sig.is_null() {
        return 0;
    }
    let Some(js) = cstr_opt(json_utf8) else {
        return 0;
    };
    let Ok(cfg) = serde_json::from_str::<SignalConfig>(js) else {
        return 0;
    };
    (*sig).set_config(cfg);
    1
}

#[no_mangle]
pub unsafe extern "C" fn kestrel_signal_recenter(sig: *mut SignalProcessor) {
    if !sig.is_null() {
        (*sig).recenter_now();
    }
}

#[no_mangle]
pub unsafe extern "C" fn kestrel_signal_process(
    sig: *mut SignalProcessor,
    raw_frame: *const KestrelFrame,
    dt_sec: f32,
    out_frame: *mut KestrelFrame,
) -> i32 {
    if sig.is_null() || raw_frame.is_null() || out_frame.is_null() {
        return 0;
    }
    let rf = &*raw_frame;
    let raw = RawTrackingSample {
        face_valid: (rf.flags & kestrel_proto::KESTREL_FLAG_FACE_VALID) != 0,
        left_hand_valid: (rf.flags & kestrel_proto::KESTREL_FLAG_LEFT_HAND_VALID) != 0,
        right_hand_valid: (rf.flags & kestrel_proto::KESTREL_FLAG_RIGHT_HAND_VALID) != 0,
        pose_valid: (rf.flags & kestrel_proto::KESTREL_FLAG_POSE_VALID) != 0,
        is_gnm_engine: (rf.flags & kestrel_proto::KESTREL_FLAG_GNM_ENGINE) != 0,
        has_native_openxr: rf.openxr.iter().any(|&v| v > 0.0),
        timestamp_ns: rf.timestamp_ns,
        confidence: rf.confidence,
        inference_ms: rf.inference_ms,
        head_pos: rf.head_pos,
        head_euler_deg: rf.head_euler_deg,
        left_eye_euler_deg: rf.left_eye_euler_deg,
        right_eye_euler_deg: rf.right_eye_euler_deg,
        arkit: rf.arkit,
        openxr: rf.openxr,
        left_hand: rf.left_hand,
        right_hand: rf.right_hand,
        pose_upper: rf.pose_upper,
        audio_lips: None,
        hand_cal: None,
        cached_tick: false,
    };
    *out_frame = (*sig).process(&raw, dt_sec);
    1
}

#[no_mangle]
pub unsafe extern "C" fn kestrel_signal_destroy(sig: *mut SignalProcessor) {
    if !sig.is_null() {
        drop(Box::from_raw(sig));
    }
}

/* -------------------- Discovery & Runtime Info -------------------- */

#[no_mangle]
pub extern "C" fn kestrel_list_cameras_json() -> *mut c_char {
    let payload = match enumerate_cameras() {
        Ok(list) => serde_json::to_string(&list).unwrap_or_else(|_| "[]".to_string()),
        Err(e) => serde_json::json!({"error": e}).to_string(),
    };
    alloc_cstring(payload)
}

#[no_mangle]
pub extern "C" fn kestrel_runtime_info_json() -> *mut c_char {
    let rt = probe_runtime();
    let models = inspect_models();
    let payload = serde_json::json!({
        "version": env!("CARGO_PKG_VERSION"),
        "onnxruntime": rt,
        "models": models
    })
    .to_string();
    alloc_cstring(payload)
}
