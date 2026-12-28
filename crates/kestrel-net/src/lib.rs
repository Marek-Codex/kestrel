//! Zero-dependency network protocol outputs for Kestrel:
//! iFacialMocap UDP (`49983`), VMC OSC (`39539`), Kestrel Native Warudo UDP (`49990`),
//! VTube Studio WebSocket API (`8001`), and VRChat OSC / VRCFaceTracking v2 (`9000`).

pub mod ifacialmocap;
pub mod vmc;
pub mod vrchat;
pub mod vts;
pub mod warudo;

pub use ifacialmocap::{format_ifacial_packet, IFacialMocapSender, DEFAULT_IFACIAL_ADDR};
pub use vmc::{
    encode_osc_bundle, encode_osc_message, encode_vmc_bundle, encode_vmc_bundle_with_opts,
    quat_from_dirs, solve_unity_upper_rig, solve_unity_upper_rig_with_opts, RigSolveOptions,
    UnityUpperRig, VmcBlendMode, VmcSender, DEFAULT_VMC_ADDR,
};
pub use vrchat::{encode_vrchat_bundle, VrchatOscSender, DEFAULT_VRC_ADDR};
pub use vts::{
    build_auth_request, build_auth_token_request, build_inject_parameters_json, VtsClient,
    DEFAULT_VTS_WS_URL,
};
pub use warudo::{
    decode_warudo_control, encode_warudo_control, encode_warudo_packet,
    encode_warudo_packet_with_opts, warudo_ctrl_port_from_addr, WarudoControlMsg,
    WarudoControlReceiver, WarudoSender, WarudoSyncConfig, DEFAULT_WARUDO_ADDR,
    DEFAULT_WARUDO_CTRL_PORT, WARUDO_CMD_CALIBRATE_FACE, WARUDO_CMD_CALIBRATE_HANDS,
    WARUDO_CMD_HIDE_STUDIO, WARUDO_CMD_RECENTER, WARUDO_CMD_SHOW_STUDIO, WARUDO_CMD_SHUTDOWN,
    WARUDO_CMD_SYNC_CONFIG, WARUDO_CTRL_HEADER_LEN, WARUDO_CTRL_MAGIC, WARUDO_CTRL_MAX_CAMERA_LEN,
    WARUDO_CTRL_VERSION, WARUDO_PACKET_BASE_LEN, WARUDO_PACKET_LEN, WARUDO_PACKET_MAGIC,
    WARUDO_PACKET_VERSION, WARUDO_RIG_LEFT_HAND_VALID, WARUDO_RIG_LEFT_LOWER_VALID,
    WARUDO_RIG_LEFT_UPPER_VALID, WARUDO_RIG_POSE_VALID, WARUDO_RIG_RIGHT_HAND_VALID,
    WARUDO_RIG_RIGHT_LOWER_VALID, WARUDO_RIG_RIGHT_UPPER_VALID, WARUDO_SYNC_AUDIO_LIPS,
    WARUDO_SYNC_BODY_HANDS, WARUDO_SYNC_CAMERA_NAME, WARUDO_SYNC_ENGINE,
    WARUDO_SYNC_EXT_HAND_DEPTH, WARUDO_SYNC_EXT_HAND_REACH, WARUDO_SYNC_FREEZE,
    WARUDO_SYNC_GPU_PRESET, WARUDO_SYNC_PROFILE_SLOT,
};

#[cfg(test)]
mod tests {
    use super::*;
    use kestrel_proto::{
        ArKitBlendshape as A, KestrelFrame, KESTREL_FLAG_FACE_VALID, KESTREL_FLAG_POSE_VALID,
    };
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream, UdpSocket};
    use std::time::{Duration, Instant};

    #[test]
    fn ifacialmocap_udp_loopback_round_trip() {
        let rx = UdpSocket::bind("127.0.0.1:0").unwrap();
        rx.set_read_timeout(Some(Duration::from_millis(500)))
            .unwrap();
        let addr = rx.local_addr().unwrap().to_string();
        let tx = IFacialMocapSender::new(&addr).unwrap();

        let mut f = KestrelFrame {
            flags: KESTREL_FLAG_FACE_VALID,
            head_euler_deg: [5.5, -12.25, 1.0],
            ..Default::default()
        };
        f.arkit[A::JawOpen.index()] = 0.72;
        f.arkit[A::EyeBlinkLeft.index()] = 0.90;
        tx.send(&f).unwrap();

        let mut buf = [0u8; 4096];
        let (n, _) = rx.recv_from(&mut buf).unwrap();
        let s = std::str::from_utf8(&buf[..n]).unwrap();
        assert!(s.contains("jawOpen-72|"), "missing jawOpen in {s}");
        assert!(
            s.contains("eyeBlinkLeft-90|"),
            "missing eyeBlinkLeft in {s}"
        );
        assert!(
            s.contains("=head#-5.50,-12.25,-1.00,"),
            "missing head pose in {s}"
        );
        assert!(s.contains("rightEye#") && s.contains("leftEye#"));
    }

    #[test]
    fn vmc_osc_bundle_loopback_is_aligned_and_includes_limbs() {
        let rx = UdpSocket::bind("127.0.0.1:0").unwrap();
        rx.set_read_timeout(Some(Duration::from_millis(500)))
            .unwrap();
        let addr = rx.local_addr().unwrap().to_string();
        let tx = VmcSender::new(&addr, VmcBlendMode::BothArKitAndVrm).unwrap();

        let mut f = KestrelFrame {
            flags: KESTREL_FLAG_FACE_VALID | KESTREL_FLAG_POSE_VALID,
            ..Default::default()
        };
        f.arkit[A::MouthSmileLeft.index()] = 0.8;
        f.vrm[7] = 0.8;
        f.pose_upper[1] = [-0.18, 0.0, 0.0];
        f.pose_upper[2] = [0.18, 0.0, 0.0];
        f.pose_upper[3] = [-0.28, -0.22, 0.0];
        f.pose_upper[4] = [0.28, -0.22, 0.0];
        f.pose_upper[5] = [-0.30, -0.44, 0.0];
        f.pose_upper[6] = [0.30, -0.44, 0.0];
        tx.send(&f).unwrap();

        let mut buf = [0u8; 8192];
        let (n, _) = rx.recv_from(&mut buf).unwrap();
        assert!(n % 4 == 0, "OSC bundle must be 4-byte aligned, got {n}");
        assert_eq!(&buf[..8], b"#bundle\0");
        let raw_str = String::from_utf8_lossy(&buf[..n]);
        assert!(raw_str.contains("/VMC/Ext/Bone/Pos"));
        assert!(raw_str.contains("LeftUpperArm"));
        assert!(raw_str.contains("RightLowerArm"));
        assert!(raw_str.contains("Neck"));
        assert!(raw_str.contains("/VMC/Ext/Blend/Val"));
        assert!(raw_str.contains("/VMC/Ext/Blend/Apply"));
    }

    #[test]
    fn vts_payload_is_valid_json() {
        let mut f = KestrelFrame {
            flags: KESTREL_FLAG_FACE_VALID,
            ..Default::default()
        };
        f.arkit[A::JawOpen.index()] = 0.5;
        let payload = build_inject_parameters_json(&f, 1.0);
        let v: serde_json::Value = serde_json::from_str(&payload).unwrap();
        assert_eq!(v["messageType"], "InjectParameterDataRequest");
        assert!(v["data"]["parameterValues"].as_array().unwrap().len() >= 15);
    }

    fn server_read_ws_text(stream: &mut TcpStream) -> String {
        let mut h = [0u8; 2];
        stream.read_exact(&mut h).unwrap();
        assert_eq!(h[0] & 0x0F, 0x01);
        assert_ne!(h[1] & 0x80, 0, "client frame must be masked");
        let mut len = (h[1] & 0x7F) as u64;
        if len == 126 {
            let mut ext = [0u8; 2];
            stream.read_exact(&mut ext).unwrap();
            len = u16::from_be_bytes(ext) as u64;
        }
        let mut mask = [0u8; 4];
        stream.read_exact(&mut mask).unwrap();
        let mut data = vec![0u8; len as usize];
        stream.read_exact(&mut data).unwrap();
        for (i, b) in data.iter_mut().enumerate() {
            *b ^= mask[i & 3];
        }
        String::from_utf8(data).unwrap()
    }

    fn server_write_ws_text(stream: &mut TcpStream, s: &str) {
        let b = s.as_bytes();
        let mut out = Vec::with_capacity(10 + b.len());
        out.push(0x81);
        if b.len() < 126 {
            out.push(b.len() as u8);
        } else {
            out.push(126);
            out.extend_from_slice(&(b.len() as u16).to_be_bytes());
        }
        out.extend_from_slice(b);
        stream.write_all(&out).unwrap();
    }

    #[test]
    fn vts_websocket_handshake_auth_and_inject_loopback() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let tmp_tok =
            std::env::temp_dir().join(format!("kestrel_vts_tok_{}.txt", std::process::id()));
        let _ = std::fs::remove_file(&tmp_tok);

        let srv = std::thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            sock.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
            let mut req = Vec::new();
            let mut b = [0u8; 1];
            while req.len() < 4096 {
                sock.read_exact(&mut b).unwrap();
                req.push(b[0]);
                if req.ends_with(b"\r\n\r\n") {
                    break;
                }
            }
            let req_str = String::from_utf8_lossy(&req);
            assert!(req_str.contains("Upgrade: websocket"));
            sock.write_all(
                b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\r\n",
            )
            .unwrap();

            let tok_req: serde_json::Value =
                serde_json::from_str(&server_read_ws_text(&mut sock)).unwrap();
            assert_eq!(tok_req["messageType"], "AuthenticationTokenRequest");
            server_write_ws_text(
                &mut sock,
                r#"{"messageType":"AuthenticationTokenResponse","data":{"authenticationToken":"test_tok_123"}}"#,
            );

            let auth_req: serde_json::Value =
                serde_json::from_str(&server_read_ws_text(&mut sock)).unwrap();
            assert_eq!(auth_req["messageType"], "AuthenticationRequest");
            assert_eq!(auth_req["data"]["authenticationToken"], "test_tok_123");
            server_write_ws_text(
                &mut sock,
                r#"{"messageType":"AuthenticationResponse","data":{"authenticated":true}}"#,
            );

            let inj: serde_json::Value =
                serde_json::from_str(&server_read_ws_text(&mut sock)).unwrap();
            assert_eq!(inj["messageType"], "InjectParameterDataRequest");
            let vals = inj["data"]["parameterValues"].as_array().unwrap();
            let mouth = vals
                .iter()
                .find(|p| p["id"] == "MouthOpen")
                .expect("MouthOpen missing");
            assert!((mouth["value"].as_f64().unwrap() - 0.65).abs() < 1e-4);
        });

        let client =
            VtsClient::spawn_with_token_path(&format!("ws://{addr}"), Some(tmp_tok.clone()))
                .unwrap();
        let t0 = Instant::now();
        while !client.is_authenticated() && t0.elapsed() < Duration::from_secs(3) {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(
            client.is_authenticated(),
            "VTS client failed to authenticate"
        );

        let mut f = KestrelFrame {
            flags: KESTREL_FLAG_FACE_VALID,
            ..Default::default()
        };
        f.arkit[A::JawOpen.index()] = 0.65;
        client.send(&f);

        srv.join().unwrap();
        drop(client);
        let saved = std::fs::read_to_string(&tmp_tok).unwrap();
        assert_eq!(saved.trim(), "test_tok_123");
        let _ = std::fs::remove_file(&tmp_tok);
    }

    #[test]
    fn vrchat_osc_bundle_loopback_is_aligned_and_contains_eye_and_v2_params() {
        let rx = UdpSocket::bind("127.0.0.1:0").unwrap();
        rx.set_read_timeout(Some(Duration::from_millis(500)))
            .unwrap();
        let addr = rx.local_addr().unwrap().to_string();
        let tx = VrchatOscSender::new(&addr).unwrap();

        let mut f = KestrelFrame {
            flags: KESTREL_FLAG_FACE_VALID,
            left_eye_euler_deg: [3.0, -5.0],
            right_eye_euler_deg: [3.0, -5.0],
            ..Default::default()
        };
        f.arkit[A::JawOpen.index()] = 0.62;
        f.arkit[A::EyeBlinkLeft.index()] = 0.85;
        f.arkit[A::EyeBlinkRight.index()] = 0.15;
        tx.send(&f).unwrap();

        let mut buf = [0u8; 4096];
        let (n, _) = rx.recv_from(&mut buf).unwrap();
        assert_eq!(n % 4, 0, "VRChat OSC bundle must be 4-byte aligned");
        assert_eq!(&buf[..8], b"#bundle\0");
        let raw = String::from_utf8_lossy(&buf[..n]);
        assert!(raw.contains("/tracking/eye/LeftRightPitchYaw"));
        assert!(raw.contains("/tracking/eye/EyesClosedAmount"));
        assert!(raw.contains("/avatar/parameters/v2/JawOpen"));
        assert!(raw.contains("/avatar/parameters/v2/EyeLidLeft"));
        assert!(raw.contains("/avatar/parameters/MouthOpen"));
    }

    fn parse_vmc_bones(pkt: &[u8]) -> std::collections::HashMap<String, ([f32; 3], [f32; 4])> {
        let mut map = std::collections::HashMap::new();
        assert_eq!(&pkt[..8], b"#bundle\0");
        let mut off = 16usize;
        while off + 4 <= pkt.len() {
            let sz = u32::from_be_bytes(pkt[off..off + 4].try_into().unwrap()) as usize;
            off += 4;
            let msg = &pkt[off..off + sz];
            off += sz;
            let addr_end = msg.iter().position(|&b| b == 0).unwrap();
            let addr = std::str::from_utf8(&msg[..addr_end]).unwrap();
            if addr != "/VMC/Ext/Bone/Pos" {
                continue;
            }
            let mut cur = (addr_end + 4) & !3;
            let tag_end = msg[cur..].iter().position(|&b| b == 0).unwrap() + cur;
            cur = (tag_end + 4) & !3;
            let name_end = msg[cur..].iter().position(|&b| b == 0).unwrap() + cur;
            let name = std::str::from_utf8(&msg[cur..name_end])
                .unwrap()
                .to_string();
            cur = (name_end + 4) & !3;
            let mut vals = [0.0f32; 7];
            for slot in &mut vals {
                *slot = f32::from_be_bytes(msg[cur..cur + 4].try_into().unwrap());
                cur += 4;
            }
            map.insert(
                name,
                (
                    [vals[0], vals[1], vals[2]],
                    [vals[3], vals[4], vals[5], vals[6]],
                ),
            );
        }
        map
    }

    #[test]
    fn vmc_hierarchical_arms_and_fingers_use_zero_child_pos_and_local_elbow_rot() {
        let mut f = KestrelFrame {
            flags: KESTREL_FLAG_FACE_VALID
                | KESTREL_FLAG_POSE_VALID
                | kestrel_proto::KESTREL_FLAG_LEFT_HAND_VALID,
            ..Default::default()
        };
        // T-pose in Kestrel camera coords (+X right = subject Left, +Y up, +Z toward viewer).
        f.pose_upper[10] = [0.0, -0.22, 0.0]; // spine
        f.pose_upper[9] = [0.0, 0.0, 0.0]; // neck
        f.pose_upper[1] = [0.18, 0.0, 0.0]; // L shoulder
        f.pose_upper[2] = [-0.18, 0.0, 0.0]; // R shoulder
        f.pose_upper[3] = [0.45, 0.0, 0.0]; // L elbow (T-pose)
        f.pose_upper[5] = [0.70, 0.0, 0.0]; // L wrist (T-pose)
        f.pose_upper[4] = [-0.45, 0.0, 0.0]; // R elbow (T-pose)
        f.pose_upper[6] = [-0.70, 0.0, 0.0]; // R wrist (T-pose)
                                             // Open flat left hand pointing along +X (Unity -X) with fingers extended.
        f.left_hand[0] = [0.70, 0.0, 0.0];
        f.left_hand[5] = [0.78, 0.0, 0.03];
        f.left_hand[6] = [0.81, 0.0, 0.03];
        f.left_hand[7] = [0.84, 0.0, 0.03];
        f.left_hand[8] = [0.86, 0.0, 0.03];
        f.left_hand[9] = [0.78, 0.0, 0.01];
        f.left_hand[13] = [0.78, 0.0, -0.01];
        f.left_hand[17] = [0.77, 0.0, -0.03];

        let bones_t = parse_vmc_bones(&encode_vmc_bundle(&f, VmcBlendMode::VrmOnly));
        for child in [
            "Spine",
            "Neck",
            "LeftUpperArm",
            "LeftLowerArm",
            "LeftHand",
            "LeftIndexProximal",
            "LeftThumbProximal",
            "LeftLittleDistal",
        ] {
            let (pos, q) = bones_t
                .get(child)
                .unwrap_or_else(|| panic!("missing {child}"));
            assert_eq!(*pos, [0.0, 0.0, 0.0], "{child} must have zero local pos");
            assert!(
                q[3].abs() > 0.99,
                "{child} should be near-identity in T-pose, got {q:?}"
            );
        }

        // Now raise left upper arm straight UP (+Y) and bend forearm straight INWARD (-X) toward forehead.
        // Local elbow bend should be ~90 deg (w ~ cos(45 deg) = 0.707), NOT double-rotated 180 deg!
        f.pose_upper[3] = [0.18, 0.27, 0.0];
        f.pose_upper[5] = [-0.07, 0.27, 0.0];
        let bones_b = parse_vmc_bones(&encode_vmc_bundle(&f, VmcBlendMode::VrmOnly));
        let (_, q_up) = bones_b["LeftUpperArm"];
        let (_, q_lo) = bones_b["LeftLowerArm"];
        assert!(
            q_up[3].abs() > 0.65 && q_up[3].abs() < 0.76,
            "upper arm ~90 deg: {q_up:?}"
        );
        assert!(
            q_lo[3].abs() > 0.65 && q_lo[3].abs() < 0.76,
            "lower arm ~90 deg local: {q_lo:?}"
        );
    }

    #[test]
    fn warudo_binary_udp_loopback_round_trip() {
        let rx = UdpSocket::bind("127.0.0.1:0").unwrap();
        rx.set_read_timeout(Some(Duration::from_millis(500)))
            .unwrap();
        let addr = rx.local_addr().unwrap().to_string();
        let tx = WarudoSender::new(&addr).unwrap();

        let mut f = KestrelFrame {
            flags: KESTREL_FLAG_FACE_VALID
                | KESTREL_FLAG_POSE_VALID
                | kestrel_proto::KESTREL_FLAG_LEFT_HAND_VALID
                | kestrel_proto::KESTREL_FLAG_AUDIO_LIPS,
            frame_number: 1234,
            timestamp_ns: 987_654_321,
            confidence: 0.94,
            inference_ms: 4.25,
            fps: 59.8,
            head_pos: [0.05, 0.02, -0.04],
            head_euler_deg: [10.0, -15.0, 5.0],
            left_eye_euler_deg: [3.0, -7.0],
            right_eye_euler_deg: [2.5, -6.5],
            ..Default::default()
        };
        f.arkit[A::JawOpen.index()] = 0.68;
        f.vrm[0] = 0.72;
        f.pose_upper[1] = [0.18, 0.0, 0.0];
        f.pose_upper[2] = [-0.18, 0.0, 0.0];
        f.pose_upper[3] = [0.18, 0.27, 0.0];
        f.pose_upper[5] = [-0.07, 0.27, 0.0];
        f.pose_upper[4] = [-0.45, 0.0, 0.0];
        f.pose_upper[6] = [-0.70, 0.0, 0.0];
        f.left_hand[0] = [0.70, 0.0, 0.0];
        f.left_hand[5] = [0.78, 0.0, 0.03];
        f.left_hand[9] = [0.78, 0.0, 0.01];
        f.left_hand[13] = [0.78, 0.0, -0.01];
        f.left_hand[17] = [0.77, 0.0, -0.03];

        tx.send(&f).unwrap();
        let mut buf = [0u8; 1024];
        let (n, _) = rx.recv_from(&mut buf).unwrap();
        assert_eq!(WARUDO_PACKET_BASE_LEN, 948);
        assert_eq!(WARUDO_PACKET_LEN, 1004);
        assert_eq!(n, WARUDO_PACKET_LEN);

        let u32_at = |o: usize| u32::from_le_bytes(buf[o..o + 4].try_into().unwrap());
        let u64_at = |o: usize| u64::from_le_bytes(buf[o..o + 8].try_into().unwrap());
        let f32_at = |o: usize| f32::from_le_bytes(buf[o..o + 4].try_into().unwrap());

        assert_eq!(u32_at(0), WARUDO_PACKET_MAGIC);
        assert_eq!(&buf[0..4], b"KSRW");
        assert_eq!(u32_at(4), WARUDO_PACKET_VERSION);
        assert_eq!(u32_at(8), f.flags);
        let rig_mask = u32_at(12);
        assert_ne!(rig_mask & WARUDO_RIG_POSE_VALID, 0);
        assert_ne!(rig_mask & WARUDO_RIG_LEFT_UPPER_VALID, 0);
        assert_ne!(rig_mask & WARUDO_RIG_LEFT_LOWER_VALID, 0);
        assert_ne!(rig_mask & WARUDO_RIG_LEFT_HAND_VALID, 0);
        assert_eq!(rig_mask & WARUDO_RIG_RIGHT_HAND_VALID, 0);
        assert_eq!(u64_at(16), 1234);
        assert_eq!(u64_at(24), 987_654_321);
        assert!((f32_at(32) - 0.94).abs() < 1e-4);
        assert!((f32_at(36) - 4.25).abs() < 1e-4);
        assert!((f32_at(40) - 59.8).abs() < 1e-3);
        // Unity sign conversions: pos (-x, y, z), euler (-pitch, -yaw, roll), eye (-p, -y)
        assert!((f32_at(48) - (-0.05)).abs() < 1e-5);
        assert!((f32_at(52) - 0.02).abs() < 1e-5);
        assert!((f32_at(56) - (-0.04)).abs() < 1e-5);
        assert!((f32_at(60) - (-10.0)).abs() < 1e-4);
        assert!((f32_at(64) - 15.0).abs() < 1e-4);
        assert!((f32_at(68) - 5.0).abs() < 1e-4);
        assert!((f32_at(72) - (-3.0)).abs() < 1e-4);
        assert!((f32_at(76) - 7.0).abs() < 1e-4);
        assert!((f32_at(80) - (-2.5)).abs() < 1e-4);
        assert!((f32_at(84) - 6.5).abs() < 1e-4);
        // ARKit[JawOpen] at 88 + index*4; VRM[A] at 296
        let jaw_off = 88 + A::JawOpen.index() * 4;
        assert!((f32_at(jaw_off) - 0.68).abs() < 1e-5);
        assert!((f32_at(296) - 0.72).abs() < 1e-5);
        // LeftUpperArm quaternion at 340 + 2*16 = 372 (~90 deg -> |w| ~ 0.707)
        let q_up_w = f32_at(372 + 12);
        assert!(
            q_up_w.abs() > 0.65 && q_up_w.abs() < 0.76,
            "q_up_w={q_up_w}"
        );
        // RightLowerArm at 340 + 5*16 = 420, LeftLowerArm at 340 + 4*16 = 404 (~90 deg)
        let q_lo_w = f32_at(404 + 12);
        assert!(
            q_lo_w.abs() > 0.65 && q_lo_w.abs() < 0.76,
            "q_lo_w={q_lo_w}"
        );
        // 56-byte VRIK hand target extension trailer at 948..1004:
        // left_wrist_head_rel = to_unity(left_hand[0]) - to_unity(pose_upper[0]) = (-0.70, 0.0, 0.0)
        assert!((f32_at(948) - (-0.70)).abs() < 1e-4);
        assert!(f32_at(952).abs() < 1e-4);
        assert!(f32_at(956).abs() < 1e-4);
        // left_hand_world quaternion at 972..988 must be unit length
        let lq_len =
            (f32_at(972).powi(2) + f32_at(976).powi(2) + f32_at(980).powi(2) + f32_at(984).powi(2))
                .sqrt();
        assert!(
            (lq_len - 1.0).abs() < 1e-4,
            "left_hand_world not unit: {lq_len}"
        );
    }

    #[test]
    fn warudo_control_packet_round_trip_and_loopback_receiver() {
        let rx = WarudoControlReceiver::bind_loopback(0).unwrap();
        let port = rx.local_port().unwrap();
        let tx = UdpSocket::bind("127.0.0.1:0").unwrap();
        let target = format!("127.0.0.1:{port}");

        assert_eq!(warudo_ctrl_port_from_addr("127.0.0.1:49990"), 49991);
        assert_eq!(
            warudo_ctrl_port_from_addr("bad-addr"),
            DEFAULT_WARUDO_CTRL_PORT
        );

        let sync = WarudoControlMsg::SyncConfig(WarudoSyncConfig {
            freeze_privacy: Some(true),
            body_hands_enabled: Some(true),
            audio_lips_enabled: Some(false),
            engine: Some(2),
            gpu_preset: Some(3),
            profile_slot: Some(1),
            camera_name: Some("Logitech BRIO — Desk".to_string()),
            ..Default::default()
        });
        let msgs = vec![
            sync,
            WarudoControlMsg::Recenter,
            WarudoControlMsg::ShowStudio,
            WarudoControlMsg::HideStudio,
            WarudoControlMsg::Shutdown,
            WarudoControlMsg::CalibrateHands,
            WarudoControlMsg::CalibrateFace,
        ];

        // Garbage / wrong magic must be ignored.
        let _ = tx.send_to(b"BAD!1234567890123456", &target).unwrap();
        assert_eq!(decode_warudo_control(b"BAD!1234567890123456"), None);

        for msg in &msgs {
            let bytes = encode_warudo_control(msg);
            assert_eq!(decode_warudo_control(&bytes).as_ref(), Some(msg));
            tx.send_to(&bytes, &target).unwrap();
        }

        let mut received = Vec::new();
        let deadline = Instant::now() + Duration::from_millis(500);
        while received.len() < msgs.len() && Instant::now() < deadline {
            if let Some(m) = rx.try_recv() {
                received.push(m);
            } else {
                std::thread::sleep(Duration::from_millis(2));
            }
        }
        assert_eq!(received, msgs);
    }

    #[test]
    fn mirrored_physical_right_hand_drives_avatar_screen_right_left_arm_without_crossing_chest() {
        use kestrel_signal::{
            CalibrationProfile, RawTrackingSample, SignalConfig, SignalProcessor,
        };

        let cfg = SignalConfig {
            mirror_x: true,
            ..Default::default()
        };
        let mut sig = SignalProcessor::new(cfg, CalibrationProfile::default());

        let mut raw = RawTrackingSample {
            face_valid: true,
            pose_valid: true,
            right_hand_valid: true,
            confidence: 0.96,
            ..Default::default()
        };
        // Raw unmirrored camera frame (+X image-right = anatomical Left, -X image-left = anatomical Right).
        raw.pose_upper[1] = [0.17, 0.0, 0.0]; // physical Left shoulder
        raw.pose_upper[2] = [-0.17, 0.0, 0.0]; // physical Right shoulder
        raw.pose_upper[3] = [0.23, -0.26, 0.03]; // physical Left elbow (resting)
        raw.pose_upper[5] = [0.20, -0.44, 0.15]; // physical Left wrist (resting)
        raw.pose_upper[4] = [-0.18, 0.20, 0.05]; // physical Right elbow (raised straight up)
        raw.pose_upper[6] = [-0.18, 0.42, 0.08]; // physical Right wrist (raised straight up)
        raw.pose_upper[9] = [0.0, 0.03, 0.0]; // neck
        raw.pose_upper[10] = [0.0, -0.19, 0.0]; // spine
        raw.right_hand[0] = [-0.18, 0.42, 0.08];
        raw.right_hand[5] = [-0.16, 0.48, 0.09];
        raw.right_hand[9] = [-0.18, 0.49, 0.09];
        raw.right_hand[13] = [-0.20, 0.48, 0.09];
        raw.right_hand[17] = [-0.22, 0.47, 0.09];

        let frame = sig.process(&raw, 1.0 / 60.0);
        let rig = solve_unity_upper_rig(&frame);
        assert!(
            rig.left_hand_valid,
            "mirrored physical Right hand should drive avatar Left hand"
        );
        assert!(
            !rig.right_hand_valid,
            "avatar Right hand should stay untracked"
        );

        // Rotate Unity LeftUpperArm rest direction (-1, 0, 0) by solved local quaternion.
        let [qx, qy, qz, qw] = rig.left_upper_arm;
        let (vx, vy, vz) = (-1.0f32, 0.0f32, 0.0f32);
        let tx = 2.0 * (qy * vz - qz * vy);
        let ty = 2.0 * (qz * vx - qx * vz);
        let tz = 2.0 * (qx * vy - qy * vx);
        let rx = vx + qw * tx + (qy * tz - qz * ty);
        let ry = vy + qw * ty + (qz * tx - qx * tz);
        assert!(
            rx <= 0.05 && ry > 0.5,
            "avatar LeftUpperArm must raise straight up on screen-right (-X), got ({rx}, {ry})"
        );
    }

    #[test]
    fn open_hand_stays_flat_and_curled_fist_bends_all_15_finger_joints() {
        // Open flat left hand in Kestrel camera coords (+X = subject Left, +Z = thumb side).
        // Palm e1 = +X -> Unity -X; v_across (index 5 - pinky 17) = +Z -> e3 = +Z.
        // Open thumb points ~40 deg outward from +X toward +Z: (0.76, 0, 0.65).
        let mut open = KestrelFrame {
            flags: kestrel_proto::KESTREL_FLAG_LEFT_HAND_VALID,
            ..Default::default()
        };
        open.left_hand[0] = [0.0, 0.0, 0.0];
        // Thumb (angled ~40 deg toward +Z)
        open.left_hand[1] = [0.02, 0.0, 0.02];
        open.left_hand[2] = [0.0428, 0.0, 0.0395];
        open.left_hand[3] = [0.0656, 0.0, 0.0590];
        open.left_hand[4] = [0.0884, 0.0, 0.0785];
        // Index, Middle, Ring, Little extended flat along +X
        for (base, z) in [(5usize, 0.03f32), (9, 0.01), (13, -0.01), (17, -0.03)] {
            open.left_hand[base] = [0.08, 0.0, z];
            open.left_hand[base + 1] = [0.11, 0.0, z];
            open.left_hand[base + 2] = [0.14, 0.0, z];
            open.left_hand[base + 3] = [0.16, 0.0, z];
        }
        let rig_open = solve_unity_upper_rig(&open);
        assert!(rig_open.left_hand_valid);
        for (idx, q) in rig_open.left_fingers.iter().enumerate() {
            assert!(
                q[3].abs() > 0.99,
                "open hand joint {idx} should rest near identity, got {q:?}"
            );
        }

        // Curled fist: thumb tucked across palm (-Y / -Z), all 4 fingers curled ~80 deg per joint.
        let mut fist = KestrelFrame {
            flags: kestrel_proto::KESTREL_FLAG_LEFT_HAND_VALID,
            ..Default::default()
        };
        fist.left_hand[0] = [0.0, 0.0, 0.0];
        fist.left_hand[1] = [0.02, 0.0, 0.02];
        fist.left_hand[2] = [0.025, -0.025, 0.005];
        fist.left_hand[3] = [0.015, -0.030, -0.020];
        fist.left_hand[4] = [-0.010, -0.020, -0.030];
        for (base, z) in [(5usize, 0.03f32), (9, 0.01), (13, -0.01), (17, -0.03)] {
            fist.left_hand[base] = [0.08, 0.0, z];
            fist.left_hand[base + 1] = [0.085, -0.03, z];
            fist.left_hand[base + 2] = [0.055, -0.035, z];
            fist.left_hand[base + 3] = [0.050, -0.010, z];
        }
        let rig_fist = solve_unity_upper_rig(&fist);
        assert!(rig_fist.left_hand_valid);
        for (idx, q) in rig_fist.left_fingers.iter().enumerate() {
            assert!(
                q[3].abs() < 0.92,
                "curled fist joint {idx} must bend actively, got {q:?}"
            );
        }
    }

    #[test]
    fn warudo_control_calibrate_hands_and_extended_sync_round_trip() {
        let cmd = encode_warudo_control(&WarudoControlMsg::CalibrateHands);
        assert_eq!(
            decode_warudo_control(&cmd),
            Some(WarudoControlMsg::CalibrateHands)
        );

        let cfg = WarudoSyncConfig {
            freeze_privacy: Some(false),
            body_hands_enabled: Some(true),
            audio_lips_enabled: Some(true),
            engine: Some(1),
            gpu_preset: Some(2),
            profile_slot: Some(1),
            camera_name: Some("Logitech BRIO".to_string()),
            hand_reach_scale: Some(1.32),
            hand_depth_offset_m: Some(-0.08),
        };
        let encoded = encode_warudo_control(&WarudoControlMsg::SyncConfig(cfg.clone()));
        assert_eq!(
            decode_warudo_control(&encoded),
            Some(WarudoControlMsg::SyncConfig(cfg))
        );

        // Legacy 1.5.x packet without the 9-byte reach/depth trailer decodes cleanly as None/None.
        let legacy = &encoded[..encoded.len() - 9];
        match decode_warudo_control(legacy) {
            Some(WarudoControlMsg::SyncConfig(decoded)) => {
                assert_eq!(decoded.hand_reach_scale, None);
                assert_eq!(decoded.hand_depth_offset_m, None);
                assert_eq!(decoded.camera_name.as_deref(), Some("Logitech BRIO"));
            }
            other => panic!("expected legacy SyncConfig, got {other:?}"),
        }
    }

    #[test]
    fn vts_and_vrchat_include_expanded_brow_and_hand_parameters() {
        let mut f = KestrelFrame {
            flags: KESTREL_FLAG_FACE_VALID
                | kestrel_proto::KESTREL_FLAG_LEFT_HAND_VALID
                | kestrel_proto::KESTREL_FLAG_RIGHT_HAND_VALID,
            ..Default::default()
        };
        f.arkit[A::BrowDownLeft.index()] = 0.5;
        f.arkit[A::EyeWideLeft.index()] = 0.6;
        f.left_hand[0] = [0.15, 0.05, 0.10];
        f.left_hand[9] = [0.15, 0.13, 0.10];
        for tip in [8usize, 12, 16, 20] {
            f.left_hand[tip] = [0.15, 0.22, 0.10];
        }

        let vts: serde_json::Value =
            serde_json::from_str(&build_inject_parameters_json(&f, 1.0)).unwrap();
        let ids: Vec<&str> = vts["data"]["parameterValues"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["id"].as_str().unwrap())
            .collect();
        for required in [
            "BrowLeftY",
            "BrowRightY",
            "MouthX",
            "HandLeftFound",
            "HandRightFound",
            "HandLeftPositionX",
            "HandLeftOpen",
        ] {
            assert!(ids.contains(&required), "missing VTS param {required}");
        }

        let vrc = encode_vrchat_bundle(&f);
        let vrc_str = String::from_utf8_lossy(&vrc);
        for required in [
            "/avatar/parameters/v2/BrowDownLeft",
            "/avatar/parameters/v2/BrowOuterUpRight",
            "/avatar/parameters/v2/EyeWideLeft",
            "/avatar/parameters/v2/MouthStretchLeft",
        ] {
            assert!(
                vrc_str.contains(required),
                "missing VRChat param {required}"
            );
        }
    }

    #[test]
    fn vrm10_left_and_right_thumbs_curl_inward_across_palm_and_mirror_cleanly() {
        let rot = |v: [f32; 3], q: [f32; 4]| -> [f32; 3] {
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
        };

        let mut f = KestrelFrame {
            flags: kestrel_proto::KESTREL_FLAG_LEFT_HAND_VALID
                | kestrel_proto::KESTREL_FLAG_RIGHT_HAND_VALID,
            ..Default::default()
        };
        // Symmetric curled Left (+X palm) and Right (-X palm) fists in camera coords.
        f.left_hand[0] = [0.0, 0.0, 0.0];
        f.left_hand[1] = [0.02, 0.0, 0.02];
        f.left_hand[2] = [0.025, -0.025, 0.005];
        f.left_hand[3] = [0.015, -0.030, -0.020];
        f.left_hand[4] = [-0.010, -0.020, -0.030];
        for (base, z) in [(5usize, 0.03f32), (9, 0.01), (13, -0.01), (17, -0.03)] {
            f.left_hand[base] = [0.08, 0.0, z];
            f.left_hand[base + 1] = [0.085, -0.03, z];
            f.left_hand[base + 2] = [0.055, -0.035, z];
            f.left_hand[base + 3] = [0.050, -0.010, z];
        }
        for i in 0..21 {
            f.right_hand[i] = [-f.left_hand[i][0], f.left_hand[i][1], f.left_hand[i][2]];
        }

        let rig = solve_unity_upper_rig(&f);
        assert!(rig.left_hand_valid && rig.right_hand_valid);

        let s = std::f32::consts::FRAC_1_SQRT_2;
        let l_dir = rot([-s, 0.0, s], rig.left_fingers[0]);
        let r_dir = rot([s, 0.0, s], rig.right_fingers[0]);
        assert!(
            l_dir[2] < 0.35 && l_dir[1] < -0.05,
            "Left thumb must fold inward across palm and downward, got {l_dir:?}"
        );
        assert!(
            r_dir[2] < 0.35 && r_dir[1] < -0.05,
            "Right thumb must fold inward across palm and downward, got {r_dir:?}"
        );

        let ql = rig.left_fingers[0];
        let qr = rig.right_fingers[0];
        let qr_mirrored = [qr[0], -qr[1], -qr[2], qr[3]];
        for c in 0..4 {
            assert!(
                (ql[c] - qr_mirrored[c]).abs() < 1e-4,
                "thumb curl must satisfy sagittal YZ mirror symmetry: L={ql:?} mirror(R)={qr_mirrored:?}"
            );
        }
    }

    #[test]
    fn back_of_hand_pronation_splits_twist_across_forearm_and_wrist_without_180_pinch() {
        use kestrel_proto::math::{decompose_swing_twist_x, quat_mul, rotate_vec_by_quat};

        let mut f = KestrelFrame {
            flags: KESTREL_FLAG_POSE_VALID | kestrel_proto::KESTREL_FLAG_LEFT_HAND_VALID,
            ..Default::default()
        };
        f.pose_upper[0] = [0.0, 0.25, 0.0];
        f.pose_upper[9] = [0.0, 0.06, -0.02];
        f.pose_upper[10] = [0.0, -0.16, -0.04];
        f.pose_upper[1] = [0.17, 0.03, -0.03];
        f.pose_upper[2] = [-0.17, 0.03, -0.03];
        f.pose_upper[3] = [0.22, -0.22, 0.03]; // elbow tucked down on armrest
        f.pose_upper[5] = [0.22, 0.03, 0.14]; // wrist raised beside head

        // Hand upright beside head rotated 180° (back of hand facing camera: palm normal toward -Z).
        // In camera coords (+X = anat left, +Y = up, +Z = toward camera):
        // Mid-MCP is above wrist (+Y); for anatomical Left back-of-hand facing camera,
        // thumb/index (5) sits on the +X (outer) side and pinky (17) sits on the -X (inner) side.
        let w = f.pose_upper[5];
        f.left_hand[0] = w;
        f.left_hand[5] = [w[0] + 0.035, w[1] + 0.08, w[2]];
        f.left_hand[9] = [w[0] + 0.012, w[1] + 0.085, w[2]];
        f.left_hand[13] = [w[0] - 0.012, w[1] + 0.082, w[2]];
        f.left_hand[17] = [w[0] - 0.035, w[1] + 0.075, w[2]];

        let rig = solve_unity_upper_rig(&f);
        assert!(rig.left_hand_valid && rig.left_lower_valid);

        let q_world = quat_mul(
            quat_mul(rig.spine, rig.left_upper_arm),
            quat_mul(rig.left_lower_arm, rig.left_hand),
        );
        // Local palm normal on LeftHand is [0, -1, 0]; rotated to world it should face away from camera (-Z).
        let palm_world = rotate_vec_by_quat([0.0, -1.0, 0.0], q_world);
        assert!(
            palm_world[2] < -0.9,
            "expected palm facing away from camera (-Z), got {palm_world:?}"
        );

        let (wrist_twist_rad, _) = decompose_swing_twist_x(rig.left_hand);
        let (fore_twist_rad, _) = decompose_swing_twist_x(rig.left_lower_arm);
        assert!(
            wrist_twist_rad.abs() < 115.0_f32.to_radians(),
            "wrist twist too large (candy-wrapper pinch): {} deg",
            wrist_twist_rad.to_degrees()
        );
        assert!(
            fore_twist_rad.abs() < 115.0_f32.to_radians(),
            "forearm twist too large: {} deg",
            fore_twist_rad.to_degrees()
        );
    }

    #[test]
    fn warudo_and_ifacial_packets_are_invariant_under_kestrel_mirror_flag() {
        let mut anat = KestrelFrame {
            flags: KESTREL_FLAG_FACE_VALID
                | KESTREL_FLAG_POSE_VALID
                | kestrel_proto::KESTREL_FLAG_RIGHT_HAND_VALID,
            head_pos: [0.04, 0.01, 0.08],
            head_euler_deg: [15.0, -12.0, 4.0],
            left_eye_euler_deg: [2.0, -6.0],
            right_eye_euler_deg: [3.0, -5.0],
            ..Default::default()
        };
        anat.head_quat = kestrel_proto::euler_deg_to_quat(anat.head_euler_deg);
        anat.arkit[A::EyeBlinkRight.index()] = 0.85;
        anat.vrm[6] = 0.85;
        anat.pose_upper[1] = [0.18, 0.0, 0.0];
        anat.pose_upper[2] = [-0.18, 0.0, 0.0];
        anat.pose_upper[4] = [-0.30, -0.20, 0.0];
        anat.pose_upper[6] = [-0.24, 0.05, 0.12];
        anat.right_hand[0] = [-0.24, 0.05, 0.12];
        anat.right_hand[5] = [-0.22, 0.12, 0.14];
        anat.right_hand[9] = [-0.24, 0.13, 0.12];
        anat.right_hand[13] = [-0.26, 0.12, 0.11];
        anat.right_hand[17] = [-0.28, 0.10, 0.10];

        let mut mirrored = anat;
        kestrel_proto::mirror_frame_in_place(&mut mirrored);
        assert_ne!(mirrored.flags & kestrel_proto::KESTREL_FLAG_MIRRORED, 0);

        let pkt_a = encode_warudo_packet(&anat);
        let pkt_b = encode_warudo_packet(&mirrored);
        assert_eq!(
            pkt_a, pkt_b,
            "KSRW packet must stay invariant when KESTREL_FLAG_MIRRORED is toggled"
        );
        // Forward +Z head_pos[2] = +0.08 stays +0.08 in KSRW HeadPosition.z (offset 56).
        let hz = f32::from_le_bytes(pkt_a[56..60].try_into().unwrap());
        assert!(
            (hz - 0.08).abs() < 1e-5,
            "expected HeadPosition.z=+0.08, got {hz}"
        );

        let ifm_a = format_ifacial_packet(&anat);
        let ifm_b = format_ifacial_packet(&mirrored);
        assert_eq!(
            ifm_a, ifm_b,
            "iFacialMocap packet must stay invariant when KESTREL_FLAG_MIRRORED is toggled"
        );
        assert!(
            ifm_a.contains("=head#-15.00,-12.00,-4.00,0.0400,0.0100,0.0800|"),
            "unexpected iFacialMocap head pose: {ifm_a}"
        );
    }

    #[test]
    fn vmc_head_uses_unity_left_handed_pos_and_quat_and_emits_eye_bones() {
        let f = KestrelFrame {
            flags: KESTREL_FLAG_FACE_VALID,
            head_pos: [0.06, 0.03, 0.10],
            head_euler_deg: [15.0, -20.0, 5.0],
            left_eye_euler_deg: [4.0, -8.0],
            right_eye_euler_deg: [4.0, -8.0],
            ..Default::default()
        };
        let bones = parse_vmc_bones(&encode_vmc_bundle(&f, VmcBlendMode::VrmOnly));
        let (hp, hq) = bones["Head"];
        assert!((hp[0] - (-0.06)).abs() < 1e-5);
        assert!((hp[1] - 0.03).abs() < 1e-5);
        assert!((hp[2] - 0.10).abs() < 1e-5);
        // Pitch up (+15 deg in Kestrel) maps to Unity -15 deg around X -> negative qx.
        assert!(
            hq[0] < -0.10,
            "expected negative Unity qx for pitch-up, got {hq:?}"
        );
        assert!(bones.contains_key("LeftEye") && bones.contains_key("RightEye"));
    }
}
