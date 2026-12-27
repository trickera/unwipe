//! Where the backup goes: a folder (drive, USB stick, Google Drive folder) or a cloud set up in rclone.
//! Files are written in parts, so they fit on a FAT32 stick and a network failure only repeats one part.
use crate::fail;
use crate::language::{t, tf};
use crate::system::command;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{Error, Read, Result, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Stdio};

pub const PART: u64 = 1 << 30;

#[derive(Clone, Debug, PartialEq)]
pub enum Destination {
    Folder(PathBuf),
    /// `gdrive:Unwipe`
    Cloud(String),
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Part {
    pub name: String,
    pub bytes: u64,
    pub sha256: String,
}

fn hex(b: impl AsRef<[u8]>) -> String {
    b.as_ref().iter().map(|x| format!("{x:02x}")).collect()
}

fn rclone(args: &[&str]) -> Result<Vec<u8>> {
    let s = command("rclone").args(args).output().map_err(|_| fail("I did not find rclone on this PC"))?;
    if s.status.success() {
        return Ok(s.stdout);
    }
    let e = String::from_utf8_lossy(&s.stderr);
    Err(Error::other(format!("rclone: {}", e.lines().rfind(|l| !l.trim().is_empty()).unwrap_or(t("failed without saying why")))))
}

/// Clouds already set up in rclone.
pub fn clouds() -> Vec<String> {
    rclone(&["listremotes"]).map(|b| String::from_utf8_lossy(&b).lines().map(str::to_owned).filter(|l| !l.is_empty()).collect()).unwrap_or_default()
}

impl Destination {
    pub fn text(&self) -> String {
        match self {
            Self::Folder(p) => p.display().to_string(),
            Self::Cloud(r) => r.clone(),
        }
    }

    pub fn inside(&self, name: &str) -> Self {
        match self {
            Self::Folder(p) => Self::Folder(p.join(name)),
            Self::Cloud(r) if r.ends_with(':') => Self::Cloud(format!("{r}{name}")),
            Self::Cloud(r) => Self::Cloud(format!("{r}/{name}")),
        }
    }

    pub fn free(&self) -> Option<u64> {
        match self {
            Self::Folder(p) => crate::system::free(p),
            Self::Cloud(r) => {
                let root = format!("{}:", r.split(':').next()?);
                serde_json::from_slice::<serde_json::Value>(&rclone(&["about", &root, "--json"]).ok()?).ok()?["free"].as_u64()
            }
        }
    }

    pub fn create(&self) -> Result<()> {
        match self {
            Self::Folder(p) => fs::create_dir_all(p),
            Self::Cloud(r) => rclone(&["mkdir", r]).map(drop),
        }
    }

    pub fn write_file(&self, name: &str, data: &[u8]) -> Result<()> {
        let mut e = Writer::new(self, name, u64::MAX, true)?;
        e.write_all(data)?;
        e.finish().map(drop)
    }

    pub fn read_file(&self, name: &str) -> Result<Vec<u8>> {
        match self {
            Self::Folder(p) => fs::read(p.join(name)),
            Self::Cloud(_) => rclone(&["cat", &self.inside(name).text()]),
        }
    }

    /// Backup folders that exist here, newest first.
    pub fn backups(&self) -> Result<Vec<String>> {
        let mut v: Vec<String> = match self {
            Self::Folder(p) => fs::read_dir(p)?.flatten().filter(|e| e.path().join(crate::backup::MANIFEST).is_file()).map(|e| e.file_name().to_string_lossy().into_owned()).collect(),
            Self::Cloud(r) => String::from_utf8_lossy(&rclone(&["lsf", r, "-R", "--files-only", "--max-depth", "2", "--include", &format!("*/{}", crate::backup::MANIFEST)])?)
                .lines()
                .filter_map(|l| l.split_once('/').map(|x| x.0.to_owned()))
                .collect(),
        };
        v.sort();
        v.reverse();
        Ok(v)
    }
}

/// Takes a stream of unknown size and delivers it in parts, with the SHA-256 of each one.
pub struct Writer {
    destination: Destination,
    name: String,
    limit: u64,
    single: bool,
    local: PathBuf,
    current: Option<(File, Sha256, u64)>,
    parts: Vec<Part>,
}

impl Writer {
    pub fn new(destination: &Destination, name: &str, limit: u64, single: bool) -> Result<Self> {
        let local = match destination {
            Destination::Folder(p) => p.clone(),
            Destination::Cloud(_) => std::env::temp_dir().join(format!("unwipe-{}", std::process::id())),
        };
        fs::create_dir_all(&local)?;
        Ok(Self { destination: destination.clone(), name: name.into(), limit, single, local, current: None, parts: vec![] })
    }

    fn part_name(&self) -> String {
        if self.single { self.name.clone() } else { format!("{}.{:03}", self.name, self.parts.len() + 1) }
    }

    fn next_part(&mut self) -> Result<()> {
        let Some((f, h, n)) = self.current.take() else { return Ok(()) };
        // Only counts as saved after the disk has confirmed it.
        f.sync_all()?;
        drop(f);
        let name = self.part_name();
        if let Destination::Cloud(_) = &self.destination {
            let filename = self.local.join(&name);
            // rclone checks the hash of what it uploaded and retries by itself.
            let r = rclone(&["copyto", &filename.to_string_lossy(), &self.destination.inside(&name).text(), "--retries", "5", "--drive-chunk-size", "64M"]);
            let _ = fs::remove_file(&filename);
            r?;
        }
        self.parts.push(Part { name, bytes: n, sha256: hex(h.finalize()) });
        Ok(())
    }

    pub fn finish(mut self) -> Result<Vec<Part>> {
        self.next_part()?;
        Ok(std::mem::take(&mut self.parts))
    }
}

impl Write for Writer {
    fn write(&mut self, b: &[u8]) -> Result<usize> {
        if self.current.as_ref().is_some_and(|a| a.2 >= self.limit) {
            self.next_part()?;
        }
        if self.current.is_none() {
            self.current = Some((File::create(self.local.join(self.part_name()))?, Sha256::new(), 0));
        }
        let a = self.current.as_mut().unwrap();
        let fits = b.len().min((self.limit - a.2).min(usize::MAX as u64) as usize);
        let n = a.0.write(&b[..fits])?;
        a.1.update(&b[..n]);
        a.2 += n as u64;
        Ok(n)
    }
    fn flush(&mut self) -> Result<()> {
        Ok(())
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        if self.current.take().is_some() && matches!(self.destination, Destination::Cloud(_)) {
            let _ = fs::remove_file(self.local.join(self.part_name()));
        }
        if matches!(self.destination, Destination::Cloud(_)) {
            // Only removed if empty.
            let _ = fs::remove_dir(&self.local);
        }
    }
}

enum Source {
    Local(File),
    Cloud(Child, ChildStdout),
}

/// Reads the parts in sequence and refuses any that does not match the recorded SHA-256.
pub struct PartReader {
    destination: Destination,
    parts: std::vec::IntoIter<Part>,
    current: Option<(Source, Sha256, u64, Part)>,
}

impl PartReader {
    pub fn new(destination: &Destination, parts: &[Part]) -> Self {
        Self { destination: destination.clone(), parts: parts.to_vec().into_iter(), current: None }
    }

    fn open(&self, name: &str) -> Result<Source> {
        // The name comes from the manifest: it must not point outside the backup folder.
        if crate::known_folders::safe_relative(Path::new(name)).is_none_or(|p| p.components().count() != 1) {
            return Err(fail("the manifest points outside the backup"));
        }
        match &self.destination {
            Destination::Folder(p) => File::open(p.join(name)).map(Source::Local).map_err(|e| Error::other(tf("could not open {0}: {1}", &[&name, &e]))),
            Destination::Cloud(_) => {
                let mut c = command("rclone").args(["cat", &self.destination.inside(name).text()]).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?;
                let s = c.stdout.take().unwrap();
                Ok(Source::Cloud(c, s))
            }
        }
    }
}

impl Read for PartReader {
    fn read(&mut self, b: &mut [u8]) -> Result<usize> {
        if b.is_empty() {
            return Ok(0);
        }
        loop {
            if self.current.is_none() {
                let Some(p) = self.parts.next() else { return Ok(0) };
                self.current = Some((self.open(&p.name)?, Sha256::new(), 0, p));
            }
            let a = self.current.as_mut().unwrap();
            let n = match &mut a.0 {
                Source::Local(f) => f.read(b)?,
                Source::Cloud(_, s) => s.read(b)?,
            };
            if n > 0 {
                a.1.update(&b[..n]);
                a.2 += n as u64;
                return Ok(n);
            }
            let (source, h, bytes, p) = self.current.take().unwrap();
            if let Source::Cloud(mut c, _) = source {
                c.wait()?;
            }
            if bytes != p.bytes || hex(h.finalize()) != p.sha256 {
                return Err(Error::other(tf("part {0} is damaged or incomplete", &[&p.name])));
            }
        }
    }
}

impl Drop for PartReader {
    fn drop(&mut self) {
        if let Some((Source::Cloud(c, _), ..)) = &mut self.current {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}
