//! The step by step of the restore, in the order that works: programs, files, settings, look and accounts.
use super::*;
use std::time::Duration;
use unwipe::lists::ManualProgram;
use unwipe::checkpoint::{Step, Checkpoint};

pub struct Guide {
    /// False shows the list of items to choose from.
    pub open_now: bool,
    /// The Windows here is newer than the backup.
    pub fresh: bool,
    pub anyway: bool,
    pub r: Checkpoint,
    /// Step open on the screen. Without a choice, the first one missing.
    pub viewing: Option<Step>,
    pub installing: bool,
    pub checking: bool,
    pub still_missing: Option<Vec<ManualProgram>>,
    pub hosts: Vec<String>,
    pub wsl: Vec<String>,
    pub undo: Option<PathBuf>,
    pub fail: Option<String>,
    pub exe: PathBuf,
}

/// What a step returns when it finishes.
pub struct StepDone {
    pub step: Step,
    /// Items that came back now.
    pub items: Vec<String>,
    pub notes: Vec<String>,
    pub failures: Vec<String>,
    pub undo: Option<PathBuf>,
}

fn kept_dir(id: &str) -> PathBuf {
    KnownFolders::this_pc().folder("DOCUMENTS").join("Unwipe").join(id)
}

/// The backup items each step brings.
fn step_items(a: &Opened, p: Step) -> Vec<String> {
    a.manifest
        .items
        .iter()
        .filter(|s| match p {
            Step::Programs => s.id == "programs",
            Step::Windows => s.id == "windows",
            Step::Look => s.id == look::ID,
            Step::Files => !["programs", "windows", look::ID].contains(&s.id.as_str()),
            Step::Accounts => false,
        })
        .map(|s| s.id.clone())
        .collect()
}

impl Guide {
    pub fn new(a: &Opened, file: &std::path::Path) -> Self {
        let fresh = system::windows_since() > a.manifest.created;
        let r = Checkpoint::open(file, a.manifest.created);
        let mut g = Self { open_now: fresh || !r.done_items.is_empty(), fresh, anyway: false, r, viewing: None, installing: false, checking: false, still_missing: None, hosts: vec![], wsl: vec![], undo: None, fail: None, exe: std::env::current_exe().unwrap_or_default() };
        g.reload();
        g
    }

    /// Leftovers of the Windows step that depend on how the PC is right now.
    fn reload(&mut self) {
        if self.r.done_items.contains(&Step::Windows) {
            self.hosts = lists::missing_hosts(&kept_dir("windows"));
            self.wsl = lists::wsl_to_reconnect(&kept_dir("windows"));
        }
    }

    pub fn step_ended(&mut self, f: StepDone) -> Option<Report> {
        self.r.items.extend(f.items);
        self.undo = f.undo.or(self.undo.take());
        let good = f.failures.is_empty();
        if good && f.step != Step::Programs {
            self.r.done_items.insert(f.step);
            self.viewing = None;
        }
        self.installing = good && f.step == Step::Programs;
        self.r.write_out();
        self.reload();
        if self.installing || (good && f.notes.is_empty()) {
            return None;
        }
        let mut warnings = f.failures;
        warnings.extend(f.notes);
        let title = if good { t("Restored") } else { t("Not everything was restored") };
        let row = if good { t("Every part matches what was saved.") } else { t("What came back is not repeated: fix what is listed below and continue the step.") };
        Some(Report { good, title: title.into(), rows: vec![row.into()], warnings, ..Default::default() })
    }

    pub fn programs_checked(&mut self, r: Result<Vec<ManualProgram>, String>) {
        self.checking = false;
        match r {
            Ok(v) => {
                self.r.tick(Step::Programs, v.is_empty());
                if v.is_empty() {
                    self.viewing = None;
                }
                self.still_missing = Some(v);
            }
            Err(e) => self.fail = Some(e),
        }
    }

    pub fn hosts_restored(&mut self, r: Result<bool, String>) {
        self.checking = false;
        match r {
            Ok(true) => self.reload(),
            Ok(false) => self.fail = Some(t("Windows did not grant administrator permission, so nothing changed.").into()),
            Err(e) => self.fail = Some(e),
        }
    }
}

pub(super) fn open_site(u: &str) {
    let _ = std::process::Command::new("explorer").arg(u).spawn();
}

/// Search address, for a program that does not state its site.
fn search(name: &str) -> String {
    format!("https://duckduckgo.com/?q={}", name.bytes().map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") }).collect::<String>())
}

impl App {
    fn begin_step(&mut self, ctx: &egui::Context, p: Step) {
        let (Some(a), Some(g)) = (self.restore.open_now.clone(), &mut self.restore.guide) else { return };
        g.fail = None;
        let ids = step_items(&a, p);
        // Redoing the files brings everything again. The lists stay where they are: the terminal from last time may be open in that folder.
        let already: HashSet<String> = match p {
            Step::Files if g.r.done_items.contains(&p) => HashSet::new(),
            Step::Files => g.r.items.clone(),
            _ => g.r.items.iter().filter(|i| kept_dir(i).is_dir()).cloned().collect(),
        };
        let r = system::open_programs();
        let busy_ones: Vec<&str> = a.manifest.items.iter().filter(|s| ids.contains(&s.id) && !already.contains(&s.id) && s.to_close.iter().any(|f| r.contains(f))).map(|s| s.name.as_str()).collect();
        if !busy_ones.is_empty() {
            g.fail = Some(tf("Close these before restoring: {0}.", &[&busy_ones.join(", ")]));
            return;
        }
        let prog = self.begin(Doing::Restoring);
        self.in_background(ctx, move || {
            let l = KnownFolders::this_pc();
            let mut items = vec![];
            let (mut notes, mut failures) = a.resume(&ids, &already, &l, &prog, |i| items.push(i.to_owned()));
            let mut undo = None;
            if failures.is_empty() {
                match p {
                    Step::Programs => failures.extend(lists::install_programs(&kept_dir("programs")).err().map(|e| e.to_string())),
                    Step::Windows => {
                        prog.say(t("Applying Windows settings"));
                        match lists::apply_settings(&kept_dir("windows"), &l) {
                            Ok(v) => notes = v,
                            Err(e) => failures.push(e.to_string()),
                        }
                    }
                    Step::Look => {
                        prog.say(t("Reapplying the look"));
                        match look::apply(&kept_dir(look::ID), &l) {
                            Ok((before, v)) => (undo, notes) = (Some(before), v),
                            Err(e) => failures.push(tf("The look came back as files, but it was not applied: {0}", &[&e])),
                        }
                    }
                    _ => {}
                }
            }
            Msg::Step(Box::new(StepDone { step: p, items, notes, failures, undo }))
        });
    }

    fn check_programs(&mut self, ctx: &egui::Context) {
        if let Some(g) = &mut self.restore.guide {
            (g.installing, g.checking, g.fail) = (false, true, None);
        }
        self.in_background(ctx, || Msg::Missing(lists::still_missing(&kept_dir("programs")).map_err(|e| e.to_string())));
    }

    pub(super) fn guide_screen(&mut self, ui: &mut Ui) {
        let a = self.restore.open_now.clone().unwrap();
        let ctx = ui.ctx().clone();
        let me = KnownFolders::this_pc().folder("HOME").file_name().unwrap_or_default().to_string_lossy().into_owned();
        // The terminal signals the end by leaving a file.
        if self.restore.guide.as_ref().is_some_and(|g| g.installing) {
            match lists::installation(&kept_dir("programs")) {
                Some(Ok(())) => self.check_programs(&ctx),
                Some(Err(e)) => {
                    let g = self.restore.guide.as_mut().unwrap();
                    (g.installing, g.fail) = (false, Some(e));
                }
                None => ctx.request_repaint_after(Duration::from_secs(1)),
            }
        }
        let g = self.restore.guide.as_mut().unwrap();
        // In the screenshot, the name of whoever took it does not show.
        if !cfg!(feature = "screenshots") && !me.eq_ignore_ascii_case(&a.manifest.user_name) {
            warning(ui, WARN, &tf("The backup belongs to the user {0}, and this one is called {1}. AI conversations are tied to the folder path: for them to show up, use a user with the same name.", &[&a.manifest.user_name, &me]));
        }
        if !g.fresh {
            warning(ui, WARN, t("This Windows is older than the backup. The step by step is for after you reinstall."));
            ui.checkbox(&mut g.anyway, t("Use it here anyway"));
        }
        let free = (g.fresh || g.anyway) && !g.checking;
        let steps: Vec<Step> = [Step::Programs, Step::Files, Step::Windows, Step::Look, Step::Accounts].into_iter().filter(|p| *p == Step::Accounts || !step_items(&a, *p).is_empty()).collect();
        let current = g.viewing.or_else(|| steps.iter().copied().find(|p| !g.r.done_items.contains(p)));
        let (mut go, mut check, mut hosts, mut undo) = (None, false, false, None);
        ui.add_space(6.0);
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            for (n, p) in steps.iter().copied().enumerate() {
                let done = g.r.done_items.contains(&p);
                let here = current == Some(p);
                let (name, desc) = match p {
                    Step::Programs => (t("Install the programs"), t("Opens a terminal, and winget downloads each one from the official source, along with extensions and npm packages. Accept the Windows prompts and come back here.")),
                    Step::Files => (t("Bring the files back"), t("Conversations, browsers, program settings and folders go back to their places. Anything already there is renamed, never deleted.")),
                    Step::Windows => (t("Apply the Windows settings"), t("PATH, variables, tasks and startup. Only adds what is missing.")),
                    Step::Look => (t("Restore the look"), t("Wallpaper, icons, taskbar and monitors. The taskbar disappears for a few seconds, and you can undo it.")),
                    Step::Accounts => (t("Sign in to your accounts"), t("What no backup brings back on its own.")),
                };
                let background = PANEL.gamma_multiply(motion::fade(ui.ctx(), egui::Id::unique(("here", n)), here, motion::NORMAL));
                let frame = egui::Frame::new().fill(background).corner_radius(10.0).inner_margin(egui::Margin::symmetric(16, 12)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        let (r, _) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::hover());
                        step_number(ui, r, n + 1, done, here);
                        ui.add_space(8.0);
                        ui.add(egui::Label::new(title(name, 16.0).color(if done && !here { DIM } else { TEXT })).selectable(false));
                        if done {
                            ui.add(egui::Label::new(RichText::new(t("done")).size(13.0).color(GOOD)).selectable(false));
                        }
                    });
                    motion::reveal(ui, egui::Id::unique(("step", n)), here, |ui| {
                        ui.horizontal(|ui| {
                            ui.add_space(42.0);
                            ui.vertical(|ui| {
                                ui.set_max_width(720.0);
                                ui.add(egui::Label::new(dim(desc)).wrap());
                                if let Some(e) = &g.fail {
                                    warning(ui, ERROR, e);
                                }
                                match p {
                                    Step::Programs => {
                                        if g.installing || g.checking {
                                            ui.horizontal(|ui| {
                                                ui.spinner();
                                                ui.label(if g.checking { t("Checking what is installed") } else { t("Installing in the terminal. Let it finish.") });
                                            });
                                        }
                                        match &g.still_missing {
                                            Some(v) if !v.is_empty() => {
                                                ui.add_space(4.0);
                                                ui.label(strong(tf("{0} missing. Install the ones you still use from here:", &[&v.len()])));
                                                egui::Grid::new("missing").num_columns(2).spacing(vec2(24.0, 8.0)).show(ui, |ui| {
                                                    for x in v {
                                                        let (caption, u) = match &x.site {
                                                            Some(u) => (t("Open the site"), u.clone()),
                                                            None => (t("Search"), search(&x.name)),
                                                        };
                                                        ui.label(&x.name);
                                                        if ui.link(RichText::new(caption).size(13.0)).on_hover_text(&u).clicked() {
                                                            open_site(&u);
                                                        }
                                                        ui.end_row();
                                                    }
                                                });
                                            }
                                            _ => {}
                                        }
                                    }
                                    Step::Files => {
                                        let missing: Vec<_> = a.manifest.items.iter().filter(|s| step_items(&a, p).contains(&s.id) && !g.r.items.contains(&s.id)).collect();
                                        let b: u64 = missing.iter().map(|s| s.bytes).sum();
                                        if !missing.is_empty() {
                                            ui.label(tf("{0} items, {1}", &[&missing.len(), &size_text(b)]));
                                            ui.add(egui::Label::new(dim(missing.iter().map(|s| s.name.as_str()).collect::<Vec<_>>().join(", "))).wrap());
                                            let l = system::free(&KnownFolders::this_pc().folder("HOME")).unwrap_or(u64::MAX);
                                            if l < b + (5 << 30) {
                                                warning(ui, WARN, &tf("Only {0} free on this disk.", &[&size_text(l)]));
                                            }
                                        }
                                    }
                                    Step::Accounts => {
                                        let browsers: Vec<&str> = a.manifest.items.iter().filter(|s| s.category == Category::Browser.code() && s.id != "firefox").map(|s| s.name.as_str()).collect();
                                        if !browsers.is_empty() {
                                            ui.add(egui::Label::new(tf("Sign in to each profile's account to get the passwords back: {0}.", &[&browsers.join(", ")])).wrap());
                                        }
                                        ui.add(egui::Label::new(t("Open each AI and check that the conversations show up. If it asks, sign in again.")).wrap());
                                        ui.add(egui::Label::new(t("Keep the backup until you have used the new Windows for a few days.")).wrap());
                                    }
                                    _ => {}
                                }
                                ui.add_space(8.0);
                                ui.horizontal_wrapped(|ui| {
                                    let button = match p {
                                        Step::Programs => t("Install"),
                                        Step::Files => t("Bring back"),
                                        Step::Windows | Step::Look => t("Apply"),
                                        Step::Accounts => "",
                                    };
                                    if p != Step::Accounts {
                                        let clicked = if done { ui.add_enabled_ui(free, |ui| secondary(ui, t("Do it again")).clicked()).inner } else { main_button(ui, button, free && !g.installing).clicked() };
                                        if clicked {
                                            go = Some(p);
                                        }
                                    }
                                    if p == Step::Programs && !g.checking && kept_dir("programs").is_dir() && free && secondary(ui, t("Check what is missing")).clicked() {
                                        check = true;
                                    }
                                    if p == Step::Look {
                                        if let Some(d) = &g.undo {
                                            if secondary(ui, t("Undo the look")).clicked() {
                                                undo = Some(d.clone());
                                            }
                                        }
                                    }
                                    if !done && secondary(ui, t("Mark as done")).clicked() {
                                        g.r.tick(p, true);
                                        (g.viewing, g.fail, g.installing) = (None, None, false);
                                    }
                                });
                            });
                        });
                    });
                });
                // The Windows notices stay in sight even after the step: they ask for a decision.
                if p == Step::Windows && done && !(g.hosts.is_empty() && g.wsl.is_empty()) {
                    ui.horizontal(|ui| {
                        ui.add_space(58.0);
                        ui.vertical(|ui| {
                            if !g.hosts.is_empty() {
                                ui.add(egui::Label::new(tf("The hosts file had {0} addresses that are missing here. Add them only if you recognize them:", &[&g.hosts.len()])).wrap());
                                egui::ScrollArea::vertical().id_salt("hosts").max_height(96.0).show(ui, |ui| ui.label(RichText::new(g.hosts.join("\n")).monospace().size(12.5).color(DIM)));
                                if ui.add_enabled(free, egui::Button::new(t("Add to hosts"))).clicked() {
                                    hosts = true;
                                }
                            }
                            for c in &g.wsl {
                                ui.add(egui::Label::new(t("The WSL disk is still on this PC. Install WSL and run:")).wrap());
                                ui.horizontal(|ui| {
                                    ui.label(RichText::new(c).monospace().size(12.5).color(DIM));
                                    if small_button(ui, t("Copy")).clicked() {
                                        ui.ctx().copy_text(c.clone());
                                    }
                                });
                            }
                        });
                    });
                }
                if !here && !g.installing && !g.checking {
                    let r = ui.interact(frame.response.rect, ui.scope_id().with(("step", n)), Sense::click());
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
                    focus(ui, &r, 10.0);
                    if r.clicked() {
                        (g.viewing, g.fail) = (Some(p), None);
                    }
                }
                ui.add_space(2.0);
            }
            if current.is_none() {
                ui.add_space(10.0);
                ui.label(title(t("Everything is back"), 21.0).color(GOOD));
                ui.label(dim(t("Click a step to review it or run it again.")));
            }
        });
        if let Some(p) = go {
            self.begin_step(&ctx, p);
        } else if check {
            self.check_programs(&ctx);
        } else if hosts {
            g.checking = true;
            g.fail = None;
            let (exe, v) = (g.exe.clone(), g.hosts.clone());
            self.in_background(&ctx, move || Msg::Hosts(lists::restore_hosts(&exe, &kept_dir("windows"), &v).map_err(|e| e.to_string())));
        } else if let Some(d) = undo {
            g.undo = None;
            g.r.tick(Step::Look, false);
            let p = self.begin(Doing::Restoring);
            p.say(t("Undoing the look"));
            self.restore.ticked.clear();
            self.in_background(&ctx, move || Msg::Restored(look::undo(&d, &KnownFolders::this_pc()).map(|v| (v, None)).map_err(|e| e.to_string())));
        }
    }
}

fn step_number(ui: &Ui, r: Rect, n: usize, done: bool, here: bool) {
    let p = ui.painter();
    if done {
        p.circle_filled(r.center(), 13.0, GOOD);
        let c = r.center();
        p.add(egui::Shape::line(vec![c + vec2(-5.0, 0.5), c + vec2(-1.5, 4.0), c + vec2(5.5, -4.0)], Stroke::new(2.0, BACKDROP)));
    } else {
        p.circle(r.center(), 12.5, if here { TEXT } else { Color32::TRANSPARENT }, Stroke::new(1.0, if here { TEXT } else { DIM }));
        p.text(r.center(), Align2::CENTER_CENTER, n, font("title", 13.0), if here { BACKDROP } else { DIM });
    }
}

#[cfg(feature = "screenshots")]
impl App {
    /// A made-up backup, just for the picture. Nothing here can be clicked.
    pub(super) fn fake_guide(&mut self) {
        let dir = std::env::temp_dir().join(format!("unwipe-shot-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let item = |id: &str, name: &str, c: Category| backup::Saved { id: id.into(), name: name.into(), category: c.code().into(), roots: vec![], generated: true, to_close: vec![], warnings: vec![], bytes: 9 << 30, files: 1, parts: vec![], failures: vec![], links: vec![] };
        let items = vec![item("claude-code", "Claude Code", Category::Ai), item("chrome", "Google Chrome", Category::Browser), item("programs", "p", Category::Programs), item("windows", "w", Category::Config), item(look::ID, "a", Category::Look)];
        self.restore.place = Some(Destination::Folder(r"E:\Backups".into()));
        let a = Opened::fake(backup::Manifest { version: 1, created: system::now_seconds(), user_name: "alex".into(), items });
        let mut g = Guide::new(&a, &dir.join("checkpoint.json"));
        (g.open_now, g.fresh) = (true, true);
        let x = |n: &str, s: Option<&str>| ManualProgram { name: n.into(), id: None, site: s.map(str::to_owned) };
        g.still_missing = Some(vec![x("Overwatch", None), x("DaVinci Resolve", Some("https://www.blackmagicdesign.com")), x("npm: pnpm", Some("https://www.npmjs.com/package/pnpm"))]);
        self.restore.open_now = Some(Arc::new(a));
        self.restore.guide = Some(g);
        let _ = std::fs::remove_dir_all(dir);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::harness::Screen;
    use std::fs;
    use std::path::Path;
    use std::time::Instant;

    fn wait_until(t: &mut Screen, what: &str, seconds: u64, ready: impl Fn(&App) -> bool) {
        let start = Instant::now();
        while !ready(&t.app) {
            t.run(vec![]);
            assert!(start.elapsed().as_secs() < seconds, "timed out: {what}. {:?} {:?}", t.app.report.as_ref().map(|r| (&r.title, &r.warnings)), t.app.restore.guide.as_ref().map(|g| &g.fail));
            std::thread::sleep(Duration::from_millis(100));
        }
        println!("{what}: {:.1}s", start.elapsed().as_secs_f32());
    }

    fn put_file(p: PathBuf, s: &str) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, s).unwrap();
    }

    /// The whole restore, clicking on the screen, on a clean Windows with internet. The old PC is made up.
    #[test]
    #[ignore]
    fn rehearsal_on_a_clean_windows() {
        assert_eq!(std::env::var("USERNAME").unwrap(), "WDAGUtilityAccount", "only in Windows Sandbox");
        let base = PathBuf::from(r"C:\rehearsal");
        let old = KnownFolders::for_test(&base.join("old"));
        let home = old.folder("HOME");
        let real = KnownFolders::this_pc();
        let new = real.folder("HOME");

        // The old PC.
        put_file(home.join(r".claude\projects\C--x\a.jsonl"), "conversation");
        put_file(old.folder("ROAMING").join(r"Mozilla\Firefox\profiles.ini"), "[Profile0]");
        put_file(old.folder("DESKTOP").join("note café.txt"), "note");
        let u = old.folder("DOCUMENTS").join("Unwipe");
        put_file(u.join(r"programs\winget.json"), &fs::read_to_string(r"C:\t\winget.json").unwrap());
        put_file(u.join(r"programs\npm-global.json"), r#"{"dependencies":{"is-odd":{"version":"3.0.1"},"cowsay":{"version":"99.9.9"}}}"#);
        put_file(u.join(r"programs\no-winget.json"), r#"[{"name":"Notepad++ (64-bit x64)","id":"Notepad++.Notepad++","site":null},{"name":"Made Up App 2.0","id":null,"site":null}]"#);
        put_file(u.join(r"windows\hosts"), "# old\r\n0.0.0.0 ads.example\r\n127.0.0.1 localhost\r\n");
        put_file(u.join(r"windows\settings.json"), r#"{"home":"C:\\Users\\test","account":"OLD\\test","sid":"S-1-5-21-1-2-3-1001","environment":[["Path",true,"{HOME}\\tools"],["UNWIPE_REHEARSAL",false,"hi"]],"startup":[]}"#);
        look::capture(&u.join(look::ID), &real).unwrap();
        let ap = u.join(look::ID).join("look.json");
        let mut j: serde_json::Value = serde_json::from_slice(&fs::read(&ap).unwrap()).unwrap();
        j["keys"] = serde_json::json!([{ "path": r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize", "values": [{ "name": "AppsUseLightTheme", "kind": 4, "hex": "00000000" }] }]);
        fs::write(&ap, j.to_string()).unwrap();
        let mut items = vec![];
        for (id, root) in [("claude-code", home.join(".claude")), ("firefox", old.folder("ROAMING").join(r"Mozilla\Firefox")), ("folder-desktop", old.folder("DESKTOP").join("note café.txt")), ("programs", u.join("programs")), ("windows", u.join("windows")), (look::ID, u.join(look::ID))] {
            let mut i = catalog::extra(&root, &old);
            i.id = id.into();
            items.push(i);
        }
        let f = backup::save(&items, &old, &Destination::Folder(base.join("hd")), "rehearsal password", &Progress::default()).unwrap();
        for i in &f.manifest.items {
            println!("{} {:?} {:?}", i.id, i.roots, i.failures);
        }

        // The new Windows already has a folder with the same name.
        put_file(new.join(r".claude\new.txt"), "created by the new app");
        let s = system::command("reg").args(["add", r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion", "/v", "InstallDate", "/t", "REG_DWORD", "/d", &(system::now_seconds() + 60).to_string(), "/f"]).status().unwrap();
        assert!(s.success());

        let ctx = egui::Context::default();
        let mut t = Screen { app: App::idle(&ctx, None, Memory::open(base.join("m.json"))), ctx, size: vec2(1180.0, 1400.0) };
        t.app.tab = Tab::Restore;
        let _ = t.app.tx.send(Msg::Opened(restore::open(&f.place, "rehearsal password").map(Box::new).map_err(|e| e.to_string())));
        assert!(t.has("Install the programs") && t.has("The backup belongs to the user test") && !t.has("Use it here anyway"));
        t.app.restore.guide.as_mut().unwrap().exe = r"C:\t\unwipe.exe".into();
        let done = |a: &App, p: Step| a.restore.guide.as_ref().unwrap().r.done_items.contains(&p);

        // Without winget, the screen says what to do instead of waiting forever.
        if system::winget().arg("--version").output().is_err() {
            t.click_on("Install");
            wait_until(&mut t, "notice that there is no winget", 60, |a| a.restore.guide.as_ref().unwrap().fail.is_some());
            assert!(t.has("This Windows does not have winget yet"));
            fs::write(r"C:\t\may-install.txt", "x").unwrap();
            wait_until(&mut t, "winget arrived", 400, |_| Path::new(r"C:\t\winget-ready.txt").is_file());
        }
        t.click_on("Install");
        wait_until(&mut t, "program list extracted", 60, |a| a.restore.guide.as_ref().unwrap().installing);
        assert!(t.app.report.is_none());
        wait_until(&mut t, "programs installed and checked", 1500, |a| a.restore.guide.as_ref().is_some_and(|g| g.still_missing.is_some() || g.fail.is_some()));
        assert_eq!(t.app.restore.guide.as_ref().unwrap().fail, None);
        let still_missing: Vec<String> = t.app.restore.guide.as_ref().unwrap().still_missing.as_ref().unwrap().iter().map(|x| x.name.clone()).collect();
        println!("missing: {still_missing:?}");
        assert_eq!(still_missing, ["Made Up App 2.0"], "what has no source shows up, and nothing else");
        assert!(t.has("Made Up App 2.0") && t.has("Search"));
        assert!(!done(&t.app, Step::Programs));
        t.click_on("Mark as done");

        t.click_on("Bring back");
        wait_until(&mut t, "files", 60, |a| a.report.is_some());
        let r = t.app.report.as_ref().unwrap();
        println!("warnings: {:?}", r.warnings);
        assert!(r.good);
        assert_eq!(fs::read_to_string(new.join(r".claude\projects\C--x\a.jsonl")).unwrap(), "conversation");
        assert_eq!(fs::read_to_string(real.folder("DESKTOP").join("note café.txt")).unwrap(), "note");
        assert!(real.folder("ROAMING").join(r"Mozilla\Firefox\profiles.ini").is_file());
        assert!(fs::read_dir(&new).unwrap().flatten().any(|e| e.file_name().to_string_lossy().starts_with(".claude.before-unwipe-") && e.path().join("new.txt").is_file()));
        t.click_on("Done");

        t.click_on("Apply");
        wait_until(&mut t, "Windows settings", 60, |a| a.report.is_some());
        println!("notes: {:?}", t.app.report.as_ref().unwrap().warnings);
        assert!(t.app.report.as_ref().unwrap().good);
        t.click_on("Done");
        let k = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER).open_subkey("Environment").unwrap();
        assert_eq!(k.get_value::<String, _>("UNWIPE_REHEARSAL").unwrap(), "hi");
        assert!(k.get_value::<String, _>("Path").unwrap().contains(&format!(r"{}\tools", new.display())));
        assert!(t.has("0.0.0.0 ads.example"));
        t.click_on("Add to hosts");
        wait_until(&mut t, "hosts", 60, |a| !a.restore.guide.as_ref().unwrap().checking);
        println!("hosts error: {:?}", t.app.restore.guide.as_ref().unwrap().fail);
        assert!(fs::read_to_string(system::hosts_file()).unwrap().contains("\r\n0.0.0.0 ads.example\r\n"));
        assert!(!t.has("ads.example"));

        t.click_on("Apply");
        wait_until(&mut t, "look", 90, |a| a.doing.is_none() && done(a, Step::Look));
        println!("look: {:?}", t.app.report.as_ref().map(|r| &r.warnings));
        let theme = || winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER).open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize").unwrap().get_value::<u32, _>("AppsUseLightTheme").unwrap();
        assert_eq!(theme(), 0);
        if t.app.report.is_some() {
            t.click_on("Done");
        }
        assert!(t.has("Sign in to your accounts"));
        t.click_on("Mark as done");
        assert!(t.has("Everything is back"));

        // Restarting halfway does not lose the place.
        let g = Guide::new(t.app.restore.open_now.as_ref().unwrap(), &Checkpoint::this_pc());
        assert_eq!((g.r.done_items.len(), g.r.items.len(), g.open_now), (5, 6, true));
        println!("REHEARSAL COMPLETE");
    }

    /// On the PC the backup came from, the buttons stay locked until the user says they want it.
    #[test]
    fn guide_does_not_act_on_the_old_windows() {
        let d = tempfile::tempdir().unwrap();
        let l = KnownFolders::for_test(d.path());
        put_file(l.folder("HOME").join(r".x\a.txt"), "a");
        let mut i = catalog::extra(&l.folder("HOME").join(".x"), &l);
        i.id = "x".into();
        let f = backup::save(&[i], &l, &Destination::Folder(d.path().join("hd")), "test password", &Progress::default()).unwrap();
        let a = restore::open(&f.place, "test password").unwrap();
        let filename = d.path().join("checkpoint.json");
        let ctx = egui::Context::default();
        let mut t = Screen { app: App::idle(&ctx, None, Memory::open(d.path().join("m.json"))), ctx, size: vec2(980.0, 900.0) };
        t.app.tab = Tab::Restore;
        t.app.restore.guide = Some(Guide { open_now: true, ..Guide::new(&a, &filename) });
        t.app.restore.open_now = Some(Arc::new(a));
        assert!(t.has("Bring the files back") && t.has("Use it here anyway") && !t.has("Install the programs"));
        t.click_on("Bring back");
        assert!(t.app.doing.is_none());
        t.click_on("Mark as done");
        assert!(t.has("What no backup brings back on its own."));
        t.click_on("Bring the files back");
        assert!(t.has("Do it again"));
        assert_eq!(Checkpoint::open(&filename, f.manifest.created).done_items.len(), 1);
        assert!(Checkpoint::open(&filename, 1).done_items.is_empty(), "another backup starts from zero");
    }

    /// A stuck item does not hold back the others, and the second attempt only brings what was missing.
    #[test]
    fn resuming_does_not_repeat() {
        let d = tempfile::tempdir().unwrap();
        let l = KnownFolders::for_test(d.path());
        let home = l.folder("HOME");
        let items: Vec<Item> = ["a", "b"].iter().map(|n| { put_file(home.join(n).join("f"), n); let mut i = catalog::extra(&home.join(n), &l); i.id = n.to_string(); i }).collect();
        let f = backup::save(&items, &l, &Destination::Folder(d.path().join("hd")), "test password", &Progress::default()).unwrap();
        let a = restore::open(&f.place, "test password").unwrap();
        let ids = ["a".to_string(), "b".into()];
        let mut already = HashSet::new();
        let held = fs::File::open(home.join(r"a\f")).unwrap();
        let (_, failures) = a.resume(&ids, &HashSet::new(), &l, &Progress::default(), |i| { already.insert(i.to_string()); });
        assert_eq!((failures.len(), already.len()), (1, 1));
        drop(held);
        let (warnings, failures) = a.resume(&ids, &already.clone(), &l, &Progress::default(), |i| { already.insert(i.to_string()); });
        assert_eq!((warnings.len(), failures.len(), already.len()), (1, 0, 2));
        assert_eq!(fs::read_dir(&home).unwrap().filter(|e| e.as_ref().unwrap().file_name().to_string_lossy().starts_with("b.before")).count(), 1);
        assert_eq!(fs::read_to_string(home.join(Path::new("a")).join("f")).unwrap(), "a");
    }
}
