//! Editor utilities for editing secret values.

use std::io::Write;
use std::process::Command;

use crate::config::Config;
use crate::error::JawsError;

/// Open an editor to edit a secret value.
/// If initial_content is provided, it's pre-populated in the temp file.
/// Returns the content after the editor is closed.
///
/// # Security
///
/// The scratch file holds the secret in cleartext in a world-writable
/// directory, so it is created by `tempfile` rather than by hand:
///
/// - `O_CREAT | O_EXCL` — cannot be redirected by a pre-planted symlink, and
///   cannot collide with an attacker-created file.
/// - mode 0600 **at creation** — the previous code wrote the secret with
///   `File::create` (0644 under the usual umask) and only chmod'd afterwards.
/// - a real CSPRNG for the name — the previous suffix came from
///   `Hasher::finish` on a freshly built `RandomState` hasher, which is not a
///   documented source of randomness.
pub fn edit_secret_value(
    config: &Config,
    initial_content: Option<&str>,
) -> Result<String, JawsError> {
    let mut builder = tempfile::Builder::new();
    builder.prefix(".jaws_").rand_bytes(16);

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(std::fs::Permissions::from_mode(0o600));
    }

    // NamedTempFile removes the file on drop, including on the error paths and
    // on an early return from `?`.
    let mut temp = builder
        .tempfile()
        .map_err(|e| JawsError::Other(format!("Failed to create temporary file: {}", e)))?;

    if let Some(content) = initial_content {
        temp.write_all(content.as_bytes())?;
        temp.flush()?;
    }

    let temp_path = temp.path().to_path_buf();

    // Open editor
    let status = Command::new(config.editor())
        .arg(&temp_path)
        .status()
        .map_err(|e| {
            JawsError::Other(format!(
                "Failed to launch editor '{}': {}. Set a valid editor with 'jaws config set editor <path>'.",
                config.editor(), e
            ))
        })?;

    if !status.success() {
        return Err(JawsError::Other(
            "Editor exited with non-zero status".into(),
        ));
    }

    // Read the result. Read by path rather than through our handle: many
    // editors replace the file (write a new one and rename over it) instead of
    // writing through the existing descriptor.
    let content = std::fs::read_to_string(&temp_path)?;

    // `temp` drops here, unlinking the file.
    Ok(content)
}
