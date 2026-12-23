//! What an AI agent works with in Lienzo.
//!
//! One [`Editor`] over a [`Session`] serves both doors: the chat panel in the window and the MCP
//! clients that reach it. The tools sit on the command registry a person's clicks go through; on
//! top of it are the few that make a whole design practical: start a canvas, lay down every
//! background, shape and text in one call, look at the picture and check it. Every call that
//! changes something is one undo step or nothing at all.
//!
//! Files are the person's: no tool here opens, saves, exports or reads a path.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

use lienzo_engine::{EngineError, Session};
use nodalia_assistant::commands;
use nodalia_assistant::{Host, Image, Lang, ToolOutput, ToolSpec};
use serde_json::{Value, json};

mod args;
mod compose;
mod guide;
mod read;
mod registry;
mod review;
mod specs;

/// The longest side of the picture an agent looks at.
const VIEW_SIDE: u32 = 1280;

/// An agent's hands on the open document.
pub struct Editor<'a> {
    pub(crate) session: &'a mut Session,
    lang: Lang,
}

impl<'a> Editor<'a> {
    pub fn new(session: &'a mut Session, lang: Lang) -> Self {
        Editor { session, lang }
    }

    /// Runs one engine command, with its error as text.
    pub(crate) fn exec(&mut self, id: &str, params: Value) -> Result<Value, String> {
        self.session.execute(id, params).map_err(|e| e.to_string())
    }

    /// The open document's picture, at most `side` pixels on its long side, as PNG.
    fn picture(&self, side: u32) -> Result<Vec<u8>, String> {
        let state = self.session.active().ok_or(NO_DOCUMENT)?;
        let img = lienzo_compose::thumbnail(&state.doc, side);
        let image = lienzo_codecs::Image::from_u8(img.width, img.height, lienzo_codecs::ChannelLayout::Rgba, img.pixels).map_err(|e| e.to_string())?;
        lienzo_codecs::encode(&image, lienzo_codecs::Format::Png, &Default::default()).map_err(|e| e.to_string())
    }

    fn read(&mut self, tool: &str, input: &Value) -> Result<Value, String> {
        match tool {
            "read_design" => self.read_design(),
            "review_design" => self.review_design(),
            "list_commands" => commands::call(self, tool, input).unwrap_or_else(|| Err(unknown(tool))),
            _ => Err(unknown(tool)),
        }
    }

    /// Runs a tool that changes the document. A change to the open one is one undo step.
    fn change(&mut self, tool: &str, input: &Value) -> Result<Value, String> {
        match tool {
            "start_design" => self.start_design(input),
            "compose" => self.one_step(|e| e.compose(input)),
            "run_command" | "run_commands" => {
                let ids = registry::called_ids(input);
                if ids.iter().any(|id| registry::switches_document(id)) {
                    if tool == "run_commands" {
                        return Err("a command that opens or switches documents runs on its own, with run_command".into());
                    }
                    return commands::call(self, tool, input).unwrap_or_else(|| Err(unknown(tool)));
                }
                self.one_step(|e| commands::call(e, tool, input).unwrap_or_else(|| Err(unknown(tool))))
            }
            _ => Err(unknown(tool)),
        }
    }

    fn one_step(&mut self, f: impl FnOnce(&mut Editor) -> Result<Value, String>) -> Result<Value, String> {
        if self.session.active().is_none() {
            return f(self);
        }
        let lang = self.lang;
        self.session.as_one_step("Assistant", |s| f(&mut Editor::new(s, lang)).map_err(EngineError::Other)).map_err(|e| format!("{e}. Nothing was changed."))
    }
}

/// What an agent is told when nothing is open.
pub(crate) const NO_DOCUMENT: &str = "no document is open: start one with start_design";

fn unknown(tool: &str) -> String {
    format!("there is no tool called `{tool}`")
}

impl Host for Editor<'_> {
    fn app_name(&self) -> &str {
        "Lienzo"
    }

    fn guide(&self) -> String {
        guide::GUIDE.into()
    }

    fn context(&mut self) -> Result<Value, String> {
        if self.session.active().is_none() {
            return Ok(json!({ "document": NO_DOCUMENT }));
        }
        Ok(json!({ "document": self.read_design()? }))
    }

    fn tools(&self) -> Vec<ToolSpec> {
        let mut all = specs::own();
        all.extend(commands::tools("Lienzo", registry::EXAMPLE));
        all
    }

    fn call(&mut self, tool: &str, input: &Value) -> Result<Value, String> {
        let read_only = self.tools().iter().any(|t| t.name == tool && t.read_only);
        if read_only { self.read(tool, input) } else { self.change(tool, input) }
    }

    fn call_rich(&mut self, tool: &str, input: &Value) -> Result<ToolOutput, String> {
        if tool == "view_design" {
            let side = args::number(input, "max_side", 128.0, 2048.0)?.map_or(VIEW_SIDE, |n| n as u32);
            let png = self.picture(side)?;
            let mut out = ToolOutput::from(json!({ "shown": "the whole canvas" }));
            out.images.push(Image::png(&png));
            return Ok(out);
        }
        self.call(tool, input).map(ToolOutput::from)
    }

    fn review(&mut self) -> Option<String> {
        let found = self.findings().ok()?;
        (!found.is_empty()).then(|| found.iter().map(|f| format!("- {f}")).collect::<Vec<_>>().join("\n"))
    }

    fn describe(&self, tool: &str, input: &Value) -> Option<String> {
        guide::describe(self.lang, tool, input)
    }

    fn suggestions(&self, lang: Lang) -> Vec<String> {
        guide::suggestions(lang)
    }

    fn undo_depth(&mut self) -> usize {
        self.session.active().map_or(0, |d| d.history.past_len())
    }

    fn undo(&mut self, steps: usize) -> Result<(), String> {
        for _ in 0..steps {
            if !self.session.undo() {
                return Err("the undo history does not go back that far".into());
            }
        }
        Ok(())
    }
}
