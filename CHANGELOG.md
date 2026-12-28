# Changelog

All notable changes to Kestrel are documented in this file.

## [1.6.0] - 2026-12-28

### Added
- **Guided Visual Hand Calibration (`kestrel-signal`, `kestrel-inference`, `kestrel-app`, `integrations/warudo/`):** hold one open hand beside your ear with palm facing the camera using live Direct2D ear-side target brackets and 5-finger palm silhouettes that turn emerald when locked (`READY` + manual `Start Hand Cal (Space)` trigger). Captures your personal `palm_to_face_ratio`, `face_metric_m`, and `open_mcp_bias_rad[5]` per calibration slot (`P1`–`P3`), replacing fixed average-human assumptions across **every** output (VMC, VTube Studio, SDK shared memory, CLI, and Warudo) without changing the `KestrelFrame` C ABI. Also accessible via a 1-click **`Calibrate Hand Tracking (Visual Guide)`** button (`WARUDO_CMD_CALIBRATE_HANDS = 6`) alongside **`Hand Reach Scale`** and **`Hand Depth Offset (m)`** sliders in Warudo.
- **Cross-Output Parity (`kestrel-signal`, `kestrel-net`, `kestrel-cli`):**
  - Added core `SignalConfig` defaults for `eyebrow_gain` (`1.15`), `torso_lean_scale` (`0.15`), `finger_curl_gain` (`1.05`), `hand_reach_scale` (`1.0`), `hand_depth_offset_m` (`0.0`), and independent `swap_hands` (`false`) so VMC, VTube Studio, VRChat OSC, iFacialMocap, and SDK consumers receive calibrated expressions, calm seated posture, and crisp finger closure directly from Kestrel Studio.
  - Added `RigSolveOptions`, `solve_unity_upper_rig_with_opts`, `encode_vmc_bundle_with_opts`, and `encode_warudo_packet_with_opts` (preserving all existing APIs and the 1004-byte `"KSRW"` v1 datagram: 948-byte base + 56-byte VRIK hand target extension).
  - Upgraded **VTube Studio** (`vts.rs`) with `BrowLeftY`, `BrowRightY`, `MouthX`, and standard hand tracking parameters (`HandLeftFound`, `HandRightFound`, `HandLeft/RightPositionX/Y/Z`, `HandLeft/RightOpen`).
  - Upgraded **VRChat OSC / VRCFaceTracking v2** (`vrchat.rs`) with `BrowDownLeft/Right`, `BrowOuterUpLeft/Right`, `EyeWideLeft/Right`, `MouthStretchLeft/Right`, `MouthUpperUpLeft/Right`, `MouthLowerDownLeft/Right`, and `NoseSneerLeft/Right`.
  - Added `--vrchat` and `--vrchat-addr` support to `kestrel-cli infer-test` and `demo`.

### Fixed
- **End-to-end mirroring, coordinate chirality, and forward `+Z` depth alignment (`kestrel-proto`, `kestrel-inference`, `kestrel-signal`, `kestrel-net`, `integrations/warudo/`):**
  - Remapped MediaPipe `face_blendshapes.onnx` selfie-named L/R channels (and geometric blink fallback) into canonical anatomical subject L/R space, aligned `SyntheticBackend` gaze look signs, and fixed `FastOnnxBackend` `head_pos[2]` so leaning closer produces `+Z` consistent with `KestrelFrame` and hand depth.
  - Reordered `SignalProcessor::process` to apply recenter, drift guard, pitch compensation, and calibration normalization in canonical anatomical space *before* `mirror_x`, and tagged mirrored frames with additive flag `KESTREL_FLAG_MIRRORED` (`1 << 10`).
  - Canonicalized `"KSRW"` (`warudo.rs`) and iFacialMocap (`ifacialmocap.rs`) packets to anatomical space so Warudo's `MirroredTracking` mirrors head, eyes, blendshapes, pose, and hands exactly once (fixing double-mirroring crossover), aligned `"KSRW"` `HeadPosition.z` and iFacialMocap `-pitch, +yaw, -roll`, and converted VMC `Head` bone position/quaternion to Unity left-handed space plus `LeftEye`/`RightEye` bone gaze.
  - Hardened Warudo `VRIK` + `TwistRelaxer` integration: disabled redundant `VRIK.LateUpdate()` once initialized, unmirrored synced torso bones for `MirroredTracking`, fixed untracked resting hand orientation to hang naturally downward, removed post-VRIK shoulder pitch drift, and wired `KestrelPoseTrackingTemplate` `IsTrackedPort` to `IsPoseTracked`.
- **Dynamic FFI/SDK version sync (`kestrel-ffi`, `include/`, `bindings/`):** `kestrel_version()` and `kestrel_runtime_info_json()` now derive directly from `env!("CARGO_PKG_VERSION")` (`1.6.0`), and headers/bindings include `KESTREL_FLAG_MIRRORED` (`1 << 10`).
- **VRM 1.0 thumb curl direction across the palm (`kestrel-net`, `integrations/warudo/`):** replaced the asymmetric thumb axis with mirror-symmetric VRM 1.0 left-handed pseudovector opposition/flexion axes (`Y` and `Z` flipped between Left & Right, `X` kept `+`) plus directional across-palm opposition tuck detection so both thumbs curl inward into a fist instead of outward away from the palm (and satisfy sagittal `MirrorBoneRotation` symmetry). Added an opt-in **`Invert Thumb Curl (Legacy Rigs)`** toggle in Warudo (off by default).
- **Kestrel Studio failing to pop open from Warudo (`kestrel-app`, `kestrel-net`, `integrations/warudo/`):** fixed the Win32 first-`ShowWindow` `STARTUPINFO` (`SW_HIDE`) swallow bug caused by launching `kestrel.exe --background` with `CreateNoWindow = true`, switched `restore_from_tray()` to use `SW_SHOWNORMAL` + brief `HWND_TOPMOST -> HWND_NOTOPMOST` + `BringWindowToTop` to surface reliably above Warudo without pinning, added `WARUDO_CMD_CALIBRATE_FACE = 7` + **`Calibrate Face & Expressions (Studio)`**, auto-opened Studio whenever a missing model download is triggered from Warudo, queued calibration automatically until model downloads complete (instead of toggle-cancelling), and fixed `Open Kestrel Studio` / `Calibrate` checks when a prior managed daemon process had exited.
- **Hand-loss T-pose launch across VMC & Warudo (`kestrel-signal`, `kestrel-inference`, `integrations/warudo/`):**
  - Kept the calm seated neck-anchored `pose_upper` scaffold (`KESTREL_FLAG_POSE_VALID`) active throughout hand-loss decay and solved coherent 2-bone elbow IK as the wrist lowers smoothly toward a resting side pose (keeping palm/finger relative vectors rigid so the palm basis never degenerates).
  - Replaced raw standing pose wrist fallbacks with the seated head-anchored upper-body scaffold, a 5% bottom frame-edge wrist cutoff, collinear 2D finger-depth stabilization, and smooth anterior chest/chin Z clearance so off-screen lowering never yanks arms sideways.
  - Cached last valid arm/hand/finger rotations and smoothly slerped toward relaxed downward arm rest rotations in `KestrelTrackerAsset` instead of falling back to `Quaternion.identity` (horizontal T-pose).
- **Stabilization, architecture & release hardening (`kestrel-app`, `kestrel-inference`, `kestrel-cli`, `integrations/warudo/`, `scripts/build.ps1`):**
  - Modularized `kestrel-app` (`main.rs` split into `downloads.rs`, `launch.rs`, `studio_ui.rs`, `tray_win32.rs`, `warudo_control.rs`, and `worker.rs`), centralized shared geometry in `kestrel-proto/src/math.rs`, and isolated `kestrel-ffi` builds into `target\ffi` to keep `kestrel_ffi.pdb` and `kestrel_app.pdb` distinct with zero build warnings.
  - Enforced strict 3-way background camera identity (exact `symbolic_link` → unique exact friendly name → wait; never partial substring cousins or ambiguous duplicates), excluded `Freeze / Privacy Mode` and auto-filled default camera names from automatic Warudo syncs/reconnects, and added separate `backend_reload_seq` recovery after model pack downloads.
  - Added `500 ms` staleness expiration (`GNM_RESULT_MAX_AGE`) and consecutive-failure fallback in `GnmProBackend`, preserved optional palm-detector load errors with `DEGRADED` status + ear-side fallback + bounded retries in `BodyHandTracker`/`FastOnnxBackend`, switched idle palm discovery throttling to wall-clock elapsed time, eliminated synthetic `spin_loop()` busy-waiting, cached `redact_user_paths` env lookups/outputs, and updated `kestrel-cli infer-test` to exclude warmup and cached ticks from `avg_ms` and percentiles.

## [1.5.2] - 2026-12-27

### Fixed
- **All 30 VRM 1.0 finger bones wiped to identity in Warudo (`integrations/warudo/`):** because `KestrelTrackerAsset` uses `CharacterDaemon` for Head IK, `base.OnLateUpdate()` overwrote all 30 finger bones (`LeftThumbProximal..RightLittleDistal`) with identity rotations. Removed the `if (mirrorHands != MirroredTracking)` gate so all 30 finger joint rotations are unconditionally forwarded every frame, matching arms and hands.
- **Open-thumb rest angle & finger splay deadzones (`kestrel-net`):** measured `ThumbProximal` curl against an anatomical open-thumb rest ray (~40° outward toward `e3`) instead of the middle-finger axis so an open flat hand sits near identity across all 15 joints per hand, with tuned flexion gains and deadzones across Index, Middle, Ring, and Little fingers.
- **Compressed eyebrow & secondary expression range on base `Fast ONNX` (`kestrel-inference`, `kestrel-signal`):** added `fast_blendshape_perceptual_gain` compensating MediaPipe `face_blendshapes.onnx`'s compressed webcam ranges for eyebrows (`1.70–1.85×`), `eyeWide`, `cheekPuff`, `noseSneer`, `mouthFrown`, smiles, and jaw/mouth lateral shapes while leaving blinks (`1.0×`) and `GNM Pro` untouched. Calibration now also records opportunistic eyebrow peaks during `Smile`/`OpenMouth`/`LookAround` and lowers the unexercised default peak span (`0.85` → `0.72`).

### Added
- **Warudo Finger Curl, Eyebrow Sensitivity & VRM 1.0 Expression Controls (`integrations/warudo/`):** added **`Eyebrow Sensitivity`** (`1.20` default), **`Finger Curl Intensity`** (`1.10` default, capped cleanly at `105°`), **`Drive VRM Preset Emotions (Angry / Sad / Surprised)`** (optional for VRM models without 52 ARKit blendshapes, never forcing closed `^_^` eyes), and VRM 1.0 lowercase keys (`aa..oh`, `blinkLeft/Right`, `happy/angry/sad/relaxed/surprised`) in `VRM Expressions`.

## [1.5.1] - 2026-12-27

### Added
- **Custom Kestrel Studio app icon (`kestrel-app`, `installer/kestrel.iss`):** embedded the cyber-falcon Kestrel icon across the Windows executable resource (`build.rs` + `icons/app.rc` / `icon.ico`), frameless Direct2D titlebar (`titlebar_64.bgra`), system tray icon, and Inno Setup installer/uninstaller display icon.

### Fixed
- **Inverted MediaPipe handedness causing cross-chest arm crossover (`kestrel-inference`):** `hand_landmarks.onnx` outputs `0 = Left`, `1 = Right` on unmirrored camera frames; Kestrel previously treated `> 0.5` as anatomical Left, attaching your physical Right hand to the opposite shoulder and crossing the avatar's arm across its chest. Added `classify_anatomical_left_score` (neural-first with midline/wrist tie-breaker only when confidence is ambiguous), temporal slot deduplication, and automatic mismatch self-healing so hands cannot stay stuck in the wrong slot.
- **Seated upper-body BlazePose seizures & hallucinated hips (`kestrel-inference`, `kestrel-app`):** removed the forced face-seeded full-body BlazePose fallback every 6 ticks, added `pose_probe_cooldown`, added `is_valid_front_upper_pose` chirality/visibility/nose-agreement gating (rejecting 180°-flipped skeletons and chair-backrest false positives), anchored seated `spine`/hips beneath `neck_anchor` instead of hallucinated off-screen hip landmarks (`23`/`24`), snapped visible wrist overlay points to tracked hands, and filtered invalid `[-1, -1]` sentinel joints out of the Studio HUD overlay.
- **Warudo spine-to-arm decoupling & hand mirroring (`integrations/warudo/`):** defaulted `Seated Torso Lean Intensity` to `0.00` (avoiding double-driving `Spine` on top of Warudo's Head IK / Body Movement), multiplied upper arms by `unappliedSpine` so partial torso lean never leaves residual counter-rotation on arms, swapped `IsLeftHandTracked` / `IsRightHandTracked` and all 30 finger bones in lockstep with `MirroredTracking`, and added an independent **`Invert Hands (Swap Left / Right)`** toggle.

## [1.5.0] - 2026-12-27

### Added
- **One-click `GNM Pro` Model Pack Downloader (`kestrel-inference`, `kestrel-app`, `kestrel-cli`):** users can now switch to **GNM Pro** and download the verified Apache-2.0 Google GNM v4.0 pack (`gmr_v4.onnx` ~935.8 MB + `gnm_openxr_mapper_v4.onnx` ~2.7 MB, ~895 MiB total) in one click inside **Kestrel Studio** (with live `MB / %` progress bar and viewport status), automatically from Warudo's `Tracking Engine` selector, or via `kestrel-cli download-models --gnm`. All files are verified against pinned byte sizes and SHA-256 digests from the immutable `models-gnm-v4.0` pre-release.
- **Non-blocking 60 FPS Hybrid `GnmProBackend` (`kestrel-inference`):** runs the ViT-L regressor (`gmr_v4.onnx` + `gnm_openxr_mapper_v4.onnx`) on a dedicated background worker thread (`kestrel-gnm-vit`) with roll-aligned `252×252` replicate-padded face ROI cropping while `FastOnnxBackend` runs synchronously every frame for locked 60 FPS head pose, iris gaze, blinks, HUD overlay, and upper-body/hand tracking.
- **Streamer-safe path redaction (`redact_user_paths`):** masks `%LOCALAPPDATA%`, `%APPDATA%`, and `%USERPROFILE%` prefixes in all Kestrel Studio UI status banners, error cards, and model download outputs so Windows usernames are never flashed live on stream.
- **Upgraded `scripts/export-gnm-onnx.py`:** pins immutable upstream Google commits, supports TFLite `Offset()`/`Size()` appended buffers and single-subgraph (`inference`) selection, adds opset-17 `TFL_GELU` and `TFL_RELU_0_TO_1` handlers, wraps `color_image` as `float32 [0, 1]`, applies FP16 weight-only compression with FP32 compute (`892.1 MiB` saved, `0.999999` cosine similarity vs. Google TFLite), and prints SHA-256 digests.
- **CLI `--gnm` inference test (`kestrel-cli`):** `infer-test` now accepts `--gnm` to benchmark live `GnmProBackend` DirectML execution.

## [1.4.0] - 2026-12-27

### Added
- **Auto-managed zero-UI background daemon for Warudo (`kestrel-app`, `kestrel-net`, `integrations/warudo/`):** selecting **Kestrel** in Warudo now launches `kestrel.exe --background --warudo-managed --warudo-port <Port>` silently via Warudo's Win32 Job Object (terminating cleanly when Warudo exits, or attaching seamlessly if Kestrel Studio is already open).
- **Loopback `"KSRC"` v1 control protocol (`127.0.0.1:49991`, `kestrel-net`):** non-blocking localhost-only control receiver (`SyncConfig`, `Recenter`, `ShowStudio`, `HideStudio`, `Shutdown`) syncing webcam selection, engine, GPU budget, calibration slot (`P1`–`P3`), body & hand tracking, audio-assisted lips, and freeze/privacy state directly from Warudo's inspector.
- **Single-instance detection & foreground wakeup (`kestrel-app`):** opening Kestrel Studio while the background daemon is running pops up the existing Studio window (`WM_SHOW_STUDIO`) instead of spawning a competing instance; closing the window while Warudo-managed hides it back to the system tray without interrupting tracking.
- **Warudo webcam dropdown, Lip Sync auto-coordination & smart first-run setup:** `KestrelFaceTrackingTemplateOptions`, `KestrelPoseTrackingTemplateOptions`, and `KestrelTrackerAsset` now provide an `Input Camera` dropdown (`VideoDevices.AutoCompleteVideoDevices(false)` without locking the webcam via `UseDevice`), automatically disable Kestrel's own mic lip sync when Warudo's Lip Sync is set to **Always Enabled**, auto-select the first physical camera + Fast ONNX in `--background` mode, and sync Warudo's `Calibrate` trigger to Kestrel recentering.
- **Installer path linking (`install-warudo-plugin.ps1`):** writes `kestrel-path.txt` alongside `KestrelWarudoPlugin.cs` in Warudo's `Playground` folder for zero-config auto-launch from installed, portable, or SDK builds.

### Fixed
- **Warudo `GenericTrackerAsset.IsStarted` lifecycle bug:** `KestrelTrackerAsset.ResetReceiver()` now calls `IsStarted = true; SetActive(true);` once UDP binds (and `false` on error/destroy), matching `iFacialMocapReceiverAsset` and `OpenSeeFaceTrackerAsset` so Warudo's `GenericTrackerAsset.OnUpdate()` always invokes `UpdateRawData()`.
- **Zero-UI hidden worker optimization:** gates visual overlay and camera preview cloning on `ui_visible` so background daemon mode skips all bitmap/overlay work while hidden.

## [1.3.0] - 2026-12-27

### Added
- **Official Native Warudo Plugin (`integrations/warudo/`):** drop-in `KestrelWarudoPlugin.cs` + Steam auto-detecting `install-warudo-plugin.ps1` installer. Compiles and hot-reloads cleanly in Warudo's `Playground` folder with zero external DLLs or P/Invoke, registers **Kestrel** directly in **Setup Motion Capture** (`Kestrel (Webcam / DirectML)` for Face & Gaze + `Kestrel (Upper Body & Hands)` for seated torso/arms/30 fingers), adds a **Kestrel Tracker** singleton asset with live status, seated arm-release and privacy-mode toggles, and provides 3 Blueprint nodes (`Get Kestrel Tracker Data`, `Get Kestrel Status`, `On Kestrel State Changed`).
- **Kestrel Native Warudo Binary UDP (`127.0.0.1:49990`, `kestrel-net`):** compact fixed 948-byte little-endian `"KSRW"` v1 datagram carrying header flags, `rig_mask`, telemetry, Unity left-handed head/gaze, 52 ARKit blendshapes, 11 VRM expressions, and 38 parent-relative Humanoid bone quaternions (`Spine`, `Neck`, arms, palms, and all 30 finger bones) computed by a shared zero-allocation `solve_unity_upper_rig` solver. Enabled by default in Kestrel Studio (`Warudo Tracker :49990`, `WAR` health dot) and supported in `kestrel-cli demo`/`infer-test --warudo`.
- **6-Step Phonetic Calibration with `Silence` Baseline (`kestrel-capture`, `kestrel-signal`, `kestrel-app`):** adds a leading **Step 1/6 `Silence` (mouth closed, not talking)** step modeled after VTube Studio's noise-floor calibration. Measures both your acoustic room noise floor (`silence_calibrated`, `silence_rms_ref`) and closed-mouth resting blendshape baselines — keeping noisy rooms gated while unlocking quiet dynamic microphones below the old fixed `0.012` RMS gate.

## [1.2.2] - 2026-12-26

### Changed
- **Per-sound manual Phonetic Calibration (`kestrel-signal`, `kestrel-app`):** updated the 5-step phonetic wizard to pure VRM vowels (**`Ah · Ee · Oo · Eh · Oh`**), waiting cleanly on each vowel until you press **Start** (or **Space** / **Enter**), ignoring a `0.15 s` click-settle grace window, and averaging a steady `1.20 s` hold so lead-in mouth movement never contaminates calibration. Added **Skip** and **Esc** cancel controls.

## [1.2.1] - 2026-12-26

### Added
- **Live DirectML latency telemetry** (`kestrel-cli`): `infer-test` now supports `--frames <N>` and `--preset <eco|bal|perf|auto>` and reports steady-state warmup-excluded `avg`, `p50`, `p95`, `p99`, and `max` inference latency in milliseconds.

### Fixed
- **Body & hands loader retry latch** (`kestrel-inference`): `FastOnnxBackend` now tracks the last attempted `body_ready` state with a 10-second cooldown and retained diagnostic error, preventing per-frame ONNX session reload storms if `hand_detector.onnx` exists with expected file size but fails to load. Also skips per-frame `inspect_models()` filesystem checks once fully loaded.
- **Progressive idle palm-discovery throttling** (`kestrel-inference`): `BodyHandTracker` ramps palm discovery down cleanly when no hands are visible (`30 Hz` <3 s → `10 Hz` 3–15 s → `5 Hz` 15 s+, ~83% idle GPU reduction) while waking instantaneously when BlazePose spots a wrist entering the frame.

## [1.2.0] - 2026-12-26

### Added
- **Dedicated MediaPipe Palm Detector (`body/hand_detector.onnx`)**: pinned SHA-256 verified Apache-2.0 palm detector (`192×192`, 2016 anchors, 7 keypoints) with multi-hand weighted NMS (`decode_top_detections`), dual-slot temporal 21-point hand tracking, and 4-output ONNX Runtime dispatch (`kestrel_ort_run_f32_quad`).
- **2-Bone Analytical Elbow IK (`kestrel-inference`)**: raising either hand toward your forehead or face solves natural elbow placement anchored to shoulders or the face scaffold even when elbows/hips are out of frame.
- **Hierarchical VMC Arms, Hands & 30 Finger Bones (`kestrel-net`)**: upgrades VMC output to damped Spine torso lean, parent-relative local arm quaternions, full `SO(3)` palm orientation, all 30 VRM finger bone curls (thumb/index/middle/ring/little), and zero local positions on child bones so avatars never stretch or double-rotate.
- **Visual + Audio Phonetic Calibration (`kestrel-capture`, `kestrel-signal`, `kestrel-app`)**: new 10-second `Phonetics` wizard (`Ah · Ee · Oo · Oh · Sss`) capturing personalized mouth blendshape ranges, soft-vowel VRM gains, and local WASAPI microphone formant references (`voice_rms_ref`, `ah_f1_ref`, `ee_f2_f1_ratio`, `oo_f1_frac`, `sss_sib_frac`) preserved alongside standard face/head calibration.

### Fixed
- **Seated upper-body BlazePose ROI** (`kestrel-inference`): anchors seated desk framing on shoulder keypoints (`kp[2]`/`kp[3]`) and neck-relative world coordinates instead of chasing off-screen hips, with natural seated rest poses when elbows leave frame.
- **180° inverted hand crop angle** (`kestrel-inference`): fixed wrist-to-knuckle ROI angle from `-PI/2 - atan2(-dy, dx)` to `atan2(dx, -dy)` so upright hands are cropped right-side up instead of upside-down.
- **Mirrored pose L/R joint swap & smoothing** (`kestrel-signal`): `mirror_x` now swaps Left/Right shoulders, elbows, wrists, and hips; added 1-Euro adaptive smoothing, reacquisition filter resets, and jump slew clamping on upper-body pose and both hands.

## [1.1.2] - 2026-12-26

### Fixed
- **Strict startup camera identity** (`kestrel-app`): `resolve_saved_camera` now requires an exact `symbolic_link` match whenever one is saved and never falls back to matching `camera_name`, preventing selection of a second identical-model webcam when the saved camera is disconnected. Legacy settings without a symbolic link still match by name. Added unit test coverage.
- **Full Laminar release in Privacy Mode** (`kestrel-app`): entering Freeze / Privacy Mode (`F9` / `Ctrl+Shift+F9`) now drops `LaminarPassthrough` instead of holding the connection allocated, gates recreation while Privacy Mode is active, and reports the Laminar health indicator as Off instead of an error state. Laminar recreates automatically when Privacy Mode ends.
- **Global hotkey conflict alerts** (`kestrel-app`): startup checks both `RegisterHotKey()` results (`Ctrl+Shift+F8` and `Ctrl+Shift+F9`) and surfaces a 9-second warning toast if another application has already claimed either shortcut, noting that in-window `F8`/`F9` remain active. Added unit test coverage.

## [1.1.1] - 2026-12-26

### Fixed
- **Strict USB camera identity on reconnect** (`kestrel-capture`): `select_camera_index` requires an exact `symbolic_link` match whenever one is recorded and never silently falls back to a different webcam index if the selected camera is unplugged. Added unit test coverage.
- **True hardware-off Privacy Mode** (`kestrel-app`): toggling Freeze / Privacy Mode (`F9` / `Ctrl+Shift+F9`) now releases `CameraCapture`, `WasapiMicAnalyzer`, Laminar passthrough, and the cached Direct2D preview bitmap upstream, then automatically reopens your exact camera on resume.
- **Checked calibration persistence** (`kestrel-app`): `save_slot()` errors now surface honestly in the status bar instead of reporting a successful save.

## [1.1.0] - 2026-12-26

### Added
- **Tactical 478-Point Landmark HUD & 3D Wireframe Rig** (`kestrel-app`): batched Direct2D MediaPipe face contours, structural tessellation wireframe, dual iris gaze reticles, ROI target brackets, pixel-locked 21-point hand skeletons, 3D XYZ orientation gizmo, clickable `HUD: Mesh / Contours / Minimal / Off` toggle, and a perspective-projected 3D parametric wireframe head rig for Demo / Preview-Off modes.
- **Local Audio-Assisted Lip Tracking** (`kestrel-capture`, `kestrel-signal`): zero-dependency WASAPI shared-mode default-microphone 3-band formant analyzer (F1/F2/sibilants) fused into jaw/lip channels when enabled.
- **VRChat OSC & VRCFaceTracking v2 Output** (`kestrel-net`): `127.0.0.1:9000` aligned OSC `#bundle` sender with `/tracking/eye/*` and `/avatar/parameters/v2/*` parameters plus loopback test coverage.
- **Pinned SHA-256 Model Integrity** (`kestrel-inference`, `docs/MODELS.md`): pure-Rust FIPS 180-4 SHA-256 verifier, immutable Hugging Face commit SHAs, exact byte sizes, atomic verified downloads, and `kestrel-cli check-runtime --verify-models`.
- **Streamer Reliability & QoL** (`kestrel-capture`, `kestrel-signal`, `kestrel-app`): graceful tracking-loss fade-to-neutral with optional procedural idle blink, named calibration slots (`P1`/`P2`/`P3`) with Reset and schema-v2 auto-heal, GPU Budget Presets (`Eco` / `Bal` / `Perf` / `Auto`), automatic Media Foundation camera disconnect detection & reconnect, global **`Ctrl+Shift+F9`** freeze/privacy rest hotkey, Minimize to System Tray (`⤓`) with context menu, and live per-output health indicators.
- **Protocol v1 Additive Flags** (`kestrel-proto`, C/C#/Python bindings): `KESTREL_FLAG_TRACKING_DEGRADED` (`1 << 7`), `KESTREL_FLAG_AUDIO_LIPS` (`1 << 8`), `KESTREL_FLAG_FROZEN` (`1 << 9`) — `KestrelFrame` binary layout preserved identically.

### Fixed
- Eliminated Demo mode unthrottled spin-loop pacing bug and switched Direct2D presentation from `IMMEDIATELY` to VSync-locked `NONE`.
- Replaced heuristic chin-coupled head pose with a rigid upper-cranium 3D pose solver (decoupled from jaw opening and blinks), added independent binocular iris gaze (`468` & `473`), and derotated roll-aligned crop input for `face_blendshapes.onnx`.
- Removed silent fallback to `SyntheticBackend` when Fast/GNM fails to load; added explicit `DisabledBackend` diagnostic banners and hard-blocked calibration while in Demo mode.
- Calmed `SyntheticBackend` motion curves to natural breathing, phrase-gated speech, and smoothstepped gaze holds.

## [1.0.0] - 2026-12-26

### Added
- `kestrel-proto`: ABI-stable `KestrelFrame` with 52 ARKit, 68 OpenXR (`XR_ANDROID_face_tracking`), 11 VRM expressions, 21-point left/right hands, 11 upper-body pose landmarks, bidirectional OpenXR↔ARKit mappers, and tear-free double-buffered Win32 Seqlock shared memory IPC (`Local\KestrelTrack_v1`).
- `kestrel-signal`: 1-Euro adaptive smoothing (scalar, vec3, shortest-arc quaternion), blink lock with gaze/pitch hold, RBF posture drift guard & pitch compensation, anatomical mutual-exclusion + C1 soft-knee limiter, VRM vowel solver, and 10-second 5-step guided auto-calibration wizard with `%APPDATA%\PlexusForge\Kestrel\calibration.json` persistence.
- `kestrel-net`: Zero-dependency iFacialMocap UDP (`49983`), pure-Rust RFC OSC 1.0 VMC bundle sender (`39539`) with `Neck`/`LeftUpperArm`/`LeftLowerArm`/`RightUpperArm`/`RightLowerArm` shortest-arc limb rotations, and live pure-Rust RFC 6455 VTube Studio WebSocket client (`ws://127.0.0.1:8001`) with auth token persistence.
- `kestrel-capture`: Native Windows Media Foundation `1280x720@60` NV12→BGRA webcam enumeration & capture thread plus optional dynamic `laminar.dll` zero-camera-lock passthrough.
- `kestrel-inference`: Dynamic loader for system `onnxruntime.dll` with DirectML GPU acceleration (plus automatic DML→CPU fallback, pair/triple-output single dispatch), `SyntheticBackend`, `FastOnnxBackend` (BlazeFace SSD detector + roll-aligned rotated ROI crop + presence-logit gating + alphabetical MediaPipe 52-blendshape remap), optional alternating-frame 30 Hz `BodyHandTracker` (`pose_detector`, `pose_landmarks`, `hand_landmarks`), pluggable hybrid `GnmProBackend` (`gmr_v4.onnx` + `gnm_openxr_mapper_v4.onnx` + companion 6DoF head/gaze/body), and HTTP-200-verified WinHTTP model manager.
- `kestrel-ffi`: Stable C99 ABI (`kestrel.dll`) with headers (`include/kestrel.h`, `include/kestrel.hpp`), CMake package config, C# / Unity binding (`PlexusForge.Kestrel` with `KestrelPublisher`/`KestrelSubscriber`/`KestrelRuntime`), zero-dependency Python ctypes binding (`bindings/python/kestrel.py`), and runnable `examples/`.
- `kestrel-cli`: Headless CLI (`list-cameras`, `check-runtime`, `capture-test`, `infer-test`, `demo`, `download-models [--body | --all]`) plus offline `scripts/export-gnm-onnx.py`.
- `kestrel-app`: Frameless Win11 Direct2D + DirectWrite desktop studio (`kestrel.exe`) styled with the PlexusOS "Smoke" palette (`#0B0C0E` / `#3CA0FF`), persistent `%APPDATA%\PlexusForge\Kestrel\settings.json`, global `Ctrl+Shift+F8` recenter hotkey, deadline-paced 60 Hz output loop, Camera Preview toggle, minimized low-overhead pause, and 21-point hand skeleton overlay.
- Packaging: `scripts/build.ps1`, `installer/package.ps1` with PE export/import audit, and Inno Setup 6 installer (`installer/kestrel.iss`).
