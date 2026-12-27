//! bytwx-displayd — D-Bus daemon for org.bytwx.Display.v1 (Phase-4 M4.3).
//!
//! Backlight over sysfs; per-device properties + typed errors. DDC/CI for
//! external displays and gamma-based night light are planned (M1.2 §5) and
//! are NOT stubbed here.

use bytwx_display::{read_backlights, set_brightness_at, DisplayError};
use bytwx_log::init as init_logging;
use std::sync::Arc;
use tokio::sync::RwLock;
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
        set_brightness_at(std::path::Path::new("/sys/class/backlight"), &device, percent)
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
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    init_logging();
    tracing::info!("display daemon starting");

    let _conn = connection::Builder::session()?
        .name(BUS_NAME)?
        .serve_at(OBJECT_PATH, DisplayIface)?
        .build()?;

    futures_util::future::pending::<()>().await;
    Ok(())
}
