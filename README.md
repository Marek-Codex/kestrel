<div align="center">

# Kestrel

[![CI](https://img.shields.io/github/actions/workflow/status/Marek-Codex/kestrel/ci.yml?branch=main&style=flat-square&label=CI&logo=githubactions&logoColor=white)](https://github.com/Marek-Codex/kestrel/actions/workflows/ci.yml)
[![Latest Release](https://img.shields.io/github/v/release/Marek-Codex/kestrel?style=flat-square&color=3CA0FF&label=Release)](https://github.com/Marek-Codex/kestrel/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/Marek-Codex/kestrel/total?style=flat-square&color=A03CFF&label=Downloads)](https://github.com/Marek-Codex/kestrel/releases)
[![Stars](https://img.shields.io/github/stars/Marek-Codex/kestrel?style=flat-square&color=F0B35A&label=Stars)](https://github.com/Marek-Codex/kestrel/stargazers)
![DirectML GPU](https://img.shields.io/badge/DirectML-GPU%20%28NV%2FAMD%2FIntel%29-3CA0FF?style=flat-square)
![Rust](https://img.shields.io/badge/Built%20with-Rust-A03CFF?style=flat-square&logo=rust&logoColor=white)
![Windows x64](https://img.shields.io/badge/Windows-x64-07111C?style=flat-square&logo=windows&logoColor=white)
[![License: MIT](https://img.shields.io/badge/license-MIT-4ED6A7?style=flat-square)](LICENSE)
[![Twitch](https://img.shields.io/badge/Twitch-marekcodex-A03CFF?style=flat-square&logo=twitch&logoColor=white)](https://twitch.tv/marekcodex)
[![Ko-fi](https://img.shields.io/badge/Ko--fi-Support%20Plexus%20Forge-3CA0FF?style=flat-square&logo=kofi&logoColor=white)](https://ko-fi.com/marekcodex)

</div>

**Native Windows VTuber & streamer face, hand, and pose tracking engine — built for ordinary webcams, zero jank, and effortless app integration.** Built by **Plexus Forge** (**MarekCodex**).

> Webcam VTubing shouldn't mean fighting jittery blinks, resting-bitch-face posture drift, or buying an iPhone just to look natural on stream. Kestrel pairs a DirectML-accelerated Rust tracking engine and SHA-256 verified ONNX models with broadcast-grade anti-jank signal conditioning, drop-in outputs for Warudo/VTube Studio/VRChat/VSeeFace, and a clean C/C++/C#/Python SDK.

---

## Kestrel v1.6 vs. Standard Webcam MediaPipe vs. iPhone ARKit

| Feature | Raw Webcam MediaPipe | iPhone ARKit (iFacialMocap) | Kestrel v1.6 |
| --- | --- | --- | --- |
| Hardware required | Standard webcam | iPhone / iPad (TrueDepth) | **Standard webcam** (DirectML GPU) |
| Blink-induced gaze / pitch spikes | Common | Low | **Blink Lock** holds gaze & dampens pitch |
| Looking down / slouching RBF | Stuck frown / squint | Low | **Pitch Compensation & RBF Drift Guard** |
| Eyelid-through-cheek clipping | Frequent | Rare | **Mutual-Exclusion + C1 Soft-Knee Limiter** |
| 10-second personal calibration | Manual sliders | App-dependent | **Guided Face + 6-step Phonetic (`Silence/Ah/Ee/Oo/Eh/Oh`) + Hand wizards** (`P1`–`P3`) |
| Poor lighting / obscured mouth | Loses lip motion | Reliable | **Optional local WASAPI audio-assisted lips** |
| Tracking loss & camera unplug | Freezes or spazzes | Freezes | **Graceful fade-to-neutral + auto-reconnect** |
| External runtime dependencies | Python / heavy DLLs | Dedicated phone + Wi-Fi | **Zero** (uses Windows' built-in `onnxruntime.dll`) |
| 68 OpenXR + hands + upper pose | Separate pipelines | Face only | **Built-in** (Palm-detected hands, seated VRIK + TwistRelaxer, 30 finger bones) |
| Native SDK (zero-copy IPC) | Rarely | UDP only | **Lock-free Seqlock SHM** + C/C++/C#/Python |

---

## App & Engine Compatibility Matrix

| Target App / Engine | Integration Path | Status / Notes |
| --- | --- | --- |
| **Warudo** | **Native Warudo Plugin `:49990`** / iFM `:49983` / VMC `:39539` | Auto-launches zero-UI background daemon + Blueprint nodes |
| **VTube Studio** | Live WebSocket API `ws://127.0.0.1:8001` | Pure-Rust RFC 6455 client, saved auth token |
| **VRChat (VRCFT v2)** | OSC/UDP `127.0.0.1:9000` | Eye tracking + core `/avatar/parameters/v2/*` |
| **VSeeFace / VNyan** | iFacialMocap UDP `:49983` / VMC OSC `:39539` | Full head, gaze, ARKit, VRM & limb bones |
| **OBS Studio** | Optional dynamic `laminar.dll` passthrough | Zero camera lock when sharing webcam with OBS |
| **Unity / Godot / Custom C#** | `bindings/csharp/Kestrel.cs` + `kestrel.dll` | Zero-dependency P/Invoke (`KestrelSubscriber`) |
| **Unreal / C / C++** | `include/kestrel.h` / `kestrel.hpp` + CMake | Stable C99 ABI + RAII C++17 wrappers |
| **Python** | `bindings/python/kestrel.py` + `kestrel.dll` | Zero external packages (`ctypes`) |

---

## For Streamers

### Installation

1. **Windows Installer (Recommended):** Download **`kestrel-1.6.0-windows-x64-installer.exe`** from [Releases](https://github.com/Marek-Codex/kestrel/releases) and run it (registers cleanly in Windows **Installed Apps** with a Start Menu shortcut under *Plexus Forge*).
2. **Portable ZIP:** Extract **`kestrel-1.6.0-windows-x64.zip`** anywhere and launch `kestrel.exe`.

### Quick Start & Hotkeys

- Pick your webcam under **SOURCE** (saved by USB `symbolic_link` across launches).
- Click **Download Fast ONNX Pack** if prompted — all models are pinned to immutable commit hashes and **SHA-256 verified** before installation (see [docs/MODELS.md](docs/MODELS.md)).
- Optionally enable **Body & Hands (3D)**, **Audio-Assisted Lips** (100% local WASAPI mic analysis, off by default), and choose a **GPU Budget Preset** (`Eco` / `Bal` / `Perf` / `Auto`).
- Click **Calibrate** to tune your personal neutral/peak ranges and pitch-to-eyelid slope into slot `P1`, `P2`, or `P3` (blocked in `Demo` mode to prevent contamination), and **Phonetics** to capture your closed-mouth **Silence** noise floor plus your `Ah · Ee · Oo · Eh · Oh` vowel shapes and voice formants.
- Cycle viewport overlay modes anytime with **`HUD: Mesh` / `Contours` / `Minimal` / `Off`**.
- **Hotkeys:**
  - **`F8`** / **`Ctrl+Shift+F8`** (global): Recenter neutral head pose
  - **`F9`** / **`Ctrl+Shift+F9`** (global): Toggle **Freeze / Privacy Rest Mode**
  - **`F5`**: Rescan webcams
  - **`⤓` (Tray icon)**: Minimize to system tray (`~0%` UI rendering overhead)

### Highlights

- **DirectML GPU inference** on NVIDIA, AMD, and Intel using system `onnxruntime.dll` (zero CUDA SDK, zero Python, zero Qt6).
- **Rigid 3D cranium head pose** decoupled from jaw opening & blinks, plus independent binocular **iris gaze** (`468` & `473`).
- **Live output health dots** (`●` healthy, `◐` connecting, `×` error) and **no silent fake fallback** — if a live backend fails, Kestrel reports the error clearly and parks at neutral.
- **VSync Direct2D HUD** with pixel-locked 478-point MediaPipe wireframe overlay and a 3D perspective-projected wireframe rig for Demo / Preview-Off modes.

---

## For Developers

### SDK & Architecture

Download **`kestrel-sdk-1.6.0-windows-x64.zip`** from Releases, or build from source. The SDK includes `kestrel.dll`, `kestrel-cli.exe`, `include/kestrel.h`, `include/kestrel.hpp`, CMake config, C# and Python bindings, the native Warudo plugin (`integrations/warudo/`), runnable `examples/`, and full docs.

```text
crates/
├── kestrel-proto      ABI-stable KestrelFrame (52 ARKit, 68 OpenXR, 11 VRM, hands, upper pose) + Seqlock IPC
├── kestrel-signal     1-Euro filter, blink lock, drift guard, limiter, loss recovery, calibration
├── kestrel-net        Warudo native UDP, iFacialMocap UDP, VMC OSC (limb rotations), VRChat OSC/VRCFT v2, VTS WebSocket
├── kestrel-capture    Windows Media Foundation 720p60 capture, WASAPI mic DSP, optional laminar.dll bridge
├── kestrel-inference  Dynamic onnxruntime.dll + DirectML host, SHA-256 model manager, Fast/Body/GNM Pro
├── kestrel-ffi        Stable C99 ABI DLL (kestrel.dll) for C/C++/C#/Unity/Warudo/Unreal/Godot/Python
├── kestrel-cli        Headless diagnostics & smoke-testing CLI (kestrel-cli.exe)
└── kestrel-app        Frameless Win11 Direct2D + DirectWrite desktop studio (kestrel.exe)
integrations/
└── warudo/            Native Warudo plugin (Setup Motion Capture templates + Blueprint nodes)
examples/              Runnable C, Python, and Unity/Warudo receiver samples
scripts/               build.ps1 and offline export-gnm-onnx.py helper
```

### CLI Diagnostics

```powershell
kestrel-cli.exe list-cameras
kestrel-cli.exe check-runtime --verify-models
kestrel-cli.exe download-models            # Fast face pack (detector + landmarks + blendshapes)
kestrel-cli.exe download-models --all      # Fast + Body & Hands + GNM Pro pack
kestrel-cli.exe download-models --gnm      # Optional GNM Pro pack (~895 MiB, Google GNM v4.0)
kestrel-cli.exe capture-test 0
kestrel-cli.exe infer-test 0 [--body] [--gnm] [--warudo] [--vts]
kestrel-cli.exe demo --seconds 3 [--warudo] --ifacial --vmc [--vts] [--warudo-addr IP:PORT] [--ifacial-addr IP:PORT] [--vmc-addr IP:PORT]
```

### Build from Source (Windows x64)

Requirements: Rust MSVC toolchain (`x86_64-pc-windows-msvc`) and Visual Studio Build Tools (C++ x64). Optional: Inno Setup 6 for the installer.

```powershell
.\scripts\build.ps1
.\installer\package.ps1 -SkipBuild
```

---

## Documentation

- [docs/PROTOCOL.md](docs/PROTOCOL.md) — `KestrelFrame` v1 layout, Seqlock IPC, flag bits, and network specs
- [docs/INTEGRATION.md](docs/INTEGRATION.md) — copy-paste setup for Warudo, VTS, C, C#, and Python
- [docs/MODELS.md](docs/MODELS.md) — pinned upstream repositories, Apache-2.0 attribution, and SHA-256 hashes
- [CHANGELOG.md](CHANGELOG.md) — release notes
- [CONTRIBUTING.md](CONTRIBUTING.md) — contributor guide & ABI stability rules
- [SECURITY.md](SECURITY.md) — privacy guarantee, model integrity, and vulnerability reporting

## License

MIT — see [LICENSE](LICENSE).
