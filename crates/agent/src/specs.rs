//! The tools as a model reads them: what each does, and what it takes.

use nodalia_assistant::ToolSpec;
use serde_json::{Value, json};

use crate::compose::{MOST_ELEMENTS, SHAPES};
use crate::read::FORMATS;

fn tool(name: &str, description: &str, schema: Value, read_only: bool, visual: bool) -> ToolSpec {
    ToolSpec { name: name.into(), description: description.into(), schema, read_only, visual }
}

fn object(properties: Value, required: &[&str]) -> Value {
    json!({"type": "object", "properties": properties, "required": required})
}

fn words(description: &str) -> Value {
    json!({"type": "string", "description": description})
}

fn number(description: &str) -> Value {
    json!({"type": "number", "description": description})
}

fn box_(description: &str) -> Value {
    json!({"type": "array", "items": {"type": "number"}, "minItems": 4, "maxItems": 4, "description": description})
}

fn element() -> Value {
    let mut kinds = vec!["text"];
    kinds.extend(SHAPES);
    object(
        json!({
            "type": {"type": "string", "enum": kinds, "description": "What to add"},
            "at": box_("[x, y, width, height] in pixels. A text wraps inside this box; a line goes from (x, y) to (x+width, y+height)"),
            "name": words("The layer's name"),
            "fill": json!({"description": "\"#rrggbb\" (or with alpha), or {\"gradient\": [\"#top\", \"#bottom\"], \"angle\": -90, \"style\": \"linear|radial\"}"}),
            "stroke": object(json!({"color": words("\"#rrggbb\""), "width": number("pixels")}), &["color", "width"]),
            "radius": number("Corner radius of a rounded rectangle, pixels"),
            "opacity": number("0 to 100"),
            "blend": words("Blend mode, e.g. \"Multiply\", \"Screen\", \"Overlay\""),
            "shadow": object(json!({"distance": number("pixels"), "size": number("softness, pixels"), "opacity": number("0 to 100"), "color": words("\"#000000\" by default")}), &[]),
            "text": words("The words of a text element; \\n starts a new line"),
            "size": number("Text size in pixels"),
            "font": words("Font family; the two bundled are Inter (body) and Sora (display)"),
            "weight": number("100 to 900"),
            "color": words("Text colour"),
            "align": {"type": "string", "enum": ["left", "center", "right"]},
            "leading": number("Line height in pixels; automatic by default"),
            "tracking": number("Letter spacing in thousandths of an em"),
            "caps": {"type": "boolean", "description": "All capitals"},
            "italic": {"type": "boolean"},
        }),
        &["type", "at"],
    )
}

/// The tools that are Lienzo's own; the command registry's come after them.
pub fn own() -> Vec<ToolSpec> {
    let formats: Vec<&str> = FORMATS.iter().map(|f| f.0).collect();
    vec![
        tool(
            "read_design",
            "The open document: its size, and every layer from the bottom up with its number, name, kind, place, opacity, and the words, font and size of texts.",
            object(json!({}), &[]),
            true,
            false,
        ),
        tool(
            "view_design",
            "Look at the canvas as it is now. Do this after composing, and after any change that can be seen.",
            object(json!({"max_side": number("Longest side of the picture in pixels, 128 to 2048")}), &[]),
            true,
            true,
        ),
        tool(
            "review_design",
            "Check the design for mistakes: text that does not fit its box, runs off the canvas, is too small or too faint to read, or lies on other text.",
            object(json!({}), &[]),
            true,
            false,
        ),
        tool(
            "start_design",
            "Open a new canvas in a new document. Choose a format, or give width and height.",
            object(
                json!({
                    "format": {"type": "string", "enum": formats, "description": "A usual size; width and height override it"},
                    "width": number("pixels"),
                    "height": number("pixels"),
                    "resolution": number("pixels per inch; 72 for screens, 300 for print"),
                    "background": words("\"#rrggbb\", \"white\" or \"transparent\"; white by default"),
                    "name": words("The document's name"),
                }),
                &[],
            ),
            false,
            false,
        ),
        tool(
            "compose",
            "Add the whole design, or a whole part of it, in one call: backgrounds, shapes, lines and texts, from the back to the front. One undo step, all or nothing.",
            object(
                json!({
                    "elements": {"type": "array", "maxItems": MOST_ELEMENTS, "items": element(), "description": "Back to front"},
                    "remove": {"type": "array", "items": {"type": "integer"}, "description": "Layer numbers to delete first, to redo part of the design"},
                }),
                &["elements"],
            ),
            false,
            false,
        ),
    ]
}
