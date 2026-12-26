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

## Optional Pluggable GNM Pro Pack

Place locally exported Apache-2.0 Google GNM v4 ONNX models (`google/gnm-v4`, `google/gmr-v4`, `google/gnm-expression-mapper-v4`) at:

- `gnm/gmr_v4.onnx`
- `gnm/gnm_openxr_mapper_v4.onnx`

Use `scripts/export-gnm-onnx.py` to export offline from your Python environment.

## Integrity Verification

Verify every installed model checksum from the command line:

```powershell
kestrel-cli.exe check-runtime --verify-models
```
