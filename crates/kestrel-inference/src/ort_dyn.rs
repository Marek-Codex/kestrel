//! Safe Rust wrapper around the dynamic ONNX Runtime C API v17 + DirectML bridge.

use serde::{Deserialize, Serialize};
use std::ffi::{c_char, CStr, CString};
use std::path::{Path, PathBuf};

#[repr(C)]
pub struct KestrelOrtSessionRaw {
    _private: [u8; 0],
}

extern "C" {
    fn kestrel_ort_init(override_utf8_path: *const c_char) -> i32;
    fn kestrel_ort_version() -> *const c_char;
    fn kestrel_ort_loaded_path() -> *const c_char;
    fn kestrel_ort_has_dml() -> i32;
    fn kestrel_ort_session_create(
        model_utf8_path: *const c_char,
        use_dml: i32,
        device_id: i32,
        err_buf: *mut c_char,
        err_cap: usize,
    ) -> *mut KestrelOrtSessionRaw;
    fn kestrel_ort_session_using_dml(s: *const KestrelOrtSessionRaw) -> i32;
    fn kestrel_ort_session_input_dims(
        s: *const KestrelOrtSessionRaw,
        out_dims: *mut i64,
        max_dims: usize,
    ) -> usize;
    fn kestrel_ort_session_output_count(s: *const KestrelOrtSessionRaw) -> usize;
    fn kestrel_ort_session_output_elems(s: *const KestrelOrtSessionRaw, out_index: usize) -> usize;
    fn kestrel_ort_run_f32(
        s: *mut KestrelOrtSessionRaw,
        in_data: *const f32,
        in_count: usize,
        in_dims: *const i64,
        in_ndim: usize,
        out_index: usize,
        out_data: *mut f32,
        out_cap: usize,
        out_written: *mut usize,
        err_buf: *mut c_char,
        err_cap: usize,
    ) -> i32;
    #[allow(clippy::too_many_arguments)]
    fn kestrel_ort_run_f32_pair(
        s: *mut KestrelOrtSessionRaw,
        in_data: *const f32,
        in_count: usize,
        in_dims: *const i64,
        in_ndim: usize,
        out0_index: usize,
        out0_data: *mut f32,
        out0_cap: usize,
        out0_written: *mut usize,
        out1_index: usize,
        out1_data: *mut f32,
        out1_cap: usize,
        out1_written: *mut usize,
        err_buf: *mut c_char,
        err_cap: usize,
    ) -> i32;
    #[allow(clippy::too_many_arguments)]
    fn kestrel_ort_run_f32_triple(
        s: *mut KestrelOrtSessionRaw,
        in_data: *const f32,
        in_count: usize,
        in_dims: *const i64,
        in_ndim: usize,
        out0_index: usize,
        out0_data: *mut f32,
        out0_cap: usize,
        out0_written: *mut usize,
        out1_index: usize,
        out1_data: *mut f32,
        out1_cap: usize,
        out1_written: *mut usize,
        out2_index: usize,
        out2_data: *mut f32,
        out2_cap: usize,
        out2_written: *mut usize,
        err_buf: *mut c_char,
        err_cap: usize,
    ) -> i32;
    #[allow(clippy::too_many_arguments)]
    fn kestrel_ort_run_f32_quad(
        s: *mut KestrelOrtSessionRaw,
        in_data: *const f32,
        in_count: usize,
        in_dims: *const i64,
        in_ndim: usize,
        out0_index: usize,
        out0_data: *mut f32,
        out0_cap: usize,
        out0_written: *mut usize,
        out1_index: usize,
        out1_data: *mut f32,
        out1_cap: usize,
        out1_written: *mut usize,
        out2_index: usize,
        out2_data: *mut f32,
        out2_cap: usize,
        out2_written: *mut usize,
        out3_index: usize,
        out3_data: *mut f32,
        out3_cap: usize,
        out3_written: *mut usize,
        err_buf: *mut c_char,
        err_cap: usize,
    ) -> i32;
    fn kestrel_ort_session_destroy(s: *mut KestrelOrtSessionRaw);
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrtRuntimeInfo {
    pub loaded: bool,
    pub version: String,
    pub path: String,
    pub directml_available: bool,
}

fn cstr_to_string(ptr: *const c_char) -> String {
    if ptr.is_null() {
        return String::new();
    }
    unsafe { CStr::from_ptr(ptr).to_string_lossy().into_owned() }
}

pub fn probe_runtime() -> OrtRuntimeInfo {
    let loaded = unsafe { kestrel_ort_init(std::ptr::null()) != 0 };
    if !loaded {
        return OrtRuntimeInfo {
            loaded: false,
            version: String::new(),
            path: String::new(),
            directml_available: false,
        };
    }
    OrtRuntimeInfo {
        loaded: true,
        version: cstr_to_string(unsafe { kestrel_ort_version() }),
        path: cstr_to_string(unsafe { kestrel_ort_loaded_path() }),
        directml_available: unsafe { kestrel_ort_has_dml() != 0 },
    }
}

pub struct OrtSession {
    raw: *mut KestrelOrtSessionRaw,
    model_path: PathBuf,
}

// SAFETY: Kestrel drives inference sequentially or behind Mutex per session.
unsafe impl Send for OrtSession {}

impl OrtSession {
    pub fn load(model_path: &Path, use_dml: bool, device_id: i32) -> Result<Self, String> {
        let p = CString::new(model_path.to_string_lossy().as_bytes())
            .map_err(|_| "Model path contains NUL".to_string())?;
        let mut err = [0i8; 512];
        let mut raw = unsafe {
            kestrel_ort_session_create(
                p.as_ptr(),
                if use_dml { 1 } else { 0 },
                device_id,
                err.as_mut_ptr(),
                err.len(),
            )
        };
        if raw.is_null() && use_dml {
            // Transparently fall back to CPU if an individual graph uses a DML-incompatible op.
            raw = unsafe {
                kestrel_ort_session_create(p.as_ptr(), 0, device_id, err.as_mut_ptr(), err.len())
            };
        }
        if raw.is_null() {
            return Err(cstr_to_string(err.as_ptr()));
        }
        Ok(Self {
            raw,
            model_path: model_path.to_path_buf(),
        })
    }

    fn fallback_to_cpu(&mut self) -> bool {
        if !self.using_dml() {
            return false;
        }
        let Ok(p) = CString::new(self.model_path.to_string_lossy().as_bytes()) else {
            return false;
        };
        let mut err = [0i8; 512];
        let cpu_raw =
            unsafe { kestrel_ort_session_create(p.as_ptr(), 0, 0, err.as_mut_ptr(), err.len()) };
        if cpu_raw.is_null() {
            return false;
        }
        let old = self.raw;
        self.raw = cpu_raw;
        if !old.is_null() {
            unsafe { kestrel_ort_session_destroy(old) };
        }
        true
    }

    pub fn using_dml(&self) -> bool {
        unsafe { kestrel_ort_session_using_dml(self.raw) != 0 }
    }

    pub fn input_dims(&self) -> Vec<i64> {
        let mut dims = [0i64; 8];
        let n = unsafe { kestrel_ort_session_input_dims(self.raw, dims.as_mut_ptr(), 8) };
        dims[..n].to_vec()
    }

    pub fn output_count(&self) -> usize {
        unsafe { kestrel_ort_session_output_count(self.raw) }
    }

    pub fn output_elems(&self, out_index: usize) -> usize {
        unsafe { kestrel_ort_session_output_elems(self.raw, out_index) }
    }

    pub fn run_f32(
        &mut self,
        input: &[f32],
        dims: &[i64],
        out_index: usize,
        out_buf: &mut [f32],
    ) -> Result<usize, String> {
        let mut written = 0usize;
        let mut err = [0i8; 512];
        let mut ok = unsafe {
            kestrel_ort_run_f32(
                self.raw,
                input.as_ptr(),
                input.len(),
                dims.as_ptr(),
                dims.len(),
                out_index,
                out_buf.as_mut_ptr(),
                out_buf.len(),
                &mut written,
                err.as_mut_ptr(),
                err.len(),
            )
        };
        if ok == 0 && self.fallback_to_cpu() {
            ok = unsafe {
                kestrel_ort_run_f32(
                    self.raw,
                    input.as_ptr(),
                    input.len(),
                    dims.as_ptr(),
                    dims.len(),
                    out_index,
                    out_buf.as_mut_ptr(),
                    out_buf.len(),
                    &mut written,
                    err.as_mut_ptr(),
                    err.len(),
                )
            };
        }
        if ok == 0 {
            return Err(cstr_to_string(err.as_ptr()));
        }
        Ok(written)
    }

    pub fn run_f32_pair(
        &mut self,
        input: &[f32],
        dims: &[i64],
        out0_index: usize,
        out0_buf: &mut [f32],
        out1_index: usize,
        out1_buf: &mut [f32],
    ) -> Result<(usize, usize), String> {
        let mut w0 = 0usize;
        let mut w1 = 0usize;
        let mut err = [0i8; 512];
        let mut ok = unsafe {
            kestrel_ort_run_f32_pair(
                self.raw,
                input.as_ptr(),
                input.len(),
                dims.as_ptr(),
                dims.len(),
                out0_index,
                out0_buf.as_mut_ptr(),
                out0_buf.len(),
                &mut w0,
                out1_index,
                out1_buf.as_mut_ptr(),
                out1_buf.len(),
                &mut w1,
                err.as_mut_ptr(),
                err.len(),
            )
        };
        if ok == 0 && self.fallback_to_cpu() {
            ok = unsafe {
                kestrel_ort_run_f32_pair(
                    self.raw,
                    input.as_ptr(),
                    input.len(),
                    dims.as_ptr(),
                    dims.len(),
                    out0_index,
                    out0_buf.as_mut_ptr(),
                    out0_buf.len(),
                    &mut w0,
                    out1_index,
                    out1_buf.as_mut_ptr(),
                    out1_buf.len(),
                    &mut w1,
                    err.as_mut_ptr(),
                    err.len(),
                )
            };
        }
        if ok == 0 {
            return Err(cstr_to_string(err.as_ptr()));
        }
        Ok((w0, w1))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn run_f32_triple(
        &mut self,
        input: &[f32],
        dims: &[i64],
        out0_index: usize,
        out0_buf: &mut [f32],
        out1_index: usize,
        out1_buf: &mut [f32],
        out2_index: usize,
        out2_buf: &mut [f32],
    ) -> Result<(usize, usize, usize), String> {
        let mut w0 = 0usize;
        let mut w1 = 0usize;
        let mut w2 = 0usize;
        let mut err = [0i8; 512];
        let mut ok = unsafe {
            kestrel_ort_run_f32_triple(
                self.raw,
                input.as_ptr(),
                input.len(),
                dims.as_ptr(),
                dims.len(),
                out0_index,
                out0_buf.as_mut_ptr(),
                out0_buf.len(),
                &mut w0,
                out1_index,
                out1_buf.as_mut_ptr(),
                out1_buf.len(),
                &mut w1,
                out2_index,
                out2_buf.as_mut_ptr(),
                out2_buf.len(),
                &mut w2,
                err.as_mut_ptr(),
                err.len(),
            )
        };
        if ok == 0 && self.fallback_to_cpu() {
            ok = unsafe {
                kestrel_ort_run_f32_triple(
                    self.raw,
                    input.as_ptr(),
                    input.len(),
                    dims.as_ptr(),
                    dims.len(),
                    out0_index,
                    out0_buf.as_mut_ptr(),
                    out0_buf.len(),
                    &mut w0,
                    out1_index,
                    out1_buf.as_mut_ptr(),
                    out1_buf.len(),
                    &mut w1,
                    out2_index,
                    out2_buf.as_mut_ptr(),
                    out2_buf.len(),
                    &mut w2,
                    err.as_mut_ptr(),
                    err.len(),
                )
            };
        }
        if ok == 0 {
            return Err(cstr_to_string(err.as_ptr()));
        }
        Ok((w0, w1, w2))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn run_f32_quad(
        &mut self,
        input: &[f32],
        dims: &[i64],
        out0_index: usize,
        out0_buf: &mut [f32],
        out1_index: usize,
        out1_buf: &mut [f32],
        out2_index: usize,
        out2_buf: &mut [f32],
        out3_index: usize,
        out3_buf: &mut [f32],
    ) -> Result<(usize, usize, usize, usize), String> {
        let mut w0 = 0usize;
        let mut w1 = 0usize;
        let mut w2 = 0usize;
        let mut w3 = 0usize;
        let mut err = [0i8; 512];
        let mut ok = unsafe {
            kestrel_ort_run_f32_quad(
                self.raw,
                input.as_ptr(),
                input.len(),
                dims.as_ptr(),
                dims.len(),
                out0_index,
                out0_buf.as_mut_ptr(),
                out0_buf.len(),
                &mut w0,
                out1_index,
                out1_buf.as_mut_ptr(),
                out1_buf.len(),
                &mut w1,
                out2_index,
                out2_buf.as_mut_ptr(),
                out2_buf.len(),
                &mut w2,
                out3_index,
                out3_buf.as_mut_ptr(),
                out3_buf.len(),
                &mut w3,
                err.as_mut_ptr(),
                err.len(),
            )
        };
        if ok == 0 && self.fallback_to_cpu() {
            ok = unsafe {
                kestrel_ort_run_f32_quad(
                    self.raw,
                    input.as_ptr(),
                    input.len(),
                    dims.as_ptr(),
                    dims.len(),
                    out0_index,
                    out0_buf.as_mut_ptr(),
                    out0_buf.len(),
                    &mut w0,
                    out1_index,
                    out1_buf.as_mut_ptr(),
                    out1_buf.len(),
                    &mut w1,
                    out2_index,
                    out2_buf.as_mut_ptr(),
                    out2_buf.len(),
                    &mut w2,
                    out3_index,
                    out3_buf.as_mut_ptr(),
                    out3_buf.len(),
                    &mut w3,
                    err.as_mut_ptr(),
                    err.len(),
                )
            };
        }
        if ok == 0 {
            return Err(cstr_to_string(err.as_ptr()));
        }
        Ok((w0, w1, w2, w3))
    }
}

impl Drop for OrtSession {
    fn drop(&mut self) {
        if !self.raw.is_null() {
            unsafe { kestrel_ort_session_destroy(self.raw) };
            self.raw = std::ptr::null_mut();
        }
    }
}
