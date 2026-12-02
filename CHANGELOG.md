# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [1.6.0] - 2026-12-01

### Added

- **Local quality gates.** jaws runs no hosted CI by design, so the gate is
  local and in two layers. `nix flake check` is authoritative — five hermetic
  derivations in `nix/checks.nix` covering `rustfmt --check`, `clippy -D
  warnings`, the test suite, `cargo deny check licenses bans sources`, and
  `nixfmt --check`. A new `Makefile` is the fast front door for the edit loop
  (`make check`, `fmt`, `lint`, `test`, `audit`, `docs`, `build`, `clean`,
  `help`), going through `nix develop -c` automatically when `cargo` is not
  already on `PATH`. `make hooks` installs a pre-commit hook (formatting only,
  so it stays fast) and a pre-push hook (`make check` in full); both honour
  `JAWS_SKIP_HOOKS=1`.
- `nix fmt` now works — `nix/formatter.nix` formats Rust and Nix in one pass.
  It drives `rustfmt` directly rather than `cargo fmt` so the formatter and the
  `fmt` check cannot disagree.
- `make docs-check` fails if `docs/commands.md` no longer matches the binary,
  and runs as part of `make check` and `scripts/release.sh`. That drift is how
  the file came to document a `-d` short flag for `jaws create --description`
  which collided with the global `-d, --debug` and panicked on every debug
  build.
- `[lints]` in `Cargo.toml` denies `clippy::all` and `unsafe_op_in_unsafe_fn`,
  so every entry point — `cargo clippy`, `make lint`, `nix flake check`,
  rust-analyzer — agrees on one rule set. All 19 pre-existing clippy warnings
  are cleared.
- First tests for `src/db/` (`tests/test_db_schema.rs`): schema creation, the
  full v1 → v6 migration chain with row survival, the `pushed_at` backfill, the
  legacy filename rewrite and its idempotence, and the two failure modes below.

### Changed

- The last four `provider_id != "jaws"` string comparisons (`jaws clean`,
  `jaws delete`) now go through `is_local_provider_id`, so all nine call sites
  agree and the rule lives in one place. This is a consistency change, not a
  behaviour change: `is_local_provider_id` deliberately answers `false` for a
  remote-hosted id like `myserver/jaws`, which is correct at every site — such
  a secret does have a remote to push to.
- `jaws config provider add` no longer falls back to the legacy `"bw"` spelling
  when choosing a provider id for a Bitwarden credential, using the canonical
  `bitwarden` instead.
- **Provider "kind" is a type, not a string.** `ProviderKind` in
  `src/config/types.rs` is the single source of truth for accepted spellings,
  the `config init` picker and the "valid kinds" error text. Four
  hand-maintained alias tables had already drifted apart: two listed Bitwarden's
  aliases in a different order, one had no GCP entry, and the error message
  disagreed with what `ProviderConfig::new_*` actually wrote.
- `SecretManager` gained `is_local()` and `needs_remote_refresh()` capability
  methods, replacing roughly fifteen scattered comparisons against the literal
  `"jaws"`. The id-based ones were the more dangerous set, since a remote
  provider's id is prefixed with its server name.
- `detect_providers` returns `DetectedProviders { providers, failures }` instead
  of a bare `Vec`, so each caller decides whether a missing provider is fatal.
- CLI errors print their message rather than Rust's `Debug` representation
  (`Error: Other("...")`).
- `scripts/release.sh` now gates on `cargo fmt --check`, `clippy`, `test`,
  `deny check` and `audit`; keeps the README version badge in sync; and no
  longer runs `git cliff` over the hand-written `CHANGELOG.md`. Its `cargo
  check` no longer swallows failures with `>/dev/null 2>&1 || true`.
- `docs/development.md` listed test coverage that did not exist (PKI, config
  parsing, database migrations). It now describes what is actually covered, and
  what is not.
- Test count: 19 → 55, including the first tests to touch `src/server/` at all.
- **Licence: MPL-2.0 → GPL-3.0-only.** `jaws` statically links the `bitwarden`
  crate tree, which is GPL-3.0-only (as the project's own `deny.toml` already
  documented). A distributed binary that links GPL-3.0 code is a combined work
  under GPL-3.0, so the MPL-2.0 label on the released binaries was incorrect.
  The licence declaration is kept in sync in six places: `LICENSE`,
  `Cargo.toml`, two spots in `README.md`, `default.nix` and
  `nix/cross-build.nix`.

### Fixed

- **A failed database migration could leave the database permanently
  unopenable.** `migrate()` applied each version's DDL directly, committing as
  it went, while `set_schema_version` only ran at the very end. A migration that
  failed partway therefore left the applied `ALTER TABLE`s committed and the
  recorded version unchanged — so the next open re-entered the same arm, hit
  `duplicate column name`, and failed identically forever, with no recovery
  short of hand-editing SQLite. The whole run is now one transaction, so a
  failed migration is a clean no-op.
- **A database whose tables ran ahead of its recorded schema version was
  permanently unopenable.** `create_tables` has always written the latest
  schema, but `SCHEMA_VERSION` was not always bumped alongside it, so databases
  exist that record version 2 while already having `downloads.filename`. The
  v4 -> v5 arm then ran an unconditional `ALTER TABLE downloads ADD COLUMN
  filename` and failed with `duplicate column name: filename` on every open,
  forever. Every `ADD COLUMN` step is now conditional, matching the
  `CREATE TABLE IF NOT EXISTS` the table-creating steps already used.
- **A database written by a newer jaws was opened silently.** `init_db`
  branched on `version == 0` and `version < SCHEMA_VERSION`; a higher version
  matched neither and fell through, handing back the connection so the older
  binary operated on a schema it did not understand. It is now an explicit
  error naming both versions.
- `jaws delete` discarded the result of `repo.delete_secret`, printing
  "Cleaned up local data" while the row survived and the secret reappeared on
  the next `pull`.
- A failed legacy-layout migration was discarded in `main`, so every command
  reported an empty list instead of an error — the user could not tell "no
  secrets" from "could not find them".
- `jaws config init` wrote `jaws.kdl` at the umask default while every later
  save tightened it to 0600. It now creates it restricted, like every other
  write.
- **Remote 1Password providers stored malformed references.** `list_secrets_stream`
  yielded a single `String` holding `"display|||api_ref"`, which three separate
  call sites split apart only when `provider.kind() == "onepassword"`. A provider
  reached via `jaws connect` reports `remote:onepassword`, so none of those
  checks fired and the delimited blob was written to the database as both the
  display name and the API reference. Listings now yield a `SecretRef` struct, so
  there is nothing to split and no kind check involved.
- **`jaws create` panicked on debug builds.** The derived short `-d` for
  `--description` collided with the global `-d, --debug`. `--description` is
  long-only now. (Release builds compile out the assertion, so `-d` was merely
  ambiguous there.)
- **`jaws config set max_versions` was silently discarded.** Neither
  `max_versions` nor `force_cli` was written by `to_kdl`, so any later config
  save dropped them. A round-trip test now covers every field.
- **A configured provider that failed to initialize vanished silently.**
  1Password initialization errors were discarded outright (`Err(_) => {}`) and
  other providers only warned, leaving an incomplete secret list that reads as
  "that secret does not exist". Failures are now reported and fatal by default;
  pass `--ignore-provider-errors` to continue without them.
- `jaws connect` flushed stdout for a prompt written to stderr, so the prompt
  could appear after the input it was asking for.
- Documented `force_cli true` does not parse — knuffel maps field names to
  kebab-case child nodes, so the correct spelling is `force-cli true`. A test
  now parses the snippets printed in `docs/configuration.md`.

### Security

- **Config injection from a remote server (potential code execution).**
  `Config::to_kdl` interpolated every value with no escaping, and `jaws connect`
  falls back to the server-supplied `server_name` when `--name` is omitted. A
  name containing a quote and a newline could inject arbitrary KDL into the
  user's config; an injected `defaults editor="..."` reaches `Command::new`, and
  an injected `secrets_path=` silently redirects where plaintext secrets are
  written. All string output is now escaped.
- **Arbitrary file write / directory removal from a remote server.**
  `server_name` also became a filesystem path unchecked, and `Path::join`
  discards its base when given an absolute component — so a name like
  `/home/you/.ssh` made that directory the client-certificate directory, which
  `ClientPaths::save` writes into and `jaws disconnect` removes recursively.
  Server names are now validated at the trust boundary.
- **Untrusted-search-path `dlopen`.** The 1Password FFI loader passed relative
  `target/release/...` paths to `dlopen`, which resolves against the current
  working directory and runs the library's initializers on load. Only absolute
  or loader-resolved paths are accepted now.
- **Enrollment tokens were replayable.** Validation and marking-used were
  separate steps with the lock released in between, so concurrent `Enroll` calls
  with one token each received a certificate. A token is now claimed by a single
  conditional `UPDATE`.
- **Revocation bypass.** Enrollment unconditionally deleted any client row with
  the same name; since validity is checked by certificate fingerprint, that
  silently un-revoked the client. Enrolling over a revoked name is now refused.
- **Pinned fingerprint did not transfer to the trust anchor.** `jaws connect`
  saved the CA the server returned without checking it had signed the
  certificate the user approved. The chain is now verified before the CA is
  written.
- **Credentials no longer transit the process environment.** Decrypted provider
  tokens were written to environment variables with `unsafe set_var` for the
  provider to read back, exposing them via `/proc/<pid>/environ` and to every
  child process (`$EDITOR`, the `ff` picker, the `op` CLI). They are passed
  directly to provider constructors now. This also removes an unsoundness:
  `set_var` races with concurrent `getenv`, and it was being called on the
  multi-threaded runtime. All remaining environment mutation happens in `main`
  before the runtime is built.
- **Permissions are set at creation, not after.** Secrets, private keys and
  enrollment tokens were written with `fs::write` (0644 under the usual umask)
  and chmod-ed afterwards, leaving a window in which they were world-readable —
  including a CA key valid for ten years. Also: no directory was ever
  restricted (all now 0700, which is what protects SQLite's `-journal`
  sidecar); `pull --inject` wrote the rendered template with every resolved
  secret in cleartext at the umask default; the `$EDITOR` scratch file is now
  created via `tempfile` (`O_EXCL`, mode at creation, CSPRNG name) instead of
  `File::create` with a name derived from a `RandomState` hasher; imported
  `.barrel` entries no longer keep the archive's recorded mode; and the database
  chmod no longer discards its error.
- Client certificates are explicitly marked non-CA, CSR-supplied SANs are
  cleared before signing, and the CA is now `pathlen:0`.
- Decrypted credentials cached in memory are wrapped in `Zeroizing` so they are
  scrubbed on drop; `jaws serve` drops the cache once providers are initialized.

### Dependencies

- **Cleared 13 accumulated security advisories** by updating transitive
  dependencies that were reachable within the declared semver ranges. The ones
  that mattered most were in the TLS path that `jaws serve` and `jaws connect`
  depend on: `rustls` 0.23.41 → 0.23.46 and `rustls-webpki` 0.103.13 → 0.103.17
  (certificate verification accepting distrusted intermediates, TLS 1.3
  handshake messages accepted across encryption-level boundaries, `Debug` impls
  exposing session secrets), plus `h2` 0.4.15 → 0.4.21 (unbounded empty DATA
  frames, which the gRPC server is exposed to) and eight `quinn-proto` /
  `quinn-udp` advisories. Also updated `tokio`, `url`, `rustix`,
  `crypto-bigint`, `crossbeam-epoch`, `pulldown-cmark`, `webpki-root-certs`,
  `spin` and `num-bigint`.
- `rusqlite` 0.37 → 0.39, the highest the Bitwarden SDK's
  `rusqlite ">=0.37.0, <0.40"` constraint permits. That cap is what prevents
  picking up `libsqlite3-sys` 0.39 and with it the SQLite release patching
  CVE-2026-119375; the advisory is documented as blocked rather than silently
  ignored.
- `ff` is pinned to an exact git revision instead of tracking `main`. It renders
  the secret picker, so a `cargo update` silently moving it to whatever is on
  the branch is not an acceptable property for a secrets tool.
- Added `zeroize` and `tempfile` as direct dependencies, and enabled
  `x509-parser`'s `verify` feature for the enrollment CA check.
- `deny.toml` gained `[bans]` and `[sources]` sections — `docs/development.md`
  had advertised ban checking that did not exist — and every advisory ignore now
  carries the reason it cannot be fixed here.
- Added `.cargo/audit.toml` mirroring the `deny.toml` ignore list, so
  `cargo audit` and `cargo deny check` agree. They previously disagreed, which
  trains you to ignore the output of both.
- `cargo-audit` is now in the nix dev shell; `docs/development.md` and
  `docs/security.md` both told you to run it without providing it.

## [1.5.3] - 2026-07-03

### Added

- **Folder-first workflow.** Open `secrets_path/secrets/{provider_id}/{name}` in any text editor to read or edit a secret, or drop a new file there to create one. `jaws save` reconciles the working dir with the local SQLite DB, hashing each file and archiving prior contents under `.versions/{provider_id}/{name}/v{N}`. Every provider (jaws, aws, gcp, onepassword, bitwarden) uses the same edit surface.
- `jaws save [name]` — local-only reconciliation. Scans the working dir (or a single secret), creates new download rows for new/changed files, leaves remote providers' rows as `pushed_at = NULL` for later upload.
- `jaws status` — git-like view of working dir vs DB: new / modified / unpushed / orphan.
- A global `-d, --debug` flag for verbose diagnostic output.
- A `force-cli` config option to make 1Password use the `op` CLI even when the SDK is available.

### Changed

- **On-disk layout.** Secrets are no longer stored as flat `{name}_{hash}_{version}` files at the root of `secrets_path`. New layout:
  - `secrets/{provider_id}/{name}` — user-editable working copy (current value)
  - `.versions/{provider_id}/{name}/v{N}` — per-version archive
- `jaws push` now runs `save` first, then uploads every download row with `pushed_at IS NULL` to its remote provider. Conflict detection: if the remote drifted since the last successful push, push aborts with a clear remediation hint.
- Database schema migrated to v6: `downloads.pushed_at TIMESTAMP NULL` distinguishes "saved locally" from "uploaded to remote"; new indexes on `(provider_id, display_name)` and partial `pushed_at IS NULL`.
- One-shot auto-migration on first run relocates legacy `{name}_{hash}_{version}` files into the new layout — idempotent.
- Restructured documentation into focused guides under `docs/`
- Auto-generated command reference from `--help` output
- Upgraded `tonic` 0.12 → 0.14, `prost` 0.13 → 0.14, `tonic-build` → `tonic-prost-build`
- Pinned `time` crate to 0.3.47 to resolve `aws-smithy-types` build conflict
- Removed deprecated `ClientProjectsExt` and `ClientSecretsExt` imports from Bitwarden provider
- 1Password listings and fetches run concurrently, substantially reducing the time `jaws pull` and `jaws list` spend against a 1Password vault.

### Security

- Fail-closed on database errors during client certificate validation
- Server certificate fingerprint verification during enrollment
- Enrollment tokens written to restricted file instead of logs
- Fixed `rustls-webpki` vulnerabilities (RUSTSEC-2026-0098, RUSTSEC-2026-0099, RUSTSEC-2026-0104) by disabling legacy TLS in AWS SDK crates
- Added `cargo-deny` for dependency license and advisory enforcement
- Added `deny.toml` with documented advisory ignores for unfixable upstream issues

## [1.5.0] - 2026-03-01

### Added

- **Client/server mode.** `jaws serve` exposes a gRPC server over mutual TLS so one host can broker secrets for others; `jaws connect` enrolls a client against it and `jaws disconnect` removes the enrollment. Remote providers appear locally as `{server_name}/{provider_id}`.
- Command documentation for `serve`, `connect` and `disconnect`.

## [1.4.2] - 2026-03-01

### Changed

- `jaws history` and `jaws log` are unified into a single command.

### Fixed

- Log output was duplicated, printing the same line more than once.

## [1.4.1] - 2026-03-01

### Fixed

- `jaws list` showed local secrets twice.

## [1.4.0] - 2026-03-01

### Added

- Initial GCP Secret Manager provider
- File permission checks for sensitive PKI material

### Changed

- Improved error messages throughout the CLI
- Reduced dependency footprint

### Fixed

- Rollback handling for edge cases
- Delete and create command consistency

## [1.3.1] - 2026-02-25

### Changed

- Updated Bitwarden SDK to v2

## [1.3.0] - 2026-02-24

### Added

- Interactive config generation with provider discovery
- Credential encryption with passphrase or SSH key
- Session caching with OS keychain integration

## [1.2.7] - 2026-02-22

### Changed

- Updated dependencies and Cargo.lock
- Improved Home Manager module

## [1.2.6] - 2026-02-08

### Added

- `jaws version` command

### Changed

- Unified secret command operations with TUI integration
- Simplified config command layout
- Improved version control display

## [1.2.5] - 2026-02-07

### Changed

- Updated `ff` dependency to 1.0.10

## [1.2.4] - 2026-02-07

### Fixed

- TUI flickering during rapid updates
- AWS provider now correctly uses profile from config

## [1.2.3] - 2026-02-06

### Fixed

- 1Password push command handling

## [1.2.2] - 2026-02-04

### Added

- `||` operator and default values for template injection

### Changed

- Updated README with injection examples

## [1.2.1] - 2026-02-02

### Added

- Bitwarden Secrets Manager support
- Release automation script
- Home Manager Nix module

### Fixed

- Config generation tool edge cases

## [1.2.0] - 2026-02-01

### Added

- Bitwarden provider (initial support)
- Local secret history and caching
- Export and import with age encryption
- Additional config file locations
- `jaws` local provider for self-hosted secrets

### Changed

- Reworked file organization (local actions to `JawsSecretsManager`)
- Removed `--editor` and `--secrets-path` CLI flags in favor of config file
- Simplified config command structure

### Fixed

- Nix build date formatting
- Security dependency update (golang.org/x/net)
- Config location detection
- Tilde expansion in secrets path

## [1.0.8] - 2024-03-26

### Fixed

- Build errors in release mode

## [1.0.7] - 2024-03-26

### Changed

- Dependency updates

## [1.0.6] - 2024-03-26

### Changed

- Internal build script updates

## [1.0.5] - 2024-03-26

### Changed

- Migrated from private project to public repository

## [0.1.3] - 2022-07-16

### Fixed

- Config creation when existing config is broken

### Changed

- New subcommand aliases
- Raw version flag support
- Third-party library updates

## [0.1.2] - 2022-07-16

### Added

- Curlable install script

## [0.1.1] - 2022-07-16

### Added

- `version` command

### Fixed

- Editor flag now opens files correctly

## [0.1.0] - 2022-07-16

### Added

- Initial project setup
- Config create command
- AWS Secrets Manager provider
- Secret download and print
- Nested folder organization

[1.6.0]: https://github.com/jacbart/jaws/compare/v1.5.3...v1.6.0
[1.5.3]: https://github.com/jacbart/jaws/compare/v1.5.0...v1.5.3
[1.5.0]: https://github.com/jacbart/jaws/compare/v1.4.2...v1.5.0
[1.4.2]: https://github.com/jacbart/jaws/compare/v1.4.1...v1.4.2
[1.4.1]: https://github.com/jacbart/jaws/compare/v1.4.0...v1.4.1
[1.4.0]: https://github.com/jacbart/jaws/compare/v1.3.1...v1.4.0
[1.3.1]: https://github.com/jacbart/jaws/compare/v1.3.0...v1.3.1
[1.3.0]: https://github.com/jacbart/jaws/compare/v1.2.7...v1.3.0
[1.2.7]: https://github.com/jacbart/jaws/compare/v1.2.6...v1.2.7
[1.2.6]: https://github.com/jacbart/jaws/compare/v1.2.5...v1.2.6
[1.2.5]: https://github.com/jacbart/jaws/compare/v1.2.4...v1.2.5
[1.2.4]: https://github.com/jacbart/jaws/compare/v1.2.3...v1.2.4
[1.2.3]: https://github.com/jacbart/jaws/compare/v1.2.2...v1.2.3
[1.2.2]: https://github.com/jacbart/jaws/compare/v1.2.1...v1.2.2
[1.2.1]: https://github.com/jacbart/jaws/compare/v1.2.0...v1.2.1
[1.2.0]: https://github.com/jacbart/jaws/compare/v1.0.8...v1.2.0
[1.0.8]: https://github.com/jacbart/jaws/compare/v1.0.7...v1.0.8
[1.0.7]: https://github.com/jacbart/jaws/compare/v1.0.6...v1.0.7
[1.0.6]: https://github.com/jacbart/jaws/compare/v1.0.5...v1.0.6
[1.0.5]: https://github.com/jacbart/jaws/compare/v0.1.3...v1.0.5
[0.1.3]: https://github.com/jacbart/jaws/compare/v0.1.2...v0.1.3
[0.1.2]: https://github.com/jacbart/jaws/compare/v0.1.1...v0.1.2
[0.1.1]: https://github.com/jacbart/jaws/compare/v0.1.0...v0.1.1
[0.1.0]: https://github.com/jacbart/jaws/releases/tag/v0.1.0
