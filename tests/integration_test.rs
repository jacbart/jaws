//! Integration tests for the jaws library.
//!
//! These tests verify the public API works correctly.

use jaws::config::Config;
use jaws::secrets::storage::{get_secret_path, hash_api_ref};
use std::path::PathBuf;

#[test]
fn test_config_load_with_defaults() {
    // Point at a temp-dir config rather than calling bare `Config::load()`.
    // That read the developer's real ./jaws.kdl or ~/.config/jaws/jaws.kdl, so
    // the test passed or failed depending on the machine it ran on -- and this
    // repo has a jaws.kdl sitting in its root.
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("jaws.kdl");
    std::fs::write(
        &path,
        "defaults editor=\"vim\" secrets_path=\"./.secrets\" cache_ttl=900\n",
    )
    .expect("write config");

    let config = Config::load_from(Some(&path)).expect("load_from");

    assert_eq!(config.editor(), "vim");
    assert_eq!(config.cache_ttl(), 900);
}

#[test]
fn defaults_apply_when_the_config_omits_them() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("jaws.kdl");
    std::fs::write(&path, "defaults\n").expect("write config");

    let config = Config::load_from(Some(&path)).expect("load_from");

    assert!(!config.editor().is_empty(), "editor must have a default");
    assert!(config.cache_ttl() > 0, "cache_ttl must have a default");
}

#[test]
fn test_hash_api_ref_consistency() {
    // Same input should always produce the same hash
    let hash1 = hash_api_ref("test-secret-name");
    let hash2 = hash_api_ref("test-secret-name");
    assert_eq!(hash1, hash2);

    // Different inputs should produce different hashes
    let hash3 = hash_api_ref("different-secret");
    assert_ne!(hash1, hash3);
}

#[test]
fn test_get_secret_path() {
    let secrets_dir = PathBuf::from("/tmp/secrets");
    let filename = "my_secret_abc123def456gh_1";

    let path = get_secret_path(&secrets_dir, filename);

    assert_eq!(
        path,
        PathBuf::from("/tmp/secrets/my_secret_abc123def456gh_1")
    );
}

#[test]
fn test_config_location_options() {
    // Should return at least one option
    let options = Config::get_config_location_options();
    assert!(!options.is_empty());

    // Each option should have a path and description
    for (path, desc) in &options {
        assert!(path.to_string_lossy().contains("jaws"));
        assert!(!desc.is_empty());
    }
}
