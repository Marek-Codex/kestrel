//! VRChat OSC & VRCFaceTracking v2 parameter sender (`127.0.0.1:9000`).
//! Sends 4-byte aligned OSC 1.0 `#bundle` packets containing native VRChat eye tracking
//! addresses and core VRCFaceTracking v2 facial expression parameters.

use crate::vmc::{encode_osc_bundle, encode_osc_message, OscArg};
use kestrel_proto::{ArKitBlendshape as A, KestrelFrame};
use std::net::{SocketAddr, UdpSocket};

pub const DEFAULT_VRC_ADDR: &str = "127.0.0.1:9000";

pub fn encode_vrchat_bundle(frame: &KestrelFrame) -> Vec<u8> {
    let ak = &frame.arkit;
    let blink_l = ak[A::EyeBlinkLeft.index()].clamp(0.0, 1.0);
    let blink_r = ak[A::EyeBlinkRight.index()].clamp(0.0, 1.0);
    let lid_l = (1.0 - blink_l).clamp(0.0, 1.0);
    let lid_r = (1.0 - blink_r).clamp(0.0, 1.0);
    let smile_frown_l =
        (ak[A::MouthSmileLeft.index()] - ak[A::MouthFrownLeft.index()]).clamp(-1.0, 1.0);
    let smile_frown_r =
        (ak[A::MouthSmileRight.index()] - ak[A::MouthFrownRight.index()]).clamp(-1.0, 1.0);

    let msgs = vec![
        // Native VRChat eye tracking endpoints
        encode_osc_message(
            "/tracking/eye/LeftRightPitchYaw",
            &[
                OscArg::Float(frame.left_eye_euler_deg[0].clamp(-35.0, 35.0)),
                OscArg::Float(frame.left_eye_euler_deg[1].clamp(-35.0, 35.0)),
                OscArg::Float(frame.right_eye_euler_deg[0].clamp(-35.0, 35.0)),
                OscArg::Float(frame.right_eye_euler_deg[1].clamp(-35.0, 35.0)),
            ],
        ),
        encode_osc_message(
            "/tracking/eye/EyesClosedAmount",
            &[OscArg::Float(0.5 * (blink_l + blink_r))],
        ),
        // Core VRCFaceTracking v2 avatar parameters + simple MouthOpen fallback
        encode_osc_message(
            "/avatar/parameters/v2/JawOpen",
            &[OscArg::Float(ak[A::JawOpen.index()].clamp(0.0, 1.0))],
        ),
        encode_osc_message(
            "/avatar/parameters/MouthOpen",
            &[OscArg::Float(ak[A::JawOpen.index()].clamp(0.0, 1.0))],
        ),
        encode_osc_message("/avatar/parameters/v2/EyeLidLeft", &[OscArg::Float(lid_l)]),
        encode_osc_message("/avatar/parameters/v2/EyeLidRight", &[OscArg::Float(lid_r)]),
        encode_osc_message(
            "/avatar/parameters/v2/EyeSquintLeft",
            &[OscArg::Float(ak[A::EyeSquintLeft.index()].clamp(0.0, 1.0))],
        ),
        encode_osc_message(
            "/avatar/parameters/v2/EyeSquintRight",
            &[OscArg::Float(ak[A::EyeSquintRight.index()].clamp(0.0, 1.0))],
        ),
        encode_osc_message(
            "/avatar/parameters/v2/SmileFrownLeft",
            &[OscArg::Float(smile_frown_l)],
        ),
        encode_osc_message(
            "/avatar/parameters/v2/SmileFrownRight",
            &[OscArg::Float(smile_frown_r)],
        ),
        encode_osc_message(
            "/avatar/parameters/v2/LipFunnel",
            &[OscArg::Float(ak[A::MouthFunnel.index()].clamp(0.0, 1.0))],
        ),
        encode_osc_message(
            "/avatar/parameters/v2/LipPucker",
            &[OscArg::Float(ak[A::MouthPucker.index()].clamp(0.0, 1.0))],
        ),
        encode_osc_message(
            "/avatar/parameters/v2/BrowInnerUp",
            &[OscArg::Float(ak[A::BrowInnerUp.index()].clamp(0.0, 1.0))],
        ),
        encode_osc_message(
            "/avatar/parameters/v2/BrowDownLeft",
            &[OscArg::Float(ak[A::BrowDownLeft.index()].clamp(0.0, 1.0))],
        ),
        encode_osc_message(
            "/avatar/parameters/v2/BrowDownRight",
            &[OscArg::Float(ak[A::BrowDownRight.index()].clamp(0.0, 1.0))],
        ),
        encode_osc_message(
            "/avatar/parameters/v2/BrowOuterUpLeft",
            &[OscArg::Float(
                ak[A::BrowOuterUpLeft.index()].clamp(0.0, 1.0),
            )],
        ),
        encode_osc_message(
            "/avatar/parameters/v2/BrowOuterUpRight",
            &[OscArg::Float(
                ak[A::BrowOuterUpRight.index()].clamp(0.0, 1.0),
            )],
        ),
        encode_osc_message(
            "/avatar/parameters/v2/EyeWideLeft",
            &[OscArg::Float(ak[A::EyeWideLeft.index()].clamp(0.0, 1.0))],
        ),
        encode_osc_message(
            "/avatar/parameters/v2/EyeWideRight",
            &[OscArg::Float(ak[A::EyeWideRight.index()].clamp(0.0, 1.0))],
        ),
        encode_osc_message(
            "/avatar/parameters/v2/MouthStretchLeft",
            &[OscArg::Float(
                ak[A::MouthStretchLeft.index()].clamp(0.0, 1.0),
            )],
        ),
        encode_osc_message(
            "/avatar/parameters/v2/MouthStretchRight",
            &[OscArg::Float(
                ak[A::MouthStretchRight.index()].clamp(0.0, 1.0),
            )],
        ),
        encode_osc_message(
            "/avatar/parameters/v2/MouthUpperUpLeft",
            &[OscArg::Float(
                ak[A::MouthUpperUpLeft.index()].clamp(0.0, 1.0),
            )],
        ),
        encode_osc_message(
            "/avatar/parameters/v2/MouthUpperUpRight",
            &[OscArg::Float(
                ak[A::MouthUpperUpRight.index()].clamp(0.0, 1.0),
            )],
        ),
        encode_osc_message(
            "/avatar/parameters/v2/MouthLowerDownLeft",
            &[OscArg::Float(
                ak[A::MouthLowerDownLeft.index()].clamp(0.0, 1.0),
            )],
        ),
        encode_osc_message(
            "/avatar/parameters/v2/MouthLowerDownRight",
            &[OscArg::Float(
                ak[A::MouthLowerDownRight.index()].clamp(0.0, 1.0),
            )],
        ),
        encode_osc_message(
            "/avatar/parameters/v2/NoseSneerLeft",
            &[OscArg::Float(ak[A::NoseSneerLeft.index()].clamp(0.0, 1.0))],
        ),
        encode_osc_message(
            "/avatar/parameters/v2/NoseSneerRight",
            &[OscArg::Float(ak[A::NoseSneerRight.index()].clamp(0.0, 1.0))],
        ),
        encode_osc_message(
            "/avatar/parameters/v2/CheekPuff",
            &[OscArg::Float(ak[A::CheekPuff.index()].clamp(0.0, 1.0))],
        ),
        encode_osc_message(
            "/avatar/parameters/v2/TongueOut",
            &[OscArg::Float(ak[A::TongueOut.index()].clamp(0.0, 1.0))],
        ),
    ];

    encode_osc_bundle(&msgs)
}

pub struct VrchatOscSender {
    sock: UdpSocket,
    target: SocketAddr,
}

impl VrchatOscSender {
    pub fn new(addr: &str) -> Result<Self, String> {
        let target: SocketAddr = addr
            .parse()
            .map_err(|e| format!("Invalid VRChat OSC address '{addr}': {e}"))?;
        let sock = UdpSocket::bind("0.0.0.0:0").map_err(|e| format!("UDP bind failed: {e}"))?;
        Ok(Self { sock, target })
    }

    pub fn send(&self, frame: &KestrelFrame) -> Result<usize, String> {
        let pkt = encode_vrchat_bundle(frame);
        self.sock
            .send_to(&pkt, self.target)
            .map_err(|e| format!("VRChat OSC send_to failed: {e}"))
    }
}
