//! The mixer's controls as the unit's screen draws them: knobs, faders, the
//! crossfader-assign switch, and whole channel strips, over the host's
//! panel socket.  Shared by DECKS (two channels under the decks) and MIXER
//! (all four).
//!
//! Knobs: drag up / down; double-click for the default.  Faders: drag.

use crate::State;
use eframe::egui::{self, Color32, FontId, Pos2, Rect, Sense, Stroke, Vec2};
use std::io::Write;
use crate::Stream;
use std::sync::{Arc, Mutex};

pub const ACCENT: Color32 = Color32::from_rgb(0, 190, 220);
pub const KILL: Color32 = Color32::from_rgb(230, 60, 50);
/// CUE lit: amber, as on a club mixer.
pub const CUE: Color32 = Color32::from_rgb(245, 170, 30);
const DIM: Color32 = Color32::from_rgb(159, 179, 200);
const PANEL: Color32 = Color32::from_rgb(17, 21, 26);

#[derive(Default)]
pub struct Controls {
    held: Option<u32>,
}

/// Does the mixer have this channel?  (A two-channel mixer has no "C Trim".)
pub fn has_channel(state: &Arc<Mutex<State>>, ch: &str) -> bool {
    state.lock().unwrap().params.iter().any(|p| p.name == format!("{ch} Trim"))
}

impl Controls {
    /// Right-click: MIDI learn for this parameter (the next MIDI control
    /// moved drives it).  While waiting, the control is outlined.
    fn learn(&mut self, ui: &egui::Ui, resp: &egui::Response, state: &Arc<Mutex<State>>, out: &mut Stream, id: u32, rect: Rect) {
        let mut st = state.lock().unwrap();
        if resp.secondary_clicked() {
            st.learning = if st.learning == Some(id) { None } else { Some(id) };
            let msg = if st.learning.is_some() { serde_json::json!({ "learn": id }) } else { serde_json::json!({ "unlearn": true }) };
            let _ = writeln!(out, "{msg}");
        }
        if st.learning == Some(id) {
            ui.painter().rect_stroke(rect.expand(3.0), 6.0, Stroke::new(2.0, CUE));
            ui.ctx().request_repaint();
        }
    }

    fn set(&mut self, state: &Arc<Mutex<State>>, out: &mut Stream, id: u32, v: f64) {
        let mut st = state.lock().unwrap();
        let Some(p) = st.params.iter_mut().find(|p| p.id == id) else { return };
        let v = v.clamp(p.min, p.max);
        p.value = v;
        drop(st);
        let _ = writeln!(out, "{}", serde_json::json!({ "set": { "id": id, "value": v } }));
    }

    /// A knob at `c`, radius `r`, its label and value under it.
    #[allow(clippy::too_many_arguments)]
    pub fn knob(&mut self, ui: &mut egui::Ui, state: &Arc<Mutex<State>>, out: &mut Stream, name: &str, label: &str, c: Pos2, r: f32) {
        let Some(p) = state.lock().unwrap().params.iter().find(|p| p.name == name).cloned() else { return };
        let rect = Rect::from_center_size(c, Vec2::splat(r * 2.0 + 6.0));
        let resp = ui.interact(rect, ui.id().with(name), Sense::click_and_drag());
        if resp.drag_started() { self.held = Some(p.id); }
        if resp.dragged() { self.set(state, out, p.id, p.value - f64::from(resp.drag_delta().y) / 150.0); }
        if resp.drag_stopped() { self.held = None; }
        if resp.double_clicked() { self.set(state, out, p.id, p.default); }
        self.learn(ui, &resp, state, out, p.id, rect);
        let (v, text) = state.lock().unwrap().params.iter().find(|q| q.id == p.id).map_or((p.value, p.text.clone()), |q| (q.value, q.text.clone()));
        let v = v as f32;
        let killed = text.contains("kill");
        let painter = ui.painter();
        painter.circle_filled(c, r, Color32::from_gray(40));
        let a0 = std::f32::consts::PI * 0.75;
        let sweep = std::f32::consts::PI * 1.5;
        // A bipolar knob (the Filter) draws its arc from the top.
        let bipolar = (p.default - 0.5).abs() < 1e-6 && name.ends_with("Filter");
        let (from, to) = if bipolar { (0.5f32.min(v), 0.5f32.max(v)) } else { (0.0, v) };
        let pts: Vec<Pos2> = (0..=24).map(|i| c + Vec2::angled(a0 + sweep * (from + (to - from) * i as f32 / 24.0)) * (r + 2.0)).collect();
        painter.add(egui::Shape::line(pts, Stroke::new(3.0, if killed { KILL } else { ACCENT })));
        painter.line_segment([c, c + Vec2::angled(a0 + sweep * v) * (r - 3.0)], Stroke::new(2.0, Color32::WHITE));
        if label.is_empty() { return; }
        painter.text(Pos2::new(c.x, c.y + r + 5.0), egui::Align2::CENTER_TOP, label, FontId::proportional(10.0), DIM);
        painter.text(Pos2::new(c.x, c.y + r + 17.0), egui::Align2::CENTER_TOP, &text, FontId::proportional(10.0), if killed { KILL } else { Color32::GRAY });
    }

    pub fn fader(&mut self, ui: &mut egui::Ui, state: &Arc<Mutex<State>>, out: &mut Stream, name: &str, rect: Rect, vertical: bool) {
        let Some(p) = state.lock().unwrap().params.iter().find(|p| p.name == name).cloned() else { return };
        let resp = ui.interact(rect, ui.id().with(name), Sense::click_and_drag());
        let to_v = |q: Pos2| -> f64 { if vertical { f64::from(1.0 - (q.y - rect.top()) / rect.height()) } else { f64::from((q.x - rect.left()) / rect.width()) } };
        if let (true, Some(q)) = (resp.dragged() || resp.clicked(), resp.interact_pointer_pos()) { self.set(state, out, p.id, to_v(q)); }
        if resp.double_clicked() { self.set(state, out, p.id, p.default); }
        self.learn(ui, &resp, state, out, p.id, rect);
        let v = state.lock().unwrap().params.iter().find(|q| q.id == p.id).map_or(p.value, |q| q.value) as f32;
        let painter = ui.painter();
        let slot = if vertical { Rect::from_center_size(rect.center(), Vec2::new(6.0, rect.height())) } else { Rect::from_center_size(rect.center(), Vec2::new(rect.width(), 6.0)) };
        painter.rect_filled(slot, 3.0, Color32::from_gray(25));
        let cap = if vertical {
            Rect::from_center_size(Pos2::new(rect.center().x, rect.bottom() - v * rect.height()), Vec2::new(rect.width() * 0.7, 14.0))
        } else {
            Rect::from_center_size(Pos2::new(rect.left() + v * rect.width(), rect.center().y), Vec2::new(16.0, rect.height() * 0.8))
        };
        painter.rect_filled(cap, 3.0, Color32::from_gray(200));
    }

    /// A choice as a row of keys (the crossfader assign: A | THRU | B).
    pub fn choice(&mut self, ui: &mut egui::Ui, state: &Arc<Mutex<State>>, out: &mut Stream, name: &str, labels: &[&str], rect: Rect) {
        let Some(p) = state.lock().unwrap().params.iter().find(|p| p.name == name).cloned() else { return };
        let cur = p.value.round() as usize;
        let w = rect.width() / labels.len() as f32;
        for (k, l) in labels.iter().enumerate() {
            let r = Rect::from_min_size(Pos2::new(rect.left() + k as f32 * w, rect.top()), Vec2::new(w - 3.0, rect.height()));
            if ui.interact(r, ui.id().with((name, k)), Sense::click()).clicked() { self.set(state, out, p.id, p.min + k as f64); }
            let on = cur == k;
            let painter = ui.painter();
            painter.rect_filled(r, 4.0, if on { ACCENT } else { Color32::from_gray(30) });
            painter.text(r.center(), egui::Align2::CENTER_CENTER, *l, FontId::proportional(11.0), if on { Color32::BLACK } else { DIM });
        }
    }
}

impl Controls {
    /// An on / off key (CUE): lit while on.  Nothing drawn if the mixer
    /// hasn't the parameter.
    pub fn toggle(&mut self, ui: &mut egui::Ui, state: &Arc<Mutex<State>>, out: &mut Stream, name: &str, label: &str, lit: Color32, rect: Rect) {
        let Some(p) = state.lock().unwrap().params.iter().find(|p| p.name == name).cloned() else { return };
        let on = p.value > 0.5;
        let resp = ui.interact(rect, ui.id().with(name), Sense::click());
        if resp.clicked() { self.set(state, out, p.id, if on { 0.0 } else { 1.0 }); }
        self.learn(ui, &resp, state, out, p.id, rect);
        let painter = ui.painter();
        painter.rect_filled(rect, 4.0, if on { lit } else { Color32::from_gray(30) });
        painter.rect_stroke(rect, 4.0, Stroke::new(1.0, if on { lit } else { Color32::from_gray(60) }));
        painter.text(rect.center(), egui::Align2::CENTER_CENTER, label, FontId::proportional(11.0), if on { Color32::BLACK } else { lit });
    }
}

/// A meter: a level (linear peak) on a dB scale, −48 dB at the bottom to
/// 0 dB at the top; green, amber from −6 dB, red from −1 dB; the cap lit
/// red while `clip`.
pub fn meter(ui: &egui::Ui, level: f32, clip: bool, rect: Rect) {
    let p = ui.painter();
    p.rect_filled(rect, 2.0, Color32::from_gray(22));
    let db = 20.0 * level.max(1e-6).log10();
    let at = |d: f32| ((d + 48.0) / 48.0).clamp(0.0, 1.0);
    let h = at(db) * rect.height();
    let seg = |from: f32, to: f32, c: Color32| {
        let (a, b) = (at(from) * rect.height(), (at(to) * rect.height()).min(h));
        if b > a { p.rect_filled(Rect::from_min_max(Pos2::new(rect.left(), rect.bottom() - b), Pos2::new(rect.right(), rect.bottom() - a)), 1.0, c); }
    };
    seg(-48.0, -6.0, Color32::from_rgb(40, 200, 90));
    seg(-6.0, -1.0, CUE);
    seg(-1.0, 0.0, KILL);
    if clip { p.rect_filled(Rect::from_min_size(rect.min, Vec2::new(rect.width(), 4.0)), 1.0, KILL); }
}

/// The meter reading for channel `ch` ("A".."D"): its level and whether it clipped.
fn chan_level(state: &Arc<Mutex<State>>, ch: &str) -> (f32, bool) {
    let k = ch.bytes().next().map_or(0, |b| b.saturating_sub(b'A') as usize);
    let st = state.lock().unwrap();
    (st.meters.chans.get(k).copied().unwrap_or(0.0), st.meters.clip(k))
}

/// A channel strip laid out in a row (under a deck's screen): knobs left to
/// right, the fader at the inner edge, the assign under the knobs.
pub fn row_strip(ui: &mut egui::Ui, ctl: &mut Controls, state: &Arc<Mutex<State>>, out: &mut Stream, ch: &str, col: Rect, fader_right: bool) {
    ui.painter().rect_filled(col, 6.0, PANEL);
    let knobs = ["Trim", "High", "Mid", "Low", "Filter"];
    let fader_w = 54.0;
    let kx0 = if fader_right { col.left() + 8.0 } else { col.left() + fader_w + 18.0 };
    let kw = (col.width() - fader_w - 26.0) / knobs.len() as f32;
    for (k, name) in knobs.iter().enumerate() {
        let c = Pos2::new(kx0 + kw * (k as f32 + 0.5), col.top() + 40.0);
        ctl.knob(ui, state, out, &format!("{ch} {name}"), &name.to_uppercase(), c, (kw * 0.40).min(22.0));
    }
    let fx = if fader_right { col.right() - fader_w - 6.0 } else { col.left() + 6.0 };
    let fr = Rect::from_min_max(Pos2::new(fx, col.top() + 10.0), Pos2::new(fx + fader_w, col.bottom() - 10.0));
    ctl.fader(ui, state, out, &format!("{ch} Fader"), fr, true);
    let (lv, clip) = chan_level(state, ch);
    let mx = if fader_right { fr.left() - 10.0 } else { fr.right() + 4.0 };
    meter(ui, lv, clip, Rect::from_min_size(Pos2::new(mx, fr.top()), Vec2::new(6.0, fr.height())));
    let ay = col.bottom() - 30.0;
    ui.painter().text(Pos2::new(kx0, ay + 10.0), egui::Align2::LEFT_CENTER, format!("CH {ch}"), FontId::proportional(13.0), ACCENT);
    let aw = kw * 5.0 - 54.0 - 52.0;
    ctl.choice(ui, state, out, &format!("{ch} Assign"), &["A", "THRU", "B"], Rect::from_min_size(Pos2::new(kx0 + 48.0, ay), Vec2::new(aw, 20.0)));
    ctl.toggle(ui, state, out, &format!("{ch} Cue"), "CUE", CUE, Rect::from_min_size(Pos2::new(kx0 + 48.0 + aw + 4.0, ay), Vec2::new(46.0, 20.0)));
}

/// A channel strip laid out in a column, as on a club mixer: Trim, High,
/// Mid, Low and Filter down the top, the assign, then the fader.
pub fn column_strip(ui: &mut egui::Ui, ctl: &mut Controls, state: &Arc<Mutex<State>>, out: &mut Stream, ch: &str, color: Color32, col: Rect) {
    let p = ui.painter();
    p.rect_filled(col, 8.0, PANEL);
    p.rect_filled(Rect::from_min_size(col.min + Vec2::new(8.0, 0.0), Vec2::new(col.width() - 16.0, 3.0)), 1.0, color);
    p.text(Pos2::new(col.center().x, col.top() + 16.0), egui::Align2::CENTER_CENTER, ch, FontId::proportional(20.0), color);
    // Two columns of knobs: Trim / Filter beside High / Mid / Low.
    let r = 19.0;
    let (lx, rx) = (col.left() + col.width() * 0.28, col.left() + col.width() * 0.72);
    let y0 = col.top() + 56.0;
    let step = 74.0;
    ctl.knob(ui, state, out, &format!("{ch} Trim"), "TRIM", Pos2::new(lx, y0), r);
    ctl.knob(ui, state, out, &format!("{ch} Filter"), "FILTER", Pos2::new(lx, y0 + step * 1.5), r);
    for (k, name) in ["High", "Mid", "Low"].iter().enumerate() {
        ctl.knob(ui, state, out, &format!("{ch} {name}"), &name.to_uppercase(), Pos2::new(rx, y0 + step * k as f32), r);
    }
    let ay = y0 + step * 3.0 - 14.0;
    ctl.choice(ui, state, out, &format!("{ch} Assign"), &["A", "THRU", "B"], Rect::from_min_size(Pos2::new(col.left() + 10.0, ay), Vec2::new(col.width() - 20.0, 22.0)));
    let fr = Rect::from_min_max(Pos2::new(col.center().x - 24.0, ay + 34.0), Pos2::new(col.center().x + 24.0, col.bottom() - 12.0));
    ctl.fader(ui, state, out, &format!("{ch} Fader"), fr, true);
    let (lv, clip) = chan_level(state, ch);
    meter(ui, lv, clip, Rect::from_min_size(Pos2::new(fr.right() + 10.0, fr.top()), Vec2::new(7.0, fr.height())));
    // CUE beside the fader's foot, where a thumb finds it.
    let cw = ((fr.left() - col.left()) - 16.0).clamp(30.0, 52.0);
    ctl.toggle(ui, state, out, &format!("{ch} Cue"), "CUE", CUE, Rect::from_min_size(Pos2::new(fr.left() - cw - 8.0, fr.bottom() - 26.0), Vec2::new(cw, 26.0)));
}

/// The crossfader in the middle of `row`, Master at its right end.
pub fn master_row(ui: &mut egui::Ui, ctl: &mut Controls, state: &Arc<Mutex<State>>, out: &mut Stream, row: Rect) {
    let xf = Rect::from_center_size(row.center(), Vec2::new(280.0, 32.0));
    ui.painter().text(Pos2::new(xf.left() - 10.0, xf.center().y), egui::Align2::RIGHT_CENTER, "XF", FontId::proportional(12.0), DIM);
    ctl.fader(ui, state, out, "Crossfader", xf, false);
    let m = Pos2::new(row.right() - 24.0, row.center().y);
    ui.painter().text(Pos2::new(m.x - 22.0, m.y), egui::Align2::RIGHT_CENTER, "MASTER", FontId::proportional(11.0), DIM);
    let (ml, mclip) = { let st = state.lock().unwrap(); (st.meters.master, st.meters.clip(st.meters.chans.len())) };
    for (k, lv) in ml.iter().enumerate() {
        meter(ui, *lv, mclip, Rect::from_min_size(Pos2::new(m.x - 92.0 + k as f32 * 9.0, row.top() + 6.0), Vec2::new(6.0, row.height() - 12.0)));
    }
    ctl.knob(ui, state, out, "Master", "", m, 13.0);
    // Headphones at the left end: the cue / master blend and the level.
    if state.lock().unwrap().params.iter().any(|p| p.name == "Phones") {
        let (mix, ph) = (Pos2::new(row.left() + 66.0, row.center().y), Pos2::new(row.left() + 150.0, row.center().y));
        ui.painter().text(Pos2::new(mix.x - 18.0, mix.y), egui::Align2::RIGHT_CENTER, "CUE/MST", FontId::proportional(10.0), CUE);
        ctl.knob(ui, state, out, "Cue Mix", "", mix, 13.0);
        ui.painter().text(Pos2::new(ph.x - 18.0, ph.y), egui::Align2::RIGHT_CENTER, "PHONES", FontId::proportional(10.0), CUE);
        ctl.knob(ui, state, out, "Phones", "", ph, 13.0);
    }
}
