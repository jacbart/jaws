//! File permission utilities for restricting access to sensitive files.
//!
//! Prefer [`write_restricted`] over `fs::write` + [`restrict_file_permissions`]
//! for anything secret. `fs::write` creates at `0o666 & !umask` (usually 0644),
//! so a separate chmod leaves a window in which the file is world-readable —
//! and some of what jaws writes is a CA private key with a ten-year lifetime.

use std::path::Path;

use crate::error::JawsError;

/// Owner-only file mode.
#[cfg(unix)]
const FILE_MODE: u32 = 0o600;

/// Owner-only directory mode. Needs the execute bit to stay traversable.
#[cfg(unix)]
const DIR_MODE: u32 = 0o700;

/// Set restrictive permissions (owner-only read/write) on an existing file.
///
/// On Unix systems this sets mode 0o600. On other platforms this is a no-op
/// since the permission model differs.
///
/// Only use this for files you did not create yourself — for example entries
/// unpacked from an archive, or a database file opened by a library. When you
/// control creation, use [`write_restricted`] so the file is never visible at
/// a wider mode in the first place.
pub fn restrict_file_permissions(path: &Path) -> Result<(), JawsError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let perms = std::fs::Permissions::from_mode(FILE_MODE);
        std::fs::set_permissions(path, perms)
            .map_err(|e| format!("Failed to set permissions on {}: {}", path.display(), e))?;
    }

    #[cfg(not(unix))]
    {
        let _ = path; // suppress unused warning
    }

    Ok(())
}

/// Set restrictive permissions (owner-only) on a directory.
///
/// On Unix this sets mode 0o700. Without it, directories created by
/// `create_dir_all` land at `0o777 & !umask` (usually 0755): the 0600 files
/// inside stay unreadable, but every provider name, secret name and the shape
/// of the whole tree leaks to any local user — and sidecar files created by
/// libraries (notably SQLite's `-journal`) are not covered by our own chmods.
pub fn restrict_dir_permissions(path: &Path) -> Result<(), JawsError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let perms = std::fs::Permissions::from_mode(DIR_MODE);
        std::fs::set_permissions(path, perms)
            .map_err(|e| format!("Failed to set permissions on {}: {}", path.display(), e))?;
    }

    #[cfg(not(unix))]
    {
        let _ = path; // suppress unused warning
    }

    Ok(())
}

/// Create a directory (and any missing parents) that is never visible at a
/// wider mode than owner-only.
///
/// Every directory this call creates is tightened, not just the leaf —
/// otherwise `create_dir_all` leaves the intermediate levels at the umask
/// default and only the deepest one ends up protected.
///
/// Ancestors that already existed are left alone: those may legitimately be
/// shared locations like `~/.config`, and silently chmod-ing them would be
/// surprising and could break other tools. The leaf is always tightened, so
/// upgrading from a version that created it at 0755 fixes it.
pub fn create_dir_restricted(path: &Path) -> Result<(), JawsError> {
    // Record which levels are missing *before* creating anything, deepest
    // first, stopping at the first ancestor that already exists.
    let mut created: Vec<&Path> = Vec::new();
    let mut cursor = Some(path);
    while let Some(p) = cursor {
        if p.as_os_str().is_empty() || p.exists() {
            break;
        }
        created.push(p);
        cursor = p.parent();
    }

    std::fs::create_dir_all(path)
        .map_err(|e| format!("Failed to create {}: {}", path.display(), e))?;

    // Shallowest first, so each exists by the time it is tightened.
    for dir in created.iter().rev() {
        restrict_dir_permissions(dir)?;
    }

    // Covers the already-existed case; a harmless repeat otherwise.
    restrict_dir_permissions(path)
}

/// Write a file that is never visible at a wider mode than owner-only.
///
/// Creates with mode 0o600 directly rather than chmod-ing afterwards, closing
/// the window in which the contents are world-readable. Truncates if the file
/// already exists, and re-applies the mode in that case — `OpenOptions::mode`
/// only takes effect at creation, so a file left at 0644 by an older version
/// would otherwise keep it.
pub fn write_restricted(path: &Path, contents: &[u8]) -> Result<(), JawsError> {
    use std::io::Write;

    let existed = path.exists();

    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);

    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(FILE_MODE);
    }

    let mut file = opts
        .open(path)
        .map_err(|e| format!("Failed to create {}: {}", path.display(), e))?;

    if existed {
        restrict_file_permissions(path)?;
    }

    file.write_all(contents)
        .map_err(|e| format!("Failed to write {}: {}", path.display(), e))?;

    Ok(())
}

/// Write a string with [`write_restricted`] semantics.
pub fn write_restricted_str(path: &Path, contents: &str) -> Result<(), JawsError> {
    write_restricted(path, contents.as_bytes())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn mode_of(path: &Path) -> u32 {
        std::fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn write_restricted_creates_owner_only_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("secret");

        write_restricted(&path, b"hunter2").unwrap();

        assert_eq!(mode_of(&path), 0o600, "new file must be owner-only");
        assert_eq!(std::fs::read(&path).unwrap(), b"hunter2");
    }

    #[test]
    fn write_restricted_tightens_a_preexisting_loose_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("secret");

        // Simulate a file left at 0644 by an older version.
        std::fs::write(&path, b"old").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(mode_of(&path), 0o644);

        write_restricted(&path, b"new").unwrap();

        assert_eq!(mode_of(&path), 0o600, "existing file must be tightened");
        assert_eq!(std::fs::read(&path).unwrap(), b"new", "must truncate");
    }

    #[test]
    fn create_dir_restricted_tightens_every_level_it_creates() {
        let dir = tempfile::tempdir().unwrap();
        // Three levels deep, none of which exist yet.
        let leaf = dir.path().join("secrets").join("jaws").join("inner");

        create_dir_restricted(&leaf).unwrap();

        // The leaf *and* both intermediate levels must be 0700 -- a plain
        // create_dir_all + chmod(leaf) would leave these two at 0755.
        assert_eq!(mode_of(&leaf), 0o700, "leaf");
        assert_eq!(mode_of(leaf.parent().unwrap()), 0o700, "parent");
        assert_eq!(
            mode_of(leaf.parent().unwrap().parent().unwrap()),
            0o700,
            "grandparent"
        );
    }

    #[test]
    fn create_dir_restricted_tightens_an_existing_loose_leaf() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("pki");

        std::fs::create_dir(&path).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();

        create_dir_restricted(&path).unwrap();

        assert_eq!(mode_of(&path), 0o700);
    }

    #[test]
    fn create_dir_restricted_leaves_preexisting_ancestors_alone() {
        let dir = tempfile::tempdir().unwrap();
        let shared = dir.path().join("shared");
        std::fs::create_dir(&shared).unwrap();
        std::fs::set_permissions(&shared, std::fs::Permissions::from_mode(0o755)).unwrap();

        create_dir_restricted(&shared.join("mine")).unwrap();

        assert_eq!(mode_of(&shared), 0o755, "must not touch a shared ancestor");
        assert_eq!(mode_of(&shared.join("mine")), 0o700);
    }
}
