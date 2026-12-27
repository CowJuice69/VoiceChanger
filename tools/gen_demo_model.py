"""Generates the tiny built-in demo ONNX model used by the VoiceChanger neural path.

The model is intentionally tiny and deterministic: it maps one audio frame of
480 samples to another 480-sample frame through an 8-neuron tanh hidden layer
(full-frame mixing + residual). It is NOT a voice-conversion model; it only
exists so the streaming neural engine, ring buffers and fallback logic can be
exercised end-to-end in tests and in the app.

Usage:
    py tools/gen_demo_model.py
"""

from pathlib import Path

import numpy as np
import onnx
from onnx import TensorProto, helper, numpy_helper

FRAME = 480
HIDDEN = 8
OUT = Path(__file__).resolve().parent.parent / "crates" / "vc-neural" / "assets" / "demo" / "model.onnx"


def main() -> None:
    rng = np.random.RandomState(42)
    w1 = (rng.randn(FRAME, HIDDEN) * 0.25).astype(np.float32)
    b1 = (rng.randn(HIDDEN) * 0.05).astype(np.float32)
    w2 = (rng.randn(HIDDEN, FRAME) * 0.15 / np.sqrt(HIDDEN)).astype(np.float32)
    dry_scale = np.array([[0.65]], dtype=np.float32)
    wet_scale = np.array([[0.35]], dtype=np.float32)

    initializers = [
        numpy_helper.from_array(w1, "W1"),
        numpy_helper.from_array(b1, "b1"),
        numpy_helper.from_array(w2, "W2"),
        numpy_helper.from_array(dry_scale, "dry_scale"),
        numpy_helper.from_array(wet_scale, "wet_scale"),
    ]
    nodes = [
        helper.make_node("MatMul", ["audio", "W1"], ["h0"]),
        helper.make_node("Add", ["h0", "b1"], ["h1"]),
        helper.make_node("Tanh", ["h1"], ["h"]),
        helper.make_node("MatMul", ["h", "W2"], ["mixed"]),
        helper.make_node("Mul", ["audio", "dry_scale"], ["dry"]),
        helper.make_node("Mul", ["mixed", "wet_scale"], ["wet"]),
        helper.make_node("Add", ["dry", "wet"], ["audio_out"]),
    ]
    graph = helper.make_graph(
        nodes,
        "vc_demo_neural_filter",
        [helper.make_tensor_value_info("audio", TensorProto.FLOAT, [1, FRAME])],
        [helper.make_tensor_value_info("audio_out", TensorProto.FLOAT, [1, FRAME])],
        initializers,
    )
    model = helper.make_model(graph, opset_imports=[helper.make_opsetid("", 13)])
    model.ir_version = 8
    onnx.checker.check_model(model)

    OUT.parent.mkdir(parents=True, exist_ok=True)
    onnx.save(model, OUT)
    print(f"wrote {OUT} ({OUT.stat().st_size} bytes)")


if __name__ == "__main__":
    main()
