//! What slows games down and the app cannot fix on its own: it is in the BIOS, in the cable or in another screen.
use crate::language::{t, tf};
use crate::lists::ps;
use crate::system::{command, system_file};

pub struct Finding {
    pub name: String,
    pub desc: String,
    /// A Windows screen that solves it.
    pub open: Option<&'static str>,
}

#[derive(Default, Debug, serde::Deserialize)]
#[serde(default)]
struct Memory {
    speed: u32,
    now: u32,
}

/// (name, current, highest) of each monitor, at the resolution it is using.
fn refresh_rates() -> Vec<(String, u32, u32)> {
    use windows_sys::Win32::Graphics::Gdi::*;
    let mut v = vec![];
    unsafe {
        for n in 0.. {
            let mut d: DISPLAY_DEVICEW = std::mem::zeroed();
            d.cb = size_of::<DISPLAY_DEVICEW>() as u32;
            if EnumDisplayDevicesW(std::ptr::null(), n, &mut d, 0) == 0 {
                break;
            }
            let mut now: DEVMODEW = std::mem::zeroed();
            now.dmSize = size_of::<DEVMODEW>() as u16;
            if d.StateFlags & DISPLAY_DEVICE_ATTACHED_TO_DESKTOP == 0 || EnumDisplaySettingsW(d.DeviceName.as_ptr(), ENUM_CURRENT_SETTINGS, &mut now) == 0 {
                continue;
            }
            let mut best = now.dmDisplayFrequency;
            let mut m = now;
            for i in 0.. {
                if EnumDisplaySettingsW(d.DeviceName.as_ptr(), i, &mut m) == 0 {
                    break;
                }
                if (m.dmPelsWidth, m.dmPelsHeight) == (now.dmPelsWidth, now.dmPelsHeight) {
                    best = best.max(m.dmDisplayFrequency);
                }
            }
            v.push((format!("{}×{}", now.dmPelsWidth, now.dmPelsHeight), now.dmDisplayFrequency, best));
        }
    }
    v
}

/// Size in MiB of the window the CPU sees of an NVIDIA card. 256 or less means Resizable BAR is off.
fn bar_size(smi: &str) -> Option<u32> {
    let s = smi.split("BAR1 Memory Usage").nth(1)?;
    s.lines().find(|l| l.trim_start().starts_with("Total"))?.split(':').nth(1)?.trim().split(' ').next()?.parse().ok()
}

fn judge(rates: &[(String, u32, u32)], sticks: &[Memory], bar: Option<u32>) -> Vec<Finding> {
    let mut v = vec![];
    // A difference of 1 Hz is only rounding, such as 59 and 60.
    for (n, now, best) in rates.iter().filter(|r| r.2 > r.1 + 1) {
        v.push(Finding { name: tf("Monitor at {0} Hz, but it reaches {1} Hz", &[now, best]), desc: tf("The {0} one. Choose the highest rate in Advanced display.", &[n]), open: Some("ms-settings:display-advanced") });
    }
    if let Some(m) = sticks.iter().find(|m| m.now > 0 && m.speed > m.now) {
        v.push(Finding { name: tf("Memory at {0} MT/s, but it reaches {1} MT/s", &[&m.now, &m.speed]), desc: t("Turn on XMP or EXPO in the BIOS. It weighs heavily on 1% lows.").into(), open: None });
    }
    if sticks.len() == 1 {
        v.push(Finding { name: t("Only one memory stick").into(), desc: t("Two equal sticks double the bandwidth, and games feel it.").into(), open: None });
    }
    if bar.is_some_and(|b| b <= 256) {
        v.push(Finding { name: t("Resizable BAR is off").into(), desc: t("If the card and the motherboard support it, turn on Above 4G Decoding and Resizable BAR in the BIOS.").into(), open: None });
    }
    v
}

pub fn look_for_problems() -> Vec<Finding> {
    let sticks = ps("ConvertTo-Json -Compress @(Get-CimInstance Win32_PhysicalMemory | % { @{speed=[int]$_.Speed; now=[int]$_.ConfiguredClockSpeed} })").ok().and_then(|s| serde_json::from_str::<Vec<Memory>>(&s).ok()).unwrap_or_default();
    let smi = command(system_file("nvidia-smi.exe")).args(["-q", "-d", "MEMORY"]).output().ok();
    judge(&refresh_rates(), &sticks, smi.and_then(|s| bar_size(&String::from_utf8_lossy(&s.stdout))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_points_out_what_is_wrong() {
        let m = |speed, now| Memory { speed, now };
        let ok = [("a".to_string(), 240, 240), ("b".to_string(), 59, 60)];
        assert!(judge(&ok, &[m(6000, 6000), m(6000, 6000)], Some(8192)).is_empty());
        assert!(judge(&[], &[], None).is_empty());
        assert_eq!(judge(&[("a".into(), 60, 240)], &[m(6000, 4800)], Some(256)).len(), 4);
        assert_eq!(bar_size("FB Memory Usage\n  Total : 8192 MiB\n BAR1 Memory Usage\n    Total    : 256 MiB\n"), Some(256));
    }
}
