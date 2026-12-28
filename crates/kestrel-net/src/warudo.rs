//! Kestrel native low-latency binary UDP protocol for the official Warudo plugin (`127.0.0.1:49990`).
//! Packs face/gaze, 52 ARKit weights, 11 VRM expressions, status flags, Unity left-handed
//! upper-body + 30-bone finger quaternions (948-byte v1 base), and a 56-byte VRIK hand target
//! trailer (1004 bytes total) into a single little-endian datagram.

use crate::vmc::{solve_unity_upper_rig_with_opts, RigSolveOptions};
use kestrel_proto::KestrelFrame;
use std::net::{SocketAddr, UdpSocket};

pub const DEFAULT_WARUDO_ADDR: &str = "127.0.0.1:49990";
/// Magic bytes `"KSRW"` in little-endian (`u32`).
pub const WARUDO_PACKET_MAGIC: u32 = 0x5752_534B;
pub const WARUDO_PACKET_VERSION: u32 = 1;
/// Backward-compatible v1 base datagram size (header + face + blendshapes + 38 bone quaternions).
pub const WARUDO_PACKET_BASE_LEN: usize = 948;
/// Full v1 datagram size including the 56-byte VRIK hand target extension trailer.
pub const WARUDO_PACKET_LEN: usize = 1004;

pub const WARUDO_RIG_POSE_VALID: u32 = 1 << 0;
pub const WARUDO_RIG_LEFT_UPPER_VALID: u32 = 1 << 1;
pub const WARUDO_RIG_LEFT_LOWER_VALID: u32 = 1 << 2;
pub const WARUDO_RIG_RIGHT_UPPER_VALID: u32 = 1 << 3;
pub const WARUDO_RIG_RIGHT_LOWER_VALID: u32 = 1 << 4;
pub const WARUDO_RIG_LEFT_HAND_VALID: u32 = 1 << 5;
pub const WARUDO_RIG_RIGHT_HAND_VALID: u32 = 1 << 6;

#[inline]
fn put_u32(buf: &mut [u8; WARUDO_PACKET_LEN], off: &mut usize, v: u32) {
    buf[*off..*off + 4].copy_from_slice(&v.to_le_bytes());
    *off += 4;
}

#[inline]
fn put_u64(buf: &mut [u8; WARUDO_PACKET_LEN], off: &mut usize, v: u64) {
    buf[*off..*off + 8].copy_from_slice(&v.to_le_bytes());
    *off += 8;
}

#[inline]
fn put_f32(buf: &mut [u8; WARUDO_PACKET_LEN], off: &mut usize, v: f32) {
    let clean = if v.is_finite() { v } else { 0.0 };
    buf[*off..*off + 4].copy_from_slice(&clean.to_le_bytes());
    *off += 4;
}

#[inline]
fn put_quat(buf: &mut [u8; WARUDO_PACKET_LEN], off: &mut usize, q: [f32; 4]) {
    put_f32(buf, off, q[0]);
    put_f32(buf, off, q[1]);
    put_f32(buf, off, q[2]);
    put_f32(buf, off, q[3]);
}

/// Encodes a `KestrelFrame` into the 1004-byte little-endian `"KSRW"` v1 Warudo datagram
/// (948-byte base + 56-byte VRIK hand target trailer).
pub fn encode_warudo_packet(frame: &KestrelFrame) -> [u8; WARUDO_PACKET_LEN] {
    encode_warudo_packet_with_opts(frame, RigSolveOptions::default())
}

/// Encodes a `KestrelFrame` into the 1004-byte `"KSRW"` v1 datagram with custom rig options.
pub fn encode_warudo_packet_with_opts(
    frame: &KestrelFrame,
    opts: RigSolveOptions,
) -> [u8; WARUDO_PACKET_LEN] {
    // Always transmit canonical anatomical (unmirrored) space so Warudo's MirroredTracking
    // applies mirroring exactly once across head, eyes, blendshapes, pose, and hands.
    let anat = kestrel_proto::ensure_unmirrored_frame(frame);
    let frame = &anat;
    let rig = solve_unity_upper_rig_with_opts(frame, opts);
    let mut rig_mask = 0u32;
    if rig.pose_valid {
        rig_mask |= WARUDO_RIG_POSE_VALID;
    }
    if rig.left_upper_valid {
        rig_mask |= WARUDO_RIG_LEFT_UPPER_VALID;
    }
    if rig.left_lower_valid {
        rig_mask |= WARUDO_RIG_LEFT_LOWER_VALID;
    }
    if rig.right_upper_valid {
        rig_mask |= WARUDO_RIG_RIGHT_UPPER_VALID;
    }
    if rig.right_lower_valid {
        rig_mask |= WARUDO_RIG_RIGHT_LOWER_VALID;
    }
    if rig.left_hand_valid {
        rig_mask |= WARUDO_RIG_LEFT_HAND_VALID;
    }
    if rig.right_hand_valid {
        rig_mask |= WARUDO_RIG_RIGHT_HAND_VALID;
    }

    let mut buf = [0u8; WARUDO_PACKET_LEN];
    let mut off = 0usize;

    // Header (48 bytes)
    put_u32(&mut buf, &mut off, WARUDO_PACKET_MAGIC);
    put_u32(&mut buf, &mut off, WARUDO_PACKET_VERSION);
    put_u32(&mut buf, &mut off, frame.flags);
    put_u32(&mut buf, &mut off, rig_mask);
    put_u64(&mut buf, &mut off, frame.frame_number);
    put_u64(&mut buf, &mut off, frame.timestamp_ns);
    put_f32(&mut buf, &mut off, frame.confidence.clamp(0.0, 1.0));
    put_f32(&mut buf, &mut off, frame.inference_ms.max(0.0));
    put_f32(&mut buf, &mut off, frame.fps.max(0.0));
    put_u32(&mut buf, &mut off, 0);

    // Head transform & eye gaze converted to Unity left-handed coordinates (40 bytes)
    // Kestrel +Z (toward camera) matches Unity +Z (forward), consistent with wrist_head_rel.z.
    put_f32(&mut buf, &mut off, -frame.head_pos[0]);
    put_f32(&mut buf, &mut off, frame.head_pos[1]);
    put_f32(&mut buf, &mut off, frame.head_pos[2]);

    put_f32(&mut buf, &mut off, -frame.head_euler_deg[0]);
    put_f32(&mut buf, &mut off, -frame.head_euler_deg[1]);
    put_f32(&mut buf, &mut off, frame.head_euler_deg[2]);

    put_f32(&mut buf, &mut off, -frame.left_eye_euler_deg[0]);
    put_f32(&mut buf, &mut off, -frame.left_eye_euler_deg[1]);
    put_f32(&mut buf, &mut off, -frame.right_eye_euler_deg[0]);
    put_f32(&mut buf, &mut off, -frame.right_eye_euler_deg[1]);

    // 52 ARKit blendshapes (208 bytes)
    for &v in &frame.arkit {
        put_f32(&mut buf, &mut off, v.clamp(0.0, 1.0));
    }

    // 11 VRM expressions (44 bytes)
    for &v in &frame.vrm {
        put_f32(&mut buf, &mut off, v.clamp(0.0, 1.0));
    }

    // 38 Unity Humanoid local bone quaternions (608 bytes)
    put_quat(&mut buf, &mut off, rig.spine);
    put_quat(&mut buf, &mut off, rig.neck);
    put_quat(&mut buf, &mut off, rig.left_upper_arm);
    put_quat(&mut buf, &mut off, rig.right_upper_arm);
    put_quat(&mut buf, &mut off, rig.left_lower_arm);
    put_quat(&mut buf, &mut off, rig.right_lower_arm);
    put_quat(&mut buf, &mut off, rig.left_hand);
    put_quat(&mut buf, &mut off, rig.right_hand);
    for q in &rig.left_fingers {
        put_quat(&mut buf, &mut off, *q);
    }
    for q in &rig.right_fingers {
        put_quat(&mut buf, &mut off, *q);
    }

    debug_assert_eq!(off, WARUDO_PACKET_BASE_LEN);

    // VRIK hand target extension trailer (56 bytes: 948..1004)
    put_f32(&mut buf, &mut off, rig.left_wrist_head_rel[0]);
    put_f32(&mut buf, &mut off, rig.left_wrist_head_rel[1]);
    put_f32(&mut buf, &mut off, rig.left_wrist_head_rel[2]);
    put_f32(&mut buf, &mut off, rig.right_wrist_head_rel[0]);
    put_f32(&mut buf, &mut off, rig.right_wrist_head_rel[1]);
    put_f32(&mut buf, &mut off, rig.right_wrist_head_rel[2]);
    put_quat(&mut buf, &mut off, rig.left_hand_world);
    put_quat(&mut buf, &mut off, rig.right_hand_world);

    debug_assert_eq!(off, WARUDO_PACKET_LEN);
    buf
}

pub struct WarudoSender {
    sock: UdpSocket,
    target: SocketAddr,
    opts: RigSolveOptions,
}

impl WarudoSender {
    pub fn new(addr: &str) -> Result<Self, String> {
        let target: SocketAddr = addr
            .parse()
            .map_err(|e| format!("Invalid Warudo address '{addr}': {e}"))?;
        let sock = UdpSocket::bind("0.0.0.0:0").map_err(|e| format!("UDP bind failed: {e}"))?;
        Ok(Self {
            sock,
            target,
            opts: RigSolveOptions::default(),
        })
    }

    pub fn set_rig_options(&mut self, opts: RigSolveOptions) {
        self.opts = opts;
    }

    pub fn send(&self, frame: &KestrelFrame) -> Result<usize, String> {
        let pkt = encode_warudo_packet_with_opts(frame, self.opts);
        self.sock
            .send_to(&pkt, self.target)
            .map_err(|e| format!("Warudo send_to failed: {e}"))
    }
}

pub const DEFAULT_WARUDO_CTRL_PORT: u16 = 49991;
/// Magic bytes `"KSRC"` in little-endian (`u32`).
pub const WARUDO_CTRL_MAGIC: u32 = 0x4352_534B;
pub const WARUDO_CTRL_VERSION: u32 = 1;
pub const WARUDO_CTRL_HEADER_LEN: usize = 18;
pub const WARUDO_CTRL_MAX_CAMERA_LEN: usize = 128;

pub const WARUDO_CMD_SYNC_CONFIG: u8 = 1;
pub const WARUDO_CMD_RECENTER: u8 = 2;
pub const WARUDO_CMD_SHOW_STUDIO: u8 = 3;
pub const WARUDO_CMD_HIDE_STUDIO: u8 = 4;
pub const WARUDO_CMD_SHUTDOWN: u8 = 5;
pub const WARUDO_CMD_CALIBRATE_HANDS: u8 = 6;
pub const WARUDO_CMD_CALIBRATE_FACE: u8 = 7;

pub const WARUDO_SYNC_FREEZE: u8 = 1 << 0;
pub const WARUDO_SYNC_BODY_HANDS: u8 = 1 << 1;
pub const WARUDO_SYNC_AUDIO_LIPS: u8 = 1 << 2;
pub const WARUDO_SYNC_ENGINE: u8 = 1 << 3;
pub const WARUDO_SYNC_GPU_PRESET: u8 = 1 << 4;
pub const WARUDO_SYNC_PROFILE_SLOT: u8 = 1 << 5;
pub const WARUDO_SYNC_CAMERA_NAME: u8 = 1 << 6;

pub const WARUDO_SYNC_EXT_HAND_REACH: u8 = 1 << 0;
pub const WARUDO_SYNC_EXT_HAND_DEPTH: u8 = 1 << 1;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct WarudoSyncConfig {
    pub freeze_privacy: Option<bool>,
    pub body_hands_enabled: Option<bool>,
    pub audio_lips_enabled: Option<bool>,
    pub engine: Option<u8>,
    pub gpu_preset: Option<u8>,
    pub profile_slot: Option<u8>,
    pub camera_name: Option<String>,
    pub hand_reach_scale: Option<f32>,
    pub hand_depth_offset_m: Option<f32>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum WarudoControlMsg {
    SyncConfig(WarudoSyncConfig),
    Recenter,
    ShowStudio,
    HideStudio,
    Shutdown,
    CalibrateHands,
    CalibrateFace,
}

/// Encodes a loopback-only `"KSRC"` v1 control message for Kestrel Studio / daemon.
pub fn encode_warudo_control(msg: &WarudoControlMsg) -> Vec<u8> {
    let mut buf = Vec::with_capacity(WARUDO_CTRL_HEADER_LEN + 32);
    buf.extend_from_slice(&WARUDO_CTRL_MAGIC.to_le_bytes());
    buf.extend_from_slice(&WARUDO_CTRL_VERSION.to_le_bytes());

    match msg {
        WarudoControlMsg::SyncConfig(cfg) => {
            buf.push(WARUDO_CMD_SYNC_CONFIG);
            let mut mask = 0u8;
            let mut freeze = 0u8;
            let mut body = 0u8;
            let mut audio_lips = 0u8;
            let mut engine = 0u8;
            let mut preset = 0u8;
            let mut slot = 0u8;

            if let Some(v) = cfg.freeze_privacy {
                mask |= WARUDO_SYNC_FREEZE;
                freeze = u8::from(v);
            }
            if let Some(v) = cfg.body_hands_enabled {
                mask |= WARUDO_SYNC_BODY_HANDS;
                body = u8::from(v);
            }
            if let Some(v) = cfg.audio_lips_enabled {
                mask |= WARUDO_SYNC_AUDIO_LIPS;
                audio_lips = u8::from(v);
            }
            if let Some(v) = cfg.engine {
                mask |= WARUDO_SYNC_ENGINE;
                engine = v;
            }
            if let Some(v) = cfg.gpu_preset {
                mask |= WARUDO_SYNC_GPU_PRESET;
                preset = v;
            }
            if let Some(v) = cfg.profile_slot {
                mask |= WARUDO_SYNC_PROFILE_SLOT;
                slot = v;
            }

            let cam_bytes: &[u8] = if let Some(ref name) = cfg.camera_name {
                let mut b = name.as_bytes();
                if b.len() > WARUDO_CTRL_MAX_CAMERA_LEN {
                    let mut end = WARUDO_CTRL_MAX_CAMERA_LEN;
                    while end > 0 && !name.is_char_boundary(end) {
                        end -= 1;
                    }
                    b = &b[..end];
                }
                mask |= WARUDO_SYNC_CAMERA_NAME;
                b
            } else {
                &[]
            };

            buf.push(mask);
            buf.push(freeze);
            buf.push(body);
            buf.push(audio_lips);
            buf.push(engine);
            buf.push(preset);
            buf.push(slot);
            buf.extend_from_slice(&(cam_bytes.len() as u16).to_le_bytes());
            buf.extend_from_slice(cam_bytes);
            if cfg.hand_reach_scale.is_some() || cfg.hand_depth_offset_m.is_some() {
                let mut ext_mask = 0u8;
                let reach = if let Some(v) = cfg.hand_reach_scale.filter(|x| x.is_finite()) {
                    ext_mask |= WARUDO_SYNC_EXT_HAND_REACH;
                    v.clamp(0.5, 2.0)
                } else {
                    1.0
                };
                let depth = if let Some(v) = cfg.hand_depth_offset_m.filter(|x| x.is_finite()) {
                    ext_mask |= WARUDO_SYNC_EXT_HAND_DEPTH;
                    v.clamp(-0.20, 0.25)
                } else {
                    0.0
                };
                buf.push(ext_mask);
                buf.extend_from_slice(&reach.to_le_bytes());
                buf.extend_from_slice(&depth.to_le_bytes());
            }
        }
        WarudoControlMsg::Recenter => {
            buf.push(WARUDO_CMD_RECENTER);
            buf.resize(WARUDO_CTRL_HEADER_LEN, 0);
        }
        WarudoControlMsg::ShowStudio => {
            buf.push(WARUDO_CMD_SHOW_STUDIO);
            buf.resize(WARUDO_CTRL_HEADER_LEN, 0);
        }
        WarudoControlMsg::HideStudio => {
            buf.push(WARUDO_CMD_HIDE_STUDIO);
            buf.resize(WARUDO_CTRL_HEADER_LEN, 0);
        }
        WarudoControlMsg::Shutdown => {
            buf.push(WARUDO_CMD_SHUTDOWN);
            buf.resize(WARUDO_CTRL_HEADER_LEN, 0);
        }
        WarudoControlMsg::CalibrateHands => {
            buf.push(WARUDO_CMD_CALIBRATE_HANDS);
            buf.resize(WARUDO_CTRL_HEADER_LEN, 0);
        }
        WarudoControlMsg::CalibrateFace => {
            buf.push(WARUDO_CMD_CALIBRATE_FACE);
            buf.resize(WARUDO_CTRL_HEADER_LEN, 0);
        }
    }

    buf
}

/// Decodes a `"KSRC"` v1 control datagram, rejecting malformed packets and invalid lengths.
pub fn decode_warudo_control(buf: &[u8]) -> Option<WarudoControlMsg> {
    if buf.len() < WARUDO_CTRL_HEADER_LEN {
        return None;
    }
    let magic = u32::from_le_bytes(buf[0..4].try_into().ok()?);
    let version = u32::from_le_bytes(buf[4..8].try_into().ok()?);
    if magic != WARUDO_CTRL_MAGIC || version != WARUDO_CTRL_VERSION {
        return None;
    }

    match buf[8] {
        WARUDO_CMD_SYNC_CONFIG => {
            let mask = buf[9];
            let cam_len = u16::from_le_bytes(buf[16..18].try_into().ok()?) as usize;
            if cam_len > WARUDO_CTRL_MAX_CAMERA_LEN || buf.len() < WARUDO_CTRL_HEADER_LEN + cam_len
            {
                return None;
            }
            let camera_name = if (mask & WARUDO_SYNC_CAMERA_NAME) != 0 {
                let s = std::str::from_utf8(
                    &buf[WARUDO_CTRL_HEADER_LEN..WARUDO_CTRL_HEADER_LEN + cam_len],
                )
                .ok()?;
                Some(s.to_string())
            } else {
                None
            };
            let ext_off = WARUDO_CTRL_HEADER_LEN + cam_len;
            let (hand_reach_scale, hand_depth_offset_m) = if buf.len() >= ext_off + 9 {
                let ext_mask = buf[ext_off];
                let reach = f32::from_le_bytes(buf[ext_off + 1..ext_off + 5].try_into().ok()?);
                let depth = f32::from_le_bytes(buf[ext_off + 5..ext_off + 9].try_into().ok()?);
                (
                    ((ext_mask & WARUDO_SYNC_EXT_HAND_REACH) != 0 && reach.is_finite())
                        .then(|| reach.clamp(0.5, 2.0)),
                    ((ext_mask & WARUDO_SYNC_EXT_HAND_DEPTH) != 0 && depth.is_finite())
                        .then(|| depth.clamp(-0.20, 0.25)),
                )
            } else {
                (None, None)
            };
            Some(WarudoControlMsg::SyncConfig(WarudoSyncConfig {
                freeze_privacy: ((mask & WARUDO_SYNC_FREEZE) != 0).then_some(buf[10] != 0),
                body_hands_enabled: ((mask & WARUDO_SYNC_BODY_HANDS) != 0).then_some(buf[11] != 0),
                audio_lips_enabled: ((mask & WARUDO_SYNC_AUDIO_LIPS) != 0).then_some(buf[12] != 0),
                engine: ((mask & WARUDO_SYNC_ENGINE) != 0).then_some(buf[13]),
                gpu_preset: ((mask & WARUDO_SYNC_GPU_PRESET) != 0).then_some(buf[14]),
                profile_slot: ((mask & WARUDO_SYNC_PROFILE_SLOT) != 0).then_some(buf[15]),
                camera_name,
                hand_reach_scale,
                hand_depth_offset_m,
            }))
        }
        WARUDO_CMD_RECENTER => Some(WarudoControlMsg::Recenter),
        WARUDO_CMD_SHOW_STUDIO => Some(WarudoControlMsg::ShowStudio),
        WARUDO_CMD_HIDE_STUDIO => Some(WarudoControlMsg::HideStudio),
        WARUDO_CMD_SHUTDOWN => Some(WarudoControlMsg::Shutdown),
        WARUDO_CMD_CALIBRATE_HANDS => Some(WarudoControlMsg::CalibrateHands),
        WARUDO_CMD_CALIBRATE_FACE => Some(WarudoControlMsg::CalibrateFace),
        _ => None,
    }
}

/// Computes the companion loopback control port (`telemetry_port + 1`, default `49991`).
pub fn warudo_ctrl_port_from_addr(warudo_addr: &str) -> u16 {
    warudo_addr
        .parse::<SocketAddr>()
        .map(|addr| addr.port().saturating_add(1))
        .unwrap_or(DEFAULT_WARUDO_CTRL_PORT)
}

/// Non-blocking loopback-only UDP control receiver accepting `"KSRC"` v1 commands from Warudo.
pub struct WarudoControlReceiver {
    sock: UdpSocket,
}

impl WarudoControlReceiver {
    pub fn bind_loopback(port: u16) -> Result<Self, String> {
        let sock = UdpSocket::bind(("127.0.0.1", port))
            .map_err(|e| format!("Warudo control bind 127.0.0.1:{port} failed: {e}"))?;
        sock.set_nonblocking(true)
            .map_err(|e| format!("Warudo control set_nonblocking failed: {e}"))?;
        Ok(Self { sock })
    }

    pub fn local_port(&self) -> Option<u16> {
        self.sock.local_addr().ok().map(|a| a.port())
    }

    pub fn try_recv(&self) -> Option<WarudoControlMsg> {
        let mut buf = [0u8; WARUDO_CTRL_HEADER_LEN + WARUDO_CTRL_MAX_CAMERA_LEN + 64];
        loop {
            match self.sock.recv_from(&mut buf) {
                Ok((n, src)) => {
                    if !src.ip().is_loopback() {
                        continue;
                    }
                    if let Some(msg) = decode_warudo_control(&buf[..n]) {
                        return Some(msg);
                    }
                }
                Err(_) => return None,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sync_config_without_freeze_bit_leaves_privacy_state_untouched() {
        let cfg = WarudoSyncConfig {
            freeze_privacy: None,
            body_hands_enabled: Some(true),
            audio_lips_enabled: Some(false),
            engine: Some(1),
            gpu_preset: Some(1),
            profile_slot: Some(0),
            camera_name: None,
            hand_reach_scale: Some(1.1),
            hand_depth_offset_m: Some(0.02),
        };
        let bytes = encode_warudo_control(&WarudoControlMsg::SyncConfig(cfg.clone()));
        assert_eq!(bytes[9] & WARUDO_SYNC_FREEZE, 0);
        assert_eq!(bytes[9] & WARUDO_SYNC_CAMERA_NAME, 0);
        let decoded = decode_warudo_control(&bytes).expect("decode sync config");
        assert_eq!(decoded, WarudoControlMsg::SyncConfig(cfg));
    }
}
