//! TUI-based secret selection across all providers.

use futures::StreamExt;

use crate::error::JawsError;

use super::Provider;

/// Select secrets from all providers using a unified TUI.
///
/// Returns a list of (provider_id, secret_reference) pairs.
pub async fn select_from_all_providers(
    providers: &[Provider],
) -> Result<Vec<(String, String)>, JawsError> {
    use ff::{TuiConfig, create_items_channel, run_tui_with_config};
    use std::collections::HashMap;
    use std::sync::Arc;
    use tokio::sync::Mutex;

    let (tx, rx) = create_items_channel();

    // Map the string shown in the TUI back to the reference the provider's API
    // needs. For most providers these are identical; for 1Password the display
    // path differs from the `op://...` reference. This used to be populated
    // only when `provider.kind() == "onepassword"`, which meant a *remote*
    // 1Password provider (kind `remote:onepassword`) fell through and returned
    // the raw delimited blob as the reference.
    let display_to_api_ref: Arc<Mutex<HashMap<String, String>>> =
        Arc::new(Mutex::new(HashMap::new()));

    // Spawn tasks to fetch secrets from each provider
    for provider in providers {
        let tx_clone = tx.clone();
        let provider_id = provider.id().to_string();
        let mut stream = provider.list_secrets_stream();
        let map_clone = Arc::clone(&display_to_api_ref);

        tokio::spawn(async move {
            while let Some(result) = stream.next().await {
                if let Ok(secret_ref) = result {
                    let item = format!("{} | {}", provider_id, secret_ref.display_path);
                    map_clone
                        .lock()
                        .await
                        .insert(item.clone(), secret_ref.api_ref);

                    if tx_clone.send(item).await.is_err() {
                        break;
                    }
                }
            }
        });
    }

    drop(tx);

    let mut tui_config = TuiConfig::fullscreen();
    tui_config.show_help_text = false;
    tui_config
        .preview_rules
        .push(crate::commands::preview::preview_rule());

    let selected_items = run_tui_with_config(rx, true, tui_config)
        .await
        .map_err(|e| JawsError::Other(e.to_string()))?;

    let map = display_to_api_ref.lock().await;
    let mut result = Vec::new();
    for (_, item) in selected_items {
        if let Some((prov_id, secret_display)) = item.split_once(" | ") {
            // The map is authoritative; the display half is only a fallback for
            // an item the TUI returned that we never recorded.
            let api_ref = map
                .get(&item)
                .cloned()
                .unwrap_or_else(|| secret_display.to_string());
            result.push((prov_id.to_string(), api_ref));
        }
    }

    Ok(result)
}
