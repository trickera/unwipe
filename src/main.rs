#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod frame;
mod motion;
mod style;
mod ui;

use eframe::egui;
use unwipe::language;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    // The administrator side of the cleanup: takes only known setting names, applies them and exits.
    if let [_, m, mode, ids] = args.as_slice() {
        if m == "--elevated" {
            std::process::exit(unwipe::cleanup::machine_admin_side(ids, mode == "on").is_err() as i32);
        }
        if m == "--elevated-drivers" {
            std::process::exit(unwipe::drivers::admin_side(ids) as i32);
        }
        if m == "--elevated-hosts" {
            std::process::exit(unwipe::lists::hosts_admin_side(mode, ids.as_ref()).is_err() as i32);
        }
    }
    // The scan goes down deep folders.
    let _ = rayon::ThreadPoolBuilder::new().stack_size(16 << 20).build_global();
    let after = |n: &str| args.iter().position(|a| a == n).and_then(|i| args.get(i + 1).cloned());
    language::set_current(after("--lang").and_then(|c| language::locate(&c)).unwrap_or_else(language::initial));

    // Without a window: only scans and writes a summary.
    if let Some(output) = after("--scan") {
        let start = std::time::Instant::now();
        let v = unwipe::catalog::analyze(&unwipe::known_folders::KnownFolders::this_pc(), &Default::default());
        let mut t = format!("{:.1}s\n", start.elapsed().as_secs_f32());
        for i in v {
            t += &format!("{:?} | {} | {} | {} | {:?} | {:?}\n", i.cat, i.name, unwipe::size_text(i.bytes), i.files, i.roots, i.warnings);
        }
        let _ = std::fs::write(output, t);
        return;
    }

    // Without a window: only scans the drives and writes what it found. Never deletes.
    if let Some(output) = after("--disk") {
        let start = std::time::Instant::now();
        let mem = unwipe::disk::memory::Memory::this_pc();
        let roots: Vec<std::path::PathBuf> = unwipe::disk::rules::disks().iter().map(|d| (&d.root).into()).collect();
        if let Some(mut r) = unwipe::disk::rules::analyze(&roots, true, mem.days, &Default::default()) {
            mem.apply(&mut r.items);
            let j = serde_json::json!({ "seconds": start.elapsed().as_secs_f32(), "denied": r.denied, "items": r.items });
            let _ = std::fs::write(output, serde_json::to_vec_pretty(&j).unwrap_or_default());
        }
        return;
    }

    let shots = after("--screenshots").map(|p| (p.into(), after("--screens")));
    let mut v = egui::ViewportBuilder::default().with_inner_size([1180.0, 780.0]).with_min_inner_size([980.0, 640.0]).with_icon(style::window_icon()).with_decorations(false).with_transparent(true);
    if shots.is_some() {
        v = v.with_active(false).with_position([-4000.0, 100.0]);
    }
    let op = eframe::NativeOptions { viewport: v, ..Default::default() };
    if let Err(e) = eframe::run_native("Unwipe", op, Box::new(move |cc| {
        frame::prepare(cc);
        Ok(Box::new(ui::App::new(&cc.egui_ctx, shots)))
    })) {
        let _ = std::fs::write(std::env::temp_dir().join("unwipe-error.txt"), e.to_string());
    }
}
