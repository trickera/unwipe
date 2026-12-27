//! The top of the window. Windows can only paint its own bar solid when transparency is off in the system,
//! so the app draws a translucent one: moving, resizing and the three buttons live here.
use crate::motion;
use crate::style::*;
use eframe::egui::{self, Color32, CursorIcon, Rect, ResizeDirection as Edge, Sense, Stroke, Ui, ViewportCommand as Do, pos2, vec2};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows_sys::Win32::Graphics::Dwm::*;
use winreg::{RegKey, enums::HKEY_CURRENT_USER};

pub const HEIGHT: f32 = 36.0;
const BUTTON: f32 = 46.0;
/// How far from the border the pointer still resizes the window.
const BORDER: f32 = 5.0;

/// Round corners, and the blur behind the bar when the user has transparency on in Windows.
pub fn prepare(cc: &eframe::CreationContext) {
    let Ok(h) = cc.window_handle() else { return };
    let RawWindowHandle::Win32(h) = h.as_raw() else { return };
    let h = h.hwnd.get() as _;
    let set = |what: i32, value: i32| unsafe { DwmSetWindowAttribute(h, what as u32, (&raw const value).cast(), 4) };
    set(DWMWA_USE_IMMERSIVE_DARK_MODE, 1);
    set(DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND);
    let blur = RegKey::predef(HKEY_CURRENT_USER).open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize").and_then(|k| k.get_value::<u32, _>("EnableTransparency")).is_ok_and(|v| v == 1);
    if blur && set(DWMWA_SYSTEMBACKDROP_TYPE, DWMSBT_TRANSIENTWINDOW) == 0 {
        let all = windows_sys::Win32::UI::Controls::MARGINS { cxLeftWidth: -1, cxRightWidth: -1, cyTopHeight: -1, cyBottomHeight: -1 };
        unsafe { DwmExtendFrameIntoClientArea(h, &all) };
    }
}

pub fn show(ui: &mut Ui) {
    let ctx = ui.ctx().clone();
    let window = ctx.content_rect();
    let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
    // Only reserves the space: the bar itself stays above everything, so a dialog never blocks closing the app.
    egui::Panel::top("frame").frame(egui::Frame::NONE).exact_size(HEIGHT).show_separator_line(false).show(ui, |_| {});
    let bar = Rect::from_min_size(window.min, vec2(window.width(), HEIGHT));
    egui::Area::new(egui::Id::unique("window-frame")).order(egui::Order::Tooltip).fixed_pos(bar.min).constrain(false).show(&ctx, |ui| {
        // In pictures there is nothing behind the window to show.
        let fill = if cfg!(feature = "screenshots") { PANEL } else { PANEL.gamma_multiply(0.62) };
        ui.painter().rect_filled(bar, 0.0, fill);
        let drag = ui.interact(bar, ui.scope_id().with("drag"), Sense::click_and_drag());
        if drag.double_clicked() {
            ctx.send_viewport_cmd(Do::Maximized(!maximized));
        } else if drag.drag_started_by(egui::PointerButton::Primary) {
            ctx.send_viewport_cmd(Do::StartDrag);
        }
        for (n, name) in ["Close", "Maximize", "Minimize"].into_iter().enumerate() {
            let r = Rect::from_min_size(pos2(bar.right() - BUTTON * (n + 1) as f32, bar.top()), vec2(BUTTON, HEIGHT));
            let resp = ui.interact(r, ui.scope_id().with(name), Sense::click());
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
            let over = motion::hover(&resp);
            ui.painter().rect_filled(r, 0.0, if n == 0 { Color32::from_rgb(196, 43, 28) } else { Color32::from_white_alpha(26) }.gamma_multiply(over));
            symbol(ui, r.center(), n, maximized, Stroke::new(1.0, mix(DIM, TEXT, over.max(0.55))));
            if resp.clicked() {
                ctx.send_viewport_cmd([Do::Close, Do::Maximized(!maximized), Do::Minimized(true)][n].clone());
            }
        }
    });
    if !maximized {
        resize(&ctx, window);
    }
}

fn symbol(ui: &Ui, c: egui::Pos2, n: usize, maximized: bool, s: Stroke) {
    let p = ui.painter();
    match n {
        0 => {
            p.line_segment([c + vec2(-5.0, -5.0), c + vec2(5.0, 5.0)], s);
            p.line_segment([c + vec2(-5.0, 5.0), c + vec2(5.0, -5.0)], s);
        }
        1 if maximized => {
            p.rect_stroke(Rect::from_center_size(c + vec2(-1.0, 1.0), vec2(8.0, 8.0)), 1.0, s, egui::StrokeKind::Middle);
            p.line(vec![c + vec2(-3.0, -5.0), c + vec2(5.0, -5.0), c + vec2(5.0, 3.0)], s);
        }
        1 => {
            p.rect_stroke(Rect::from_center_size(c, vec2(10.0, 10.0)), 1.0, s, egui::StrokeKind::Middle);
        }
        _ => {
            p.line_segment([c + vec2(-5.0, 0.0), c + vec2(5.0, 0.0)], s);
        }
    }
}

fn edge(window: Rect, p: egui::Pos2) -> Option<(Edge, CursorIcon)> {
    let (w, e, n, s) = (p.x < window.left() + BORDER, p.x > window.right() - BORDER, p.y < window.top() + BORDER, p.y > window.bottom() - BORDER);
    Some(match (w, e, n, s) {
        (true, _, true, _) => (Edge::NorthWest, CursorIcon::ResizeNwSe),
        (_, true, true, _) => (Edge::NorthEast, CursorIcon::ResizeNeSw),
        (true, _, _, true) => (Edge::SouthWest, CursorIcon::ResizeNeSw),
        (_, true, _, true) => (Edge::SouthEast, CursorIcon::ResizeNwSe),
        (true, ..) => (Edge::West, CursorIcon::ResizeHorizontal),
        (_, true, ..) => (Edge::East, CursorIcon::ResizeHorizontal),
        (_, _, true, _) => (Edge::North, CursorIcon::ResizeVertical),
        (.., true) => (Edge::South, CursorIcon::ResizeVertical),
        _ => return None,
    })
}

/// The border belongs to an area above everything, so what is under it does not get the click.
fn resize(ctx: &egui::Context, window: Rect) {
    let Some((edge, cursor)) = ctx.pointer_latest_pos().filter(|p| window.contains(*p)).and_then(|p| edge(window, p)) else { return };
    let p = ctx.pointer_latest_pos().unwrap();
    egui::Area::new(egui::Id::unique("window-edge")).order(egui::Order::Debug).fixed_pos(p - vec2(BORDER, BORDER)).constrain(false).show(ctx, |ui| {
        let r = ui.allocate_response(vec2(BORDER * 2.0, BORDER * 2.0), Sense::drag()).on_hover_cursor(cursor);
        if r.is_pointer_button_down_on() && ctx.input(|i| i.pointer.primary_pressed()) {
            ctx.send_viewport_cmd(Do::BeginResize(edge));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, Pos2, RawInput};

    /// Presses and drags from one point, with a dialog open, and returns what was asked of the window.
    fn asked(from: Pos2, to: Pos2) -> Vec<Do> {
        let ctx = egui::Context::default();
        let button = |pos, pressed| Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        let mut v = vec![];
        for events in [vec![], vec![Event::PointerMoved(from)], vec![], vec![button(from, true)], vec![Event::PointerMoved(to)], vec![button(to, false)], vec![]] {
            let input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 700.0))), events, ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| {
                show(ui);
                egui::Modal::new(egui::Id::unique("dialog")).show(ui.ctx(), |ui| ui.label("open"));
            });
            out.textures_delta.clear();
            v.extend(out.viewport_output.into_values().flat_map(|o| o.commands).filter(|c| !matches!(c, Do::SetTheme(_))));
        }
        v
    }

    #[test]
    fn the_bar_works_even_with_a_dialog_open() {
        let click = |x, y| asked(pos2(x, y), pos2(x, y));
        assert_eq!(click(977.0, 18.0), [Do::Close]);
        assert_eq!(click(931.0, 18.0), [Do::Maximized(true)]);
        assert_eq!(click(885.0, 18.0), [Do::Minimized(true)]);
        assert_eq!(asked(pos2(400.0, 18.0), pos2(460.0, 60.0)), [Do::StartDrag]);
        for (x, y, e) in [(2.0, 300.0, Edge::West), (998.0, 300.0, Edge::East), (500.0, 698.0, Edge::South), (500.0, 2.0, Edge::North), (998.0, 698.0, Edge::SouthEast)] {
            assert_eq!(asked(pos2(x, y), pos2(x + 1.0, y)), [Do::BeginResize(e)]);
        }
        assert_eq!(click(500.0, 400.0), []);
    }
}
