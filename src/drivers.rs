//! Looks for newer drivers only where they are official: Windows Update and the makers' own sites.
//! Nothing installs without a click, and every installer has its digital signature checked first.
use crate::language::{t, tf};
use crate::lists::{ps, quoted};
use crate::system::{admin_exit_code, command, system_file};
use crate::{Progress, fail};
use std::collections::HashMap;
use std::io::Result;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::Relaxed;

#[derive(Default, Debug, Clone, serde::Deserialize)]
#[serde(default)]
pub struct Hardware {
    pub gpus: Vec<Gpu>,
    pub cpu: String,
    pub maker: String,
    pub model: String,
    pub laptop: bool,
    pub intel: bool,
    /// Present and without any driver.
    pub missing: Vec<Device>,
}

#[derive(Default, Debug, Clone, serde::Deserialize)]
#[serde(default)]
pub struct Gpu {
    pub name: String,
    pub version: String,
}

#[derive(Default, Debug, Clone, PartialEq, serde::Deserialize)]
#[serde(default)]
pub struct Device {
    pub name: String,
    pub id: String,
}

/// A driver Windows Update offers for something connected to this PC.
#[derive(Default, Debug, Clone, serde::Deserialize)]
#[serde(default)]
pub struct Update {
    pub id: String,
    pub title: String,
    pub device: String,
    pub hardware: String,
    pub provider: String,
    pub date: String,
    pub size: u64,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Maker {
    Nvidia,
    Amd,
    Intel,
}

impl Maker {
    pub fn name(self) -> &'static str {
        ["NVIDIA", "AMD", "Intel"][self as usize]
    }
    /// Who has to have signed the installer.
    fn signer(self) -> &'static str {
        ["NVIDIA", "Advanced Micro Devices", "Intel"][self as usize]
    }
    pub fn site(self) -> &'static str {
        ["https://www.nvidia.com/en-us/drivers/", "https://www.amd.com/en/support/download/drivers.html", "https://www.intel.com/content/www/us/en/support/detect.html"][self as usize]
    }
    fn hosts(self) -> &'static [&'static str] {
        [&["us.download.nvidia.com", "international.download.nvidia.com"][..], &["drivers.amd.com"], &["dsadata.intel.com"]][self as usize]
    }
}

/// An installer on the maker's site.
#[derive(Clone, Debug)]
pub struct Package {
    pub maker: Maker,
    pub name: String,
    pub installed: String,
    /// Empty when the installer itself finds out what is missing.
    pub latest: String,
    pub date: String,
    pub url: String,
    pub size: u64,
}

impl Package {
    pub fn up_to_date(&self) -> bool {
        !self.latest.is_empty() && number(&self.installed) >= number(&self.latest)
    }
}

#[derive(Default, Debug, Clone)]
pub struct Found {
    pub hardware: Hardware,
    pub packages: Vec<Package>,
    pub updates: Vec<Update>,
    /// Sources that did not answer.
    pub failures: Vec<String>,
}

const HARDWARE: &str = r#"
$all=Get-CimInstance Win32_PnPEntity; $here=@($all | ? Present)
$b=Get-CimInstance Win32_BaseBoard; $c=Get-CimInstance Win32_ComputerSystem
$laptop=@((Get-CimInstance Win32_SystemEnclosure).ChassisTypes | ? { $_ -in 8,9,10,11,14,30,31,32 }).Count -gt 0
$oem=$c.Model -and $c.Model -notmatch 'System Product Name|To Be Filled|Default string'
ConvertTo-Json -Compress -Depth 4 @{
 gpus=@(Get-CimInstance Win32_VideoController | ? PNPDeviceID -like 'PCI\*' | % { @{name="$($_.Name)";version="$($_.DriverVersion)"} })
 cpu="$(@(Get-CimInstance Win32_Processor)[0].Name)"
 maker="$(if($oem){$c.Manufacturer}else{$b.Manufacturer})"; model="$(if($oem){$c.Model}else{$b.Product})"
 laptop=$laptop; intel=@($here | ? PNPDeviceID -like 'PCI\VEN_8086*').Count -gt 0
 missing=@($here | ? ConfigManagerErrorCode -eq 28 | % { @{name="$($_.Name)";id="$(@($_.HardwareID)[0])"} })
}"#;

/// Windows Update also offers drivers for things plugged in long ago: only what is present now counts.
/// Where WMI is broken or blocked, `pnputil` tells what is present, without the names.
const UPDATES: &str = r#"
$ErrorActionPreference='Stop'; $here=@{}
try { Get-CimInstance Win32_PnPEntity | ? Present | % { $n=$_.Name; @($_.HardwareID)+@($_.CompatibleID) | ? { $_ } | % { if(!$here[$_]){ $here[$_]="$n" } } } }
catch { pnputil /enum-devices /connected /ids | % { if($_ -match '(\S+\\\S+)\s*$'){ $here[$matches[1]]='' } } }
$q=(New-Object -ComObject Microsoft.Update.Session).CreateUpdateSearcher(); $q.ServerSelection=2
$r=$q.Search("IsInstalled=0 and IsHidden=0 and Type='Driver'")
ConvertTo-Json -Compress -Depth 4 @($r.Updates | ? { $here.ContainsKey("$($_.DriverHardwareID)") } | % { @{
 id=$_.Identity.UpdateID; title=$_.Title; device=$here["$($_.DriverHardwareID)"]; hardware="$($_.DriverHardwareID)"; provider="$($_.DriverProvider)"
 date=$_.DriverVerDate.ToString('yyyy-MM-dd'); size=[uint64]$_.MaxDownloadSize } })"#;

fn curl(args: &[&str]) -> std::process::Command {
    let mut c = command(system_file("curl.exe"));
    c.args(["--proto", "=https", "--proto-redir", "=https", "-fsSL", "-A", "Mozilla/5.0 (Windows NT 10.0; Win64; x64)"]).args(args);
    c
}

fn page(url: &str) -> Option<String> {
    let s = curl(&["--max-time", "40", url]).output().ok()?;
    s.status.success().then(|| String::from_utf8_lossy(&s.stdout).into_owned())
}

/// `32.0.16.1088` is how Windows writes NVIDIA's 610.88.
fn nvidia_version(windows: &str) -> String {
    let d: String = windows.chars().filter(char::is_ascii_digit).collect();
    if d.len() < 5 { String::new() } else { format!("{}.{}", &d[d.len() - 5..d.len() - 2], &d[d.len() - 2..]) }
}

fn number(v: &str) -> Vec<u32> {
    v.split('.').map(|p| p.parse().unwrap_or(0)).collect()
}

/// The (series, name, number) lines of NVIDIA's product list.
fn values(xml: &str) -> Vec<(&str, &str, &str)> {
    let between = |s: &'static str, e: &'static str| move |x: &'_ str| -> Option<(usize, usize)> { let a = x.find(s)? + s.len(); Some((a, a + x[a..].find(e)?)) };
    xml.split("<LookupValue ").skip(1).filter_map(|x| {
        let cut = |s, e| between(s, e)(x).map(|(a, b)| x[a..b].trim());
        Some((cut("ParentID=\"", "\"")?, cut("<Name>", "</Name>")?, cut("<Value>", "</Value>")?))
    }).collect()
}

/// (series, product) of the card. Some names exist both on desktops and on laptops.
fn nvidia_product(name: &str, products: &str, series: &str, laptop: bool) -> Option<(String, String)> {
    let plain = |s: &str| s.to_lowercase().replace("nvidia ", "").trim().to_owned();
    let portable: HashMap<&str, bool> = values(series).into_iter().map(|(_, n, v)| (v, n.contains("Notebook"))).collect();
    let all = values(products);
    let mut v: Vec<_> = all.iter().filter(|p| plain(p.1) == plain(name)).collect();
    v.sort_by_key(|p| portable.get(p.0) != Some(&laptop));
    v.first().map(|p| (p.0.to_owned(), p.2.to_owned()))
}

fn nvidia(g: &Gpu, laptop: bool) -> Option<Package> {
    let list = |n: u8| page(&format!("https://www.nvidia.com/Download/API/lookupValueSearch.aspx?TypeID={n}"));
    let (series, product) = nvidia_product(&g.name, &list(3)?, &list(2)?, laptop)?;
    let build: u32 = winreg::RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE).open_subkey(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion").ok()?.get_value::<String, _>("CurrentBuildNumber").ok()?.parse().ok()?;
    let system = if build >= 22000 { 135 } else { 57 };
    let s = page(&format!("https://gfwsl.geforce.com/services_toolkit/services/com/nvidia/services/AjaxDriverService.php?func=DriverManualLookup&psfid={series}&pfid={product}&osID={system}&languageCode=1033&beta=0&isWHQL=1&dltype=-1&dch=1&upCRD=0&sort1=0&numberOfResults=1"))?;
    nvidia_answer(&s, g)
}

fn nvidia_answer(s: &str, g: &Gpu) -> Option<Package> {
    let j: serde_json::Value = serde_json::from_str(s).ok()?;
    let d = &j["IDS"][0]["downloadInfo"];
    let text = |k: &str| d[k].as_str().unwrap_or_default().to_owned();
    let (n, unit) = d["DownloadURLFileSize"].as_str().unwrap_or_default().split_once(' ').unwrap_or_default();
    let size = n.parse::<f64>().unwrap_or(0.0) * if unit == "GB" { (1u64 << 30) as f64 } else { (1u64 << 20) as f64 };
    let p = Package { maker: Maker::Nvidia, name: g.name.clone(), installed: nvidia_version(&g.version), latest: text("Version"), date: text("ReleaseDateTime").split_once(' ').unwrap_or_default().1.to_owned(), url: text("DownloadURL"), size: size as u64 };
    (!p.latest.is_empty() && file_name(p.maker, &p.url).is_some()).then_some(p)
}

/// The small AMD installer, which detects the card and the chipset by itself.
fn amd_link(html: &str) -> Option<String> {
    html.split('"').find(|u| u.starts_with("https://drivers.amd.com/drivers/installer/") && u.contains("minimalsetup") && u.ends_with(".exe")).map(str::to_owned)
}

/// The name to save under, if the address is really the maker's.
fn file_name(m: Maker, url: &str) -> Option<String> {
    let (host, path) = url.strip_prefix("https://")?.split_once('/')?;
    if !m.hosts().contains(&host) {
        return None;
    }
    let n = if m == Maker::Intel { "Intel-Driver-and-Support-Assistant-Installer.exe" } else { path.rsplit('/').next()? };
    let safe = n.len() < 160 && n.ends_with(".exe") && n.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b));
    safe.then(|| n.to_owned())
}

pub fn search() -> std::result::Result<Found, String> {
    let hardware: Hardware = serde_json::from_str(&ps(HARDWARE)?).map_err(|e| e.to_string())?;
    let h = &hardware;
    let gpu = |s: &str| h.gpus.iter().find(|g| g.name.to_uppercase().contains(s));
    let mut failures = vec![];
    let (updates, packages) = std::thread::scope(|s| {
        let updates = s.spawn(|| ps(UPDATES).and_then(|s| serde_json::from_str::<Vec<Update>>(if s.is_empty() { "[]" } else { &s }).map_err(|e| e.to_string())));
        let mut packages = vec![];
        if let Some(g) = gpu("NVIDIA") {
            match nvidia(g, h.laptop) {
                Some(p) => packages.push(p),
                None => failures.push("NVIDIA".to_owned()),
            }
        }
        let card = gpu("AMD").or(gpu("RADEON"));
        if card.is_some() || h.cpu.contains("AMD") {
            match page(Maker::Amd.site()).and_then(|s| amd_link(&s)) {
                Some(url) => packages.push(Package { maker: Maker::Amd, name: card.map_or(t("AMD chipset").into(), |g| g.name.clone()), installed: String::new(), latest: String::new(), date: String::new(), url, size: 0 }),
                None => failures.push("AMD".to_owned()),
            }
        }
        if h.intel {
            packages.push(Package { maker: Maker::Intel, name: t("Intel parts").into(), installed: String::new(), latest: String::new(), date: String::new(), url: "https://dsadata.intel.com/installer".into(), size: 0 });
        }
        (updates.join().unwrap(), packages)
    });
    let mut updates = updates.unwrap_or_else(|_| {
        failures.push("Windows Update".to_owned());
        vec![]
    });
    // The card's own site is always ahead of Windows Update.
    if packages.iter().any(|p| p.maker == Maker::Nvidia) {
        updates.retain(|u| !(u.hardware.to_lowercase().starts_with(r"pci\ven_10de") && u.title.to_lowercase().contains("display")));
    }
    Ok(Found { packages, updates, failures, hardware })
}

/// Downloads to the Downloads folder and only delivers the file if the maker signed it.
pub fn download(p: &Package, prog: &Progress) -> Result<PathBuf> {
    let name = file_name(p.maker, &p.url).ok_or_else(|| fail("The address is not the maker's, so nothing was downloaded."))?;
    let folder = dirs::download_dir().unwrap_or_else(std::env::temp_dir);
    let target = folder.join(&name);
    if target.is_file() && signed_by(&target, p.maker) {
        return Ok(target);
    }
    let part = folder.join(format!("{name}.part"));
    prog.total.store(p.size, Relaxed);
    let mut child = curl(&["--retry", "3", "-e", p.maker.site(), "-o"]).arg(&part).arg(&p.url).spawn()?;
    let ok = loop {
        if let Some(s) = child.try_wait()? {
            break s.success();
        }
        if prog.canceled() {
            let _ = child.kill();
            let _ = child.wait();
            break false;
        }
        prog.bytes.store(std::fs::metadata(&part).map_or(0, |m| m.len()), Relaxed);
        std::thread::sleep(std::time::Duration::from_millis(150));
    };
    if !ok {
        let _ = std::fs::remove_file(&part);
        return Err(if prog.canceled() { fail("cancelled") } else { fail("The download did not finish. Check the internet and try again.") });
    }
    // Windows only recognizes the signature of a file that ends in .exe.
    let checked = folder.join(format!("unwipe-{}-{name}", std::process::id()));
    std::fs::rename(&part, &checked)?;
    if !signed_by(&checked, p.maker) {
        let _ = std::fs::remove_file(&checked);
        return Err(fail("The file does not have the maker's signature, so I deleted it."));
    }
    let _ = std::fs::remove_file(&target);
    std::fs::rename(&checked, &target)?;
    Ok(target)
}

fn signed_by(p: &Path, m: Maker) -> bool {
    let s = ps(&format!("$s=Get-AuthenticodeSignature -LiteralPath {}; \"$($s.Status)|$($s.SignerCertificate.Subject)\"", quoted(&p.display().to_string()))).unwrap_or_default();
    trusted(&s, m)
}

fn trusted(s: &str, m: Maker) -> bool {
    let Some(subject) = s.trim().strip_prefix("Valid|") else { return false };
    subject.split(['=', ',', '"']).any(|x| x.trim_start().starts_with(m.signer()))
}

/// Opens the maker's installer. Windows asks for permission, and the choices are the user's.
pub fn run_installer(p: &Path, m: Maker) -> Result<()> {
    // It sat in Downloads since the check.
    if !signed_by(p, m) {
        return Err(fail("The file does not have the maker's signature, so I did not open it."));
    }
    std::process::Command::new(system_file(r"..\explorer.exe")).arg(p).spawn().map(drop)
}

fn valid_id(s: &str) -> bool {
    s.len() == 36 && s.bytes().enumerate().all(|(i, b)| if [8, 13, 18, 23].contains(&i) { b == b'-' } else { b.is_ascii_hexdigit() })
}

const RESTART: u32 = 10;

/// Installs through Windows Update. Returns whether a restart is needed.
pub fn install(ids: &[&str]) -> std::result::Result<bool, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    match admin_exit_code(&exe, &format!("--elevated-drivers install {}", ids.join(","))).map_err(|e| e.to_string())? {
        Some(0) => Ok(false),
        Some(RESTART) => Ok(true),
        None => Err(t("Windows did not grant administrator permission, so nothing changed.").into()),
        Some(c) => Err(tf("Windows Update did not install everything (code {0}). Try again in Windows Settings.", &[&c])),
    }
}

/// The administrator side: takes only update numbers and asks Windows Update itself for them.
pub fn admin_side(ids: &str) -> u32 {
    let ids: Vec<&str> = ids.split(',').collect();
    if !ids.iter().all(|i| valid_id(i)) {
        return 2;
    }
    let list = ids.iter().map(|i| quoted(i)).collect::<Vec<_>>().join(",");
    let script = format!(
        r#"$ErrorActionPreference='Stop'; $ids=@({list}); try {{
$s=New-Object -ComObject Microsoft.Update.Session; $q=$s.CreateUpdateSearcher(); $q.ServerSelection=2
$c=New-Object -ComObject Microsoft.Update.UpdateColl
$q.Search("IsInstalled=0 and Type='Driver'").Updates | ? {{ $ids -contains $_.Identity.UpdateID }} | % {{ if(!$_.EulaAccepted){{ $_.AcceptEula() }}; [void]$c.Add($_) }}
if($c.Count -eq 0){{ exit 4 }}
try {{ Checkpoint-Computer -Description 'Unwipe: drivers' -RestorePointType DEVICE_DRIVER_INSTALL }} catch {{}}
$d=$s.CreateUpdateDownloader(); $d.Updates=$c; if($d.Download().ResultCode -ne 2){{ exit 5 }}
$i=$s.CreateUpdateInstaller(); $i.Updates=$c; $r=$i.Install()
if($r.ResultCode -ne 2){{ exit 6 }}; if($r.RebootRequired){{ exit {RESTART} }}; exit 0 }} catch {{ exit 7 }}"#
    );
    // By its full path: this side runs as administrator.
    let s = command(system_file(r"WindowsPowerShell\v1.0\powershell.exe")).args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", &script]).status();
    s.ok().and_then(|s| s.code()).map_or(3, |c| c as u32)
}

/// Where the maker of the PC or of the motherboard publishes its drivers.
pub fn support_page(maker: &str) -> Option<&'static str> {
    let m = maker.to_lowercase();
    [
        ("asus", "https://www.asus.com/support/download-center/"),
        ("gigabyte", "https://www.gigabyte.com/Support/Consumer"),
        ("micro-star", "https://www.msi.com/support/download"),
        ("msi", "https://www.msi.com/support/download"),
        ("asrock", "https://www.asrock.com/support/index.asp"),
        ("dell", "https://www.dell.com/support/home"),
        ("alienware", "https://www.dell.com/support/home"),
        ("hewlett", "https://support.hp.com/drivers"),
        ("hp", "https://support.hp.com/drivers"),
        ("lenovo", "https://pcsupport.lenovo.com"),
        ("acer", "https://www.acer.com/support"),
        ("samsung", "https://www.samsung.com/us/support/downloads/"),
        ("microsoft", "https://support.microsoft.com/surface"),
        ("biostar", "https://www.biostar.com.tw/app/en/support/download.php"),
    ]
    .into_iter()
    .find(|(k, _)| if *k == "hp" { m == "hp" || m.starts_with("hp ") } else { m.contains(k) })
    .map(|x| x.1)
}

/// The search for this device in Microsoft's own catalog.
pub fn catalog_page(device: &str) -> String {
    let id: String = device.bytes().map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
    format!("https://www.catalog.update.microsoft.com/Search.aspx?q={id}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_right_card() {
        let products = r#"<LookupValue ParentID="101"><Name>GeForce GTX 1060</Name><Value>817</Value></LookupValue><LookupValue ParentID="102"><Name>GeForce GTX 1060</Name><Value>821</Value></LookupValue><LookupValue ParentID="127"><Name>NVIDIA GeForce RTX 4060 Ti</Name><Value>1022</Value></LookupValue><LookupValue ParentID="127"><Name>NVIDIA GeForce RTX 4060</Name><Value>1023</Value></LookupValue>"#;
        let series = r#"<LookupValue RequiresProduct="True" ParentID="1" IsSelectLess="False"><Name>GeForce 10 Series</Name><Value>101</Value></LookupValue><LookupValue ParentID="1"><Name>GeForce 10 Series (Notebooks)</Name><Value>102</Value></LookupValue>"#;
        let find = |n: &str, l| nvidia_product(n, products, series, l).map(|x| x.1);
        assert_eq!(find("NVIDIA GeForce GTX 1060", false).as_deref(), Some("817"));
        assert_eq!(find("NVIDIA GeForce GTX 1060", true).as_deref(), Some("821"));
        assert_eq!(find("NVIDIA GeForce RTX 4060", false).as_deref(), Some("1023"));
        assert_eq!(find("NVIDIA GeForce RTX 9999", false), None);
    }

    #[test]
    fn compares_versions() {
        assert_eq!(nvidia_version("32.0.16.1088"), "610.88");
        assert_eq!(nvidia_version("31.0.15.5222"), "552.22");
        let answer = |url: &str| format!(r#"{{"IDS":[{{"downloadInfo":{{"Version":"621.47","ReleaseDateTime":"Tue Dec 01, 2026","DownloadURL":"{url}","DownloadURLFileSize":"1.04 GB"}}}}]}}"#);
        let g = |v: &str| Gpu { name: "RTX".into(), version: v.into() };
        let good = answer("https://us.download.nvidia.com/Windows/621.47/621.47-desktop.exe");
        let p = nvidia_answer(&good, &g("32.0.16.1088")).unwrap();
        assert!(!p.up_to_date() && p.date == "Dec 01, 2026" && p.size > 1 << 30);
        assert!(nvidia_answer(&good, &g("32.0.16.2147")).unwrap().up_to_date());
        assert!(nvidia_answer(&answer("https://evil.example/621.47.exe"), &g("")).is_none());
    }

    #[test]
    fn only_official_and_signed() {
        for u in ["http://drivers.amd.com/a.exe", "https://drivers.amd.com.evil.example/a.exe", "https://drivers.amd.com/a.zip", "https://drivers.amd.com/a%20b.exe", "https://drivers.amd.com@evil.example/a.exe"] {
            assert_eq!(file_name(Maker::Amd, u), None, "{u}");
        }
        assert_eq!(file_name(Maker::Amd, "https://drivers.amd.com/x/a-1.exe").as_deref(), Some("a-1.exe"));
        assert!(trusted("Valid|CN=NVIDIA Corporation, OU=IT, O=NVIDIA Corporation, L=Santa Clara", Maker::Nvidia));
        assert!(trusted("Valid|CN=\"Advanced Micro Devices, Inc.\", O=\"Advanced Micro Devices, Inc.\"", Maker::Amd));
        assert!(!trusted("NotSigned|", Maker::Nvidia) && !trusted("HashMismatch|CN=NVIDIA Corporation", Maker::Nvidia) && !trusted("Valid|CN=Fake NVIDIA", Maker::Nvidia));
        assert!(valid_id("e216d3e4-2ab6-43c7-8078-c047b2c62fb7") && !valid_id("e216d3e4-2ab6-43c7-8078-c047b2c62f';") && !valid_id(""));
        assert_eq!(admin_side("x'; calc"), 2);
    }

    #[test]
    fn knows_the_makers() {
        assert!(support_page("Gigabyte Technology Co., Ltd.").unwrap().contains("gigabyte"));
        assert!(support_page("HP").unwrap().contains("hp.com") && support_page("Chphone").is_none() && support_page("Unknown").is_none());
        assert!(catalog_page(r"ACPI\INTC1078").ends_with("ACPI%5CINTC1078"));
        assert!(amd_link(r#"<a href="https://drivers.amd.com/drivers/installer/1/whql/amd-minimalsetup-1_web.exe">"#).is_some());
    }

    /// Asks the real sources about this PC. Installs nothing.
    #[test]
    #[ignore]
    fn asks_the_real_sources() {
        let start = std::time::Instant::now();
        println!("{:#?}\n{:?}", search().unwrap(), start.elapsed());
    }

    /// Downloads the real installers, checks the signature and deletes them. `UNWIPE_MAKER` picks one.
    #[test]
    #[ignore]
    fn downloads_the_real_installers() {
        let maker = std::env::var("UNWIPE_MAKER").unwrap();
        // This one works without an AMD part in the PC.
        let amd = || Package { maker: Maker::Amd, name: String::new(), installed: String::new(), latest: String::new(), date: String::new(), url: amd_link(&page(Maker::Amd.site()).unwrap()).unwrap(), size: 0 };
        let all = if maker == "AMD" { vec![amd()] } else { search().unwrap().packages };
        for p in all.iter().filter(|p| p.maker.name() == maker) {
            let there = dirs::download_dir().unwrap().join(file_name(p.maker, &p.url).unwrap());
            assert!(!there.exists(), "already there, not mine to delete");
            let f = download(p, &Progress::default()).unwrap();
            println!("{} {}", f.display(), std::fs::metadata(&f).unwrap().len());
            assert!(signed_by(&f, p.maker));
            std::fs::remove_file(f).unwrap();
        }
    }
}
