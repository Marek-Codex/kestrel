# Security Policy

## Privacy Guarantee

Kestrel processes all tracking data **100% locally on your machine**:

- **Webcam frames** are processed in memory via Windows Media Foundation and DirectML/ONNX Runtime. No frames are recorded, uploaded, or transmitted outside your machine (unless you explicitly opt into local Laminar passthrough to OBS).
- **Audio-Assisted Lip Tracking** is **off by default**. When enabled, Kestrel analyzes live WASAPI microphone formant energy in memory only — no audio is ever saved or transmitted.
- **VTube Studio auth tokens** and **settings/calibration profiles** are stored locally under `%APPDATA%\PlexusForge\Kestrel\`.

## Model Integrity

Downloaded ONNX model packs are pinned to immutable Hugging Face commit revisions and checked against exact byte sizes and **SHA-256** digests before atomic installation. Verify installed models anytime with:

```powershell
kestrel-cli.exe check-runtime --verify-models
```

See [docs/MODELS.md](docs/MODELS.md) for the full list of upstream repositories, licenses, commits, and SHA-256 hashes.

## Reporting a Vulnerability

Please report security issues privately via **GitHub Security Advisories** on the repository (or by opening a minimal non-exploit issue requesting a private contact channel). Include the affected Kestrel version, reproduction steps, and potential impact. We will acknowledge reports as promptly as possible and publish a patched release once verified.
