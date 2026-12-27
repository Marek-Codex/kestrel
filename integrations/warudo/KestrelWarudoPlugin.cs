// Kestrel Native Warudo Plugin (v1.3.0)
// Drop directly into <Warudo>/Warudo_Data/StreamingAssets/Playground/ (auto-compiled & hot-reloaded).
// Zero external DLLs, zero native P/Invoke, zero filesystem I/O — receives Kestrel's 948-byte "KSRW" v1
// binary UDP datagram on 127.0.0.1:49990 and registers Kestrel as a first-class Warudo Motion Capture
// tracker in Setup Motion Capture (Face + Upper Body & 30-bone Hands) with custom Blueprint nodes.

using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Linq;
using System.Net;
using System.Net.Sockets;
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
    internal static class KestrelProtocol
    {
        public const int DefaultPort = 49990;
        public const uint Magic = 0x5752534Bu; // "KSRW" little-endian
        public const uint Version = 1u;
        public const int PacketLength = 948;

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
            Port = port > 0 && port <= 65535 ? port : KestrelProtocol.DefaultPort;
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
        Description = "Native low-latency webcam face, gaze, seated upper-body IK, and 30-bone hand tracking for Kestrel Studio.",
        Author = "Plexus Forge (MarekCodex)",
        Version = "1.3.0",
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
        [Markdown(-100)]
        public string Status = "Waiting for Kestrel Studio...";

        [DataInput]
        [Label("UDP Port")]
        public int Port = KestrelProtocol.DefaultPort;

        [Section("Kestrel Tracking Options")]
        [DataInput]
        [Label("Enable Face & Gaze Tracking")]
        public bool EnableFaceTracking = true;

        [DataInput]
        [Label("Enable Upper-Body & Hand Tracking")]
        public bool EnablePoseTracking = true;

        [DataInput]
        [FloatSlider(0f, 1f, 0.01f)]
        [Label("Seated Torso Lean Intensity")]
        [Description("Blends Kestrel's upper-body shoulder/spine lean onto the Spine bone when Body & Hands (3D) is enabled in Kestrel Studio.")]
        public float TorsoLeanIntensity = 0.35f;

        [DataInput]
        [Label("Keep Arms Tracked Without Hands")]
        [Description("When disabled (recommended for seated desk streams), lowering a hand below view smoothly releases that arm back to Warudo's idle/keyboard animation.")]
        public bool KeepArmsActiveWithoutHands = false;

        [DataInput]
        [Label("Release Tracking in Privacy Mode")]
        [Description("When disabled, Kestrel's Privacy Mode (Ctrl+Shift+F9) smoothly parks your avatar at neutral with optional idle blinking. Enable to mark tracking lost during Privacy Mode so Warudo fallback animations take over.")]
        public bool UntrackDuringPrivacyMode = false;

        [Trigger]
        [Label("Reconnect Receiver")]
        public void ResetReceiver()
        {
            _client.Start(Port);
            _hasPacket = false;
            _isFresh = false;
            _lastStatusUpdateTicks = 0;
            UpdateStatusText(true);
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

        private readonly KestrelUdpClient _client = new KestrelUdpClient();
        private readonly KestrelPacket _frame = new KestrelPacket();
        private readonly Dictionary<string, float> _vrmExpressions = new Dictionary<string, float>(KestrelProtocol.VrmCount);
        private bool _hasPacket;
        private bool _isFresh;
        private bool _hasInitialCalibration;
        private long _lastStatusUpdateTicks;
        private string _lastStatusText = "";

        public bool IsPacketFresh => _isFresh;
        public bool IsFaceTracked =>
            EnableFaceTracking && _isFresh && !(UntrackDuringPrivacyMode && IsFrozen) &&
            ((( _frame.Flags & KestrelProtocol.FlagFaceValid) != 0) || (IsFrozen && !UntrackDuringPrivacyMode));

        public bool IsPoseTracked =>
            EnablePoseTracking && _isFresh && !(UntrackDuringPrivacyMode && IsFrozen) &&
            ((_frame.RigMask & KestrelProtocol.RigPoseValid) != 0);

        public bool IsLeftHandTracked =>
            EnablePoseTracking && _isFresh && !(UntrackDuringPrivacyMode && IsFrozen) &&
            (((_frame.RigMask & KestrelProtocol.RigLeftHandValid) != 0) ||
             (KeepArmsActiveWithoutHands && (_frame.RigMask & KestrelProtocol.RigLeftUpperValid) != 0));

        public bool IsRightHandTracked =>
            EnablePoseTracking && _isFresh && !(UntrackDuringPrivacyMode && IsFrozen) &&
            (((_frame.RigMask & KestrelProtocol.RigRightHandValid) != 0) ||
             (KeepArmsActiveWithoutHands && (_frame.RigMask & KestrelProtocol.RigRightUpperValid) != 0));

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
            Watch(nameof(Port), ResetReceiver);
            ResetReceiver();
        }

        protected override void OnDestroy()
        {
            _client.Dispose();
            base.OnDestroy();
        }

        protected override bool UpdateRawData()
        {
            long now = Stopwatch.GetTimestamp();
            _hasPacket = _client.CopyLatest(_frame);
            double ageSec = _hasPacket
                ? (double)(now - _frame.ReceivedTimestamp) / Stopwatch.Frequency
                : double.MaxValue;
            _isFresh = _hasPacket && ageSec < 1.0;

            UpdateStatusText(false);

            if (!_isFresh)
            {
                return false;
            }

            if (EnableFaceTracking)
            {
                RawBlendShapes.Clear();
                for (int i = 0; i < KestrelProtocol.ArKitCount; i++)
                {
                    RawBlendShapes[KestrelProtocol.ArKitNames[i]] = _frame.ArKit[i];
                }

                RawHeadPosition = _frame.HeadPosition;
                RawBoneRotations[(int)HumanBodyBones.Head] = Quaternion.Euler(_frame.HeadEuler);
                RawBoneRotations[(int)HumanBodyBones.LeftEye] = Quaternion.Euler(_frame.LeftEyeEuler.x, _frame.LeftEyeEuler.y, 0f);
                RawBoneRotations[(int)HumanBodyBones.RightEye] = Quaternion.Euler(_frame.RightEyeEuler.x, _frame.RightEyeEuler.y, 0f);

                if (!_hasInitialCalibration && (_frame.Flags & KestrelProtocol.FlagFaceValid) != 0)
                {
                    // Kestrel Studio already normalizes against neutral_head_pos/euler, so keep 1:1 pose.
                    _hasInitialCalibration = true;
                }
            }

            for (int i = 0; i < KestrelProtocol.VrmCount; i++)
            {
                _vrmExpressions[KestrelProtocol.VrmNames[i]] = _frame.Vrm[i];
            }

            if (EnablePoseTracking)
            {
                bool poseOk = (_frame.RigMask & KestrelProtocol.RigPoseValid) != 0;
                RawBoneRotations[(int)HumanBodyBones.Spine] = poseOk ? _frame.Bones[0] : Quaternion.identity;
                RawBoneRotations[(int)HumanBodyBones.Neck] = poseOk ? _frame.Bones[1] : Quaternion.identity;
                RawBoneRotations[(int)HumanBodyBones.LeftUpperArm] =
                    (_frame.RigMask & KestrelProtocol.RigLeftUpperValid) != 0 ? _frame.Bones[2] : Quaternion.identity;
                RawBoneRotations[(int)HumanBodyBones.RightUpperArm] =
                    (_frame.RigMask & KestrelProtocol.RigRightUpperValid) != 0 ? _frame.Bones[3] : Quaternion.identity;
                RawBoneRotations[(int)HumanBodyBones.LeftLowerArm] =
                    (_frame.RigMask & KestrelProtocol.RigLeftLowerValid) != 0 ? _frame.Bones[4] : Quaternion.identity;
                RawBoneRotations[(int)HumanBodyBones.RightLowerArm] =
                    (_frame.RigMask & KestrelProtocol.RigRightLowerValid) != 0 ? _frame.Bones[5] : Quaternion.identity;

                bool lhOk = (_frame.RigMask & KestrelProtocol.RigLeftHandValid) != 0;
                RawBoneRotations[(int)HumanBodyBones.LeftHand] = lhOk ? _frame.Bones[6] : Quaternion.identity;
                for (int k = 0; k < 15; k++)
                {
                    RawBoneRotations[(int)HumanBodyBones.LeftThumbProximal + k] = lhOk ? _frame.Bones[8 + k] : Quaternion.identity;
                }

                bool rhOk = (_frame.RigMask & KestrelProtocol.RigRightHandValid) != 0;
                RawBoneRotations[(int)HumanBodyBones.RightHand] = rhOk ? _frame.Bones[7] : Quaternion.identity;
                for (int k = 0; k < 15; k++)
                {
                    RawBoneRotations[(int)HumanBodyBones.RightThumbProximal + k] = rhOk ? _frame.Bones[23 + k] : Quaternion.identity;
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
            for (int i = 0; i < ArmAndHandBones.Length; i++)
            {
                HumanBodyBones bone = ArmAndHandBones[i];
                LatestBoneRotations[(int)bone] = MirroredTracking
                    ? MirrorBoneRotation(RawBoneRotations, bone)
                    : RawBoneRotations[(int)bone];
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
                text = $"**Waiting for Kestrel Studio** on UDP port `{Port}`.\n\nEnsure **Warudo Tracker :49990** is toggled **ON** in Kestrel Studio.";
            }
            else
            {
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
                text = $"**Connected** ({mode}) · `{engine}` · {_frame.Fps:0.0} FPS · {_frame.InferenceMs:0.00} ms · Conf {_frame.Confidence * 100f:0}%{tagText}\n\n{hands} · Pose:{(IsPoseTracked ? "OK" : "--")}";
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
        [DataInput(-20)]
        [Label("Kestrel UDP Port")]
        public int Port = KestrelProtocol.DefaultPort;

        [Markdown(-10)]
        public string KestrelLipSyncTip =
            "💡 **Kestrel Lip Sync Tip:** Leave Warudo's **Lip Sync** option below **Disabled** to use Kestrel Studio's calibrated mouth tracking & Phonetic Audio-Assisted Lips directly, or enable Warudo **Lip Sync / Hybrid Mode** if you prefer driving vowels from a Warudo microphone profile.";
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
        [DataInput(-20)]
        [Label("Kestrel UDP Port")]
        public int Port = KestrelProtocol.DefaultPort;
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
