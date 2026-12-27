//! Replaces folders of this PC with neutral names, so the backup comes back even under another user name.
use std::path::{Component, Path, PathBuf};

#[derive(Clone, Debug)]
pub struct KnownFolders(Vec<(&'static str, PathBuf)>);

impl KnownFolders {
    pub fn this_pc() -> Self {
        let home = dirs::home_dir().unwrap_or_default();
        let env = |n: &str, p: &str| std::env::var_os(n).map(PathBuf::from).unwrap_or_else(|| PathBuf::from(p));
        let mut v = vec![("LOCALLOW", home.join(r"AppData\LocalLow")), ("PF86", env("ProgramFiles(x86)", r"C:\Program Files (x86)")), ("SYSTEM", env("SystemDrive", "C:").join("\\"))];
        for (n, p) in [
            ("ROAMING", dirs::config_dir()),
            ("LOCAL", dirs::data_local_dir()),
            ("DOCUMENTS", dirs::document_dir()),
            ("DESKTOP", dirs::desktop_dir()),
            ("DOWNLOADS", dirs::download_dir()),
            ("PICTURES", dirs::picture_dir()),
            ("VIDEOS", dirs::video_dir()),
            ("MUSIC", dirs::audio_dir()),
        ] {
            v.extend(p.map(|p| (n, p)));
        }
        v.push(("HOME", home));
        Self(v)
    }

    /// A fake PC inside a folder, for the tests.
    /// Only the user's folder, for the made-up PC in the screenshots.
    #[cfg(feature = "screenshots")]
    pub fn with_home(home: &Path) -> Self {
        Self(vec![("HOME", home.into())])
    }

    pub fn for_test(root: &Path) -> Self {
        let home = root.join("Users").join("test");
        Self(vec![
            ("LOCALLOW", home.join(r"AppData\LocalLow")),
            ("PF86", root.join("PF86")),
            ("SYSTEM", root.to_path_buf()),
            ("ROAMING", home.join(r"AppData\Roaming")),
            ("LOCAL", home.join(r"AppData\Local")),
            ("DOCUMENTS", home.join("Documents")),
            ("DESKTOP", home.join("Desktop")),
            ("DOWNLOADS", home.join("Downloads")),
            ("PICTURES", home.join("Pictures")),
            ("VIDEOS", home.join("Videos")),
            ("MUSIC", home.join("Music")),
            ("HOME", home),
        ])
    }

    pub fn folder(&self, name: &str) -> PathBuf {
        self.0.iter().find(|(n, _)| *n == name).map(|(_, p)| p.clone()).unwrap_or_default()
    }

    /// `C:\Users\ana\.claude` becomes `{HOME}\.claude`. The most specific folder wins.
    pub fn neutral(&self, p: &Path) -> String {
        let mut best: Option<(&str, &Path, usize)> = None;
        for (n, base) in &self.0 {
            if *n == "SYSTEM" {
                continue;
            }
            if let Some(rest) = without_prefix(p, base) {
                let t = base.as_os_str().len();
                if best.is_none_or(|m| t > m.2) {
                    best = Some((n, rest, t));
                }
            }
        }
        match best {
            Some((n, r, _)) if r.as_os_str().is_empty() => format!("{{{n}}}"),
            Some((n, r, _)) => format!("{{{n}}}\\{}", r.display()),
            None => p.display().to_string(),
        }
    }

    /// From the neutral name back to the real path. Refuses a path that escapes the folder.
    pub fn real(&self, t: &str) -> Option<PathBuf> {
        let p = match t.strip_prefix('{').and_then(|r| r.split_once('}')) {
            Some((n, rest)) => {
                let base = self.0.iter().find(|(x, _)| *x == n)?.1.clone();
                let rest = rest.trim_start_matches('\\');
                if rest.is_empty() { base } else { base.join(safe_relative(Path::new(rest))?) }
            }
            None => PathBuf::from(t),
        };
        (p.is_absolute() && !p.components().any(|c| c == Component::ParentDir)).then_some(p)
    }
}

/// Only accepts a simple relative path: no `..`, drive, root or alternate stream (`a:b`).
pub fn safe_relative(p: &Path) -> Option<PathBuf> {
    let mut s = PathBuf::new();
    for c in p.components() {
        match c {
            Component::Normal(x) if !x.to_string_lossy().contains(':') => s.push(x),
            Component::CurDir => {}
            _ => return None,
        }
    }
    Some(s)
}

fn without_prefix<'a>(p: &'a Path, base: &Path) -> Option<&'a Path> {
    let mut a = p.components();
    for b in base.components() {
        if !a.next()?.as_os_str().eq_ignore_ascii_case(b.as_os_str()) {
            return None;
        }
    }
    Some(a.as_path())
}
