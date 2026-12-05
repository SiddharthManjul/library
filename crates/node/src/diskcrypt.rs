//! P4-04: the node refuses to sync a scope unless the disk holding the replica is encrypted by the OS.
//! Windows: BitLocker or Device encryption, read without administrator rights from the shell's
//! `System.Volume.BitLockerProtection` property. Linux: the replica's filesystem sits on dm-crypt (LUKS),
//! directly or under LVM. Unknown means no.
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiskEncryption {
    On,
    Off,
    /// The check could not decide; treated as off. Carries what was seen, never user data.
    Unknown(String),
}

impl DiskEncryption {
    pub fn allows_sync(&self) -> bool {
        if *self == DiskEncryption::On {
            return true;
        }
        // Development machines (WSL's virtual disk, CI runners) are not encrypted; debug builds may opt out.
        #[cfg(debug_assertions)]
        if std::env::var("LIBRARY_DEV_ALLOW_UNENCRYPTED_DISK").as_deref() == Ok("1") {
            return true;
        }
        false
    }
}

/// Values of `System.Volume.BitLockerProtection` that mean the volume's data is protected. 1 is "on",
/// 6 is "on, locked". Other values (2 off, 3 encrypting, 4 decrypting, 5 suspended, and values Windows
/// does not document, such as 7) do not count.
pub fn windows_value(v: &str) -> DiskEncryption {
    match v.trim() {
        "1" | "6" => DiskEncryption::On,
        "2" | "4" | "5" => DiskEncryption::Off,
        other => DiskEncryption::Unknown(format!(
            "BitLockerProtection={}",
            other.chars().take(8).collect::<String>()
        )),
    }
}

/// The mount (major:minor) holding `path`, from `/proc/self/mountinfo`: the longest mount point that is a prefix.
pub fn linux_device_of(mountinfo: &str, path: &Path) -> Option<String> {
    mountinfo
        .lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split(' ').collect();
            Some((f.get(4)?.to_string(), f.get(2)?.to_string()))
        })
        .filter(|(mp, _)| path.starts_with(mp))
        .max_by_key(|(mp, _)| mp.len())
        .map(|(_, dev)| dev)
}

/// True when the block device, or anything under it (LVM on LUKS), is a dm-crypt mapping.
pub fn linux_is_crypt(sys_block: &Path, depth: u8) -> bool {
    if depth > 8 {
        return false;
    }
    if std::fs::read_to_string(sys_block.join("dm/uuid"))
        .map(|u| u.starts_with("CRYPT-"))
        .unwrap_or(false)
    {
        return true;
    }
    std::fs::read_dir(sys_block.join("slaves"))
        .map(|rd| {
            rd.flatten().any(|e| {
                linux_is_crypt(
                    &PathBuf::from("/sys/class/block").join(e.file_name()),
                    depth + 1,
                )
            })
        })
        .unwrap_or(false)
}

pub async fn check(path: &Path) -> DiskEncryption {
    #[cfg(windows)]
    {
        let drive: String = path.to_string_lossy().chars().take(2).collect();
        if !drive.ends_with(':') {
            return DiskEncryption::Unknown("not a drive path".into());
        }
        let script = format!(
            "(New-Object -ComObject Shell.Application).NameSpace('{drive}').Self.ExtendedProperty('System.Volume.BitLockerProtection')"
        );
        let mut cmd = tokio::process::Command::new("powershell.exe");
        cmd.args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .creation_flags(0x0800_0000);
        return match tokio::time::timeout(std::time::Duration::from_secs(20), cmd.output()).await {
            Ok(Ok(o)) if o.status.success() => windows_value(&String::from_utf8_lossy(&o.stdout)),
            _ => DiskEncryption::Unknown("query failed".into()),
        };
    }
    #[cfg(not(windows))]
    {
        let Ok(mi) = std::fs::read_to_string("/proc/self/mountinfo") else {
            return DiskEncryption::Unknown("no mountinfo".into());
        };
        let abs = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let Some(dev) = linux_device_of(&mi, &abs) else {
            return DiskEncryption::Unknown("no mount".into());
        };
        if linux_is_crypt(&PathBuf::from("/sys/dev/block").join(&dev), 0) {
            DiskEncryption::On
        } else {
            DiskEncryption::Off
        }
    }
}
