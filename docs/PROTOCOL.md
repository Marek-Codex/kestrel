# Kestrel Wire & IPC Protocol (v1)

## 1. Shared Memory Transport (`Local\KestrelTrack_v1`)

Kestrel publishes tracking frames using a **single-writer, multi-reader, lock-free double-buffered Seqlock** backed by a named Windows pagefile mapping.

- Default channel name: `kestrel_default` (maps to Win32 object `Local\KestrelTrack_v1`, or `Local\KestrelTrack_v1_<channel>` for named channels).
- Magic: `0x5254534B` (`"KSTR"` little-endian).
- Protocol version: `1`.
- Writer increments the sequence counter to an **odd** value, writes into the inactive slot, issues a release fence, and stores the next **even** sequence value.
- Readers copy the active slot and retry if the sequence counter changed or was odd — guaranteeing **tear-free snapshots** with zero mutexes and sub-microsecond latency.

## 2. `KestrelFrame` Memory Layout (`#[repr(C)]`)

| Field | C Type | Notes |
|---|---|---|
| `version` | `uint32_t` | `1` |
| `flags` | `uint32_t` | Bitmask (`KESTREL_FLAG_*`) |
| `frame_number` | `uint64_t` | Monotonic frame counter |
| `timestamp_ns` | `uint64_t` | Windows QPC timestamp in nanoseconds |
| `confidence` | `float` | `[0, 1]` tracking confidence |
| `inference_ms` | `float` | Backend inference time in milliseconds |
| `fps` | `float` | Smoothed publish rate |
| `reserved0` | `uint32_t` | Padding / future use (`0`) |
| `head_pos[3]` | `float[3]` | Meters, right-handed (`+X` right, `+Y` up, `+Z` toward viewer) |
| `head_quat[4]` | `float[4]` | Unit quaternion `[x, y, z, w]` |
| `head_euler_deg[3]` | `float[3]` | Degrees `[pitch, yaw, roll]` (YXZ order) |
| `left_eye_euler_deg[2]` | `float[2]` | Degrees `[pitch, yaw]` |
| `right_eye_euler_deg[2]` | `float[2]` | Degrees `[pitch, yaw]` |
| `arkit[52]` | `float[52]` | 52 Apple ARKit / iFacialMocap weights in `[0, 1]` |
| `openxr[68]` | `float[68]` | 68 OpenXR (`XR_ANDROID_face_tracking`) weights (63 face + 5 tongue) |
| `vrm[11]` | `float[11]` | `A, I, U, E, O, Blink_L, Blink_R, Joy, Angry, Sorrow, Fun` |
| `left_hand[21][3]` | `float[21][3]` | 21 3D landmarks (wrist = `0`) |
| `right_hand[21][3]` | `float[21][3]` | 21 3D landmarks (wrist = `0`) |
| `pose_upper[11][3]` | `float[11][3]` | Nose, L/R shoulders, elbows, wrists, hips, neck, spine |

### Flags Bitmask

| Flag | Bit | Meaning |
|---|---|---|
| `KESTREL_FLAG_FACE_VALID` | `1 << 0` | Face pose & blendshapes are valid |
| `KESTREL_FLAG_LEFT_HAND_VALID` | `1 << 1` | Left hand landmarks valid |
| `KESTREL_FLAG_RIGHT_HAND_VALID` | `1 << 2` | Right hand landmarks valid |
| `KESTREL_FLAG_POSE_VALID` | `1 << 3` | Upper-body pose landmarks valid |
| `KESTREL_FLAG_CALIBRATED` | `1 << 4` | Personalized calibration profile active |
| `KESTREL_FLAG_BLINK_LOCKED` | `1 << 5` | Gaze & head pitch spike held during blink |
| `KESTREL_FLAG_GNM_ENGINE` | `1 << 6` | Frame produced by GNM Pro backend |
| `KESTREL_FLAG_TRACKING_DEGRADED` | `1 << 7` | Low confidence or tracking-loss decay active |
| `KESTREL_FLAG_AUDIO_LIPS` | `1 << 8` | Audio-assisted microphone formant fusion active |
| `KESTREL_FLAG_FROZEN` | `1 << 9` | Privacy / freeze rest mode active |
| `KESTREL_FLAG_MIRRORED` | `1 << 10` | Frame channels are X-mirrored (`mirror_x` selfie space); canonicalized back automatically by `"KSRW"` and iFacialMocap senders |

## 3. Network Outputs

- **Kestrel Native Warudo UDP (`127.0.0.1:49990`)**: **1004-byte** little-endian `"KSRW"` (`0x5752534B`) v1 datagram (948-byte backward-compatible base + 56-byte VRIK hand target extension) carrying:
  - Bytes `0..48` header: `magic` (`u32`), `version` (`u32 = 1`), `flags` (`u32`), `rig_mask` (`u32`), `frame_number` (`u64`), `timestamp_ns` (`u64`), `confidence` (`f32`), `inference_ms` (`f32`), `fps` (`f32`), `reserved` (`u32 = 0`).
  - Bytes `48..88` Unity left-handed face/gaze: `head_pos` (`3×f32`), `head_euler_deg` (`3×f32`), `left_eye_euler_deg` (`2×f32`), `right_eye_euler_deg` (`2×f32`).
  - Bytes `88..296`: 52 ARKit blendshapes (`f32[52]`).
  - Bytes `296..340`: 11 VRM expressions (`f32[11]`).
  - Bytes `340..948`: 38 Unity Humanoid parent-relative quaternions `[x, y, z, w]` (`Spine`, `Neck`, `LeftUpperArm`, `RightUpperArm`, `LeftLowerArm`, `RightLowerArm`, `LeftHand`, `RightHand`, 15 left finger bones `Thumb..Little × Prox/Inter/Dist`, 15 right finger bones `Thumb..Little × Prox/Inter/Dist`).
  - Bytes `948..1004` (VRIK hand target extension): `left_wrist_head_rel` (`3×f32`), `right_wrist_head_rel` (`3×f32`), `left_hand_world` (`quat`), `right_hand_world` (`quat`).
  - `rig_mask` bits: `POSE_VALID (1<<0)`, `LEFT_UPPER_VALID (1<<1)`, `LEFT_LOWER_VALID (1<<2)`, `RIGHT_UPPER_VALID (1<<3)`, `RIGHT_LOWER_VALID (1<<4)`, `LEFT_HAND_VALID (1<<5)`, `RIGHT_HAND_VALID (1<<6)`.
- **Kestrel Warudo Control UDP (loopback only, `127.0.0.1:49991`, i.e., `telemetry_port + 1`)**: variable-length little-endian `"KSRC"` (`0x4352534B`) v1 datagram accepted strictly from loopback senders (`src.ip().is_loopback()`):
  - Bytes `0..8`: `magic` (`u32`), `version` (`u32 = 1`).
  - Byte `8`: command (`1 = SyncConfig`, `2 = Recenter`, `3 = ShowStudio`, `4 = HideStudio`, `5 = Shutdown`, `6 = CalibrateHands`, `7 = CalibrateFace`).
  - For `SyncConfig` (`1`): byte `9` field mask (`FREEZE 1<<0`, `BODY_HANDS 1<<1`, `AUDIO_LIPS 1<<2`, `ENGINE 1<<3`, `GPU_PRESET 1<<4`, `PROFILE_SLOT 1<<5`, `CAMERA_NAME 1<<6`), bytes `10..16` scalar values (`freeze`, `body_hands`, `audio_lips`, `engine`, `gpu_preset`, `profile_slot`), bytes `16..18` UTF-8 camera name length (`u16` LE, `<= 128`), followed by UTF-8 friendly camera name bytes, and an optional 9-byte extension trailer (`ext_mask` `u8`: `HAND_REACH 1<<0`, `HAND_DEPTH 1<<1`; `hand_reach_scale` `f32`; `hand_depth_offset_m` `f32`).
- **iFacialMocap UDP (`127.0.0.1:49983`)**: ASCII `name-0..100|...=head#pitch,yaw,roll,px,py,pz|rightEye#p,y|leftEye#p,y|`. Works out of the box with Warudo, VSeeFace, and VNyan.
- **VMC Protocol OSC/UDP (`127.0.0.1:39539`)**: 4-byte-aligned RFC OSC 1.0 `#bundle` carrying `/VMC/Ext/Bone/Pos` (`Head`, `Spine`, `Neck`, `LeftHand`, `RightHand`, plus shortest-arc rotated arms & 30 finger bones), `/VMC/Ext/Blend/Val`, and `/VMC/Ext/Blend/Apply`.
- **VTube Studio WebSocket API (`ws://127.0.0.1:8001`)**: Live pure-Rust RFC 6455 client handling token request/persistence (`vts_token.txt`), authentication, ping/pong keepalive, and `InjectParameterDataRequest` streaming.
- **VRChat OSC / VRCFaceTracking v2 (`127.0.0.1:9000`)**: 4-byte-aligned OSC 1.0 `#bundle` carrying `/tracking/eye/LeftRightPitchYaw`, `/tracking/eye/EyesClosedAmount`, `/avatar/parameters/MouthOpen`, and core `/avatar/parameters/v2/*` blendshape parameters.

## 4. Compatibility Policy

- Within major version `1.x`, `KestrelFrame` field offsets and existing flag bits are frozen.
- New fields may only be added via new versioned shared-memory channel names or reserved slots.
