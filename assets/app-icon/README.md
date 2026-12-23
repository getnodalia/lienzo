# Lienzo app icon

**Figure:** Diego Velázquez. The painter, for an image editor.

**Style:** the figure in flat colours, head and shoulders, with skin, hair and clothes each in
their own tones and the features in a layer of ink, full colour, over one big drawing of its trade: loaded brush strokes. Pure vector:
no raster, no gradients. Nodalia icon family: one historical figure per app, one treatment per suite.

**Tile:** 512 × 512 viewBox, rounded square `rx=112`, clipped; no border or roundel.

**Provenance:** the portrait is "Velázquez Self-portrait.jpg" from
[Wikimedia Commons](https://commons.wikimedia.org/wiki/File:Velázquez_Self-portrait.jpg) (public domain). It was redrawn in flat pieces.
Licence: see [LICENSE.txt](LICENSE.txt).

**Linux:** the hicolor icons (`hicolor/scalable` and every PNG size) put the tile on the Nodalix
app grid, like the Colloid icons around it: a 224 px tile inside a 256 px canvas (16 px margin),
a 51.5 px corner radius and a soft shadow. Every file is made by
`tools/app-icon` in [nodalia-design](https://github.com/getnodalia/nodalia-design). macOS, the Windows `.ico` and the
1024 px render keep the full-bleed tile. The window and taskbar icon on Windows is the 256 px
hicolor PNG, so it has the Linux margin and shadow.

## Files

- `lienzo.svg`: canonical master (traced at 2048 px).
- `lienzo-small.svg`: lighter trace (traced at 1024 px).
- `lienzo-1024.png`: 1024 px render on the macOS grid.
- `lienzo.icns`: macOS bundle icon (`CFBundleIconFile`).
- `lienzo.ico`: Windows icon, 16–256 px, embedded in the `.exe` by `apps/lienzo/build.rs`.
- `hicolor/<size>/apps/dev.danielmiguelt.Lienzo.png` (16–512) and `hicolor/scalable/...svg`:
  Linux icon theme.

The app also sets the window icon and Wayland app ID at runtime (`apps/lienzo/src/app_icon.rs`,
`main.rs`). On Windows the taskbar shows the icon of the Start Menu shortcut that launches the
exe, so the MSI's `<Icon Id>` keeps the `.exe` extension (ICE50); `app_icon.rs` documents the
details and tests the `.ico` sizes and the WiX icon references.

## Regenerate

From a checkout of [nodalia-design](https://github.com/getnodalia/nodalia-design):

```bash
python3 tools/app-icon/apply.py lienzo PATH/TO/lienzo --old PATH/TO/lienzo/assets/app-icon/lienzo-1024.png
```

It writes every file here again, each in its own format, size and grid.
