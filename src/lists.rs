//! Items that are not folders: lists and settings written at backup time, and how they come back.
use crate::language::{t, tf};
use crate::known_folders::KnownFolders;
use crate::system::command;
use crate::{look, fail, system};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::Result;
use std::path::{Path, PathBuf};
use winreg::RegKey;
use winreg::enums::*;

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const NO_WINGET: &str = "no-winget.json";
/// Shows up when the install terminal reaches the end, with `ok`, or `none` if there is no winget.
const INSTALLED: &str = "installed.txt";
const STARTUP: &str = r"Microsoft\Windows\Start Menu\Programs\Startup";

#[derive(Serialize, Deserialize, Default, Debug)]
pub struct Settings {
    home: String,
    /// `PC\ana` and her SID, so the scheduled tasks point to the new account.
    account: String,
    sid: String,
    /// (name, expands `%VAR%`, value)
    environment: Vec<(String, bool, String)>,
    startup: Vec<(String, String)>,
    /// WSL disks that live outside the Windows drive: (name, file).
    #[serde(default)]
    wsl: Vec<(String, PathBuf)>,
}

/// A program winget cannot export.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ManualProgram {
    pub name: String,
    /// Winget id, for the known ones.
    pub id: Option<String>,
    pub site: Option<String>,
}

/// Installed from elsewhere, these are not linked to winget, but it does have them. The longest matching prefix wins.
const KNOWN: &[(&str, &str)] = &[
    ("Brave", "Brave.Brave"),
    ("Cursor", "Anysphere.Cursor"),
    ("Discord", "Discord.Discord"),
    ("Discord Canary", "Discord.Discord.Canary"),
    ("Epic Games Launcher", "EpicGames.EpicGamesLauncher"),
    ("Google Chrome", "Google.Chrome"),
    ("LM Studio", "ElementLabs.LMStudio"),
    ("Malwarebytes", "Malwarebytes.Malwarebytes"),
    ("Microsoft Visual Studio Code", "Microsoft.VisualStudioCode"),
    ("Mozilla Firefox", "Mozilla.Firefox"),
    ("MSI Afterburner", "Guru3D.Afterburner"),
    ("Notepad++", "Notepad++.Notepad++"),
    ("OBS Studio", "OBSProject.OBSStudio"),
    ("Obsidian", "Obsidian.Obsidian"),
    ("Ollama", "Ollama.Ollama"),
    ("Opera Stable", "Opera.Opera"),
    ("PowerToys", "Microsoft.PowerToys"),
    ("qBittorrent", "qBittorrent.qBittorrent"),
    ("Rainmeter", "Rainmeter.Rainmeter"),
    ("Spotify", "Spotify.Spotify"),
    ("Steam", "Valve.Steam"),
    ("Stremio", "Stremio.Stremio"),
    ("Telegram Desktop", "Telegram.TelegramDesktop"),
    ("Vivaldi", "Vivaldi.Vivaldi"),
    ("VLC media player", "VideoLAN.VLC"),
    ("Windhawk", "RamenSoftware.Windhawk"),
    ("Zoom Workplace", "Zoom.Zoom"),
];

/// Pieces that come with another program or with the driver.
const PIECES: &[&str] = &["Maintenance Service", "Windows SDK", "vs_", "Microsoft .NET", "Redistributable", "Intel(R)", "WebView2", "Microsoft Edge", "Microsoft GameInput"];

/// The name without the version: `Stremio version 5.0.24` and `NVIDIA app 11.0` become `stremio` and `nvidia app`.
fn without_version(name: &str) -> String {
    let v: Vec<&str> = name.split_whitespace().collect();
    let end = v.iter().enumerate().skip(1).find(|(_, p)| p.starts_with('(') || p.eq_ignore_ascii_case("version") || (p.contains('.') && p.starts_with(|c: char| c.is_ascii_digit()))).map_or(v.len(), |x| x.0);
    v[..end].join(" ").to_lowercase()
}

fn known_id(name: &str) -> Option<String> {
    let n = without_version(name);
    KNOWN.iter().find(|c| n == c.0.to_lowercase()).map(|c| c.1.to_owned())
}

/// Name and site of each program in the "Installed apps" list, without pieces or Steam games.
fn installed() -> Vec<(String, Option<String>)> {
    const D: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall";
    let mut v = vec![];
    for (root, seen) in [(HKEY_LOCAL_MACHINE, KEY_WOW64_64KEY), (HKEY_LOCAL_MACHINE, KEY_WOW64_32KEY), (HKEY_CURRENT_USER, 0)] {
        let Ok(k) = RegKey::predef(root).open_subkey_with_flags(D, KEY_READ | seen) else { continue };
        for s in k.enum_keys().flatten().filter_map(|n| k.open_subkey_with_flags(n, KEY_READ | seen).ok()) {
            let text = |n: &str| s.get_value::<String, _>(n).ok().map(|x| x.trim().to_owned()).filter(|x| !x.is_empty());
            let Some(name) = text("DisplayName") else { continue };
            if s.get_value::<u32, _>("SystemComponent").is_ok_and(|x| x == 1) || text("ParentKeyName").is_some() || text("UninstallString").is_some_and(|u| u.contains("steam://")) || PIECES.iter().any(|p| name.contains(p)) {
                continue;
            }
            v.push((name, text("URLInfoAbout").filter(|u| u.starts_with("https://") || u.starts_with("http://"))));
        }
    }
    v.sort();
    v.dedup_by(|a, b| a.0 == b.0);
    v
}

/// Winget reports, in any language, `...: Program name` for each one it could not export.
fn manual(output: Option<&str>, installed: &[(String, Option<String>)]) -> Vec<ManualProgram> {
    installed
        .iter()
        .filter(|(n, _)| output.is_none_or(|s| s.lines().any(|l| l.trim().strip_suffix(n.as_str()).is_some_and(|r| r.trim_end().ends_with([':', '：'])))))
        .map(|(n, s)| ManualProgram { name: n.clone(), id: known_id(n), site: s.clone() })
        .collect()
}

pub(crate) fn ps(script: &str) -> std::result::Result<String, String> {
    let s = command("powershell").args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", &format!("[Console]::OutputEncoding=[Text.Encoding]::UTF8; {script}")]).output().map_err(|e| e.to_string())?;
    if s.status.success() { Ok(String::from_utf8_lossy(&s.stdout).trim().to_owned()) } else { Err(String::from_utf8_lossy(&s.stderr).trim().to_owned()) }
}

pub(crate) fn quoted(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

fn account() -> (String, String) {
    let s = ps("$i=[Security.Principal.WindowsIdentity]::GetCurrent(); $i.Name; $i.User.Value").unwrap_or_default();
    let mut l = s.lines().map(|x| x.trim().to_owned());
    (l.next().unwrap_or_default(), l.next().unwrap_or_default())
}

/// Replaces every occurrence, ignoring case.
fn replace_text(s: &str, from: &str, to: &str) -> String {
    if from.is_empty() {
        return s.into();
    }
    let (mut r, mut i) = (String::new(), 0);
    while i < s.len() {
        if s.get(i..i + from.len()).is_some_and(|x| x.eq_ignore_ascii_case(from)) {
            r += to;
            i += from.len();
        } else {
            let c = s[i..].chars().next().unwrap();
            r.push(c);
            i += c.len_utf8();
        }
    }
    r
}

/// Writes the item's files into the folder and returns what could not be generated.
pub fn generate(id: &str, folder: &Path, l: &KnownFolders) -> Result<Vec<String>> {
    fs::create_dir_all(folder)?;
    let p = |a: &str| folder.join(a).to_string_lossy().into_owned();
    let mut failures = vec![];
    let mut was_missing = |ok: bool, n: &str| {
        if !ok {
            failures.push(tf("could not generate: {0}", &[&n]));
        }
    };
    match id {
        look::ID => return look::capture(folder, l),
        "programs" => {
            // Winget returns an error when some program has no source, even though it wrote the list.
            let output = system::winget().args(["export", "-o", &p("winget.json"), "--include-versions", "--accept-source-agreements", "--disable-interactivity"]).output();
            let has = folder.join("winget.json").is_file();
            was_missing(has, "winget");
            let output = output.ok().filter(|_| has).map(|s| String::from_utf8_lossy(&s.stdout).into_owned());
            fs::write(folder.join(NO_WINGET), serde_json::to_vec_pretty(&manual(output.as_deref(), &installed()))?)?;
            let keys = r"@('HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\*','HKLM:\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\*','HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\*')";
            let csv = ps(&format!("Get-ItemProperty {keys} -ea 0 | ? DisplayName | Sort-Object DisplayName -Unique | Select-Object DisplayName,DisplayVersion,Publisher,URLInfoAbout | ConvertTo-Csv -NoTypeInformation"));
            was_missing(csv.is_ok_and(|s| fs::write(folder.join("all-programs.csv"), format!("\u{feff}{s}")).is_ok()), "all-programs.csv");
            for (has, args, filename) in [
                (l.folder("HOME").join(".vscode").exists(), &["/c", "code", "--list-extensions", "--show-versions"][..], "vscode-extensions.txt"),
                (l.folder("ROAMING").join("npm").exists(), &["/c", "npm", "ls", "-g", "--depth=0", "--json"][..], "npm-global.json"),
            ] {
                if has {
                    let s = command("cmd").args(args).output();
                    // npm lists everything and still returns an error when one package complains about another.
                    was_missing(s.is_ok_and(|s| (s.status.success() || s.stdout.starts_with(b"{")) && fs::write(folder.join(filename), s.stdout).is_ok()), filename);
                }
            }
        }
        "windows" => {
            let me = RegKey::predef(HKEY_CURRENT_USER);
            let home = l.folder("HOME").display().to_string();
            let mut a = Settings { home: home.clone(), ..Default::default() };
            (a.account, a.sid) = account();
            if let Ok(k) = me.open_subkey("Environment") {
                a.environment = k.enum_values().flatten().filter_map(|(n, v)| Some((n.clone(), v.vtype == REG_EXPAND_SZ, replace_text(&k.get_value::<String, _>(&n).ok()?, &home, "{HOME}")))).collect();
            }
            if let Ok(k) = me.open_subkey(RUN) {
                a.startup = k.enum_values().flatten().filter_map(|(n, _)| Some((n.clone(), replace_text(&k.get_value::<String, _>(&n).ok()?, &home, "{HOME}")))).collect();
            }
            let win = system::windows_drive();
            a.wsl = system::wsl_disks().into_iter().filter(|(_, p)| system::disk(p) != win).map(|(n, p)| (n, p.join("ext4.vhdx"))).collect();
            fs::write(folder.join("settings.json"), serde_json::to_vec_pretty(&a)?)?;
            let d = quoted(&p("tasks"));
            was_missing(
                ps(&format!("New-Item -ItemType Directory -Force {d} | Out-Null; Get-ScheduledTask | ? {{ $_.TaskPath -notlike '\\Microsoft\\*' }} | % {{ $n = $_.TaskName -replace '[\\\\/:*?\"<>|]','_'; Export-ScheduledTask -TaskName $_.TaskName -TaskPath $_.TaskPath | Out-File -Encoding utf8 -LiteralPath (Join-Path {d} ($n + '.xml')) }}")).is_ok(),
                "tasks",
            );
            for e in fs::read_dir(l.folder("ROAMING").join(STARTUP)).into_iter().flatten().flatten().filter(|e| e.path().is_file() && e.file_name() != "desktop.ini") {
                fs::create_dir_all(folder.join("startup"))?;
                fs::copy(e.path(), folder.join("startup").join(e.file_name()))?;
            }
            let _ = fs::copy(system::hosts_file(), folder.join("hosts"));
        }
        _ => {}
    }
    Ok(failures)
}

/// Joins the saved PATH to the current one, without repeating or removing anything.
pub fn join_path(now: &str, saved: &str) -> String {
    let key = |s: &str| s.trim().trim_end_matches('\\').to_lowercase();
    let mut v: Vec<&str> = now.split(';').filter(|s| !s.trim().is_empty()).collect();
    for s in saved.split(';').filter(|s| !s.trim().is_empty()) {
        if !v.iter().any(|x| key(x) == key(s)) {
            v.push(s);
        }
    }
    v.join(";")
}

/// Applies variables, PATH, startup and tasks. Only adds: whatever already exists in this Windows stays as it is.
pub fn apply_settings(folder: &Path, l: &KnownFolders) -> Result<Vec<String>> {
    let a: Settings = serde_json::from_slice(&fs::read(folder.join("settings.json"))?).map_err(|_| fail("the settings file is damaged"))?;
    let home = l.folder("HOME").display().to_string();
    let me = RegKey::predef(HKEY_CURRENT_USER);
    let mut notes = vec![];

    let (k, _) = me.create_subkey("Environment")?;
    let mut new_count = 0;
    for (n, expands, v) in &a.environment {
        let v = v.replace("{HOME}", &home);
        let now = k.get_value::<String, _>(n).ok();
        let v = match (&now, n.eq_ignore_ascii_case("path")) {
            (Some(x), true) => join_path(x, &v),
            (Some(_), false) => continue,
            (None, _) => v,
        };
        if now.as_ref() == Some(&v) {
            continue;
        }
        let bytes: Vec<u8> = v.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        k.set_raw_value(n, &winreg::RegValue { bytes: bytes.into(), vtype: if *expands { REG_EXPAND_SZ } else { REG_SZ } })?;
        new_count += 1;
    }
    system::announce_variables();
    notes.push(tf("Variables and PATH: {0} updated.", &[&new_count]));

    let (k, _) = me.create_subkey(RUN)?;
    let mut still_missing = vec![];
    for (n, c) in &a.startup {
        let c = c.replace("{HOME}", &home);
        let exe = c.to_lowercase().find(".exe").and_then(|i| c.get(..i + 4)).map(|s| PathBuf::from(s.trim_start_matches('"')));
        if k.get_raw_value(n).is_ok() {
            continue;
        }
        if exe.is_some_and(|e| e.is_file()) { k.set_value(n, &c)? } else { still_missing.push(n.clone()) }
    }
    if !still_missing.is_empty() {
        notes.push(tf("These do not start with Windows yet, because the program is not installed: {0}.", &[&still_missing.join(", ")]));
    }
    let start = l.folder("ROAMING").join(STARTUP);
    for e in fs::read_dir(folder.join("startup")).into_iter().flatten().flatten() {
        fs::create_dir_all(&start)?;
        if !start.join(e.file_name()).exists() {
            fs::copy(e.path(), start.join(e.file_name()))?;
        }
    }

    let (new_account, new_sid) = account();
    let (mut added, mut stayed) = (0, vec![]);
    for e in fs::read_dir(folder.join("tasks")).into_iter().flatten().flatten() {
        let name = e.path().file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let mut x = fs::read_to_string(e.path())?;
        x = replace_text(&replace_text(&replace_text(&x, &a.home, &home), &a.sid, &new_sid), &a.account, &new_account);
        let filename = std::env::temp_dir().join(format!("unwipe-task-{}.xml", std::process::id()));
        // schtasks requires UTF-16, which is what the XML itself declares.
        fs::write(&filename, [0xfeffu16].into_iter().chain(x.trim_start_matches('\u{feff}').encode_utf16()).flat_map(u16::to_le_bytes).collect::<Vec<u8>>())?;
        let task = |a: &[&std::ffi::OsStr]| command("schtasks").args(a).output().is_ok_and(|s| s.status.success());
        let r = task(&["/query".as_ref(), "/tn".as_ref(), name.as_ref()]) || task(&["/create".as_ref(), "/tn".as_ref(), name.as_ref(), "/xml".as_ref(), filename.as_ref()]);
        let _ = fs::remove_file(filename);
        if r { added += 1 } else { stayed.push(name) }
    }
    if added > 0 {
        notes.push(tf("Scheduled tasks: {0} in place.", &[&added]));
    }
    if !stayed.is_empty() {
        notes.push(tf("These tasks need an administrator or another program. Import them in Task Scheduler: {0}.", &[&stayed.join(", ")]));
    }
    Ok(notes)
}

fn read_json(p: PathBuf) -> serde_json::Value {
    fs::read(p).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

/// Winget ids that may go into a command line.
fn code(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || ".+_-".contains(c)) && !s.starts_with('-')
}

fn from_winget(filename: PathBuf) -> Vec<String> {
    read_json(filename)["Sources"].as_array().into_iter().flatten().flat_map(|s| s["Packages"].as_array().into_iter().flatten()).filter_map(|p| p["PackageIdentifier"].as_str().map(str::to_owned)).collect()
}

/// Global npm packages: (name, version). Except those linked to a folder on the PC and those that come with Node.
fn from_npm(j: &serde_json::Value) -> Vec<(String, String)> {
    let good_name = |n: &str| {
        let (owner, rest) = n.strip_prefix('@').and_then(|r| r.split_once('/')).map_or((None, n), |(d, r)| (Some(d), r));
        owner.is_none_or(code) && code(rest)
    };
    let d = j["dependencies"].as_object().into_iter().flatten();
    d.filter(|(n, d)| good_name(n) && !["npm", "corepack"].contains(&n.as_str()) && !d["resolved"].as_str().is_some_and(|r| r.starts_with("file:")))
        .filter_map(|(n, d)| Some((n.clone(), d["version"].as_str().filter(|v| code(v))?.to_owned())))
        .collect()
}

fn load_manual(folder: &Path) -> Vec<ManualProgram> {
    serde_json::from_value(read_json(folder.join(NO_WINGET))).unwrap_or_default()
}

/// What was just installed is not yet in this process's PATH.
const NEW_PATH: &str = r"%PATH%;%LOCALAPPDATA%\Microsoft\WindowsApps;%ProgramFiles%\nodejs;%APPDATA%\npm;%LOCALAPPDATA%\Programs\Microsoft VS Code\bin;%ProgramFiles%\Microsoft VS Code\bin";

/// The terminal script: the winget list at the recorded versions, then whatever was missing at the current one, then the extras, extensions and npm.
fn install_script(folder: &Path) -> String {
    let accept = "--accept-package-agreements --accept-source-agreements";
    let common = format!("{accept} --ignore-unavailable --no-upgrade");
    let says = |s: &str| format!("echo {}\r\n", s.chars().flat_map(|c| if "&|<>^()".contains(c) { vec!['^', c] } else if c == '%' { vec!['%', '%'] } else { vec![c] }).collect::<String>());
    let mut s = format!("@echo off\r\nchcp 65001 >nul\r\ntitle Unwipe\r\ncd /d \"%~dp0\"\r\ndel {INSTALLED} 2>nul\r\nset \"PATH={NEW_PATH}\"\r\nwhere winget >nul 2>nul\r\nif errorlevel 1 goto nowinget\r\n");
    if folder.join("winget.json").is_file() {
        s += &format!("winget import -i winget.json {common}\r\nwinget import -i winget.json --ignore-versions {common}\r\n");
    }
    for id in load_manual(folder).into_iter().filter_map(|a| a.id).filter(|i| code(i)) {
        s += &format!("winget install -e --id {id} --source winget --no-upgrade {accept}\r\n");
    }
    if folder.join("vscode-extensions.txt").is_file() {
        s += "where code >nul 2>nul\r\nif not errorlevel 1 for /f \"usebackq delims=\" %%e in (\"vscode-extensions.txt\") do call code --install-extension %%e\r\n";
    }
    let npm = from_npm(&read_json(folder.join("npm-global.json")));
    if !npm.is_empty() {
        s += &format!("where npm >nul 2>nul\r\nif errorlevel 1 winget install -e --id OpenJS.NodeJS.LTS --source winget {accept}\r\n");
        for (n, v) in npm {
            s += &format!("call npm install -g {n}@{v}\r\nif errorlevel 1 call npm install -g {n}\r\n");
        }
    }
    s += &format!("echo ok>{INSTALLED}\r\necho.\r\n{}pause\r\nexit /b\r\n:nowinget\r\necho none>{INSTALLED}\r\n{}pause\r\n", says(t("Done. Go back to Unwipe to check what is missing.")), says(t("This Windows does not have winget yet. Open the Microsoft Store, update App Installer and try again.")));
    s
}

/// Opens a terminal that installs everything with a known source.
pub fn install_programs(folder: &Path) -> Result<()> {
    if !folder.join("winget.json").is_file() && !folder.join(NO_WINGET).is_file() && !folder.join("npm-global.json").is_file() {
        return Err(fail("the program list is not in this backup"));
    }
    let _ = fs::remove_file(folder.join(INSTALLED));
    let cmd = folder.join("install.cmd");
    fs::write(&cmd, install_script(folder))?;
    std::process::Command::new("explorer").arg(cmd).spawn().map(drop)
}

/// State of the install terminal: `None` while it works.
pub fn installation(folder: &Path) -> Option<std::result::Result<(), String>> {
    let s = fs::read_to_string(folder.join(INSTALLED)).ok().filter(|s| !s.trim().is_empty())?;
    Some(if s.trim() == "ok" { Ok(()) } else { Err(t("This Windows does not have winget yet. Open the Microsoft Store, update App Installer and try again.").into()) })
}

/// Compares the saved list with what this Windows has now.
pub fn still_missing(folder: &Path) -> Result<Vec<ManualProgram>> {
    let filename = std::env::temp_dir().join(format!("unwipe-now-{}.json", std::process::id()));
    let _ = system::winget().args(["export", "-o", &filename.to_string_lossy(), "--accept-source-agreements", "--disable-interactivity"]).output();
    let now: Vec<String> = from_winget(filename.clone()).iter().map(|s| s.to_lowercase()).collect();
    let _ = fs::remove_file(filename);
    let mut c = command("cmd");
    std::os::windows::process::CommandExt::raw_arg(&mut c, format!("/d /s /c \"set \"PATH={NEW_PATH}\" & npm ls -g --depth=0 --json\""));
    let npm = c.output().ok().and_then(|s| serde_json::from_slice(&s.stdout).ok()).map(|j| from_npm(&j)).unwrap_or_default();
    Ok(compare(folder, &now, &npm, &installed()))
}

fn compare(folder: &Path, winget: &[String], npm: &[(String, String)], installed: &[(String, Option<String>)]) -> Vec<ManualProgram> {
    let names: Vec<String> = installed.iter().map(|x| without_version(&x.0)).collect();
    let has = |id: &str| winget.iter().any(|x| x.eq_ignore_ascii_case(id));
    let mut v: Vec<ManualProgram> = from_winget(folder.join("winget.json")).into_iter().filter(|i| !has(i)).map(|i| ManualProgram { name: i.clone(), id: Some(i), site: None }).collect();
    v.extend(load_manual(folder).into_iter().filter(|a| !a.id.as_deref().is_some_and(has) && !names.contains(&without_version(&a.name))));
    v.extend(from_npm(&read_json(folder.join("npm-global.json"))).into_iter().filter(|(n, _)| !npm.iter().any(|x| x.0 == *n)).map(|(n, _)| ManualProgram { site: Some(format!("https://www.npmjs.com/package/{n}")), name: format!("npm: {n}"), id: None }));
    v
}

/// Lines of the saved hosts file missing from the current one. Only valid addresses and names go in, and a name that already exists here stays as it is.
pub fn new_hosts(now: &str, saved: &str) -> Vec<String> {
    let load = |s: &str| -> Vec<(std::net::IpAddr, Vec<String>)> {
        s.trim_start_matches('\u{feff}')
            .lines()
            .filter_map(|l| {
                let mut p = l.split('#').next()?.split_whitespace();
                let ip = p.next()?.parse().ok()?;
                let good = |n: &str| n.len() <= 253 && n.chars().all(|c| c.is_ascii_alphanumeric() || "-._".contains(c));
                Some((ip, p.filter(|n| good(n)).map(str::to_lowercase).collect()))
            })
            .collect()
    };
    let mut already: Vec<(bool, String)> = load(now).into_iter().flat_map(|(ip, n)| n.into_iter().map(move |n| (ip.is_ipv4(), n))).collect();
    let mut v = vec![];
    for (ip, names) in load(saved) {
        for n in names {
            let k = (ip.is_ipv4(), n);
            if k.1 != "localhost" && !already.contains(&k) {
                v.push(format!("{ip} {}", k.1));
                already.push(k);
            }
        }
    }
    v
}

pub fn missing_hosts(folder: &Path) -> Vec<String> {
    let load = |p: PathBuf| fs::read(p).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
    new_hosts(&load(system::hosts_file()), &load(folder.join("hosts")))
}

fn summary(rows: &[String]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(rows.join("\n")).iter().map(|b| format!("{b:02x}")).collect()
}

/// Asks for administrator rights and adds the lines the user saw. False if they decline.
pub fn restore_hosts(exe: &Path, folder: &Path, seen: &[String]) -> Result<bool> {
    system::open_as_admin(exe, &format!("--elevated-hosts {} \"{}\"", summary(seen), folder.join("hosts").display()))
}

/// The administrator side: redoes the calculation and only writes if the lines are the same ones the user saw.
pub fn hosts_admin_side(seen: &str, saved: &Path) -> Result<()> {
    let folder = saved.parent().ok_or_else(|| fail("the settings file is damaged"))?;
    append_hosts(&system::hosts_file(), &missing_hosts(folder), seen)
}

fn append_hosts(filename: &Path, rows: &[String], seen: &str) -> Result<()> {
    use std::io::Write;
    if summary(rows) != seen {
        return Err(fail("the settings file is damaged"));
    }
    if filename.exists() {
        fs::copy(filename, filename.with_file_name(format!("hosts.before-unwipe-{}", system::now_seconds())))?;
    }
    let mut f = fs::OpenOptions::new().append(true).create(true).open(filename)?;
    f.write_all(format!("\r\n# Unwipe\r\n{}\r\n", rows.join("\r\n")).as_bytes())
}

/// Commands to reconnect the WSL disk that stayed on another drive and that this Windows does not know.
pub fn wsl_to_reconnect(folder: &Path) -> Vec<String> {
    let a: Settings = serde_json::from_value(read_json(folder.join("settings.json"))).unwrap_or_default();
    let already = system::wsl_disks();
    a.wsl.into_iter().filter(|(n, p)| p.is_file() && !already.iter().any(|j| j.0 == *n)).map(|(n, p)| format!("wsl --import-in-place {n} \"{}\"", p.display())).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_only_grows() {
        assert_eq!(join_path(r"C:\a;C:\B\", r"c:\b;C:\c;;"), r"C:\a;C:\B\;C:\c");
        assert_eq!(replace_text(r"x C:\Users\Ana\a c:\users\ana café", r"C:\Users\ana", "{H}"), r"x {H}\a {H} café");
    }

    #[test]
    fn programs_without_source_are_found_and_checked() {
        let has: Vec<(String, Option<String>)> = [("Discord", None), ("Discord Canary", None), ("Stremio version 5.0.24", Some("https://www.strem.io")), ("My App 2.1", None), ("7-Zip 24.09 (x64)", None)].map(|(a, b)| (a.to_string(), b.map(str::to_string))).to_vec();
        let output = "Non disponible: Discord\r\nNicht verfügbar: Stremio version 5.0.24 \r\n不可用：My App 2.1\r\nVersion: Other.Discord Canary 1\r\n";
        let v = manual(Some(output), &has);
        assert_eq!(v.iter().map(|a| (a.name.as_str(), a.id.as_deref())).collect::<Vec<_>>(), [("Discord", Some("Discord.Discord")), ("Stremio version 5.0.24", Some("Stremio.Stremio")), ("My App 2.1", None)]);
        assert_eq!(manual(None, &has).len(), 5, "without winget on the old PC, the whole list is loose");
        assert_eq!([without_version("NVIDIA app 11.0.1"), without_version("Mozilla Firefox (x64 en-US)"), without_version("Left 4 Dead 2")], ["nvidia app", "mozilla firefox", "left 4 dead 2"]);
        assert_eq!(known_id("MSI Afterburner 4.6.7 Beta 2").as_deref(), Some("Guru3D.Afterburner"));

        let d = tempfile::tempdir().unwrap();
        let put_file = |n: &str, s: String| fs::write(d.path().join(n), s).unwrap();
        put_file(NO_WINGET, serde_json::to_string(&v).unwrap());
        put_file("winget.json", r#"{"Sources":[{"Packages":[{"PackageIdentifier":"7zip.7zip"},{"PackageIdentifier":"Git.Git"}]}]}"#.into());
        put_file("npm-global.json", r#"{"dependencies":{"@a/b":{"version":"1.0.0"},"c":{"version":"2.0.0-rc.1"},"mal & calc":{"version":"1"},"d":{"version":"1&calc"},"mine":{"version":"1.0.0","resolved":"file:../x"},"npm":{"version":"1.0.0"}}}"#.into());
        let s = install_script(d.path());
        assert!(s.contains("--id Discord.Discord ") && s.contains("npm install -g @a/b@1.0.0") && s.contains("npm install -g c@2.0.0-rc.1"));
        assert!(installation(d.path()).is_none());
        put_file(INSTALLED, "none\r\n".into());
        assert!(installation(d.path()).unwrap().is_err());
        assert!(!s.contains("calc") && !s.contains("mine") && !s.contains("-g npm"));
        let f = compare(d.path(), &["7zip.7zip".into(), "stremio.stremio".into()], &[("c".into(), "3.0.0".into())], &[("My App 3.0".into(), None)]);
        assert_eq!(f.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(), ["Git.Git", "Discord", "npm: @a/b"]);
    }

    #[test]
    fn hosts_only_adds_what_the_user_saw() {
        let v = new_hosts("127.0.0.1 localhost\n10.0.0.1 home # x", "# comment\n0.0.0.0 Adserver.com b.com\n10.0.0.9 home\n::1 localhost\njunk here\n1.2.3.4 ok&calc good_name\n0.0.0.0 b.com");
        assert_eq!(v, ["0.0.0.0 adserver.com", "0.0.0.0 b.com", "1.2.3.4 good_name"]);
        let d = tempfile::tempdir().unwrap();
        let h = d.path().join("hosts");
        fs::write(&h, "10.0.0.1 home").unwrap();
        assert!(append_hosts(&h, &v, &summary(&v[..1])).is_err());
        assert_eq!(fs::read_to_string(&h).unwrap(), "10.0.0.1 home");
        append_hosts(&h, &v, &summary(&v)).unwrap();
        let s = fs::read_to_string(&h).unwrap();
        assert!(s.starts_with("10.0.0.1 home\r\n") && new_hosts(&s, "0.0.0.0 b.com").is_empty());
        assert_eq!(fs::read_dir(d.path()).unwrap().count(), 2, "a copy of what was there stays");
    }
}
