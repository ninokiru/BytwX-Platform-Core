//! bytwx-sysinfod — D-Bus daemon for org.bytwx.SysInfo.v1 (Phase-4 M4.1).
//!
//! Serves the interface defined in interfaces/org.bytwx.SysInfo.v1.xml.
//! Static info is collected at startup; memory/uptime refresh on read.

use bytwx_log::init as init_logging;
use bytwx_sysinfo::{cpu_busy_percent, read_cpu_times, SysInfo};
use std::sync::Arc;
use tokio::sync::RwLock;
use zbus::{connection, interface};

const BUS_NAME: &str = "org.bytwx.SysInfo";
const OBJECT_PATH: &str = "/org/bytwx/SysInfo";

struct SysInfoIface {
    base: SysInfo,
    cpu: Arc<RwLock<bytwx_sysinfo::CpuTimes>>,
}

#[interface(name = "org.bytwx.SysInfo.v1")]
impl SysInfoIface {
    fn get_info(&self) -> std::collections::BTreeMap<String, String> {
        self.base.as_map()
    }

    #[zbus(property)]
    fn hostname(&self) -> String {
        self.base.hostname.clone()
    }

    #[zbus(property)]
    fn kernel_version(&self) -> String {
        self.base.kernel_version.clone()
    }

    #[zbus(property)]
    fn os_name(&self) -> String {
        self.base.os_name.clone()
    }

    #[zbus(property)]
    fn cpu_model(&self) -> String {
        self.base.cpu_model.clone()
    }

    #[zbus(property)]
    fn core_count(&self) -> u32 {
        self.base.core_count
    }

    #[zbus(property)]
    fn memory_total_kib(&self) -> u64 {
        self.base.memory_total_kib
    }

    #[zbus(property)]
    fn memory_available_kib(&self) -> u64 {
        bytwx_sysinfo::meminfo().1
    }

    #[zbus(property)]
    fn uptime_seconds(&self) -> u64 {
        bytwx_sysinfo::uptime().unwrap_or(0)
    }

    /// Aggregate CPU busy percent since the last sample tick (2s cadence).
    #[zbus(property)]
    async fn cpu_busy_percent(&self) -> u32 {
        let prev = self.cpu.read().await.clone();
        bytwx_sysinfo::read_cpu_times()
            .ok()
            .and_then(|curr| cpu_busy_percent(prev, curr))
            .unwrap_or(0)
    }

    /// Thermal readings as {label: millidegrees}.
    async fn thermals(&self) -> Result<std::collections::HashMap<String, i64>, zbus::fdo::Error> {
        Ok(bytwx_sysinfo::read_thermals()
            .into_iter()
            .map(|t| (t.label, t.millidegrees))
            .collect())
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    init_logging();
    let base = SysInfo::collect()?;
    tracing::info!(os = %base.os_name, cores = base.core_count, "sysinfo daemon starting");

    let cpu = Arc::new(RwLock::new(read_cpu_times().unwrap_or_default()));
    {
        let cpu = cpu.clone();
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(std::time::Duration::from_secs(2));
            loop {
                ticker.tick().await;
                if let Ok(t) = read_cpu_times() {
                    *cpu.write().await = t;
                }
            }
        });
    }

    let _conn = connection::Builder::session()?
        .name(BUS_NAME)?
        .serve_at(OBJECT_PATH, SysInfoIface { base, cpu })?
        .build()
        .await?;

    futures_util::future::pending::<()>().await;
    Ok(())
}
