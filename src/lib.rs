//! The Unwipe engine. It knows nothing about the screen: it can be used by another app.
pub mod ai;
pub mod backup;
pub mod catalog;
pub mod checkpoint;
pub mod cleanup;
pub mod destination;
pub mod disk;
pub mod drivers;
pub mod known_folders;
pub mod language;
pub mod lists;
pub mod look;
pub mod power;
pub mod pc_check;
pub mod restore;
pub mod scan;
pub mod startup;
pub mod system;
pub mod vault;
pub mod warnings;

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

/// An error already in the user's language.
pub fn fail(key: &'static str) -> std::io::Error {
    std::io::Error::other(language::t(key))
}

/// Progress of a long task, read by the screen while it runs.
#[derive(Default)]
pub struct Progress {
    pub bytes: AtomicU64,
    pub total: AtomicU64,
    pub files: AtomicU64,
    pub now: Mutex<String>,
    pub cancel: AtomicBool,
}

impl Progress {
    pub fn say(&self, t: impl Into<String>) {
        *self.now.lock().unwrap() = t.into();
    }
    pub fn canceled(&self) -> bool {
        self.cancel.load(Relaxed)
    }
}

pub fn size_text(b: u64) -> String {
    const MB: u64 = 1 << 20;
    const GB: u64 = 1 << 30;
    // English, Chinese and Japanese use a point; the others, a comma.
    let v = |s: String| if ["en", "zh-CN", "ja"].contains(&language::LANGUAGES[language::current()].code) { s } else { s.replace('.', ",") };
    if b >= 1024 * GB {
        v(format!("{:.1} TB", b as f64 / (1024 * GB) as f64))
    } else if b >= GB {
        v(format!("{:.1} GB", b as f64 / GB as f64))
    } else if b >= MB {
        format!("{} MB", b / MB)
    } else {
        format!("{} KB", b.div_ceil(1024))
    }
}
