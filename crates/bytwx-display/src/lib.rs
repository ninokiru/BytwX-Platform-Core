//! Display/brightness core for BytwX (Phase-4 M4.3).
//!
//! Backlight via /sys/class/backlight (real sysfs). Writes require
//! permission on the brightness node (udev usually grants the `video` group);
//! failures surface as typed errors — no silent faking. Sysfs root is
//! overridable for tests. DDC/CI for external displays is planned (M1.2 §5).

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BacklightDevice {
    pub name: String,
    pub brightness: u64,
    pub max_brightness: u64,
}

#[derive(Debug)]
pub enum DisplayError {
    Io(std::io::Error),
    Parse(String),
    NoDevices,
}

impl std::fmt::Display for DisplayError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DisplayError::Io(e) => write!(f, "io error: {e}"),
            DisplayError::Parse(s) => write!(f, "parse error: {s}"),
            DisplayError::NoDevices => write!(f, "no backlight devices found"),
        }
    }
}

impl std::error::Error for DisplayError {}

impl From<std::io::Error> for DisplayError {
    fn from(e: std::io::Error) -> Self {
        DisplayError::Io(e)
    }
}

fn backlight_root() -> PathBuf {
    std::env::var("BYTWX_BACKLIGHT_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("/sys/class/backlight"))
}

fn read_u64(p: &Path) -> Result<u64, DisplayError> {
    std::fs::read_to_string(p)?
        .trim()
        .parse::<u64>()
        .map_err(|e| DisplayError::Parse(format!("{}: {e}", p.display())))
}

/// Enumerate internal backlights with normalized 0-100 levels.
pub fn read_backlights() -> Result<Vec<BacklightDevice>, DisplayError> {
    read_backlights_at(&backlight_root())
}

pub fn read_backlights_at(root: &Path) -> Result<Vec<BacklightDevice>, DisplayError> {
    let mut devices = Vec::new();
    let entries = std::fs::read_dir(root).map_err(DisplayError::Io)?;
    for entry in entries.flatten() {
        let path = entry.path();
        let brightness = read_u64(&path.join("brightness"))?;
        let max = read_u64(&path.join("max_brightness"))?;
        if max == 0 {
            continue;
        }
        devices.push(BacklightDevice {
            name: entry.file_name().to_string_lossy().to_string(),
            brightness: brightness * 100 / max,
            max_brightness: max,
        });
    }
    devices.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(devices)
}

/// Set brightness (0-100) on one device; returns the applied raw value.
pub fn set_brightness_at(root: &Path, name: &str, percent: u32) -> Result<u64, DisplayError> {
    let dev = root.join(name);
    let max = read_u64(&dev.join("max_brightness"))?;
    let percent = percent.clamp(0, 100);
    let raw = (u64::from(percent) * max + 50) / 100;
    std::fs::write(dev.join("brightness"), format!("{raw}\n")).map_err(DisplayError::Io)?;
    Ok(raw)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn reads_and_sets_brightness() {
        let dir = std::env::temp_dir().join(format!("bytwx-bl-{}", std::process::id()));
        let dev = dir.join("intel_backlight");
        fs::create_dir_all(&dev).unwrap();
        fs::write(dev.join("max_brightness"), "1000\n").unwrap();
        fs::write(dev.join("brightness"), "500\n").unwrap();

        let devices = read_backlights_at(&dir).unwrap();
        assert_eq!(devices.len(), 1);
        assert_eq!(devices[0].brightness, 50, "normalized to percent");

        let raw = set_brightness_at(&dir, "intel_backlight", 25).unwrap();
        assert_eq!(raw, 250, "25% of 1000");
        let after = read_backlights_at(&dir).unwrap();
        assert_eq!(after[0].brightness, 25);
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn clamps_percent() {
        let dir = std::env::temp_dir().join(format!("bytwx-bl2-{}", std::process::id()));
        let dev = dir.join("bl");
        fs::create_dir_all(&dev).unwrap();
        fs::write(dev.join("max_brightness"), "100\n").unwrap();
        fs::write(dev.join("brightness"), "50\n").unwrap();
        assert_eq!(set_brightness_at(&dir, "bl", 150).unwrap(), 100);
        assert!(set_brightness_at(&dir, "bl", 999_u32.wrapping_add(0))
            .ok()
            .is_some());
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn missing_root_is_error_not_panic() {
        assert!(read_backlights_at(Path::new("/nonexistent/bl")).is_err());
    }
}
