//! Zero-dependency network protocol outputs for Kestrel:
//! iFacialMocap UDP (`49983`), VMC OSC (`39539`), VTube Studio WebSocket API (`8001`),
//! and VRChat OSC / VRCFaceTracking v2 (`9000`).

pub mod ifacialmocap;
pub mod vmc;
pub mod vrchat;
pub mod vts;

pub use ifacialmocap::{format_ifacial_packet, IFacialMocapSender, DEFAULT_IFACIAL_ADDR};
pub use vmc::{
    encode_osc_bundle, encode_osc_message, encode_vmc_bundle, quat_from_dirs, VmcBlendMode,
    VmcSender, DEFAULT_VMC_ADDR,
};
pub use vrchat::{encode_vrchat_bundle, VrchatOscSender, DEFAULT_VRC_ADDR};
pub use vts::{
    build_auth_request, build_auth_token_request, build_inject_parameters_json, VtsClient,
    DEFAULT_VTS_WS_URL,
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
            s.contains("=head#5.50,-12.25,1.00,"),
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
}
