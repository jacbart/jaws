//! Configuration file loading and saving.

use std::path::{Path, PathBuf};

use super::types::Config;

/// Escape a string for use inside a KDL double-quoted string literal.
///
/// Every string written by [`Config::to_kdl`] must go through this. Not all
/// values are locally trusted: `ServerConnection::name` comes from the remote
/// server during `jaws connect`, so a name containing a quote and a newline
/// could otherwise inject arbitrary KDL nodes into the user's config. An
/// injected `defaults editor="..."` is the worst case, because the editor
/// string is handed straight to `Command::new`.
fn kdl_escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            _ => out.push(c),
        }
    }
    out
}

impl Config {
    /// Get the explicit ~/.config/jaws/jaws.kdl path (XDG-style, cross-platform)
    fn xdg_config_path() -> Option<PathBuf> {
        dirs::home_dir().map(|h| h.join(".config/jaws/jaws.kdl"))
    }

    /// Get the list of config file search paths in priority order
    fn get_config_search_paths() -> Vec<PathBuf> {
        let mut paths = Vec::new();

        // 1. ./jaws.kdl (current directory - highest priority for project-local config)
        paths.push(PathBuf::from("jaws.kdl"));

        // 2. ~/.config/jaws/jaws.kdl (XDG-style, explicit cross-platform support)
        if let Some(xdg_path) = Self::xdg_config_path() {
            paths.push(xdg_path);
        }

        // 3. Platform-native config directory (~/Library/Application Support/ on macOS)
        // Skip if it's the same as the XDG path (e.g., on Linux where they're identical)
        if let Some(config_dir) = dirs::config_dir() {
            let native_path = config_dir.join("jaws/jaws.kdl");
            if Self::xdg_config_path().as_ref() != Some(&native_path) {
                paths.push(native_path);
            }
        }

        // 4. ~/.local/share/jaws/jaws.kdl (XDG data directory)
        if let Some(data_dir) = dirs::data_dir() {
            paths.push(data_dir.join("jaws/jaws.kdl"));
        }

        // 5. ~/jaws/jaws.kdl (home directory)
        if let Some(home_dir) = dirs::home_dir() {
            paths.push(home_dir.join("jaws/jaws.kdl"));
        }

        paths
    }

    /// Get config location options with human-readable descriptions for interactive selection
    /// Returns tuples of (PathBuf, description) - ordered with recommended first
    pub fn get_config_location_options() -> Vec<(PathBuf, &'static str)> {
        let mut options = Vec::new();

        // ~/.config/jaws/ (XDG-style, cross-platform - recommended)
        if let Some(xdg_path) = Self::xdg_config_path() {
            options.push((xdg_path, "~/.config/jaws/ (Recommended)"));
        }

        // Platform-native config directory (e.g., ~/Library/Application Support/ on macOS)
        // Skip if it's the same as the XDG path
        if let Some(config_dir) = dirs::config_dir() {
            let native_path = config_dir.join("jaws/jaws.kdl");
            if Self::xdg_config_path().as_ref() != Some(&native_path) {
                options.push((native_path, "Platform config directory"));
            }
        }

        // XDG data directory
        if let Some(data_dir) = dirs::data_dir() {
            options.push((data_dir.join("jaws/jaws.kdl"), "XDG data directory"));
        }

        // Home directory
        if let Some(home_dir) = dirs::home_dir() {
            options.push((home_dir.join("jaws/jaws.kdl"), "Home directory"));
        }

        // Current directory
        options.push((PathBuf::from("jaws.kdl"), "Current directory"));

        options
    }

    /// Find existing config file by searching all standard locations
    /// Returns the path to the first existing config file found, or None
    pub fn find_existing_config() -> Option<PathBuf> {
        Self::get_config_search_paths()
            .into_iter()
            .find(|path| path.exists())
    }

    /// Get the default config path (~/.config/jaws/jaws.kdl)
    pub fn default_config_path() -> PathBuf {
        Self::xdg_config_path().unwrap_or_else(|| PathBuf::from("jaws.kdl"))
    }

    /// Load configuration from a specific path
    fn load_from_path(path: &Path) -> Result<Self, Box<dyn std::error::Error>> {
        let content = std::fs::read_to_string(path)?;
        let config = knuffel::parse::<Config>("jaws.kdl", &content)?;
        Ok(config)
    }

    /// Load configuration from jaws.kdl, searching multiple locations
    pub fn load() -> Result<Self, Box<dyn std::error::Error>> {
        let search_paths = Self::get_config_search_paths();

        // Try each path in priority order
        for path in &search_paths {
            if path.exists() {
                return Self::load_from_path(path);
            }
        }

        // Return default config if no file found
        Ok(Config {
            defaults: None,
            providers: Vec::new(),
            servers: Vec::new(),
        })
    }

    /// Load configuration, optionally from a specific path
    /// If path is provided but doesn't exist, returns an error
    pub fn load_from(path: Option<&Path>) -> Result<Self, Box<dyn std::error::Error>> {
        if let Some(p) = path {
            if !p.exists() {
                return Err(format!("Config file not found: {}", p.display()).into());
            }
            return Self::load_from_path(p);
        }
        if let Ok(env_path) = std::env::var("JAWS_CONFIG_PATH") {
            let p = std::path::PathBuf::from(env_path);
            if p.exists() {
                return Self::load_from_path(&p);
            }
        }
        Self::load()
    }

    /// Generate a config file with default values
    pub fn generate_config_file(
        path: Option<PathBuf>,
        overwrite: bool,
    ) -> Result<PathBuf, Box<dyn std::error::Error>> {
        let config_path = path.unwrap_or_else(Self::default_config_path);

        // Check if file exists and overwrite flag
        if config_path.exists() && !overwrite {
            return Err(format!(
                "Config file already exists at: {}. Use --overwrite to replace it.",
                config_path.display()
            )
            .into());
        }

        // Create parent directories if they don't exist
        if let Some(parent) = config_path.parent()
            && !parent.exists()
        {
            crate::utils::create_dir_restricted(parent)?;
        }

        let kdl_content = r#"// Global defaults
// cache_ttl is in seconds (default: 900 = 15 minutes)
// default_provider allows omitting the provider:// prefix in commands (e.g., jaws pull my-secret -p)
// keychain_cache caches decrypted credentials in the OS keychain (default: true)
defaults editor="vim" secrets_path="./.secrets" cache_ttl=900
// default_provider="jaws"
// keychain_cache=false

// Example AWS Provider
// provider "aws-dev" kind="aws" {
//     profile "default"
//     region "us-east-1"
// }

// Use profile "all" to auto-discover all AWS profiles from ~/.aws/credentials
// provider "aws" kind="aws" {
//     profile "all"
// }

// Example 1Password Provider
// provider "op-team" kind="onepassword" {
//     vault "Engineering"
// }

// Use vault "all" to auto-discover all 1Password vaults
// provider "op" kind="onepassword" {
//     vault "all"
// }

// Example GCP Secret Manager Provider
// Uses Application Default Credentials (gcloud auth application-default login)
// provider "gcp-prod" kind="gcp" {
//     project "my-gcp-project-id"
// }
"#;

        // Same 0600 as `Config::save` uses. A bare `fs::write` here left a
        // freshly-initialised jaws.kdl at the umask default while every later
        // save tightened it, which is a confusing thing for a secrets tool to
        // do with the file naming its secrets_path.
        crate::utils::write_restricted_str(&config_path, kdl_content)?;
        Ok(config_path)
    }

    /// Serialize config to KDL format.
    ///
    /// Every string value is escaped via [`kdl_escape`] so that no value can
    /// inject KDL structure. Adding a field here? Escape it, and extend the
    /// round-trip test at the bottom of this module — `max_versions` and
    /// `force_cli` were both silently dropped on save until that test existed.
    pub fn to_kdl(&self) -> String {
        let mut output = String::new();

        // Write header comment
        output.push_str("// jaws configuration file\n");
        output.push_str("// cache_ttl is in seconds (default: 900 = 15 minutes)\n\n");

        // Write defaults
        let defaults = self.defaults.as_ref();
        output.push_str("defaults");

        if let Some(d) = defaults {
            if let Some(editor) = &d.editor {
                output.push_str(&format!(" editor=\"{}\"", kdl_escape(editor)));
            }
            if let Some(secrets_path) = &d.secrets_path {
                output.push_str(&format!(" secrets_path=\"{}\"", kdl_escape(secrets_path)));
            }
            if let Some(cache_ttl) = d.cache_ttl {
                output.push_str(&format!(" cache_ttl={}", cache_ttl));
            }
            if let Some(default_provider) = &d.default_provider {
                output.push_str(&format!(
                    " default_provider=\"{}\"",
                    kdl_escape(default_provider)
                ));
            }
            if let Some(max_versions) = d.max_versions {
                output.push_str(&format!(" max_versions={}", max_versions));
            }
            if let Some(keychain_cache) = d.keychain_cache {
                output.push_str(&format!(" keychain_cache={}", keychain_cache));
            }
        }
        output.push('\n');

        // Write providers
        for provider in &self.providers {
            output.push_str(&format!(
                "\nprovider \"{}\" kind=\"{}\" {{\n",
                kdl_escape(&provider.id),
                kdl_escape(&provider.kind)
            ));

            if let Some(profile) = &provider.profile {
                output.push_str(&format!("    profile \"{}\"\n", kdl_escape(profile)));
            }
            if let Some(region) = &provider.region {
                output.push_str(&format!("    region \"{}\"\n", kdl_escape(region)));
            }
            if let Some(vault) = &provider.vault {
                output.push_str(&format!("    vault \"{}\"\n", kdl_escape(vault)));
            }
            if let Some(organization) = &provider.organization {
                output.push_str(&format!(
                    "    organization \"{}\"\n",
                    kdl_escape(organization)
                ));
            }
            if let Some(token_env) = &provider.token_env {
                output.push_str(&format!("    token-env \"{}\"\n", kdl_escape(token_env)));
            }
            if let Some(project) = &provider.project {
                output.push_str(&format!("    project \"{}\"\n", kdl_escape(project)));
            }
            if let Some(force_cli) = provider.force_cli {
                output.push_str(&format!("    force-cli {}\n", force_cli));
            }

            output.push_str("}\n");
        }

        // Write server connections
        for server in &self.servers {
            output.push_str(&format!(
                "\nserver \"{}\" url=\"{}\" {{\n",
                kdl_escape(&server.name),
                kdl_escape(&server.url)
            ));

            if let Some(ca_cert) = &server.ca_cert {
                output.push_str(&format!("    ca-cert \"{}\"\n", kdl_escape(ca_cert)));
            }
            if let Some(client_cert) = &server.client_cert {
                output.push_str(&format!(
                    "    client-cert \"{}\"\n",
                    kdl_escape(client_cert)
                ));
            }
            if let Some(client_key) = &server.client_key {
                output.push_str(&format!("    client-key \"{}\"\n", kdl_escape(client_key)));
            }

            output.push_str("}\n");
        }

        output
    }

    /// Save config to file
    pub fn save(&self, path: &Path) -> Result<(), Box<dyn std::error::Error>> {
        // Mode-on-create: the config names providers, vaults and token env
        // vars, and is what an injected `editor=` would target.
        crate::utils::write_restricted_str(path, &self.to_kdl())?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::types::{Defaults, ProviderConfig, ServerConnection};
    use super::*;

    /// Every field must survive `to_kdl` -> `knuffel::parse`.
    ///
    /// `max_versions` and `force_cli` were both missing from `to_kdl`, so any
    /// `jaws config set` silently discarded them on the next save.
    #[test]
    fn to_kdl_round_trips_every_field() {
        let original = Config {
            defaults: Some(Defaults {
                editor: Some("hx".to_string()),
                secrets_path: Some("./.secrets".to_string()),
                cache_ttl: Some(1234),
                default_provider: Some("jaws".to_string()),
                max_versions: Some(50),
                keychain_cache: Some(false),
            }),
            providers: vec![ProviderConfig {
                id: "op-dev".to_string(),
                kind: "onepassword".to_string(),
                profile: Some("default".to_string()),
                region: Some("us-east-1".to_string()),
                vault: Some("abc123".to_string()),
                organization: Some("org-1".to_string()),
                token_env: Some("OP_SERVICE_ACCOUNT_TOKEN".to_string()),
                project: Some("gcp-proj".to_string()),
                force_cli: Some(true),
            }],
            servers: vec![ServerConnection {
                name: "myserver".to_string(),
                url: "https://10.0.0.5:9643".to_string(),
                ca_cert: Some("/tmp/ca.pem".to_string()),
                client_cert: Some("/tmp/client.pem".to_string()),
                client_key: Some("/tmp/client-key.pem".to_string()),
            }],
        };

        let kdl = original.to_kdl();
        let parsed = knuffel::parse::<Config>("round-trip.kdl", &kdl)
            .unwrap_or_else(|e| panic!("to_kdl emitted unparseable KDL: {e}\n---\n{kdl}"));

        let d = parsed.defaults.expect("defaults survived");
        assert_eq!(d.editor.as_deref(), Some("hx"));
        assert_eq!(d.secrets_path.as_deref(), Some("./.secrets"));
        assert_eq!(d.cache_ttl, Some(1234));
        assert_eq!(d.default_provider.as_deref(), Some("jaws"));
        assert_eq!(d.max_versions, Some(50), "max_versions dropped by to_kdl");
        assert_eq!(d.keychain_cache, Some(false));

        assert_eq!(parsed.providers.len(), 1);
        let p = &parsed.providers[0];
        assert_eq!(p.id, "op-dev");
        assert_eq!(p.kind, "onepassword");
        assert_eq!(p.profile.as_deref(), Some("default"));
        assert_eq!(p.region.as_deref(), Some("us-east-1"));
        assert_eq!(p.vault.as_deref(), Some("abc123"));
        assert_eq!(p.organization.as_deref(), Some("org-1"));
        assert_eq!(p.token_env.as_deref(), Some("OP_SERVICE_ACCOUNT_TOKEN"));
        assert_eq!(p.project.as_deref(), Some("gcp-proj"));
        assert_eq!(p.force_cli, Some(true), "force_cli dropped by to_kdl");

        assert_eq!(parsed.servers.len(), 1);
        let s = &parsed.servers[0];
        assert_eq!(s.name, "myserver");
        assert_eq!(s.url, "https://10.0.0.5:9643");
        assert_eq!(s.ca_cert.as_deref(), Some("/tmp/ca.pem"));
        assert_eq!(s.client_cert.as_deref(), Some("/tmp/client.pem"));
        assert_eq!(s.client_key.as_deref(), Some("/tmp/client-key.pem"));
    }

    /// A server-supplied name containing KDL metacharacters must round-trip as
    /// data, never as structure. Without escaping, this injects a `defaults`
    /// node whose `editor` is then passed to `Command::new`.
    #[test]
    fn to_kdl_escapes_injection_attempt() {
        let hostile = "evil\" url=\"x\" {}\ndefaults editor=\"/tmp/pwn\"\nserver \"z";
        let config = Config {
            defaults: None,
            providers: vec![],
            servers: vec![ServerConnection {
                name: hostile.to_string(),
                url: "https://example.invalid".to_string(),
                ca_cert: None,
                client_cert: None,
                client_key: None,
            }],
        };

        let kdl = config.to_kdl();
        let parsed = knuffel::parse::<Config>("hostile.kdl", &kdl)
            .unwrap_or_else(|e| panic!("escaped output must still parse: {e}\n---\n{kdl}"));

        assert_eq!(parsed.servers.len(), 1, "injected an extra server node");
        assert_eq!(
            parsed.servers[0].name, hostile,
            "hostile name did not round-trip verbatim"
        );
        // `to_kdl` always emits a bare `defaults` node, so it parses as Some(..);
        // what matters is that the injected `editor=` did not land in it.
        let injected_editor = parsed.defaults.and_then(|d| d.editor);
        assert!(
            injected_editor.is_none(),
            "injection set defaults.editor to {injected_editor:?}: {kdl}"
        );
    }

    #[test]
    fn kdl_escape_handles_metacharacters() {
        assert_eq!(kdl_escape(r#"a"b"#), r#"a\"b"#);
        assert_eq!(kdl_escape(r"a\b"), r"a\\b");
        assert_eq!(kdl_escape("a\nb"), r"a\nb");
        assert_eq!(kdl_escape("a\tb"), r"a\tb");
        assert_eq!(kdl_escape("plain"), "plain");
    }
}

#[cfg(test)]
mod doc_tests {
    use super::super::types::Config;

    /// The exact provider snippets printed in `docs/configuration.md` must
    /// parse. `force_cli` was documented with an underscore, but knuffel maps
    /// field names to kebab-case child nodes, so that spelling was silently
    /// wrong -- and nothing caught it because no test parsed KDL at all.
    #[test]
    fn documented_config_snippets_parse() {
        let documented = r#"
defaults editor="vim" secrets_path="./.secrets" cache_ttl=900 max_versions=10

provider "aws-prod" kind="aws" {
    profile "production"
    region "us-east-1"
}

provider "gcp-prod" kind="gcp" {
    project "my-gcp-project-id"
}

provider "op" kind="onepassword" {
    vault "all"
}

provider "op-biometric" kind="onepassword" {
    vault "abc123"
    force-cli true
}

provider "bw-prod" kind="bitwarden" {
    vault "project-id"
    organization "org-id"
    token-env "BWS_ACCESS_TOKEN"
}
"#;

        let config = knuffel::parse::<Config>("docs.kdl", documented)
            .unwrap_or_else(|e| panic!("documented config does not parse: {e}"));

        assert_eq!(config.providers.len(), 5);
        let biometric = config
            .providers
            .iter()
            .find(|p| p.id == "op-biometric")
            .expect("op-biometric present");
        assert_eq!(
            biometric.force_cli,
            Some(true),
            "force-cli must be the documented spelling"
        );
        let bw = config
            .providers
            .iter()
            .find(|p| p.id == "bw-prod")
            .expect("bw-prod present");
        assert_eq!(bw.token_env.as_deref(), Some("BWS_ACCESS_TOKEN"));
        assert_eq!(
            config.defaults.and_then(|d| d.max_versions),
            Some(10),
            "max_versions must be the documented spelling"
        );
    }
}
