//! Short transitions. They answer something the user did and never hold back a click.
//! With animations turned off in Windows, colors still fade and nothing moves.
use eframe::egui::{self, Id, Response, Ui, emath::easing};
use std::sync::OnceLock;
use windows_sys::Win32::UI::WindowsAndMessaging::{SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW};

/// Hover, press and check marks.
pub const QUICK: f32 = 0.12;
/// Screens, menus and rows that open.
pub const NORMAL: f32 = 0.18;

/// Tests and screenshots only care about the final state.
const INSTANT: bool = cfg!(any(test, feature = "screenshots"));

/// Whether Windows allows things to move on screen.
pub fn moves() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    !INSTANT
        && *ON.get_or_init(|| {
            let mut on = 1i32;
            unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, (&raw mut on).cast(), 0) == 0 || on != 0 }
        })
}

/// From 0 to 1 while `on`, and back. Turning around halfway continues from where it was.
pub fn fade(ctx: &egui::Context, id: Id, on: bool, time: f32) -> f32 {
    ctx.animate_bool_with_time_and_easing(id, on, if INSTANT { 0.0 } else { time }, easing::cubic_out)
}

pub fn hover(r: &Response) -> f32 {
    fade(&r.ctx, r.id.with("hover"), r.enabled() && (r.hovered() || r.has_focus()), QUICK)
}

#[derive(Clone, Copy)]
struct Glide {
    from: f32,
    to: f32,
    start: f64,
}

/// Follows `to`, starting again from the current position whenever the target changes.
pub fn glide(ctx: &egui::Context, id: Id, to: f32, time: f32) -> f32 {
    let now = ctx.input(|i| i.time);
    let at = |g: Glide| {
        let t = ((now - g.start) as f32 / time).clamp(0.0, 1.0);
        egui::lerp(g.from..=g.to, easing::cubic_out(t))
    };
    let old = ctx.data(|d| d.get_temp::<Glide>(id));
    let g = match old {
        Some(g) if g.to == to => g,
        Some(g) if moves() => Glide { from: at(g), to, start: now },
        _ => Glide { from: to, to, start: now },
    };
    ctx.data_mut(|d| d.insert_temp(id, g));
    let v = at(g);
    if v != to {
        ctx.request_repaint();
    }
    v
}

/// From 0 to 1 every time `key` changes. The first one shows up at once.
pub fn enter(ctx: &egui::Context, id: Id, key: u64) -> f32 {
    let now = ctx.input(|i| i.time);
    let (old, start) = ctx.data(|d| d.get_temp::<(u64, f64)>(id)).unwrap_or((key, f64::MIN));
    let start = if INSTANT { f64::MIN } else if old == key { start } else { now };
    ctx.data_mut(|d| d.insert_temp(id, (key, start)));
    let t = ((now - start) as f32 / NORMAL).clamp(0.0, 1.0);
    if t < 1.0 {
        ctx.request_repaint();
    }
    easing::cubic_out(t)
}

/// Content that opens and closes below its row.
pub fn reveal(ui: &mut Ui, id: Id, open: bool, f: impl FnOnce(&mut Ui)) {
    if !moves() {
        if open {
            f(ui);
        }
        return;
    }
    let mut s = egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, open);
    s.set_open(open);
    let k = s.openness(ui.ctx());
    s.show_body_unindented(ui, |ui| {
        ui.multiply_opacity(k);
        f(ui);
    });
}
