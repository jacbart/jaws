//! Command and subcommand definitions.

use clap::{Subcommand, ValueEnum};
use std::path::PathBuf;

/// Scope for delete operations
#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum DeleteScope {
    /// Delete only local cached files
    Local,
    /// Delete only from the remote provider
    Remote,
    /// Delete from both local cache and remote provider
    Both,
}

/// Top-level commands available in jaws.
#[derive(Subcommand, Debug)]
pub enum Commands {
    /// Pull secrets from your secrets manager
    Pull {
        /// Secret reference: PROVIDER://SECRET_NAME (e.g., jaws://my-secret, aws-dev://db-pass)
        /// If default_provider is set in config, the prefix can be omitted.
        /// If not provided, opens TUI selector.
        secret_name: Option<String>,

        /// Open secrets in editor after downloading
        #[arg(short, long)]
        edit: bool,

        /// Print secret value to stdout (for use in scripts). Requires secret_name.
        #[arg(short, long)]
        print: bool,

        /// Inject secrets into a template file. Replaces {{PROVIDER://SECRET}} patterns.
        #[arg(short, long, value_name = "FILE")]
        inject: Option<PathBuf>,

        /// Output file for inject mode (default: stdout)
        #[arg(short, long, value_name = "FILE")]
        output: Option<PathBuf>,
    },
    /// Push secrets to your secrets manager (runs `save` first, then uploads
    /// every download row with `pushed_at IS NULL` to its remote provider).
    Push {
        /// Name of the secret to push (optional - if omitted, pushes all
        /// unpushed local edits across every provider).
        secret_name: Option<String>,

        /// Open secrets in editor before pushing
        #[arg(short, long)]
        edit: bool,
    },
    /// Save local edits to the SQLite DB and `.versions/` archive.
    ///
    /// Scans `secrets_path/secrets/{provider_id}/{name}` working files,
    /// hashes them, and inserts a new version row whenever the hash differs
    /// from the latest one in the DB. NEVER touches a remote provider —
    /// run `jaws push` afterwards to upload.
    Save {
        /// Specific secret to save (optional). Omit to scan everything.
        secret_name: Option<String>,
    },
    /// Show working-dir-vs-DB status (new / modified / unpushed / orphan).
    Status,
    /// Delete a secret (prompts for scope: local, remote, or both)
    Delete {
        /// Name of the secret to delete (optional - if not provided, opens TUI selector)
        secret_name: Option<String>,

        /// Delete scope: local, remote, or both (if not provided, prompts interactively)
        #[arg(short, long, value_enum)]
        scope: Option<DeleteScope>,

        /// Force delete without recovery period (for remote deletions)
        #[arg(short, long)]
        force: bool,
    },
    /// Refresh the local cache of remote secrets
    Sync {
        /// Suppress progress output (useful for scripting)
        #[arg(short, long)]
        quiet: bool,
    },
    /// List all known secrets (one per line, for scripting)
    List {
        /// Filter by provider (e.g., "jaws", "aws-dev")
        #[arg(short, long)]
        provider: Option<String>,

        /// Show only locally downloaded secrets
        #[arg(short, long)]
        local: bool,
    },

    /// Rollback a secret to a previous version (local or remote)
    Rollback {
        /// Name of the secret to rollback
        secret_name: Option<String>,

        /// Version number to rollback to for local rollback (optional - shows version selector)
        #[arg(short, long)]
        version: Option<i32>,

        /// Open the rolled back secret in editor (local rollback only)
        #[arg(short, long)]
        edit: bool,

        /// Rollback on the remote provider instead of locally
        #[arg(short, long)]
        remote: bool,

        /// Version ID for remote rollback (provider-specific, e.g., AWS version ID)
        #[arg(long)]
        version_id: Option<String>,
    },
    /// Export and encrypt the secrets directory to a .barrel file
    Export {
        /// Encrypt to an SSH public key file instead of passphrase
        #[arg(short = 'K', long, value_name = "PATH")]
        ssh_key: Option<PathBuf>,

        /// Output path for the archive (default: ./jaws.barrel)
        #[arg(short, long)]
        output: Option<PathBuf>,

        /// Delete secrets directory after successful export
        #[arg(long)]
        delete: bool,
    },
    /// Import and decrypt a .barrel archive
    Import {
        /// Path to the .barrel archive file
        archive: PathBuf,

        /// Decrypt with an SSH private key file instead of passphrase
        #[arg(short = 'K', long, value_name = "PATH")]
        ssh_key: Option<PathBuf>,

        /// Delete archive after successful import
        #[arg(long)]
        delete: bool,
    },
    /// Manage configuration (shows current config if no subcommand provided)
    Config {
        #[command(subcommand)]
        command: Option<ConfigCommands>,
    },
    /// Create a new secret (uses default_provider from config, or prompts for provider)
    Create {
        /// Name for the secret (optional - if not provided, prompts interactively)
        name: Option<String>,

        // Long-only on purpose: the derived short `-d` collided with the
        // global `-d, --debug`, which made `jaws create` panic on any debug
        // build and left `-d` ambiguous in release builds.
        /// Optional description
        #[arg(long)]
        description: Option<String>,

        /// Read value from file instead of editor
        #[arg(short, long)]
        file: Option<PathBuf>,
    },
    /// Show operation log or version history for a specific secret
    Log {
        /// Secret reference (e.g., "my-secret", "aws://db-pass"). If provided,
        /// shows version history for that secret. If omitted, shows the global
        /// operation log.
        secret_name: Option<String>,

        /// Maximum number of entries to show
        #[arg(short = 'n', long)]
        limit: Option<usize>,

        /// Filter by provider (global log only)
        #[arg(short, long)]
        provider: Option<String>,

        /// Show full details including file hashes (version history only)
        #[arg(short, long)]
        verbose: bool,
    },
    /// Clear local cache and secrets
    Clean {
        /// Delete without confirmation (dangerous for local jaws secrets)
        #[arg(short, long)]
        force: bool,

        /// Show what would be deleted without actually deleting
        #[arg(long)]
        dry_run: bool,

        /// Keep local jaws secrets, only delete cached remote secrets
        #[arg(long)]
        keep_local: bool,
    },
    /// Start the jaws secret sharing server (gRPC + mTLS)
    Serve {
        /// Address to bind to (e.g., "0.0.0.0:9643")
        #[arg(short, long, default_value = "0.0.0.0:9643")]
        bind: String,

        /// Server name (used as provider prefix on clients, e.g., "myserver")
        #[arg(short = 'n', long)]
        name: Option<String>,

        /// Generate a new enrollment token and exit (requires prior 'jaws serve' run)
        #[arg(long)]
        generate_token: bool,

        /// Path to custom CA certificate (PEM). Uses built-in CA by default.
        #[arg(long, value_name = "PATH")]
        ca_cert: Option<PathBuf>,

        /// Path to custom CA private key (PEM)
        #[arg(long, value_name = "PATH")]
        ca_key: Option<PathBuf>,

        /// Path to custom server certificate (PEM)
        #[arg(long, value_name = "PATH")]
        server_cert: Option<PathBuf>,

        /// Path to custom server private key (PEM)
        #[arg(long, value_name = "PATH")]
        server_key: Option<PathBuf>,

        /// Revoke a client's access by name
        #[arg(long, value_name = "CLIENT_NAME")]
        revoke: Option<String>,

        /// List enrolled clients
        #[arg(long)]
        list_clients: bool,
    },
    /// Connect to a remote jaws server
    Connect {
        /// Server URL (e.g., "https://10.0.0.5:9643")
        url: String,

        /// Enrollment token from the server operator
        #[arg(short, long)]
        token: String,

        /// Name for this server connection (defaults to server-provided name)
        #[arg(short, long)]
        name: Option<String>,

        /// Expected SHA-256 fingerprint of the server's certificate.
        /// When provided, enrollment is aborted if the fingerprint does not match.
        /// When omitted, the fingerprint is displayed and you must confirm interactively.
        #[arg(long, value_name = "SHA256")]
        fingerprint: Option<String>,
    },
    /// Disconnect from a remote jaws server
    Disconnect {
        /// Server name to disconnect from
        name: String,
    },
    /// Preview a secret value (internal use by TUI)
    #[command(name = "__preview", hide = true)]
    Preview {
        /// Secret reference: PROVIDER://SECRET_NAME or "provider | name"
        secret_name: String,
    },
    /// Print version information
    Version,
}

/// Subcommands for configuration management.
#[derive(Subcommand, Debug)]
pub enum ConfigCommands {
    /// Initialize a new config file (interactive by default)
    Init {
        /// Path where to create the config file (default: ./jaws.kdl)
        #[arg(long)]
        path: Option<PathBuf>,

        /// Overwrite existing config file if it exists
        #[arg(long)]
        overwrite: bool,

        /// Generate minimal config without interactive prompts
        #[arg(short, long)]
        minimal: bool,
    },
    /// Get a specific configuration value
    Get {
        /// Setting key (e.g., "editor", "secrets_path", "cache_ttl")
        key: String,
    },
    /// Clear cached credentials from the OS keychain
    ClearCache,
    /// Set a configuration value
    Set {
        /// Setting key
        key: String,
        /// New value
        value: String,
    },
    /// Manage providers (lists providers if no subcommand given)
    Provider {
        #[command(subcommand)]
        command: Option<ProviderCommands>,
    },
}

/// Subcommands for provider management.
#[derive(Subcommand, Debug)]
pub enum ProviderCommands {
    /// Add a new provider (interactive discovery)
    Add {
        /// Provider kind to add (aws, onepassword, bitwarden). If omitted, shows a picker.
        #[arg(short, long)]
        kind: Option<String>,
    },
    /// Remove a provider from the config
    Remove {
        /// Provider ID to remove (e.g., "aws-dev", "op-team"). If omitted, shows a picker.
        id: Option<String>,
    },
}
