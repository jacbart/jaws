//! Configuration type definitions.

use knuffel::Decode;
use std::path::PathBuf;

/// Expand tilde (~) prefix to the user's home directory.
/// Handles both "~" alone and "~/path/to/something" patterns.
pub(crate) fn expand_tilde(path: &str) -> PathBuf {
    if path == "~" {
        if let Some(home) = dirs::home_dir() {
            return home;
        }
    } else if let Some(rest) = path.strip_prefix("~/")
        && let Some(home) = dirs::home_dir()
    {
        return home.join(rest);
    }
    PathBuf::from(path)
}

/// Main configuration structure parsed from jaws.kdl.
#[derive(Debug, Decode, Clone)]
pub struct Config {
    #[knuffel(child)]
    pub defaults: Option<Defaults>,

    #[knuffel(children(name = "provider"))]
    pub providers: Vec<ProviderConfig>,

    /// Remote server connections (for `jaws connect`).
    #[knuffel(children(name = "server"))]
    pub servers: Vec<ServerConnection>,
}

/// A configured connection to a remote jaws server.
#[derive(Debug, Decode, Clone)]
pub struct ServerConnection {
    /// Server name (used as provider prefix, e.g., "myserver").
    #[knuffel(argument)]
    pub name: String,

    /// Server URL (e.g., "https://10.0.0.5:9643").
    #[knuffel(property)]
    pub url: String,

    /// Path to the CA certificate for this server.
    #[knuffel(child, unwrap(argument))]
    pub ca_cert: Option<String>,

    /// Path to the client certificate for this server.
    #[knuffel(child, unwrap(argument))]
    pub client_cert: Option<String>,

    /// Path to the client private key for this server.
    #[knuffel(child, unwrap(argument))]
    pub client_key: Option<String>,
}

/// Default settings for jaws.
#[derive(Debug, Decode, Clone, Default)]
pub struct Defaults {
    #[knuffel(property)]
    pub editor: Option<String>,

    #[knuffel(property(name = "secrets_path"))]
    pub secrets_path: Option<String>,

    #[knuffel(property(name = "cache_ttl"))]
    pub cache_ttl: Option<u64>,

    /// Default provider for commands that accept a secret reference.
    /// When set, allows omitting the provider:// prefix.
    #[knuffel(property(name = "default_provider"))]
    pub default_provider: Option<String>,

    /// Maximum number of versions to keep per secret.
    /// Older versions are automatically pruned when this limit is exceeded.
    /// Default: 10
    #[knuffel(property(name = "max_versions"))]
    pub max_versions: Option<u32>,

    /// Whether to cache decrypted credentials in the OS keychain.
    /// When enabled (the default), the first successful decryption stores the
    /// plaintext in the native credential store (e.g. macOS Keychain) so that
    /// subsequent invocations don't prompt for a passphrase until the cache_ttl
    /// expires.  Set to `false` to disable.
    /// Default: true
    #[knuffel(property(name = "keychain_cache"))]
    pub keychain_cache: Option<bool>,
}

/// Configuration for a secrets provider.
#[derive(Debug, Decode, Clone)]
pub struct ProviderConfig {
    #[knuffel(argument)]
    pub id: String,

    #[knuffel(property)]
    /// Free-form in the file so old configs keep parsing; always parsed into
    /// [`ProviderKind`] before any decision is made on it. Written back as the
    /// canonical spelling.
    pub kind: String,

    #[knuffel(child, unwrap(argument))]
    pub profile: Option<String>,

    #[knuffel(child, unwrap(argument))]
    pub region: Option<String>,

    /// Vault ID for 1Password, or Project ID for Bitwarden
    #[knuffel(child, unwrap(argument))]
    pub vault: Option<String>,

    /// Organization ID for Bitwarden (and potentially others)
    #[knuffel(child, unwrap(argument))]
    pub organization: Option<String>,

    #[knuffel(child, unwrap(argument))]
    pub token_env: Option<String>,

    /// GCP project ID for Google Cloud Secret Manager
    #[knuffel(child, unwrap(argument))]
    pub project: Option<String>,

    /// Force CLI usage for 1Password even when SDK is available
    #[knuffel(child, unwrap(argument))]
    pub force_cli: Option<bool>,
}

impl ProviderConfig {
    /// Create a new AWS provider config
    pub fn new_aws(id: String, profile: Option<String>, region: Option<String>) -> Self {
        Self {
            id,
            kind: ProviderKind::Aws.canonical().to_string(),
            profile,
            region,
            vault: None,
            organization: None,
            token_env: None,
            project: None,
            force_cli: None,
        }
    }

    /// Create a new 1Password provider config
    pub fn new_onepassword(id: String, vault: Option<String>, token_env: Option<String>) -> Self {
        Self {
            id,
            kind: ProviderKind::OnePassword.canonical().to_string(),
            profile: None,
            region: None,
            vault,
            organization: None,
            token_env,
            project: None,
            force_cli: None,
        }
    }

    /// Create a new Bitwarden provider config
    pub fn new_bitwarden(
        id: String,
        project_id: Option<String>,
        organization_id: Option<String>,
        token_env: Option<String>,
    ) -> Self {
        Self {
            id,
            kind: ProviderKind::Bitwarden.canonical().to_string(),
            profile: None,
            region: None,
            vault: project_id, // We map project_id to the 'vault' field
            organization: organization_id,
            token_env,
            project: None,
            force_cli: None,
        }
    }

    /// Create a new GCP Secret Manager provider config
    pub fn new_gcp(id: String, project_id: Option<String>) -> Self {
        Self {
            id,
            kind: ProviderKind::Gcp.canonical().to_string(),
            profile: None,
            region: None,
            vault: None,
            organization: None,
            token_env: None,
            project: project_id,
            force_cli: None,
        }
    }
}

impl Config {
    /// Get the editor, defaulting to EDITOR env var or "vi"
    pub fn editor(&self) -> String {
        self.defaults
            .as_ref()
            .and_then(|d| d.editor.clone())
            .unwrap_or_else(|| std::env::var("EDITOR").unwrap_or_else(|_| "vi".into()))
    }

    /// Get the secrets path, defaulting to "./.secrets"
    /// Expands ~ to the user's home directory if present.
    pub fn secrets_path(&self) -> PathBuf {
        self.defaults
            .as_ref()
            .and_then(|d| d.secrets_path.clone())
            .map(|p| expand_tilde(&p))
            .unwrap_or_else(|| PathBuf::from("./.secrets"))
    }

    /// Get the cache TTL in seconds, defaulting to 900 (15 minutes)
    pub fn cache_ttl(&self) -> u64 {
        self.defaults
            .as_ref()
            .and_then(|d| d.cache_ttl)
            .unwrap_or(900)
    }

    /// Get the default provider (if set).
    /// When set, allows omitting the provider:// prefix in commands.
    pub fn default_provider(&self) -> Option<String> {
        self.defaults
            .as_ref()
            .and_then(|d| d.default_provider.clone())
    }

    /// Get the maximum number of versions to keep per secret.
    /// Returns None if unlimited, or Some(n) to keep last n versions.
    /// Default: 10
    pub fn max_versions(&self) -> Option<u32> {
        self.defaults
            .as_ref()
            .and_then(|d| d.max_versions)
            .or(Some(10)) // Default to 10 versions
    }

    /// Whether OS keychain caching is enabled (default: true).
    pub fn keychain_cache(&self) -> bool {
        self.defaults
            .as_ref()
            .and_then(|d| d.keychain_cache)
            .unwrap_or(true)
    }

    /// Get the path to the database file
    pub fn db_path(&self) -> PathBuf {
        self.secrets_path().join("jaws.db")
    }

    /// Update a default setting
    pub fn set_default(&mut self, key: &str, value: &str) -> Result<(), String> {
        let defaults = self.defaults.get_or_insert(Defaults::default());
        match key {
            "editor" => defaults.editor = Some(value.to_string()),
            "secrets_path" => defaults.secrets_path = Some(value.to_string()),
            "cache_ttl" => {
                defaults.cache_ttl =
                    Some(value.parse().map_err(|_| "Invalid number for cache_ttl")?)
            }
            "default_provider" => defaults.default_provider = Some(value.to_string()),
            "max_versions" => {
                let v: u32 = value
                    .parse()
                    .map_err(|_| "Invalid number for max_versions")?;
                if v == 0 {
                    return Err("max_versions must be at least 1".to_string());
                }
                defaults.max_versions = Some(v);
            }
            "keychain_cache" => {
                defaults.keychain_cache = Some(
                    value
                        .parse()
                        .map_err(|_| "Invalid boolean for keychain_cache (use true/false)")?,
                );
            }
            _ => {
                return Err(format!(
                    "Unknown setting: {}. Valid settings: editor, secrets_path, cache_ttl, default_provider, max_versions, keychain_cache",
                    key
                ));
            }
        }
        Ok(())
    }

    /// Get a default setting value as string
    pub fn get_default(&self, key: &str) -> Result<String, String> {
        match key {
            "editor" => Ok(self.editor()),
            "secrets_path" => Ok(self.secrets_path().to_string_lossy().to_string()),
            "cache_ttl" => Ok(self.cache_ttl().to_string()),
            "default_provider" => Ok(self
                .default_provider()
                .unwrap_or_else(|| "(not set)".to_string())),
            "max_versions" => Ok(self
                .max_versions()
                .map(|v| v.to_string())
                .unwrap_or_else(|| "unlimited".to_string())),
            "keychain_cache" => Ok(self.keychain_cache().to_string()),
            _ => Err(format!(
                "Unknown setting: {}. Valid settings: editor, secrets_path, cache_ttl, default_provider, max_versions, keychain_cache",
                key
            )),
        }
    }

    /// Add a provider to the config
    pub fn add_provider(&mut self, provider: ProviderConfig) {
        // Remove existing provider with same id if present
        self.providers.retain(|p| p.id != provider.id);
        self.providers.push(provider);
    }

    /// Remove a provider by id
    pub fn remove_provider(&mut self, id: &str) -> bool {
        let len_before = self.providers.len();
        self.providers.retain(|p| p.id != id);
        self.providers.len() < len_before
    }

    /// Add a remote server connection.
    pub fn add_server(&mut self, server: ServerConnection) {
        self.servers.retain(|s| s.name != server.name);
        self.servers.push(server);
    }

    /// Remove a remote server connection by name. Returns true if found.
    pub fn remove_server(&mut self, name: &str) -> bool {
        let len_before = self.servers.len();
        self.servers.retain(|s| s.name != name);
        self.servers.len() < len_before
    }
}

/// The kind of backend a configured provider talks to.
///
/// `jaws.kdl` stores the kind as a free-form string so existing configs keep
/// parsing, but every decision is made on this enum. Before it existed, the
/// accepted spellings were written out by hand in four places
/// (`providers::detect`, `config_cmd::handlers`, and twice in
/// `config_cmd::discovery`) which had already drifted apart — two listed
/// Bitwarden's aliases in a different order, one had no GCP entry at all, and
/// the "valid kinds" error message disagreed with what `ProviderConfig::new_*`
/// actually wrote. Add a variant here and the aliases, the help text and the
/// picker list all follow.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProviderKind {
    Aws,
    Gcp,
    OnePassword,
    Bitwarden,
    /// The built-in local store. Not configurable as a `provider` node — it is
    /// always registered — but recognised so a config that names it explicitly
    /// does not look like a typo.
    Local,
}

impl ProviderKind {
    /// Every kind a user may write in `jaws.kdl`, in display order.
    pub const ALL: &'static [ProviderKind] = &[
        ProviderKind::Aws,
        ProviderKind::Gcp,
        ProviderKind::OnePassword,
        ProviderKind::Bitwarden,
        ProviderKind::Local,
    ];

    /// The canonical spelling, which is what [`Self::to_string`] produces and
    /// what `ProviderConfig::new_*` writes into a config file.
    pub fn canonical(self) -> &'static str {
        match self {
            ProviderKind::Aws => "aws",
            ProviderKind::Gcp => "gcp",
            ProviderKind::OnePassword => "onepassword",
            ProviderKind::Bitwarden => "bitwarden",
            ProviderKind::Local => "jaws",
        }
    }

    /// Alternative spellings accepted from a config file.
    pub fn aliases(self) -> &'static [&'static str] {
        match self {
            ProviderKind::Aws => &["aws"],
            ProviderKind::Gcp => &["gcp", "gcloud", "google"],
            ProviderKind::OnePassword => &["onepassword", "1password", "op"],
            ProviderKind::Bitwarden => &["bitwarden", "bws", "bw"],
            ProviderKind::Local => &["jaws", "local"],
        }
    }

    /// A human-readable name for prompts and pickers.
    pub fn label(self) -> &'static str {
        match self {
            ProviderKind::Aws => "AWS Secrets Manager",
            ProviderKind::Gcp => "GCP Secret Manager",
            ProviderKind::OnePassword => "1Password",
            ProviderKind::Bitwarden => "Bitwarden Secrets Manager",
            ProviderKind::Local => "Local (jaws)",
        }
    }

    /// The canonical spellings, comma-separated — for error messages.
    pub fn valid_kinds_list() -> String {
        Self::ALL
            .iter()
            .map(|k| k.canonical())
            .collect::<Vec<_>>()
            .join(", ")
    }
}

impl std::str::FromStr for ProviderKind {
    type Err = crate::error::JawsError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let lower = s.trim().to_ascii_lowercase();
        Self::ALL
            .iter()
            .copied()
            .find(|k| k.aliases().contains(&lower.as_str()))
            .ok_or_else(|| {
                crate::error::JawsError::validation(format!(
                    "Unknown provider kind '{}'. Valid kinds: {}",
                    s,
                    Self::valid_kinds_list()
                ))
            })
    }
}

impl std::fmt::Display for ProviderKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.canonical())
    }
}

#[cfg(test)]
mod kind_tests {
    use super::*;
    use std::str::FromStr;

    #[test]
    fn every_alias_parses_to_its_own_variant() {
        for kind in ProviderKind::ALL {
            for alias in kind.aliases() {
                assert_eq!(
                    ProviderKind::from_str(alias).expect(alias),
                    *kind,
                    "alias {alias:?}"
                );
            }
            // The canonical spelling must itself be an accepted alias,
            // otherwise a config written by `jaws config` would not re-parse.
            assert!(
                kind.aliases().contains(&kind.canonical()),
                "{kind:?} canonical spelling is not in its own alias list"
            );
        }
    }

    #[test]
    fn parsing_is_case_and_whitespace_insensitive() {
        assert_eq!(
            ProviderKind::from_str("  OnePassword ").unwrap(),
            ProviderKind::OnePassword
        );
        assert_eq!(
            ProviderKind::from_str("BW").unwrap(),
            ProviderKind::Bitwarden
        );
    }

    #[test]
    fn unknown_kinds_report_the_valid_set() {
        let err = ProviderKind::from_str("vault").expect_err("should reject");
        let msg = err.to_string();
        for kind in ProviderKind::ALL {
            assert!(
                msg.contains(kind.canonical()),
                "error should list {}: {msg}",
                kind.canonical()
            );
        }
    }

    #[test]
    fn no_alias_is_claimed_by_two_kinds() {
        let mut seen = std::collections::HashMap::new();
        for kind in ProviderKind::ALL {
            for alias in kind.aliases() {
                if let Some(other) = seen.insert(*alias, kind) {
                    panic!("alias {alias:?} claimed by both {other:?} and {kind:?}");
                }
            }
        }
    }
}
