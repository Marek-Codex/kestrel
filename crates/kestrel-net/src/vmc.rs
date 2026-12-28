//! Pure-Rust RFC-compliant OSC 1.0 encoder and VMC Protocol sender (port 39539)
//! with hierarchical local arm, hand, and 30-finger VRM bone quaternions.

pub use kestrel_proto::math::quat_from_dirs;
use kestrel_proto::{
    math::{
        angle_between_dirs, clamp_quat_angle, cross3, decompose_swing_twist_x, dot3, mat3_to_quat,
        norm3, quat_axis_angle, quat_conj, quat_mul, quat_norm, quat_scale_angle,
        rotate_vec_by_quat, sub3, IDENTITY_QUAT,
    },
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

/// Tunable rig solving options shared across VMC and native Warudo outputs.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RigSolveOptions {
    pub spine_lean_scale: f32,
    pub finger_curl_gain: f32,
    pub open_mcp_bias_rad: [f32; 5],
}

impl Default for RigSolveOptions {
    fn default() -> Self {
        Self {
            spine_lean_scale: 0.45,
            finger_curl_gain: 1.0,
            open_mcp_bias_rad: [0.0; 5],
        }
    }
}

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
    /// Head-relative left wrist position in Unity left-handed meters for VRIK arm targeting.
    pub left_wrist_head_rel: [f32; 3],
    /// Head-relative right wrist position in Unity left-handed meters for VRIK arm targeting.
    pub right_wrist_head_rel: [f32; 3],
    /// World/character-space Unity quaternion for the left palm (`VRIK` arm target rotation).
    pub left_hand_world: [f32; 4],
    /// World/character-space Unity quaternion for the right palm (`VRIK` arm target rotation).
    pub right_hand_world: [f32; 4],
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
            left_wrist_head_rel: [0.0; 3],
            right_wrist_head_rel: [0.0; 3],
            left_hand_world: IDENTITY_QUAT,
            right_hand_world: IDENTITY_QUAT,
        }
    }
}

/// Computes forearm swing rotation avoiding the 180° roll-flip singularity at sharp elbow bends
/// by smoothly blending into a two-step anterior flexion transport via Unity `+Z` forward.
fn elbow_swing_no_roll_flip(rest_dir_u: [f32; 3], fore_in_upper: [f32; 3]) -> [f32; 4] {
    let (fore_dir, len) = norm3(fore_in_upper);
    if len <= 1e-5 {
        return IDENTITY_QUAT;
    }
    let d = dot3(rest_dir_u, fore_dir).clamp(-1.0, 1.0);
    if d >= -0.10 {
        return quat_from_dirs(rest_dir_u, fore_dir);
    }
    let fwd = [0.0f32, 0.0, 1.0];
    let q_via_fwd = quat_mul(
        quat_from_dirs(fwd, fore_dir),
        quat_from_dirs(rest_dir_u, fwd),
    );
    if d <= -0.35 {
        return q_via_fwd;
    }
    let q_direct = quat_from_dirs(rest_dir_u, fore_dir);
    let t = ((-0.10 - d) / 0.25).clamp(0.0, 1.0);
    let dot_q = q_direct[0] * q_via_fwd[0]
        + q_direct[1] * q_via_fwd[1]
        + q_direct[2] * q_via_fwd[2]
        + q_direct[3] * q_via_fwd[3];
    let s = if dot_q < 0.0 { -1.0 } else { 1.0 };
    quat_norm([
        q_direct[0] * (1.0 - t) + s * q_via_fwd[0] * t,
        q_direct[1] * (1.0 - t) + s * q_via_fwd[1] * t,
        q_direct[2] * (1.0 - t) + s * q_via_fwd[2] * t,
        q_direct[3] * (1.0 - t) + s * q_via_fwd[3] * t,
    ])
}

struct HandSolveOutput {
    lower_twisted: [f32; 4],
    hand_local: [f32; 4],
    hand_world: [f32; 4],
    fingers: [[f32; 4]; 15],
}

fn solve_hand_and_fingers(
    hand_pts: &[[f32; 3]; 21],
    is_left: bool,
    q_upper_world: [f32; 4],
    q_lower_swing: [f32; 4],
    opts: RigSolveOptions,
) -> Option<HandSolveOutput> {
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

    let q_lower_base_world = quat_mul(q_upper_world, q_lower_swing);
    let (q_lower_twisted, q_hand_local, q_hand_world) = if e2_len > 1e-4 {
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
        let q_rel = quat_mul(quat_conj(q_lower_base_world), q_hand_world);
        let (twist_rad, q_swing) = decompose_swing_twist_x(q_rel);
        let twist_clamped = twist_rad.clamp(-2.62, 2.62);
        let q_swing_clamped = clamp_quat_angle(q_swing, 1.25);

        // Share axial pronation/supination: 65% onto LowerArm, 35% onto Hand to avoid 180° wrist pinch.
        let q_fore_twist = quat_axis_angle([1.0, 0.0, 0.0], 0.65 * twist_clamped);
        let q_lower_twisted = quat_mul(q_lower_swing, q_fore_twist);
        let q_wrist_twist = quat_axis_angle([1.0, 0.0, 0.0], 0.35 * twist_clamped);
        let q_hand_local = quat_mul(q_wrist_twist, q_swing_clamped);
        (q_lower_twisted, q_hand_local, q_hand_world)
    } else {
        (q_lower_swing, IDENTITY_QUAT, q_lower_base_world)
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
    // VRM 1.0 humanoid T-pose thumb opposition/flexion pseudovector axes:
    // under sagittal YZ reflection ([+ax, -ay, -az]), Y and Z flip sign between Left & Right
    // while X keeps the same sign so both thumbs fold inward across the palm toward the pinky.
    let (thumb_prox_axis, _) = norm3([
        0.24,
        if is_left { -0.94 } else { 0.94 },
        if is_left { 0.24 } else { -0.24 },
    ]);
    let (thumb_dist_axis, _) = norm3([
        0.14,
        if is_left { -0.97 } else { 0.97 },
        if is_left { 0.18 } else { -0.18 },
    ]);
    let curl_gain = opts.finger_curl_gain.clamp(0.0, 2.0);
    let ts0 = sub3(hu[2], hu[1]);
    let ts1 = sub3(hu[3], hu[2]);
    let ts2 = sub3(hu[4], hu[3]);
    let (ts0_dir, ts0_len) = norm3(ts0);
    let raw_prox = if ts0_len < 0.005 {
        0.0
    } else {
        let wide_abducted = dot3(ts0_dir, e3) > 0.65 && dot3(ts0_dir, e2) < 0.18;
        let tip_across = dot3(sub3(hu[4], hu[5]), e3) / palm_len.max(0.03);
        let tuck_angle = ((0.12 - tip_across).max(0.0) * 0.85).clamp(0.0, 0.95);
        if wide_abducted && tip_across > 0.20 {
            0.0
        } else {
            angle_between_dirs(thumb_open_dir, ts0).max(tuck_angle)
        }
    };
    let thumb_bias = opts.open_mcp_bias_rad[0].clamp(0.0, 0.26);
    let t_angles = [
        (((raw_prox - 0.08 - thumb_bias).max(0.0) * 1.25) * curl_gain).clamp(0.0, 1.15),
        (((angle_between_dirs(ts0, ts1) - 0.05).max(0.0) * 1.25) * curl_gain).clamp(0.0, 1.25),
        (((angle_between_dirs(ts1, ts2) - 0.05).max(0.0) * 1.25) * curl_gain).clamp(0.0, 1.15),
    ];
    fingers[0] = quat_axis_angle(thumb_prox_axis, t_angles[0]);
    fingers[1] = quat_axis_angle(thumb_dist_axis, t_angles[1]);
    fingers[2] = quat_axis_angle(thumb_dist_axis, t_angles[2]);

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
    const NEUTRAL_SPLAY: [f32; 4] = [0.08, 0.02, -0.04, -0.10];
    let splay_axis = if is_left {
        [0.0f32, 1.0, 0.0]
    } else {
        [0.0, -1.0, 0.0]
    };
    for (fi, ids) in finger_ids.iter().enumerate() {
        let s0 = sub3(hu[ids[1]], hu[ids[0]]);
        let s1 = sub3(hu[ids[2]], hu[ids[1]]);
        let s2 = sub3(hu[ids[3]], hu[ids[2]]);
        let (s0_dir, s0_len) = norm3(s0);
        let mcp_bias = opts.open_mcp_bias_rad[fi + 1].clamp(0.0, 0.26);
        let pip_raw = (angle_between_dirs(s0, s1) - 0.04).max(0.0) * 1.12;
        let dip_raw = (angle_between_dirs(s1, s2) - 0.04).max(0.0) * 1.12;
        let dip_coupled = 0.55 * dip_raw + 0.35 * pip_raw;
        let angles = [
            (((angle_between_dirs(e1, s0) - 0.10 - mcp_bias).max(0.0) * 1.15) * curl_gain)
                .clamp(0.0, limits[0]),
            (pip_raw * curl_gain).clamp(0.0, limits[1]),
            (dip_coupled * curl_gain).clamp(0.0, limits[2]),
        ];
        let base = 3 + fi * 3;
        let open_w = 1.0 - (angles[0] / 1.05).clamp(0.0, 1.0);
        let splay_rad = if s0_len > 0.005 {
            ((dot3(s0_dir, e3) - NEUTRAL_SPLAY[fi]) * 0.75 * open_w).clamp(-0.17, 0.17)
        } else {
            0.0
        };
        fingers[base] = quat_mul(
            quat_axis_angle(splay_axis, splay_rad),
            quat_axis_angle(curl_axis, angles[0]),
        );
        fingers[base + 1] = quat_axis_angle(curl_axis, angles[1]);
        fingers[base + 2] = quat_axis_angle(curl_axis, angles[2]);
    }

    Some(HandSolveOutput {
        lower_twisted: q_lower_twisted,
        hand_local: q_hand_local,
        hand_world: q_hand_world,
        fingers,
    })
}

/// Solves Unity left-handed parent-relative rotations for Spine, Neck, arms, palms, and 30 fingers.
pub fn solve_unity_upper_rig(frame: &KestrelFrame) -> UnityUpperRig {
    solve_unity_upper_rig_with_opts(frame, RigSolveOptions::default())
}

/// Solves Unity left-handed parent-relative rotations with tunable torso lean, finger curl,
/// and calibrated open-palm MCP biases.
pub fn solve_unity_upper_rig_with_opts(
    frame: &KestrelFrame,
    opts: RigSolveOptions,
) -> UnityUpperRig {
    let mut rig = UnityUpperRig::default();
    let mut q_left_upper_world = IDENTITY_QUAT;
    let mut q_right_upper_world = IDENTITY_QUAT;
    let mut q_left_lower_swing = IDENTITY_QUAT;
    let mut q_right_lower_swing = IDENTITY_QUAT;

    if (frame.flags & KESTREL_FLAG_POSE_VALID) != 0 {
        rig.pose_valid = true;
        let p = &frame.pose_upper;
        let spine_u = to_unity_vec3(p[10]);
        let neck_u = to_unity_vec3(p[9]);
        let torso_dir = sub3(neck_u, spine_u);
        let (_, torso_len) = norm3(torso_dir);
        let q_spine = if torso_len > 0.05 {
            quat_scale_angle(
                quat_from_dirs([0.0, 1.0, 0.0], torso_dir),
                opts.spine_lean_scale.clamp(0.0, 1.0),
            )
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
                elbow_swing_no_roll_flip(rest_dir_u, fore_in_upper)
            } else {
                IDENTITY_QUAT
            };

            if is_left {
                rig.left_upper_valid = upper_len > 0.04;
                rig.left_upper_arm = q_upper_local;
                rig.left_lower_valid = fore_len > 0.04;
                rig.left_lower_arm = q_lower_local;
                q_left_upper_world = q_upper_world;
                q_left_lower_swing = q_lower_local;
            } else {
                rig.right_upper_valid = upper_len > 0.04;
                rig.right_upper_arm = q_upper_local;
                rig.right_lower_valid = fore_len > 0.04;
                rig.right_lower_arm = q_lower_local;
                q_right_upper_world = q_upper_world;
                q_right_lower_swing = q_lower_local;
            }
        }
    }

    let head_anchor_u = if (frame.flags & KESTREL_FLAG_POSE_VALID) != 0 {
        to_unity_vec3(frame.pose_upper[0])
    } else {
        [-frame.head_pos[0], frame.head_pos[1], frame.head_pos[2]]
    };

    if (frame.flags & KESTREL_FLAG_LEFT_HAND_VALID) != 0 {
        if let Some(out) = solve_hand_and_fingers(
            &frame.left_hand,
            true,
            q_left_upper_world,
            q_left_lower_swing,
            opts,
        ) {
            rig.left_hand_valid = true;
            if rig.left_lower_valid {
                rig.left_lower_arm = out.lower_twisted;
            }
            rig.left_hand = out.hand_local;
            rig.left_hand_world = out.hand_world;
            rig.left_wrist_head_rel = sub3(to_unity_vec3(frame.left_hand[0]), head_anchor_u);
            rig.left_fingers = out.fingers;
        }
    }
    if (frame.flags & KESTREL_FLAG_RIGHT_HAND_VALID) != 0 {
        if let Some(out) = solve_hand_and_fingers(
            &frame.right_hand,
            false,
            q_right_upper_world,
            q_right_lower_swing,
            opts,
        ) {
            rig.right_hand_valid = true;
            if rig.right_lower_valid {
                rig.right_lower_arm = out.lower_twisted;
            }
            rig.right_hand = out.hand_local;
            rig.right_hand_world = out.hand_world;
            rig.right_wrist_head_rel = sub3(to_unity_vec3(frame.right_hand[0]), head_anchor_u);
            rig.right_fingers = out.fingers;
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
    encode_vmc_bundle_with_opts(frame, mode, RigSolveOptions::default())
}

/// Encodes a complete VMC protocol OSC bundle with custom rig options.
pub fn encode_vmc_bundle_with_opts(
    frame: &KestrelFrame,
    mode: VmcBlendMode,
    opts: RigSolveOptions,
) -> Vec<u8> {
    let mut msgs: Vec<Vec<u8>> = Vec::with_capacity(110);

    // /VMC/Ext/Root/Pos
    push_bone_msg(&mut msgs, "root", [0.0, 0.0, 0.0], IDENTITY_QUAT);

    // /VMC/Ext/Bone/Pos (Head) — converted to Unity left-handed coordinates
    let head_pos_u = to_unity_vec3(frame.head_pos);
    let head_quat_u = kestrel_proto::euler_deg_to_quat([
        -frame.head_euler_deg[0],
        -frame.head_euler_deg[1],
        frame.head_euler_deg[2],
    ]);
    push_bone_msg(&mut msgs, "Head", head_pos_u, head_quat_u);

    if (frame.flags & kestrel_proto::KESTREL_FLAG_FACE_VALID) != 0 {
        let eye_l_q = kestrel_proto::euler_deg_to_quat([
            -frame.left_eye_euler_deg[0],
            -frame.left_eye_euler_deg[1],
            0.0,
        ]);
        let eye_r_q = kestrel_proto::euler_deg_to_quat([
            -frame.right_eye_euler_deg[0],
            -frame.right_eye_euler_deg[1],
            0.0,
        ]);
        push_bone_msg(&mut msgs, "LeftEye", [0.0, 0.0, 0.0], eye_l_q);
        push_bone_msg(&mut msgs, "RightEye", [0.0, 0.0, 0.0], eye_r_q);
    }

    let rig = solve_unity_upper_rig_with_opts(frame, opts);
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
    pub opts: RigSolveOptions,
}

impl VmcSender {
    pub fn new(addr: &str, mode: VmcBlendMode) -> Result<Self, String> {
        let target: SocketAddr = addr
            .parse()
            .map_err(|e| format!("Invalid VMC address '{addr}': {e}"))?;
        let sock = UdpSocket::bind("0.0.0.0:0").map_err(|e| format!("UDP bind failed: {e}"))?;
        Ok(Self {
            sock,
            target,
            mode,
            opts: RigSolveOptions {
                spine_lean_scale: 0.15,
                finger_curl_gain: 1.05,
                open_mcp_bias_rad: [0.0; 5],
            },
        })
    }

    pub fn set_rig_options(&mut self, opts: RigSolveOptions) {
        self.opts = opts;
    }

    pub fn send(&self, frame: &KestrelFrame) -> Result<usize, String> {
        let pkt = encode_vmc_bundle_with_opts(frame, self.mode, self.opts);
        self.sock
            .send_to(&pkt, self.target)
            .map_err(|e| format!("VMC send_to failed: {e}"))
    }
}
