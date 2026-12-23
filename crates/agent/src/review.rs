//! What is wrong with a design, found before the person has to.

use std::sync::Arc;

use lienzo_doc::{Document, Layer, LayerContent, LayerId};
use lienzo_geom::Rect;
use serde_json::{Value, json};

use crate::read::bounds_of;
use crate::{Editor, NO_DOCUMENT};

/// Findings of one kind named before the rest are counted.
const NAMED: usize = 6;
/// Text below this share of the canvas's short side is hard to read.
const SMALLEST: f64 = 0.017;
/// The WCAG contrast that large text needs.
const CONTRAST: f64 = 3.0;
/// Longest side of the picture used to judge contrast.
const SAMPLE_SIDE: u32 = 480;

struct Text {
    id: LayerId,
    name: String,
    rect: Rect,
    size_px: f64,
    color: [f32; 3],
}

impl Editor<'_> {
    pub(crate) fn review_design(&mut self) -> Result<Value, String> {
        Ok(json!({ "findings": self.findings()? }))
    }

    pub(crate) fn findings(&mut self) -> Result<Vec<String>, String> {
        let doc = self.session.active().ok_or(NO_DOCUMENT)?.doc.clone();
        let mut texts = Vec::new();
        collect(&doc, &doc.layers, 0, &mut texts);
        let mut out = Vec::new();
        out.extend(named(self.overflows(&texts)));
        out.extend(named(outside(&doc, &texts)));
        out.extend(named(tiny(&doc, &texts)));
        out.extend(named(faint(&doc, &texts)));
        out.extend(named(on_each_other(&texts)));
        Ok(out)
    }

    fn overflows(&mut self, texts: &[Text]) -> Vec<String> {
        let mut out = Vec::new();
        for t in texts {
            let Ok(info) = self.exec("type.info", json!({ "layer": t.id.0 })) else { continue };
            let length = info.get("text").and_then(Value::as_str).map_or(0, |s| s.chars().count() as u64);
            let shown = info.get("lines").and_then(Value::as_array).and_then(|l| l.last()).and_then(|l| l.get("end")).and_then(Value::as_u64);
            if info.get("shape").is_some_and(|s| s.get("Box").is_some()) && shown.is_none_or(|end| end < length) {
                out.push(format!(
                    "Text `{}` (layer {}) does not fit its box: some of it is not shown. Make the box bigger or the text smaller.",
                    t.name, t.id.0
                ));
            }
        }
        out
    }
}

fn collect(doc: &Document, layers: &[Layer], depth: usize, out: &mut Vec<Text>) {
    for l in layers {
        if !l.visible || depth > 32 {
            continue;
        }
        match &l.content {
            LayerContent::Group(g) => collect(doc, &g.children, depth + 1, out),
            LayerContent::Text(t) => {
                let (Some(rect), Some(run)) = (bounds_of(l), t.runs.first()) else { continue };
                let c = run.style.color.to_rgb();
                out.push(Text {
                    id: l.id,
                    name: l.name.clone(),
                    rect,
                    size_px: f64::from(run.style.size_pt) * f64::from(doc.resolution_dpi) / 72.0,
                    color: [c[0], c[1], c[2]],
                });
            }
            _ => {}
        }
    }
}

fn named(mut found: Vec<String>) -> Vec<String> {
    let more = found.len().saturating_sub(NAMED);
    found.truncate(NAMED);
    if more > 0
        && let Some(last) = found.last_mut()
    {
        last.push_str(&format!(" (and {more} more like it)"));
    }
    found
}

fn outside(doc: &Document, texts: &[Text]) -> Vec<String> {
    let canvas = doc.bounds();
    texts
        .iter()
        .filter(|t| t.rect.x0 < canvas.x0 || t.rect.y0 < canvas.y0 || t.rect.x1 > canvas.x1 || t.rect.y1 > canvas.y1)
        .map(|t| format!("Text `{}` (layer {}) runs off the canvas.", t.name, t.id.0))
        .collect()
}

fn tiny(doc: &Document, texts: &[Text]) -> Vec<String> {
    let short = f64::from(doc.size.width.min(doc.size.height));
    texts
        .iter()
        .filter(|t| t.size_px < short * SMALLEST)
        .map(|t| format!("Text `{}` (layer {}) is only {:.0} px on a {short:.0} px canvas: hard to read.", t.name, t.id.0, t.size_px))
        .collect()
}

fn on_each_other(texts: &[Text]) -> Vec<String> {
    let mut out = Vec::new();
    for (i, a) in texts.iter().enumerate() {
        for b in texts.iter().skip(i + 1) {
            let shared = a.rect.intersect(&b.rect);
            if shared.is_empty() {
                continue;
            }
            let area = |r: Rect| u64::from(r.width()) * u64::from(r.height());
            if area(shared) * 5 > area(a.rect).min(area(b.rect)) {
                out.push(format!("Texts `{}` and `{}` (layers {} and {}) lie on each other.", a.name, b.name, a.id.0, b.id.0));
            }
        }
    }
    out
}

/// Text too close in lightness to what is behind it.
fn faint(doc: &Arc<Document>, texts: &[Text]) -> Vec<String> {
    if texts.is_empty() {
        return Vec::new();
    }
    let mut behind = (**doc).clone();
    for t in texts {
        if let Some(l) = behind.layer_mut(t.id) {
            l.visible = false;
        }
    }
    let img = lienzo_compose::thumbnail(&behind, SAMPLE_SIDE);
    let (sx, sy) = (f64::from(img.width) / f64::from(doc.size.width.max(1)), f64::from(img.height) / f64::from(doc.size.height.max(1)));
    let mut out = Vec::new();
    for t in texts {
        let x0 = ((f64::from(t.rect.x0) * sx).floor().max(0.0) as u32).min(img.width);
        let y0 = ((f64::from(t.rect.y0) * sy).floor().max(0.0) as u32).min(img.height);
        let x1 = ((f64::from(t.rect.x1) * sx).ceil().max(0.0) as u32).min(img.width);
        let y1 = ((f64::from(t.rect.y1) * sy).ceil().max(0.0) as u32).min(img.height);
        let (mut sum, mut n) = (0.0, 0u32);
        for y in y0..y1 {
            for x in x0..x1 {
                let at = (y as usize * img.width as usize + x as usize) * 4;
                let Some(px) = img.pixels.get(at..at + 4) else { continue };
                let channel = |i: usize| f32::from(px.get(i).copied().unwrap_or(0)) / 255.0;
                sum += luminance([channel(0), channel(1), channel(2)]);
                n += 1;
            }
        }
        if n == 0 {
            continue;
        }
        let (a, b) = (sum / f64::from(n), luminance(t.color));
        let ratio = (a.max(b) + 0.05) / (a.min(b) + 0.05);
        if ratio < CONTRAST {
            out.push(format!(
                "Text `{}` (layer {}) is faint against what is behind it (contrast {ratio:.1}, at least {CONTRAST:.0} is needed).",
                t.name, t.id.0
            ));
        }
    }
    out
}

fn luminance(c: [f32; 3]) -> f64 {
    let linear = |v: f32| {
        let v = f64::from(v);
        if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * linear(c[0]) + 0.7152 * linear(c[1]) + 0.0722 * linear(c[2])
}
