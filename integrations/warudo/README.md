# Kestrel Native Warudo Plugin

Drop-in native Warudo integration for **Kestrel Studio v1.6.0+**. No Unity Editor, no external DLLs, and no manual blueprint wiring required.

When you select **Kestrel** in Warudo's **Setup Motion Capture** wizard, Warudo **automatically launches Kestrel silently in the background** (`kestrel.exe --background --warudo-managed`) attached to Warudo's Win32 Job Object — closing Warudo stops the background tracker automatically. If you already have Kestrel Studio open, Warudo attaches to it seamlessly instead of starting a second copy.

It receives Kestrel's compact 1004-byte (948-byte base + 56-byte VRIK hand target extension) **`"KSRW"` v1 binary UDP** stream on `127.0.0.1:49990`, sends loopback-only **`"KSRC"` v1 control commands** on `127.0.0.1:49991`, registers **Kestrel** directly in **Setup Motion Capture** (Face + Upper Body & 30-bone Hands), and provides custom Blueprint nodes for automation.

## Quick Install

Run the installer script (auto-detects your Steam Warudo library and links `kestrel.exe` for zero-config auto-launch via `kestrel-path.txt` inside `Playground`):

```powershell
powershell -ExecutionPolicy Bypass -File .\install-warudo-plugin.ps1
```

Optional flags:

- `-WarudoPath "D:\Games\Warudo"` — specify a custom Warudo directory
- `-Uninstall` — remove `KestrelWarudoPlugin.cs` and `kestrel-path.txt` from Warudo's `Playground` folder

Warudo automatically compiles and hot-reloads `Warudo_Data\StreamingAssets\Playground\KestrelWarudoPlugin.cs`.

## Setup in Warudo

1. In **Warudo**, select your **Character** → **Setup Motion Capture**:
   - **Face Tracking:** choose **`Kestrel (Webcam / DirectML)`**
     - Pick your webcam in **Input Camera** (Warudo only lists the camera name and never steals hardware lock from Kestrel's Media Foundation capture).
     - Leave **Auto-Launch Kestrel in Background** enabled (default).
     - **Lip Sync:** leave **Disabled** to use Kestrel's calibrated mouth tracking & Phonetic Audio-Assisted Lips. If you set Warudo's **Lip Sync** to **Always Enabled**, Kestrel's own mic lip sync is automatically turned off to prevent double-driving mouth vowels.
   - **Pose Tracking (optional):** choose **`Kestrel (Upper Body & Hands)`**
2. Click **OK** — Warudo builds the full Character Motion Capture blueprint automatically using a single `Kestrel Tracker` singleton asset and launches Kestrel silently in the background.
3. Click **Open Kestrel Studio (Calibrate / HUD)** on the `Kestrel Tracker` asset anytime you want to run the 10-second **Calibrate** wizard, 6-step **Phonetics** wizard (`Silence · Ah · Ee · Oo · Eh · Oh`), or view the live 478-point HUD. Closing that window hides it right back to the background without stopping Warudo tracking.

## Tracker Asset Settings

| Setting | Default | Description |
| --- | --- | --- |
| **Auto-Launch Kestrel in Background** | `true` | Spawns `kestrel.exe --background --warudo-managed` in Warudo's Job Object (or attaches if already running). |
| **Input Camera** | System default | Webcam friendly name synced to Kestrel via `"KSRC"` without locking the device in Warudo. |
| **Freeze / Privacy Mode** | `false` | Releases webcam, mic, and Laminar passthrough inside Kestrel; mirrors global hotkey `Ctrl+Shift+F9`. |
| **UDP Port** | `49990` | Telemetry port (`"KSRW"`); companion localhost control channel (`"KSRC"`) uses `Port + 1` (`49991`). |
| **Sync Settings to Kestrel** | `true` | Pushes camera, engine, GPU budget, profile slot, body/hand toggle, and audio lips to Kestrel. Automatic syncs and reconnects intentionally omit **Freeze / Privacy Mode** so a locally activated `Ctrl+Shift+F9` privacy state is never cleared unexpectedly; only explicit toggles of **Freeze / Privacy Mode** sync that flag. |
| **Tracking Engine** | `Fast ONNX` | Selects `Fast ONNX (DirectML)` or `GNM Pro (Hybrid v4)`. |
| **GPU Budget Preset** | `Balanced` | `Economy`, `Balanced`, `Performance`, or `Adaptive`. |
| **Calibration Slot** | `Profile 1 (P1)` | Switches between saved calibration profiles `P1`, `P2`, and `P3`. |
| **Audio-Assisted Lips (Kestrel WASAPI)** | `false` | Enables Kestrel's local microphone formant fusion (auto-disabled if Warudo Lip Sync is `Always Enabled`). |
| **Enable Face & Gaze Tracking** | `true` | Drives 52 ARKit blendshapes, head position/rotation, and binocular eye gaze. |
| **Eyebrow Sensitivity** | `1.00` | Fine-tune multiplier on top of Kestrel's core calibrated eyebrow gain (`1.15×`) before Warudo's blendshape mapper. |
| **Drive VRM Preset Emotions** | `false` | Optional for VRM 0.x / 1.0 avatars without 52 ARKit Perfect-Sync blendshapes: drives `Angry`/`angry`, `Sorrow`/`sad`, `Fun`/`relaxed`, and `Surprised`/`surprised` without forcing happy closed-eye arches. |
| **Enable Upper-Body & Hand Tracking** | `true` | Syncs Kestrel's `Body & Hands (3D)` toggle and drives spine lean, neck, VRIK arms, palms, and all 30 finger bones. |
| **Invert Hands (Swap Left / Right)** | `false` | Swaps Left and Right arm/hand/finger mapping independently of head tracking. Leave off for standard mirror-style webcam tracking. |
| **Hand Reach Scale** | `1.00` | Scales X/Y hand reach distance around your calibrated head/ear anchor inside Kestrel (`0.50–2.00`). |
| **Hand Depth Offset (m)** | `0.00` | Pushes both hands forward (`+`) or back (`-`) relative to your calibrated face plane inside Kestrel (`-0.20` to `0.25`). |
| **Finger Curl Intensity** | `1.00` | Fine-tune multiplier on top of Kestrel's core calibrated finger curl gain (`1.05×`) across all 30 VRM humanoid finger joints. |
| **Invert Thumb Curl (Legacy Rigs)** | `false` | Leave disabled for standard VRM 1.0 / VRM 0.x humanoids. Enable only if a custom rig has inverted local thumb axes. |
| **Seated Torso Lean Intensity** | `0.00` | Warudo's built-in Head IK / Body Movement already leans the torso smoothly with head motion. Raise this slider to blend extra shoulder-tracked spine lean on wide-angle shots. |
| **Seated Armrest Tuck** | `0.45` | Biases VRIK elbow posture downward toward chair armrests (`0` = free-standing VR posture, `0.45` = natural desk armrest posture). |
| **Elbow Swivel Offset (°)** | `-10` | Fine-tunes VRIK elbow swivel angle (`-90°` to `+90°`; negative tucks inward toward your torso). |
| **Shoulder Follow Weight** | `0.22` | How much the avatar's clavicles/shoulders subtly follow raised-arm reach inside VRIK (`0.00–0.60`). |
| **Forearm Twist Share** | `0.65` | Distributes forearm pronation/supination twist between `LowerArm` and `Hand` via FinalIK `TwistRelaxer` (`0.65` = balanced 65/35 split). |
| **Keep Arms Tracked Without Hands** | `false` | When off (recommended for seated desk streams), lowering your hands below the webcam releases arms smoothly back to Warudo's idle/keyboard animation. |
| **Release Tracking in Privacy Mode** | `false` | When off, Privacy Mode keeps your avatar parked at neutral with optional idle blinking. When on, marks tracking lost so Warudo fallback animations take over. |
| **Custom kestrel.exe Path** | *(auto)* | Optional override if running Kestrel from a custom portable directory. |

## Custom Blueprint Nodes (`CATEGORY_MOTION_CAPTURE`)

- **`Get Kestrel Tracker Data`**: `IS_TRACKED`, `IS_FACE_TRACKED`, `Is Pose Tracked`, `IS_LEFT_HAND_TRACKED`, `IS_RIGHT_HAND_TRACKED`, `ROOT_POSITION`, `HEAD_POSITION`, `BONE_ROTATIONS`, `BLENDSHAPES` (52 ARKit), and `VRM Expressions` (11 VRM).
- **`Get Kestrel Status`**: `Is Connected`, `Is Privacy / Frozen`, `Is Audio Lips Speaking`, `Is Blink Locked`, `Is Tracking Degraded`, `Is Calibrated`, `Active Engine`, `Confidence`, `Inference (ms)`, and `Tracker FPS`.
- **`On Kestrel State Changed`**: flow triggers for **`On Privacy / Freeze Entered / Exited`**, **`On Face Tracking Lost / Recovered`**, and **`On Audio Lips Speech Started / Stopped`** (e.g., auto-toggle a BRB overlay or prop when pressing `Ctrl+Shift+F9`).
