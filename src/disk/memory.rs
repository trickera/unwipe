//! What the app learned from use. Lives in ~/.unwipe/memory.json.
use super::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;

const TIMES: u32 = 3;

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Kept {
    pub name: String,
    pub date: i64,
    pub size: u64,
    /// Learned by itself, without a click on "Keep".
    pub auto: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Deleted {
    pub id: String,
    pub name: String,
    pub size: u64,
    pub date: i64,
    pub destination: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Memory {
    pub keep: BTreeMap<String, Kept>,
    pub folders: Vec<String>,
    /// id -> (times left aside, last day counted)
    pub ignored: BTreeMap<String, (u32, i64)>,
    pub deleted: Vec<Deleted>,
    pub days: i64,
    #[serde(skip)]
    pub file: Option<PathBuf>,
}

impl Default for Memory {
    fn default() -> Self {
        Self {
            keep: Default::default(),
            folders: vec![],
            ignored: Default::default(),
            deleted: vec![],
            days: 60,
            file: None,
        }
    }
}

impl Memory {
    /// The one for this Windows account.
    pub fn this_pc() -> Self {
        Self::open(scan::home().join(".unwipe").join("memory.json"))
    }

    pub fn open(file: PathBuf) -> Self {
        let mut m = match fs::read(&file) {
            Ok(b) => serde_json::from_slice(&b).unwrap_or_else(|_| {
                let _ = fs::rename(&file, file.with_extension("corrupted.json"));
                Self::default()
            }),
            Err(_) => Self::default(),
        };
        m.file = Some(file);
        m
    }

    pub fn save(&self) -> Result<(), String> {
        let Some(a) = &self.file else { return Ok(()) };
        let tmp = a.with_extension("tmp");
        let write = || -> std::io::Result<()> {
            fs::create_dir_all(a.parent().unwrap())?;
            fs::write(&tmp, serde_json::to_vec_pretty(self)?)?;
            fs::rename(&tmp, a)
        };
        write().map_err(|e| tf("could not save what you chose to keep: {0}", &[&e]))
    }

    /// Marks on the items what was already decided before.
    pub fn apply(&self, items: &mut [Item]) {
        for i in items {
            i.kept = None;
            if let Some(m) = self.keep.get(&i.id) {
                // What was learned by itself asks again if it grew a lot.
                if !m.auto {
                    i.kept = Some(tf("You chose to keep it on {0}", &[&date(m.date)]));
                } else if i.size <= m.size + m.size / 2 {
                    i.kept = Some(tf("You passed on it {0} times, so I stopped suggesting it on {1}", &[&TIMES, &date(m.date)]));
                }
            }
            if let Some(p) = i.paths.first().map(|p| key(p))
                && let Some(folder) = self.folders.iter().find(|x| inside(&p, x))
            {
                i.kept = Some(tf("It is in the kept folder {0}", &[folder]));
            }
            if i.cat == Category::Regenerable
                && i.verdict == Verdict::Delete
                && let Some(a) = self.deleted.iter().rev().find(|a| a.id == i.id && days_since(a.date) < 60)
            {
                i.verdict = Verdict::DontTouch;
                i.action = Action::Nothing;
                i.reason = tf("Deleted on {0} and already back, so the project is still in use", &[&date(a.date)]);
            }
        }
    }

    pub fn keep(&mut self, i: &Item) {
        self.ignored.remove(&i.id);
        self.keep.insert(i.id.clone(), Kept { name: i.name.clone(), date: now(), size: i.size, auto: false });
    }

    pub fn suggest_again(&mut self, i: &Item) {
        self.keep.remove(&i.id);
        self.ignored.remove(&i.id);
        if let Some(p) = i.paths.first().map(|p| key(p)) {
            self.folders.retain(|x| !inside(&p, x));
        }
    }

    /// Called after a cleanup: whatever was in "Review" and stayed scores one point, at most one per day.
    pub fn learn(&mut self, items: &[Item], left_now: &[String]) {
        let today = now() / DAY;
        for i in items {
            let counts = i.verdict == Verdict::Review && i.kept.is_none() && !matches!(i.cat, Category::RecycleBin | Category::Windows);
            if !counts || left_now.contains(&i.id) {
                continue;
            }
            let e = self.ignored.entry(i.id.clone()).or_insert((0, -1));
            if e.1 == today {
                continue;
            }
            *e = (e.0 + 1, today);
            if e.0 >= TIMES {
                self.ignored.remove(&i.id);
                self.keep.insert(i.id.clone(), Kept { name: i.name.clone(), date: now(), size: i.size, auto: true });
            }
        }
    }

    pub fn register(&mut self, i: &Item, destination: &str) {
        self.deleted.push(Deleted { id: i.id.clone(), name: i.name.clone(), size: i.size, date: now(), destination: destination.into() });
        let n = self.deleted.len();
        if n > 2000 {
            self.deleted.drain(..n - 2000);
        }
    }
}
