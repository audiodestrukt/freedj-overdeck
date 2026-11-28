//! DECKS: each deck's own screen, live, drawn into the unit's (the display
//! contract, `overdeck-display`), with the mixer under them.
//!
//! The decks draw their screens off-screen into shared memory the host
//! made; this shows the newest frame of each in its tile and sends the
//! touches that land on a tile back to that deck, in the tile's own 0..1
//! coordinates, so the deck's screen works as it would on the deck.

use crate::State;
use display::{Screen, Touch};
use eframe::egui::{self, Color32, FontId, Pos2, Rect, Sense, Stroke, TextureHandle, Vec2};
use std::os::unix::net::UnixStream;
use std::sync::{Arc, Mutex};

const LETTER: [&str; 4] = ["A", "B", "C", "D"];
const DIM: Color32 = Color32::from_rgb(159, 179, 200);

struct Live {
    screen: Option<Screen>,
    path: std::path::PathBuf,
    tex: Option<TextureHandle>,
    seen: u32,
    buf: Vec<u8>,
    /// The finger on this tile, where it was last sent.
    down: Option<(f32, f32)>,
}

pub struct Decks {
    live: Vec<Live>,
    ctl: crate::controls::Controls,
}

/// Where each deck's tile goes in `area`, and what's left under them.
pub fn tiles(n: usize, area: Rect) -> (Vec<Rect>, Option<Rect>) {
    let gap = 8.0;
    let aspect = 600.0 / 1024.0;
    if n <= 2 {
        let w = (area.width() - gap * (n as f32 - 1.0).max(0.0)) / n.max(1) as f32;
        let h = w * aspect;
        let rects = (0..n).map(|i| Rect::from_min_size(area.min + Vec2::new(i as f32 * (w + gap), 0.0), Vec2::new(w, h))).collect();
        let rest = Rect::from_min_max(Pos2::new(area.left(), area.top() + h + gap), area.max);
        (rects, (rest.height() > 120.0).then_some(rest))
    } else {
        let h = (area.height() - gap) / 2.0;
        let w = h / aspect;
        let x0 = area.center().x - w - gap / 2.0;
        let rects = (0..n.min(4)).map(|i| Rect::from_min_size(Pos2::new(x0 + (i % 2) as f32 * (w + gap), area.top() + (i / 2) as f32 * (h + gap)), Vec2::new(w, h))).collect();
        (rects, None)
    }
}

impl Decks {
    pub fn new(template: &str, n: usize) -> Decks {
        let live = (1..=n as u32).map(|i| {
            let path = Screen::path_for(template, i);
            Live { screen: Screen::open(&path).ok(), path, tex: None, seen: u32::MAX, buf: Vec::new(), down: None }
        }).collect();
        Decks { live, ctl: Default::default() }
    }

    /// Bring each deck's newest frame in.
    fn refresh(&mut self, ctx: &egui::Context) {
        for (i, l) in self.live.iter_mut().enumerate() {
            if l.screen.is_none() { l.screen = Screen::open(&l.path).ok(); }
            let Some(s) = &l.screen else { continue };
            if !s.attached() || s.frame() == l.seen { continue; }
            let Some(f) = s.read_frame(&mut l.buf) else { continue };
            l.seen = f;
            let (w, h) = s.size();
            let img = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &l.buf);
            match &mut l.tex {
                Some(t) => t.set(img, egui::TextureOptions::LINEAR),
                None => l.tex = Some(ctx.load_texture(format!("deck{i}"), img, egui::TextureOptions::LINEAR)),
            }
        }
    }

    pub fn show(&mut self, ui: &mut egui::Ui, state: &Arc<Mutex<State>>, out: &mut UnixStream) {
        self.refresh(ui.ctx());
        let area = ui.available_rect_before_wrap();
        let (rects, rest) = tiles(self.live.len(), area);
        for (i, r) in rects.iter().enumerate() {
            let p = ui.painter();
            p.rect_filled(*r, 4.0, Color32::from_rgb(4, 5, 7));
            let l = &mut self.live[i];
            match &l.tex {
                Some(t) => { p.image(t.id(), *r, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE); }
                None => card(p, *r, LETTER[i], i, state),
            }
            p.rect_stroke(*r, 4.0, Stroke::new(1.0, Color32::from_rgb(29, 35, 43)));
            // Touches go to the deck: press, drag, lift (Sense::drag, so a press is sent on the press).
            let resp = ui.interact(*r, ui.id().with(("deck", i)), Sense::drag());
            let at = resp.interact_pointer_pos().or(resp.hover_pos()).map(|q| (((q.x - r.left()) / r.width()).clamp(0.0, 1.0), ((q.y - r.top()) / r.height()).clamp(0.0, 1.0)));
            if let (Some(s), Some((x, y))) = (&mut l.screen, at) {
                if resp.drag_started() || (resp.is_pointer_button_down_on() && l.down.is_none()) {
                    s.push_touch(Touch::Down(x, y));
                    l.down = Some((x, y));
                } else if resp.dragged() && l.down != Some((x, y)) && l.down.is_some() {
                    s.push_touch(Touch::Move(x, y));
                    l.down = Some((x, y));
                }
            }
            if l.down.is_some() && !resp.is_pointer_button_down_on() && !resp.dragged() {
                let (x, y) = at.or(l.down).unwrap();
                if let Some(s) = &mut l.screen { s.push_touch(Touch::Up(x, y)); }
                l.down = None;
            }
        }
        if let Some(rest) = rest { self.mixer(ui, &rects, rest, state, out); }
        ui.allocate_rect(area, Sense::hover());
    }

    // ── The mixer, under the decks ───────────────────────────────────────────

    fn mixer(&mut self, ui: &mut egui::Ui, rects: &[Rect], rest: Rect, state: &Arc<Mutex<State>>, out: &mut UnixStream) {
        if state.lock().unwrap().params.is_empty() {
            ui.painter().text(rest.center(), egui::Align2::CENTER_CENTER, "no mixer", FontId::proportional(13.0), DIM);
            return;
        }
        let xf_h = 44.0;
        for (i, r) in rects.iter().enumerate() {
            let col = Rect::from_min_max(Pos2::new(r.left(), rest.top()), Pos2::new(r.right(), rest.bottom() - xf_h));
            crate::controls::row_strip(ui, &mut self.ctl, state, out, LETTER[i], col, i % 2 == 0);
        }
        crate::controls::master_row(ui, &mut self.ctl, state, out, Rect::from_min_max(Pos2::new(rest.left(), rest.bottom() - xf_h), rest.max));
    }
}

/// A deck with no screen of its own (a drum machine, any instrument) gets
/// a card: its name, where the host's clock is in the bar, and its first
/// parameters.  A freedj deck shows it only until its screen arrives.
fn card(p: &egui::Painter, r: Rect, letter: &str, i: usize, state: &Arc<Mutex<State>>) {
    let st = state.lock().unwrap();
    let d = st.decks.get(i);
    let name = d.map(|d| d.plugin.as_str()).filter(|n| !n.is_empty()).unwrap_or("deck");
    let title = d.map(|d| d.title.as_str()).filter(|t| *t != "(no track)");
    let s = (r.height() / 300.0).clamp(0.6, 2.0);
    let at = |x: f32, y: f32| Pos2::new(r.left() + x * r.width(), r.top() + y * r.height());
    p.text(at(0.05, 0.08), egui::Align2::LEFT_TOP, letter, FontId::proportional(36.0 * s), crate::controls::ACCENT);
    p.text(at(0.05 + 0.06 * s, 0.10), egui::Align2::LEFT_TOP, name, FontId::proportional(20.0 * s), Color32::WHITE);
    if let Some(t) = title {
        p.text(at(0.5, 0.5), egui::Align2::CENTER_CENTER, format!("{t}\nstarting…"), FontId::proportional(14.0 * s), DIM);
        return;
    }
    // Where the clock is: bar.beat, and a dot per beat with the current one lit.
    if let Some(c) = &st.clock {
        let bar = u64::from(c.bar.max(1));
        let beat = c.beat.max(0.0);
        let (b, k) = ((beat as u64) / bar + 1, (beat as u64) % bar);
        p.text(at(0.05, 0.30), egui::Align2::LEFT_TOP, format!("{b}.{}", k + 1), FontId::monospace(30.0 * s), Color32::WHITE);
        p.text(at(0.05, 0.30 + 0.13 * s.min(1.2)), egui::Align2::LEFT_TOP, format!("{:.1} BPM{}", c.bpm, if c.playing { "" } else { "  ·  stopped" }), FontId::proportional(12.0 * s), DIM);
        for j in 0..bar {
            let lit = j == k && c.playing;
            let col = if lit { if j == 0 { crate::controls::CUE } else { crate::controls::ACCENT } } else { Color32::from_gray(45) };
            p.circle_filled(at(0.55 + 0.4 * (j as f32 + 0.5) / bar as f32, 0.36), 9.0 * s, col);
        }
    }
    // Its parameters, two columns.
    if let Some(d) = d {
        for (j, (n, v)) in d.params.iter().enumerate() {
            let pos = at(0.05 + 0.48 * (j % 2) as f32, 0.62 + 0.085 * (j / 2) as f32);
            p.text(pos, egui::Align2::LEFT_TOP, n, FontId::proportional(11.0 * s), DIM);
            p.text(pos + Vec2::new(0.42 * r.width(), 0.0), egui::Align2::RIGHT_TOP, v, FontId::proportional(11.0 * s), Color32::WHITE);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_decks_sit_side_by_side_at_their_shape_with_the_mixer_under_them() {
        let area = Rect::from_min_size(Pos2::new(12.0, 48.0), Vec2::new(1000.0, 544.0));
        let (r, rest) = tiles(2, area);
        assert_eq!(r.len(), 2);
        assert!((r[0].width() / r[0].height() - 1024.0 / 600.0).abs() < 0.01);
        assert!(r[0].right() < r[1].left());
        assert!(rest.unwrap().top() > r[0].bottom());
    }

    #[test]
    fn four_decks_fill_a_grid_inside_the_screen() {
        let area = Rect::from_min_size(Pos2::new(12.0, 48.0), Vec2::new(1000.0, 544.0));
        let (r, rest) = tiles(4, area);
        assert_eq!(r.len(), 4);
        assert!(rest.is_none());
        for t in &r { assert!(area.expand(0.5).contains_rect(*t), "{t:?}"); }
    }
}
