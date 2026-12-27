//! bytwx-sysinfod — D-Bus daemon for org.bytwx.SysInfo.v1 (Phase-4 M4.1).
//!
//! Serves the interface defined in interfaces/org.bytwx.SysInfo.v1.xml.
//! Static info is collected at startup; memory/uptime refresh on read.

use bytwx_log::init as init_logging;
use bytwx_sysinfo::SysInfo;
use zbus::{connection, interface};

const BUS_NAME: &str = "org.bytwx.SysInfo";
const OBJECT_PATH: &str = "/org/bytwx/SysInfo";

struct SysInfoIface {
    base: SysInfo,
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
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    init_logging();
    let base = SysInfo::collect()?;
    tracing::info!(os = %base.os_name, cores = base.core_count, "sysinfo daemon starting");

    let _conn = connection::Builder::session()?
        .name(BUS_NAME)?
        .serve_at(OBJECT_PATH, SysInfoIface { base })?
        .build()?;

    std::thread::sleep(std::time::Duration::MAX);
    Ok(())
}
