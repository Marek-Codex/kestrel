//! Anti-jank signal conditioning crate for Kestrel.

pub mod calibration;
pub mod config;
pub mod one_euro;
pub mod pipeline;

pub use calibration::{
    CalibrationProfile, CalibrationStep, CalibrationWizard, HandCalSample, HandCalibration,
    PhoneticCalibration, PhoneticStep, CALIBRATION_SCHEMA_VERSION,
};
pub use config::SignalConfig;
pub use one_euro::{OneEuroQuat, OneEuroScalar, OneEuroVec3};
pub use pipeline::{
    soft_knee_01, solve_vrm_expressions, AudioLipSample, RawTrackingSample, SignalProcessor,
};

#[cfg(test)]
mod tests {
    use super::*;
    use kestrel_proto::{ArKitBlendshape as A, VrmExpression as V, KESTREL_FLAG_BLINK_LOCKED};

    #[test]
    fn blink_never_spazzes_gaze_or_head_pitch() {
        let mut proc = SignalProcessor::default();
        let dt = 1.0 / 60.0;

        // Warm up with eyes open looking slightly right.
        for _ in 0..10 {
            let mut s = RawTrackingSample {
                face_valid: true,
                left_eye_euler_deg: [2.0, 14.0],
                right_eye_euler_deg: [2.0, 14.0],
                head_euler_deg: [0.0, 0.0, 0.0],
                ..Default::default()
            };
            s.arkit[A::EyeLookOutLeft.index()] = 0.6;
            let _ = proc.process(&s, dt);
        }

        // Sudden blink + crazy bogus gaze & pitch spike.
        let mut blink = RawTrackingSample {
            face_valid: true,
            left_eye_euler_deg: [-28.0, -25.0],
            right_eye_euler_deg: [-28.0, -25.0],
            head_euler_deg: [-22.0, 0.0, 0.0],
            ..Default::default()
        };
        blink.arkit[A::EyeBlinkLeft.index()] = 0.95;
        blink.arkit[A::EyeBlinkRight.index()] = 0.95;
        blink.arkit[A::EyeLookOutLeft.index()] = 0.0;

        let out = proc.process(&blink, dt);
        assert_ne!(out.flags & KESTREL_FLAG_BLINK_LOCKED, 0);
        // Gaze must stay near pre-blink direction instead of snapping to -28/-25.
        assert!(
            out.left_eye_euler_deg[0] > -5.0,
            "gaze pitch snapped: {:?}",
            out.left_eye_euler_deg
        );
        assert!(
            out.head_euler_deg[0] > -6.0,
            "head pitch snapped: {:?}",
            out.head_euler_deg
        );
    }

    #[test]
    fn chair_slouch_and_pitch_compensation_prevent_rbf() {
        let cfg = SignalConfig {
            deadzone: 0.0,
            mirror_x: false,
            ..Default::default()
        };
        let mut proc = SignalProcessor::new(cfg, CalibrationProfile::default());
        let dt = 1.0 / 60.0;

        let base = RawTrackingSample {
            face_valid: true,
            head_euler_deg: [0.0, 0.0, 0.0],
            ..Default::default()
        };
        let _ = proc.process(&base, dt);

        // User looks down 15 degrees at monitor; raw model hallucinates partial blink/frown.
        let mut down = RawTrackingSample {
            face_valid: true,
            head_euler_deg: [-15.0, 0.0, 0.0],
            ..Default::default()
        };
        down.arkit[A::EyeBlinkLeft.index()] = 0.14;
        down.arkit[A::MouthFrownLeft.index()] = 0.08;
        let out = proc.process(&down, dt);
        assert!(
            out.arkit[A::EyeBlinkLeft.index()] < 0.06,
            "RBF blink not compensated: {}",
            out.arkit[A::EyeBlinkLeft.index()]
        );
        assert!(
            out.arkit[A::MouthFrownLeft.index()] < 0.04,
            "RBF frown not compensated"
        );
    }

    #[test]
    fn squint_plus_blink_never_clips_past_unit_bound() {
        let cfg = SignalConfig {
            mirror_x: false,
            ..Default::default()
        };
        let mut proc = SignalProcessor::new(cfg, CalibrationProfile::default());
        let mut s = RawTrackingSample {
            face_valid: true,
            ..Default::default()
        };
        s.arkit[A::EyeBlinkLeft.index()] = 0.95;
        s.arkit[A::EyeSquintLeft.index()] = 0.95;
        s.arkit[A::CheekSquintLeft.index()] = 0.95;
        s.arkit[A::EyeWideLeft.index()] = 0.85;
        let out = proc.process(&s, 1.0 / 60.0);
        let b = out.arkit[A::EyeBlinkLeft.index()];
        let sq = out.arkit[A::EyeSquintLeft.index()];
        let ch = out.arkit[A::CheekSquintLeft.index()];
        let wd = out.arkit[A::EyeWideLeft.index()];
        assert!(b > 0.5 && b <= 1.0 && sq <= 1.0 && ch <= 1.0);
        assert!(
            b + 0.5 * sq + 0.35 * ch <= 1.01,
            "eyelid budget exceeded: {b}+{sq}+{ch}"
        );
        assert!(wd < 0.25, "eyeWide leaked during blink: {wd}");
    }

    #[test]
    fn guided_calibration_wizard_normalizes_webcam_ranges() {
        let mut wiz = CalibrationWizard::new();
        wiz.start();
        let mut done = None;
        let dt = 0.25;
        for step in 0..45 {
            let mut bs = [0.0f32; 52];
            let mut pitch = 0.0f32;
            match wiz.step() {
                CalibrationStep::Neutral => {
                    bs[A::EyeBlinkLeft.index()] = 0.12;
                }
                CalibrationStep::Blink => {
                    bs[A::EyeBlinkLeft.index()] = 0.72;
                    bs[A::EyeBlinkRight.index()] = 0.70;
                }
                CalibrationStep::Smile => {
                    bs[A::MouthSmileLeft.index()] = 0.65;
                    bs[A::MouthSmileRight.index()] = 0.65;
                }
                CalibrationStep::OpenMouth => {
                    bs[A::JawOpen.index()] = 0.60;
                }
                CalibrationStep::LookAround => {
                    pitch = -10.0;
                    bs[A::EyeBlinkLeft.index()] = 0.22;
                    bs[A::EyeBlinkRight.index()] = 0.22;
                }
                CalibrationStep::Done => break,
            }
            if let Some(p) = wiz.feed([0.0, 0.0, 0.5], [pitch, 0.0, 0.0], &bs, dt) {
                done = Some(p);
                break;
            }
            assert!(step < 44);
        }
        let prof = done.expect("wizard should complete in 10 seconds");
        assert!(prof.is_calibrated);
        // Resting 0.12 maps to 0.0; webcam peak 0.72 maps cleanly to ~1.0!
        assert!(prof.normalize_channel(A::EyeBlinkLeft.index(), 0.12) < 0.01);
        assert!((prof.normalize_channel(A::EyeBlinkLeft.index(), 0.72) - 1.0).abs() < 0.01);
        assert!(prof.pitch_eye_slope > 0.005);
        assert_eq!(prof.schema_version, CALIBRATION_SCHEMA_VERSION);
    }

    #[test]
    fn legacy_schema_zero_calibration_is_rejected_and_span_clamped() {
        let legacy = r#"{
            "is_calibrated": true,
            "neutral_head_pos": [0, 0, 0],
            "neutral_head_euler_deg": [0, 0, 0],
            "baseline": [0.22, 0.0],
            "peak": [0.47, 1.0],
            "pitch_eye_slope": 0.025
        }"#;
        let healed = CalibrationProfile::from_json_checked(legacy, 0);
        assert!(!healed.is_calibrated);
        assert_eq!(healed.schema_version, CALIBRATION_SCHEMA_VERSION);

        let tight = CalibrationProfile {
            schema_version: CALIBRATION_SCHEMA_VERSION,
            is_calibrated: true,
            baseline: vec![0.40; 52],
            peak: vec![0.45; 52],
            ..Default::default()
        };
        // Base clamped to 0.28 and span floored to 0.38 -> never amplifies tiny noise by 4-20x.
        let v = tight.normalize_channel(0, 0.45);
        assert!(v < 0.50, "expected clamped span output < 0.50, got {v}");
    }

    #[test]
    fn tracking_loss_decays_gracefully_and_audio_lips_fuse() {
        let cfg = SignalConfig {
            deadzone: 0.0,
            mirror_x: false,
            tracking_loss_recovery: true,
            procedural_idle_blink: false,
            audio_lips_enabled: true,
            audio_lips_weight: 0.75,
            ..Default::default()
        };
        let mut proc = SignalProcessor::new(cfg, CalibrationProfile::default());
        let dt = 1.0 / 60.0;
        for _ in 0..20 {
            let mut s = RawTrackingSample {
                face_valid: true,
                confidence: 0.98,
                head_euler_deg: [0.0, 20.0, 0.0],
                ..Default::default()
            };
            s.arkit[A::JawOpen.index()] = 0.65;
            let _ = proc.process(&s, dt);
        }

        // Face disappears -> decays smoothly with TRACKING_DEGRADED flag.
        let mut last = kestrel_proto::KestrelFrame::default();
        for _ in 0..60 {
            let lost = RawTrackingSample {
                face_valid: false,
                audio_lips: Some(AudioLipSample {
                    speaking: true,
                    jaw_open: 0.70,
                    mouth_funnel: 0.40,
                    ..Default::default()
                }),
                ..Default::default()
            };
            last = proc.process(&lost, dt);
        }
        assert_ne!(
            last.flags & kestrel_proto::KESTREL_FLAG_TRACKING_DEGRADED,
            0
        );
        assert_ne!(last.flags & kestrel_proto::KESTREL_FLAG_AUDIO_LIPS, 0);
        assert!(
            last.head_euler_deg[1].abs() < 6.0,
            "yaw should decay toward neutral, got {}",
            last.head_euler_deg[1]
        );
        assert!(
            last.arkit[A::JawOpen.index()] > 0.30,
            "audio lips should keep jaw animating while face obscured"
        );

        // Reacquiring after extended loss glides smoothly from neutral instead of popping to 20 deg.
        let reacq = RawTrackingSample {
            face_valid: true,
            confidence: 0.98,
            head_euler_deg: [0.0, 20.0, 0.0],
            ..Default::default()
        };
        let _ = proc.process(&reacq, dt);
        let out_f2 = proc.process(&reacq, dt);
        assert!(
            out_f2.head_euler_deg[1].abs() < 12.0,
            "reacquisition should blend smoothly instead of popping, got {}",
            out_f2.head_euler_deg[1]
        );
    }

    #[test]
    fn privacy_rest_mode_freezes_to_neutral() {
        let mut proc = SignalProcessor::new(
            SignalConfig {
                mirror_x: false,
                procedural_idle_blink: false,
                ..Default::default()
            },
            CalibrationProfile::default(),
        );
        let dt = 1.0 / 60.0;
        for _ in 0..10 {
            let mut s = RawTrackingSample {
                face_valid: true,
                confidence: 1.0,
                head_euler_deg: [12.0, 25.0, -8.0],
                ..Default::default()
            };
            s.arkit[A::JawOpen.index()] = 0.9;
            let _ = proc.process(&s, dt);
        }
        let mut cfg = proc.config().clone();
        cfg.privacy_rest_mode = true;
        cfg.audio_lips_enabled = true;
        proc.set_config(cfg);

        let mut out = kestrel_proto::KestrelFrame::default();
        for _ in 0..60 {
            let mut s = RawTrackingSample {
                face_valid: true,
                confidence: 1.0,
                head_euler_deg: [15.0, -30.0, 10.0],
                audio_lips: Some(AudioLipSample {
                    speaking: true,
                    jaw_open: 0.95,
                    ..Default::default()
                }),
                ..Default::default()
            };
            s.arkit[A::JawOpen.index()] = 1.0;
            out = proc.process(&s, dt);
        }
        assert_ne!(out.flags & kestrel_proto::KESTREL_FLAG_FROZEN, 0);
        assert_eq!(out.flags & kestrel_proto::KESTREL_FLAG_FACE_VALID, 0);
        assert_eq!(out.flags & kestrel_proto::KESTREL_FLAG_AUDIO_LIPS, 0);
        assert!(out.arkit[A::JawOpen.index()] < 0.05);
        assert!(out.head_euler_deg[1].abs() < 2.0);
    }

    #[test]
    fn vrm_vowel_solver_distinguishes_a_i_u_o() {
        let mut a = [0.0f32; 52];
        a[A::JawOpen.index()] = 0.9;
        let va = solve_vrm_expressions(&a);
        assert!(va[V::A as usize] > 0.8 && va[V::U as usize] < 0.1);

        let mut i_s = [0.0f32; 52];
        i_s[A::MouthStretchLeft.index()] = 0.8;
        i_s[A::MouthStretchRight.index()] = 0.8;
        i_s[A::MouthSmileLeft.index()] = 0.7;
        i_s[A::MouthSmileRight.index()] = 0.7;
        let vi = solve_vrm_expressions(&i_s);
        assert!(vi[V::I as usize] > 0.75 && vi[V::O as usize] < 0.1);

        let mut u = [0.0f32; 52];
        u[A::MouthPucker.index()] = 0.9;
        let vu = solve_vrm_expressions(&u);
        assert!(vu[V::U as usize] > 0.8 && vu[V::A as usize] < 0.1);

        let mut o = [0.0f32; 52];
        o[A::MouthFunnel.index()] = 0.85;
        o[A::JawOpen.index()] = 0.55;
        let vo = solve_vrm_expressions(&o);
        assert!(vo[V::O as usize] > 0.8);
    }

    #[test]
    fn one_euro_smooths_jitter_while_preserving_fast_snap() {
        let mut f = OneEuroScalar::new(1.5, 0.8, 1.0);
        let dt = 1.0 / 60.0;
        let mut max_dev = 0.0f32;
        for i in 0..60 {
            let jitter = if i % 2 == 0 { 0.05 } else { -0.05 };
            let out = f.filter(0.5 + jitter, dt);
            if i > 10 {
                max_dev = max_dev.max((out - 0.5).abs());
            }
        }
        assert!(max_dev < 0.03, "expected jitter attenuation, got {max_dev}");
        let snap = f.filter(1.0, dt);
        assert!(snap > 0.60, "expected fast snap response, got {snap}");
    }

    #[test]
    fn mirror_x_swaps_left_and_right_pose_arms_symmetrically() {
        let mut proc = SignalProcessor::new(
            SignalConfig {
                mirror_x: true,
                ..Default::default()
            },
            CalibrationProfile::default(),
        );
        let mut raw = RawTrackingSample {
            face_valid: true,
            pose_valid: true,
            ..Default::default()
        };
        raw.pose_upper[1] = [0.20, 0.0, 0.0]; // raw L shoulder (+X)
        raw.pose_upper[2] = [-0.20, 0.0, 0.0]; // raw R shoulder (-X)
        raw.pose_upper[3] = [0.35, -0.10, 0.0]; // raw L elbow
        raw.pose_upper[4] = [-0.30, -0.25, 0.0]; // raw R elbow
        raw.pose_upper[5] = [0.10, 0.25, 0.10]; // raw L wrist (raised)
        raw.pose_upper[6] = [-0.28, -0.45, 0.0]; // raw R wrist (lowered)

        let out = proc.process(&raw, 1.0 / 60.0);
        // After mirroring, subject's raw Left (raised wrist) becomes avatar Right (idx 6) with X negated.
        assert!((out.pose_upper[1][0] - 0.20).abs() < 1e-4);
        assert!((out.pose_upper[2][0] - (-0.20)).abs() < 1e-4);
        assert!(
            out.pose_upper[6][1] > 0.20,
            "raised L wrist should swap to R wrist slot"
        );
        assert!(
            out.pose_upper[5][1] < -0.40,
            "lowered R wrist should swap to L wrist slot"
        );
        assert!((out.pose_upper[6][0] - (-0.10)).abs() < 1e-4);
    }

    #[test]
    fn phonetic_calibration_merges_visual_vowels_and_voice_formants() {
        let mut base = CalibrationProfile {
            schema_version: CALIBRATION_SCHEMA_VERSION,
            is_calibrated: true,
            neutral_head_euler_deg: [1.0, -2.0, 0.5],
            pitch_eye_slope: 0.012,
            ..Default::default()
        };
        base.peak[A::EyeBlinkLeft.index()] = 0.78;

        let mut wiz = CalibrationWizard::new();
        wiz.start_phonetics();
        assert!(wiz.is_phonetics_mode());
        assert!(!wiz.is_phonetics_recording());
        assert_eq!(wiz.phonetic_step(), PhoneticStep::Silence);
        assert_eq!(wiz.phonetic_sound_label(), "Silence");

        // Frames fed while waiting for Start/Space must NOT advance step or pollute calibration.
        let mut bogus = [0.0f32; 52];
        bogus[A::JawOpen.index()] = 0.99;
        for _ in 0..10 {
            assert!(wiz
                .feed_ext(
                    [0.0; 3],
                    [0.0; 3],
                    &bogus,
                    Some([0.30, 0.25, 0.01, 0.01]),
                    &base,
                    0.25
                )
                .is_none());
        }
        assert_eq!(wiz.phonetic_step(), PhoneticStep::Silence);
        assert!(!wiz.is_phonetics_recording());

        let expected_sounds = ["Silence", "Ah", "Ee", "Oo", "Eh", "Oh"];
        let mut done = None;
        for sound in expected_sounds {
            assert_eq!(wiz.phonetic_sound_label(), sound);
            assert!(!wiz.is_phonetics_recording());
            wiz.trigger_phonetic_capture();
            assert!(wiz.is_phonetics_recording());

            // During the initial 0.15s settle window, feed a noisy transition value — must be ignored.
            assert!(wiz
                .feed_ext([0.0; 3], [0.0; 3], &bogus, None, &base, 0.10)
                .is_none());

            let (bs, mic) = match sound {
                "Silence" => {
                    let mut b = [0.0f32; 52];
                    b[A::JawOpen.index()] = 0.07;
                    // Quiet dynamic mic baseline (~0.0008 RMS)
                    (b, Some([0.0008, 0.0005, 0.0002, 0.0001]))
                }
                "Ah" => {
                    let mut b = [0.0f32; 52];
                    b[A::JawOpen.index()] = 0.55;
                    // Quiet voice at 0.009 RMS (< legacy 0.015 gate, accepted via calibrated Silence!)
                    (b, Some([0.009, 0.007, 0.002, 0.0005]))
                }
                "Ee" => {
                    let mut b = [0.0f32; 52];
                    b[A::MouthStretchLeft.index()] = 0.38;
                    b[A::MouthStretchRight.index()] = 0.42;
                    (b, Some([0.009, 0.003, 0.008, 0.0005]))
                }
                "Oo" => {
                    let mut b = [0.0f32; 52];
                    b[A::MouthPucker.index()] = 0.42;
                    (b, Some([0.008, 0.007, 0.0015, 0.0005]))
                }
                "Eh" => {
                    let mut b = [0.0f32; 52];
                    b[A::JawOpen.index()] = 0.36;
                    b[A::MouthStretchLeft.index()] = 0.30;
                    b[A::MouthStretchRight.index()] = 0.30;
                    (b, Some([0.009, 0.005, 0.007, 0.0005]))
                }
                _ => {
                    let mut b = [0.0f32; 52];
                    b[A::MouthFunnel.index()] = 0.44;
                    (b, Some([0.009, 0.007, 0.0015, 0.0005]))
                }
            };
            for _ in 0..10 {
                if let Some(p) = wiz.feed_ext([0.0; 3], [0.0; 3], &bs, mic, &base, 0.18) {
                    done = Some(p);
                    break;
                }
                if !wiz.is_phonetics_recording() {
                    break;
                }
            }
        }
        let prof = done.expect("phonetic wizard should complete after Silence + 5 vowels");
        assert!(prof.phonetics.calibrated);
        assert!(prof.phonetics.silence_calibrated);
        assert!(prof.phonetics.silence_rms_ref < 0.002);
        assert!(
            prof.phonetics.audio_calibrated,
            "quiet mic vowels should pass calibrated Silence voicing gate"
        );
        assert!((prof.baseline[A::JawOpen.index()] - 0.07).abs() < 1e-4);
        assert_eq!(prof.neutral_head_euler_deg, [1.0, -2.0, 0.5]);
        assert!((prof.peak[A::EyeBlinkLeft.index()] - 0.78).abs() < 1e-5);
        // Bogus 0.99 lead-in/settle JawOpen must NOT have contaminated the Ah average (0.55).
        assert!(prof.phonetics.vrm_vowel_gain[0] > 1.20);
        assert!(prof.phonetics.ee_f2_f1_ratio > 1.0);
        assert!(prof.phonetics.oo_f1_frac > 0.65);
    }

    #[test]
    fn phonetic_calibration_skip_advances_and_completes() {
        let base = CalibrationProfile::default();
        let mut wiz = CalibrationWizard::new();
        wiz.start_phonetics();
        assert_eq!(wiz.phonetic_sound_label(), "Silence");
        assert!(wiz.skip_phonetic_step(&base).is_none());
        assert_eq!(wiz.phonetic_sound_label(), "Ah");
        assert!(wiz.skip_phonetic_step(&base).is_none());
        assert_eq!(wiz.phonetic_sound_label(), "Ee");
        assert!(wiz.skip_phonetic_step(&base).is_none());
        assert_eq!(wiz.phonetic_sound_label(), "Oo");
        assert!(wiz.skip_phonetic_step(&base).is_none());
        assert_eq!(wiz.phonetic_sound_label(), "Eh");
        assert!(wiz.skip_phonetic_step(&base).is_none());
        assert_eq!(wiz.phonetic_sound_label(), "Oh");
        let prof = wiz
            .skip_phonetic_step(&base)
            .expect("skipping last vowel should finalize");
        assert!(prof.phonetics.calibrated);
        assert!(!prof.phonetics.silence_calibrated);
        assert!(!wiz.is_active());
    }

    #[test]
    fn hand_loss_keeps_pose_scaffold_and_lowers_arm_without_t_pose() {
        let cfg = SignalConfig {
            mirror_x: false,
            tracking_loss_recovery: true,
            ..Default::default()
        };
        let mut proc = SignalProcessor::new(cfg, CalibrationProfile::default());
        let dt = 1.0 / 60.0;

        // Track a raised left hand with valid seated upper-body pose.
        let mut raised = RawTrackingSample {
            face_valid: true,
            pose_valid: true,
            left_hand_valid: true,
            head_pos: [0.0, 0.0, 0.0],
            ..Default::default()
        };
        raised.pose_upper[1] = [0.17, -0.22, -0.04]; // L shoulder
        raised.pose_upper[3] = [0.24, -0.10, 0.04]; // L elbow raised
        raised.pose_upper[5] = [0.22, 0.14, 0.10]; // L wrist raised by ear
        for (j, pt) in raised.left_hand.iter_mut().enumerate() {
            *pt = [0.22, 0.14 + (j as f32) * 0.004, 0.10];
        }
        for _ in 0..5 {
            let _ = proc.process(&raised, dt);
        }

        // Now BOTH pose and hand drop out (e.g. hand moves below desk in close-up shot).
        let dropped = RawTrackingSample {
            face_valid: true,
            pose_valid: false,
            left_hand_valid: false,
            head_pos: [0.0, 0.0, 0.0],
            ..Default::default()
        };

        let mut prev_wy = f32::INFINITY;
        let mut saw_recovering = false;
        for _ in 0..30 {
            let out = proc.process(&dropped, dt);
            if (out.flags & kestrel_proto::KESTREL_FLAG_LEFT_HAND_VALID) != 0 {
                saw_recovering = true;
                assert_ne!(
                    out.flags & kestrel_proto::KESTREL_FLAG_POSE_VALID,
                    0,
                    "POSE_VALID must remain set while hand is lowering to prevent T-pose!"
                );
                let l_sh = out.pose_upper[1];
                let l_el = out.pose_upper[3];
                let l_wr = out.pose_upper[5];
                assert!(
                    l_wr[1] <= prev_wy + 0.002,
                    "wrist should lower downward: prev={prev_wy}, cur={}",
                    l_wr[1]
                );
                prev_wy = l_wr[1];
                let arm_len = ((l_el[0] - l_sh[0]).powi(2)
                    + (l_el[1] - l_sh[1]).powi(2)
                    + (l_el[2] - l_sh[2]).powi(2))
                .sqrt();
                assert!(
                    arm_len > 0.10,
                    "upper arm vector must never collapse during recovery: {arm_len}"
                );
            }
        }
        assert!(saw_recovering, "expected at least one recovery frame");
    }

    #[test]
    fn hand_calibration_wizard_waits_rejects_empty_and_preserves_face_profile() {
        let mut base = CalibrationProfile {
            is_calibrated: true,
            neutral_head_euler_deg: [2.0, -1.0, 0.0],
            ..Default::default()
        };
        base.phonetics.calibrated = true;
        base.peak[A::EyeBlinkLeft.index()] = 0.81;

        let mut wiz = CalibrationWizard::new();
        wiz.start_hands();
        assert!(wiz.is_active() && wiz.is_hands_mode() && !wiz.is_hands_recording());
        // Does not advance until triggered.
        assert!(wiz
            .feed_full([0.0; 3], [0.0; 3], &[0.0; 52], None, None, &base, 0.5)
            .is_none());

        // Trigger with NO hand samples -> must reject safely without corrupting profile.
        wiz.trigger_hand_capture();
        assert!(wiz.is_hands_recording());
        let mut empty_out = None;
        for _ in 0..80 {
            empty_out = wiz.feed_full([0.0; 3], [0.0; 3], &[0.0; 52], None, None, &base, 0.02);
        }
        assert!(empty_out.is_none());
        assert!(wiz.is_active() && !wiz.is_hands_recording());

        // Trigger with valid ear-side open palm samples -> completes & preserves face/phonetics.
        let sample = HandCalSample {
            palm_to_face_ratio: 0.44,
            ear_dx_ratio: 0.88,
            ear_dy_ratio: 0.05,
            open_mcp_angles_rad: [0.12, 0.08, 0.06, 0.10, 0.14],
            in_target_zone: true,
            is_anatomical_left: false,
            on_image_right: false,
        };
        wiz.trigger_hand_capture();
        let mut done = None;
        for _ in 0..80 {
            if let Some(p) = wiz.feed_full(
                [0.0; 3],
                [0.0; 3],
                &[0.0; 52],
                None,
                Some(sample),
                &base,
                0.02,
            ) {
                done = Some(p);
                break;
            }
        }
        let prof = done.expect("hand calibration should complete with steady open palm");
        assert!(prof.hands.calibrated);
        assert!(prof.is_calibrated);
        assert!(prof.phonetics.calibrated);
        assert!((prof.hands.palm_to_face_ratio - 0.44).abs() < 1e-4);
        assert!(prof.hands.open_mcp_bias_rad[0] > 0.05);
        assert!((prof.peak[A::EyeBlinkLeft.index()] - 0.81).abs() < 1e-5);

        let json = serde_json::to_string(&prof).unwrap();
        let loaded = CalibrationProfile::from_json_checked(&json, 0);
        assert_eq!(loaded.hands, prof.hands);
    }

    #[test]
    fn swap_hands_and_eyebrow_gain_apply_in_core_pipeline() {
        let cfg = SignalConfig {
            mirror_x: false,
            swap_hands: true,
            eyebrow_gain: 1.5,
            deadzone: 0.0,
            ..Default::default()
        };
        let mut proc = SignalProcessor::new(cfg, CalibrationProfile::default());
        let neutral = RawTrackingSample {
            face_valid: true,
            ..Default::default()
        };
        let _ = proc.process(&neutral, 1.0 / 60.0);
        let mut raw = RawTrackingSample {
            face_valid: true,
            left_hand_valid: true,
            right_hand_valid: false,
            head_euler_deg: [0.0, 12.0, 0.0],
            ..Default::default()
        };
        raw.arkit[A::BrowInnerUp.index()] = 0.40;
        raw.left_hand[0] = [0.20, 0.10, 0.05];
        let mut out = proc.process(&raw, 1.0 / 60.0);
        for _ in 0..14 {
            out = proc.process(&raw, 1.0 / 60.0);
        }

        // Head yaw stays unmirrored while left hand swaps cleanly to right slot.
        assert!(out.head_euler_deg[1] > 0.0);
        assert_eq!(out.flags & kestrel_proto::KESTREL_FLAG_LEFT_HAND_VALID, 0);
        assert_ne!(out.flags & kestrel_proto::KESTREL_FLAG_RIGHT_HAND_VALID, 0);
        assert!(out.right_hand[0][0] < 0.0);
        // Core eyebrow gain lifts 0.40 -> ~0.60 across every protocol.
        assert!(
            out.arkit[A::BrowInnerUp.index()] > 0.52,
            "expected boosted browInnerUp, got {}",
            out.arkit[A::BrowInnerUp.index()]
        );
    }

    #[test]
    fn off_center_calibration_normalizes_identically_with_or_without_mirror_x() {
        let mut cal = CalibrationProfile {
            schema_version: CALIBRATION_SCHEMA_VERSION,
            is_calibrated: true,
            neutral_head_pos: [0.09, -0.03, 0.04],
            neutral_head_euler_deg: [-4.0, 11.0, -3.0],
            ..Default::default()
        };
        // Asymmetric eye blink baselines and peaks recorded in canonical unmirrored space.
        cal.baseline[A::EyeBlinkLeft.index()] = 0.08;
        cal.peak[A::EyeBlinkLeft.index()] = 0.72;
        cal.baseline[A::EyeBlinkRight.index()] = 0.20;
        cal.peak[A::EyeBlinkRight.index()] = 0.85;

        let mut rest = RawTrackingSample {
            face_valid: true,
            head_pos: [0.09, -0.03, 0.04],
            head_euler_deg: [-4.0, 11.0, -3.0],
            ..Default::default()
        };
        rest.arkit[A::EyeBlinkLeft.index()] = 0.08;
        rest.arkit[A::EyeBlinkRight.index()] = 0.20;

        for mirror in [false, true] {
            let mut proc = SignalProcessor::new(
                SignalConfig {
                    mirror_x: mirror,
                    deadzone: 0.0,
                    ..Default::default()
                },
                cal.clone(),
            );
            let mut out = kestrel_proto::KestrelFrame::default();
            for _ in 0..8 {
                out = proc.process(&rest, 1.0 / 60.0);
            }
            for i in 0..3 {
                assert!(
                    out.head_pos[i].abs() < 1e-4,
                    "mirror={mirror} axis {i} pos drift: {:?}",
                    out.head_pos
                );
                assert!(
                    out.head_euler_deg[i].abs() < 1e-2,
                    "mirror={mirror} axis {i} euler drift: {:?}",
                    out.head_euler_deg
                );
            }
            assert!(
                out.arkit[A::EyeBlinkLeft.index()] < 0.02,
                "mirror={mirror} resting EyeBlinkLeft: {}",
                out.arkit[A::EyeBlinkLeft.index()]
            );
            assert!(
                out.arkit[A::EyeBlinkRight.index()] < 0.02,
                "mirror={mirror} resting EyeBlinkRight: {}",
                out.arkit[A::EyeBlinkRight.index()]
            );
            assert_eq!(
                (out.flags & kestrel_proto::KESTREL_FLAG_MIRRORED) != 0,
                mirror
            );
        }
    }

    #[test]
    fn mirror_x_sets_flag_and_swaps_wink_channels() {
        let mut wink_r = RawTrackingSample {
            face_valid: true,
            ..Default::default()
        };
        wink_r.arkit[A::EyeBlinkRight.index()] = 0.90;

        let mut proc_un = SignalProcessor::new(
            SignalConfig {
                mirror_x: false,
                ..Default::default()
            },
            CalibrationProfile::default(),
        );
        let mut proc_mir = SignalProcessor::new(
            SignalConfig {
                mirror_x: true,
                ..Default::default()
            },
            CalibrationProfile::default(),
        );
        let mut out_un = kestrel_proto::KestrelFrame::default();
        let mut out_mir = kestrel_proto::KestrelFrame::default();
        for _ in 0..10 {
            out_un = proc_un.process(&wink_r, 1.0 / 60.0);
            out_mir = proc_mir.process(&wink_r, 1.0 / 60.0);
        }
        assert_eq!(out_un.flags & kestrel_proto::KESTREL_FLAG_MIRRORED, 0);
        assert!(out_un.arkit[A::EyeBlinkRight.index()] > 0.7);
        assert!(out_un.arkit[A::EyeBlinkLeft.index()] < 0.05);

        assert_ne!(out_mir.flags & kestrel_proto::KESTREL_FLAG_MIRRORED, 0);
        assert!(out_mir.arkit[A::EyeBlinkLeft.index()] > 0.7);
        assert!(out_mir.arkit[A::EyeBlinkRight.index()] < 0.05);
    }
}
