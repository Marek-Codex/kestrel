//! iFacialMocap UDP protocol sender (port 49983).
//! Drops straight into Warudo, VTube Studio, VBridger, VSeeFace, VNyan, and Blender.

use kestrel_proto::{KestrelFrame, ARKIT_NAMES};
use std::fmt::Write;
use std::net::{SocketAddr, UdpSocket};

pub const DEFAULT_IFACIAL_ADDR: &str = "127.0.0.1:49983";

/// Formats an exact iFacialMocap ASCII UDP datagram from a `KestrelFrame`.
/// Always canonicalizes to anatomical (unmirrored) space and matches iPhone ARKit /
/// iFacialMocap sign conventions (`-pitch, +yaw, -roll`, `-eye_pitch, +eye_yaw`).
pub fn format_ifacial_packet(frame: &KestrelFrame) -> String {
    let anat = kestrel_proto::ensure_unmirrored_frame(frame);
    let frame = &anat;
    let mut s = String::with_capacity(1024);
    for (i, &name) in ARKIT_NAMES.iter().enumerate() {
        let pct = (frame.arkit[i].clamp(0.0, 1.0) * 100.0).round() as i32;
        let _ = write!(s, "{name}-{pct}|");
    }
    let pitch = -frame.head_euler_deg[0];
    let yaw = frame.head_euler_deg[1];
    let roll = -frame.head_euler_deg[2];
    let [tx, ty, tz] = frame.head_pos;
    let _ = write!(
        s,
        "=head#{pitch:.2},{yaw:.2},{roll:.2},{tx:.4},{ty:.4},{tz:.4}|"
    );
    let rp = -frame.right_eye_euler_deg[0];
    let ry = frame.right_eye_euler_deg[1];
    let lp = -frame.left_eye_euler_deg[0];
    let ly = frame.left_eye_euler_deg[1];
    let _ = write!(
        s,
        "rightEye#{rp:.2},{ry:.2},0.00|leftEye#{lp:.2},{ly:.2},0.00|"
    );
    s
}

pub struct IFacialMocapSender {
    sock: UdpSocket,
    target: SocketAddr,
}

impl IFacialMocapSender {
    pub fn new(addr: &str) -> Result<Self, String> {
        let target: SocketAddr = addr
            .parse()
            .map_err(|e| format!("Invalid iFacialMocap address '{addr}': {e}"))?;
        let sock = UdpSocket::bind("0.0.0.0:0").map_err(|e| format!("UDP bind failed: {e}"))?;
        Ok(Self { sock, target })
    }

    pub fn send(&self, frame: &KestrelFrame) -> Result<usize, String> {
        let pkt = format_ifacial_packet(frame);
        self.sock
            .send_to(pkt.as_bytes(), self.target)
            .map_err(|e| format!("UDP send_to failed: {e}"))
    }
}
