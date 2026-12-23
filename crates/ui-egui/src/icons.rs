//! Icon rendering. Most icons are Nodalia Design's (see [`NDL`]); the rest are embedded SVGs (see
//! `icon_data.rs`). All are recoloured to white, rasterized by the
//! egui_extras SVG loader at the exact on-screen pixel size (crisp at any DPI), and tinted per use.
//!
//! (History: the first shell used Unicode glyphs; half of them rendered as tofu boxes because the
//! bundled fonts lacked them. Vector icons fix that for good.)

use std::sync::OnceLock;

use egui::{Color32, Rect, Response, Sense, Vec2};
use nodalia_theme::icons as ndl;
use nodalia_ui::buttons::{ButtonVisuals, IconButton, IconButtonStyle};
use nodalia_ui::icons::{SvgIconSet, SvgStyle};

use crate::icon_data::ICONS;
use crate::state::Tool;
use crate::theme::Tokens;

/// The icons Nodalia Design draws, sorted by the name Lienzo's code uses, with NDL's name for
/// each. The Creator suite shares these shapes; the icons left in `icon_data.rs` are the ones
/// NDL does not have yet.
pub(crate) static NDL: &[(&str, &str)] = &[
    ("adjustment-layer", "contrast"),
    ("align-center", "align-center"),
    ("align-edge-bottom", "align-objects-bottom"),
    ("align-edge-hcenter", "align-objects-center"),
    ("align-edge-left", "align-objects-left"),
    ("align-edge-right", "align-objects-right"),
    ("align-edge-top", "align-objects-top"),
    ("align-edge-vcenter", "align-objects-middle"),
    ("align-justify", "align-justify"),
    ("align-left", "align-left"),
    ("align-right", "align-right"),
    ("app-window", "window"),
    ("arrow-left-right", "arrows-horizontal"),
    ("artboard", "artboard"),
    ("ban", "none"),
    ("bandage", "heal"),
    ("blend", "blend"),
    ("brush", "brush"),
    ("check", "check"),
    ("chevron-down", "chevron-down"),
    ("chevron-left", "chevron-left"),
    ("chevron-right", "chevron-right"),
    ("chevron-up", "chevron-up"),
    ("chevrons-left", "chevrons-left"),
    ("chevrons-right", "chevrons-right"),
    ("circle", "shape-ellipse"),
    ("circle-dot", "radio"),
    ("clock", "clock"),
    ("cloud", "cloud"),
    ("compass", "rotate-view"),
    ("content-move", "arrows-horizontal"),
    ("contrast", "contrast"),
    ("copy", "copy"),
    ("count", "radio"),
    ("crop", "crop"),
    ("custom-shape", "cloud"),
    ("diamond", "diamond"),
    ("distribute-bottom", "distribute-bottom"),
    ("distribute-hcenter", "distribute-hcenter"),
    ("distribute-horizontal", "distribute"),
    ("distribute-left", "distribute-left"),
    ("distribute-right", "distribute-right"),
    ("distribute-top", "distribute-top"),
    ("distribute-vcenter", "distribute-vcenter"),
    ("distribute-vertical", "distribute-vertical"),
    ("droplet", "droplet"),
    ("ellipse-dashed", "marquee-ellipse"),
    ("ellipsis", "more-horizontal"),
    ("eraser", "eraser"),
    ("eraser-background", "eraser-background"),
    ("eraser-magic", "eraser-magic"),
    ("eye", "view"),
    ("eye-off", "eye-off"),
    ("file", "file"),
    ("file-plus", "new"),
    ("flame", "burn"),
    ("folder", "folder"),
    ("folder-open", "open"),
    ("folder-plus", "folder-plus"),
    ("frame-placeholder", "frame"),
    ("gauge", "speed"),
    ("grid-2x2", "grid-view"),
    ("grid-3x3", "grid"),
    ("hand", "hand"),
    ("heal-spot", "heal"),
    ("history-brush", "history-brush"),
    ("house", "home"),
    ("image", "image"),
    ("info", "info"),
    ("lasso", "lasso"),
    ("lasso-polygon", "polygon"),
    ("layers", "layers"),
    ("link", "link"),
    ("link-2", "link"),
    ("lock", "lock"),
    ("lock-open", "unlock"),
    ("marquee-column", "marquee-column"),
    ("marquee-row", "marquee-row"),
    ("maximize-2", "fullscreen"),
    ("message-square", "comment"),
    ("minus", "minus"),
    ("monitor", "monitor"),
    ("moon", "moon"),
    ("move", "move"),
    ("ndl-info", "info"),
    ("ndl-keyboard", "keyboard"),
    ("ndl-log-out", "log-out"),
    ("ndl-menu", "menu"),
    ("palette", "palette"),
    ("panel-left", "sidebar"),
    ("panel-right", "panel-right"),
    ("panels-top-left", "layout"),
    ("path-op-combine", "pathfinder-unite"),
    ("path-op-exclude", "pathfinder-exclude"),
    ("path-op-intersect", "pathfinder-intersect"),
    ("path-op-merge", "pathfinder-merge"),
    ("path-op-subtract", "pathfinder-minus-front"),
    ("pause", "pause"),
    ("pencil", "pencil"),
    ("pentagon", "polygon"),
    ("perspective-crop", "perspective-crop"),
    ("pin", "pin"),
    ("play", "play"),
    ("plus", "plus"),
    ("pointer", "smudge"),
    ("quick-selection", "quick-selection"),
    ("rectangle-horizontal", "shape-rectangle"),
    ("redo-2", "redo"),
    ("rotate-ccw", "rotate-ccw"),
    ("rotate-cw", "rotate"),
    ("ruler", "ruler"),
    ("sampler", "color-sampler"),
    ("scaling", "scale"),
    ("scissors", "cut"),
    ("search", "search"),
    ("settings", "settings"),
    ("shape-star", "star"),
    ("sharpen", "triangle"),
    ("sparkles", "sparkle"),
    ("spline", "spline"),
    ("sponge", "cloud"),
    ("square", "square"),
    ("square-dashed", "marquee"),
    ("square-dashed-mouse-pointer", "select-objects"),
    ("square-plus", "new-item"),
    ("squares-subtract", "pathfinder-minus-front"),
    ("stamp", "stamp"),
    ("stamp-pattern", "stamp"),
    ("star", "star"),
    ("star-filled", "star"),
    ("sun", "sun"),
    ("swatch-book", "swatches"),
    ("trash", "delete"),
    ("triangle", "triangle"),
    ("triangle-alert", "warning"),
    ("type", "text"),
    ("type-mask", "type-mask"),
    ("type-vertical", "type-vertical"),
    ("undo-2", "undo"),
    ("unlink", "unlink"),
    ("wand-sparkles", "magic-wand"),
    ("x", "close"),
    ("zoom-in", "zoom"),
];

/// Icons painted in the interface with a Nodalia suite drawing of another name, sorted, with that
/// name: the ones still drawn from `icon_data.rs` as glyphs (the cursors' hotspots follow their
/// shape) and the tools whose glyph is shared with another tool.
const SUITE: &[(&str, &str)] = &[
    ("bandage-sparkle", "heal-magic"),
    ("brush-replace", "brush-color"),
    ("content-move", "content-move"),
    ("convert-point", "convert-point"),
    ("count", "count"),
    ("custom-shape", "shape-custom"),
    ("direct-select", "select-direct"),
    ("gradient", "gradient"),
    ("heal-spot", "heal-spot"),
    ("lasso-magnetic", "lasso-magnetic"),
    ("lasso-polygon", "lasso-polygon"),
    ("lasso-select", "patch"),
    ("lollipop", "dodge"),
    ("mouse-pointer-2", "select"),
    ("paint-bucket", "fill"),
    ("pen-add-anchor", "pen-add"),
    ("pen-curvature", "curvature"),
    ("pen-delete-anchor", "pen-remove"),
    ("pen-freeform", "pen-freeform"),
    ("pen-tool", "pen"),
    ("pipette", "eyedropper"),
    ("shape-star", "shape-star"),
    ("sharpen", "sharpen"),
    ("slash", "line"),
    ("slice-knife", "slice"),
    ("slice-select", "slice-select"),
    ("sliders-horizontal", "properties"),
    ("sponge", "sponge"),
    ("stamp-pattern", "stamp-pattern"),
    ("text-warp", "warp"),
    ("type-mask-vertical", "type-mask-vertical"),
    ("wand", "magic-wand"),
];

/// Icons that stay outlines in NDL's bold style, because a filled twin tells them apart
/// (`star` beside `star-filled`).
const OUTLINED: &[&str] = &["star"];

/// A standalone SVG of an NDL icon at the bold stroke. `outlined` keeps the regular body.
fn ndl_svg(icon: &ndl::Icon, outlined: bool) -> String {
    let body = if outlined { icon.body } else { icon.bold_body() };
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"24\" height=\"24\" viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"{}\" stroke-linecap=\"round\" stroke-linejoin=\"round\">{}</svg>",
        ndl::BOLD_STROKE,
        body.concat()
    )
}

fn white_icons() -> &'static SvgIconSet {
    static MAP: OnceLock<SvgIconSet> = OnceLock::new();
    MAP.get_or_init(|| {
        // Built once for the life of the app; the set keeps borrowed bytes, so they are leaked.
        let mut icons: Vec<(&'static str, &'static [u8])> = ICONS.to_vec();
        icons.extend(NDL.iter().filter_map(|(name, ndl_name)| {
            let icon = ndl::get(ndl_name)?;
            let bytes: &'static [u8] = Box::leak(ndl_svg(icon, OUTLINED.contains(name)).into_bytes().into_boxed_slice());
            Some((*name, bytes))
        }));
        SvgIconSet::new(Box::leak(icons.into_boxed_slice()), SvgStyle { current_color: "#ffffff", stroke_width: Some("2.25") }, "bytes://icons/", "square")
    })
}

pub fn exists(name: &str) -> bool {
    white_icons().contains(name)
}

/// Rasterize an embedded icon from the white icon set at exact pixel dimensions `[width, height]`.
pub(crate) fn rasterize_svg(name: &str, width: u32, height: u32) -> Option<egui::ColorImage> {
    if width == 0 || height == 0 {
        return None;
    }
    let egui::ImageSource::Bytes { bytes, .. } = white_icons().source(name) else {
        return None;
    };
    egui_extras::image::load_svg_bytes_with_size(bytes.as_ref(), egui::load::SizeHint::Size { width, height, maintain_aspect_ratio: true }, &Default::default())
        .ok()
}

/// Panel footer buttons share one glyph per action and one size, so the Layers footer and the
/// Swatches, Gradients and Patterns footers read the same, as in Photoshop (#10656).
pub const FOOTER_SIZE: f32 = 26.0;
pub const FOOTER_NEW: &str = "square-plus";
pub const FOOTER_NEW_GROUP: &str = "folder";
pub const FOOTER_DELETE: &str = "trash";

/// An egui image for an icon, tinted.
pub fn image(name: &str, size: f32, tint: Color32) -> egui::Image<'static> {
    egui::Image::new(white_icons().source(name)).fit_to_exact_size(Vec2::splat(size)).tint(tint)
}

/// Rasterize the same styled SVG used by the toolbar for a composed native cursor.
pub(crate) fn rasterize(name: &str, side: u32) -> Result<egui::ColorImage, String> {
    if !white_icons().contains(name) {
        return Err(format!("Cursor icon {name:?} is missing"));
    }
    let egui::ImageSource::Bytes { bytes, .. } = white_icons().source(name) else {
        return Err(format!("Cursor icon {name:?} has no embedded SVG bytes"));
    };
    egui_extras::image::load_svg_bytes_with_size(&bytes, egui::load::SizeHint::Width(side), &Default::default())
        .map_err(|error| format!("Could not rasterize cursor icon {name:?}: {error}"))
}

/// The Nodalia suite drawing `name` is painted with, when it has one, and NDL's glyph of the same
/// tool.
fn suite_icon(name: &str) -> Option<(&'static ndl::suite::SuiteIcon, Option<&'static ndl::Icon>)> {
    let find = |table: &[(&str, &'static str)]| table.binary_search_by(|(n, _)| (*n).cmp(name)).ok().and_then(|i| table.get(i)).map(|(_, ndl)| *ndl);
    let ndl_name = find(SUITE).or_else(|| find(NDL).filter(|_| !OUTLINED.contains(&name)))?;
    ndl::suite::get(ndl_name).map(|drawing| (drawing, ndl::get(ndl_name)))
}

/// Paint an icon centred in `rect`: Nodalia's own suite drawing, with one piece in the accent
/// colour, or its glyph in `tint` when it has none.
pub fn paint(ui: &egui::Ui, rect: Rect, name: &str, size: f32, tint: Color32) {
    let r = Rect::from_center_size(rect.center(), Vec2::splat(size));
    if let Some((drawing, glyph)) = suite_icon(name) {
        let t = Tokens::get(ui.ctx());
        let accent = if tint == t.text_faint { tint } else { t.accent };
        match glyph {
            // Too small for its pieces, a tool is its glyph.
            Some(icon) if ndl::suite::paint_tool(ui.painter(), r, icon, tint, accent) => return,
            Some(_) => {}
            None => return ndl::suite::paint_drawing(ui.painter(), r, drawing, tint, accent),
        }
    }
    image(name, size, tint).paint_at(ui, r);
}

/// An icon as the pointer, above every window: `name` with its hotspot `hot` (a fraction of the
/// icon box) on `p`, white with a dark outline so it reads on any image. The caller hides the OS
/// cursor (`CursorIcon::None`).
pub fn cursor(ctx: &egui::Context, name: &str, p: egui::Pos2, hot: Vec2, size: f32) {
    let rect = Rect::from_min_size(p - hot * size, Vec2::splat(size));
    let area = egui::Area::new(egui::Id::unique("pc-icon-cursor")).order(egui::Order::Tooltip).fixed_pos(rect.min).constrain(false).interactable(false);
    area.show(ctx, |ui| {
        let outline = image(name, size, Color32::from_black_alpha(200));
        for (dx, dy) in [(-1.0, 0.0), (1.0, 0.0), (0.0, -1.0), (0.0, 1.0), (-1.0, -1.0), (1.0, 1.0), (-1.0, 1.0), (1.0, -1.0)] {
            outline.paint_at(ui, rect.translate(egui::vec2(dx, dy)));
        }
        image(name, size, Color32::WHITE).paint_at(ui, rect);
    });
}

/// A small icon beside the OS arrow pointer at `p` (Photoshop's cursor badges: scissors for
/// cutting the selected pixels). Below-right of the arrow, white with a dark outline. The caller
/// keeps the arrow (`CursorIcon::Default`).
pub fn cursor_badge(ctx: &egui::Context, name: &str, p: egui::Pos2) {
    badge(ctx, name, p, false);
}

/// Photoshop's duplicate badge: a second, dark arrowhead behind a white one.
pub fn cursor_copy_badge(ctx: &egui::Context, p: egui::Pos2) {
    badge(ctx, "mouse-pointer-2", p, true);
}

fn badge(ctx: &egui::Context, name: &str, p: egui::Pos2, doubled: bool) {
    const SIZE: f32 = 12.0;
    let rect = Rect::from_center_size(p + egui::vec2(20.0, 19.0), Vec2::splat(SIZE));
    let area = egui::Area::new(egui::Id::unique("pc-cursor-badge")).order(egui::Order::Tooltip).fixed_pos(rect.min).constrain(false).interactable(false);
    area.show(ctx, |ui| {
        let outline = image(name, SIZE, Color32::from_black_alpha(220));
        let halo = [(-1.0, 0.0), (1.0, 0.0), (0.0, -1.0), (0.0, 1.0), (-1.0, -1.0), (1.0, 1.0), (-1.0, 1.0), (1.0, -1.0)];
        if doubled {
            let behind = rect.translate(egui::vec2(4.0, 4.0));
            for (dx, dy) in halo {
                image(name, SIZE, Color32::WHITE).paint_at(ui, behind.translate(egui::vec2(dx, dy)));
            }
            image(name, SIZE, Color32::BLACK).paint_at(ui, behind);
        }
        for (dx, dy) in halo {
            outline.paint_at(ui, rect.translate(egui::vec2(dx, dy)));
        }
        image(name, SIZE, Color32::WHITE).paint_at(ui, rect);
    });
}

pub fn tool_icon(t: Tool) -> &'static str {
    match t {
        Tool::Move => "move",
        Tool::Artboard => "artboard",
        Tool::RectMarquee => "square-dashed",
        Tool::EllipseMarquee => "ellipse-dashed",
        Tool::SingleRowMarquee => "marquee-row",
        Tool::SingleColumnMarquee => "marquee-column",
        Tool::Brush => "brush",
        Tool::Pencil => "pencil",
        Tool::MixerBrush => "palette",
        Tool::ColorReplacement => "brush-replace",
        Tool::Eraser => "eraser",
        Tool::BackgroundEraser => "eraser-background",
        Tool::MagicEraser => "eraser-magic",
        Tool::Eyedropper => "pipette",
        Tool::ColorSampler => "sampler",
        Tool::Ruler => "ruler",
        Tool::Note => "message-square",
        Tool::Count => "count",
        Tool::Lasso => "lasso",
        Tool::PolygonLasso => "lasso-polygon",
        Tool::MagneticLasso => "lasso-magnetic",
        Tool::MagicWand => "wand-sparkles",
        Tool::Crop => "crop",
        Tool::PerspectiveCrop => "perspective-crop",
        Tool::Slice => "slice-knife",
        Tool::SliceSelect => "slice-select",
        Tool::Frame => "frame-placeholder",
        Tool::Gradient => "gradient",
        Tool::PaintBucket => "paint-bucket",
        Tool::Type => "type",
        Tool::VerticalType => "type-vertical",
        Tool::HorizontalTypeMask => "type-mask",
        Tool::VerticalTypeMask => "type-mask-vertical",
        Tool::Hand => "hand",
        Tool::RotateView => "compass",
        Tool::Zoom => "zoom-in",
        Tool::SpotHealing => "heal-spot",
        Tool::Healing => "bandage",
        Tool::Remove => "bandage-sparkle",
        Tool::Patch => "lasso-select",
        Tool::ContentAwareMove => "content-move",
        Tool::RedEye => "eye",
        Tool::CloneStamp => "stamp",
        Tool::PatternStamp => "stamp-pattern",
        Tool::HistoryBrush => "history-brush",
        Tool::ArtHistoryBrush => "sparkles",
        Tool::Blur => "droplet",
        Tool::Sharpen => "sharpen",
        Tool::Smudge => "pointer",
        Tool::Dodge => "lollipop",
        Tool::Burn => "flame",
        Tool::Sponge => "sponge",
        Tool::QuickSelection => "quick-selection",
        Tool::ObjectSelection => "square-dashed-mouse-pointer",
        Tool::Pen => "pen-tool",
        Tool::FreeformPen => "pen-freeform",
        Tool::CurvaturePen => "pen-curvature",
        Tool::AddAnchorPoint => "pen-add-anchor",
        Tool::DeleteAnchorPoint => "pen-delete-anchor",
        Tool::ConvertPoint => "convert-point",
        Tool::PathSelection => "mouse-pointer-2",
        Tool::DirectSelection => "direct-select",
        Tool::Rectangle => "rectangle-horizontal",
        Tool::EllipseShape => "circle",
        Tool::Triangle => "triangle",
        Tool::Polygon => "pentagon",
        Tool::Star => "shape-star",
        Tool::Line => "slash",
        Tool::CustomShape => "custom-shape",
    }
}

/// Selected and hover fill shared by square icon buttons. Returns the icon tint.
pub fn button_chrome(ui: &egui::Ui, rect: Rect, selected: bool, hovered: bool) -> Color32 {
    let t = Tokens::get(ui.ctx());
    if selected {
        ui.painter().rect_filled(rect, t.radius_sm, t.accent_soft);
        ui.painter().rect_stroke(rect, t.radius_sm, egui::Stroke::new(1.0, t.accent_border), egui::StrokeKind::Inside);
    } else if hovered {
        ui.painter().rect_filled(rect, t.radius_sm, t.hover);
    }
    if selected {
        t.accent_text
    } else if hovered {
        t.text
    } else {
        t.icon
    }
}

/// Square icon button: transparent until hovered; `selected` gets the accent treatment.
pub fn button(ui: &mut egui::Ui, name: &str, box_size: f32, selected: bool, tooltip: &str) -> Response {
    button_with_icon_size(ui, name, box_size, (box_size * 0.52).round(), selected, tooltip)
}

/// Square icon button with an explicit glyph size, independent of its hit area.
pub fn button_with_icon_size(ui: &mut egui::Ui, name: &str, box_size: f32, icon_size: f32, selected: bool, tooltip: &str) -> Response {
    button_with_icon_size_tip(ui, name, box_size, icon_size, selected, tooltip, true)
}

/// [`button_with_icon_size`] whose tooltip shows only when `show_tip`; the tooltip text still
/// names the button (for screen readers and tests) when it is hidden.
pub fn button_with_icon_size_tip(ui: &mut egui::Ui, name: &str, box_size: f32, icon_size: f32, selected: bool, tooltip: &str, show_tip: bool) -> Response {
    let t = Tokens::get(ui.ctx());
    let style = IconButtonStyle {
        normal: ButtonVisuals { fill: Color32::TRANSPARENT, stroke: egui::Stroke::NONE, icon: t.icon },
        hovered: ButtonVisuals { fill: t.hover, stroke: egui::Stroke::NONE, icon: t.text },
        pressed: None,
        selected: ButtonVisuals { fill: t.accent_soft, stroke: egui::Stroke::new(1.0, t.accent_border), icon: t.accent_text },
        corner_radius: t.radius_sm.into(),
        focus_stroke: egui::Stroke::new(1.0, t.accent),
    };
    let label = if tooltip.is_empty() { name } else { tl!(tooltip) };
    let resp = IconButton::new(label, Vec2::splat(box_size), &style).selected(selected).show(ui, |ui, rect, tint| {
        paint(ui, rect, name, icon_size, tint);
    });
    if tooltip.is_empty() || !show_tip { resp } else { resp.on_hover_text(label) }
}

/// Rail toggle: "on" gets a quiet filled background and full-strength icon (no accent).
pub fn rail_button(ui: &mut egui::Ui, name: &str, box_size: f32, on: bool, tooltip: &str) -> Response {
    let t = Tokens::get(ui.ctx());
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(box_size), Sense::click());
    if on {
        ui.painter().rect_filled(rect, t.radius_sm, t.card);
        ui.painter().rect_stroke(rect, t.radius_sm, egui::Stroke::new(1.0, t.card_border), egui::StrokeKind::Inside);
    } else if resp.hovered() {
        ui.painter().rect_filled(rect, t.radius_sm, t.hover);
    }
    let tint = if on || resp.hovered() { t.text } else { t.text_faint };
    paint(ui, rect, name, (box_size * 0.52).round(), tint);
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), on, tl!(tooltip)));
    resp.on_hover_text(tl!(tooltip))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_tool_has_an_icon() {
        for t in Tool::ALL {
            assert!(exists(tool_icon(t)), "{t:?}");
        }
        assert_eq!(tool_icon(Tool::Gradient), "gradient");
        assert_ne!(tool_icon(Tool::Gradient), tool_icon(Tool::PaintBucket));
    }

    /// The interface paints every tool with a suite drawing, and no two tools share one.
    #[test]
    fn suite_drawings_exist_and_cover_the_toolbar() {
        assert!(SUITE.windows(2).all(|w| w[0].0 < w[1].0), "SUITE is sorted and unique");
        for (name, ndl_name) in SUITE {
            assert!(suite_icon(name).is_some(), "{name}: no suite drawing {ndl_name}");
            assert!(exists(name), "{name}");
        }
        let mut tools = std::collections::BTreeMap::new();
        for t in Tool::ALL {
            let drawing = suite_icon(tool_icon(t)).map(|(d, _)| d.name);
            assert!(drawing.is_some(), "{t:?} is still a glyph");
            if let Some(other) = tools.insert(drawing, t) {
                panic!("{other:?} and {t:?} share {drawing:?}");
            }
        }
    }

    #[test]
    fn gradient_tool_icon_rasterizes_left_to_right_ramp() {
        let egui::ImageSource::Bytes { bytes, .. } = white_icons().source(tool_icon(Tool::Gradient)) else {
            panic!("icon source must be embedded bytes");
        };
        let image = egui_extras::image::load_svg_bytes_with_size(
            bytes.as_ref(),
            egui::load::SizeHint::Size { width: 24, height: 24, maintain_aspect_ratio: true },
            &Default::default(),
        )
        .unwrap();
        let left_alpha = image[(6, 12)].a();
        let mid_alpha = image[(12, 12)].a();
        let right_alpha = image[(18, 12)].a();
        assert!(
            left_alpha > mid_alpha && mid_alpha > right_alpha,
            "interior ramp should fade from left ({left_alpha}) through middle ({mid_alpha}) to right ({right_alpha})"
        );
    }

    /// Rasterize an icon to its ink mask at `size` px.
    fn ink(name: &str, size: u32) -> Vec<bool> {
        let egui::ImageSource::Bytes { bytes, .. } = white_icons().source(name) else { panic!("icon must be embedded bytes") };
        let image = egui_extras::image::load_svg_bytes_with_size(
            bytes.as_ref(),
            egui::load::SizeHint::Size { width: size, height: size, maintain_aspect_ratio: true },
            &Default::default(),
        )
        .unwrap();
        assert_eq!(image.size, [size as usize; 2]);
        image.pixels.iter().map(|p| p.a() > 16).collect()
    }

    #[test]
    fn quick_selection_icon_differs_from_ellipse_marquee() {
        // #5116: Quick Selection used to reuse the Ellipse Marquee's dashed circle.
        assert_ne!(tool_icon(Tool::QuickSelection), tool_icon(Tool::EllipseMarquee));
        for size in [14_u32, 28] {
            let (quick, ellipse) = (ink(tool_icon(Tool::QuickSelection), size), ink(tool_icon(Tool::EllipseMarquee), size));
            let shared = quick.iter().zip(&ellipse).filter(|(a, b)| **a && **b).count();
            let union = quick.iter().zip(&ellipse).filter(|(a, b)| **a || **b).count();
            assert!(union > 0, "icons must have ink at {size}px");
            let overlap = shared as f32 / union as f32;
            assert!(overlap < 0.5, "the two glyphs must read as distinct: {overlap:.2} of their ink overlaps at {size}px");
            // The dashed selection "C" must actually rasterize down the left edge, where the brush has no ink.
            let s = size as usize;
            assert!(quick.iter().enumerate().any(|(i, a)| *a && i % s < s / 5), "the dashed selection edge is missing at {size}px");
        }
    }

    #[test]
    fn slice_select_icon_is_its_own() {
        // #7859: Slice Select reused Object Selection's dashed square with a pointer. As in
        // Photoshop it is the Slice knife with a pointer: unlike Object Selection, and the Slice
        // tool's knife plus ink of its own (the pointer).
        assert_ne!(tool_icon(Tool::SliceSelect), tool_icon(Tool::ObjectSelection));
        assert_ne!(tool_icon(Tool::SliceSelect), tool_icon(Tool::Slice));
        for size in [14_u32, 28] {
            let select = ink(tool_icon(Tool::SliceSelect), size);
            assert!(select.iter().any(|&pixel| pixel), "Slice Select must have ink at {size}px");
            let object = ink(tool_icon(Tool::ObjectSelection), size);
            let shared = select.iter().zip(&object).filter(|(a, b)| **a && **b).count();
            let union = select.iter().zip(&object).filter(|(a, b)| **a || **b).count();
            assert!(union > 0, "icons must have ink at {size}px");
            let overlap = shared as f32 / union as f32;
            assert!(overlap < 0.5, "Slice Select and Object Selection must read as distinct: {overlap:.2} of their ink overlaps at {size}px");
            let slice = ink(tool_icon(Tool::Slice), size);
            let own = select.iter().zip(&slice).filter(|(a, b)| **a && !**b).count();
            let total = select.iter().filter(|a| **a).count();
            assert!(own as f32 >= 0.3 * total as f32, "the pointer sets Slice Select apart from Slice: {own} of {total} pixels at {size}px");
        }
    }

    /// Ink bounding box `(width, height)` of a rasterized mask.
    fn ink_extent(mask: &[bool], size: u32) -> (usize, usize) {
        let s = size as usize;
        let (xs, ys): (Vec<usize>, Vec<usize>) = mask.iter().enumerate().filter(|(_, a)| **a).map(|(i, _)| (i % s, i / s)).unzip();
        let span = |v: &[usize]| v.iter().max().zip(v.iter().min()).map_or(0, |(hi, lo)| hi - lo + 1);
        (span(&xs), span(&ys))
    }

    #[test]
    fn ellipse_marquee_icon_is_a_wide_ellipse() {
        // #6875: Photoshop's Elliptical Marquee glyph is a horizontal ellipse, not a circle.
        assert_ne!(tool_icon(Tool::EllipseMarquee), "circle-dashed");
        for size in [14_u32, 28] {
            let (w, h) = ink_extent(&ink(tool_icon(Tool::EllipseMarquee), size), size);
            assert!(w as f32 >= h as f32 * 1.15, "ellipse marquee ink is {w}x{h} at {size}px: not wider than tall");
        }
    }

    #[test]
    fn quick_selection_icon_is_a_tall_selection_with_a_brush() {
        // #6875: Photoshop's Quick Selection glyph is a dashed, upright rounded "C" with a brush.
        let size = 28_u32;
        let s = size as usize;
        let quick = ink(tool_icon(Tool::QuickSelection), size);
        // The left edge of the selection runs most of the icon's height.
        let left_rows = (0..s).filter(|y| (0..s / 5).any(|x| quick.get(y * s + x).copied().unwrap_or(false))).count();
        assert!(left_rows * 5 > s * 2, "left selection edge covers only {left_rows} of {s} rows");
    }

    #[test]
    fn shared_catalog_preserves_existing_icons() {
        // Characterize the pre-extraction loader across every real asset. The UI's tint,
        // stroke weight and cache keys must survive shared-crate upgrades unchanged.
        assert!(ICONS.len() >= 40);
        for (name, original) in ICONS {
            let expected = String::from_utf8_lossy(original).replace("currentColor", "#ffffff").replace("stroke-width=\"2\"", "stroke-width=\"2.25\"");
            let egui::ImageSource::Bytes { uri, bytes } = white_icons().source(name) else { panic!("expected SVG bytes") };
            assert_eq!(uri.as_ref(), format!("bytes://icons/{name}.svg"));
            assert_eq!(bytes.as_ref(), expected.as_bytes(), "{name}");
            assert!(!std::str::from_utf8(&bytes).unwrap().contains("currentColor"), "{name}");
        }
    }

    #[test]
    fn nodalia_design_draws_every_icon_it_is_asked_for() {
        assert!(NDL.windows(2).all(|w| w[0].0 < w[1].0), "NDL is sorted and unique");
        for (name, ndl_name) in NDL {
            let icon = ndl::get(ndl_name).unwrap_or_else(|| panic!("{name}: NDL has no {ndl_name}"));
            assert!(!ICONS.iter().any(|(own, _)| own == name), "{name} is drawn twice");
            let egui::ImageSource::Bytes { bytes, .. } = white_icons().source(name) else { panic!("expected SVG bytes") };
            let svg = std::str::from_utf8(&bytes).unwrap();
            let body = if OUTLINED.contains(name) { icon.body } else { icon.bold_body() };
            assert!(body.iter().all(|part| svg.contains(part.replace("currentColor", "#ffffff").as_str())), "{name}");
            assert!(svg.contains("stroke-width=\"2.25\"") && !svg.contains("currentColor"), "{name}");
            assert!(ink(name, 24).iter().filter(|on| **on).count() > 12, "{name} draws nothing");
        }
    }

    #[test]
    fn a_favourite_star_differs_from_an_empty_one() {
        let count = |name| ink(name, 48).iter().filter(|on| **on).count();
        assert!(count("star-filled") > count("star") + 100, "the filled star covers more than the outline: {} against {}", count("star-filled"), count("star"));
    }

    /// #10656: a misspelt footer glyph would silently draw the fallback square.
    #[test]
    fn footer_glyphs_are_bundled() {
        for name in [FOOTER_NEW, FOOTER_NEW_GROUP, FOOTER_DELETE] {
            assert!(exists(name), "{name}");
        }
    }

    #[test]
    fn shared_catalog_preserves_fallback() {
        let egui::ImageSource::Bytes { uri, bytes } = white_icons().source("missing-icon") else { panic!("expected SVG bytes") };
        let egui::ImageSource::Bytes { bytes: fallback, .. } = white_icons().source("square") else { panic!("expected SVG bytes") };
        assert_eq!(uri.as_ref(), "bytes://icons/missing-icon.svg");
        assert_eq!(bytes.as_ref(), fallback.as_ref());
        assert!(!exists("missing-icon"));
    }

    #[test]
    fn shared_button_preserves_theme_painting_and_pointer_responses() {
        // The unchanged chrome helper is the pre-extraction paint oracle. Keyboard focus
        // and accessibility metadata are deliberate additions, covered in nodalia-ui.
        fn frame(
            ctx: &egui::Context,
            events: Vec<egui::Event>,
            selected: bool,
            enabled: bool,
            legacy: bool,
        ) -> (egui::Response, Vec<egui::epaint::ClippedShape>) {
            let mut response = None;
            let mut output = ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| {
                response = Some(
                    ui.add_enabled_ui(enabled, |ui| {
                        if legacy {
                            let (rect, response) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
                            let tint = button_chrome(ui, rect, selected, response.hovered());
                            paint(ui, rect, "square", (28.0_f32 * 0.52).round(), tint);
                            response
                        } else {
                            button(ui, "square", 28.0, selected, "")
                        }
                    })
                    .inner,
                );
            });
            output.textures_delta.clear();
            (response.unwrap(), output.shapes)
        }
        for theme in crate::theme::ThemeKind::ALL {
            for selected in [false, true] {
                for enabled in [false, true] {
                    let old = egui::Context::default();
                    let new = egui::Context::default();
                    for ctx in [&old, &new] {
                        crate::theme::apply(ctx, theme);
                        egui_extras::install_image_loaders(ctx);
                    }
                    let mut center = egui::Pos2::ZERO;
                    for step in 0..7 {
                        let events = match step {
                            2 => vec![egui::Event::PointerMoved(center)],
                            3 | 4 => vec![egui::Event::PointerButton {
                                pos: center,
                                button: egui::PointerButton::Primary,
                                pressed: step == 3,
                                modifiers: egui::Modifiers::NONE,
                            }],
                            5 => vec![egui::Event::PointerMoved(egui::pos2(300.0, 200.0))],
                            _ => vec![],
                        };
                        let (a, before) = frame(&old, events.clone(), selected, enabled, true);
                        let (b, after) = frame(&new, events, selected, enabled, false);
                        center = a.rect.center();
                        assert_eq!(a.rect, b.rect);
                        assert_eq!((a.clicked(), a.hovered(), a.is_pointer_button_down_on()), (b.clicked(), b.hovered(), b.is_pointer_button_down_on()));
                        assert_eq!(before, after, "{theme:?}, selected={selected}, enabled={enabled}, step={step}");
                    }
                }
            }
        }
    }

    #[test]
    fn symmetry_axes_rasterize_centred_with_matching_line_weight_at_both_dpis() {
        for size in [14_u32, 28] {
            let mut coverage = Vec::new();
            for name in ["symmetry-vertical", "symmetry-horizontal", "symmetry-diagonal", "symmetry-dual"] {
                assert!(white_icons().contains(name));
                let egui::ImageSource::Bytes { bytes, .. } = white_icons().source(name) else { panic!("icon source must be embedded bytes") };
                let image = egui_extras::image::load_svg_bytes_with_size(
                    bytes.as_ref(),
                    egui::load::SizeHint::Size { width: size, height: size, maintain_aspect_ratio: true },
                    &Default::default(),
                )
                .unwrap();
                assert_eq!(image.size, [size as usize; 2]);
                let ink: Vec<_> = image.pixels.iter().enumerate().filter(|(_, p)| p.a() > 16).collect();
                assert!(!ink.is_empty(), "{name}");
                let xs: Vec<_> = ink.iter().map(|(i, _)| i % size as usize).collect();
                let ys: Vec<_> = ink.iter().map(|(i, _)| i / size as usize).collect();
                for coords in [&xs, &ys] {
                    let centre = (*coords.iter().min().unwrap() + *coords.iter().max().unwrap()) as f32 / 2.0;
                    assert!((centre - (size as f32 - 1.0) / 2.0).abs() <= 0.5, "{name}: off-centre");
                }
                assert!(ink.iter().all(|(_, p)| p.r() > 0 && p.r() == p.g() && p.g() == p.b()), "{name}: tinting mask must be white");
                coverage.push(image.pixels.iter().map(|p| f32::from(p.a()) / 255.0).sum::<f32>());
            }
            let vertical = coverage[0];
            // At 14px a diagonal's antialiasing can differ by nearly two covered pixels.
            let tolerance = if size == 14 { 0.15 } else { 0.1 };
            for single in &coverage[1..3] {
                assert!((single - vertical).abs() / vertical < tolerance, "inconsistent axis stroke weight at {size}px: {coverage:?}");
            }
            assert!(coverage[3] > vertical * 1.7 && coverage[3] < vertical * 2.1);
        }
    }
}
