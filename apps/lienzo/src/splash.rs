//! The loading banner: Lienzo's icon beside Van Gogh's *Wheat Field with Cypresses* while the
//! window gets ready. The Nodalia apps share it (`nodalia-splash`).

use lienzo_engine::prefs::Preferences;
use lienzo_ui_egui::theme::Tokens;
use nodalia_splash::{Colors, Splash};

const BACKDROP: &[u8] = include_bytes!("../../../assets/splash/lienzo.jpg");
/// Who painted the picture, as the banner prints it.
const CREDIT: &str = "Vincent van Gogh, 1889";

/// The banner in the saved theme and language, or `None` when it was switched off. A missing or
/// unreadable settings file keeps the defaults.
pub fn banner(ctx: &egui::Context, prefs_file: Option<&std::path::Path>) -> Option<Splash> {
    let prefs: Preferences = prefs_file.and_then(|p| std::fs::read_to_string(p).ok()).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    if !prefs.general.show_loading_banner {
        return None;
    }
    let (t, status) = Tokens::for_loading(&prefs.interface, ctx.system_theme());
    let colors = Colors::new(t.chrome, t.card, t.text, t.text_dim, t.accent, t.separator);
    let icon = crate::app_icon::app_icon().picture(256);
    let mut splash = Splash::new("Lienzo", env!("CARGO_PKG_VERSION"), colors).with_status(&status).with_backdrop_jpeg(BACKDROP).with_credit(CREDIT);
    if icon.width > 0 && icon.height > 0 {
        splash = splash.with_icon_rgba(icon.rgba, icon.width, icon.height);
    }
    splash = splash.with_home(
        prefs_file.and_then(|p| Some(p.parent()?.to_path_buf())),
        &["preferences.json"],
        lienzo_ui_egui::i18n::Lang::from_pref(&prefs.interface.language).code(),
    );
    // Preferences: keep the banner at least this long.
    if let Some(seconds) = prefs.general.loading_banner_stay.trim_start_matches("stay").parse::<u64>().ok().filter(|s| *s > 0) {
        splash = splash.with_min_visible(std::time::Duration::from_secs(seconds.min(10)));
    }
    Some(splash)
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_banner_shows_until_it_is_switched_off() {
        let ctx = egui::Context::default();
        assert!(super::banner(&ctx, None).is_some());
        let file = std::env::temp_dir().join(format!("lienzo-splash-{}.json", std::process::id()));
        std::fs::write(&file, r#"{"general": {"showLoadingBanner": false}}"#).unwrap();
        assert!(super::banner(&ctx, Some(&file)).is_none());
        let _ = std::fs::remove_file(file);
    }
}
