//! Optional dynamic loader for `laminar.dll` enabling zero-camera-lock webcam passthrough
//! straight into OBS `Laminar Capture` (or Spout2 receivers) via Dual Broadcast Mode.

use std::ffi::{c_char, c_void, CString, OsStr};
use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{FreeLibrary, HMODULE};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

const DXGI_FORMAT_B8G8R8A8_UNORM: u32 = 87;
const LAMINAR_BROADCAST_DUAL: u32 = 0;
const LAMINAR_ALPHA_OPAQUE: u32 = 2;
const LAMINAR_CS_SRGB: u32 = 0;

type FnSenderCreateCpu = unsafe extern "C" fn(*const c_char, u32, u32, u32) -> *mut c_void;
type FnSenderSubmitRgba =
    unsafe extern "C" fn(*mut c_void, *const u8, u32, u32, u32, u32, u64) -> i32;
type FnSenderDestroy = unsafe extern "C" fn(*mut c_void);

struct LaminarApi {
    module: HMODULE,
    create_cpu: FnSenderCreateCpu,
    submit_rgba: FnSenderSubmitRgba,
    destroy: FnSenderDestroy,
}

unsafe impl Send for LaminarApi {}
unsafe impl Sync for LaminarApi {}

impl LaminarApi {
    fn try_load() -> Option<Self> {
        let mut candidates: Vec<PathBuf> = Vec::new();
        if let Ok(env) = std::env::var("LAMINAR_DLL_PATH") {
            candidates.push(PathBuf::from(env));
        }
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                candidates.push(dir.join("laminar.dll"));
            }
        }
        candidates.push(PathBuf::from("laminar.dll"));

        for path in candidates {
            let wide: Vec<u16> = OsStr::new(&path).encode_wide().chain(Some(0)).collect();
            unsafe {
                let Ok(module) = LoadLibraryW(PCWSTR(wide.as_ptr())) else {
                    continue;
                };
                let p_create =
                    GetProcAddress(module, windows::core::s!("laminar_sender_create_cpu"));
                let p_submit =
                    GetProcAddress(module, windows::core::s!("laminar_sender_submit_rgba"));
                let p_destroy = GetProcAddress(module, windows::core::s!("laminar_sender_destroy"));
                if let (Some(c), Some(s), Some(d)) = (p_create, p_submit, p_destroy) {
                    return Some(Self {
                        module,
                        create_cpu: std::mem::transmute::<
                            unsafe extern "system" fn() -> isize,
                            FnSenderCreateCpu,
                        >(c),
                        submit_rgba: std::mem::transmute::<
                            unsafe extern "system" fn() -> isize,
                            FnSenderSubmitRgba,
                        >(s),
                        destroy: std::mem::transmute::<
                            unsafe extern "system" fn() -> isize,
                            FnSenderDestroy,
                        >(d),
                    });
                }
                let _ = FreeLibrary(module);
            }
        }
        None
    }
}

impl Drop for LaminarApi {
    fn drop(&mut self) {
        unsafe {
            let _ = FreeLibrary(self.module);
        }
    }
}

pub struct LaminarPassthrough {
    api: LaminarApi,
    sender: *mut c_void,
    pub sender_name: String,
}

unsafe impl Send for LaminarPassthrough {}
unsafe impl Sync for LaminarPassthrough {}

impl LaminarPassthrough {
    pub fn try_create(sender_name: &str) -> Result<Self, String> {
        let api = LaminarApi::try_load()
            .ok_or_else(|| "laminar.dll not found next to executable or in PATH".to_string())?;
        let cname = CString::new(sender_name).map_err(|_| "invalid sender name".to_string())?;
        let sender = unsafe {
            (api.create_cpu)(
                cname.as_ptr(),
                LAMINAR_BROADCAST_DUAL,
                LAMINAR_ALPHA_OPAQUE,
                LAMINAR_CS_SRGB,
            )
        };
        if sender.is_null() {
            return Err("laminar_sender_create_cpu returned null".to_string());
        }
        Ok(Self {
            api,
            sender,
            sender_name: sender_name.to_string(),
        })
    }

    pub fn submit_bgra(
        &self,
        bgra: &[u8],
        width: u32,
        height: u32,
        stride: u32,
        ts_ns: u64,
    ) -> bool {
        if self.sender.is_null() || width == 0 || height == 0 {
            return false;
        }
        unsafe {
            (self.api.submit_rgba)(
                self.sender,
                bgra.as_ptr(),
                width,
                height,
                stride,
                DXGI_FORMAT_B8G8R8A8_UNORM,
                ts_ns,
            ) != 0
        }
    }
}

impl Drop for LaminarPassthrough {
    fn drop(&mut self) {
        if !self.sender.is_null() {
            unsafe {
                (self.api.destroy)(self.sender);
            }
            self.sender = std::ptr::null_mut();
        }
    }
}
