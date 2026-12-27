//! Frees up space: finds what fills the drives, judges each thing and only deletes what passes the safeguards.
pub mod delete;
pub mod git;
pub mod memory;
pub mod programs;
pub mod rules;
pub mod scan;

use crate::language::{t, tf};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const MB: u64 = 1 << 20;
pub const GB: u64 = 1 << 30;
pub const DAY: i64 = 86_400;

#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize)]
pub enum Verdict {
    Delete,
    Review,
    DontTouch,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord, serde::Serialize)]
pub enum Category {
    Worktree,
    Regenerable,
    Cache,
    Temporary,
    RecycleBin,
    Project,
    ProjectOutput,
    Game,
    Program,
    BigFile,
    BigFolder,
    Windows,
}

impl Category {
    pub const ALL: [Category; 12] = [
        Self::Worktree,
        Self::Regenerable,
        Self::Cache,
        Self::Temporary,
        Self::RecycleBin,
        Self::Project,
        Self::ProjectOutput,
        Self::Game,
        Self::Program,
        Self::BigFile,
        Self::BigFolder,
        Self::Windows,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Self::Worktree => "Worktrees",
            Self::Regenerable => t("Can be generated again"),
            Self::Cache => t("Caches"),
            Self::Temporary => t("Temporary files"),
            Self::RecycleBin => t("Recycle Bin"),
            Self::Project => t("Projects"),
            Self::ProjectOutput => t("Builds and output"),
            Self::Game => t("Games"),
            Self::Program => t("Programs"),
            Self::BigFile => t("Large files"),
            Self::BigFolder => t("Large folders"),
            Self::Windows => "Windows",
        }
    }
}

#[derive(Clone, PartialEq, Debug, serde::Serialize)]
pub enum Action {
    /// Deletes for good: only for what comes back by itself or can be generated again.
    Direct,
    /// Sends to the Windows Recycle Bin.
    RecycleBin,
    /// Deletes the folder and removes the worktree record from the main repository.
    Worktree { main_repo: PathBuf },
    EmptyBin { disk: String },
    /// Opens the official uninstaller or a Windows screen.
    Open { command: String },
    Nothing,
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct Item {
    pub id: String,
    pub name: String,
    pub paths: Vec<PathBuf>,
    pub size: u64,
    pub last_used: Option<i64>,
    pub cat: Category,
    pub verdict: Verdict,
    pub reason: String,
    pub details: Vec<String>,
    pub action: Action,
    /// Reason for being in the "Kept" tab.
    pub kept: Option<String>,
}

impl Item {
    pub fn local(&self) -> String {
        match self.paths.len() {
            0 => String::new(),
            1 => self.paths[0].display().to_string(),
            n => tf("{0} items in {1}", &[&n, &self.paths[0].parent().unwrap_or(Path::new("")).display()]),
        }
    }
}

pub fn now() -> i64 {
    seconds(SystemTime::now())
}

pub fn seconds(t: SystemTime) -> i64 {
    match t.duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs() as i64,
        Err(_) => 0,
    }
}

pub fn days_since(t: i64) -> i64 {
    ((now() - t) / DAY).max(0)
}

pub fn ago(d: i64) -> String {
    if d <= 0 {
        return t("unknown").into();
    }
    match days_since(d) {
        0 => t("today").into(),
        1 => t("yesterday").into(),
        d if d < 60 => tf("{0} days ago", &[&d]),
        d if d < 730 => tf("{0} months ago", &[&(d / 30)]),
        d => tf("{0} years ago", &[&(d / 365)]),
    }
}

/// `2026-12-26`, the same in every language.
pub fn date(d: i64) -> String {
    crate::system::timestamp(d.max(0) as u64)[..10].into()
}

/// Sum that does not count twice what is inside another item.
pub fn total_size<'a>(items: impl Iterator<Item = &'a Item>) -> u64 {
    let v: Vec<_> = items.map(|i| (i.paths.first().filter(|_| i.paths.len() == 1).map(|p| key(p)), i.size)).collect();
    let key_set: std::collections::HashSet<&str> = v.iter().filter_map(|(k, _)| k.as_deref()).collect();
    let covered = |k: &str| {
        let mut p = k;
        while let Some(i) = p.rfind('\\') {
            p = &p[..i];
            if key_set.contains(p) {
                return true;
            }
        }
        false
    };
    v.iter().filter(|(k, _)| !k.as_deref().is_some_and(covered)).map(|(_, t)| t).sum()
}

pub fn key(p: &Path) -> String {
    p.to_string_lossy().replace('/', "\\").trim_end_matches('\\').to_lowercase()
}

/// `child` is inside `parent` (or is the same). Takes paths that already went through `key`.
pub fn inside(child: &str, parent_path: &str) -> bool {
    child == parent_path || (child.starts_with(parent_path) && child.as_bytes().get(parent_path.len()) == Some(&b'\\'))
}
