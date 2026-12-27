//! The driver screen. It only asks the internet when the user clicks to search.
use super::*;
use unwipe::drivers::{Found, Maker, Package};

enum Download {
    Going(Arc<Progress>),
    Ready(PathBuf),
    Failed(String),
}

#[derive(Default)]
pub struct Drivers {
    searching: bool,
    found: Option<Result<Box<Found>, String>>,
    ticked: HashSet<String>,
    downloads: HashMap<Maker, Download>,
    installing: bool,
    message: Option<Result<String, String>>,
}

enum Click {
    Download(Package),
    Run(PathBuf, Maker),
}

impl Drivers {
    pub fn searched(&mut self, r: Result<Box<Found>, String>) {
        self.searching = false;
        self.found = Some(r);
    }
    pub fn downloaded(&mut self, m: Maker, r: Result<PathBuf, String>) {
        let canceled = matches!(self.downloads.get(&m), Some(Download::Going(p)) if p.canceled());
        self.downloads.remove(&m);
        match r {
            Ok(p) => drop(self.downloads.insert(m, Download::Ready(p))),
            Err(e) if !canceled => drop(self.downloads.insert(m, Download::Failed(e))),
            Err(_) => {}
        }
    }
    pub fn installed(&mut self, r: Result<bool, String>) {
        self.installing = false;
        if let (Ok(_), Some(Ok(f))) = (&r, &mut self.found) {
            f.updates.retain(|u| !self.ticked.contains(&u.id));
            self.ticked.clear();
        }
        self.message = Some(r.map(|restart| if restart { t("Installed. Restart to finish.") } else { t("Installed.") }.to_owned()));
    }

    fn package(&self, ui: &mut Ui, p: &Package) -> Option<Click> {
        let state = self.downloads.get(&p.maker);
        let desc = match state {
            Some(Download::Failed(e)) => e.clone(),
            Some(Download::Ready(_)) => t("Downloaded, and the signature is the maker's. The installer opens and you choose the options.").into(),
            _ if p.latest.is_empty() => tf("{0}'s official tool finds out what is missing and installs it", &[&p.maker.name()]),
            _ if p.up_to_date() => tf("{0}, the latest one", &[&p.installed]),
            _ => format!("{} → {}  {}  {}", p.installed, p.latest, p.date, size_text(p.size)),
        };
        let mut click = None;
        offer(ui, &p.name, &desc, if matches!(state, Some(Download::Failed(_))) { ERROR } else { DIM }, |ui| match state {
            Some(Download::Going(g)) => {
                let (done, total) = (g.bytes.load(Relaxed), g.total.load(Relaxed));
                if small_button(ui, t("Cancel")).clicked() {
                    g.cancel.store(true, Relaxed);
                }
                ui.add_space(6.0);
                ui.label(dim(if total > 0 { format!("{}%", (done * 100 / total).min(100)) } else { size_text(done) }));
                ui.spinner();
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(150));
            }
            Some(Download::Ready(f)) => {
                if small_button(ui, t("Install")).clicked() {
                    click = Some(Click::Run(f.clone(), p.maker));
                }
            }
            _ if p.up_to_date() => {
                ui.label(RichText::new(t("up to date")).size(13.0).color(GOOD));
            }
            _ => {
                if small_button(ui, t("Download")).clicked() {
                    click = Some(Click::Download(p.clone()));
                }
            }
        });
        click
    }

    /// A made-up PC, just for the pictures.
    #[cfg(feature = "screenshots")]
    pub fn example() -> Self {
        let package = |maker, name: &str, installed: &str, latest: &str| Package { maker, name: name.into(), installed: installed.into(), latest: latest.into(), date: if latest.is_empty() { String::new() } else { "Dec 01, 2026".into() }, url: String::new(), size: 1_116_691_496 };
        let update = |device: &str, title: &str, size| drivers::Update { id: device.into(), title: title.into(), device: device.into(), hardware: String::new(), provider: String::new(), date: "2026-10-14".into(), size };
        let hardware = drivers::Hardware { maker: "ASUSTeK COMPUTER INC.".into(), model: "TUF GAMING B760M-PLUS".into(), missing: vec![drivers::Device { name: String::new(), id: r"PCI\VEN_8086&DEV_7A68".into() }], ..Default::default() };
        let found = Found { hardware, packages: vec![package(Maker::Nvidia, "NVIDIA GeForce RTX 4060", "610.88", "621.47"), package(Maker::Intel, t("Intel parts"), "", "")], updates: vec![update("Realtek Gaming 2.5GbE Family Controller", "Realtek - Net - 1125.21.903.2026", 2 << 20), update("Realtek High Definition Audio", "Realtek - MEDIA - 6.0.9812.1", 48 << 20)], failures: vec![] };
        Self { found: Some(Ok(Box::new(found))), ticked: ["Realtek Gaming 2.5GbE Family Controller".to_owned()].into(), ..Default::default() }
    }
}

/// A line with a name, an explanation and whatever goes on the right.
fn offer(ui: &mut Ui, name: &str, desc: &str, color: Color32, right: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.set_min_height(48.0);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.add_space(5.0);
            ui.set_width((ui.available_width() - 200.0).max(120.0));
            ui.add(egui::Label::new(strong(name)).truncate());
            ui.add(egui::Label::new(dim(desc).color(color)).truncate());
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.add_space(14.0);
            right(ui);
        });
    });
}

impl App {
    pub(super) fn drivers_screen(&mut self, ui: &mut Ui, frame: egui::Frame) {
        let ctx = ui.ctx().clone();
        let mut search = false;
        let mut install = false;
        let mut click = None;
        let n = self.drivers.ticked.len();
        if n > 0 || self.drivers.installing || self.drivers.message.is_some() {
            egui::Panel::bottom("drivers").frame(egui::Frame::new().fill(PANEL).inner_margin(egui::Margin::symmetric(32, 14))).show_separator_line(false).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.set_min_height(46.0);
                    match &self.drivers.message {
                        _ if self.drivers.installing => {
                            ui.spinner();
                            ui.label(t("Windows Update is downloading and installing. It may take a few minutes."));
                        }
                        Some(Ok(s)) if n == 0 => {
                            ui.label(RichText::new(s).color(GOOD));
                        }
                        Some(Err(e)) => warning(ui, ERROR, e),
                        _ => {
                            ui.label(dim(t("Windows asks for permission once and creates a restore point first, if that is turned on.")));
                        }
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| install = main_button(ui, &tf("Install {0}", &[&n]), n > 0 && !self.drivers.installing).clicked());
                });
            });
        }
        egui::CentralPanel::default().frame(frame).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(title(t("Drivers from the source"), 23.0));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if self.drivers.found.is_some() && !self.drivers.searching && !self.drivers.installing {
                        search = button(ui, t("Search again")).clicked();
                    }
                });
            });
            ui.add(egui::Label::new(dim(t("I look only in Windows Update and on the makers' sites. They receive the models of your parts, and nothing is installed without your click."))).wrap());
            ui.add_space(14.0);
            if self.drivers.searching {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(t("Reading the hardware and asking the official sources. It takes about 20 seconds."));
                });
                return;
            }
            let Some(found) = &self.drivers.found else {
                search = main_button(ui, t("Search for drivers"), true).clicked();
                return;
            };
            let f = match found {
                Ok(f) => f.clone(),
                Err(e) => return warning(ui, ERROR, e),
            };
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                if !f.failures.is_empty() {
                    warning(ui, WARN, &tf("These did not answer: {0}. Check the internet and search again.", &[&f.failures.join(", ")]));
                    ui.add_space(8.0);
                }
                if !f.packages.is_empty() {
                    ui.label(title(t("From the maker"), 15.5));
                    for p in &f.packages {
                        click = self.drivers.package(ui, p).or(click.take());
                    }
                    ui.add_space(14.0);
                }
                ui.label(title(t("From Windows Update"), 15.5));
                if f.updates.is_empty() && !f.failures.iter().any(|x| x == "Windows Update") {
                    ui.label(dim(t("Nothing newer for what is connected to this PC.")));
                }
                for u in &f.updates {
                    let yes = self.drivers.ticked.contains(&u.id);
                    let mut hit = false;
                    offer(ui, if u.device.is_empty() { &u.title } else { &u.device }, &format!("{}  {}  {}", u.title, u.date, size_text(u.size)), DIM, |ui| hit = ui.add_enabled_ui(!self.drivers.installing, |ui| checkbox(ui, if yes { Mark::Yes } else { Mark::No }, TEXT, &u.title)).inner.clicked());
                    if hit && !self.drivers.ticked.remove(&u.id) {
                        self.drivers.ticked.insert(u.id.clone());
                        self.drivers.message = None;
                    }
                }
                ui.add_space(14.0);
                let h = &f.hardware;
                if !h.missing.is_empty() {
                    ui.label(title(t("Without a driver"), 15.5));
                    for d in &h.missing {
                        offer(ui, if d.name.is_empty() { t("Device Windows does not recognize") } else { &d.name }, &d.id, DIM, |ui| {
                            if small_button(ui, t("Search Microsoft's catalog")).clicked() {
                                guide::open_site(&drivers::catalog_page(&d.id));
                            }
                        });
                    }
                    ui.add_space(14.0);
                }
                ui.label(title(t("BIOS, sound, network and the rest"), 15.5));
                offer(ui, &format!("{} {}", h.maker, h.model), t("The maker's page has what was made for this exact model"), DIM, |ui| match drivers::support_page(&h.maker) {
                    Some(u) if small_button(ui, t("Open support")).clicked() => guide::open_site(u),
                    Some(_) => {}
                    None => drop(ui.label(dim(t("maker not on my list")))),
                });
            });
        });
        if search {
            self.drivers = Drivers { searching: true, ..Default::default() };
            self.in_background(&ctx, || Msg::Drivers(drivers::search().map(Box::new)));
        }
        if install {
            self.drivers.installing = true;
            self.drivers.message = None;
            let ids: Vec<String> = self.drivers.ticked.iter().cloned().collect();
            self.in_background(&ctx, move || Msg::DriversInstalled(drivers::install(&ids.iter().map(String::as_str).collect::<Vec<_>>())));
        }
        match click {
            Some(Click::Download(p)) => {
                let prog = Arc::new(Progress::default());
                self.drivers.downloads.insert(p.maker, Download::Going(prog.clone()));
                self.in_background(&ctx, move || Msg::Downloaded(p.maker, drivers::download(&p, &prog).map_err(|e| e.to_string())));
            }
            Some(Click::Run(f, m)) => {
                if let Err(e) = drivers::run_installer(&f, m) {
                    self.drivers.downloads.insert(m, Download::Failed(e.to_string()));
                }
            }
            None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::harness::Screen;
    use unwipe::drivers::{Hardware, Update};

    #[test]
    fn nothing_is_searched_downloaded_or_ticked_without_a_click() {
        let d = tempfile::tempdir().unwrap();
        let ctx = egui::Context::default();
        let mut t = Screen { app: App::idle(&ctx, None, Memory::open(d.path().join("m.json"))), ctx, size: vec2(1180.0, 900.0) };
        t.click_on("Drivers");
        assert!(t.has("Search for drivers") && !t.app.drivers.searching);

        let card = Package { maker: Maker::Nvidia, name: "Test card".into(), installed: "1.0".into(), latest: "2.0".into(), date: "Dec 01, 2026".into(), url: "https://example.com/a.exe".into(), size: 1 << 20 };
        let update = Update { id: "u1".into(), title: "Net 3.0".into(), device: "Test network".into(), hardware: String::new(), provider: String::new(), date: "2026-10-14".into(), size: 1 << 20 };
        let found = Found { hardware: Hardware::default(), packages: vec![card.clone()], updates: vec![update], failures: vec!["Intel".into()] };
        let _ = t.app.tx.send(Msg::Drivers(Ok(Box::new(found))));
        t.app.receive(&t.ctx.clone());
        assert!(t.has("1.0 → 2.0") && t.has("Test network") && t.has("These did not answer: Intel"));
        assert!(t.app.drivers.ticked.is_empty() && !t.has("Install 0"));

        // Canceling leaves no error behind; failing does, and the button comes back.
        let going = Arc::new(Progress::default());
        t.app.drivers.downloads.insert(Maker::Nvidia, Download::Going(going.clone()));
        t.click_on("Cancel");
        assert!(going.canceled());
        t.app.drivers.downloaded(Maker::Nvidia, Err("cancelled".into()));
        assert!(t.has("1.0 → 2.0"));
        t.app.drivers.downloaded(Maker::Nvidia, Err("it broke".into()));
        assert!(t.has("it broke") && t.has("Download"));

        t.app.drivers.ticked.insert("u1".into());
        assert!(t.has("Install 1"));
        t.app.drivers.installed(Ok(true));
        assert!(t.has("Restart to finish") && !t.has("Test network"));
    }
}
