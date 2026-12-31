#!/usr/bin/env -S uv run --script --locked --quiet
# /// script
# requires-python = ">=3.10,<3.13"
# dependencies = ["kokoro==0.9.4", "safetensors", "torch"]
# [tool.uv]
# exclude-newer = "7 days"
# # docopt, under kokoro, has no wheel: what builds it is pinned to an exact version.
# build-constraint-dependencies = [
#     "setuptools==84.2.1",
# ]
# ///
"""PyTorch reference outputs for crates/tts/tests/reference.rs.

    scripts/kokoro_reference.py FIXTURES

FIXTURES holds the pinned kokoro-v1_0.pth and af_heart.pt (speak.lock.json) and reference.txt, one line of Kokoro
phonemes. Writes FIXTURES/reference.safetensors: the style vector, phoneme durations and audio of hexgrad/kokoro,
with the vocoder's random noise replaced by the fixed pattern of `Noise::pattern()` so Rust can match it.
"""
import sys
from pathlib import Path

import torch
from kokoro.model import KModel
from safetensors.torch import save_file

# The pattern Noise::pattern() draws, and no random initial phase.
torch.randn_like = lambda x, *a, **k: torch.sin(
    torch.arange(x.numel(), dtype=torch.float64) * 1.618
).float().reshape(x.shape)
torch.rand = lambda *a, **k: torch.zeros(*a, **{n: v for n, v in k.items() if n in ("device", "dtype")})

fixtures = Path(sys.argv[1])
model = KModel(repo_id="hexgrad/Kokoro-82M", model=str(fixtures / "kokoro-v1_0.pth")).eval()
phonemes = (fixtures / "reference.txt").read_text().rstrip("\n")
style = torch.load(fixtures / "af_heart.pt", weights_only=True)[len(phonemes) - 1]
ids = [i for i in map(model.vocab.get, phonemes) if i is not None]
with torch.no_grad():
    audio, durations = model.forward_with_tokens(torch.LongTensor([[0, *ids, 0]]), style, 1.0)
save_file(
    {
        "ref_s": style.float().contiguous(),
        "dur": durations.float().reshape(-1).contiguous(),
        "audio": audio.float().contiguous(),
    },
    str(fixtures / "reference.safetensors"),
)
print(f"{len(ids)} phonemes, {audio.numel()} samples")
