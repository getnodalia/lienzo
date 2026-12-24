# Lienzo app icon

**Figure:** Diego Velázquez. The painter, for an image editor.

**Style:** the tile is the figure's face, in flat geometric shapes, and one feature is a piece of what
the app does: the goatee is a brush. Pure vector: no raster, no gradients. Nodalia icon family: one historical
figure per app, one treatment per suite. This is the official icon; Preferences offers two more
drawings of the same idea, which come from the `nodalia-app-icon` crate.

**Tile:** 512 × 512 viewBox, rounded square `rx=112`, clipped; no border or roundel.

**Provenance:** an original drawing by Nodalia, written in code in
[nodalia-design](https://github.com/getnodalia/nodalia-design)'s `packages/app-icon`. No portrait or
other picture is traced or copied.

**Linux:** the hicolor icons (`hicolor/scalable` and every PNG size) put the tile on the Nodalix
app grid, like the Colloid icons around it: a 224 px tile inside a 256 px canvas (16 px margin),
a 51.5 px corner radius and a soft shadow. Every file is made by
`tools/app-icon` in [nodalia-design](https://github.com/getnodalia/nodalia-design). macOS, the Windows `.ico` and the
1024 px render keep the full-bleed tile. The window and taskbar icon on Windows is the 256 px
hicolor PNG, so it has the Linux margin and shadow.

## Files

- `lienzo.svg`: canonical master.
- `lienzo-small.svg`: copy for small sizes.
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
