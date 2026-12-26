# Contributing to Kestrel

Thanks for your interest in contributing to **Kestrel**!

## Prerequisites (Windows x64)

- **Rust toolchain** (`x86_64-pc-windows-msvc`) with `rustfmt` and `clippy`
- **Visual Studio Build Tools** (C++ x64 workload — required by `crates/kestrel-inference/build.rs` to compile the dynamic ONNX Runtime C bridge)
- **Optional:** Inno Setup 6 (`ISCC.exe`) for building the Windows installer

## Workspace Layout

```text
crates/
├── kestrel-proto      ABI-stable KestrelFrame (v1) + double-buffered Seqlock IPC
├── kestrel-signal     1-Euro filter, blink lock, drift guard, limiter, loss recovery, calibration
├── kestrel-net        iFacialMocap UDP, VMC OSC, VRChat OSC/VRCFT v2, VTS WebSocket client
├── kestrel-capture    Media Foundation 720p60 capture, WASAPI mic DSP, optional Laminar bridge
├── kestrel-inference  Dynamic onnxruntime.dll + DirectML host, SHA-256 model manager, backends
├── kestrel-ffi        Stable C99 ABI DLL (kestrel.dll)
├── kestrel-cli        Headless diagnostics & smoke-testing CLI (kestrel-cli.exe)
└── kestrel-app        Frameless Win11 Direct2D + DirectWrite desktop studio (kestrel.exe)
```

## Build, Test & Package

```powershell
# Format check, clippy (-D warnings), all tests, and release builds
.\scripts\build.ps1

# Verify runtime & pinned SHA-256 ONNX models
.\target\x86_64-pc-windows-msvc\release\kestrel-cli.exe check-runtime --verify-models

# Build portable app zip, SDK zip, Inno Setup installer, and SHA256SUMS.txt
.\installer\package.ps1 -SkipBuild
```

## Standards & Guardrails

1. **Preserve `KestrelFrame` v1 binary compatibility.** Do not reorder, resize, or remove fields in `crates/kestrel-proto/src/lib.rs` or `include/kestrel.h`. New additive flags may use unused bits in `flags`. Keep C, C++, C#, and Python bindings in sync.
2. **Keep runtime dependencies clean.** Do not introduce GPL/AGPL code, Qt6, CUDA SDK, Python runtime dependencies, or hard link dependencies on `onnxruntime.dll`.
3. **Add tests for behavior changes.** New DSP, signal conditioning, protocol encoding, and geometry math should include deterministic unit tests.
4. **Zero machine-specific paths.** Do not commit local paths, credentials, tokens, or build outputs (`target/`, `dist/`).
5. **Licensing.** All contributions are licensed under the [MIT License](LICENSE).
