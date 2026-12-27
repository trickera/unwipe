//! The screen that tunes Windows: one page removes noise, the other goes after performance.
use super::*;
use unwipe::cleanup::{self, Group, Registry, SETTINGS};
use unwipe::power::{self, Plan, PlanId};
use unwipe::startup::{self, Entry};

#[derive(Default)]
pub struct Cleanup {
    /// 0 is the cleanup, 1 the performance.
    pub page: usize,
    pub(super) read_text: bool,
    /// How Windows is right now: (on, reversible). A setting this PC does not have stays out.
    pub(super) now: HashMap<String, (bool, bool)>,
    pub(super) want: HashSet<String>,
    pub(super) plans: Vec<Plan>,
    pub(super) plan: Option<PlanId>,
    pub(super) want_plan: Option<PlanId>,
    pub(super) keep_balanced: bool,
    pub(super) startup: Vec<Entry>,
    pub checks: Option<Vec<pc_check::Finding>>,
    pub apps: Option<Vec<&'static (&'static str, &'static str)>>,
    pub(super) take_out: HashSet<&'static str>,
    pub(super) busy: bool,
    pub(super) confirm: bool,
    pub message: Option<Result<String, String>>,
}

impl Cleanup {
    fn read(&mut self) {
        let r = Registry::from_windows();
        self.now = SETTINGS.iter().map(|a| (a.id.to_owned(), (a.is_on(&r), a.reversible(&r)))).collect();
        self.now.extend(power::SETTINGS.iter().filter_map(|a| Some((a.id.to_owned(), (a.is_on()?, a.reversible())))));
        self.startup = startup::entries();
        self.now.extend(self.startup.iter().map(|e| (e.id.clone(), (e.off, true))));
        self.want = self.now.iter().filter(|x| x.1.0).map(|x| x.0.clone()).collect();
        self.plans = power::plans();
        self.plan = power::active();
        self.want_plan = self.plan;
        let cpu = winreg::RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE).open_subkey(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0").and_then(|k| k.get_value::<String, _>("ProcessorNameString"));
        self.keep_balanced = power::wants_balanced(&cpu.unwrap_or_default());
        self.read_text = true;
    }

    /// The settings to turn on and the ones to undo, always in the same order.
    fn changes(&self) -> (Vec<String>, Vec<String>) {
        let mut ids: Vec<&String> = self.now.keys().collect();
        ids.sort();
        let pick = |on: bool| ids.iter().filter(|i| self.now[**i].0 != on && self.want.contains(**i) == on).map(|i| i.to_string()).collect();
        (pick(true), pick(false))
    }

    fn row(&mut self, ui: &mut Ui, id: &str, name: &str, desc: &str, admin: bool) {
        let Some(&(is_on, restore)) = self.now.get(id) else { return };
        // It was already like this before the app: there is no old value to bring back.
        let fixed = is_on && !restore;
        let note = if fixed { t("already like this") } else if admin { t("needs administrator") } else { "" };
        let clicked = ui.push_id(id, |ui| ui.add_enabled_ui(!fixed && !self.busy, |ui| simple_row(ui, self.want.contains(id), name, desc, note)).inner).inner;
        if clicked && !self.want.remove(id) {
            self.want.insert(id.to_owned());
        }
    }

    fn group(&mut self, ui: &mut Ui, g: Group, name: &str) {
        ui.label(title(name, 15.5));
        for a in SETTINGS.iter().filter(|a| a.group == g) {
            self.row(ui, a.id, t(a.name), t(a.desc), a.admin());
        }
        ui.add_space(14.0);
    }

    fn performance(&mut self, ui: &mut Ui) {
        if let Some(v) = self.checks.as_ref().filter(|v| !v.is_empty()) {
            ui.label(title(t("What weighs the most, and only you can change"), 15.5));
            for f in v {
                ui.horizontal(|ui| {
                    ui.set_min_height(44.0);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        ui.add_space(4.0);
                        ui.set_width((ui.available_width() - 150.0).max(120.0));
                        ui.add(egui::Label::new(strong(&f.name).color(WARN)).truncate());
                        ui.add(egui::Label::new(dim(&f.desc)).truncate());
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.add_space(14.0);
                        if let Some(u) = f.open && small_button(ui, t("Open")).clicked() {
                            guide::open_site(u);
                        }
                    });
                });
            }
            ui.add_space(14.0);
        }
        self.group(ui, Group::Games, t("Games: less input lag, steadier 1% lows"));
        ui.label(title(t("Power"), 15.5));
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let now = self.plans.iter().find(|p| Some(p.id) == self.want_plan).map_or(String::new(), |p| p.name.clone());
            menu(ui, &now, 210.0, 260.0, false, |ui| {
                for p in &self.plans {
                    if menu_row(ui, &p.name, Some(Some(p.id) == self.want_plan)).clicked() {
                        self.want_plan = Some(p.id);
                    }
                }
            });
            ui.add_space(6.0);
            ui.add(egui::Label::new(dim(t("High performance keeps the CPU from slowing down between frames. On a laptop, use it plugged in."))).wrap());
        });
        if self.keep_balanced {
            warning(ui, WARN, t("Your Ryzen X3D has two groups of cores, and AMD recommends Balanced so games stay on the one with more cache."));
        }
        ui.add_space(4.0);
        for a in power::SETTINGS {
            self.row(ui, a.id, t(a.name), t(a.desc), false);
        }
        ui.add_space(14.0);
        self.group(ui, Group::Performance, t("In the background"));
        ui.label(title(t("Programs that start with Windows"), 15.5));
        if self.startup.is_empty() {
            ui.label(dim(t("None starts by itself.")));
        } else {
            ui.add(egui::Label::new(dim(t("Tick the ones that should stop starting by themselves. They stay installed, and unticking brings them back."))).wrap());
        }
        for e in self.startup.clone() {
            self.row(ui, &e.id, e.name.trim_end_matches(".lnk"), &e.command, e.machine);
        }
        ui.add_space(14.0);
        ui.label(title(t("What was left out on purpose"), 15.5));
        ui.add(egui::Label::new(dim(t("Turning off services, network tweaks, timers and process priority: they promise a lot, usually deliver little and can break things. The native NVMe driver from Windows Server also stays out: there are reports of safe mode failing to start."))).wrap());
    }

    fn quiet(&mut self, ui: &mut Ui) {
        for (g, name) in [(Group::Ads, t("Advertising")), (Group::Privacy, t("Privacy")), (Group::Explorer, t("File Explorer and taskbar"))] {
            self.group(ui, g, name);
        }
        ui.label(title(t("Apps that came along"), 15.5));
        match &self.apps {
            None => {
                ui.spinner();
            }
            Some(v) if v.is_empty() => {
                ui.label(dim(t("None from the list is installed.")));
            }
            Some(v) => {
                ui.add(egui::Label::new(dim(t("Tick to remove. They all come back through the Microsoft Store, but data stored in them is lost."))).wrap());
                for a in v {
                    if simple_row(ui, self.take_out.contains(a.0), a.1, a.0, "") && !self.take_out.remove(a.0) {
                        self.take_out.insert(a.0);
                    }
                }
            }
        }
    }

    /// A made-up PC, just for the pictures.
    #[cfg(feature = "screenshots")]
    pub fn fake(&mut self, performance: bool) {
        self.page = performance as usize;
        self.startup.clear();
        self.now.retain(|k, _| !k.starts_with("startup:"));
        self.now.values_mut().for_each(|v| v.0 = false);
        self.want = SETTINGS.iter().filter(|a| if performance { a.group == Group::Games && a.id != "memory-integrity" } else { a.group == Group::Ads }).map(|a| a.id.to_owned()).collect();
        self.plans = vec![Plan { id: PlanId(1), name: t("High performance").into(), hidden: false }];
        self.plan = None;
        self.want_plan = Some(PlanId(1));
        self.checks = Some(vec![pc_check::Finding { name: tf("Monitor at {0} Hz, but it reaches {1} Hz", &[&60, &240]), desc: tf("The {0} one. Choose the highest rate in Advanced display.", &[&"1920×1080"]), open: Some("ms-settings:display-advanced") }]);
    }
}

/// Undoes first, because what is undone belongs to the current power plan.
fn apply_all(on: &[String], off: &[String], plan: Option<Plan>) -> std::io::Result<()> {
    let switch = |ids: &[String], turn_on: bool| -> std::io::Result<()> {
        let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
        if !ids.is_empty() {
            cleanup::change(&ids, turn_on)?;
        }
        power::SETTINGS.iter().filter(|a| ids.contains(&a.id)).try_for_each(|a| a.change(turn_on))
    };
    switch(off, false)?;
    if let Some(p) = plan {
        power::choose(&p)?;
    }
    switch(on, true)
}

impl App {
    pub(super) fn clean_screen(&mut self, ui: &mut Ui, frame: egui::Frame) {
        let ctx = ui.ctx().clone();
        if !self.cleanup.read_text {
            self.cleanup.read();
            self.in_background(&ctx, || Msg::Apps(cleanup::installed_apps()));
            self.in_background(&ctx, || Msg::Checked(pc_check::look_for_problems()));
        }
        let x = &self.cleanup;
        let (turn_on, go_back) = x.changes();
        let plan = x.plans.iter().find(|p| Some(p.id) == x.want_plan && x.want_plan != x.plan).cloned();
        let n = turn_on.len() + go_back.len() + x.take_out.len() + plan.is_some() as usize;
        let mut go = false;
        egui::Panel::bottom("apply").frame(egui::Frame::new().fill(PANEL).inner_margin(egui::Margin::symmetric(32, 14))).show_separator_line(false).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.set_min_height(46.0);
                match (&self.cleanup.message, n) {
                    _ if self.cleanup.busy => {
                        ui.spinner();
                        ui.label(t("Changing Windows"));
                    }
                    (Some(Err(e)), 0) => warning(ui, ERROR, e),
                    (Some(Ok(s)), 0) => {
                        ui.label(RichText::new(s).color(GOOD));
                    }
                    (_, 0) => {
                        ui.label(dim(t("Nothing has changed yet. Tick what you want and apply.")));
                    }
                    _ => {
                        ui.label(tf("{0} changes to apply", &[&n]));
                    }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| go = main_button(ui, t("Apply"), n > 0 && !self.cleanup.busy).clicked());
            });
        });
        egui::CentralPanel::default().frame(frame).show(ui, |ui| {
            let page = self.cleanup.page;
            ui.label(title(if page == 0 { t("A quieter Windows") } else { t("Your PC at full speed") }, 23.0));
            ui.add(egui::Label::new(dim(if page == 0 { t("Only what is safe and reversible: untick and apply to undo. Defender, Windows Update and the Store stay intact.") } else { t("For those who play competitively and want everything the PC can give. Everything here can be undone.") })).wrap());
            ui.add_space(10.0);
            if let Some(p) = tabs(ui, &[(t("Cleanup").into(), TEXT, String::new()), (t("Performance").into(), TEXT, String::new())], page) {
                self.cleanup.page = p;
            }
            ui.add_space(8.0);
            egui::ScrollArea::vertical().id_salt(("tune", page)).auto_shrink([false, false]).show(ui, |ui| if page == 0 { self.cleanup.quiet(ui) } else { self.cleanup.performance(ui) });
        });
        if go && !self.cleanup.take_out.is_empty() {
            self.cleanup.confirm = true;
        }
        let mut ship = go && self.cleanup.take_out.is_empty();
        if self.cleanup.confirm {
            let names: Vec<&str> = cleanup::APPS.iter().filter(|a| self.cleanup.take_out.contains(a.0)).map(|a| a.1).collect();
            let ((yes, no), outside) = Self::window(&ctx, "uninstall", |ui| {
                ui.label(title(t("Remove these apps?"), 21.0));
                ui.add(egui::Label::new(names.join(", ")).wrap());
                ui.add(egui::Label::new(dim(t("Applies to your account. Anything saved inside them is deleted too."))).wrap());
                ui.add_space(10.0);
                ui.horizontal(|ui| (main_button(ui, t("Remove and apply"), true).clicked(), secondary(ui, t("Back")).clicked())).inner
            });
            if yes || no || outside {
                self.cleanup.confirm = false;
            }
            ship = yes;
        }
        if ship {
            self.cleanup.busy = true;
            let take_out: Vec<&'static str> = self.cleanup.take_out.iter().copied().collect();
            self.in_background(&ctx, move || {
                let r = apply_all(&turn_on, &go_back, plan).map_err(|e| e.to_string()).and_then(|()| {
                    let stayed = cleanup::remove_apps(&take_out);
                    if stayed.is_empty() { Ok(t("Done. Some settings only show after a restart.").to_owned()) } else { Err(tf("I could not remove: {0}.", &[&stayed.join(", ")])) }
                });
                Msg::Cleaned(r)
            });
        }
    }
}

/// An option with an explanation. Returns whether it was clicked, on the box or on the text.
fn simple_row(ui: &mut Ui, yes: bool, name: &str, desc: &str, note: &str) -> bool {
    let mut clicked = false;
    let r = ui.horizontal(|ui| {
        ui.set_min_height(44.0);
        clicked = checkbox(ui, if yes { Mark::Yes } else { Mark::No }, TEXT, name).clicked();
        ui.add_space(6.0);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.add_space(4.0);
            ui.set_width((ui.available_width() - 190.0).max(120.0));
            ui.add(egui::Label::new(strong(name)).selectable(false).truncate());
            ui.add(egui::Label::new(dim(desc)).selectable(false).truncate());
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.add_space(14.0);
            ui.add(egui::Label::new(dim(note)).selectable(false));
        });
    });
    let area = r.response.rect;
    let area_click = ui.interact(Rect::from_min_max(pos2(area.left() + 28.0, area.top()), area.max), ui.scope_id().with(("simple", name)), if ui.is_enabled() { Sense::click() } else { Sense::hover() }).on_hover_text(desc);
    clicked || area_click.clicked()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_only_what_changes() {
        let now = [("a", (true, true)), ("b", (false, false)), ("c", (true, false)), ("d", (false, false))].map(|(k, v)| (k.to_owned(), v)).into();
        let c = Cleanup { now, want: ["b", "c"].map(String::from).into(), ..Default::default() };
        assert_eq!(c.changes(), (vec!["b".to_owned()], vec!["a".to_owned()]));
    }
}
