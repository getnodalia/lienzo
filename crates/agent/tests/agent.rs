//! An agent makes a whole design through the tools, the way the assistant and MCP clients do.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use lienzo_agent::Editor;
use lienzo_engine::Session;
use nodalia_assistant::{Host, Lang};
use serde_json::{Value, json};

fn call(s: &mut Session, tool: &str, input: Value) -> Result<Value, String> {
    Editor::new(s, Lang::English).call(tool, &input)
}

fn depth(s: &mut Session) -> usize {
    Editor::new(s, Lang::English).undo_depth()
}

fn layers(s: &mut Session) -> Vec<Value> {
    call(s, "read_design", json!({})).unwrap()["layers"].as_array().unwrap().clone()
}

fn poster(s: &mut Session) {
    call(s, "start_design", json!({"format": "square", "background": "#102030"})).unwrap();
    call(
        s,
        "compose",
        json!({"elements": [
            {"type": "ellipse", "at": [600, -200, 700, 700], "fill": {"gradient": ["#ff8a3d", "#d6336c"]}, "opacity": 70},
            {"type": "rounded", "at": [80, 820, 420, 120], "fill": "#ffd43b", "shadow": {"distance": 10, "size": 30}},
            {"type": "text", "at": [80, 300, 920, 280], "text": "Summer concert", "size": 120, "font": "Sora", "weight": 700, "color": "#ffffff"},
            {"type": "text", "at": [110, 852, 360, 70], "text": "Friday 8 pm", "size": 48, "color": "#111111", "align": "center"},
        ]}),
    )
    .unwrap();
}

#[test]
fn a_design_is_composed_in_one_step_and_can_be_seen() {
    let mut s = Session::new();
    poster(&mut s);
    assert_eq!(layers(&mut s).len(), 5);
    assert_eq!(depth(&mut s), 1, "compose is one undo step");
    let out = Editor::new(&mut s, Lang::English).call_rich("view_design", &json!({"max_side": 540})).unwrap();
    assert_eq!(out.images.len(), 1);
    let findings = call(&mut s, "review_design", json!({})).unwrap();
    assert_eq!(findings["findings"], json!([]));
    Editor::new(&mut s, Lang::English).undo(1).unwrap();
    assert_eq!(layers(&mut s).len(), 1, "one undo takes the whole design back");
}

#[test]
fn a_compose_that_fails_changes_nothing() {
    let mut s = Session::new();
    call(&mut s, "start_design", json!({})).unwrap();
    let err = call(
        &mut s,
        "compose",
        json!({"elements": [{"type": "rect", "at": [0, 0, 50, 50], "fill": "#000000"}, {"type": "text", "at": [0, 0, 100, 40], "text": "no size"}]}),
    )
    .unwrap_err();
    assert!(err.contains("element 2") && err.contains("size"), "{err}");
    assert_eq!(layers(&mut s).len(), 1);
    assert_eq!(depth(&mut s), 0);
}

#[test]
fn the_review_finds_text_that_does_not_fit_and_faint_text() {
    let mut s = Session::new();
    call(&mut s, "start_design", json!({"background": "#ffffff"})).unwrap();
    call(
        &mut s,
        "compose",
        json!({"elements": [{"type": "text", "at": [50, 50, 200, 80], "text": "A very long headline that cannot fit in this box at all", "size": 60, "color": "#eeeeee"}]}),
    )
    .unwrap();
    let found = call(&mut s, "review_design", json!({})).unwrap()["findings"].to_string();
    assert!(found.contains("does not fit"), "{found}");
    assert!(found.contains("faint"), "{found}");
}

#[test]
fn registry_commands_run_as_one_step_and_files_stay_with_the_person() {
    let mut s = Session::new();
    poster(&mut s);
    let before = depth(&mut s);
    call(
        &mut s,
        "run_commands",
        json!({"steps": [
            {"command": "layer.new.layer", "params": {}},
            {"command": "layer.setProps", "params": {"opacity": 0.5}},
        ]}),
    )
    .unwrap();
    assert_eq!(depth(&mut s), before + 1);
    for (id, params) in [("file.saveAs", json!({"path": "/tmp/x.psd"})), ("file.export.exportAs", json!({})), ("edit.undo", json!({}))] {
        assert!(call(&mut s, "run_command", json!({"command": id, "params": params})).is_err(), "{id}");
    }
    let listed = call(&mut s, "list_commands", json!({"query": "gaussian"})).unwrap().to_string();
    assert!(listed.contains("filter.blur.gaussianBlur"), "{listed}");
}

#[test]
fn hostile_input_is_an_error_and_never_a_crash() {
    let mut s = Session::new();
    for input in [
        json!({}),
        json!({"elements": "x"}),
        json!({"elements": [{}]}),
        json!({"elements": [{"type": "text", "at": [0, 0, -1, 1]}]}),
        json!({"elements": [{"type": "rect", "at": [1e300, 0, 1, 1]}]}),
        json!({"elements": [], "remove": [999999]}),
    ] {
        assert!(call(&mut s, "compose", input).is_err());
    }
    for input in [json!({"format": "nope"}), json!({"width": 1e12}), json!({"background": "red-ish"})] {
        assert!(call(&mut s, "start_design", input).is_err());
    }
    assert!(call(&mut s, "read_design", json!({})).is_err(), "nothing was opened");
    assert!(call(&mut s, "nope", json!({})).is_err());
}
