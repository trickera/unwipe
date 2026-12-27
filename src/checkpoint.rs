//! How far into the restore the user is. Kept on disk because they may restart halfway.
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum Step {
    Programs,
    Files,
    Windows,
    Look,
    Accounts,
}

#[derive(Serialize, Deserialize, Default, Debug)]
pub struct Checkpoint {
    /// When the backup was created: another backup starts from zero.
    backup: u64,
    pub done_items: HashSet<Step>,
    /// Items that already came back, so they are not brought twice.
    pub items: HashSet<String>,
    #[serde(skip)]
    file: PathBuf,
}

impl Checkpoint {
    pub fn open(file: &Path, backup: u64) -> Self {
        let r: Option<Self> = fs::read(file).ok().and_then(|b| serde_json::from_slice(&b).ok()).filter(|r: &Self| r.backup == backup);
        Self { backup, file: file.into(), ..r.unwrap_or_default() }
    }

    pub fn this_pc() -> PathBuf {
        dirs::home_dir().unwrap_or_default().join(".unwipe").join("checkpoint.json")
    }

    pub fn write_out(&self) {
        let _ = self.file.parent().map(fs::create_dir_all);
        let tmp = self.file.with_extension("tmp");
        if fs::write(&tmp, serde_json::to_vec_pretty(self).unwrap_or_default()).is_ok() {
            let _ = fs::rename(tmp, &self.file);
        }
    }

    pub fn tick(&mut self, p: Step, done: bool) {
        if done { self.done_items.insert(p) } else { self.done_items.remove(&p) };
        self.write_out();
    }
}
