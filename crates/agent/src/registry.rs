//! Lienzo's commands as an agent finds and runs them, and what of them stays with the person.

use nodalia_assistant::commands::{Command, Commands};
use serde_json::Value;

use crate::Editor;

/// A batch in Lienzo's own commands.
pub const EXAMPLE: &str = r##"[{"command": "layer.select", "params": {"layer": 4}}, {"command": "layer.layerStyle.stroke", "params": {"color": "#ffffff", "size": 6}}, {"command": "layer.setProps", "params": {"layer": 4, "opacity": 0.9}}]"##;

/// Command families that are the person's: files, exports, the clipboard, plug-ins, recorded
/// actions and the program's own settings. `*` at the end is a prefix.
const FORBIDDEN: &[&str] = &[
    "file.*",
    "actions.*",
    "plugin.*",
    "help.*",
    "updates.*",
    "tool.*",
    "variables.*",
    "cloneSource.*",
    "history.*",
    "edit.undo",
    "edit.redo",
    "edit.cut",
    "edit.copy*",
    "edit.paste*",
    "edit.presets.*",
    "brush.presets.import*",
    "swatches.import",
    "swatches.export",
    "pattern.import",
    "pattern.export",
    "gradient.presets.importGrd",
    "layer.quickExport*",
    "layer.exportAs",
    "layer.smartObjects.*",
    "layer.videoLayers.*",
    "measurementLog.*",
    "edit.colorSettings",
    "jobs.cancel",
];

/// The `file.*` commands an agent may run: they make documents from nothing, and read the list of
/// starter templates.
const MAKES: [&str; 3] = ["file.new", "file.newFromTemplate", "file.templates"];

/// Commands that open, close or switch documents: they run on their own, outside one undo step.
const SWITCHES: [&str; 4] = ["file.new", "file.newFromTemplate", "image.duplicate", "document.activate"];

/// Parameters that name a file or a folder when they are text.
const FILE_KEYS: [&str; 8] = ["path", "paths", "dir", "folder", "file", "files", "mapPath", "output"];
/// What a result says about places on the person's disk.
const PRIVATE_KEYS: [&str; 4] = ["path", "paths", "dir", "sourcePath"];
/// How deep a result is searched for them.
const DEEPEST: usize = 24;

fn forbidden(id: &str) -> bool {
    if MAKES.contains(&id) {
        return false;
    }
    FORBIDDEN.iter().any(|f| match f.strip_suffix('*') {
        Some(prefix) => id.starts_with(prefix),
        None => id == *f,
    })
}

pub fn switches_document(id: &str) -> bool {
    SWITCHES.contains(&id)
}

/// The command ids a `run_command` or `run_commands` call names.
pub fn called_ids(input: &Value) -> Vec<String> {
    let id = |v: &Value| v.get("command").and_then(Value::as_str).map(str::to_string);
    let mut ids: Vec<String> = id(input).into_iter().collect();
    if let Some(Value::Array(steps)) = input.get("steps") {
        ids.extend(steps.iter().filter_map(id));
    }
    ids
}

/// Files are the person's, whichever command would touch them.
fn touches_files(params: &Value) -> bool {
    let is_name = |v: &Value| v.is_string() || v.as_array().is_some_and(|a| a.iter().any(Value::is_string));
    FILE_KEYS.iter().filter_map(|k| params.get(k)).any(is_name)
}

/// Takes out of a result where files are kept.
fn without_places(v: &mut Value, depth: usize) {
    match v {
        Value::Object(o) => {
            o.retain(|k, v| !(PRIVATE_KEYS.contains(&k.as_str()) && (v.is_string() || v.is_array())));
            if depth < DEEPEST {
                o.values_mut().for_each(|v| without_places(v, depth + 1));
            }
        }
        Value::Array(a) if depth < DEEPEST => a.iter_mut().for_each(|v| without_places(v, depth + 1)),
        _ => {}
    }
}

impl Commands for Editor<'_> {
    fn commands(&mut self) -> Vec<Command> {
        lienzo_engine::command_specs()
            .iter()
            .filter(|c| !forbidden(c.id))
            .map(|c| Command { id: c.id.into(), label: c.label.into(), place: c.menu.join(" › "), params: c.params.into(), aliases: Vec::new() })
            .collect()
    }

    fn allowed(&self, id: &str) -> Result<(), String> {
        if forbidden(id) {
            Err(format!("`{id}` is not available to an agent: files, exports, the clipboard, recorded actions and settings are the person's to handle"))
        } else {
            Ok(())
        }
    }

    fn run(&mut self, id: &str, params: &Value) -> Result<Value, String> {
        self.allowed(id)?;
        if touches_files(params) {
            return Err("files are the person's to read and write: run it without a file name".into());
        }
        let params = if params.is_null() { serde_json::json!({}) } else { params.clone() };
        let mut out = self.exec(id, params)?;
        without_places(&mut out, 0);
        Ok(out)
    }

    fn undo_depth(&mut self) -> usize {
        nodalia_assistant::Host::undo_depth(self)
    }

    fn undo(&mut self, steps: usize) -> Result<(), String> {
        nodalia_assistant::Host::undo(self, steps)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn files_are_refused_by_name_and_by_parameter() {
        for id in ["file.save", "file.open", "file.export.presets.save", "edit.undo", "actions.play", "layer.exportAs", "history.undo"] {
            assert!(forbidden(id), "{id}");
        }
        for id in ["file.new", "file.newFromTemplate", "shape.create", "type.create", "layer.setProps", "filter.blur.gaussianBlur"] {
            assert!(!forbidden(id), "{id}");
        }
        assert!(touches_files(&json!({"path": "/tmp/x.png"})));
        // A shape's path is points.
        assert!(!touches_files(&json!({"path": {"subpaths": []}})));
    }

    #[test]
    fn every_forbidden_command_exists() {
        let ids: Vec<&str> = lienzo_engine::command_specs().iter().map(|c| c.id).collect();
        let unknown: Vec<&str> = FORBIDDEN
            .iter()
            .copied()
            .filter(|f| match f.strip_suffix('*') {
                Some(p) => !ids.iter().any(|i| i.starts_with(p)),
                None => !ids.contains(f),
            })
            .collect();
        assert!(unknown.is_empty(), "no such command: {unknown:?}");
    }
}
