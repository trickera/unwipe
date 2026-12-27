mod clean;
mod disk;
mod hardware;
mod guide;

use crate::motion;
use crate::style::*;
use clean::Cleanup;
use disk::Space;
use hardware::Drivers;
use guide::{StepDone, Guide};
use eframe::egui::{self, Align, Align2, Color32, Layout, Rect, RichText, Sense, Stroke, Ui, pos2, vec2};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::mpsc::{Receiver, Sender, channel};
use unwipe::backup::{self, Outcome};
use unwipe::catalog::{self, Category, Item};
use unwipe::destination::{self, Destination};
use unwipe::disk::memory::Memory;
use unwipe::disk::rules::Analysis;
use unwipe::ai::{self, Advice, Assistant};
use unwipe::language::{self, LANGUAGES, t, tf};
use unwipe::{drivers, pc_check};
use unwipe::known_folders::KnownFolders;
use unwipe::restore::{self, Opened, Target};
use unwipe::{Progress, look, warnings, vault::MIN_PASSWORD, lists, system, size_text};

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Save,
    Restore,
    Space,
    Clean,
    Drivers,
}

enum Msg {
    Items(Vec<Item>),
    Extra(Item),
    Clouds(Vec<String>),
    Free(Destination, Option<u64>),
    Chosen(Tab, Destination),
    Backups(Destination, Result<Vec<String>, String>),
    Opened(Result<Box<Opened>, String>),
    SaveDone(Result<(Box<Outcome>, Result<bool, String>), String>),
    Restored(Result<(Vec<String>, Option<PathBuf>), String>),
    /// Windows settings applied from the report.
    Adjusted(Result<Vec<String>, String>),
    /// A step of the guide finished.
    Step(Box<StepDone>),
    Missing(Result<Vec<lists::ManualProgram>, String>),
    Hosts(Result<bool, String>),
    Excerpt(PathBuf),
    /// Who answered, whether it was about the disk, the items in the order asked and the answer.
    Advices(Assistant, bool, Vec<String>, Result<Vec<Advice>, String>),
    Scanned(Option<Analysis>),
    Removed(Box<unwipe::disk::Item>, Result<unwipe::disk::delete::Outcome, String>),
    Finished(u64, Vec<String>),
    Apps(Vec<&'static (&'static str, &'static str)>),
    Cleaned(Result<String, String>),
    Checked(Vec<pc_check::Finding>),
    Drivers(Result<Box<drivers::Found>, String>),
    Downloaded(drivers::Maker, Result<PathBuf, String>),
    /// Whether a restart is needed.
    DriversInstalled(Result<bool, String>),
}

#[derive(Clone, Copy, PartialEq)]
enum Doing {
    Analyzing,
    Saving,
    Restoring,
    Scanning,
    Deleting,
}

#[derive(Default)]
struct Report {
    good: bool,
    title: String,
    rows: Vec<String>,
    warnings: Vec<String>,
    open: Option<PathBuf>,
    /// The previous look, kept so it can be brought back.
    undo: Option<PathBuf>,
    /// Folders of the items the user can still apply from here.
    windows: Option<PathBuf>,
    programs: Option<PathBuf>,
}

#[derive(Default)]
struct RestoreState {
    place: Option<Destination>,
    list: Vec<String>,
    reading: bool,
    chosen: Option<String>,
    password: String,
    open_now: Option<Arc<Opened>>,
    ticked: HashSet<String>,
    original: bool,
    folder: Option<PathBuf>,
    guide: Option<Guide>,
}

#[derive(Default)]
struct Opinion {
    is_open: bool,
    /// Disk items being asked about. Empty: the backup list.
    disk: Vec<String>,
    found_ones: Vec<Assistant>,
    assistant: Option<Assistant>,
    excerpts: Vec<PathBuf>,
    refused: bool,
    thinking: bool,
    /// Who answered and what it said about each item.
    from: Option<Assistant>,
    advices: HashMap<String, Advice>,
    fail: Option<String>,
}

type Photos = (PathBuf, Vec<usize>, usize, u32);

pub struct App {
    tab: Tab,
    items: Vec<Item>,
    ticked: HashSet<String>,
    expanded: HashSet<String>,
    closed_ones: HashSet<Category>,
    clouds: Vec<String>,
    destination: Option<Destination>,
    free: Option<u64>,
    confirming: bool,
    running: HashSet<String>,
    password: [String; 2],
    doing: Option<(Doing, Arc<Progress>)>,
    report: Option<Report>,
    restore: RestoreState,
    opinion: Opinion,
    cleanup: Cleanup,
    drivers: Drivers,
    space: Space,
    fail: Option<String>,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    #[cfg_attr(not(feature = "screenshots"), allow(dead_code))]
    shots: Option<Photos>,
}

impl App {
    pub fn new(ctx: &egui::Context, shots: Option<(PathBuf, Option<String>)>) -> Self {
        let mut a = Self::idle(ctx, shots, Memory::this_pc());
        a.analyze(ctx);
        a.in_background(ctx, || Msg::Clouds(destination::clouds()));
        a
    }

    fn idle(ctx: &egui::Context, shots: Option<(PathBuf, Option<String>)>, mem: Memory) -> Self {
        apply(ctx);
        let (tx, rx) = channel();
        Self {
            tab: Tab::Save,
            items: vec![],
            ticked: HashSet::new(),
            expanded: HashSet::new(),
            closed_ones: HashSet::new(),
            clouds: vec![],
            destination: None,
            free: None,
            confirming: false,
            running: HashSet::new(),
            password: Default::default(),
            doing: None,
            report: None,
            restore: RestoreState::default(),
            opinion: Opinion::default(),
            cleanup: Cleanup::default(),
            drivers: Drivers::default(),
            space: Space::new(mem),
            fail: None,
            tx,
            rx,
            shots: shots.map(|(p, t)| (p, t.map_or((0..19).collect(), |t| t.split(',').filter_map(|n| n.parse::<usize>().ok()?.checked_sub(1)).collect()), 0, 0)),
        }
    }

    /// Runs off screen and returns a message.
    fn in_background(&self, ctx: &egui::Context, f: impl FnOnce() -> Msg + Send + 'static) {
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            let _ = tx.send(f());
            ctx.request_repaint();
        });
    }

    fn begin(&mut self, f: Doing) -> Arc<Progress> {
        let p = Arc::new(Progress::default());
        self.doing = Some((f, p.clone()));
        self.report = None;
        self.fail = None;
        p
    }

    fn analyze(&mut self, ctx: &egui::Context) {
        let p = self.begin(Doing::Analyzing);
        self.in_background(ctx, move || Msg::Items(catalog::analyze(&KnownFolders::this_pc(), &p)));
    }

    fn change_language(&mut self, ctx: &egui::Context, n: usize) {
        language::set_current(n);
        language::remember(n);
        fonts(ctx);
        self.report = None;
        self.space.forget();
        // Item names and warnings are written during the scan, which takes a second.
        self.analyze(ctx);
    }

    fn save(&mut self, ctx: &egui::Context) {
        let Some(d) = self.destination.clone() else { return };
        let items: Vec<Item> = self.chosen_items().cloned().collect();
        let password = std::mem::take(&mut self.password[0]);
        self.password[1].clear();
        self.confirming = false;
        let p = self.begin(Doing::Saving);
        if let Some(i) = items.first() {
            p.say(tf("Saving {0}", &[&i.name]));
        }
        self.in_background(ctx, move || {
            Msg::SaveDone(backup::save(&items, &KnownFolders::this_pc(), &d, &password, &p).map_err(|e| e.to_string()).map(|f| {
                // The app itself goes along: on a freshly installed Windows there is nowhere to open it from.
                let _ = std::env::current_exe().and_then(std::fs::read).and_then(|b| f.place.write_file("Unwipe.exe", &b));
                // In the cloud rclone already checked each part while uploading; downloading it all again is left for the user to request.
                let c = match &f.place {
                    Destination::Folder(_) => restore::open(&f.place, &password).and_then(|a| a.check(&p)).map(|_| true).map_err(|e| e.to_string()),
                    Destination::Cloud(_) => Ok(false),
                };
                (Box::new(f), c)
            }))
        });
    }

    fn receive(&mut self, ctx: &egui::Context) {
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Msg::Items(v) => {
                    // Scanning again (or changing the language) does not undo what the user already ticked.
                    if self.items.is_empty() {
                        self.ticked = v.iter().filter(|i| i.cat.default_on()).map(|i| i.id.clone()).collect();
                    }
                    let extras: Vec<Item> = self.items.drain(..).filter(|x| x.id.starts_with("extra") && v.iter().all(|i| i.id != x.id)).collect();
                    self.items = v;
                    self.items.extend(extras);
                    self.doing = None;
                }
                Msg::Extra(i) => {
                    if self.items.iter().all(|x| x.id != i.id) {
                        self.ticked.insert(i.id.clone());
                        self.items.push(i);
                    }
                }
                Msg::Clouds(v) => self.clouds = v,
                Msg::Free(d, l) if self.destination.as_ref() == Some(&d) => self.free = l,
                Msg::Free(..) => {}
                Msg::Chosen(Tab::Save, d) => {
                    self.free = None;
                    self.destination = Some(d.clone());
                    self.in_background(ctx, move || {
                        let l = d.free();
                        Msg::Free(d, l)
                    });
                }
                Msg::Chosen(_, d) => {
                    self.restore = RestoreState { place: Some(d.clone()), reading: true, ..Default::default() };
                    self.fail = None;
                    self.in_background(ctx, move || {
                        // The user may point straight at the folder of a backup.
                        if let Destination::Folder(p) = &d {
                            if p.join(backup::MANIFEST).is_file() {
                                if let (Some(parent_path), Some(n)) = (p.parent(), p.file_name()) {
                                    return Msg::Backups(Destination::Folder(parent_path.into()), Ok(vec![n.to_string_lossy().into_owned()]));
                                }
                            }
                        }
                        let v = d.backups().map_err(|e| e.to_string());
                        Msg::Backups(d, v)
                    });
                }
                Msg::Backups(d, r) => {
                    self.restore.reading = false;
                    self.restore.place = Some(d);
                    match r {
                        Ok(v) => {
                            self.restore.chosen = v.first().cloned();
                            self.restore.list = v;
                        }
                        Err(e) => self.fail = Some(e),
                    }
                }
                Msg::Opened(r) => {
                    self.restore.reading = false;
                    match r {
                        Ok(a) => {
                            self.restore.ticked = a.manifest.items.iter().map(|i| i.id.clone()).collect();
                            self.restore.guide = Some(Guide::new(&a, &unwipe::checkpoint::Checkpoint::this_pc()));
                            self.restore.open_now = Some(Arc::new(*a));
                            self.restore.password.clear();
                        }
                        Err(e) => self.fail = Some(e),
                    }
                }
                Msg::SaveDone(r) => {
                    self.doing = None;
                    self.report = Some(backup_report(r));
                }
                Msg::Restored(r) => {
                    self.doing = None;
                    let original = self.restore.original;
                    let kept_dir = |id: &str| Some(KnownFolders::this_pc().folder("DOCUMENTS").join("Unwipe").join(id)).filter(|p| original && self.restore.ticked.contains(id) && p.is_dir());
                    self.report = Some(match r {
                        Ok((v, undo)) => Report {
                            good: true,
                            title: t("Restored").into(),
                            rows: vec![t("Every part matches what was saved.").into()],
                            warnings: v,
                            open: self.restore.folder.clone().filter(|_| !original),
                            undo,
                            windows: kept_dir("windows"),
                            programs: kept_dir("programs"),
                        },
                        Err(e) => failed(t("Not everything was restored"), e),
                    });
                }
                Msg::Adjusted(r) => {
                    self.doing = None;
                    if let Some(x) = &mut self.report {
                        match r {
                            Ok(v) => {
                                x.windows = None;
                                x.rows.extend(v);
                            }
                            Err(e) => x.warnings.push(e),
                        }
                    }
                }
                Msg::Step(f) => {
                    self.doing = None;
                    self.report = self.restore.guide.as_mut().and_then(|g| g.step_ended(*f));
                }
                Msg::Missing(r) => {
                    if let Some(g) = &mut self.restore.guide {
                        g.programs_checked(r);
                    }
                }
                Msg::Hosts(r) => {
                    if let Some(g) = &mut self.restore.guide {
                        g.hosts_restored(r);
                    }
                }
                Msg::Excerpt(p) => {
                    self.opinion.refused = ai::forbidden(&p);
                    if !self.opinion.refused && !self.opinion.excerpts.contains(&p) {
                        self.opinion.excerpts.push(p);
                    }
                }
                Msg::Scanned(r) => {
                    self.doing = None;
                    self.space.scanned(r);
                }
                Msg::Removed(i, r) => self.space.gone(&i, r),
                Msg::Finished(free, skipped) => {
                    self.doing = None;
                    self.report = Some(self.space.finished(free, skipped));
                }
                Msg::Advices(_, true, ids, Ok(v)) => {
                    self.opinion.thinking = false;
                    self.space.advise(v.into_iter().filter_map(|c| Some((ids.get(c.n)?.clone(), c))).collect());
                }
                Msg::Advices(q, _, ids, r) => {
                    self.opinion.thinking = false;
                    match r {
                        Ok(v) => {
                            self.opinion.advices = v.into_iter().filter_map(|c| Some((ids.get(c.n)?.clone(), c))).collect();
                            self.opinion.from = Some(q);
                        }
                        Err(e) => self.opinion.fail = Some(e),
                    }
                }
                Msg::Apps(v) => self.cleanup.apps = Some(v),
                Msg::Cleaned(r) => {
                    self.cleanup = Cleanup { message: Some(r), page: self.cleanup.page, ..Default::default() };
                }
                Msg::Checked(v) => {
                    if self.shots.is_none() {
                        self.cleanup.checks = Some(v);
                    }
                }
                Msg::Drivers(r) => self.drivers.searched(r),
                Msg::Downloaded(m, r) => self.drivers.downloaded(m, r),
                Msg::DriversInstalled(r) => self.drivers.installed(r),
            }
        }
    }

    fn chosen_items(&self) -> impl Iterator<Item = &Item> {
        self.items.iter().filter(|i| self.ticked.contains(&i.id))
    }

    fn pick_a_folder(&self, ctx: &egui::Context, tab: Tab) {
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            if let Some(p) = rfd::FileDialog::new().pick_folder() {
                let _ = tx.send(Msg::Chosen(tab, Destination::Folder(p)));
                ctx.request_repaint();
            }
        });
    }

    fn place_menu(&self, ui: &mut Ui, tab: Tab, text: String) {
        menu(ui, &text, 0.0, 260.0, false, |ui| {
            if menu_row(ui, t("Folder, hard drive or USB stick"), None).clicked() {
                self.pick_a_folder(ui.ctx(), tab);
            }
            for n in &self.clouds {
                if menu_row(ui, &tf("Cloud {0}", &[&n.trim_end_matches(':')]), None).clicked() {
                    let _ = self.tx.send(Msg::Chosen(tab, Destination::Cloud(format!("{n}Unwipe"))));
                }
            }
            if self.clouds.is_empty() {
                ui.separator();
                ui.add(egui::Label::new(dim(t("To send straight to the cloud, set up rclone. Or choose your Google Drive folder."))).wrap());
            }
        });
    }

    fn layout(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        self.receive(&ctx);
        if self.doing.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(16));
        }
        let margin = |x, y| egui::Frame::new().fill(BACKDROP).inner_margin(egui::Margin::symmetric(x, y));
        egui::Panel::left("side").frame(egui::Frame::new().fill(PANEL).inner_margin(egui::Margin { left: 14, right: 14, top: 10, bottom: 20 })).exact_size(212.0).resizable(false).show_separator_line(false).show(ui, |ui| self.side(ui));
        // Each screen fades in over the same background.
        let screen = if self.doing.is_some() { 1 } else if self.report.is_some() { 2 } else { 3 + self.tab as u64 };
        ui.painter().rect_filled(ui.available_rect_before_wrap(), 0.0, BACKDROP);
        ui.multiply_opacity(motion::enter(&ctx, egui::Id::unique("screen"), screen));
        if self.doing.is_some() || self.report.is_some() {
            egui::CentralPanel::default().frame(margin(32, 26)).show(ui, |ui| if self.doing.is_some() { self.progress(ui) } else { self.end(ui) });
            return;
        }
        match self.tab {
            Tab::Save => {
                egui::Panel::bottom("destination").frame(egui::Frame::new().fill(PANEL).inner_margin(egui::Margin::symmetric(32, 14))).show_separator_line(false).show(ui, |ui| self.footer(ui));
                egui::CentralPanel::default().frame(margin(32, 26)).show(ui, |ui| self.list(ui));
                if self.confirming {
                    self.confirm(&ctx);
                } else if self.opinion.is_open {
                    self.ask_opinion(&ctx);
                }
            }
            Tab::Restore => {
                egui::CentralPanel::default().frame(margin(32, 26)).show(ui, |ui| self.restore_screen(ui));
            }
            Tab::Space => self.space_screen(ui, margin(32, 26)),
            Tab::Clean => self.clean_screen(ui, margin(32, 26)),
            Tab::Drivers => self.drivers_screen(ui, margin(32, 26)),
        }
    }

    fn side(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.add_space(12.0);
            wordmark(ui, 18.0);
        });
        ui.add_space(20.0);
        ui.spacing_mut().item_spacing.y = 4.0;
        let free = self.doing.is_none();
        let (pill, top) = (ui.painter().add(egui::Shape::Noop), ui.min_rect().top());
        for (a, n, i) in [(Tab::Save, t("Save"), Icon::Save), (Tab::Restore, t("Restore"), Icon::Restore), (Tab::Space, t("Free up space"), Icon::Disk), (Tab::Clean, t("Tune Windows"), Icon::Settings), (Tab::Drivers, t("Drivers"), Icon::Chip)] {
            let sel = self.tab == a;
            let resp = side_row(ui, i, n, sel, free);
            if sel {
                let y = top + motion::glide(ui.ctx(), egui::Id::unique("pill"), resp.rect.top() - top, motion::NORMAL);
                ui.painter().set(pill, egui::Shape::rect_filled(Rect::from_min_size(pos2(resp.rect.left(), y), resp.rect.size()), 8.0, RAISED));
            }
            resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, free, sel, n));
            if resp.clicked() {
                self.tab = a;
                self.report = None;
                self.fail = None;
            }
        }
        ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
            let mut n = language::current();
            side_menu(ui, Icon::Language, LANGUAGES[n].name, free, |ui| {
                for (k, i) in LANGUAGES.iter().enumerate() {
                    if menu_row(ui, i.name, Some(k == n)).clicked() {
                        n = k;
                    }
                }
            });
            if n != language::current() {
                self.change_language(&ui.ctx().clone(), n);
            }
        });
    }

    fn list(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.label(title(t("What can't be left behind?"), 23.0));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if button(ui, t("Scan again")).clicked() {
                    self.analyze(&ui.ctx().clone());
                }
                if button(ui, t("Add folder")).clicked() {
                    let (tx, ctx) = (self.tx.clone(), ui.ctx().clone());
                    std::thread::spawn(move || {
                        if let Some(p) = rfd::FileDialog::new().pick_folder() {
                            let _ = tx.send(Msg::Extra(catalog::extra(&p, &KnownFolders::this_pc())));
                            ctx.request_repaint();
                        }
                    });
                }
            });
        });
        ui.add_space(8.0);
        self.disk_map(ui);
        ui.add_space(8.0);
        self.ai_banner(ui);
        ui.add_space(6.0);
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            for c in Category::ALL {
                let ids: Vec<usize> = (0..self.items.len()).filter(|&n| self.items[n].cat == c).collect();
                if ids.is_empty() {
                    continue;
                }
                self.header(ui, c, &ids);
                motion::reveal(ui, egui::Id::unique(("group", c)), !self.closed_ones.contains(&c), |ui| {
                    for n in ids {
                        self.row(ui, n);
                    }
                });
                ui.add_space(14.0);
            }
        });
    }

    /// Everything that was found, in blocks of the same size. Lit goes into the backup; dim stays behind.
    fn disk_map(&self, ui: &mut Ui) {
        let everything: u64 = self.items.iter().map(|i| i.bytes).sum::<u64>().max(1);
        let mut bands: Vec<(Category, usize, u64)> = vec![];
        let ctx = ui.ctx().clone();
        let glow: HashMap<&str, f32> = self.items.iter().map(|i| (i.id.as_str(), ctx.animate_bool_with_time(egui::Id::unique(("glow", &i.id)), self.ticked.contains(&i.id), 0.25))).collect();
        let rows = 6;
        let (r, resp, _) = block_map(ui, rows, |total, _| {
            bands = share_out(&self.items, total);
            let mut v = Vec::with_capacity(total);
            for (c, n, bytes) in &bands {
                let items: Vec<&Item> = self.items.iter().filter(|i| i.cat == *c && i.bytes > 0).collect();
                for k in 0..*n {
                    // How much of this block is ticked.
                    let (start, end) = (*bytes as f64 * k as f64 / *n as f64, *bytes as f64 * (k + 1) as f64 / *n as f64);
                    let (mut pos, mut lit) = (0.0, 0.0);
                    for i in &items {
                        let b = i.bytes as f64;
                        lit += (end.min(pos + b) - start.max(pos)).max(0.0) * glow[i.id.as_str()] as f64;
                        pos += b;
                    }
                    let f = (lit / (end - start).max(1.0)) as f32;
                    v.push(mix(mix(PANEL, color(*c), 0.27), color(*c), if f > 0.001 { f.max(0.35) } else { 0.0 }));
                }
            }
            v
        });
        if let Some(m) = resp.hover_pos() {
            let k = ((m.x - r.left()) / STEP) as usize * rows + (((m.y - r.top()) / STEP) as usize).min(rows - 1);
            let mut pos = 0;
            for (c, n, bytes) in &bands {
                if (pos..pos + n).contains(&k) {
                    let going: u64 = self.chosen_items().filter(|i| i.cat == *c).map(|i| i.bytes).sum();
                    resp.on_hover_text_at_pointer(format!("{}\n{}", c.name(), tf("{0} of {1} ticked", &[&size_text(going), &size_text(*bytes)])));
                    break;
                }
                pos += n;
            }
        }
        let blocks: usize = bands.iter().map(|f| f.1).sum();
        ui.label(dim(tf("Each block is worth {0}. Lit goes into the backup, dim stays behind.", &[&size_text(everything / blocks.max(1) as u64)])));
    }

    fn ai_banner(&mut self, ui: &mut Ui) {
        let (mut follow, mut hide) = (false, false);
        ui.horizontal(|ui| {
            ui.set_min_height(34.0);
            if self.opinion.thinking {
                ui.spinner();
                ui.label(tf("{0} is looking at the list", &[&self.opinion.assistant.map_or("", Assistant::name)]));
            } else if let Some(q) = self.opinion.from {
                let n = self.opinion.advices.values().filter(|c| c.take).count();
                ui.label(tf("{0} would take {1} of {2} items. The reason is shown in each one.", &[&q.name(), &n, &self.opinion.advices.len()]));
                follow = button(ui, t("Tick what it suggested")).clicked();
                hide = button(ui, t("Dismiss")).clicked();
            } else {
                if button(ui, t("Ask an AI for its opinion")).clicked() {
                    self.open_opinion(vec![]);
                }
                match &self.opinion.fail {
                    Some(e) => warning(ui, ERROR, e),
                    None => {
                        ui.add(egui::Label::new(dim(t("Optional. Uses the one you already have installed, and you see first what will be sent."))).truncate());
                    }
                }
            }
        });
        if follow {
            for (id, c) in &self.opinion.advices {
                if c.take { self.ticked.insert(id.clone()); } else { self.ticked.remove(id); }
            }
        }
        if hide {
            self.opinion = Opinion::default();
        }
    }

    fn header(&mut self, ui: &mut Ui, c: Category, ids: &[usize]) {
        let yes = ids.iter().filter(|&&n| self.ticked.contains(&self.items[n].id)).count();
        let mark = if yes == 0 { Mark::No } else if yes == ids.len() { Mark::Yes } else { Mark::Part };
        let total: u64 = ids.iter().map(|&n| self.items[n].bytes).sum();
        ui.horizontal(|ui| {
            ui.set_min_height(34.0);
            ui.add_space(12.0);
            if checkbox(ui, mark, color(c), c.name()).clicked() {
                for &n in ids {
                    let id = self.items[n].id.clone();
                    if mark == Mark::Yes { self.ticked.remove(&id); } else { self.ticked.insert(id); }
                }
            }
            ui.add_space(6.0);
            let r = ui.add(egui::Label::new(title(c.name(), 15.5).color(color(c))).sense(Sense::click()).selectable(false)).on_hover_cursor(egui::CursorIcon::PointingHand);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(24.0);
                if total > 0 {
                    column(ui, size_text(total), DIM);
                }
                let is_open = !self.closed_ones.contains(&c);
                let s = ui.add(egui::Button::new(dim(if is_open { t("Collapse") } else { t("Show") })).fill(Color32::TRANSPARENT).stroke(Stroke::NONE));
                if r.clicked() || s.clicked() {
                    if is_open { self.closed_ones.insert(c); } else { self.closed_ones.remove(&c); }
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| ui.add(egui::Label::new(dim(c.explains())).truncate()));
            });
        });
    }

    fn row(&mut self, ui: &mut Ui, n: usize) {
        let i = &self.items[n];
        let advice = self.opinion.advices.get(&i.id);
        let (yes, open_now) = (self.ticked.contains(&i.id), self.expanded.contains(&i.id));
        let mut tick = false;
        let background = ui.painter().add(egui::Shape::Noop);
        let r = ui.scope(|ui| {
            ui.set_width(ui.available_width() - 12.0);
            ui.horizontal(|ui| {
                ui.set_min_height(44.0);
                ui.add_space(12.0);
                tick = checkbox(ui, if yes { Mark::Yes } else { Mark::No }, color(i.cat), &i.name).clicked();
                ui.add_space(6.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    ui.add_space(4.0);
                    ui.set_width((ui.available_width() - if advice.is_some() { 330.0 } else { 210.0 }).max(120.0));
                    ui.add(egui::Label::new(strong(&i.name)).selectable(false).truncate());
                    ui.add(egui::Label::new(dim(&i.desc)).selectable(false).truncate());
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.add_space(12.0);
                    let s = if i.generated { t("list").into() } else if !i.measured { t("could not open").into() } else { size_text(i.bytes) };
                    column(ui, s, if yes { TEXT } else { DIM });
                    if !i.warnings.is_empty() {
                        ui.add_space(8.0);
                        let s = if i.warnings.len() == 1 { t("1 warning").into() } else { tf("{0} warnings", &[&i.warnings.len()]) };
                        ui.add(egui::Label::new(RichText::new(s).size(13.0).color(WARN)).selectable(false));
                    }
                    if let Some(c) = advice {
                        ui.add_space(8.0);
                        let (s, color) = if c.take { (t("AI: take"), GOOD) } else { (t("AI: leave"), DIM) };
                        ui.add(egui::Label::new(RichText::new(s).size(13.0).color(color)).selectable(false));
                    }
                });
            });
            motion::reveal(ui, egui::Id::unique(("row", &i.id)), open_now, |ui| {
                egui::Frame::new().inner_margin(egui::Margin { left: 46, right: 16, top: 2, bottom: 12 }).show(ui, |ui| {
                    if let Some(c) = advice {
                        ui.add(egui::Label::new(RichText::new(tf("The AI said: {0}", &[&c.reason])).size(13.5)).wrap());
                    }
                    for a in &i.warnings {
                        warning(ui, WARN, a);
                    }
                    for p in i.roots.iter().take(8) {
                        ui.add(egui::Label::new(dim(p.display().to_string())).truncate());
                    }
                    if i.roots.len() > 8 {
                        ui.label(dim(tf("and {0} more", &[&(i.roots.len() - 8)])));
                    }
                    if !i.outside.is_empty() {
                        let mut v: Vec<&str> = i.outside.iter().map(|f| f.trim_start_matches("**/")).take(6).collect();
                        if i.outside.len() > 6 {
                            v.push(t("other caches"));
                        }
                        ui.add(egui::Label::new(dim(tf("Left out, because it is recreated or downloaded again: {0}", &[&v.join(", ")]))).wrap());
                    }
                });
            });
        });
        let area = r.response.rect;
        // The checkbox is on top, so clicking it does not open the row.
        let area_click = ui.interact(Rect::from_min_max(pos2(area.left() + 40.0, area.top()), pos2(area.right(), area.top() + 44.0)), ui.scope_id().with(("row", n)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        lit_row(ui, background, area, &area_click, open_now);
        focus(ui, &area_click, 8.0);
        let id = self.items[n].id.clone();
        if tick && !self.ticked.remove(&id) {
            self.ticked.insert(id);
        } else if area_click.clicked() && !self.expanded.remove(&id) {
            self.expanded.insert(id);
        }
    }

    fn footer(&mut self, ui: &mut Ui) {
        let bytes: u64 = self.chosen_items().map(|i| i.bytes).sum();
        let n = self.chosen_items().count();
        let everything: u64 = self.items.iter().map(|i| i.bytes).sum();
        let in_windows = matches!(&self.destination, Some(Destination::Folder(p)) if system::disk(p) == system::windows_drive());
        if in_windows {
            warning(ui, ERROR, t("This place is on the Windows disk and disappears when you format. Use it only for testing."));
        } else if let Some(l) = self.free.filter(|l| *l < bytes) {
            warning(ui, WARN, &tf("Only {0} free. It may fit once compressed, but it is risky.", &[&size_text(l)]));
        }
        ui.horizontal(|ui| {
            ui.set_min_height(46.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.label(number(size_text(bytes), 25.0));
                ui.label(dim(tf("{0} items ticked, out of {1} found", &[&n, &size_text(everything)])));
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if main_button(ui, t("Review and save"), n > 0 && self.destination.is_some()).clicked() {
                    self.confirming = true;
                    self.running = system::open_programs();
                }
                ui.add_space(4.0);
                let s = self.destination.as_ref().map_or(t("Choose where to keep it").into(), |d| short(&d.text(), 34));
                self.place_menu(ui, Tab::Save, s);
                if let Some(l) = self.free {
                    ui.label(dim(tf("{0} free", &[&size_text(l)])));
                }
            });
        });
    }

    fn window<R>(ctx: &egui::Context, id: &str, f: impl FnOnce(&mut Ui) -> R) -> (R, bool) {
        let m = egui::Modal::new(egui::Id::unique(id)).frame(egui::Frame::new().fill(PANEL).corner_radius(12.0).inner_margin(26.0).stroke(Stroke::new(1.0, LINE))).show(ctx, |ui| {
            ui.set_width(620.0);
            f(ui)
        });
        let leave = m.should_close();
        (m.inner, leave)
    }

    fn open_opinion(&mut self, disk: Vec<String>) {
        let o = &mut self.opinion;
        o.found_ones = Assistant::ALL.into_iter().filter(|q| q.locate().is_some()).collect();
        o.assistant = o.assistant.or(o.found_ones.first().copied());
        o.disk = disk;
        o.is_open = true;
        o.fail = None;
    }

    fn ask_opinion(&mut self, ctx: &egui::Context) {
        let about_disk: Vec<_> = self.opinion.disk.iter().filter_map(|id| self.space.items.iter().find(|i| i.id == *id)).collect();
        let is_about_disk = !self.opinion.disk.is_empty();
        let mut go = None;
        let l = KnownFolders::this_pc();
        let (to_close, outside) = Self::window(ctx, "opinion", |ui| {
            ui.label(title(t("Ask an AI for its opinion"), 21.0));
            ui.add_space(4.0);
            if self.opinion.found_ones.is_empty() {
                ui.add(egui::Label::new(t("I did not find Claude Code, Codex, Antigravity or OpenCode on this PC. Install one, sign in and try again.")).wrap());
                ui.add_space(10.0);
                return secondary(ui, t("Back")).clicked();
            }
            ui.add(egui::Label::new(t("It only recommends: you do the picking. The question goes straight from this PC to your account at the chosen AI company.")).wrap());
            ui.add_space(8.0);
            for q in self.opinion.found_ones.clone() {
                if option_row(ui, self.opinion.assistant == Some(q), q.name()).clicked() {
                    self.opinion.assistant = Some(q);
                }
            }
            let Some(q) = self.opinion.assistant else { return false };
            if !q.locked() {
                warning(ui, WARN, t("This program can open files on the PC by itself, and it cannot be blocked from here. If that bothers you, use Claude Code or Codex."));
            }
            ui.add_space(8.0);
            ui.label(strong(t("What it will see")));
            if is_about_disk {
                ui.add(egui::Label::new(dim(tf("Name, folder, size, date and the app's reason for {0} items. No file contents.", &[&about_disk.len()]))).wrap());
            } else {
                ui.add(egui::Label::new(dim(t("Name, folder, size and number of files of each item. Passwords, keys and the Keys and access category never go."))).wrap());
                let mut take_out = None;
                for (n, p) in self.opinion.excerpts.iter().enumerate() {
                    ui.horizontal(|ui| {
                        ui.set_min_height(28.0);
                        if small_button(ui, t("Remove")).clicked() {
                            take_out = Some(n);
                        }
                        ui.add(egui::Label::new(tf("Start of {0}", &[&l.neutral(p)])).truncate());
                    });
                }
                if let Some(n) = take_out {
                    self.opinion.excerpts.remove(n);
                }
                if button(ui, t("Also show the contents of a file")).clicked() {
                    let (tx, ctx) = (self.tx.clone(), ui.ctx().clone());
                    std::thread::spawn(move || {
                        if let Some(p) = rfd::FileDialog::new().pick_file() {
                            let _ = tx.send(Msg::Excerpt(p));
                            ctx.request_repaint();
                        }
                    });
                }
                if self.opinion.refused {
                    warning(ui, ERROR, t("That file usually holds a password or key, so I will not send it."));
                }
            }
            ui.add_space(4.0);
            let mut text = if is_about_disk { ai::disk_question(&about_disk, &l) } else { ai::question(&self.items, &self.opinion.excerpts, &l) };
            egui::CollapsingHeader::new(t("See exactly what will be sent")).show(ui, |ui| {
                egui::ScrollArea::vertical().max_height(200.0).show(ui, |ui| {
                    ui.add(egui::TextEdit::multiline(&mut text.as_str()).font(egui::TextStyle::Monospace).desired_width(f32::INFINITY));
                });
            });
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if main_button(ui, &tf("Send to {0}", &[&q.name()]), true).clicked() {
                    go = Some((q, std::mem::take(&mut text)));
                }
                secondary(ui, t("Back")).clicked()
            })
            .inner
        });
        if let Some((q, text)) = go {
            self.opinion.thinking = true;
            self.opinion.is_open = false;
            let ids = if is_about_disk { about_disk.iter().map(|i| i.id.clone()).collect() } else { self.items.iter().map(|i| i.id.clone()).collect() };
            self.in_background(ctx, move || Msg::Advices(q, is_about_disk, ids, ai::ask_ai(q, &text, is_about_disk).map_err(|e| e.to_string())));
        } else if to_close || outside {
            self.opinion.is_open = false;
        }
    }

    fn confirm(&mut self, ctx: &egui::Context) {
        let cautions: Vec<(String, String)> = self.chosen_items().flat_map(|i| i.warnings.iter().map(|a| (i.name.clone(), a.clone()))).collect();
        let busy: Vec<String> = self.chosen_items().filter(|i| i.to_close.iter().any(|f| self.running.contains(f))).map(|i| i.name.clone()).collect();
        let ((go, to_close), outside) = Self::window(ctx, "confirm", |ui| {
            ui.label(title(t("Before saving"), 21.0));
            ui.add_space(6.0);
            egui::ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                ui.set_width(605.0);
                if !busy.is_empty() {
                    ui.horizontal(|ui| {
                        ui.set_min_height(28.0);
                        ui.label(strong(t("Close these programs")).color(ERROR));
                        if small_button(ui, t("Check again")).clicked() {
                            self.running = system::open_programs();
                        }
                    });
                    ui.add(egui::Label::new(tf("{0}. While open they lock files, and whatever cannot be read is left out.", &[&busy.join(", ")])).wrap());
                    ui.add_space(10.0);
                }
                let mut before = "";
                for (n, a) in &cautions {
                    if n != before {
                        ui.add_space(4.0);
                        ui.label(strong(n));
                        before = n;
                    }
                    warning(ui, WARN, a);
                }
            });
            ui.add_space(12.0);
            ui.separator();
            ui.add_space(6.0);
            ui.label(strong(t("Create the backup password")));
            ui.add(egui::Label::new(dim(t("Everything is encrypted. Keep the password away from this PC: without it nobody opens the backup, not even you."))).wrap());
            ui.horizontal(|ui| {
                for (s, d) in self.password.iter_mut().zip([t("Password"), t("Repeat the password")]) {
                    ui.add(egui::TextEdit::singleline(s).password(true).hint_text(d).desired_width(280.0).min_size(vec2(0.0, CONTROL)).align(Align2::LEFT_CENTER).margin(vec2(12.0, 0.0)));
                }
            });
            let too_short = self.password[0].chars().count() < MIN_PASSWORD;
            let matching = self.password[0] == self.password[1];
            let s = if too_short { tf("Use at least {0} characters.", &[&MIN_PASSWORD]) } else if !matching { t("The two passwords do not match yet.").into() } else { t("Password ready.").into() };
            ui.label(dim(s).color(if !too_short && matching { GOOD } else { DIM }));
            ui.add_space(10.0);
            ui.horizontal(|ui| (main_button(ui, t("Save backup"), !too_short && matching).clicked(), secondary(ui, t("Back")).clicked())).inner
        });
        if go {
            self.save(ctx);
        } else if to_close || outside {
            self.confirming = false;
            self.password = Default::default();
        }
    }

    fn progress(&mut self, ui: &mut Ui) {
        let Some((f, p)) = &self.doing else { return };
        let (done, total, file_count) = (p.bytes.load(Relaxed), p.total.load(Relaxed), p.files.load(Relaxed));
        let part = if total > 0 { (done as f32 / total as f32).min(1.0) } else { 0.0 };
        let part = motion::glide(ui.ctx(), egui::Id::unique(("part", *f as u8)), part, motion::NORMAL);
        let rows = 12;
        ui.add_space(((ui.available_height() - 330.0) / 2.0).max(10.0));
        ui.label(title(p.now.lock().unwrap().clone(), 23.0));
        ui.label(dim(match f {
            Doing::Analyzing | Doing::Scanning => tf("{0} files, {1}. I only read names, sizes and dates.", &[&file_count, &size_text(done)]),
            _ if total > 0 => tf("{0} of {1}", &[&size_text(done.min(total)), &size_text(total)]),
            _ => String::new(),
        }));
        ui.add_space(14.0);
        // The same map as the list, now only with what is going, lighting up in the order it is written.
        let outgoing: Vec<Item> = if *f == Doing::Saving { self.chosen_items().cloned().collect() } else { vec![] };
        let clock = ui.input(|i| i.time) as f32;
        block_map(ui, rows, |n, columns| {
            if *f == Doing::Analyzing || total == 0 {
                // A sweep passing over the disk.
                let ahead = (clock * 0.45).fract() * (columns as f32 + 14.0);
                return (0..n)
                    .map(|k| {
                        let d = ahead - (k / rows) as f32 - ((k * 7 + k / rows * 5) % rows) as f32 * 0.35;
                        mix(RAISED, color(Category::ALL[(k / rows * 8 / columns).min(7)]), if (0.0..12.0).contains(&d) { 1.0 - d / 12.0 } else { 0.0 })
                    })
                    .collect();
            }
            let colors: Vec<Color32> = if outgoing.is_empty() { vec![TEXT; n] } else { share_out(&outgoing, n).into_iter().flat_map(|(c, q, _)| std::iter::repeat_n(color(c), q)).collect() };
            let until = part * n as f32;
            colors
                .into_iter()
                .enumerate()
                .map(|(k, c)| {
                    let d = until - k as f32;
                    mix(RAISED, c, if d >= 1.0 { 1.0 } else if d > 0.0 { 0.55 + 0.35 * (clock * 5.0).sin() } else { 0.12 })
                })
                .collect()
        });
        if *f != Doing::Analyzing {
            ui.add_space(18.0);
            let stopping = p.canceled();
            if ui.add_enabled(!stopping, egui::Button::new(if stopping { t("Stopping") } else { t("Cancel") })).clicked() {
                p.cancel.store(true, Relaxed);
            }
        }
    }

    fn end(&mut self, ui: &mut Ui) {
        let Some(r) = &self.report else { return };
        let (mut go_back, mut undo, mut windows, mut programs) = (false, None, None, None);
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.set_max_width(800.0);
            ui.label(title(&r.title, 26.0).color(if r.good { GOOD } else { ERROR }));
            for l in &r.rows {
                ui.add(egui::Label::new(l).wrap());
            }
            if r.windows.is_some() || r.programs.is_some() {
                ui.add_space(14.0);
                ui.label(title(t("Almost there"), 17.0));
                if let Some(p) = &r.windows {
                    ui.horizontal(|ui| {
                        if button(ui, t("Apply Windows settings")).clicked() {
                            windows = Some(p.clone());
                        }
                        ui.add(egui::Label::new(dim(t("PATH, variables, tasks and startup. Only adds what is missing."))).wrap());
                    });
                }
                if let Some(p) = &r.programs {
                    ui.horizontal(|ui| {
                        if button(ui, t("Install my programs")).clicked() {
                            programs = Some(p.clone());
                        }
                        ui.add(egui::Label::new(dim(t("Opens a terminal and winget downloads each one from its official source."))).wrap());
                    });
                }
            }
            if !r.warnings.is_empty() {
                ui.add_space(14.0);
                ui.label(title(t("Keep an eye on"), 17.0));
                for a in &r.warnings {
                    warning(ui, WARN, a);
                }
            }
            ui.add_space(18.0);
            ui.horizontal(|ui| {
                go_back = main_button(ui, t("Done"), true).clicked();
                if let Some(p) = &r.undo {
                    if secondary(ui, t("Undo the look")).clicked() {
                        undo = Some(p.clone());
                    }
                }
                if let Some(p) = &r.open {
                    if secondary(ui, t("Open folder")).clicked() {
                        let _ = std::process::Command::new("explorer").arg(p).spawn();
                    }
                }
            });
        });
        if go_back {
            self.report = None;
        }
        if let Some(d) = undo {
            let p = self.begin(Doing::Restoring);
            p.say(t("Undoing the look"));
            self.restore.ticked.clear();
            self.in_background(ui.ctx(), move || Msg::Restored(look::undo(&d, &KnownFolders::this_pc()).map(|v| (v, None)).map_err(|e| e.to_string())));
        }
        if let Some(d) = windows {
            let kept_dir = self.report.take();
            let p = self.begin(Doing::Restoring);
            self.report = kept_dir;
            p.say(t("Applying Windows settings"));
            self.in_background(ui.ctx(), move || Msg::Adjusted(lists::apply_settings(&d, &KnownFolders::this_pc()).map_err(|e| e.to_string())));
        }
        if let (Some(d), Some(x)) = (programs, &mut self.report) {
            match lists::install_programs(&d) {
                Ok(()) => x.programs = None,
                Err(e) => x.warnings.push(e.to_string()),
            }
        }
    }

    fn restore_screen(&mut self, ui: &mut Ui) {
        ui.label(title(t("Bring your things back"), 23.0));
        ui.label(dim(t("You can test it in a separate folder before formatting, without touching anything on the PC.")));
        ui.add_space(16.0);
        ui.horizontal(|ui| {
            let s = self.restore.place.as_ref().map_or(t("Where is the backup?").into(), |d| d.text());
            self.place_menu(ui, Tab::Restore, s);
            if self.restore.reading {
                ui.spinner();
            }
        });
        if let Some(e) = &self.fail {
            warning(ui, ERROR, e);
        }
        if self.restore.open_now.is_some() {
            self.choose_backup(ui);
            return;
        }
        let Some(place) = self.restore.place.clone() else { return };
        if self.restore.list.is_empty() {
            if !self.restore.reading && self.fail.is_none() {
                ui.label(t("I did not find a complete backup here. Choose the folder that contains Unwipe and the date."));
            }
            return;
        }
        ui.add_space(10.0);
        for n in self.restore.list.clone() {
            if option_row(ui, self.restore.chosen.as_ref() == Some(&n), &n).clicked() {
                self.restore.chosen = Some(n);
            }
        }
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            let r = ui.add(egui::TextEdit::singleline(&mut self.restore.password).password(true).hint_text(t("Backup password")).desired_width(280.0).min_size(vec2(0.0, CONTROL)).align(Align2::LEFT_CENTER).margin(vec2(12.0, 0.0)));
            let ok = !self.restore.reading && !self.restore.password.is_empty() && self.restore.chosen.is_some();
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if (main_button(ui, t("Open backup"), ok).clicked() || enter) && ok {
                self.restore.reading = true;
                self.fail = None;
                let (d, s) = (place.inside(self.restore.chosen.as_ref().unwrap()), self.restore.password.clone());
                self.in_background(ui.ctx(), move || Msg::Opened(restore::open(&d, &s).map(Box::new).map_err(|e| e.to_string())));
            }
        });
    }

    fn choose_backup(&mut self, ui: &mut Ui) {
        let a = self.restore.open_now.clone().unwrap();
        ui.label(dim(tf("Saved on {0} (UTC), by user {1}", &[&system::timestamp(a.manifest.created), &a.manifest.user_name])));
        ui.add_space(4.0);
        if let Some(g) = &mut self.restore.guide {
            if let Some(n) = tabs(ui, &[(t("Step by step").into(), TEXT, String::new()), (t("Choose items").into(), TEXT, String::new())], !g.open_now as usize) {
                g.open_now = n == 0;
            }
            ui.add_space(6.0);
            if g.open_now {
                self.guide_screen(ui);
                return;
            }
        }
        let h = (ui.available_height() - 188.0).max(120.0);
        egui::ScrollArea::vertical().max_height(h).auto_shrink([false, false]).show(ui, |ui| {
            for s in &a.manifest.items {
                let c = Category::ALL.into_iter().find(|c| c.code() == s.category).unwrap_or(Category::Personal);
                ui.horizontal(|ui| {
                    ui.set_min_height(36.0);
                    let yes = self.restore.ticked.contains(&s.id);
                    if checkbox(ui, if yes { Mark::Yes } else { Mark::No }, color(c), &s.name).clicked() && !self.restore.ticked.remove(&s.id) {
                        self.restore.ticked.insert(s.id.clone());
                    }
                    ui.add_space(4.0);
                    ui.label(strong(&s.name));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.add_space(12.0);
                        column(ui, size_text(s.bytes), if yes { TEXT } else { DIM });
                        if !s.failures.is_empty() {
                            ui.add_space(8.0);
                            ui.label(RichText::new(tf("{0} files were left out", &[&s.failures.len()])).size(13.0).color(WARN)).on_hover_text(s.failures.iter().take(12).cloned().collect::<Vec<_>>().join("\n"));
                        }
                    });
                });
            }
        });
        ui.separator();
        ui.add_space(6.0);
        if let Some(n) = tabs(ui, &[(t("In a separate folder, for testing").into(), TEXT, String::new()), (t("In the original place").into(), TEXT, String::new())], self.restore.original as usize) {
            self.restore.original = n == 1;
        }
        let mut folder = None;
        if self.restore.original {
            warning(ui, WARN, t("Whatever already exists there is renamed, never deleted. Close the programs first."));
            if self.restore.ticked.contains(look::ID) {
                ui.label(dim(t("To bring the look back, the taskbar disappears for a few seconds.")));
            }
        } else {
            let s = self.restore.folder.as_ref().map_or(t("Choose folder").into(), |p| p.display().to_string());
            if button(ui, &s).clicked() {
                folder = rfd::FileDialog::new().pick_folder();
            }
        }
        if folder.is_some() {
            self.restore.folder = folder;
        }
        ui.add_space(6.0);
        let ok = !self.restore.ticked.is_empty() && (self.restore.original || self.restore.folder.is_some());
        if main_button(ui, t("Restore"), ok).clicked() {
            self.restore(&ui.ctx().clone(), a);
        }
    }

    fn restore(&mut self, ctx: &egui::Context, a: Arc<Opened>) {
        let target = if self.restore.original { Target::Original } else { Target::Test(self.restore.folder.clone().unwrap()) };
        if target == Target::Original {
            let r = system::open_programs();
            let v: Vec<&str> = a.manifest.items.iter().filter(|s| self.restore.ticked.contains(&s.id) && s.to_close.iter().any(|f| r.contains(f))).map(|s| s.name.as_str()).collect();
            if !v.is_empty() {
                self.fail = Some(tf("Close these before restoring: {0}.", &[&v.join(", ")]));
                return;
            }
        }
        let ids: Vec<String> = self.restore.ticked.iter().cloned().collect();
        let p = self.begin(Doing::Restoring);
        self.in_background(ctx, move || {
            let l = KnownFolders::this_pc();
            let r = a.restore(&ids, &l, &target, &p).map_err(|e| e.to_string());
            Msg::Restored(r.map(|mut v| {
                let mut undo = None;
                // In the test folder the files are only there to look at; Windows does not change.
                if target == Target::Original && ids.iter().any(|i| i == look::ID) {
                    p.say(t("Reapplying the look"));
                    match look::apply(&l.folder("DOCUMENTS").join("Unwipe").join(look::ID), &l) {
                        Ok((before, notes)) => {
                            undo = Some(before);
                            v.extend(notes);
                        }
                        Err(e) => v.push(tf("The look came back as files, but it was not applied: {0}", &[&e])),
                    }
                }
                (v, undo)
            }))
        });
    }
}

/// Divides the map blocks among the categories, in proportion to the bytes. Any that exists gets at least one.
fn share_out(items: &[Item], blocks: usize) -> Vec<(Category, usize, u64)> {
    let everything: u64 = items.iter().map(|i| i.bytes).sum::<u64>().max(1);
    let mut v: Vec<(Category, usize, u64)> = Category::ALL
        .into_iter()
        .map(|c| (c, items.iter().filter(|i| i.cat == c).map(|i| i.bytes).sum::<u64>()))
        .filter(|x| x.1 > 0)
        .map(|(c, b)| (c, ((blocks as f64 * b as f64 / everything as f64).round() as usize).max(1), b))
        .collect();
    let total_size: usize = v.iter().map(|x| x.1).sum();
    if let Some(m) = v.iter_mut().max_by_key(|x| x.1) {
        m.1 = (m.1 + blocks).saturating_sub(total_size).max(1);
    }
    v
}

fn short(s: &str, max: usize) -> String {
    let c: Vec<char> = s.chars().collect();
    if c.len() > max { format!("…{}", c[c.len() - max + 1..].iter().collect::<String>()) } else { s.into() }
}

fn failed(title: &str, e: String) -> Report {
    let stopped = e.contains(t("cancelled"));
    Report { title: if stopped { t("Cancelled").into() } else { title.into() }, rows: vec![if stopped { t("Nothing half-done was used.").into() } else { e }], ..Default::default() }
}

fn backup_report(r: Result<(Box<Outcome>, Result<bool, String>), String>) -> Report {
    let (f, checked) = match r {
        Ok(x) => x,
        Err(e) => return failed(t("The backup did not finish"), e),
    };
    let failures: Vec<&String> = f.manifest.items.iter().flat_map(|i| &i.failures).collect();
    let mut rows = vec![format!("{} · {}", size_text(f.written), f.place.text())];
    rows.push(match &checked {
        Ok(true) => t("I reopened the whole backup with your password, and everything matches.").into(),
        Ok(false) => t("Each part was checked on upload. Before formatting, test the return in Restore.").into(),
        Err(e) => tf("Saved, but the check failed: {0}. Do not format relying on this backup.", &[e]),
    });
    let mut warnings = vec![];
    if !failures.is_empty() {
        let v: Vec<&str> = failures.iter().take(5).map(|s| s.as_str()).collect();
        warnings.push(format!("{}\n{}{}", tf("{0} files were left out", &[&failures.len()]), v.join("\n"), if failures.len() > 5 { format!("\n{}", t("The full list appears in Restore.")) } else { String::new() }));
    }
    warnings.extend(warnings::machine_wide());
    let good = checked.is_ok();
    Report { good, title: if good { t("Backup saved").into() } else { t("Backup with a problem").into() }, rows, warnings, open: if let Destination::Folder(p) = &f.place { Some(p.clone()) } else { None }, ..Default::default() }
}

impl eframe::App for App {
    fn clear_color(&self, _: &egui::Visuals) -> [f32; 4] {
        [0.0; 4]
    }

    fn ui(&mut self, ui: &mut Ui, _f: &mut eframe::Frame) {
        crate::frame::show(ui);
        self.layout(ui);
        #[cfg(feature = "screenshots")]
        self.take_screenshots(ui.ctx());
    }
}

#[cfg(feature = "screenshots")]
impl App {
    /// Goes through the screens and writes a PNG of each. Saves one small item to `_test` and restores it right there, never to the original place.
    fn take_screenshots(&mut self, ctx: &egui::Context) {
        const SCREENS: [&str; 19] = ["1-scanning", "2-list", "3-ai-opinion", "4-ask-opinion", "5-before-saving", "6-saving", "7-saved", "8-restore", "9-restored", "10-clean", "11-before-scanning", "12-space", "13-delete", "14-guide", "15-language-menu", "16-kind-menu", "17-settings-menu", "18-performance", "19-drivers"];
        const PASSWORD: &str = "screenshot-only-password";
        let Some((dir, order, k, q)) = self.shots.clone() else { return };
        let n = order[k];
        ctx.request_repaint();
        let target = dir.join(format!("{}.png", SCREENS[n]));
        // Saving is too fast with small items, so its picture is taken midway.
        let wait_until = if n == 5 { 12 } else { 60 };
        if q > wait_until {
            if target.exists() {
                if k + 1 == order.len() {
                    std::process::exit(0);
                }
                self.shots = Some((dir, order, k + 1, 0));
            }
            return;
        }
        if n > 0 && !(n == 5 && q > 0) && (self.doing.is_some() || self.restore.reading || (n == 9 && q > 0 && self.cleanup.apps.is_none())) {
            return;
        }
        if q == 0 {
            let _ = std::fs::remove_file(&target);
            match n {
                1 => {
                    self.items = unwipe::catalog::example();
                    self.ticked = self.items.iter().filter(|i| i.cat.default_on()).map(|i| i.id.clone()).collect();
                    let _ = self.tx.send(Msg::Chosen(Tab::Save, Destination::Folder(r"D:\Backups".into())));
                }
                2 => {
                    self.expanded.extend(["claude-code".to_string(), "chrome".into()]);
                    self.opinion.from = Some(Assistant::Claude);
                    // A made-up answer, just for the picture.
                    self.opinion.advices = self.items.iter().enumerate().map(|(n, i)| (i.id.clone(), Advice { n, take: i.cat != Category::Personal, reason: "…".into() })).collect();
                }
                3 => {
                    self.opinion = Opinion { is_open: true, found_ones: Assistant::ALL.to_vec(), assistant: Some(Assistant::Claude), ..Default::default() };
                }
                4 => {
                    self.opinion.is_open = false;
                    self.ticked.extend(self.items.iter().filter(|i| matches!(i.cat, Category::Secret | Category::Config | Category::Programs)).map(|i| i.id.clone()));
                    self.running = ["chrome.exe", "code.exe", "cursor.exe"].map(String::from).into();
                    self.confirming = true;
                }
                5 => {
                    self.confirming = false;
                    let from = std::path::absolute(dir.join("_test").join("pc")).unwrap();
                    std::fs::create_dir_all(&from).unwrap();
                    std::fs::write(from.join("settings.json"), "{}").unwrap();
                    self.items.iter_mut().filter(|i| i.id == "vscode").for_each(|i| i.roots = vec![from.clone()]);
                    self.ticked = ["vscode".to_string()].into();
                    self.destination = Some(Destination::Folder(std::path::absolute(dir.join("_test")).unwrap()));
                    self.password = [PASSWORD.into(), PASSWORD.into()];
                    self.save(ctx);
                }
                7 => {
                    self.report = None;
                    self.tab = Tab::Restore;
                    self.restore.reading = true;
                    let d = self.destination.clone().unwrap();
                    let l = d.inside(&d.backups().unwrap()[0]);
                    self.restore.place = Some(d);
                    self.restore.folder = Some(std::path::absolute(dir.join("_test")).unwrap().join("back"));
                    self.in_background(ctx, move || Msg::Opened(restore::open(&l, PASSWORD).map(Box::new).map_err(|e| e.to_string())));
                }
                8 => {
                    let a = self.restore.open_now.clone().unwrap();
                    self.restore.original = false;
                    self.restore(ctx, a);
                }
                9 => {
                    self.report = None;
                    self.tab = Tab::Clean;
                }
                10 => self.tab = Tab::Space,
                13 => {
                    self.tab = Tab::Restore;
                    self.fake_guide();
                }
                11 | 12 => {
                    self.tab = Tab::Space;
                    self.fake_space(n == 12);
                }
                14..=16 => {
                    self.tab = Tab::Space;
                    self.fake_space(false);
                    let m = [LANGUAGES[language::current()].name, t("Everything"), t("Settings")][n - 14];
                    egui::Popup::close_all(ctx);
                    ctx.data_mut(|d| d.insert_temp(egui::Id::unique("screenshot-menu"), m.to_string()));
                }
                17 => {
                    self.report = None;
                    self.tab = Tab::Clean;
                }
                18 => {
                    self.tab = Tab::Drivers;
                    self.drivers = Drivers::example();
                }
                _ => {}
            }
        }
        if q == 30 {
            // Whatever the screen read from this PC while opening also gives way to the example.
            self.free = Some(612 << 30);
            self.cleanup.fake(n == 17);
        }
        if q == wait_until {
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::ScreenshotCallback::new(move |im| {
                let tmp = target.with_extension("tmp");
                let mut e = png::Encoder::new(std::fs::File::create(&tmp).unwrap(), im.width() as u32, im.height() as u32);
                e.set_color(png::ColorType::Rgba);
                e.set_depth(png::BitDepth::Eight);
                let b: Vec<u8> = im.pixels().iter().flat_map(|c| c.to_array()).collect();
                e.write_header().unwrap().write_image_data(&b).unwrap();
                std::fs::rename(tmp, target).unwrap();
            })));
        }
        self.shots = Some((dir, order, k, q + 1));
    }
}

/// Runs the screen without a window: draws it, reads the texts and clicks on them.
#[cfg(test)]
mod harness {
    use super::*;

    pub struct Screen {
        pub ctx: egui::Context,
        pub app: App,
        pub size: egui::Vec2,
    }

    impl Screen {
        pub fn run(&mut self, events: Vec<egui::Event>) -> Vec<(String, Rect)> {
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, self.size)), events, ..Default::default() };
            let app = &mut self.app;
            let mut output = self.ctx.run_ui(input, |ui| app.layout(ui));
            fn gather(s: &egui::Shape, v: &mut Vec<(String, Rect)>) {
                match s {
                    egui::Shape::Text(t) => v.push((t.galley.text().to_string(), t.visual_bounding_rect())),
                    egui::Shape::Vec(x) => x.iter().for_each(|s| gather(s, v)),
                    _ => {}
                }
            }
            let mut v = vec![];
            output.textures_delta.clear();
            for s in output.shapes.drain(..) {
                gather(&s.shape, &mut v);
            }
            v
        }
        pub fn has(&mut self, t: &str) -> bool {
            self.run(vec![]);
            self.run(vec![]).iter().any(|(s, _)| s.contains(t))
        }
        /// Clicks the last matching text: windows on top are drawn last.
        pub fn click_on(&mut self, t: &str) {
            self.run(vec![]);
            let v = self.run(vec![]);
            let pos = v.iter().rfind(|(s, _)| s == t).unwrap_or_else(|| panic!("{t:?} not found in {v:?}")).1.center();
            let b = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
            self.run(vec![egui::Event::PointerMoved(pos)]);
            self.run(vec![b(true)]);
            self.run(vec![b(false)]);
        }
    }
}
