//! Deletion. Every safeguard is checked again here, at the moment of deleting.
use super::rules::{vaults, untouchable, judge_worktree, wide, bin_usage};
use super::*;
use std::collections::HashSet;
use std::fs;
use windows_sys::Win32::Storage::FileSystem::GetVolumeNameForVolumeMountPointW;
use windows_sys::Win32::UI::Shell::{SHEmptyRecycleBinW, ShellExecuteW};
use winreg::RegKey;
use winreg::enums::HKEY_CURRENT_USER;

const SUFFIX: &str = ".unwipe-deleting";

pub const IN_BIN: &str = "in the Recycle Bin";

pub enum Outcome {
    Deleted { destination: &'static str, warning: Option<String> },
    Opened,
}

/// Refuses whole drives, system folders, personal folders, credential vaults, links and anything that contains one of those.
pub fn check_deletable(p: &Path) -> Result<PathBuf, String> {
    let m = fs::symlink_metadata(p).map_err(|_| t("no longer exists").to_string())?;
    if m.is_symlink() {
        return Err(t("is a shortcut to another place").into());
    }
    let real = fs::canonicalize(p).map_err(|e| tf("could not check the path: {0}", &[&e]))?;
    let k = key(Path::new(real.to_string_lossy().trim_start_matches(r"\\?\")));
    if k.len() < 4 || k.starts_with("unc\\") {
        return Err(t("is a whole disk or a network folder").into());
    }
    if untouchable().iter().any(|i| inside(i, &k)) {
        return Err(t("is a system or personal folder, or has one inside").into());
    }
    if vaults().iter().any(|c| inside(&k, c) || inside(c, &k)) {
        return Err(t("is a protected folder (credentials, AIs or Windows)").into());
    }
    if let Ok(exe) = std::env::current_exe()
        && inside(&key(&exe), &k)
    {
        return Err(t("is the folder this app is running from").into());
    }
    if has_backup(&real, 4) {
        return Err(t("has an Unwipe backup inside").into());
    }
    Ok(real)
}

fn has_backup(p: &Path, depth: u8) -> bool {
    p.join(crate::backup::MANIFEST).exists()
        || (depth > 0 && fs::read_dir(p).into_iter().flatten().flatten().any(|e| e.file_type().is_ok_and(|t| t.is_dir()) && has_backup(&e.path(), depth - 1)))
}

fn remove_path(p: &Path) -> std::io::Result<()> {
    let m = fs::symlink_metadata(p)?;
    let unlock = || {
        let mut perm = m.permissions();
        if perm.readonly() {
            #[allow(clippy::permissions_set_readonly_false)]
            perm.set_readonly(false);
            let _ = fs::set_permissions(p, perm);
        }
    };
    if m.is_symlink() {
        // Only the link is removed. Its target stays where it is.
        return fs::remove_dir(p).or_else(|_| fs::remove_file(p));
    }
    if !m.is_dir() {
        return fs::remove_file(p).or_else(|_| {
            unlock();
            fs::remove_file(p)
        });
    }
    let mut fail = None;
    for e in fs::read_dir(p)? {
        if let Err(x) = remove_path(&e?.path()) {
            fail = Some(x);
        }
    }
    if let Some(x) = fail {
        return Err(x);
    }
    fs::remove_dir(p).or_else(|_| {
        unlock();
        fs::remove_dir(p)
    })
}

/// Renames before deleting: if a program is using the folder, it fails here and nothing is lost.
fn delete_for_good(p: &Path) -> Result<(), String> {
    let real = check_deletable(p)?;
    let mut name = real.file_name().ok_or("?")?.to_os_string();
    if name.to_string_lossy().ends_with(SUFFIX) {
        return remove_path(&real).map_err(|e| e.to_string());
    }
    name.push(SUFFIX);
    let renamed = real.with_file_name(name);
    if renamed.exists() {
        return Err(tf("{0} already exists", &[&renamed.display()]));
    }
    fs::rename(&real, &renamed).map_err(|e| match e.raw_os_error() {
        Some(5 | 32 | 33) => t("in use by a program, or no permission. Nothing was deleted").to_string(),
        _ => tf("{0}. Nothing was deleted", &[&e]),
    })?;
    remove_path(&renamed).map_err(|e| tf("deleted only part of it. The rest is in {0} ({1})", &[&renamed.display(), &e]))
}

/// Free space in the drive's Recycle Bin. `None` if it could not be determined.
pub fn fits_in_bin(p: &Path) -> Option<u64> {
    let root = format!("{}\\", p.to_string_lossy().trim_start_matches(r"\\?\").get(..2)?);
    let mut b = [0u16; 64];
    if unsafe { GetVolumeNameForVolumeMountPointW(wide(&root).as_ptr(), b.as_mut_ptr(), 64) } == 0 {
        return None;
    }
    let volume = String::from_utf16_lossy(&b);
    let guid = &volume[volume.find('{')?..=volume.find('}')?];
    let k = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(format!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\BitBucket\Volume\{guid}"))
        .ok()?;
    if k.get_value::<u32, _>("NukeOnDelete").unwrap_or(0) == 1 {
        return Some(0);
    }
    let max = u64::from(k.get_value::<u32, _>("MaxCapacity").ok()?) * MB;
    Some(max.saturating_sub(bin_usage(&root).0))
}

pub fn needs_delete_for_good(i: &Item) -> bool {
    i.action == Action::RecycleBin && i.paths.iter().any(|p| fits_in_bin(p).is_none_or(|l| l < i.size))
}

pub fn open(cmd: &str) -> Result<(), String> {
    let (target, args) = if cmd.contains("://") || cmd.starts_with("ms-settings:") { (cmd.to_string(), String::new()) } else { programs::split_command(cmd) };
    let r = unsafe {
        ShellExecuteW(std::ptr::null_mut(), wide("open").as_ptr(), wide(&target).as_ptr(), wide(&args).as_ptr(), std::ptr::null(), 1)
    };
    if r as usize > 32 { Ok(()) } else { Err(t("Windows could not open it, or you cancelled").into()) }
}

pub fn execute(i: &Item, days: i64, without_bin: bool) -> Result<Outcome, String> {
    let direct = |warning| Ok(Outcome::Deleted { destination: "deleted for good", warning });
    match &i.action {
        Action::Nothing => Err(t("this item is protected").into()),
        Action::Open { command } => open(command).map(|_| Outcome::Opened),
        Action::EmptyBin { disk } => match unsafe { SHEmptyRecycleBinW(std::ptr::null_mut(), wide(disk).as_ptr(), 7) } {
            0 => direct(None),
            e => Err(tf("Windows returned the error {0}", &[&format!("{e:#x}")])),
        },
        Action::Worktree { main_repo } => {
            let p = i.paths.first().ok_or("?")?;
            let last_used = rules::activity(p, true, newest_file(p));
            let (verdict, reason, ..) = judge_worktree(p, last_used, days);
            if verdict != Verdict::Delete {
                return Err(tf("changed since the scan: {0}", &[&reason]));
            }
            delete_for_good(p)?;
            let warning = (!git::forget_worktree(main_repo, p)).then(|| t("the folder is gone, but the record stayed. Run `git worktree prune` in the main repository").into());
            direct(warning)
        }
        Action::Direct => {
            if i.cat == Category::Regenerable {
                check_generated(&i.paths[0])?;
            }
            let mut errors = vec![];
            for p in &i.paths {
                if i.cat == Category::Temporary && scan::measure(p).is_none_or(|(_, n)| days_since(n) < rules::TEMP_DAYS) {
                    continue; // In use again since the scan.
                }
                if let Err(e) = delete_for_good(p) {
                    errors.push(e);
                }
            }
            match (errors.len(), i.paths.len()) {
                (0, _) => direct(None),
                (e, n) if e < n => direct(Some(tf("{0} of {1} stayed, in use by a program", &[&e, &n]))),
                _ => Err(errors.swap_remove(0)),
            }
        }
        Action::RecycleBin => {
            for p in &i.paths {
                check_deletable(p)?;
            }
            if needs_delete_for_good(i) {
                if !without_bin {
                    return Err(t("does not fit in the Recycle Bin. Tick the option to delete for good to remove it").into());
                }
                for p in &i.paths {
                    delete_for_good(p)?;
                }
                return direct(None);
            }
            trash::delete_all(&i.paths).map_err(|e| tf("the Recycle Bin refused: {0}", &[&e]))?;
            match i.paths.iter().find(|p| p.exists()) {
                Some(p) => Err(tf("the Recycle Bin did not take {0}", &[&p.display()])),
                None => Ok(Outcome::Deleted { destination: IN_BIN, warning: None }),
            }
        }
    }
}

fn newest_file(p: &Path) -> i64 {
    let prog = crate::Progress::default();
    scan::Scanner { prog: &prog, findings: Default::default(), outside: vec![], denied: Default::default() }.disk(p).newest
}

/// Is the folder still what the scan said it was?
fn check_generated(p: &Path) -> Result<(), String> {
    let parent_path = p.parent().ok_or("?")?;
    let siblings: HashSet<String> = fs::read_dir(parent_path).map_err(|e| e.to_string())?.flatten().map(|e| e.file_name().to_string_lossy().to_lowercase()).collect();
    let name = p.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
    match scan::regenerable(parent_path, &name, &siblings, true) {
        Some((_, true)) => Ok(()),
        _ => Err(t("changed since the scan, so I can no longer be sure it can be generated again").into()),
    }
}
