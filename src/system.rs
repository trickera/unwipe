use std::collections::HashSet;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use windows_sys::Win32::System::Diagnostics::ToolHelp::*;
use windows_sys::Win32::System::SystemInformation::GetSystemFirmwareTable;

/// A command without a black window flashing.
pub fn command(exe: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut c = Command::new(exe);
    c.creation_flags(0x0800_0000).stdin(Stdio::null());
    c
}

/// Winget by its own path: just installed, it is not yet in the PATH of whatever was already open.
pub fn winget() -> Command {
    let p = dirs::data_local_dir().unwrap_or_default().join(r"Microsoft\WindowsApps\winget.exe");
    if std::fs::symlink_metadata(&p).is_ok() { command(p) } else { command("winget") }
}

/// Names of the running programs, in lower case.
pub fn open_programs() -> HashSet<String> {
    let mut v = HashSet::new();
    unsafe {
        let h = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if h == INVALID_HANDLE_VALUE {
            return v;
        }
        let mut e: PROCESSENTRY32W = std::mem::zeroed();
        e.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut ok = Process32FirstW(h, &mut e);
        while ok != 0 {
            let n = e.szExeFile.iter().position(|c| *c == 0).unwrap_or(0);
            v.insert(String::from_utf16_lossy(&e.szExeFile[..n]).to_lowercase());
            ok = Process32NextW(h, &mut e);
        }
        CloseHandle(h);
    }
    v
}

pub fn free(p: &Path) -> Option<u64> {
    let mut p = p.to_path_buf();
    while !p.exists() {
        p = p.parent()?.to_path_buf();
    }
    let w: Vec<u16> = p.as_os_str().encode_wide().chain([0]).collect();
    let mut l = 0u64;
    let ok = unsafe { GetDiskFreeSpaceExW(w.as_ptr(), &mut l, std::ptr::null_mut(), std::ptr::null_mut()) };
    (ok != 0).then_some(l)
}

/// Does the PC carry the Windows license in its motherboard (MSDM table)?
pub fn license_on_board() -> bool {
    const ACPI: u32 = u32::from_be_bytes(*b"ACPI");
    let msdm = u32::from_le_bytes(*b"MSDM");
    unsafe { GetSystemFirmwareTable(ACPI, msdm, std::ptr::null_mut(), 0) > 0 }
}

pub fn disk(p: &Path) -> String {
    p.to_string_lossy().trim_start_matches(r"\\?\").chars().take(2).collect::<String>().to_uppercase()
}

pub fn windows_drive() -> String {
    std::env::var("SystemDrive").unwrap_or("C:".into()).to_uppercase()
}

/// Where the WSL disks are, according to the registry.
pub fn wsl_disks() -> Vec<(String, PathBuf)> {
    let Ok(l) = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER).open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Lxss") else { return vec![] };
    l.enum_keys()
        .flatten()
        .filter_map(|k| {
            let k = l.open_subkey(k).ok()?;
            let base: String = k.get_value("BasePath").ok()?;
            Some((k.get_value("DistributionName").ok()?, PathBuf::from(base.trim_start_matches(r"\\?\"))))
        })
        .collect()
}

/// When this Windows was installed, in seconds since 1970.
pub fn windows_since() -> u64 {
    let k = winreg::RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE).open_subkey(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion");
    k.and_then(|k| k.get_value::<u32, _>("InstallDate")).map_or(0, u64::from)
}

/// A file inside System32, asked from Windows and not from the variables, which any program can change.
pub fn system_file(name: &str) -> PathBuf {
    let mut b = [0u16; 260];
    let n = unsafe { windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW(b.as_mut_ptr(), 260) } as usize;
    PathBuf::from(String::from_utf16_lossy(&b[..n.min(260)])).join(name)
}

pub fn hosts_file() -> PathBuf {
    system_file(r"drivers\etc\hosts")
}

pub fn now_seconds() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// `2026-12-26 14h05`, in UTC.
pub fn timestamp(t: u64) -> String {
    let (days, s) = ((t / 86_400) as i64, t % 86_400);
    let z = days + 719_468;
    let (era, doe) = (z.div_euclid(146_097), z.rem_euclid(146_097));
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    format!("{}-{m:02}-{:02} {:02}h{:02}", yoe + era * 400 + i64::from(m <= 2), doy - (153 * mp + 2) / 5 + 1, s / 3600, s % 3600 / 60)
}

/// Reopens this executable as administrator with the given arguments, and waits. False if the user declines.
pub fn as_admin(args: &str) -> std::io::Result<bool> {
    open_as_admin(&std::env::current_exe()?, args)
}

pub fn open_as_admin(exe: &Path, args: &str) -> std::io::Result<bool> {
    Ok(admin_exit_code(exe, args)? == Some(0))
}

/// The exit code of the program, or nothing if the user declines.
pub fn admin_exit_code(exe: &Path, args: &str) -> std::io::Result<Option<u32>> {
    use windows_sys::Win32::System::Threading::{GetExitCodeProcess, INFINITE, WaitForSingleObject};
    use windows_sys::Win32::UI::Shell::{SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW};
    let w = |s: &std::ffi::OsStr| -> Vec<u16> { s.encode_wide().chain([0]).collect() };
    let (exe, verb, args) = (w(exe.as_os_str()), w("runas".as_ref()), w(args.as_ref()));
    unsafe {
        let mut i: SHELLEXECUTEINFOW = std::mem::zeroed();
        i.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
        i.fMask = SEE_MASK_NOCLOSEPROCESS;
        (i.lpVerb, i.lpFile, i.lpParameters) = (verb.as_ptr(), exe.as_ptr(), args.as_ptr());
        if ShellExecuteExW(&mut i) == 0 || i.hProcess.is_null() {
            return Ok(None);
        }
        let mut c = 1;
        WaitForSingleObject(i.hProcess, INFINITE);
        GetExitCodeProcess(i.hProcess, &mut c);
        CloseHandle(i.hProcess);
        Ok(Some(c))
    }
}

/// Tells the running programs that the variables changed.
pub fn announce_variables() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{HWND_BROADCAST, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_SETTINGCHANGE};
    let n: Vec<u16> = "Environment\0".encode_utf16().collect();
    unsafe {
        SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, 0, n.as_ptr() as _, SMTO_ABORTIFHUNG, 2000, std::ptr::null_mut());
    }
}

/// A Windows junction, which needs no administrator. The target may not exist yet.
pub fn link_folder(from: &Path, to: &Path) -> bool {
    let (a, b) = (from.to_string_lossy(), to.to_string_lossy());
    // cmd would interpret these two even inside quotes.
    if a.contains(['%', '"']) || b.contains(['%', '"']) {
        return false;
    }
    let _ = from.parent().map(std::fs::create_dir_all);
    let mut c = command("cmd");
    std::os::windows::process::CommandExt::raw_arg(&mut c, format!("/d /c mklink /J \"{a}\" \"{b}\""));
    c.output().is_ok_and(|s| s.status.success())
}
