//! Provider detection and initialization from configuration.

use std::path::Path;

use aws_config::meta::region::RegionProviderChain;
use aws_config::profile::ProfileFileCredentialsProvider;
use aws_sdk_secretsmanager::{Client, config::Region};

use crate::config::{Config, ProviderConfig};
use crate::credentials::retrieve_credential;
use crate::db::SecretRepository;
use crate::debug_eprintln;
use crate::error::JawsError;

use google_cloud_secretmanager_v1::client::SecretManagerService;

use super::onepassword::OpClient;
use super::onepassword::cli::OpCliClient;
use super::onepassword::ffi::OnePasswordSdkClient;
use super::{
    AwsSecretManager, BitwardenSecretManager, GcpSecretManager, JawsSecretManager,
    OnePasswordSecretManager, Provider,
};

/// Detect and initialize all available providers.
/// The jaws provider is always available and is added first.
///
/// If a `SecretRepository` is provided, stored encrypted credentials will be
/// used as a fallback when environment variables are not set.
pub async fn detect_providers(
    config: &Config,
    repo: Option<&SecretRepository>,
) -> Result<Vec<Provider>, JawsError> {
    let mut providers: Vec<Provider> = Vec::new();
    let use_keychain = config.keychain_cache();
    let cache_ttl = config.cache_ttl();
    let secrets_path = config.secrets_path();

    // Jaws provider is ALWAYS first and always available
    let jaws = JawsSecretManager::new(config.secrets_path(), "jaws".to_string());
    providers.push(Box::new(jaws));

    // Process configured remote providers
    for provider_config in &config.providers {
        match provider_config.kind.as_str() {
            "aws" => {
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
                                    kind: "aws".to_string(),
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
                                    Ok(aws_provider) => {
                                        providers.push(Box::new(aws_provider));
                                    }
                                    Err(e) => eprintln!(
                                        "Failed to init AWS profile '{}': {}",
                                        profile_name, e
                                    ),
                                }
                            }
                        }
                        Err(e) => eprintln!("Failed to discover AWS profiles: {}", e),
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
                        Ok(aws_provider) => {
                            providers.push(Box::new(aws_provider));
                        }
                        Err(e) => eprintln!(
                            "Failed to init AWS provider '{}': {}",
                            provider_config.id, e
                        ),
                    }
                }
            }
            "onepassword" | "1password" | "op" => {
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
                        Err(_) => {}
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
                        Ok(op_provider) => {
                            providers.push(Box::new(op_provider));
                        }
                        Err(_) => {}
                    }
                }
            }
            "bitwarden" | "bws" | "bw" => {
                match init_bitwarden_provider(
                    provider_config,
                    repo,
                    use_keychain,
                    cache_ttl,
                    &secrets_path,
                )
                .await
                {
                    Ok(bw_provider) => {
                        providers.push(Box::new(bw_provider));
                    }
                    Err(e) => eprintln!(
                        "Failed to init Bitwarden provider '{}': {}",
                        provider_config.id, e
                    ),
                }
            }
            "gcp" | "gcloud" | "google" => match init_gcp_provider(provider_config).await {
                Ok(gcp_provider) => {
                    providers.push(Box::new(gcp_provider));
                }
                Err(e) => eprintln!(
                    "Failed to init GCP provider '{}': {}",
                    provider_config.id, e
                ),
            },
            _ => eprintln!(
                "Unknown provider kind: '{}'. Valid kinds: aws, onepassword, bitwarden, gcp",
                provider_config.kind
            ),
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
            Err(e) => eprintln!(
                "Failed to connect to remote server '{}': {}",
                server_conn.name, e
            ),
        }
    }

    Ok(providers)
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

/// Try to restore a credential from the database into an environment variable.
fn try_restore_credential_to_env(
    repo: Option<&SecretRepository>,
    provider_id: &str,
    credential_key: &str,
    env_var: &str,
    use_keychain: bool,
    cache_ttl: u64,
    secrets_path: &Path,
) -> bool {
    if std::env::var(env_var).is_ok() {
        return false;
    }

    let repo = match repo {
        Some(r) => r,
        None => return false,
    };

    match retrieve_credential(
        repo,
        provider_id,
        credential_key,
        use_keychain,
        cache_ttl,
        secrets_path,
    ) {
        Ok(Some(value)) => {
            unsafe {
                std::env::set_var(env_var, &value);
            }
            debug_eprintln!(
                "  Restored {} from encrypted storage for provider '{}'",
                env_var,
                provider_id
            );
            true
        }
        Ok(None) => false,
        Err(e) => {
            eprintln!(
                "  Failed to decrypt stored {} for '{}': {}",
                credential_key, provider_id, e
            );
            false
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

    try_restore_credential_to_env(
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
        if std::env::var(token_env).is_ok() {
            match OnePasswordSdkClient::from_env(token_env).await {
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
    if config.profile.is_none() {
        try_restore_credential_to_env(
            repo,
            &config.id,
            "access_key_id",
            "AWS_ACCESS_KEY_ID",
            use_keychain,
            cache_ttl,
            secrets_path,
        );
        try_restore_credential_to_env(
            repo,
            &config.id,
            "secret_access_key",
            "AWS_SECRET_ACCESS_KEY",
            use_keychain,
            cache_ttl,
            secrets_path,
        );
    }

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

    try_restore_credential_to_env(
        repo,
        &config.id,
        "token",
        token_env,
        use_keychain,
        cache_ttl,
        secrets_path,
    );

    BitwardenSecretManager::new(config.id.clone(), project_id, token_env, organization_id).await
}

async fn init_gcp_provider(config: &ProviderConfig) -> Result<GcpSecretManager, JawsError> {
    let project_id = config.project.clone().ok_or_else(|| {
        JawsError::config(format!(
            "GCP provider '{}' requires a 'project' field with the GCP project ID",
            config.id
        ))
    })?;

    // Expand ~ in GOOGLE_APPLICATION_CREDENTIALS if present.
    // The GCP SDK does not handle tilde expansion, so users who set
    // GOOGLE_APPLICATION_CREDENTIALS="~/path/to/key.json" (with quotes
    // preventing shell expansion) would get a confusing "could not create
    // default credentials" error.
    if let Ok(creds_path) = std::env::var("GOOGLE_APPLICATION_CREDENTIALS")
        && (creds_path.starts_with("~/") || creds_path == "~")
    {
        let expanded = crate::config::expand_tilde(&creds_path);
        unsafe {
            std::env::set_var("GOOGLE_APPLICATION_CREDENTIALS", &expanded);
        }
    }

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
