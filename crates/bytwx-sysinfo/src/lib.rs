//! System information for BytwX (Phase-4 M4.1/M4.2).
//!
//! Reads standard Linux interfaces (/proc, /etc/os-release, uname) directly —
//! no shell commands. The D-Bus daemon (org.bytwx.SysInfo.v1) is layered on top.

use std::collections::BTreeMap;
use std::fs;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SysInfo {
    pub hostname: String,
    pub kernel_version: String,
    pub os_name: String,
    pub cpu_model: String,
    pub core_count: u32,
    pub memory_total_kib: u64,
    pub memory_available_kib: u64,
    pub uptime_seconds: u64,
}

impl SysInfo {
    pub fn collect() -> Result<SysInfo, SysInfoError> {
        Ok(SysInfo {
            hostname: read_hostname()?,
            kernel_version: read_kernel_version()?,
            os_name: read_os_name()?,
            cpu_model: read_cpu_model().unwrap_or_else(|_| "unknown".into()),
            core_count: read_core_count()?,
            memory_total_kib: read_meminfo().0,
            memory_available_kib: read_meminfo().1,
            uptime_seconds: read_uptime()?,
        })
    }

    pub fn as_map(&self) -> BTreeMap<String, String> {
        let mut m = BTreeMap::new();
        m.insert("Hostname".into(), self.hostname.clone());
        m.insert("KernelVersion".into(), self.kernel_version.clone());
        m.insert("OsName".into(), self.os_name.clone());
        m.insert("CpuModel".into(), self.cpu_model.clone());
        m.insert("CoreCount".into(), self.core_count.to_string());
        m.insert("MemoryTotalKib".into(), self.memory_total_kib.to_string());
        m.insert("MemoryAvailableKib".into(), self.memory_available_kib.to_string());
        m.insert("UptimeSeconds".into(), self.uptime_seconds.to_string());
        m
    }
}

#[derive(Debug)]
pub enum SysInfoError {
    Io(std::io::Error),
    Parse(String),
}

impl std::fmt::Display for SysInfoError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SysInfoError::Io(e) => write!(f, "io error: {e}"),
            SysInfoError::Parse(s) => write!(f, "parse error: {s}"),
        }
    }
}

impl std::error::Error for SysInfoError {}

impl From<std::io::Error> for SysInfoError {
    fn from(e: std::io::Error) -> Self {
        SysInfoError::Io(e)
    }
}

fn read_trimmed(path: &str) -> Result<String, SysInfoError> {
    Ok(fs::read_to_string(path)?.trim().to_string())
}

fn read_hostname() -> Result<String, SysInfoError> {
    read_trimmed("/proc/sys/kernel/hostname")
}

fn read_kernel_version() -> Result<String, SysInfoError> {
    read_trimmed("/proc/sys/kernel/osrelease")
}

fn read_os_name() -> Result<String, SysInfoError> {
    let content = fs::read_to_string("/etc/os-release")?;
    for line in content.lines() {
        if let Some(v) = line.strip_prefix("PRETTY_NAME=") {
            return Ok(v.trim_matches('"').to_string());
        }
    }
    Err(SysInfoError::Parse("PRETTY_NAME not found".into()))
}

fn read_cpu_model() -> Result<String, SysInfoError> {
    let content = fs::read_to_string("/proc/cpuinfo")?;
    for line in content.lines() {
        if let Some(v) = line.strip_prefix("model name") {
            if let Some(v) = v.strip_prefix("\t: ").or_else(|| v.strip_prefix(" : ")) {
                return Ok(v.to_string());
            }
        }
    }
    Err(SysInfoError::Parse("model name not found".into()))
}

fn read_core_count() -> Result<u32, SysInfoError> {
    let content = fs::read_to_string("/proc/cpuinfo")?;
    let count = content
        .lines()
        .filter(|l| l.starts_with("processor"))
        .count();
    if count == 0 {
        return Err(SysInfoError::Parse("no processors found".into()));
    }
    Ok(count as u32)
}

/// Live memory readings (MemTotal, MemAvailable) in KiB.
pub fn meminfo() -> (u64, u64) {
    read_meminfo()
}

/// Live uptime in seconds.
pub fn uptime() -> Result<u64, SysInfoError> {
    read_uptime()
}

/// Returns (MemTotal, MemAvailable) in KiB.
fn read_meminfo() -> (u64, u64) {
    let content = fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let get = |prefix: &str| -> u64 {
        content
            .lines()
            .find(|l| l.starts_with(prefix))
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(0)
    };
    (get("MemTotal:"), get("MemAvailable:"))
}

fn read_uptime() -> Result<u64, SysInfoError> {
    let content = read_trimmed("/proc/uptime")?;
    let secs: f64 = content
        .split_whitespace()
        .next()
        .ok_or_else(|| SysInfoError::Parse("empty uptime".into()))?
        .parse()
        .map_err(|_| SysInfoError::Parse("uptime not a number".into()))?;
    Ok(secs as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collect_on_linux() {
        let info = SysInfo::collect().expect("collect should work on Linux CI");
        assert!(!info.hostname.is_empty());
        assert!(!info.kernel_version.is_empty());
        assert!(!info.os_name.is_empty());
        assert!(info.core_count >= 1);
        assert!(info.memory_total_kib > 0);
        assert!(info.memory_available_kib <= info.memory_total_kib);
        assert!(info.uptime_seconds > 0);
    }

    #[test]
    fn map_has_all_fields() {
        let info = SysInfo::default();
        let m = info.as_map();
        for k in [
            "Hostname", "KernelVersion", "OsName", "CpuModel",
            "CoreCount", "MemoryTotalKib", "MemoryAvailableKib", "UptimeSeconds",
        ] {
            assert!(m.contains_key(k), "missing {k}");
        }
    }
}
