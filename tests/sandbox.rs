//! Really changes Windows, so it only runs inside Windows Sandbox.
use std::fs;
use std::path::Path;
use unwipe::known_folders::KnownFolders;
use unwipe::{cleanup, drivers, lists, look, power, startup, system};
use winreg::RegKey;
use winreg::enums::*;

const THEME: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";
const TASKBAR: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced";

fn read(k: &str, n: &str) -> Option<u32> {
    RegKey::predef(HKEY_CURRENT_USER).open_subkey(k).ok()?.get_value(n).ok()
}

/// A single color BMP, to know which wallpaper stayed.
fn bmp(p: &Path, c: [u8; 3]) {
    let (l, a) = (64u32, 64u32);
    let mut b = b"BM".to_vec();
    b.extend((54 + l * a * 3).to_le_bytes());
    b.extend([0; 4]);
    b.extend(54u32.to_le_bytes());
    b.extend(40u32.to_le_bytes());
    b.extend(l.to_le_bytes());
    b.extend(a.to_le_bytes());
    b.extend([1, 0, 24, 0]);
    b.extend([0; 24]);
    b.extend(c.repeat((l * a) as usize));
    fs::write(p, b).unwrap();
}

/// Explorer switches the wallpaper a few moments after the request.
fn wait_for_wallpaper(p: &Path, l: &KnownFolders, right_one: &[u8]) -> bool {
    (0..20).any(|_| {
        std::thread::sleep(std::time::Duration::from_millis(500));
        let _ = fs::remove_dir_all(p);
        look::capture(p, l).unwrap();
        wallpaper(p) == right_one
    })
}

fn wallpaper(p: &Path) -> Vec<u8> {
    let f = fs::read_dir(p).unwrap().flatten().find(|e| e.file_name().to_string_lossy().starts_with("wallpaper-")).unwrap();
    fs::read(f.path()).unwrap()
}

#[test]
#[ignore]
fn look_comes_back_and_can_be_undone() {
    if std::env::var("USERNAME").unwrap() != "WDAGUtilityAccount" {
        panic!("only in Windows Sandbox");
    }
    let l = KnownFolders::this_pc();
    let base = std::env::temp_dir().join("unwipe-look");
    let (a, b) = (base.join("a"), base.join("b"));
    println!("capture: {:?}", look::capture(&a, &l).unwrap());

    // A different look, built on top of the capture: dark, taskbar on the left, red wallpaper.
    fs::create_dir_all(&b).unwrap();
    let mut j: serde_json::Value = serde_json::from_slice(&fs::read(a.join("look.json")).unwrap()).unwrap();
    let zero = |n: &str| serde_json::json!({ "name": n, "kind": 4, "hex": "00000000" });
    j["keys"] = serde_json::json!([{ "path": THEME, "values": [zero("AppsUseLightTheme"), zero("SystemUsesLightTheme")] }, { "path": TASKBAR, "values": [zero("TaskbarAl"), zero("HideFileExt")] }]);
    j["wallpapers"] = serde_json::json!([{ "monitor": "none", "file": "wallpaper-1.bmp" }]);
    bmp(&b.join("wallpaper-1.bmp"), [0, 0, 200]);
    fs::write(b.join("look.json"), j.to_string()).unwrap();

    let before = (read(THEME, "AppsUseLightTheme"), read(TASKBAR, "TaskbarAl"), read(TASKBAR, "HideFileExt"), wallpaper(&a));
    let (kept_dir, notes) = look::apply(&b, &l).unwrap();
    println!("applied, notes {notes:?}");
    assert_eq!((read(THEME, "AppsUseLightTheme"), read(TASKBAR, "TaskbarAl"), read(TASKBAR, "HideFileExt")), (Some(0), Some(0), Some(0)));
    assert!(system::open_programs().contains("explorer.exe"));
    assert!(wait_for_wallpaper(&base.join("c"), &l, &wallpaper(&b)), "the wallpaper was not applied");

    println!("undone, notes {:?}", look::undo(&kept_dir, &l).unwrap());
    assert_eq!((read(THEME, "AppsUseLightTheme"), read(TASKBAR, "TaskbarAl"), read(TASKBAR, "HideFileExt")), (before.0, before.1, before.2));
    assert!(wait_for_wallpaper(&base.join("d"), &l, &before.3), "the previous wallpaper did not come back");
    assert!(system::open_programs().contains("explorer.exe"));
}

#[test]
#[ignore]
fn settings_only_add() {
    assert_eq!(std::env::var("USERNAME").unwrap(), "WDAGUtilityAccount");
    let l = KnownFolders::this_pc();
    let p = std::env::temp_dir().join("unwipe-settings");
    println!("generate: {:?}", lists::generate("windows", &p, &l).unwrap());
    let mut j: serde_json::Value = serde_json::from_slice(&fs::read(p.join("settings.json")).unwrap()).unwrap();
    // As if the backup came from someone else on another PC.
    j["home"] = r"C:\Users\other".into();
    j["account"] = r"OLD\other".into();
    j["sid"] = "S-1-5-21-1-2-3-1001".into();
    j["environment"] = serde_json::json!([["Path", true, r"{HOME}\tools"], ["UNWIPE_TEST", false, "hi"], ["TEMP", true, "must not change"]]);
    j["startup"] = serde_json::json!([["Pad", r"C:\Windows\explorer.exe /x"], ["Missing", r"{HOME}\nothing.exe"]]);
    fs::write(p.join("settings.json"), j.to_string()).unwrap();
    fs::create_dir_all(p.join("tasks")).unwrap();
    fs::write(p.join(r"tasks\Unwipe test.xml"), r#"<?xml version="1.0" encoding="UTF-16"?><Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task"><Triggers><LogonTrigger><UserId>OLD\other</UserId></LogonTrigger></Triggers><Principals><Principal id="Author"><UserId>S-1-5-21-1-2-3-1001</UserId><LogonType>InteractiveToken</LogonType></Principal></Principals><Settings/><Actions Context="Author"><Exec><Command>C:\Users\other\x.exe</Command></Exec></Actions></Task>"#).unwrap();
    let k = RegKey::predef(HKEY_CURRENT_USER).open_subkey("Environment").unwrap();
    let temp: String = k.get_value("TEMP").unwrap();
    for _ in 0..2 {
        println!("{:#?}", lists::apply_settings(&p, &l).unwrap());
    }
    let home = l.folder("HOME").display().to_string();
    let path: String = k.get_value("Path").unwrap();
    assert_eq!(path.matches(&format!(r"{home}\tools")).count(), 1, "{path}");
    assert_eq!(k.get_value::<String, _>("UNWIPE_TEST").unwrap(), "hi");
    assert_eq!(k.get_value::<String, _>("TEMP").unwrap(), temp);
    let run: String = RegKey::predef(HKEY_CURRENT_USER).open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Run").unwrap().get_value("Pad").unwrap();
    assert!(run.ends_with("/x"));
    let s = std::process::Command::new("schtasks").args(["/query", "/tn", "Unwipe test", "/xml"]).output().unwrap();
    let s = String::from_utf8_lossy(&s.stdout).into_owned();
    assert!(s.contains(&format!(r"{home}\x.exe")), "{s}");
}

#[test]
#[ignore]
fn machine_cleanup_goes_and_comes_back() {
    assert_eq!(std::env::var("USERNAME").unwrap(), "WDAGUtilityAccount");
    let r = cleanup::Registry::from_windows();
    let all_items: Vec<&str> = cleanup::SETTINGS.iter().map(|a| a.id).collect();
    let before: Vec<bool> = cleanup::SETTINGS.iter().map(|a| a.is_on(&r)).collect();
    // The real executable, because it is the one Windows reopens as administrator.
    let exe = std::env::var("UNWIPE_EXE").unwrap();
    for (mode, links_to) in [("on", true), ("undo", false)] {
        let s = std::process::Command::new(&exe).args(["--elevated", mode, &all_items.join(",")]).status().unwrap();
        println!("{mode}: {s}");
        assert!(s.success());
        for (a, era) in cleanup::SETTINGS.iter().zip(&before).filter(|x| x.0.admin()) {
            // The mixed ones also have account values, which the administrator side does not touch.
            if a.id != "telemetry" {
                assert_eq!(a.is_on(&r), if links_to { true } else { *era }, "{} {mode}", a.id);
            }
        }
    }
    println!("listed apps in the Sandbox: {:?}", cleanup::installed_apps());
}

#[test]
#[ignore]
fn power_goes_and_comes_back() {
    assert_eq!(std::env::var("USERNAME").unwrap(), "WDAGUtilityAccount");
    let before = power::active().unwrap();
    // Hidden: choosing makes a copy.
    let hidden = power::plans().into_iter().find(|p| p.id == before).map(|p| power::Plan { hidden: true, ..p }).unwrap();
    power::choose(&hidden).unwrap();
    assert!(power::active().unwrap() != before);
    // Deleted by some other tool: it still shows up, and choosing brings it back.
    let fast = |p: &&power::Plan| ["High performance", "Ultimate Performance"].contains(&p.name.as_str());
    for p in power::plans().iter().filter(fast) {
        let s = std::process::Command::new("powercfg").args(["/delete", &guid(p.id.0)]).status().unwrap();
        assert!(s.success());
    }
    let gone = power::plans();
    println!("{gone:?}");
    assert!(gone.iter().any(|p| p.hidden));
    for p in gone.iter().filter(fast) {
        power::choose(p).unwrap();
        assert_eq!(power::active(), Some(p.id), "{}", p.name);
    }
    let old = power::plans().into_iter().find(|p| p.id == before).unwrap();
    power::choose(&old).unwrap();
    assert_eq!(power::active(), Some(before));
    for s in power::SETTINGS {
        let was = s.is_on();
        s.change(true).unwrap();
        s.change(true).unwrap();
        assert!(s.is_on() == Some(true) && s.reversible(), "{}", s.id);
        s.change(false).unwrap();
        println!("{} {was:?}", s.id);
        assert!(s.is_on() == was && !s.reversible(), "{}", s.id);
    }
}

#[test]
#[ignore]
fn startup_of_the_whole_pc_needs_only_the_id() {
    assert_eq!(std::env::var("USERNAME").unwrap(), "WDAGUtilityAccount");
    let run = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run";
    let s = std::process::Command::new("reg").args(["add", &format!(r"HKLM\{run}"), "/v", "Test & co", "/d", "none.exe", "/f"]).status().unwrap();
    assert!(s.success());
    let find = || startup::entries().into_iter().find(|e| e.name == "Test & co").unwrap();
    assert!(find().machine && !find().off && startup::needs_admin(&[&find().id]));
    for (mode, off) in [("on", true), ("undo", false)] {
        let s = std::process::Command::new(std::env::var("UNWIPE_EXE").unwrap()).args(["--elevated", mode, &find().id]).status().unwrap();
        assert!(s.success());
        assert_eq!(find().off, off);
    }
}

fn guid(n: u128) -> String {
    let h = format!("{n:032x}");
    [&h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..]].join("-")
}

/// Fake devices with the ids of real hardware make Windows Update offer real drivers.
#[test]
#[ignore]
fn windows_update_drivers_are_found_and_installed() {
    assert_eq!(std::env::var("USERNAME").unwrap(), "WDAGUtilityAccount");
    let run = |program: &str, args: &[&str]| {
        let o = std::process::Command::new(program).args(args).output().unwrap();
        String::from_utf8_lossy(&o.stdout).into_owned()
    };
    // The Sandbox comes with Windows Update switched off by policy.
    run("reg", &["delete", r"HKLM\SOFTWARE\Policies\Microsoft\Windows\WindowsUpdate", "/f"]);
    run("powershell", &["-NoProfile", "-Command", "Restart-Service wuauserv -Force"]);
    println!("{}", run("powershell", &["-NoProfile", "-Command", include_str!("fake_devices.ps1")]));

    let found = drivers::search().unwrap();
    println!("{found:#?}");
    assert!(!found.failures.iter().any(|f| f == "Windows Update"));
    let wanted: Vec<_> = found.updates.iter().filter(|u| ["pci\\ven_8086&dev_7ae8", "usb\\vid_0bda&pid_8153"].contains(&u.hardware.to_lowercase().as_str())).collect();
    assert_eq!(wanted.len(), 2);

    let app = |ids: &str| std::process::Command::new(std::env::var("UNWIPE_EXE").unwrap()).args(["--elevated-drivers", "install", ids]).status().unwrap().code().unwrap();
    assert_eq!(app("1'; calc; '"), 2);
    assert_eq!(app("00000000-0000-0000-0000-000000000000"), 4);
    let before = run("pnputil", &["/enum-drivers"]).matches(".inf").count();
    let code = app(&wanted.iter().map(|u| u.id.as_str()).collect::<Vec<_>>().join(","));
    let after = run("pnputil", &["/enum-drivers"]).matches(".inf").count();
    println!("exit code {code}, driver files {before} -> {after}");
    assert!([0, 10].contains(&code) && after > before);
    let again = drivers::search().unwrap();
    assert!(!again.updates.iter().any(|u| wanted.iter().any(|w| w.id == u.id)), "an installed driver is no longer offered");
}
