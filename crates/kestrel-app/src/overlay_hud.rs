//! PlexusOS Tactical Landmark Mesh Overlay & 3D Parametric Wireframe Head Rig.
//! Renders pixel-locked 478-point MediaPipe facial contours, tessellation wireframe, binocular
//! iris reticles, 21-point hand skeletons, and a sleek 3D perspective-projected wireframe rig.

use crate::ui_d2d::{
    rgba, D2dUi, RectF, COL_ACCENT, COL_AMBER, COL_EMERALD, COL_HI, COL_LO, COL_VIOLET_TEXT,
};
use kestrel_inference::VisualOverlay;
use kestrel_proto::{
    math::rotate_vec_by_quat, ArKitBlendshape as A, KestrelFrame, KESTREL_FLAG_BLINK_LOCKED,
    KESTREL_FLAG_FACE_VALID, KESTREL_FLAG_FROZEN, KESTREL_FLAG_LEFT_HAND_VALID,
    KESTREL_FLAG_RIGHT_HAND_VALID,
};
use std::f32::consts::PI;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverlayMode {
    Mesh = 0,
    Contours = 1,
    Minimal = 2,
    Off = 3,
}

impl OverlayMode {
    pub fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Contours,
            2 => Self::Minimal,
            3 => Self::Off,
            _ => Self::Mesh,
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Mesh => Self::Contours,
            Self::Contours => Self::Minimal,
            Self::Minimal => Self::Off,
            Self::Off => Self::Mesh,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Mesh => "HUD: Mesh",
            Self::Contours => "HUD: Contours",
            Self::Minimal => "HUD: Minimal",
            Self::Off => "HUD: Off",
        }
    }
}

// Canonical MediaPipe Face Mesh contour index rings (478-point topology).
pub const FACE_OVAL: &[u16] = &[
    10, 338, 297, 332, 284, 251, 389, 356, 454, 323, 361, 288, 397, 365, 379, 378, 400, 377, 152,
    148, 176, 149, 150, 136, 172, 58, 132, 93, 234, 127, 162, 21, 54, 103, 67, 109,
];
pub const LIPS_OUTER: &[u16] = &[
    61, 146, 91, 181, 84, 17, 314, 405, 321, 375, 291, 409, 270, 269, 267, 0, 37, 39, 40, 185,
];
pub const LIPS_INNER: &[u16] = &[
    78, 95, 88, 178, 87, 14, 317, 402, 318, 324, 308, 415, 310, 311, 312, 13, 82, 81, 80, 191,
];
pub const RIGHT_EYE: &[u16] = &[
    33, 246, 161, 160, 159, 158, 157, 173, 133, 155, 154, 153, 145, 144, 163, 7,
];
pub const LEFT_EYE: &[u16] = &[
    263, 466, 388, 387, 386, 385, 384, 398, 362, 382, 381, 380, 374, 373, 390, 249,
];
pub const RIGHT_BROW: &[u16] = &[46, 53, 52, 65, 55, 107, 66, 105, 63, 70];
pub const LEFT_BROW: &[u16] = &[276, 283, 282, 295, 285, 336, 296, 334, 293, 300];
pub const NOSE_BRIDGE: &[u16] = &[168, 6, 197, 195, 5, 4, 1];
pub const NOSE_LOWER: &[u16] = &[98, 97, 2, 326, 327];
pub const RIGHT_IRIS_RING: &[u16] = &[469, 470, 471, 472];
pub const LEFT_IRIS_RING: &[u16] = &[474, 475, 476, 477];

// Bilateral structural wireframe edges giving crisp Warudo/scifi face-mesh triangulation.
pub const FACE_TESSELLATION_EDGES: &[(u16, u16)] = &[
    // Forehead grid & center meridian
    (10, 151),
    (151, 9),
    (9, 8),
    (8, 168),
    (109, 108),
    (108, 107),
    (67, 69),
    (69, 66),
    (103, 104),
    (104, 105),
    (54, 68),
    (68, 63),
    (21, 71),
    (71, 70),
    (338, 337),
    (337, 336),
    (297, 299),
    (299, 296),
    (332, 333),
    (333, 334),
    (284, 298),
    (298, 293),
    (251, 301),
    (301, 300),
    // Forehead horizontal ribs
    (109, 10),
    (10, 338),
    (108, 151),
    (151, 337),
    (69, 108),
    (108, 9),
    (9, 337),
    (337, 299),
    (104, 69),
    (299, 333),
    (68, 104),
    (333, 298),
    (71, 68),
    (298, 301),
    // Glabella & orbital-to-brow spokes
    (8, 107),
    (8, 336),
    (107, 55),
    (336, 285),
    (168, 193),
    (168, 417),
    (193, 55),
    (417, 285),
    (55, 173),
    (285, 398),
    (65, 158),
    (295, 385),
    (52, 159),
    (282, 386),
    (53, 160),
    (283, 387),
    (46, 246),
    (276, 466),
    (46, 33),
    (276, 263),
    (70, 162),
    (300, 389),
    (127, 162),
    (356, 389),
    (127, 34),
    (356, 264),
    (34, 33),
    (264, 263),
    // Orbital-to-malar arcs (image-left / anatomical right)
    (133, 128),
    (128, 121),
    (121, 120),
    (120, 119),
    (119, 118),
    (118, 117),
    (117, 116),
    (116, 127),
    (116, 234),
    (155, 128),
    (154, 121),
    (153, 120),
    (145, 119),
    (144, 118),
    (163, 117),
    (33, 116),
    // Orbital-to-malar arcs (image-right / anatomical left)
    (362, 357),
    (357, 350),
    (350, 349),
    (349, 348),
    (348, 347),
    (347, 346),
    (346, 345),
    (345, 356),
    (345, 454),
    (382, 357),
    (381, 350),
    (380, 349),
    (374, 348),
    (373, 347),
    (390, 346),
    (263, 345),
    // Nose bridge & alar wings
    (6, 193),
    (6, 417),
    (197, 196),
    (197, 419),
    (196, 128),
    (419, 357),
    (195, 3),
    (195, 248),
    (3, 121),
    (248, 350),
    (5, 51),
    (5, 281),
    (51, 45),
    (281, 275),
    (4, 45),
    (4, 275),
    (45, 44),
    (275, 274),
    (44, 1),
    (274, 1),
    (44, 98),
    (274, 327),
    (1, 2),
    (2, 164),
    (164, 0),
    (129, 98),
    (358, 327),
    (129, 126),
    (358, 355),
    (126, 120),
    (355, 349),
    // Cheekbone / zygomatic lattice -> jawline
    (234, 93),
    (93, 132),
    (116, 123),
    (123, 147),
    (147, 213),
    (213, 192),
    (192, 135),
    (123, 234),
    (147, 93),
    (213, 132),
    (192, 58),
    (135, 172),
    (118, 50),
    (50, 205),
    (205, 207),
    (207, 192),
    (119, 101),
    (101, 36),
    (36, 205),
    (120, 100),
    (100, 142),
    (142, 129),
    (50, 123),
    (205, 147),
    (207, 213),
    (454, 323),
    (323, 361),
    (345, 352),
    (352, 376),
    (376, 433),
    (433, 416),
    (416, 364),
    (352, 454),
    (376, 323),
    (433, 361),
    (416, 288),
    (364, 397),
    (347, 280),
    (280, 425),
    (425, 427),
    (427, 416),
    (348, 330),
    (330, 266),
    (266, 425),
    (349, 329),
    (329, 371),
    (371, 358),
    (280, 352),
    (425, 376),
    (427, 433),
    // Perioral radial spokes (nose/cheek -> lips -> chin)
    (98, 165),
    (165, 39),
    (97, 167),
    (167, 37),
    (205, 206),
    (206, 61),
    (207, 212),
    (212, 146),
    (192, 210),
    (210, 169),
    (169, 136),
    (135, 169),
    (169, 150),
    (150, 149),
    (149, 176),
    (176, 148),
    (148, 152),
    (61, 43),
    (43, 106),
    (106, 182),
    (182, 83),
    (83, 18),
    (18, 17),
    (17, 199),
    (199, 152),
    (146, 43),
    (91, 106),
    (181, 182),
    (84, 83),
    (199, 175),
    (175, 152),
    (175, 148),
    (199, 176),
    (199, 200),
    (200, 18),
    (327, 391),
    (391, 269),
    (326, 393),
    (393, 267),
    (425, 426),
    (426, 291),
    (427, 432),
    (432, 375),
    (416, 430),
    (430, 394),
    (394, 365),
    (364, 394),
    (394, 379),
    (379, 378),
    (378, 400),
    (400, 377),
    (377, 152),
    (291, 273),
    (273, 335),
    (335, 406),
    (406, 313),
    (313, 18),
    (375, 273),
    (321, 335),
    (405, 406),
    (314, 313),
    (175, 377),
    (199, 400),
];

pub const HAND_CHAINS: [&[usize]; 6] = [
    &[0, 1, 2, 3, 4],
    &[0, 5, 6, 7, 8],
    &[0, 9, 10, 11, 12],
    &[0, 13, 14, 15, 16],
    &[0, 17, 18, 19, 20],
    &[5, 9, 13, 17],
];

pub const POSE_CHAINS: &[(usize, usize)] = &[
    (1, 2),  // shoulders
    (1, 3),  // left upper arm
    (3, 5),  // left forearm
    (2, 4),  // right upper arm
    (4, 6),  // right forearm
    (1, 7),  // left torso
    (2, 8),  // right torso
    (7, 8),  // hips
    (9, 10), // neck to spine
    (0, 9),  // nose to neck
];

fn gather_ring(
    pts: &[[f32; 2]],
    ids: &[u16],
    map: &impl Fn([f32; 2]) -> (f32, f32),
) -> Vec<(f32, f32)> {
    ids.iter()
        .filter_map(|&i| pts.get(i as usize).copied().map(map))
        .collect()
}

fn draw_roi_brackets(
    d2d: &D2dUi,
    cx: f32,
    cy: f32,
    hw: f32,
    hh: f32,
    angle: f32,
    col: windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F,
) {
    let (sa, ca) = angle.sin_cos();
    let xf = |x: f32, y: f32| (cx + x * ca - y * sa, cy + x * sa + y * ca);
    let arm = (hw.min(hh) * 0.24).clamp(10.0, 26.0);
    let segs = [
        // Top-left
        (xf(-hw, -hh), xf(-hw + arm, -hh)),
        (xf(-hw, -hh), xf(-hw, -hh + arm)),
        // Top-right
        (xf(hw, -hh), xf(hw - arm, -hh)),
        (xf(hw, -hh), xf(hw, -hh + arm)),
        // Bottom-left
        (xf(-hw, hh), xf(-hw + arm, hh)),
        (xf(-hw, hh), xf(-hw, hh - arm)),
        // Bottom-right
        (xf(hw, hh), xf(hw - arm, hh)),
        (xf(hw, hh), xf(hw, hh - arm)),
    ];
    d2d.draw_segments(&segs, col, 1.6);
}

fn draw_xyz_gizmo(d2d: &D2dUi, cx: f32, cy: f32, len: f32, quat: [f32; 4]) {
    let r = |v: [f32; 3]| rotate_vec_by_quat(v, quat);
    let proj = |v: [f32; 3]| (cx + v[0] * len, cy - v[1] * len);
    d2d.fill_and_stroke_round_rect(
        RectF::new(
            cx - len - 12.0,
            cy - len - 12.0,
            cx + len + 12.0,
            cy + len + 12.0,
        ),
        8.0,
        rgba(0x0B, 0x0C, 0x0E, 0.72),
        rgba(255, 255, 255, 0.08),
    );
    let o = (cx, cy);
    d2d.draw_line(
        o,
        proj(r([1.0, 0.0, 0.0])),
        rgba(0xF0, 0x56, 0x6B, 0.92),
        1.8,
    );
    d2d.draw_line(
        o,
        proj(r([0.0, 1.0, 0.0])),
        rgba(0x34, 0xD3, 0x99, 0.92),
        1.8,
    );
    d2d.draw_line(
        o,
        proj(r([0.0, 0.0, 1.0])),
        rgba(0x3C, 0xA0, 0xFF, 0.95),
        2.0,
    );
    d2d.fill_circle(cx, cy, 2.2, COL_HI);
}

#[inline]
fn map_norm_pt(cam_rect: RectF, p: [f32; 2], mirror_x: bool) -> (f32, f32) {
    let u = if mirror_x { 1.0 - p[0] } else { p[0] };
    (
        cam_rect.left + u * cam_rect.width(),
        cam_rect.top + p[1] * cam_rect.height(),
    )
}

/// Returns `true` only when a normalized 2D HUD landmark point is finite and inside `[0, 1]`.
#[inline]
pub fn is_valid_hud_norm_pt(p: [f32; 2]) -> bool {
    p[0].is_finite()
        && p[1].is_finite()
        && (0.0..=1.0).contains(&p[0])
        && (0.0..=1.0).contains(&p[1])
}

/// Live ear-side open-palm guide state rendered over the camera feed during Hand Calibration.
#[derive(Debug, Clone, Copy)]
pub struct HandCalHudGuide {
    pub recording: bool,
    pub ready: bool,
    pub ready_on_screen_right: bool,
    pub progress: f32,
}

#[allow(clippy::too_many_arguments)]
fn draw_open_palm_silhouette(
    d2d: &D2dUi,
    cx: f32,
    cy: f32,
    palm_w: f32,
    palm_h: f32,
    thumb_on_right: bool,
    col: windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F,
    stroke_w: f32,
) {
    let dir = if thumb_on_right { 1.0f32 } else { -1.0f32 };
    let hw = palm_w * 0.5;
    let hh = palm_h * 0.5;
    let wrist_y = cy + hh * 0.90;
    let knuckle_y = cy - hh * 0.12;
    let palm_box = [
        (cx - hw * 0.58, wrist_y),
        (cx - hw * 0.66, knuckle_y + hh * 0.10),
        (cx - hw * 0.52, knuckle_y),
        (cx + hw * 0.52, knuckle_y),
        (cx + hw * 0.66, knuckle_y + hh * 0.10),
        (cx + hw * 0.58, wrist_y),
    ];
    d2d.draw_polyline(&palm_box, true, col, stroke_w);

    // 4 upright finger outlines (Index, Middle, Ring, Little) + thumb
    let fingers: [(f32, f32, f32); 4] = [
        (-dir * hw * 0.42, -dir * hw * 0.46, hh * 0.86),
        (-dir * hw * 0.14, -dir * hw * 0.16, hh * 1.02),
        (dir * hw * 0.14, dir * hw * 0.17, hh * 0.94),
        (dir * hw * 0.42, dir * hw * 0.48, hh * 0.72),
    ];
    let mut segs = Vec::with_capacity(6);
    for (bx, tx, fh) in fingers {
        segs.push(((cx + bx, knuckle_y), (cx + tx, knuckle_y - fh)));
    }
    segs.push((
        (cx + dir * hw * 0.56, wrist_y - hh * 0.34),
        (cx + dir * hw * 1.05, knuckle_y + hh * 0.08),
    ));
    d2d.draw_segments(&segs, col, stroke_w);
    for (_, tx, fh) in fingers {
        d2d.fill_circle(cx + tx, knuckle_y - fh, 2.2, col);
    }
    d2d.fill_circle(cx + dir * hw * 1.05, knuckle_y + hh * 0.08, 2.2, col);
}

fn draw_hand_cal_guides(
    d2d: &D2dUi,
    face_cx: f32,
    face_cy: f32,
    face_w: f32,
    face_h: f32,
    bounds: RectF,
    guide: HandCalHudGuide,
) {
    let box_w = (face_w * 0.76).clamp(68.0, 150.0);
    let box_h = (face_h * 0.86).clamp(88.0, 188.0);
    let offset_x = face_w * 0.96 + box_w * 0.25;
    for is_right in [false, true] {
        let sign = if is_right { 1.0f32 } else { -1.0f32 };
        let gcx = (face_cx + sign * offset_x)
            .clamp(bounds.left + box_w * 0.55, bounds.right - box_w * 0.55);
        let gcy = (face_cy + face_h * 0.04)
            .clamp(bounds.top + box_h * 0.58, bounds.bottom - box_h * 0.82);
        let active = guide.ready && guide.ready_on_screen_right == is_right;
        let col = if active {
            COL_EMERALD
        } else {
            rgba(0x3C, 0xA0, 0xFF, 0.52)
        };
        let fill = if active {
            rgba(0x34, 0xD3, 0x99, if guide.recording { 0.16 } else { 0.10 })
        } else {
            rgba(0x3C, 0xA0, 0xFF, 0.04)
        };
        let r = RectF::new(
            gcx - box_w * 0.5,
            gcy - box_h * 0.5,
            gcx + box_w * 0.5,
            gcy + box_h * 0.5,
        );
        d2d.fill_round_rect(r, 10.0, fill);
        draw_roi_brackets(d2d, gcx, gcy, box_w * 0.5, box_h * 0.5, 0.0, col);
        draw_open_palm_silhouette(
            d2d,
            gcx,
            gcy + box_h * 0.05,
            box_w * 0.62,
            box_h * 0.66,
            !is_right,
            col,
            if active { 2.0 } else { 1.35 },
        );
        if active {
            let lbl = if guide.recording {
                format!("HOLD {:.0}%", guide.progress * 100.0)
            } else {
                "READY".to_string()
            };
            let badge = RectF::new(gcx - 34.0, r.top - 22.0, gcx + 34.0, r.top - 4.0);
            d2d.draw_chip(badge, &lbl, rgba(0x34, 0xD3, 0x99, 0.24), COL_EMERALD);
        }
    }
}

/// Renders pixel-locked 478-point MediaPipe contours, tessellation wireframe, irises, ROI reticle,
/// 21-point hand skeletons, and upper-body pose over the live letterboxed camera rectangle.
#[allow(clippy::too_many_arguments)]
pub fn draw_live_camera_overlay(
    d2d: &D2dUi,
    cam_rect: RectF,
    vp_rect: RectF,
    overlay: &VisualOverlay,
    frame: &KestrelFrame,
    mirror_x: bool,
    mode: OverlayMode,
    hand_guide: Option<HandCalHudGuide>,
) {
    if let Some(guide) = hand_guide {
        let (fcx, fcy, fw, fh) = if overlay.has_face_2d && overlay.roi_size_norm[0] > 0.05 {
            let c = map_norm_pt(cam_rect, overlay.roi_center_norm, mirror_x);
            (
                c.0,
                c.1,
                overlay.roi_size_norm[0] * cam_rect.width(),
                overlay.roi_size_norm[1] * cam_rect.height(),
            )
        } else {
            (
                (cam_rect.left + cam_rect.right) * 0.5,
                cam_rect.top + cam_rect.height() * 0.44,
                cam_rect.width() * 0.22,
                cam_rect.height() * 0.34,
            )
        };
        draw_hand_cal_guides(d2d, fcx, fcy, fw, fh, vp_rect, guide);
    }
    if mode == OverlayMode::Off {
        return;
    }

    let blink_locked = (frame.flags & KESTREL_FLAG_BLINK_LOCKED) != 0;
    let frozen = (frame.flags & KESTREL_FLAG_FROZEN) != 0;
    let map_norm = |p: [f32; 2]| -> (f32, f32) {
        let u = if mirror_x { 1.0 - p[0] } else { p[0] };
        (
            cam_rect.left + u * cam_rect.width(),
            cam_rect.top + p[1] * cam_rect.height(),
        )
    };

    // Upper-body 2D pose skeleton (drawn behind face & hands; skips invalid / off-screen joints).
    if mode != OverlayMode::Minimal && overlay.pose_2d_valid {
        let mut p_segs = Vec::with_capacity(POSE_CHAINS.len());
        for &(a, b) in POSE_CHAINS {
            let pa = overlay.pose_pts_norm[a];
            let pb = overlay.pose_pts_norm[b];
            if is_valid_hud_norm_pt(pa) && is_valid_hud_norm_pt(pb) {
                p_segs.push((map_norm(pa), map_norm(pb)));
            }
        }
        d2d.draw_segments(&p_segs, rgba(0x3C, 0xA0, 0xFF, 0.42), 1.6);
        for &p in &overlay.pose_pts_norm {
            if is_valid_hud_norm_pt(p) {
                let (px, py) = map_norm(p);
                d2d.fill_circle(px, py, 2.4, rgba(0xEC, 0xED, 0xEF, 0.72));
            }
        }
    }

    // Face landmarks & ROI
    if overlay.has_face_2d && overlay.face_pts_norm.len() >= 468 {
        let pts = &overlay.face_pts_norm;
        let roi_c = map_norm(overlay.roi_center_norm);
        let hw = overlay.roi_size_norm[0] * cam_rect.width() * 0.5;
        let hh = overlay.roi_size_norm[1] * cam_rect.height() * 0.5;
        let roi_ang = if mirror_x {
            -overlay.roi_angle_rad
        } else {
            overlay.roi_angle_rad
        };
        let roi_col = if frozen {
            COL_AMBER
        } else {
            rgba(0x3C, 0xA0, 0xFF, 0.72)
        };
        draw_roi_brackets(d2d, roi_c.0, roi_c.1, hw, hh, roi_ang, roi_col);

        if mode == OverlayMode::Mesh {
            let max_seg_sq = (hw.max(hh) * 0.55).powi(2).max(64.0);
            let mut segs = Vec::with_capacity(FACE_TESSELLATION_EDGES.len());
            for &(a, b) in FACE_TESSELLATION_EDGES {
                if let (Some(&pa), Some(&pb)) = (pts.get(a as usize), pts.get(b as usize)) {
                    let p0 = map_norm(pa);
                    let p1 = map_norm(pb);
                    let dx = p0.0 - p1.0;
                    let dy = p0.1 - p1.1;
                    if dx * dx + dy * dy <= max_seg_sq {
                        segs.push((p0, p1));
                    }
                }
            }
            d2d.draw_segments(&segs, rgba(0x3C, 0xA0, 0xFF, 0.22), 0.85);
            let dot_col = rgba(0x3C, 0xA0, 0xFF, 0.28);
            for (idx, &p) in pts.iter().enumerate().take(468) {
                if idx % 2 == 0 {
                    let (px, py) = map_norm(p);
                    d2d.fill_circle(px, py, 0.95, dot_col);
                }
            }
        }

        if mode == OverlayMode::Mesh || mode == OverlayMode::Contours {
            let oval = gather_ring(pts, FACE_OVAL, &map_norm);
            d2d.draw_polyline(&oval, true, rgba(0x3C, 0xA0, 0xFF, 0.75), 1.35);

            let r_brow = gather_ring(pts, RIGHT_BROW, &map_norm);
            let l_brow = gather_ring(pts, LEFT_BROW, &map_norm);
            d2d.draw_polyline(&r_brow, false, rgba(0x3C, 0xA0, 0xFF, 0.88), 1.45);
            d2d.draw_polyline(&l_brow, false, rgba(0x3C, 0xA0, 0xFF, 0.88), 1.45);

            let nb = gather_ring(pts, NOSE_BRIDGE, &map_norm);
            let nl = gather_ring(pts, NOSE_LOWER, &map_norm);
            d2d.draw_polyline(&nb, false, rgba(0x3C, 0xA0, 0xFF, 0.78), 1.25);
            d2d.draw_polyline(&nl, false, rgba(0x3C, 0xA0, 0xFF, 0.65), 1.15);

            let lips_o = gather_ring(pts, LIPS_OUTER, &map_norm);
            let lips_i = gather_ring(pts, LIPS_INNER, &map_norm);
            d2d.draw_polyline(&lips_o, true, rgba(0xEC, 0xED, 0xEF, 0.85), 1.3);
            d2d.draw_polyline(&lips_i, true, rgba(0x3C, 0xA0, 0xFF, 0.80), 1.05);

            let eye_col = if blink_locked {
                COL_AMBER
            } else {
                rgba(0xEC, 0xED, 0xEF, 0.92)
            };
            let re = gather_ring(pts, RIGHT_EYE, &map_norm);
            let le = gather_ring(pts, LEFT_EYE, &map_norm);
            d2d.draw_polyline(&re, true, eye_col, 1.4);
            d2d.draw_polyline(&le, true, eye_col, 1.4);

            // Binocular iris rings + gaze vector ticks (account for mirror_x L/R swap in SignalProcessor).
            if pts.len() >= 478 {
                let gaze_468 = if mirror_x {
                    frame.left_eye_euler_deg
                } else {
                    frame.right_eye_euler_deg
                };
                let gaze_473 = if mirror_x {
                    frame.right_eye_euler_deg
                } else {
                    frame.left_eye_euler_deg
                };
                for (center_idx, ring_ids, gaze) in [
                    (468usize, RIGHT_IRIS_RING, gaze_468),
                    (473usize, LEFT_IRIS_RING, gaze_473),
                ] {
                    let c = map_norm(pts[center_idx]);
                    let ring = gather_ring(pts, ring_ids, &map_norm);
                    let r = ring
                        .iter()
                        .map(|p| ((p.0 - c.0).powi(2) + (p.1 - c.1).powi(2)).sqrt())
                        .sum::<f32>()
                        / ring.len().max(1) as f32;
                    let r_clamped = r.clamp(2.5, 18.0);
                    d2d.stroke_ellipse(c.0, c.1, r_clamped, r_clamped, COL_ACCENT, 1.25);
                    d2d.fill_circle(c.0, c.1, 1.8, COL_HI);
                    let gx = c.0 + (gaze[1] / 28.0).clamp(-1.0, 1.0) * r_clamped * 1.35;
                    let gy = c.1 - (gaze[0] / 22.0).clamp(-1.0, 1.0) * r_clamped * 1.35;
                    d2d.draw_line(c, (gx, gy), rgba(0x34, 0xD3, 0x99, 0.85), 1.35);
                }
            }
        }
    }

    // Pixel-locked 21-point Left/Right Hand skeletons.
    if mode != OverlayMode::Minimal {
        for (valid, hand_pts, col) in [
            (
                overlay.left_hand_2d_valid,
                &overlay.left_hand_pts_norm,
                if mirror_x {
                    COL_VIOLET_TEXT
                } else {
                    COL_ACCENT
                },
            ),
            (
                overlay.right_hand_2d_valid,
                &overlay.right_hand_pts_norm,
                if mirror_x {
                    COL_ACCENT
                } else {
                    COL_VIOLET_TEXT
                },
            ),
        ] {
            if !valid {
                continue;
            }
            let mut segs = Vec::with_capacity(24);
            for chain in HAND_CHAINS {
                for pair in chain.windows(2) {
                    segs.push((map_norm(hand_pts[pair[0]]), map_norm(hand_pts[pair[1]])));
                }
            }
            d2d.draw_segments(&segs, col, 1.75);
            for (i, &p) in hand_pts.iter().enumerate() {
                let (px, py) = map_norm(p);
                let rad = if i == 0 || i == 4 || i == 8 || i == 12 || i == 16 || i == 20 {
                    2.8
                } else {
                    1.9
                };
                d2d.fill_circle(px, py, rad, COL_HI);
            }
        }
    }

    // Tactical 3D XYZ orientation gizmo in bottom-right viewport corner.
    draw_xyz_gizmo(
        d2d,
        vp_rect.right - 44.0,
        vp_rect.bottom - 44.0,
        24.0,
        frame.head_quat,
    );
}

/// Generated parametric 3D wireframe head mesh (vertices + `(a, b, layer_tag)` edges).
pub struct WireframeHead3d {
    pub verts: Vec<[f32; 3]>,
    pub edges: Vec<(usize, usize, u8)>,
}

/// Parametric 3D wireframe head vertex & edge generator (exported for unit tests).
pub fn build_wireframe_head_3d(frame: &KestrelFrame) -> WireframeHead3d {
    // Layer tags: 0 = subtle structural grid, 1 = primary contour, 2 = eye/iris highlight.
    let mut verts: Vec<[f32; 3]> = Vec::with_capacity(110);
    let mut edges: Vec<(usize, usize, u8)> = Vec::with_capacity(220);

    let bl = frame.arkit[A::EyeBlinkLeft.index()].clamp(0.0, 1.0);
    let br = frame.arkit[A::EyeBlinkRight.index()].clamp(0.0, 1.0);
    let jaw = frame.arkit[A::JawOpen.index()].clamp(0.0, 1.0);
    let smile =
        0.5 * (frame.arkit[A::MouthSmileLeft.index()] + frame.arkit[A::MouthSmileRight.index()]);
    let funnel = frame.arkit[A::MouthFunnel.index()].clamp(0.0, 1.0);
    let pucker = frame.arkit[A::MouthPucker.index()].clamp(0.0, 1.0);
    let brow_up = frame.arkit[A::BrowInnerUp.index()].clamp(0.0, 1.0);
    let brow_dn =
        0.5 * (frame.arkit[A::BrowDownLeft.index()] + frame.arkit[A::BrowDownRight.index()]);

    // 1. Cranium + face faceted geodesic rings (5 latitude x 12 longitude).
    let lats: [(f32, f32, f32, f32); 5] = [
        (0.92, 0.56, 0.50, -0.05),               // crown
        (0.56, 0.78, 0.72, 0.08),                // forehead / temples
        (0.16, 0.80, 0.76, 0.14),                // zygomatic / cheekbones
        (-0.34, 0.68, 0.66, 0.05),               // mid-jaw
        (-0.84 - jaw * 0.18, 0.42, 0.44, -0.08), // chin / mandible
    ];
    let lon_n = 12usize;
    for &(y, rx, rz, z_shift) in &lats {
        for j in 0..lon_n {
            let a = (j as f32 / lon_n as f32) * 2.0 * PI;
            // Slightly flatten face front vs rounded occiput
            let (sa, ca) = a.sin_cos();
            let z_face = if ca > 0.0 { rz * 0.96 } else { rz * 1.12 };
            let mut x = sa * rx;
            let mut z = ca * z_face + z_shift;
            if y < -0.25 && ca > 0.25 {
                // Sculpted chin taper
                x *= 0.88;
                z += 0.06;
            }
            verts.push([x, y, z]);
        }
    }
    for r in 0..lats.len() {
        let base = r * lon_n;
        for j in 0..lon_n {
            let nxt = (j + 1) % lon_n;
            edges.push((base + j, base + nxt, 0));
            if r + 1 < lats.len() {
                edges.push((base + j, base + lon_n + j, 0));
                edges.push((base + j, base + lon_n + nxt, 0));
            }
        }
    }

    // Center silhouette meridian & nasal bridge
    let nose_top = verts.len();
    verts.push([0.0, 0.24, 0.88]);
    let nose_mid = verts.len();
    verts.push([0.0, 0.04, 1.04]);
    let nose_tip = verts.len();
    verts.push([0.0, -0.09, 1.12]);
    let nose_sub = verts.len();
    verts.push([0.0, -0.18, 0.94]);
    let nose_l = verts.len();
    verts.push([-0.15, -0.12, 0.92]);
    let nose_r = verts.len();
    verts.push([0.15, -0.12, 0.92]);
    edges.push((nose_top, nose_mid, 1));
    edges.push((nose_mid, nose_tip, 1));
    edges.push((nose_tip, nose_sub, 1));
    edges.push((nose_l, nose_tip, 1));
    edges.push((nose_r, nose_tip, 1));
    edges.push((nose_l, nose_sub, 0));
    edges.push((nose_r, nose_sub, 0));

    // Brow ridges (articulating with BrowInnerUp / BrowDown)
    for sign in [-1.0f32, 1.0f32] {
        let bi = verts.len();
        let in_y = 0.34 + brow_up * 0.09 - brow_dn * 0.08;
        let mid_y = 0.38 + brow_up * 0.05 - brow_dn * 0.04;
        verts.push([sign * 0.14, in_y, 0.85]);
        verts.push([sign * 0.31, mid_y, 0.82]);
        verts.push([sign * 0.48, 0.31, 0.72]);
        edges.push((bi, bi + 1, 1));
        edges.push((bi + 1, bi + 2, 1));
        edges.push((bi, nose_top, 0));
    }

    // Articulating eye sockets & iris vectors
    for (sign, blink, gaze) in [
        (-1.0f32, bl, frame.left_eye_euler_deg),
        (1.0f32, br, frame.right_eye_euler_deg),
    ] {
        let open_h = (0.095 * (1.0 - blink * 0.94)).max(0.008);
        let cx = sign * 0.30;
        let cy = 0.16;
        let cz = 0.84;
        let ei = verts.len();
        verts.push([cx - sign * 0.14, cy, cz - 0.02]); // inner
        verts.push([cx - sign * 0.05, cy + open_h, cz + 0.04]);
        verts.push([cx + sign * 0.06, cy + open_h, cz + 0.03]);
        verts.push([cx + sign * 0.15, cy, cz - 0.04]); // outer
        verts.push([cx + sign * 0.05, cy - open_h * 0.85, cz + 0.02]);
        verts.push([cx - sign * 0.05, cy - open_h * 0.85, cz + 0.03]);
        for k in 0..6 {
            edges.push((ei + k, ei + (k + 1) % 6, 2));
        }
        if blink < 0.72 {
            let gy = (gaze[0] / 25.0).clamp(-1.0, 1.0) * 0.045;
            let gx = (gaze[1] / 28.0).clamp(-1.0, 1.0) * 0.065;
            let ic = verts.len();
            verts.push([cx + gx, cy + gy, cz + 0.05]);
            verts.push([cx + gx * 1.4, cy + gy * 1.4, cz + 0.20]);
            edges.push((ic, ic + 1, 2));
        }
    }

    // Articulating 3D mouth contour (deformed by jaw, smile, funnel, pucker)
    let m_w = (0.28 + smile * 0.10 - (funnel * 0.08 + pucker * 0.12)).max(0.11);
    let m_y_top = -0.34 - funnel * 0.01;
    let m_y_bot = -0.38 - jaw * 0.26 - funnel * 0.04;
    let m_corner_y = -0.35 + smile * 0.085;
    let mi = verts.len();
    verts.push([-m_w, m_corner_y, 0.81]);
    verts.push([-m_w * 0.45, m_y_top + 0.025, 0.88]);
    verts.push([0.0, m_y_top + 0.015, 0.90]);
    verts.push([m_w * 0.45, m_y_top + 0.025, 0.88]);
    verts.push([m_w, m_corner_y, 0.81]);
    verts.push([m_w * 0.48, m_y_bot, 0.85]);
    verts.push([0.0, m_y_bot - 0.02, 0.87]);
    verts.push([-m_w * 0.48, m_y_bot, 0.85]);
    for k in 0..8 {
        edges.push((mi + k, mi + (k + 1) % 8, 1));
    }

    WireframeHead3d { verts, edges }
}

/// Renders the tactical 3D perspective-projected wireframe rig (Demo mode or Preview Off).
pub fn draw_3d_synthetic_rig(
    d2d: &D2dUi,
    vp_rect: RectF,
    frame: &KestrelFrame,
    is_live_missing: bool,
    mode: OverlayMode,
    hand_guide: Option<HandCalHudGuide>,
) {
    let cx = (vp_rect.left + vp_rect.right) * 0.5;
    let cy = (vp_rect.top + vp_rect.bottom) * 0.52;

    // Subtle tactical horizon & perspective grid.
    let grid_col = rgba(0x3C, 0xA0, 0xFF, 0.055);
    let mut g_segs = Vec::with_capacity(24);
    let step = 46.0;
    let mut gx = cx % step + vp_rect.left;
    while gx < vp_rect.right {
        g_segs.push(((gx, vp_rect.top + 8.0), (gx, vp_rect.bottom - 8.0)));
        gx += step;
    }
    let mut gy = cy % step + vp_rect.top;
    while gy < vp_rect.bottom {
        g_segs.push(((vp_rect.left + 8.0, gy), (vp_rect.right - 8.0, gy)));
        gy += step;
    }
    d2d.draw_segments(&g_segs, grid_col, 0.8);
    d2d.draw_line(
        (cx - 14.0, cy),
        (cx + 14.0, cy),
        rgba(0x3C, 0xA0, 0xFF, 0.16),
        1.0,
    );
    d2d.draw_line(
        (cx, cy - 14.0),
        (cx, cy + 14.0),
        rgba(0x3C, 0xA0, 0xFF, 0.16),
        1.0,
    );

    if mode == OverlayMode::Off {
        return;
    }

    let head_valid = (frame.flags & KESTREL_FLAG_FACE_VALID) != 0 && !is_live_missing;
    let frozen = (frame.flags & KESTREL_FLAG_FROZEN) != 0;
    let blink_locked = (frame.flags & KESTREL_FLAG_BLINK_LOCKED) != 0;

    let scale = vp_rect.height().min(vp_rect.width()) * 0.34;
    let cam_dist = 3.4f32;
    let proj = |p: [f32; 3]| -> (f32, f32) {
        let z = (cam_dist - p[2]).max(0.8);
        let f = cam_dist / z;
        (cx + p[0] * scale * f, cy - p[1] * scale * f)
    };

    // Upper-body wireframe anchor frame (behind head).
    if mode != OverlayMode::Minimal {
        let p_base = &frame.pose_upper;
        let pose_valid = (frame.flags & kestrel_proto::KESTREL_FLAG_POSE_VALID) != 0 && head_valid;
        if pose_valid {
            let mut ps = Vec::with_capacity(POSE_CHAINS.len());
            for &(a, b) in POSE_CHAINS {
                let pa = [p_base[a][0] * 2.2, p_base[a][1] * 2.2, p_base[a][2] * 2.2];
                let pb = [p_base[b][0] * 2.2, p_base[b][1] * 2.2, p_base[b][2] * 2.2];
                ps.push((proj(pa), proj(pb)));
            }
            d2d.draw_segments(&ps, rgba(0x3C, 0xA0, 0xFF, 0.28), 1.4);
        }
    }

    let WireframeHead3d {
        verts: raw_verts,
        edges,
    } = build_wireframe_head_3d(frame);
    let offset = [
        frame.head_pos[0] * 3.0,
        frame.head_pos[1] * 3.0 + 0.10,
        frame.head_pos[2] * 2.0,
    ];
    let xform: Vec<[f32; 3]> = raw_verts
        .iter()
        .map(|&v| {
            let r = rotate_vec_by_quat(v, frame.head_quat);
            [r[0] + offset[0], r[1] + offset[1], r[2] + offset[2]]
        })
        .collect();
    let pts2d: Vec<(f32, f32)> = xform.iter().map(|&p| proj(p)).collect();

    let mut back_segs = Vec::new();
    let mut front_segs = Vec::new();
    let mut contour_segs = Vec::new();
    let mut eye_segs = Vec::new();
    for &(a, b, tag) in &edges {
        let za = xform[a][2];
        let zb = xform[b][2];
        match tag {
            2 => eye_segs.push((pts2d[a], pts2d[b])),
            1 => contour_segs.push((pts2d[a], pts2d[b])),
            _ => {
                if 0.5 * (za + zb) < 0.05 {
                    back_segs.push((pts2d[a], pts2d[b]));
                } else {
                    front_segs.push((pts2d[a], pts2d[b]));
                }
            }
        }
    }

    if mode == OverlayMode::Mesh {
        d2d.draw_segments(
            &back_segs,
            if head_valid {
                rgba(0x3C, 0xA0, 0xFF, 0.10)
            } else {
                rgba(0x7C, 0x80, 0x88, 0.10)
            },
            0.8,
        );
        d2d.draw_segments(
            &front_segs,
            if frozen {
                rgba(0xF0, 0xB3, 0x5A, 0.30)
            } else if head_valid {
                rgba(0x3C, 0xA0, 0xFF, 0.34)
            } else {
                rgba(0x7C, 0x80, 0x88, 0.28)
            },
            1.05,
        );
    }

    let c_col = if frozen {
        COL_AMBER
    } else if head_valid {
        rgba(0xEC, 0xED, 0xEF, 0.88)
    } else {
        COL_LO
    };
    let e_col = if blink_locked || frozen {
        COL_AMBER
    } else if head_valid {
        COL_ACCENT
    } else {
        COL_LO
    };
    if mode != OverlayMode::Minimal {
        d2d.draw_segments(&contour_segs, c_col, 1.45);
        d2d.draw_segments(&eye_segs, e_col, 1.75);
    }

    // ROI reticle around projected head
    draw_roi_brackets(
        d2d,
        cx + offset[0] * scale,
        cy - offset[1] * scale,
        scale * 0.92,
        scale * 1.05,
        0.0,
        if frozen {
            COL_AMBER
        } else if head_valid {
            rgba(0x3C, 0xA0, 0xFF, 0.65)
        } else {
            rgba(0x7C, 0x80, 0x88, 0.45)
        },
    );

    // 3D projected 21-point hand skeletons
    if mode != OverlayMode::Minimal && head_valid {
        for (flag, pts, col) in [
            (KESTREL_FLAG_LEFT_HAND_VALID, &frame.left_hand, COL_ACCENT),
            (
                KESTREL_FLAG_RIGHT_HAND_VALID,
                &frame.right_hand,
                COL_VIOLET_TEXT,
            ),
        ] {
            if (frame.flags & flag) == 0 {
                continue;
            }
            let hp = |p: [f32; 3]| proj([p[0] * 3.1, p[1] * 2.5 + 0.12, p[2] * 2.0 + 0.3]);
            let mut segs = Vec::with_capacity(24);
            for chain in HAND_CHAINS {
                for pair in chain.windows(2) {
                    segs.push((hp(pts[pair[0]]), hp(pts[pair[1]])));
                }
            }
            d2d.draw_segments(&segs, col, 1.7);
            for (i, &p) in pts.iter().enumerate() {
                let (px, py) = hp(p);
                d2d.fill_circle(px, py, if i == 0 || i % 4 == 0 { 2.8 } else { 1.8 }, COL_HI);
            }
        }
    }

    // Small status dot on top-left corner of wireframe ROI
    if head_valid && !frozen {
        d2d.fill_circle(
            cx + offset[0] * scale - scale * 0.86,
            cy - offset[1] * scale - scale * 0.99,
            2.5,
            COL_EMERALD,
        );
    }

    if let Some(guide) = hand_guide {
        draw_hand_cal_guides(
            d2d,
            cx,
            cy,
            vp_rect.height().min(vp_rect.width()) * 0.24,
            vp_rect.height().min(vp_rect.width()) * 0.32,
            vp_rect,
            guide,
        );
    }

    draw_xyz_gizmo(
        d2d,
        vp_rect.right - 44.0,
        vp_rect.bottom - 44.0,
        24.0,
        frame.head_quat,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mediapipe_contour_and_tessellation_indices_are_valid() {
        for ring in [
            FACE_OVAL,
            LIPS_OUTER,
            LIPS_INNER,
            RIGHT_EYE,
            LEFT_EYE,
            RIGHT_BROW,
            LEFT_BROW,
            NOSE_BRIDGE,
            NOSE_LOWER,
            RIGHT_IRIS_RING,
            LEFT_IRIS_RING,
        ] {
            assert!(!ring.is_empty());
            for &idx in ring {
                assert!((idx as usize) < 478, "index out of range: {idx}");
            }
        }
        for &(a, b) in FACE_TESSELLATION_EDGES {
            assert!((a as usize) < 478 && (b as usize) < 478);
            assert_ne!(a, b, "degenerate tessellation edge ({a}, {b})");
        }
    }

    #[test]
    fn wireframe_head_3d_produces_finite_geometry() {
        let mut f = KestrelFrame::default();
        f.arkit[A::JawOpen.index()] = 0.65;
        f.arkit[A::EyeBlinkLeft.index()] = 0.85;
        let WireframeHead3d { verts, edges } = build_wireframe_head_3d(&f);
        assert!(verts.len() > 80);
        assert!(edges.len() > 140);
        for v in &verts {
            assert!(v[0].is_finite() && v[1].is_finite() && v[2].is_finite());
        }
        for &(a, b, _) in &edges {
            assert!(a < verts.len() && b < verts.len());
        }
    }

    #[test]
    fn hud_norm_point_validator_rejects_sentinels_and_out_of_bounds() {
        assert!(is_valid_hud_norm_pt([0.0, 0.0]));
        assert!(is_valid_hud_norm_pt([0.5, 0.75]));
        assert!(is_valid_hud_norm_pt([1.0, 1.0]));
        assert!(!is_valid_hud_norm_pt([-1.0, -1.0]));
        assert!(!is_valid_hud_norm_pt([-0.01, 0.5]));
        assert!(!is_valid_hud_norm_pt([0.5, 1.05]));
        assert!(!is_valid_hud_norm_pt([f32::NAN, 0.5]));
        assert!(!is_valid_hud_norm_pt([0.5, f32::INFINITY]));
    }
}
