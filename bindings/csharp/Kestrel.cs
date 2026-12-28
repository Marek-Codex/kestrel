// Single-file C# / .NET / Unity / Warudo P/Invoke bindings for Kestrel v1.6.0 (kestrel.dll).
// Zero external dependencies. Drop directly into a Unity Assets/Plugins or .NET project.
//
// Copyright (c) 2026 MarekCodex (Plexus Forge) — MIT License.

using System;
using System.Runtime.InteropServices;

namespace PlexusForge.Kestrel
{
    [Flags]
    public enum FrameFlags : uint
    {
        None = 0,
        FaceValid = 1u << 0,
        LeftHandValid = 1u << 1,
        RightHandValid = 1u << 2,
        PoseValid = 1u << 3,
        Calibrated = 1u << 4,
        BlinkLocked = 1u << 5,
        GnmEngine = 1u << 6,
        TrackingDegraded = 1u << 7,
        AudioLips = 1u << 8,
        Frozen = 1u << 9,
        Mirrored = 1u << 10,
    }

    public enum PollStatus : int
    {
        Disconnected = 0,
        NoNewFrame = 1,
        Updated = 2,
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct KestrelFrame
    {
        public uint Version;
        public uint Flags;
        public ulong FrameNumber;
        public ulong TimestampNs;
        public float Confidence;
        public float InferenceMs;
        public float Fps;
        public uint Reserved0;

        [MarshalAs(UnmanagedType.ByValArray, SizeConst = 3)] public float[] HeadPos;
        [MarshalAs(UnmanagedType.ByValArray, SizeConst = 4)] public float[] HeadQuat;
        [MarshalAs(UnmanagedType.ByValArray, SizeConst = 3)] public float[] HeadEulerDeg;
        [MarshalAs(UnmanagedType.ByValArray, SizeConst = 2)] public float[] LeftEyeEulerDeg;
        [MarshalAs(UnmanagedType.ByValArray, SizeConst = 2)] public float[] RightEyeEulerDeg;
        [MarshalAs(UnmanagedType.ByValArray, SizeConst = 52)] public float[] ArKit;
        [MarshalAs(UnmanagedType.ByValArray, SizeConst = 68)] public float[] OpenXr;
        [MarshalAs(UnmanagedType.ByValArray, SizeConst = 11)] public float[] Vrm;
        [MarshalAs(UnmanagedType.ByValArray, SizeConst = 21 * 3)] public float[] LeftHand;
        [MarshalAs(UnmanagedType.ByValArray, SizeConst = 21 * 3)] public float[] RightHand;
        [MarshalAs(UnmanagedType.ByValArray, SizeConst = 11 * 3)] public float[] PoseUpper;

        public static KestrelFrame Create() => new KestrelFrame
        {
            Version = 1,
            HeadPos = new float[3],
            HeadQuat = new float[] { 0, 0, 0, 1 },
            HeadEulerDeg = new float[3],
            LeftEyeEulerDeg = new float[2],
            RightEyeEulerDeg = new float[2],
            ArKit = new float[52],
            OpenXr = new float[68],
            Vrm = new float[11],
            LeftHand = new float[63],
            RightHand = new float[63],
            PoseUpper = new float[33],
        };
    }

    internal static class Native
    {
        private const string Dll = "kestrel";

        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern IntPtr kestrel_version();
        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern IntPtr kestrel_arkit_name(uint index);
        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern IntPtr kestrel_subscriber_create([MarshalAs(UnmanagedType.LPUTF8Str)] string channel);
        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern int kestrel_subscriber_poll(IntPtr sub, ref KestrelFrame frame);
        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern void kestrel_subscriber_destroy(IntPtr sub);
        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern IntPtr kestrel_publisher_create([MarshalAs(UnmanagedType.LPUTF8Str)] string channel);
        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern int kestrel_publisher_submit(IntPtr publisher, ref KestrelFrame frame);
        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern void kestrel_publisher_destroy(IntPtr publisher);
        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern IntPtr kestrel_signal_create();
        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern int kestrel_signal_set_config_json(IntPtr sig, [MarshalAs(UnmanagedType.LPUTF8Str)] string json);
        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern void kestrel_signal_recenter(IntPtr sig);
        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern int kestrel_signal_process(IntPtr sig, ref KestrelFrame raw, float dtSec, ref KestrelFrame outFrame);
        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern void kestrel_signal_destroy(IntPtr sig);
        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern IntPtr kestrel_runtime_info_json();
        [DllImport(Dll, CallingConvention = CallingConvention.Cdecl)]
        internal static extern void kestrel_free_string(IntPtr ptr);
    }

    public static class KestrelRuntime
    {
        public static string Version() => Marshal.PtrToStringAnsi(Native.kestrel_version()) ?? string.Empty;

        public static string ArKitName(uint index) =>
            Marshal.PtrToStringAnsi(Native.kestrel_arkit_name(index)) ?? string.Empty;

        public static string RuntimeInfoJson()
        {
            IntPtr ptr = Native.kestrel_runtime_info_json();
            if (ptr == IntPtr.Zero) return "{}";
            try { return Marshal.PtrToStringUTF8(ptr) ?? "{}"; }
            finally { Native.kestrel_free_string(ptr); }
        }
    }

    public sealed class KestrelPublisher : IDisposable
    {
        private IntPtr _handle;
        public KestrelPublisher(string channel = null) => _handle = Native.kestrel_publisher_create(channel);
        public bool Submit(ref KestrelFrame frame) =>
            _handle != IntPtr.Zero && Native.kestrel_publisher_submit(_handle, ref frame) != 0;
        public void Dispose()
        {
            if (_handle != IntPtr.Zero) { Native.kestrel_publisher_destroy(_handle); _handle = IntPtr.Zero; }
        }
    }

    public sealed class KestrelSubscriber : IDisposable
    {
        private IntPtr _handle;
        public KestrelSubscriber(string channel = null) => _handle = Native.kestrel_subscriber_create(channel);
        public PollStatus Poll(ref KestrelFrame frame) =>
            _handle == IntPtr.Zero ? PollStatus.Disconnected : (PollStatus)Native.kestrel_subscriber_poll(_handle, ref frame);
        public void Dispose()
        {
            if (_handle != IntPtr.Zero) { Native.kestrel_subscriber_destroy(_handle); _handle = IntPtr.Zero; }
        }
    }

    public sealed class KestrelSignalProcessor : IDisposable
    {
        private IntPtr _handle;
        public KestrelSignalProcessor() => _handle = Native.kestrel_signal_create();
        public bool SetConfigJson(string json) => _handle != IntPtr.Zero && Native.kestrel_signal_set_config_json(_handle, json) != 0;
        public void Recenter() { if (_handle != IntPtr.Zero) Native.kestrel_signal_recenter(_handle); }
        public bool Process(ref KestrelFrame raw, float dtSec, ref KestrelFrame outFrame) =>
            _handle != IntPtr.Zero && Native.kestrel_signal_process(_handle, ref raw, dtSec, ref outFrame) != 0;
        public void Dispose()
        {
            if (_handle != IntPtr.Zero) { Native.kestrel_signal_destroy(_handle); _handle = IntPtr.Zero; }
        }
    }
}
