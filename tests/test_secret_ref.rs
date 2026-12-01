//! Display path vs API reference must stay distinct all the way into the DB.
//!
//! Regression cover for a real bug: `list_secrets_stream` used to yield a
//! single `String` holding `"display|||api_ref"`, and three separate call
//! sites split it back apart only when `provider.kind() == "onepassword"`.
//! A provider reached through `jaws connect` reports `remote:onepassword`, so
//! none of those checks fired and the delimited blob was written to the
//! database as *both* the display name and the api_ref — leaving `get_secret`
//! to be called with a malformed reference.

mod common;

use common::MockRemote;
use jaws::db::{DbProvider, SecretRepository};
use jaws::secrets::manager::{SecretManager, SecretRef};
use jaws::secrets::providers::Provider;
use uuid::Uuid;

fn repo() -> (SecretRepository, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("tempdir");
    let conn = jaws::db::init_db(&dir.path().join("jaws.db")).expect("init_db");
    let repo = SecretRepository::new(conn);
    (repo, dir)
}

#[tokio::test]
async fn sync_keeps_display_and_api_ref_separate_for_a_remote_provider() {
    let (repo, _dir) = repo();

    // `remote:onepassword` is exactly the kind that the old kind() checks
    // failed to match.
    let mock = MockRemote::new("myserver/op-dev").with_kind("remote:onepassword");
    mock.insert_with_display(
        "op://Private/GitHub/token",
        "Private/GitHub/token",
        "ghp_example",
    );

    repo.upsert_provider(&DbProvider {
        id: mock.id().to_string(),
        kind: mock.kind().to_string(),
        last_sync_at: None,
        config_json: None,
    })
    .expect("upsert_provider");

    let provider: Provider = Box::new(mock.clone());
    jaws::commands::sync::sync_provider(&repo, &provider, true)
        .await
        .expect("sync_provider");

    let secrets = repo
        .list_secrets_by_provider(mock.id())
        .expect("list_secrets_by_provider");

    assert_eq!(secrets.len(), 1, "expected exactly one synced secret");
    let s = &secrets[0];

    assert_eq!(
        s.display_name, "Private/GitHub/token",
        "display name must be the readable path"
    );
    assert_eq!(
        s.api_ref, "op://Private/GitHub/token",
        "api_ref must be the reference the provider API needs"
    );
    assert!(
        !s.display_name.contains("|||") && !s.api_ref.contains("|||"),
        "the delimited encoding must be gone entirely"
    );
    assert_ne!(
        s.display_name, s.api_ref,
        "the two halves must not collapse into one value"
    );
}

#[tokio::test]
async fn list_all_and_stream_agree() {
    let mock = MockRemote::new("op").with_kind("onepassword");
    mock.insert_with_display("op://V/item/field", "V/item/field", "v");
    mock.insert("plain-secret", "v2");

    let mut from_list = mock.list_all().await.expect("list_all");

    use futures::StreamExt;
    let mut from_stream: Vec<SecretRef> = mock
        .list_secrets_stream()
        .filter_map(|r| async move { r.ok() })
        .collect()
        .await;

    from_list.sort_by(|a, b| a.api_ref.cmp(&b.api_ref));
    from_stream.sort_by(|a, b| a.api_ref.cmp(&b.api_ref));

    assert_eq!(
        from_list, from_stream,
        "list_all and list_secrets_stream must report the same references"
    );

    // And a secret with no separate display form uses the name for both.
    let plain = from_list
        .iter()
        .find(|r| r.api_ref == "plain-secret")
        .expect("plain secret present");
    assert_eq!(plain.display_path, plain.api_ref);
}

#[test]
fn plain_sets_both_halves_and_new_keeps_them_apart() {
    let p = SecretRef::plain("my-secret");
    assert_eq!(p.display_path, "my-secret");
    assert_eq!(p.api_ref, "my-secret");

    let n = SecretRef::new("V/item/field", "op://V/item/field");
    assert_eq!(n.display_path, "V/item/field");
    assert_eq!(n.api_ref, "op://V/item/field");
    // Display is the user-facing half.
    assert_eq!(n.to_string(), "V/item/field");
}

// Keeps the unused-import lint quiet about Uuid in the shared module path.
#[allow(dead_code)]
fn _unused(_: Uuid) {}
