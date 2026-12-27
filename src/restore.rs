//! The way back. Extracts everything next to its final place and only swaps after the parts check out.
//! Whatever already existed there is renamed, never deleted.
use crate::backup::{KEY, MANIFEST, Manifest, Saved, VERSION, canceled};
use crate::vault::Key;
use crate::destination::{Destination, PartReader};
use crate::fail;
use crate::language::tf;
use crate::known_folders::{KnownFolders, safe_relative};
use crate::{Progress, system};
use std::fs;
use std::io::{Error, Read, Result};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::Relaxed;

pub struct Opened {
    pub place: Destination,
    pub manifest: Manifest,
    key: Key,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    Original,
    /// A separate folder, to try it without touching anything.
    Test(PathBuf),
}

pub fn open(place: &Destination, password: &str) -> Result<Opened> {
    let locked = place.read_file(KEY).or_else(|_| place.read_file("key-copy.age"))?;
    let key = Key::open(&locked, password)?;
    let mut v = vec![];
    key.unseal(place.read_file(MANIFEST)?.as_slice())?.read_to_end(&mut v)?;
    let manifest: Manifest = serde_json::from_slice(&v).map_err(|_| fail("the manifest is damaged"))?;
    if manifest.version > VERSION {
        return Err(fail("this backup was made by a newer version of the app"));
    }
    Ok(Opened { place: place.clone(), manifest, key })
}

impl Opened {
    /// Only the manifest, to draw the screen. Opens no parts.
    pub fn fake(manifest: Manifest) -> Self {
        Self { place: Destination::Folder(PathBuf::new()), manifest, key: Key::new() }
    }

    /// Goes through each file of the item. Only returns Ok if every part matched its SHA-256.
    fn traverse(&self, s: &Saved, prog: &Progress, mut f: impl FnMut(usize, &Path, &mut dyn Read, &tar::Header) -> Result<()>) -> Result<()> {
        let mut tar = tar::Archive::new(zstd::Decoder::new(self.key.unseal(PartReader::new(&self.place, &s.parts))?)?);
        for e in tar.entries()? {
            if prog.canceled() {
                return Err(canceled());
            }
            let mut e = e?;
            let p = safe_relative(&e.path()?).ok_or_else(|| fail("dangerous path inside the backup"))?;
            let mut c = p.components();
            let k: usize = c.next().and_then(|c| c.as_os_str().to_str()?.parse().ok()).filter(|k| *k < s.roots.len()).ok_or_else(|| fail("unknown item inside the backup"))?;
            let h = e.header().clone();
            f(k, c.as_path(), &mut e, &h)?;
        }
        // Reads to the end: that is what checks the hash of the last part.
        std::io::copy(&mut tar.into_inner(), &mut std::io::sink())?;
        Ok(())
    }

    /// Opens everything without writing anything and tells whether it matches the manifest.
    pub fn check(&self, prog: &Progress) -> Result<()> {
        prog.bytes.store(0, Relaxed);
        prog.total.store(self.manifest.items.iter().map(|i| i.bytes).sum(), Relaxed);
        for s in &self.manifest.items {
            prog.say(tf("Checking {0}", &[&s.name]));
            let (mut b, mut n) = (0, 0);
            self.traverse(s, prog, |_, _, r, h| {
                if h.entry_type().is_file() {
                    b += copy_file(r, &mut std::io::sink(), prog)?;
                    n += 1;
                }
                Ok(())
            })?;
            if (b, n) != (s.bytes, s.files) {
                return Err(Error::other(tf("{0} does not match what was saved", &[&s.name])));
            }
        }
        Ok(())
    }

    /// Returns warnings about what was kept under another name.
    pub fn restore(&self, ids: &[String], l: &KnownFolders, target: &Target, prog: &Progress) -> Result<Vec<String>> {
        let items: Vec<&Saved> = self.manifest.items.iter().filter(|s| ids.contains(&s.id)).collect();
        prog.bytes.store(0, Relaxed);
        prog.total.store(items.iter().map(|i| i.bytes).sum(), Relaxed);
        let mut warnings = vec![];
        for s in items {
            prog.say(tf("Restoring {0}", &[&s.name]));
            self.restore_one(s, l, target, prog, &mut warnings).map_err(|e| Error::other(format!("{}: {e}", s.name)))?;
        }
        self.reconnect(ids, l, target, &mut warnings);
        Ok(warnings)
    }

    /// Like `restore` to the original place, but one failing item does not hold back the others, and what already came back is not repeated.
    /// `came_back` is called as soon as each item is ready. Returns the warnings and what did not come back.
    pub fn resume(&self, ids: &[String], already: &std::collections::HashSet<String>, l: &KnownFolders, prog: &Progress, mut came_back: impl FnMut(&str)) -> (Vec<String>, Vec<String>) {
        let items: Vec<&Saved> = self.manifest.items.iter().filter(|s| ids.contains(&s.id) && !already.contains(&s.id)).collect();
        prog.bytes.store(0, Relaxed);
        prog.total.store(items.iter().map(|i| i.bytes).sum(), Relaxed);
        let (mut warnings, mut failures, mut done_items) = (vec![], vec![], 0);
        let mut ready_ones: Vec<String> = ids.iter().filter(|i| already.contains(*i)).cloned().collect();
        for s in items {
            if prog.canceled() {
                failures.push(canceled().to_string());
                break;
            }
            prog.say(tf("Restoring {0}", &[&s.name]));
            match self.restore_one(s, l, &Target::Original, prog, &mut warnings) {
                Ok(()) => {
                    came_back(&s.id);
                    ready_ones.push(s.id.clone());
                }
                Err(e) => failures.push(format!("{}: {e}", s.name)),
            }
            done_items += s.bytes;
            prog.bytes.store(done_items, Relaxed);
        }
        self.reconnect(&ready_ones, l, &Target::Original, &mut warnings);
        (warnings, failures)
    }

    fn reconnect(&self, ids: &[String], l: &KnownFolders, target: &Target, warnings: &mut Vec<String>) {
        // Last: no file of the backup may be written through a link that the backup itself created.
        if *target == Target::Original {
            for s in self.manifest.items.iter().filter(|s| ids.contains(&s.id)) {
                for (k, rel, target) in &s.links {
                    let from = s.roots.get(*k).and_then(|r| Some(l.real(r)?.join(safe_relative(Path::new(rel))?)));
                    let is_done = from.zip(l.real(target)).is_some_and(|(from, to)| crate::catalog::exists(&from) || system::link_folder(&from, &to));
                    if !is_done {
                        warnings.push(tf("could not reconnect folder {0} to {1}", &[rel, target]));
                    }
                }
            }
        }
    }

    fn restore_one(&self, s: &Saved, l: &KnownFolders, target: &Target, prog: &Progress, warnings: &mut Vec<String>) -> Result<()> {
        let stamp = system::now_seconds();
        let finals: Vec<PathBuf> = s
            .roots
            .iter()
            .map(|r| match target {
                Target::Original => l.real(r),
                Target::Test(p) => safe_relative(Path::new(&r.replace(['{', '}'], "").replace(':', ""))).map(|r| p.join(r)),
            })
            .collect::<Option<_>>()
            .ok_or_else(|| fail("I do not know where this goes on this PC"))?;
        let beside = |p: &Path, end: &str| {
            let mut n = p.file_name().unwrap_or_default().to_owned();
            n.push(end);
            p.with_file_name(n)
        };
        let new_ones: Vec<PathBuf> = finals.iter().map(|p| beside(p, &format!(".restoring-{stamp}"))).collect();
        let clean_up = || {
            for n in &new_ones {
                let _ = if n.is_dir() { fs::remove_dir_all(n) } else { fs::remove_file(n) };
            }
        };
        let r = self.traverse(s, prog, |k, rel, r, h| {
            let p = if rel.as_os_str().is_empty() { new_ones[k].clone() } else { new_ones[k].join(rel) };
            if h.entry_type().is_dir() {
                return fs::create_dir_all(p);
            }
            if !h.entry_type().is_file() {
                return Err(fail("unexpected file type in the backup"));
            }
            if let Some(d) = p.parent() {
                fs::create_dir_all(d)?;
            }
            let mut f = fs::File::create(&p)?;
            copy_file(r, &mut f, prog)?;
            f.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(h.mtime()?))?;
            prog.files.fetch_add(1, Relaxed);
            Ok(())
        });
        if let Err(e) = r {
            clean_up();
            return Err(e);
        }
        for (incoming, end) in new_ones.iter().zip(&finals) {
            if !crate::catalog::exists(incoming) {
                continue;
            }
            let old = beside(end, &format!(".before-unwipe-{stamp}"));
            let existed = crate::catalog::exists(end);
            if existed {
                if let Err(e) = fs::rename(end, &old) {
                    clean_up();
                    return Err(Error::other(tf("{0} is in use. Close the program and try again ({1})", &[&end.display(), &e])));
                }
            }
            if let Err(e) = fs::rename(incoming, end) {
                if existed {
                    let _ = fs::rename(&old, end);
                }
                clean_up();
                return Err(e);
            }
            if existed {
                warnings.push(tf("{0} already existed and became {1}", &[&end.display(), &old.file_name().unwrap_or_default().to_string_lossy()]));
            }
        }
        Ok(())
    }
}

fn copy_file(r: &mut dyn Read, w: &mut dyn std::io::Write, prog: &Progress) -> Result<u64> {
    let (mut b, mut t) = (vec![0u8; 1 << 17], 0);
    loop {
        if prog.canceled() {
            return Err(canceled());
        }
        let n = r.read(&mut b)?;
        if n == 0 {
            return Ok(t);
        }
        w.write_all(&b[..n])?;
        t += n as u64;
        prog.bytes.fetch_add(n as u64, Relaxed);
    }
}
