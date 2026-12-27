//! Windows settings that remove ads, data collection and weight. All off until the user chooses, and all reversible:
//! the previous value is kept in the registry itself, under `Software\Unwipe`.
use crate::{fail, startup};
use crate::system::command;
use std::io::Result;
use winreg::enums::*;
use winreg::{RegKey, RegValue};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Group {
    Ads,
    Privacy,
    Games,
    Performance,
    Explorer,
}

#[derive(Clone, Copy)]
enum RegData {
    D(u32),
    S(&'static str),
    /// What Windows already does when the value does not exist.
    On(u32),
    /// One `name=value` inside a text with several, separated by `;`.
    Part(&'static str),
}

/// Replaces only this part of the text and keeps the others.
fn with_part(old: &str, part: &str) -> String {
    let name = part.split('=').next().unwrap();
    let kept = old.split(';').filter(|p| !p.trim().is_empty() && p.split('=').next() != Some(name));
    kept.chain([part]).map(|p| format!("{p};")).collect()
}
use RegData::*;

/// The user's account or the whole PC. The latter asks for administrator rights.
#[derive(Clone, Copy, PartialEq)]
enum Hive {
    Account,
    Machine,
}
use Hive::*;

pub struct Setting {
    pub id: &'static str,
    pub group: Group,
    pub name: &'static str,
    pub desc: &'static str,
    values: &'static [(Hive, &'static str, &'static str, RegData)],
}

const CDM: &str = r"Software\Microsoft\Windows\CurrentVersion\ContentDeliveryManager";
const ADVANCED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced";
const EDGE: &str = r"SOFTWARE\Policies\Microsoft\Edge";

pub const SETTINGS: &[Setting] = &[
    Setting { id: "suggestions", group: Group::Ads, name: "Suggestions and self-installed apps", desc: "Removes tips, Start ads and apps Windows downloads without asking", values: &[(Account, CDM, "SilentInstalledAppsEnabled", D(0)), (Account, CDM, "SystemPaneSuggestionsEnabled", D(0)), (Account, CDM, "SoftLandingEnabled", D(0)), (Account, CDM, "SubscribedContent-338388Enabled", D(0)), (Account, CDM, "SubscribedContent-338389Enabled", D(0)), (Account, CDM, "SubscribedContent-338393Enabled", D(0)), (Account, CDM, "SubscribedContent-353694Enabled", D(0)), (Account, CDM, "SubscribedContent-353696Enabled", D(0)), (Account, ADVANCED, "Start_IrisRecommendations", D(0))] },
    Setting { id: "lock-screen", group: Group::Ads, name: "Tips on the lock screen", desc: "Keeps the picture and removes the promotional text", values: &[(Account, CDM, "RotatingLockScreenOverlayEnabled", D(0)), (Account, CDM, "SubscribedContent-338387Enabled", D(0))] },
    Setting { id: "explorer-ads", group: Group::Ads, name: "Ads in File Explorer", desc: "Removes OneDrive and Microsoft 365 notices from folders", values: &[(Account, ADVANCED, "ShowSyncProviderNotifications", D(0))] },
    Setting { id: "bing", group: Group::Ads, name: "Internet in Start search", desc: "Search shows only what is on this PC", values: &[(Account, r"Software\Microsoft\Windows\CurrentVersion\Search", "BingSearchEnabled", D(0)), (Account, r"Software\Policies\Microsoft\Windows\Explorer", "DisableSearchBoxSuggestions", D(1))] },
    Setting { id: "widgets", group: Group::Ads, name: "Widgets and news", desc: "Removes the news panel from the taskbar", values: &[(Machine, r"SOFTWARE\Policies\Microsoft\Dsh", "AllowNewsAndInterests", D(0))] },
    Setting { id: "ad-id", group: Group::Privacy, name: "Advertising ID", desc: "Stops apps from using your profile for ads", values: &[(Account, r"Software\Microsoft\Windows\CurrentVersion\AdvertisingInfo", "Enabled", D(0)), (Account, r"Software\Microsoft\Windows\CurrentVersion\Privacy", "TailoredExperiencesWithDiagnosticDataEnabled", D(0))] },
    Setting { id: "telemetry", group: Group::Privacy, name: "Optional diagnostic data", desc: "Sends Microsoft only the minimum Windows requires", values: &[(Machine, r"SOFTWARE\Policies\Microsoft\Windows\DataCollection", "AllowTelemetry", D(1)), (Account, r"Software\Microsoft\Siuf\Rules", "NumberOfSIUFInPeriod", D(0))] },
    Setting { id: "recall", group: Group::Privacy, name: "Recall", desc: "Stops Windows from storing captures of your screen", values: &[(Machine, r"SOFTWARE\Policies\Microsoft\Windows\WindowsAI", "DisableAIDataAnalysis", D(1))] },
    Setting { id: "delivery", group: Group::Privacy, name: "Uploading updates to other PCs", desc: "Your upload stops serving updates to the internet", values: &[(Machine, r"SOFTWARE\Policies\Microsoft\Windows\DeliveryOptimization", "DODownloadMode", D(0))] },
    Setting { id: "game-mode", group: Group::Games, name: "Turn on Game Mode", desc: "Holds back updates and background work while you play", values: &[(Account, r"Software\Microsoft\GameBar", "AutoGameModeEnabled", On(1))] },
    Setting { id: "windowed", group: Group::Games, name: "Low latency in windowed games", desc: "DirectX 10 and 11 games in borderless get the latency of full screen", values: &[(Account, r"Software\Microsoft\DirectX\UserGpuPreferences", "DirectXUserGlobalSettings", Part("SwapEffectUpgradeEnable=1"))] },
    Setting { id: "hags", group: Group::Games, name: "Turn on hardware GPU scheduling", desc: "Turns the feature on, required by DLSS frame generation. Needs a restart", values: &[(Machine, r"SYSTEM\CurrentControlSet\Control\GraphicsDrivers", "HwSchMode", D(2))] },
    Setting { id: "recording", group: Group::Games, name: "Turn off background game recording", desc: "Turns off Game Bar capture. Keep it if you record with it", values: &[(Account, r"System\GameConfigStore", "GameDVR_Enabled", D(0)), (Account, r"Software\Microsoft\Windows\CurrentVersion\GameDVR", "AppCaptureEnabled", D(0))] },
    Setting { id: "mouse", group: Group::Games, name: "Turn off mouse acceleration", desc: "The pointer always moves in proportion to your hand. Takes effect at the next sign-in", values: &[(Account, r"Control Panel\Mouse", "MouseSpeed", S("0")), (Account, r"Control Panel\Mouse", "MouseThreshold1", S("0")), (Account, r"Control Panel\Mouse", "MouseThreshold2", S("0"))] },
    Setting { id: "sticky-keys", group: Group::Games, name: "Turn off the Sticky Keys shortcut", desc: "Pressing Shift five times no longer pulls you out of the game. Takes effect at the next sign-in", values: &[(Account, r"Control Panel\Accessibility\StickyKeys", "Flags", S("506")), (Account, r"Control Panel\Accessibility\ToggleKeys", "Flags", S("58")), (Account, r"Control Panel\Accessibility\Keyboard Response", "Flags", S("122"))] },
    Setting { id: "memory-integrity", group: Group::Games, name: "Turn off Memory integrity", desc: "Steadier 1% lows, but less protection against malicious drivers. Some anti-cheats require it on. Needs a restart", values: &[(Machine, r"SYSTEM\CurrentControlSet\Control\DeviceGuard\Scenarios\HypervisorEnforcedCodeIntegrity", "Enabled", On(0))] },
    Setting { id: "edge", group: Group::Performance, name: "Edge running hidden", desc: "Edge no longer starts with Windows or keeps running after you close it", values: &[(Machine, EDGE, "StartupBoostEnabled", D(0)), (Machine, EDGE, "BackgroundModeEnabled", D(0))] },
    Setting { id: "fast-startup", group: Group::Performance, name: "Turn off Fast startup", desc: "Shutting down really shuts down, so drivers start clean. Turning on takes a few seconds more", values: &[(Machine, r"SYSTEM\CurrentControlSet\Control\Session Manager\Power", "HiberbootEnabled", D(0))] },
    Setting { id: "extensions", group: Group::Explorer, name: "Show file extensions", desc: "Helps you spot an .exe disguised as a document", values: &[(Account, ADVANCED, "HideFileExt", D(0))] },
    Setting { id: "classic-menu", group: Group::Explorer, name: "Full context menu", desc: "Right-click opens straight to every option", values: &[(Account, r"Software\Classes\CLSID\{86ca1aa0-34aa-4e8b-a509-50c905bae2a2}\InprocServer32", "", S(""))] },
    Setting { id: "end-task", group: Group::Explorer, name: "End task from the taskbar", desc: "Closes a frozen program with a right-click", values: &[(Account, r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced\TaskbarDeveloperSettings", "TaskbarEndTask", D(1))] },
];

/// Apps that come with Windows and few people use. They come back through the Microsoft Store.
pub const APPS: &[(&str, &str)] = &[
    ("Clipchamp.Clipchamp", "Clipchamp"),
    ("Microsoft.BingNews", "Microsoft News"),
    ("Microsoft.BingWeather", "MSN Weather"),
    ("Microsoft.BingSearch", "Bing Search"),
    ("Microsoft.Copilot", "Copilot"),
    ("Microsoft.GetHelp", "Get Help"),
    ("Microsoft.Getstarted", "Tips"),
    ("Microsoft.MicrosoftOfficeHub", "Microsoft 365 Copilot"),
    ("Microsoft.MicrosoftSolitaireCollection", "Solitaire Collection"),
    ("Microsoft.OutlookForWindows", "Outlook (new)"),
    ("Microsoft.People", "People"),
    ("Microsoft.PowerAutomateDesktop", "Power Automate"),
    ("Microsoft.Todos", "Microsoft To Do"),
    ("Microsoft.Windows.DevHome", "Dev Home"),
    ("Microsoft.WindowsFeedbackHub", "Feedback Hub"),
    ("Microsoft.WindowsMaps", "Windows Maps"),
    ("Microsoft.YourPhone", "Phone Link"),
    ("Microsoft.ZuneVideo", "Movies & TV"),
    ("MicrosoftCorporationII.MicrosoftFamily", "Microsoft Family"),
    ("MicrosoftCorporationII.QuickAssist", "Quick Assist"),
    ("MSTeams", "Microsoft Teams"),
    ("7EE7776C.LinkedInforWindows", "LinkedIn"),
];

/// Where the values are written. In the tests, everything lands in a disposable key.
pub struct Registry {
    account: RegKey,
    pc: RegKey,
}

impl Registry {
    pub fn from_windows() -> Self {
        Self { account: RegKey::predef(HKEY_CURRENT_USER), pc: RegKey::predef(HKEY_LOCAL_MACHINE) }
    }
    fn root(&self, r: Hive) -> &RegKey {
        if r == Account { &self.account } else { &self.pc }
    }
}

const BEFORE: &str = r"Software\Unwipe\Before";
const ABSENT: &str = r"Software\Unwipe\Absent";

impl Setting {
    pub fn admin(&self) -> bool {
        self.values.iter().any(|v| v.0 == Machine)
    }

    pub fn is_on(&self, r: &Registry) -> bool {
        self.values.iter().all(|(root, k, n, d)| {
            let Ok(k) = r.root(*root).open_subkey(k) else { return matches!(d, On(_)) };
            match d {
                On(x) => k.get_value::<u32, _>(n).map_or(true, |v| v == *x),
                Part(x) => k.get_value::<String, _>(n).is_ok_and(|v| v.split(';').any(|p| p == *x)),
                D(x) => k.get_value::<u32, _>(n).is_ok_and(|v| v == *x),
                S(x) => k.get_value::<String, _>(n).is_ok_and(|v| v == *x),
            }
        })
    }

    /// Saved by this app, so it can be undone.
    pub fn reversible(&self, r: &Registry) -> bool {
        self.values.iter().any(|(root, k, n, _)| {
            let name = format!("{k}|{n}");
            [BEFORE, ABSENT].iter().any(|g| r.root(*root).open_subkey(g).is_ok_and(|g| g.get_raw_value(&name).is_ok()))
        })
    }

    fn apply(&self, r: &Registry, only: Hive) -> Result<()> {
        for (root, k, n, d) in self.values.iter().filter(|v| v.0 == only) {
            let base = r.root(*root);
            let name = format!("{k}|{n}");
            let (before, _) = base.create_subkey(BEFORE)?;
            let (absent, _) = base.create_subkey(ABSENT)?;
            // Only the first time: applying again must not erase the original value.
            if before.get_raw_value(&name).is_err() && absent.get_raw_value(&name).is_err() {
                match base.open_subkey(k).and_then(|c| c.get_raw_value(n)) {
                    Ok(v) => before.set_raw_value(&name, &v)?,
                    Err(_) => absent.set_value(&name, &1u32)?,
                }
            }
            let (c, _) = base.create_subkey(k)?;
            match d {
                D(x) | On(x) => c.set_value(n, x)?,
                Part(x) => c.set_value(n, &with_part(&c.get_value::<String, _>(n).unwrap_or_default(), x))?,
                S(x) => c.set_value(n, x)?,
            }
        }
        Ok(())
    }

    fn undo(&self, r: &Registry, only: Hive) -> Result<()> {
        for (root, k, n, _) in self.values.iter().filter(|v| v.0 == only) {
            let base = r.root(*root);
            let name = format!("{k}|{n}");
            let stores = |g: &str| base.open_subkey_with_flags(g, KEY_READ | KEY_WRITE).ok();
            if let Some((g, v)) = stores(BEFORE).and_then(|g| g.get_raw_value(&name).ok().map(|v: RegValue| (g, v))) {
                base.create_subkey(k)?.0.set_raw_value(n, &v)?;
                g.delete_value(&name)?;
            } else if let Some(g) = stores(ABSENT).filter(|g| g.get_raw_value(&name).is_ok()) {
                if let Ok(c) = base.open_subkey_with_flags(k, KEY_READ | KEY_WRITE) {
                    let _ = c.delete_value(n);
                }
                // The classic menu only goes away when the key does, the value is not enough.
                if k.contains("CLSID") {
                    let _ = base.delete_subkey(k);
                    let _ = base.delete_subkey(k.rsplit_once('\\').unwrap().0);
                }
                g.delete_value(&name)?;
            }
        }
        Ok(())
    }
}

fn part(ids: &[&str], turn_on: bool, r: &Registry, only: Hive) -> Result<()> {
    for a in SETTINGS.iter().filter(|a| ids.contains(&a.id)) {
        if turn_on { a.apply(r, only)? } else { a.undo(r, only)? }
    }
    Ok(())
}

/// The administrator side. Takes only names from this list, never keys or commands.
pub fn machine_admin_side(ids: &str, turn_on: bool) -> Result<()> {
    let ids: Vec<&str> = ids.split(',').collect();
    startup::change(&ids, turn_on, true)?;
    part(&ids, turn_on, &Registry::from_windows(), Machine)
}

/// Applies or undoes. If any item applies to the whole PC, Windows asks for permission once.
pub fn change(ids: &[&str], turn_on: bool) -> Result<()> {
    if SETTINGS.iter().any(|a| ids.contains(&a.id) && a.admin()) || startup::needs_admin(ids) {
        let ok = crate::system::as_admin(&format!("--elevated {} {}", if turn_on { "on" } else { "undo" }, ids.join(",")))?;
        if !ok {
            return Err(fail("Windows did not grant administrator permission, so nothing changed."));
        }
    }
    startup::change(ids, turn_on, false)?;
    part(ids, turn_on, &Registry::from_windows(), Account)
}

pub fn installed_apps() -> Vec<&'static (&'static str, &'static str)> {
    let s = command("powershell").args(["-NoProfile", "-Command", "Get-AppxPackage | % Name"]).output().map(|s| String::from_utf8_lossy(&s.stdout).into_owned()).unwrap_or_default();
    let v: Vec<&str> = s.lines().map(str::trim).collect();
    APPS.iter().filter(|a| v.iter().any(|n| n.eq_ignore_ascii_case(a.0))).collect()
}

/// Returns the ones that were not removed.
pub fn remove_apps(names: &[&str]) -> Vec<&'static str> {
    APPS.iter()
        .filter(|a| names.contains(&a.0))
        .filter(|a| {
            let ps = format!("$ErrorActionPreference='Stop'; Get-AppxPackage -Name '{}' | Remove-AppxPackage", a.0);
            !command("powershell").args(["-NoProfile", "-Command", &ps]).output().is_ok_and(|s| s.status.success())
        })
        .map(|a| a.1)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn applies_and_undoes_leaving_it_as_it_was() {
        let me = RegKey::predef(HKEY_CURRENT_USER);
        let root = format!(r"Software\Unwipe-cleanup-{}", std::process::id());
        let (account, _) = me.create_subkey(format!(r"{root}\account")).unwrap();
        let (pc, _) = me.create_subkey(format!(r"{root}\machine")).unwrap();
        account.create_subkey(ADVANCED).unwrap().0.set_value("HideFileExt", &1u32).unwrap();
        let r = Registry { account, pc };
        let all_items: Vec<&str> = SETTINGS.iter().map(|a| a.id).collect();
        let bad = (|| {
            for _ in 0..2 {
                part(&all_items, true, &r, Account).unwrap();
                part(&all_items, true, &r, Machine).unwrap();
            }
            if let Some(a) = SETTINGS.iter().find(|a| !a.is_on(&r) || !a.reversible(&r)) {
                return Some(a.id);
            }
            part(&all_items, false, &r, Account).unwrap();
            part(&all_items, false, &r, Machine).unwrap();
            SETTINGS.iter().find(|a| (a.is_on(&r) && !a.values.iter().all(|v| matches!(v.3, On(_)))) || a.reversible(&r)).map(|a| a.id)
        })();
        let ext: u32 = r.account.open_subkey(ADVANCED).unwrap().get_value("HideFileExt").unwrap();
        let iris = r.account.open_subkey(ADVANCED).unwrap().get_raw_value("Start_IrisRecommendations").is_ok();
        me.delete_subkey_all(&root).unwrap();
        assert_eq!((bad, ext, iris), (None, 1, false));
    }

    #[test]
    fn a_part_does_not_touch_the_others() {
        assert_eq!(with_part("", "Swap=1"), "Swap=1;");
        assert_eq!(with_part("VRR=0;Swap=0;Other=2;", "Swap=1"), "VRR=0;Other=2;Swap=1;");
    }
}
