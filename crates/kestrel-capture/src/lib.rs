//! Native Windows Media Foundation 60 fps webcam capture, optional Laminar passthrough,
//! and local WASAPI microphone formant analysis for audio-assisted lip sync.

pub mod laminar_bridge;
pub mod mf_camera;
pub mod wasapi_mic;

pub use laminar_bridge::LaminarPassthrough;
pub use mf_camera::{enumerate_cameras, CameraCapture, CameraDevice, CapturedFrame};
pub use wasapi_mic::{AudioLipDsp, AudioLipFeatures, AudioVoiceProfile, WasapiMicAnalyzer};
