//! Kestrel native low-latency binary UDP protocol for the official Warudo plugin (`127.0.0.1:49990`).
//! Packs face/gaze, 52 ARKit weights, 11 VRM expressions, status flags, and Unity left-handed
//! upper-body + 30-bone finger quaternions into a single 948-byte little-endian datagram.

use crate::vmc::solve_unity_upper_rig;
use kestrel_proto::KestrelFrame;
use std::net::{SocketAddr, UdpSocket};

pub const DEFAULT_WARUDO_ADDR: &str = "127.0.0.1:49990";
/// Magic bytes `"KSRW"` in little-endian (`u32`).
pub const WARUDO_PACKET_MAGIC: u32 = 0x5752_534B;
pub const WARUDO_PACKET_VERSION: u32 = 1;
pub const WARUDO_PACKET_LEN: usize = 948;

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

/// Encodes a `KestrelFrame` into the fixed 948-byte little-endian `"KSRW"` v1 Warudo datagram.
pub fn encode_warudo_packet(frame: &KestrelFrame) -> [u8; WARUDO_PACKET_LEN] {
    let rig = solve_unity_upper_rig(frame);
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
    put_f32(&mut buf, &mut off, -frame.head_pos[0]);
    put_f32(&mut buf, &mut off, frame.head_pos[1]);
    put_f32(&mut buf, &mut off, -frame.head_pos[2]);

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

    debug_assert_eq!(off, WARUDO_PACKET_LEN);
    buf
}

pub struct WarudoSender {
    sock: UdpSocket,
    target: SocketAddr,
}

impl WarudoSender {
    pub fn new(addr: &str) -> Result<Self, String> {
        let target: SocketAddr = addr
            .parse()
            .map_err(|e| format!("Invalid Warudo address '{addr}': {e}"))?;
        let sock = UdpSocket::bind("0.0.0.0:0").map_err(|e| format!("UDP bind failed: {e}"))?;
        Ok(Self { sock, target })
    }

    pub fn send(&self, frame: &KestrelFrame) -> Result<usize, String> {
        let pkt = encode_warudo_packet(frame);
        self.sock
            .send_to(&pkt, self.target)
            .map_err(|e| format!("Warudo send_to failed: {e}"))
    }
}
