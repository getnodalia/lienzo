#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Open Lienzo's PSD/PSB output with independent readers and compare.

Usage:
  LIENZO_PSD_DUMP_DIR=/tmp/psd cargo test -p lienzo-io --test it psd_external_dump -- --ignored   # writes the files
  python3 scripts/psd-cross-check.py /tmp/psd

Needs `pip install psd-tools pillow numpy`; ImageMagick (`convert`) is used when installed.
For every `<name>.psd|psb` it checks that psd-tools and ImageMagick open the file, that the
merged image they read equals the flatten Lienzo wrote next to it (`<name>.rgba8`), and prints
what psd-tools reports for each layer. Exits 1 when a file does not open or the merged image
differs by more than TOLERANCE levels.
"""
import shutil
import subprocess
import sys
from pathlib import Path

import numpy as np
from PIL import Image
from psd_tools import PSDImage

TOLERANCE = 3  # 8-bit levels; CMYK/Lab merged images are informational: each reader converts them its own way


def ours(path: Path, w: int, h: int):
    raw = (path.with_suffix(".rgba8")).read_bytes()
    return np.frombuffer(raw, dtype=np.uint8).reshape(h, w, 4).astype(int)


def informational(path: Path) -> bool:
    """CMYK and Lab merged images are converted by each reader in its own way (no ICC profile,
    and psd-tools does not convert Lab at all), so their differences are shown, not counted."""
    return path.name.startswith(("cmyk", "lab"))


def compare(a, b):
    # Premultiplied-free comparison where either is visible.
    mask = (a[..., 3] > 0) | (b[..., 3] > 0)
    if not mask.any():
        return 0, 0.0
    d = np.abs(a - b)[mask]
    return int(d.max()), float(d.mean())


def walk(layers, depth=0):
    for layer in layers:
        yield depth, layer
        if layer.is_group():
            yield from walk(layer, depth + 1)


def main(directory: Path) -> int:
    failures = 0
    for path in sorted(directory.glob("*.ps[db]")):
        try:
            psd = PSDImage.open(path)
        except Exception as e:  # noqa: BLE001 - report any reader failure
            print(f"FAIL {path.name}: psd-tools cannot open: {e!r}")
            failures += 1
            continue
        w, h = psd.width, psd.height
        layers = list(walk(psd))
        print(f"{path.name}: {w}x{h} {psd.color_mode} depth {psd.depth} v{psd.version}, {len(layers)} layers")
        for depth, layer in layers:
            kind = "group" if layer.is_group() else layer.kind
            print(f"    {'  ' * depth}{layer.name!r} {kind} {layer.blend_mode.name} op={layer.opacity} vis={layer.visible} bbox={layer.bbox} clip={layer.clipping_layer} mask={layer.mask is not None}")
        ref = ours(path, w, h)
        try:
            merged = psd.topil(apply_icc=False)
        except Exception as e:  # noqa: BLE001
            print(f"  FAIL psd-tools merged image: {e!r}")
            failures += 1
            continue
        if merged is not None:
            got = np.asarray(merged.convert("RGBA")).astype(int)
            mx, mean = compare(ref, got)
            status = "ok" if mx <= TOLERANCE else ("info" if informational(path) else "DIFF")
            print(f"  psd-tools merged vs ours: max {mx} mean {mean:.2f} {status}")
            failures += status == "DIFF"
        convert = shutil.which("convert") or shutil.which("magick")
        if convert and path.suffix == ".psd":
            out = directory / f"{path.stem}.im.png"
            r = subprocess.run([convert, f"{path}[0]", "-depth", "8", str(out)], capture_output=True, text=True)
            if r.returncode != 0 or not out.exists():
                print(f"  FAIL ImageMagick: {r.stderr.strip()[:200]}")
                failures += 1
            else:
                got = np.asarray(Image.open(out).convert("RGBA")).astype(int)
                mx, mean = compare(ref, got)
                status = "ok" if mx <= TOLERANCE else ("info" if informational(path) else "DIFF")
                print(f"  ImageMagick vs ours: max {mx} mean {mean:.2f} {status}")
                failures += status == "DIFF"
    print(f"{failures} failure(s)")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main(Path(sys.argv[1]).resolve()))
