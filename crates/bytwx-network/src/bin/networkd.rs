//! bytwx-networkd — D-Bus daemon for org.bytwx.Network.v1 (Phase-4 M4.4).
//!
//! Bridges NetworkManager on the system bus (zbus proxies). Real operations:
//! device listing, Wi-Fi scan + AP list, activation of saved connections,
//! connect to an AP with a PSK via AddAndActivateConnection. UI renders
//! state; secrets are handled by the NM agent machinery, never stored here.

use bytwx_log::init as init_logging;
use bytwx_polkit::authorize_header;
use std::collections::HashMap;
use zbus::proxy;
use zbus::{connection, interface, zvariant};

const BUS_NAME: &str = "org.bytwx.Network";
const OBJECT_PATH: &str = "/org/bytwx/Network";

// --- NetworkManager proxies (system bus) ------------------------------------

#[proxy(
    interface = "org.freedesktop.NetworkManager",
    default_service = "org.freedesktop.NetworkManager",
    default_path = "/org/freedesktop/NetworkManager"
)]
trait NmManager {
    #[zbus(name = "GetDevices")]
    fn get_devices(&self) -> zbus::Result<Vec<zvariant::OwnedObjectPath>>;

    #[zbus(name = "GetNetworkingEnabled")]
    fn get_networking_enabled(&self) -> zbus::Result<bool>;

    #[zbus(name = "GetWirelessEnabled")]
    fn get_wireless_enabled(&self) -> zbus::Result<bool>;

    #[zbus(name = "SetWirelessEnabled")]
    fn set_wireless_enabled(&self, enabled: bool) -> zbus::Result<()>;

    #[zbus(name = "ActivateConnection")]
    fn activate_connection(
        &self,
        connection: &zvariant::ObjectPath<'_>,
        device: &zvariant::ObjectPath<'_>,
        specific_object: &zvariant::ObjectPath<'_>,
    ) -> zbus::Result<zvariant::OwnedObjectPath>;

    #[zbus(name = "AddAndActivateConnection")]
    fn add_and_activate_connection(
        &self,
        connection: &HashMap<String, HashMap<String, zvariant::Value<'_>>>,
        device: &zvariant::ObjectPath<'_>,
        specific_object: &zvariant::ObjectPath<'_>,
    ) -> zbus::Result<(zvariant::OwnedObjectPath, zvariant::OwnedObjectPath)>;
}

#[proxy(
    interface = "org.freedesktop.NetworkManager.Device",
    default_service = "org.freedesktop.NetworkManager"
)]
trait NmDevice {
    #[zbus(property)]
    fn interface(&self) -> zbus::Result<String>;

    #[zbus(property)]
    fn device_type(&self) -> zbus::Result<u32>; // 1 ethernet, 2 wifi

    #[zbus(property)]
    fn state(&self) -> zbus::Result<u32>; // 100 activated
}

#[proxy(
    interface = "org.freedesktop.NetworkManager.Device.Wireless",
    default_service = "org.freedesktop.NetworkManager"
)]
trait NmWireless {
    #[zbus(name = "GetAccessPoints")]
    fn get_access_points(&self) -> zbus::Result<Vec<zvariant::OwnedObjectPath>>;

    #[zbus(name = "RequestScan")]
    fn request_scan(&self, options: &HashMap<String, zvariant::Value<'_>>) -> zbus::Result<()>;
}

#[proxy(
    interface = "org.freedesktop.NetworkManager.AccessPoint",
    default_service = "org.freedesktop.NetworkManager"
)]
trait NmAccessPoint {
    #[zbus(property)]
    fn ssid(&self) -> zbus::Result<Vec<u8>>;

    #[zbus(property)]
    fn strength(&self) -> zbus::Result<u8>;

    #[zbus(property)]
    fn flags(&self) -> zbus::Result<u32>; // 0x1 = privacy (WEP+)
}

#[proxy(
    interface = "org.freedesktop.NetworkManager.Settings",
    default_service = "org.freedesktop.NetworkManager",
    default_path = "/org/freedesktop/NetworkManager/Settings"
)]
trait NmSettings {
    #[zbus(name = "ListConnections")]
    fn list_connections(&self) -> zbus::Result<Vec<zvariant::OwnedObjectPath>>;
}

// --- D-Bus interface ---------------------------------------------------------

struct NetworkIface {
    session: zbus::Connection,
}

fn to_fdo(e: zbus::Error) -> zbus::fdo::Error {
    zbus::fdo::Error::IOError(e.to_string())
}

#[derive(serde::Serialize, serde::Deserialize)]
struct ApInfo {
    ssid: String,
    strength: u8,
    secured: bool,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct DeviceInfo {
    interface: String,
    kind: String,
    connected: bool,
}

#[interface(name = "org.bytwx.Network.v1")]
impl NetworkIface {
    async fn devices(&self) -> Result<Vec<zvariant::Value<'_>>, zbus::fdo::Error> {
        let sys = zbus::Connection::system().await.map_err(to_fdo)?;
        let mgr = NmManagerProxy::new(&sys).await.map_err(to_fdo)?;
        let mut out = Vec::new();
        for path in mgr.get_devices().await.map_err(to_fdo)? {
            let dev = NmDeviceProxy::builder(&sys)
                .path(path.as_str())
                .map_err(to_fdo)?
                .build()
                .await
                .map_err(to_fdo)?;
            let kind = match dev.device_type().await.map_err(to_fdo)? {
                1 => "ethernet",
                2 => "wifi",
                _ => "other",
            };
            let info = DeviceInfo {
                interface: dev.interface().await.map_err(to_fdo)?,
                kind: kind.to_string(),
                connected: dev.state().await.map_err(to_fdo)? == 100,
            };
            let mut map: HashMap<String, zvariant::Value<'static>> = HashMap::new();
            map.insert(
                "interface".to_string(),
                zvariant::Value::from(info.interface),
            );
            map.insert("kind".to_string(), zvariant::Value::from(info.kind));
            map.insert(
                "connected".to_string(),
                zvariant::Value::from(info.connected),
            );
            out.push(zvariant::Value::from(map));
        }
        Ok(out)
    }

    async fn wireless_enabled(&self) -> Result<bool, zbus::fdo::Error> {
        let sys = zbus::Connection::system().await.map_err(to_fdo)?;
        let mgr = NmManagerProxy::new(&sys).await.map_err(to_fdo)?;
        mgr.get_wireless_enabled().await.map_err(to_fdo)
    }

    async fn set_wireless_enabled(
        &self,
        #[zbus(header)] header: zbus::message::Header<'_>,
        enabled: bool,
    ) -> Result<(), zbus::fdo::Error> {
        authorize_header(
            &self.session,
            &header,
            "org.bytwx.Network.SetWirelessEnabled",
        )
        .await?;
        let sys = zbus::Connection::system().await.map_err(to_fdo)?;
        let mgr = NmManagerProxy::new(&sys).await.map_err(to_fdo)?;
        mgr.set_wireless_enabled(enabled).await.map_err(to_fdo)?;
        tracing::info!(enabled, "wireless toggled");
        Ok(())
    }

    /// Scan and list visible access points for a Wi-Fi device.
    async fn scan(
        &self,
        interface_name: String,
    ) -> Result<Vec<zvariant::Value<'_>>, zbus::fdo::Error> {
        let sys = zbus::Connection::system().await.map_err(to_fdo)?;
        let mgr = NmManagerProxy::new(&sys).await.map_err(to_fdo)?;
        let mut wifi_path = None;
        for p in mgr.get_devices().await.map_err(to_fdo)? {
            let Ok(dev) = NmDeviceProxy::builder(&sys)
                .path(p.as_str())
                .map_err(to_fdo)?
                .build()
                .await
            else {
                continue;
            };
            if dev.interface().await.unwrap_or_default() == interface_name
                && dev.device_type().await.unwrap_or(0) == 2
            {
                wifi_path = Some(p);
                break;
            }
        }
        let wifi_path =
            wifi_path.ok_or_else(|| zbus::fdo::Error::UnknownObject(interface_name.clone()))?;

        let wifi = NmWirelessProxy::builder(&sys)
            .path(wifi_path.as_str())
            .map_err(to_fdo)?
            .build()
            .await
            .map_err(to_fdo)?;
        wifi.request_scan(&HashMap::new()).await.map_err(to_fdo)?;
        // NM fills the scan list asynchronously; a short settle keeps this simple.
        tokio::time::sleep(std::time::Duration::from_millis(1200)).await;

        let mut aps = Vec::new();
        for ap_path in wifi.get_access_points().await.map_err(to_fdo)? {
            let ap = NmAccessPointProxy::builder(&sys)
                .path(ap_path.as_str())
                .map_err(to_fdo)?
                .build()
                .await
                .map_err(to_fdo)?;
            let ssid_bytes = ap.ssid().await.map_err(to_fdo)?;
            let ssid = String::from_utf8_lossy(&ssid_bytes).to_string();
            if ssid.is_empty() {
                continue;
            }
            aps.push(ApInfo {
                ssid,
                strength: ap.strength().await.map_err(to_fdo)?,
                secured: ap.flags().await.map_err(to_fdo)? & 0x1 != 0,
            });
        }
        aps.sort_by(|a, b| b.strength.cmp(&a.strength));
        Ok(aps
            .into_iter()
            .map(|ap| {
                let mut map: HashMap<String, zvariant::Value<'static>> = HashMap::new();
                map.insert("ssid".to_string(), zvariant::Value::from(ap.ssid));
                map.insert(
                    "strength".to_string(),
                    zvariant::Value::from(u32::from(ap.strength)),
                );
                map.insert("secured".to_string(), zvariant::Value::from(ap.secured));
                zvariant::Value::from(map)
            })
            .collect())
    }

    /// Activate a saved connection on a device (known networks).
    async fn activate_saved(
        &self,
        #[zbus(header)] header: zbus::message::Header<'_>,
        connection_path: String,
        device_path: String,
    ) -> Result<(), zbus::fdo::Error> {
        authorize_header(
            &self.session,
            &header,
            "org.bytwx.Network.ActivateConnection",
        )
        .await?;
        let sys = zbus::Connection::system().await.map_err(to_fdo)?;
        let mgr = NmManagerProxy::new(&sys).await.map_err(to_fdo)?;
        mgr.activate_connection(
            &zvariant::ObjectPath::try_from(connection_path)
                .map_err(|e| zbus::fdo::Error::InvalidArgs(e.to_string()))?,
            &zvariant::ObjectPath::try_from(device_path)
                .map_err(|e| zbus::fdo::Error::InvalidArgs(e.to_string()))?,
            &zvariant::ObjectPath::try_from("/")
                .map_err(|e| zbus::fdo::Error::InvalidArgs(e.to_string()))?,
        )
        .await
        .map_err(to_fdo)?;
        Ok(())
    }

    /// Connect to an AP with a PSK (creates a profile via NM; secrets go to
    /// NM's agent storage, not to BytwX — SECURITY.md §4). The PSK is never
    /// logged; Polkit checks the ORIGINAL caller for org.bytwx.Network.
    /// ConnectWifi before the NM handoff (SECURITY.md §3).
    async fn connect_wifi(
        &self,
        #[zbus(header)] header: zbus::message::Header<'_>,
        device_path: String,
        ap_path: String,
        ssid: String,
        password: String,
    ) -> Result<(), zbus::fdo::Error> {
        authorize_header(&self.session, &header, "org.bytwx.Network.ConnectWifi").await?;
        if ssid.is_empty() || ssid.len() > 32 {
            return Err(zbus::fdo::Error::InvalidArgs(
                "ssid must be 1..=32 bytes".into(),
            ));
        }
        if password.len() < 8 || password.len() > 63 {
            return Err(zbus::fdo::Error::InvalidArgs(
                "psk must be 8..=63 bytes (wpa-psk)".into(),
            ));
        }
        let sys = zbus::Connection::system().await.map_err(to_fdo)?;
        let mgr = NmManagerProxy::new(&sys).await.map_err(to_fdo)?;

        let mut wifi_settings: HashMap<String, HashMap<String, zvariant::Value>> = HashMap::new();
        let mut ssid_map: HashMap<String, zvariant::Value> = HashMap::new();
        ssid_map.insert("ssid".into(), zvariant::Value::from(ssid.into_bytes()));
        ssid_map.insert("key-mgmt".into(), zvariant::Value::from("wpa-psk"));
        wifi_settings.insert("802-11-wireless".into(), ssid_map);
        let mut psk_map: HashMap<String, zvariant::Value> = HashMap::new();
        psk_map.insert("psk".into(), zvariant::Value::from(password));
        wifi_settings.insert("802-11-wireless-security".into(), psk_map);

        mgr.add_and_activate_connection(
            &wifi_settings,
            &zvariant::ObjectPath::try_from(device_path)
                .map_err(|e| zbus::fdo::Error::InvalidArgs(e.to_string()))?,
            &zvariant::ObjectPath::try_from(ap_path)
                .map_err(|e| zbus::fdo::Error::InvalidArgs(e.to_string()))?,
        )
        .await
        .map_err(to_fdo)?;
        Ok(())
    }

    async fn saved_connections(&self) -> Result<Vec<String>, zbus::fdo::Error> {
        let sys = zbus::Connection::system().await.map_err(to_fdo)?;
        let settings = NmSettingsProxy::new(&sys).await.map_err(to_fdo)?;
        let paths = settings.list_connections().await.map_err(to_fdo)?;
        Ok(paths.into_iter().map(|p| p.to_string()).collect())
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    init_logging();
    tracing::info!("network daemon starting");

    // Own session connection, shared with the interface for Polkit checks
    // (same pattern as storaged — SECURITY.md §3).
    let session = zbus::Connection::session().await?;

    let _conn = connection::Builder::session()?
        .name(BUS_NAME)?
        .serve_at(OBJECT_PATH, NetworkIface { session })?
        .build()
        .await?;

    futures_util::future::pending::<()>().await;
    Ok(())
}
