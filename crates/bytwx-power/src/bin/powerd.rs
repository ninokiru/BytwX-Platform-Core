//! bytwx-powerd — D-Bus daemon for org.bytwx.Power.v1 (Phase-4 M4.2/M4.9).
//!
//! Battery state from sysfs (bytwx-power core); session actions bridge logind
//! on the system bus (Polkit confirms at call time). Interface:
//! interfaces/org.bytwx.Power.v1.xml.

use bytwx_log::init as init_logging;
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

// --- logind bridge (system bus) -------------------------------------------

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
}

#[interface(name = "org.bytwx.Power.v1")]
impl PowerIface {
    fn refresh(
        &self,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> Result<(), zbus::fdo::Error> {
        let snap = Snapshot::from_state(&read_power_state());
        emitter
            .state_changed(snap.percent, snap.status.as_str(), snap.on_battery)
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

    /// Suspend via logind; Polkit confirms interactively at the system bus.
    async fn suspend(&self) -> Result<(), zbus::fdo::Error> {
        let conn = login()
            .await
            .map_err(|e| zbus::fdo::Error::IOError(e.to_string()))?;
        let mgr = LoginManagerProxy::new(&conn)
            .await
            .map_err(|e| zbus::fdo::Error::ZBus(e))?;
        mgr.suspend()
            .await
            .map_err(|e| zbus::fdo::Error::IOError(e.to_string()))
    }

    async fn reboot(&self) -> Result<(), zbus::fdo::Error> {
        let conn = login()
            .await
            .map_err(|e| zbus::fdo::Error::IOError(e.to_string()))?;
        let mgr = LoginManagerProxy::new(&conn)
            .await
            .map_err(|e| zbus::fdo::Error::ZBus(e))?;
        mgr.reboot(false)
            .await
            .map_err(|e| zbus::fdo::Error::IOError(e.to_string()))
    }

    async fn shutdown(&self) -> Result<(), zbus::fdo::Error> {
        let conn = login()
            .await
            .map_err(|e| zbus::fdo::Error::IOError(e.to_string()))?;
        let mgr = LoginManagerProxy::new(&conn)
            .await
            .map_err(|e| zbus::fdo::Error::ZBus(e))?;
        mgr.power_off(false)
            .await
            .map_err(|e| zbus::fdo::Error::IOError(e.to_string()))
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

    let iface_state = snapshot.clone();
    let _conn = connection::Builder::session()?
        .name(BUS_NAME)?
        .serve_at(
            OBJECT_PATH,
            PowerIface {
                snapshot: iface_state,
            },
        )?
        .build()?;

    futures_util::future::pending::<()>().await;
    Ok(())
}
