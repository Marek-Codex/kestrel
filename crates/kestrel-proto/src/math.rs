//! Zero-dependency 3D vector, quaternion, seated upper-body scaffold, and 2-bone IK math
//! shared across Kestrel's signal, inference, networking, and studio overlay crates.

use crate::POSE_UPPER_COUNT;

pub const IDENTITY_QUAT: [f32; 4] = [0.0, 0.0, 0.0, 1.0];

#[inline]
pub fn add3(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

#[inline]
pub fn sub3(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

#[inline]
pub fn avg3(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        0.5 * (a[0] + b[0]),
        0.5 * (a[1] + b[1]),
        0.5 * (a[2] + b[2]),
    ]
}

#[inline]
pub fn lerp3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

#[inline]
pub fn dot3(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

#[inline]
pub fn cross3(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

#[inline]
pub fn len3(v: [f32; 3]) -> f32 {
    dot3(v, v).sqrt()
}

#[inline]
pub fn norm3(v: [f32; 3]) -> ([f32; 3], f32) {
    let len = len3(v);
    if len < 1e-6 {
        ([0.0, 0.0, 0.0], 0.0)
    } else {
        ([v[0] / len, v[1] / len, v[2] / len], len)
    }
}

#[inline]
pub fn norm3_or(v: [f32; 3], fallback: [f32; 3]) -> [f32; 3] {
    let len = len3(v);
    if len < 1e-6 {
        fallback
    } else {
        [v[0] / len, v[1] / len, v[2] / len]
    }
}

#[inline]
pub fn quat_conj(q: [f32; 4]) -> [f32; 4] {
    [-q[0], -q[1], -q[2], q[3]]
}

#[inline]
pub fn quat_norm(q: [f32; 4]) -> [f32; 4] {
    let l = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt();
    if l < 1e-6 {
        IDENTITY_QUAT
    } else {
        [q[0] / l, q[1] / l, q[2] / l, q[3] / l]
    }
}

#[inline]
pub fn quat_mul(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    quat_norm([
        a[3] * b[0] + a[0] * b[3] + a[1] * b[2] - a[2] * b[1],
        a[3] * b[1] - a[0] * b[2] + a[1] * b[3] + a[2] * b[0],
        a[3] * b[2] + a[0] * b[1] - a[1] * b[0] + a[2] * b[3],
        a[3] * b[3] - a[0] * b[0] - a[1] * b[1] - a[2] * b[2],
    ])
}

#[inline]
pub fn quat_axis_angle(axis: [f32; 3], angle_rad: f32) -> [f32; 4] {
    let (u, l) = norm3(axis);
    if l == 0.0 {
        return IDENTITY_QUAT;
    }
    let (s, c) = (angle_rad * 0.5).sin_cos();
    quat_norm([u[0] * s, u[1] * s, u[2] * s, c])
}

#[inline]
pub fn quat_scale_angle(q: [f32; 4], scale: f32) -> [f32; 4] {
    let qn = quat_norm(q);
    let (x, y, z, w) = if qn[3] < 0.0 {
        (-qn[0], -qn[1], -qn[2], -qn[3])
    } else {
        (qn[0], qn[1], qn[2], qn[3])
    };
    let sin_half = (x * x + y * y + z * z).sqrt();
    if sin_half < 1e-6 {
        return IDENTITY_QUAT;
    }
    let half_ang = sin_half.atan2(w) * scale;
    let (s, c) = half_ang.sin_cos();
    let k = s / sin_half;
    quat_norm([x * k, y * k, z * k, c])
}

#[inline]
pub fn rotate_vec_by_quat(v: [f32; 3], q: [f32; 4]) -> [f32; 3] {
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
pub fn mat3_to_quat(m: [[f32; 3]; 3]) -> [f32; 4] {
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
        return IDENTITY_QUAT;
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
pub fn angle_between_dirs(a: [f32; 3], b: [f32; 3]) -> f32 {
    let (ua, la) = norm3(a);
    let (ub, lb) = norm3(b);
    if la == 0.0 || lb == 0.0 {
        return 0.0;
    }
    dot3(ua, ub).clamp(-1.0, 1.0).acos()
}

/// Converts Euler angles `[pitch, yaw, roll]` in degrees (YXZ order) to unit quaternion `[x, y, z, w]`.
pub fn euler_deg_to_quat(euler_deg: [f32; 3]) -> [f32; 4] {
    let d2r = std::f32::consts::PI / 180.0;
    let (sp, cp) = (euler_deg[0] * d2r * 0.5).sin_cos();
    let (sy, cy) = (euler_deg[1] * d2r * 0.5).sin_cos();
    let (sr, cr) = (euler_deg[2] * d2r * 0.5).sin_cos();

    let x = cy * sp * cr + sy * cp * sr;
    let y = sy * cp * cr - cy * sp * sr;
    let z = cy * cp * sr - sy * sp * cr;
    let w = cy * cp * cr + sy * sp * sr;
    let len = (x * x + y * y + z * z + w * w).sqrt().max(1e-6);
    [x / len, y / len, z / len, w / len]
}

/// Converts unit quaternion `[x, y, z, w]` to Euler angles `[pitch, yaw, roll]` in degrees (YXZ order).
pub fn quat_to_euler_deg(q: [f32; 4]) -> [f32; 3] {
    let r2d = 180.0 / std::f32::consts::PI;
    let [x, y, z, w] = q;
    let sinp = (2.0 * (w * x - y * z)).clamp(-1.0, 1.0);
    let pitch = sinp.asin() * r2d;
    let yaw = (2.0 * (w * y + x * z)).atan2(1.0 - 2.0 * (x * x + y * y)) * r2d;
    let roll = (2.0 * (w * z + x * y)).atan2(1.0 - 2.0 * (x * x + z * z)) * r2d;
    [pitch, yaw, roll]
}

/// Returns the natural seated desk armrest elbow pole vector in right-handed camera coordinates
/// (`+X` image-right/anatomical-left, `-Y` down toward chair armrest, `+Z` slightly forward).
#[inline]
pub fn seated_armrest_pole(is_left: bool) -> [f32; 3] {
    [if is_left { 0.06 } else { -0.06 }, -1.0, 0.28]
}

/// Decomposes unit quaternion `q` into `q = quat_mul(q_twist_x, q_swing)` where `q_twist_x`
/// is a pure rotation around `[1.0, 0.0, 0.0]` by signed angle `twist_rad` in `[-PI, PI]`
/// and `q_swing` carries zero axial X-twist.
pub fn decompose_swing_twist_x(q: [f32; 4]) -> (f32, [f32; 4]) {
    let raw = quat_norm(q);
    let qn = if raw[3] < 0.0 {
        [-raw[0], -raw[1], -raw[2], -raw[3]]
    } else {
        raw
    };
    let r = (qn[0] * qn[0] + qn[3] * qn[3]).sqrt();
    if r < 1e-6 {
        return (0.0, qn);
    }
    let q_twist = [qn[0] / r, 0.0, 0.0, qn[3] / r];
    let twist_rad = 2.0 * q_twist[0].atan2(q_twist[3]);
    let q_swing = quat_mul(quat_conj(q_twist), qn);
    (twist_rad, q_swing)
}

/// Clamps the total rotation angle of unit quaternion `q` to at most `max_angle_rad`.
pub fn clamp_quat_angle(q: [f32; 4], max_angle_rad: f32) -> [f32; 4] {
    let raw = quat_norm(q);
    let qn = if raw[3] < 0.0 {
        [-raw[0], -raw[1], -raw[2], -raw[3]]
    } else {
        raw
    };
    let sin_half = (qn[0] * qn[0] + qn[1] * qn[1] + qn[2] * qn[2]).sqrt();
    let angle = 2.0 * sin_half.atan2(qn[3]);
    if angle > max_angle_rad && sin_half > 1e-6 {
        let half_clamped = max_angle_rad * 0.5;
        let (s, c) = half_clamped.sin_cos();
        let k = s / sin_half;
        quat_norm([qn[0] * k, qn[1] * k, qn[2] * k, c])
    } else {
        qn
    }
}

/// Analytical 2-bone elbow IK solver in right-handed camera coordinates (`+X` right, `+Y` up, `+Z` viewer).
pub fn solve_two_bone_ik(
    shoulder: [f32; 3],
    wrist: [f32; 3],
    upper_len: f32,
    fore_len: f32,
    pole_dir: [f32; 3],
) -> [f32; 3] {
    let l1 = upper_len.max(0.05);
    let l2 = fore_len.max(0.05);
    let to_w = sub3(wrist, shoulder);
    let raw_d = len3(to_w);
    let min_d = (l1 - l2).abs().max(0.06);
    let max_d = (l1 + l2) * 0.995;
    let d = raw_d.clamp(min_d, max_d);
    let dir = norm3_or(to_w, [0.0, -1.0, 0.0]);

    let cos_a = ((l1 * l1 + d * d - l2 * l2) / (2.0 * l1 * d)).clamp(-1.0, 1.0);
    let sin_a = (1.0 - cos_a * cos_a).max(0.0).sqrt();

    let proj = dot3(pole_dir, dir);
    let raw_perp = [
        pole_dir[0] - dir[0] * proj,
        pole_dir[1] - dir[1] * proj,
        pole_dir[2] - dir[2] * proj,
    ];
    let pole_perp = if len3(raw_perp) > 1e-4 {
        norm3_or(raw_perp, [0.0, -1.0, 0.0])
    } else {
        // Fallback perpendicular axis when wrist aligns nearly collinearly with pole_dir.
        let alt = if dir[1].abs() < 0.9 {
            [0.0, -1.0, 0.0]
        } else {
            [1.0, 0.0, 0.0]
        };
        let ap = dot3(alt, dir);
        norm3_or(
            [
                alt[0] - dir[0] * ap,
                alt[1] - dir[1] * ap,
                alt[2] - dir[2] * ap,
            ],
            [0.0, 0.0, -1.0],
        )
    };

    [
        shoulder[0] + dir[0] * (l1 * cos_a) + pole_perp[0] * (l1 * sin_a),
        shoulder[1] + dir[1] * (l1 * cos_a) + pole_perp[1] * (l1 * sin_a),
        shoulder[2] + dir[2] * (l1 * cos_a) + pole_perp[2] * (l1 * sin_a),
    ]
}

/// Builds a calm, head-anchored seated upper-body scaffold `[head, L/R sh, L/R el, L/R wr, L/R hip, neck, spine]`.
/// Derives gentle shoulder roll/yaw and spine lean from head motion with zero neural pose jitter.
pub fn build_seated_upper_scaffold(
    head_pos: [f32; 3],
    head_euler_deg: [f32; 3],
) -> [[f32; 3]; POSE_UPPER_COUNT] {
    let neck = [head_pos[0], head_pos[1] - 0.19, head_pos[2] - 0.03];
    let roll_rad = (head_euler_deg[2] * 0.18).to_radians().clamp(-0.14, 0.14);
    let yaw_rad = (head_euler_deg[1] * 0.16).to_radians().clamp(-0.16, 0.16);
    let sh_half = 0.17f32;
    let dx_sh = sh_half * roll_rad.cos() * yaw_rad.cos();
    let dy_roll = sh_half * roll_rad.sin();
    let dz_yaw = sh_half * yaw_rad.sin();

    let l_sh = [
        neck[0] + dx_sh,
        neck[1] - 0.03 + dy_roll,
        neck[2] - 0.01 - dz_yaw,
    ];
    let r_sh = [
        neck[0] - dx_sh,
        neck[1] - 0.03 - dy_roll,
        neck[2] - 0.01 + dz_yaw,
    ];

    let base_x = head_pos[0] * 0.45 + dy_roll * 0.25;
    let base_y = neck[1] - 0.44;
    let base_z = head_pos[2] * 0.45 - 0.04;
    let spine = avg3(neck, [base_x, base_y, base_z]);
    let l_hip = [base_x + 0.12, base_y, base_z];
    let r_hip = [base_x - 0.12, base_y, base_z];

    let l_el = [l_sh[0] + 0.06, l_sh[1] - 0.26, l_sh[2] + 0.03];
    let r_el = [r_sh[0] - 0.06, r_sh[1] - 0.26, r_sh[2] + 0.03];
    let l_wr = [l_el[0] - 0.03, l_el[1] - 0.18, l_el[2] + 0.12];
    let r_wr = [r_el[0] + 0.03, r_el[1] - 0.18, r_el[2] + 0.12];

    [
        head_pos, l_sh, r_sh, l_el, r_el, l_wr, r_wr, l_hip, r_hip, neck, spine,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_bone_ik_preserves_link_lengths_and_handles_collinear_pole() {
        let shoulder = [0.17f32, -0.04, -0.04];
        let forehead_wrist = [0.08f32, 0.24, 0.09];
        let l1 = 0.27f32;
        let l2 = 0.25f32;
        let elbow = solve_two_bone_ik(shoulder, forehead_wrist, l1, l2, [0.35, -1.0, -0.18]);

        let d_upper = len3(sub3(elbow, shoulder));
        let d_fore = len3(sub3(forehead_wrist, elbow));
        assert!(
            (d_upper - l1).abs() < 1e-4,
            "upper arm len {d_upper} != {l1}"
        );
        assert!((d_fore - l2).abs() < 1e-4, "forearm len {d_fore} != {l2}");
        assert!(elbow[1] < shoulder[1] + 0.20);

        // Collinear wrist == pole direction must stay finite and maintain bone lengths.
        let straight_down = [shoulder[0], shoulder[1] - 0.35, shoulder[2]];
        let col_el = solve_two_bone_ik(shoulder, straight_down, l1, l2, [0.0, -1.0, 0.0]);
        assert!(col_el.iter().all(|v| v.is_finite()));
        assert!((len3(sub3(col_el, shoulder)) - l1).abs() < 1e-4);
        assert!((len3(sub3(straight_down, col_el)) - l2).abs() < 1e-4);
    }

    #[test]
    fn mat3_to_quat_and_quat_from_dirs_are_consistent() {
        let q = quat_from_dirs([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let r = rotate_vec_by_quat([1.0, 0.0, 0.0], q);
        assert!(r[0].abs() < 1e-4 && (r[1] - 1.0).abs() < 1e-4 && r[2].abs() < 1e-4);

        // 180-deg anti-parallel rotation must stay unit length and finite.
        let q180 = quat_from_dirs([1.0, 0.0, 0.0], [-1.0, 0.0, 0.0]);
        let r180 = rotate_vec_by_quat([1.0, 0.0, 0.0], q180);
        assert!((r180[0] + 1.0).abs() < 1e-4 && r180[1].abs() < 1e-4);

        // 90-deg rotation matrix around Z.
        let m = [[0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]];
        let qm = mat3_to_quat(m);
        let rm = rotate_vec_by_quat([1.0, 0.0, 0.0], qm);
        assert!(rm[0].abs() < 1e-4 && (rm[1] - 1.0).abs() < 1e-4 && rm[2].abs() < 1e-4);
    }

    #[test]
    fn seated_upper_scaffold_tracks_head_roll_and_yaw_gently() {
        let neutral = build_seated_upper_scaffold([0.0, 0.2, 0.0], [0.0, 0.0, 0.0]);
        assert!((neutral[1][1] - neutral[2][1]).abs() < 1e-5);
        assert!((neutral[1][2] - neutral[2][2]).abs() < 1e-5);
        assert!(neutral[1][0] > neutral[2][0]);

        let tilted = build_seated_upper_scaffold([0.05, 0.2, 0.0], [0.0, 25.0, 20.0]);
        assert!(
            tilted[1][1] > tilted[2][1],
            "head roll should gently lift left shoulder"
        );
        assert!(
            tilted[1][2] < tilted[2][2],
            "head yaw should gently rotate shoulders"
        );
        assert!(
            tilted[10][0] > 0.0 && tilted[10][0] < 0.05,
            "spine base should lag behind head"
        );
    }

    #[test]
    fn swing_twist_x_reconstructs_original_and_zeroes_swing_x() {
        let cases = [
            quat_mul(
                quat_axis_angle([1.0, 0.0, 0.0], 170.0_f32.to_radians()),
                quat_axis_angle([0.0, 1.0, 0.0], 35.0_f32.to_radians()),
            ),
            quat_mul(
                quat_axis_angle([1.0, 0.0, 0.0], -145.0_f32.to_radians()),
                quat_axis_angle([0.0, 0.0, 1.0], -28.0_f32.to_radians()),
            ),
            quat_mul(
                quat_axis_angle([1.0, 0.0, 0.0], 0.4),
                quat_axis_angle(
                    [
                        0.0,
                        std::f32::consts::FRAC_1_SQRT_2,
                        std::f32::consts::FRAC_1_SQRT_2,
                    ],
                    0.9,
                ),
            ),
        ];
        for q in cases {
            let (twist, swing) = decompose_swing_twist_x(q);
            assert!(swing[0].abs() < 1e-5, "swing X leaked: {}", swing[0]);
            let recon = quat_mul(quat_axis_angle([1.0, 0.0, 0.0], twist), swing);
            let dot = (q[0] * recon[0] + q[1] * recon[1] + q[2] * recon[2] + q[3] * recon[3]).abs();
            assert!(
                dot > 0.9999,
                "reconstruction mismatch: dot={dot}, twist={twist}"
            );
        }
    }

    #[test]
    fn seated_armrest_pole_keeps_raised_ear_hand_elbow_tucked_down() {
        let shoulder = [0.17f32, -0.04, -0.04];
        let ear_wrist = [0.24f32, 0.04, 0.16];
        let elbow = solve_two_bone_ik(shoulder, ear_wrist, 0.27, 0.25, seated_armrest_pole(true));
        assert!(
            elbow[1] < shoulder[1] - 0.14,
            "expected elbow tucked down below shoulder - 0.14, got {} vs {}",
            elbow[1],
            shoulder[1]
        );
        assert!(
            (elbow[0] - shoulder[0]).abs() < 0.08,
            "expected minimal lateral elbow flare, got {}",
            (elbow[0] - shoulder[0]).abs()
        );
    }
}
