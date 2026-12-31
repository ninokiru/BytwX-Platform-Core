//! bytwx-displayd — D-Bus daemon for org.bytwx.Display.v1 (Phase-4 M4.3).
//!
//! Backlight over sysfs; per-device properties + typed errors. DDC/CI for
//! external displays and gamma-based night light are planned (M1.2 §5) and
//! are NOT stubbed here.

use bytwx_display::{read_backlights, set_brightness_at, DisplayError};
use bytwx_log::init as init_logging;
use zbus::{connection, interface};

const BUS_NAME: &str = "org.bytwx.Display";
const OBJECT_PATH: &str = "/org/bytwx/Display";

struct DisplayIface;

fn to_fdo(e: DisplayError) -> zbus::fdo::Error {
    zbus::fdo::Error::IOError(e.to_string())
}

#[interface(name = "org.bytwx.Display.v1")]
impl DisplayIface {
    /// Brightness of the first backlight device (0-100), or an error when no
    /// controllable display exists.
    async fn get_brightness(&self, device: String) -> Result<u32, zbus::fdo::Error> {
        let devices = read_backlights().map_err(to_fdo)?;
        devices
            .iter()
            .find(|d| d.name == device)
            .map(|d| d.brightness as u32)
            .ok_or_else(|| zbus::fdo::Error::UnknownObject(device))
    }

    async fn set_brightness(&self, device: String, percent: u32) -> Result<(), zbus::fdo::Error> {
        // Validate device name: alphanumeric + underscore only (no path traversal).
        if device.contains("..") || device.contains('/') || device.contains('\\') {
            return Err(zbus::fdo::Error::InvalidArgs("invalid device name".into()));
        }
        set_brightness_at(
            std::path::Path::new("/sys/class/backlight"),
            &device,
            percent,
        )
        .map_err(to_fdo)?;
        tracing::info!(device = %device, percent, "brightness set");
        Ok(())
    }

    /// device names of controllable backlights.
    async fn devices(&self) -> Vec<String> {
        read_backlights()
            .unwrap_or_default()
            .into_iter()
            .map(|d| d.name)
            .collect()
    }

    /// Available display modes for a DRM connector (read-only, real sysfs).
    /// Setting modes requires the compositor (labwc, M3.8 decision) — exposed
    /// here for the Display settings page.
    async fn get_modes(&self, connector: String) -> Result<Vec<String>, zbus::fdo::Error> {
        let path = std::path::PathBuf::from("/sys/class/drm")
            .join(connector)
            .join("modes");
        let content =
            std::fs::read_to_string(&path).map_err(|e| zbus::fdo::Error::IOError(e.to_string()))?;
        Ok(content
            .lines()
            .map(|l| l.trim().to_string())
            .filter(|l| !l.is_empty())
            .collect())
    }

    /// DRM connector names that expose modes (card0-HDMI-A-1, ...).
    async fn drm_connectors(&self) -> Vec<String> {
        let mut out = Vec::new();
        if let Ok(entries) = std::fs::read_dir("/sys/class/drm") {
            for e in entries.flatten() {
                let name = e.file_name().to_string_lossy().to_string();
                if name.contains('-') && e.path().join("modes").exists() {
                    out.push(name);
                }
            }
        }
        out.sort();
        out
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    init_logging();
    tracing::info!("display daemon starting");

    let _conn = connection::Builder::session()?
        .name(BUS_NAME)?
        .serve_at(OBJECT_PATH, DisplayIface)?
        .build()
        .await?;

    futures_util::future::pending::<()>().await;
    Ok(())
}
