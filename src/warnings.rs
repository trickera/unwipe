//! Warnings that only show up for those affected.
use crate::catalog::{Category, Item};
use crate::language::{t, tf};
use crate::known_folders::KnownFolders;
use crate::system;
use crate::scan::{Kind, kind};
use std::fs;
use std::path::{Path, PathBuf};

pub fn of_item(i: &mut Item, l: &KnownFolders) {
    match i.id.as_str() {
        "firefox" => i.desc = t("Favorites, history, extensions and saved passwords").into(),
        "claude-code" => i.warnings.push(tf("Chats are tied to the path of each project. On the new Windows, create the user with the same name ({0}) and keep the projects in the same folders.",
            &[&l.folder("HOME").file_name().unwrap_or_default().to_string_lossy()],
        )),
        "look" => i.warnings.push(t("Restore this last, with the programs already installed. Explorer restarts, and you can undo it. Icon and taskbar positions may change if the Windows version is different.").into()),
        "fonts" => i.warnings.push(t("Also tick Windows look: it is what registers the fonts again.").into()),
        "windhawk" => i.warnings.push(t("Install Windhawk first. Some settings live in the system registry and are not saved.").into()),
        "windows" => i.warnings.push(t("On the way back, you choose whether to apply it. It may contain API keys kept in variables.").into()),
        "programs" => i.warnings.push(t("Saves only the list, not the installers. winget installs the noted version, or the current one if it is no longer available.").into()),
        "keys" => i.warnings.push(t("Anyone with the backup and the password can enter your accounts. Use a strong password.").into()),
        _ if i.cat == Category::Browser => chromium(i),
        _ => {}
    }
    if i.cat == Category::Personal {
        let mut v = vec![];
        for r in &i.roots {
            without_remote(r, 5, &mut v);
        }
        if let Some(p) = v.first() {
            let name = p.file_name().unwrap_or_default().to_string_lossy();
            i.warnings.push(match v.len() {
                1 => tf("The Git project {0} has no copy on the internet. If it is not saved, it is lost.", &[&name]),
                n => tf("{0} Git projects here have no copy on the internet, such as {1}. If they are not saved, they are lost.", &[&n, &name]),
            });
        }
    }
}

fn chromium(i: &mut Item) {
    let (mut profiles, mut without) = (0, vec![]);
    for r in &i.roots {
        for e in fs::read_dir(r).into_iter().flatten().flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if n != "Default" && !n.starts_with("Profile ") {
                continue;
            }
            let Ok(t) = fs::read(e.path().join("Preferences")) else { continue };
            let Ok(j) = serde_json::from_slice::<serde_json::Value>(&t) else { continue };
            profiles += 1;
            if j["account_info"].as_array().is_none_or(|a| a.is_empty()) {
                without.push(j["profile"]["name"].as_str().map_or(n.clone(), |x| format!("{x} ({n})")));
            }
        }
    }
    i.desc = match profiles {
        n if n < 2 => t("Favorites, history and extensions").into(),
        n => tf("{0} profiles: favorites, history and extensions", &[&n]),
    };
    i.warnings.push(tf("{0} locks passwords and logins to this Windows, and they will not open on the new one. Sometimes extensions are turned off too. Sync the account or export the passwords before formatting.", &[&i.name]));
    if !without.is_empty() {
        i.warnings.push(tf("No account connected, so nothing syncs: {0}.", &[&without.join(", ")]));
    }
}

/// Repositories without any remote. Only reads the `.git/config` file.
fn without_remote(p: &Path, level: u8, v: &mut Vec<PathBuf>) {
    if level == 0 {
        return;
    }
    if let Ok(c) = fs::read_to_string(p.join(".git").join("config")) {
        if !c.contains("[remote ") {
            v.push(p.to_path_buf());
        }
    }
    for e in fs::read_dir(p).into_iter().flatten().flatten() {
        let n = e.file_name();
        if e.metadata().is_ok_and(|m| kind(&m) == Kind::Folder) && !["node_modules", ".git", "Library", "target", ".venv"].iter().any(|x| n == *x) {
            without_remote(&e.path(), level - 1, v);
        }
    }
}

/// Warnings about the formatting itself, which do not depend on what was ticked.
pub fn machine_wide() -> Vec<String> {
    let mut v = vec![];
    let win = system::windows_drive();
    if !system::license_on_board() {
        v.push(t("This PC has no Windows license stored on the motherboard. Check that you have a key or a digital license before formatting.").into());
    }
    let outside: Vec<String> = system::wsl_disks().into_iter().filter(|(_, p)| system::disk(p) != win).map(|(n, p)| format!("{n} ({})", p.display())).collect();
    if !outside.is_empty() {
        v.push(tf("WSL stays on the other disk, but the new Windows does not know it. Reconnect with `wsl --import-in-place`: {0}.", &[&outside.join(", ")]));
    }
    v.push(tf("During setup, delete only the Windows partition ({0}). The other disks appear in the same list.", &[&win]));
    v
}
