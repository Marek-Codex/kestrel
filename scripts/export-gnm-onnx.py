#!/usr/bin/env python3
"""Offline developer helper to convert official Google GNM v4 (Apache-2.0) TFLite models to ONNX.

This script is NOT bundled into the Kestrel runtime and Kestrel never requires Python.
Run once offline in a Python 3.12 venv with:
    pip install tensorflow-cpu tf2onnx "onnx>=1.16,<1.18" onnxruntime "numpy<2" "protobuf>=3.20.3,<5"

Official Apache-2.0 Hugging Face TFLite releases (pinned commit SHAs):
  - google/gmr-v4 @ d035e2875e132e7b82924862c5e05974b041364c (~1.87 GB FP32 TFLite)
  - google/gnm-expression-mapper-v4 @ 90363294a9c1d3cefc2e983c6ab9e75ae34d178f (~2.71 MB FP32 TFLite)

Outputs placed under %LOCALAPPDATA%\\PlexusForge\\Kestrel\\models\\gnm\\ (the default --out-dir):
  - gmr_v4.onnx                (single self-contained file, FP16 weights + FP32 compute, ~937 MB)
  - gnm_openxr_mapper_v4.onnx  (FP32, [1, 383] -> [1, 68] OpenXR, ~2.7 MB)

Copyright (c) 2026 MarekCodex (Plexus Forge) — MIT License.
"""

from __future__ import annotations

import argparse
import hashlib
import os
import shutil
import subprocess
import sys
import urllib.request
from pathlib import Path

GMR_TFLITE_URL = (
    "https://huggingface.co/google/gmr-v4/resolve/"
    "d035e2875e132e7b82924862c5e05974b041364c/v4_0/tflite/gmr_head/model.tflite"
)
MAPPER_TFLITE_URL = (
    "https://huggingface.co/google/gnm-expression-mapper-v4/resolve/"
    "90363294a9c1d3cefc2e983c6ab9e75ae34d178f/v4_0/tflite/gnm_head_pca_to_openxr/model.tflite"
)


def default_out_dir() -> Path:
    local_app = os.environ.get("LOCALAPPDATA", ".")
    return Path(local_app) / "PlexusForge" / "Kestrel" / "models" / "gnm"


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        while True:
            chunk = f.read(1024 * 1024)
            if not chunk:
                break
            h.update(chunk)
    return h.hexdigest()


def download_file(url: str, dst: Path) -> Path:
    dst.parent.mkdir(parents=True, exist_ok=True)
    if dst.is_file() and dst.stat().st_size > 4096:
        print(f"Using cached {dst.name} ({dst.stat().st_size:,} bytes)")
        return dst
    tmp = dst.with_suffix(dst.suffix + ".tmp")
    print(f"Downloading {url} -> {dst.name}")

    def _progress(block_num: int, block_size: int, total_size: int) -> None:
        if total_size <= 0:
            return
        done = min(block_num * block_size, total_size)
        if block_num == 0 or done == total_size or block_num % 256 == 0:
            pct = 100.0 * done / total_size
            print(
                f"\r  {done / (1024 * 1024):.1f} / {total_size / (1024 * 1024):.1f} MB ({pct:.0f}%)",
                end="",
                flush=True,
            )

    urllib.request.urlretrieve(url, tmp, reporthook=_progress)
    print()
    tmp.replace(dst)
    print(f"Saved {dst.name} ({dst.stat().st_size:,} bytes)")
    return dst


def run_tf2onnx(
    tflite_path: Path,
    onnx_path: Path,
    opset: int,
    large_model: bool,
    subgraph_name: str | None = None,
) -> int:
    """Converts a TFLite model to ONNX in-process, supporting TFLite offset/size buffers."""
    import numpy as np  # type: ignore
    import tf2onnx.convert  # type: ignore
    import tf2onnx.tflite_utils as tu  # type: ignore
    from tf2onnx import utils as tf2onnx_utils  # type: ignore
    from tf2onnx.tflite import Buffer as TflBuffer  # type: ignore

    onnx_path.parent.mkdir(parents=True, exist_ok=True)
    print(
        f"Converting {tflite_path.name} -> {onnx_path.name} "
        f"(opset {opset}, large={large_model}, subgraph={subgraph_name or 'default'})..."
    )

    orig_data_is_none = TflBuffer.Buffer.DataIsNone
    orig_data_as_numpy = TflBuffer.Buffer.DataAsNumpy
    orig_get_subgraphs = tu.get_model_subgraphs

    def _patched_data_is_none(self):
        if orig_data_is_none(self):
            return not (self.Offset() > 0 and self.Size() > 0)
        return False

    def _patched_data_as_numpy(self):
        if not orig_data_is_none(self):
            return orig_data_as_numpy(self)
        off = int(self.Offset())
        sz = int(self.Size())
        if off > 0 and sz > 0:
            return np.frombuffer(self._tab.Bytes, dtype=np.uint8, count=sz, offset=off)
        return 0

    def _patched_get_subgraphs(model):
        graphs = orig_get_subgraphs(model)
        if subgraph_name:
            for g in graphs:
                if g.Name() and g.Name().decode("utf-8", errors="ignore") == subgraph_name:
                    return [g]
        return graphs

    def _tfl_gelu_handler(ctx, node, name=None, args=None):
        # Standard tanh-approximate GELU (matches Google gmr-v4 GeluOptions.approximate=True).
        # Also handles exact GELU via Erf if node attr 'approximate' is explicitly False.
        import math

        x = node.input[0]
        out = node.output[0]
        approx = bool(node.get_attr_value("approximate", 1))
        half = ctx.make_const(
            tf2onnx_utils.make_name("gelu_half"), np.array(0.5, dtype=np.float32)
        ).output[0]
        one = ctx.make_const(
            tf2onnx_utils.make_name("gelu_one"), np.array(1.0, dtype=np.float32)
        ).output[0]
        if approx:
            coeff = ctx.make_const(
                tf2onnx_utils.make_name("gelu_c"), np.array(0.044715, dtype=np.float32)
            ).output[0]
            s2p = ctx.make_const(
                tf2onnx_utils.make_name("gelu_s2p"),
                np.array(math.sqrt(2.0 / math.pi), dtype=np.float32),
            ).output[0]
            x2 = ctx.make_node("Mul", [x, x]).output[0]
            x3 = ctx.make_node("Mul", [x2, x]).output[0]
            cx3 = ctx.make_node("Mul", [x3, coeff]).output[0]
            inner = ctx.make_node("Add", [x, cx3]).output[0]
            scaled = ctx.make_node("Mul", [inner, s2p]).output[0]
            th = ctx.make_node("Tanh", [scaled]).output[0]
            op1 = ctx.make_node("Add", [th, one]).output[0]
        else:
            inv_s2 = ctx.make_const(
                tf2onnx_utils.make_name("gelu_is2"),
                np.array(1.0 / math.sqrt(2.0), dtype=np.float32),
            ).output[0]
            scaled = ctx.make_node("Mul", [x, inv_s2]).output[0]
            erf = ctx.make_node("Erf", [scaled]).output[0]
            op1 = ctx.make_node("Add", [erf, one]).output[0]
        hx = ctx.make_node("Mul", [x, half]).output[0]
        ctx.remove_node(node.name)
        ctx.make_node("Mul", [hx, op1], outputs=[out], name=node.name)

    def _tfl_relu_0_to_1_handler(ctx, node, name=None, args=None):
        x = node.input[0]
        out = node.output[0]
        c_min = ctx.make_const(
            tf2onnx_utils.make_name("relu01_min"), np.array(0.0, dtype=np.float32)
        ).output[0]
        c_max = ctx.make_const(
            tf2onnx_utils.make_name("relu01_max"), np.array(1.0, dtype=np.float32)
        ).output[0]
        ctx.remove_node(node.name)
        ctx.make_node("Clip", [x, c_min, c_max], outputs=[out], name=node.name)

    TflBuffer.Buffer.DataIsNone = _patched_data_is_none
    TflBuffer.Buffer.DataAsNumpy = _patched_data_as_numpy
    tu.get_model_subgraphs = _patched_get_subgraphs
    try:
        tf2onnx.convert.from_tflite(
            str(tflite_path),
            opset=opset,
            custom_op_handlers={
                "TFL_GELU": (_tfl_gelu_handler, []),
                "TFL_RELU_0_TO_1": (_tfl_relu_0_to_1_handler, []),
            },
            large_model=large_model,
            output_path=str(onnx_path),
        )
    finally:
        TflBuffer.Buffer.DataIsNone = orig_data_is_none
        TflBuffer.Buffer.DataAsNumpy = orig_data_as_numpy
        tu.get_model_subgraphs = orig_get_subgraphs
    return 0


def _shape_from_value_info(vi) -> list[int]:
    dims: list[int] = []
    if vi.type.HasField("tensor_type") and vi.type.tensor_type.HasField("shape"):
        for d in vi.type.tensor_type.shape.dim:
            dims.append(d.dim_value if d.dim_value > 0 else 1)
    return dims


def postprocess_gmr_onnx(raw_onnx_path: Path, final_onnx_path: Path) -> None:
    """Normalizes GMR v4 ONNX to 1 float32 [1,252,252,3] input in [0,1] + FP16 weights."""
    import numpy as np  # type: ignore
    import onnx  # type: ignore
    from onnx import TensorProto, helper, numpy_helper  # type: ignore

    print(f"Loading raw ONNX graph {raw_onnx_path.name} (external data enabled)...")
    model = onnx.load(str(raw_onnx_path), load_external_data=True)
    graph = model.graph

    init_names = {i.name for i in graph.initializer}
    real_inputs = [inp for inp in graph.input if inp.name not in init_names]
    print(
        "Raw inputs:",
        [(inp.name, inp.type.tensor_type.elem_type, _shape_from_value_info(inp)) for inp in real_inputs],
    )
    print(
        "Raw outputs:",
        [(out.name, out.type.tensor_type.elem_type, _shape_from_value_info(out)) for out in graph.output],
    )

    if not real_inputs:
        raise RuntimeError("No graph inputs found in raw GMR ONNX model.")

    # Select primary RGB image input ([1, 252, 252, 3]).
    img_idx = 0
    for idx, inp in enumerate(real_inputs):
        if _shape_from_value_info(inp) == [1, 252, 252, 3]:
            img_idx = idx
            break
    img_inp = real_inputs[img_idx]
    img_shape = _shape_from_value_info(img_inp)
    img_elem = img_inp.type.tensor_type.elem_type

    # Bind any secondary inputs (e.g., camera_to_image [1, 3, 3]) as constant initializers.
    for inp in real_inputs:
        if inp.name == img_inp.name:
            continue
        shape = _shape_from_value_info(inp)
        if shape == [1, 3, 3]:
            arr = np.array(
                [[[252.0, 0.0, 126.0], [0.0, 252.0, 126.0], [0.0, 0.0, 1.0]]],
                dtype=np.float32,
            )
            print(f"Binding secondary input '{inp.name}' {shape} to default pinhole intrinsics.")
        else:
            arr = np.zeros(shape if shape else [1], dtype=np.float32)
            print(f"Binding secondary input '{inp.name}' {shape} to zeros.")
        graph.initializer.append(numpy_helper.from_array(arr, name=inp.name))

    # Prepend float32 [0,1] -> [0,255] rounded wrapper if the upstream input is UINT8.
    prepend_nodes = []
    if img_elem == TensorProto.UINT8:
        orig_name = img_inp.name
        new_in_name = "color_image_f32"
        img_inp.name = new_in_name
        img_inp.type.tensor_type.elem_type = TensorProto.FLOAT

        scale_name = "__kestrel_rgb_scale_255"
        min_name = "__kestrel_rgb_min_0"
        max_name = "__kestrel_rgb_max_255"
        graph.initializer.append(
            numpy_helper.from_array(np.array(255.0, dtype=np.float32), name=scale_name)
        )
        graph.initializer.append(
            numpy_helper.from_array(np.array(0.0, dtype=np.float32), name=min_name)
        )
        graph.initializer.append(
            numpy_helper.from_array(np.array(255.0, dtype=np.float32), name=max_name)
        )

        mul_out = "__kestrel_rgb_scaled"
        clip_out = "__kestrel_rgb_clipped"
        round_out = "__kestrel_rgb_rounded"
        prepend_nodes.extend(
            [
                helper.make_node("Mul", [new_in_name, scale_name], [mul_out], name="kestrel_mul255"),
                helper.make_node(
                    "Clip", [mul_out, min_name, max_name], [clip_out], name="kestrel_clip255"
                ),
                helper.make_node("Round", [clip_out], [round_out], name="kestrel_round255"),
            ]
        )

        consumers = [n for n in graph.node if orig_name in n.input]
        all_cast_to_float = bool(consumers) and all(
            n.op_type == "Cast"
            and any(a.name == "to" and a.i == TensorProto.FLOAT for a in n.attribute)
            for n in consumers
        )
        if all_cast_to_float:
            print(
                f"Bypassing {len(consumers)} UINT8->FLOAT Cast consumer(s) directly in float32."
            )
            for n in consumers:
                n.op_type = "Identity"
                del n.attribute[:]
                del n.input[:]
                n.input.append(round_out)
        else:
            print(f"Adding Cast(to=UINT8) before {len(consumers)} consumer(s) of '{orig_name}'.")
            prepend_nodes.append(
                helper.make_node(
                    "Cast",
                    [round_out],
                    [orig_name],
                    name="kestrel_cast_u8",
                    to=TensorProto.UINT8,
                )
            )
    else:
        print(f"Primary input '{img_inp.name}' is already elem_type={img_elem} shape={img_shape}.")

    # Keep only the updated primary image input in graph.input (must happen after rename).
    del graph.input[:]
    graph.input.append(img_inp)

    # Weight-only FP16 compression: halve file size while keeping ViT-L activations in FP32.
    fp16_cast_nodes = []
    compressed_count = 0
    saved_bytes = 0
    new_inits = []
    for init in graph.initializer:
        if init.data_type == TensorProto.FLOAT:
            arr = numpy_helper.to_array(init)
            if arr.size >= 1024 and np.all(np.isfinite(arr)):
                max_abs = float(np.max(np.abs(arr))) if arr.size else 0.0
                if max_abs <= 65000.0:
                    fp16_name = init.name + "__fp16"
                    arr16 = arr.astype(np.float16)
                    new_inits.append(numpy_helper.from_array(arr16, name=fp16_name))
                    fp16_cast_nodes.append(
                        helper.make_node(
                            "Cast",
                            [fp16_name],
                            [init.name],
                            name=f"__kestrel_dequant_{compressed_count}",
                            to=TensorProto.FLOAT,
                        )
                    )
                    compressed_count += 1
                    saved_bytes += arr.size * 2
                    continue
        new_inits.append(init)

    del graph.initializer[:]
    graph.initializer.extend(new_inits)

    # Place dequantize Cast nodes and RGB wrapper nodes at the front of the graph.
    existing_nodes = list(graph.node)
    del graph.node[:]
    graph.node.extend(fp16_cast_nodes)
    graph.node.extend(prepend_nodes)
    graph.node.extend(existing_nodes)

    print(
        f"Compressed {compressed_count} FP32 weight tensor(s) to FP16 "
        f"(saved {saved_bytes / (1024 * 1024):.1f} MiB)."
    )

    tmp_final = final_onnx_path.with_suffix(".onnx.tmp")
    if tmp_final.exists():
        tmp_final.unlink()
    onnx.save_model(model, str(tmp_final), save_as_external_data=False)
    tmp_final.replace(final_onnx_path)
    print(f"Saved self-contained {final_onnx_path.name} ({final_onnx_path.stat().st_size:,} bytes)")


def verify_models(
    gmr_tflite: Path | None,
    mapper_tflite: Path | None,
    gmr_onnx: Path,
    mapper_onnx: Path,
) -> int:
    import numpy as np  # type: ignore
    import onnxruntime as ort  # type: ignore

    rng = np.random.default_rng(42)
    test_u8 = rng.integers(0, 256, size=(1, 252, 252, 3), dtype=np.uint8)
    test_f32 = test_u8.astype(np.float32) / 255.0

    # ONNX Runtime checks
    gmr_sess = ort.InferenceSession(str(gmr_onnx), providers=["CPUExecutionProvider"])
    gmr_in = gmr_sess.get_inputs()[0]
    gmr_outs = gmr_sess.run(None, {gmr_in.name: test_f32})
    gmr_out_meta = gmr_sess.get_outputs()
    expr_idx = next(
        (i for i, o in enumerate(gmr_outs) if int(np.prod(o.shape)) == 383),
        0,
    )
    onnx_expr = gmr_outs[expr_idx].astype(np.float32)
    print(f"GMR ONNX input: {gmr_in.name} {gmr_in.shape} {gmr_in.type}")
    for meta, arr in zip(gmr_out_meta, gmr_outs):
        if not np.all(np.isfinite(arr)):
            print(f"ERROR: NaN/Inf in GMR ONNX output {meta.name}", file=sys.stderr)
            return 1
        print(
            f"  output {meta.name}: shape={tuple(arr.shape)} "
            f"min={float(arr.min()):.4f} max={float(arr.max()):.4f}"
        )

    map_sess = ort.InferenceSession(str(mapper_onnx), providers=["CPUExecutionProvider"])
    map_in = map_sess.get_inputs()[0]
    onnx_ox = map_sess.run(None, {map_in.name: onnx_expr.reshape(1, 383)})[0].astype(np.float32)
    if not np.all(np.isfinite(onnx_ox)):
        print("ERROR: NaN/Inf in Mapper ONNX output", file=sys.stderr)
        return 1
    print(
        f"Mapper ONNX: {map_in.name} {map_in.shape} -> {tuple(onnx_ox.shape)} "
        f"min={float(onnx_ox.min()):.4f} max={float(onnx_ox.max()):.4f}"
    )

    # Compare numerically against official Google TFLite interpreters when available.
    if gmr_tflite and gmr_tflite.is_file() and mapper_tflite and mapper_tflite.is_file():
        import tensorflow as tf  # type: ignore

        print("Running numerical parity check against Google TFLite...")
        gmr_interp = tf.lite.Interpreter(model_path=str(gmr_tflite))
        sig_runner = gmr_interp.get_signature_runner("inference")
        tf_res = sig_runner(color_image=test_u8)
        tf_expr = tf_res["expression.coefficients"].astype(np.float32).reshape(-1)
        ox_expr_flat = onnx_expr.reshape(-1)
        dot = float(np.dot(tf_expr, ox_expr_flat))
        denom = float(np.linalg.norm(tf_expr) * np.linalg.norm(ox_expr_flat)) + 1e-12
        cos_sim = dot / denom
        expr_max_diff = float(np.max(np.abs(tf_expr - ox_expr_flat)))
        print(f"  Expression[383] cosine_sim={cos_sim:.6f}, max_abs_diff={expr_max_diff:.6f}")

        map_interp = tf.lite.Interpreter(model_path=str(mapper_tflite))
        map_interp.allocate_tensors()
        mi = map_interp.get_input_details()[0]
        mo = map_interp.get_output_details()[0]
        map_interp.set_tensor(mi["index"], tf_expr.reshape(1, 383))
        map_interp.invoke()
        tf_ox = map_interp.get_tensor(mo["index"]).astype(np.float32).reshape(-1)
        ox_flat = onnx_ox.reshape(-1)
        ox_max_diff = float(np.max(np.abs(tf_ox - ox_flat)))
        print(f"  OpenXR[68] max_abs_diff={ox_max_diff:.6f}")

        if cos_sim <= 0.999:
            print(f"ERROR: Expression cosine similarity too low ({cos_sim:.6f})", file=sys.stderr)
            return 1
        if ox_max_diff >= 0.01:
            print(f"ERROR: OpenXR max abs diff too high ({ox_max_diff:.6f})", file=sys.stderr)
            return 1

    print("=== VERIFIED ARTIFACTS ===")
    for p in (gmr_onnx, mapper_onnx):
        print(f"  {p.name}: size={p.stat().st_size} sha256={sha256_file(p)}")
    return 0


def run_export(args: argparse.Namespace) -> int:
    try:
        import onnx  # type: ignore  # noqa: F401
        import tf2onnx  # type: ignore  # noqa: F401
    except ImportError as exc:
        print(
            f"Missing offline conversion dependency ({exc}).\n"
            "Use a Python 3.12 venv:\n"
            '  pip install tensorflow-cpu tf2onnx "onnx>=1.16,<1.18" onnxruntime "numpy<2" "protobuf>=3.20.3,<5"',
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

    gmr_onnx = out_dir / "gmr_v4.onnx"
    mapper_onnx = out_dir / "gnm_openxr_mapper_v4.onnx"

    if gmr_tflite:
        if not gmr_tflite.is_file():
            print(f"GMR TFLite file not found: {gmr_tflite}", file=sys.stderr)
            return 1
        tmp_dir = out_dir / "_gmr_raw_tmp"
        if tmp_dir.exists():
            shutil.rmtree(tmp_dir)
        tmp_dir.mkdir(parents=True, exist_ok=True)
        try:
            raw_onnx = tmp_dir / "gmr_raw.onnx"
            # gmr_head_v4.tflite is ~1.87 GB (< 2 GiB protobuf limit) and uses TFLite
            # offset/size appended buffers plus two subgraphs; select 'inference' directly.
            rc = run_tf2onnx(
                gmr_tflite,
                raw_onnx,
                args.opset,
                large_model=False,
                subgraph_name="inference",
            )
            if rc != 0:
                return rc
            postprocess_gmr_onnx(raw_onnx, gmr_onnx)
        finally:
            if tmp_dir.exists():
                shutil.rmtree(tmp_dir, ignore_errors=True)

    if mapper_tflite:
        if not mapper_tflite.is_file():
            print(f"Mapper TFLite file not found: {mapper_tflite}", file=sys.stderr)
            return 1
        rc = run_tf2onnx(mapper_tflite, mapper_onnx, args.opset, large_model=False)
        if rc != 0:
            return rc
        print(f"Exported {mapper_onnx.name} ({mapper_onnx.stat().st_size:,} bytes)")

    if args.verify and gmr_onnx.is_file() and mapper_onnx.is_file():
        return verify_models(gmr_tflite, mapper_tflite, gmr_onnx, mapper_onnx)

    return 0


def main() -> int:
    parser = argparse.ArgumentParser(
        description="Convert official Google GNM v4 (Apache-2.0) TFLite models to Kestrel ONNX."
    )
    parser.add_argument(
        "--download",
        action="store_true",
        help="Download official TFLite files from pinned Hugging Face commits (gmr-v4 is ~1.87 GB).",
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
        "--verify",
        action="store_true",
        help="Run numerical parity check vs TFLite and print SHA-256 digests.",
    )
    args = parser.parse_args()
    return run_export(args)


if __name__ == "__main__":
    raise SystemExit(main())
