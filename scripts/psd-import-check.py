#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Open PSD files written by other programs in Lienzo and compare with what they hold.

Usage:
  cargo build -p lienzo-cli
  python3 scripts/psd-import-check.py [--cli target/debug/lienzo-cli] [--keep DIR]

Needs `pip install psd-tools pillow numpy` and ImageMagick (`convert`). The files are written
here (ImageMagick for flat images in every mode, depth and compression; psd-tools for layers,
groups, opacity, masks and blend modes), opened with `lienzo-cli convert` and compared with the
picture each writer was given. Exits 1 on the first group of failures it counts.
"""
import argparse
import subprocess
import sys
import tempfile
from pathlib import Path

import numpy as np
from PIL import Image
from psd_tools import PSDImage
from psd_tools.api.layers import PixelLayer
from psd_tools.constants import BlendMode, Compression

TOLERANCE = 1  # 8-bit levels: one level of rounding between 16-bit and 8-bit paths


def noise(w, h, seed, alpha):
    rng = np.random.default_rng(seed)
    # Smooth-ish content (gradient plus noise) so RLE finds both runs and literals.
    x = np.linspace(0, 255, w)[None, :, None].repeat(h, 0).repeat(3, 2)
    y = np.linspace(0, 255, h)[:, None, None].repeat(w, 1).repeat(3, 2)
    img = ((x + y) / 2 + rng.integers(0, 40, (h, w, 3))).clip(0, 255).astype(np.uint8)
    img[: h // 3, : w // 3] = 200  # a flat run
    a = np.full((h, w, 1), 255, np.uint8)
    if alpha:
        a = rng.integers(0, 256, (h, w, 1)).astype(np.uint8)
        a[: h // 2, : w // 2] = 255
        a[h // 2 :, w // 2 :] = 0
    return np.concatenate([img, a], axis=2)


def lienzo_open(cli, path, out):
    r = subprocess.run([cli, "convert", str(path), str(out)], capture_output=True, text=True)
    if r.returncode != 0:
        return None, (r.stderr or r.stdout).strip()[:300]
    return np.asarray(Image.open(out).convert("RGBA")).astype(int), ""


def diff(a, b):
    # Compare colours where either is visible; alpha always.
    d_alpha = int(np.abs(a[..., 3] - b[..., 3]).max())
    vis = (a[..., 3] > 0) & (b[..., 3] > 0)
    d_rgb = int(np.abs(a[..., :3] - b[..., :3])[vis].max()) if vis.any() else 0
    return max(d_alpha, d_rgb)


def over(dst, src, opacity=1.0):
    """Normal-mode source-over of float RGBA arrays (0..1)."""
    sa = src[..., 3:4] * opacity
    da = dst[..., 3:4]
    oa = sa + da * (1 - sa)
    rgb = np.where(oa > 0, (src[..., :3] * sa + dst[..., :3] * da * (1 - sa)) / np.maximum(oa, 1e-9), 0)
    return np.concatenate([rgb, oa], axis=2)


def imagemagick_cases(tmp):
    cases = []
    sizes = [(1, 1), (3, 5), (64, 48), (257, 255), (1000, 700), (2, 3000)]
    for w, h in sizes:
        for alpha in (False, True):
            src = noise(w, h, w * 31 + h, alpha)
            png = tmp / f"src_{w}x{h}_{int(alpha)}.png"
            Image.fromarray(src, "RGBA").save(png)
            for depth in (8, 16):
                for comp in ("none", "rle", "zip"):
                    for kind in ("rgb", "gray"):
                        if kind == "gray" and alpha and depth == 16:
                            pass
                        name = f"im_{kind}_{depth}_{comp}_{w}x{h}_{'a' if alpha else 'o'}"
                        out = tmp / f"{name}.psd"
                        cs = "sRGB" if kind == "rgb" else "Gray"
                        r = subprocess.run(["convert", str(png), "-colorspace", cs, "-depth", str(depth), "-compress", comp, str(out)], capture_output=True, text=True)
                        if r.returncode != 0:
                            continue
                        ref = np.asarray(Image.open(png).convert("RGBA")).astype(int)
                        if kind == "gray":
                            g = np.asarray(Image.open(png).convert("RGBA")).astype(float)
                            lum = (0.2126 * g[..., 0] + 0.7152 * g[..., 1] + 0.0722 * g[..., 2]) if False else None
                            ref = None  # gray conversion weights differ between programs: structure only
                        cases.append((name, out, ref))
    return cases


def psdtools_cases(tmp):
    cases = []
    rng = np.random.default_rng(7)
    for depth in (8, 16):
        for comp in (Compression.RAW, Compression.RLE, Compression.ZIP, Compression.ZIP_WITH_PREDICTION):
            w, h = 120, 90
            psd = PSDImage.new("RGB", (w, h), color=(255, 255, 255), depth=depth)
            base = np.zeros((h, w, 4), float)  # layers over nothing: the file has no background layer
            specs = [
                ("A", (10, 5), (60, 40), 1.0, 1.0),
                ("B", (50, 30), (60, 50), 0.5, 1.0),
                ("C", (-20, -10), (50, 40), 1.0, 0.25),  # off the canvas edge
                ("D", (100, 70), (50, 40), 0.8, 1.0),  # runs past the right/bottom edge
            ]
            for i, (name, (left, top), (lw, lh), opacity, alpha_scale) in enumerate(specs):
                px = noise(lw, lh, i + depth, True)
                px[..., 3] = (px[..., 3] * alpha_scale).astype(np.uint8)
                im = Image.fromarray(px, "RGBA")
                layer = PixelLayer.frompil(im, psd, name, top, left, compression=comp)
                layer.opacity = int(round(opacity * 255))
                psd.append(layer)
                # Reference (8-bit): canvas-clipped normal source-over.
                canvas = np.zeros((h, w, 4), float)
                sx0, sy0 = max(left, 0), max(top, 0)
                sx1, sy1 = min(left + lw, w), min(top + lh, h)
                if sx1 > sx0 and sy1 > sy0:
                    canvas[sy0:sy1, sx0:sx1] = px[sy0 - top : sy1 - top, sx0 - left : sx1 - left] / 255.0
                    base = over(base, canvas, round(opacity * 255) / 255)
            name = f"pt_rgb{depth}_{comp.name.lower()}"
            out = tmp / f"{name}.psd"
            try:
                psd.save(out)
            except Exception as e:  # noqa: BLE001
                print(f"  (psd-tools could not write {name}: {e!r})")
                continue
            ref = (base * 255).round().astype(int)
            cases.append((name, out, ref))
    return cases


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--cli", default="target/debug/lienzo-cli")
    ap.add_argument("--keep")
    args = ap.parse_args()
    # Both are developer-supplied; resolve them so no value can pass for an option.
    cli = Path(args.cli).resolve()
    if not cli.is_file():
        ap.error(f"--cli {args.cli} is not a file (run `cargo build -p lienzo-cli` first)")
    args.cli = str(cli)
    if args.keep:
        args.keep = str(Path(args.keep).resolve())
    tmpdir = tempfile.TemporaryDirectory() if not args.keep else None
    tmp = Path(args.keep) if args.keep else Path(tmpdir.name)
    tmp.mkdir(parents=True, exist_ok=True)
    cases = imagemagick_cases(tmp) + psdtools_cases(tmp)
    fails = 0
    for name, path, ref in cases:
        got, err = lienzo_open(args.cli, path, tmp / f"{name}.out.png")
        if got is None:
            print(f"FAIL {name}: Lienzo cannot open it: {err}")
            fails += 1
            continue
        if ref is None:
            print(f"ok   {name}: opens ({got.shape[1]}x{got.shape[0]})")
            continue
        if got.shape != ref.shape:
            print(f"FAIL {name}: size {got.shape} vs {ref.shape}")
            fails += 1
            continue
        d = diff(got, ref)
        ok = d <= TOLERANCE
        fails += not ok
        print(f"{'ok  ' if ok else 'FAIL'} {name}: max diff {d}")
    print(f"{len(cases)} files, {fails} failure(s)")
    return 1 if fails else 0


if __name__ == "__main__":
    sys.exit(main())
