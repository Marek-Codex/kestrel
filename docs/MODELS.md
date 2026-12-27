# Model Licensing, Attribution & SHA-256 Integrity

Kestrel downloads optional ONNX models directly from immutable Hugging Face commit revisions into `%LOCALAPPDATA%\PlexusForge\Kestrel\models\`. Every file is verified against its pinned exact byte size and SHA-256 digest before being atomically moved into place.

## Pinned Model Packs

| Pack | Local Path | Upstream Repository | Commit SHA | Bytes | SHA-256 | License |
|---|---|---|---|---:|---|---|
| Fast Face | `fast/face_detector.onnx` | `fernandotonon/QtMeshEditor-models` | `ab9607f76dbb6870fb3a057144a1d4280693c6f2` | `418,437` | `02a04d5d37c3558dc4d5274f7f8f0f0f01ac94e46c5ffb2cee82395d47e23181` | Apache-2.0 (MediaPipe BlazeFace) |
| Fast Face | `fast/face_landmarks.onnx` | `fernandotonon/QtMeshEditor-facemesh-onnx` | `32714088ed9830a98df6ee653ad406a3b83ef014` | `4,920,979` | `d16e5a55e6a480284d468ee32469692464049518c311662ab3956681de31e3e9` | Apache-2.0 (MediaPipe Face Mesh v2) |
| Fast Face | `fast/face_blendshapes.onnx` | `fernandotonon/QtMeshEditor-faceblendshapes-onnx` | `495864b0bae88b0b926b8da8cb85f9022ceaa402` | `1,094,706` | `37cf54d3ccf671f8936427437a1a0b627799e16f20439de3cc35aa189ad40c66` | Apache-2.0 (MediaPipe Blendshapes) |
| Body & Hands | `body/hand_detector.onnx` | `madihoang0310/rfy-hand-landmarker-full-onnx` | `68bff5eed59728fbb0346f243c2ba0fbf5f58ca9` | `4,589,474` | `4c0ef5cdb3ba3a89ccc2b8418bd930950e94f398d65bebf498c145305c20aca5` | Apache-2.0 (MediaPipe Palm Detector Full) |
| Body & Hands | `body/pose_detector.onnx` | `fernandotonon/QtMeshEditor-models` | `ab9607f76dbb6870fb3a057144a1d4280693c6f2` | `11,926,470` | `389df409fbf7f6b163fcc1dfbea307ac30f21b75e6c84d96f5b41c7b732ffde4` | Apache-2.0 (MediaPipe BlazePose) |
| Body & Hands | `body/pose_landmarks.onnx` | `fernandotonon/QtMeshEditor-models` | `ab9607f76dbb6870fb3a057144a1d4280693c6f2` | `12,766,212` | `528137735df0bf09f491de38d67532f85cf0962d01e8dd28dcf95709c66479d9` | Apache-2.0 (MediaPipe BlazePose Full) |
| Body & Hands | `body/hand_landmarks.onnx` | `madihoang0310/rfy-hand-landmarker-full-onnx` | `68bff5eed59728fbb0346f243c2ba0fbf5f58ca9` | `10,903,307` | `df3a290ce352688c66a9783a77b0567966abbfddee4673bac90e0e035cbf3aa2` | Apache-2.0 (MediaPipe Hand Landmarker Full) |

| GNM Pro | `gnm/gmr_v4.onnx` | `google/gmr-v4` (`models-gnm-v4.0`) | `d035e2875e132e7b82924862c5e05974b041364c` | `935,761,338` | `e18beba7710d675e501faa4b2c0f1a714b57e41ef05e4ea00636b6848411e453` | Apache-2.0 (Google GMR v4.0, FP16 weights) |
| GNM Pro | `gnm/gnm_openxr_mapper_v4.onnx` | `google/gnm-expression-mapper-v4` (`models-gnm-v4.0`) | `90363294a9c1d3cefc2e983c6ab9e75ae34d178f` | `2,723,322` | `f65776bbeb7b6f70dc8c5bd946e28dfac5da18c3b84a3e3489f51fe9a4f63595` | Apache-2.0 (Google GNM OpenXR Mapper v4.0) |

## GNM Pro Model Pack Notes

The optional **GNM Pro** pack (~895 MiB total) downloads directly inside **Kestrel Studio** (or via `kestrel-cli download-models --gnm`) from the immutable `models-gnm-v4.0` pre-release on `Marek-Codex/kestrel`. It is exported from Google's official Apache-2.0 TFLite releases using `scripts/export-gnm-onnx.py` (single-input `inference` subgraph, float32 `[0, 1]` RGB input wrapper, tanh-GELU opset-17 decomposition, and FP16 weight storage with FP32 compute).

Numerical parity verified against official Google TFLite interpreters:
- `Expression[383]` cosine similarity: **`0.999999`** (max abs diff `0.002720`)
- `OpenXR[68]` max abs diff: **`0.000194`**

## Integrity Verification

Verify every installed model checksum from the command line:

```powershell
kestrel-cli.exe check-runtime --verify-models
```
