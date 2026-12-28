// Kestrel Native Warudo Plugin (v1.5.2)
// Drop directly into <Warudo>/Warudo_Data/StreamingAssets/Playground/ (auto-compiled & hot-reloaded).
// Zero external DLLs, zero native P/Invoke — automatically launches Kestrel in silent zero-UI background
// mode via Warudo's Job Object (or attaches seamlessly to an already-running Kestrel Studio window),
// receives Kestrel's 948-byte "KSRW" v1 binary UDP telemetry on 127.0.0.1:49990, sends loopback-only
// "KSRC" v1 control commands on 127.0.0.1:49991, and registers Kestrel as a first-class Warudo Motion
// Capture tracker in Setup Motion Capture (Face + Upper Body & 30-bone Hands) with custom Blueprint nodes.

using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Net;
using System.Net.Sockets;
using System.Text;
using System.Threading;
using UnityEngine;
using Warudo.Bootstrap.Templates;
using Warudo.Core;
using Warudo.Core.Attributes;
using Warudo.Core.Graphs;
using Warudo.Core.Plugins;
using Warudo.Core.Scenes;
using Warudo.Plugins.Core;
using Warudo.Plugins.Core.Assets.Character;
using Warudo.Plugins.Core.Assets.MotionCapture;
using Warudo.Plugins.Core.Utils;

namespace PlexusForge.Kestrel.Warudo
{
    public enum KestrelEngineMode
    {
        [Label("Fast ONNX (DirectML)")]
        FastOnnx = 1,
        [Label("GNM Pro (Hybrid v4)")]
        GnmPro = 2
    }

    public enum KestrelGpuPreset
    {
        [Label("Economy (30/15 Hz)")]
        Economy = 0,
        [Label("Balanced (60/30 Hz)")]
        Balanced = 1,
        [Label("Performance (60/60 Hz)")]
        Performance = 2,
        [Label("Adaptive")]
        Adaptive = 3
    }

    public enum KestrelCalibrationSlot
    {
        [Label("Profile 1 (P1)")]
        P1 = 0,
        [Label("Profile 2 (P2)")]
        P2 = 1,
        [Label("Profile 3 (P3)")]
        P3 = 2
    }

    internal static class KestrelProtocol
    {
        public const int DefaultPort = 49990;
        public const uint Magic = 0x5752534Bu; // "KSRW" little-endian
        public const uint Version = 1u;
        public const int PacketLength = 948;

        public const uint CtrlMagic = 0x4352534Bu; // "KSRC" little-endian
        public const uint CtrlVersion = 1u;
        public const int CtrlHeaderLen = 18;
        public const int CtrlMaxCameraLen = 128;

        public const byte CmdSyncConfig = 1;
        public const byte CmdRecenter = 2;
        public const byte CmdShowStudio = 3;
        public const byte CmdHideStudio = 4;
        public const byte CmdShutdown = 5;

        public const byte SyncFreeze = 1 << 0;
        public const byte SyncBodyHands = 1 << 1;
        public const byte SyncAudioLips = 1 << 2;
        public const byte SyncEngine = 1 << 3;
        public const byte SyncGpuPreset = 1 << 4;
        public const byte SyncProfileSlot = 1 << 5;
        public const byte SyncCameraName = 1 << 6;

        public const uint FlagFaceValid = 1u << 0;
        public const uint FlagLeftHandValid = 1u << 1;
        public const uint FlagRightHandValid = 1u << 2;
        public const uint FlagPoseValid = 1u << 3;
        public const uint FlagCalibrated = 1u << 4;
        public const uint FlagBlinkLocked = 1u << 5;
        public const uint FlagGnmEngine = 1u << 6;
        public const uint FlagTrackingDegraded = 1u << 7;
        public const uint FlagAudioLips = 1u << 8;
        public const uint FlagFrozen = 1u << 9;

        public const uint RigPoseValid = 1u << 0;
        public const uint RigLeftUpperValid = 1u << 1;
        public const uint RigLeftLowerValid = 1u << 2;
        public const uint RigRightUpperValid = 1u << 3;
        public const uint RigRightLowerValid = 1u << 4;
        public const uint RigLeftHandValid = 1u << 5;
        public const uint RigRightHandValid = 1u << 6;

        public const int ArKitCount = 52;
        public const int VrmCount = 11;
        public const int BoneQuatCount = 38;

        // Exact order matching Kestrel's kestrel-proto ARKIT_NAMES (0..51)
        public static readonly string[] ArKitNames = new[]
        {
            "eyeBlinkLeft", "eyeLookDownLeft", "eyeLookInLeft", "eyeLookOutLeft", "eyeLookUpLeft",
            "eyeSquintLeft", "eyeWideLeft",
            "eyeBlinkRight", "eyeLookDownRight", "eyeLookInRight", "eyeLookOutRight", "eyeLookUpRight",
            "eyeSquintRight", "eyeWideRight",
            "jawForward", "jawLeft", "jawRight", "jawOpen",
            "mouthClose", "mouthFunnel", "mouthPucker", "mouthLeft", "mouthRight",
            "mouthSmileLeft", "mouthSmileRight", "mouthFrownLeft", "mouthFrownRight",
            "mouthDimpleLeft", "mouthDimpleRight", "mouthStretchLeft", "mouthStretchRight",
            "mouthRollLower", "mouthRollUpper", "mouthShrugLower", "mouthShrugUpper",
            "mouthPressLeft", "mouthPressRight", "mouthLowerDownLeft", "mouthLowerDownRight",
            "mouthUpperUpLeft", "mouthUpperUpRight",
            "browDownLeft", "browDownRight", "browInnerUp", "browOuterUpLeft", "browOuterUpRight",
            "cheekPuff", "cheekSquintLeft", "cheekSquintRight",
            "noseSneerLeft", "noseSneerRight",
            "tongueOut"
        };

        // Exact order matching Kestrel's kestrel-proto VRM_NAMES (0..10)
        public static readonly string[] VrmNames = new[]
        {
            "A", "I", "U", "E", "O", "Blink_L", "Blink_R", "Joy", "Angry", "Sorrow", "Fun"
        };

        public static int ControlPortFromTelemetryPort(int port)
        {
            int p = port > 0 && port <= 65534 ? port : DefaultPort;
            return p + 1;
        }

        public static byte[] EncodeCommand(byte cmd)
        {
            var buf = new byte[CtrlHeaderLen];
            WriteU32Le(buf, 0, CtrlMagic);
            WriteU32Le(buf, 4, CtrlVersion);
            buf[8] = cmd;
            return buf;
        }

        public static byte[] EncodeSyncConfig(
            bool freeze,
            bool bodyHands,
            bool audioLips,
            byte engine,
            byte gpuPreset,
            byte profileSlot,
            string cameraName)
        {
            byte mask = (byte)(SyncFreeze | SyncBodyHands | SyncAudioLips | SyncEngine | SyncGpuPreset | SyncProfileSlot);
            byte[] camBytes = Array.Empty<byte>();
            if (!string.IsNullOrWhiteSpace(cameraName))
            {
                string trimmed = cameraName.Trim();
                if (!trimmed.StartsWith("WarudoCam", StringComparison.OrdinalIgnoreCase))
                {
                    camBytes = Encoding.UTF8.GetBytes(trimmed);
                    if (camBytes.Length > CtrlMaxCameraLen)
                    {
                        int len = CtrlMaxCameraLen;
                        while (len > 0 && (camBytes[len] & 0xC0) == 0x80)
                        {
                            len--;
                        }
                        var clipped = new byte[len];
                        Array.Copy(camBytes, clipped, len);
                        camBytes = clipped;
                    }
                    mask |= SyncCameraName;
                }
            }

            var buf = new byte[CtrlHeaderLen + camBytes.Length];
            WriteU32Le(buf, 0, CtrlMagic);
            WriteU32Le(buf, 4, CtrlVersion);
            buf[8] = CmdSyncConfig;
            buf[9] = mask;
            buf[10] = freeze ? (byte)1 : (byte)0;
            buf[11] = bodyHands ? (byte)1 : (byte)0;
            buf[12] = audioLips ? (byte)1 : (byte)0;
            buf[13] = engine;
            buf[14] = gpuPreset;
            buf[15] = profileSlot;
            buf[16] = (byte)(camBytes.Length & 0xFF);
            buf[17] = (byte)((camBytes.Length >> 8) & 0xFF);
            if (camBytes.Length > 0)
            {
                Array.Copy(camBytes, 0, buf, CtrlHeaderLen, camBytes.Length);
            }
            return buf;
        }

        private static void WriteU32Le(byte[] buf, int offset, uint val)
        {
            buf[offset] = (byte)(val & 0xFFu);
            buf[offset + 1] = (byte)((val >> 8) & 0xFFu);
            buf[offset + 2] = (byte)((val >> 16) & 0xFFu);
            buf[offset + 3] = (byte)((val >> 24) & 0xFFu);
        }
    }

    internal sealed class KestrelControlSender : IDisposable
    {
        private UdpClient _udp;

        public void Send(int telemetryPort, byte[] payload)
        {
            if (payload == null || payload.Length == 0)
            {
                return;
            }
            try
            {
                if (_udp == null)
                {
                    _udp = new UdpClient();
                }
                int ctrlPort = KestrelProtocol.ControlPortFromTelemetryPort(telemetryPort);
                _udp.Send(payload, payload.Length, "127.0.0.1", ctrlPort);
            }
            catch
            {
                // Best-effort loopback control message; daemon may still be initializing.
            }
        }

        public void Dispose()
        {
            var u = _udp;
            _udp = null;
            if (u != null)
            {
                try { u.Close(); } catch { }
            }
        }
    }

    internal sealed class KestrelPacket
    {
        public bool HasPacket;
        public long ReceivedTimestamp;
        public uint Flags;
        public uint RigMask;
        public ulong FrameNumber;
        public ulong TimestampNs;
        public float Confidence;
        public float InferenceMs;
        public float Fps;
        public Vector3 HeadPosition;
        public Vector3 HeadEuler;
        public Vector2 LeftEyeEuler;
        public Vector2 RightEyeEuler;
        public readonly float[] ArKit = new float[KestrelProtocol.ArKitCount];
        public readonly float[] Vrm = new float[KestrelProtocol.VrmCount];
        public readonly Quaternion[] Bones = new Quaternion[KestrelProtocol.BoneQuatCount];

        public KestrelPacket()
        {
            for (int i = 0; i < Bones.Length; i++)
            {
                Bones[i] = Quaternion.identity;
            }
        }

        public void CopyFrom(KestrelPacket src)
        {
            HasPacket = src.HasPacket;
            ReceivedTimestamp = src.ReceivedTimestamp;
            Flags = src.Flags;
            RigMask = src.RigMask;
            FrameNumber = src.FrameNumber;
            TimestampNs = src.TimestampNs;
            Confidence = src.Confidence;
            InferenceMs = src.InferenceMs;
            Fps = src.Fps;
            HeadPosition = src.HeadPosition;
            HeadEuler = src.HeadEuler;
            LeftEyeEuler = src.LeftEyeEuler;
            RightEyeEuler = src.RightEyeEuler;
            Array.Copy(src.ArKit, ArKit, ArKit.Length);
            Array.Copy(src.Vrm, Vrm, Vrm.Length);
            Array.Copy(src.Bones, Bones, Bones.Length);
        }

        public bool Parse(byte[] buf, int length, long nowTicks)
        {
            if (buf == null || length < KestrelProtocol.PacketLength)
            {
                return false;
            }
            uint magic = BitConverter.ToUInt32(buf, 0);
            uint version = BitConverter.ToUInt32(buf, 4);
            if (magic != KestrelProtocol.Magic || version != KestrelProtocol.Version)
            {
                return false;
            }

            Flags = BitConverter.ToUInt32(buf, 8);
            RigMask = BitConverter.ToUInt32(buf, 12);
            FrameNumber = BitConverter.ToUInt64(buf, 16);
            TimestampNs = BitConverter.ToUInt64(buf, 24);
            Confidence = SafeFloat(BitConverter.ToSingle(buf, 32));
            InferenceMs = SafeFloat(BitConverter.ToSingle(buf, 36));
            Fps = SafeFloat(BitConverter.ToSingle(buf, 40));

            HeadPosition = new Vector3(
                SafeFloat(BitConverter.ToSingle(buf, 48)),
                SafeFloat(BitConverter.ToSingle(buf, 52)),
                SafeFloat(BitConverter.ToSingle(buf, 56)));
            HeadEuler = new Vector3(
                SafeFloat(BitConverter.ToSingle(buf, 60)),
                SafeFloat(BitConverter.ToSingle(buf, 64)),
                SafeFloat(BitConverter.ToSingle(buf, 68)));
            LeftEyeEuler = new Vector2(
                SafeFloat(BitConverter.ToSingle(buf, 72)),
                SafeFloat(BitConverter.ToSingle(buf, 76)));
            RightEyeEuler = new Vector2(
                SafeFloat(BitConverter.ToSingle(buf, 80)),
                SafeFloat(BitConverter.ToSingle(buf, 84)));

            int off = 88;
            for (int i = 0; i < KestrelProtocol.ArKitCount; i++)
            {
                ArKit[i] = SafeClamp01(BitConverter.ToSingle(buf, off));
                off += 4;
            }
            for (int i = 0; i < KestrelProtocol.VrmCount; i++)
            {
                Vrm[i] = SafeClamp01(BitConverter.ToSingle(buf, off));
                off += 4;
            }
            for (int i = 0; i < KestrelProtocol.BoneQuatCount; i++)
            {
                float qx = SafeFloat(BitConverter.ToSingle(buf, off));
                float qy = SafeFloat(BitConverter.ToSingle(buf, off + 4));
                float qz = SafeFloat(BitConverter.ToSingle(buf, off + 8));
                float qw = SafeFloat(BitConverter.ToSingle(buf, off + 12));
                float magSq = qx * qx + qy * qy + qz * qz + qw * qw;
                if (magSq < 1e-6f)
                {
                    Bones[i] = Quaternion.identity;
                }
                else
                {
                    float inv = 1f / (float)Math.Sqrt(magSq);
                    Bones[i] = new Quaternion(qx * inv, qy * inv, qz * inv, qw * inv);
                }
                off += 16;
            }

            ReceivedTimestamp = nowTicks;
            HasPacket = true;
            return true;
        }

        private static float SafeFloat(float v)
        {
            return float.IsNaN(v) || float.IsInfinity(v) ? 0f : v;
        }

        private static float SafeClamp01(float v)
        {
            if (float.IsNaN(v) || float.IsInfinity(v)) return 0f;
            if (v < 0f) return 0f;
            if (v > 1f) return 1f;
            return v;
        }
    }

    internal sealed class KestrelUdpClient : IDisposable
    {
        private readonly object _sync = new object();
        private readonly KestrelPacket _shared = new KestrelPacket();
        private readonly KestrelPacket _scratch = new KestrelPacket();
        private UdpClient _udp;
        private Thread _thread;
        private volatile bool _running;
        private volatile string _bindError;

        public int Port { get; private set; }
        public string BindError => _bindError;

        public void Start(int port)
        {
            Stop();
            Port = port > 0 && port <= 65534 ? port : KestrelProtocol.DefaultPort;
            _bindError = null;
            lock (_sync)
            {
                _shared.HasPacket = false;
            }

            try
            {
                var client = new UdpClient();
                client.ExclusiveAddressUse = false;
                client.Client.SetSocketOption(SocketOptionLevel.Socket, SocketOptionName.ReuseAddress, true);
                client.Client.ReceiveTimeout = 500;
                client.Client.Bind(new IPEndPoint(IPAddress.Any, Port));
                _udp = client;
            }
            catch (Exception ex)
            {
                _bindError = ex.Message;
                return;
            }

            _running = true;
            _thread = new Thread(ReceiveLoop)
            {
                IsBackground = true,
                Name = "KestrelWarudoUdp"
            };
            _thread.Start();
        }

        public void Stop()
        {
            _running = false;
            var udp = _udp;
            _udp = null;
            if (udp != null)
            {
                try { udp.Close(); } catch { }
            }
            var t = _thread;
            _thread = null;
            if (t != null && t.IsAlive)
            {
                try { t.Join(300); } catch { }
            }
        }

        public bool CopyLatest(KestrelPacket dest)
        {
            lock (_sync)
            {
                if (!_shared.HasPacket)
                {
                    dest.HasPacket = false;
                    return false;
                }
                dest.CopyFrom(_shared);
                return true;
            }
        }

        private void ReceiveLoop()
        {
            var ep = new IPEndPoint(IPAddress.Any, 0);
            while (_running)
            {
                var udp = _udp;
                if (udp == null) break;
                try
                {
                    byte[] data = udp.Receive(ref ep);
                    if (_scratch.Parse(data, data.Length, Stopwatch.GetTimestamp()))
                    {
                        lock (_sync)
                        {
                            _shared.CopyFrom(_scratch);
                        }
                    }
                }
                catch (SocketException ex)
                {
                    if (ex.SocketErrorCode == SocketError.TimedOut)
                    {
                        continue;
                    }
                    if (!_running) break;
                }
                catch (ObjectDisposedException)
                {
                    break;
                }
                catch
                {
                    if (!_running) break;
                }
            }
        }

        public void Dispose()
        {
            Stop();
        }
    }

    [PluginType(
        Id = "PlexusForge.Kestrel",
        Name = "Kestrel Tracker",
        Description = "Native low-latency webcam face, gaze, seated upper-body IK, and 30-bone hand tracking with auto-managed background Kestrel daemon.",
        Author = "Plexus Forge (MarekCodex)",
        Version = "1.5.2",
        SupportUrl = "https://github.com/Marek-Codex/kestrel",
        AssetTypes = new[] { typeof(KestrelTrackerAsset) },
        NodeTypes = new[]
        {
            typeof(GetKestrelTrackerDataNode),
            typeof(GetKestrelStatusNode),
            typeof(OnKestrelStateChangedNode)
        })]
    public sealed class KestrelPlugin : Plugin
    {
        protected override void OnCreate()
        {
            base.OnCreate();
            var core = Context.PluginManager.GetPlugin<CorePlugin>();
            if (core != null)
            {
                core.RegisterCharacterTrackingTemplate<KestrelFaceTrackingTemplate>(this);
                core.RegisterCharacterTrackingTemplate<KestrelPoseTrackingTemplate>(this);
            }
        }

        protected override void OnDestroy()
        {
            var core = Context.PluginManager.GetPlugin<CorePlugin>();
            if (core != null)
            {
                core.UnregisterCharacterTrackingTemplate(typeof(KestrelFaceTrackingTemplate));
                core.UnregisterCharacterTrackingTemplate(typeof(KestrelPoseTrackingTemplate));
            }
            base.OnDestroy();
        }
    }

    [AssetType(
        Id = "a7c3e912-5d48-4b21-9e63-84f1b2c70d54",
        Title = "Kestrel Tracker",
        Category = "CATEGORY_MOTION_CAPTURE",
        Singleton = true)]
    public sealed class KestrelTrackerAsset : GenericTrackerAsset
    {
        [Markdown(-5000)]
        public string Status = "Initializing Kestrel Tracker...";

        [DataInput(-999)]
        [Label("Auto-Launch Kestrel in Background")]
        [Description("Automatically starts Kestrel silently with zero UI attached to Warudo's Job Object (stops when Warudo closes). If Kestrel Studio is already open, attaches directly without launching a second copy.")]
        public bool AutoLaunchKestrel = true;

        [DataInput(-998)]
        [Label("INPUT_CAMERA")]
        [AutoComplete(nameof(AutoCompleteInputCamera), true, "")]
        public string InputCameraName = "";

        [DataInput(-997)]
        [Label("Freeze / Privacy Mode")]
        [Description("Releases webcam, microphone, and Laminar passthrough inside Kestrel while resting your avatar at neutral.")]
        public bool Freeze = false;

        [Trigger(-995)]
        [Label("Open Kestrel Studio (Calibrate / HUD)")]
        public void OpenKestrelStudio()
        {
            if (_daemonJob == null && !IsExternalKestrelRunning() && AutoLaunchKestrel)
            {
                _pendingShowStudio = true;
                _pendingShowAfterTicks = Stopwatch.GetTimestamp() + (long)(Stopwatch.Frequency * 0.6);
                TryStartDaemonProcess(true);
            }
            else
            {
                _ctrlSender.Send(Port, KestrelProtocol.EncodeCommand(KestrelProtocol.CmdShowStudio));
                _pendingShowStudio = false;
            }
        }

        [Trigger(-994)]
        [Label("Hide Kestrel Studio to Background")]
        public void HideKestrelStudio()
        {
            _pendingShowStudio = false;
            _ctrlSender.Send(Port, KestrelProtocol.EncodeCommand(KestrelProtocol.CmdHideStudio));
        }

        [DataInput(-990)]
        [Label("UDP Port")]
        public int Port = KestrelProtocol.DefaultPort;

        [Section("Kestrel Engine & Calibration")]
        [DataInput(-850)]
        [Label("Sync Settings to Kestrel")]
        [Description("Pushes camera, engine, GPU budget, calibration slot, body/hand tracking, audio lips, and freeze state to Kestrel over localhost.")]
        public bool SyncSettingsToKestrel = true;

        [DataInput(-845)]
        [Label("Tracking Engine")]
        public KestrelEngineMode EngineMode = KestrelEngineMode.FastOnnx;

        [DataInput(-840)]
        [Label("GPU Budget Preset")]
        public KestrelGpuPreset GpuBudget = KestrelGpuPreset.Balanced;

        [DataInput(-835)]
        [Label("Calibration Slot")]
        public KestrelCalibrationSlot ProfileSlot = KestrelCalibrationSlot.P1;

        [DataInput(-830)]
        [Label("Audio-Assisted Lips (Kestrel WASAPI)")]
        [Description("Enables Kestrel's local microphone formant fusion. Automatically turned off if Warudo's Lip Sync is set to Always Enabled so both apps do not double-drive mouth vowels.")]
        public bool EnableAudioAssistedLips = false;

        [Section("FACE_TRACKING")]
        [DataInput(-800)]
        [Label("Enable Face & Gaze Tracking")]
        public bool EnableFaceTracking = true;

        [DataInput(-795)]
        [FloatSlider(0.5f, 2.5f, 0.05f)]
        [Label("Eyebrow Sensitivity")]
        [Description("Scales all 5 ARKit eyebrow channels (browInnerUp, browOuterUp L/R, browDown L/R) before Warudo's blendshape mapper.")]
        public float EyebrowSensitivity = 1.20f;

        [DataInput(-790)]
        [Label("Drive VRM Preset Emotions (Angry / Sad / Surprised)")]
        [Description("Optional for VRM 0.x / 1.0 avatars without 52 ARKit Perfect-Sync blendshapes: synthesizes VRM angry, sad, surprised, and relaxed expression clips from eyebrow & mouth tracking without forcing happy closed-eye arches.")]
        public bool DriveVrmPresetEmotions = false;

        [Section("Upper-Body & Hand Tracking")]
        [DataInput(1010)]
        [Label("Enable Upper-Body & Hand Tracking")]
        public bool EnablePoseTracking = true;

        [DataInput(1015)]
        [Label("Invert Hands (Swap Left / Right)")]
        [Description("Swaps Left and Right arm/hand mapping independently of head tracking. Leave disabled for standard mirror-style webcam tracking (raising your screen-right hand raises the avatar's screen-right hand).")]
        public bool InvertHands = false;

        [DataInput(1018)]
        [FloatSlider(0f, 2f, 0.05f)]
        [Label("Finger Curl Intensity")]
        [Description("Scales all 30 VRM humanoid finger joint rotations (1.0 = 1:1 anatomical curl).")]
        public float FingerCurlIntensity = 1.10f;

        [DataInput(1020)]
        [FloatSlider(0f, 1f, 0.01f)]
        [Label("Seated Torso Lean Intensity")]
        [Description("Warudo's built-in Head IK / Body Movement already leans the torso smoothly with head motion. Raise this slider to blend extra shoulder-tracked spine lean on wide-angle shots.")]
        public float TorsoLeanIntensity = 0f;

        [DataInput(1030)]
        [Label("Keep Arms Tracked Without Hands")]
        [Description("When disabled (recommended for seated desk streams), lowering a hand below view smoothly releases that arm back to Warudo's idle/keyboard animation.")]
        public bool KeepArmsActiveWithoutHands = false;

        [DataInput(1040)]
        [Label("Release Tracking in Privacy Mode")]
        [Description("When disabled, Kestrel's Privacy Mode (Ctrl+Shift+F9) smoothly parks your avatar at neutral with optional idle blinking. Enable to mark tracking lost during Privacy Mode so Warudo fallback animations take over.")]
        public bool UntrackDuringPrivacyMode = false;

        [Section("Advanced")]
        [DataInput(1100)]
        [Label("Custom kestrel.exe Path")]
        [Description("Optional override path if Kestrel is installed in a custom portable folder.")]
        public string CustomExecutablePath = "";

        [Trigger(1110)]
        [Label("Reconnect / Restart Daemon")]
        public void ResetReceiver()
        {
            StopManagedDaemon();
            IsStarted = false;
            SetActive(false);

            _client.Start(Port);
            _hasPacket = false;
            _isFresh = false;
            _wasFresh = false;
            _hasInitialCalibration = false;
            _attachedExternal = false;
            _lastSpawnError = null;
            _lastSpawnAttemptTicks = 0;
            _lastStatusUpdateTicks = 0;
            _lastStatusText = "";

            if (string.IsNullOrEmpty(_client.BindError))
            {
                IsStarted = true;
                SetActive(true);
                UnityEngine.Debug.Log($"[KestrelTracker] Listening on UDP 127.0.0.1:{Port} (Active={Active}, IsStarted={IsStarted})");
                if (AutoLaunchKestrel)
                {
                    if (IsExternalKestrelRunning())
                    {
                        _attachedExternal = true;
                        _pendingSync = true;
                    }
                    else
                    {
                        TryStartDaemonProcess(true);
                    }
                }
            }
            else
            {
                UnityEngine.Debug.LogError($"[KestrelTracker] Failed to bind UDP port {Port}: {_client.BindError}");
            }
            UpdateStatusText(true);
        }

        public override void Calibrate()
        {
            base.Calibrate();
            _ctrlSender.Send(Port, KestrelProtocol.EncodeCommand(KestrelProtocol.CmdRecenter));
        }

        private global::Cysharp.Threading.Tasks.UniTask<global::Warudo.Core.Data.AutoCompleteList> AutoCompleteInputCamera()
        {
            return VideoDevices.AutoCompleteVideoDevices(false);
        }

        private static readonly HumanBodyBones[] ArmAndHandBones = new[]
        {
            HumanBodyBones.LeftUpperArm,
            HumanBodyBones.LeftLowerArm,
            HumanBodyBones.LeftHand,
            HumanBodyBones.RightUpperArm,
            HumanBodyBones.RightLowerArm,
            HumanBodyBones.RightHand
        };

        private static Quaternion ScaleFingerRotation(Quaternion q, float intensity)
        {
            if (intensity <= 0.001f)
            {
                return Quaternion.identity;
            }
            if (Mathf.Abs(intensity - 1f) <= 0.001f)
            {
                return q;
            }
            if (intensity < 1f)
            {
                return Quaternion.Slerp(Quaternion.identity, q, intensity);
            }
            Quaternion qn = q.w < 0f ? new Quaternion(-q.x, -q.y, -q.z, -q.w) : q;
            qn.ToAngleAxis(out float angleDeg, out Vector3 axis);
            if (angleDeg <= 0.01f || float.IsNaN(axis.x) || float.IsInfinity(axis.x))
            {
                return Quaternion.identity;
            }
            return Quaternion.AngleAxis(Mathf.Min(angleDeg * intensity, 105f), axis);
        }

        private readonly KestrelUdpClient _client = new KestrelUdpClient();
        private readonly KestrelControlSender _ctrlSender = new KestrelControlSender();
        private readonly KestrelPacket _frame = new KestrelPacket();
        private readonly Dictionary<string, float> _vrmExpressions = new Dictionary<string, float>(KestrelProtocol.VrmCount);

        private global::Warudo.Core.Utils.Job _daemonJob;
        private int _daemonPid;
        private bool _attachedExternal;
        private string _lastSpawnError;
        private long _lastSpawnAttemptTicks;
        private bool _pendingSync;
        private long _pendingSyncAfterTicks;
        private bool _pendingShowStudio;
        private long _pendingShowAfterTicks;
        private long _lastFreezePushTicks;

        private bool _hasPacket;
        private bool _isFresh;
        private bool _wasFresh;
        private bool _hasInitialCalibration;
        private long _lastStatusUpdateTicks;
        private string _lastStatusText = "";

        public bool IsPacketFresh => _isFresh;
        public bool IsFaceTracked =>
            EnableFaceTracking && _isFresh && !(UntrackDuringPrivacyMode && IsFrozen) &&
            (((_frame.Flags & KestrelProtocol.FlagFaceValid) != 0) || (IsFrozen && !UntrackDuringPrivacyMode));

        public bool IsPoseTracked =>
            EnablePoseTracking && _isFresh && !(UntrackDuringPrivacyMode && IsFrozen) &&
            ((_frame.RigMask & KestrelProtocol.RigPoseValid) != 0);

        private bool EffectiveMirrorHands => MirroredTracking ^ InvertHands;

        private bool RawLeftArmActive =>
            ((_frame.RigMask & KestrelProtocol.RigLeftHandValid) != 0) ||
            (KeepArmsActiveWithoutHands && (_frame.RigMask & KestrelProtocol.RigLeftUpperValid) != 0);

        private bool RawRightArmActive =>
            ((_frame.RigMask & KestrelProtocol.RigRightHandValid) != 0) ||
            (KeepArmsActiveWithoutHands && (_frame.RigMask & KestrelProtocol.RigRightUpperValid) != 0);

        public bool IsLeftHandTracked =>
            EnablePoseTracking && _isFresh && !(UntrackDuringPrivacyMode && IsFrozen) &&
            (EffectiveMirrorHands ? RawRightArmActive : RawLeftArmActive);

        public bool IsRightHandTracked =>
            EnablePoseTracking && _isFresh && !(UntrackDuringPrivacyMode && IsFrozen) &&
            (EffectiveMirrorHands ? RawLeftArmActive : RawRightArmActive);

        public bool IsFrozen => _isFresh && (_frame.Flags & KestrelProtocol.FlagFrozen) != 0;
        public bool IsAudioLipsActive => _isFresh && (_frame.Flags & KestrelProtocol.FlagAudioLips) != 0;
        public bool IsBlinkLocked => _isFresh && (_frame.Flags & KestrelProtocol.FlagBlinkLocked) != 0;
        public bool IsTrackingDegraded => _isFresh && (_frame.Flags & KestrelProtocol.FlagTrackingDegraded) != 0;
        public bool IsKestrelCalibrated => _isFresh && (_frame.Flags & KestrelProtocol.FlagCalibrated) != 0;
        public bool IsGnmEngine => _isFresh && (_frame.Flags & KestrelProtocol.FlagGnmEngine) != 0;
        public float Confidence => _isFresh ? _frame.Confidence : 0f;
        public float InferenceMs => _isFresh ? _frame.InferenceMs : 0f;
        public float TrackerFps => _isFresh ? _frame.Fps : 0f;
        public Dictionary<string, float> LatestVrmExpressions => _vrmExpressions;

        public override bool UseHeadIK => true;
        public override bool UseCharacterDaemon => true;
        public override bool IsInputHeadTransformMirrored => false;
        public override List<string> InputBlendShapes => BlendShapes.ARKitBlendShapeNames.ToList();

        protected override void OnCreate()
        {
            base.OnCreate();
            for (int i = 0; i < KestrelProtocol.VrmCount; i++)
            {
                _vrmExpressions[KestrelProtocol.VrmNames[i]] = 0f;
            }
            if (string.IsNullOrWhiteSpace(InputCameraName))
            {
                InputCameraName = VideoDevices.GetDefaultDeviceName() ?? "";
                BroadcastDataInput(nameof(InputCameraName));
            }

            Watch(nameof(Port), ResetReceiver);
            Watch(nameof(AutoLaunchKestrel), OnAutoLaunchChanged);
            Watch(nameof(CustomExecutablePath), OnCustomPathChanged);
            Watch(nameof(InputCameraName), PushConfigToKestrel);
            Watch(nameof(Freeze), OnFreezeChanged);
            Watch(nameof(SyncSettingsToKestrel), PushConfigToKestrel);
            Watch(nameof(EngineMode), PushConfigToKestrel);
            Watch(nameof(GpuBudget), PushConfigToKestrel);
            Watch(nameof(ProfileSlot), PushConfigToKestrel);
            Watch(nameof(EnablePoseTracking), PushConfigToKestrel);
            Watch(nameof(EnableAudioAssistedLips), PushConfigToKestrel);

            ResetReceiver();
        }

        protected override void OnDestroy()
        {
            StopManagedDaemon();
            _ctrlSender.Dispose();
            _client.Dispose();
            IsStarted = false;
            SetActive(false);
            base.OnDestroy();
        }

        private void OnAutoLaunchChanged()
        {
            if (AutoLaunchKestrel)
            {
                if (!_isFresh && _daemonJob == null)
                {
                    if (IsExternalKestrelRunning())
                    {
                        _attachedExternal = true;
                        _pendingSync = true;
                    }
                    else
                    {
                        TryStartDaemonProcess(true);
                    }
                }
            }
            else
            {
                StopManagedDaemon();
            }
            UpdateStatusText(true);
        }

        private void OnCustomPathChanged()
        {
            _lastSpawnError = null;
            if (AutoLaunchKestrel && _daemonJob == null && !_isFresh)
            {
                TryStartDaemonProcess(true);
            }
        }

        private void OnFreezeChanged()
        {
            _lastFreezePushTicks = Stopwatch.GetTimestamp();
            PushConfigToKestrel();
        }

        private void PushConfigToKestrel()
        {
            if (!SyncSettingsToKestrel)
            {
                return;
            }
            byte[] payload = KestrelProtocol.EncodeSyncConfig(
                Freeze,
                EnablePoseTracking,
                EnableAudioAssistedLips,
                (byte)EngineMode,
                (byte)GpuBudget,
                (byte)ProfileSlot,
                InputCameraName);
            _ctrlSender.Send(Port, payload);
        }

        private static bool IsExternalKestrelRunning()
        {
            try
            {
                var procs = Process.GetProcessesByName("kestrel");
                bool found = procs != null && procs.Length > 0;
                if (procs != null)
                {
                    for (int i = 0; i < procs.Length; i++)
                    {
                        try { procs[i].Dispose(); } catch { }
                    }
                }
                return found;
            }
            catch
            {
                return false;
            }
        }

        private string ResolveKestrelExecutablePath()
        {
            if (!string.IsNullOrWhiteSpace(CustomExecutablePath))
            {
                string custom = CustomExecutablePath.Trim().Trim('"');
                if (File.Exists(custom))
                {
                    return custom;
                }
            }

            try
            {
                string localApp = Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData);
                if (!string.IsNullOrEmpty(localApp))
                {
                    string installed = Path.Combine(localApp, "Programs", "Plexus Forge", "Kestrel", "kestrel.exe");
                    if (File.Exists(installed))
                    {
                        return installed;
                    }
                }
            }
            catch { }

            try
            {
                string progFiles = Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles);
                if (!string.IsNullOrEmpty(progFiles))
                {
                    string installed = Path.Combine(progFiles, "Plexus Forge", "Kestrel", "kestrel.exe");
                    if (File.Exists(installed))
                    {
                        return installed;
                    }
                }
            }
            catch { }

            try
            {
                string hintPath = Path.Combine(Application.streamingAssetsPath, "Playground", "kestrel-path.txt");
                if (File.Exists(hintPath))
                {
                    string line = File.ReadAllText(hintPath).Trim().Trim('"');
                    if (!string.IsNullOrEmpty(line) && File.Exists(line))
                    {
                        return line;
                    }
                }
            }
            catch { }

            return null;
        }

        private void TryStartDaemonProcess(bool ignoreCooldown)
        {
            if (_daemonJob != null)
            {
                try
                {
                    if (_daemonJob.MainProcess != null && !_daemonJob.MainProcess.HasExited)
                    {
                        return;
                    }
                }
                catch { }
                StopManagedDaemon();
            }

            long now = Stopwatch.GetTimestamp();
            if (!ignoreCooldown && _lastSpawnAttemptTicks != 0)
            {
                double sinceSec = (double)(now - _lastSpawnAttemptTicks) / Stopwatch.Frequency;
                if (sinceSec < 3.0)
                {
                    return;
                }
            }
            _lastSpawnAttemptTicks = now;

            if (IsExternalKestrelRunning())
            {
                _attachedExternal = true;
                _lastSpawnError = null;
                _pendingSync = true;
                _pendingSyncAfterTicks = now + (long)(Stopwatch.Frequency * 0.25);
                return;
            }

            string exePath = ResolveKestrelExecutablePath();
            if (string.IsNullOrEmpty(exePath))
            {
                _lastSpawnError = "kestrel.exe not found. Install Kestrel 1.4.0+ or set Custom kestrel.exe Path under Advanced.";
                return;
            }

            try
            {
                var args = new StringBuilder();
                args.Append("--background --warudo-managed --warudo-port ");
                args.Append(Port > 0 && Port <= 65534 ? Port : KestrelProtocol.DefaultPort);
                if (!string.IsNullOrWhiteSpace(InputCameraName) &&
                    !InputCameraName.Trim().StartsWith("WarudoCam", StringComparison.OrdinalIgnoreCase))
                {
                    args.Append(" --camera-name \"");
                    args.Append(InputCameraName.Trim().Replace("\"", ""));
                    args.Append('"');
                }

                var psi = new ProcessStartInfo
                {
                    FileName = exePath,
                    Arguments = args.ToString(),
                    WorkingDirectory = Path.GetDirectoryName(exePath) ?? "",
                    UseShellExecute = false,
                    CreateNoWindow = true
                };

                _daemonJob = global::Warudo.Core.Utils.Job.StartJobWithProcessStartInfo(psi, null);
                _daemonPid = (_daemonJob != null && _daemonJob.MainProcess != null) ? _daemonJob.MainProcess.Id : 0;
                _attachedExternal = false;
                _lastSpawnError = null;
                _pendingSync = true;
                _pendingSyncAfterTicks = now + (long)(Stopwatch.Frequency * 0.65);
            }
            catch (Exception ex)
            {
                _daemonJob = null;
                _daemonPid = 0;
                _lastSpawnError = ex.Message;
            }
        }

        private void StopManagedDaemon()
        {
            var job = _daemonJob;
            _daemonJob = null;
            _daemonPid = 0;
            if (job != null)
            {
                try
                {
                    _ctrlSender.Send(Port, KestrelProtocol.EncodeCommand(KestrelProtocol.CmdShutdown));
                    Thread.Sleep(40);
                }
                catch { }
                try { job.Dispose(); } catch { }
            }
        }

        private bool IsDaemonAlive()
        {
            if (_daemonJob == null || _daemonJob.MainProcess == null)
            {
                return false;
            }
            try
            {
                return !_daemonJob.MainProcess.HasExited;
            }
            catch
            {
                return false;
            }
        }

        protected override bool UpdateRawData()
        {
            if (IsStarted && !Active && string.IsNullOrEmpty(_client.BindError))
            {
                SetActive(true);
            }
            long now = Stopwatch.GetTimestamp();
            _hasPacket = _client.CopyLatest(_frame);
            double ageSec = _hasPacket
                ? (double)(now - _frame.ReceivedTimestamp) / Stopwatch.Frequency
                : double.MaxValue;
            _isFresh = _hasPacket && ageSec < 1.0;

            if (_isFresh && !_wasFresh)
            {
                _wasFresh = true;
                if (SyncSettingsToKestrel)
                {
                    PushConfigToKestrel();
                }
            }
            else if (!_isFresh)
            {
                _wasFresh = false;
                if (AutoLaunchKestrel && string.IsNullOrEmpty(_client.BindError) && !IsDaemonAlive())
                {
                    if (!IsExternalKestrelRunning())
                    {
                        _attachedExternal = false;
                        TryStartDaemonProcess(false);
                    }
                    else
                    {
                        _attachedExternal = true;
                    }
                }
            }

            if (_pendingSync && _isFresh && now >= _pendingSyncAfterTicks)
            {
                _pendingSync = false;
                PushConfigToKestrel();
            }
            if (_pendingShowStudio && (_isFresh || now >= _pendingShowAfterTicks))
            {
                _pendingShowStudio = false;
                _ctrlSender.Send(Port, KestrelProtocol.EncodeCommand(KestrelProtocol.CmdShowStudio));
            }

            // Reflect global hotkey Ctrl+Shift+F9 toggle from Kestrel back to Warudo UI without echoing a loop.
            if (_isFresh)
            {
                bool pktFrozen = (_frame.Flags & KestrelProtocol.FlagFrozen) != 0;
                double sincePush = (double)(now - _lastFreezePushTicks) / Stopwatch.Frequency;
                if (pktFrozen != Freeze && sincePush > 1.0)
                {
                    Freeze = pktFrozen;
                    BroadcastDataInput(nameof(Freeze));
                }
            }

            UpdateStatusText(false);

            if (!_isFresh)
            {
                return false;
            }

            if (EnableFaceTracking)
            {
                RawBlendShapes.Clear();
                float browGain = Mathf.Clamp(EyebrowSensitivity, 0.5f, 2.5f);
                for (int i = 0; i < KestrelProtocol.ArKitCount; i++)
                {
                    float val = _frame.ArKit[i];
                    // Indices 41..45: browDownLeft, browDownRight, browInnerUp, browOuterUpLeft, browOuterUpRight
                    if (i >= 41 && i <= 45)
                    {
                        val = Mathf.Clamp01(val * browGain);
                    }
                    RawBlendShapes[KestrelProtocol.ArKitNames[i]] = val;
                }

                RawHeadPosition = _frame.HeadPosition;
                RawBoneRotations[(int)HumanBodyBones.Head] = Quaternion.Euler(_frame.HeadEuler);
                RawBoneRotations[(int)HumanBodyBones.LeftEye] = Quaternion.Euler(_frame.LeftEyeEuler.x, _frame.LeftEyeEuler.y, 0f);
                RawBoneRotations[(int)HumanBodyBones.RightEye] = Quaternion.Euler(_frame.RightEyeEuler.x, _frame.RightEyeEuler.y, 0f);

                if (!_hasInitialCalibration && (_frame.Flags & KestrelProtocol.FlagFaceValid) != 0)
                {
                    // Kestrel already normalizes against neutral_head_pos/euler, so keep 1:1 pose.
                    _hasInitialCalibration = true;
                }
            }

            for (int i = 0; i < KestrelProtocol.VrmCount; i++)
            {
                _vrmExpressions[KestrelProtocol.VrmNames[i]] = _frame.Vrm[i];
            }
            float browIn = EnableFaceTracking ? RawBlendShapes["browInnerUp"] : 0f;
            float eyeWideMax = EnableFaceTracking
                ? Mathf.Max(RawBlendShapes["eyeWideLeft"], RawBlendShapes["eyeWideRight"])
                : 0f;
            float surprised = Mathf.Clamp01(0.65f * browIn + 0.35f * eyeWideMax);
            _vrmExpressions["Surprised"] = surprised;
            // VRM 1.0 lowercase keys for models and nodes expecting VRM 1.0 names.
            _vrmExpressions["aa"] = _frame.Vrm[0];
            _vrmExpressions["ih"] = _frame.Vrm[1];
            _vrmExpressions["ou"] = _frame.Vrm[2];
            _vrmExpressions["ee"] = _frame.Vrm[3];
            _vrmExpressions["oh"] = _frame.Vrm[4];
            _vrmExpressions["blinkLeft"] = _frame.Vrm[5];
            _vrmExpressions["blinkRight"] = _frame.Vrm[6];
            _vrmExpressions["happy"] = _frame.Vrm[7];
            _vrmExpressions["angry"] = _frame.Vrm[8];
            _vrmExpressions["sad"] = _frame.Vrm[9];
            _vrmExpressions["relaxed"] = _frame.Vrm[10];
            _vrmExpressions["surprised"] = surprised;

            if (EnableFaceTracking && DriveVrmPresetEmotions)
            {
                RawBlendShapes["Angry"] = _frame.Vrm[8];
                RawBlendShapes["angry"] = _frame.Vrm[8];
                RawBlendShapes["Sorrow"] = _frame.Vrm[9];
                RawBlendShapes["sad"] = _frame.Vrm[9];
                RawBlendShapes["Fun"] = _frame.Vrm[10];
                RawBlendShapes["relaxed"] = _frame.Vrm[10];
                RawBlendShapes["Surprised"] = surprised;
                RawBlendShapes["surprised"] = surprised;
            }

            if (EnablePoseTracking)
            {
                bool poseOk = (_frame.RigMask & KestrelProtocol.RigPoseValid) != 0;
                Quaternion rawSpine = poseOk ? _frame.Bones[0] : Quaternion.identity;
                float leanT = poseOk ? Mathf.Clamp01(TorsoLeanIntensity) : 0f;
                Quaternion unappliedSpine = Quaternion.Slerp(rawSpine, Quaternion.identity, leanT);

                RawBoneRotations[(int)HumanBodyBones.Spine] = rawSpine;
                RawBoneRotations[(int)HumanBodyBones.Neck] = poseOk ? _frame.Bones[1] : Quaternion.identity;
                RawBoneRotations[(int)HumanBodyBones.LeftUpperArm] =
                    (_frame.RigMask & KestrelProtocol.RigLeftUpperValid) != 0
                        ? (unappliedSpine * _frame.Bones[2])
                        : Quaternion.identity;
                RawBoneRotations[(int)HumanBodyBones.RightUpperArm] =
                    (_frame.RigMask & KestrelProtocol.RigRightUpperValid) != 0
                        ? (unappliedSpine * _frame.Bones[3])
                        : Quaternion.identity;
                RawBoneRotations[(int)HumanBodyBones.LeftLowerArm] =
                    (_frame.RigMask & KestrelProtocol.RigLeftLowerValid) != 0 ? _frame.Bones[4] : Quaternion.identity;
                RawBoneRotations[(int)HumanBodyBones.RightLowerArm] =
                    (_frame.RigMask & KestrelProtocol.RigRightLowerValid) != 0 ? _frame.Bones[5] : Quaternion.identity;

                float curlGain = Mathf.Clamp(FingerCurlIntensity, 0f, 2f);
                bool lhOk = (_frame.RigMask & KestrelProtocol.RigLeftHandValid) != 0;
                RawBoneRotations[(int)HumanBodyBones.LeftHand] = lhOk ? _frame.Bones[6] : Quaternion.identity;
                for (int k = 0; k < 15; k++)
                {
                    RawBoneRotations[(int)HumanBodyBones.LeftThumbProximal + k] =
                        lhOk ? ScaleFingerRotation(_frame.Bones[8 + k], curlGain) : Quaternion.identity;
                }

                bool rhOk = (_frame.RigMask & KestrelProtocol.RigRightHandValid) != 0;
                RawBoneRotations[(int)HumanBodyBones.RightHand] = rhOk ? _frame.Bones[7] : Quaternion.identity;
                for (int k = 0; k < 15; k++)
                {
                    RawBoneRotations[(int)HumanBodyBones.RightThumbProximal + k] =
                        rhOk ? ScaleFingerRotation(_frame.Bones[23 + k], curlGain) : Quaternion.identity;
                }
            }

            return IsFaceTracked || IsLeftHandTracked || IsRightHandTracked;
        }

        public override void OnLateUpdate()
        {
            base.OnLateUpdate();
            if (!EnablePoseTracking || !_isFresh)
            {
                return;
            }

            // Preserve Kestrel's arm/hand rotations after CharacterDaemon's Head IK pass.
            bool mirrorHands = EffectiveMirrorHands;
            for (int i = 0; i < ArmAndHandBones.Length; i++)
            {
                HumanBodyBones bone = ArmAndHandBones[i];
                LatestBoneRotations[(int)bone] = mirrorHands
                    ? MirrorBoneRotation(RawBoneRotations, bone)
                    : RawBoneRotations[(int)bone];
            }

            // Always overwrite all 30 finger bones after CharacterDaemon's Head IK pass
            // (base.OnLateUpdate resets them to CharacterDaemon's identity rotations).
            for (int b = (int)HumanBodyBones.LeftThumbProximal; b <= (int)HumanBodyBones.RightLittleDistal; b++)
            {
                HumanBodyBones fingerBone = (HumanBodyBones)b;
                LatestBoneRotations[b] = mirrorHands
                    ? MirrorBoneRotation(RawBoneRotations, fingerBone)
                    : RawBoneRotations[b];
            }

            if (TorsoLeanIntensity > 0.001f && IsPoseTracked)
            {
                Quaternion spineLean = MirroredTracking
                    ? MirrorBoneRotation(RawBoneRotations, HumanBodyBones.Spine)
                    : RawBoneRotations[(int)HumanBodyBones.Spine];
                LatestBoneRotations[(int)HumanBodyBones.Spine] =
                    LatestBoneRotations[(int)HumanBodyBones.Spine] *
                    Quaternion.Slerp(Quaternion.identity, spineLean, TorsoLeanIntensity);
            }
        }

        private void UpdateStatusText(bool force)
        {
            long now = Stopwatch.GetTimestamp();
            double elapsed = (double)(now - _lastStatusUpdateTicks) / Stopwatch.Frequency;
            if (!force && elapsed < 0.4)
            {
                return;
            }
            _lastStatusUpdateTicks = now;

            string text;
            if (!string.IsNullOrEmpty(_client.BindError))
            {
                text = $"**UDP Bind Error (port {Port}):** {_client.BindError}";
            }
            else if (!_isFresh)
            {
                if (!string.IsNullOrEmpty(_lastSpawnError))
                {
                    text = $"**Auto-Launch Failed:** {_lastSpawnError}\n\nYou can also launch Kestrel Studio manually on UDP port `{Port}`.";
                }
                else if (AutoLaunchKestrel && IsDaemonAlive())
                {
                    text = $"**Starting Kestrel Background Daemon** (PID `{_daemonPid}`) on UDP port `{Port}`...";
                }
                else if (_attachedExternal)
                {
                    text = $"**Attached to running Kestrel Studio** — waiting for UDP packets on port `{Port}`...";
                }
                else
                {
                    text = $"**Waiting for Kestrel** on UDP port `{Port}`.\n\nEnable **Auto-Launch Kestrel in Background** above or open Kestrel Studio manually.";
                }
            }
            else
            {
                string source = IsDaemonAlive()
                    ? $"Background Daemon (PID {_daemonPid})"
                    : "External Kestrel Studio";
                string engine = IsGnmEngine ? "GNM Pro" : "Fast ONNX";
                string mode = IsFrozen
                    ? "Privacy / Freeze"
                    : (IsTrackingDegraded ? "Degraded" : "Live");
                var tags = new List<string>(3);
                if (IsKestrelCalibrated) tags.Add("Calibrated");
                if (IsAudioLipsActive) tags.Add("Audio Lips");
                if (IsBlinkLocked) tags.Add("Blink Lock");
                string tagText = tags.Count > 0 ? $" · {string.Join(" · ", tags)}" : "";
                string hands = $"Hands L:{(((_frame.RigMask & KestrelProtocol.RigLeftHandValid) != 0) ? "OK" : "--")} R:{(((_frame.RigMask & KestrelProtocol.RigRightHandValid) != 0) ? "OK" : "--")}";
                text = $"**Connected** ({mode}) · {source}\n\n`{engine}` · {_frame.Fps:0.0} FPS · {_frame.InferenceMs:0.00} ms · Conf {_frame.Confidence * 100f:0}%{tagText}\n\n{hands} · Pose:{(IsPoseTracked ? "OK" : "--")}";
            }

            if (text != _lastStatusText)
            {
                _lastStatusText = text;
                Status = text;
                BroadcastDataInput(nameof(Status));
            }
        }
    }

    public sealed class KestrelFaceTrackingTemplateOptions : ARKitFaceTrackingTemplateOptions
    {
        [DataInput(19)]
        [Label("INPUT_CAMERA")]
        [AutoComplete(nameof(AutoCompleteInputCamera), true, "")]
        public string InputCamera = "";

        [DataInput(20)]
        [Label("Auto-Launch Kestrel in Background")]
        public bool AutoLaunchKestrel = true;

        [DataInput(21)]
        [Label("Kestrel UDP Port")]
        public int Port = KestrelProtocol.DefaultPort;

        [Markdown(1099)]
        public string KestrelLipSyncTip =
            "💡 **Kestrel Lip Sync Tip:** Leave Warudo's **Lip Sync** below **Disabled** to use Kestrel's calibrated mouth tracking & Phonetic Audio-Assisted Lips. If you set Warudo's **Lip Sync** to **Always Enabled**, Kestrel's own mic lip sync is automatically turned off to avoid double-driving vowels.";

        private global::Cysharp.Threading.Tasks.UniTask<global::Warudo.Core.Data.AutoCompleteList> AutoCompleteInputCamera()
        {
            return VideoDevices.AutoCompleteVideoDevices(false);
        }

        protected override void OnCreate()
        {
            base.OnCreate();
            InputCamera = VideoDevices.GetDefaultDeviceName() ?? "";
            BroadcastDataInput(nameof(InputCamera));
        }
    }

    public sealed class KestrelFaceTrackingTemplate : ARKitFaceTrackingTemplate
    {
        private static readonly Guid TemplateId = Guid.Parse("9e64c2d1-4a83-4f19-b5e2-71c0a8d39f41");

        public override Guid Id => TemplateId;
        public override CharacterTrackingTemplateType Type => CharacterTrackingTemplateType.Face;
        public override Type OptionsType => typeof(KestrelFaceTrackingTemplateOptions);
        public override string Name => "Kestrel";
        public override string AutoCompleteName => "Kestrel (Webcam / DirectML)";
        public override List<Type> AssetDependencyTypes => new List<Type> { typeof(KestrelTrackerAsset) };

        protected override List<string> BodyPartsToOffsetRotations => new List<string>
        {
            "Face", "Head", "Pelvis", "LeftLeg", "RightLeg"
        };

        protected override CreateReceiverResult CreateReceiver(Scene scene, CharacterAsset character, Graph graph)
        {
            var tracker = GetAssetDependency<KestrelTrackerAsset>(scene);
            SetupGenericTracker(tracker, character);
            var opts = (KestrelFaceTrackingTemplateOptions)Options;
            tracker.SetDataInput(nameof(KestrelTrackerAsset.Port), opts.Port);
            tracker.SetDataInput(nameof(KestrelTrackerAsset.AutoLaunchKestrel), opts.AutoLaunchKestrel);
            if (!string.IsNullOrWhiteSpace(opts.InputCamera))
            {
                tracker.SetDataInput(nameof(KestrelTrackerAsset.InputCameraName), opts.InputCamera);
            }
            if (opts.LipSync == FaceTrackingTemplateOptions.PassiveProceduralAnimationMode.AlwaysEnabled)
            {
                tracker.SetDataInput(nameof(KestrelTrackerAsset.EnableAudioAssistedLips), false);
            }
            tracker.SetDataInput(nameof(KestrelTrackerAsset.EnableFaceTracking), true);

            var node = graph.AddNode<GetKestrelTrackerDataNode>();
            node.SetDataInput(nameof(GetKestrelTrackerDataNode.Tracker), tracker);

            return new CreateReceiverResult
            {
                ReceiverAssets = new List<Asset> { tracker },
                ReceiverNode = node,
                IsTrackedPort = nameof(GetKestrelTrackerDataNode.IsFaceTracked),
                BlendShapesPort = nameof(GetKestrelTrackerDataNode.BlendShapes),
                RootPositionPort = nameof(GetKestrelTrackerDataNode.RootPosition),
                BoneRotationOffsetsPort = nameof(GetKestrelTrackerDataNode.BoneRotations)
            };
        }
    }

    public sealed class KestrelPoseTrackingTemplateOptions : UpperBodyPoseTrackingTemplateOptions
    {
        [DataInput(19)]
        [Label("INPUT_CAMERA")]
        [AutoComplete(nameof(AutoCompleteInputCamera), true, "")]
        public string InputCamera = "";

        [DataInput(20)]
        [Label("Auto-Launch Kestrel in Background")]
        public bool AutoLaunchKestrel = true;

        [DataInput(21)]
        [Label("Kestrel UDP Port")]
        public int Port = KestrelProtocol.DefaultPort;

        private global::Cysharp.Threading.Tasks.UniTask<global::Warudo.Core.Data.AutoCompleteList> AutoCompleteInputCamera()
        {
            return VideoDevices.AutoCompleteVideoDevices(false);
        }

        protected override void OnCreate()
        {
            base.OnCreate();
            InputCamera = VideoDevices.GetDefaultDeviceName() ?? "";
            BroadcastDataInput(nameof(InputCamera));
        }
    }

    public sealed class KestrelPoseTrackingTemplate : UpperBodyPoseTrackingTemplate
    {
        private static readonly Guid TemplateId = Guid.Parse("b4d82e57-7c19-43a6-9f08-32e5c1b47a82");

        public override Guid Id => TemplateId;
        public override CharacterTrackingTemplateType Type => CharacterTrackingTemplateType.Pose;
        public override Type OptionsType => typeof(KestrelPoseTrackingTemplateOptions);
        public override string Name => "Kestrel";
        public override string AutoCompleteName => "Kestrel (Upper Body & Hands)";
        public override List<Type> AssetDependencyTypes => new List<Type> { typeof(KestrelTrackerAsset) };

        protected override CreateReceiverResult CreateReceiver(Scene scene, CharacterAsset character, Graph graph)
        {
            var tracker = GetAssetDependency<KestrelTrackerAsset>(scene);
            tracker.SetDataInput(nameof(KestrelTrackerAsset.Character), character);
            var opts = (KestrelPoseTrackingTemplateOptions)Options;
            tracker.SetDataInput(nameof(KestrelTrackerAsset.Port), opts.Port);
            tracker.SetDataInput(nameof(KestrelTrackerAsset.AutoLaunchKestrel), opts.AutoLaunchKestrel);
            if (!string.IsNullOrWhiteSpace(opts.InputCamera))
            {
                tracker.SetDataInput(nameof(KestrelTrackerAsset.InputCameraName), opts.InputCamera);
            }
            tracker.SetDataInput(nameof(KestrelTrackerAsset.EnablePoseTracking), true);

            var node = graph.AddNode<GetKestrelTrackerDataNode>();
            node.SetDataInput(nameof(GetKestrelTrackerDataNode.Tracker), tracker);

            return new CreateReceiverResult
            {
                ReceiverAssets = new List<Asset> { tracker },
                ReceiverNode = node,
                IsTrackedPort = nameof(GetKestrelTrackerDataNode.IsTracked),
                IsLeftHandTrackedPort = nameof(GetKestrelTrackerDataNode.IsLeftHandTracked),
                IsRightHandTrackedPort = nameof(GetKestrelTrackerDataNode.IsRightHandTracked),
                BoneRotationsPort = nameof(GetKestrelTrackerDataNode.BoneRotations)
            };
        }
    }

    [NodeType(
        Id = "c8e14b29-3f72-4d8a-a1c5-90d4e2f61b73",
        Title = "Get Kestrel Tracker Data",
        Category = "CATEGORY_MOTION_CAPTURE")]
    public sealed class GetKestrelTrackerDataNode : Node
    {
        [DataInput]
        [Label("Kestrel Tracker")]
        public KestrelTrackerAsset Tracker;

        [DataOutput(10)]
        [Label("IS_TRACKED")]
        public bool IsTracked() => Tracker != null && Tracker.IsTracked;

        [DataOutput(14)]
        [Label("IS_FACE_TRACKED")]
        public bool IsFaceTracked() => Tracker != null && Tracker.IsFaceTracked;

        [DataOutput(18)]
        [Label("IS_LEFT_HAND_TRACKED")]
        public bool IsLeftHandTracked() => Tracker != null && Tracker.IsLeftHandTracked;

        [DataOutput(22)]
        [Label("IS_RIGHT_HAND_TRACKED")]
        public bool IsRightHandTracked() => Tracker != null && Tracker.IsRightHandTracked;

        [DataOutput(26)]
        [Label("ROOT_POSITION")]
        public Vector3 RootPosition() => Tracker != null ? Tracker.LatestRootPosition : Vector3.zero;

        [DataOutput(30)]
        [Label("HEAD_POSITION")]
        public Vector3 HeadPosition() => Tracker != null ? Tracker.LatestHeadPosition : Vector3.zero;

        [DataOutput(34)]
        [Label("BONE_ROTATIONS")]
        public Quaternion[] BoneRotations() => Tracker != null ? Tracker.LatestBoneRotations : null;

        [DataOutput(38)]
        [Label("BLENDSHAPES")]
        public Dictionary<string, float> BlendShapes() => Tracker != null ? Tracker.LatestBlendShapes : null;

        [DataOutput(42)]
        [Label("VRM Expressions")]
        public Dictionary<string, float> VRMExpressions() => Tracker != null ? Tracker.LatestVrmExpressions : null;
    }

    [NodeType(
        Id = "d2f58a34-6b19-4e07-8c42-15a9b7d30e84",
        Title = "Get Kestrel Status",
        Category = "CATEGORY_MOTION_CAPTURE")]
    public sealed class GetKestrelStatusNode : Node
    {
        [DataInput]
        [Label("Kestrel Tracker")]
        public KestrelTrackerAsset Tracker;

        [DataOutput(10)]
        [Label("Is Connected")]
        public bool IsConnected() => Tracker != null && Tracker.IsPacketFresh;

        [DataOutput(14)]
        [Label("Is Privacy / Frozen")]
        public bool IsPrivacyOrFrozen() => Tracker != null && Tracker.IsFrozen;

        [DataOutput(18)]
        [Label("Is Audio Lips Speaking")]
        public bool IsAudioLipsSpeaking() => Tracker != null && Tracker.IsAudioLipsActive;

        [DataOutput(22)]
        [Label("Is Blink Locked")]
        public bool IsBlinkLocked() => Tracker != null && Tracker.IsBlinkLocked;

        [DataOutput(26)]
        [Label("Is Tracking Degraded")]
        public bool IsTrackingDegraded() => Tracker != null && Tracker.IsTrackingDegraded;

        [DataOutput(30)]
        [Label("Is Calibrated")]
        public bool IsCalibrated() => Tracker != null && Tracker.IsKestrelCalibrated;

        [DataOutput(34)]
        [Label("Active Engine")]
        public string ActiveEngine()
        {
            if (Tracker == null || !Tracker.IsPacketFresh) return "Offline";
            return Tracker.IsGnmEngine ? "GNM Pro" : "Fast ONNX";
        }

        [DataOutput(38)]
        [Label("Confidence")]
        public float Confidence() => Tracker != null ? Tracker.Confidence : 0f;

        [DataOutput(42)]
        [Label("Inference (ms)")]
        public float InferenceMs() => Tracker != null ? Tracker.InferenceMs : 0f;

        [DataOutput(46)]
        [Label("Tracker FPS")]
        public float TrackerFps() => Tracker != null ? Tracker.TrackerFps : 0f;
    }

    [NodeType(
        Id = "e9a41c63-8d25-47f0-9b31-26c8f4e52a95",
        Title = "On Kestrel State Changed",
        Category = "CATEGORY_MOTION_CAPTURE")]
    public sealed class OnKestrelStateChangedNode : Node
    {
        [DataInput]
        [Label("Kestrel Tracker")]
        public KestrelTrackerAsset Tracker;

        [FlowOutput(10)]
        [Label("On Privacy / Freeze Entered")]
        public Continuation OnPrivacyEntered;

        [FlowOutput(14)]
        [Label("On Privacy / Freeze Exited")]
        public Continuation OnPrivacyExited;

        [FlowOutput(18)]
        [Label("On Face Tracking Lost")]
        public Continuation OnTrackingLost;

        [FlowOutput(22)]
        [Label("On Face Tracking Recovered")]
        public Continuation OnTrackingRecovered;

        [FlowOutput(26)]
        [Label("On Audio Lips Speech Started")]
        public Continuation OnSpeechStarted;

        [FlowOutput(30)]
        [Label("On Audio Lips Speech Stopped")]
        public Continuation OnSpeechStopped;

        private bool _initialized;
        private bool _prevFrozen;
        private bool _prevFaceTracked;
        private bool _prevSpeaking;

        public override void OnUpdate()
        {
            base.OnUpdate();
            if (Tracker == null || !Tracker.IsPacketFresh)
            {
                _initialized = false;
                return;
            }

            bool frozen = Tracker.IsFrozen;
            bool faceTracked = Tracker.IsFaceTracked;
            bool speaking = Tracker.IsAudioLipsActive;

            if (!_initialized)
            {
                _initialized = true;
                _prevFrozen = frozen;
                _prevFaceTracked = faceTracked;
                _prevSpeaking = speaking;
                return;
            }

            if (frozen != _prevFrozen)
            {
                _prevFrozen = frozen;
                InvokeFlow(frozen ? nameof(OnPrivacyEntered) : nameof(OnPrivacyExited));
            }
            if (faceTracked != _prevFaceTracked)
            {
                _prevFaceTracked = faceTracked;
                InvokeFlow(faceTracked ? nameof(OnTrackingRecovered) : nameof(OnTrackingLost));
            }
            if (speaking != _prevSpeaking)
            {
                _prevSpeaking = speaking;
                InvokeFlow(speaking ? nameof(OnSpeechStarted) : nameof(OnSpeechStopped));
            }
        }
    }
}
