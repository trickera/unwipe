//! Programs from the registry, Steam and Epic games, and the last time each one was opened.
use super::*;
use std::fs;
use winreg::RegKey;
use winreg::enums::*;

pub struct Program {
    pub id: String,
    pub name: String,
    pub local: Option<PathBuf>,
    pub size: u64,
    pub last_used: Option<i64>,
    pub game: bool,
    pub uninstall: String,
}

fn launches() -> Vec<(String, i64)> {
    let mut v = vec![];
    let root = RegKey::predef(HKEY_CURRENT_USER);
    let Ok(ua) = root.open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Explorer\UserAssist") else { return v };
    let folder = |e: &str| std::env::var(e).unwrap_or_default();
    for g in ua.enum_keys().flatten() {
        let Ok(c) = ua.open_subkey(format!(r"{g}\Count")) else { continue };
        for (name, val) in c.enum_values().flatten() {
            if val.bytes.len() < 68 {
                continue;
            }
            let ft = i64::from_le_bytes(val.bytes[60..68].try_into().unwrap());
            if ft <= 0 {
                continue;
            }
            let light: String = name
                .chars()
                .map(|c| match c {
                    'a'..='z' => ((c as u8 - b'a' + 13) % 26 + b'a') as char,
                    'A'..='Z' => ((c as u8 - b'A' + 13) % 26 + b'A') as char,
                    _ => c,
                })
                .collect();
            let light = light
                .replace("{6D809377-6AF0-444B-8957-A3773F02200E}", &folder("ProgramFiles"))
                .replace("{7C5A40EF-A0FB-4BFC-874A-C0F2E0B9FA8E}", &folder("ProgramFiles(x86)"));
            v.push((key(Path::new(&light)), ft / 10_000_000 - 11_644_473_600));
        }
    }
    v
}

pub fn acf_value<'a>(txt: &'a str, field: &str) -> Option<&'a str> {
    txt.lines().find_map(|l| {
        let mut p = l.split('"').skip(1).step_by(2);
        (p.next()? == field).then(|| p.next()).flatten()
    })
}

fn steam(v: &mut Vec<Program>) {
    let Ok(k) = RegKey::predef(HKEY_CURRENT_USER).open_subkey(r"Software\Valve\Steam") else { return };
    let Ok(root) = k.get_value::<String, _>("SteamPath") else { return };
    let txt = fs::read_to_string(Path::new(&root).join("steamapps/libraryfolders.vdf")).unwrap_or_default();
    let libs = txt.lines().filter_map(|l| acf_value(l, "path")).map(|p| p.replace("\\\\", "\\"));
    for lib in libs {
        let apps = Path::new(&lib).join("steamapps");
        for e in fs::read_dir(&apps).into_iter().flatten().flatten() {
            if e.path().extension().is_none_or(|x| x != "acf") {
                continue;
            }
            let t = fs::read_to_string(e.path()).unwrap_or_default();
            let (Some(id), Some(name), Some(dir)) = (acf_value(&t, "appid"), acf_value(&t, "name"), acf_value(&t, "installdir")) else {
                continue;
            };
            if id == "228980" {
                continue;
            }
            v.push(Program {
                id: format!("steam:{id}"),
                name: name.into(),
                local: Some(apps.join("common").join(dir)),
                size: acf_value(&t, "SizeOnDisk").and_then(|s| s.parse().ok()).unwrap_or(0),
                last_used: acf_value(&t, "LastPlayed").and_then(|s| s.parse().ok()).filter(|x| *x > 0),
                game: true,
                uninstall: format!("steam://uninstall/{id}"),
            });
        }
    }
}

fn epic(v: &mut Vec<Program>) {
    let base = std::env::var("ProgramData").unwrap_or_default();
    let mut read_ones: Vec<Program> = vec![];
    for e in fs::read_dir(Path::new(&base).join("Epic/EpicGamesLauncher/Data/Manifests")).into_iter().flatten().flatten() {
        let Ok(t) = fs::read_to_string(e.path()) else { continue };
        let Ok(j) = serde_json::from_str::<serde_json::Value>(&t) else { continue };
        let s = |c: &str| j[c].as_str().unwrap_or_default().to_string();
        let fresh = Program {
            id: format!("epic:{}", s("AppName")),
            name: if s("AppName").starts_with("UE_") { s("AppName").replace('_', " ") } else { s("DisplayName") },
            local: Some(PathBuf::from(s("InstallLocation"))),
            size: j["InstallSize"].as_u64().unwrap_or(0),
            last_used: None,
            game: !s("AppName").starts_with("UE_"),
            uninstall: "com.epicgames.launcher://apps".into(),
        };
        // Plugins share the engine's folder: the largest one counts.
        match read_ones.iter_mut().find(|p| p.local == fresh.local) {
            Some(p) if p.size < fresh.size => *p = fresh,
            Some(_) => {}
            None => read_ones.push(fresh),
        }
    }
    v.append(&mut read_ones);
}

/// Splits the executable from the arguments of an UninstallString.
pub fn split_command(cmd: &str) -> (String, String) {
    let c = cmd.trim();
    if let Some(r) = c.strip_prefix('"')
        && let Some(i) = r.find('"')
    {
        return (r[..i].into(), r[i + 1..].trim().into());
    }
    match c.to_lowercase().find(".exe") {
        Some(i) => (c[..i + 4].into(), c[i + 4..].trim().into()),
        None => (c.into(), String::new()),
    }
}

fn registry(v: &mut Vec<Program>) {
    let game_from = ["blizzard", "riot", "ubisoft", "electronic arts", "rockstar", "mojang"];
    let base = r"Software\Microsoft\Windows\CurrentVersion\Uninstall";
    for (h, seen) in [(HKEY_LOCAL_MACHINE, KEY_WOW64_64KEY), (HKEY_LOCAL_MACHINE, KEY_WOW64_32KEY), (HKEY_CURRENT_USER, 0)] {
        let Ok(root) = RegKey::predef(h).open_subkey_with_flags(base, KEY_READ | seen) else { continue };
        for k in root.enum_keys().flatten() {
            let Ok(r) = root.open_subkey(&k) else { continue };
            let s = |n: &str| r.get_value::<String, _>(n).unwrap_or_default();
            let (name, uninstall) = (s("DisplayName"), s("UninstallString"));
            let lower = name.to_lowercase();
            let is_piece = ["redistributable", "runtime", "driver", "webview", "microsoft edge", "update for"].iter().any(|p| lower.contains(p));
            if name.is_empty() || uninstall.is_empty() || is_piece || r.get_value::<u32, _>("SystemComponent").unwrap_or(0) == 1 {
                continue;
            }
            let (exe, _) = split_command(&uninstall);
            let msi = exe.to_lowercase().contains("msiexec");
            if !msi && !Path::new(&exe).exists() {
                continue; // Registry leftover: the program is already gone.
            }
            let local = Some(s("InstallLocation").trim_matches('"').to_string()).filter(|l| !l.is_empty()).map(PathBuf::from).or_else(|| {
                let parent_path = Path::new(&exe).parent()?.to_path_buf();
                let shared = ["package cache", "installer", "battle.net\\agent", "common files"].iter().any(|p| key(&parent_path).contains(p));
                (!msi && !shared).then_some(parent_path)
            });
            let publisher = s("Publisher").to_lowercase();
            v.push(Program {
                id: format!("program:{}", k.to_lowercase()),
                game: lower != "battle.net" && game_from.iter().any(|j| publisher.contains(j)),
                name,
                local: local.filter(|l| l.exists()),
                size: u64::from(r.get_value::<u32, _>("EstimatedSize").unwrap_or(0)) * 1024,
                last_used: None,
                uninstall: if msi { uninstall.replace("/I", "/X") } else { uninstall },
            });
        }
    }
}

pub fn list() -> Vec<Program> {
    let mut v = vec![];
    steam(&mut v);
    epic(&mut v);
    let mut r = vec![];
    registry(&mut r);
    r.sort_by_key(|p| p.name.len());
    for p in r {
        let repeated = v.iter().any(|o: &Program| o.id == p.id || (o.local.is_some() && o.local.as_deref().map(key) == p.local.as_deref().map(key)));
        if !repeated && !p.id.contains("steam app") {
            v.push(p);
        }
    }
    let ab = launches();
    for p in &mut v {
        if let Some(l) = p.local.as_deref().map(key) {
            let seen = ab.iter().filter(|(e, _)| inside(e, &l)).map(|(_, t)| *t).max();
            p.last_used = p.last_used.max(seen);
        }
    }
    v
}
