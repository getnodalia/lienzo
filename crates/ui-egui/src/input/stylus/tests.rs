use super::*;

/// Hold a touch contact still for 1.2 s over a click-sensing area, with the press-and-hold
/// handling the app does in `raw_input_hook`. Did the area see a secondary click?
fn held_contact_right_clicks(hover_first: bool, force: Option<f32>) -> bool {
    let ctx = egui::Context::default();
    let mut contacts = PenContacts::default();
    let mut right_clicked = false;
    let ev = |phase, force| egui::Event::Touch { device_id: egui::TouchDeviceId(1), id: egui::TouchId(3), phase, pos: egui::pos2(50.0, 50.0), force };
    // A first frame lays the area out, so the press hits it.
    let mut frames = vec![(0.0, vec![])];
    if hover_first {
        frames.push((0.05, vec![ev(egui::TouchPhase::Move, None), egui::Event::PointerMoved(egui::pos2(50.0, 50.0))]));
    }
    frames.push((
        0.1,
        vec![
            ev(egui::TouchPhase::Start, force),
            egui::Event::PointerMoved(egui::pos2(50.0, 50.0)),
            egui::Event::PointerButton { pos: egui::pos2(50.0, 50.0), button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE },
        ],
    ));
    for t in [0.4, 0.7, 1.0, 1.3] {
        frames.push((t, vec![]));
    }
    for (time, mut events) in frames {
        // egui-winit emits the touch and its emulated pointer events together.
        let mut raw =
            egui::RawInput { time: Some(time), screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(200.0, 200.0))), ..Default::default() };
        raw.events.append(&mut events);
        let pen = contacts.observe(&raw.events);
        pen_hold_is_no_right_click(&ctx, pen);
        let mut out = ctx.run_ui(raw, |ui| {
            let r = ui.allocate_rect(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(200.0, 200.0)), egui::Sense::click_and_drag());
            right_clicked |= r.secondary_clicked();
        });
        out.textures_delta.clear();
    }
    right_clicked
}

#[test]
fn a_held_pen_is_not_a_right_click_but_a_held_finger_still_is() {
    assert!(held_contact_right_clicks(false, None), "a finger's press-and-hold is egui's context menu");
    assert!(!held_contact_right_clicks(true, None), "a pen that hovered first");
    assert!(!held_contact_right_clicks(false, Some(0.4)), "a contact that reports pressure");
}

#[test]
fn pen_contacts_follow_hover_force_and_lift() {
    use egui::TouchPhase::{Cancel, End, Move, Start};
    let t = |id, phase, force| egui::Event::Touch { device_id: egui::TouchDeviceId(1), id: egui::TouchId(id), phase, pos: egui::pos2(1.0, 1.0), force };
    let mut c = PenContacts::default();
    assert!(!c.observe(&[t(1, Move, None)]), "hovering is no contact");
    assert!(c.observe(&[t(1, Start, None)]));
    assert!(c.observe(&[]), "still down");
    assert!(c.observe(&[t(1, End, None)]), "the lift frame still counts");
    assert!(!c.observe(&[]));
    // A finger, until it reports a force.
    assert!(!c.observe(&[t(9, Start, None), t(9, Move, None)]));
    assert!(c.observe(&[t(9, Move, Some(0.5))]));
    assert!(c.observe(&[t(9, Cancel, None)]));
    assert!(!c.observe(&[]));
}

fn touch(phase: egui::TouchPhase, force: Option<f32>) -> egui::Event {
    egui::Event::Touch { device_id: egui::TouchDeviceId(1), id: egui::TouchId(0), phase, pos: egui::pos2(1.0, 1.0), force }
}

fn pen(pressure: f32) -> PenSample {
    PenSample { pressure, ..Default::default() }
}

#[test]
fn the_feed_queues_every_sample_in_order_and_keeps_the_latest() {
    let feed = StylusFeed::default();
    for p in [0.1, 0.2, 0.3] {
        feed.set(Some(pen(p)));
    }
    assert_eq!(feed.get().map(|s| s.pressure), Some(0.3));
    assert_eq!(feed.drain().iter().map(|s| s.pressure).collect::<Vec<_>>(), vec![0.1, 0.2, 0.3]);
    assert!(feed.drain().is_empty(), "drained once");
    feed.set(None);
    assert_eq!(feed.get(), None, "a lifted pen is not queued");
    assert!(feed.drain().is_empty());
    // A UI that stops draining keeps only the newest samples.
    for i in 0..FEED_QUEUE + 10 {
        feed.set(Some(pen((i % 100) as f32 / 100.0)));
    }
    assert_eq!(feed.drain().len(), FEED_QUEUE);
}

#[test]
fn each_move_takes_its_share_of_the_frames_pen_samples() {
    let mut s = Stylus::default();
    s.feed.set(Some(pen(0.2)));
    s.update(&[]);
    s.begin_stroke();
    // Next frame: the pen reported 0.4, 0.6 and 0.8 while six pointer moves arrived.
    for p in [0.4, 0.6, 0.8] {
        s.feed.set(Some(pen(p)));
    }
    s.update(&[]);
    let got: Vec<f32> = (0..6)
        .map(|k| {
            s.select(k, 6);
            s.pressure()
        })
        .collect();
    let want = [0.3, 0.4, 0.5, 0.6, 0.7, 0.8];
    assert!(got.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-6), "{got:?}");
    s.clear_selection();
    assert_eq!(s.pressure(), 0.8, "back to the current sample");
}

#[test]
fn the_pressure_curve_reshapes_pen_pressure_but_not_the_mouse() {
    let mut s = Stylus::default();
    s.set_pressure_curve(&[[0.0, 0.0], [0.3, 0.6], [1.0, 1.0]]);
    s.feed.set(Some(pen(0.3)));
    s.update(&[]);
    assert!((s.pressure() - 0.6).abs() < 1e-5, "{}", s.pressure());
    s.set_pressure_curve(&[[0.0, 0.0], [1.0, 1.0]]);
    assert!((s.pressure() - 0.3).abs() < 1e-6, "linear again");
    // A mouse is full pressure whatever the curve.
    let mut m = Stylus::default();
    m.set_pressure_curve(&[[0.0, 0.0], [1.0, 0.2]]);
    m.update(&[egui::Event::PointerMoved(egui::pos2(1.0, 1.0))]);
    assert_eq!(m.pressure(), 1.0);
}

#[test]
fn a_second_update_in_the_same_frame_keeps_its_samples() {
    // The canvas runs once per view, and egui may run a frame in several passes.
    let mut s = Stylus::default();
    s.feed.set(Some(pen(0.4)));
    s.feed.set(Some(pen(0.8)));
    s.update_for_frame(7, &[]);
    s.update_for_frame(7, &[]);
    s.select(0, 2);
    assert!((s.pressure() - 0.4).abs() < 1e-6, "{}", s.pressure());
}

#[test]
fn a_new_stroke_never_starts_from_an_old_strokes_pressure() {
    let mut s = Stylus::default();
    s.feed.set(Some(pen(0.9)));
    s.update(&[]);
    s.feed.set(Some(pen(0.1)));
    s.update(&[]);
    s.begin_stroke();
    s.select(0, 2);
    assert!((s.pressure() - 0.1).abs() < 1e-6, "{}", s.pressure());
}

#[test]
fn a_mouse_or_use_pressure_off_paints_at_full_pressure() {
    let mut s = Stylus::default();
    s.update(&[egui::Event::PointerMoved(egui::pos2(1.0, 1.0))]);
    s.select(0, 1);
    assert_eq!(s.pressure(), 1.0);
    s.feed.set(Some(pen(0.3)));
    s.use_pressure = false;
    s.update(&[]);
    s.select(0, 1);
    assert_eq!(s.pressure(), 1.0);
}

#[test]
fn rotation_between_samples_takes_the_short_way_round() {
    let mut s = Stylus::default();
    s.feed.set(Some(PenSample { rotation: 350.0, ..pen(1.0) }));
    s.update(&[]);
    s.feed.set(Some(PenSample { rotation: 10.0, ..pen(1.0) }));
    s.update(&[]);
    s.select(0, 2);
    let r = s.sample().map_or(-1.0, |p| p.rotation);
    assert!(r.abs() < 1e-3 || (r - 360.0).abs() < 1e-3, "halfway from 350° to 10° is 0°, got {r}");
}

#[test]
fn mouse_is_full_pressure() {
    let mut s = Stylus::default();
    s.update(&[egui::Event::PointerMoved(egui::pos2(3.0, 4.0))]);
    assert_eq!(s.pressure(), 1.0);
    assert_eq!(s.sample(), None);
}

#[test]
fn touch_force_drives_pressure_until_lift() {
    let mut s = Stylus::default();
    s.update(&[touch(egui::TouchPhase::Start, Some(0.25))]);
    assert_eq!(s.pressure(), 0.25);
    s.update(&[touch(egui::TouchPhase::Move, Some(0.8)), touch(egui::TouchPhase::Move, Some(1.7))]);
    assert_eq!(s.pressure(), 1.0, "clamped");
    s.update(&[touch(egui::TouchPhase::Move, Some(f32::NAN))]);
    assert_eq!(s.pressure(), 1.0);
    s.update(&[touch(egui::TouchPhase::Move, Some(0.4))]);
    assert_eq!(s.pressure(), 0.4);
    // The lift frame still paints at the last force; the next frame is back to the mouse.
    s.update(&[touch(egui::TouchPhase::End, None)]);
    assert_eq!(s.pressure(), 0.4);
    s.update(&[]);
    assert_eq!(s.pressure(), 1.0);
}

fn touch_id(id: u64, phase: egui::TouchPhase, force: Option<f32>) -> egui::Event {
    egui::Event::Touch { device_id: egui::TouchDeviceId(1), id: egui::TouchId(id), phase, pos: egui::pos2(1.0, 1.0), force }
}

#[test]
fn a_light_windows_pen_tap_is_not_full_pressure() {
    use egui::TouchPhase::{End, Move, Start};
    // winit on Windows reports a pen pressed below its first pressure level with no force
    // (pressure 0 maps to `None`). The pen hovered first, so the tap is pressure 0, not a
    // mouse click's 1.
    let mut s = Stylus::default();
    s.update(&[touch_id(5, Move, None)]);
    assert_eq!(s.pressure(), 1.0, "hovering is no contact");
    s.update(&[touch_id(5, Start, None), touch_id(5, End, None)]);
    assert_eq!(s.pressure(), 0.0);
    assert_eq!(s.tap_pressure(), 0.0);
    s.update(&[]);
    assert_eq!(s.pressure(), 1.0, "lifted");
    // A pen known from an earlier force: a stroke pressed before its first level starts at 0
    // and then follows the pen.
    let mut s = Stylus::default();
    s.update(&[touch_id(7, Start, Some(0.5)), touch_id(7, End, None)]);
    s.update(&[]);
    s.update(&[touch_id(8, Start, None)]);
    assert_eq!(s.pressure(), 0.0);
    s.update(&[touch_id(8, Move, Some(0.3))]);
    assert_eq!(s.pressure(), 0.3);
    // A pen's force-less move mid-stroke is the pen easing off to nothing (winit maps pressure 0
    // to no force), not the last force held on to.
    s.update(&[touch_id(8, Move, None)]);
    assert_eq!(s.pressure(), 0.0);
    s.update(&[touch_id(8, Move, Some(0.5))]);
    assert_eq!(s.pressure(), 0.5, "and the pen picks up again");
}

#[test]
fn a_stroke_eases_off_to_nothing_move_by_move() {
    use egui::TouchPhase::{End, Move, Start};
    // The pen pressed, then eased off to pressure 0 within one frame: the frame's three moves
    // follow it down instead of the last one staying at the previous force.
    let mut s = Stylus::default();
    s.update(&[touch_id(3, Start, Some(0.5))]);
    s.begin_stroke();
    s.update(&[touch_id(3, Move, Some(0.4)), touch_id(3, Move, Some(0.2)), touch_id(3, Move, None), touch_id(3, End, None)]);
    let got: Vec<f32> = (0..3)
        .map(|k| {
            s.select(k, 3);
            s.pressure()
        })
        .collect();
    assert!(got[0] > got[1] && got[1] > got[2] && got[2] == 0.0, "{got:?}");
}

#[test]
fn a_pens_hover_zero_still_does_not_thin_the_frames_contact_samples() {
    use egui::TouchPhase::{Move, Start};
    // The first sample of a contact (0) and the feed's hover and lift zeros are no contact: a
    // frame that also pressed keeps only what the pen pressed.
    let mut s = Stylus::default();
    s.feed.set(Some(pen(0.0)));
    s.update(&[touch_id(4, Start, None), touch_id(4, Move, Some(0.3)), touch_id(4, Move, Some(0.6))]);
    s.select(0, 2);
    assert_eq!(s.pressure(), 0.3);
    s.select(1, 2);
    assert_eq!(s.pressure(), 0.6);
}

#[test]
fn a_finger_without_force_still_paints_at_full_pressure() {
    use egui::TouchPhase::{End, Move, Start};
    let mut s = Stylus::default();
    s.update(&[touch_id(1, Start, None), touch_id(1, Move, None)]);
    assert_eq!(s.pressure(), 1.0);
    s.update(&[touch_id(1, End, None)]);
    s.update(&[]);
    assert_eq!(s.pressure(), 1.0);
}

#[test]
fn a_new_tap_in_the_frame_an_old_one_lifted_keeps_its_force() {
    use egui::TouchPhase::{End, Start};
    let mut s = Stylus::default();
    s.update(&[touch_id(1, Start, Some(0.6)), touch_id(1, End, None), touch_id(2, Start, Some(0.2))]);
    assert_eq!(s.pressure(), 0.2);
    s.update(&[]);
    assert_eq!(s.pressure(), 0.2, "the second contact is still down");
}

#[test]
fn feed_wins_and_is_sanitized() {
    let mut s = Stylus::default();
    s.update(&[touch(egui::TouchPhase::Start, Some(0.3))]);
    s.feed.set(Some(PenSample { pressure: 0.6, tilt_x: 120.0, tilt_y: -30.0, rotation: -90.0, eraser: false }));
    assert_eq!(s.sample(), Some(PenSample { pressure: 0.6, tilt_x: 90.0, tilt_y: -30.0, rotation: 270.0, eraser: false }));
    s.feed.set(None);
    assert_eq!(s.pressure(), 0.3);
}

#[test]
fn pen_samples_reach_the_brush_stroke() {
    use crate::canvas::{ToolEvent, tool_event};
    use serde_json::json;
    let mut app = crate::LienzoApp::new(lienzo_engine::Session::new(), Default::default());
    app.session.execute("file.new", json!({"width": 120, "height": 80})).unwrap();
    app.session.execute("layer.new.layer", json!({})).unwrap();
    app.ui.tool = crate::state::Tool::Brush;
    let m = egui::Modifiers::NONE;
    app.stylus.feed.set(Some(PenSample { pressure: 0.2, tilt_x: 40.0, tilt_y: 0.0, rotation: 30.0, eraser: false }));
    let pr = app.stylus.pressure();
    tool_event(&mut app, ToolEvent::Down { x: 10.0, y: 40.0, pressure: pr }, m);
    app.stylus.feed.set(Some(PenSample { pressure: 0.9, tilt_x: 10.0, tilt_y: -5.0, rotation: 60.0, eraser: false }));
    let pr = app.stylus.pressure();
    tool_event(&mut app, ToolEvent::Move { x: 100.0, y: 40.0, pressure: pr }, m);
    tool_event(&mut app, ToolEvent::Up { x: 100.0, y: 40.0 }, m);
    let (id, p) = app.session.journal.iter().rev().find(|(id, _)| id == "paint.stroke").cloned().unwrap();
    assert_eq!(id, "paint.stroke");
    assert_eq!(p["points"][0], json!([10.0, 40.0, 0.2f32 as f64, 40.0, 0.0, 30.0]));
    assert_eq!(p["points"][1], json!([100.0, 40.0, 0.9f32 as f64, 10.0, -5.0, 60.0]));
    // A mouse stroke stays at full pressure with plain [x, y, p] points.
    app.stylus.feed.set(None);
    let pr = app.stylus.pressure();
    tool_event(&mut app, ToolEvent::Down { x: 10.0, y: 60.0, pressure: pr }, m);
    tool_event(&mut app, ToolEvent::Up { x: 90.0, y: 60.0 }, m);
    let (_, p) = app.session.journal.iter().rev().find(|(id, _)| id == "paint.stroke").cloned().unwrap();
    assert_eq!(p["points"][0], json!([10.0, 60.0, 1.0]));
}

#[test]
fn stroke_points_carry_tilt_only_when_present() {
    let mut s = Stylus::default();
    let pts = [[0.0, 0.0, 0.5], [10.0, 0.0, 0.7], [20.0, 0.0, 0.7]];
    s.begin_stroke();
    s.record_point();
    assert_eq!(s.stroke_points(&pts)[1], vec![10.0, 0.0, 0.7]);
    s.feed.set(Some(PenSample { pressure: 0.7, tilt_x: 30.0, tilt_y: 10.0, rotation: 45.0, eraser: false }));
    s.record_point();
    let out = s.stroke_points(&pts);
    assert_eq!(out[0], vec![0.0, 0.0, 0.5, 0.0, 0.0, 0.0]);
    assert_eq!(out[2], vec![20.0, 0.0, 0.7, 30.0, 10.0, 45.0]);
}

#[test]
fn use_pressure_off_ignores_pen_and_touch() {
    let mut s = Stylus { use_pressure: false, ..Default::default() };
    s.update(&[touch(egui::TouchPhase::Start, Some(0.3))]);
    s.feed.set(Some(PenSample { pressure: 0.2, tilt_x: 40.0, ..Default::default() }));
    assert_eq!((s.sample(), s.pressure()), (None, 1.0));
    s.begin_stroke();
    assert_eq!(s.stroke_points(&[[1.0, 2.0, 1.0]]), vec![vec![1.0, 2.0, 1.0]], "no tilt either");
}

#[test]
fn eraser_end_switches_tools_once_and_never_mid_drag() {
    use crate::canvas::{ToolEvent, tool_event};
    use crate::state::Tool;
    let mut app = crate::LienzoApp::new(lienzo_engine::Session::new(), Default::default());
    app.session.execute("file.new", serde_json::json!({"width": 60, "height": 60})).unwrap();
    app.ui.tool = Tool::Brush;
    let pen = |eraser| Some(PenSample { pressure: 0.5, eraser, ..Default::default() });
    // A mouse never switches.
    assert!(!Stylus::sync_eraser_tool(&mut app));
    app.stylus.feed.set(pen(true));
    assert!(Stylus::sync_eraser_tool(&mut app));
    assert_eq!(app.ui.tool, Tool::Eraser);
    assert!(!Stylus::sync_eraser_tool(&mut app), "reported once");
    // Flipping back during a drag waits for the drag to end.
    tool_event(&mut app, ToolEvent::Down { x: 10.0, y: 10.0, pressure: 0.5 }, egui::Modifiers::NONE);
    app.stylus.feed.set(pen(false));
    assert!(!Stylus::sync_eraser_tool(&mut app));
    assert_eq!(app.ui.tool, Tool::Eraser);
    tool_event(&mut app, ToolEvent::Up { x: 20.0, y: 10.0 }, egui::Modifiers::NONE);
    assert!(Stylus::sync_eraser_tool(&mut app));
    assert_eq!(app.ui.tool, Tool::Brush, "the tip restores the previous tool");
    // The eraser end while the Eraser is already chosen remembers nothing to restore.
    app.ui.tool = Tool::Eraser;
    app.stylus.feed.set(pen(true));
    assert!(!Stylus::sync_eraser_tool(&mut app));
    app.stylus.feed.set(pen(false));
    assert!(!Stylus::sync_eraser_tool(&mut app));
    assert_eq!(app.ui.tool, Tool::Eraser);
}

/// Flipping the pen switches tools through the engine's pen events, hovering or not, and a tap
/// whose pen leaves within the same frame still picks the Eraser (#2285). A feed sample
/// (automation) wins.
#[test]
fn the_engine_pen_end_switches_to_the_eraser_and_back() {
    use crate::state::Tool;
    let mut app = crate::LienzoApp::new(lienzo_engine::Session::new(), Default::default());
    app.session.execute("file.new", serde_json::json!({"width": 60, "height": 60})).unwrap();
    app.ui.tool = Tool::Brush;
    let pen = |tool| engine_pen(0.0, false, tool);
    let flip = |app: &mut crate::LienzoApp, events: &[egui::Event]| {
        app.stylus.update(events);
        Stylus::sync_eraser_tool(app)
    };
    assert!(!flip(&mut app, &[pen(egui::PenTool::Tip)]), "the tip keeps the tool");
    assert!(flip(&mut app, &[pen(egui::PenTool::Eraser)]));
    assert_eq!(app.ui.tool, Tool::Eraser);
    assert!(!flip(&mut app, &[]), "reported once");
    // Out of range and back with the eraser end: still the Eraser, nothing to switch.
    assert!(!flip(&mut app, &[egui::Event::Pen(None)]));
    assert!(!flip(&mut app, &[pen(egui::PenTool::Eraser)]));
    assert!(flip(&mut app, &[pen(egui::PenTool::Tip)]));
    assert_eq!(app.ui.tool, Tool::Brush, "the tip restores the previous tool");
    // An eraser-end tap and the pen leaving, all before the next frame.
    assert!(flip(&mut app, &[pen(egui::PenTool::Eraser), egui::Event::Pen(None)]));
    assert_eq!(app.ui.tool, Tool::Eraser);
    // A feed sample is read before the engine's pen.
    app.stylus.feed.set(Some(PenSample { pressure: 0.5, eraser: false, ..Default::default() }));
    assert!(flip(&mut app, &[pen(egui::PenTool::Eraser)]));
    assert_eq!(app.ui.tool, Tool::Brush);
}

/// The barrel button is read from the engine's pen, and a pen leaving releases it.
#[test]
fn the_barrel_button_follows_the_engine_pen() {
    let mut stylus = Stylus::default();
    assert!(!stylus.barrel_down());
    let egui::Event::Pen(Some(pen)) = engine_pen(0.5, true, egui::PenTool::Tip) else { panic!("a pen") };
    stylus.update(&[egui::Event::Pen(Some(egui::Pen { barrel: true, ..pen }))]);
    assert!(stylus.barrel_down());
    stylus.update(&[egui::Event::Pen(None)]);
    assert!(!stylus.barrel_down());
}

/// The pen's eraser end is a tool switch like any other: Add New Artboard's placing mode ends
/// (#11386), and coming back to the Artboard tool on the tip leaves it off.
#[test]
fn the_eraser_end_ends_the_artboard_placing_mode() {
    use crate::state::Tool;
    let mut app = crate::LienzoApp::new(lienzo_engine::Session::new(), Default::default());
    app.session.execute("file.new", serde_json::json!({"width": 60, "height": 60})).unwrap();
    app.ui.tool = Tool::Artboard;
    app.ui.artboard_tool.adding = true;
    let pen = |eraser| Some(PenSample { pressure: 0.5, eraser, ..Default::default() });
    app.stylus.feed.set(pen(true));
    assert!(Stylus::sync_eraser_tool(&mut app));
    assert!(!app.ui.artboard_tool.adding, "the eraser end ends the mode");
    app.stylus.feed.set(pen(false));
    assert!(Stylus::sync_eraser_tool(&mut app));
    assert_eq!(app.ui.tool, Tool::Artboard);
    assert!(!app.ui.artboard_tool.adding);
}

fn engine_pen(pressure: f32, in_contact: bool, tool: egui::PenTool) -> egui::Event {
    egui::Event::Pen(Some(egui::Pen { tool, in_contact, pressure: Some(pressure), tilt: Some(egui::vec2(10.0, -20.0)), rotation: Some(90.0), barrel: false }))
}

/// The engine reports a pen as `Event::Pen`, on Windows without any touch event.
#[test]
fn the_engines_pen_events_drive_pressure_tilt_and_the_eraser_end() {
    let mut s = Stylus::default();
    s.update(&[engine_pen(0.25, true, egui::PenTool::Tip)]);
    let sample = s.sample().unwrap();
    assert_eq!((sample.pressure, sample.tilt_x, sample.tilt_y, sample.rotation), (0.25, 10.0, -20.0, 90.0));
    s.update(&[]);
    assert_eq!(s.pressure(), 0.25, "a pen held still keeps its pressure");
    s.update(&[engine_pen(0.0, false, egui::PenTool::Eraser)]);
    assert_eq!(s.take_end_flip(), Some(true));
    s.update(&[egui::Event::Pen(None)]);
    assert_eq!((s.sample(), s.pressure()), (None, 1.0), "a mouse again");
}

/// Every report of a fast stroke counts, each move taking its own share.
#[test]
fn the_engines_pen_events_of_one_frame_are_all_kept() {
    let mut s = Stylus::default();
    s.update(&[engine_pen(0.2, true, egui::PenTool::Tip)]);
    s.update(&[engine_pen(0.4, true, egui::PenTool::Tip), engine_pen(0.8, true, egui::PenTool::Tip)]);
    s.select(0, 2);
    assert!((s.pressure() - 0.4).abs() < 1e-6, "{}", s.pressure());
    s.select(1, 2);
    assert!((s.pressure() - 0.8).abs() < 1e-6, "{}", s.pressure());
}

/// macOS and X11 monitors feed the same pen the engine reports: it counts once.
#[test]
fn a_fed_frame_does_not_count_the_engines_copy_of_the_pen() {
    let mut s = Stylus::default();
    s.feed.set(Some(pen(0.6)));
    s.update(&[engine_pen(0.3, true, egui::PenTool::Tip)]);
    assert_eq!(s.pressure(), 0.6);
    assert_eq!(s.frame.len(), 1);
}
