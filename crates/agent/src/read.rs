//! Starting a canvas and reading what is on it.

use lienzo_doc::{Document, Layer, LayerContent};
use lienzo_geom::Rect;
use serde_json::{Value, json};

use crate::{Editor, NO_DOCUMENT, args};

/// Name, width, height and pixels per inch of the usual sizes.
pub const FORMATS: [(&str, u32, u32, f64); 10] = [
    ("square", 1080, 1080, 72.0),
    ("portrait", 1080, 1350, 72.0),
    ("story", 1080, 1920, 72.0),
    ("landscape", 1920, 1080, 72.0),
    ("thumbnail", 1280, 720, 72.0),
    ("web_banner", 1500, 500, 72.0),
    ("a4", 2480, 3508, 300.0),
    ("a3", 3508, 4961, 300.0),
    ("poster", 1800, 2700, 300.0),
    ("business_card", 1050, 600, 300.0),
];

/// The most layers an answer lists.
const MOST_LISTED: usize = 400;

impl Editor<'_> {
    pub(crate) fn start_design(&mut self, input: &Value) -> Result<Value, String> {
        let preset = match args::text(input, "format")? {
            None => FORMATS.first().copied(),
            Some(name) => Some(FORMATS.iter().find(|f| f.0 == name).copied().ok_or_else(|| format!("no format `{name}`"))?),
        };
        let (_, w, h, ppi) = preset.ok_or("no format")?;
        let width = args::number(input, "width", 1.0, 30_000.0)?.map_or(w, |n| n.round() as u32);
        let height = args::number(input, "height", 1.0, 30_000.0)?.map_or(h, |n| n.round() as u32);
        let resolution = args::number(input, "resolution", 1.0, 2400.0)?.unwrap_or(ppi);
        let background = args::text(input, "background")?.unwrap_or("white");
        if !matches!(background, "white" | "transparent") {
            args::check_color(background, "background")?;
        }
        let name = args::text(input, "name")?.unwrap_or("Design");
        self.exec("file.new", json!({"width": width, "height": height, "resolution": resolution, "background": background, "name": name}))?;
        self.read_design()
    }

    pub(crate) fn read_design(&mut self) -> Result<Value, String> {
        let state = self.session.active().ok_or(NO_DOCUMENT)?;
        let doc = state.doc.clone();
        let mut layers = Vec::new();
        list(&doc, &doc.layers, 0, &mut layers);
        Ok(json!({
            "name": doc.name,
            "width": doc.size.width,
            "height": doc.size.height,
            "resolution": doc.resolution_dpi,
            "selected_layer": state.active_layer.map(|l| l.0),
            "has_selection": doc.selection.is_some(),
            "layers": layers,
        }))
    }
}

/// Where a layer's pixels are, if it has any of its own.
pub fn bounds_of(layer: &Layer) -> Option<Rect> {
    let r = match &layer.content {
        LayerContent::Text(t) => t.cache.as_ref().map(|c| c.content_bounds()),
        LayerContent::Shape(s) => s.cache.as_ref().map(|c| c.content_bounds()),
        _ => layer.surface().map(|s| s.content_bounds()),
    }?;
    (!r.is_empty()).then_some(r)
}

/// Lists a layer tree bottom up, `depth` steps in.
fn list(doc: &Document, layers: &[Layer], depth: usize, out: &mut Vec<Value>) {
    for l in layers {
        if out.len() >= MOST_LISTED || depth > 32 {
            return;
        }
        let mut v = json!({
            "layer": l.id.0,
            "name": l.name,
            "kind": l.content.kind_name(),
            "visible": l.visible,
            "opacity": (l.opacity * 100.0).round(),
            "blend": l.blend.label(),
        });
        if depth > 0 {
            v["inside_group_depth"] = json!(depth);
        }
        if let Some(r) = bounds_of(l) {
            v["at"] = json!([r.x0, r.y0, r.width(), r.height()]);
        }
        if let LayerContent::Text(t) = &l.content {
            v["text"] = json!(t.text);
            if let Some(run) = t.runs.first() {
                v["font"] = json!(run.style.font_family);
                v["weight"] = json!(run.style.weight);
                v["size"] = json!((f64::from(run.style.size_pt) * f64::from(doc.resolution_dpi) / 72.0).round());
            }
        }
        out.push(v);
        if let LayerContent::Group(g) = &l.content {
            list(doc, &g.children, depth + 1, out);
        }
    }
}
