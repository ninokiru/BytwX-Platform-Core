//! bytwx-powerd — D-Bus daemon for org.bytwx.Power.v1 (Phase-4 M4.2/M4.9).
//!
//! Battery state from sysfs (bytwx-power core); session actions bridge logind
//! on the system bus (Polkit confirms at call time). Interface:
//! interfaces/org.bytwx.Power.v1.xml.

use bytwx_log::init as init_logging;
use bytwx_polkit::authorize_header;
use bytwx_power::{aggregate_percent, read_power_state, PowerState};
use std::sync::Arc;
use tokio::sync::RwLock;
use zbus::object_server::SignalEmitter;
use zbus::proxy;
use zbus::{connection, interface};

const BUS_NAME: &str = "org.bytwx.Power";
const OBJECT_PATH: &str = "/org/bytwx/Power";

#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct Snapshot {
    percent: u32,
    status: String,
    on_battery: bool,
}

impl Snapshot {
    fn from_state(state: &PowerState) -> Self {
        Snapshot {
            percent: aggregate_percent(state),
            status: state
                .batteries
                .first()
                .map(|b| b.status.clone())
                .unwrap_or_else(|| "NotPresent".to_string()),
            on_battery: state.on_battery,
        }
    }
}

fn to_fdo(e: zbus::Error) -> zbus::fdo::Error {
    zbus::fdo::Error::IOError(e.to_string())
}

// --- logind bridge (system bus) -------------------------------------------

#[proxy(
    interface = "net.hadess.PowerProfiles",
    default_service = "net.hadess.PowerProfiles",
    default_path = "/net/hadess/PowerProfiles"
)]
trait PowerProfiles {
    #[zbus(property)]
    fn active_profile(&self) -> zbus::Result<String>;

    #[zbus(property)]
    fn set_active_profile(&self, profile: &str) -> zbus::Result<()>;

    #[zbus(property)]
    fn profiles(&self) -> zbus::Result<Vec<zbus::zvariant::OwnedValue>>;
}

#[proxy(
    interface = "org.freedesktop.login1.Manager",
    default_service = "org.freedesktop.login1",
    default_path = "/org/freedesktop/login1"
)]
trait LoginManager {
    fn suspend(&self) -> zbus::Result<()>;
    fn power_off(&self, interactive: bool) -> zbus::Result<()>;
    fn reboot(&self, interactive: bool) -> zbus::Result<()>;
}

async fn login() -> zbus::Result<zbus::Connection> {
    zbus::Connection::system().await
}

// --- D-Bus interface --------------------------------------------------------

struct PowerIface {
    snapshot: Arc<RwLock<Snapshot>>,
    session: zbus::Connection,
}

#[interface(name = "org.bytwx.Power.v1")]
impl PowerIface {
    async fn refresh(
        &self,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> Result<(), zbus::fdo::Error> {
        let snap = Snapshot::from_state(&read_power_state());
        emitter
            .state_changed(snap.percent, snap.status.as_str(), snap.on_battery)
            .await
            .map_err(zbus::fdo::Error::ZBus)?;
        *self.snapshot.write().await = snap;
        Ok(())
    }

    #[zbus(property)]
    async fn battery_percent(&self) -> u32 {
        self.snapshot.read().await.percent
    }

    #[zbus(property)]
    async fn battery_status(&self) -> String {
        self.snapshot.read().await.status.clone()
    }

    #[zbus(property)]
    async fn on_battery(&self) -> bool {
        self.snapshot.read().await.on_battery
    }

    /// Suspend via logind. The ORIGINAL caller is Polkit-checked for
    /// org.bytwx.Power.Suspend first (SECURITY.md §3); logind re-checks with
    /// its own policy at the system bus.
    async fn suspend(
        &self,
        #[zbus(header)] header: zbus::message::Header<'_>,
    ) -> Result<(), zbus::fdo::Error> {
        authorize_header(&self.session, &header, "org.bytwx.Power.Suspend").await?;
        let conn = login()
            .await
            .map_err(|e| zbus::fdo::Error::IOError(e.to_string()))?;
        let mgr = LoginManagerProxy::new(&conn)
            .await
            .map_err(zbus::fdo::Error::ZBus)?;
        mgr.suspend()
            .await
            .map_err(|e| zbus::fdo::Error::IOError(e.to_string()))
    }

    async fn reboot(
        &self,
        #[zbus(header)] header: zbus::message::Header<'_>,
    ) -> Result<(), zbus::fdo::Error> {
        authorize_header(&self.session, &header, "org.bytwx.Power.Reboot").await?;
        let conn = login()
            .await
            .map_err(|e| zbus::fdo::Error::IOError(e.to_string()))?;
        let mgr = LoginManagerProxy::new(&conn)
            .await
            .map_err(zbus::fdo::Error::ZBus)?;
        mgr.reboot(false)
            .await
            .map_err(|e| zbus::fdo::Error::IOError(e.to_string()))
    }

    async fn shutdown(
        &self,
        #[zbus(header)] header: zbus::message::Header<'_>,
    ) -> Result<(), zbus::fdo::Error> {
        authorize_header(&self.session, &header, "org.bytwx.Power.Shutdown").await?;
        let conn = login()
            .await
            .map_err(|e| zbus::fdo::Error::IOError(e.to_string()))?;
        let mgr = LoginManagerProxy::new(&conn)
            .await
            .map_err(zbus::fdo::Error::ZBus)?;
        mgr.power_off(false)
            .await
            .map_err(|e| zbus::fdo::Error::IOError(e.to_string()))
    }

    /// Current power profile via power-profiles-daemon (error when absent —
    /// callers decide how to present missing hardware).
    async fn power_profile(&self) -> Result<String, zbus::fdo::Error> {
        let conn = login()
            .await
            .map_err(|e| zbus::fdo::Error::IOError(e.to_string()))?;
        let proxy = PowerProfilesProxy::builder(&conn)
            .destination("net.hadess.PowerProfiles")
            .map_err(zbus::fdo::Error::ZBus)?
            .build()
            .await
            .map_err(zbus::fdo::Error::ZBus);
        match proxy {
            Ok(p) => p.active_profile().await.map_err(to_fdo),
            Err(e) => Err(e),
        }
    }

    async fn set_power_profile(
        &self,
        #[zbus(header)] header: zbus::message::Header<'_>,
        profile: String,
    ) -> Result<(), zbus::fdo::Error> {
        authorize_header(&self.session, &header, "org.bytwx.Power.SetProfile").await?;
        // Whitelist the profile ids power-profiles-daemon defines; unknown
        // values are rejected at the boundary (SECURITY.md §2, typed errors).
        match profile.as_str() {
            "performance" | "balanced" | "power-saver" => {}
            other => {
                return Err(zbus::fdo::Error::InvalidArgs(format!(
                    "unknown power profile: {other}"
                )))
            }
        }
        let conn = login()
            .await
            .map_err(|e| zbus::fdo::Error::IOError(e.to_string()))?;
        let proxy = PowerProfilesProxy::builder(&conn)
            .destination("net.hadess.PowerProfiles")
            .map_err(zbus::fdo::Error::ZBus)?
            .build()
            .await
            .map_err(zbus::fdo::Error::ZBus)?;
        proxy.set_active_profile(&profile).await.map_err(to_fdo)
    }

    /// Lid state from /proc/acpi/button/lid/*/state ("open"/"closed"),
    /// Ok(false) when no lid — desktops have none and that is honest.
    async fn lid_closed(&self) -> Result<bool, zbus::fdo::Error> {
        let base = std::path::PathBuf::from("/proc/acpi/button/lid");
        let mut found: Option<bool> = None;
        if let Ok(entries) = std::fs::read_dir(&base) {
            for e in entries.flatten() {
                if let Ok(state) = std::fs::read_to_string(e.path().join("state")) {
                    found = Some(state.to_lowercase().contains("closed"));
                    break;
                }
            }
        }
        Ok(found.unwrap_or(false))
    }

    #[zbus(signal)]
    async fn state_changed(
        signal_ctxt: &SignalEmitter<'_>,
        percent: u32,
        status: &str,
        on_battery: bool,
    ) -> zbus::Result<()>;
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    init_logging();
    let snapshot = Arc::new(RwLock::new(Snapshot::from_state(&read_power_state())));
    tracing::info!("power daemon starting");

    let state = snapshot.clone();
    // Poll sysfs for battery changes (5s cadence; no polling clients).
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(std::time::Duration::from_secs(5));
        loop {
            ticker.tick().await;
            *state.write().await = Snapshot::from_state(&read_power_state());
        }
    });

    // Own session connection, shared with the interface for Polkit checks
    // (same pattern as storaged — SECURITY.md §3).
    let session = zbus::Connection::session().await?;

    let iface_state = snapshot.clone();
    let _conn = connection::Builder::session()?
        .name(BUS_NAME)?
        .serve_at(
            OBJECT_PATH,
            PowerIface {
                snapshot: iface_state,
                session,
            },
        )?
        .build()
        .await?;

    futures_util::future::pending::<()>().await;
    Ok(())
}
