//! Programs that start with Windows. Nothing is removed: it is the same switch as the one in Task Manager.
use std::io::Result;
use winreg::enums::*;
use winreg::{RegKey, RegValue};

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_32: &str = r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Run";
const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved";
/// The Windows Security icon stays.
const UNTOUCHED: &[&str] = &["SecurityHealth"];

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    /// `startup:` and the place and name in hexadecimal, so it can travel in a command line.
    pub id: String,
    pub name: String,
    pub command: String,
    pub machine: bool,
    pub off: bool,
    /// The key under `StartupApproved` that holds the switch.
    kind: &'static str,
}

fn root(machine: bool) -> RegKey {
    RegKey::predef(if machine { HKEY_LOCAL_MACHINE } else { HKEY_CURRENT_USER })
}

/// An odd first byte means turned off.
fn is_off(v: &[u8]) -> bool {
    v.first().is_some_and(|b| b % 2 == 1)
}

pub fn entries() -> Vec<Entry> {
    let mut v = vec![];
    let mut add = |machine: bool, kind: &'static str, name: String, command: String| {
        if name.is_empty() || UNTOUCHED.contains(&name.as_str()) {
            return;
        }
        let off = root(machine).open_subkey(format!(r"{APPROVED}\{kind}")).and_then(|k| k.get_raw_value(&name)).is_ok_and(|x| is_off(&x.bytes));
        let hex: String = format!("{machine}|{kind}|{name}").bytes().map(|b| format!("{b:02x}")).collect();
        v.push(Entry { id: format!("startup:{hex}"), name, command, machine, off, kind });
    };
    for (machine, key, kind) in [(false, RUN, "Run"), (true, RUN, "Run"), (true, RUN_32, "Run32")] {
        let Ok(k) = root(machine).open_subkey(key) else { continue };
        for (name, _) in k.enum_values().flatten() {
            let command = k.get_value(&name).unwrap_or_default();
            add(machine, kind, name, command);
        }
    }
    let menu = r"Microsoft\Windows\Start Menu\Programs\Startup";
    let common = std::env::var_os("ProgramData").map(std::path::PathBuf::from);
    for (machine, base) in [(false, dirs::config_dir()), (true, common)] {
        for f in base.and_then(|b| std::fs::read_dir(b.join(menu)).ok()).into_iter().flatten().flatten() {
            let name = f.file_name().to_string_lossy().into_owned();
            if !name.eq_ignore_ascii_case("desktop.ini") {
                add(machine, "StartupFolder", name, f.path().display().to_string());
            }
        }
    }
    v.sort_by_key(|e| e.name.to_lowercase());
    v
}

pub fn needs_admin(ids: &[&str]) -> bool {
    ids.iter().any(|i| i.starts_with("startup:")) && entries().iter().any(|e| e.machine && ids.contains(&e.id.as_str()))
}

/// Turns the given ones off, or back on. Only touches what is really in the list, so an unknown id does nothing.
pub fn change(ids: &[&str], off: bool, machine: bool) -> Result<()> {
    if !ids.iter().any(|i| i.starts_with("startup:")) {
        return Ok(());
    }
    for e in entries().iter().filter(|e| e.machine == machine && ids.contains(&e.id.as_str())) {
        let (k, _) = root(machine).create_subkey(format!(r"{APPROVED}\{}", e.kind))?;
        let mut bytes = vec![0u8; 12];
        bytes[0] = if off { 3 } else { 2 };
        k.set_raw_value(&e.name, &RegValue { bytes: bytes.into(), vtype: REG_BINARY })?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turns_off_and_on_without_removing() {
        assert!(is_off(&[3, 0]) && is_off(&[7]) && !is_off(&[2]) && !is_off(&[6]) && !is_off(&[]));
        let name = format!("unwipe-test-{}", std::process::id());
        let run = root(false).create_subkey(RUN).unwrap().0;
        run.set_value(&name, &"none.exe").unwrap();
        let find = || entries().into_iter().find(|e| e.name == name).unwrap();
        let (id, before) = (find().id, find().off);
        let after: Vec<bool> = [true, false].map(|off| { change(&[&id, "startup:zz"], off, false).unwrap(); find().off }).into();
        let still_there = run.get_value::<String, _>(&name).is_ok();
        run.delete_value(&name).unwrap();
        root(false).open_subkey_with_flags(format!(r"{APPROVED}\Run"), KEY_WRITE).unwrap().delete_value(&name).unwrap();
        assert_eq!((before, after, still_there), (false, vec![true, false], true));
    }
}
