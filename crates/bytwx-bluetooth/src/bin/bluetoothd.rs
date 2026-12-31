//! bytwx-bluetoothd — D-Bus daemon for org.bytwx.Bluetooth.v1 (Phase-4 M4.5).
//!
//! Bridges BlueZ on the system bus: adapter power, paired/known device list
//! (from ObjectManager), connect/disconnect. Pairing agent with UI PIN
//! callback is a follow-up; connect to already-paired devices is real.

use bytwx_log::init as init_logging;
use std::collections::HashMap;
use zbus::proxy;
use zbus::{connection, interface, zvariant};

const BUS_NAME: &str = "org.bytwx.Bluetooth";
const OBJECT_PATH: &str = "/org/bytwx/Bluetooth";

#[proxy(
    interface = "org.freedesktop.DBus.ObjectManager",
    default_service = "org.bluez",
    default_path = "/"
)]
trait BluezObjectManager {
    #[zbus(name = "GetManagedObjects")]
    fn get_managed_objects(
        &self,
    ) -> zbus::Result<
        HashMap<zvariant::OwnedObjectPath, HashMap<String, HashMap<String, zvariant::OwnedValue>>>,
    >;
}

#[proxy(interface = "org.bluez.Adapter1", default_service = "org.bluez")]
trait BluezAdapter {
    #[zbus(property)]
    fn powered(&self) -> zbus::Result<bool>;

    #[zbus(property)]
    fn set_powered(&self, powered: bool) -> zbus::Result<()>;
}

#[proxy(interface = "org.bluez.Device1", default_service = "org.bluez")]
trait BluezDevice {
    fn connect(&self) -> zbus::Result<()>;
    fn disconnect(&self) -> zbus::Result<()>;

    #[zbus(property)]
    fn name(&self) -> zbus::Result<String>;

    #[zbus(property)]
    fn paired(&self) -> zbus::Result<bool>;

    #[zbus(property)]
    fn connected(&self) -> zbus::Result<bool>;
}

struct BluetoothIface;

fn to_fdo(e: zbus::Error) -> zbus::fdo::Error {
    zbus::fdo::Error::IOError(e.to_string())
}

#[interface(name = "org.bytwx.Bluetooth.v1")]
impl BluetoothIface {
    async fn adapter_powered(&self) -> Result<bool, zbus::fdo::Error> {
        let sys = zbus::Connection::system().await.map_err(to_fdo)?;
        let objects = BluezObjectManagerProxy::new(&sys)
            .await
            .map_err(to_fdo)?
            .get_managed_objects()
            .await
            .map_err(to_fdo)?;
        for (path, ifaces) in objects {
            if ifaces.contains_key("org.bluez.Adapter1") {
                let adapter = BluezAdapterProxy::builder(&sys)
                    .path(path.as_str())
                    .map_err(to_fdo)?
                    .build()
                    .await
                    .map_err(to_fdo)?;
                return adapter.powered().await.map_err(to_fdo);
            }
        }
        Err(zbus::fdo::Error::UnknownObject("no adapter".into()))
    }

    async fn set_adapter_powered(&self, powered: bool) -> Result<(), zbus::fdo::Error> {
        let sys = zbus::Connection::system().await.map_err(to_fdo)?;
        let objects = BluezObjectManagerProxy::new(&sys)
            .await
            .map_err(to_fdo)?
            .get_managed_objects()
            .await
            .map_err(to_fdo)?;
        for (path, ifaces) in objects {
            if ifaces.contains_key("org.bluez.Adapter1") {
                let adapter = BluezAdapterProxy::builder(&sys)
                    .path(path.as_str())
                    .map_err(to_fdo)?
                    .build()
                    .await
                    .map_err(to_fdo)?;
                adapter.set_powered(powered).await.map_err(to_fdo)?;
                tracing::info!(powered, "adapter power toggled");
                return Ok(());
            }
        }
        Err(zbus::fdo::Error::UnknownObject("no adapter".into()))
    }

    /// Known devices: name, paired, connected.
    async fn devices(&self) -> Result<Vec<zvariant::Value<'_>>, zbus::fdo::Error> {
        let sys = zbus::Connection::system().await.map_err(to_fdo)?;
        let objects = BluezObjectManagerProxy::new(&sys)
            .await
            .map_err(to_fdo)?
            .get_managed_objects()
            .await
            .map_err(to_fdo)?;
        let mut out = Vec::new();
        for (path, ifaces) in objects {
            let Some(dev) = ifaces.get("org.bluez.Device1") else {
                continue;
            };
            let name = dev
                .get("Name")
                .and_then(|v| v.downcast_ref::<String>().ok())
                .unwrap_or_else(|| "Unknown".into());
            let paired = dev
                .get("Paired")
                .and_then(|v| v.downcast_ref::<bool>().ok())
                .unwrap_or(false);
            let connected = dev
                .get("Connected")
                .and_then(|v| v.downcast_ref::<bool>().ok())
                .unwrap_or(false);
            let mut map: std::collections::HashMap<String, zvariant::Value<'static>> =
                std::collections::HashMap::new();
            map.insert("path".to_string(), zvariant::Value::from(path.to_string()));
            map.insert("name".to_string(), zvariant::Value::from(name));
            map.insert("paired".to_string(), zvariant::Value::from(paired));
            map.insert("connected".to_string(), zvariant::Value::from(connected));
            out.push(zvariant::Value::from(map));
        }
        Ok(out)
    }

    async fn connect(&self, device_path: String) -> Result<(), zbus::fdo::Error> {
        let sys = zbus::Connection::system().await.map_err(to_fdo)?;
        let dev = BluezDeviceProxy::builder(&sys)
            .path(device_path.as_str())
            .map_err(to_fdo)?
            .build()
            .await
            .map_err(to_fdo)?;
        dev.connect().await.map_err(to_fdo)
    }

    async fn disconnect(&self, device_path: String) -> Result<(), zbus::fdo::Error> {
        let sys = zbus::Connection::system().await.map_err(to_fdo)?;
        let dev = BluezDeviceProxy::builder(&sys)
            .path(device_path.as_str())
            .map_err(to_fdo)?
            .build()
            .await
            .map_err(to_fdo)?;
        dev.disconnect().await.map_err(to_fdo)
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    init_logging();
    tracing::info!("bluetooth daemon starting");

    let _conn = connection::Builder::session()?
        .name(BUS_NAME)?
        .serve_at(OBJECT_PATH, BluetoothIface)?
        .build()
        .await?;

    futures_util::future::pending::<()>().await;
    Ok(())
}
