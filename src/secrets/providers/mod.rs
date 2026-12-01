//! Provider implementations and detection.
//!
//! Organized into:
//! - Provider implementations: `aws`, `bitwarden`, `gcp`, `jaws`, `onepassword`
//! - `detect`: Provider detection and initialization from config
//! - `select`: TUI-based secret selection across providers

mod aws;
mod bitwarden;
mod detect;
mod gcp;
mod jaws;
pub mod onepassword;
mod select;

pub use aws::AwsSecretManager;
pub use bitwarden::BitwardenSecretManager;
pub use detect::{DetectedProviders, ProviderInitError, detect_providers};
pub use gcp::GcpSecretManager;
pub use jaws::{JawsSecretManager, LOCAL_PROVIDER_ID, is_local_provider_id};
pub use onepassword::OnePasswordSecretManager;
pub use select::select_from_all_providers;

use crate::secrets::manager::SecretManager;

/// A provider is a boxed trait object implementing SecretManager.
///
/// This allows all providers to be stored in a single `Vec<Provider>` and
/// dispatched dynamically without a large match/enum delegation layer.
pub type Provider = Box<dyn SecretManager>;
