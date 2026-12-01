use async_trait::async_trait;
use futures::Stream;
use std::fmt;

use crate::error::JawsError;

/// A reference to a secret as reported by a provider.
///
/// Providers differ in whether the string a user should see is the same as the
/// string the provider's API needs. For AWS they are identical; for 1Password
/// the API wants `op://vault/item/field` while the user wants to see a readable
/// path.
///
/// This used to be squeezed into a single `String` joined by a `|||` separator,
/// which every consumer then had to split back apart after checking
/// `provider.kind() == "onepassword"`. That check was duplicated in three
/// places and silently failed for remote providers (whose kind is
/// `remote:onepassword`), so remote 1Password listings stored the delimited
/// blob as both fields. Carrying the two values in a struct removes the
/// separator, the kind check, and the bug.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecretRef {
    /// What to show the user.
    pub display_path: String,
    /// What to pass back to the provider's API.
    pub api_ref: String,
}

impl SecretRef {
    /// A reference whose display and API forms differ.
    pub fn new(display_path: impl Into<String>, api_ref: impl Into<String>) -> Self {
        Self {
            display_path: display_path.into(),
            api_ref: api_ref.into(),
        }
    }

    /// A reference whose display and API forms are the same.
    ///
    /// This is the right constructor for most providers — AWS, GCP, Bitwarden
    /// and the local `jaws` provider all name secrets the same way the user
    /// does.
    pub fn plain(name: impl Into<String>) -> Self {
        let name = name.into();
        Self {
            display_path: name.clone(),
            api_ref: name,
        }
    }
}

impl fmt::Display for SecretRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.display_path)
    }
}

/// The item type yielded by [`SecretManager::list_secrets_stream`].
pub type SecretRefResult = Result<SecretRef, Box<dyn std::error::Error + Send>>;

/// Trait for managing secrets in a secrets manager backend.
///
/// This trait is object-safe and can be used as `Box<dyn SecretManager>`.
/// All providers (AWS, GCP, 1Password, Bitwarden, local jaws) implement it.
///
/// # Capability methods
///
/// Providers describe themselves through the defaulted capability methods —
/// `supports_rollback`, `supports_remote_history`, `is_local` and
/// `needs_remote_refresh` — rather than having callers compare `kind()` against
/// a string literal. Prefer adding a capability method here over a `kind()`
/// check at a call site: a `kind()` comparison also has to account for remote
/// providers, whose kind is prefixed with `remote:`.
#[async_trait]
pub trait SecretManager: Send + Sync {
    /// The unique identifier for this provider instance (e.g., "aws-prod", "op-vault1", "jaws").
    fn id(&self) -> &str;

    /// The provider kind (e.g., "aws", "onepassword", "bitwarden", "jaws").
    ///
    /// Intended for display and diagnostics. Do not branch on this to decide
    /// behaviour — add a capability method instead.
    fn kind(&self) -> &str;

    /// Get a secret's value by name or API reference.
    async fn get_secret(&self, name: &str) -> Result<String, JawsError>;

    /// List all secret references.
    async fn list_all(&self) -> Result<Vec<SecretRef>, JawsError>;

    /// Get a stream of secret references for use in TUI or async processing.
    fn list_secrets_stream(&self) -> Box<dyn Stream<Item = SecretRefResult> + Send + Unpin>;

    /// Create a new secret.
    async fn create(
        &self,
        name: &str,
        value: &str,
        description: Option<&str>,
    ) -> Result<String, JawsError>;

    /// Update an existing secret's value.
    async fn update(&self, name: &str, value: &str) -> Result<String, JawsError>;

    /// Delete a secret.
    async fn delete(&self, name: &str, force: bool) -> Result<(), JawsError>;

    /// Rollback a secret to a previous version.
    /// Returns the version ID that was restored.
    ///
    /// Providers that don't support rollback should return `JawsError::Unsupported`.
    async fn rollback(&self, name: &str, version_id: Option<&str>) -> Result<String, JawsError>;

    /// Whether this provider supports rollback to previous versions.
    fn supports_rollback(&self) -> bool {
        false
    }

    /// Whether this provider supports remote version history.
    fn supports_remote_history(&self) -> bool {
        false
    }

    /// Whether this provider's secrets live only on this machine.
    ///
    /// A local provider has no remote to push to, needs no credential, and its
    /// secrets are already in the database. Note that a *remote* jaws server's
    /// local provider is **not** local from this machine's point of view — it
    /// does have a remote — so `RemoteProvider` correctly keeps the default.
    fn is_local(&self) -> bool {
        false
    }

    /// Whether listings for this provider must be refreshed from a remote.
    ///
    /// Separate from [`Self::is_local`] because the two questions can diverge:
    /// a provider could be local yet still need a rescan, or remote yet
    /// authoritative in the local database.
    fn needs_remote_refresh(&self) -> bool {
        true
    }
}
