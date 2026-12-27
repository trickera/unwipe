//! Writes the backup: each item becomes a tar + zstd + age stream, split into parts. The manifest is written last:
//! a folder without a manifest is an unfinished backup, and restoring refuses it.
use crate::catalog::Item;
use crate::vault::Key;
use crate::fail;
use crate::language::{t, tf};
use crate::destination::{Destination, Writer, PART, Part};
use crate::known_folders::KnownFolders;
use crate::scan::{Kind, outside, kind};
use crate::{Progress, lists, system};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs::{self, File, Metadata};
use std::io::{BufReader, Error, Read, Result, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::Relaxed;
use std::time::Duration;

pub const MANIFEST: &str = "manifest.age";
pub const KEY: &str = "key.age";
pub const VERSION: u32 = 1;

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Manifest {
    pub version: u32,
    pub created: u64,
    pub user_name: String,
    pub items: Vec<Saved>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Saved {
    pub id: String,
    pub name: String,
    pub category: String,
    /// Neutral paths, in the order of the folders `0`, `1`... inside the tar.
    pub roots: Vec<String>,
    pub generated: bool,
    pub to_close: Vec<String>,
    pub warnings: Vec<String>,
    pub bytes: u64,
    pub files: u64,
    pub parts: Vec<Part>,
    /// Files that were left out, with the reason.
    pub failures: Vec<String>,
    /// Folders that are links to others: (root, path inside it, neutral target). Their content does not come along.
    #[serde(default)]
    pub links: Vec<(usize, String, String)>,
}

pub struct Outcome {
    pub place: Destination,
    pub manifest: Manifest,
    pub written: u64,
}

pub fn canceled() -> Error {
    fail("cancelled")
}

struct Ctx<'a> {
    l: &'a KnownFolders,
    root: usize,
    links: Vec<(usize, String, String)>,
    outside: &'a [String],
    prog: &'a Progress,
    destination: Option<PathBuf>,
    failures: Vec<String>,
    /// Databases copied through the SQLite API: their -wal and -shm are already in the copy.
    shots: HashSet<PathBuf>,
    bytes: u64,
    files: u64,
}

/// Reads exactly `missing` bytes. Tar records the size up front, and a log may grow or shrink during the copy.
struct Exact<'a, R> {
    r: R,
    missing: u64,
    shrank: bool,
    prog: &'a Progress,
}

impl<R: Read> Read for Exact<'_, R> {
    fn read(&mut self, b: &mut [u8]) -> Result<usize> {
        if self.prog.canceled() {
            return Err(canceled());
        }
        let n = b.len().min(self.missing.min(usize::MAX as u64) as usize);
        if n == 0 {
            return Ok(0);
        }
        let mut l = if self.shrank { 0 } else { self.r.read(&mut b[..n]).unwrap_or(0) };
        if l == 0 {
            self.shrank = true;
            b[..n].fill(0);
            l = n;
        }
        self.missing -= l as u64;
        self.prog.bytes.fetch_add(l as u64, Relaxed);
        Ok(l)
    }
}

enum Snapshot {
    /// Not a database with pending writes: copy the file as it is.
    Needed(bool),
    Taken(scratch::ScratchFile),
}

/// A SQLite database with pending writes (`-wal`) gets a consistent copy through the SQLite API itself.
/// `Needed(true)` is a database that deserved the copy, but the owning program did not let go of it.
fn database_snapshot(p: &Path, prog: &Progress) -> Snapshot {
    if !pending(p) {
        return Snapshot::Needed(false);
    }
    copy_database(p, prog).map_or(Snapshot::Needed(true), Snapshot::Taken)
}

fn pending(p: &Path) -> bool {
    let mut wal = p.as_os_str().to_owned();
    wal.push("-wal");
    if fs::metadata(&wal).map(|m| m.len()).unwrap_or(0) == 0 {
        return false;
    }
    let mut head = [0u8; 16];
    File::open(p).and_then(|mut f| f.read_exact(&mut head)).is_ok() && &head == b"SQLite format 3\0"
}

fn copy_database(p: &Path, prog: &Progress) -> Option<scratch::ScratchFile> {
    use rusqlite::backup::{Backup, StepResult};
    let t = scratch::ScratchFile::new();
    let from = rusqlite::Connection::open_with_flags(p, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).ok()?;
    from.busy_timeout(Duration::from_millis(200)).ok()?;
    let mut to = rusqlite::Connection::open(&t.0).ok()?;
    {
        // `run_to_completion` retries forever when the owner opens the database in exclusive mode, as Electron apps do.
        let b = Backup::new(&from, &mut to).ok()?;
        let mut walked = std::time::Instant::now();
        loop {
            match b.step(4096).ok()? {
                StepResult::Done => break,
                StepResult::More => walked = std::time::Instant::now(),
                _ if prog.canceled() || walked.elapsed() > Duration::from_secs(3) => return None,
                _ => std::thread::sleep(Duration::from_millis(50)),
            }
        }
    }
    to.close().ok()?;
    Some(t)
}

mod scratch {
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
    static N: AtomicU32 = AtomicU32::new(0);
    /// Removed from disk once it is no longer in use.
    pub struct ScratchFile(pub PathBuf);
    impl ScratchFile {
        pub fn new() -> Self {
            Self(std::env::temp_dir().join(format!("unwipe-{}-{}.tmp", std::process::id(), N.fetch_add(1, Relaxed))))
        }
    }
    impl Drop for ScratchFile {
        fn drop(&mut self) {
            let _ = if self.0.is_dir() { std::fs::remove_dir_all(&self.0) } else { std::fs::remove_file(&self.0) };
        }
    }
}

fn put<W: Write>(tar: &mut tar::Builder<W>, p: &Path, in_tar: &Path, m: &Metadata, c: &mut Ctx) -> Result<()> {
    let snapshot = match database_snapshot(p, c.prog) {
        Snapshot::Taken(f) => {
            c.shots.insert(p.to_path_buf());
            Some(f)
        }
        Snapshot::Needed(yes) => {
            if yes {
                c.failures.push(format!("{}: {}", p.display(), t("copied while the program was open, may be incomplete")));
            }
            None
        }
    };
    let origin = snapshot.as_ref().map_or(p, |f| f.0.as_path());
    let open_now = File::open(origin).and_then(|f| f.metadata().map(|m| (f, m.len())));
    let (f, n) = match open_now {
        Ok(x) => x,
        Err(e) => {
            c.failures.push(format!("{}: {}", p.display(), if e.raw_os_error() == Some(32) { t("open in another program").into() } else { e.to_string() }));
            return Ok(());
        }
    };
    let mut h = tar::Header::new_gnu();
    h.set_size(n);
    h.set_mode(0o644);
    h.set_mtime(m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs()));
    let mut r = Exact { r: BufReader::with_capacity(1 << 20, f), missing: n, shrank: false, prog: c.prog };
    tar.append_data(&mut h, in_tar, &mut r)?;
    if r.shrank {
        c.failures.push(format!("{}: {}", p.display(), t("changed or failed while copying")));
    }
    c.bytes += n;
    c.files += 1;
    c.prog.files.fetch_add(1, Relaxed);
    Ok(())
}

fn walk<W: Write>(tar: &mut tar::Builder<W>, p: &Path, root: &Path, in_tar: &Path, c: &mut Ctx) -> Result<()> {
    if c.prog.canceled() {
        return Err(canceled());
    }
    // The backup itself may be inside a ticked folder.
    if c.destination.as_deref() == Some(p) {
        return Ok(());
    }
    let m = match fs::symlink_metadata(p) {
        Ok(m) => m,
        Err(e) => {
            c.failures.push(format!("{}: {e}", p.display()));
            return Ok(());
        }
    };
    match kind(&m) {
        Kind::Link if p != root && p.is_dir() && fs::read_link(p).is_ok_and(|x| x.is_absolute()) => {
            let target = c.l.neutral(&fs::read_link(p)?);
            c.links.push((c.root, p.strip_prefix(root).unwrap_or(p).to_string_lossy().into(), target));
        }
        Kind::Link => c.failures.push(format!("{}: {}", p.display(), t("is a shortcut to another folder, I did not follow it"))),
        Kind::Cloud => c.failures.push(format!("{}: {}", p.display(), t("exists only in the cloud"))),
        Kind::File => {
            // The folder is read in order, so `x.db` comes before `x.db-shm` and `x.db-wal`.
            let s = p.to_string_lossy();
            if s.strip_suffix("-wal").or(s.strip_suffix("-shm")).is_some_and(|b| c.shots.contains(Path::new(b))) {
                return Ok(());
            }
            put(tar, p, in_tar, &m, c)?;
        }
        Kind::Folder => {
            let mut h = tar::Header::new_gnu();
            h.set_entry_type(tar::EntryType::Directory);
            h.set_size(0);
            h.set_mode(0o755);
            tar.append_data(&mut h, in_tar, std::io::empty())?;
            let mut v: Vec<_> = match fs::read_dir(p) {
                Ok(d) => d.flatten().map(|e| e.path()).collect(),
                Err(e) => {
                    c.failures.push(format!("{}: {e}", p.display()));
                    return Ok(());
                }
            };
            v.sort();
            for f in v {
                if !outside(c.outside, f.strip_prefix(root).unwrap_or(&f)) {
                    walk(tar, &f, root, &in_tar.join(f.file_name().unwrap_or_default()), c)?;
                }
            }
        }
    }
    Ok(())
}

fn save_item(i: &Item, n: usize, l: &KnownFolders, place: &Destination, key: &Key, limit: u64, prog: &Progress) -> Result<Saved> {
    let mut failures = vec![];
    let done = i.generated.then(scratch::ScratchFile::new);
    let roots = match &done {
        Some(t) => {
            failures = lists::generate(&i.id, &t.0, l)?;
            vec![t.0.clone()]
        }
        None => i.roots.clone(),
    };
    // A name that hides the content: looking at the folder does not reveal what is inside.
    let output = Writer::new(place, &format!("item-{:02}", n + 1), limit, false)?;
    let mut z = zstd::Encoder::new(key.seal(output)?, 6)?;
    let _ = z.multithread(std::thread::available_parallelism().map_or(2, |n| (n.get() / 2).clamp(1, 8)) as u32);
    let mut tar = tar::Builder::new(z);
    let destination = if let Destination::Folder(p) = place { Some(p.clone()) } else { None };
    let mut c = Ctx { l, root: 0, links: vec![], outside: &i.outside, prog, destination, failures, shots: HashSet::new(), bytes: 0, files: 0 };
    for (k, r) in roots.iter().enumerate() {
        c.root = k;
        walk(&mut tar, r, r, Path::new(&k.to_string()), &mut c)?;
    }
    let parts = tar.into_inner()?.finish()?.finish()?.finish()?;
    Ok(Saved {
        id: i.id.clone(),
        name: i.name.clone(),
        category: i.cat.code(),
        roots: if i.generated { vec![format!("{{DOCUMENTS}}\\Unwipe\\{}", i.id)] } else { roots.iter().map(|p| l.neutral(p)).collect() },
        generated: i.generated,
        to_close: i.to_close.clone(),
        warnings: i.warnings.clone(),
        bytes: c.bytes,
        files: c.files,
        parts,
        failures: c.failures,
        links: c.links,
    })
}

pub fn save(items: &[Item], l: &KnownFolders, destination: &Destination, password: &str, prog: &Progress) -> Result<Outcome> {
    save_in_parts(items, l, destination, password, PART, prog)
}

pub fn save_in_parts(items: &[Item], l: &KnownFolders, destination: &Destination, password: &str, limit: u64, prog: &Progress) -> Result<Outcome> {
    if password.chars().count() < crate::vault::MIN_PASSWORD {
        return Err(fail("the password is too short"));
    }
    let now = system::now_seconds();
    let place = destination.inside(&format!("Unwipe {}m{:02}", system::timestamp(now), now % 60));
    if let Destination::Folder(p) = &place {
        if p.exists() {
            return Err(fail("a backup with this name already exists, try again in a second"));
        }
    }
    prog.total.store(items.iter().map(|i| i.bytes).sum(), Relaxed);
    place.create()?;
    let r = (|| {
        let key = Key::new();
        let locked = key.lock_key(password)?;
        place.write_file(KEY, &locked)?;
        place.write_file("key-copy.age", &locked)?;
        place.write_file("README.txt", README.as_bytes())?;
        let mut m = Manifest { version: VERSION, created: now, user_name: l.folder("HOME").file_name().unwrap_or_default().to_string_lossy().into(), items: vec![] };
        for (n, i) in items.iter().enumerate() {
            prog.say(tf("Saving {0}", &[&i.name]));
            m.items.push(save_item(i, n, l, &place, &key, limit, prog)?);
        }
        let mut v = vec![];
        let mut w = key.seal(&mut v)?;
        w.write_all(&serde_json::to_vec(&m)?)?;
        w.finish()?;
        place.write_file(MANIFEST, &v)?;
        let written = m.items.iter().flat_map(|i| &i.parts).map(|p| p.bytes).sum();
        Ok(Outcome { place: place.clone(), manifest: m, written })
    })();
    if r.is_err() {
        // The folder was just created by this backup and is incomplete.
        if let Destination::Folder(p) = &place {
            let _ = fs::remove_dir_all(p);
        }
    }
    r
}

const README: &str = "Unwipe backup\r\n\r\nTo restore, open Unwipe, choose Restore and point it at this folder. Without the password it cannot be opened.\r\n\r\nIt also works without the app: the formats are open (age 1.3 or newer, zstd and tar).\r\n  age -d -o key.txt key.age\r\n  age -d -i key.txt manifest.age > manifest.json\r\n  Join item-01.001, item-01.002 into a single file, in order, and then:\r\n  age -d -i key.txt item-01 | zstd -d | tar -x\r\nkey.txt opens the whole backup: delete it after use.\r\n";
