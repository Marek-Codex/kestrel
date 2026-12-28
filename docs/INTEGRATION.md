# Integrating Kestrel

Kestrel is designed so both **VTuber users** (zero code) and **engine/app developers** (Warudo, Unity, Unreal, Godot, Blender, custom tools) can integrate it in minutes.

## Option 1 — Native Warudo Plugin (Recommended for Warudo)

1. Run `integrations\warudo\install-warudo-plugin.ps1` (auto-detects your Steam Warudo installation, installs `KestrelWarudoPlugin.cs` into `Warudo_Data\StreamingAssets\Playground\`, and writes `kestrel-path.txt` for zero-config auto-launch).
2. In Warudo, open **Character → Setup Motion Capture** and pick **`Kestrel (Webcam / DirectML)`** for Face Tracking and/or **`Kestrel (Upper Body & Hands)`** for Pose Tracking.
3. Choose your webcam in **Input Camera** — Warudo automatically launches Kestrel silently in the background (or attaches if Kestrel Studio is already open) and closes it automatically when Warudo exits. Click **Open Kestrel Studio (Calibrate / HUD)** on the `Kestrel Tracker` asset whenever you want to calibrate or inspect the HUD.
4. See [integrations/warudo/README.md](../integrations/warudo/README.md) for Lip Sync auto-coordination, seated arm-release options, and Blueprint trigger nodes (`On Kestrel State Changed`, `Get Kestrel Status`).

## Option 2 — Zero-Code (VSeeFace / VNyan / Warudo Fallback)

1. Launch **Kestrel Studio** (`kestrel.exe`).
2. Keep **iFacialMocap :49983**, **VMC OSC :39539**, **VTube Studio :8001**, and/or **VRChat OSC :9000** toggled **ON**.
3. In Warudo / VSeeFace / VNyan, enable **iFacialMocap Receiver** on port `49983` or **VMC Receiver** on port `39539`. In VTube Studio, approve the **Kestrel Studio** plugin popup once (the token is saved to `%APPDATA%\PlexusForge\Kestrel\vts_token.txt`).
4. Target IP/ports can be customized in `%APPDATA%\PlexusForge\Kestrel\settings.json` for dual-PC setups. No iPhone required.

## Option 3 — C99 / C++ (`kestrel.dll`)

```c
#include "kestrel.h"
#include <stdio.h>

int main(void) {
    KestrelSubscriber *sub = kestrel_subscriber_create(NULL);
    KestrelFrame frame = {0};
    if (kestrel_subscriber_poll(sub, &frame) == KESTREL_POLL_UPDATED) {
        printf("frame=%llu jawOpen=%.2f\n",
               (unsigned long long)frame.frame_number,
               frame.arkit[17]);
    }
    kestrel_subscriber_destroy(sub);
    return 0;
}
```

CMake consumers can point `Kestrel_DIR` at `cmake/` and link against `Kestrel::kestrel`.

## Option 4 — Standalone Anti-Jank Signal Processor (Embed in Your Own Tracker)

Even if your app runs its own vision model, you can feed raw `KestrelFrame` structs into `kestrel_signal_process()` to get blink lock, RBF drift guard, pitch compensation, anatomical soft-knee limiting, 1-Euro smoothing, and VRM vowels:

```c
KestrelSignal *sig = kestrel_signal_create();
kestrel_signal_set_config_json(sig, "{\"blink_lock_enabled\":true,\"smoothing\":0.45}");
kestrel_signal_process(sig, &raw_frame, 1.0f / 60.0f, &clean_frame);
kestrel_signal_destroy(sig);
```

## Option 5 — C# / Unity / Warudo Plugin

Drop `kestrel.dll` into `Plugins/x86_64/` and include `bindings/csharp/Kestrel.cs`:

```csharp
using PlexusForge.Kestrel;

using var sub = new KestrelSubscriber();
var frame = KestrelFrame.Create();
if (sub.Poll(ref frame) == PollStatus.Updated)
{
    float jawOpen = frame.ArKit[17];
    bool blinkLocked = (frame.Flags & (uint)FrameFlags.BlinkLocked) != 0;
}
```

## Option 6 — Python (`ctypes`, Zero External Packages)

```python
import sys
sys.path.insert(0, "bindings/python")
import kestrel

frame = kestrel.KestrelFrame()
with kestrel.KestrelSubscriber() as sub:
    if sub.poll(frame) == kestrel.PollStatus.UPDATED:
        print(frame.frame_number, frame.arkit[17])
```

## Model Packs

Models live under `%LOCALAPPDATA%\PlexusForge\Kestrel\models\` and are verified by exact byte size and SHA-256 checksum (see [MODELS.md](MODELS.md)):

- `fast/face_detector.onnx`, `fast/face_landmarks.onnx`, `fast/face_blendshapes.onnx` — auto-downloaded via `kestrel-cli download-models` or the **Download Fast ONNX Pack** button in Kestrel Studio.
- `body/hand_detector.onnx`, `body/hand_landmarks.onnx` — optional palm detector & 21-point hand pack (~15.5 MB, paired with the calm seated head-anchored upper-body scaffold) via `kestrel-cli download-models --body` (or `--all`) or the **Download Body & Hands Pack** button in Studio.
- `gnm/gmr_v4.onnx` & `gnm/gnm_openxr_mapper_v4.onnx` — optional **GNM Pro** Apache-2.0 Google GNM v4.0 pack (~895 MiB, 68 OpenXR + tongue blendshapes) downloaded in one click from **Kestrel Studio** (**Download GNM Pro Pack**), Warudo, or `kestrel-cli download-models --gnm`. Exported from upstream Google TFLite releases with `scripts/export-gnm-onnx.py`.

Runnable integration samples are bundled under `examples/` (`c_subscriber.c`, `python_receiver.py`, `UnityWarudoReceiver.cs`).
