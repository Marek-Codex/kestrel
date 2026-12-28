//! Core ABI-stable frame types, blendshape standards, and shared-memory IPC for Kestrel.

pub mod blendshapes;
pub mod ipc;
pub mod math;

pub use blendshapes::{
    map_arkit_to_openxr, map_openxr_to_arkit, swap_arkit_lr, ArKitBlendshape, VrmExpression,
    ARKIT_COUNT, ARKIT_LR_PAIRS, ARKIT_NAMES, OPENXR_COUNT, OPENXR_LR_PAIRS, OPENXR_NAMES,
    VRM_COUNT, VRM_NAMES,
};
pub use ipc::{PollResult, SharedPublisher, SharedSubscriber, DEFAULT_CHANNEL_NAME};
pub use math::{euler_deg_to_quat, quat_to_euler_deg};

pub const KESTREL_PROTO_VERSION: u32 = 1;
pub const KESTREL_MAGIC: u32 = 0x5254_534B; // "KSTR"

pub const KESTREL_FLAG_FACE_VALID: u32 = 1 << 0;
pub const KESTREL_FLAG_LEFT_HAND_VALID: u32 = 1 << 1;
pub const KESTREL_FLAG_RIGHT_HAND_VALID: u32 = 1 << 2;
pub const KESTREL_FLAG_POSE_VALID: u32 = 1 << 3;
pub const KESTREL_FLAG_CALIBRATED: u32 = 1 << 4;
pub const KESTREL_FLAG_BLINK_LOCKED: u32 = 1 << 5;
pub const KESTREL_FLAG_GNM_ENGINE: u32 = 1 << 6;
pub const KESTREL_FLAG_TRACKING_DEGRADED: u32 = 1 << 7;
pub const KESTREL_FLAG_AUDIO_LIPS: u32 = 1 << 8;
pub const KESTREL_FLAG_FROZEN: u32 = 1 << 9;
pub const KESTREL_FLAG_MIRRORED: u32 = 1 << 10;

pub const HAND_LANDMARK_COUNT: usize = 21;
pub const POSE_UPPER_COUNT: usize = 11;

/// ABI-stable flat tracking frame shared across IPC, C ABI, C#, Python, and UDP/OSC senders.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct KestrelFrame {
    pub version: u32,
    pub flags: u32,
    pub frame_number: u64,
    pub timestamp_ns: u64,
    pub confidence: f32,
    pub inference_ms: f32,
    pub fps: f32,
    pub reserved0: u32,
    /// Head position in meters (right-handed: +X right, +Y up, +Z toward viewer).
    pub head_pos: [f32; 3],
    /// Head unit quaternion `[x, y, z, w]`.
    pub head_quat: [f32; 4],
    /// Head Euler angles in degrees `[pitch, yaw, roll]`.
    pub head_euler_deg: [f32; 3],
    /// Left eye gaze angles in degrees `[pitch, yaw]`.
    pub left_eye_euler_deg: [f32; 2],
    /// Right eye gaze angles in degrees `[pitch, yaw]`.
    pub right_eye_euler_deg: [f32; 2],
    /// 52 Apple ARKit / iFacialMocap blendshape weights in `[0, 1]`.
    pub arkit: [f32; ARKIT_COUNT],
    /// 68 OpenXR (`XR_ANDROID_face_tracking`) blendshape weights in `[0, 1]`.
    pub openxr: [f32; OPENXR_COUNT],
    /// 11 standard VRM expression weights (`A,I,U,E,O,Blink_L,Blink_R,Joy,Angry,Sorrow,Fun`).
    pub vrm: [f32; VRM_COUNT],
    /// 21 3D landmarks for the left hand (wrist = 0).
    pub left_hand: [[f32; 3]; HAND_LANDMARK_COUNT],
    /// 21 3D landmarks for the right hand (wrist = 0).
    pub right_hand: [[f32; 3]; HAND_LANDMARK_COUNT],
    /// 11 upper-body pose landmarks (nose, L/R shoulders, L/R elbows, L/R wrists, L/R hips, neck, spine).
    pub pose_upper: [[f32; 3]; POSE_UPPER_COUNT],
}

impl Default for KestrelFrame {
    fn default() -> Self {
        Self {
            version: KESTREL_PROTO_VERSION,
            flags: 0,
            frame_number: 0,
            timestamp_ns: 0,
            confidence: 0.0,
            inference_ms: 0.0,
            fps: 0.0,
            reserved0: 0,
            head_pos: [0.0; 3],
            head_quat: [0.0, 0.0, 0.0, 1.0],
            head_euler_deg: [0.0; 3],
            left_eye_euler_deg: [0.0; 2],
            right_eye_euler_deg: [0.0; 2],
            arkit: [0.0; ARKIT_COUNT],
            openxr: [0.0; OPENXR_COUNT],
            vrm: [0.0; VRM_COUNT],
            left_hand: [[0.0; 3]; HAND_LANDMARK_COUNT],
            right_hand: [[0.0; 3]; HAND_LANDMARK_COUNT],
            pose_upper: [[0.0; 3]; POSE_UPPER_COUNT],
        }
    }
}

/// Reflects all spatial transforms, eye gaze, blendshapes, VRM blinks, hands, upper-body pose,
/// and lateral validity flags across the sagittal X plane (`mirror_x` involution).
pub fn mirror_frame_in_place(frame: &mut KestrelFrame) {
    frame.head_pos[0] = -frame.head_pos[0];
    frame.head_euler_deg[1] = -frame.head_euler_deg[1];
    frame.head_euler_deg[2] = -frame.head_euler_deg[2];
    frame.head_quat = euler_deg_to_quat(frame.head_euler_deg);

    let orig_l = frame.left_eye_euler_deg;
    frame.left_eye_euler_deg = [frame.right_eye_euler_deg[0], -frame.right_eye_euler_deg[1]];
    frame.right_eye_euler_deg = [orig_l[0], -orig_l[1]];

    for &(l, r) in &ARKIT_LR_PAIRS {
        frame.arkit.swap(l.index(), r.index());
    }
    for &(l, r) in &OPENXR_LR_PAIRS {
        frame.openxr.swap(l, r);
    }
    frame.vrm.swap(
        VrmExpression::BlinkL as usize,
        VrmExpression::BlinkR as usize,
    );

    for p in &mut frame.left_hand {
        p[0] = -p[0];
    }
    for p in &mut frame.right_hand {
        p[0] = -p[0];
    }
    std::mem::swap(&mut frame.left_hand, &mut frame.right_hand);

    let has_lh = (frame.flags & KESTREL_FLAG_LEFT_HAND_VALID) != 0;
    let has_rh = (frame.flags & KESTREL_FLAG_RIGHT_HAND_VALID) != 0;
    frame.flags &= !(KESTREL_FLAG_LEFT_HAND_VALID | KESTREL_FLAG_RIGHT_HAND_VALID);
    if has_rh {
        frame.flags |= KESTREL_FLAG_LEFT_HAND_VALID;
    }
    if has_lh {
        frame.flags |= KESTREL_FLAG_RIGHT_HAND_VALID;
    }

    for p in &mut frame.pose_upper {
        p[0] = -p[0];
    }
    frame.pose_upper.swap(1, 2); // L/R shoulders
    frame.pose_upper.swap(3, 4); // L/R elbows
    frame.pose_upper.swap(5, 6); // L/R wrists
    frame.pose_upper.swap(7, 8); // L/R hips

    frame.flags ^= KESTREL_FLAG_MIRRORED;
}

/// Returns a copy of `frame` guaranteed to be in canonical anatomical (unmirrored) space.
/// If `KESTREL_FLAG_MIRRORED` is set, reflects the frame back and clears the flag.
pub fn ensure_unmirrored_frame(frame: &KestrelFrame) -> KestrelFrame {
    let mut copy = *frame;
    if (copy.flags & KESTREL_FLAG_MIRRORED) != 0 {
        mirror_frame_in_place(&mut copy);
    }
    copy
}

/// High-resolution monotonic timestamp in nanoseconds.
pub fn now_ns() -> u64 {
    use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
    unsafe {
        let mut freq = 0i64;
        let mut ctr = 0i64;
        let _ = QueryPerformanceFrequency(&mut freq);
        let _ = QueryPerformanceCounter(&mut ctr);
        if freq <= 0 {
            return 0;
        }
        ((ctr as u128) * 1_000_000_000u128 / (freq as u128)) as u64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blendshape_tables_have_unique_names() {
        let mut s = std::collections::HashSet::new();
        for name in ARKIT_NAMES {
            assert!(s.insert(name), "duplicate ARKit name: {name}");
        }
        assert_eq!(ARKIT_NAMES.len(), 52);

        let mut o = std::collections::HashSet::new();
        for name in OPENXR_NAMES {
            assert!(o.insert(name), "duplicate OpenXR name: {name}");
        }
        assert_eq!(OPENXR_NAMES.len(), 68);
        assert_eq!(VRM_NAMES.len(), 11);
    }

    #[test]
    fn openxr_to_arkit_and_back_preserves_key_channels() {
        let mut ox = [0.0f32; OPENXR_COUNT];
        ox[12] = 0.85; // eyesClosedL
        ox[13] = 0.40; // eyesClosedR
        ox[24] = 0.72; // jawDrop
        ox[32] = 0.65; // lipCornerPullerL
        ox[63] = 0.90; // tongueOut

        let ak = map_openxr_to_arkit(&ox);
        assert!((ak[ArKitBlendshape::EyeBlinkLeft.index()] - 0.85).abs() < 1e-5);
        assert!((ak[ArKitBlendshape::EyeBlinkRight.index()] - 0.40).abs() < 1e-5);
        assert!((ak[ArKitBlendshape::JawOpen.index()] - 0.72).abs() < 1e-5);
        assert!((ak[ArKitBlendshape::MouthSmileLeft.index()] - 0.65).abs() < 1e-5);
        assert!((ak[ArKitBlendshape::TongueOut.index()] - 0.90).abs() < 1e-5);

        let round = map_arkit_to_openxr(&ak);
        assert!((round[12] - 0.85).abs() < 1e-5);
        assert!((round[24] - 0.72).abs() < 1e-5);
        assert!((round[63] - 0.90).abs() < 1e-5);
    }

    #[test]
    fn euler_quat_round_trip() {
        let e = [12.5f32, -24.0, 7.25];
        let q = euler_deg_to_quat(e);
        let back = quat_to_euler_deg(q);
        for i in 0..3 {
            assert!((e[i] - back[i]).abs() < 0.05, "axis {i}: {e:?} vs {back:?}");
        }
    }

    #[test]
    fn shared_memory_round_trip_is_tear_free() {
        let ch = format!("test_ipc_{}", std::process::id());
        let pub_shm = SharedPublisher::create(Some(&ch)).expect("create pub");
        let mut sub = SharedSubscriber::new(Some(&ch));

        let mut frame = KestrelFrame {
            flags: KESTREL_FLAG_FACE_VALID | KESTREL_FLAG_BLINK_LOCKED,
            frame_number: 42,
            head_euler_deg: [5.0, -10.0, 2.0],
            ..Default::default()
        };
        frame.arkit[ArKitBlendshape::JawOpen.index()] = 0.73;
        pub_shm.publish(&frame);

        let mut recv = KestrelFrame::default();
        assert_eq!(sub.poll(&mut recv), PollResult::Updated);
        assert_eq!(recv.frame_number, 42);
        assert_eq!(recv.flags, frame.flags);
        assert!((recv.arkit[ArKitBlendshape::JawOpen.index()] - 0.73).abs() < 1e-6);
        assert_eq!(sub.poll(&mut recv), PollResult::NoNewFrame);

        // Concurrent stress check
        let ch2 = format!("test_ipc_stress_{}", std::process::id());
        let p2 = std::sync::Arc::new(SharedPublisher::create(Some(&ch2)).expect("create p2"));
        let p2_w = p2.clone();
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
        let barrier_w = barrier.clone();
        let writer = std::thread::spawn(move || {
            barrier_w.wait();
            for i in 1u64..=2000 {
                let mut f = KestrelFrame {
                    frame_number: i,
                    timestamp_ns: i * 1000,
                    ..Default::default()
                };
                f.arkit[0] = (i % 100) as f32 * 0.01;
                p2_w.publish(&f);
            }
        });

        let mut s2 = SharedSubscriber::new(Some(&ch2));
        let mut seen = 0u64;
        let mut rf = KestrelFrame::default();
        barrier.wait();
        let t0 = std::time::Instant::now();
        while seen < 2000 && t0.elapsed() < std::time::Duration::from_secs(2) {
            if s2.poll(&mut rf) == PollResult::Updated {
                assert_eq!(rf.timestamp_ns, rf.frame_number * 1000, "torn frame!");
                assert!(rf.frame_number >= seen);
                seen = rf.frame_number;
            } else {
                std::hint::spin_loop();
            }
        }
        writer.join().unwrap();
        assert!(seen > 0);
    }

    #[test]
    fn mirror_frame_in_place_is_exact_involution() {
        let mut f = KestrelFrame {
            flags: KESTREL_FLAG_FACE_VALID | KESTREL_FLAG_LEFT_HAND_VALID | KESTREL_FLAG_POSE_VALID,
            head_pos: [0.07, -0.02, 0.09],
            head_euler_deg: [11.0, -18.0, 6.0],
            left_eye_euler_deg: [3.0, -9.0],
            right_eye_euler_deg: [2.0, -7.0],
            ..Default::default()
        };
        f.head_quat = euler_deg_to_quat(f.head_euler_deg);
        f.arkit[ArKitBlendshape::EyeBlinkRight.index()] = 0.88;
        f.arkit[ArKitBlendshape::MouthSmileLeft.index()] = 0.64;
        f.openxr[13] = 0.88; // eyesClosedR
        f.vrm[VrmExpression::BlinkR as usize] = 0.88;
        f.left_hand[0] = [0.22, 0.05, 0.12];
        f.pose_upper[1] = [0.18, 0.0, 0.0];
        f.pose_upper[2] = [-0.18, 0.0, 0.0];
        f.pose_upper[5] = [0.22, 0.05, 0.12];
        f.pose_upper[6] = [-0.25, -0.30, 0.05];

        let orig = f;
        mirror_frame_in_place(&mut f);
        assert_ne!(f.flags & KESTREL_FLAG_MIRRORED, 0);
        assert_ne!(f.flags & KESTREL_FLAG_RIGHT_HAND_VALID, 0);
        assert_eq!(f.flags & KESTREL_FLAG_LEFT_HAND_VALID, 0);
        assert!((f.head_pos[0] + 0.07).abs() < 1e-6);
        assert!((f.arkit[ArKitBlendshape::EyeBlinkLeft.index()] - 0.88).abs() < 1e-6);
        assert!((f.vrm[VrmExpression::BlinkL as usize] - 0.88).abs() < 1e-6);
        assert!((f.right_hand[0][0] + 0.22).abs() < 1e-6);

        let restored = ensure_unmirrored_frame(&f);
        assert_eq!(restored.flags, orig.flags);
        assert_eq!(restored.head_pos, orig.head_pos);
        assert_eq!(restored.head_euler_deg, orig.head_euler_deg);
        for i in 0..4 {
            assert!((restored.head_quat[i] - orig.head_quat[i]).abs() < 1e-5);
        }
        assert_eq!(restored.left_eye_euler_deg, orig.left_eye_euler_deg);
        assert_eq!(restored.right_eye_euler_deg, orig.right_eye_euler_deg);
        assert_eq!(restored.arkit, orig.arkit);
        assert_eq!(restored.openxr, orig.openxr);
        assert_eq!(restored.vrm, orig.vrm);
        assert_eq!(restored.left_hand, orig.left_hand);
        assert_eq!(restored.right_hand, orig.right_hand);
        assert_eq!(restored.pose_upper, orig.pose_upper);
    }
}
