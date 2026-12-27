use std::io::Read;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Runs a program without opening a window. `None` if it fails, returns an error or times out.
pub fn run(cmd: &mut Command, limit: Duration) -> Option<(bool, String)> {
    let mut f = cmd
        .creation_flags(0x0800_0000)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut output = f.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut b = vec![];
        let _ = output.read_to_end(&mut b);
        b
    });
    let start = Instant::now();
    loop {
        match f.try_wait().ok()? {
            Some(st) => {
                let b = reader.join().ok()?;
                return Some((st.success(), String::from_utf8_lossy(&b).into_owned()));
            }
            None if start.elapsed() > limit => {
                let _ = f.kill();
                let _ = f.wait();
                return None;
            }
            None => std::thread::sleep(Duration::from_millis(10)),
        }
    }
}

fn git(dir: &Path, args: &[&str]) -> Option<(bool, String)> {
    let mut c = Command::new("git");
    c.arg("-C")
        .arg(dir)
        .args(["--no-optional-locks", "-c", "core.fsmonitor=false", "-c", "core.quotepath=false"])
        .args(args)
        .stdin(Stdio::null())
        .env("GIT_TERMINAL_PROMPT", "0");
    run(&mut c, Duration::from_secs(60))
}

fn ok(dir: &Path, args: &[&str]) -> Option<String> {
    git(dir, args).filter(|r| r.0).map(|r| r.1.trim().to_string())
}

#[derive(Debug, Clone, Default)]
pub struct Facts {
    pub branch: Option<String>,
    pub dirty: usize,
    /// Files ignored by git that are not easy to generate again (`.env`, builds).
    pub ignored: Vec<String>,
    /// Commits that exist only on this PC.
    pub unpushed: usize,
    pub merged: bool,
    pub locked: bool,
    pub remote: bool,
    pub stored: usize,
    pub worktrees: usize,
}

/// Reads a worktree's `.git` file. `None` for a submodule or an unknown format.
pub fn git_dir(worktree: &Path) -> Option<PathBuf> {
    let t = std::fs::read_to_string(worktree.join(".git")).ok()?;
    let target = PathBuf::from(t.trim().strip_prefix("gitdir:")?.trim());
    let target = if target.is_absolute() { target } else { worktree.join(target) };
    (target.parent()?.file_name()? == "worktrees").then_some(target)
}

/// Folder of the main repository, taken from the worktree's gitdir.
pub fn main_repo(gitdir: &Path) -> Option<PathBuf> {
    let common = gitdir.parent()?.parent()?;
    Some(if common.file_name()? == ".git" { common.parent()?.to_path_buf() } else { common.to_path_buf() })
}

pub fn last_action(gitdir: &Path) -> i64 {
    std::fs::metadata(gitdir.join("logs").join("HEAD")).and_then(|m| m.modified()).map(super::seconds).unwrap_or(0)
}

fn easy_to_redo(path: &str) -> bool {
    let n = path.trim_end_matches('/').rsplit('/').next().unwrap_or("").to_lowercase();
    matches!(
        n.as_str(),
        "node_modules" | "target" | "library" | "temp" | "obj" | "logs" | "usersettings" | "intermediate" | "deriveddatacache"
            | ".venv" | "venv" | "__pycache__" | ".pytest_cache" | ".mypy_cache" | ".ruff_cache" | ".next" | ".nuxt" | ".turbo"
            | ".svelte-kit" | ".parcel-cache" | ".gradle" | ".terraform" | ".godot" | ".vs" | "thumbs.db" | "desktop.ini"
    ) || [".csproj", ".sln", ".slnx", ".pyc", ".tsbuildinfo"].iter().any(|e| n.ends_with(e))
}

pub fn facts(dir: &Path, worktree: bool) -> Option<Facts> {
    let mut f = Facts::default();
    let st = git(dir, &["status", "--porcelain", "-z", "--ignored"]).filter(|r| r.0)?.1;
    let mut parts = st.split('\0');
    while let Some(l) = parts.next() {
        if l.len() < 4 {
            continue;
        }
        if let Some(c) = l.strip_prefix("!! ") {
            if !easy_to_redo(c) {
                f.ignored.push(c.to_string());
            }
            continue;
        }
        if l.starts_with('R') || l.starts_with('C') {
            parts.next();
        }
        f.dirty += 1;
    }
    f.branch = ok(dir, &["symbolic-ref", "--short", "-q", "HEAD"]);
    f.remote = ok(dir, &["remote"]).is_some_and(|s| !s.is_empty());
    let account = |a: &[&str]| ok(dir, a).and_then(|s| s.parse().ok());
    if worktree {
        let gd = git_dir(dir)?;
        f.locked = gd.join("locked").exists();
        f.unpushed = account(&["rev-list", "--count", "HEAD", "--not", "--remotes"])?;
        let mut bases: Vec<String> =
            ["refs/remotes/origin/HEAD", "refs/remotes/origin/main", "refs/remotes/origin/master", "refs/heads/main", "refs/heads/master"]
                .map(String::from)
                .to_vec();
        if let Some(p) = main_repo(&gd)
            && let Some(b) = ok(&p, &["symbolic-ref", "-q", "HEAD"])
        {
            bases.push(b);
        }
        let my_branch = f.branch.as_ref().map(|b| format!("refs/heads/{b}"));
        f.merged = bases
            .iter()
            .filter(|b| Some(*b) != my_branch.as_ref())
            .any(|b| git(dir, &["merge-base", "--is-ancestor", "HEAD", b]).is_some_and(|r| r.0));
    } else {
        // An empty repository has no branch: the count is zero.
        f.unpushed = account(&["rev-list", "--count", "--branches", "HEAD", "--not", "--remotes"]).unwrap_or(0);
        f.stored = ok(dir, &["stash", "list"])?.lines().count();
        f.worktrees = ok(dir, &["worktree", "list", "--porcelain"])?
            .lines()
            .filter_map(|l| l.strip_prefix("worktree "))
            .skip(1)
            .filter(|p| Path::new(p).exists())
            .count();
    }
    Some(f)
}

/// Out of the given paths, the ones git ignores.
pub fn ignored(dir: &Path, paths: &[PathBuf]) -> Vec<PathBuf> {
    paths.iter().filter(|c| git(dir, &["check-ignore", "-q", &c.to_string_lossy()]).is_some_and(|r| r.0)).cloned().collect()
}

pub fn forget_worktree(main_repo: &Path, path: &Path) -> bool {
    git(main_repo, &["worktree", "remove", "--force", &path.to_string_lossy()]).is_some_and(|r| r.0)
}
