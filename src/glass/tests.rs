use winit::keyboard::{Key, NamedKey};

use super::*;

fn font() -> fontdue::Font {
    let bytes = std::fs::read(std::path::PathBuf::from(std::env::var_os("windir").unwrap()).join(r"Fonts\segoeui.ttf")).expect("no system font");
    fontdue::Font::from_bytes(bytes, fontdue::FontSettings::default()).expect("bad font")
}

fn click(ui: &mut Ui, p: [f32; 2]) {
    ui.pointer(p);
    ui.press();
    ui.release();
}

#[test]
fn clicks_need_press_and_release_on_the_same_control() {
    let font = font();
    let mut ui = Ui::new();
    let button = |ui: &mut Ui| {
        let mut f = ui.frame(1.0, &font);
        let hit = f.button(id("b"), [0.0, 0.0, 100.0, 30.0], "B", Variant::Glass);
        f.finish();
        hit
    };
    click(&mut ui, [10.0, 10.0]);
    assert!(button(&mut ui));
    assert!(!button(&mut ui));
    // dragged off
    ui.pointer([10.0, 10.0]);
    ui.press();
    assert!(!button(&mut ui));
    ui.pointer([200.0, 10.0]);
    ui.release();
    assert!(!button(&mut ui));
}

#[test]
fn a_popover_takes_the_clicks_over_what_is_under_it() {
    let font = font();
    let mut ui = Ui::new();
    let rect = [0.0, 0.0, 100.0, 30.0];
    let frame = |ui: &mut Ui| {
        let mut f = ui.frame(1.0, &font);
        let under = f.button(id("under"), rect, "", Variant::Plain);
        f.popover(id("p"), [0.0, 0.0], rect, true);
        let over = f.button(id("over"), rect, "", Variant::Plain);
        f.finish();
        (under, over)
    };
    frame(&mut ui);
    click(&mut ui, [10.0, 10.0]);
    assert_eq!(frame(&mut ui), (false, true));
}

#[test]
fn a_field_edits_text() {
    let font = font();
    let mut ui = Ui::new();
    let mut text = String::new();
    let mut frame = |ui: &mut Ui| {
        let mut f = ui.frame(1.0, &font);
        let e = f.field(id("f"), [0.0, 0.0, 200.0, 30.0], &mut text, "type");
        let out = f.finish();
        (e, text.clone(), out.tick.is_some())
    };
    let key = |ui: &mut Ui, k: NamedKey| ui.key(&Key::Named(k), true);
    assert!(!ui.text("ignored without focus"));
    click(&mut ui, [190.0, 10.0]);
    assert!(frame(&mut ui).2, "a focused field asks for the blink");
    ui.text("hello wörld");
    assert_eq!(frame(&mut ui).1, "hello wörld");
    ui.key(&Key::Named(NamedKey::Control), true);
    key(&mut ui, NamedKey::Backspace);
    ui.key(&Key::Named(NamedKey::Control), false);
    assert_eq!(frame(&mut ui).1, "hello ");
    key(&mut ui, NamedKey::Home);
    key(&mut ui, NamedKey::Delete);
    key(&mut ui, NamedKey::ArrowRight);
    ui.text("E");
    key(&mut ui, NamedKey::End);
    key(&mut ui, NamedKey::Backspace);
    assert_eq!(frame(&mut ui).1, "eEllo");
    key(&mut ui, NamedKey::Enter);
    assert_eq!(frame(&mut ui).0, FieldEvent::Submit);
    key(&mut ui, NamedKey::Escape);
    assert_eq!(frame(&mut ui).0, FieldEvent::Escape);
    assert_eq!(ui.focused(), None);
}

#[test]
fn sliders_follow_the_drag() {
    let font = font();
    let mut ui = Ui::new();
    let frame = |ui: &mut Ui| {
        let mut f = ui.frame(1.0, &font);
        let v = f.slider(id("s"), [0.0, 0.0, 124.0, 30.0], 0.0, None);
        let done = f.released(id("s"));
        f.finish();
        (v, done)
    };
    ui.pointer([62.0, 10.0]);
    ui.press();
    assert_eq!(frame(&mut ui), (Some(0.5), false));
    ui.pointer([500.0, 200.0]);
    assert_eq!(frame(&mut ui).0, Some(1.0));
    ui.release();
    assert!(frame(&mut ui).1);
}

#[test]
fn the_picker_pill_can_be_dragged() {
    let font = font();
    let mut ui = Ui::new();
    let frame = |ui: &mut Ui, selected| {
        let mut f = ui.frame(1.0, &font);
        let v = f.segmented(id("p"), [0.0, 0.0, 404.0, 30.0], &["a", "b", "c", "d"], selected);
        f.finish();
        v
    };
    // the bar is as wide as its labels, centred: the items are near x 147, 184,
    // 220 and 257. Pick up the chosen one and let go over the third
    ui.pointer([147.0, 15.0]);
    ui.press();
    assert_eq!(frame(&mut ui, 0), None);
    ui.pointer([220.0, 15.0]);
    assert_eq!(frame(&mut ui, 0), None);
    ui.release();
    assert_eq!(frame(&mut ui, 0), Some(2));
    // let go far past the end: the last one
    ui.pointer([147.0, 15.0]);
    ui.press();
    assert_eq!(frame(&mut ui, 0), None);
    ui.pointer([900.0, 200.0]);
    ui.release();
    assert_eq!(frame(&mut ui, 0), Some(3));
    assert_eq!(frame(&mut ui, 3), None);
}

#[test]
fn a_toggle_can_be_dragged_across() {
    let font = font();
    let mut ui = Ui::new();
    let frame = |ui: &mut Ui| {
        let mut f = ui.frame(1.0, &font);
        let flip = f.toggle(id("t"), [0.0, 0.0, 100.0, 40.0], false);
        f.finish();
        flip
    };
    // dragged right and let go outside the row: on
    ui.pointer([50.0, 20.0]);
    ui.press();
    assert!(!frame(&mut ui));
    ui.pointer([130.0, 20.0]);
    assert!(!frame(&mut ui));
    ui.release();
    assert!(frame(&mut ui));
    // dragged right and back again: stays off
    ui.pointer([50.0, 20.0]);
    ui.press();
    frame(&mut ui);
    ui.pointer([90.0, 20.0]);
    frame(&mut ui);
    ui.pointer([52.0, 20.0]);
    frame(&mut ui);
    ui.release();
    assert!(!frame(&mut ui));
}

/// The lens slab of a pill bar (style.y 1) or of a knob (style.y 0).
fn lens(out: &Output, pill: bool) -> [f32; 4] {
    out.slabs.iter().find(|s| s.style[0] == LENS && (s.style[1] > 0.5) == pill).expect("no lens").rect
}

#[test]
fn the_held_pill_is_pulled_a_little_past_the_last_tab() {
    let font = font();
    let mut ui = Ui::new();
    ui.step = Some(1.0 / 60.0);
    let frame = |ui: &mut Ui, selected| {
        let mut f = ui.frame(1.0, &font);
        let v = f.segmented(id("p"), [0.0, 0.0, 404.0, 30.0], &["a", "b", "c", "d"], selected);
        let out = f.finish();
        let bar = out.slabs.iter().find(|s| s.style[0] == BAR).expect("no bar").rect;
        (v, lens(&out, true), bar)
    };
    let (_, _, rest_bar) = frame(&mut ui, 0);
    ui.pointer([147.0, 15.0]);
    ui.press();
    frame(&mut ui, 0);
    // drag far past the end and hold there
    let mut held = [0.0; 4];
    for i in 0..90 {
        ui.pointer([147.0 + (i as f32 * 12.0).min(600.0), 15.0]);
        held = frame(&mut ui, 0).1;
    }
    ui.release();
    assert_eq!(frame(&mut ui, 0).0, Some(3));
    let mut rest = [0.0; 4];
    for _ in 0..120 {
        rest = frame(&mut ui, 3).1;
    }
    let centre = |r: [f32; 4]| r[0] + r[2] / 2.0;
    let past = centre(held) - centre(rest);
    // Apple's tab pill: 6.4 pt past its end tab, held; back on it when let go
    assert!(past > 3.0 && past <= 6.4, "pulled {past} px past the last tab");
    assert!(held[0] + held[2] > rest_bar[0] + rest_bar[2], "the held lens stands out past the bar's end");
    assert!(rest[0] + rest[2] <= rest_bar[0] + rest_bar[2], "at rest the pill is inside the bar");
}

#[test]
fn a_dragged_toggle_knob_squashes_against_its_end() {
    let font = font();
    let mut ui = Ui::new();
    ui.step = Some(1.0 / 60.0);
    let frame = |ui: &mut Ui| {
        let mut f = ui.frame(1.0, &font);
        f.toggle(id("t"), [0.0, 0.0, 100.0, 40.0], true);
        lens(&f.finish(), false)
    };
    // on: the knob is at the right end; hold it, drag left a little and wait
    ui.pointer([80.0, 20.0]);
    ui.press();
    frame(&mut ui);
    ui.pointer([70.0, 20.0]);
    let mut still = [0.0; 4];
    for _ in 0..60 {
        still = frame(&mut ui);
    }
    // now push far past the right end and wait
    ui.pointer([140.0, 20.0]);
    let mut pushed = [0.0; 4];
    for _ in 0..60 {
        pushed = frame(&mut ui);
    }
    let shape = |r: [f32; 4]| r[2] / r[3];
    assert!(shape(pushed) < shape(still) * 0.96, "pushed against its end the knob is narrower and taller");
    ui.release();
    frame(&mut ui);
}

#[test]
fn the_loop_icon_is_drawn_and_looks_the_same_turned_half_way_round() {
    let ink = |x: f32, y: f32| Glyph::Loop.distance(x, y) < 0.0;
    let mut drawn = 0;
    for yi in -9..=9 {
        for xi in -9..=9 {
            let (x, y) = (xi as f32, yi as f32);
            assert_eq!(ink(x, y), ink(-x, -y), "not symmetric at {x},{y}");
            drawn += usize::from(ink(x, y));
        }
    }
    assert!(drawn > 20, "the icon is nearly empty ({drawn} px)");
    assert!(!ink(0.0, 0.0), "the middle is open");
}

/// Apple's pill takes the size of what is under it while it is dragged.
#[test]
fn the_dragged_pill_takes_the_width_of_the_tab_under_it() {
    let font = font();
    let mut ui = Ui::new();
    ui.step = Some(1.0 / 60.0);
    let items = ["A", "A much longer tab", "B"];
    let pad = ui.picker.pad;
    let wide = items.map(|t| text_width(&font, t, ui.picker.px) + pad);
    let left = (600.0 - wide.iter().sum::<f32>() - 8.0) / 2.0 + 4.0;
    let centre = [left + wide[0] / 2.0, left + wide[0] + wide[1] / 2.0, left + wide[0] + wide[1] + wide[2] / 2.0];
    // hold the pointer at x for 2 s and give the lens's width there
    let hold = |ui: &mut Ui, x: f32| {
        ui.pointer([x, 22.0]);
        let mut width = 0.0;
        for _ in 0..120 {
            let mut f = ui.frame(1.0, &font);
            f.pill_bar(id("p"), [0.0, 0.0, 600.0, 44.0], &items, 0);
            width = lens(&f.finish(), true)[2];
        }
        width
    };
    ui.pointer([centre[0], 22.0]);
    ui.press();
    let on_short = hold(&mut ui, centre[0]);
    // the first move past the drag threshold, then on to the long tab
    let between = hold(&mut ui, (centre[0] + centre[1]) / 2.0);
    let on_long = hold(&mut ui, centre[1]);
    let back = hold(&mut ui, centre[2]);
    let grown = wide[1] - wide[0];
    assert!((on_long - on_short - grown).abs() < 1.0, "over the long tab: {on_short} to {on_long}, tabs differ by {grown}");
    assert!(between > on_short + grown * 0.25 && between < on_long - grown * 0.25, "half way: {between}");
    assert!((back - (on_short + wide[2] - wide[0])).abs() < 1.0, "shrinks again over the last tab: {back}");
}
