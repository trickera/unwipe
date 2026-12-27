//! The Windows look: wallpaper, colors, desktop icons, taskbar, Start and monitors.
//! Only touches the keys in this list, even if the backup carries others.
use crate::fail;
use crate::language::{t, tf};
use crate::known_folders::{KnownFolders, safe_relative};
use crate::system::{open_programs, command, now_seconds};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::Result;
use std::path::{Path, PathBuf};
use std::time::Duration;
use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree};
use windows::Win32::UI::Shell::{DESKTOP_WALLPAPER_POSITION, DesktopWallpaper, IDesktopWallpaper};
use windows::core::{HSTRING, PCWSTR, PWSTR};
use windows_sys::Win32::Graphics::Gdi::*;
use winreg::enums::*;
use winreg::{RegKey, RegValue};

pub const ID: &str = "look";
const FILE: &str = "look.json";

/// (key, only these values, with subkeys). An empty list means every value.
const KEYS: &[(&str, &[&str], bool)] = &[
    (r"Control Panel\Desktop", &["WallpaperStyle", "TileWallpaper", "FontSmoothing", "FontSmoothingType", "FontSmoothingGamma", "FontSmoothingOrientation", "UserPreferencesMask", "MenuShowDelay", "DragFullWindows", "Win8DpiScaling", "LogPixels"], false),
    (r"Control Panel\Desktop\WindowMetrics", &[], false),
    (r"Control Panel\Desktop\PerMonitorSettings", &[], true),
    (r"Control Panel\Colors", &[], false),
    (r"Control Panel\Cursors", &[], false),
    (r"Control Panel\Mouse", &[], false),
    (r"Software\Microsoft\Windows NT\CurrentVersion\Fonts", &[], false),
    (r"Software\Microsoft\Windows\DWM", &[], false),
    (r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize", &[], false),
    (r"Software\Microsoft\Windows\CurrentVersion\Explorer\Accent", &[], false),
    (r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced", &[], true),
    (r"Software\Microsoft\Windows\CurrentVersion\Explorer\HideDesktopIcons", &[], true),
    (r"Software\Microsoft\Windows\CurrentVersion\Explorer\StuckRects3", &[], false),
    (r"Software\Microsoft\Windows\CurrentVersion\Explorer\MMStuckRects3", &[], false),
    (r"Software\Microsoft\Windows\CurrentVersion\Explorer\Taskband", &[], false),
    (r"Software\Microsoft\Windows\CurrentVersion\Search", &["SearchboxTaskbarMode"], false),
    (r"Software\Microsoft\Windows\Shell\Bags\1\Desktop", &[], false),
    (r"Software\ExplorerPatcher", &[], true),
    (r"Software\StartIsBack", &[], true),
    (r"Software\OpenShell", &[], true),
];

/// Programs that change how Windows looks and need to start with it.
const SHELLS: &[&str] = &["smooth.exe", "windhawk.exe", "rainmeter.exe", "translucenttb.exe", "glazewm.exe", "komorebi.exe", "yasb.exe", "seelen-ui.exe", "lively.exe", "taskbarx.exe", "nexus.exe", "flow.launcher.exe"];
const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const PINS: &str = r"Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar";
const START_LAYOUT: &str = r"Packages\Microsoft.Windows.StartMenuExperienceHost_cw5n1h2txyewy\LocalState\start2.bin";

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct RegEntry {
    name: String,
    kind: u32,
    hex: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Key {
    pub path: String,
    pub values: Vec<RegEntry>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Monitor {
    /// `\\?\DISPLAY#AOC2201#5&9b...#{...}`
    pub id: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub hz: u32,
    pub rotation: u32,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Wallpaper {
    monitor: String,
    file: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Look {
    pub keys: Vec<Key>,
    pub monitors: Vec<Monitor>,
    pub wallpapers: Vec<Wallpaper>,
    pub fit: i32,
    /// (name, command with neutral folders)
    pub start_with_windows: Vec<(String, String)>,
}

fn kind_of(n: u32) -> Option<RegType> {
    [REG_NONE, REG_SZ, REG_EXPAND_SZ, REG_BINARY, REG_DWORD, REG_MULTI_SZ, REG_QWORD].into_iter().find(|t| t.clone() as u32 == n)
}

fn read_key(base: &RegKey, path: &str, only: &[&str], deep: bool, v: &mut Vec<Key>) {
    let Ok(k) = base.open_subkey(path) else { return };
    let values = k
        .enum_values()
        .flatten()
        .filter(|(n, _)| only.is_empty() || only.iter().any(|s| s.eq_ignore_ascii_case(n)))
        .map(|(name, x)| RegEntry { name, kind: x.vtype.clone() as u32, hex: x.bytes.iter().map(|b| format!("{b:02x}")).collect() })
        .collect();
    v.push(Key { path: path.into(), values });
    if deep {
        for s in k.enum_keys().flatten() {
            read_key(base, &format!("{path}\\{s}"), only, true, v);
        }
    }
}

pub fn read_registry(base: &RegKey) -> Vec<Key> {
    let mut v = vec![];
    for (c, only, deep) in KEYS {
        read_key(base, c, only, *deep, &mut v);
    }
    v
}

fn allowed(path: &str, value: &str) -> bool {
    let c = path.to_lowercase();
    KEYS.iter().any(|(k, only, deep)| {
        let k = k.to_lowercase();
        (c == k || *deep && c.starts_with(&format!("{k}\\"))) && (only.is_empty() || only.iter().any(|s| s.eq_ignore_ascii_case(value)))
    })
}

pub fn write_registry(base: &RegKey, keys: &[Key]) -> Vec<String> {
    let mut failures = vec![];
    for c in keys {
        for v in c.values.iter().filter(|v| allowed(&c.path, &v.name)) {
            let bytes: Option<Vec<u8>> = (0..v.hex.len() / 2).map(|i| u8::from_str_radix(v.hex.get(i * 2..i * 2 + 2)?, 16).ok()).collect();
            let done = bytes.zip(kind_of(v.kind)).is_some_and(|(b, t)| base.create_subkey(&c.path).and_then(|(k, _)| k.set_raw_value(&v.name, &RegValue { bytes: b.into(), vtype: t })).is_ok());
            if !done {
                failures.push(format!("{}: {}", c.path, v.name));
            }
        }
    }
    failures
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
fn narrow(v: &[u16]) -> String {
    String::from_utf16_lossy(&v[..v.iter().position(|c| *c == 0).unwrap_or(v.len())])
}

/// (`\\.\DISPLAY1`, what is plugged into it now)
fn screens() -> Vec<(String, Monitor, DEVMODEW)> {
    let mut v = vec![];
    unsafe {
        for n in 0.. {
            let mut d: DISPLAY_DEVICEW = std::mem::zeroed();
            d.cb = size_of::<DISPLAY_DEVICEW>() as u32;
            if EnumDisplayDevicesW(std::ptr::null(), n, &mut d, 0) == 0 {
                break;
            }
            if d.StateFlags & DISPLAY_DEVICE_ATTACHED_TO_DESKTOP == 0 {
                continue;
            }
            let name = narrow(&d.DeviceName);
            let w = wide(&name);
            let mut m: DEVMODEW = std::mem::zeroed();
            m.dmSize = size_of::<DEVMODEW>() as u16;
            let mut t: DISPLAY_DEVICEW = std::mem::zeroed();
            t.cb = size_of::<DISPLAY_DEVICEW>() as u32;
            // 1 = EDD_GET_DEVICE_INTERFACE_NAME: the physical id of the monitor.
            if EnumDisplaySettingsExW(w.as_ptr(), ENUM_CURRENT_SETTINGS, &mut m, 0) == 0 || EnumDisplayDevicesW(w.as_ptr(), 0, &mut t, 1) == 0 {
                continue;
            }
            let p = m.Anonymous1.Anonymous2;
            let q = Monitor { id: narrow(&t.DeviceID), x: p.dmPosition.x, y: p.dmPosition.y, width: m.dmPelsWidth, height: m.dmPelsHeight, hz: m.dmDisplayFrequency, rotation: p.dmDisplayOrientation };
            v.push((name, q, m));
        }
    }
    v
}

pub fn monitors() -> Vec<Monitor> {
    screens().into_iter().map(|t| t.1).collect()
}

/// Matches each saved monitor to a current one: first the same one on the same port, then the same model.
pub fn pair_up(saved: &[Monitor], now: &[Monitor]) -> Option<Vec<usize>> {
    let model = |s: &str| s.split('#').nth(1).unwrap_or(s).to_lowercase();
    let mut r: Vec<Option<usize>> = saved.iter().map(|s| now.iter().position(|a| a.id.eq_ignore_ascii_case(&s.id))).collect();
    for (i, s) in saved.iter().enumerate() {
        if r[i].is_none() {
            r[i] = (0..now.len()).find(|n| !r.contains(&Some(*n)) && model(&now[*n].id) == model(&s.id));
        }
    }
    r.into_iter().collect()
}

/// With `test`, only asks the driver whether it accepts, without changing anything.
pub fn arrange_monitors(saved: &[Monitor], dry_run: bool) -> std::result::Result<(), String> {
    let linked = screens();
    let now: Vec<Monitor> = linked.iter().map(|x| x.1.clone()).collect();
    let par = pair_up(saved, &now).filter(|p| p.len() == now.len()).ok_or(t("The connected monitors are not the same as in the backup, so I left their position alone."))?;
    let refusal = |s: &Monitor| tf("The {0}x{1} monitor at {2} Hz did not accept the saved configuration. Is the video driver installed?", &[&s.width, &s.height, &s.hz]);
    let modes: Vec<(Vec<u16>, DEVMODEW)> = saved
        .iter()
        .zip(&par)
        .map(|(s, &n)| {
            let mut m = linked[n].2;
            (m.dmPelsWidth, m.dmPelsHeight, m.dmDisplayFrequency) = (s.width, s.height, s.hz);
            m.Anonymous1.Anonymous2.dmPosition.x = s.x;
            m.Anonymous1.Anonymous2.dmPosition.y = s.y;
            m.Anonymous1.Anonymous2.dmDisplayOrientation = s.rotation;
            m.dmFields = DM_POSITION | DM_PELSWIDTH | DM_PELSHEIGHT | DM_DISPLAYFREQUENCY | DM_DISPLAYORIENTATION;
            (wide(&linked[n].0), m)
        })
        .collect();
    unsafe {
        for (s, (n, m)) in saved.iter().zip(&modes) {
            if ChangeDisplaySettingsExW(n.as_ptr(), m, std::ptr::null_mut(), CDS_TEST, std::ptr::null()) != DISP_CHANGE_SUCCESSFUL {
                return Err(refusal(s));
            }
        }
        if dry_run || saved.iter().zip(&par).all(|(s, &n)| Monitor { id: String::new(), ..s.clone() } == Monitor { id: String::new(), ..now[n].clone() }) {
            return Ok(());
        }
        for (s, (n, m)) in saved.iter().zip(&modes) {
            let main_button = if (s.x, s.y) == (0, 0) { CDS_SET_PRIMARY } else { 0 };
            if ChangeDisplaySettingsExW(n.as_ptr(), m, std::ptr::null_mut(), CDS_UPDATEREGISTRY | CDS_NORESET | main_button, std::ptr::null()) != DISP_CHANGE_SUCCESSFUL {
                return Err(refusal(s));
            }
        }
        ChangeDisplaySettingsExW(std::ptr::null(), std::ptr::null(), std::ptr::null_mut(), 0, std::ptr::null());
    }
    Ok(())
}

fn wallpaper_api() -> windows::core::Result<IDesktopWallpaper> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        CoCreateInstance(&DesktopWallpaper, None, CLSCTX_ALL)
    }
}

unsafe fn text(p: PWSTR) -> String {
    unsafe {
        let s = p.to_string().unwrap_or_default();
        CoTaskMemFree(Some(p.0 as _));
        s
    }
}

fn save_wallpapers(folder: &Path, l: &KnownFolders, a: &mut Look) -> windows::core::Result<()> {
    let w = wallpaper_api()?;
    unsafe {
        a.fit = w.GetPosition()?.0;
        for n in 0..w.GetMonitorDevicePathCount()? {
            let id = text(w.GetMonitorDevicePathAt(n)?);
            let Ok(p) = w.GetWallpaper(&HSTRING::from(&id)) else { continue };
            let origin = PathBuf::from(text(p));
            let origin = if origin.is_file() { origin } else { l.folder("ROAMING").join(r"Microsoft\Windows\Themes\TranscodedWallpaper") };
            let ext = origin.extension().map_or("jpg".into(), |e| e.to_string_lossy().to_lowercase());
            let file = format!("wallpaper-{}.{ext}", n + 1);
            if origin.is_file() && fs::copy(&origin, folder.join(&file)).is_ok() {
                a.wallpapers.push(Wallpaper { monitor: id, file });
            }
        }
    }
    Ok(())
}

fn apply_wallpapers(folder: &Path, a: &Look) -> windows::core::Result<()> {
    let w = wallpaper_api()?;
    unsafe {
        let now: Vec<Monitor> = (0..w.GetMonitorDevicePathCount()?).filter_map(|n| Some(only_id(text(w.GetMonitorDevicePathAt(n).ok()?)))).collect();
        let saved: Vec<Monitor> = a.wallpapers.iter().map(|p| only_id(p.monitor.clone())).collect();
        let par = pair_up(&saved, &now);
        w.SetPosition(DESKTOP_WALLPAPER_POSITION(a.fit))?;
        for (n, p) in a.wallpapers.iter().enumerate() {
            // The name comes from the backup: only a file inside the folder itself is valid.
            let Some(r) = safe_relative(Path::new(&p.file)) else { continue };
            let filename = HSTRING::from(folder.join(r).as_os_str());
            match &par {
                Some(v) => w.SetWallpaper(&HSTRING::from(&now[v[n]].id), &filename)?,
                None => return w.SetWallpaper(PCWSTR::null(), &filename),
            }
        }
    }
    Ok(())
}

fn only_id(id: String) -> Monitor {
    Monitor { id, x: 0, y: 0, width: 0, height: 0, hz: 0, rotation: 0 }
}

fn copy_folder(from: &Path, to: &Path) -> Result<()> {
    fs::create_dir_all(to)?;
    for e in fs::read_dir(from)?.flatten().filter(|e| e.path().is_file()) {
        fs::copy(e.path(), to.join(e.file_name()))?;
    }
    Ok(())
}

/// Replaces the start of the path inside a command that may have quotes and options.
fn replace_prefix(s: &str, from: &str, to: &str) -> String {
    match s.to_lowercase().find(&from.to_lowercase()) {
        Some(i) if !from.is_empty() && s.is_char_boundary(i) && s.is_char_boundary(i + from.len()) => format!("{}{to}{}", &s[..i], &s[i + from.len()..]),
        _ => s.into(),
    }
}

/// Programs that start with Windows and live in an ordinary folder of the user, outside AppData. No installer brings them back.
pub fn portable(l: &KnownFolders) -> Vec<PathBuf> {
    let Ok(k) = RegKey::predef(HKEY_CURRENT_USER).open_subkey(RUN) else { return vec![] };
    let home = l.folder("HOME");
    let mut v: Vec<PathBuf> = k
        .enum_values()
        .flatten()
        .filter_map(|(n, _)| k.get_value::<String, _>(&n).ok())
        .filter_map(|c| Some(PathBuf::from(c.get(..c.to_lowercase().find(".exe")? + 4)?.trim_start_matches('"'))))
        .filter(|p| p.starts_with(&home) && !p.starts_with(home.join("AppData")) && p.is_file())
        .collect();
    v.sort();
    v.dedup();
    v
}

fn start_along(l: &KnownFolders) -> Vec<(String, String)> {
    let Ok(k) = RegKey::predef(HKEY_CURRENT_USER).open_subkey(RUN) else { return vec![] };
    let home = l.folder("HOME").display().to_string();
    k.enum_values()
        .flatten()
        .filter_map(|(n, _)| Some((n.clone(), k.get_value::<String, _>(&n).ok()?)))
        .filter(|(_, c)| SHELLS.iter().any(|s| c.to_lowercase().contains(&format!("\\{s}"))))
        .map(|(n, c)| (n, replace_prefix(&c, &home, "{HOME}")))
        .collect()
}

/// Executable of a shell that starts with Windows, to take along when it is portable.
pub fn executable(l: &KnownFolders, exe: &str) -> Option<PathBuf> {
    let (_, c) = start_along(l).into_iter().find(|(_, c)| c.to_lowercase().contains(&format!("\\{exe}")))?;
    let c = c.replace("{HOME}", &l.folder("HOME").display().to_string());
    let i = c.to_lowercase().find(".exe")? + 4;
    let p = PathBuf::from(c.get(..i)?.trim_start_matches('"'));
    p.is_file().then_some(p)
}

/// Only reads Windows and writes to the given folder.
pub fn capture(folder: &Path, l: &KnownFolders) -> Result<Vec<String>> {
    fs::create_dir_all(folder)?;
    let mut failures = vec![];
    let mut a = Look { keys: read_registry(&RegKey::predef(HKEY_CURRENT_USER)), monitors: monitors(), start_with_windows: start_along(l), ..Default::default() };
    if save_wallpapers(folder, l, &mut a).is_err() || a.wallpapers.is_empty() {
        failures.push(t("could not copy the wallpaper").into());
    }
    let pins = l.folder("ROAMING").join(PINS);
    if pins.is_dir() && copy_folder(&pins, &folder.join("taskbar")).is_err() {
        failures.push(t("could not copy all the taskbar icons").into());
    }
    let start = l.folder("LOCAL").join(START_LAYOUT);
    if start.is_file() && fs::copy(start, folder.join("start2.bin")).is_err() {
        failures.push(t("could not copy the Start menu").into());
    }
    fs::write(folder.join(FILE), serde_json::to_vec_pretty(&a)?)?;
    Ok(failures)
}

pub fn load(folder: &Path) -> Result<Look> {
    serde_json::from_slice(&fs::read(folder.join(FILE))?).map_err(|_| fail("the look file is damaged"))
}

fn kill_programs(exe: &str) {
    let _ = command("taskkill").args(["/f", "/im", exe]).output();
}

/// Reapplies the look to this Windows account. First saves how it is now, and returns that folder so it can be undone.
pub fn apply(folder: &Path, l: &KnownFolders) -> Result<(PathBuf, Vec<String>)> {
    apply_from(folder, l, false)
}

/// Goes back to what `apply` saved, also removing the values that only came to exist afterwards.
pub fn undo(folder: &Path, l: &KnownFolders) -> Result<Vec<String>> {
    apply_from(folder, l, true).map(|x| x.1)
}

fn remove_leftovers(base: &RegKey, saved_keys: &[Key]) {
    for c in read_registry(base) {
        let old = saved_keys.iter().find(|s| s.path == c.path);
        let Ok(k) = base.open_subkey_with_flags(&c.path, KEY_READ | KEY_WRITE) else { continue };
        for v in c.values.iter().filter(|v| old.is_none_or(|s| s.values.iter().all(|x| x.name != v.name))) {
            let _ = k.delete_value(&v.name);
        }
    }
}

fn apply_from(folder: &Path, l: &KnownFolders, exact: bool) -> Result<(PathBuf, Vec<String>)> {
    let a = load(folder)?;
    let before = l.folder("DOCUMENTS").join("Unwipe").join(format!("look-before-{}", now_seconds()));
    capture(&before, l)?;
    let mut notes = vec![];

    // Explorer rewrites icons and taskbar when it closes, so everything goes in while it is stopped.
    let me = RegKey::predef(HKEY_CURRENT_USER);
    let mut failures = vec![];
    for _ in 0..3 {
        kill_programs("explorer.exe");
        kill_programs("StartMenuExperienceHost.exe");
        std::thread::sleep(Duration::from_millis(400));
        failures = write_registry(&me, &a.keys);
        if exact {
            remove_leftovers(&me, &a.keys);
        }
        let bar = folder.join("taskbar");
        if bar.is_dir() {
            let _ = copy_folder(&bar, &l.folder("ROAMING").join(PINS));
        }
        let (from, to) = (folder.join("start2.bin"), l.folder("LOCAL").join(START_LAYOUT));
        if from.is_file() && to.parent().is_some_and(|p| p.is_dir()) {
            let _ = fs::copy(from, to);
        }
        // Windows sometimes restarts Explorer by itself halfway through.
        if !open_programs().contains("explorer.exe") {
            break;
        }
    }
    if let Ok((k, _)) = me.create_subkey(RUN) {
        for (n, c) in &a.start_with_windows {
            let c = c.replace("{HOME}", &l.folder("HOME").display().to_string());
            if SHELLS.iter().any(|s| c.to_lowercase().contains(&format!("\\{s}"))) {
                let _ = k.set_value(n, &c);
            }
        }
    }
    if !open_programs().contains("explorer.exe") {
        std::process::Command::new("explorer.exe").spawn()?;
    }
    std::thread::sleep(Duration::from_secs(3));
    if !failures.is_empty() {
        notes.push(tf("{0} look settings were not applied.", &[&failures.len()]));
    }
    if !a.monitors.is_empty() {
        notes.extend(arrange_monitors(&a.monitors, false).err());
    }
    if !a.wallpapers.is_empty() && apply_wallpapers(folder, &a).is_err() {
        notes.push(t("I could not change the wallpaper. The image is in the restored folder.").into());
    }
    notes.push(t("Sign out and back in to complete the look. Taskbar icons only open once the programs are installed.").into());
    Ok((before, notes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_round_trips_and_ignores_foreign_keys() {
        let me = RegKey::predef(HKEY_CURRENT_USER);
        let root = format!(r"Software\Unwipe-test-{}", std::process::id());
        let (base, _) = me.create_subkey(&root).unwrap();
        // Reads the real look and writes it to a disposable key.
        let real = read_registry(&me);
        assert!(real.len() > 5);
        let mut with_intruder = real.clone();
        with_intruder.push(Key { path: RUN.into(), values: vec![RegEntry { name: "x".into(), kind: 1, hex: "6100".into() }] });
        let failures = write_registry(&base, &with_intruder);
        let reread = read_registry(&base);
        base.create_subkey(r"Control Panel\Colors").unwrap().0.set_value("Leftover", &"1").unwrap();
        remove_leftovers(&base, &real);
        let leftover = base.open_subkey(r"Control Panel\Colors").unwrap().get_raw_value("Leftover").is_ok();
        let cleans = read_registry(&base) == reread;
        let intruder = base.open_subkey(RUN).is_ok();
        me.delete_subkey_all(&root).unwrap();
        assert!(failures.is_empty(), "{failures:?}");
        assert!(!intruder && !leftover && cleans);
        let full_ones = |v: &[Key]| {
            let mut v: Vec<Key> = v.iter().filter(|c| !c.values.is_empty()).cloned().collect();
            v.iter_mut().for_each(|c| c.values.sort_by(|a, b| a.name.cmp(&b.name)));
            v.sort_by(|a, b| a.path.cmp(&b.path));
            v
        };
        assert_eq!(full_ones(&reread), full_ones(&real));
    }

    #[test]
    fn equal_monitors_match_by_port_and_then_by_model() {
        let m = |s: &str| only_id(s.into());
        let saved = [m("x#AOC1#p1#g"), m("x#AOC1#p2#g"), m("x#DEL#p3#g")];
        assert_eq!(pair_up(&saved, &[m("x#DEL#p9#g"), m("x#AOC1#p2#g"), m("x#AOC1#p7#g")]), Some(vec![2, 1, 0]));
        assert_eq!(pair_up(&saved, &[m("x#DEL#p3#g"), m("x#AOC1#p1#g")]), None);
    }

    #[test]
    fn captures_this_windows_and_the_driver_accepts_it_back() {
        let t = tempfile::tempdir().unwrap();
        capture(t.path(), &KnownFolders::this_pc()).unwrap();
        let a = load(t.path()).unwrap();
        if !a.monitors.is_empty() {
            arrange_monitors(&a.monitors, true).unwrap();
        }
        println!("{} keys, monitors {:?}, wallpapers {:?}, starts along {:?}", a.keys.len(), a.monitors, a.wallpapers, a.start_with_windows);
        for e in fs::read_dir(t.path()).unwrap().flatten() {
            println!("{:?}", e.file_name());
        }
    }
}
