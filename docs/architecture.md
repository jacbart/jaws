# Architecture

## Table of Contents

- [Overview](#overview)
- [Provider Model](#provider-model)
- [gRPC Service](#grpc-service)
- [Database Schema](#database-schema)
- [PKI](#pki)
- [Project Structure](#project-structure)

---

## Overview

JAWS is structured as a Rust library (`src/lib.rs`) with a CLI binary (`src/main.rs`). The core abstraction is the [`SecretManager`](https://docs.rs/jaws/latest/jaws/secrets/trait.SecretManager.html) trait — an object-safe interface implemented by all secret providers.

```rust
pub trait SecretManager: Send + Sync {
    fn id(&self) -> &str;
    fn kind(&self) -> &str;
    async fn get_secret(&self, name: &str) -> Result<String, JawsError>;
    async fn list_all(&self) -> Result<Vec<SecretRef>, JawsError>;
    fn list_secrets_stream(&self) -> Box<dyn Stream<Item = SecretRefResult> + Send + Unpin>;
    async fn create(&self, name: &str, value: &str, description: Option<&str>) -> Result<String, JawsError>;
    async fn update(&self, name: &str, value: &str) -> Result<String, JawsError>;
    async fn delete(&self, name: &str, force: bool) -> Result<(), JawsError>;
    async fn rollback(&self, name: &str, version_id: Option<&str>) -> Result<String, JawsError>;

    // Capability methods — all defaulted. Override these instead of having
    // callers compare `kind()` against a string literal.
    fn supports_rollback(&self) -> bool { false }
    fn supports_remote_history(&self) -> bool { false }
    fn is_local(&self) -> bool { false }
    fn needs_remote_refresh(&self) -> bool { true }
}
```

Listings yield [`SecretRef`], which carries the user-facing `display_path`
and the provider-facing `api_ref` separately. These are the same string for
most providers; 1Password is the exception.

**Adding a provider** means: implement the trait, add a `ProviderKind`
variant in `src/config/types.rs` (which supplies its accepted aliases, the
`config init` picker entry and the "valid kinds" error text), and register
it in `detect_providers`. Express anything provider-specific through a
capability method — a `kind()` comparison at a call site also has to handle
remote providers, whose kind is prefixed `remote:`.

This trait is used as `Box<dyn SecretManager>` (aliased as `Provider`) throughout the codebase.

## Provider Model

Providers are detected at runtime based on the configuration file (`jaws.kdl`):

| Provider | Kind | Backend |
|----------|------|---------|
| AWS Secrets Manager | `aws` | AWS SDK |
| GCP Secret Manager | `gcp` (aliases: `gcloud`, `google`) | google-cloud-secretmanager-v1 |
| 1Password | `onepassword` (aliases: `1password`, `op`) | 1Password Rust SDK |
| Bitwarden | `bitwarden` (aliases: `bw`, `bws`) | bitwarden crate |
| Local (jaws) | `jaws` | Filesystem + SQLite |
| Remote | `jaws` (prefixed) | gRPC/mTLS proxy |

The `RemoteProvider` (`src/client/`) implements `SecretManager` by proxying all operations over gRPC to a remote `jaws serve` instance. Remote providers are prefixed with the server name: `myserver/aws-prod`.

---

## gRPC Service

The gRPC service is defined in `proto/jaws.proto` and generated with `tonic-prost-build` at compile time.

**RPCs:**

| RPC | Auth Required | Description |
|-----|---------------|-------------|
| `Enroll` | No | Token + CSR → signed client cert + CA cert |
| `Ping` | No | Health check / discovery |
| `ListProviders` | Yes | Available providers with capabilities |
| `ListSecrets` | Yes | Streaming list of secret names |
| `GetSecret` | Yes | Retrieve secret value |
| `CreateSecret` | Yes | Create new secret |
| `UpdateSecret` | Yes | Update existing secret |
| `DeleteSecret` | Yes | Delete secret |
| `RollbackSecret` | Yes | Rollback to previous version |

Authentication is enforced at the application layer after extracting the client identity from the mTLS handshake. The revocation database is queried on every authenticated request; database errors fail closed (deny the request).

---

## Database Schema

JAWS uses SQLite with `rusqlite` (bundled). The schema is versioned and auto-migrates on startup.

**Current schema version:** 6

**Tables:**

| Table | Purpose |
|-------|---------|
| `schema_version` | Migration tracking |
| `providers` | Registered provider metadata |
| `secrets` | Secret metadata (name, provider_id, description) |
| `downloads` | Version history (version number, filename, hash, timestamp, `pushed_at`) |
| `credentials` | Encrypted provider auth tokens |
| `operations` | Audit log of all operations |
| `clients` | Enrolled remote clients (name, fingerprint, cert PEM, revoked flag) |
| `enrollment_tokens` | One-time enrollment tokens (token, created, expires, used) |

Migrations are handled in `src/db/schema.rs`. Each version has an associated migration function.

---

## PKI

Certificate management uses the `rcgen` crate.

**Certificate lifetimes:**

| Type | Validity |
|------|----------|
| CA | 10 years |
| Server | 1 year |
| Client | 1 year |

**Process:**

1. `jaws serve` generates or loads CA + server cert
2. Client generates CSR + keypair locally
3. Client connects with unverified TLS (fingerprint captured)
4. Client sends token + CSR to `Enroll` RPC
5. Server claims the token (single conditional `UPDATE`, so one token can only
   ever yield one certificate), signs the CSR, returns client cert + CA cert
6. Client verifies the returned CA actually signed the certificate whose
   fingerprint was approved in step 3, then pins it for all future mTLS
   connections

Certificate revocation is tracked in the SQLite `clients` table, checked on
every authenticated request. Enrolling over a revoked client name is refused:
because validity is looked up by certificate fingerprint, deleting a revoked
row would silently restore that client's access.

---

## Project Structure

```
src/
├── main.rs          # CLI entry point, command routing
├── lib.rs           # Library exports, crate documentation
├── archive.rs       # age-based encryption for .barrel exports
├── credentials.rs   # Credential encryption/decryption
├── keychain.rs      # OS keychain integration (TTL cache)
├── cli/             # Clap argument and command definitions
├── client/          # RemoteProvider, mTLS connection, enrollment
├── commands/        # Command handlers (pull, push, serve, etc.)
├── config/          # KDL parsing, provider discovery
├── db/              # SQLite schema, migrations, repository
├── secrets/         # Secret providers
│   └── providers/   # AWS, GCP, 1Password, Bitwarden, local
├── server/          # gRPC server (mTLS, PKI, enrollment, service)
└── utils/           # Shared utilities
proto/
└── jaws.proto       # gRPC service definition
nix/
├── hm-module.nix    # Home Manager module
├── cross-build.nix  # Cross-compilation derivation
└── onepassword-sdk.nix  # 1Password SDK fetcher
scripts/
├── demo.sh          # Demo GIF generation
├── demo.tape        # VHS tape script
├── release.sh       # Release automation
└── generate-docs.sh # Command reference generator
```

---

See also:
- [Development](development.md) — building, testing, contributing
- [Security](security.md) — threat model, mTLS, PKI details
- [Remote Sharing](remote-sharing.md) — server/client setup
