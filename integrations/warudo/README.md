# Kestrel Native Warudo Plugin

Drop-in native Warudo integration for **Kestrel Studio v1.3.0+**. No Unity Editor, no external DLLs, and no manual blueprint wiring required.

It receives Kestrel's compact 948-byte **`"KSRW"` v1 binary UDP** stream on `127.0.0.1:49990`, registers **Kestrel** directly inside Warudo's **Setup Motion Capture** wizard (Face + Upper Body & 30-bone Hands), and provides custom Blueprint nodes for automation.

## Quick Install

Run the installer script (auto-detects your Steam Warudo library):

```powershell
powershell -ExecutionPolicy Bypass -File .\install-warudo-plugin.ps1
```

Optional flags:

- `-WarudoPath "D:\Games\Warudo"` — specify a custom Warudo directory
- `-Uninstall` — remove `KestrelWarudoPlugin.cs` from Warudo's `Playground` folder

Warudo automatically compiles and hot-reloads `Warudo_Data\StreamingAssets\Playground\KestrelWarudoPlugin.cs`.

## Setup in Warudo

1. Open **Kestrel Studio** and ensure **Warudo Tracker :49990** is toggled **ON** (enabled by default).
   - Enable **Body & Hands (3D)** if you want seated upper-body spine lean, arms, and articulated fingers.
   - Optionally enable **Audio-Assisted Lips** and run the 6-step **Phonetics** wizard (`Silence · Ah · Ee · Oo · Eh · Oh`).
2. In **Warudo**, select your **Character** → **Setup Motion Capture**:
   - **Face Tracking:** choose **`Kestrel (Webcam / DirectML)`**
     - **Lip Sync:** leave **Disabled** to use Kestrel's calibrated mouth tracking & Phonetic Audio-Assisted Lips directly, **or** enable Warudo's **Lip Sync / Hybrid Mode** if you prefer driving vowels from a Warudo microphone profile.
   - **Pose Tracking (optional):** choose **`Kestrel (Upper Body & Hands)`**
3. Click **OK** — Warudo builds the full Character Motion Capture blueprint automatically using a single `Kestrel Tracker` singleton asset.

## Tracker Asset Settings

| Setting | Default | Description |
| --- | --- | --- |
| **UDP Port** | `49990` | Must match `warudo_addr` in Kestrel Studio (`%APPDATA%\PlexusForge\Kestrel\settings.json`). |
| **Enable Face & Gaze Tracking** | `true` | Drives 52 ARKit blendshapes, head position/rotation, and binocular eye gaze. |
| **Enable Upper-Body & Hand Tracking** | `true` | Drives spine lean, neck, upper/lower arms, palms, and all 30 finger bones. |
| **Seated Torso Lean Intensity** | `0.35` | Blends Kestrel's damped spine lean onto your avatar's `Spine` bone. |
| **Keep Arms Tracked Without Hands** | `false` | When off (recommended for seated desk streams), lowering your hands below the webcam releases arms smoothly back to Warudo's idle/keyboard animation. |
| **Release Tracking in Privacy Mode** | `false` | When off, Kestrel's Privacy Mode (`Ctrl+Shift+F9`) keeps your avatar parked at neutral with optional idle blinking. When on, marks tracking lost so Warudo fallback animations take over. |

## Custom Blueprint Nodes (`CATEGORY_MOTION_CAPTURE`)

- **`Get Kestrel Tracker Data`**: `IS_TRACKED`, `IS_FACE_TRACKED`, `IS_LEFT_HAND_TRACKED`, `IS_RIGHT_HAND_TRACKED`, `ROOT_POSITION`, `HEAD_POSITION`, `BONE_ROTATIONS`, `BLENDSHAPES` (52 ARKit), and `VRM Expressions` (11 VRM).
- **`Get Kestrel Status`**: `Is Connected`, `Is Privacy / Frozen`, `Is Audio Lips Speaking`, `Is Blink Locked`, `Is Tracking Degraded`, `Is Calibrated`, `Active Engine`, `Confidence`, `Inference (ms)`, and `Tracker FPS`.
- **`On Kestrel State Changed`**: flow triggers for **`On Privacy / Freeze Entered / Exited`**, **`On Face Tracking Lost / Recovered`**, and **`On Audio Lips Speech Started / Stopped`** (e.g., auto-toggle a BRB overlay or prop when pressing `Ctrl+Shift+F9`).
