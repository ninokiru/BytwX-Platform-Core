//! bytwx-storaged — D-Bus daemon for org.bytwx.Storage.v1 (Phase-4 M4.8).
//!
//! Mount list from /proc/mounts (core lib); mount/unmount via UDisks2 on the
//! system bus — UDisks2 enforces Polkit for privileged cases (SECURITY.md §3).
//! USB hotplug events flow through the events daemon.

use bytwx_log::init as init_logging;
use bytwx_polkit::{check_authorization, Authorization};
use bytwx_storage::read_mounts;
use std::collections::HashMap;
use zbus::proxy;
use zbus::{connection, interface, zvariant};

const BUS_NAME: &str = "org.bytwx.Storage";
const OBJECT_PATH: &str = "/org/bytwx/Storage";

#[proxy(
    interface = "org.freedesktop.UDisks2.Filesystem",
    default_service = "org.freedesktop.UDisks2"
)]
trait UDisksFilesystem {
    #[zbus(name = "Mount")]
    fn mount(&self, options: &HashMap<String, zvariant::Value<'_>>) -> zbus::Result<String>;

    #[zbus(name = "Unmount")]
    fn unmount(&self, options: &HashMap<String, zvariant::Value<'_>>) -> zbus::Result<()>;
}

#[proxy(
    interface = "org.freedesktop.DBus.ObjectManager",
    default_service = "org.freedesktop.UDisks2",
    default_path = "/org/freedesktop/UDisks2"
)]
trait UDisksObjectManager {
    #[zbus(name = "GetManagedObjects")]
    fn get_managed_objects(
        &self,
    ) -> zbus::Result<
        HashMap<zvariant::OwnedObjectPath, HashMap<String, HashMap<String, zvariant::OwnedValue>>>,
    >;
}

struct StorageIface {
    session: zbus::Connection,
}

fn to_fdo(e: zbus::Error) -> zbus::fdo::Error {
    zbus::fdo::Error::IOError(e.to_string())
}

#[interface(name = "org.bytwx.Storage.v1")]
impl StorageIface {
    async fn mounts(&self) -> Result<Vec<zvariant::Value<'_>>, zbus::fdo::Error> {
        let mounts = read_mounts().map_err(|e| zbus::fdo::Error::IOError(e.to_string()))?;
        Ok(mounts
            .into_iter()
            .map(|m| {
                let mut map: HashMap<String, zvariant::Value<'static>> = HashMap::new();
                map.insert("device".to_string(), zvariant::Value::from(m.device));
                map.insert(
                    "mountPoint".to_string(),
                    zvariant::Value::from(m.mount_point),
                );
                map.insert("fsType".to_string(), zvariant::Value::from(m.fs_type));
                zvariant::Value::from(map)
            })
            .collect())
    }

    /// UDisks2 block-device paths for removable filesystem nodes.
    async fn block_devices(&self) -> Result<Vec<String>, zbus::fdo::Error> {
        let sys = zbus::Connection::system().await.map_err(to_fdo)?;
        let objects = UDisksObjectManagerProxy::new(&sys)
            .await
            .map_err(to_fdo)?
            .get_managed_objects()
            .await
            .map_err(to_fdo)?;
        let mut out = Vec::new();
        for (path, ifaces) in objects {
            if ifaces.contains_key("org.freedesktop.UDisks2.Filesystem") {
                out.push(path.to_string());
            }
        }
        out.sort();
        Ok(out)
    }

    /// Mount a UDisks2 filesystem node; returns the mount point.
    /// Polkit-checked with the ORIGINAL caller's identity (SECURITY.md §3).
    async fn mount(
        &self,
        #[zbus(header)] header: zbus::message::Header<'_>,
        block_path: String,
    ) -> Result<String, zbus::fdo::Error> {
        let caller = header
            .sender()
            .ok_or_else(|| zbus::fdo::Error::Failed("missing caller identity".into()))?
            .to_string();
        match check_authorization(&self.session, &caller, "org.bytwx.Storage.Mount").await {
            Authorization::Allowed => {}
            Authorization::Denied => {
                return Err(zbus::fdo::Error::AccessDenied("denied by policy".into()))
            }
        }
        let sys = zbus::Connection::system().await.map_err(to_fdo)?;
        let fs = UDisksFilesystemProxy::builder(&sys)
            .path(block_path.as_str())
            .map_err(to_fdo)?
            .build()
            .await
            .map_err(to_fdo)?;
        let options: HashMap<String, zvariant::Value> = HashMap::new();
        let mp = fs.mount(&options).await.map_err(to_fdo)?;
        tracing::info!(block = %block_path, mount_point = %mp, "mounted");
        Ok(mp)
    }

    async fn unmount(
        &self,
        #[zbus(header)] header: zbus::message::Header<'_>,
        block_path: String,
    ) -> Result<(), zbus::fdo::Error> {
        let caller = header
            .sender()
            .ok_or_else(|| zbus::fdo::Error::Failed("missing caller identity".into()))?
            .to_string();
        match check_authorization(&self.session, &caller, "org.bytwx.Storage.Unmount").await {
            Authorization::Allowed => {}
            Authorization::Denied => {
                return Err(zbus::fdo::Error::AccessDenied("denied by policy".into()))
            }
        }
        let sys = zbus::Connection::system().await.map_err(to_fdo)?;
        let fs = UDisksFilesystemProxy::builder(&sys)
            .path(block_path.as_str())
            .map_err(to_fdo)?
            .build()
            .await
            .map_err(to_fdo)?;
        let options: HashMap<String, zvariant::Value> = HashMap::new();
        fs.unmount(&options).await.map_err(to_fdo)?;
        tracing::info!(block = %block_path, "unmounted");
        Ok(())
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    init_logging();
    tracing::info!("storage daemon starting");

    // Own session connection, shared with the interface for Polkit checks.
    let session = zbus::Connection::session().await?;

    let _conn = connection::Builder::session()?
        .name(BUS_NAME)?
        .serve_at(OBJECT_PATH, StorageIface { session })?
        .build()
        .await?;

    futures_util::future::pending::<()>().await;
    Ok(())
}
