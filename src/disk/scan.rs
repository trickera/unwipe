//! Walks the drives in parallel, without following links or junctions.
use super::*;
use crate::Progress;
#[allow(non_snake_case)]
const fn T(s: &'static str) -> &'static str {
    s
}
use rayon::prelude::*;
use std::collections::HashSet;
use std::fs;
use std::os::windows::fs::MetadataExt;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

const CLOUD_ONLY: u32 = 0x0040_0000 | 0x0004_0000 | 0x1000;
const MIN_KEPT: u64 = 50 * MB;

#[derive(Default, Clone, Debug)]
pub struct Folder {
    pub path: PathBuf,
    pub size: u64,
    /// Newest file, not counting generated ones, `.git` and nested repositories.
    pub newest: i64,
    /// Has an .exe directly in it.
    pub program: bool,
    /// Only the large subfolders are kept.
    pub child_folders: Vec<Folder>,
}

impl Folder {
    pub fn locate(&self, p: &Path) -> Option<&Folder> {
        let target = key(p);
        let mut at = self;
        loop {
            let k = key(&at.path);
            if k == target {
                return Some(at);
            }
            at = at.child_folders.iter().find(|f| inside(&target, &key(&f.path)))?;
        }
    }
}

#[derive(Clone, Debug)]
pub enum Finding {
    Regenerable { path: PathBuf, kind: &'static str, right_one: bool, size: u64 },
    Git { path: PathBuf, worktree: bool, size: u64, newest: i64 },
    ProjectWithoutGit { path: PathBuf, size: u64, newest: i64 },
    DiskFile { path: PathBuf, size: u64, date: i64 },
    /// Backup made by this app.
    Backup { path: PathBuf, size: u64, date: i64 },
}

#[derive(Clone, Copy)]
struct Ctx {
    /// Outside AppData, Program Files, Windows and settings folders.
    zone: bool,
    generated: bool,
    project: bool,
}

pub struct Scanner<'a> {
    pub prog: &'a Progress,
    pub findings: Mutex<Vec<Finding>>,
    /// Folders (as `key`) where projects are not looked for.
    pub outside: Vec<String>,
    /// Folders Windows did not allow opening.
    pub denied: AtomicU64,
}

pub fn outside_project() -> Vec<String> {
    let mut v: Vec<String> = ["ProgramFiles", "ProgramFiles(x86)", "ProgramData", "SystemRoot"]
        .iter()
        .filter_map(|e| std::env::var(e).ok())
        .map(|s| key(Path::new(&s)))
        .collect();
    let home = home();
    v.push(key(&home.join("AppData")));
    // .claude, .codex, .vscode, .cargo: programs and settings, not projects.
    if let Ok(rd) = fs::read_dir(&home) {
        for e in rd.flatten() {
            if e.file_name().to_string_lossy().starts_with('.') {
                v.push(key(&e.path()));
            }
        }
    }
    v
}

pub fn home() -> PathBuf {
    PathBuf::from(std::env::var("USERPROFILE").unwrap_or_else(|_| "C:\\".into()))
}

/// Tells whether `name`, inside a folder with those `siblings`, is something that can be generated again.
/// The second value is certainty: without it the item goes to review.
pub fn regenerable(parent_path: &Path, name: &str, siblings: &HashSet<String>, in_project: bool) -> Option<(&'static str, bool)> {
    let has = |n: &str| siblings.contains(n);
    let ext = |e: &str| siblings.iter().any(|n| n.ends_with(e));
    let lockfile = ["package-lock.json", "yarn.lock", "pnpm-lock.yaml", "bun.lock", "bun.lockb"].iter().any(|n| has(n));
    let unity = has("assets") && has("projectsettings");
    match name {
        "node_modules" if has("package.json") => Some((T("Node packages (npm install brings them back)"), lockfile || in_project)),
        "target" if has("cargo.toml") => Some((T("Rust build"), true)),
        "target" if parent_path.join(name).join("CACHEDIR.TAG").exists() => Some((T("Rust build"), true)),
        "library" if unity => Some((T("Unity Library (Unity rebuilds it when opened)"), true)),
        "temp" | "obj" | "logs" if unity => Some((T("Unity temporary files"), true)),
        "intermediate" | "deriveddatacache" if ext(".uproject") => Some((T("Unreal intermediates"), true)),
        ".godot" if has("project.godot") => Some((T("Godot cache"), true)),
        ".venv" | "venv" if parent_path.join(name).join("pyvenv.cfg").exists() => {
            let recipe = ["requirements.txt", "pyproject.toml", "uv.lock", "pipfile", "poetry.lock"].iter().any(|n| has(n));
            Some((T("Python environment"), recipe))
        }
        "__pycache__" | ".pytest_cache" | ".mypy_cache" | ".ruff_cache" => Some((T("Python cache"), true)),
        ".next" | ".nuxt" | ".turbo" | ".svelte-kit" | ".parcel-cache" if has("package.json") => Some((T("Web build cache"), true)),
        ".gradle" if ext(".gradle") || ext(".gradle.kts") => Some((T("Gradle cache"), true)),
        "registry" if ["src", "cache", "index"].iter().all(|d| parent_path.join(name).join(d).is_dir()) => {
            // A private or local registry may no longer be there to download from.
            let public = |n: String| n.starts_with("index.crates.io") || n.starts_with("github.com-");
            let public_only = fs::read_dir(parent_path.join(name).join("src")).is_ok_and(|r| r.flatten().all(|e| public(e.file_name().to_string_lossy().into_owned())));
            Some((T("Cargo packages"), public_only))
        }
        "git" if ["checkouts", "db"].iter().all(|d| parent_path.join(name).join(d).is_dir()) => Some((T("Cargo git checkouts"), true)),
        ".terraform" if ext(".tf") => Some((T("Terraform plugins (terraform init brings them back)"), true)),
        _ => None,
    }
}

fn project_marker(names: &HashSet<String>) -> bool {
    ["package.json", "cargo.toml", "pyproject.toml", "project.godot", "requirements.txt"].iter().any(|n| names.contains(*n))
        || (names.contains("assets") && names.contains("projectsettings"))
        || names.iter().any(|n| n.ends_with(".uproject") || n.ends_with(".sln"))
}

impl Scanner<'_> {
    pub fn disk(&self, root: &Path) -> Folder {
        self.walk(root.to_path_buf(), Ctx { zone: true, generated: false, project: false })
    }

    fn walk(&self, path: PathBuf, mut ctx: Ctx) -> Folder {
        let mut p = Folder { path: path.clone(), ..Default::default() };
        if self.prog.canceled() {
            return p;
        }
        let Ok(rd) = fs::read_dir(&path) else {
            self.denied.fetch_add(1, Relaxed);
            return p;
        };
        if ctx.zone && self.outside.contains(&key(&path)) {
            ctx.zone = false;
        }
        let mut folders = vec![];
        let mut names = HashSet::new();
        let (mut n, mut git) = (0, None);
        for e in rd.flatten() {
            let Ok(m) = e.metadata() else { continue };
            let original = e.file_name();
            let name = original.to_string_lossy().to_lowercase();
            if m.is_symlink() {
                continue;
            }
            if m.is_dir() {
                if name == ".git" {
                    git = Some(false);
                }
                folders.push((original, name.clone()));
            } else {
                n += 1;
                let t = if m.file_attributes() & CLOUD_ONLY != 0 { 0 } else { m.len() };
                let d = m.modified().map(seconds).unwrap_or(0);
                p.size += t;
                p.newest = p.newest.max(d);
                p.program |= name.ends_with(".exe");
                if name == ".git" {
                    git = Some(true);
                }
                if t >= 100 * MB && !ctx.generated {
                    self.findings.lock().unwrap().push(Finding::DiskFile { path: e.path(), size: t, date: d });
                }
            }
            names.insert(name);
        }
        self.prog.files.fetch_add(n, Relaxed);
        self.prog.bytes.fetch_add(p.size, Relaxed);

        let counts = ctx.zone && !ctx.generated;
        let is_git = counts && git.is_some();
        let without_git = counts && !is_git && !ctx.project && project_marker(&names);
        let inner_ctx = Ctx { project: ctx.project || is_git || without_git, ..ctx };
        let root = path.parent().is_none();

        let child_folders: Vec<(Folder, bool)> = folders
            .into_par_iter()
            .filter(|(_, name)| !(root && (name == "$recycle.bin" || name == "system volume information")))
            .map(|(original, name)| {
                let c = path.join(&original);
                let rule = if counts { regenerable(&path, &name, &names, inner_ctx.project) } else { None };
                let internal = name == ".git" || rule.is_some();
                let f = self.walk(c.clone(), Ctx { generated: ctx.generated || internal, ..inner_ctx });
                if let Some((kind, right_one)) = rule {
                    let a = Finding::Regenerable { path: c.clone(), kind, right_one, size: f.size };
                    self.findings.lock().unwrap().push(a);
                }
                // A nested repository has its own activity, not its parent's.
                let account = !internal && !(counts && c.join(".git").exists());
                (f, account)
            })
            .collect();
        for (f, account) in child_folders {
            p.size += f.size;
            if account {
                p.newest = p.newest.max(f.newest);
            }
            if f.size >= MIN_KEPT {
                p.child_folders.push(f);
            }
        }
        if names.contains(crate::backup::MANIFEST) {
            self.findings.lock().unwrap().push(Finding::Backup { path: path.clone(), size: p.size, date: p.newest });
        }
        if is_git {
            self.findings.lock().unwrap().push(Finding::Git { path, worktree: git == Some(true), size: p.size, newest: p.newest });
        } else if without_git {
            self.findings.lock().unwrap().push(Finding::ProjectWithoutGit { path, size: p.size, newest: p.newest });
        }
        p
    }
}

/// Size and newest date of everything, folders included. `None` if something could not be read.
pub fn measure(p: &Path) -> Option<(u64, i64)> {
    let m = fs::symlink_metadata(p).ok()?;
    let mut newest = m.modified().map(seconds).unwrap_or(0);
    if m.is_symlink() {
        return Some((0, newest));
    }
    if !m.is_dir() {
        return Some((m.len(), newest));
    }
    let children: Vec<_> = fs::read_dir(p).ok()?.flatten().map(|e| e.path()).collect();
    let mut t = 0;
    for r in children.par_iter().map(|c| measure(c)).collect::<Vec<_>>() {
        let (a, b) = r?;
        t += a;
        newest = newest.max(b);
    }
    Some((t, newest))
}

/// Like `measure`, but skips whatever disappears midway: the cache of a running program changes all the time.
pub fn measure_what_it_can(p: &Path) -> (u64, i64) {
    let Ok(m) = fs::symlink_metadata(p) else { return (0, 0) };
    let newest = m.modified().map(seconds).unwrap_or(0);
    if m.is_symlink() {
        return (0, newest);
    }
    if !m.is_dir() {
        return (m.len(), newest);
    }
    let children: Vec<_> = fs::read_dir(p).into_iter().flatten().flatten().map(|e| e.path()).collect();
    children.par_iter().map(|c| measure_what_it_can(c)).reduce(|| (0, newest), |a, b| (a.0 + b.0, a.1.max(b.1)))
}
