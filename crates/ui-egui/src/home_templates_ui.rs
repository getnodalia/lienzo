//! The Home screen's templates: finished, layered starting points (a poster, a postcard, a
//! wallpaper…) shown on the Creator Home's tray, where clicking one runs `file.newFromTemplate`.
//!
//! The templates themselves, their text in English and Spanish, and their thumbnails' source are
//! the engine's (`lienzo_engine::template_cmds`); this file draws their thumbnails and sizes. Each
//! thumbnail is the template built at a small scale and composited once, one per frame, so
//! opening Home never stalls on the whole set.

use std::collections::HashMap;

use egui::{TextureHandle, TextureOptions};
use lienzo_engine::template_cmds::{self, Template};

/// The longest side of a cached thumbnail, in pixels.
const THUMB_SIDE: f32 = 384.0;

/// Thumbnails built so far, by template and by whether its text is Spanish. `None` is a template
/// that would not build: it is not tried again.
#[derive(Clone, Default)]
struct Thumbs(HashMap<(&'static str, bool), Option<TextureHandle>>);

fn spanish() -> bool {
    template_cmds::Lang::parse(crate::i18n::current().code()) == template_cmds::Lang::Es
}

fn lang() -> template_cmds::Lang {
    if spanish() { template_cmds::Lang::Es } else { template_cmds::Lang::En }
}

/// "6 × 4 in" for print sizes, "1080 × 1080 px" for screens.
pub(crate) fn size_label(t: &Template) -> String {
    let number = |v: f32| {
        let rounded = (v * 10.0).round() / 10.0;
        if (rounded - rounded.round()).abs() < f32::EPSILON { format!("{}", rounded.round() as i64) } else { format!("{rounded:.1}") }
    };
    let (w, h) = (t.size.0 as f32, t.size.1 as f32);
    if t.ppi >= 300.0 { format!("{} × {} in", number(w / t.ppi), number(h / t.ppi)) } else { format!("{} × {} px", t.size.0, t.size.1) }
}

/// The template's thumbnail, building one more per call when it is not cached yet.
pub(crate) fn thumbnail(ctx: &egui::Context, t: &'static Template, budget: &mut bool) -> Option<TextureHandle> {
    let key = (t.id, spanish());
    let id = egui::Id::unique("lienzo_template_thumbs");
    let mut thumbs: Thumbs = ctx.data(|d| d.get_temp(id)).unwrap_or_default();
    if let Some(known) = thumbs.0.get(&key) {
        return known.clone();
    }
    if !*budget {
        ctx.request_repaint();
        return None;
    }
    *budget = false;
    let scale = f64::from(THUMB_SIDE) / f64::from(t.size.0.max(t.size.1).max(1));
    let texture = template_cmds::build(t.id, lang(), scale).ok().map(|doc| {
        let img = lienzo_compose::thumbnail(&doc, THUMB_SIDE as u32);
        let image = egui::ColorImage::from_rgba_unmultiplied([img.width as usize, img.height as usize], &img.pixels);
        let opts = TextureOptions { magnification: egui::TextureFilter::Linear, minification: egui::TextureFilter::Linear, ..Default::default() };
        ctx.load_texture(format!("template-{}-{}", t.id, key.1), image, opts)
    });
    thumbs.0.insert(key, texture.clone());
    ctx.data_mut(|d| d.insert_temp(id, thumbs));
    ctx.request_repaint();
    texture
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_read_in_inches_for_print_and_pixels_for_screens() {
        let find = |id: &str| template_cmds::find(id).unwrap();
        assert_eq!(size_label(find("coast-postcard")), "6 × 4 in");
        assert_eq!(size_label(find("business-card")), "3.5 × 2 in");
        assert_eq!(size_label(find("dusk-hills")), "2560 × 1440 px");
    }

    #[test]
    fn every_template_name_has_a_spanish_catalog_entry_that_matches_the_engine() {
        let es = crate::i18n::Lang::from_code("es").unwrap();
        for t in template_cmds::templates() {
            assert_eq!(crate::i18n::tr(es, t.name), t.name_es, "{} is not translated to Spanish", t.id);
        }
        for c in template_cmds::CATEGORIES {
            assert_ne!(crate::i18n::tr(es, c.label), c.label, "{} is not translated to Spanish", c.label);
        }
    }
}
