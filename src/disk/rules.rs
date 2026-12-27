//! Turns what the scan found into items with a verdict and a reason.
use super::scan::*;
use super::*;
use crate::{Progress, size_text};
use rayon::prelude::*;
use std::fs;
use windows_sys::Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives};
use windows_sys::Win32::UI::Shell::{SHQUERYRBINFO, SHQueryRecycleBinW};

pub const TEMP_DAYS: i64 = 7;

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

#[derive(Clone, Default)]
pub struct Disk {
    pub root: String,
    pub total: u64,
    pub free: u64,
}

/// Fixed drives (C:\, D:\ and any others).
pub fn disks() -> Vec<Disk> {
    let bits = unsafe { GetLogicalDrives() };
    (0..26u8)
        .filter(|i| bits & (1 << i) != 0)
        .map(|i| format!("{}:\\", (b'A' + i) as char))
        .filter(|r| unsafe { GetDriveTypeW(wide(r).as_ptr()) } == 3)
        .map(|root| {
            let (mut free, mut total) = (0, 0);
            unsafe { GetDiskFreeSpaceExW(wide(&root).as_ptr(), &mut free, &mut total, std::ptr::null_mut()) };
            Disk { root, total, free }
        })
        .filter(|d| d.total > 0)
        .collect()
}

fn item(cat: Category, verdict: Verdict, path: &Path, size: u64, reason: impl Into<String>, action: Action) -> Item {
    Item {
        id: key(path),
        name: path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.display().to_string()),
        paths: vec![path.to_path_buf()],
        size,
        last_used: None,
        cat,
        verdict,
        reason: reason.into(),
        details: vec![],
        action,
        kept: None,
    }
}

pub fn activity(path: &Path, worktree: bool, newest: i64) -> i64 {
    let gd = if worktree { git::git_dir(path) } else { Some(path.join(".git")) };
    newest.max(gd.map(|g| git::last_action(&g)).unwrap_or(0))
}

/// Verdict for a worktree, based on git. Runs again at the moment of deleting.
pub fn judge_worktree(path: &Path, last_used: i64, days: i64) -> (Verdict, String, Vec<String>, Action) {
    use Verdict::*;
    let Some(gd) = git::git_dir(path) else {
        return (Review, t("Worktree with a broken .git file, so git cannot check it").into(), vec![], Action::RecycleBin);
    };
    if !gd.exists() {
        return (Review, t("Orphan worktree: the main repository no longer knows it, so git cannot check it").into(), vec![], Action::RecycleBin);
    }
    if days_since(last_used) < days {
        return (DontTouch, t("Worktree in use").into(), vec![], Action::Nothing);
    }
    let (Some(main_repo), Some(f)) = (git::main_repo(&gd), git::facts(path, true)) else {
        return (Review, t("Git did not respond. Check first").into(), vec![], Action::RecycleBin);
    };
    let mut d = vec![format!("Branch: {}", f.branch.as_deref().unwrap_or("HEAD")), tf("Main repository: {0}", &[&main_repo.display()])];
    if f.locked {
        return (DontTouch, t("Worktree locked on purpose (git worktree lock)").into(), d, Action::Nothing);
    }
    let mut issues = vec![];
    if f.dirty > 0 {
        issues.push(tf("uncommitted files: {0}", &[&f.dirty]));
    }
    if !f.merged {
        if f.branch.is_none() && f.unpushed > 0 {
            issues.push(tf("commits outside any branch: {0}", &[&f.unpushed]));
        } else if f.unpushed > 0 {
            issues.push(tf("unmerged branch, unpushed commits: {0}", &[&f.unpushed]));
        } else {
            issues.push(t("unmerged branch, but already pushed to the remote").into());
        }
    }
    if !f.ignored.is_empty() {
        let list = f.ignored.iter().take(6).cloned().collect::<Vec<_>>().join(", ");
        issues.push(tf("files that git ignores and that won't come back: {0}", &[&list]));
    }
    if issues.is_empty() {
        d.push(t("Everything here is already on the main branch.").into());
        (Delete, t("Idle worktree, already merged and with nothing pending").into(), d, Action::Worktree { main_repo })
    } else {
        (Review, tf("Idle worktree, but it has {0}", &[&issues.join("; ")]), d, Action::RecycleBin)
    }
}

fn judge_project(path: &Path, size: u64, last_used: i64, days: i64, with_git: bool) -> Item {
    let mut i = item(Category::Project, Verdict::DontTouch, path, size, t("Project in use"), Action::Nothing);
    i.last_used = Some(last_used);
    if days_since(last_used) < days {
        return i;
    }
    i.verdict = Verdict::Review;
    i.action = Action::RecycleBin;
    if !with_git {
        i.reason = t("Idle project without git. This may be the only copy").into();
        return i;
    }
    let Some(f) = git::facts(path, false) else {
        i.reason = t("Git did not respond. Check first").into();
        return i;
    };
    if f.worktrees > 0 {
        i.verdict = Verdict::DontTouch;
        i.action = Action::Nothing;
        i.reason = tf("Main repository of other worktrees ({0}). Deleting it breaks them all", &[&f.worktrees]);
        return i;
    }
    let mut at_risk = vec![];
    if f.dirty > 0 {
        at_risk.push(tf("uncommitted files: {0}", &[&f.dirty]));
    }
    if !f.remote {
        at_risk.push(t("no remote, exists only on this PC").into());
    } else if f.unpushed > 0 {
        at_risk.push(tf("unpushed commits: {0}", &[&f.unpushed]));
    }
    if f.stored > 0 {
        at_risk.push(tf("stashes: {0}", &[&f.stored]));
    }
    if !f.ignored.is_empty() {
        i.details.push(tf("Ignored by git: {0}", &[&f.ignored.iter().take(8).cloned().collect::<Vec<_>>().join(", ")]));
    }
    i.reason = if at_risk.is_empty() {
        t("Idle project. The commits are on the remote and it can be cloned again").into()
    } else {
        tf("Idle project, but it has {0}", &[&at_risk.join("; ")])
    };
    i
}

const CRASH_REPORTS: &str = "Crash reports";

/// (fixed name, name on screen, folders, comes back painlessly by itself)
fn caches() -> Vec<(String, String, Vec<PathBuf>, bool)> {
    let home = home();
    let local = home.join("AppData/Local");
    let roam = home.join("AppData/Roaming");
    let mut v: Vec<(String, String, Vec<PathBuf>, bool)> = vec![];
    let mut put = |p: PathBuf, id: String, name: String, ok: bool| match v.iter_mut().find(|x| x.0 == id) {
        Some(x) => x.2.push(p),
        None => v.push((id, name, vec![p], ok)),
    };
    let cache = |app: &str| (format!("{app} cache"), tf("{0} cache", &[&app]));
    // One folder per item: with two, the parent folder would show up again as a "large folder".
    for (p, app) in [
        (local.join("npm-cache"), "npm"),
        (local.join("pip/cache"), "pip"),
        (local.join("uv/cache"), "uv"),
        (local.join("Yarn/Cache"), "Yarn"),
        (local.join("pnpm-cache"), "pnpm"),
        (home.join(".cargo/registry/cache"), "Cargo"),
        (home.join(".cargo/registry/src"), "Cargo (src)"),
        (home.join(".cargo/git/checkouts"), "Cargo (git)"),
        (home.join(".nuget/packages"), "NuGet"),
        (local.join("NuGet/v3-cache"), "NuGet (v3)"),
        (home.join(".gradle/caches"), "Gradle"),
        (local.join("go-build"), "Go"),
        (local.join("Unity/cache"), "Unity"),
    ] {
        let (id, name) = cache(app);
        put(p, id, name, true);
    }
    for (p, n) in [(local.join("UnrealEngine/Common/DerivedDataCache"), "Shaders Unreal"), (local.join("D3DSCache"), "Shaders DirectX"), (local.join("NVIDIA/DXCache"), "Shaders NVIDIA (DX)"), (local.join("NVIDIA/GLCache"), "Shaders NVIDIA (GL)")] {
        put(p, n.into(), n.into(), true);
    }
    put(local.join("CrashDumps"), CRASH_REPORTS.into(), t("Crash reports").into(), true);
    put(local.join("ms-playwright"), "Playwright".into(), tf("{0} browsers", &[&"Playwright"]), false);
    put(home.join(".cache/puppeteer"), "Puppeteer".into(), tf("{0} browsers", &[&"Puppeteer"]), false);
    put(home.join(".cache/huggingface"), "Hugging Face".into(), tf("{0} models", &[&"Hugging Face"]), false);
    put(home.join(".ollama/models"), "Ollama".into(), tf("{0} models", &[&"Ollama"]), false);
    for (dir, app) in [
        (roam.join("discord"), "Discord"),
        (roam.join("Code"), "VS Code"),
        (roam.join("Cursor"), "Cursor"),
        (roam.join("Slack"), "Slack"),
    ] {
        for c in ["Cache", "Code Cache", "GPUCache", "CachedData", "CachedExtensionVSIXs"] {
            put(dir.join(c), cache(app).0, cache(app).1, true);
        }
    }
    for (dir, app) in [
        (local.join("Google/Chrome/User Data"), "Chrome"),
        (local.join("BraveSoftware/Brave-Browser/User Data"), "Brave"),
        (local.join("Microsoft/Edge/User Data"), "Edge"),
    ] {
        for profile in fs::read_dir(&dir).into_iter().flatten().flatten().filter(|e| e.path().join("Preferences").exists()) {
            for c in ["Cache", "Code Cache", "GPUCache"] {
                put(profile.path().join(c), cache(app).0, cache(app).1, true);
            }
        }
    }
    for profile in fs::read_dir(local.join("Mozilla/Firefox/Profiles")).into_iter().flatten().flatten() {
        put(profile.path().join("cache2"), cache("Firefox").0, cache("Firefox").1, true);
    }
    v
}

fn cache_items() -> Vec<Item> {
    caches()
        .into_par_iter()
        .filter_map(|(id, name, folders, back)| {
            let (mut bytes, mut newest, mut ps) = (0, 0, vec![]);
            for p in folders {
                // `components` normalizes the slashes.
                let p: PathBuf = p.components().collect();
                if !fs::symlink_metadata(&p).is_ok_and(|m| m.is_dir() && !m.is_symlink()) {
                    continue;
                }
                let (a, b) = measure_what_it_can(&p);
                bytes += a;
                newest = newest.max(b);
                ps.push(p);
            }
            if bytes < 20 * MB {
                return None;
            }
            let (verdict, reason, action) = if back {
                (Verdict::Delete, t("The program rebuilds it on its own when needed"), Action::Direct)
            } else {
                (Verdict::Review, t("Can be downloaded again, but it is a large download. Delete it if you don't use it"), Action::RecycleBin)
            };
            let reason = if name == t(CRASH_REPORTS) { t("Records of programs that crashed. Only useful to investigate the error") } else { reason };
            let mut i = item(Category::Cache, verdict, &ps[0], bytes, reason, action);
            if ps.len() > 1 {
                i.id = format!("cache:{id}");
                i.details = vec![t("Close the program first, or part of the cache will stay.").into()];
            }
            i.paths = ps;
            i.name = name;
            i.last_used = Some(newest);
            Some(i)
        })
        .collect()
}

/// Name made up by an installer or program: `t5255wbc.rj2`, `tmpab12`, `{GUID}`.
fn random_name(n: &str) -> bool {
    let n = n.to_lowercase();
    let (base, ext) = n.split_once('.').unwrap_or((&n, ""));
    let alnum = |s: &str| s.chars().all(|c| c.is_ascii_alphanumeric());
    (base.len() == 8 && alnum(base) && matches!(ext.len(), 0 | 3) && alnum(ext)) || n.starts_with("tmp") || n.starts_with('{') || n.starts_with('.')
}

fn has_git(p: &Path, depth: u8) -> bool {
    p.join(".git").exists()
        || (depth > 0
            && fs::read_dir(p).into_iter().flatten().flatten().any(|e| e.file_type().is_ok_and(|t| t.is_dir()) && has_git(&e.path(), depth - 1)))
}

pub fn temporaries(temp: &Path) -> Vec<Item> {
    let old_ones: Vec<(PathBuf, u64, bool)> = fs::read_dir(temp)
        .into_iter()
        .flatten()
        .flatten()
        .collect::<Vec<_>>()
        .into_par_iter()
        .filter_map(|e| {
            let p = e.path();
            if fs::symlink_metadata(&p).ok()?.is_symlink() {
                return None;
            }
            let (t, newest) = measure(&p)?;
            let git = days_since(newest) >= TEMP_DAYS && has_git(&p, 3);
            (days_since(newest) >= TEMP_DAYS).then_some((p, t, git))
        })
        .collect();
    let mut v = vec![];
    let mut gather = |ps: Vec<&(PathBuf, u64, bool)>, id: &str, name: &str, verdict, reason: String, action| {
        if !ps.is_empty() {
            let mut i = item(Category::Temporary, verdict, temp, ps.iter().map(|p| p.1).sum(), reason, action);
            i.id = format!("{id}:{}", key(temp));
            i.name = name.into();
            i.paths = ps.into_iter().map(|p| p.0.clone()).collect();
            v.push(i);
        }
    };
    // Something large with a name chosen by a person may be work forgotten in Temp.
    let by_a_person = |p: &(PathBuf, u64, bool)| !p.2 && p.1 >= 20 * MB && !random_name(&p.0.file_name().unwrap_or_default().to_string_lossy());
    gather(
        old_ones.iter().filter(|p| !p.2 && !by_a_person(p)).collect(),
        "temporaries",
        t("Old temporary files"),
        Verdict::Delete,
        tf("Nothing has touched them for more than {0} days", &[&TEMP_DAYS]),
        Action::Direct,
    );
    gather(
        old_ones.iter().filter(|p| p.2).collect(),
        "temporaries-git",
        t("Temporary files with a git repository"),
        Verdict::Review,
        t("Idle in the temp folder, but with a repository inside. Check that it isn't your work").into(),
        Action::RecycleBin,
    );
    for (p, bytes, _) in old_ones.iter().filter(|p| by_a_person(p)) {
        v.push(item(Category::Temporary, Verdict::Review, p, *bytes, t("It is in the temp folder and idle, but the name looks chosen by a person. Check first"), Action::RecycleBin));
    }
    v
}

pub fn bin_usage(root: &str) -> (u64, u64) {
    let mut q = SHQUERYRBINFO { cbSize: size_of::<SHQUERYRBINFO>() as u32, ..Default::default() };
    match unsafe { SHQueryRecycleBinW(wide(root).as_ptr(), &mut q) } {
        0 => (q.i64Size as u64, q.i64NumItems as u64),
        _ => (0, 0),
    }
}

fn recycle_bin(root: &str) -> Option<Item> {
    let (t, n) = bin_usage(root);
    if n == 0 {
        return None;
    }
    let mut newest = 0;
    for sid in fs::read_dir(format!("{root}$Recycle.Bin")).ok()?.flatten() {
        for e in fs::read_dir(sid.path()).into_iter().flatten().flatten() {
            if e.file_name().to_string_lossy().starts_with("$I") {
                newest = newest.max(e.metadata().ok().and_then(|m| m.modified().ok()).map(seconds).unwrap_or(0));
            }
        }
    }
    let (verdict, reason) = if days_since(newest) >= 30 {
        (Verdict::Delete, tf("{0} items. Nothing was thrown away in the last 30 days", &[&n]))
    } else {
        (Verdict::Review, tf("{0} items. Emptying it removes the chance to undo", &[&n]))
    };
    let mut i = item(Category::RecycleBin, verdict, Path::new(root), t, reason, Action::EmptyBin { disk: root.into() });
    i.id = format!("bin:{}", root.to_lowercase());
    i.name = tf("Recycle Bin ({0})", &[&&root[..2]]);
    i.last_used = Some(newest);
    i.paths.clear();
    Some(i)
}

fn from_windows() -> Vec<Item> {
    let win = PathBuf::from(std::env::var("SystemRoot").unwrap_or("C:\\Windows".into()));
    let root = win.parent().unwrap_or(&win).to_path_buf();
    [
        (win.join("SoftwareDistribution").join("Download"), t("Windows Update downloads")),
        (win.join("Temp"), t("Windows temporary files")),
        (root.join("Windows.old"), t("Previous version of Windows")),
    ]
    .into_iter()
    .filter_map(|(p, name)| {
        let (bytes, _) = measure(&p)?;
        if bytes < 200 * MB {
            return None;
        }
        let action = Action::Open { command: "ms-settings:storagesense".into() };
        let mut i = item(Category::Windows, Verdict::Review, &p, bytes, t("Windows itself is the one that cleans this safely"), action);
        i.name = name.into();
        Some(i)
    })
    .collect()
}

fn program_items(list: Vec<programs::Program>, trees: &[Folder], projects: &[String]) -> Vec<Item> {
    let mut v = vec![];
    let local_paths: Vec<String> = list.iter().filter_map(|p| p.local.as_deref().map(key)).collect();
    for p in list {
        let k = p.local.as_deref().map(key);
        let has_project = k.as_ref().is_some_and(|k| projects.iter().any(|x| inside(x, k)));
        // A program installed in a generic folder does not account for that folder's whole size.
        let has_other = k.as_ref().is_some_and(|k| local_paths.iter().any(|x| x != k && inside(x, k)));
        let measured = if has_project || has_other { None } else { p.local.as_deref().and_then(|l| trees.iter().find_map(|a| a.locate(l))).map(|d| d.size) };
        let bytes = measured.unwrap_or(p.size);
        if bytes < 100 * MB {
            continue;
        }
        let mut i = item(
            if p.game { Category::Game } else { Category::Program },
            Verdict::Review,
            p.local.as_deref().unwrap_or(Path::new("")),
            bytes,
            if p.last_used.is_some() { t("Leaves through the official uninstaller") } else { t("No record of when it was last opened. Leaves through the official uninstaller") },
            Action::Open { command: p.uninstall },
        );
        if has_project {
            i.verdict = Verdict::DontTouch;
            i.action = Action::Nothing;
            i.reason = t("The install folder has projects of yours inside, and the uninstaller may take everything with it").into();
        }
        i.id = p.id;
        i.name = p.name;
        i.last_used = p.last_used;
        if p.local.is_none() {
            i.paths.clear();
        }
        v.push(i);
    }
    v
}

/// Personal, system and credential folders: never removed whole, nor any folder above them.
pub fn untouchable() -> Vec<String> {
    let home = home();
    let mut v: Vec<PathBuf> = ["ProgramFiles", "ProgramFiles(x86)", "ProgramData", "SystemRoot", "PUBLIC"]
        .iter()
        .filter_map(|e| std::env::var(e).ok())
        .map(PathBuf::from)
        .collect();
    for d in [
        "Desktop", "Documents", "Downloads", "Pictures", "Videos", "Music", "OneDrive", "Saved Games", "AppData", "AppData/Local",
        "AppData/LocalLow", "AppData/Roaming", "AppData/Local/Programs", "AppData/Local/Packages", "AppData/Local/Microsoft",
        "AppData/Roaming/Microsoft", "AppData/Local/Temp",
    ] {
        v.push(home.join(d));
    }
    v.push(home);
    v.iter().map(|p| key(p)).collect()
}

/// Neither these nor anything inside them.
pub fn vaults() -> Vec<String> {
    let home = home();
    let mut v: Vec<String> = [".ssh", ".aws", ".gnupg", ".claude", ".codex", ".ai-memory", ".unwipe", ".config"].iter().map(|d| key(&home.join(d))).collect();
    // Other Claude, Codex and Gemini accounts.
    for (dir, their_home) in [(home.clone(), true), (home.join("AppData/Local"), false), (home.join("AppData/Roaming"), false)] {
        for e in fs::read_dir(dir).into_iter().flatten().flatten() {
            let n = e.file_name().to_string_lossy().to_lowercase();
            if if their_home { [".claude", ".codex", ".gemini", ".agents"].iter().any(|x| n.starts_with(x)) } else { n.contains("claude") } {
                v.push(key(&e.path()));
            }
        }
    }
    // Browser profiles hold passwords. Only their cache folders can go, one by one.
    v.push(key(&home.join("AppData/Roaming/Mozilla")));
    v.push(key(Path::new(&std::env::var("SystemRoot").unwrap_or("C:\\Windows".into()))));
    v
}

struct Big<'a> {
    covered_ones: &'a [(String, u64)],
    untouchable: Vec<String>,
    skip_names: Vec<String>,
    minimum: u64,
}

impl Big<'_> {
    fn rest(&self, k: &str, p: &Folder) -> u64 {
        // Only the outermost covered item counts, otherwise the same byte would be freed twice.
        let own: Vec<_> = self.covered_ones.iter().filter(|(c, _)| inside(c, k)).collect();
        let outside: u64 = own.iter().filter(|(c, _)| !own.iter().any(|(o, _)| o != c && inside(c, o))).map(|(_, t)| *t).sum();
        p.size.saturating_sub(outside)
    }

    fn locate<'p>(&self, p: &'p Folder, output: &mut Vec<&'p Folder>) {
        let k = key(&p.path);
        if self.skip_names.contains(&k) || self.covered_ones.iter().any(|(c, _)| inside(&k, c)) || self.rest(&k, p) < self.minimum {
            return;
        }
        let is_open = p.path.parent().is_none() || self.untouchable.iter().any(|i| inside(i, &k)) || self.covered_ones.iter().any(|(c, _)| inside(c, &k));
        let largest = p.child_folders.iter().max_by_key(|f| f.size);
        let concentrated = largest.is_some_and(|m| m.size * 10 >= p.size * 9);
        if is_open || (concentrated && !p.program) {
            for f in &p.child_folders {
                self.locate(f, output);
            }
        } else {
            output.push(p);
        }
    }
}

pub struct Analysis {
    pub items: Vec<Item>,
    pub denied: u64,
}

/// `None` if the user canceled: half a scan must not become a list of things to delete.
pub fn analyze(roots: &[PathBuf], system: bool, days: i64, prog: &Progress) -> Option<Analysis> {
    prog.say(t("Reading the disks"));
    let list = if system { programs::list() } else { vec![] };
    let mut outside = outside_project();
    // A program folder holds no projects of yours. The drive root (D:\\something) may, so it still counts.
    outside.extend(
        list
            .iter()
            .filter_map(|p| p.local.as_deref())
            .filter(|l| l.components().count() > 3 && !l.join(".git").exists() && !l.join("package.json").exists())
            .map(key),
    );
    let var = Scanner { prog, findings: Default::default(), outside, denied: Default::default() };
    let trees: Vec<Folder> = roots.par_iter().map(|r| var.disk(r)).collect();
    if prog.canceled() {
        return None;
    }
    let (findings, denied) = (var.findings.into_inner().unwrap(), var.denied.into_inner());

    prog.say(t("Checking projects and worktrees in git"));
    // (key, last activity)
    let mut projects: Vec<(String, i64)> = findings
        .iter()
        .filter_map(|a| match a {
            Finding::Git { path, worktree, newest, .. } => Some((key(path), activity(path, *worktree, *newest))),
            Finding::ProjectWithoutGit { path, newest, .. } => Some((key(path), *newest)),
            _ => None,
        })
        .collect();
    projects.sort_by_key(|p| std::cmp::Reverse(p.0.len()));
    let owner = |k: &str| projects.iter().find(|(p, _)| inside(k, p));
    let project_names: Vec<String> = projects.iter().map(|p| p.0.clone()).collect();

    let mut items: Vec<Item> = findings
        .par_iter()
        .filter_map(|a| match a {
            Finding::Regenerable { path, kind, right_one, size } if *size >= 10 * MB => {
                let last_used = match owner(&key(path)) {
                    Some((_, u)) => *u,
                    None => fs::read_dir(path.parent()?).ok()?.flatten().filter_map(|e| e.metadata().ok()).filter(|m| m.is_file()).filter_map(|m| m.modified().ok()).map(seconds).max().unwrap_or(0),
                };
                let old = days_since(last_used) >= days;
                let (verdict, reason, action) = match (old, right_one) {
                    (true, true) => (Verdict::Delete, tf("{0}. The project is idle", &[&t(kind)]), Action::Direct),
                    (true, false) => (Verdict::Review, tf("{0}. The project is idle, but I can't be sure everything can be downloaded again", &[&t(kind)]), Action::RecycleBin),
                    _ => (Verdict::DontTouch, tf("{0}. The project is in use", &[&t(kind)]), Action::Nothing),
                };
                let mut i = item(Category::Regenerable, verdict, path, *size, reason, action);
                let parent_path = path.parent().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                i.name = format!("{parent_path}\\{}", i.name);
                i.last_used = Some(last_used);
                Some(i)
            }
            Finding::Git { path, worktree, size, .. } => {
                let last_used = owner(&key(path))?.1;
                if *worktree {
                    if git::git_dir(path).is_none() && fs::read_to_string(path.join(".git")).is_ok_and(|t| t.contains("/modules/")) {
                        return None; // Submodule: part of the repository above.
                    }
                    let (verdict, reason, detail_rows, action) = judge_worktree(path, last_used, days);
                    let mut i = item(Category::Worktree, verdict, path, *size, reason, action);
                    i.details = detail_rows;
                    i.last_used = Some(last_used);
                    return Some(i);
                }
                (*size >= 5 * MB).then(|| judge_project(path, *size, last_used, days, true))
            }
            Finding::ProjectWithoutGit { path, size, newest } if *size >= 5 * MB => Some(judge_project(path, *size, *newest, days, false)),
            _ => None,
        })
        .collect();

    // A project that holds another one must not go whole without looking at the inner one.
    for i in items.iter_mut().filter(|i| i.cat == Category::Project && i.verdict == Verdict::Review) {
        let n = project_names.iter().filter(|p| **p != i.id && inside(p, &i.id)).count();
        if n > 0 {
            i.verdict = Verdict::DontTouch;
            i.action = Action::Nothing;
            i.reason = tf("Has other projects inside ({0}). Look at them one by one", &[&n]);
        }
    }

    if prog.canceled() {
        return None;
    }
    prog.say(t("Measuring project builds"));
    let outputs: Vec<Item> = projects
        .par_iter()
        .flat_map_iter(|(k, last_used)| {
            let Some(root) = trees.iter().find_map(|a| a.locate(Path::new(k))) else { return vec![] };
            let mut candidates: Vec<&Folder> = vec![];
            fn descend<'p>(p: &'p Folder, depth: u8, v: &mut Vec<&'p Folder>, to: &dyn Fn(&str) -> bool) {
                for f in &p.child_folders {
                    if f.size >= 300 * MB && depth > 0 && !to(&key(&f.path)) {
                        v.push(f);
                        descend(f, depth - 1, v, to);
                    }
                }
            }
            let lists: Vec<&String> = items.iter().filter(|i| i.cat == Category::Regenerable).map(|i| &i.id).collect();
            descend(root, 4, &mut candidates, &|c| c.ends_with("\\.git") || project_names.iter().any(|p| p == c) || lists.iter().any(|g| **g == c));
            let paths: Vec<PathBuf> = candidates.iter().map(|c| c.path.clone()).collect();
            let ign: Vec<String> = git::ignored(&root.path, &paths).iter().map(|p| key(p)).collect();
            candidates
                .into_iter()
                .filter(|c| {
                    let known = key(&c.path);
                    ign.contains(&known)
                        && !ign.iter().any(|o| *o != known && inside(&known, o))
                        && !project_names.iter().any(|p| inside(p, &known))
                })
                .map(|c| {
                    let reason = t("Ignored by git. Usually a build or render, check first");
                    let mut i = item(Category::ProjectOutput, Verdict::Review, &c.path, c.size, reason, Action::RecycleBin);
                    let parent_path = root.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    i.name = format!("{parent_path}\\{}", c.path.strip_prefix(&root.path).unwrap_or(&c.path).display());
                    i.last_used = Some(if c.newest > 0 { c.newest } else { *last_used });
                    i
                })
                .collect()
        })
        .collect();
    items.extend(outputs);

    if system {
        if prog.canceled() {
            return None;
        }
        prog.say(t("Looking at caches, programs and games"));
        let ((a, b), (c, d)) = rayon::join(
            || rayon::join(cache_items, || temporaries(&std::env::temp_dir())),
            || rayon::join(from_windows, || disks().iter().filter_map(|d| recycle_bin(&d.root)).collect::<Vec<_>>()),
        );
        items.extend([a, b, c, d].into_iter().flatten());
        items.extend(program_items(list, &trees, &project_names));
    }

    prog.say(t("Looking for large files and folders"));
    let backups: Vec<String> = findings.iter().filter_map(|a| if let Finding::Backup { path, .. } = a { Some(key(path)) } else { None }).collect();
    for a in &findings {
        if let Finding::Backup { path, size, date } = a {
            let mut i = item(Category::BigFolder, Verdict::DontTouch, path, *size, t("Backup made by Unwipe"), Action::Nothing);
            i.last_used = Some(*date);
            items.push(i);
        }
    }
    let bad_zone = outside_project();
    for a in &findings {
        let Finding::DiskFile { path, size, date } = a else { continue };
        let k = key(path);
        let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        if matches!(ext.as_str(), "vhdx" | "vhd" | "vmdk" | "vdi") {
            let mut i = item(Category::BigFile, Verdict::DontTouch, path, *size, t("Virtual machine or WSL disk. If you no longer use it, remove it through WSL, Hyper-V or VMware"), Action::Nothing);
            i.last_used = Some(*date);
            let parent_path = path.parent().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            i.name = format!("{parent_path}\\{}", i.name);
            items.push(i);
            continue;
        }
        let downloaded = k.contains("\\downloads\\") && days_since(*date) >= days;
        let drive_root = path.parent().is_some_and(|p| p.parent().is_none());
        if (*size < 500 * MB && !downloaded) || bad_zone.iter().any(|z| inside(&k, z)) || owner(&k).is_some() || backups.iter().any(|b| inside(&k, b)) || (drive_root && ext == "sys") || k.contains("\\steamapps\\") {
            continue;
        }
        let reason = if downloaded { t("Idle download") } else { t("Large file") };
        let mut i = item(Category::BigFile, Verdict::Review, path, *size, reason, Action::RecycleBin);
        i.last_used = Some(*date);
        items.push(i);
    }

    let covered_ones: Vec<(String, u64)> = items
        .iter()
        .filter(|i| i.paths.len() == 1)
        .map(|i| (key(&i.paths[0]), i.size))
        .collect();
    let home = home();
    let mut skip_names = vaults();
    skip_names.extend([std::env::temp_dir()].iter().map(|p| key(p)));
    skip_names.extend(["ProgramFiles", "ProgramFiles(x86)", "ProgramData"].iter().filter_map(|e| std::env::var(e).ok()).map(|s| key(Path::new(&s))));
    skip_names.push(key(&home.join("AppData/Local/Packages")));
    for d in [
        "AppData/Local/Microsoft", "AppData/Local/Mozilla", "AppData/Local/Google", "AppData/Local/BraveSoftware", "AppData/Local/Programs/Python",
        "AppData/Roaming/npm", ".vscode", ".rustup", ".cargo", ".dotnet",
    ] {
        skip_names.push(key(&home.join(d)));
    }
    let g = Big { covered_ones: &covered_ones, untouchable: untouchable(), skip_names, minimum: GB };
    let mut loose_folders = vec![];
    for a in &trees {
        g.locate(a, &mut loose_folders);
    }
    let appdata = key(&home.join("AppData"));
    for p in loose_folders {
        let app = inside(&key(&p.path), &appdata);
        let reason = if p.program {
            t("Has a program inside, with no registered uninstaller")
        } else if app { t("Data from a program I don't recognize. Check whose it is first") } else { t("Large folder that is neither a project nor a known cache") };
        let mut i = item(Category::BigFolder, Verdict::Review, &p.path, p.size, reason, Action::RecycleBin);
        i.last_used = (p.newest > 0).then_some(p.newest);
        let mut f: Vec<_> = p.child_folders.iter().collect();
        f.sort_by_key(|x| std::cmp::Reverse(x.size));
        i.details = f.iter().take(5).map(|x| format!("{}  {}", size_text(x.size), x.path.file_name().unwrap_or_default().to_string_lossy())).collect();
        items.push(i);
    }

    // What already goes along with a green worktree does not need to show up again.
    let whole_ones: Vec<String> = items.iter().filter(|i| i.cat == Category::Worktree && i.verdict == Verdict::Delete).map(|i| i.id.clone()).collect();
    items.retain(|i| !whole_ones.iter().any(|w| *w != i.id && inside(&i.id, w)));
    items.sort_by_key(|i| std::cmp::Reverse(i.size));
    (!prog.canceled()).then_some(Analysis { items, denied })
}
