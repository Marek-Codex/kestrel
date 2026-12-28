//! VTube Studio Public Plugin API JSON payload builders and pure-Rust RFC 6455
//! WebSocket client (`ws://127.0.0.1:8001`). Zero external crate dependencies.

use kestrel_proto::{ArKitBlendshape as A, KestrelFrame};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

pub const DEFAULT_VTS_WS_URL: &str = "ws://127.0.0.1:8001";

pub fn build_auth_token_request(plugin_name: &str, developer: &str) -> String {
    json!({
        "apiName": "VTubeStudioPublicAPI",
        "apiVersion": "1.0",
        "requestID": "kestrel_token",
        "messageType": "AuthenticationTokenRequest",
        "data": {
            "pluginName": plugin_name,
            "pluginDeveloper": developer
        }
    })
    .to_string()
}

pub fn build_auth_request(plugin_name: &str, developer: &str, auth_token: &str) -> String {
    json!({
        "apiName": "VTubeStudioPublicAPI",
        "apiVersion": "1.0",
        "requestID": "kestrel_auth",
        "messageType": "AuthenticationRequest",
        "data": {
            "pluginName": plugin_name,
            "pluginDeveloper": developer,
            "authenticationToken": auth_token
        }
    })
    .to_string()
}

fn hand_open_ratio(pts: &[[f32; 3]; 21]) -> f32 {
    let dist = |a: [f32; 3], b: [f32; 3]| -> f32 {
        let dx = a[0] - b[0];
        let dy = a[1] - b[1];
        let dz = a[2] - b[2];
        (dx * dx + dy * dy + dz * dz).sqrt()
    };
    let palm = dist(pts[0], pts[9]).max(0.03);
    let mut sum = 0.0f32;
    for tip in [8usize, 12, 16, 20] {
        sum += ((dist(pts[0], pts[tip]) / palm - 1.05) / 0.90).clamp(0.0, 1.0);
    }
    (sum * 0.25).clamp(0.0, 1.0)
}

pub fn build_inject_parameters_json(frame: &KestrelFrame, weight: f32) -> String {
    let w = weight.clamp(0.0, 1.0);
    let ak = &frame.arkit;
    let lh_found = (frame.flags & kestrel_proto::KESTREL_FLAG_LEFT_HAND_VALID) != 0;
    let rh_found = (frame.flags & kestrel_proto::KESTREL_FLAG_RIGHT_HAND_VALID) != 0;
    let brow_l = (0.5
        + 0.5
            * (ak[A::BrowInnerUp.index()].max(ak[A::BrowOuterUpLeft.index()])
                - ak[A::BrowDownLeft.index()]))
    .clamp(0.0, 1.0);
    let brow_r = (0.5
        + 0.5
            * (ak[A::BrowInnerUp.index()].max(ak[A::BrowOuterUpRight.index()])
                - ak[A::BrowDownRight.index()]))
    .clamp(0.0, 1.0);
    let mouth_x = (ak[A::MouthRight.index()] - ak[A::MouthLeft.index()]).clamp(-1.0, 1.0);
    let lh_w = frame.left_hand[0];
    let rh_w = frame.right_hand[0];
    let lh_open = if lh_found {
        hand_open_ratio(&frame.left_hand)
    } else {
        0.0
    };
    let rh_open = if rh_found {
        hand_open_ratio(&frame.right_hand)
    } else {
        0.0
    };
    let params: Vec<Value> = vec![
        json!({"id": "FaceAngleX", "value": frame.head_euler_deg[1].clamp(-30.0, 30.0), "weight": w}),
        json!({"id": "FaceAngleY", "value": frame.head_euler_deg[0].clamp(-30.0, 30.0), "weight": w}),
        json!({"id": "FaceAngleZ", "value": frame.head_euler_deg[2].clamp(-30.0, 30.0), "weight": w}),
        json!({"id": "FacePositionX", "value": (frame.head_pos[0] * 10.0).clamp(-10.0, 10.0), "weight": w}),
        json!({"id": "FacePositionY", "value": (frame.head_pos[1] * 10.0).clamp(-10.0, 10.0), "weight": w}),
        json!({"id": "FacePositionZ", "value": (frame.head_pos[2] * 10.0).clamp(-10.0, 10.0), "weight": w}),
        json!({"id": "EyeOpenLeft", "value": (1.0 - ak[A::EyeBlinkLeft.index()]).clamp(0.0, 1.0), "weight": w}),
        json!({"id": "EyeOpenRight", "value": (1.0 - ak[A::EyeBlinkRight.index()]).clamp(0.0, 1.0), "weight": w}),
        json!({"id": "EyeLeftX", "value": (frame.left_eye_euler_deg[1] / 25.0).clamp(-1.0, 1.0), "weight": w}),
        json!({"id": "EyeLeftY", "value": (frame.left_eye_euler_deg[0] / 25.0).clamp(-1.0, 1.0), "weight": w}),
        json!({"id": "EyeRightX", "value": (frame.right_eye_euler_deg[1] / 25.0).clamp(-1.0, 1.0), "weight": w}),
        json!({"id": "EyeRightY", "value": (frame.right_eye_euler_deg[0] / 25.0).clamp(-1.0, 1.0), "weight": w}),
        json!({"id": "MouthOpen", "value": ak[A::JawOpen.index()].clamp(0.0, 1.0), "weight": w}),
        json!({"id": "MouthSmile", "value": (0.5 * (ak[A::MouthSmileLeft.index()] + ak[A::MouthSmileRight.index()])).clamp(0.0, 1.0), "weight": w}),
        json!({"id": "Brows", "value": (0.5 + 0.5 * (ak[A::BrowInnerUp.index()] - 0.5 * (ak[A::BrowDownLeft.index()] + ak[A::BrowDownRight.index()]))).clamp(0.0, 1.0), "weight": w}),
        json!({"id": "BrowLeftY", "value": brow_l, "weight": w}),
        json!({"id": "BrowRightY", "value": brow_r, "weight": w}),
        json!({"id": "MouthX", "value": mouth_x, "weight": w}),
        json!({"id": "CheekPuff", "value": ak[A::CheekPuff.index()].clamp(0.0, 1.0), "weight": w}),
        json!({"id": "TongueOut", "value": ak[A::TongueOut.index()].clamp(0.0, 1.0), "weight": w}),
        json!({"id": "HandLeftFound", "value": if lh_found { 1.0 } else { 0.0 }, "weight": w}),
        json!({"id": "HandRightFound", "value": if rh_found { 1.0 } else { 0.0 }, "weight": w}),
        json!({"id": "HandLeftPositionX", "value": (lh_w[0] * 10.0).clamp(-10.0, 10.0), "weight": w}),
        json!({"id": "HandLeftPositionY", "value": (lh_w[1] * 10.0).clamp(-10.0, 10.0), "weight": w}),
        json!({"id": "HandLeftPositionZ", "value": (lh_w[2] * 10.0).clamp(-10.0, 10.0), "weight": w}),
        json!({"id": "HandRightPositionX", "value": (rh_w[0] * 10.0).clamp(-10.0, 10.0), "weight": w}),
        json!({"id": "HandRightPositionY", "value": (rh_w[1] * 10.0).clamp(-10.0, 10.0), "weight": w}),
        json!({"id": "HandRightPositionZ", "value": (rh_w[2] * 10.0).clamp(-10.0, 10.0), "weight": w}),
        json!({"id": "HandLeftOpen", "value": lh_open, "weight": w}),
        json!({"id": "HandRightOpen", "value": rh_open, "weight": w}),
    ];

    json!({
        "apiName": "VTubeStudioPublicAPI",
        "apiVersion": "1.0",
        "requestID": "kestrel_inject",
        "messageType": "InjectParameterDataRequest",
        "data": {
            "faceFound": (frame.flags & kestrel_proto::KESTREL_FLAG_FACE_VALID) != 0,
            "mode": "set",
            "parameterValues": params
        }
    })
    .to_string()
}

fn default_token_path() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|ad| {
        PathBuf::from(ad)
            .join("PlexusForge")
            .join("Kestrel")
            .join("vts_token.txt")
    })
}

fn parse_ws_url(url: &str) -> Result<(String, SocketAddr), String> {
    let trimmed = url.trim();
    let rest = trimmed.strip_prefix("ws://").unwrap_or(trimmed);
    let host_port = rest.split('/').next().unwrap_or("127.0.0.1:8001");
    let addr = host_port
        .to_socket_addrs()
        .map_err(|e| format!("Invalid VTS WebSocket address '{url}': {e}"))?
        .next()
        .ok_or_else(|| format!("No address resolved for '{url}'"))?;
    Ok((host_port.to_string(), addr))
}

fn next_mask(seed: &mut u64) -> [u8; 4] {
    let mut x = *seed;
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    *seed = x;
    (x as u32).to_le_bytes()
}

fn ws_write_masked_frame(
    stream: &mut TcpStream,
    opcode: u8,
    payload: &[u8],
    mask_seed: &mut u64,
) -> std::io::Result<()> {
    let mut header = Vec::with_capacity(14 + payload.len());
    header.push(0x80 | (opcode & 0x0F));
    let len = payload.len();
    if len < 126 {
        header.push(0x80 | len as u8);
    } else if len <= u16::MAX as usize {
        header.push(0x80 | 126);
        header.extend_from_slice(&(len as u16).to_be_bytes());
    } else {
        header.push(0x80 | 127);
        header.extend_from_slice(&(len as u64).to_be_bytes());
    }
    let mask = next_mask(mask_seed);
    header.extend_from_slice(&mask);
    for (i, &b) in payload.iter().enumerate() {
        header.push(b ^ mask[i & 3]);
    }
    stream.write_all(&header)
}

fn ws_write_masked_text(
    stream: &mut TcpStream,
    text: &str,
    mask_seed: &mut u64,
) -> std::io::Result<()> {
    ws_write_masked_frame(stream, 0x01, text.as_bytes(), mask_seed)
}

fn ws_read_frame(stream: &mut TcpStream) -> std::io::Result<(u8, Vec<u8>)> {
    let mut hdr2 = [0u8; 2];
    stream.read_exact(&mut hdr2)?;
    let opcode = hdr2[0] & 0x0F;
    let masked = (hdr2[1] & 0x80) != 0;
    let mut len = (hdr2[1] & 0x7F) as u64;
    if len == 126 {
        let mut ext = [0u8; 2];
        stream.read_exact(&mut ext)?;
        len = u16::from_be_bytes(ext) as u64;
    } else if len == 127 {
        let mut ext = [0u8; 8];
        stream.read_exact(&mut ext)?;
        len = u64::from_be_bytes(ext);
    }
    if len > 1_048_576 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "WebSocket frame exceeds 1 MB limit",
        ));
    }
    let mut mask = [0u8; 4];
    if masked {
        stream.read_exact(&mut mask)?;
    }
    let mut payload = vec![0u8; len as usize];
    if len > 0 {
        stream.read_exact(&mut payload)?;
    }
    if masked {
        for (i, b) in payload.iter_mut().enumerate() {
            *b ^= mask[i & 3];
        }
    }
    Ok((opcode, payload))
}

fn ws_handshake(stream: &mut TcpStream, host_header: &str) -> std::io::Result<()> {
    let req = format!(
        "GET / HTTP/1.1\r\n\
         Host: {host_header}\r\n\
         Upgrade: websocket\r\n\
         Connection: Upgrade\r\n\
         Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
         Sec-WebSocket-Version: 13\r\n\r\n"
    );
    stream.write_all(req.as_bytes())?;
    stream.flush()?;

    let mut resp = Vec::with_capacity(512);
    let mut byte = [0u8; 1];
    while resp.len() < 4096 {
        stream.read_exact(&mut byte)?;
        resp.push(byte[0]);
        if resp.ends_with(b"\r\n\r\n") {
            break;
        }
    }
    let resp_str = String::from_utf8_lossy(&resp);
    let status_line = resp_str.lines().next().unwrap_or("");
    if !status_line.contains(" 101 ") {
        return Err(std::io::Error::new(
            std::io::ErrorKind::ConnectionRefused,
            format!("Expected HTTP 101, got: {status_line}"),
        ));
    }
    Ok(())
}

fn read_json_reply(
    stream: &mut TcpStream,
    mask_seed: &mut u64,
    timeout: Duration,
) -> std::io::Result<Value> {
    stream.set_read_timeout(Some(timeout))?;
    loop {
        let (opcode, payload) = ws_read_frame(stream)?;
        match opcode {
            0x01 => {
                return serde_json::from_slice::<Value>(&payload)
                    .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e));
            }
            0x09 => {
                let _ = ws_write_masked_frame(stream, 0x0A, &payload, mask_seed);
            }
            0x08 => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::UnexpectedEof,
                    "VTS closed WebSocket",
                ));
            }
            _ => {}
        }
    }
}

fn load_saved_token(path: Option<&Path>) -> Option<String> {
    let p = path?;
    let txt = std::fs::read_to_string(p).ok()?;
    let trimmed = txt.trim().to_string();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed)
    }
}

fn save_token(path: Option<&Path>, token: &str) {
    let Some(p) = path else {
        return;
    };
    if let Some(parent) = p.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let tmp = p.with_extension("txt.tmp");
    if std::fs::write(&tmp, token).is_ok() {
        let _ = std::fs::rename(&tmp, p);
    }
}

fn sleep_interruptible(stop: &AtomicBool, total_ms: u64) {
    let mut elapsed = 0u64;
    while elapsed < total_ms && !stop.load(Ordering::Acquire) {
        let chunk = (total_ms - elapsed).min(100);
        thread::sleep(Duration::from_millis(chunk));
        elapsed += chunk;
    }
}

/// Non-blocking background RFC 6455 WebSocket client for VTube Studio (`ws://127.0.0.1:8001`).
pub struct VtsClient {
    stop: Arc<AtomicBool>,
    latest: Arc<Mutex<Option<KestrelFrame>>>,
    connected: Arc<AtomicBool>,
    authenticated: Arc<AtomicBool>,
    last_error: Arc<Mutex<Option<String>>>,
    thread: Option<JoinHandle<()>>,
}

impl VtsClient {
    pub fn spawn(ws_url: &str) -> Result<Self, String> {
        Self::spawn_with_token_path(ws_url, default_token_path())
    }

    pub fn spawn_with_token_path(
        ws_url: &str,
        token_path: Option<PathBuf>,
    ) -> Result<Self, String> {
        let (host_header, addr) = parse_ws_url(ws_url)?;
        let stop = Arc::new(AtomicBool::new(false));
        let latest = Arc::new(Mutex::new(None));
        let connected = Arc::new(AtomicBool::new(false));
        let authenticated = Arc::new(AtomicBool::new(false));
        let last_error = Arc::new(Mutex::new(None));

        let stop_c = stop.clone();
        let latest_c = latest.clone();
        let conn_c = connected.clone();
        let auth_c = authenticated.clone();
        let err_c = last_error.clone();

        let handle = thread::Builder::new()
            .name("kestrel-vts-ws".to_string())
            .spawn(move || {
                vts_worker(
                    stop_c,
                    latest_c,
                    conn_c,
                    auth_c,
                    err_c,
                    host_header,
                    addr,
                    token_path,
                );
            })
            .map_err(|e| format!("Failed to spawn VTS WebSocket thread: {e}"))?;

        Ok(Self {
            stop,
            latest,
            connected,
            authenticated,
            last_error,
            thread: Some(handle),
        })
    }

    pub fn send(&self, frame: &KestrelFrame) {
        if let Ok(mut g) = self.latest.lock() {
            *g = Some(*frame);
        }
    }

    pub fn is_connected(&self) -> bool {
        self.connected.load(Ordering::Acquire)
    }

    pub fn is_authenticated(&self) -> bool {
        self.authenticated.load(Ordering::Acquire)
    }

    pub fn last_error(&self) -> Option<String> {
        self.last_error.lock().ok().and_then(|g| g.clone())
    }
}

impl Drop for VtsClient {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(h) = self.thread.take() {
            let _ = h.join();
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn vts_worker(
    stop: Arc<AtomicBool>,
    latest: Arc<Mutex<Option<KestrelFrame>>>,
    connected: Arc<AtomicBool>,
    authenticated: Arc<AtomicBool>,
    last_error: Arc<Mutex<Option<String>>>,
    host_header: String,
    addr: SocketAddr,
    token_path: Option<PathBuf>,
) {
    let mut mask_seed: u64 = 0x9E37_79B9_7F4A_7C15 ^ (std::process::id() as u64);

    while !stop.load(Ordering::Acquire) {
        connected.store(false, Ordering::Release);
        authenticated.store(false, Ordering::Release);

        let mut stream = match TcpStream::connect_timeout(&addr, Duration::from_millis(600)) {
            Ok(s) => s,
            Err(e) => {
                if let Ok(mut g) = last_error.lock() {
                    *g = Some(format!("VTS connect failed: {e}"));
                }
                sleep_interruptible(&stop, 2500);
                continue;
            }
        };
        let _ = stream.set_nodelay(true);
        let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));

        if let Err(e) = ws_handshake(&mut stream, &host_header) {
            if let Ok(mut g) = last_error.lock() {
                *g = Some(format!("VTS handshake failed: {e}"));
            }
            sleep_interruptible(&stop, 2500);
            continue;
        }
        connected.store(true, Ordering::Release);

        // Authenticate using saved token when possible, otherwise request a new token.
        let mut is_authed = false;
        if let Some(saved) = load_saved_token(token_path.as_deref()) {
            let req = build_auth_request("Kestrel Studio", "Plexus Forge", &saved);
            if ws_write_masked_text(&mut stream, &req, &mut mask_seed).is_ok() {
                if let Ok(v) = read_json_reply(&mut stream, &mut mask_seed, Duration::from_secs(5))
                {
                    is_authed = v["data"]["authenticated"].as_bool() == Some(true);
                }
            }
        }

        if !is_authed && !stop.load(Ordering::Acquire) {
            let tok_req = build_auth_token_request("Kestrel Studio", "Plexus Forge");
            if ws_write_masked_text(&mut stream, &tok_req, &mut mask_seed).is_ok() {
                if let Ok(v) = read_json_reply(&mut stream, &mut mask_seed, Duration::from_secs(30))
                {
                    if let Some(tok) = v["data"]["authenticationToken"].as_str() {
                        save_token(token_path.as_deref(), tok);
                        let auth_req = build_auth_request("Kestrel Studio", "Plexus Forge", tok);
                        if ws_write_masked_text(&mut stream, &auth_req, &mut mask_seed).is_ok() {
                            if let Ok(av) =
                                read_json_reply(&mut stream, &mut mask_seed, Duration::from_secs(5))
                            {
                                is_authed = av["data"]["authenticated"].as_bool() == Some(true);
                            }
                        }
                    }
                }
            }
        }

        if !is_authed {
            if let Ok(mut g) = last_error.lock() {
                *g = Some("VTS authentication pending or rejected".to_string());
            }
            connected.store(false, Ordering::Release);
            sleep_interruptible(&stop, 2500);
            continue;
        }

        if let Ok(mut g) = last_error.lock() {
            *g = None;
        }
        authenticated.store(true, Ordering::Release);
        let _ = stream.set_read_timeout(Some(Duration::from_millis(2)));

        while !stop.load(Ordering::Acquire) {
            // Drain incoming server frames (ping/close) without blocking the send loop.
            match ws_read_frame(&mut stream) {
                Ok((0x09, payload)) => {
                    if ws_write_masked_frame(&mut stream, 0x0A, &payload, &mut mask_seed).is_err() {
                        break;
                    }
                }
                Ok((0x08, _)) => break,
                Ok(_) => {}
                Err(ref e)
                    if e.kind() == std::io::ErrorKind::TimedOut
                        || e.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(_) => break,
            }

            let pending = latest.lock().ok().and_then(|mut g| g.take());
            if let Some(frame) = pending {
                let json = build_inject_parameters_json(&frame, 1.0);
                if ws_write_masked_text(&mut stream, &json, &mut mask_seed).is_err() {
                    break;
                }
            } else {
                thread::sleep(Duration::from_millis(4));
            }
        }

        authenticated.store(false, Ordering::Release);
        connected.store(false, Ordering::Release);
        if !stop.load(Ordering::Acquire) {
            sleep_interruptible(&stop, 1500);
        }
    }
}
