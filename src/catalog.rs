//! What the app knows how to find. Teaching it a new program takes just one more line here.
use crate::language::{t, tf};
use crate::known_folders::KnownFolders;
use crate::scan::{expand_path, measure};
use crate::{Progress, look, warnings, system};
use rayon::prelude::*;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub enum Category {
    Ai,
    Browser,
    Look,
    Secret,
    Config,
    Programs,
    Game,
    Personal,
}

impl Category {
    pub const ALL: [Self; 8] = [Self::Ai, Self::Browser, Self::Look, Self::Secret, Self::Config, Self::Programs, Self::Game, Self::Personal];
    pub fn name(self) -> &'static str {
        match self {
            Self::Ai => t("Artificial intelligence"),
            Self::Browser => t("Browsers"),
            Self::Look => t("Look"),
            Self::Secret => t("Keys and access"),
            Self::Config => t("Settings"),
            Self::Programs => t("Program list"),
            Self::Game => t("Games"),
            Self::Personal => t("Personal files"),
        }
    }
    /// Fixed name for the manifest, the same in every language.
    pub fn code(self) -> String {
        format!("{self:?}")
    }
    pub fn explains(self) -> &'static str {
        match self {
            Self::Ai => t("Chats, memory, skills and settings"),
            Self::Browser => t("Entire profiles: favorites, history and extensions"),
            Self::Look => t("Desktop, taskbar, monitors and colors just as they are"),
            Self::Secret => t("Terminal, SSH and cloud logins"),
            Self::Config => t("From Windows and your programs"),
            Self::Programs => t("To reinstall everything at once later"),
            Self::Game => t("Saves and settings, without the games"),
            Self::Personal => t("Your folders on the Windows disk"),
        }
    }
    /// Ticked from the start. The rest is up to the user.
    pub fn default_on(self) -> bool {
        matches!(self, Self::Ai | Self::Browser | Self::Look)
    }
}

#[derive(Clone, Debug)]
pub struct Item {
    pub id: String,
    pub cat: Category,
    pub name: String,
    pub desc: String,
    pub roots: Vec<PathBuf>,
    pub outside: Vec<String>,
    /// Programs that must be closed while copying and restoring.
    pub to_close: Vec<String>,
    pub warnings: Vec<String>,
    pub bytes: u64,
    pub files: u64,
    /// False for keys: the scan only checks that they exist.
    pub measured: bool,
    pub generated: bool,
}

impl Item {
    /// A name starting with `=` is a brand and is not translated.
    fn new(id: &str, cat: Category, name: &'static str, desc: &'static str) -> Self {
        let name = name.strip_prefix('=').unwrap_or_else(|| t(name));
        let desc = if desc.is_empty() { "" } else { desc.strip_prefix('=').unwrap_or_else(|| t(desc)) };
        Self { id: id.into(), cat, name: name.into(), desc: desc.into(), roots: vec![], outside: vec![], to_close: vec![], warnings: vec![], bytes: 0, files: 0, measured: true, generated: false }
    }
}

struct Rule {
    id: &'static str,
    cat: Category,
    name: &'static str,
    desc: &'static str,
    /// (known folder, path inside it). Accepts `*`.
    places: &'static [(&'static str, &'static str)],
    outside: &'static [&'static str],
    to_close: &'static [&'static str],
}

/// Folders that browsers and Electron apps recreate by themselves.
const CACHES: &[&str] = &[
    "**/Cache", "**/Code Cache", "**/GPUCache", "**/GrShaderCache", "**/GraphiteDawnCache", "**/DawnCache", "**/DawnGraphiteCache", "**/DawnWebGPUCache", "**/ShaderCache",
    "**/CacheStorage", "**/ScriptCache", "**/component_crx_cache", "**/extensions_crx_cache", "**/Crashpad", "**/BrowserMetrics", "**/optimization_guide_model_store",
    "**/OptGuideOnDeviceModel", "**/OptGuideOnDeviceClassifierModel", "**/Shared Dictionary", "**/Safe Browsing",
];

use Category::*;

const RULES: &[Rule] = &[
    Rule { id: "claude-code", cat: Ai, name: "=Claude Code", desc: "Chats, memory, skills, plugins and settings of every account", places: &[("HOME", ".claude*")], outside: &["telemetry", "statsig", "cache"], to_close: &["claude.exe"] },
    Rule { id: "claude-app", cat: Ai, name: "=Claude Desktop", desc: "App sessions and settings", places: &[("LOCAL", "Claude-Data"), ("ROAMING", "Claude"), ("LOCAL", "Packages/Claude_*/LocalCache/Roaming/Claude")], outside: &["**/vm_bundles", "**/claude-code", "**/claude-code-vm", "**/logs"], to_close: &["claude.exe"] },
    Rule { id: "codex", cat: Ai, name: "=Codex", desc: "Sessions, history, skills and generated images", places: &[("HOME", ".codex*")], outside: &["packages", "cache", ".tmp", "tmp", ".sandbox", ".sandbox-bin", "log"], to_close: &["codex.exe"] },
    Rule { id: "codex-app", cat: Ai, name: "=Codex Desktop, ChatGPT", desc: "OpenAI app data", places: &[("LOCAL", "Packages/OpenAI.*/LocalCache/Roaming/Codex"), ("LOCAL", "Packages/OpenAI.ChatGPT*/LocalCache/Roaming")], outside: &[], to_close: &["codex.exe", "chatgpt.exe"] },
    Rule { id: "gemini", cat: Ai, name: "=Gemini, Antigravity", desc: "Chats, memory and settings", places: &[("HOME", ".gemini"), ("ROAMING", "Antigravity*"), ("LOCAL", "Packages/*/LocalCache/Roaming/Antigravity*")], outside: &[], to_close: &["antigravity.exe"] },
    Rule { id: "opencode", cat: Ai, name: "=OpenCode", desc: "Terminal and app sessions and settings", places: &[("HOME", ".local/share/opencode"), ("HOME", ".config/opencode"), ("ROAMING", "ai.opencode.desktop")], outside: &["cli", "log", "logs"], to_close: &["opencode.exe"] },
    Rule { id: "cursor", cat: Ai, name: "=Cursor", desc: "Chats, rules and settings", places: &[("HOME", ".cursor"), ("ROAMING", "Cursor")], outside: &["extensions", "CachedData", "logs"], to_close: &["cursor.exe"] },
    Rule { id: "windsurf", cat: Ai, name: "=Windsurf", desc: "Memory, chats and settings", places: &[("HOME", ".codeium"), ("ROAMING", "Windsurf")], outside: &["CachedData", "logs"], to_close: &["windsurf.exe"] },
    Rule { id: "ai-memory", cat: Ai, name: "=ai-memory", desc: "Memory database and pages", places: &[("HOME", ".ai-memory")], outside: &["models", "logs"], to_close: &["ai-memory.exe"] },
    Rule { id: "agents", cat: Ai, name: "Other agents", desc: "Copilot CLI, Continue, Aider and shared skills", places: &[("HOME", ".agents"), ("HOME", ".copilot"), ("HOME", ".continue"), ("HOME", ".aider*")], outside: &[], to_close: &[] },
    Rule { id: "local-ai", cat: Ai, name: "=LM Studio, Ollama", desc: "Chats and settings, without the models", places: &[("HOME", ".lmstudio"), ("HOME", ".ollama")], outside: &["models", "hub", "extensions", "bin", "logs", ".internal"], to_close: &["lm studio.exe", "ollama.exe"] },
    Rule { id: "chrome", cat: Browser, name: "=Google Chrome", desc: "", places: &[("LOCAL", "Google/Chrome/User Data")], outside: &[], to_close: &["chrome.exe"] },
    Rule { id: "edge", cat: Browser, name: "=Microsoft Edge", desc: "", places: &[("LOCAL", "Microsoft/Edge/User Data")], outside: &[], to_close: &["msedge.exe"] },
    Rule { id: "brave", cat: Browser, name: "=Brave", desc: "", places: &[("LOCAL", "BraveSoftware/Brave-Browser/User Data")], outside: &[], to_close: &["brave.exe"] },
    Rule { id: "vivaldi", cat: Browser, name: "=Vivaldi", desc: "", places: &[("LOCAL", "Vivaldi/User Data")], outside: &[], to_close: &["vivaldi.exe"] },
    Rule { id: "opera", cat: Browser, name: "=Opera", desc: "", places: &[("ROAMING", "Opera Software")], outside: &[], to_close: &["opera.exe"] },
    Rule { id: "firefox", cat: Browser, name: "=Firefox", desc: "", places: &[("ROAMING", "Mozilla/Firefox")], outside: &["Crash Reports", "Pending Pings"], to_close: &["firefox.exe"] },
    Rule { id: "smooth", cat: Look, name: "=Smooth", desc: "Bar, islands and shell settings", places: &[("LOCAL", "Smooth")], outside: &[], to_close: &["smooth.exe"] },
    Rule { id: "windhawk", cat: Look, name: "=Windhawk", desc: "Installed mods and settings", places: &[("SYSTEM", "ProgramData/Windhawk")], outside: &["**/Symbols"], to_close: &["windhawk.exe"] },
    Rule { id: "rainmeter", cat: Look, name: "=Rainmeter", desc: "Skins, layouts and settings", places: &[("ROAMING", "Rainmeter"), ("DOCUMENTS", "Rainmeter")], outside: &[], to_close: &["rainmeter.exe"] },
    Rule { id: "powertoys", cat: Look, name: "=PowerToys", desc: "Window zones, shortcuts and settings", places: &[("LOCAL", "Microsoft/PowerToys")], outside: &["**/Logs", "Updates"], to_close: &["powertoys.exe"] },
    Rule { id: "window-managers", cat: Look, name: "=GlazeWM, komorebi, YASB, Seelen", desc: "Window managers and bars", places: &[("HOME", ".glzr"), ("HOME", ".config/komorebi"), ("HOME", "komorebi.json"), ("HOME", ".config/yasb"), ("ROAMING", "com.seelen.seelen-ui")], outside: &["**/logs"], to_close: &["glazewm.exe", "komorebi.exe", "yasb.exe", "seelen-ui.exe"] },
    Rule { id: "visual-extras", cat: Look, name: "=Flow Launcher, Lively, TranslucentTB", desc: "Settings and themes", places: &[("ROAMING", "FlowLauncher"), ("LOCAL", "Lively Wallpaper"), ("LOCAL", "Packages/*TranslucentTB*/RoamingState")], outside: &["**/Logs", "**/Cache"], to_close: &["flow.launcher.exe", "lively.exe"] },
    Rule { id: "fonts", cat: Look, name: "Fonts you installed", desc: "Only the ones for your account", places: &[("LOCAL", "Microsoft/Windows/Fonts")], outside: &[], to_close: &[] },
    Rule { id: "keys", cat: Secret, name: "Terminal keys and logins", desc: "=SSH, AWS, Azure, Google Cloud, Kubernetes, Docker, npm, GitHub, rclone", places: &[("HOME", ".ssh"), ("HOME", ".aws"), ("HOME", ".azure"), ("HOME", ".kube"), ("HOME", ".gnupg"), ("HOME", ".npmrc"), ("HOME", ".docker/config.json"), ("ROAMING", "gcloud"), ("ROAMING", "gnupg"), ("ROAMING", "GitHub CLI"), ("ROAMING", "rclone"), ("HOME", ".config/rclone")], outside: &[], to_close: &[] },
    Rule { id: "vscode", cat: Config, name: "=VS Code", desc: "Settings, shortcuts, snippets and local history", places: &[("ROAMING", "Code/User")], outside: &["workspaceStorage"], to_close: &["code.exe"] },
    Rule { id: "terminal", cat: Config, name: "=Terminal, PowerShell, Git", desc: "Profiles, settings and aliases", places: &[("LOCAL", "Packages/Microsoft.WindowsTerminal*/LocalState"), ("DOCUMENTS", "WindowsPowerShell"), ("DOCUMENTS", "PowerShell"), ("HOME", ".gitconfig"), ("HOME", ".config/git"), ("HOME", ".wslconfig"), ("LOCAL", "warp/Warp/data")], outside: &["Modules"], to_close: &[] },
    Rule { id: "blender", cat: Config, name: "=Blender", desc: "Preferences, shortcuts and add-ons", places: &[("ROAMING", "Blender Foundation")], outside: &[], to_close: &["blender.exe"] },
    Rule { id: "engines", cat: Config, name: "=Unity, Godot", desc: "Editor preferences", places: &[("ROAMING", "Unity"), ("ROAMING", "UnityHub"), ("ROAMING", "Godot")], outside: &["Asset Store-5.x"], to_close: &["unity.exe", "unity hub.exe"] },
    Rule { id: "obs", cat: Config, name: "=OBS Studio", desc: "Scenes, profiles and plugins", places: &[("ROAMING", "obs-studio")], outside: &["logs", "crashes", "updates"], to_close: &["obs64.exe"] },
    Rule { id: "obsidian", cat: Config, name: "=Obsidian", desc: "List of vaults and settings. The notes stay in your folders", places: &[("ROAMING", "obsidian")], outside: &["*.asar"], to_close: &["obsidian.exe"] },
    Rule { id: "telegram", cat: Config, name: "=Telegram", desc: "Open session and settings", places: &[("ROAMING", "Telegram Desktop/tdata")], outside: &["user_data*", "emoji", "dumps"], to_close: &["telegram.exe"] },
    Rule { id: "utilities", cat: Config, name: "=Notepad++, qBittorrent, VLC", desc: "Settings and lists", places: &[("ROAMING", "Notepad++"), ("ROAMING", "qBittorrent"), ("LOCAL", "qBittorrent"), ("ROAMING", "vlc")], outside: &["logs", "crashdumps"], to_close: &["qbittorrent.exe", "notepad++.exe"] },
    Rule { id: "afterburner", cat: Config, name: "=MSI Afterburner", desc: "Clock and fan profiles", places: &[("PF86", "MSI Afterburner/Profiles")], outside: &[], to_close: &[] },
    Rule { id: "saves", cat: Game, name: "Game saves", desc: "=Saved Games, My Games, LocalLow", places: &[("HOME", "Saved Games"), ("DOCUMENTS", "My Games"), ("LOCALLOW", "")], outside: &["Microsoft", "NVIDIA", "Temp", "Unity", "webviewdata", "**/Player*.log"], to_close: &[] },
    Rule { id: "steam", cat: Game, name: "=Steam", desc: "Per-account settings and screenshots", places: &[("PF86", "Steam/userdata")], outside: &[], to_close: &["steam.exe"] },
];

fn from_rules(l: &KnownFolders) -> Vec<Item> {
    RULES
        .iter()
        .filter_map(|r| {
            let mut i = Item::new(r.id, r.cat, r.name, r.desc);
            i.roots = r.places.iter().flat_map(|(b, p)| expand_path(&l.folder(b), p)).filter(|p| fs::symlink_metadata(p).is_ok_and(|m| !m.file_type().is_symlink())).collect();
            // Smooth is portable: without the executable, the settings come back and the bar does not.
            if r.id == "smooth" && !i.roots.is_empty() {
                i.roots.extend(look::executable(l, "smooth.exe"));
            }
            i.outside = r.outside.iter().map(|s| s.to_string()).collect();
            if matches!(r.cat, Browser) || matches!(r.id, "claude-app" | "codex-app" | "opencode" | "cursor" | "windsurf" | "obsidian") {
                i.outside.extend(CACHES.iter().map(|s| s.to_string()));
            }
            i.to_close = r.to_close.iter().map(|s| s.to_string()).collect();
            i.measured = r.cat != Secret;
            (!i.roots.is_empty()).then_some(i)
        })
        .collect()
}

/// Marks a text for the translation test; `Item::new` does the translating.
#[allow(non_snake_case)]
const fn T(s: &'static str) -> &'static str {
    s
}

/// A folder at least this big gets its own row; smaller ones go together.
const OWN_ROW: u64 = 500 << 20;
const LEAVE_OUT: &[&str] = &["**/node_modules", "**/.venv", "**/__pycache__", "desktop.ini"];
const WINDOWS_FOLDERS: &[&str] = &["windows", "windows.old", "program files", "program files (x86)", "programdata", "users", "perflogs", "recovery", "$recycle.bin", "system volume information", "intel", "amd", "nvidia", "drivers", "inetpub", "onedrivetemp", "msocache", "$windows.~bt", "$windows.~ws", "$winreagent"];

fn personal(l: &KnownFolders, prog: &Progress) -> Vec<Item> {
    let win = system::disk(&l.folder("SYSTEM"));
    let known_ones = [("DESKTOP", T("Desktop")), ("DOCUMENTS", T("Documents")), ("DOWNLOADS", T("Downloads")), ("PICTURES", T("Pictures")), ("VIDEOS", T("Videos")), ("MUSIC", T("Music"))];
    let mut v: Vec<Item> = known_ones
        .par_iter()
        .flat_map(|(key, name)| {
            let base = l.folder(key);
            // A folder moved to another drive is not erased by formatting.
            if system::disk(&base) != win {
                return vec![];
            }
            let children: Vec<PathBuf> = fs::read_dir(&base).into_iter().flatten().flatten().filter(|e| e.file_type().is_ok_and(|t| !t.is_symlink())).map(|e| e.path()).collect();
            let rules: Vec<String> = LEAVE_OUT.iter().map(|s| s.to_string()).collect();
            let measured_ones: Vec<(PathBuf, (u64, u64))> = children.into_par_iter().map(|p| { let m = measure(&p, &rules, prog); (p, m) }).collect();
            let mut rest = Item::new(&format!("folder-{}", key.to_lowercase()), Personal, name, "");
            rest.outside = rules.clone();
            let mut out = vec![];
            for (p, (b, n)) in measured_ones {
                let f = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
                // Already covered by Settings and Games.
                if *key == "DOCUMENTS" && ["windowspowershell", "powershell", "my games"].contains(&f.to_lowercase().as_str()) || f.eq_ignore_ascii_case("desktop.ini") {
                    continue;
                }
                if b >= OWN_ROW && p.is_dir() {
                    let mut i = Item::new(&format!("{}/{}", rest.id, f.to_lowercase()), Personal, "=", name);
                    i.name = f;
                    (i.bytes, i.files, i.roots, i.outside) = (b, n, vec![p], rules.clone());
                    out.push(i);
                } else {
                    rest.bytes += b;
                    rest.files += n;
                    rest.roots.push(p);
                }
            }
            rest.desc = if out.is_empty() { t("The whole folder").into() } else { t("The rest of the folder").into() };
            if rest.files > 0 {
                out.push(rest);
            }
            out
        })
        .collect();

    let mut loose_folders = Item::new("loose", Personal, "=", T("Created right at the root of the disk"));
    loose_folders.name = tf("Loose folders in {0}", &[&format!("{win}\\")]);
    loose_folders.outside = LEAVE_OUT.iter().map(|s| s.to_string()).collect();
    for e in fs::read_dir(l.folder("SYSTEM")).into_iter().flatten().flatten() {
        use std::os::windows::fs::MetadataExt;
        let Ok(m) = e.metadata() else { continue };
        let name = e.file_name().to_string_lossy().to_lowercase();
        if m.is_dir() && m.file_attributes() & 0x4 == 0 && !WINDOWS_FOLDERS.contains(&name.as_str()) && name != "wsl" {
            let (b, n) = measure(&e.path(), &loose_folders.outside, prog);
            if n > 0 {
                loose_folders.bytes += b;
                loose_folders.files += n;
                loose_folders.roots.push(e.path());
            }
        }
    }
    if !loose_folders.roots.is_empty() {
        v.push(loose_folders);
    }
    v.sort_by_key(|i| std::cmp::Reverse(i.bytes));
    v
}

fn wsl(l: &KnownFolders) -> Vec<Item> {
    let win = system::disk(&l.folder("SYSTEM"));
    system::wsl_disks()
        .into_iter()
        .filter(|(_, p)| system::disk(p) == win)
        .map(|(n, p)| {
            let mut i = Item::new(&format!("wsl-{}", n.to_lowercase()), Config, "=", T("The entire Linux system"));
            i.name = format!("WSL: {n}");
            i.roots = vec![p.join("ext4.vhdx")];
            i.to_close = vec!["vmmemwsl.exe".into(), "vmmem.exe".into()];
            i.warnings.push(t("Run `wsl --shutdown` before saving. On the way back, reconnect with `wsl --import-in-place`.").into());
            i
        })
        .filter(|i| i.roots[0].exists())
        .collect()
}

/// A program that is not in the list has settings too: gathers what is left in AppData\Roaming.
fn others(l: &KnownFolders, already: &[Item]) -> Option<Item> {
    const CEILING: u64 = 300 << 20;
    let mut i = Item::new("other-programs", Config, T("Settings of other programs"), T("AppData folders the app does not know, up to 300 MB each"));
    i.outside = CACHES.iter().chain(&["**/logs", "**/node_modules"]).map(|s| s.to_string()).collect();
    let base = l.folder("ROAMING");
    let prog = Progress::default();
    let mut v: Vec<(PathBuf, u64, u64)> = fs::read_dir(&base)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.path())
        .filter(|p| {
            let n = p.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
            !["microsoft", "npm", "npm-cache", "uv", "python", "nvidia", "discord", "discordcanary", "discordptb"].contains(&n.as_str()) && !already.iter().flat_map(|i| &i.roots).any(|r| r.starts_with(p))
        })
        .collect::<Vec<_>>()
        .into_par_iter()
        .map(|p| {
            let (b, n) = measure(&p, &i.outside, &prog);
            (p, b, n)
        })
        .filter(|x| x.2 > 0 && x.1 <= CEILING)
        .collect();
    v.sort();
    for (p, b, n) in v {
        i.roots.push(p);
        i.bytes += b;
        i.files += n;
    }
    (!i.roots.is_empty()).then_some(i)
}

/// A folder picked by hand, from anywhere.
pub fn extra(p: &Path, l: &KnownFolders) -> Item {
    let mut i = Item::new(&format!("extra/{}", p.display().to_string().to_lowercase()), Personal, "=", T("Added by you"));
    i.name = p.file_name().unwrap_or(p.as_os_str()).to_string_lossy().into();
    i.outside = LEAVE_OUT.iter().map(|s| s.to_string()).collect();
    i.roots = vec![p.to_path_buf()];
    (i.bytes, i.files) = measure(p, &i.outside, &Progress::default());
    warnings::of_item(&mut i, l);
    i
}

fn generated(id: &str, cat: Category, name: &'static str, desc: &'static str) -> Item {
    let mut i = Item::new(id, cat, name, desc);
    i.generated = true;
    i
}

/// Finds everything. Only reads names, sizes and dates, except for the few settings files used by the warnings.
pub fn analyze(l: &KnownFolders, prog: &Progress) -> Vec<Item> {
    prog.say(t("Looking for programs and folders"));
    let mut v = from_rules(l);
    v.extend(wsl(l));
    v.extend(others(l, &v));
    let mut p = Item::new("portable", Config, T("Portable programs that start with Windows"), T("The executables you downloaded and kept in a folder"));
    p.roots = look::portable(l);
    p.roots.retain(|r| !v.iter().any(|i| i.roots.contains(r)));
    if !p.roots.is_empty() {
        v.push(p);
    }
    v.par_iter_mut().filter(|i| i.measured && i.bytes == 0).for_each(|i| {
        for r in &i.roots {
            let (b, n) = measure(r, &i.outside, prog);
            i.bytes += b;
            i.files += n;
        }
    });
    v.retain(|i| !i.measured || i.files > 0);
    prog.say(t("Measuring your personal files"));
    v.extend(personal(l, prog));
    v.push(generated(look::ID, Look, T("Windows look"), T("Wallpaper, icon positions, taskbar, Start, colors, cursor and monitors")));
    v.push(generated("windows", Config, T("Windows settings"), T("PATH, variables, scheduled tasks and startup programs")));
    v.push(generated("programs", Programs, T("Installed programs"), T("Name and version of each one, with VS Code extensions and npm packages")));
    prog.say(t("Checking the warnings"));
    v.par_iter_mut().for_each(|i| warnings::of_item(i, l));
    v.sort_by_key(|i| (i.cat, std::cmp::Reverse(i.bytes)));
    v
}

/// A made-up PC, so the screenshots do not show anyone's. Does not read the disk.
#[cfg(feature = "screenshots")]
pub fn example() -> Vec<Item> {
    const MB: u64 = 1 << 20;
    let home = Path::new(r"C:\Users\alex");
    let l = KnownFolders::with_home(home);
    let mb = [("claude-code", 6_300), ("codex", 2_900), ("cursor", 1_450), ("gemini", 610), ("local-ai", 38), ("chrome", 5_200), ("firefox", 940), ("windhawk", 21), ("rainmeter", 164), ("powertoys", 3), ("fonts", 87), ("keys", 0), ("vscode", 212), ("terminal", 6), ("blender", 430), ("obs", 58), ("saves", 3_700), ("steam", 520)];
    let mut v: Vec<Item> = mb
        .iter()
        .map(|(id, mb)| {
            let r = RULES.iter().find(|r| r.id == *id).unwrap();
            let mut i = Item::new(r.id, r.cat, r.name, r.desc);
            i.roots = vec![home.join(r.places[0].1.replace('/', "\\").replace('*', ""))];
            i.to_close = r.to_close.iter().map(|s| s.to_string()).collect();
            (i.bytes, i.files, i.measured) = (mb * MB, 1, r.cat != Secret);
            i
        })
        .collect();
    for (id, name, mb) in [("documents", T("Documents"), 8_400), ("desktop", T("Desktop"), 1_900), ("pictures", T("Pictures"), 12_600)] {
        let mut i = Item::new(&format!("folder-{id}"), Personal, name, T("The whole folder"));
        (i.bytes, i.files) = (mb * MB, 1);
        v.push(i);
    }
    v.push(generated(look::ID, Look, T("Windows look"), T("Wallpaper, icon positions, taskbar, Start, colors, cursor and monitors")));
    v.push(generated("windows", Config, T("Windows settings"), T("PATH, variables, scheduled tasks and startup programs")));
    v.push(generated("programs", Programs, T("Installed programs"), T("Name and version of each one, with VS Code extensions and npm packages")));
    v.iter_mut().for_each(|i| warnings::of_item(i, &l));
    v.sort_by_key(|i| (i.cat, std::cmp::Reverse(i.bytes)));
    v
}

pub fn exists(p: &Path) -> bool {
    fs::symlink_metadata(p).is_ok()
}
