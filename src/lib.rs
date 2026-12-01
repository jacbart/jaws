//! jaws - A CLI tool and library for managing secrets from multiple providers.
//!
//! This crate provides functionality to:
//! - Pull secrets from AWS Secrets Manager, GCP Secret Manager, 1Password, Bitwarden, and local storage
//! - Push secrets back to providers
//! - Track version history of downloaded secrets
//! - Export/import secrets as encrypted archives
//!
//! # Architecture
//!
//! All secret providers implement the [`SecretManager`] trait, which is
//! object-safe and used as `Box<dyn SecretManager>` (aliased as [`Provider`]).
//! To add a provider: implement the trait, add a [`ProviderKind`] variant, and
//! register it in `detect_providers`. Describe provider-specific behaviour
//! through the trait's defaulted capability methods (`is_local`,
//! `needs_remote_refresh`, `supports_rollback`, `supports_remote_history`)
//! rather than by comparing `kind()` against a string at the call site.
//!
//! # Example
//!
//! ```no_run
//! use jaws::{Config, detect_providers};
//!
//! #[tokio::main]
//! async fn main() -> Result<(), Box<dyn std::error::Error>> {
//!     let config = Config::load()?;
//!     let detected = detect_providers(&config, None).await?;
//!
//!     // Any provider named in the config that failed to initialize is
//!     // reported here rather than silently missing from the list.
//!     for failure in &detected.failures {
//!         eprintln!("provider {} failed: {}", failure.provider_id, failure.error);
//!     }
//!
//!     for provider in &detected.providers {
//!         println!("Provider: {} ({})", provider.id(), provider.kind());
//!     }
//!     
//!     Ok(())
//! }
//! ```

pub mod archive;
pub mod cli;
pub mod client;
pub mod commands;
pub mod config;
pub mod credentials;
pub mod db;
pub mod error;
pub mod keychain;
pub mod secrets;
pub mod server;
pub mod utils;

// Re-export commonly used types at the crate root
pub use config::{Config, ProviderKind};
pub use db::{DbProvider, SecretRepository, init_db};
pub use error::JawsError;
pub use secrets::{DetectedProviders, Provider, SecretManager, SecretRef, detect_providers};
