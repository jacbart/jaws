//! Configuration loading and management.

mod discovery;
mod loader;
mod types;

pub(crate) use types::expand_tilde;

/// Expand a leading `~` to the user's home directory.
///
/// Public so the binary can normalize `GOOGLE_APPLICATION_CREDENTIALS` before
/// the async runtime starts -- see `main::apply_env_overrides`.
pub fn expand_tilde_pub(path: &str) -> std::path::PathBuf {
    types::expand_tilde(path)
}
pub use types::{Config, Defaults, ProviderConfig, ProviderKind, ServerConnection};
