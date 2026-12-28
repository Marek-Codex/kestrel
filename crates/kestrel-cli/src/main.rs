use kestrel_capture::{enumerate_cameras, CameraCapture};
use kestrel_inference::{
    download_body_pack, download_fast_pack, download_gnm_pack_with_progress, inspect_models,
    probe_runtime, verify_installed_models, FastOnnxBackend, GnmProBackend, GpuPreset,
    SyntheticBackend, TrackerBackend,
};
use kestrel_net::{
    IFacialMocapSender, RigSolveOptions, VmcBlendMode, VmcSender, VrchatOscSender, VtsClient,
    WarudoSender, DEFAULT_IFACIAL_ADDR, DEFAULT_VMC_ADDR, DEFAULT_VRC_ADDR, DEFAULT_VTS_WS_URL,
    DEFAULT_WARUDO_ADDR,
};
use kestrel_proto::{
    ArKitBlendshape as A, SharedPublisher, KESTREL_FLAG_FACE_VALID, KESTREL_FLAG_LEFT_HAND_VALID,
    KESTREL_FLAG_POSE_VALID, KESTREL_FLAG_RIGHT_HAND_VALID,
};
use kestrel_signal::{CalibrationProfile, SignalConfig, SignalProcessor};
use std::time::{Duration, Instant};

fn arg_val<'a>(args: &'a [String], key: &str) -> Option<&'a str> {
    args.windows(2).find(|w| w[0] == key).map(|w| w[1].as_str())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cmd = args.first().map(|s| s.as_str()).unwrap_or("help");

    match cmd {
        "list-cameras" => match enumerate_cameras() {
            Ok(cams) => {
                println!("Detected {} camera(s):", cams.len());
                for c in cams {
                    println!("  [{}] {}", c.index, c.name);
                }
            }
            Err(e) => {
                eprintln!("Error: {e}");
                std::process::exit(1);
            }
        },
        "check-runtime" => {
            let verify_models = args.iter().any(|a| a == "--verify-models");
            let rt = probe_runtime();
            let models = inspect_models();
            let mut payload = serde_json::json!({
                "onnxruntime": rt,
                "models": models,
            });
            let mut verify_failed = false;
            if verify_models {
                match verify_installed_models() {
                    Ok(results) => {
                        let items: Vec<serde_json::Value> = results
                            .iter()
                            .map(|(path, ok)| {
                                if !*ok {
                                    verify_failed = true;
                                }
                                serde_json::json!({ "path": path, "sha256_ok": ok })
                            })
                            .collect();
                        payload["model_verification"] = serde_json::Value::Array(items);
                    }
                    Err(e) => {
                        verify_failed = true;
                        payload["model_verification_error"] = serde_json::Value::String(e);
                    }
                }
            }
            println!("{}", serde_json::to_string_pretty(&payload).unwrap());
            if !rt.loaded || verify_failed {
                std::process::exit(1);
            }
        }
        "capture-test" => {
            let cam_idx = args
                .get(1)
                .and_then(|s| s.parse::<usize>().ok())
                .unwrap_or(0);
            let cap = match CameraCapture::open(cam_idx, None) {
                Ok(c) => c,
                Err(e) => {
                    eprintln!("Camera open failed: {e}");
                    std::process::exit(1);
                }
            };
            let (w, h, fps, name) = cap.format_info();
            println!("Opened [{cam_idx}] {name}: {w}x{h} @ {fps:.1} fps (negotiated)");
            let mut got = 0u32;
            let start = Instant::now();
            while got < 10 && start.elapsed() < Duration::from_secs(5) {
                if let Some(f) = cap.take_latest() {
                    got += 1;
                    if got == 1 || got == 10 {
                        println!(
                            "  frame #{got}: {}x{} ({} bytes, alpha0={})",
                            f.width,
                            f.height,
                            f.bgra.len(),
                            f.bgra.get(3).copied().unwrap_or(0)
                        );
                    }
                } else {
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
            let elapsed = start.elapsed().as_secs_f32().max(1e-3);
            println!(
                "Captured {got} frames in {elapsed:.2}s (~{:.1} fps). Handle closed cleanly.",
                got as f32 / elapsed
            );
            if got < 5 {
                std::process::exit(1);
            }
        }
        "infer-test" => {
            let cam_idx = args
                .get(1)
                .and_then(|s| s.parse::<usize>().ok())
                .unwrap_or(0);
            let use_body = args.iter().any(|a| a == "--body");
            let use_gnm = args.iter().any(|a| a == "--gnm");
            let use_vts = args.iter().any(|a| a == "--vts");
            let use_warudo = args.iter().any(|a| a == "--warudo");
            let use_vrchat = args.iter().any(|a| a == "--vrchat");
            let warudo_addr = arg_val(&args, "--warudo-addr").unwrap_or(DEFAULT_WARUDO_ADDR);
            let vrchat_addr = arg_val(&args, "--vrchat-addr").unwrap_or(DEFAULT_VRC_ADDR);
            let preset_name = arg_val(&args, "--preset").unwrap_or("bal");
            let gpu_preset = match preset_name.to_ascii_lowercase().as_str() {
                "eco" | "economy" => GpuPreset::Economy,
                "perf" | "performance" => GpuPreset::Performance,
                "auto" | "adaptive" => GpuPreset::Adaptive,
                _ => GpuPreset::Balanced,
            };
            let target_frames = arg_val(&args, "--frames")
                .and_then(|s| s.parse::<u32>().ok())
                .filter(|&n| n >= 5)
                .unwrap_or(if use_body { 30 } else { 20 });
            let (mut backend, has_detector): (Box<dyn TrackerBackend>, bool) = if use_gnm {
                match GnmProBackend::load_default() {
                    Ok(b) => (Box::new(b), true),
                    Err(e) => {
                        eprintln!("GNM Pro backend load failed: {e}");
                        std::process::exit(1);
                    }
                }
            } else {
                match FastOnnxBackend::load_default() {
                    Ok(b) => {
                        let hd = b.has_detector();
                        (Box::new(b), hd)
                    }
                    Err(e) => {
                        eprintln!("Backend load failed: {e}");
                        std::process::exit(1);
                    }
                }
            };
            let cal = CalibrationProfile::load_slot(0);
            let sig_cfg = SignalConfig::default();
            backend.set_body_hands_enabled(use_body);
            backend.set_gpu_preset(gpu_preset);
            backend.set_hand_calibration(
                cal.hands,
                sig_cfg.hand_reach_scale,
                sig_cfg.hand_depth_offset_m,
            );
            let vts = if use_vts {
                VtsClient::spawn(DEFAULT_VTS_WS_URL).ok()
            } else {
                None
            };
            let warudo = if use_warudo {
                WarudoSender::new(warudo_addr).ok().map(|mut s| {
                    s.set_rig_options(RigSolveOptions {
                        spine_lean_scale: 0.45,
                        finger_curl_gain: sig_cfg.finger_curl_gain,
                        open_mcp_bias_rad: cal.hands.open_mcp_bias_rad,
                    });
                    s
                })
            } else {
                None
            };
            let vrchat = if use_vrchat {
                VrchatOscSender::new(vrchat_addr).ok()
            } else {
                None
            };
            let cap = match CameraCapture::open(cam_idx, None) {
                Ok(c) => c,
                Err(e) => {
                    eprintln!("Camera open failed: {e}");
                    std::process::exit(1);
                }
            };
            let (w, h, fps, name) = cap.format_info();
            let mut sig = SignalProcessor::new(sig_cfg, cal);
            println!(
                "Opened [{cam_idx}] {name}: {w}x{h} @ {fps:.1} fps | Backend: {} (gpu={}, detector={}, body={}, preset={})",
                backend.name(),
                backend.using_gpu(),
                has_detector,
                use_body,
                gpu_preset.label()
            );
            let timeout = Duration::from_secs((target_frames as u64 / 15).max(6) + 4);
            let mut got = 0u32;
            let mut cached_skipped = 0u32;
            let mut samples_ms: Vec<f32> = Vec::with_capacity(target_frames as usize);
            let mut last_out = kestrel_proto::KestrelFrame::default();
            let start = Instant::now();
            while got < target_frames && start.elapsed() < timeout {
                if let Some(f) = cap.take_latest() {
                    let raw = backend.infer(Some(&f), 1.0 / fps.max(15.0));
                    last_out = sig.process(&raw, 1.0 / fps.max(15.0));
                    if let Some(ref v) = vts {
                        v.send(&last_out);
                    }
                    if let Some(ref w) = warudo {
                        let _ = w.send(&last_out);
                    }
                    if let Some(ref vc) = vrchat {
                        let _ = vc.send(&last_out);
                    }
                    if raw.cached_tick {
                        cached_skipped += 1;
                    } else {
                        samples_ms.push(raw.inference_ms);
                    }
                    got += 1;
                } else {
                    std::thread::sleep(Duration::from_millis(2));
                }
            }
            let (skip_warmup, avg_ms, p50, p95, p99, max_ms) = compute_benchmark_stats(&samples_ms);
            println!(
                "Ran {got} frames (inferred={} cached_skipped={cached_skipped} warmup skipped={skip_warmup}) | avg={avg_ms:.2} ms p50={p50:.2} ms p95={p95:.2} ms p99={p99:.2} ms max={max_ms:.2} ms last={:.2} ms | face_valid={} conf={:.2} head=({:+.1},{:+.1},{:+.1}) jawOpen={:.2} blink=({:.2},{:.2}) pose={} hands=(L:{},R:{})",
                samples_ms.len(),
                last_out.inference_ms,
                (last_out.flags & KESTREL_FLAG_FACE_VALID) != 0,
                last_out.confidence,
                last_out.head_euler_deg[0],
                last_out.head_euler_deg[1],
                last_out.head_euler_deg[2],
                last_out.arkit[A::JawOpen.index()],
                last_out.arkit[A::EyeBlinkLeft.index()],
                last_out.arkit[A::EyeBlinkRight.index()],
                (last_out.flags & KESTREL_FLAG_POSE_VALID) != 0,
                (last_out.flags & KESTREL_FLAG_LEFT_HAND_VALID) != 0,
                (last_out.flags & KESTREL_FLAG_RIGHT_HAND_VALID) != 0,
            );
            if got < 5 {
                std::process::exit(1);
            }
        }
        "demo" => {
            let secs = arg_val(&args, "--seconds")
                .and_then(|s| s.parse::<f32>().ok())
                .unwrap_or(3.0);
            let use_warudo = args.iter().any(|a| a == "--warudo");
            let use_ifacial = args.iter().any(|a| a == "--ifacial");
            let use_vmc = args.iter().any(|a| a == "--vmc");
            let use_vts = args.iter().any(|a| a == "--vts");
            let use_vrchat = args.iter().any(|a| a == "--vrchat");
            let warudo_addr = arg_val(&args, "--warudo-addr").unwrap_or(DEFAULT_WARUDO_ADDR);
            let ifacial_addr = arg_val(&args, "--ifacial-addr").unwrap_or(DEFAULT_IFACIAL_ADDR);
            let vmc_addr = arg_val(&args, "--vmc-addr").unwrap_or(DEFAULT_VMC_ADDR);
            let vrchat_addr = arg_val(&args, "--vrchat-addr").unwrap_or(DEFAULT_VRC_ADDR);

            let shm = SharedPublisher::create(None).expect("create shared memory");
            let warudo = if use_warudo {
                WarudoSender::new(warudo_addr).ok()
            } else {
                None
            };
            let ifacial = if use_ifacial {
                IFacialMocapSender::new(ifacial_addr).ok()
            } else {
                None
            };
            let vmc = if use_vmc {
                VmcSender::new(vmc_addr, VmcBlendMode::BothArKitAndVrm).ok()
            } else {
                None
            };
            let vts = if use_vts {
                VtsClient::spawn(DEFAULT_VTS_WS_URL).ok()
            } else {
                None
            };
            let vrchat = if use_vrchat {
                VrchatOscSender::new(vrchat_addr).ok()
            } else {
                None
            };
            let mut backend = SyntheticBackend::new();
            let mut sig =
                SignalProcessor::new(SignalConfig::default(), CalibrationProfile::default());
            println!(
                "Publishing Synthetic Demo on {} for {secs:.1}s...",
                shm.channel_name()
            );
            let start = Instant::now();
            let mut next_deadline = start;
            let mut frames = 0u64;
            while start.elapsed().as_secs_f32() < secs {
                let raw = backend.infer(None, 1.0 / 60.0);
                let out = sig.process(&raw, 1.0 / 60.0);
                shm.publish(&out);
                if let Some(ref w) = warudo {
                    let _ = w.send(&out);
                }
                if let Some(ref s) = ifacial {
                    let _ = s.send(&out);
                }
                if let Some(ref s) = vmc {
                    let _ = s.send(&out);
                }
                if let Some(ref v) = vts {
                    v.send(&out);
                }
                if let Some(ref vc) = vrchat {
                    let _ = vc.send(&out);
                }
                frames += 1;
                next_deadline += Duration::from_micros(16_667);
                let now = Instant::now();
                if now < next_deadline {
                    let rem = next_deadline - now;
                    if rem > Duration::from_millis(2) {
                        std::thread::sleep(rem - Duration::from_micros(1500));
                    }
                    while Instant::now() < next_deadline {
                        std::hint::spin_loop();
                    }
                }
            }
            println!("Published {frames} frames cleanly.");
        }
        "download-models" => {
            use std::io::Write;
            let want_all = args.iter().any(|a| a == "--all");
            let want_body = args.iter().any(|a| a == "--body");
            let want_gnm = args.iter().any(|a| a == "--gnm");
            if (!want_body && !want_gnm) || want_all {
                println!("Downloading Kestrel Fast pack (BlazeFace detector + landmarks + blendshapes)...");
                match download_fast_pack() {
                    Ok(res) => {
                        for (path, bytes) in res {
                            println!("  Ready {path} ({bytes} bytes)");
                        }
                    }
                    Err(e) => {
                        eprintln!("Fast pack download failed: {e}");
                        std::process::exit(1);
                    }
                }
            }
            if want_body || want_all {
                println!(
                    "Downloading Kestrel Body & Hands pack (Palm Detector + 21-point Hands)..."
                );
                match download_body_pack() {
                    Ok(res) => {
                        for (path, bytes) in res {
                            println!("  Ready {path} ({bytes} bytes)");
                        }
                    }
                    Err(e) => {
                        eprintln!("Body pack download failed: {e}");
                        std::process::exit(1);
                    }
                }
            }
            if want_gnm || want_all {
                println!("Downloading Kestrel GNM Pro pack (Google GNM v4.0, Apache-2.0)...");
                let mut last_printed_mb = 0u64;
                let res = download_gnm_pack_with_progress(|done, total| {
                    let done_mb = done / (1024 * 1024);
                    let total_mb = (total / (1024 * 1024)).max(1);
                    if done == total || done_mb >= last_printed_mb + 10 {
                        last_printed_mb = done_mb;
                        let pct = (done as f64 / total.max(1) as f64 * 100.0).clamp(0.0, 100.0);
                        print!("\r  Downloading GNM Pro: {done_mb} / {total_mb} MB ({pct:.0}%)");
                        let _ = std::io::stdout().flush();
                    }
                });
                println!();
                match res {
                    Ok(files) => {
                        for (path, bytes) in files {
                            println!("  Ready {path} ({bytes} bytes)");
                        }
                    }
                    Err(e) => {
                        eprintln!("GNM Pro pack download failed: {e}");
                        std::process::exit(1);
                    }
                }
            }
        }
        _ => {
            println!("Kestrel CLI v{}", env!("CARGO_PKG_VERSION"));
            println!("Usage:");
            println!("  kestrel-cli list-cameras");
            println!("  kestrel-cli check-runtime [--verify-models]");
            println!("  kestrel-cli capture-test [camera_index]");
            println!("  kestrel-cli infer-test [camera_index] [--body] [--gnm] [--preset eco|bal|perf|auto] [--frames N] [--warudo] [--warudo-addr IP:PORT] [--vts] [--vrchat] [--vrchat-addr IP:PORT]");
            println!("  kestrel-cli demo [--seconds N] [--warudo] [--warudo-addr IP:PORT] [--ifacial] [--ifacial-addr IP:PORT] [--vmc] [--vmc-addr IP:PORT] [--vts] [--vrchat] [--vrchat-addr IP:PORT]");
            println!("  kestrel-cli download-models [--body] [--gnm] [--all]");
        }
    }
}

fn compute_benchmark_stats(samples_ms: &[f32]) -> (usize, f32, f32, f32, f32, f32) {
    let skip_warmup = if samples_ms.len() > 8 { 5 } else { 0 };
    let mut steady: Vec<f32> = samples_ms[skip_warmup..].to_vec();
    let avg_ms = if !steady.is_empty() {
        steady.iter().sum::<f32>() / steady.len() as f32
    } else {
        0.0
    };
    steady.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let pct = |p: f32| -> f32 {
        if steady.is_empty() {
            return 0.0;
        }
        let idx = ((steady.len() - 1) as f32 * p).round() as usize;
        steady[idx.min(steady.len() - 1)]
    };
    (
        skip_warmup,
        avg_ms,
        pct(0.50),
        pct(0.95),
        pct(0.99),
        pct(1.0),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn benchmark_stats_exclude_warmup_from_average_and_percentiles() {
        let samples = [
            100.0f32, 90.0, 80.0, 70.0, 60.0, 10.0, 10.0, 10.0, 10.0, 10.0,
        ];
        let (skip, avg, p50, p95, p99, max_ms) = compute_benchmark_stats(&samples);
        assert_eq!(skip, 5);
        assert!((avg - 10.0).abs() < 1e-4);
        assert!((p50 - 10.0).abs() < 1e-4);
        assert!((p95 - 10.0).abs() < 1e-4);
        assert!((p99 - 10.0).abs() < 1e-4);
        assert!((max_ms - 10.0).abs() < 1e-4);

        let short = [5.0f32, 15.0, 10.0];
        let (s_skip, s_avg, s_p50, _, _, s_max) = compute_benchmark_stats(&short);
        assert_eq!(s_skip, 0);
        assert!((s_avg - 10.0).abs() < 1e-4);
        assert!((s_p50 - 10.0).abs() < 1e-4);
        assert!((s_max - 15.0).abs() < 1e-4);
    }
}
