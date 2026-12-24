//! The Lienzo brand mark at the left of the title bar: the app icon, where
//! Photoshop shows its "Ps" tile. It is drawn at the size it is shown, so it stays crisp
//! in the title bar on any display scale.

use egui::{Color32, Context, Id, Rect, TextureHandle, Ui, pos2};

/// The icon at `points`, made once per size and kept in the context.
fn texture(ctx: &Context, points: f32) -> Option<TextureHandle> {
    nodalia_app_icon::texture(ctx, &nodalia_app_icon::apps::LIENZO, nodalia_app_icon::Style::Face, points)
}

/// Where the mark was painted this frame (tests and screenshots).
fn rect_id() -> Id {
    Id::unique("lienzo-brand-mark-rect")
}

/// Paint the mark into `r` (square).
pub fn paint_mark(ui: &Ui, r: Rect) {
    paint_mark_on(ui.painter(), r);
}

/// [`paint_mark`] with a painter (the creator suite's Home screen hands one over).
pub fn paint_mark_on(painter: &egui::Painter, r: Rect) {
    let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    if let Some(texture) = texture(painter.ctx(), r.width()) {
        painter.image(texture.id(), r, uv, Color32::WHITE);
    }
    painter.ctx().data_mut(|d| d.insert_temp(rect_id(), r));
}

/// The rect the mark was last painted into.
#[cfg(test)]
pub fn mark_rect(ctx: &Context) -> Option<Rect> {
    ctx.data(|d| d.get_temp(rect_id()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_icon_is_drawn_at_the_size_it_is_shown() {
        let ctx = Context::default();
        for points in [20.0, 96.0] {
            assert_eq!(texture(&ctx, points).map(|t| t.size()), Some([points as usize; 2]));
        }
    }

    #[test]
    fn the_title_bar_paints_the_icon_from_one_cached_texture() {
        let ctx = Context::default();
        crate::LienzoApp::setup_context(&ctx, crate::theme::ThemeKind::ALL[0]);
        let mut app = crate::LienzoApp::new(lienzo_engine::Session::new(), crate::Services::default());
        // The system title bar hides the in-app mark (the OS draws its own icon), so paint the
        // app-drawn bar here.
        app.custom_titlebar = true;
        let mut frame = || {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| crate::panels::title_bar(&mut app, ui));
            let side = mark_rect(&ctx).map_or(0, |r| r.width() as usize);
            let uploads = out.textures_delta.set.values().flat_map(|d| d.iter()).filter(|d| d.image.size() == [side; 2]).count();
            out.textures_delta.clear();
            uploads
        };
        assert_eq!(frame(), 1, "uploaded on first use");
        assert_eq!(frame(), 0, "then reused");
        assert!(mark_rect(&ctx).is_some());
    }
}
