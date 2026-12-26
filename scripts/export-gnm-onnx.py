#!/usr/bin/env python3
"""Offline developer helper to convert official Google GNM v4 (Apache-2.0) TFLite models to ONNX.

This script is NOT bundled into the Kestrel runtime and Kestrel never requires Python.
Run once offline in a Python 3.11/3.12 venv with:
    pip install tensorflow tf2onnx onnx onnxruntime numpy

Official Apache-2.0 Hugging Face TFLite releases:
  - google/gmr-v4 (1.87 GB, [1,252,252,3] -> 4 outputs incl. expression.coefficients [1,383])
  - google/gnm-expression-mapper-v4 (2.71 MB, [1,383] -> [1,68] OpenXR; eyes_look_* masked to 0)

Outputs placed under %LOCALAPPDATA%\\PlexusForge\\Kestrel\\models\\gnm\\ (the default --out-dir):
  - gmr_v4.onnx
  - gnm_openxr_mapper_v4.onnx

Copyright (c) 2026 MarekCodex (Plexus Forge) — MIT License.
"""

from __future__ import annotations

import argparse
import os
import subprocess
import sys
import urllib.request
from pathlib import Path

GMR_TFLITE_URL = (
    "https://huggingface.co/google/gmr-v4/resolve/main/v4_0/tflite/gmr_head/model.tflite"
)
MAPPER_TFLITE_URL = (
    "https://huggingface.co/google/gnm-expression-mapper-v4/resolve/main/"
    "v4_0/tflite/gnm_head_pca_to_openxr/model.tflite"
)


def default_out_dir() -> Path:
    local_app = os.environ.get("LOCALAPPDATA", ".")
    return Path(local_app) / "PlexusForge" / "Kestrel" / "models" / "gnm"


def download_file(url: str, dst: Path) -> Path:
    dst.parent.mkdir(parents=True, exist_ok=True)
    if dst.is_file() and dst.stat().st_size > 4096:
        print(f"Using cached {dst} ({dst.stat().st_size:,} bytes)")
        return dst
    tmp = dst.with_suffix(dst.suffix + ".tmp")
    print(f"Downloading {url} -> {dst}")
    urllib.request.urlretrieve(url, tmp)
    tmp.replace(dst)
    print(f"Saved {dst} ({dst.stat().st_size:,} bytes)")
    return dst


def convert_tflite_to_onnx(tflite_path: Path, onnx_path: Path, opset: int) -> int:
    onnx_path.parent.mkdir(parents=True, exist_ok=True)
    cmd = [
        sys.executable,
        "-m",
        "tf2onnx.convert",
        "--tflite",
        str(tflite_path),
        "--output",
        str(onnx_path),
        "--opset",
        str(opset),
    ]
    print(f"Converting {tflite_path.name} -> {onnx_path.name} (opset {opset})...")
    proc = subprocess.run(cmd)
    if proc.returncode != 0:
        print(f"tf2onnx failed for {tflite_path} (exit {proc.returncode})", file=sys.stderr)
        return proc.returncode
    print(f"Exported {onnx_path} ({onnx_path.stat().st_size:,} bytes)")
    return 0


def run_export(args: argparse.Namespace) -> int:
    try:
        import tf2onnx  # type: ignore  # noqa: F401
    except ImportError as exc:
        print(
            f"Missing offline conversion dependency ({exc}).\n"
            "Use a Python 3.11/3.12 venv: pip install tensorflow tf2onnx onnx onnxruntime numpy",
            file=sys.stderr,
        )
        return 1

    out_dir: Path = args.out_dir
    out_dir.mkdir(parents=True, exist_ok=True)
    cache_dir = out_dir / "_tflite_cache"

    gmr_tflite = Path(args.gmr_tflite) if args.gmr_tflite else None
    mapper_tflite = Path(args.mapper_tflite) if args.mapper_tflite else None

    if args.download:
        if not gmr_tflite:
            gmr_tflite = download_file(GMR_TFLITE_URL, cache_dir / "gmr_head_v4.tflite")
        if not mapper_tflite:
            mapper_tflite = download_file(
                MAPPER_TFLITE_URL, cache_dir / "gnm_head_pca_to_openxr_v4.tflite"
            )

    if not gmr_tflite and not mapper_tflite:
        print("Specify --download or --gmr-tflite / --mapper-tflite (see --help).", file=sys.stderr)
        return 1

    if gmr_tflite:
        if not gmr_tflite.is_file():
            print(f"GMR TFLite file not found: {gmr_tflite}", file=sys.stderr)
            return 1
        rc = convert_tflite_to_onnx(gmr_tflite, out_dir / "gmr_v4.onnx", args.opset)
        if rc != 0:
            return rc

    if mapper_tflite:
        if not mapper_tflite.is_file():
            print(f"Mapper TFLite file not found: {mapper_tflite}", file=sys.stderr)
            return 1
        rc = convert_tflite_to_onnx(
            mapper_tflite, out_dir / "gnm_openxr_mapper_v4.onnx", args.opset
        )
        if rc != 0:
            return rc

    if args.verify:
        import numpy as np  # type: ignore
        import onnxruntime as ort  # type: ignore

        for name, shape in (
            ("gmr_v4.onnx", (1, 252, 252, 3)),
            ("gnm_openxr_mapper_v4.onnx", (1, 383)),
        ):
            p = out_dir / name
            if p.is_file():
                sess = ort.InferenceSession(str(p), providers=["CPUExecutionProvider"])
                inp = sess.get_inputs()[0].name
                outs = sess.run(None, {inp: np.zeros(shape, dtype=np.float32)})
                shapes = [tuple(o.shape) for o in outs]
                print(f"Verified {name}: outputs={shapes}")

    return 0


def main() -> int:
    parser = argparse.ArgumentParser(
        description="Convert official Google GNM v4 (Apache-2.0) TFLite models to Kestrel ONNX."
    )
    parser.add_argument(
        "--download",
        action="store_true",
        help="Download official TFLite files from Hugging Face (gmr-v4 is ~1.87 GB).",
    )
    parser.add_argument("--gmr-tflite", help="Path to local google/gmr-v4 model.tflite.")
    parser.add_argument(
        "--mapper-tflite", help="Path to local google/gnm-expression-mapper-v4 model.tflite."
    )
    parser.add_argument(
        "--out-dir",
        type=Path,
        default=default_out_dir(),
        help="Destination folder (default: %%LOCALAPPDATA%%\\PlexusForge\\Kestrel\\models\\gnm).",
    )
    parser.add_argument("--opset", type=int, default=17, help="ONNX opset version (default: 17).")
    parser.add_argument(
        "--verify", action="store_true", help="Run a zero-input ONNX Runtime sanity check."
    )
    args = parser.parse_args()
    return run_export(args)


if __name__ == "__main__":
    raise SystemExit(main())
