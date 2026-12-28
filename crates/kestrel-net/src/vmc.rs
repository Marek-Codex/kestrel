//! Pure-Rust RFC-compliant OSC 1.0 encoder and VMC Protocol sender (port 39539)
//! with hierarchical local arm, hand, and 30-finger VRM bone quaternions.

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

#[inline]
fn to_unity_vec3(v: [f32; 3]) -> [f32; 3] {
    [-v[0], v[1], v[2]]
}

#[inline]
fn sub3(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

#[inline]
fn dot3(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

#[inline]
fn cross3(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

#[inline]
fn norm3(v: [f32; 3]) -> ([f32; 3], f32) {
    let len = dot3(v, v).sqrt();
    if len < 1e-6 {
        ([0.0, 0.0, 0.0], 0.0)
    } else {
        ([v[0] / len, v[1] / len, v[2] / len], len)
    }
}

#[inline]
fn quat_conj(q: [f32; 4]) -> [f32; 4] {
    [-q[0], -q[1], -q[2], q[3]]
}

#[inline]
fn quat_norm(q: [f32; 4]) -> [f32; 4] {
    let l = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt();
    if l < 1e-6 {
        [0.0, 0.0, 0.0, 1.0]
    } else {
        [q[0] / l, q[1] / l, q[2] / l, q[3] / l]
    }
}

#[inline]
fn quat_mul(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    quat_norm([
        a[3] * b[0] + a[0] * b[3] + a[1] * b[2] - a[2] * b[1],
        a[3] * b[1] - a[0] * b[2] + a[1] * b[3] + a[2] * b[0],
        a[3] * b[2] + a[0] * b[1] - a[1] * b[0] + a[2] * b[3],
        a[3] * b[3] - a[0] * b[0] - a[1] * b[1] - a[2] * b[2],
    ])
}

#[inline]
fn quat_axis_angle(axis: [f32; 3], angle_rad: f32) -> [f32; 4] {
    let (u, l) = norm3(axis);
    if l == 0.0 {
        return [0.0, 0.0, 0.0, 1.0];
    }
    let (s, c) = (angle_rad * 0.5).sin_cos();
    quat_norm([u[0] * s, u[1] * s, u[2] * s, c])
}

#[inline]
fn quat_scale_angle(q: [f32; 4], scale: f32) -> [f32; 4] {
    let qn = quat_norm(q);
    let (x, y, z, w) = if qn[3] < 0.0 {
        (-qn[0], -qn[1], -qn[2], -qn[3])
    } else {
        (qn[0], qn[1], qn[2], qn[3])
    };
    let sin_half = (x * x + y * y + z * z).sqrt();
    if sin_half < 1e-6 {
        return [0.0, 0.0, 0.0, 1.0];
    }
    let half_ang = sin_half.atan2(w) * scale;
    let (s, c) = half_ang.sin_cos();
    let k = s / sin_half;
    quat_norm([x * k, y * k, z * k, c])
}

#[inline]
fn rotate_vec_by_quat(v: [f32; 3], q: [f32; 4]) -> [f32; 3] {
    let [qx, qy, qz, qw] = q;
    let [vx, vy, vz] = v;
    let tx = 2.0 * (qy * vz - qz * vy);
    let ty = 2.0 * (qz * vx - qx * vz);
    let tz = 2.0 * (qx * vy - qy * vx);
    [
        vx + qw * tx + (qy * tz - qz * ty),
        vy + qw * ty + (qz * tx - qx * tz),
        vz + qw * tz + (qx * ty - qy * tx),
    ]
}

/// Converts a 3x3 proper rotation matrix (row-major `m[row][col]`) to a unit quaternion `[x, y, z, w]`
/// using Shepperd's numerically stable branch selection.
fn mat3_to_quat(m: [[f32; 3]; 3]) -> [f32; 4] {
    let trace = m[0][0] + m[1][1] + m[2][2];
    let q = if trace > 0.0 {
        let s = (trace + 1.0).sqrt() * 2.0;
        [
            (m[2][1] - m[1][2]) / s,
            (m[0][2] - m[2][0]) / s,
            (m[1][0] - m[0][1]) / s,
            0.25 * s,
        ]
    } else if m[0][0] > m[1][1] && m[0][0] > m[2][2] {
        let s = (1.0 + m[0][0] - m[1][1] - m[2][2]).max(1e-6).sqrt() * 2.0;
        [
            0.25 * s,
            (m[0][1] + m[1][0]) / s,
            (m[0][2] + m[2][0]) / s,
            (m[2][1] - m[1][2]) / s,
        ]
    } else if m[1][1] > m[2][2] {
        let s = (1.0 + m[1][1] - m[0][0] - m[2][2]).max(1e-6).sqrt() * 2.0;
        [
            (m[0][1] + m[1][0]) / s,
            0.25 * s,
            (m[1][2] + m[2][1]) / s,
            (m[0][2] - m[2][0]) / s,
        ]
    } else {
        let s = (1.0 + m[2][2] - m[0][0] - m[1][1]).max(1e-6).sqrt() * 2.0;
        [
            (m[0][2] + m[2][0]) / s,
            (m[1][2] + m[2][1]) / s,
            0.25 * s,
            (m[1][0] - m[0][1]) / s,
        ]
    };
    quat_norm(q)
}

/// Shortest-arc unit quaternion `[x, y, z, w]` rotating unit vector `from` onto `to`.
pub fn quat_from_dirs(from: [f32; 3], to: [f32; 3]) -> [f32; 4] {
    let (u, ul) = norm3(from);
    let (v, vl) = norm3(to);
    if ul == 0.0 || vl == 0.0 {
        return [0.0, 0.0, 0.0, 1.0];
    }
    let dot = dot3(u, v).clamp(-1.0, 1.0);
    if dot < -0.9999 {
        let ortho = if u[0].abs() < 0.9 {
            [1.0, 0.0, 0.0]
        } else {
            [0.0, 1.0, 0.0]
        };
        let (axis, _) = norm3(cross3(u, ortho));
        return [axis[0], axis[1], axis[2], 0.0];
    }
    let c = cross3(u, v);
    quat_norm([c[0], c[1], c[2], 1.0 + dot])
}

#[inline]
fn angle_between_dirs(a: [f32; 3], b: [f32; 3]) -> f32 {
    let (ua, la) = norm3(a);
    let (ub, lb) = norm3(b);
    if la == 0.0 || lb == 0.0 {
        return 0.0;
    }
    dot3(ua, ub).clamp(-1.0, 1.0).acos()
}

fn push_bone_msg(msgs: &mut Vec<Vec<u8>>, name: &str, pos: [f32; 3], q: [f32; 4]) {
    msgs.push(encode_osc_message(
        "/VMC/Ext/Bone/Pos",
        &[
            OscArg::Str(name),
            OscArg::Float(pos[0]),
            OscArg::Float(pos[1]),
            OscArg::Float(pos[2]),
            OscArg::Float(q[0]),
            OscArg::Float(q[1]),
            OscArg::Float(q[2]),
            OscArg::Float(q[3]),
        ],
    ));
}

const IDENTITY_QUAT: [f32; 4] = [0.0, 0.0, 0.0, 1.0];

/// Zero-allocation Unity left-handed upper-body & 30-finger local bone rotations shared between
/// VMC OSC output and Kestrel's native Warudo binary UDP stream.
#[derive(Debug, Clone, Copy)]
pub struct UnityUpperRig {
    pub pose_valid: bool,
    pub spine: [f32; 4],
    pub neck: [f32; 4],
    pub left_upper_valid: bool,
    pub left_upper_arm: [f32; 4],
    pub left_lower_valid: bool,
    pub left_lower_arm: [f32; 4],
    pub right_upper_valid: bool,
    pub right_upper_arm: [f32; 4],
    pub right_lower_valid: bool,
    pub right_lower_arm: [f32; 4],
    pub left_hand_valid: bool,
    pub left_hand: [f32; 4],
    pub right_hand_valid: bool,
    pub right_hand: [f32; 4],
    /// 15 left finger local quaternions ordered `Thumb[0..3], Index[3..6], Middle[6..9], Ring[9..12], Little[12..15]`
    /// (`Proximal, Intermediate, Distal` each), matching `UnityEngine.HumanBodyBones` `24..=38`.
    pub left_fingers: [[f32; 4]; 15],
    /// 15 right finger local quaternions ordered `Thumb[0..3], Index[3..6], Middle[6..9], Ring[9..12], Little[12..15]`,
    /// matching `UnityEngine.HumanBodyBones` `39..=53`.
    pub right_fingers: [[f32; 4]; 15],
}

impl Default for UnityUpperRig {
    fn default() -> Self {
        Self {
            pose_valid: false,
            spine: IDENTITY_QUAT,
            neck: IDENTITY_QUAT,
            left_upper_valid: false,
            left_upper_arm: IDENTITY_QUAT,
            left_lower_valid: false,
            left_lower_arm: IDENTITY_QUAT,
            right_upper_valid: false,
            right_upper_arm: IDENTITY_QUAT,
            right_lower_valid: false,
            right_lower_arm: IDENTITY_QUAT,
            left_hand_valid: false,
            left_hand: IDENTITY_QUAT,
            right_hand_valid: false,
            right_hand: IDENTITY_QUAT,
            left_fingers: [IDENTITY_QUAT; 15],
            right_fingers: [IDENTITY_QUAT; 15],
        }
    }
}

fn solve_hand_and_fingers(
    hand_pts: &[[f32; 3]; 21],
    is_left: bool,
    q_lower_world: [f32; 4],
) -> Option<([f32; 4], [[f32; 4]; 15])> {
    let hu: [[f32; 3]; 21] = std::array::from_fn(|i| to_unity_vec3(hand_pts[i]));
    let mid_mcp = [
        0.5 * (hu[9][0] + hu[13][0]),
        0.5 * (hu[9][1] + hu[13][1]),
        0.5 * (hu[9][2] + hu[13][2]),
    ];
    let (e1, palm_len) = norm3(sub3(mid_mcp, hu[0]));
    if palm_len <= 0.02 {
        return None;
    }

    let v_across = sub3(hu[5], hu[17]);
    let proj = dot3(v_across, e1);
    let (e3, _) = norm3([
        v_across[0] - e1[0] * proj,
        v_across[1] - e1[1] * proj,
        v_across[2] - e1[2] * proj,
    ]);
    let e2_raw = if is_left {
        cross3(e3, e1)
    } else {
        cross3(e1, e3)
    };
    let (e2, e2_len) = norm3(e2_raw);

    let q_hand_local = if e2_len > 1e-4 {
        let r1 = if is_left {
            [-1.0f32, 0.0, 0.0]
        } else {
            [1.0f32, 0.0, 0.0]
        };
        let r2 = [0.0f32, -1.0, 0.0];
        let r3 = [0.0f32, 0.0, 1.0];
        // R_world = e1*r1^T + e2*r2^T + e3*r3^T
        let mut m = [[0.0f32; 3]; 3];
        for row in 0..3 {
            for col in 0..3 {
                m[row][col] = e1[row] * r1[col] + e2[row] * r2[col] + e3[row] * r3[col];
            }
        }
        let q_hand_world = mat3_to_quat(m);
        quat_mul(quat_conj(q_lower_world), q_hand_world)
    } else {
        IDENTITY_QUAT
    };

    let mut fingers = [IDENTITY_QUAT; 15];

    // Slots 0..3: Thumb (Proximal, Intermediate, Distal)
    // Compare ThumbProximal against an anatomical open-thumb ray (~40 deg out toward e3)
    // instead of the middle-finger axis e1 so an open flat thumb rests near identity.
    let (thumb_open_dir, _) = norm3([
        e1[0] * 0.76 + e3[0] * 0.65,
        e1[1] * 0.76 + e3[1] * 0.65,
        e1[2] * 0.76 + e3[2] * 0.65,
    ]);
    let (thumb_axis, _) = norm3([if is_left { -0.45 } else { 0.45 }, -0.89, 0.0]);
    let ts0 = sub3(hu[2], hu[1]);
    let ts1 = sub3(hu[3], hu[2]);
    let ts2 = sub3(hu[4], hu[3]);
    let t_angles = [
        ((angle_between_dirs(thumb_open_dir, ts0) - 0.08).max(0.0) * 1.25).clamp(0.0, 1.15),
        ((angle_between_dirs(ts0, ts1) - 0.05).max(0.0) * 1.25).clamp(0.0, 1.25),
        ((angle_between_dirs(ts1, ts2) - 0.05).max(0.0) * 1.25).clamp(0.0, 1.15),
    ];
    for (k, &theta) in t_angles.iter().enumerate() {
        fingers[k] = quat_axis_angle(thumb_axis, theta);
    }

    // Slots 3..15: Index, Middle, Ring, Little (Proximal, Intermediate, Distal each)
    let curl_axis = if is_left {
        [0.0f32, 0.0, 1.0]
    } else {
        [0.0f32, 0.0, -1.0]
    };
    let limits = [1.55f32, 1.65, 1.45];
    let finger_ids: [[usize; 4]; 4] = [
        [5, 6, 7, 8],
        [9, 10, 11, 12],
        [13, 14, 15, 16],
        [17, 18, 19, 20],
    ];
    for (fi, ids) in finger_ids.iter().enumerate() {
        let s0 = sub3(hu[ids[1]], hu[ids[0]]);
        let s1 = sub3(hu[ids[2]], hu[ids[1]]);
        let s2 = sub3(hu[ids[3]], hu[ids[2]]);
        let angles = [
            ((angle_between_dirs(e1, s0) - 0.10).max(0.0) * 1.15).clamp(0.0, limits[0]),
            ((angle_between_dirs(s0, s1) - 0.04).max(0.0) * 1.12).clamp(0.0, limits[1]),
            ((angle_between_dirs(s1, s2) - 0.04).max(0.0) * 1.12).clamp(0.0, limits[2]),
        ];
        let base = 3 + fi * 3;
        for (k, &theta) in angles.iter().enumerate() {
            fingers[base + k] = quat_axis_angle(curl_axis, theta);
        }
    }

    Some((q_hand_local, fingers))
}

/// Solves Unity left-handed parent-relative rotations for Spine, Neck, arms, palms, and 30 fingers.
pub fn solve_unity_upper_rig(frame: &KestrelFrame) -> UnityUpperRig {
    let mut rig = UnityUpperRig::default();
    let mut q_left_lower_world = IDENTITY_QUAT;
    let mut q_right_lower_world = IDENTITY_QUAT;

    if (frame.flags & KESTREL_FLAG_POSE_VALID) != 0 {
        rig.pose_valid = true;
        let p = &frame.pose_upper;
        let spine_u = to_unity_vec3(p[10]);
        let neck_u = to_unity_vec3(p[9]);
        let torso_dir = sub3(neck_u, spine_u);
        let (_, torso_len) = norm3(torso_dir);
        let q_spine = if torso_len > 0.05 {
            quat_scale_angle(quat_from_dirs([0.0, 1.0, 0.0], torso_dir), 0.45)
        } else {
            IDENTITY_QUAT
        };
        rig.spine = q_spine;
        rig.neck = IDENTITY_QUAT;

        let q_spine_inv = quat_conj(q_spine);
        for (is_left, sh_i, el_i, wr_i) in [(true, 1usize, 3usize, 5usize), (false, 2, 4, 6)] {
            let rest_dir_u = if is_left {
                [-1.0f32, 0.0, 0.0]
            } else {
                [1.0f32, 0.0, 0.0]
            };
            let sh_u = to_unity_vec3(p[sh_i]);
            let el_u = to_unity_vec3(p[el_i]);
            let wr_u = to_unity_vec3(p[wr_i]);

            let upper_vec = sub3(el_u, sh_u);
            let (_, upper_len) = norm3(upper_vec);
            let q_upper_local = if upper_len > 0.04 {
                let upper_in_spine = rotate_vec_by_quat(upper_vec, q_spine_inv);
                quat_from_dirs(rest_dir_u, upper_in_spine)
            } else {
                IDENTITY_QUAT
            };
            let q_upper_world = quat_mul(q_spine, q_upper_local);

            let fore_vec = sub3(wr_u, el_u);
            let (_, fore_len) = norm3(fore_vec);
            let q_lower_local = if fore_len > 0.04 {
                let fore_in_upper = rotate_vec_by_quat(fore_vec, quat_conj(q_upper_world));
                quat_from_dirs(rest_dir_u, fore_in_upper)
            } else {
                IDENTITY_QUAT
            };
            let q_lower_world = quat_mul(q_upper_world, q_lower_local);

            if is_left {
                rig.left_upper_valid = upper_len > 0.04;
                rig.left_upper_arm = q_upper_local;
                rig.left_lower_valid = fore_len > 0.04;
                rig.left_lower_arm = q_lower_local;
                q_left_lower_world = q_lower_world;
            } else {
                rig.right_upper_valid = upper_len > 0.04;
                rig.right_upper_arm = q_upper_local;
                rig.right_lower_valid = fore_len > 0.04;
                rig.right_lower_arm = q_lower_local;
                q_right_lower_world = q_lower_world;
            }
        }
    }

    if (frame.flags & KESTREL_FLAG_LEFT_HAND_VALID) != 0 {
        if let Some((q_hand, fingers)) =
            solve_hand_and_fingers(&frame.left_hand, true, q_left_lower_world)
        {
            rig.left_hand_valid = true;
            rig.left_hand = q_hand;
            rig.left_fingers = fingers;
        }
    }
    if (frame.flags & KESTREL_FLAG_RIGHT_HAND_VALID) != 0 {
        if let Some((q_hand, fingers)) =
            solve_hand_and_fingers(&frame.right_hand, false, q_right_lower_world)
        {
            rig.right_hand_valid = true;
            rig.right_hand = q_hand;
            rig.right_fingers = fingers;
        }
    }

    rig
}

fn push_hand_messages(
    msgs: &mut Vec<Vec<u8>>,
    is_left: bool,
    q_hand: [f32; 4],
    fingers: &[[f32; 4]; 15],
) {
    push_bone_msg(
        msgs,
        if is_left { "LeftHand" } else { "RightHand" },
        [0.0, 0.0, 0.0],
        q_hand,
    );
    let prefixes = if is_left {
        [
            "LeftThumb",
            "LeftIndex",
            "LeftMiddle",
            "LeftRing",
            "LeftLittle",
        ]
    } else {
        [
            "RightThumb",
            "RightIndex",
            "RightMiddle",
            "RightRing",
            "RightLittle",
        ]
    };
    let suffixes = ["Proximal", "Intermediate", "Distal"];
    for (fi, prefix) in prefixes.iter().enumerate() {
        let base = fi * 3;
        for (k, suffix) in suffixes.iter().enumerate() {
            let bname = format!("{prefix}{suffix}");
            push_bone_msg(msgs, &bname, [0.0, 0.0, 0.0], fingers[base + k]);
        }
    }
}

/// Encodes a complete VMC protocol OSC bundle containing root/head/bone transforms & blendshapes.
pub fn encode_vmc_bundle(frame: &KestrelFrame, mode: VmcBlendMode) -> Vec<u8> {
    let mut msgs: Vec<Vec<u8>> = Vec::with_capacity(110);

    // /VMC/Ext/Root/Pos
    push_bone_msg(&mut msgs, "root", [0.0, 0.0, 0.0], IDENTITY_QUAT);

    // /VMC/Ext/Bone/Pos (Head)
    push_bone_msg(&mut msgs, "Head", frame.head_pos, frame.head_quat);

    let rig = solve_unity_upper_rig(frame);
    if rig.pose_valid {
        // Zero local positions on all child bones so avatar skeletons never stretch or dislocate.
        push_bone_msg(&mut msgs, "Spine", [0.0, 0.0, 0.0], rig.spine);
        push_bone_msg(&mut msgs, "Neck", [0.0, 0.0, 0.0], rig.neck);
        if rig.left_upper_valid {
            push_bone_msg(
                &mut msgs,
                "LeftUpperArm",
                [0.0, 0.0, 0.0],
                rig.left_upper_arm,
            );
        }
        if rig.left_lower_valid {
            push_bone_msg(
                &mut msgs,
                "LeftLowerArm",
                [0.0, 0.0, 0.0],
                rig.left_lower_arm,
            );
        }
        if rig.right_upper_valid {
            push_bone_msg(
                &mut msgs,
                "RightUpperArm",
                [0.0, 0.0, 0.0],
                rig.right_upper_arm,
            );
        }
        if rig.right_lower_valid {
            push_bone_msg(
                &mut msgs,
                "RightLowerArm",
                [0.0, 0.0, 0.0],
                rig.right_lower_arm,
            );
        }
    }

    if rig.left_hand_valid {
        push_hand_messages(&mut msgs, true, rig.left_hand, &rig.left_fingers);
    }
    if rig.right_hand_valid {
        push_hand_messages(&mut msgs, false, rig.right_hand, &rig.right_fingers);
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
