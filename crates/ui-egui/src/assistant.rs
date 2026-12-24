//! The AI assistant in the window: the suite's shared chat (`nodalia-assistant`, from
//! nodalia-design `packages/assistant`) working through Lienzo's agent tools (`lienzo-agent`).
//!
//! The component draws the title bar's button, the panel and the Preferences page, keeps the
//! person's provider, model and key, and runs the loop with the model. `lienzo-agent` is what the
//! model can do to a document. This file puts them in the window, and answers the person's own
//! agents over MCP when they allowed it in Preferences: both work on the same document, on screen.
//!
//! Desktop only: a browser build has no keychain and no sockets.

use std::sync::Arc;

use lienzo_agent::Editor;
use nodalia_assistant::{Assistant, Host, Lang};

use crate::LienzoApp;
use crate::theme::{self, Tokens};

/// The section of Preferences that holds the assistant's choices.
pub const SECTION: &str = "assistant";

/// The window's assistant. It is made on the first frame after [`LienzoApp::enable_assistant`]:
/// making one reads the person's saved choices and asks the keychain, which tests, snapshots and
/// other hosts must not do.
#[derive(Default)]
pub struct Runtime {
    wanted: bool,
    assistant: Option<Assistant>,
}

impl LienzoApp {
    /// Turn on the assistant (the desktop host does).
    pub fn enable_assistant(&mut self) {
        self.assistant_rt.wanted = true;
    }

    /// Use this assistant instead of one with the person's saved choices.
    pub fn set_assistant(&mut self, assistant: Assistant) {
        self.assistant_rt.assistant = Some(assistant);
    }

    /// The assistant, once there is one.
    pub fn assistant(&mut self) -> Option<&mut Assistant> {
        self.assistant_rt.assistant.as_mut()
    }

    pub(crate) fn assistant_present(&self) -> bool {
        self.assistant_rt.assistant.is_some()
    }

    /// Whether the window offers the chat: the person did not turn it off.
    pub(crate) fn assistant_offered(&self) -> bool {
        self.assistant_rt.assistant.as_ref().is_some_and(|a| a.settings.enabled)
    }

    /// Runs `f` with the assistant and its hands on the session. The assistant lives in the app
    /// and its host borrows the app, so it is taken out for the duration.
    fn with_assistant<R>(&mut self, f: impl FnOnce(&mut Assistant, &mut dyn Host) -> R) -> Option<R> {
        let mut assistant = self.assistant_rt.assistant.take()?;
        assistant.lang = self.assistant_lang();
        let mut editor = Editor::new(&mut self.session, assistant.lang);
        let result = f(&mut assistant, &mut editor);
        self.assistant_rt.assistant = Some(assistant);
        // A tool may have opened or closed a document after this frame's views were made, and
        // the panels drawn next read the view of the active one.
        self.sync_views();
        Some(result)
    }

    fn assistant_lang(&self) -> Lang {
        Lang::from_code(crate::i18n::Lang::from_pref(&self.session.prefs().interface.language).code())
    }

    /// Once a frame, also while the window is hidden: makes the assistant when it is wanted, runs
    /// the model's pending tool calls, moves its answer along and answers the person's own agents.
    pub(crate) fn tick_assistant(&mut self, ctx: &egui::Context) {
        if self.assistant_rt.wanted && self.assistant_rt.assistant.is_none() {
            let wake = {
                let ctx = ctx.clone();
                Arc::new(move || {
                    ctx.request_repaint();
                    ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaintWhileHidden);
                })
            };
            self.assistant_rt.assistant = Some(Assistant::for_app("lienzo", wake).reachable_as("lienzo", env!("CARGO_PKG_VERSION")));
        }
        if self.with_assistant(|a, host| a.poll(host)).unwrap_or(false) {
            ctx.request_repaint();
        }
    }

    /// The title bar's button, which opens and closes the chat.
    pub(crate) fn assistant_button(&mut self, ui: &mut egui::Ui, side: f32) {
        if !self.assistant_offered() {
            return;
        }
        let look = look(ui.ctx());
        let lang = self.assistant_lang();
        let Some(a) = self.assistant_rt.assistant.as_mut() else { return };
        a.lang = lang;
        let label = a.lang.t("Assistant");
        nodalia_assistant::ui::button_sized(ui, &look, a, side).on_hover_text(label);
    }

    /// The chat, docked at the window's edge, outside the panels.
    pub(crate) fn assistant_panel(&mut self, ui: &mut egui::Ui) {
        if !self.assistant_offered() || !self.assistant().is_some_and(|a| a.open) {
            return;
        }
        let look = look(ui.ctx());
        let width = nodalia_assistant::ui::PANEL_WIDTH;
        let panel = egui::Panel::right("assistant-panel").resizable(false).exact_size(width).frame(egui::Frame::NONE);
        let outcome = panel.show(ui, |ui| self.with_assistant(|a, host| nodalia_assistant::ui::panel(ui, &look, a, host))).inner;
        if outcome.is_some_and(|o| o.open_preferences) {
            crate::prefs_ui::open_preferences(self, SECTION);
        }
    }

    /// The Assistant section of Preferences. Its choices are the suite's, kept as they are made.
    pub(crate) fn assistant_preferences(&mut self, ui: &mut egui::Ui) {
        let look = look(ui.ctx());
        let lang = self.assistant_lang();
        if let Some(a) = self.assistant_rt.assistant.as_mut() {
            a.lang = lang;
            nodalia_assistant::ui::preferences_page(ui, &look, a, "Lienzo");
        }
    }

    /// Opens or closes the chat; turned off in Preferences, shows the section that turns it on.
    pub(crate) fn toggle_assistant(&mut self) -> Result<bool, String> {
        let Some(a) = self.assistant_rt.assistant.as_mut() else { return Err("the assistant is not available here".into()) };
        if !a.settings.enabled {
            crate::prefs_ui::open_preferences(self, SECTION);
            return Ok(false);
        }
        a.open = !a.open;
        Ok(a.open)
    }
}

/// Lienzo's colours and faces, in the shape the suite's components take.
fn look(ctx: &egui::Context) -> nodalia_theme::office::Look {
    let t = Tokens::get(ctx);
    let suite = t.creator().unwrap_or_else(|| {
        let mode = if ctx.global_style().visuals.dark_mode { nodalia_theme::Mode::Dark } else { nodalia_theme::Mode::Light };
        nodalia_theme::creator::Look::new(theme::palette(mode))
    });
    nodalia_theme::office::Look::new(suite.palette).with_bold(suite.strong)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_document_opened_by_a_tool_has_its_view_before_the_panels_are_drawn() {
        let mut app = LienzoApp::new(lienzo_engine::Session::new(), crate::Services::default());
        app.set_assistant(Assistant::with_settings(Default::default(), Arc::new(|| {})));
        for _ in 0..2 {
            let input = serde_json::json!({"width": 100, "height": 100});
            let made = app.with_assistant(|_, host| host.call("start_design", &input));
            assert!(made.is_some_and(|r| r.is_ok()));
            let active = app.session.active_index().map(|i| i + 1);
            assert!(active.is_some_and(|n| app.ui.views.len() >= n), "views: {}, documents: {active:?}", app.ui.views.len());
        }
    }
}
