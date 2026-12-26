//! Pure-Rust RFC-compliant OSC 1.0 encoder and VMC Protocol sender (port 39539).

use kestrel_proto::{
    KestrelFrame, ARKIT_NAMES, KESTREL_FLAG_LEFT_HAND_VALID, KESTREL_FLAG_POSE_VALID,
    KESTREL_FLAG_RIGHT_HAND_VALID, VRM_NAMES,
};
use std::net::{SocketAddr, UdpSocket};

pub const DEFAULT_VMC_ADDR: &str = "127.0.0.1:39539";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VmcBlendMode {
    BothArKitAndVrm = 0,
    ArKitOnly = 1,
    VrmOnly = 2,
}

fn push_osc_str(buf: &mut Vec<u8>, s: &str) {
    buf.extend_from_slice(s.as_bytes());
    buf.push(0);
    while !buf.len().is_multiple_of(4) {
        buf.push(0);
    }
}

pub enum OscArg<'a> {
    Str(&'a str),
    Float(f32),
}

pub fn encode_osc_message(address: &str, args: &[OscArg<'_>]) -> Vec<u8> {
    let mut msg = Vec::with_capacity(64 + args.len() * 8);
    push_osc_str(&mut msg, address);

    let mut tags = String::with_capacity(1 + args.len());
    tags.push(',');
    for a in args {
        match a {
            OscArg::Str(_) => tags.push('s'),
            OscArg::Float(_) => tags.push('f'),
        }
    }
    push_osc_str(&mut msg, &tags);

    for a in args {
        match a {
            OscArg::Str(s) => push_osc_str(&mut msg, s),
            OscArg::Float(f) => msg.extend_from_slice(&f.to_be_bytes()),
        }
    }
    msg
}

pub fn encode_osc_bundle(messages: &[Vec<u8>]) -> Vec<u8> {
    let cap: usize = 16 + messages.iter().map(|m| 4 + m.len()).sum::<usize>();
    let mut out = Vec::with_capacity(cap);
    push_osc_str(&mut out, "#bundle");
    // OSC timetag "immediately" = 1 (NTP)
    out.extend_from_slice(&1u64.to_be_bytes());
    for m in messages {
        out.extend_from_slice(&(m.len() as u32).to_be_bytes());
        out.extend_from_slice(m);
    }
    out
}

fn sub3(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn norm3(v: [f32; 3]) -> ([f32; 3], f32) {
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if len < 1e-6 {
        ([0.0, 0.0, 0.0], 0.0)
    } else {
        ([v[0] / len, v[1] / len, v[2] / len], len)
    }
}

/// Shortest-arc unit quaternion `[x, y, z, w]` rotating unit vector `from` onto `to`.
pub fn quat_from_dirs(from: [f32; 3], to: [f32; 3]) -> [f32; 4] {
    let (u, ul) = norm3(from);
    let (v, vl) = norm3(to);
    if ul == 0.0 || vl == 0.0 {
        return [0.0, 0.0, 0.0, 1.0];
    }
    let dot = (u[0] * v[0] + u[1] * v[1] + u[2] * v[2]).clamp(-1.0, 1.0);
    if dot < -0.9999 {
        // 180-degree rotation around any axis orthogonal to `u`.
        let ortho = if u[0].abs() < 0.9 {
            [1.0, 0.0, 0.0]
        } else {
            [0.0, 1.0, 0.0]
        };
        let cx = u[1] * ortho[2] - u[2] * ortho[1];
        let cy = u[2] * ortho[0] - u[0] * ortho[2];
        let cz = u[0] * ortho[1] - u[1] * ortho[0];
        let (axis, _) = norm3([cx, cy, cz]);
        return [axis[0], axis[1], axis[2], 0.0];
    }
    let cx = u[1] * v[2] - u[2] * v[1];
    let cy = u[2] * v[0] - u[0] * v[2];
    let cz = u[0] * v[1] - u[1] * v[0];
    let w = 1.0 + dot;
    let len = (cx * cx + cy * cy + cz * cz + w * w).sqrt().max(1e-6);
    [cx / len, cy / len, cz / len, w / len]
}

/// Encodes a complete VMC protocol OSC bundle containing root/head/bone transforms & blendshapes.
pub fn encode_vmc_bundle(frame: &KestrelFrame, mode: VmcBlendMode) -> Vec<u8> {
    let mut msgs: Vec<Vec<u8>> = Vec::with_capacity(72);

    // /VMC/Ext/Root/Pos
    msgs.push(encode_osc_message(
        "/VMC/Ext/Root/Pos",
        &[
            OscArg::Str("root"),
            OscArg::Float(0.0),
            OscArg::Float(0.0),
            OscArg::Float(0.0),
            OscArg::Float(0.0),
            OscArg::Float(0.0),
            OscArg::Float(0.0),
            OscArg::Float(1.0),
        ],
    ));

    // /VMC/Ext/Bone/Pos (Head)
    msgs.push(encode_osc_message(
        "/VMC/Ext/Bone/Pos",
        &[
            OscArg::Str("Head"),
            OscArg::Float(frame.head_pos[0]),
            OscArg::Float(frame.head_pos[1]),
            OscArg::Float(frame.head_pos[2]),
            OscArg::Float(frame.head_quat[0]),
            OscArg::Float(frame.head_quat[1]),
            OscArg::Float(frame.head_quat[2]),
            OscArg::Float(frame.head_quat[3]),
        ],
    ));

    if (frame.flags & KESTREL_FLAG_LEFT_HAND_VALID) != 0 {
        let lw = frame.left_hand[0];
        msgs.push(encode_osc_message(
            "/VMC/Ext/Bone/Pos",
            &[
                OscArg::Str("LeftHand"),
                OscArg::Float(lw[0]),
                OscArg::Float(lw[1]),
                OscArg::Float(lw[2]),
                OscArg::Float(0.0),
                OscArg::Float(0.0),
                OscArg::Float(0.0),
                OscArg::Float(1.0),
            ],
        ));
    }

    if (frame.flags & KESTREL_FLAG_RIGHT_HAND_VALID) != 0 {
        let rw = frame.right_hand[0];
        msgs.push(encode_osc_message(
            "/VMC/Ext/Bone/Pos",
            &[
                OscArg::Str("RightHand"),
                OscArg::Float(rw[0]),
                OscArg::Float(rw[1]),
                OscArg::Float(rw[2]),
                OscArg::Float(0.0),
                OscArg::Float(0.0),
                OscArg::Float(0.0),
                OscArg::Float(1.0),
            ],
        ));
    }

    if (frame.flags & KESTREL_FLAG_POSE_VALID) != 0 {
        let p = &frame.pose_upper;
        let spine = p[10];
        msgs.push(encode_osc_message(
            "/VMC/Ext/Bone/Pos",
            &[
                OscArg::Str("Spine"),
                OscArg::Float(spine[0]),
                OscArg::Float(spine[1]),
                OscArg::Float(spine[2]),
                OscArg::Float(0.0),
                OscArg::Float(0.0),
                OscArg::Float(0.0),
                OscArg::Float(1.0),
            ],
        ));
        let neck = p[9];
        msgs.push(encode_osc_message(
            "/VMC/Ext/Bone/Pos",
            &[
                OscArg::Str("Neck"),
                OscArg::Float(neck[0]),
                OscArg::Float(neck[1]),
                OscArg::Float(neck[2]),
                OscArg::Float(0.0),
                OscArg::Float(0.0),
                OscArg::Float(0.0),
                OscArg::Float(1.0),
            ],
        ));
        for (name, origin, target, rest_dir) in [
            ("LeftUpperArm", p[1], p[3], [-1.0f32, 0.0, 0.0]),
            ("LeftLowerArm", p[3], p[5], [-1.0f32, 0.0, 0.0]),
            ("RightUpperArm", p[2], p[4], [1.0f32, 0.0, 0.0]),
            ("RightLowerArm", p[4], p[6], [1.0f32, 0.0, 0.0]),
        ] {
            let delta = sub3(target, origin);
            let (_, len) = norm3(delta);
            if len > 0.04 {
                let q = quat_from_dirs(rest_dir, delta);
                msgs.push(encode_osc_message(
                    "/VMC/Ext/Bone/Pos",
                    &[
                        OscArg::Str(name),
                        OscArg::Float(origin[0]),
                        OscArg::Float(origin[1]),
                        OscArg::Float(origin[2]),
                        OscArg::Float(q[0]),
                        OscArg::Float(q[1]),
                        OscArg::Float(q[2]),
                        OscArg::Float(q[3]),
                    ],
                ));
            }
        }
    }

    if matches!(mode, VmcBlendMode::BothArKitAndVrm | VmcBlendMode::VrmOnly) {
        for (i, &name) in VRM_NAMES.iter().enumerate() {
            msgs.push(encode_osc_message(
                "/VMC/Ext/Blend/Val",
                &[
                    OscArg::Str(name),
                    OscArg::Float(frame.vrm[i].clamp(0.0, 1.0)),
                ],
            ));
        }
    }

    if matches!(
        mode,
        VmcBlendMode::BothArKitAndVrm | VmcBlendMode::ArKitOnly
    ) {
        for (i, &name) in ARKIT_NAMES.iter().enumerate() {
            msgs.push(encode_osc_message(
                "/VMC/Ext/Blend/Val",
                &[
                    OscArg::Str(name),
                    OscArg::Float(frame.arkit[i].clamp(0.0, 1.0)),
                ],
            ));
        }
    }

    msgs.push(encode_osc_message("/VMC/Ext/Blend/Apply", &[]));
    msgs.push(encode_osc_message(
        "/VMC/Ext/T",
        &[OscArg::Float((frame.timestamp_ns as f64 / 1e9) as f32)],
    ));

    encode_osc_bundle(&msgs)
}

pub struct VmcSender {
    sock: UdpSocket,
    target: SocketAddr,
    pub mode: VmcBlendMode,
}

impl VmcSender {
    pub fn new(addr: &str, mode: VmcBlendMode) -> Result<Self, String> {
        let target: SocketAddr = addr
            .parse()
            .map_err(|e| format!("Invalid VMC address '{addr}': {e}"))?;
        let sock = UdpSocket::bind("0.0.0.0:0").map_err(|e| format!("UDP bind failed: {e}"))?;
        Ok(Self { sock, target, mode })
    }

    pub fn send(&self, frame: &KestrelFrame) -> Result<usize, String> {
        let pkt = encode_vmc_bundle(frame, self.mode);
        self.sock
            .send_to(&pkt, self.target)
            .map_err(|e| format!("VMC send_to failed: {e}"))
    }
}
