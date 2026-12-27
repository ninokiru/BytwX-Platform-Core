//! Power core for BytwX (Phase-4 M4.2/M4.9).
//!
//! Battery state from /sys/class/power_supply (real files, no daemon
//! dependency). Session actions (suspend/shutdown/reboot) bridge logind on the
//! system bus; privileged confirmation is Polkit's job at call time
//! (SECURITY.md §3). The sysfs root is overridable for tests.

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Battery {
    pub name: String,
    pub percent: u32,
    pub status: String, // Charging / Discharging / Full / Unknown
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PowerState {
    pub batteries: Vec<Battery>,
    pub on_battery: bool,
}

fn sysfs_root() -> PathBuf {
    std::env::var("BYTWX_POWER_SYSFS")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("/sys/class/power_supply"))
}

/// Read all batteries. Missing/absent sysfs yields an empty state (desktop
/// hardware without battery is normal, not an error).
pub fn read_power_state() -> PowerState {
    read_power_state_at(&sysfs_root())
}

pub fn read_power_state_at(root: &Path) -> PowerState {
    let mut state = PowerState::default();
    let entries = match std::fs::read_dir(root) {
        Ok(e) => e,
        Err(_) => return state,
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let type_file = path.join("type");
        let Ok(kind) = std::fs::read_to_string(&type_file) else {
            continue;
        };
        if kind.trim() != "Battery" {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        let capacity = read_u64(&path.join("capacity")).unwrap_or(0) as u32;
        let status = std::fs::read_to_string(path.join("status"))
            .map(|s| s.trim().to_string())
            .unwrap_or_else(|_| "Unknown".to_string());
        state.batteries.push(Battery {
            name,
            percent: capacity.min(100),
            status,
        });
    }
    state.batteries.sort_by(|a, b| a.name.cmp(&b.name));
    state.on_battery = state
        .batteries
        .iter()
        .any(|b| b.status.eq_ignore_ascii_case("Discharging"));
    state
}

fn read_u64(p: &Path) -> Result<u64, std::num::ParseIntError> {
    std::fs::read_to_string(p)?
        .trim()
        .parse::<u64>()
}

/// Aggregate battery percentage across devices (mean, or 100 when none).
pub fn aggregate_percent(state: &PowerState) -> u32 {
    if state.batteries.is_empty() {
        return 100;
    }
    let sum: u64 = state.batteries.iter().map(|b| b.percent as u64).sum();
    (sum / state.batteries.len() as u64) as u32
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn fixture() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("bytwx-power-{}", std::process::id()));
        let bat = dir.join("BAT0");
        fs::create_dir_all(&bat).unwrap();
        fs::write(bat.join("type"), "Battery\n").unwrap();
        fs::write(bat.join("capacity"), "73\n").unwrap();
        fs::write(bat.join("status"), "Discharging\n").unwrap();
        let ac = dir.join("AC");
        fs::create_dir_all(&ac).unwrap();
        fs::write(ac.join("type"), "Mains\n").unwrap();
        dir
    }

    #[test]
    fn reads_battery_from_sysfs() {
        let dir = fixture();
        let state = read_power_state_at(&dir);
        assert_eq!(state.batteries.len(), 1);
        assert_eq!(state.batteries[0].percent, 73);
        assert_eq!(state.batteries[0].status, "Discharging");
        assert!(state.on_battery);
        assert_eq!(aggregate_percent(&state), 73);
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn missing_root_is_empty_not_error() {
        let state = read_power_state_at(Path::new("/nonexistent/power"));
        assert!(state.batteries.is_empty());
        assert!(!state.on_battery);
        assert_eq!(aggregate_percent(&state), 100);
    }

    #[test]
    fn aggregates_multiple_batteries() {
        let dir = std::env::temp_dir().join(format!("bytwx-power2-{}", std::process::id()));
        for (n, cap) in [("BAT0", 60u64), ("BAT1", 80u64)] {
            let p = dir.join(n);
            fs::create_dir_all(&p).unwrap();
            fs::write(p.join("type"), "Battery\n").unwrap();
            fs::write(p.join("capacity"), format!("{cap}\n")).unwrap();
            fs::write(p.join("status"), "Charging\n").unwrap();
        }
        let state = read_power_state_at(&dir);
        assert_eq!(aggregate_percent(&state), 70);
        assert!(!state.on_battery);
        fs::remove_dir_all(&dir).ok();
    }
}
