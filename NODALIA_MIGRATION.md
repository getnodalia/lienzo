# Nodalia migration: Lienzo

Category: priority app.
Status: in progress, as of 2026-11-13. Evidence: lienzo#39 (Cargo dependencies from
getnodalia/foundation) and this pull request (CI on Foundation's reusable workflows).

## Current state

2027-01-01 · `nodalia-base64` · The engine, editor and automation server use Foundation for PNG replies and native vector sources. The decoder checks the exact byte count before allocating. A screenshot that already fits keeps its encoded data after PNG validation. Resized images still go through both the PNG and JSON size checks. The external codec remains a test oracle and an example dependency.

In a local Linux x86-64 release harness, placing a synthetic 16 MiB source in `sourceBase64` took 34.5 ms with a peak process size of 38.3 MiB, down from 60.2 ms and 59.7 MiB (medians of 16 fresh processes per path, alternating order). This measures encoding and JSON value construction only. In a separate raw decoding comparison, Foundation took 24.3 ms versus 16.4 ms for `base64` 0.23.1.

2026-12-31 · `nodalia-raster` · Native document previews and desktop and web captures pass their existing RGBA buffers to Foundation’s PNG writer. The full composite also passes its ICC profile by reference. A 6000 × 4000 RGBA preview avoids copying 96,000,000 bytes before compression. The PNG tests compare borrowed and owned inputs at both supported depths.

2026-12-31 · `nodalia-lienzo-format` · The native document reader and writer use Foundation’s version 1 manifest library. Lienzo keeps its layer model, ZIP container, tiles and recovery logic. The round-trip test covers escaped names at the exact manifest byte limit and rejects a budget one byte smaller.

2026-12-31 · `nodalia-raster` · Foundation decodes RLE4, RLE8, RGB555 and RGB565. Header probes and full reads share the sparse bitmap limit. Tests check palette retention, skipped pixels and a run crossing the row.

2026-12-30 · `nodalia-raster` · Foundation reads packed palette, RGB and masked RGBA BMPs. QOI probing, input and output now use Foundation. The tests check exact budgets, incomplete pixels, wrapping differences and runs that exceed the image.

2026-12-30 · `nodalia-raster` · Foundation writes indexed, RGB and RGBA BMPs from borrowed rows. Tests compare all four padding lengths, alpha masks and hidden colour against an independent encoder.

2026-12-30 · `nodalia-raster` · Foundation reads static PNG headers, palettes, ICC, EXIF and physical size without opening a second pixel decoder. Tests cover metadata on both sides of the pixels, indexed transparency and a combined metadata limit. Animation and unusual extensions keep the compatibility reader.

2026-12-30 · `nodalia-raster` · Foundation frames all PNG exports, including indexed, banded and Adam7 output. Independent reads check 16-bit samples, embedded profiles and multilingual text. Scratch and staged save data use the shared CRC-32, including reads crossing append boundaries.

2026-12-30 · `nodalia-raster` · Foundation decodes complete static PNG frames directly into the image buffer. Resumable static reads share the same sample conversion and checksum checks. APNG keeps its animation reader. Tests compare all channel layouts and both sample depths with independent reads and check text and resolution across yields.

2026-12-29 · `nodalia-raster` · Lienzo packs palette indices with Foundation filters at 1, 2, 4 or 8 bits per pixel and writes raw PNG rows in bounded IDAT chunks. Tests decode odd widths and check the full palette. The png crate still frames metadata and decodes files.

2026-12-29 · `nodalia-raster` · Foundation filters parallel bands with the preceding row and streams Adam7 passes into one zlib stream. The filter oracle and interlaced round trips cover all PNG byte widths.

2026-12-29 · `nodalia-raster` · Share JPEG marker scanning and PNG scale conversion with Foundation. Keep colour marker order and resolution precedence. Both indexed and continuous-tone PNGs reject unrepresentable axes.

Native Rust image editor (egui on wgpu, web build through WASM), default branch `nodalia`. Cargo
git dependencies all come from getnodalia/foundation. The gate, FreeBSD, Nix, packaging-lint and
AGENTS.md checks call getnodalia/foundation workflows pinned by commit; every other action is
pinned by SHA. Linux, macOS (DMG on a standard runner) and Windows installers come from Lienzo's own
release workflows.

Known red: the Linux gate (GPU canvas tests under lavapipe) and the Windows test legs fail on the
base branch too (seen on lienzo#38 and lienzo#39); they are not caused by the migration.

## Desired state

No workflow, dependency or document depends on a repository outside Nodalia; the gate and Windows tests are green;
the interface uses Nodalia Design throughout.

## Inherited dependencies still pending

| Dependency | Where | Replacement | Blocked on |
|---|---|---|---|

## Technical debt

- SonarCloud analysis was removed with this migration; CodeQL and Scorecard remain.
- The perf comparison job used the upstream project's main branch as its baseline; it now uses
  the merge base with `origin/nodalia`.

## Reusable Nodalia components

getnodalia/foundation (vendored crates, fonts, reusable workflows); getnodalia/nodalia-design
(theme, icons, `nodalia-update`).

## Risks and priorities

1. The red gate hides new regressions: fix the GPU canvas tests first.
2. `windows-arm64.yml` still runs an inherited workflow.

## Recommended order

1. Make the Linux gate and Windows tests green on `nodalia`.
2. Replace `windows-arm64.yml`.
3. Add real Photoshop and GIMP oracles to `getnodalia/nodalia-corpus` with their provenance (the tests skip without them).

## What the first agent should do

1. Read AGENTS.md and this file.
2. Reproduce the failing GPU canvas tests (`crates/ui-egui/tests/it/live_stroke_canvas.rs`).
