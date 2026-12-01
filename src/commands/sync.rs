//! Sync command handlers - synchronizing secret listings from providers.

use chrono::Duration;
use chrono::Utc;
use futures::StreamExt;
use indicatif::{ProgressBar, ProgressStyle};

use crate::config::Config;
use crate::db::{SecretInput, SecretRepository};
use crate::error::JawsError;
use crate::secrets::{Provider, SecretRef, hash_api_ref};

/// Handle the sync command
pub async fn handle_sync(
    _config: &Config,
    repo: &SecretRepository,
    providers: &[Provider],
    quiet: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    if !quiet {
        println!("Syncing remote secret listings...");
    }

    for provider in providers {
        // Skip the local jaws provider — its secrets are already managed
        // directly in the database and don't need remote discovery.
        if provider.kind() == "jaws" {
            let count = repo
                .list_secrets_by_provider(provider.id())
                .map(|s| s.len())
                .unwrap_or(0);
            if !quiet {
                println!(
                    "  {} [{}]: {} secrets (local)",
                    provider.id(),
                    provider.kind(),
                    count
                );
            }
            continue;
        }

        match sync_provider(repo, provider, quiet).await {
            Ok(count) => {
                if !quiet {
                    println!(
                        "  {} [{}]: {} secrets",
                        provider.id(),
                        provider.kind(),
                        count
                    );
                }
            }
            Err(e) => {
                eprintln!("  {} [{}]: Error - {}", provider.id(), provider.kind(), e);
            }
        }
    }

    if !quiet {
        println!("Sync complete.");
    }
    Ok(())
}

/// Check if the cache for a provider should be refreshed
pub fn should_refresh_cache(
    repo: &SecretRepository,
    provider_id: &str,
    cache_ttl: u64,
) -> Result<bool, Box<dyn std::error::Error>> {
    let provider = repo.get_provider(provider_id)?;

    let should_refresh = provider
        .and_then(|p| p.last_sync_at)
        .map(|last_sync| {
            let ttl = Duration::seconds(cache_ttl as i64);
            last_sync + ttl < Utc::now()
        })
        .unwrap_or(true);

    Ok(should_refresh)
}

/// Sync a provider's secrets to the database
pub async fn sync_provider(
    repo: &SecretRepository,
    provider: &Provider,
    quiet: bool,
) -> Result<usize, Box<dyn std::error::Error>> {
    let pb = if !quiet {
        let pb = ProgressBar::new_spinner();
        pb.set_style(
            ProgressStyle::default_spinner()
                .template("{spinner:.green} {msg}")
                .unwrap(),
        );
        pb.enable_steady_tick(std::time::Duration::from_millis(100));
        pb.set_message(format!("Syncing {}...", provider.id()));
        pb.tick();
        pb
    } else {
        ProgressBar::hidden()
    };

    let mut stream = provider.list_secrets_stream();
    let mut count = 0;
    let start_time = std::time::Instant::now();

    while let Some(result) = stream.next().await {
        match result {
            Ok(secret_ref) => {
                // For 1Password, parse the combined format "display_path|||api_ref"
                // For AWS, the secret name is both the API ref and display name
                let (api_ref, display_name) = if provider.kind() == "onepassword" {
                    let parsed = SecretRef::parse(&secret_ref);
                    (parsed.api_ref, parsed.display_path)
                } else {
                    (secret_ref.clone(), secret_ref.clone())
                };
                let hash = hash_api_ref(&api_ref);

                let input = SecretInput {
                    provider_id: provider.id().to_string(),
                    api_ref,
                    display_name,
                    hash,
                    description: None,
                    remote_updated_at: None,
                };

                repo.upsert_secret(&input)?;
                count += 1;

                if !quiet {
                    let elapsed = start_time.elapsed().as_secs();
                    pb.set_message(format!("Syncing {}... ({}s)", provider.id(), elapsed));
                    pb.tick();
                }
            }
            Err(e) => {
                let msg = e.to_string();
                eprintln!(
                    "  {} [{}]: Warning - {}",
                    provider.id(),
                    provider.kind(),
                    msg
                );
                if JawsError::is_auth_error(&msg) {
                    break;
                }
            }
        }
    }

    pb.finish();
    repo.update_provider_sync_time(provider.id())?;

    Ok(count)
}
