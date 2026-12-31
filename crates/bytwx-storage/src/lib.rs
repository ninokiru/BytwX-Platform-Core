//! Storage core for BytwX (Phase-4 M4.8).
//!
//! Block device overview from /proc/mounts + /proc/partitions (real reads,
//! unit-testable with injected content). Mount/unmount privileged flows go
//! through UDisks2 in the daemon (M4.8); UDisks2 performs the Polkit check.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mount {
    pub device: String,
    pub mount_point: String,
    pub fs_type: String,
}

/// Parse /proc/mounts content, filtering virtual filesystems.
pub fn parse_mounts(content: &str) -> Vec<Mount> {
    let virtual_fs = [
        "proc",
        "sysfs",
        "devpts",
        "tmpfs",
        "cgroup",
        "cgroup2",
        "securityfs",
        "debugfs",
        "tracefs",
        "pstore",
        "bpf",
        "configfs",
        "fusectl",
        "hugetlbfs",
        "mqueue",
        "nsfs",
        "ramfs",
        "overlay",
        "squashfs",
    ];
    content
        .lines()
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            let device = parts.next()?.trim_start_matches("/dev/");
            let mount_point = parts.next()?;
            let fs_type = parts.next()?;
            if device.is_empty() || virtual_fs.contains(&fs_type) {
                return None;
            }
            // systemd-1 mount lines and swap entries have odd shapes; keep devfs.
            if mount_point.starts_with("/proc")
                || mount_point.starts_with("/sys")
                || mount_point.starts_with("/dev") && !mount_point.starts_with("/dev/media")
            {
                return None;
            }
            Some(Mount {
                device: device.to_string(),
                mount_point: mount_point.replace("\\040", " ").replace("\\011", "\t"),
                fs_type: fs_type.to_string(),
            })
        })
        .collect()
}

/// Read and parse /proc/mounts.
pub fn read_mounts() -> Result<Vec<Mount>, std::io::Error> {
    let content = std::fs::read_to_string("/proc/mounts")?;
    Ok(parse_mounts(&content))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_real_mounts_content() {
        let sample = "/dev/nvme0n1p2 / ext4 rw,relatime 0 0\n\
                      proc /proc proc rw 0 0\n\
                      /dev/nvme0n1p1 /boot/efi vfat rw 0 0\n\
                      tmpfs /tmp tmpfs rw 0 0\n\
                      /dev/sdb1 /media/user/My\\040Drive ntfs rw 0 0\n";
        let mounts = parse_mounts(sample);
        assert_eq!(mounts.len(), 3, "virtual fs filtered: {mounts:?}");
        assert_eq!(mounts[0].device, "nvme0n1p2");
        assert_eq!(mounts[0].mount_point, "/");
        assert_eq!(
            mounts[2].mount_point, "/media/user/My Drive",
            "octal space decoded"
        );
    }

    #[test]
    fn empty_content_is_empty() {
        assert!(parse_mounts("").is_empty());
    }

    #[test]
    fn read_mounts_on_linux() {
        let mounts = read_mounts().expect("proc mounts readable on Linux");
        assert!(!mounts.is_empty(), "a booted system has mounts");
    }
}
