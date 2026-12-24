//! `compose`: a whole design in one call, built from the same commands the tools in the window run.

use lienzo_doc::LayerId;
use serde_json::{Value, json};

use crate::{Editor, NO_DOCUMENT, args};

/// The most elements one call adds.
pub const MOST_ELEMENTS: usize = 200;
/// Shape elements an agent can ask for.
pub const SHAPES: [&str; 4] = ["rect", "rounded", "ellipse", "line"];
/// The largest text in pixels.
const LARGEST_TEXT: f64 = 4000.0;

impl Editor<'_> {
    pub(crate) fn compose(&mut self, input: &Value) -> Result<Value, String> {
        let dpi = f64::from(self.session.active().ok_or(NO_DOCUMENT)?.doc.resolution_dpi);
        let elements = args::list(input, "elements", MOST_ELEMENTS)?;
        let remove = args::list(input, "remove", MOST_ELEMENTS)?;
        if elements.is_empty() && remove.is_empty() {
            return Err("`elements` is empty: say what to add".into());
        }
        for id in remove {
            let id = id.as_u64().ok_or("`remove` holds layer numbers, from read_design")?;
            if self.session.active().is_none_or(|d| d.doc.layer(LayerId(id)).is_none()) {
                return Err(format!("there is no layer {id}"));
            }
            self.exec("layer.select", json!({ "layer": id }))?;
            self.exec("layer.delete.layer", json!({}))?;
        }
        let mut added = Vec::new();
        for (i, element) in elements.iter().enumerate() {
            let made = self.element(element, dpi).map_err(|e| format!("element {}: {e}", i + 1))?;
            added.push(made);
        }
        Ok(json!({ "added": added, "removed": remove.len() }))
    }

    fn element(&mut self, e: &Value, dpi: f64) -> Result<Value, String> {
        let kind = args::text(e, "type")?.ok_or("`type` is missing")?;
        let at = args::rect(e, "at")?.ok_or("`at` is missing: [x, y, width, height]")?;
        let layer = if kind == "text" { self.add_text(e, at, dpi)? } else { self.add_shape(kind, e, at)? };
        self.finish(e, layer)?;
        Ok(json!({ "layer": layer, "type": kind }))
    }

    fn add_shape(&mut self, kind: &str, e: &Value, [x, y, w, h]: [f64; 4]) -> Result<u64, String> {
        let mut params = match kind {
            "rect" => json!({"kind": "rect", "rect": [x, y, w, h]}),
            "rounded" => {
                let radius = args::number(e, "radius", 0.0, args::FARTHEST)?.unwrap_or_else(|| (w.min(h) / 8.0).min(48.0));
                json!({"kind": "roundedRect", "rect": [x, y, w, h], "radii": radius})
            }
            "ellipse" => json!({"kind": "ellipse", "rect": [x, y, w, h]}),
            "line" => {
                let weight = e.get("stroke").and_then(|s| args::number(s, "width", 0.1, 500.0).ok().flatten()).unwrap_or(2.0);
                json!({"kind": "line", "from": [x, y], "to": [x + w, y + h], "weight": weight})
            }
            other => return Err(format!("`type` is `{other}`; use text, rect, rounded, ellipse or line")),
        };
        params["fill"] = fill(e)?;
        if kind != "line" {
            params["stroke"] = stroke(e)?;
        } else if params["fill"].is_null() {
            params["fill"] = e.get("stroke").and_then(|s| s.get("color")).cloned().unwrap_or_else(|| json!("#000000"));
        }
        if let Some(name) = args::text(e, "name")? {
            params["name"] = json!(name);
        }
        let made = self.exec("shape.create", params)?;
        made.get("layer").and_then(Value::as_u64).ok_or_else(|| "no layer was made".into())
    }

    fn add_text(&mut self, e: &Value, at: [f64; 4], dpi: f64) -> Result<u64, String> {
        let words = args::text(e, "text")?.filter(|t| !t.trim().is_empty()).ok_or("a text element needs `text`")?;
        let size = args::number(e, "size", 1.0, LARGEST_TEXT)?.ok_or("a text element needs `size`, in pixels")?;
        // Text sizes are points: convert, so the design is in pixels at any resolution.
        let points = 72.0 / dpi.max(1.0);
        let mut params = json!({
            "text": words,
            "box": at,
            "size": size * points,
            "color": args::color(e, "color")?.unwrap_or("#000000"),
            "font": args::text(e, "font")?.unwrap_or("Inter"),
            "weight": args::number(e, "weight", 100.0, 900.0)?.unwrap_or(400.0),
            "align": args::text(e, "align")?.unwrap_or("left"),
            "italic": args::flag(e, "italic")?.unwrap_or(false),
            "caps": if args::flag(e, "caps")?.unwrap_or(false) { "all" } else { "normal" },
        });
        if let Some(t) = args::number(e, "tracking", -500.0, 5000.0)? {
            params["tracking"] = json!(t);
        }
        if let Some(l) = args::number(e, "leading", 1.0, LARGEST_TEXT * 2.0)? {
            params["leading"] = json!(l * points);
        }
        if let Some(name) = args::text(e, "name")? {
            params["name"] = json!(name);
        }
        let made = self.exec("type.create", params)?;
        made.get("layer").and_then(Value::as_u64).ok_or_else(|| "no layer was made".into())
    }

    /// Opacity, blend mode and shadow, which every element can have.
    fn finish(&mut self, e: &Value, layer: u64) -> Result<(), String> {
        let mut props = json!({ "layer": layer });
        let mut changed = false;
        if let Some(opacity) = args::number(e, "opacity", 0.0, 100.0)? {
            props["opacity"] = json!(opacity / 100.0);
            changed = true;
        }
        if let Some(blend) = args::text(e, "blend")? {
            props["blend"] = json!(blend);
            changed = true;
        }
        if changed {
            self.exec("layer.setProps", props)?;
        }
        if let Some(s) = e.get("shadow").filter(|s| !s.is_null()) {
            if !s.is_object() {
                return Err("`shadow` must be an object".into());
            }
            self.exec("layer.select", json!({ "layer": layer }))?;
            self.exec(
                "layer.layerStyle.dropShadow",
                json!({
                    "color": args::color(s, "color")?.unwrap_or("#000000"),
                    "opacity": args::number(s, "opacity", 0.0, 100.0)?.unwrap_or(25.0),
                    "distance": args::number(s, "distance", 0.0, 2000.0)?.unwrap_or(8.0),
                    "size": args::number(s, "size", 0.0, 2000.0)?.unwrap_or(24.0),
                    "blend": "multiply",
                    "angle": 90,
                    "useGlobalLight": false,
                }),
            )?;
        }
        Ok(())
    }
}

/// `#hex`, or a two-or-more colour gradient.
fn fill(e: &Value) -> Result<Value, String> {
    match e.get("fill") {
        None | Some(Value::Null) => Ok(Value::Null),
        Some(Value::String(c)) => {
            args::check_color(c, "fill")?;
            Ok(json!(c))
        }
        Some(g) if g.get("gradient").is_some() => {
            let stops = args::list(g, "gradient", 8)?;
            if stops.len() < 2 {
                return Err("`gradient` needs at least two colours".into());
            }
            let last = (stops.len() - 1) as f64;
            let mut out = Vec::new();
            for (i, s) in stops.iter().enumerate() {
                let c = s.as_str().ok_or("`gradient` holds colours")?;
                args::check_color(c, "gradient")?;
                out.push(json!([i as f64 / last, c]));
            }
            let angle = args::number(g, "angle", -360.0, 360.0)?.unwrap_or(-90.0);
            let style = args::text(g, "style")?.unwrap_or("linear");
            Ok(json!({"gradient": {"stops": out, "angle": angle, "style": style}}))
        }
        Some(_) => Err("`fill` is a colour, or {\"gradient\": [colours]}".into()),
    }
}

fn stroke(e: &Value) -> Result<Value, String> {
    let Some(s) = e.get("stroke").filter(|s| !s.is_null()) else { return Ok(Value::Null) };
    let color = args::color(s, "color")?.ok_or("`stroke` needs a `color`")?;
    let width = args::number(s, "width", 0.1, 500.0)?.ok_or("`stroke` needs a `width` in pixels")?;
    Ok(json!({"width": width, "color": color, "align": "center"}))
}
