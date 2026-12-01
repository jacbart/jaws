//! Shared test doubles.
//!
//! `MockRemote` used to live inside `tests/test_push_workflow.rs`, which made
//! it the only `SecretManager` double in the project and unusable from the
//! other suites. It lives here so any test can use it.

#![allow(dead_code)] // each test binary uses a different subset

use async_trait::async_trait;
use futures::stream::{self, Stream};
use jaws::error::JawsError;
use jaws::secrets::manager::{SecretManager, SecretRef, SecretRefResult};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// An in-memory `SecretManager` with no network dependency.
#[derive(Clone, Default)]
pub struct MockRemote {
    inner: Arc<Mutex<HashMap<String, String>>>,
    id: String,
    kind: String,
    create_returns: Arc<Mutex<Option<String>>>,
    /// Maps secret name -> display path, for providers (like 1Password) whose
    /// display form differs from the API reference.
    display_paths: Arc<Mutex<HashMap<String, String>>>,
}

impl MockRemote {
    pub fn new(id: &str) -> Self {
        Self {
            id: id.to_string(),
            kind: "mock".to_string(),
            inner: Arc::default(),
            create_returns: Arc::default(),
            display_paths: Arc::default(),
        }
    }

    /// Override the reported `kind()`, e.g. to `"remote:onepassword"`.
    pub fn with_kind(mut self, kind: &str) -> Self {
        self.kind = kind.to_string();
        self
    }

    pub fn insert(&self, name: &str, value: &str) {
        self.inner
            .lock()
            .unwrap()
            .insert(name.to_string(), value.to_string());
    }

    /// Insert a secret whose display path differs from its API reference.
    pub fn insert_with_display(&self, api_ref: &str, display_path: &str, value: &str) {
        self.insert(api_ref, value);
        self.display_paths
            .lock()
            .unwrap()
            .insert(api_ref.to_string(), display_path.to_string());
    }

    pub fn set_create_returns(&self, value: Option<String>) {
        *self.create_returns.lock().unwrap() = value;
    }

    pub fn get(&self, name: &str) -> Option<String> {
        self.inner.lock().unwrap().get(name).cloned()
    }

    /// Overwrite a value as if another party changed it on the remote.
    pub fn set_remote(&self, name: &str, value: &str) {
        self.insert(name, value);
    }

    /// A copy of everything currently stored.
    pub fn snapshot(&self) -> HashMap<String, String> {
        self.inner.lock().unwrap().clone()
    }

    fn refs(&self) -> Vec<SecretRef> {
        let displays = self.display_paths.lock().unwrap();
        self.inner
            .lock()
            .unwrap()
            .keys()
            .map(|api_ref| match displays.get(api_ref) {
                Some(display) => SecretRef::new(display.clone(), api_ref.clone()),
                None => SecretRef::plain(api_ref.clone()),
            })
            .collect()
    }
}

#[async_trait]
impl SecretManager for MockRemote {
    fn id(&self) -> &str {
        &self.id
    }

    fn kind(&self) -> &str {
        &self.kind
    }

    async fn get_secret(&self, name: &str) -> Result<String, JawsError> {
        // Mimic AWS: resolve either a bare name or an ARN-like api_ref.
        let key = name.rsplit('/').next().unwrap_or(name).to_string();
        self.inner
            .lock()
            .unwrap()
            .get(&key)
            .cloned()
            .ok_or_else(|| JawsError::not_found(format!("not found: {}", key)))
    }

    async fn list_all(&self) -> Result<Vec<SecretRef>, JawsError> {
        Ok(self.refs())
    }

    fn list_secrets_stream(&self) -> Box<dyn Stream<Item = SecretRefResult> + Send + Unpin> {
        let items: Vec<SecretRefResult> = self.refs().into_iter().map(Ok).collect();
        Box::new(stream::iter(items))
    }

    async fn create(
        &self,
        name: &str,
        value: &str,
        _description: Option<&str>,
    ) -> Result<String, JawsError> {
        self.inner
            .lock()
            .unwrap()
            .insert(name.to_string(), value.to_string());
        let ref_to_return = self
            .create_returns
            .lock()
            .unwrap()
            .clone()
            .unwrap_or_else(|| format!("mock://{}/{}", self.id, name));
        Ok(ref_to_return)
    }

    async fn update(&self, api_ref: &str, value: &str) -> Result<String, JawsError> {
        // api_ref for our mock = the secret name.
        let name = api_ref
            .rsplit('/')
            .next()
            .map(|s| s.to_string())
            .unwrap_or(api_ref.to_string());
        let exists = self.inner.lock().unwrap().contains_key(&name);
        if !exists {
            return Err(JawsError::not_found(format!("not found: {}", name)));
        }
        self.inner
            .lock()
            .unwrap()
            .insert(name.clone(), value.to_string());
        Ok(api_ref.to_string())
    }

    async fn delete(&self, _name: &str, _force: bool) -> Result<(), JawsError> {
        Ok(())
    }

    async fn rollback(&self, _: &str, _: Option<&str>) -> Result<String, JawsError> {
        Ok("ok".to_string())
    }
}
