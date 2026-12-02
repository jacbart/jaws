//! Rollback command handlers - restoring secrets to previous versions (local or remote).

use crate::secrets::providers::is_local_provider_id;
use std::process::Command;

use chrono::Utc;

use crate::config::Config;
use crate::db::SecretRepository;
use crate::secrets::Provider;
use crate::secrets::storage::{load_secret_file, working_file_path, write_secret_version};
use crate::utils::parse_secret_ref;

use super::snapshot::{check_and_snapshot, is_dirty};

/// The user-supplied half of `jaws rollback`, mirroring the `Commands::Rollback`
/// clap variant. Kept together so the dispatcher below takes the config, the
/// repository, the providers and "what the user asked for" rather than eight
/// positional arguments.
pub struct RollbackArgs {
    /// Secret to roll back; `None` opens the picker.
    pub secret_name: Option<String>,
    /// Local version number to restore.
    pub version: Option<i32>,
    /// Open the restored content in the configured editor before writing it.
    pub edit: bool,
    /// Roll back on the remote provider instead of the local working copy.
    pub remote: bool,
    /// Provider-side version identifier, for `--remote`.
    pub version_id: Option<String>,
}

/// Handle the unified rollback command - can rollback locally or on remote provider
pub async fn handle_rollback(
    config: &Config,
    repo: &SecretRepository,
    providers: &[Provider],
    args: RollbackArgs,
) -> Result<(), Box<dyn std::error::Error>> {
    let RollbackArgs {
        secret_name,
        version,
        edit,
        remote,
        version_id,
    } = args;
    if remote {
        handle_remote_rollback(config, providers, secret_name, version_id).await
    } else {
        handle_local_rollback(config, repo, secret_name, version, edit).await
    }
}

/// Handle local rollback - restore a secret to a previous local version
async fn handle_local_rollback(
    config: &Config,
    repo: &SecretRepository,
    secret_name: Option<String>,
    version: Option<i32>,
    edit: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    // Get all downloaded secrets
    let downloaded = repo.list_all_downloaded_secrets()?;

    if downloaded.is_empty() {
        println!("No secrets downloaded. Use 'jaws pull' first.");
        return Ok(());
    }

    // If secret_name provided, filter; otherwise show picker
    let selected_secret = if let Some(name) = &secret_name {
        let matches: Vec<_> = if let Ok((provider, specific_name)) = parse_secret_ref(name, None) {
            downloaded
                .iter()
                .filter(|(s, _)| s.provider_id == provider && s.display_name == specific_name)
                .cloned()
                .collect()
        } else {
            downloaded
                .iter()
                .filter(|(s, _)| {
                    s.display_name.to_lowercase().contains(&name.to_lowercase())
                        || s.hash.starts_with(name)
                })
                .cloned()
                .collect()
        };

        if matches.is_empty() {
            return Err(format!("No secret found matching '{}'", name).into());
        } else if matches.len() > 1 {
            return Err(format!("Multiple secrets match '{}'. Be more specific.", name).into());
        }
        matches[0].clone()
    } else {
        // Show picker for selecting a secret
        use ff::{TuiConfig, create_items_channel, run_tui_with_config};

        let (tx, rx) = create_items_channel();

        for (secret, _download) in &downloaded {
            let display = format!("{} | {}", secret.provider_id, secret.display_name);
            if tx.send(display).await.is_err() {
                break;
            }
        }
        drop(tx);

        let mut tui_config = TuiConfig::fullscreen();
        tui_config.show_help_text = false;
        tui_config
            .preview_rules
            .push(super::preview::preview_rule());

        let selected = run_tui_with_config(rx, false, tui_config)
            .await
            .map_err(|e| e as Box<dyn std::error::Error>)?;

        if selected.is_empty() {
            return Ok(());
        }

        downloaded
            .into_iter()
            .find(|(s, _)| {
                let display = format!("{} | {}", s.provider_id, s.display_name);
                selected.iter().any(|(_, sel)| sel == &display)
            })
            .ok_or("Secret not found")?
    };

    let (secret, latest_download) = selected_secret;

    // Check for uncommitted changes and auto-snapshot before rollback
    if is_dirty(config, &secret, &latest_download) {
        match check_and_snapshot(config, repo, &secret, &latest_download) {
            Ok(result) => {
                if let Some(v) = result.new_version {
                    println!(
                        "Saved local changes: {}://{} (v{})",
                        secret.provider_id, secret.display_name, v
                    );
                }
            }
            Err(e) => {
                eprintln!(
                    "Warning: Could not save local changes for {}: {}",
                    secret.display_name, e
                );
            }
        }
    }

    // Re-fetch downloads after potential snapshot
    let all_downloads = repo.list_downloads(secret.id)?;
    let latest_download = all_downloads.first().cloned().ok_or("No downloads found")?;

    if all_downloads.len() <= 1 {
        println!(
            "Only one version exists for '{}'. Nothing to rollback to.",
            secret.display_name
        );
        return Ok(());
    }

    // Select version to restore
    let target_download = if let Some(v) = version {
        repo.get_download_by_version(secret.id, v)?
            .ok_or_else(|| format!("Version {} not found for '{}'", v, secret.display_name))?
    } else {
        // Show picker for version selection
        use chrono_humanize::HumanTime;
        use ff::{TuiConfig, create_items_channel, run_tui_with_config};

        let (tx, rx) = create_items_channel();

        // Skip the current (latest) version - we want to restore to something else
        for download in all_downloads.iter().skip(1) {
            let age = HumanTime::from(download.downloaded_at);
            let display = format!(
                "v{} - {} - {}",
                download.version,
                age,
                download
                    .file_hash
                    .as_deref()
                    .map(|h| &h[..8])
                    .unwrap_or("?")
            );
            if tx.send(display).await.is_err() {
                break;
            }
        }
        drop(tx);

        if all_downloads.len() <= 1 {
            println!("Only one version exists. Nothing to rollback to.");
            return Ok(());
        }

        let mut tui_config = TuiConfig::with_height(10.min(all_downloads.len() as u16 + 2));
        tui_config.show_help_text = false;

        let selected = run_tui_with_config(rx, false, tui_config)
            .await
            .map_err(|e| e as Box<dyn std::error::Error>)?;

        if selected.is_empty() {
            return Ok(());
        }

        // Parse version from selection "v{version} - ..."
        let (_, selected_str) = &selected[0];
        let version_str = selected_str
            .strip_prefix("v")
            .and_then(|s| s.split(" - ").next())
            .ok_or("Failed to parse version")?;
        let selected_version: i32 = version_str.parse()?;

        repo.get_download_by_version(secret.id, selected_version)?
            .ok_or("Selected version not found")?
    };

    // Read the old version's archive
    let content =
        load_secret_file(&config.secrets_path(), &target_download.filename).map_err(|_| {
            format!(
                "Version {} archive not found at: {}\nThe file may have been deleted.",
                target_download.version,
                config
                    .secrets_path()
                    .join(&target_download.filename)
                    .display()
            )
        })?;

    // Compare using DB-stored hashes rather than re-hashing the file from
    // disk. The file on disk may have been modified in-place by an editor
    // (e.g., via `pull -e`) before a snapshot was created, leaving stale
    // content that doesn't match the version it was originally saved as.
    if let (Some(current_hash), Some(target_hash)) =
        (&latest_download.file_hash, &target_download.file_hash)
        && current_hash == target_hash
    {
        println!(
            "No changes - content identical to v{}.",
            target_download.version
        );
        return Ok(());
    }

    // Content differs - create a new version with this content
    let new_version = latest_download.version + 1;
    let (new_relpath, content_hash) = write_secret_version(
        &config.secrets_path(),
        &secret.provider_id,
        &secret.display_name,
        new_version,
        &content,
    )?;

    // Local jaws has no remote; remote providers leave pushed_at=NULL so push
    // picks them up.
    let pushed_at = if is_local_provider_id(&secret.provider_id) {
        Some(Utc::now())
    } else {
        None
    };
    repo.create_download(secret.id, &new_relpath, &content_hash, pushed_at)?;

    println!(
        "Rolled back '{}' from v{} -> v{} (new current)",
        secret.display_name, target_download.version, new_version
    );

    // Log the operation
    repo.log_operation(
        "rollback_local",
        &secret.provider_id,
        &secret.display_name,
        Some(&format!(
            "{{\"from_version\": {}, \"to_version\": {}}}",
            target_download.version, new_version
        )),
    )?;

    // Open in editor if requested
    if edit {
        let file_path = working_file_path(
            &config.secrets_path(),
            &secret.provider_id,
            &secret.display_name,
        );
        Command::new(config.editor())
            .arg(file_path.to_string_lossy().to_string())
            .status()
            .map_err(|e| {
                format!(
                    "Failed to launch editor '{}': {}. Set a valid editor with 'jaws config set editor <path>'.",
                    config.editor(), e
                )
            })?;
    }

    Ok(())
}

/// Handle remote rollback - rollback on the provider
async fn handle_remote_rollback(
    config: &Config,
    providers: &[Provider],
    secret_name: Option<String>,
    version_id: Option<String>,
) -> Result<(), Box<dyn std::error::Error>> {
    let selected = if let Some(name) = secret_name {
        // Parse the secret reference to identify provider
        let (provider_id, secret) = parse_secret_ref(&name, config.default_provider().as_deref())?;

        vec![(provider_id, secret)]
    } else {
        crate::secrets::select_from_all_providers(providers).await?
    };

    for (provider_id, secret_ref) in selected {
        let provider = providers
            .iter()
            .find(|p| p.id() == provider_id)
            .ok_or_else(|| format!("Provider {} not found", provider_id))?;

        if is_local_provider_id(&provider_id) {
            println!(
                "Note: 'jaws' is a local-only provider. Use 'jaws rollback' without --remote for local rollback."
            );
            continue;
        }

        match provider.rollback(&secret_ref, version_id.as_deref()).await {
            Ok(result) => {
                if let Some(vid) = &version_id {
                    println!(
                        "{}://{} rolled back to version {} -> {}",
                        provider_id, secret_ref, vid, result
                    );
                } else {
                    println!(
                        "{}://{} rolled back to previous version -> {}",
                        provider_id, secret_ref, result
                    );
                }
            }
            Err(e) => {
                eprintln!(
                    "Error rolling back {} in {}: {}",
                    secret_ref, provider_id, e
                );
            }
        }
    }

    Ok(())
}
