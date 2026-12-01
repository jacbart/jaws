//! Provider detection and initialization from configuration.

use super::jaws::LOCAL_PROVIDER_ID;
use std::path::Path;

use aws_config::meta::region::RegionProviderChain;
use aws_config::profile::ProfileFileCredentialsProvider;
use aws_sdk_secretsmanager::config::Credentials;
use aws_sdk_secretsmanager::{Client, config::Region};

use crate::config::{Config, ProviderConfig, ProviderKind};
use crate::credentials::retrieve_credential;
use crate::db::SecretRepository;
use crate::debug_eprintln;
use crate::error::JawsError;
use age::secrecy::{ExposeSecret, SecretString};

use google_cloud_secretmanager_v1::client::SecretManagerService;

use super::onepassword::OpClient;
use super::onepassword::cli::OpCliClient;
use super::onepassword::ffi::OnePasswordSdkClient;
use super::{
    AwsSecretManager, BitwardenSecretManager, GcpSecretManager, JawsSecretManager,
    OnePasswordSecretManager, Provider,
};

/// A provider named in the config that could not be initialized.
#[derive(Debug)]
pub struct ProviderInitError {
    /// The `id` from the config node, so the user knows which entry to fix.
    pub provider_id: String,
    pub error: JawsError,
}

/// The outcome of [`detect_providers`]: what came up, and what did not.
///
/// Failures are returned rather than printed because the right reaction
/// depends on the command. A read-only listing can carry on with a warning;
/// `push` must not silently skip a provider the user configured.
#[derive(Default)]
pub struct DetectedProviders {
    pub providers: Vec<Provider>,
    pub failures: Vec<ProviderInitError>,
}

impl DetectedProviders {
    /// Print each failure to stderr. Returns true if there were any.
    pub fn report_failures(&self) -> bool {
        for f in &self.failures {
            eprintln!(
                "Failed to initialize provider '{}': {}",
                f.provider_id, f.error
            );
        }
        !self.failures.is_empty()
    }

    /// Print failures and turn them into an error.
    ///
    /// Use this for anything that writes (`push`, `create`, `delete`): acting
    /// on a partial provider list risks reporting success for work that was
    /// never done.
    pub fn into_providers_strict(self) -> Result<Vec<Provider>, JawsError> {
        if self.failures.is_empty() {
            return Ok(self.providers);
        }
        self.report_failures();
        let ids: Vec<&str> = self
            .failures
            .iter()
            .map(|f| f.provider_id.as_str())
            .collect();
        Err(JawsError::Other(format!(
            "{} configured provider(s) failed to initialize: {}. \
             Fix the configuration, or re-run with --ignore-provider-errors to continue without them.",
            self.failures.len(),
            ids.join(", ")
        )))
    }

    /// Print failures as warnings and continue with whatever did initialize.
    pub fn into_providers_lossy(self) -> Vec<Provider> {
        self.report_failures();
        self.providers
    }
}

/// Detect and initialize all available providers.
/// The jaws provider is always available and is added first.
///
/// If a `SecretRepository` is provided, stored encrypted credentials will be
/// used as a fallback when environment variables are not set.
///
/// Returns both the providers that initialized and the failures, so the caller
/// decides whether a missing provider is fatal. See [`DetectedProviders`].
pub async fn detect_providers(
    config: &Config,
    repo: Option<&SecretRepository>,
) -> Result<DetectedProviders, JawsError> {
    let mut providers: Vec<Provider> = Vec::new();
    let mut failures: Vec<ProviderInitError> = Vec::new();
    let use_keychain = config.keychain_cache();
    let cache_ttl = config.cache_ttl();
    let secrets_path = config.secrets_path();

    // Jaws provider is ALWAYS first and always available
    let jaws = JawsSecretManager::new(config.secrets_path(), LOCAL_PROVIDER_ID.to_string());
    providers.push(Box::new(jaws));

    // Process configured remote providers. Failures are collected rather than
    // printed-and-forgotten: a configured provider that silently disappears
    // makes `jaws pull` show an incomplete list, which reads as "that secret
    // does not exist". Auto-discovery (profile = "all", vault = "all") is the
    // one place a soft skip is right, because absence there is expected.
    for provider_config in &config.providers {
        let kind = match provider_config.kind.parse::<ProviderKind>() {
            Ok(kind) => kind,
            Err(e) => {
                failures.push(ProviderInitError {
                    provider_id: provider_config.id.clone(),
                    error: e,
                });
                continue;
            }
        };

        match kind {
            ProviderKind::Local => {
                // Always registered above; naming it explicitly is a no-op
                // rather than an error.
                debug_eprintln!(
                    "  Provider '{}' names the built-in local store; already registered",
                    provider_config.id
                );
            }
            ProviderKind::Aws => {
                if provider_config.profile.as_deref() == Some("all") {
                    match Config::discover_aws_profiles() {
                        Ok(profiles) => {
                            if profiles.is_empty() {
                                debug_eprintln!("No AWS profiles found in ~/.aws/credentials");
                            }
                            for profile_name in profiles {
                                let region = Config::get_aws_profile_region(&profile_name);

                                let expanded_config = ProviderConfig {
                                    id: format!("aws-{}", profile_name),
                                    kind: ProviderKind::Aws.canonical().to_string(),
                                    profile: Some(profile_name.clone()),
                                    region,
                                    vault: None,
                                    organization: None,
                                    token_env: None,
                                    project: None,
                                    force_cli: None,
                                };

                                match init_aws_provider(
                                    &expanded_config,
                                    repo,
                                    use_keychain,
                                    cache_ttl,
                                    &secrets_path,
                                )
                                .await
                                {
                                    Ok(aws_provider) => providers.push(Box::new(aws_provider)),
                                    // Discovered, not configured: warn only.
                                    Err(e) => eprintln!(
                                        "Warning: skipping discovered AWS profile '{}': {}",
                                        profile_name, e
                                    ),
                                }
                            }
                        }
                        Err(e) => eprintln!("Warning: failed to discover AWS profiles: {}", e),
                    }
                } else {
                    match init_aws_provider(
                        provider_config,
                        repo,
                        use_keychain,
                        cache_ttl,
                        &secrets_path,
                    )
                    .await
                    {
                        Ok(aws_provider) => providers.push(Box::new(aws_provider)),
                        Err(error) => failures.push(ProviderInitError {
                            provider_id: provider_config.id.clone(),
                            error,
                        }),
                    }
                }
            }
            ProviderKind::OnePassword => {
                if provider_config.vault.as_deref() == Some("all") {
                    match init_onepassword_all_vaults(
                        provider_config,
                        repo,
                        use_keychain,
                        cache_ttl,
                        &secrets_path,
                    )
                    .await
                    {
                        Ok(vault_providers) => {
                            for op_provider in vault_providers {
                                providers.push(Box::new(op_provider));
                            }
                        }
                        // Was `Err(_) => {}`: a completely silent failure.
                        Err(error) => failures.push(ProviderInitError {
                            provider_id: provider_config.id.clone(),
                            error,
                        }),
                    }
                } else {
                    match init_onepassword_provider(
                        provider_config,
                        repo,
                        use_keychain,
                        cache_ttl,
                        &secrets_path,
                    )
                    .await
                    {
                        Ok(op_provider) => providers.push(Box::new(op_provider)),
                        // Was `Err(_) => {}`: a completely silent failure.
                        Err(error) => failures.push(ProviderInitError {
                            provider_id: provider_config.id.clone(),
                            error,
                        }),
                    }
                }
            }
            ProviderKind::Bitwarden => {
                match init_bitwarden_provider(
                    provider_config,
                    repo,
                    use_keychain,
                    cache_ttl,
                    &secrets_path,
                )
                .await
                {
                    Ok(bw_provider) => providers.push(Box::new(bw_provider)),
                    Err(error) => failures.push(ProviderInitError {
                        provider_id: provider_config.id.clone(),
                        error,
                    }),
                }
            }
            ProviderKind::Gcp => match init_gcp_provider(provider_config).await {
                Ok(gcp_provider) => providers.push(Box::new(gcp_provider)),
                Err(error) => failures.push(ProviderInitError {
                    provider_id: provider_config.id.clone(),
                    error,
                }),
            },
        }
    }

    // Discover remote providers from configured server connections
    for server_conn in &config.servers {
        match init_remote_providers(server_conn).await {
            Ok(remote_providers) => {
                for rp in remote_providers {
                    providers.push(Box::new(rp));
                }
            }
            Err(error) => failures.push(ProviderInitError {
                provider_id: server_conn.name.clone(),
                error,
            }),
        }
    }

    Ok(DetectedProviders {
        providers,
        failures,
    })
}

/// Initialize remote providers from a server connection.
async fn init_remote_providers(
    server_conn: &crate::config::ServerConnection,
) -> Result<Vec<crate::client::RemoteProvider>, JawsError> {
    use crate::client;
    use crate::config::expand_tilde;

    let ca_cert_path = server_conn.ca_cert.as_deref().ok_or_else(|| {
        JawsError::config(format!("Server '{}' missing ca-cert", server_conn.name))
    })?;
    let client_cert_path = server_conn.client_cert.as_deref().ok_or_else(|| {
        JawsError::config(format!("Server '{}' missing client-cert", server_conn.name))
    })?;
    let client_key_path = server_conn.client_key.as_deref().ok_or_else(|| {
        JawsError::config(format!("Server '{}' missing client-key", server_conn.name))
    })?;

    let ca_path: std::path::PathBuf = expand_tilde(ca_cert_path);
    let cert_path: std::path::PathBuf = expand_tilde(client_cert_path);
    let key_path: std::path::PathBuf = expand_tilde(client_key_path);

    let channel =
        client::connection::connect(&server_conn.url, &ca_path, &cert_path, &key_path).await?;

    client::discover_remote_providers(&server_conn.name, channel).await
}

/// Resolve a provider credential, without routing it through the environment.
///
/// Order of preference: the named environment variable (so a token the user
/// exported by hand still works), then the encrypted credential store.
///
/// # Why this does not use `set_var`
///
/// This function used to decrypt the credential and then
/// `unsafe { std::env::set_var(env_var, &value) }` so the provider could read
/// it back with `env::var`. That was wrong twice over:
///
/// * **It leaked.** The process environment is readable via
///   `/proc/<pid>/environ` by anything running as the same user, and it is
///   inherited by every child process — `$EDITOR`, the `ff` picker, the `op`
///   CLI — none of which have any business seeing a provider token.
/// * **It was unsound.** `std::env::set_var` is `unsafe` in edition 2024
///   because it races with concurrent `getenv`, including from C library code.
///   This runs inside `detect_providers`, under the multi-threaded `tokio`
///   runtime, and provider initialization is concurrent.
///
/// Credentials are now handed directly to the provider constructor instead.
fn resolve_credential(
    repo: Option<&SecretRepository>,
    provider_id: &str,
    credential_key: &str,
    env_var: &str,
    use_keychain: bool,
    cache_ttl: u64,
    secrets_path: &Path,
) -> Option<SecretString> {
    // An explicitly exported variable wins: that is the documented way to
    // supply a token without storing one.
    if let Ok(value) = std::env::var(env_var) {
        let trimmed = value.trim();
        if !trimmed.is_empty() {
            return Some(SecretString::from(trimmed.to_string()));
        }
    }

    let repo = repo?;

    match retrieve_credential(
        repo,
        provider_id,
        credential_key,
        use_keychain,
        cache_ttl,
        secrets_path,
    ) {
        Ok(Some(value)) => {
            debug_eprintln!(
                "  Resolved {} from encrypted storage for provider '{}'",
                credential_key,
                provider_id
            );
            let trimmed = value.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(SecretString::from(trimmed.to_string()))
            }
        }
        Ok(None) => None,
        Err(e) => {
            eprintln!(
                "  Failed to decrypt stored {} for '{}': {}",
                credential_key, provider_id, e
            );
            None
        }
    }
}

async fn create_op_client(
    config: &ProviderConfig,
    repo: Option<&SecretRepository>,
    use_keychain: bool,
    cache_ttl: u64,
    secrets_path: &Path,
) -> Option<Box<dyn OpClient>> {
    let token_env = config
        .token_env
        .as_deref()
        .unwrap_or("OP_SERVICE_ACCOUNT_TOKEN");

    let force_cli = config.force_cli.unwrap_or(false);

    let token = resolve_credential(
        repo,
        &config.id,
        "token",
        token_env,
        use_keychain,
        cache_ttl,
        secrets_path,
    );

    // Try SDK first unless force_cli is set
    if !force_cli {
        if let Some(token) = &token {
            match OnePasswordSdkClient::from_token(token.expose_secret()).await {
                Ok(client) => {
                    debug_eprintln!("  Using 1Password SDK backend (service account token)");
                    return Some(Box::new(client));
                }
                Err(e) => {
                    debug_eprintln!("  1Password SDK initialization failed: {}", e);
                }
            }
        }
    } else {
        debug_eprintln!("  force_cli enabled, skipping SDK backend");
    }

    // Fall back to CLI
    if OpCliClient::is_available().await {
        debug_eprintln!("  Using 1Password CLI backend (biometric auth via desktop app)");
        return Some(Box::new(OpCliClient::new()));
    }

    None
}

async fn init_onepassword_all_vaults(
    config: &ProviderConfig,
    repo: Option<&SecretRepository>,
    use_keychain: bool,
    cache_ttl: u64,
    secrets_path: &Path,
) -> Result<Vec<OnePasswordSecretManager>, JawsError> {
    let client = create_op_client(config, repo, use_keychain, cache_ttl, secrets_path)
        .await
        .ok_or_else(|| JawsError::provider(
            "onepassword",
            "No 1Password authentication available. Set OP_SERVICE_ACCOUNT_TOKEN or enable 1Password CLI integration with the desktop app.",
        ))?;

    let temp_manager = OnePasswordSecretManager::new(config.id.clone(), None, client).await?;
    let vaults = temp_manager.list_vaults()?;

    if vaults.is_empty() {
        return Err(JawsError::provider(
            "onepassword",
            "No 1Password vaults accessible with the current credentials",
        ));
    }

    let mut providers = Vec::new();
    for vault in vaults {
        let vault_id = vault.id.clone();
        let provider_id = format!("op-{}", vault.title.to_lowercase().replace(' ', "-"));

        let vault_client = create_op_client(config, repo, use_keychain, cache_ttl, secrets_path)
            .await
            .ok_or_else(|| {
                JawsError::provider("onepassword", "No 1Password authentication available")
            })?;

        match OnePasswordSecretManager::new(provider_id, Some(vault_id), vault_client).await {
            Ok(manager) => {
                providers.push(manager);
            }
            Err(e) => eprintln!("Failed to init 1Password vault '{}': {}", vault.title, e),
        }
    }

    Ok(providers)
}

async fn init_aws_provider(
    config: &ProviderConfig,
    repo: Option<&SecretRepository>,
    use_keychain: bool,
    cache_ttl: u64,
    secrets_path: &Path,
) -> Result<AwsSecretManager, JawsError> {
    // Stored AWS keys are handed to the SDK as an explicit credentials
    // provider. Previously they were written into AWS_ACCESS_KEY_ID /
    // AWS_SECRET_ACCESS_KEY with `unsafe set_var` so that
    // `aws_config::from_env()` would pick them up -- which published the
    // secret key to every child process.
    let stored_keys = if config.profile.is_none() {
        let access_key_id = resolve_credential(
            repo,
            &config.id,
            "access_key_id",
            "AWS_ACCESS_KEY_ID",
            use_keychain,
            cache_ttl,
            secrets_path,
        );
        let secret_access_key = resolve_credential(
            repo,
            &config.id,
            "secret_access_key",
            "AWS_SECRET_ACCESS_KEY",
            use_keychain,
            cache_ttl,
            secrets_path,
        );
        // Only useful as a pair.
        access_key_id.zip(secret_access_key)
    } else {
        None
    };

    let region_provider = config
        .region
        .clone()
        .map(Region::new)
        .map(RegionProviderChain::first_try)
        .unwrap_or_else(RegionProviderChain::default_provider)
        .or_else(Region::new("us-west-2"));

    let mut config_loader = aws_config::from_env().region(region_provider);

    if let Some(profile_name) = &config.profile {
        let credentials_provider = ProfileFileCredentialsProvider::builder()
            .profile_name(profile_name)
            .build();
        config_loader = config_loader
            .profile_name(profile_name)
            .credentials_provider(credentials_provider);
    } else if let Some((access_key_id, secret_access_key)) = &stored_keys {
        config_loader = config_loader.credentials_provider(Credentials::new(
            access_key_id.expose_secret(),
            secret_access_key.expose_secret(),
            None,
            None,
            "jaws-stored-credential",
        ));
    }

    let shared_config = config_loader.load().await;
    let client = Client::new(&shared_config);

    Ok(AwsSecretManager::new(client, config.id.clone()))
}

async fn init_onepassword_provider(
    config: &ProviderConfig,
    repo: Option<&SecretRepository>,
    use_keychain: bool,
    cache_ttl: u64,
    secrets_path: &Path,
) -> Result<OnePasswordSecretManager, JawsError> {
    let vault = config.vault.clone();

    let client = create_op_client(config, repo, use_keychain, cache_ttl, secrets_path)
        .await
        .ok_or_else(|| JawsError::provider(
            "onepassword",
            "No 1Password authentication available. Set OP_SERVICE_ACCOUNT_TOKEN or enable 1Password CLI integration with the desktop app.",
        ))?;

    OnePasswordSecretManager::new(config.id.clone(), vault, client).await
}

async fn init_bitwarden_provider(
    config: &ProviderConfig,
    repo: Option<&SecretRepository>,
    use_keychain: bool,
    cache_ttl: u64,
    secrets_path: &Path,
) -> Result<BitwardenSecretManager, JawsError> {
    let project_id = config.vault.clone();
    let token_env = config.token_env.as_deref().unwrap_or("BWS_ACCESS_TOKEN");
    let organization_id = config.organization.clone();

    let token = resolve_credential(
        repo,
        &config.id,
        "token",
        token_env,
        use_keychain,
        cache_ttl,
        secrets_path,
    )
    .ok_or_else(|| {
        JawsError::provider(
            "bitwarden",
            format!(
                "No access token available. Set {} or store one with \
                 `jaws config provider add --kind bitwarden`.",
                token_env
            ),
        )
    })?;

    BitwardenSecretManager::new(
        config.id.clone(),
        project_id,
        token.expose_secret(),
        organization_id,
    )
    .await
}

async fn init_gcp_provider(config: &ProviderConfig) -> Result<GcpSecretManager, JawsError> {
    let project_id = config.project.clone().ok_or_else(|| {
        JawsError::config(format!(
            "GCP provider '{}' requires a 'project' field with the GCP project ID",
            config.id
        ))
    })?;

    // Note: GOOGLE_APPLICATION_CREDENTIALS tilde expansion happens in
    // `main::apply_env_overrides`, before the async runtime starts. Mutating
    // the environment from here -- on the multi-threaded runtime -- was
    // unsound.

    // Build the GCP Secret Manager client using Application Default Credentials.
    // This automatically picks up:
    // - GOOGLE_APPLICATION_CREDENTIALS env var (service account key JSON)
    // - gcloud CLI credentials (gcloud auth application-default login)
    // - GCE/GKE metadata server (when running on GCP)
    let client = SecretManagerService::builder()
        .build()
        .await
        .map_err(|e| {
            let mut msg = format!("Failed to initialize GCP client: {}", e);
            if std::env::var("GOOGLE_APPLICATION_CREDENTIALS").is_err() {
                msg.push_str(
                    "\n  Hint: Set GOOGLE_APPLICATION_CREDENTIALS to a service account key JSON file,\n  \
                     or run 'gcloud auth application-default login'",
                );
            } else {
                let path = std::env::var("GOOGLE_APPLICATION_CREDENTIALS").unwrap_or_default();
                if !std::path::Path::new(&path).exists() {
                    msg.push_str(&format!(
                        "\n  Hint: GOOGLE_APPLICATION_CREDENTIALS is set to '{}' but the file does not exist",
                        path
                    ));
                }
            }
            JawsError::provider("gcp", msg)
        })?;

    Ok(GcpSecretManager::new(client, project_id, config.id.clone()))
}
