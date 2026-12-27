//! Zero-dependency local WASAPI microphone formant & viseme analyzer for audio-assisted lip sync.
//! Runs 100% locally in real time; never records, stores, or transmits audio.

use std::f32::consts::PI;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;
use windows::Win32::Media::Audio::{
    eCapture, eConsole, IAudioCaptureClient, IAudioClient, IMMDeviceEnumerator, MMDeviceEnumerator,
    AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, WAVEFORMATEX, WAVEFORMATEXTENSIBLE,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
    COINIT_MULTITHREADED,
};

#[derive(Debug, Clone, Copy, Default)]
pub struct AudioLipFeatures {
    pub active: bool,
    pub speaking: bool,
    pub rms_level: f32,
    pub jaw_open: f32,
    pub mouth_funnel: f32,
    pub mouth_pucker: f32,
    pub mouth_stretch: f32,
    pub consonant_press: f32,
    /// Raw RMS and per-band formant energies used by phonetic calibration.
    pub raw_rms: f32,
    pub r_f1: f32,
    pub r_f2: f32,
    pub r_sib: f32,
}

/// Personalized voice formant reference profile captured during phonetic calibration.
#[derive(Debug, Clone, Copy)]
pub struct AudioVoiceProfile {
    pub calibrated: bool,
    pub silence_calibrated: bool,
    pub silence_rms_ref: f32,
    pub voice_rms_ref: f32,
    pub ah_f1_ref: f32,
    pub ee_f2_f1_ratio: f32,
    pub oo_f1_frac: f32,
    pub sss_sib_frac: f32,
}

impl Default for AudioVoiceProfile {
    fn default() -> Self {
        Self {
            calibrated: false,
            silence_calibrated: false,
            silence_rms_ref: 0.004,
            voice_rms_ref: 0.12,
            ah_f1_ref: 0.14,
            ee_f2_f1_ratio: 1.35,
            oo_f1_frac: 0.68,
            sss_sib_frac: 0.52,
        }
    }
}

/// Two-pole Chamberlin state-variable bandpass filter for lightweight formant extraction.
#[derive(Debug, Clone, Copy, Default)]
struct SvfBand {
    low: f32,
    band: f32,
}

impl SvfBand {
    #[inline]
    fn process(&mut self, x: f32, f: f32, q_damp: f32) -> f32 {
        self.low += f * self.band;
        let high = x - self.low - q_damp * self.band;
        self.band += f * high;
        // Guard against numerical blow-up on malformed samples.
        if !self.low.is_finite() || !self.band.is_finite() {
            self.low = 0.0;
            self.band = 0.0;
            return 0.0;
        }
        self.band
    }
}

/// Pure-Rust real-time 3-band speech formant analyzer driving smooth viseme weights.
pub struct AudioLipDsp {
    f1: SvfBand,  // ~220..850 Hz (vocal tract openness / F1)
    f2: SvfBand,  // ~1100..2500 Hz (front vowel brightness / F2)
    sib: SvfBand, // ~3400..7500 Hz (sibilant & fricative consonants)
    noise_floor: f32,
    env_rms: f32,
    env_jaw: f32,
    env_funnel: f32,
    env_pucker: f32,
    env_stretch: f32,
    env_consonant: f32,
    voice_profile: AudioVoiceProfile,
}

impl Default for AudioLipDsp {
    fn default() -> Self {
        Self::new()
    }
}

impl AudioLipDsp {
    pub fn new() -> Self {
        Self {
            f1: SvfBand::default(),
            f2: SvfBand::default(),
            sib: SvfBand::default(),
            noise_floor: 0.004,
            env_rms: 0.0,
            env_jaw: 0.0,
            env_funnel: 0.0,
            env_pucker: 0.0,
            env_stretch: 0.0,
            env_consonant: 0.0,
            voice_profile: AudioVoiceProfile::default(),
        }
    }

    pub fn set_voice_profile(&mut self, profile: AudioVoiceProfile) {
        if profile.silence_calibrated
            && (!self.voice_profile.silence_calibrated
                || (profile.silence_rms_ref - self.voice_profile.silence_rms_ref).abs() > 1e-5)
        {
            self.noise_floor = profile.silence_rms_ref.clamp(0.0005, 0.08);
        }
        self.voice_profile = profile;
    }

    #[inline]
    fn follow(cur: f32, target: f32, dt_sec: f32, attack_sec: f32, release_sec: f32) -> f32 {
        let tau = if target > cur {
            attack_sec
        } else {
            release_sec
        };
        let alpha = 1.0 - (-dt_sec / tau.max(1e-3)).exp();
        cur + (target - cur) * alpha
    }

    pub fn analyze_mono_pcm_chunk(
        &mut self,
        samples: &[f32],
        sample_rate: f32,
    ) -> AudioLipFeatures {
        if samples.is_empty() || sample_rate < 8_000.0 {
            return AudioLipFeatures {
                active: true,
                ..Default::default()
            };
        }

        let sr = sample_rate.max(8_000.0);
        // Chamberlin stability requires f <= ~1.2 (center frequency comfortably < sr / 6).
        let svf_f = |fc: f32| (2.0 * (PI * fc.min(sr * 0.22) / sr).sin()).clamp(0.01, 1.15);
        let f_f1 = svf_f(520.0);
        let q_f1 = 0.85;
        let f_f2 = svf_f(1750.0);
        let q_f2 = 0.72;
        let f_sib = svf_f(4900.0);
        let q_sib = 0.65;

        let mut sum_sq = 0.0f32;
        let mut e_f1 = 0.0f32;
        let mut e_f2 = 0.0f32;
        let mut e_sib = 0.0f32;

        for &raw in samples {
            let x = if raw.is_finite() {
                raw.clamp(-1.0, 1.0)
            } else {
                0.0
            };
            sum_sq += x * x;
            let b1 = self.f1.process(x, f_f1, q_f1);
            let b2 = self.f2.process(x, f_f2, q_f2);
            let bs = self.sib.process(x, f_sib, q_sib);
            e_f1 += b1 * b1;
            e_f2 += b2 * b2;
            e_sib += bs * bs;
        }

        let inv_n = 1.0 / samples.len() as f32;
        let dt = (samples.len() as f32 / sr).clamp(0.002, 0.2);
        let rms = (sum_sq * inv_n).sqrt();
        let r_f1 = (e_f1 * inv_n).sqrt();
        let r_f2 = (e_f2 * inv_n).sqrt();
        let r_sib = (e_sib * inv_n).sqrt();

        let vp = self.voice_profile;
        // Adaptive noise floor: drop quickly when quieter, creep up very slowly during steady hum.
        if vp.silence_calibrated {
            let floor_min = (vp.silence_rms_ref * 0.5).max(0.0004);
            let floor_max = (vp.silence_rms_ref * 1.8).max(0.002);
            if rms < self.noise_floor {
                self.noise_floor =
                    (self.noise_floor * 0.85 + rms * 0.15).clamp(floor_min, floor_max);
            } else if rms < self.noise_floor * 2.1 {
                self.noise_floor = (self.noise_floor + (rms - self.noise_floor) * (dt * 0.08))
                    .clamp(floor_min, floor_max);
            }
        } else if rms < self.noise_floor {
            self.noise_floor = self.noise_floor * 0.85 + rms * 0.15;
        } else if rms < self.noise_floor * 2.1 {
            self.noise_floor =
                (self.noise_floor + (rms - self.noise_floor) * (dt * 0.08)).clamp(0.001, 0.045);
        }
        let gate = if vp.silence_calibrated {
            let min_gate = (vp.silence_rms_ref * 2.6).clamp(0.003, 0.12);
            (self.noise_floor * 2.6).max(min_gate)
        } else {
            (self.noise_floor * 2.8).max(0.012)
        };
        let speech_denom = if vp.calibrated {
            (vp.voice_rms_ref * 1.15).clamp(0.05, 0.30)
        } else {
            0.14
        };
        let speech_env = ((rms - gate) / speech_denom).clamp(0.0, 1.0);
        let speaking = rms > gate * 1.05;

        let total_band = (r_f1 + r_f2 + r_sib).max(1e-5);
        let frac_f1 = (r_f1 / total_band).clamp(0.0, 1.0);
        let frac_f2 = (r_f2 / total_band).clamp(0.0, 1.0);
        let frac_sib = (r_sib / total_band).clamp(0.0, 1.0);

        let f2_over_f1 = r_f2 / (r_f1 + 1e-4);

        let (t_jaw, t_funnel, t_pucker, t_stretch, t_cons) = if speaking {
            // Sibilants ('S', 'F', 'T', 'Sh') close the jaw slightly and tighten lips.
            let sib_thresh = if vp.calibrated {
                (vp.sss_sib_frac * 0.55).clamp(0.18, 0.45)
            } else {
                0.30
            };
            let cons =
                ((frac_sib - sib_thresh) / 0.35).clamp(0.0, 1.0) * (speech_env * 1.15).min(1.0);
            // Front vowels ('I', 'E') show strong F2 relative to F1.
            let (ee_thresh, ee_span) = if vp.calibrated {
                (
                    (vp.ee_f2_f1_ratio * 0.55).clamp(0.35, 1.20),
                    (vp.ee_f2_f1_ratio * 0.65).clamp(0.45, 1.60),
                )
            } else {
                (0.65, 1.10)
            };
            let stretch = ((f2_over_f1 - ee_thresh) / ee_span).clamp(0.0, 1.0)
                * speech_env
                * (1.0 - 0.65 * cons);
            // Rounded vowels ('O', 'U') carry strong F1 with subdued F2 and sibilants.
            let roundness =
                (frac_f1 * (1.0 - (f2_over_f1 * 0.85).min(1.0)) * (1.0 - frac_sib * 1.1))
                    .clamp(0.0, 1.0);
            let funnel = (roundness * 1.45 * speech_env).clamp(0.0, 0.85);
            let pucker =
                (roundness * (1.0 - 0.45 * speech_env) * 1.35 * speech_env).clamp(0.0, 0.75);
            // Open vowel energy drives jaw opening ('Ah' / 'Oh').
            let ah_denom = if vp.calibrated {
                (vp.ah_f1_ref * 1.05).clamp(0.04, 0.32)
            } else {
                0.16
            };
            let open_drive = ((r_f1 - gate * 0.65) / ah_denom).clamp(0.0, 1.0);
            let jaw = (open_drive * (0.45 + 0.55 * frac_f1) * (1.0 - 0.55 * cons)).clamp(0.0, 0.92);
            let _ = frac_f2;
            (jaw, funnel, pucker, stretch, cons)
        } else {
            (0.0, 0.0, 0.0, 0.0, 0.0)
        };

        self.env_rms = Self::follow(self.env_rms, (rms * 5.0).clamp(0.0, 1.0), dt, 0.015, 0.080);
        self.env_jaw = Self::follow(self.env_jaw, t_jaw, dt, 0.016, 0.068);
        self.env_funnel = Self::follow(self.env_funnel, t_funnel, dt, 0.020, 0.075);
        self.env_pucker = Self::follow(self.env_pucker, t_pucker, dt, 0.022, 0.075);
        self.env_stretch = Self::follow(self.env_stretch, t_stretch, dt, 0.018, 0.070);
        self.env_consonant = Self::follow(self.env_consonant, t_cons, dt, 0.012, 0.050);

        AudioLipFeatures {
            active: true,
            speaking: speaking || self.env_jaw > 0.04 || self.env_consonant > 0.06,
            rms_level: self.env_rms,
            jaw_open: self.env_jaw,
            mouth_funnel: self.env_funnel,
            mouth_pucker: self.env_pucker,
            mouth_stretch: self.env_stretch,
            consonant_press: self.env_consonant,
            raw_rms: rms,
            r_f1,
            r_f2,
            r_sib,
        }
    }
}

/// Live default-microphone WASAPI shared-mode analyzer running on a dedicated thread.
pub struct WasapiMicAnalyzer {
    stop: Arc<AtomicBool>,
    latest: Arc<Mutex<AudioLipFeatures>>,
    profile: Arc<Mutex<AudioVoiceProfile>>,
    last_error: Arc<Mutex<Option<String>>>,
    thread: Option<JoinHandle<()>>,
}

impl WasapiMicAnalyzer {
    pub fn start() -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let latest = Arc::new(Mutex::new(AudioLipFeatures::default()));
        let profile = Arc::new(Mutex::new(AudioVoiceProfile::default()));
        let last_error = Arc::new(Mutex::new(None));

        let stop_c = stop.clone();
        let latest_c = latest.clone();
        let profile_c = profile.clone();
        let err_c = last_error.clone();

        let thread = thread::Builder::new()
            .name("kestrel-wasapi-mic".to_string())
            .spawn(move || {
                run_wasapi_loop(stop_c, latest_c, profile_c, err_c);
            })
            .ok();

        Self {
            stop,
            latest,
            profile,
            last_error,
            thread,
        }
    }

    pub fn set_voice_profile(&self, profile: AudioVoiceProfile) {
        *self.profile.lock().unwrap() = profile;
    }

    pub fn latest(&self) -> AudioLipFeatures {
        *self.latest.lock().unwrap()
    }

    pub fn last_error(&self) -> Option<String> {
        self.last_error.lock().unwrap().clone()
    }
}

impl Drop for WasapiMicAnalyzer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(h) = self.thread.take() {
            let _ = h.join();
        }
    }
}

const WAVE_FORMAT_PCM: u16 = 1;
const WAVE_FORMAT_IEEE_FLOAT: u16 = 3;
const WAVE_FORMAT_EXTENSIBLE: u16 = 0xFFFE;

fn decode_mix_format(fmt_ptr: *const WAVEFORMATEX) -> Option<(u32, usize, bool, bool)> {
    if fmt_ptr.is_null() {
        return None;
    }
    unsafe {
        // WAVEFORMATEX is #[repr(C, packed)] — always use unaligned reads via addr_of!.
        let tag = std::ptr::addr_of!((*fmt_ptr).wFormatTag).read_unaligned();
        let channels = std::ptr::addr_of!((*fmt_ptr).nChannels).read_unaligned() as usize;
        let sample_rate = std::ptr::addr_of!((*fmt_ptr).nSamplesPerSec).read_unaligned();
        let bits = std::ptr::addr_of!((*fmt_ptr).wBitsPerSample).read_unaligned();
        if channels == 0 || sample_rate == 0 {
            return None;
        }
        let is_float = match tag {
            WAVE_FORMAT_IEEE_FLOAT => bits == 32,
            WAVE_FORMAT_PCM => false,
            WAVE_FORMAT_EXTENSIBLE => {
                let ext_ptr = fmt_ptr as *const WAVEFORMATEXTENSIBLE;
                let sub = std::ptr::addr_of!((*ext_ptr).SubFormat).read_unaligned();
                sub.data1 == 3 && bits == 32
            }
            _ => false,
        };
        let is_pcm16 = (tag == WAVE_FORMAT_PCM && bits == 16)
            || (tag == WAVE_FORMAT_EXTENSIBLE && {
                let ext_ptr = fmt_ptr as *const WAVEFORMATEXTENSIBLE;
                let sub = std::ptr::addr_of!((*ext_ptr).SubFormat).read_unaligned();
                sub.data1 == 1 && bits == 16
            });
        if !is_float && !is_pcm16 {
            return None;
        }
        Some((sample_rate, channels, is_float, is_pcm16))
    }
}

fn run_wasapi_loop(
    stop: Arc<AtomicBool>,
    latest: Arc<Mutex<AudioLipFeatures>>,
    profile: Arc<Mutex<AudioVoiceProfile>>,
    last_error: Arc<Mutex<Option<String>>>,
) {
    struct ComGuard(bool);
    impl Drop for ComGuard {
        fn drop(&mut self) {
            if self.0 {
                unsafe { CoUninitialize() };
            }
        }
    }

    let _com = unsafe { ComGuard(CoInitializeEx(None, COINIT_MULTITHREADED).is_ok()) };

    while !stop.load(Ordering::Acquire) {
        let session_res = run_wasapi_session(&stop, &latest, &profile, &last_error);
        if let Err(e) = session_res {
            *last_error.lock().unwrap() = Some(e);
            *latest.lock().unwrap() = AudioLipFeatures::default();
        }
        for _ in 0..30 {
            if stop.load(Ordering::Acquire) {
                return;
            }
            thread::sleep(Duration::from_millis(100));
        }
    }
}

fn run_wasapi_session(
    stop: &AtomicBool,
    latest: &Mutex<AudioLipFeatures>,
    profile: &Mutex<AudioVoiceProfile>,
    last_error: &Mutex<Option<String>>,
) -> Result<(), String> {
    unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                .map_err(|e| format!("MMDeviceEnumerator failed: {e}"))?;
        let device = enumerator
            .GetDefaultAudioEndpoint(eCapture, eConsole)
            .map_err(|e| format!("No default mic endpoint: {e}"))?;
        let client: IAudioClient = device
            .Activate(CLSCTX_ALL, None)
            .map_err(|e| format!("IAudioClient activate failed: {e}"))?;
        let mix_fmt_ptr = client
            .GetMixFormat()
            .map_err(|e| format!("GetMixFormat failed: {e}"))?;

        let parsed = decode_mix_format(mix_fmt_ptr);
        let init_res = client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            0,
            400_000, // 40 ms buffer in 100ns units
            0,
            mix_fmt_ptr,
            None,
        );
        CoTaskMemFree(Some(mix_fmt_ptr as *const _));

        let (sample_rate, channels, is_float, is_pcm16) =
            parsed.ok_or_else(|| "Unsupported microphone mix format".to_string())?;
        init_res.map_err(|e| format!("IAudioClient Initialize failed: {e}"))?;

        let capture: IAudioCaptureClient = client
            .GetService()
            .map_err(|e| format!("GetService(IAudioCaptureClient) failed: {e}"))?;
        client
            .Start()
            .map_err(|e| format!("IAudioClient Start failed: {e}"))?;

        *last_error.lock().unwrap() = None;
        let mut dsp = AudioLipDsp::new();
        let mut mono_buf: Vec<f32> = Vec::with_capacity(2048);

        while !stop.load(Ordering::Acquire) {
            let mut pkt_len = match capture.GetNextPacketSize() {
                Ok(n) => n,
                Err(e) => {
                    let _ = client.Stop();
                    return Err(format!("Mic capture error: {e}"));
                }
            };
            if pkt_len == 0 {
                thread::sleep(Duration::from_millis(8));
                continue;
            }
            while pkt_len > 0 && !stop.load(Ordering::Acquire) {
                let mut data_ptr: *mut u8 = std::ptr::null_mut();
                let mut frames_avail = 0u32;
                let mut flags = 0u32;
                if capture
                    .GetBuffer(&mut data_ptr, &mut frames_avail, &mut flags, None, None)
                    .is_err()
                {
                    let _ = client.Stop();
                    return Err("Mic buffer read failed".to_string());
                }
                let n_frames = frames_avail as usize;
                mono_buf.clear();
                mono_buf.reserve(n_frames);
                if (flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32) != 0 || data_ptr.is_null() {
                    mono_buf.resize(n_frames, 0.0);
                } else if is_float {
                    let inv_ch = 1.0 / channels as f32;
                    for fi in 0..n_frames {
                        let mut sum = 0.0f32;
                        for ch in 0..channels {
                            let off = (fi * channels + ch) * 4;
                            let s = std::ptr::read_unaligned(data_ptr.add(off) as *const f32);
                            sum += s;
                        }
                        mono_buf.push(sum * inv_ch);
                    }
                } else if is_pcm16 {
                    let inv_ch = 1.0 / (channels as f32 * 32768.0);
                    for fi in 0..n_frames {
                        let mut sum = 0.0f32;
                        for ch in 0..channels {
                            let off = (fi * channels + ch) * 2;
                            let s = std::ptr::read_unaligned(data_ptr.add(off) as *const i16);
                            sum += s as f32;
                        }
                        mono_buf.push(sum * inv_ch);
                    }
                }
                let _ = capture.ReleaseBuffer(frames_avail);

                if !mono_buf.is_empty() {
                    let vp = *profile.lock().unwrap();
                    dsp.set_voice_profile(vp);
                    let feat = dsp.analyze_mono_pcm_chunk(&mono_buf, sample_rate as f32);
                    *latest.lock().unwrap() = feat;
                }
                pkt_len = capture.GetNextPacketSize().unwrap_or(0);
            }
        }
        let _ = client.Stop();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synth_sine(freq_hz: f32, amp: f32, sr: f32, frames: usize, phase0: f32) -> Vec<f32> {
        (0..frames)
            .map(|i| amp * (phase0 + 2.0 * PI * freq_hz * i as f32 / sr).sin())
            .collect()
    }

    #[test]
    fn audio_lip_dsp_detects_vowels_sibilants_and_rejects_silence() {
        let sr = 48_000.0;
        let chunk = 480; // 10 ms

        // Silence stays gated off.
        let mut dsp = AudioLipDsp::new();
        let silence = vec![0.0f32; chunk];
        let mut feat = AudioLipFeatures::default();
        for _ in 0..15 {
            feat = dsp.analyze_mono_pcm_chunk(&silence, sr);
        }
        assert!(!feat.speaking);
        assert!(feat.jaw_open < 0.01);
        assert!(feat.consonant_press < 0.01);

        // Low F1 500 Hz vowel ("Ah") opens jaw clearly.
        let mut dsp_ah = AudioLipDsp::new();
        for k in 0..20 {
            let buf = synth_sine(
                500.0,
                0.22,
                sr,
                chunk,
                (k * chunk) as f32 * 2.0 * PI * 500.0 / sr,
            );
            feat = dsp_ah.analyze_mono_pcm_chunk(&buf, sr);
        }
        assert!(feat.speaking);
        assert!(
            feat.jaw_open > 0.30,
            "expected jaw_open > 0.30, got {}",
            feat.jaw_open
        );

        // Front vowel 400 Hz + strong 2100 Hz ("Ee") yields higher stretch than pure 500 Hz.
        let ah_stretch = feat.mouth_stretch;
        let mut dsp_ee = AudioLipDsp::new();
        for k in 0..20 {
            let mut buf = synth_sine(
                400.0,
                0.11,
                sr,
                chunk,
                (k * chunk) as f32 * 2.0 * PI * 400.0 / sr,
            );
            let f2 = synth_sine(
                2100.0,
                0.20,
                sr,
                chunk,
                (k * chunk) as f32 * 2.0 * PI * 2100.0 / sr,
            );
            for (dst, s) in buf.iter_mut().zip(f2.iter()) {
                *dst += *s;
            }
            feat = dsp_ee.analyze_mono_pcm_chunk(&buf, sr);
        }
        assert!(
            feat.mouth_stretch > ah_stretch + 0.15,
            "expected 'Ee' stretch {} > 'Ah' stretch {} + 0.15",
            feat.mouth_stretch,
            ah_stretch
        );

        // High 5200 Hz sibilant ("S") raises consonant_press strongly.
        let mut dsp_s = AudioLipDsp::new();
        for k in 0..20 {
            let buf = synth_sine(
                5200.0,
                0.20,
                sr,
                chunk,
                (k * chunk) as f32 * 2.0 * PI * 5200.0 / sr,
            );
            feat = dsp_s.analyze_mono_pcm_chunk(&buf, sr);
        }
        assert!(
            feat.consonant_press > 0.35,
            "expected consonant_press > 0.35, got {}",
            feat.consonant_press
        );
    }

    #[test]
    fn calibrated_silence_gates_noisy_room_and_unlocks_quiet_mic() {
        let sr = 48_000.0;
        let chunk = 480; // 10 ms

        // Noisy room: silence_rms_ref = 0.015 keeps hum (~0.020 RMS) gated, speech (~0.12) active.
        let mut dsp_noisy = AudioLipDsp::new();
        dsp_noisy.set_voice_profile(AudioVoiceProfile {
            calibrated: true,
            silence_calibrated: true,
            silence_rms_ref: 0.015,
            voice_rms_ref: 0.12,
            ..Default::default()
        });
        let mut feat = AudioLipFeatures::default();
        for k in 0..20 {
            let hum = synth_sine(
                500.0,
                0.020 * std::f32::consts::SQRT_2,
                sr,
                chunk,
                (k * chunk) as f32 * 2.0 * PI * 500.0 / sr,
            );
            feat = dsp_noisy.analyze_mono_pcm_chunk(&hum, sr);
        }
        assert!(
            !feat.speaking,
            "expected noisy room hum (~0.020 RMS) to stay gated, got {:?}",
            feat
        );
        for k in 0..20 {
            let speech = synth_sine(
                500.0,
                0.12 * std::f32::consts::SQRT_2,
                sr,
                chunk,
                (k * chunk) as f32 * 2.0 * PI * 500.0 / sr,
            );
            feat = dsp_noisy.analyze_mono_pcm_chunk(&speech, sr);
        }
        assert!(feat.speaking, "expected speech at 0.12 RMS to trigger");
        assert!(
            feat.jaw_open > 0.25,
            "expected jaw_open > 0.25, got {}",
            feat.jaw_open
        );

        // Quiet dynamic mic: silence_rms_ref = 0.0008 unlocks quiet speech (~0.008 RMS).
        let mut dsp_quiet = AudioLipDsp::new();
        dsp_quiet.set_voice_profile(AudioVoiceProfile {
            calibrated: true,
            silence_calibrated: true,
            silence_rms_ref: 0.0008,
            voice_rms_ref: 0.04,
            ah_f1_ref: 0.04,
            ..Default::default()
        });
        for k in 0..20 {
            let quiet_speech = synth_sine(
                500.0,
                0.008 * std::f32::consts::SQRT_2,
                sr,
                chunk,
                (k * chunk) as f32 * 2.0 * PI * 500.0 / sr,
            );
            feat = dsp_quiet.analyze_mono_pcm_chunk(&quiet_speech, sr);
        }
        assert!(
            feat.speaking,
            "expected quiet speech (~0.008 RMS) to unlock below legacy 0.012 gate"
        );
        assert!(
            feat.jaw_open > 0.15,
            "expected jaw_open > 0.15 on quiet mic, got {}",
            feat.jaw_open
        );
    }
}
