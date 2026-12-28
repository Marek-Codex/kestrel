"""Zero-dependency Python ctypes bindings for Kestrel v1.6.0 (kestrel.dll).

Copyright (c) 2026 MarekCodex (Plexus Forge) — MIT License.
"""

from __future__ import annotations

import ctypes
import json
import os
from enum import IntEnum
from pathlib import Path
from typing import Optional

FLAG_FACE_VALID = 1 << 0
FLAG_LEFT_HAND_VALID = 1 << 1
FLAG_RIGHT_HAND_VALID = 1 << 2
FLAG_POSE_VALID = 1 << 3
FLAG_CALIBRATED = 1 << 4
FLAG_BLINK_LOCKED = 1 << 5
FLAG_GNM_ENGINE = 1 << 6
FLAG_TRACKING_DEGRADED = 1 << 7
FLAG_AUDIO_LIPS = 1 << 8
FLAG_FROZEN = 1 << 9
FLAG_MIRRORED = 1 << 10

ARKIT_COUNT = 52
OPENXR_COUNT = 68
VRM_COUNT = 11


class PollStatus(IntEnum):
    DISCONNECTED = 0
    NO_NEW_FRAME = 1
    UPDATED = 2


class KestrelFrame(ctypes.Structure):
    _fields_ = [
        ("version", ctypes.c_uint32),
        ("flags", ctypes.c_uint32),
        ("frame_number", ctypes.c_uint64),
        ("timestamp_ns", ctypes.c_uint64),
        ("confidence", ctypes.c_float),
        ("inference_ms", ctypes.c_float),
        ("fps", ctypes.c_float),
        ("reserved0", ctypes.c_uint32),
        ("head_pos", ctypes.c_float * 3),
        ("head_quat", ctypes.c_float * 4),
        ("head_euler_deg", ctypes.c_float * 3),
        ("left_eye_euler_deg", ctypes.c_float * 2),
        ("right_eye_euler_deg", ctypes.c_float * 2),
        ("arkit", ctypes.c_float * ARKIT_COUNT),
        ("openxr", ctypes.c_float * OPENXR_COUNT),
        ("vrm", ctypes.c_float * VRM_COUNT),
        ("left_hand", (ctypes.c_float * 3) * 21),
        ("right_hand", (ctypes.c_float * 3) * 21),
        ("pose_upper", (ctypes.c_float * 3) * 11),
    ]


_LIB: Optional[ctypes.CDLL] = None


def _find_dll() -> str:
    env = os.environ.get("KESTREL_DLL_PATH")
    if env and Path(env).is_file():
        return env
    here = Path(__file__).resolve().parent
    for cand in (
        here / "kestrel.dll",
        here / "bin" / "kestrel.dll",
        here.parent.parent / "bin" / "kestrel.dll",
        here.parent.parent / "target" / "x86_64-pc-windows-msvc" / "release" / "kestrel.dll",
    ):
        if cand.is_file():
            return str(cand)
    return "kestrel.dll"


def _load() -> ctypes.CDLL:
    global _LIB
    if _LIB is not None:
        return _LIB
    lib = ctypes.CDLL(_find_dll())
    lib.kestrel_version.restype = ctypes.c_char_p
    lib.kestrel_arkit_name.argtypes = [ctypes.c_uint32]
    lib.kestrel_arkit_name.restype = ctypes.c_char_p
    lib.kestrel_subscriber_create.argtypes = [ctypes.c_char_p]
    lib.kestrel_subscriber_create.restype = ctypes.c_void_p
    lib.kestrel_subscriber_poll.argtypes = [ctypes.c_void_p, ctypes.POINTER(KestrelFrame)]
    lib.kestrel_subscriber_poll.restype = ctypes.c_int32
    lib.kestrel_subscriber_destroy.argtypes = [ctypes.c_void_p]
    lib.kestrel_publisher_create.argtypes = [ctypes.c_char_p]
    lib.kestrel_publisher_create.restype = ctypes.c_void_p
    lib.kestrel_publisher_submit.argtypes = [ctypes.c_void_p, ctypes.POINTER(KestrelFrame)]
    lib.kestrel_publisher_submit.restype = ctypes.c_int32
    lib.kestrel_publisher_destroy.argtypes = [ctypes.c_void_p]
    lib.kestrel_signal_create.restype = ctypes.c_void_p
    lib.kestrel_signal_set_config_json.argtypes = [ctypes.c_void_p, ctypes.c_char_p]
    lib.kestrel_signal_set_config_json.restype = ctypes.c_int32
    lib.kestrel_signal_recenter.argtypes = [ctypes.c_void_p]
    lib.kestrel_signal_process.argtypes = [
        ctypes.c_void_p,
        ctypes.POINTER(KestrelFrame),
        ctypes.c_float,
        ctypes.POINTER(KestrelFrame),
    ]
    lib.kestrel_signal_process.restype = ctypes.c_int32
    lib.kestrel_signal_destroy.argtypes = [ctypes.c_void_p]
    lib.kestrel_runtime_info_json.restype = ctypes.c_void_p
    lib.kestrel_list_cameras_json.restype = ctypes.c_void_p
    lib.kestrel_free_string.argtypes = [ctypes.c_void_p]
    _LIB = lib
    return lib


def version() -> str:
    return _load().kestrel_version().decode("utf-8")


def arkit_names() -> list[str]:
    lib = _load()
    return [lib.kestrel_arkit_name(i).decode("utf-8") for i in range(ARKIT_COUNT)]


def runtime_info() -> dict:
    lib = _load()
    ptr = lib.kestrel_runtime_info_json()
    try:
        return json.loads(ctypes.cast(ptr, ctypes.c_char_p).value.decode("utf-8"))
    finally:
        lib.kestrel_free_string(ptr)


class KestrelPublisher:
    def __init__(self, channel: Optional[str] = None) -> None:
        self._lib = _load()
        ch = channel.encode("utf-8") if channel else None
        self._h = self._lib.kestrel_publisher_create(ch)
        if not self._h:
            raise RuntimeError("kestrel_publisher_create failed")

    def submit(self, frame: KestrelFrame) -> bool:
        return bool(self._lib.kestrel_publisher_submit(self._h, ctypes.byref(frame)))

    def close(self) -> None:
        if self._h:
            self._lib.kestrel_publisher_destroy(self._h)
            self._h = None

    def __enter__(self) -> "KestrelPublisher":
        return self

    def __exit__(self, *_: object) -> None:
        self.close()


class KestrelSubscriber:
    def __init__(self, channel: Optional[str] = None) -> None:
        self._lib = _load()
        ch = channel.encode("utf-8") if channel else None
        self._h = self._lib.kestrel_subscriber_create(ch)

    def poll(self, frame: KestrelFrame) -> PollStatus:
        return PollStatus(self._lib.kestrel_subscriber_poll(self._h, ctypes.byref(frame)))

    def close(self) -> None:
        if self._h:
            self._lib.kestrel_subscriber_destroy(self._h)
            self._h = None

    def __enter__(self) -> "KestrelSubscriber":
        return self

    def __exit__(self, *_: object) -> None:
        self.close()


class KestrelSignalProcessor:
    def __init__(self) -> None:
        self._lib = _load()
        self._h = self._lib.kestrel_signal_create()

    def set_config(self, cfg: dict) -> bool:
        data = json.dumps(cfg).encode("utf-8")
        return bool(self._lib.kestrel_signal_set_config_json(self._h, data))

    def recenter(self) -> None:
        self._lib.kestrel_signal_recenter(self._h)

    def process(self, raw: KestrelFrame, dt_sec: float, out: KestrelFrame) -> bool:
        return bool(
            self._lib.kestrel_signal_process(
                self._h, ctypes.byref(raw), ctypes.c_float(dt_sec), ctypes.byref(out)
            )
        )

    def close(self) -> None:
        if self._h:
            self._lib.kestrel_signal_destroy(self._h)
            self._h = None

    def __enter__(self) -> "KestrelSignalProcessor":
        return self

    def __exit__(self, *_: object) -> None:
        self.close()
