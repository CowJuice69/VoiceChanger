#!/usr/bin/env python3
"""Convert an RVC v2 voice checkpoint (.pth) to an ONNX generator for VoiceChanger.

Used by VoiceChanger's optional converter pack (downloaded on demand). The
output is one ONNX file with dynamic length (opset 16):

    inputs : phone [1, T, 768] f32, phone_lengths [1] i64, pitch [1, T] i64,
             pitchf [1, T] f32, ds [1] i64, rnd [1, 192, T] f32
    output : audio [1, 1, T * hop] f32

plus a small JSON file with the metadata VoiceChanger needs to write rvc.json
(sample_rate, hop_length, ...).

Only RVC v2 models *with f0* (40 kHz or 48 kHz) are supported, which is what
the VoiceChanger pipeline uses. The network definitions (infer/lib/infer_pack)
come from RVC-Project/Retrieval-based-Voice-Conversion-WebUI (branch
20240404, MIT — see RVC_LICENSE.txt).
"""
import argparse
import json
import os
import pickle
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)


def fail(message: str):
    print("ERROR: " + message, file=sys.stderr, flush=True)
    sys.exit(1)


# RVC WebUI stores "40k"/"48k"; real Applio checkpoints store 40000/48000
# (as an int or a string).
SAMPLE_RATE_TAGS = {
    "40k": 40000,
    "48k": 48000,
    "40000": 40000,
    "48000": 48000,
}
SUPPORTED_SAMPLE_RATES = (40000, 48000)


def parse_sample_rate(value) -> int:
    """Return 40000 or 48000 for a checkpoint sample-rate value, or raise ValueError.

    Accepts "40k", "48k", 40000, 48000 and "40000"/"48000" (tags are
    case-insensitive and surrounding whitespace is ignored). Booleans, other
    rates and other types are rejected with a clear message.
    """
    if isinstance(value, bool):
        raise ValueError(
            "unsupported sample rate %r (expected 40k, 48k, 40000 or 48000)" % (value,)
        )
    if isinstance(value, int):
        if value in SUPPORTED_SAMPLE_RATES:
            return value
        raise ValueError(
            "unsupported sample rate %d Hz — VoiceChanger supports RVC v2 40 kHz and 48 kHz models"
            % value
        )
    if isinstance(value, str):
        tag = value.strip().lower()
        if tag in SAMPLE_RATE_TAGS:
            return SAMPLE_RATE_TAGS[tag]
        raise ValueError(
            "unsupported sample rate tag '%s' (expected 40k, 48k, 40000 or 48000)" % value
        )
    raise ValueError(
        "unsupported sample rate %r (expected 40k, 48k, 40000 or 48000)" % (value,)
    )


def resolve_sample_rate(config_value, sr_value=None) -> int:
    """Parse the config sample rate and, when present, check it against 'sr'."""
    rate = parse_sample_rate(config_value)
    if sr_value is not None:
        sr_rate = parse_sample_rate(sr_value)
        if sr_rate != rate:
            raise ValueError(
                "checkpoint sample rate mismatch ('sr'=%s but config says %d Hz)"
                % (sr_value, rate)
            )
    return rate


def main():
    parser = argparse.ArgumentParser(description="RVC v2 .pth -> ONNX generator")
    parser.add_argument("--input", required=True, help="RVC v2 .pth checkpoint")
    parser.add_argument("--output", required=True, help="ONNX file to write")
    parser.add_argument("--meta", default="", help="optional JSON metadata output")
    args = parser.parse_args()

    if not os.path.isfile(args.input):
        fail("input file not found: " + args.input)

    try:
        import torch
    except Exception as exc:  # pragma: no cover - broken pack
        fail("PyTorch could not be loaded from the converter pack: %s" % exc)

    # The RVC sources annotate pure helpers with @torch.jit.script. Recent
    # PyTorch builds no longer ship that decorator; a no-op is fine for eager
    # tracing / ONNX export.
    if not hasattr(torch.jit, "script"):
        def _no_script(obj=None, *a, **kw):
            if obj is None:
                return lambda fn: fn
            return obj

        torch.jit.script = _no_script

    try:
        from infer.lib.infer_pack.models_onnx import SynthesizerTrnMsNSFsidM
    except Exception as exc:
        fail("RVC exporter modules could not be loaded: %s" % exc)

    print("Loading checkpoint...", flush=True)
    # A checkpoint is a pickle: with weights_only=False a malicious file runs
    # arbitrary code. RVC / Applio voices only hold tensors and plain values,
    # which the restricted unpickler accepts. Never fall back to False here.
    try:
        ckpt = torch.load(args.input, map_location="cpu", weights_only=True)
    except pickle.UnpicklingError:
        fail(
            "this file was refused for safety: it is damaged or contains Python "
            "objects other than model weights, which could run code on this PC"
        )
    except Exception as exc:
        fail("could not read the checkpoint (is it an RVC .pth model?): %s" % exc)

    if not isinstance(ckpt, dict) or "weight" not in ckpt or "config" not in ckpt:
        fail("this file is not an RVC checkpoint (missing 'weight' or 'config')")

    version = str(ckpt.get("version", "v1"))
    if version != "v2":
        fail(
            "unsupported RVC version '%s' — VoiceChanger only works with RVC v2 models"
            % version
        )
    if not int(ckpt.get("f0", 0) or 0):
        fail(
            "this model has no pitch input (f0 / 'nono') — VoiceChanger only supports "
            "RVC v2 models with f0"
        )

    try:
        config = list(ckpt["config"])
        weight = ckpt["weight"]
        config[-3] = int(weight["emb_g.weight"].shape[0])
        config_rate = config[-1]
        sr_tag = ckpt.get("sr")
    except Exception as exc:
        fail("unexpected checkpoint layout (config/weight): %s" % exc)

    try:
        rate = resolve_sample_rate(config_rate, sr_tag)
    except ValueError as exc:
        fail(str(exc))
    config[-1] = rate
    speakers = int(weight["emb_g.weight"].shape[0])
    hop = rate // 100
    print(
        "RVC %s, f0, %d Hz (hop %d), %d speaker(s)" % (version, rate, hop, speakers),
        flush=True,
    )

    try:
        net = SynthesizerTrnMsNSFsidM(*config, is_half=False, version=version)
        missing, unexpected = net.load_state_dict(weight, strict=False)
    except Exception as exc:
        fail("the network could not be built from this checkpoint: %s" % exc)

    missing_real = [k for k in missing if not k.startswith("enc_q.")]
    if missing_real:
        fail(
            "checkpoint is missing generator weights (%s%s) — this model layout is not supported"
            % (", ".join(missing_real[:4]), "..." if len(missing_real) > 4 else "")
        )
    if unexpected:
        print(
            "Ignoring %d extra checkpoint tensors (e.g. %s)"
            % (len(unexpected), ", ".join(unexpected[:3])),
            flush=True,
        )

    for module in net.modules():
        if hasattr(module, "remove_weight_norm"):
            try:
                module.remove_weight_norm()
            except Exception:
                pass
    net.eval()

    T = 200
    vec_channels = 768  # RVC v2 (ContentVec)
    example = (
        torch.rand(1, T, vec_channels),
        torch.tensor([T]).long(),
        torch.randint(size=(1, T), low=5, high=255),
        torch.rand(1, T) * 300.0,
        torch.LongTensor([0]),
        torch.rand(1, 192, T),
    )

    out_path = os.path.abspath(args.output)
    os.makedirs(os.path.dirname(out_path), exist_ok=True)
    part_path = out_path + ".part"
    print("Exporting ONNX (opset 16)...", flush=True)
    t0 = time.time()
    kwargs = dict(
        dynamic_axes={"phone": [1], "pitch": [1], "pitchf": [1], "rnd": [2]},
        do_constant_folding=False,
        opset_version=16,
        verbose=False,
        input_names=["phone", "phone_lengths", "pitch", "pitchf", "ds", "rnd"],
        output_names=["audio"],
    )
    try:
        try:
            torch.onnx.export(net, example, part_path, dynamo=False, **kwargs)
        except TypeError:
            torch.onnx.export(net, example, part_path, **kwargs)
        with torch.no_grad():
            # One forward pass through ONNX Runtime is not needed here (the app
            # verifies the file), but a quick structural check with onnx is.
            import onnx

            model = onnx.load(part_path)
            onnx.checker.check_model(model)
    except SystemExit:
        raise
    except Exception as exc:
        try:
            if os.path.exists(part_path):
                os.remove(part_path)
        except OSError:
            pass
        fail("ONNX export failed: %s" % exc)

    try:
        os.replace(part_path, out_path)
    except OSError as exc:
        fail("could not write %s: %s" % (out_path, exc))

    size = os.path.getsize(out_path)
    print("Exported %s (%d bytes) in %.1f s" % (out_path, size, time.time() - t0), flush=True)

    if args.meta:
        meta = {
            "version": version,
            "f0": True,
            "sample_rate": rate,
            "hop_length": hop,
            "speakers": speakers,
            "onnx_bytes": size,
        }
        try:
            with open(args.meta, "w", encoding="utf-8") as handle:
                json.dump(meta, handle, indent=2)
        except OSError as exc:
            fail("could not write metadata %s: %s" % (args.meta, exc))

    print("DONE", flush=True)


if __name__ == "__main__":
    main()
