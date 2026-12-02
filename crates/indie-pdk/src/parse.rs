//! Parsers for the small facts the manager reads from the Linux side. All pure, so they are
//! tested against captured text instead of a real machine.

/// A mount from `/proc/self/mountinfo`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MountEntry {
    pub mount_point: String,
    pub fs_type: String,
}

/// Decodes the octal escapes mountinfo uses for space, tab, newline and backslash.
fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let mut raw: Vec<u8> = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let octal = i + 3 < b.len()
            && b[i] == b'\\'
            && b[i + 1..i + 4].iter().all(|c| (b'0'..=b'7').contains(c));
        if octal {
            let v = u32::from(b[i + 1] - b'0') * 64
                + u32::from(b[i + 2] - b'0') * 8
                + u32::from(b[i + 3] - b'0');
            raw.push(v as u8);
            i += 4;
        } else {
            raw.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&raw).into_owned()
}

/// The mount that contains `path`: the one with the longest mount point that is a prefix.
pub fn mount_for(mountinfo: &str, path: &str) -> Option<MountEntry> {
    let mut best: Option<MountEntry> = None;
    for line in mountinfo.lines() {
        // 36 35 98:0 /mnt1 /mnt2 rw,noatime master:1 - ext3 /dev/root rw,errors=continue
        let (left, right) = line.split_once(" - ")?;
        let mount_point = unescape(left.split_whitespace().nth(4)?);
        let fs_type = right.split_whitespace().next()?.to_string();
        let contains = path == mount_point
            || mount_point == "/"
            || path
                .strip_prefix(mount_point.as_str())
                .is_some_and(|rest| rest.starts_with('/'));
        if contains
            && best
                .as_ref()
                .is_none_or(|b| mount_point.len() >= b.mount_point.len())
        {
            best = Some(MountEntry {
                mount_point,
                fs_type,
            });
        }
    }
    best
}

/// File systems where ciel and git cannot work: no real symlinks, case-insensitive names, or
/// much slower than the guest's own disk. all_free_pdks refuses `/mnt/<drive>` for the same
/// reason.
const UNSUITABLE_FS: &[&str] = &[
    "9p",
    "v9fs",
    "drvfs",
    "virtiofs",
    "fuseblk",
    "fuse.grpcfuse",
    "fuse.osxfs",
    "fuse.vmhgfs-fuse",
    "vboxsf",
    "cifs",
    "smb3",
    "smbfs",
    "ntfs",
    "ntfs3",
    "vfat",
    "msdos",
    "exfat",
];

/// Why a store on this mount would break installs, or `Ok`.
pub fn check_store_fs(
    path: &str,
    mount: &MountEntry,
    require_own_mount: bool,
) -> Result<(), String> {
    if UNSUITABLE_FS.contains(&mount.fs_type.as_str()) {
        return Err(format!(
            "it is on a '{}' file system ({}), which has no real symlinks or is case-insensitive. \
             Put the store on the Linux side's own disk (an ext4 path in the WSL distro, or a \
             Docker volume or a directory on a Linux host).",
            mount.fs_type, mount.mount_point
        ));
    }
    if require_own_mount && mount.mount_point == "/" {
        return Err(format!(
            "{path} is not a mount, so everything installed there would be lost when the \
             container exits. Mount a host directory at {path}."
        ));
    }
    Ok(())
}

/// Free KiB from `df -Pk <path>` (POSIX format: one header line, one data line).
pub fn df_available_kib(text: &str) -> Option<u64> {
    let line = text.lines().rev().find(|l| !l.trim().is_empty())?;
    // Filesystem 1024-blocks Used Available Capacity Mounted-on (the first column may
    // contain spaces only on exotic setups; count from the right).
    let fields: Vec<&str> = line.split_whitespace().collect();
    if fields.len() < 6 {
        return None;
    }
    fields[fields.len() - 3].parse().ok()
}

/// The last `n` non-empty lines, joined with " / " (for error messages).
pub fn tail_lines(text: &str, n: usize) -> String {
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    let start = lines.len().saturating_sub(n);
    lines[start..].join(" / ")
}

#[cfg(test)]
mod tests {
    use super::*;

    const WSL_MOUNTINFO: &str = "\
62 1 8:32 / / rw,relatime - ext4 /dev/sdc rw,discard,errors=remount-ro,data=ordered
75 62 0:5 / /dev rw,nosuid,relatime - devtmpfs none rw,size=8120008k
80 62 0:55 / /mnt/c rw,noatime - 9p C:\\134 rw,dirsync,aname=drvfs;path=C:\\;uid=1000
81 62 0:56 / /mnt/wsl\\040x rw,relatime - tmpfs tmpfs rw
";

    #[test]
    fn finds_the_longest_containing_mount() {
        let m = mount_for(WSL_MOUNTINFO, "/home/u/.local/share/indie/pdk").unwrap();
        assert_eq!(m.mount_point, "/");
        assert_eq!(m.fs_type, "ext4");
        let c = mount_for(WSL_MOUNTINFO, "/mnt/c/Users/u/pdk").unwrap();
        assert_eq!(c.mount_point, "/mnt/c");
        assert_eq!(c.fs_type, "9p");
        // A mount point is a prefix only at a path boundary.
        let near = mount_for(WSL_MOUNTINFO, "/mnt/cx/y").unwrap();
        assert_eq!(near.mount_point, "/");
        // Escaped spaces in mount points are decoded.
        let sp = mount_for(WSL_MOUNTINFO, "/mnt/wsl x/a").unwrap();
        assert_eq!(sp.fs_type, "tmpfs");
    }

    #[test]
    fn windows_drives_and_bare_container_roots_are_refused() {
        let c = mount_for(WSL_MOUNTINFO, "/mnt/c/pdk").unwrap();
        let err = check_store_fs("/mnt/c/pdk", &c, false).unwrap_err();
        assert!(err.contains("9p") && err.contains("symlinks"), "{err}");
        let home = mount_for(WSL_MOUNTINFO, "/home/u/pdk").unwrap();
        check_store_fs("/home/u/pdk", &home, false).unwrap();
        // In a container the store must be a mount of its own.
        let err =
            check_store_fs("/pdks", &mount_for(WSL_MOUNTINFO, "/pdks").unwrap(), true).unwrap_err();
        assert!(err.contains("not a mount"), "{err}");
        let bound = "40 30 259:2 /pdks /pdks rw,relatime - ext4 /dev/nvme0n1p2 rw\n\
                     30 1 0:44 / / rw,relatime - overlay overlay rw\n";
        let m = mount_for(bound, "/pdks/all_free_pdks").unwrap();
        check_store_fs("/pdks", &m, true).unwrap();
        // Docker Desktop's bind mount of a Windows folder.
        let desktop = "50 30 0:60 / /pdks rw,relatime - virtiofs host rw\n";
        let m = mount_for(desktop, "/pdks").unwrap();
        assert!(check_store_fs("/pdks", &m, true).is_err());
    }

    #[test]
    fn df_output_gives_free_kib() {
        let out = "Filesystem     1024-blocks      Used Available Capacity Mounted on\n\
                   /dev/sdc         1055762868 120584112 881475880      13% /\n";
        assert_eq!(df_available_kib(out), Some(881_475_880));
        assert_eq!(df_available_kib("garbage"), None);
        assert_eq!(df_available_kib(""), None);
    }

    #[test]
    fn tail_keeps_the_last_lines() {
        assert_eq!(tail_lines("a\n\nb\nc\nd\n", 2), "c / d");
        assert_eq!(tail_lines("", 3), "");
    }
}
