//! jaws CLI - A tool for managing secrets from multiple providers.

use clap::Parser;

use jaws::DbProvider;
use jaws::cli::{Cli, Commands, ConfigCommands, ProviderCommands};
use jaws::commands::{RollbackArgs, ServeArgs};
use jaws::commands::{
    handle_add_provider, handle_clean, handle_clear_cache, handle_connect, handle_create,
    handle_default_command, handle_delete, handle_disconnect, handle_export, handle_import,
    handle_interactive_generate, handle_list, handle_log, handle_preview, handle_pull,
    handle_pull_inject, handle_push, handle_remove_provider, handle_rollback, handle_save,
    handle_serve, handle_status, handle_sync,
};

use jaws::config::Config;
use jaws::db::{SecretRepository, init_db};
use jaws::secrets::detect_providers;

/// Entry point.
///
/// Deliberately *not* `#[tokio::main]`. Two things must happen strictly
/// single-threaded, before any async runtime exists:
///
/// 1. **Environment mutation.** `std::env::set_var` is `unsafe` in edition
///    2024 because it races with concurrent `getenv`, including from C library
///    code inside the cloud SDKs. Doing it here, before a single worker thread
///    has been spawned, is the only way to do it soundly.
/// 2. **Error reporting.** Returning `Result` from `main` makes Rust print the
///    error with `Debug`, so a `JawsError` showed up as `Error: Other("...")`
///    instead of its message.
fn main() {
    let cli = Cli::parse();

    // SAFETY: single-threaded. No runtime has been built and no thread has
    // been spawned, so nothing can be reading the environment concurrently.
    unsafe {
        apply_env_overrides(&cli);
    }

    let runtime = match tokio::runtime::Runtime::new() {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("Error: failed to start async runtime: {}", e);
            std::process::exit(1);
        }
    };

    if let Err(e) = runtime.block_on(run(cli)) {
        eprintln!("Error: {}", e);
        std::process::exit(1);
    }
}

/// Apply every process-environment override jaws needs, in one place.
///
/// # Safety
///
/// Must be called before any other thread exists.
unsafe fn apply_env_overrides(cli: &Cli) {
    unsafe {
        if cli.config.debug {
            std::env::set_var("JAWS_DEBUG", "1");
        }

        // Propagate a custom config path to child processes (e.g. the ff preview).
        if let Some(ref config_path) = cli.config.config_path {
            std::env::set_var("JAWS_CONFIG_PATH", config_path);
        }

        // The GCP SDK does not expand `~`, so a user who sets
        // GOOGLE_APPLICATION_CREDENTIALS="~/key.json" (quotes preventing shell
        // expansion) would otherwise get a confusing "could not create default
        // credentials" error. Normalizing it here keeps the fix out of the
        // provider, which runs on the multi-threaded runtime.
        if let Ok(creds_path) = std::env::var("GOOGLE_APPLICATION_CREDENTIALS")
            && (creds_path.starts_with("~/") || creds_path == "~")
        {
            let expanded = jaws::config::expand_tilde_pub(&creds_path);
            std::env::set_var("GOOGLE_APPLICATION_CREDENTIALS", &expanded);
        }
    }
}

async fn run(cli: Cli) -> Result<(), Box<dyn std::error::Error>> {
    // Initialize default crypto provider for rustls (required by bitwarden sdk)
    let _ = rustls::crypto::ring::default_provider().install_default();

    // Load config from file (use CLI-specified path if provided)
    let config = Config::load_from(cli.config.config_path.as_deref())?;

    // Handle Version command separately as it doesn't require providers or database
    if let Some(Commands::Version) = &cli.command {
        println!("v{}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }

    // Handle Config command separately as it doesn't require providers or database
    if let Some(Commands::Config { command }) = &cli.command {
        match command {
            // No subcommand: show current configuration
            None => {
                // Show config file path
                if let Some(path) = Config::find_existing_config() {
                    println!("Config file: {}", path.display());
                } else {
                    println!("Config file: (using defaults, no config file found)");
                }
                println!();
                println!("Settings:");
                println!("  editor: {}", config.editor());
                println!("  secrets_path: {}", config.secrets_path().display());
                println!("  cache_ttl: {}s", config.cache_ttl());
                println!("  keychain_cache: {}", config.keychain_cache());
                if let Some(max_v) = config.max_versions() {
                    println!("  max_versions: {}", max_v);
                }
                if let Some(default_provider) = config.default_provider() {
                    println!("  default_provider: {}", default_provider);
                }
                println!();
                if config.providers.is_empty() {
                    println!("Providers: (none configured)");
                    println!();
                    println!("Run 'jaws config init' to set up providers.");
                } else {
                    println!("Providers:");
                    for p in &config.providers {
                        println!("  {} ({})", p.id, p.kind);
                        if let Some(profile) = &p.profile {
                            println!("    profile: {}", profile);
                        }
                        if let Some(region) = &p.region {
                            println!("    region: {}", region);
                        }
                        if let Some(vault) = &p.vault {
                            println!("    vault: {}", vault);
                        }
                        if let Some(token_env) = &p.token_env {
                            println!("    token_env: {}", token_env);
                        }
                        if let Some(project) = &p.project {
                            println!("    project: {}", project);
                        }
                    }
                }
                return Ok(());
            }
            Some(ConfigCommands::Init {
                path,
                overwrite,
                minimal,
            }) => {
                if *minimal {
                    // Non-interactive: generate minimal config
                    let config_path = Config::generate_config_file(path.clone(), *overwrite)?;
                    println!("Config file generated at: {}", config_path.display());
                } else {
                    // Interactive (default)
                    return handle_interactive_generate(path.clone(), *overwrite).await;
                }
                return Ok(());
            }
            Some(ConfigCommands::Get { key }) => {
                match config.get_default(key) {
                    Ok(value) => println!("{}", value),
                    Err(e) => return Err(e.into()),
                }
                return Ok(());
            }
            Some(ConfigCommands::Set { key, value }) => {
                let config_path = match Config::find_existing_config() {
                    Some(path) => path,
                    None => {
                        return Err("Config file not found. Run 'jaws config init' first.".into());
                    }
                };
                let mut config = config;
                match config.set_default(key, value) {
                    Ok(()) => {
                        config.save(&config_path)?;
                        println!("Updated {} = {} in {}", key, value, config_path.display());
                    }
                    Err(e) => return Err(e.into()),
                }
                return Ok(());
            }
            Some(ConfigCommands::ClearCache) => {
                return handle_clear_cache(&config);
            }
            Some(ConfigCommands::Provider { command }) => {
                match command {
                    None => {
                        // Bare `jaws config provider` — list configured providers
                        if config.providers.is_empty() {
                            println!("No providers configured.");
                            println!();
                            println!("Run 'jaws config provider add' to add one.");
                        } else {
                            println!("Configured providers:\n");
                            for p in &config.providers {
                                println!("  {} ({})", p.id, p.kind);
                                if let Some(profile) = &p.profile {
                                    println!("    profile: {}", profile);
                                }
                                if let Some(region) = &p.region {
                                    println!("    region: {}", region);
                                }
                                if let Some(vault) = &p.vault {
                                    println!("    vault: {}", vault);
                                }
                                if let Some(organization) = &p.organization {
                                    println!("    organization: {}", organization);
                                }
                                if let Some(token_env) = &p.token_env {
                                    println!("    token_env: {}", token_env);
                                }
                                if let Some(project) = &p.project {
                                    println!("    project: {}", project);
                                }
                            }
                        }
                        return Ok(());
                    }
                    Some(ProviderCommands::Add { kind }) => {
                        return handle_add_provider(kind.clone()).await;
                    }
                    Some(ProviderCommands::Remove { id }) => {
                        return handle_remove_provider(&config, id.clone()).await;
                    }
                }
            }
        }
    }

    // Handle Connect command separately (doesn't require providers or database)
    if let Some(Commands::Connect {
        url,
        token,
        name,
        fingerprint,
    }) = &cli.command
    {
        return handle_connect(&config, url, token, name.clone(), fingerprint.clone()).await;
    }

    // Handle Export command separately (doesn't require providers)
    if let Some(Commands::Export {
        ssh_key,
        output,
        delete,
    }) = &cli.command
    {
        return handle_export(&config, ssh_key.clone(), output.clone(), *delete);
    }

    // Handle Import command separately (doesn't require providers)
    if let Some(Commands::Import {
        archive,
        ssh_key,
        delete,
    }) = &cli.command
    {
        return handle_import(&config, archive, ssh_key.clone(), *delete);
    }

    // Handle Disconnect command (doesn't require providers or database)
    if let Some(Commands::Disconnect { name }) = &cli.command {
        return handle_disconnect(&config, name).await;
    }

    // Ensure secrets directory exists
    jaws::utils::create_dir_restricted(&config.secrets_path())?;

    // Initialize database
    let conn = init_db(&config.db_path())?;
    let repo = SecretRepository::new(conn);

    // One-shot relocation of any legacy `{name}_{hash}_{version}` files into
    // the v6 `secrets/` + `.versions/` layout. Idempotent — does nothing on
    // already-migrated installs.
    //
    // Not `let _ =`: if this fails, the database describes the new layout while
    // the files are still at their old paths, so every command reports an empty
    // or broken list instead of an error. Failing here is the only way the user
    // learns the difference between "no secrets" and "could not find them".
    jaws::secrets::migration::migrate_legacy_layout(&config.secrets_path(), &repo)?;

    // Handle no command - default behavior (edit downloaded secrets)
    if cli.command.is_none() {
        return handle_default_command(&config, &repo).await;
    }

    // Handle Serve command separately — it manages provider detection internally
    // so that sub-modes (--generate-token, --list-clients, --revoke) don't need
    // to wait for provider initialization, and the full server start can control
    // when providers are loaded.
    if let Some(Commands::Serve {
        bind,
        name,
        generate_token,
        ca_cert,
        ca_key,
        server_cert,
        server_key,
        revoke,
        list_clients,
    }) = cli.command
    {
        return handle_serve(
            &config,
            &repo,
            ServeArgs {
                bind,
                name,
                generate_token,
                ca_cert,
                ca_key,
                server_cert,
                server_key,
                revoke,
                list_clients,
            },
        )
        .await;
    }

    // Detect and initialize all available providers (jaws is always available)
    // Pass the repository so stored credentials can be used as fallback
    let detected = detect_providers(&config, Some(&repo)).await?;
    let providers = if cli.config.ignore_provider_errors {
        detected.into_providers_lossy()
    } else {
        detected.into_providers_strict()?
    };

    // Ensure providers are registered in the database
    for provider in &providers {
        repo.upsert_provider(&DbProvider {
            id: provider.id().to_string(),
            kind: provider.kind().to_string(),
            last_sync_at: None,
            config_json: None,
        })?;
    }

    match cli.command.unwrap() {
        Commands::Config { .. } => unreachable!(),

        Commands::Pull {
            secret_name,
            edit,
            print,
            inject,
            output,
        } => {
            // Validate mutually exclusive options
            if inject.is_some() && print {
                return Err("--inject and --print are mutually exclusive".into());
            }
            if inject.is_some() && edit {
                return Err("--inject and --edit are mutually exclusive".into());
            }
            if output.is_some() && inject.is_none() {
                return Err("--output can only be used with --inject".into());
            }

            // Handle inject mode
            if let Some(template_path) = inject {
                handle_pull_inject(
                    &config,
                    &repo,
                    &providers,
                    &template_path,
                    output.as_deref(),
                )
                .await?;
            } else {
                handle_pull(&config, &repo, &providers, secret_name, edit, print).await?;
            }
        }

        Commands::List { provider, local } => {
            handle_list(&config, &repo, provider, local)?;
        }

        Commands::Push { secret_name, edit } => {
            handle_push(&config, &repo, &providers, secret_name, edit).await?;
        }

        Commands::Save { secret_name } => {
            handle_save(&config, &repo, secret_name)?;
        }

        Commands::Status => {
            handle_status(&config, &repo)?;
        }

        Commands::Delete {
            secret_name,
            scope,
            force,
        } => {
            handle_delete(&config, &repo, &providers, secret_name, scope, force).await?;
        }

        Commands::Sync { quiet } => {
            handle_sync(&config, &repo, &providers, quiet).await?;
        }

        Commands::Rollback {
            secret_name,
            version,
            edit,
            remote,
            version_id,
        } => {
            handle_rollback(
                &config,
                &repo,
                &providers,
                RollbackArgs {
                    secret_name,
                    version,
                    edit,
                    remote,
                    version_id,
                },
            )
            .await?;
        }

        Commands::Serve { .. } => unreachable!(),
        Commands::Connect { .. } => unreachable!(),
        Commands::Disconnect { .. } => unreachable!(),
        Commands::Export { .. } => unreachable!(),
        Commands::Import { .. } => unreachable!(),
        Commands::Version => unreachable!(),

        Commands::Create {
            name,
            description,
            file,
        } => {
            handle_create(&config, &repo, &providers, name, description, file).await?;
        }

        Commands::Log {
            secret_name,
            limit,
            provider,
            verbose,
        } => {
            handle_log(&config, &repo, secret_name, limit, provider, verbose)?;
        }

        Commands::Clean {
            force,
            dry_run,
            keep_local,
        } => {
            handle_clean(&config, &repo, force, dry_run, keep_local)?;
        }

        Commands::Preview { secret_name } => {
            handle_preview(&config, &repo, &providers, &secret_name).await?;
        }
    }

    Ok(())
}
