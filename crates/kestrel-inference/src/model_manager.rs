//! Zero-dependency WinHTTP model manager storing SHA-256 verified Apache-2.0 models under
//! `%LOCALAPPDATA%\PlexusForge\Kestrel\models\`.

use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use windows::core::PCWSTR;
use windows::Win32::Networking::WinHttp::{
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryDataAvailable,
    WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest,
    WINHTTP_ACCESS_TYPE_DEFAULT_PROXY, WINHTTP_FLAG_SECURE, WINHTTP_QUERY_FLAG_NUMBER,
    WINHTTP_QUERY_STATUS_CODE,
};

pub struct ModelAsset {
    pub pack: &'static str,
    pub rel_path: &'static str,
    pub host: &'static str,
    pub url_path: &'static str,
    pub expected_size: u64,
    pub sha256_hex: &'static str,
}

pub const FAST_MODEL_ASSETS: &[ModelAsset] = &[
    ModelAsset {
        pack: "fast",
        rel_path: "fast/face_detector.onnx",
        host: "huggingface.co",
        url_path: "/fernandotonon/QtMeshEditor-models/resolve/ab9607f76dbb6870fb3a057144a1d4280693c6f2/mocap/face/face_detector.onnx",
        expected_size: 418_437,
        sha256_hex: "02a04d5d37c3558dc4d5274f7f8f0f0f01ac94e46c5ffb2cee82395d47e23181",
    },
    ModelAsset {
        pack: "fast",
        rel_path: "fast/face_landmarks.onnx",
        host: "huggingface.co",
        url_path: "/fernandotonon/QtMeshEditor-facemesh-onnx/resolve/32714088ed9830a98df6ee653ad406a3b83ef014/face_landmarks.onnx",
        expected_size: 4_920_979,
        sha256_hex: "d16e5a55e6a480284d468ee32469692464049518c311662ab3956681de31e3e9",
    },
    ModelAsset {
        pack: "fast",
        rel_path: "fast/face_blendshapes.onnx",
        host: "huggingface.co",
        url_path: "/fernandotonon/QtMeshEditor-faceblendshapes-onnx/resolve/495864b0bae88b0b926b8da8cb85f9022ceaa402/face_blendshapes.onnx",
        expected_size: 1_094_706,
        sha256_hex: "37cf54d3ccf671f8936427437a1a0b627799e16f20439de3cc35aa189ad40c66",
    },
];

pub const BODY_MODEL_ASSETS: &[ModelAsset] = &[
    ModelAsset {
        pack: "body",
        rel_path: "body/hand_detector.onnx",
        host: "huggingface.co",
        url_path: "/madihoang0310/rfy-hand-landmarker-full-onnx/resolve/68bff5eed59728fbb0346f243c2ba0fbf5f58ca9/hand_detector_full.onnx",
        expected_size: 4_589_474,
        sha256_hex: "4c0ef5cdb3ba3a89ccc2b8418bd930950e94f398d65bebf498c145305c20aca5",
    },
    ModelAsset {
        pack: "body",
        rel_path: "body/hand_landmarks.onnx",
        host: "huggingface.co",
        url_path: "/madihoang0310/rfy-hand-landmarker-full-onnx/resolve/68bff5eed59728fbb0346f243c2ba0fbf5f58ca9/hand_landmarks_detector_full.onnx",
        expected_size: 10_903_307,
        sha256_hex: "df3a290ce352688c66a9783a77b0567966abbfddee4673bac90e0e035cbf3aa2",
    },
];

pub const GNM_MODEL_ASSETS: &[ModelAsset] = &[
    ModelAsset {
        pack: "gnm",
        rel_path: "gnm/gmr_v4.onnx",
        host: "github.com",
        url_path: "/Marek-Codex/kestrel/releases/download/models-gnm-v4.0/gmr_v4.onnx",
        expected_size: 935_761_338,
        sha256_hex: "e18beba7710d675e501faa4b2c0f1a714b57e41ef05e4ea00636b6848411e453",
    },
    ModelAsset {
        pack: "gnm",
        rel_path: "gnm/gnm_openxr_mapper_v4.onnx",
        host: "github.com",
        url_path:
            "/Marek-Codex/kestrel/releases/download/models-gnm-v4.0/gnm_openxr_mapper_v4.onnx",
        expected_size: 2_723_322,
        sha256_hex: "f65776bbeb7b6f70dc8c5bd946e28dfac5da18c3b84a3e3489f51fe9a4f63595",
    },
];

pub fn gnm_pack_total_bytes() -> u64 {
    GNM_MODEL_ASSETS.iter().map(|a| a.expected_size).sum()
}

/// Masks local directory prefixes (e.g. `LOCALAPPDATA`, `APPDATA`, `USERPROFILE`) so UI
/// messages never expose a streamer's Windows username on screen.
pub fn redact_path_with_vars(input: &str, vars: &[(&str, &str)]) -> String {
    if input.is_empty() {
        return String::new();
    }
    let mut pairs: Vec<(&str, &str)> = vars
        .iter()
        .copied()
        .filter(|(_, val)| !val.is_empty())
        .collect();
    if pairs.is_empty() {
        return input.to_string();
    }
    if !input.contains('\\')
        && !input.contains('/')
        && pairs
            .iter()
            .all(|(_, val)| val.contains('\\') || val.contains('/'))
    {
        return input.to_string();
    }
    pairs.sort_by_key(|(_, val)| std::cmp::Reverse(val.len()));

    let mut out = input.to_string();
    for (name, val) in pairs {
        let token = format!("%{name}%");
        let val_bs = val.replace('/', "\\");
        let val_fs = val.replace('\\', "/");
        for needle in [val_bs.as_str(), val_fs.as_str()] {
            if needle.is_empty() {
                continue;
            }
            let lower_needle = needle.to_ascii_lowercase();
            loop {
                let lower_out = out.to_ascii_lowercase();
                let Some(pos) = lower_out.find(&lower_needle) else {
                    break;
                };
                out.replace_range(pos..pos + needle.len(), &token);
            }
        }
    }
    out
}

pub fn redact_user_paths(input: &str) -> String {
    static CACHED_REDACT_VARS: std::sync::OnceLock<Vec<(&'static str, String)>> =
        std::sync::OnceLock::new();
    if input.is_empty() {
        return String::new();
    }
    let cached = CACHED_REDACT_VARS.get_or_init(|| {
        vec![
            (
                "LOCALAPPDATA",
                std::env::var("LOCALAPPDATA").unwrap_or_default(),
            ),
            ("APPDATA", std::env::var("APPDATA").unwrap_or_default()),
            (
                "USERPROFILE",
                std::env::var("USERPROFILE").unwrap_or_default(),
            ),
        ]
    });
    let refs: Vec<(&str, &str)> = cached.iter().map(|(k, v)| (*k, v.as_str())).collect();
    redact_path_with_vars(input, &refs)
}

/// Pure-Rust FIPS 180-4 streaming SHA-256 hasher (zero external crate dependencies).
#[derive(Clone)]
pub struct Sha256 {
    state: [u32; 8],
    bit_len: u64,
    buf: [u8; 64],
    buf_len: usize,
}

const SHA256_K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

impl Default for Sha256 {
    fn default() -> Self {
        Self::new()
    }
}

impl Sha256 {
    pub fn new() -> Self {
        Self {
            state: [
                0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
                0x5be0cd19,
            ],
            bit_len: 0,
            buf: [0u8; 64],
            buf_len: 0,
        }
    }

    fn compress(state: &mut [u32; 8], block: &[u8; 64]) {
        let mut w = [0u32; 64];
        for (i, slot) in w.iter_mut().enumerate().take(16) {
            let o = i * 4;
            *slot = u32::from_be_bytes([block[o], block[o + 1], block[o + 2], block[o + 3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = *state;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(SHA256_K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);

            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }

        state[0] = state[0].wrapping_add(a);
        state[1] = state[1].wrapping_add(b);
        state[2] = state[2].wrapping_add(c);
        state[3] = state[3].wrapping_add(d);
        state[4] = state[4].wrapping_add(e);
        state[5] = state[5].wrapping_add(f);
        state[6] = state[6].wrapping_add(g);
        state[7] = state[7].wrapping_add(h);
    }

    pub fn update(&mut self, data: &[u8]) {
        let mut offset = 0usize;
        self.bit_len = self.bit_len.wrapping_add((data.len() as u64) * 8);
        if self.buf_len > 0 {
            let take = (64 - self.buf_len).min(data.len());
            self.buf[self.buf_len..self.buf_len + take].copy_from_slice(&data[..take]);
            self.buf_len += take;
            offset += take;
            if self.buf_len == 64 {
                Self::compress(&mut self.state, &self.buf);
                self.buf_len = 0;
            }
        }
        while offset + 64 <= data.len() {
            let block: &[u8; 64] = data[offset..offset + 64].try_into().unwrap();
            Self::compress(&mut self.state, block);
            offset += 64;
        }
        if offset < data.len() {
            let rem = data.len() - offset;
            self.buf[..rem].copy_from_slice(&data[offset..]);
            self.buf_len = rem;
        }
    }

    pub fn finalize_hex(mut self) -> String {
        let total_bits = self.bit_len;
        self.buf[self.buf_len] = 0x80;
        self.buf_len += 1;
        if self.buf_len > 56 {
            for b in &mut self.buf[self.buf_len..64] {
                *b = 0;
            }
            Self::compress(&mut self.state, &self.buf);
            self.buf_len = 0;
        }
        for b in &mut self.buf[self.buf_len..56] {
            *b = 0;
        }
        self.buf[56..64].copy_from_slice(&total_bits.to_be_bytes());
        Self::compress(&mut self.state, &self.buf);

        let mut out = String::with_capacity(64);
        for word in self.state {
            use std::fmt::Write;
            let _ = write!(out, "{word:08x}");
        }
        out
    }
}

pub fn verify_file_sha256(path: &Path, expected_size: u64, expected_hex: &str) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() || meta.len() != expected_size {
        return false;
    }
    let Ok(mut file) = File::open(path) else {
        return false;
    };
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        match file.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => hasher.update(&buf[..n]),
            Err(_) => return false,
        }
    }
    hasher.finalize_hex().eq_ignore_ascii_case(expected_hex)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelStatus {
    pub models_root: String,
    pub face_detector_ready: bool,
    pub fast_ready: bool,
    pub body_ready: bool,
    pub gnm_ready: bool,
}

pub fn models_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("PlexusForge").join("Kestrel").join("models")
}

fn asset_size_ok(root: &Path, asset: &ModelAsset) -> bool {
    fs::metadata(root.join(asset.rel_path))
        .is_ok_and(|m| m.is_file() && m.len() == asset.expected_size)
}

pub fn inspect_models() -> ModelStatus {
    let root = models_dir();
    let face_detector_ready = asset_size_ok(&root, &FAST_MODEL_ASSETS[0]);
    let fast_ready =
        asset_size_ok(&root, &FAST_MODEL_ASSETS[1]) && asset_size_ok(&root, &FAST_MODEL_ASSETS[2]);
    let body_ready = BODY_MODEL_ASSETS.iter().all(|a| asset_size_ok(&root, a));
    let gnm_ready = GNM_MODEL_ASSETS.iter().all(|a| asset_size_ok(&root, a));
    ModelStatus {
        models_root: redact_user_paths(&root.to_string_lossy()),
        face_detector_ready,
        fast_ready,
        body_ready,
        gnm_ready,
    }
}

/// Performs full SHA-256 verification on every installed pinned model file.
pub fn verify_installed_models() -> Result<Vec<(String, bool)>, String> {
    let root = models_dir();
    let mut results = Vec::new();
    for asset in FAST_MODEL_ASSETS
        .iter()
        .chain(BODY_MODEL_ASSETS.iter())
        .chain(GNM_MODEL_ASSETS.iter())
    {
        let p = root.join(asset.rel_path);
        if p.is_file() {
            let ok = verify_file_sha256(&p, asset.expected_size, asset.sha256_hex);
            results.push((asset.rel_path.to_string(), ok));
        }
    }
    Ok(results)
}

fn wide_nul(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

pub fn download_https_to_file(
    host: &str,
    path: &str,
    dst: &Path,
    expected_size: u64,
    expected_sha256: &str,
) -> Result<u64, String> {
    download_https_to_file_with_progress(host, path, dst, expected_size, expected_sha256, |_| {})
}

pub fn download_https_to_file_with_progress(
    host: &str,
    path: &str,
    dst: &Path,
    expected_size: u64,
    expected_sha256: &str,
    mut on_chunk: impl FnMut(u64),
) -> Result<u64, String> {
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("create_dir_all failed: {e}"))?;
    }
    let tmp = dst.with_extension("onnx.tmp");
    let ua = wide_nul("Kestrel/1.5");
    let host_w = wide_nul(host);
    let verb_w = wide_nul("GET");
    let path_w = wide_nul(path);

    unsafe {
        let session = WinHttpOpen(
            PCWSTR(ua.as_ptr()),
            WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        );
        if session.is_null() {
            return Err("WinHttpOpen failed".to_string());
        }
        let conn = WinHttpConnect(session, PCWSTR(host_w.as_ptr()), 443, 0);
        if conn.is_null() {
            let _ = WinHttpCloseHandle(session);
            return Err(format!("WinHttpConnect({host}) failed"));
        }
        let req = WinHttpOpenRequest(
            conn,
            PCWSTR(verb_w.as_ptr()),
            PCWSTR(path_w.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        );
        if req.is_null() {
            let _ = WinHttpCloseHandle(conn);
            let _ = WinHttpCloseHandle(session);
            return Err("WinHttpOpenRequest failed".to_string());
        }
        if WinHttpSendRequest(req, None, None, 0, 0, 0).is_err()
            || WinHttpReceiveResponse(req, std::ptr::null_mut()).is_err()
        {
            let _ = WinHttpCloseHandle(req);
            let _ = WinHttpCloseHandle(conn);
            let _ = WinHttpCloseHandle(session);
            return Err(format!("HTTPS request failed for https://{host}{path}"));
        }

        let mut status_code: u32 = 0;
        let mut status_len: u32 = std::mem::size_of::<u32>() as u32;
        if WinHttpQueryHeaders(
            req,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some(&mut status_code as *mut u32 as *mut _),
            &mut status_len,
            std::ptr::null_mut(),
        )
        .is_err()
            || status_code != 200
        {
            let _ = WinHttpCloseHandle(req);
            let _ = WinHttpCloseHandle(conn);
            let _ = WinHttpCloseHandle(session);
            return Err(format!("HTTP {status_code} for https://{host}{path}"));
        }

        let mut file = File::create(&tmp).map_err(|e| format!("create tmp failed: {e}"))?;
        let mut hasher = Sha256::new();
        let mut total = 0u64;
        let mut head_bytes = Vec::with_capacity(16);
        let mut buf = [0u8; 32 * 1024];
        loop {
            let mut avail = 0u32;
            if WinHttpQueryDataAvailable(req, &mut avail).is_err() || avail == 0 {
                break;
            }
            let want = (avail as usize).min(buf.len()) as u32;
            let mut read = 0u32;
            if WinHttpReadData(req, buf.as_mut_ptr() as *mut _, want, &mut read).is_err()
                || read == 0
            {
                break;
            }
            let slice = &buf[..read as usize];
            if head_bytes.len() < 16 {
                let take = (16 - head_bytes.len()).min(slice.len());
                head_bytes.extend_from_slice(&slice[..take]);
            }
            hasher.update(slice);
            file.write_all(slice)
                .map_err(|e| format!("write failed: {e}"))?;
            total += read as u64;
            on_chunk(read as u64);
        }
        drop(file);
        let _ = WinHttpCloseHandle(req);
        let _ = WinHttpCloseHandle(conn);
        let _ = WinHttpCloseHandle(session);

        if head_bytes.starts_with(b"<!DOCTYPE")
            || head_bytes.starts_with(b"<html")
            || head_bytes.starts_with(b"<HTML")
        {
            let _ = fs::remove_file(&tmp);
            return Err(format!("Downloaded HTML instead of ONNX for {host}{path}"));
        }
        if total != expected_size {
            let _ = fs::remove_file(&tmp);
            return Err(format!(
                "Size mismatch for {path}: got {total} bytes, expected {expected_size}"
            ));
        }
        let digest = hasher.finalize_hex();
        if !digest.eq_ignore_ascii_case(expected_sha256) {
            let _ = fs::remove_file(&tmp);
            return Err(format!(
                "SHA-256 mismatch for {path}: got {digest}, expected {expected_sha256}"
            ));
        }
        fs::rename(&tmp, dst).map_err(|e| format!("rename failed: {e}"))?;
        Ok(total)
    }
}

pub fn download_pack(assets: &[ModelAsset], force: bool) -> Result<Vec<(String, u64)>, String> {
    download_pack_with_progress(assets, force, |_, _| {})
}

pub fn download_pack_with_progress<F: FnMut(u64, u64)>(
    assets: &[ModelAsset],
    force: bool,
    mut on_progress: F,
) -> Result<Vec<(String, u64)>, String> {
    let root = models_dir();
    let total_bytes: u64 = assets.iter().map(|a| a.expected_size).sum();
    let mut done_bytes = 0u64;
    let mut results = Vec::new();
    for asset in assets {
        let dst = root.join(asset.rel_path);
        if !force && verify_file_sha256(&dst, asset.expected_size, asset.sha256_hex) {
            done_bytes = done_bytes.saturating_add(asset.expected_size);
            on_progress(done_bytes.min(total_bytes), total_bytes);
            results.push((
                redact_user_paths(&dst.to_string_lossy()),
                asset.expected_size,
            ));
            continue;
        }
        let base_done = done_bytes;
        let mut cur_done = base_done;
        let bytes = download_https_to_file_with_progress(
            asset.host,
            asset.url_path,
            &dst,
            asset.expected_size,
            asset.sha256_hex,
            |chunk| {
                cur_done = cur_done.saturating_add(chunk);
                on_progress(cur_done.min(total_bytes), total_bytes);
            },
        )?;
        done_bytes = base_done.saturating_add(bytes);
        on_progress(done_bytes.min(total_bytes), total_bytes);
        results.push((redact_user_paths(&dst.to_string_lossy()), bytes));
    }
    Ok(results)
}

pub fn download_fast_pack() -> Result<Vec<(String, u64)>, String> {
    download_pack(FAST_MODEL_ASSETS, false)
}

pub fn download_body_pack() -> Result<Vec<(String, u64)>, String> {
    download_pack(BODY_MODEL_ASSETS, false)
}

pub fn download_gnm_pack() -> Result<Vec<(String, u64)>, String> {
    download_pack(GNM_MODEL_ASSETS, false)
}

pub fn download_gnm_pack_with_progress<F: FnMut(u64, u64)>(
    on_progress: F,
) -> Result<Vec<(String, u64)>, String> {
    download_pack_with_progress(GNM_MODEL_ASSETS, false, on_progress)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_matches_nist_vectors() {
        let empty = Sha256::new().finalize_hex();
        assert_eq!(
            empty,
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        let mut h = Sha256::new();
        h.update(b"abc");
        assert_eq!(
            h.finalize_hex(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn all_pinned_model_assets_have_commit_sha_and_sha256() {
        for asset in FAST_MODEL_ASSETS
            .iter()
            .chain(BODY_MODEL_ASSETS.iter())
            .chain(GNM_MODEL_ASSETS.iter())
        {
            assert_eq!(
                asset.sha256_hex.len(),
                64,
                "bad sha256 len for {}",
                asset.rel_path
            );
            assert!(
                asset.sha256_hex.chars().all(|c| c.is_ascii_hexdigit()),
                "non-hex sha256 for {}",
                asset.rel_path
            );
            assert!(asset.expected_size > 100_000);
            if asset.host == "huggingface.co" {
                let commit_seg = asset
                    .url_path
                    .split("/resolve/")
                    .nth(1)
                    .and_then(|s| s.split('/').next())
                    .unwrap_or("");
                assert_eq!(
                    commit_seg.len(),
                    40,
                    "expected 40-char commit SHA in URL for {}",
                    asset.rel_path
                );
                assert!(commit_seg.chars().all(|c| c.is_ascii_hexdigit()));
            } else {
                assert!(
                    asset
                        .url_path
                        .starts_with("/Marek-Codex/kestrel/releases/download/models-gnm-v4.0/"),
                    "unexpected URL path for {}: {}",
                    asset.rel_path,
                    asset.url_path
                );
            }
        }
    }

    #[test]
    fn redact_user_paths_masks_windows_username_variants() {
        let vars = [
            ("LOCALAPPDATA", r"C:\Users\Alice\AppData\Local"),
            ("APPDATA", r"C:\Users\Alice\AppData\Roaming"),
            ("USERPROFILE", r"C:\Users\Alice"),
        ];
        let s1 = r"Failed loading C:\Users\Alice\AppData\Local\PlexusForge\Kestrel\models\gnm\gmr_v4.onnx";
        assert_eq!(
            redact_path_with_vars(s1, &vars),
            r"Failed loading %LOCALAPPDATA%\PlexusForge\Kestrel\models\gnm\gmr_v4.onnx"
        );
        let s2 = "Path c:/users/alice/appdata/roaming/PlexusForge/Kestrel/settings.json";
        assert_eq!(
            redact_path_with_vars(s2, &vars),
            "Path %APPDATA%/PlexusForge/Kestrel/settings.json"
        );
        let s3 = r"Home C:\Users\Alice\Documents\test.txt";
        assert_eq!(
            redact_path_with_vars(s3, &vars),
            r"Home %USERPROFILE%\Documents\test.txt"
        );
        let plain = "Tracking healthy at 60 FPS";
        assert_eq!(redact_path_with_vars(plain, &vars), plain);
        assert_eq!(redact_user_paths(plain), plain);
        assert_eq!(redact_user_paths(plain), redact_user_paths(plain));
        assert_eq!(redact_user_paths(""), "");
    }
}
