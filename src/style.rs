//! Colors, type and widgets. Color always means the category; the rest of the screen is graphite and white.
use crate::motion;
use eframe::egui::{self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, FontTweak, Rect, Response, RichText, Role, Sense, Shape, Stroke, StrokeKind, Ui, WidgetInfo, pos2, vec2};
use unwipe::catalog::Category;
use unwipe::language::{LANGUAGES, current};

pub const BACKDROP: Color32 = Color32::from_rgb(14, 15, 18);
pub const PANEL: Color32 = Color32::from_rgb(22, 24, 28);
pub const RAISED: Color32 = Color32::from_rgb(33, 36, 42);
pub const LINE: Color32 = Color32::from_rgb(47, 51, 59);
pub const TEXT: Color32 = Color32::from_rgb(241, 243, 246);
pub const DIM: Color32 = Color32::from_rgb(152, 159, 171);
pub const WARN: Color32 = Color32::from_rgb(245, 188, 84);
pub const ERROR: Color32 = Color32::from_rgb(255, 118, 110);
pub const GOOD: Color32 = Color32::from_rgb(88, 214, 158);

pub fn color(c: Category) -> Color32 {
    match c {
        Category::Ai => Color32::from_rgb(255, 128, 92),
        Category::Browser => Color32::from_rgb(70, 156, 255),
        Category::Look => Color32::from_rgb(186, 122, 255),
        Category::Secret => Color32::from_rgb(242, 200, 76),
        Category::Config => Color32::from_rgb(60, 205, 214),
        Category::Programs => Color32::from_rgb(76, 209, 142),
        Category::Game => Color32::from_rgb(255, 110, 176),
        Category::Personal => Color32::from_rgb(150, 162, 184),
    }
}

/// Sora for titles and numbers, the Windows Segoe for text. What they lack comes from the system CJK fonts.
pub fn fonts(ctx: &egui::Context) {
    let mut f = FontDefinitions::default();
    let win = |a: &str| std::fs::read(format!(r"C:\Windows\Fonts\{a}")).ok();
    let mut put = |n: &str, d: Option<FontData>| d.map(|d| { f.font_data.insert(n.into(), d.into()); n.to_owned() });
    let weight = |b: Vec<u8>, w: f32| FontData::from_owned(b).tweak(FontTweak { coords: egui::epaint::text::VariationCoords::new([(b"wght", w)]), ..Default::default() });

    let var = win("SegUIVar.ttf");
    let text = put("text", var.clone().map(|b| weight(b, 400.0)).or_else(|| win("segoeui.ttf").map(FontData::from_owned)));
    let strong = put("strong", var.map(|b| weight(b, 600.0)).or_else(|| win("seguisb.ttf").map(FontData::from_owned)));
    let title = put("title", Some(FontData::from_static(include_bytes!("../assets/fonts/Sora-Bold.ttf"))));
    let number = put("number", Some(FontData::from_static(include_bytes!("../assets/fonts/Sora-Regular.ttf"))));
    // The same ideographs are drawn differently in each language, so the order changes.
    let (cjk, cjk_bold) = if LANGUAGES[current()].code == "ja" { (["YuGothM.ttc", "msyh.ttc"], ["YuGothB.ttc", "msyhbd.ttc"]) } else { (["msyh.ttc", "YuGothM.ttc"], ["msyhbd.ttc", "YuGothB.ttc"]) };
    let cjk = put("cjk", cjk.into_iter().find_map(win).map(FontData::from_owned));
    let cjk_bold = put("cjk-bold", cjk_bold.into_iter().find_map(win).map(FontData::from_owned));

    // Sora has no Cyrillic or ideographs; mixed in, the title would have two widths.
    let title = if ["ru", "zh-CN", "ja"].contains(&LANGUAGES[current()].code) { strong.clone() } else { title };
    let base = f.families[&FontFamily::Proportional].clone();
    for (n, v) in [("", [&text, &cjk, &None]), ("strong", [&strong, &cjk_bold, &cjk]), ("title", [&title, &strong, &cjk_bold]), ("number", [&number, &text, &cjk])] {
        let v: Vec<String> = v.into_iter().flatten().cloned().chain(base.clone()).collect();
        f.families.insert(if n.is_empty() { FontFamily::Proportional } else { FontFamily::Name(n.into()) }, v);
    }
    ctx.set_fonts(f);
}

pub fn apply(ctx: &egui::Context) {
    fonts(ctx);
    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(|s| {
        let v = &mut s.visuals;
        v.panel_fill = BACKDROP;
        v.window_fill = PANEL;
        v.window_stroke = Stroke::new(1.0, LINE);
        v.window_corner_radius = CornerRadius::same(10);
        v.extreme_bg_color = BACKDROP;
        v.override_text_color = Some(TEXT);
        v.selection.bg_fill = Color32::from_rgb(66, 72, 84);
        v.selection.stroke = Stroke::new(1.5, TEXT);
        for (w, c) in [(&mut v.widgets.inactive, RAISED), (&mut v.widgets.hovered, LINE), (&mut v.widgets.active, LINE), (&mut v.widgets.open, LINE)] {
            w.weak_bg_fill = c;
            w.bg_fill = c;
            w.bg_stroke = Stroke::NONE;
            w.corner_radius = CornerRadius::same(7);
            w.expansion = 0.0;
        }
        // The radio dot uses bg_fill; in the button shade it disappears into the panel.
        v.widgets.inactive.bg_fill = Color32::from_rgb(68, 74, 86);
        // The outline of the text field; without it the password field disappears into the panel.
        v.widgets.inactive.bg_stroke = Stroke::new(1.0, LINE);
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, LINE);
        s.animation_time = if cfg!(any(test, feature = "screenshots")) { 0.0 } else { motion::NORMAL };
        s.spacing.item_spacing = vec2(8.0, 6.0);
        s.spacing.button_padding = vec2(14.0, 8.0);
        s.spacing.scroll = egui::style::ScrollStyle::thin();
        for (t, f) in s.text_styles.iter_mut() {
            f.size = match t {
                egui::TextStyle::Small => 12.5,
                egui::TextStyle::Heading => 26.0,
                _ => 14.5,
            };
        }
    });
}

pub fn font(name: &'static str, t: f32) -> FontId {
    FontId::new(t, FontFamily::Name(name.into()))
}
pub fn title(t: impl Into<String>, size: f32) -> RichText {
    RichText::new(t).font(font("title", size))
}
pub fn number(t: impl Into<String>, size: f32) -> RichText {
    RichText::new(t).font(font("number", size))
}
pub fn strong(t: impl Into<String>) -> RichText {
    RichText::new(t).font(font("strong", 14.5))
}
pub fn dim(t: impl Into<String>) -> RichText {
    RichText::new(t).size(13.0).color(DIM)
}

#[derive(Clone, Copy, PartialEq)]
pub enum Mark {
    No,
    Part,
    Yes,
}

pub fn checkbox(ui: &mut Ui, m: Mark, c: Color32, name: &str) -> Response {
    let (r, resp) = ui.allocate_exact_size(vec2(20.0, 20.0), if ui.is_enabled() { Sense::click() } else { Sense::hover() });
    let enabled = ui.is_enabled();
    resp.widget_info(|| WidgetInfo::selected(Role::CheckBox, enabled, m == Mark::Yes, name));
    let q = r.shrink(1.0);
    let p = ui.painter();
    let k = motion::fade(ui.ctx(), resp.id.with("tick"), m != Mark::No, motion::QUICK);
    if k < 1.0 {
        p.rect_stroke(q, 4.0, Stroke::new(1.5, mix(DIM.gamma_multiply(0.6), c, motion::hover(&resp))), StrokeKind::Inside);
    }
    if k > 0.0 {
        p.rect_filled(q, 4.0, c.gamma_multiply(k));
        let t = Stroke::new(2.2, BACKDROP.gamma_multiply(k));
        let em = |x: f32, y: f32| pos2(q.left() + q.width() * x, q.top() + q.height() * y);
        if m != Mark::Part {
            p.add(Shape::line(vec![em(0.24, 0.53), em(0.43, 0.72), em(0.77, 0.3)], t));
        } else {
            p.line_segment([em(0.27, 0.5), em(0.73, 0.5)], t);
        }
    }
    focus(ui, &resp, 6.0);
    resp
}

pub fn focus(ui: &Ui, r: &Response, radius: f32) {
    if r.has_focus() {
        ui.painter().rect_stroke(r.rect.expand(2.0), radius, Stroke::new(1.5, TEXT), StrokeKind::Outside);
    }
}

/// The main action of the screen. There is only one at a time.
pub fn main_button(ui: &mut Ui, t: &str, is_on: bool) -> Response {
    // The text is drawn separately so it sits in the middle, with whatever width the language needs.
    let g = ui.painter().layout_no_wrap(t.into(), font("strong", 15.0), if is_on { BACKDROP } else { DIM });
    let b = egui::Button::new("").min_size(vec2(g.size().x + 44.0, CONTROL));
    let r = ui.add_enabled_ui(is_on, |ui| if is_on { alive(ui, b, TEXT, Color32::from_rgb(206, 210, 217), 7.0, Stroke::NONE) } else { alive(ui, b, RAISED, RAISED, 7.0, Stroke::NONE) }).inner;
    r.widget_info(|| WidgetInfo::labeled(Role::Button, is_on, t));
    ui.painter().galley(r.rect.center() - g.size() / 2.0, g, TEXT);
    focus(ui, &r, 8.0);
    r
}

/// A button whose background fades on hover and dips when pressed.
fn alive(ui: &mut Ui, b: egui::Button<'_>, color: Color32, over: Color32, radius: f32, outline: Stroke) -> Response {
    let background = ui.painter().add(Shape::Noop);
    let r = ui.add(b.fill(Color32::TRANSPARENT).stroke(Stroke::NONE));
    let press = motion::fade(ui.ctx(), r.id.with("press"), r.is_pointer_button_down_on(), motion::QUICK);
    let area = if motion::moves() { r.rect.shrink(press) } else { r.rect };
    ui.painter().set(background, egui::epaint::RectShape::new(area, radius, mix(color, over, motion::hover(&r)), outline, StrokeKind::Inside));
    r
}

pub fn secondary(ui: &mut Ui, t: &str) -> Response {
    let r = alive(ui, egui::Button::new(t).min_size(vec2(0.0, CONTROL)), RAISED, LINE, 7.0, Stroke::new(1.0, LINE));
    focus(ui, &r, 8.0);
    r
}

pub fn warning(ui: &mut Ui, c: Color32, t: &str) {
    ui.horizontal_top(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(16.0, 18.0), Sense::hover());
        let m = r.center();
        ui.painter().add(Shape::convex_polygon(vec![pos2(m.x, m.y - 6.5), pos2(m.x + 7.5, m.y + 6.0), pos2(m.x - 7.5, m.y + 6.0)], c, Stroke::NONE));
        ui.painter().line_segment([pos2(m.x, m.y - 2.0), pos2(m.x, m.y + 1.8)], Stroke::new(1.6, BACKDROP));
        ui.painter().circle_filled(pos2(m.x, m.y + 4.0), 0.9, BACKDROP);
        ui.add(egui::Label::new(RichText::new(t).size(13.5)).wrap());
    });
}

/// Height of the controls that share a row: button, menu, field and tab always line up.
pub const CONTROL: f32 = 38.0;
/// Where the icon and the text start on every sidebar row.
const MARGIN: f32 = 12.0;
const ROW_TEXT: f32 = 40.0;

/// `up` goes from 0, pointing down, to 1, pointing up.
fn arrow(ui: &Ui, c: egui::Pos2, up: f32, color: Color32) {
    let y = 2.0 - 4.0 * up;
    ui.painter().add(Shape::line(vec![c + vec2(-4.0, -y), c + vec2(0.0, y), c + vec2(4.0, -y)], Stroke::new(1.5, color)));
}

/// Sidebar row: icon and text in the same columns, with the background going edge to edge.
pub fn side_row(ui: &mut Ui, i: Icon, name: &str, sel: bool, enabled: bool) -> Response {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), if enabled { Sense::click() } else { Sense::hover() });
    let (over, chosen) = (motion::hover(&resp), motion::fade(ui.ctx(), resp.id.with("chosen"), sel, motion::NORMAL));
    ui.painter().rect_filled(r, 8.0, RAISED.gamma_multiply(0.55 * over * (1.0 - chosen)));
    let c = mix(DIM, TEXT, over.max(chosen));
    icon(ui.painter(), Rect::from_center_size(pos2(r.left() + MARGIN + 8.0, r.center().y), vec2(16.0, 16.0)), i, c);
    let g = ui.painter().layout_no_wrap(name.into(), font("strong", 14.5), c);
    ui.painter().galley(pos2(r.left() + ROW_TEXT, r.center().y - g.size().y / 2.0), g, c);
    focus(ui, &resp, 8.0);
    resp
}

/// Background of a list row: faint on hover, solid while it is open.
pub fn lit_row(ui: &Ui, background: egui::layers::ShapeIdx, area: Rect, r: &Response, open: bool) {
    let open = motion::fade(ui.ctx(), r.id.with("open"), open, motion::NORMAL);
    ui.painter().set(background, Shape::rect_filled(area, 8.0, PANEL.gamma_multiply((0.6 * motion::hover(r)).max(open))));
}

/// Row of an open menu. `sel` puts the check mark on the right; `None` is for action menus, which have no choice.
pub fn menu_row(ui: &mut Ui, name: &str, sel: Option<bool>) -> Response {
    let sel = sel.unwrap_or(false);
    let g = ui.painter().layout_no_wrap(name.into(), if sel { font("strong", 14.5) } else { FontId::proportional(14.5) }, TEXT);
    let wide = (g.size().x + 16.0 + 28.0).max(ui.available_width());
    let (r, resp) = ui.allocate_exact_size(vec2(wide, 34.0), Sense::click());
    resp.widget_info(|| WidgetInfo::selected(Role::Button, true, sel, name));
    ui.painter().rect_filled(r, 6.0, LINE.gamma_multiply(motion::hover(&resp)));
    ui.painter().galley(pos2(r.left() + 8.0, r.center().y - g.size().y / 2.0), g, TEXT);
    if sel {
        let c = pos2(r.right() - 16.0, r.center().y);
        ui.painter().add(Shape::line(vec![c + vec2(-5.0, 0.0), c + vec2(-1.5, 3.5), c + vec2(5.0, -3.5)], Stroke::new(1.8, TEXT)));
    }
    resp
}

/// Opens by itself the menu the screenshot asks for.
#[cfg(feature = "screenshots")]
fn screenshot_menu(b: &Response, text: &str) {
    if b.ctx.data(|d| d.get_temp::<String>(egui::Id::unique("screenshot-menu"))).is_some_and(|q| !q.is_empty() && text == q) {
        egui::Popup::open_id(&b.ctx, egui::Popup::default_response_id(b));
    }
}

fn popup_open(b: &Response) -> f32 {
    motion::fade(&b.ctx, b.id.with("popup"), egui::Popup::is_id_open(&b.ctx, egui::Popup::default_response_id(b)), motion::NORMAL)
}

/// The box of every menu: same padding, same border, and never narrower than the button that opened it.
fn menu_frame(b: &Response, width: f32, stays_open: bool, f: impl FnOnce(&mut Ui)) {
    // It slides out of the button that opened it.
    let near = popup_open(b);
    egui::Popup::menu(b)
        .gap(if motion::moves() { 6.0 * near } else { 6.0 })
        .width(width.max(b.rect.width()))
        .close_behavior(if stays_open { egui::PopupCloseBehavior::CloseOnClickOutside } else { egui::PopupCloseBehavior::CloseOnClick })
        .frame(egui::Frame::new().fill(RAISED).stroke(Stroke::new(1.0, LINE)).corner_radius(10.0).inner_margin(5.0).shadow(egui::Shadow { offset: [0, 8], blur: 24, spread: 0, color: Color32::from_black_alpha(110) }))
        .show(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            f(ui)
        });
}

/// Button with an arrow that opens a menu. `width` 0 follows the text.
pub fn menu(ui: &mut Ui, text: &str, width: f32, menu_width: f32, stays_open: bool, f: impl FnOnce(&mut Ui)) -> Response {
    let maximum = if width > 0.0 { width - 46.0 } else { (ui.available_width() - 46.0).clamp(60.0, 420.0) };
    let mut job = egui::text::LayoutJob::simple_singleline(text.into(), FontId::proportional(14.5), TEXT);
    job.wrap = egui::text::TextWrapping::truncate_at_width(maximum);
    let g = ui.painter().layout_job(job);
    let (r, resp) = ui.allocate_exact_size(vec2(if width > 0.0 { width } else { g.size().x + 46.0 }, CONTROL), if ui.is_enabled() { Sense::click() } else { Sense::hover() });
    let is_on = ui.is_enabled();
    resp.widget_info(|| WidgetInfo::labeled(Role::ComboBox, is_on, text));
    let up = popup_open(&resp);
    ui.painter().rect(r, 8.0, mix(RAISED, LINE, motion::hover(&resp).max(up)), Stroke::new(1.0, LINE), StrokeKind::Inside);
    ui.painter().galley(pos2(r.left() + 14.0, r.center().y - g.size().y / 2.0 + 1.0), g, TEXT);
    arrow(ui, pos2(r.right() - 17.0, r.center().y), up, DIM);
    focus(ui, &resp, 9.0);
    #[cfg(feature = "screenshots")]
    screenshot_menu(&resp, text);
    menu_frame(&resp, menu_width, stays_open, f);
    resp
}

/// The same menu, looking like a sidebar row.
pub fn side_menu(ui: &mut Ui, i: Icon, text: &str, is_on: bool, f: impl FnOnce(&mut Ui)) -> Response {
    let resp = side_row(ui, i, text, false, is_on);
    resp.widget_info(|| WidgetInfo::labeled(Role::ComboBox, is_on, text));
    arrow(ui, pos2(resp.rect.right() - 17.0, resp.rect.center().y), 1.0 - popup_open(&resp), DIM);
    #[cfg(feature = "screenshots")]
    screenshot_menu(&resp, text);
    menu_frame(&resp, 0.0, false, f);
    resp
}

/// Tabs of a single screen, on one track. Returns the one that was clicked.
pub fn tabs(ui: &mut Ui, items: &[(String, Color32, String)], current: usize) -> Option<usize> {
    let mut clicked_one = None;
    let groups: Vec<_> = items.iter().map(|(s, c, _)| ui.painter().layout_no_wrap(s.clone(), font("strong", 14.0), *c)).collect();
    let wide: f32 = groups.iter().map(|g| g.size().x + 28.0).sum::<f32>() + 6.0;
    let (track, _) = ui.allocate_exact_size(vec2(wide, CONTROL), Sense::hover());
    ui.painter().rect(track, 9.0, PANEL, Stroke::new(1.0, LINE), StrokeKind::Inside);
    let pill = ui.painter().add(Shape::Noop);
    let id = ui.scope_id().with(("tabs", items.len()));
    let mut x = track.left() + 3.0;
    for (n, g) in groups.into_iter().enumerate() {
        let r = Rect::from_min_size(pos2(x, track.top() + 3.0), vec2(g.size().x + 28.0, CONTROL - 6.0));
        x = r.right();
        let resp = ui.interact(r, ui.scope_id().with(("tab", n, &items[0].0.len(), items.len())), Sense::click());
        resp.widget_info(|| WidgetInfo::selected(Role::Tab, true, n == current, &items[n].0));
        if n == current {
            // Relative to the track, so resizing the window moves nothing.
            let start = motion::glide(ui.ctx(), id.with("start"), r.left() - track.left(), motion::NORMAL);
            let wide = motion::glide(ui.ctx(), id.with("width"), r.width(), motion::NORMAL);
            ui.painter().set(pill, Shape::rect_filled(Rect::from_min_size(pos2(track.left() + start, r.top()), vec2(wide, r.height())), 6.0, LINE));
        } else {
            ui.painter().rect_filled(r, 6.0, RAISED.gamma_multiply(motion::hover(&resp)));
        }
        ui.painter().galley(r.center() - g.size() / 2.0, g, TEXT);
        focus(ui, &resp, 7.0);
        if resp.clicked() {
            clicked_one = Some(n);
        }
        if !items[n].2.is_empty() {
            resp.on_hover_text(&items[n].2);
        }
    }
    clicked_one
}

/// Number at the right end of the row, always with the same width, so what comes before it forms a column.
pub fn column(ui: &mut Ui, text: String, color: Color32) {
    let g = ui.painter().layout_no_wrap(text, font("number", 14.5), color);
    let (r, _) = ui.allocate_exact_size(vec2(g.size().x.max(76.0), 20.0), Sense::hover());
    ui.painter().galley(pos2(r.right() - g.size().x, r.center().y - g.size().y / 2.0), g, color);
}

/// One option among several. The whole row is clickable, with the dot in the checkbox column.
pub fn option_row(ui: &mut Ui, sel: bool, name: &str) -> Response {
    let g = ui.painter().layout_no_wrap(name.into(), FontId::proportional(14.5), TEXT);
    let (r, resp) = ui.allocate_exact_size(vec2(g.size().x + 32.0, 30.0), Sense::click());
    resp.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, sel, name));
    let c = pos2(r.left() + 10.0, r.center().y);
    let k = motion::fade(ui.ctx(), resp.id.with("chosen"), sel, motion::QUICK);
    ui.painter().circle_stroke(c, 8.25, Stroke::new(1.5, mix(DIM.gamma_multiply(0.6), TEXT, motion::hover(&resp).max(k))));
    ui.painter().circle_filled(c, 9.0, TEXT.gamma_multiply(k));
    ui.painter().circle_filled(c, 3.5, BACKDROP.gamma_multiply(k));
    ui.painter().galley(pos2(r.left() + 30.0, r.center().y - g.size().y / 2.0), g, TEXT);
    focus(ui, &resp, 7.0);
    resp
}

/// Button that goes along with a line of text.
pub fn small_button(ui: &mut Ui, t: &str) -> Response {
    ui.scope(|ui| {
        ui.spacing_mut().button_padding = vec2(10.0, 4.0);
        let r = alive(ui, egui::Button::new(RichText::new(t).size(13.0)).min_size(vec2(0.0, 28.0)), RAISED, LINE, 7.0, Stroke::new(1.0, LINE));
        focus(ui, &r, 8.0);
        r
    }).inner
}

/// Ordinary button, as tall as the other controls in the row.
pub fn button(ui: &mut Ui, t: &str) -> Response {
    let r = alive(ui, egui::Button::new(t).min_size(vec2(0.0, CONTROL)), RAISED, LINE, 8.0, Stroke::new(1.0, LINE));
    focus(ui, &r, 9.0);
    r
}

#[derive(Clone, Copy)]
pub enum Icon {
    Save,
    Restore,
    Disk,
    Settings,
    Chip,
    Language,
}

pub fn icon(p: &egui::Painter, r: Rect, i: Icon, c: Color32) {
    let s = Stroke::new(1.6, c);
    let em = |x: f32, y: f32| pos2(r.left() + r.width() * x, r.top() + r.height() * y);
    let l = |v: &[(f32, f32)]| {
        p.add(Shape::line(v.iter().map(|&(x, y)| em(x, y)).collect(), s));
    };
    match i {
        Icon::Save | Icon::Restore => {
            l(&[(0.12, 0.6), (0.12, 0.88), (0.88, 0.88), (0.88, 0.6)]);
            l(&[(0.5, 0.08), (0.5, 0.64)]);
            if matches!(i, Icon::Save) { l(&[(0.28, 0.42), (0.5, 0.64), (0.72, 0.42)]) } else { l(&[(0.28, 0.3), (0.5, 0.08), (0.72, 0.3)]) }
        }
        Icon::Disk => {
            p.circle_stroke(r.center(), r.width() * 0.42, s);
            l(&[(0.5, 0.5), (0.5, 0.08)]);
            l(&[(0.5, 0.5), (0.86, 0.71)]);
        }
        Icon::Settings => {
            for (y, x) in [(0.2, 0.68), (0.5, 0.3), (0.8, 0.58)] {
                l(&[(0.08, y), (0.92, y)]);
                p.circle(em(x, y), r.width() * 0.12, BACKDROP, s);
            }
        }
        Icon::Chip => {
            p.rect_stroke(Rect::from_center_size(r.center(), r.size() * 0.56), 2.0, s, StrokeKind::Middle);
            p.rect_filled(Rect::from_center_size(r.center(), r.size() * 0.16), 0.0, c);
            for a in [0.36, 0.64] {
                for (x, y) in [(0.06, 0.22), (0.78, 0.94)] {
                    l(&[(a, x), (a, y)]);
                    l(&[(x, a), (y, a)]);
                }
            }
        }
        Icon::Language => {
            p.circle_stroke(r.center(), r.width() * 0.42, s);
            l(&[(0.08, 0.5), (0.92, 0.5)]);
            p.add(egui::epaint::EllipseShape::stroke(r.center(), vec2(r.width() * 0.19, r.width() * 0.42), s));
        }
    }
}

/// Stroke width of the wordmark, with the height of the letter "x" being 100.
const STROKE: f32 = 19.0;

/// The name drawn line by line. The "n" is the "u" turned around: undoing, which is what the app does.
/// Returns the strokes and the total width; `assets/brand/unwipe.svg` has the same drawing.
fn letters(which: &str) -> (Vec<Vec<egui::Pos2>>, f32) {
    let m = STROKE / 2.0;
    let (tall, lower) = (m, 100.0 - m);
    // Points with the radius of each corner; radius 0 is a sharp corner.
    let stroke_line = |x: f32, v: &[(f32, f32, f32)]| {
        let q = |i: usize| pos2(x + v[i].0, v[i].1);
        let mut l = vec![];
        for i in 0..v.len() {
            let r = v[i].2;
            if r == 0.0 {
                l.push(q(i));
                continue;
            }
            let (c, from, to) = (q(i), (q(i - 1) - q(i)).normalized() * r, (q(i + 1) - q(i)).normalized() * r);
            l.extend((0..=16).map(|n| {
                let a = n as f32 / 16.0 * std::f32::consts::FRAC_PI_2;
                c + from * (1.0 - a.sin()) + to * (1.0 - a.cos())
            }));
        }
        l
    };
    const R: f32 = 23.0;
    let (mut v, mut x) = (vec![], m);
    for c in which.chars() {
        let wide = match c {
            'u' => { v.push(stroke_line(x, &[(0.0, 0.0, 0.0), (0.0, lower, R), (58.0, lower, R), (58.0, 0.0, 0.0)])); 58.0 }
            'n' => { v.push(stroke_line(x, &[(0.0, 100.0, 0.0), (0.0, tall, R), (58.0, tall, R), (58.0, 100.0, 0.0)])); 58.0 }
            'w' => {
                v.push(stroke_line(x, &[(0.0, 0.0, 0.0), (0.0, lower, R), (54.0, lower, R), (54.0, 0.0, 0.0)]));
                v.push(stroke_line(x, &[(54.0, 0.0, 0.0), (54.0, lower, R), (108.0, lower, R), (108.0, 0.0, 0.0)]));
                108.0
            }
            'i' => {
                v.push(stroke_line(x, &[(0.0, 0.0, 0.0), (0.0, 100.0, 0.0)]));
                v.push(stroke_line(x, &[(0.0, -36.0, 0.0), (0.0, -36.0 + STROKE, 0.0)]));
                0.0
            }
            'p' => { v.push(stroke_line(x, &[(0.0, 136.0, 0.0), (0.0, tall, R), (58.0, tall, R), (58.0, lower, R), (0.0, lower, 0.0)])); 58.0 }
            _ => { v.push(stroke_line(x, &[(54.0, lower, 0.0), (0.0, lower, R), (0.0, tall, R), (58.0, tall, R), (58.0, 54.0, 0.0), (0.0, 54.0, 0.0)])); 58.0 }
        };
        x += wide + STROKE + 25.0;
    }
    (v, x - m - 25.0)
}

/// The name is the brand. `height` is that of the body of the letters.
pub fn wordmark(ui: &mut Ui, height: f32) {
    let (strokes, wide) = letters("unwipe");
    let k = height / 100.0;
    let (r, resp) = ui.allocate_exact_size(vec2(wide * k, height * 1.72), Sense::hover());
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, "Unwipe"));
    let zero = r.min + vec2(0.0, height * 0.36);
    for l in strokes {
        ui.painter().add(Shape::line(l.into_iter().map(|p| zero + p.to_vec2() * k).collect(), Stroke::new(STROKE * k, TEXT)));
    }
}

/// Window icon: just the "u", because Windows requires an image in the taskbar.
pub fn window_icon() -> egui::IconData {
    const N: usize = 64;
    let (strokes, wide) = letters("u");
    let k = 34.0 / 100.0;
    let zero = vec2((N as f32 - wide * k) / 2.0, (N as f32 - 100.0 * k) / 2.0);
    let background = Rect::from_min_size(pos2(0.0, 0.0), vec2(N as f32, N as f32));
    let full = |d: f32| (0.5 - d).clamp(0.0, 1.0);
    let mut rgba = Vec::with_capacity(N * N * 4);
    for i in 0..N * N {
        let p = pos2((i % N) as f32 + 0.5, (i / N) as f32 + 0.5);
        let near = strokes.iter().flat_map(|l| l.windows(2)).map(|s| {
            let (a, b) = (zero.to_pos2() + s[0].to_vec2() * k, zero.to_pos2() + s[1].to_vec2() * k);
            let t = ((p - a).dot(b - a) / (b - a).length_sq().max(1e-6)).clamp(0.0, 1.0);
            p.distance(a + (b - a) * t)
        });
        let font = full(near.fold(f32::MAX, f32::min) - STROKE * k / 2.0);
        // Rounded square.
        let q = (p - background.center()).abs() - background.size() / 2.0 + vec2(14.0, 14.0);
        let alpha = full(q.max(egui::Vec2::ZERO).length() - 14.0);
        let c = mix(Color32::from_rgb(20, 22, 27), TEXT, font);
        rgba.extend([c.r(), c.g(), c.b(), (alpha * 255.0) as u8]);
    }
    egui::IconData { rgba, width: N as u32, height: N as u32 }
}

pub const BLOCK: f32 = 11.0;
pub const STEP: f32 = 14.0;

/// The disk map: each little square is worth the same number of bytes. `colors` already comes in order, column by column.
pub fn block_map(ui: &mut Ui, rows: usize, colors: impl FnOnce(usize, usize) -> Vec<Color32>) -> (Rect, Response, usize) {
    let columns = ((ui.available_width() + STEP - BLOCK) / STEP).floor().max(1.0) as usize;
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), rows as f32 * STEP - (STEP - BLOCK)), Sense::hover());
    let p = ui.painter();
    for (n, c) in colors(columns * rows, columns).into_iter().enumerate() {
        let m = r.min + vec2((n / rows) as f32 * STEP, (n % rows) as f32 * STEP);
        p.rect_filled(Rect::from_min_size(m, vec2(BLOCK, BLOCK)), 2.0, c);
    }
    (r, resp, columns)
}

pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    a.lerp_to_gamma(b, t.clamp(0.0, 1.0))
}
