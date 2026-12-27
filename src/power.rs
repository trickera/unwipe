//! Power plans and two settings inside them. Only what applies with the PC plugged in: the battery stays as it was.
use std::io::{Error, Result};
use windows_sys::Win32::System::Power::*;
use windows_sys::core::GUID;
use winreg::RegKey;
use winreg::enums::HKEY_CURRENT_USER;

const BEFORE: &str = r"Software\Unwipe\Power";
const ULTIMATE: GUID = GUID::from_u128(0xe9a42b02_d5df_448d_aa00_03f14749eb61);
const HIGH: GUID = GUID::from_u128(0x8c5e7fda_e8bf_4a96_9a85_a6e23a8c635c);

pub struct PowerSetting {
    pub id: &'static str,
    pub name: &'static str,
    pub desc: &'static str,
    group: GUID,
    setting: GUID,
}

pub const SETTINGS: &[PowerSetting] = &[
    PowerSetting { id: "power-usb", name: "USB ports always awake", desc: "Avoids mouse, keyboard and headset hiccups from ports going to sleep", group: GUID::from_u128(0x2a737441_1930_4402_8d77_b2bebba308a3), setting: GUID::from_u128(0x48e6b7a6_50f5_4782_a5d4_53bb8f07e226) },
    PowerSetting { id: "power-pcie", name: "PCI Express at full power", desc: "The graphics card and the SSD do not have to wake up in the middle of the action", group: GUID::from_u128(0x501a4d13_42af_4429_9fd1_a8218c268e20), setting: GUID::from_u128(0xee12f906_d277_404b_b6da_e5fa1a576df5) },
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct PlanId(pub u128);

impl PlanId {
    fn of(g: &GUID) -> Self {
        Self((g.data1 as u128) << 96 | (g.data2 as u128) << 80 | (g.data3 as u128) << 64 | u64::from_be_bytes(g.data4) as u128)
    }
    fn guid(self) -> GUID {
        GUID::from_u128(self.0)
    }
}

#[derive(Clone, Debug)]
pub struct Plan {
    pub id: PlanId,
    pub name: String,
    /// Hidden by Windows on this PC: choosing it creates a copy.
    pub hidden: bool,
}

fn check(code: u32) -> Result<()> {
    if code == 0 { Ok(()) } else { Err(Error::from_raw_os_error(code as i32)) }
}

pub fn active() -> Option<PlanId> {
    let mut p: *mut GUID = std::ptr::null_mut();
    unsafe {
        if PowerGetActiveScheme(std::ptr::null_mut(), &mut p) != 0 || p.is_null() {
            return None;
        }
        let id = PlanId::of(&*p);
        windows_sys::Win32::Foundation::LocalFree(p.cast());
        Some(id)
    }
}

fn name_of(g: &GUID) -> String {
    let mut b = [0u16; 512];
    let mut n = 1024u32;
    let ok = unsafe { PowerReadFriendlyName(std::ptr::null_mut(), g, std::ptr::null(), std::ptr::null(), b.as_mut_ptr().cast(), &mut n) } == 0;
    if ok { String::from_utf16_lossy(&b[..(n as usize / 2).min(512)]).trim_end_matches('\0').to_owned() } else { String::new() }
}

fn in_factory_settings(g: &GUID) -> bool {
    let h = format!("{:032x}", PlanId::of(g).0);
    let key = format!(r"SYSTEM\CurrentControlSet\Control\Power\User\Default\PowerSchemes\{}-{}-{}-{}-{}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..]);
    winreg::RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE).open_subkey(key).is_ok()
}

/// The plans of this PC, plus the two fast ones when Windows hides them.
pub fn plans() -> Vec<Plan> {
    let mut v = vec![];
    for i in 0.. {
        let mut g = GUID::from_u128(0);
        let mut n = size_of::<GUID>() as u32;
        if unsafe { PowerEnumerate(std::ptr::null_mut(), std::ptr::null(), std::ptr::null(), ACCESS_SCHEME, i, (&raw mut g).cast(), &mut n) } != 0 {
            break;
        }
        v.push(Plan { id: PlanId::of(&g), name: name_of(&g), hidden: false });
    }
    for (g, name) in [(HIGH, "High performance"), (ULTIMATE, "Ultimate Performance")] {
        let translated = name_of(&g);
        let name = if translated.is_empty() { name.to_owned() } else { translated };
        if in_factory_settings(&g) && !v.iter().any(|p| p.id == PlanId::of(&g) || p.name == name) {
            v.push(Plan { id: PlanId::of(&g), name, hidden: true });
        }
    }
    v
}

pub fn choose(p: &Plan) -> Result<()> {
    unsafe {
        let mut target = p.id.guid();
        if p.hidden {
            let mut copy: *mut GUID = std::ptr::null_mut();
            // Some cleanup tools delete the plan: the factory one comes back.
            if check(PowerDuplicateScheme(std::ptr::null_mut(), &target, &mut copy)).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound) {
                check(PowerRestoreIndividualDefaultPowerScheme(&target))?;
            } else if copy.is_null() {
                return Err(Error::other("PowerDuplicateScheme"));
            }
            if !copy.is_null() {
                target = *copy;
                windows_sys::Win32::Foundation::LocalFree(copy.cast());
            }
        }
        check(PowerSetActiveScheme(std::ptr::null_mut(), &target))
    }
}

/// Dual-CCD Ryzen X3D: the driver uses the Balanced plan to keep games on the cores with the extra cache.
pub fn wants_balanced(cpu: &str) -> bool {
    ["7900X3D", "7950X3D", "9900X3D", "9950X3D"].iter().any(|m| cpu.to_uppercase().contains(m))
}

impl PowerSetting {
    fn read(&self, plan: PlanId) -> Option<u32> {
        let mut v = 0;
        (unsafe { PowerReadACValueIndex(std::ptr::null_mut(), &plan.guid(), &self.group, &self.setting, &mut v) } == 0).then_some(v)
    }
    fn write(&self, plan: PlanId, v: u32) -> Result<()> {
        check(unsafe { PowerWriteACValueIndex(std::ptr::null_mut(), &plan.guid(), &self.group, &self.setting, v) })
    }
    fn key(&self, plan: PlanId) -> String {
        format!("{:032x}|{}", plan.0, self.id)
    }
    /// The PC may not have this setting.
    pub fn is_on(&self) -> Option<bool> {
        self.read(active()?).map(|v| v == 0)
    }
    pub fn reversible(&self) -> bool {
        active().is_some_and(|p| RegKey::predef(HKEY_CURRENT_USER).open_subkey(BEFORE).is_ok_and(|k| k.get_value::<u32, _>(self.key(p)).is_ok()))
    }
    pub fn change(&self, on: bool) -> Result<()> {
        let Some(plan) = active() else { return Ok(()) };
        let (k, _) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(BEFORE)?;
        let name = self.key(plan);
        if on {
            if k.get_value::<u32, _>(&name).is_err() {
                k.set_value(&name, &self.read(plan).unwrap_or(0))?;
            }
            self.write(plan, 0)?;
        } else if let Ok(v) = k.get_value::<u32, _>(&name) {
            self.write(plan, v)?;
            k.delete_value(&name)?;
        }
        // Windows only reads the new value when the plan is activated again.
        check(unsafe { PowerSetActiveScheme(std::ptr::null_mut(), &plan.guid()) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_plans_of_this_pc() {
        assert_eq!(PlanId::of(&HIGH).guid().data4, HIGH.data4);
        assert_eq!(PlanId::of(&HIGH).0, 0x8c5e7fda_e8bf_4a96_9a85_a6e23a8c635c);
        let v = plans();
        assert!(v.iter().any(|p| Some(p.id) == active()) && v.iter().all(|p| !p.name.is_empty()), "{v:?}");
        assert!(wants_balanced("AMD Ryzen 9 7950X3D 16-Core Processor") && !wants_balanced("AMD Ryzen 7 9800X3D"));
    }
}
