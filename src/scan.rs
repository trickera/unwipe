//! Walks the folders. The scan and the backup use the same rules, so the size shown is the size that goes.
use crate::Progress;
use rayon::prelude::*;
use std::fs::{self, Metadata};
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::Relaxed;

/// `*` matches any piece of the name. Both sides already in lower case.
pub fn matches(pattern: &str, name: &str) -> bool {
    match pattern.split_once('*') {
        None => pattern == name,
        Some((start, rest)) => {
            name.starts_with(start) && {
                let n = &name[start.len()..];
                rest.is_empty() || n.char_indices().map(|(i, _)| i).chain([n.len()]).any(|i| matches(rest, &n[i..]))
            }
        }
    }
}

/// A `**/Name` rule applies at any level; `a/b` applies only from the item's root.
pub fn outside(rules: &[String], rel: &Path) -> bool {
    let parts: Vec<String> = rel.components().map(|c| c.as_os_str().to_string_lossy().to_lowercase()).collect();
    let Some(name) = parts.last() else { return false };
    rules.iter().any(|r| {
        let r = r.to_lowercase();
        match r.strip_prefix("**/") {
            Some(n) => matches(n, name),
            None => {
                let q: Vec<&str> = r.split('/').collect();
                q.len() == parts.len() && q.iter().zip(&parts).all(|(a, b)| matches(a, b))
            }
        }
    })
}

#[derive(PartialEq, Clone, Copy, Debug)]
pub enum Kind {
    Folder,
    File,
    /// A folder shortcut or link: following it could copy another whole drive.
    Link,
    /// A OneDrive or Google Drive file that only exists in the cloud.
    Cloud,
}

pub fn kind(m: &Metadata) -> Kind {
    const CLOUD_ONLY: u32 = 0x40_0000 | 0x4_0000 | 0x1000;
    if m.file_type().is_symlink() {
        Kind::Link
    } else if m.is_dir() {
        Kind::Folder
    } else if m.file_attributes() & CLOUD_ONLY != 0 {
        Kind::Cloud
    } else {
        Kind::File
    }
}

/// Adds up (bytes, files) of the root, except for what the rules exclude.
pub fn measure(root: &Path, rules: &[String], prog: &Progress) -> (u64, u64) {
    fn descends(p: &Path, root: &Path, rules: &[String], prog: &Progress) -> (u64, u64) {
        if prog.canceled() {
            return (0, 0);
        }
        let Ok(d) = fs::read_dir(p) else { return (0, 0) };
        let (mut b, mut n, mut folders) = (0, 0, vec![]);
        for e in d.flatten() {
            let c = e.path();
            if outside(rules, c.strip_prefix(root).unwrap_or(&c)) {
                continue;
            }
            // On Windows the DirEntry metadata comes from the listing itself, without opening the file.
            let Ok(m) = e.metadata() else { continue };
            match kind(&m) {
                Kind::Folder => folders.push(c),
                Kind::File => {
                    b += m.len();
                    n += 1;
                }
                _ => {}
            }
        }
        prog.bytes.fetch_add(b, Relaxed);
        prog.files.fetch_add(n, Relaxed);
        let r = folders.par_iter().map(|c| descends(c, root, rules, prog)).reduce(|| (0, 0), |a, b| (a.0 + b.0, a.1 + b.1));
        (b + r.0, n + r.1)
    }
    match fs::symlink_metadata(root) {
        Ok(m) if kind(&m) == Kind::File => (m.len(), 1),
        Ok(m) if kind(&m) == Kind::Folder => descends(root, root, rules, prog),
        _ => (0, 0),
    }
}

/// Expands `base/Folder_*/x` into paths that exist.
pub fn expand_path(base: &Path, pattern: &str) -> Vec<PathBuf> {
    let mut v = vec![base.to_path_buf()];
    for part in pattern.split('/').filter(|s| !s.is_empty()) {
        v = v
            .into_iter()
            .flat_map(|p| {
                if !part.contains('*') {
                    let c = p.join(part);
                    return if fs::symlink_metadata(&c).is_ok() { vec![c] } else { vec![] };
                }
                let target = part.to_lowercase();
                let mut f: Vec<_> = fs::read_dir(&p)
                    .into_iter()
                    .flatten()
                    .flatten()
                    .filter(|e| matches(&target, &e.file_name().to_string_lossy().to_lowercase()))
                    .map(|e| e.path())
                    .collect();
                f.sort();
                f
            })
            .collect();
    }
    v
}
