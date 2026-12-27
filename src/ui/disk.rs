//! The free up space screen. Green comes back by itself, yellow needs a look, red does not leave through here.
use super::*;
use unwipe::disk::delete;
use unwipe::disk::rules::{Disk as Volume, disks};
use unwipe::disk::{Action, Category as Kind, Item as Finding, Verdict, key, inside, ago, total_size};

const PER_QUERY: usize = 20;

#[derive(Clone, Copy, PartialEq)]
enum List {
    Delete,
    Review,
    DontTouch,
    Kept,
}

struct Confirmation {
    items: Vec<Finding>,
    dont_fit: Vec<String>,
    without_bin: bool,
}

pub struct Space {
    pub mem: Memory,
    pub items: Vec<Finding>,
    volumes: Vec<Volume>,
    list: List,
    kind: Option<Kind>,
    search: String,
    ticked: HashSet<String>,
    expanded: HashSet<String>,
    advices: HashMap<String, Advice>,
    confirm: Option<Confirmation>,
    /// Gone, opened or failed in this cleanup: they do not count as "let it pass".
    tried: Vec<String>,
    messages: Vec<String>,
    to_recycle_bin: u64,
    deleted: usize,
    denied: u64,
    was_read: bool,
}

fn free() -> u64 {
    disks().iter().map(|d| d.free).sum()
}

fn color_of(v: Verdict) -> Color32 {
    match v {
        Verdict::Delete => GOOD,
        Verdict::Review => WARN,
        Verdict::DontTouch => ERROR,
    }
}

fn may_delete(i: &Finding) -> bool {
    i.action != Action::Nothing && i.kept.is_none()
}

/// One group on each side; in a narrow window, or in a wordy language, the second drops to the next line.
fn two_ends<T>(ui: &mut Ui, name: &str, owner: &mut T, left_side: impl FnOnce(&mut T, &mut Ui), right_side: impl FnOnce(&mut T, &mut Ui)) {
    let id = ui.scope_id().with(name);
    let before = ui.data(|d| d.get_temp::<f32>(id));
    let fits = before.is_none_or(|w| w + 24.0 <= ui.available_width());
    let side = |ui: &mut Ui, owner: &mut T| ui.scope(|ui| left_side(owner, ui)).response.rect.width();
    let (e, d) = if fits {
        ui.horizontal(|ui| {
            let e = side(ui, owner);
            let d = ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                right_side(owner, ui);
                ui.min_rect().width()
            });
            (e, d.inner)
        }).inner
    } else {
        let e = ui.horizontal(|ui| side(ui, owner)).inner;
        let d = ui.horizontal(|ui| {
            right_side(owner, ui);
            ui.min_rect().width()
        });
        (e, d.inner)
    };
    // This frame's measurement decides the next one; if it changed, this one is redone before it shows.
    if before.is_none_or(|w| (w - e - d).abs() > 1.0) {
        ui.data_mut(|m| m.insert_temp(id, e + d));
        ui.ctx().request_discard("group width");
    }
}

impl Space {
    pub fn new(mem: Memory) -> Self {
        Self {
            mem,
            items: vec![],
            volumes: disks(),
            list: List::Delete,
            kind: None,
            search: String::new(),
            ticked: HashSet::new(),
            expanded: HashSet::new(),
            advices: HashMap::new(),
            confirm: None,
            tried: vec![],
            messages: vec![],
            to_recycle_bin: 0,
            deleted: 0,
            denied: 0,
            was_read: false,
        }
    }

    /// Item texts are written during the scan, so it starts over when the language changes.
    pub fn forget(&mut self) {
        *self = Self::new(std::mem::take(&mut self.mem));
    }

    pub fn scanned(&mut self, r: Option<Analysis>) {
        // Canceled: the previous list still holds.
        let Some(mut r) = r else { return };
        self.mem.apply(&mut r.items);
        self.items = r.items;
        self.denied = r.denied;
        self.volumes = disks();
        self.ticked.clear();
        self.expanded.clear();
        self.advices.clear();
        self.was_read = true;
    }

    pub fn advise(&mut self, v: Vec<(String, Advice)>) {
        self.advices.extend(v);
    }

    pub fn gone(&mut self, item: &Finding, end: Result<delete::Outcome, String>) {
        self.ticked.remove(&item.id);
        self.tried.push(item.id.clone());
        match end {
            Ok(delete::Outcome::Deleted { destination, warning }) => {
                self.mem.register(item, destination);
                self.deleted += 1;
                if destination == delete::IN_BIN {
                    self.to_recycle_bin += item.size;
                }
                let own = item.paths.first().filter(|_| item.paths.len() == 1).map(|p| key(p));
                self.items.retain(|i| i.id != item.id && !own.as_ref().is_some_and(|d| i.paths.first().is_some_and(|p| inside(&key(p), d))));
                self.messages.extend(warning.map(|a| format!("{}: {a}", item.name)));
            }
            Ok(delete::Outcome::Opened) => self.messages.push(tf("{0}: I opened the removal screen. Finish there and scan again.", &[&item.name])),
            Err(e) => self.messages.push(format!("{}: {e}", item.name)),
        }
    }

    pub fn finished(&mut self, free_before: u64, skipped: Vec<String>) -> Report {
        self.volumes = disks();
        self.tried.extend(skipped);
        let tried = std::mem::take(&mut self.tried);
        self.mem.learn(&self.items, &tried);
        self.mem.apply(&mut self.items);
        self.save();
        let (n, junk) = (std::mem::take(&mut self.deleted), std::mem::take(&mut self.to_recycle_bin));
        let mut rows = vec![];
        if n > 0 {
            rows.push(tf("Extra free space: {0}", &[&size_text(free().saturating_sub(free_before))]));
        }
        if junk > 0 {
            rows.push(tf("Sent to the Recycle Bin: {0}. That space only comes back when it is emptied.", &[&size_text(junk)]));
        }
        Report { good: n > 0, title: if n > 0 { t("Cleanup done") } else { t("Nothing was deleted") }.into(), rows, warnings: std::mem::take(&mut self.messages), ..Default::default() }
    }

    fn save(&mut self) {
        if let Err(e) = self.mem.save() {
            self.messages.push(e);
        }
    }

    fn in_list(&self, l: List, i: &Finding) -> bool {
        match l {
            List::Kept => i.kept.is_some(),
            _ if i.kept.is_some() => false,
            List::Delete => i.verdict == Verdict::Delete,
            List::Review => i.verdict == Verdict::Review,
            List::DontTouch => i.verdict == Verdict::DontTouch,
        }
    }

    fn visible_items(&self) -> Vec<usize> {
        let b = self.search.to_lowercase();
        (0..self.items.len())
            .filter(|&n| {
                let i = &self.items[n];
                self.in_list(self.list, i) && self.kind.is_none_or(|c| c == i.cat) && (b.is_empty() || i.name.to_lowercase().contains(&b) || i.local().to_lowercase().contains(&b))
            })
            .collect()
    }

    fn chosen_items(&self) -> Vec<Finding> {
        self.items.iter().filter(|i| self.ticked.contains(&i.id) && may_delete(i)).cloned().collect()
    }

    /// A drive in blocks of the same size: what can be freed, the rest in use and what is free.
    fn volume_map(&self, ui: &mut Ui, v: &Volume, rows: usize) {
        let font = v.root[..2].to_lowercase();
        let of_this: Vec<&Finding> = self.items.iter().filter(|i| may_delete(i) && i.paths.first().map_or_else(|| i.id.contains(&font), |p| key(p).starts_with(&font))).collect();
        let group = |verdict: Verdict, yes: bool| total_size(of_this.iter().copied().filter(|i| i.verdict == verdict && (!yes || self.ticked.contains(&i.id))));
        ui.horizontal(|ui| {
            ui.label(strong(&v.root[..2]));
            ui.label(dim(tf("{0} free of {1}", &[&size_text(v.free), &size_text(v.total)])));
        });
        block_map(ui, rows, |n, _| {
            let mut colors = Vec::with_capacity(n);
            let mut used = 0;
            for verdict in [Verdict::Delete, Verdict::Review] {
                let (everything, lit) = (group(verdict, false), group(verdict, true));
                for (b, strength) in [(lit, 1.0), (everything.saturating_sub(lit), 0.38)] {
                    used += b;
                    if b > 0 {
                        let q = ((n as f64 * b as f64 / v.total as f64).round() as usize).max(1);
                        colors.extend(std::iter::repeat_n(mix(PANEL, color_of(verdict), strength), q));
                    }
                }
            }
            let rest = (v.total - v.free).saturating_sub(used);
            colors.extend(std::iter::repeat_n(LINE, (n as f64 * rest as f64 / v.total as f64).round() as usize));
            colors.resize(n, PANEL);
            colors
        });
        ui.add_space(4.0);
    }
}

impl App {
    pub(super) fn scan_disks(&mut self, ctx: &egui::Context) {
        let p = self.begin(Doing::Scanning);
        let days = self.space.mem.days;
        self.in_background(ctx, move || {
            let roots: Vec<PathBuf> = disks().iter().map(|d| PathBuf::from(&d.root)).collect();
            Msg::Scanned(unwipe::disk::rules::analyze(&roots, true, days, &p))
        });
    }

    fn delete_from_disk(&mut self, items: Vec<Finding>, without_bin: bool, ctx: &egui::Context) {
        let p = self.begin(Doing::Deleting);
        p.total.store(items.iter().map(|i| i.size).sum(), Relaxed);
        self.space.messages.clear();
        self.space.tried.clear();
        let (tx, ctx, days) = (self.tx.clone(), ctx.clone(), self.space.mem.days);
        std::thread::spawn(move || {
            let free_before = free();
            let mut skipped = vec![];
            for i in items {
                // Already gone along with a folder above.
                let vanished = i.paths.len() == 1 && matches!(i.action, Action::Direct | Action::RecycleBin | Action::Worktree { .. }) && !i.paths[0].exists();
                if p.canceled() || vanished {
                    skipped.push(i.id);
                    continue;
                }
                p.say(tf("Deleting {0}", &[&i.name]));
                let end = std::panic::catch_unwind(|| delete::execute(&i, days, without_bin)).unwrap_or_else(|_| Err(t("unexpected error, stopped at this item").into()));
                p.bytes.fetch_add(i.size, Relaxed);
                let _ = tx.send(Msg::Removed(Box::new(i), end));
            }
            let _ = tx.send(Msg::Finished(free_before, skipped));
            ctx.request_repaint();
        });
    }

    pub(super) fn space_screen(&mut self, ui: &mut Ui, frame: egui::Frame) {
        let ctx = ui.ctx().clone();
        if !self.space.was_read {
            egui::CentralPanel::default().frame(frame).show(ui, |ui| self.before_scanning(ui));
            return;
        }
        egui::Panel::bottom("space").frame(egui::Frame::new().fill(PANEL).inner_margin(egui::Margin::symmetric(32, 14))).show_separator_line(false).show(ui, |ui| self.space_footer(ui));
        egui::CentralPanel::default().frame(frame).show(ui, |ui| self.findings(ui));
        if self.space.confirm.is_some() {
            self.confirm_delete(&ctx);
        } else if self.opinion.is_open {
            self.ask_opinion(&ctx);
        }
    }

    fn before_scanning(&mut self, ui: &mut Ui) {
        ui.label(title(t("What is taking up space?"), 23.0));
        ui.set_max_width(ui.available_width().min(900.0));
        ui.add(egui::Label::new(dim(t("I look at the whole disks and tell you what can go and why: caches, builds, idle projects, programs and large files. Nothing goes without your confirmation."))).wrap());
        ui.add_space(18.0);
        for v in &self.space.volumes {
            self.space.volume_map(ui, v, 4);
            ui.add_space(8.0);
        }
        ui.add_space(12.0);
        if main_button(ui, t("Scan the disks"), true).clicked() {
            self.scan_disks(&ui.ctx().clone());
        }
        ui.add_space(4.0);
        ui.label(dim(t("Takes a minute or two on full disks.")));
    }

    fn findings(&mut self, ui: &mut Ui) {
        two_ends(ui, "title", self, |_, ui| {
            ui.label(title(t("What is taking up space?"), 23.0));
        }, |me, ui| me.space_actions(ui));
        if let Some(e) = &self.opinion.fail {
            warning(ui, ERROR, e);
        }
        ui.add_space(6.0);
        let rows = if self.space.volumes.len() > 2 { 1 } else { 3 };
        for v in &self.space.volumes {
            self.space.volume_map(ui, v, rows);
        }
        ui.add_space(6.0);
        self.filters(ui);
        ui.add_space(4.0);

        let shown = self.space.visible_items();
        if shown.is_empty() {
            ui.add_space(20.0);
            ui.label(dim(t("Nothing here.")));
            return;
        }
        egui::ScrollArea::vertical().auto_shrink([false, false]).id_salt("findings").show(ui, |ui| {
            for n in shown {
                self.finding(ui, n);
            }
        });
    }

    fn space_actions(&mut self, ui: &mut Ui) {
        if button(ui, t("Scan again")).clicked() {
            self.scan_disks(&ui.ctx().clone());
        }
        menu(ui, t("Settings"), 0.0, 340.0, true, |ui| {
            egui::Frame::new().inner_margin(9.0).show(ui, |ui| self.space_settings(ui));
        });
        if self.opinion.thinking {
            ui.spinner();
        } else if button(ui, t("Ask an AI for its opinion")).on_hover_text(t("About the ticked items or, if none, the largest ones in this list.")).clicked() {
            let e = &self.space;
            let mut ids: Vec<String> = e.chosen_items().into_iter().map(|i| i.id).collect();
            if ids.is_empty() {
                ids = e.visible_items().into_iter().map(|n| e.items[n].id.clone()).collect();
            }
            ids.truncate(PER_QUERY);
            if !ids.is_empty() {
                self.open_opinion(ids);
            }
        }
    }

    fn filters(&mut self, ui: &mut Ui) {
        two_ends(ui, "filters", &mut self.space, |e, ui| {
            const LISTS: [List; 4] = [List::Delete, List::Review, List::DontTouch, List::Kept];
            let items = LISTS.map(|l| {
                let (name, c) = match l {
                    List::Delete => (t("Safe to delete"), GOOD),
                    List::Review => (t("Review"), WARN),
                    List::DontTouch => (t("Don't touch"), ERROR),
                    List::Kept => (t("Kept"), DIM),
                };
                let v: Vec<&Finding> = e.items.iter().filter(|i| e.in_list(l, i)).collect();
                (format!("{name}  {}", size_text(total_size(v.iter().copied()))), c, tf("{0} items", &[&v.len()]))
            });
            if let Some(n) = tabs(ui, &items, LISTS.iter().position(|l| *l == e.list).unwrap_or(0)) {
                (e.list, e.kind) = (LISTS[n], None);
            }
        }, |e, ui| {
            ui.add_sized([140.0, CONTROL], egui::TextEdit::singleline(&mut e.search).hint_text(t("Search")).align(egui::Align2::LEFT_CENTER).margin(vec2(12.0, 0.0)));
            let mut kinds: Vec<Kind> = e.items.iter().filter(|i| e.in_list(e.list, i)).map(|i| i.cat).collect();
            kinds.sort();
            kinds.dedup();
            let now = e.kind.map_or(t("Everything"), Kind::name);
            menu(ui, now, 150.0, 190.0, false, |ui| {
                for c in std::iter::once(None).chain(kinds.into_iter().map(Some)) {
                    if menu_row(ui, c.map_or(t("Everything"), Kind::name), Some(e.kind == c)).clicked() {
                        e.kind = c;
                    }
                }
            });
        });
    }

    fn finding(&mut self, ui: &mut Ui, n: usize) {
        const HEIGHT: f32 = 48.0;
        let i = self.space.items[n].clone();
        let open_now = self.space.expanded.contains(&i.id);
        let width = ui.available_width() - 12.0;
        let area = Rect::from_min_size(ui.cursor().min, vec2(width, HEIGHT));
        if !open_now && !ui.is_rect_visible(area) {
            ui.allocate_space(area.size());
            return;
        }
        let advice = self.space.advices.get(&i.id).cloned();
        let yes = self.space.ticked.contains(&i.id);
        let c = if i.kept.is_some() { DIM } else { color_of(i.verdict) };
        let mut tick = false;
        let background = ui.painter().add(egui::Shape::Noop);
        // The id comes from the item: if the list moves in the middle of a click, the click does not land on another row.
        let r = ui.push_id(&i.id, |ui| {
            ui.set_width(width);
            ui.horizontal(|ui| {
                ui.set_min_height(HEIGHT - 6.0);
                ui.add_space(12.0);
                ui.add_enabled_ui(may_delete(&i), |ui| tick = checkbox(ui, if yes { Mark::Yes } else { Mark::No }, c, &i.name).clicked());
                ui.add_space(6.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    ui.add_space(3.0);
                    ui.set_width((ui.available_width() - if advice.is_some() { 330.0 } else { 220.0 }).max(120.0));
                    ui.add(egui::Label::new(strong(&i.name)).selectable(false).truncate());
                    ui.add(egui::Label::new(dim(i.kept.as_ref().unwrap_or(&i.reason))).selectable(false).truncate());
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.add_space(12.0);
                    column(ui, size_text(i.size), if yes { TEXT } else { DIM });
                    if let Some(u) = i.last_used.filter(|u| *u > 0) {
                        ui.add_space(8.0);
                        ui.add(egui::Label::new(dim(ago(u))).selectable(false)).on_hover_text(t("Last used"));
                    }
                    if let Some(c) = &advice {
                        ui.add_space(8.0);
                        let (s, color) = if c.take { (t("AI: keep"), ERROR) } else { (t("AI: delete"), GOOD) };
                        ui.add(egui::Label::new(RichText::new(s).size(13.0).color(color)).selectable(false));
                    }
                });
            });
            motion::reveal(ui, egui::Id::unique(("finding", &i.id)), open_now, |ui| {
                egui::Frame::new().inner_margin(egui::Margin { left: 46, right: 16, top: 2, bottom: 12 }).show(ui, |ui| self.detail(ui, &i, advice.as_ref()));
            });
        });
        let area = r.response.rect;
        let area_click = ui.interact(Rect::from_min_max(pos2(area.left() + 40.0, area.top()), pos2(area.right(), area.top() + HEIGHT - 6.0)), ui.scope_id().with(("finding", &i.id)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        lit_row(ui, background, area, &area_click, open_now);
        focus(ui, &area_click, 8.0);
        let e = &mut self.space;
        if tick && !e.ticked.remove(&i.id) {
            e.ticked.insert(i.id);
        } else if area_click.clicked() && !e.expanded.remove(&i.id) {
            e.expanded.insert(i.id);
        }
    }

    fn detail(&mut self, ui: &mut Ui, i: &Finding, advice: Option<&Advice>) {
        if let Some(c) = advice {
            ui.add(egui::Label::new(RichText::new(tf("The AI said: {0}", &[&c.reason])).size(13.5)).wrap());
        }
        ui.add(egui::Label::new(RichText::new(i.kept.as_ref().unwrap_or(&i.reason)).size(13.5)).wrap());
        let local = i.local();
        if !local.is_empty() {
            ui.add(egui::Label::new(dim(local)).wrap());
        }
        for d in &i.details {
            ui.add(egui::Label::new(dim(d)).wrap());
        }
        ui.add(egui::Label::new(dim(match &i.action {
            Action::Direct => t("Deleting removes it for good, without going through the Recycle Bin."),
            Action::Worktree { .. } => t("Deleting removes the folder for good and git forgets the worktree. The branch stays."),
            Action::RecycleBin => t("Deleting sends it to the Recycle Bin. The space only comes back when the bin is emptied."),
            Action::EmptyBin { .. } => t("Deleting empties the Recycle Bin, with no way back."),
            Action::Open { .. } => t("Deleting opens the official removal screen."),
            Action::Nothing => t("This item cannot be deleted from here."),
        })).wrap());
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            if i.paths.first().is_some_and(|p| p.exists()) && button(ui, t("Open in Explorer")).clicked() {
                let _ = std::process::Command::new("explorer").arg(&i.paths[0]).spawn();
            }
            let e = &mut self.space;
            let mut changed_now = false;
            if i.kept.is_some() {
                if button(ui, t("Suggest it again")).clicked() {
                    e.mem.suggest_again(i);
                    changed_now = true;
                }
            } else if i.verdict != Verdict::DontTouch {
                if button(ui, t("Keep and stop suggesting")).clicked() {
                    e.mem.keep(i);
                    changed_now = true;
                }
                let parent_path = i.paths.first().filter(|_| i.paths.len() == 1).and_then(|p| p.parent()).filter(|p| p.parent().is_some());
                if let Some(parent_path) = parent_path {
                    if button(ui, &tf("Keep everything in {0}", &[&parent_path.file_name().unwrap_or_default().to_string_lossy()])).on_hover_text(parent_path.display().to_string()).clicked() {
                        e.mem.folders.push(key(parent_path));
                        changed_now = true;
                    }
                }
            }
            if changed_now {
                // It moved to another list: it shows up closed there.
                e.expanded.remove(&i.id);
                e.mem.apply(&mut e.items);
                let left_now: HashSet<&str> = e.items.iter().filter(|i| i.kept.is_some()).map(|i| i.id.as_str()).collect();
                e.ticked.retain(|m| !left_now.contains(m.as_str()));
                e.save();
                if let Some(r) = e.messages.pop() {
                    self.opinion.fail = Some(r);
                }
            }
        });
    }

    fn space_settings(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.y = 8.0;
        let e = &mut self.space;
        ui.add(egui::Label::new(t("Days without changes before a project counts as idle")).wrap());
        ui.visuals_mut().widgets.inactive.weak_bg_fill = BACKDROP;
        if ui.add_sized([72.0, 30.0], egui::DragValue::new(&mut e.mem.days).range(7..=730)).changed() {
            e.save();
        }
        ui.label(dim(t("Takes effect on the next scan.")));
        ui.separator();
        if e.denied > 0 {
            ui.add(egui::Label::new(dim(tf("{0} system folders were left out for lack of permission. That is normal.", &[&e.denied]))).wrap());
        }
        let total: u64 = e.mem.deleted.iter().map(|a| a.size).sum();
        ui.add(egui::Label::new(dim(tf("{0} removed here so far, in {1} items.", &[&size_text(total), &e.mem.deleted.len()]))).wrap());
    }

    fn space_footer(&mut self, ui: &mut Ui) {
        let v = self.space.chosen_items();
        ui.horizontal(|ui| {
            ui.set_min_height(46.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.label(number(size_text(total_size(v.iter())), 25.0));
                ui.label(dim(tf("{0} items ticked", &[&v.len()])));
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if main_button(ui, t("Delete ticked"), !v.is_empty()).clicked() {
                    let dont_fit = v.iter().filter(|i| delete::needs_delete_for_good(i)).map(|i| i.name.clone()).collect();
                    self.space.confirm = Some(Confirmation { items: v, dont_fit, without_bin: false });
                    return;
                }
                let e = &mut self.space;
                let greens: Vec<String> = e.items.iter().filter(|i| i.verdict == Verdict::Delete && may_delete(i) && !e.ticked.contains(&i.id)).map(|i| i.id.clone()).collect();
                if !greens.is_empty() && secondary(ui, t("Tick everything safe")).clicked() {
                    e.ticked.extend(greens);
                }
                if !e.ticked.is_empty() && secondary(ui, t("Untick all")).clicked() {
                    e.ticked.clear();
                }
            });
        });
    }

    fn confirm_delete(&mut self, ctx: &egui::Context) {
        let Some(mut c) = self.space.confirm.take() else { return };
        let ((go, to_close), outside) = Self::window(ctx, "delete", |ui| {
            ui.label(title(t("Delete these items?"), 21.0));
            ui.add_space(4.0);
            for (f, s, color) in [
                ((|i| matches!(i.action, Action::Direct | Action::Worktree { .. })) as fn(&Finding) -> bool, t("Gone for good, no way back: {0} ({1})"), ERROR),
                (|i| matches!(i.action, Action::EmptyBin { .. }), t("Recycle Bin emptied, no way back: {0} ({1})"), ERROR),
                (|i| i.action == Action::RecycleBin, t("Go to the Recycle Bin: {0} ({1})"), WARN),
                (|i| matches!(i.action, Action::Open { .. }), t("Open the official removal screen: {0} ({1})"), DIM),
            ] {
                let v: Vec<&Finding> = c.items.iter().filter(|i| f(i)).collect();
                if !v.is_empty() {
                    ui.label(RichText::new(s.replace("{0}", &v.len().to_string()).replace("{1}", &size_text(total_size(v.iter().copied())))).color(color));
                }
            }
            ui.add_space(6.0);
            egui::ScrollArea::vertical().max_height(280.0).auto_shrink([false, true]).show(ui, |ui| {
                for i in &c.items {
                    ui.horizontal(|ui| {
                        ui.add_sized([76.0, 18.0], egui::Label::new(dim(size_text(i.size))));
                        ui.label(&i.name);
                        ui.add(egui::Label::new(dim(i.local())).truncate());
                    });
                }
            });
            if !c.dont_fit.is_empty() {
                ui.add_space(6.0);
                warning(ui, WARN, &tf("Too big for the Recycle Bin: {0}", &[&c.dont_fit.join(", ")]));
                ui.checkbox(&mut c.without_bin, t("Delete these for good, with no way back"));
            }
            ui.add_space(12.0);
            ui.horizontal(|ui| (main_button(ui, t("Delete"), true).clicked(), secondary(ui, t("Back")).clicked())).inner
        });
        if go {
            self.delete_from_disk(c.items, c.without_bin, ctx);
        } else if !to_close && !outside {
            self.space.confirm = Some(c);
        }
    }
}

/// Made-up items, so the screenshot does not show anyone's disk.
#[cfg(feature = "screenshots")]
impl App {
    pub(super) fn fake_space(&mut self, ask: bool) {
        const GB: u64 = 1 << 30;
        let day = |n: i64| Some(unwipe::disk::now() - n * unwipe::disk::DAY);
        let i = |name: &str, p: &str, gb: f64, last_used, cat, verdict, reason: &str, action| Finding { id: key(p.as_ref()), name: name.into(), paths: vec![p.into()], size: (gb * GB as f64) as u64, last_used, cat, verdict, reason: reason.into(), details: vec![], action, kept: None };
        use Verdict::{Delete, DontTouch, Review};
        let generated = |n: &'static str| tf("{0}. The project is idle", &[&t(n)]);
        self.space.items = vec![
            i("space-game\\Library", r"D:\dev\space-game\Library", 38.4, day(140), Kind::Regenerable, Delete, &generated("Unity Library (Unity rebuilds it when opened)"), Action::Direct),
            i("engine\\target", r"D:\dev\engine\target", 21.7, day(95), Kind::Regenerable, Delete, &generated("Rust build"), Action::Direct),
            i(&tf("{0} cache", &[&"npm"]), r"C:\cache\npm", 9.2, day(3), Kind::Cache, Delete, t("The program rebuilds it on its own when needed"), Action::Direct),
            i("Shaders NVIDIA", r"C:\cache\nv", 4.1, day(1), Kind::Cache, Delete, t("The program rebuilds it on its own when needed"), Action::Direct),
            i("website\\node_modules", r"D:\dev\website\node_modules", 1.3, day(210), Kind::Regenerable, Delete, &generated("Node packages (npm install brings them back)"), Action::Direct),
            i(t("Old temporary files"), r"C:\cache\temp", 0.9, day(12), Kind::Temporary, Delete, &tf("Nothing has touched them for more than {0} days", &[&7]), Action::Direct),
            i("old-render.mov", r"D:\videos\old-render.mov", 64.0, day(400), Kind::BigFile, Review, t("Large file"), Action::RecycleBin),
            i("api", r"D:\dev\api", 80.0, day(2), Kind::Project, DontTouch, t("Project in use"), Action::Nothing),
        ];
        self.space.was_read = true;
        self.space.mem.deleted.clear();
        self.space.volumes = [("C:\\", 931, 212), ("D:\\", 476, 88)].map(|(r, total, free)| Volume { root: r.into(), total: total * GB, free: free * GB }).into();
        self.space.ticked = self.space.items.iter().take(4).map(|i| i.id.clone()).collect();
        self.space.confirm = ask.then(|| Confirmation { items: self.space.chosen_items(), dont_fit: vec![], without_bin: false });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::harness::Screen;
    use std::path::Path;

    fn item(name: &str, path: &Path, cat: Kind, verdict: Verdict, action: Action) -> Finding {
        Finding { id: key(path), name: name.into(), paths: vec![path.into()], size: 1 << 30, last_used: None, cat, verdict, reason: "m".into(), details: vec![], action, kept: None }
    }

    #[test]
    fn from_list_to_delete() {
        let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("target").join("tests").join(format!("ui-{}", std::process::id()));
        let cache = base.join("junk");
        std::fs::create_dir_all(&cache).unwrap();
        std::fs::write(cache.join("a"), "a").unwrap();
        let ctx = egui::Context::default();
        let mut t = Screen { app: App::idle(&ctx, None, Memory::open(base.join("m.json"))), ctx, size: vec2(1180.0, 780.0) };
        t.app.tab = Tab::Space;
        assert!(t.has("Scan the disks"));
        t.app.space.scanned(Some(Analysis {
            items: vec![
                item("GreenJunk", &cache, Kind::Cache, Verdict::Delete, Action::Direct),
                item("Overwatch", Path::new("C:\\Games\\Overwatch"), Kind::Game, Verdict::Review, Action::Open { command: "nothing".into() }),
                item("Other", Path::new("C:\\Games\\Other"), Kind::Game, Verdict::Review, Action::Open { command: "nothing".into() }),
            ],
            denied: 0,
        }));
        assert!(t.has("GreenJunk") && !t.has("Overwatch"));

        // Each menu opens with one click, the choice takes effect at once and closes it; the settings one stays open to be used.
        t.click_on("Everything");
        t.click_on("Caches");
        assert_eq!(t.app.space.kind, Some(Kind::Cache));
        assert!(!t.has("Everything"));
        t.click_on("Caches");
        t.click_on("Everything");
        assert_eq!(t.app.space.kind, None);
        t.click_on("Settings");
        t.click_on("Takes effect on the next scan.");
        assert!(t.has("Takes effect on the next scan."));
        t.click_on("Settings");
        assert!(!t.has("Takes effect on the next scan."));
        // Everything that shares the filter row has its text at the same height.
        let v = t.run(vec![]);
        let y = |s: &str| v.iter().find(|(x, _)| x.starts_with(s)).unwrap().1.center().y;
        assert!((y("Everything") - y("Safe to delete  ")).abs() < 2.0 && (y("Everything") - y("Search")).abs() < 2.0);
        t.size = vec2(980.0, 640.0);
        t.run(vec![]);
        let v = t.run(vec![]);
        let area = |s: &str| v.iter().find(|x| x.0 == s).unwrap().1;
        assert!(!area("What is taking up space?").intersects(area("Ask an AI for its opinion")) && !area("Kept  0 KB").intersects(area("Everything")));
        t.size = vec2(1180.0, 780.0);
        // A canceled scan does not erase the list that already exists.
        t.app.space.scanned(None);
        assert!(t.has("GreenJunk"));

        // Keeping Overwatch takes it off the list and saves that.
        t.click_on("Review  2.0 GB");
        t.click_on("Overwatch");
        t.click_on("Keep and stop suggesting");
        assert!(t.has("Review  1.0 GB") && t.has("Kept  1.0 GB"));
        assert_eq!(Memory::open(base.join("m.json")).keep.len(), 1);

        // Going back deletes nothing. Confirming deletes only the green one.
        t.click_on("Tick everything safe");
        assert!(t.has("1 items ticked"));
        t.click_on("Delete ticked");
        assert!(t.has("Delete these items?"));
        t.click_on("Back");
        assert!(!t.has("Delete these items?") && cache.exists());
        t.click_on("Delete ticked");
        t.click_on("Delete");
        for _ in 0..500 {
            t.run(vec![]);
            if t.app.doing.is_none() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(!cache.exists());
        assert!(t.has("Cleanup done"));
        t.click_on("Done");
        let m = Memory::open(base.join("m.json"));
        assert_eq!(m.deleted.len(), 1);
        assert_eq!(m.ignored.values().map(|v| v.0).collect::<Vec<_>>(), vec![1], "only Other counts as left aside");

        // "Keep" can be undone.
        t.click_on("Kept  1.0 GB");
        t.click_on("Overwatch");
        t.click_on("Suggest it again");
        assert!(t.has("Review  2.0 GB"));
        let _ = std::fs::remove_dir_all(&base);
    }
}
