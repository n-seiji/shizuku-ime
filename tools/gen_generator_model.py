#!/usr/bin/env -S uv run --script
# /// script
# requires-python = "==3.12.*"
# dependencies = ["huggingface_hub", "numpy"]
#
# [tool.uv]
# exclude-newer = "7 days"
# ///
"""Build resources/generator/ (not in git): zenz-v3.2-xsmall as q8_0, read by src/judge/generate.rs.

Source: https://huggingface.co/Miwa-Keita/zenz-v3.2-xsmall (CC BY-SA 4.0), pinned to REVISION.
Same gguf layout as tools/gen_judge_model.py. `--from DIR` converts a local copy instead of downloading.
"""

import argparse
import json
import shutil
import struct
from pathlib import Path

import numpy as np
from gen_judge_model import BLOCK, GGML_F32, GGML_Q8_0, write_gguf

REPO = "Miwa-Keita/zenz-v3.2-xsmall"
REVISION = "a5985b590c984e71d7d6088551aaec557508d4d2"


def quantize(x: np.ndarray) -> bytes:
    """q8_0 that divides by the stored f16 scale and rounds half to even, as in the experiment that chose this model."""
    x = x.astype(np.float32).reshape(-1, BLOCK)
    d = (np.abs(x).max(axis=1) / 127).astype("<f2")
    q = np.rint(x / np.where(d == 0, 1, d.astype(np.float32))[:, None]).clip(-127, 127).astype(np.int8)
    out = np.empty((x.shape[0], BLOCK + 2), dtype=np.uint8)
    out[:, :2] = d.view(np.uint8).reshape(-1, 2)
    out[:, 2:] = q.view(np.uint8)
    return out.tobytes()


def read_bf16(path: Path) -> dict[str, np.ndarray]:
    data = path.read_bytes()
    (n,) = struct.unpack_from("<Q", data)
    header = json.loads(data[8 : 8 + n])
    out = {}
    for name, t in header.items():
        if name == "__metadata__":
            continue
        if t["dtype"] != "BF16":
            raise SystemExit(f"{name}: unexpected dtype {t['dtype']}")
        a, b = t["data_offsets"]
        half = np.frombuffer(data[8 + n + a : 8 + n + b], dtype="<u2").astype(np.uint32)
        out[name] = (half << 16).view(np.float32).reshape(t["shape"])
    return out


def main() -> None:
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--from", dest="src", type=Path)
    p.add_argument("--out", type=Path, default=Path(__file__).resolve().parents[1] / "resources/generator")
    args = p.parse_args()
    if args.src is None:
        from huggingface_hub import snapshot_download

        args.src = Path(snapshot_download(REPO, revision=REVISION, allow_patterns=["model.safetensors", "vocab.json", "merges.txt"]))
    args.out.mkdir(parents=True, exist_ok=True)
    tensors = []
    for name, w in sorted(read_bf16(args.src / "model.safetensors").items()):
        if w.ndim == 2 and name != "transformer.wpe.weight":
            w = w if name == "transformer.wte.weight" else np.ascontiguousarray(w.T)
            if w.shape[1] % BLOCK:
                raise SystemExit(f"{name}: {w.shape[1]} columns")
            tensors.append((name, w.shape, GGML_Q8_0, quantize(w)))
        else:
            tensors.append((name, w.shape, GGML_F32, np.ascontiguousarray(w).tobytes()))
    write_gguf(args.out / "model_q8_0.gguf", tensors)
    for f in ("vocab.json", "merges.txt"):
        shutil.copyfile(args.src / f, args.out / f)


if __name__ == "__main__":
    main()
