# Development

## Table of Contents

- [Dev Shell](#dev-shell)
- [Quality Gates](#quality-gates)
- [Building from Source](#building-from-source)
- [Running Tests](#running-tests)
- [Dependency Auditing](#dependency-auditing)
- [Demo GIF Generation](#demo-gif-generation)
- [Cross-Compilation](#cross-compilation)
- [Release Process](#release-process)
- [Documentation Generation](#documentation-generation)

---

## Dev Shell

Enter the development environment with all dependencies:

```bash
nix develop
```

This provides:
- Rust toolchain (with `rust-src`, `rust-analyzer`)
- `bacon` (auto-rebuild on save)
- `gnumake` (the `make` targets below)
- `lldb` (debugger)
- `cargo-zigbuild` (cross-compilation)
- `cargo-deny` (dependency license and advisory checks)
- `cargo-audit` (RUSTSEC advisory scan)
- `protobuf` (gRPC code generation)
- `vhs`, `ttyd`, `ffmpeg` (demo recording)

Environment variables for OpenSSL and the 1Password SDK are pre-configured.

---

## Quality Gates

**There is no hosted CI, by design.** No GitHub Actions, no external runner.
The gate is local, and it is two layers:

| | What it is | When |
|---|---|---|
| `nix flake check` | The authoritative gate. Hermetic — same inputs, same result, any machine. | Before a release, and whenever you want certainty |
| `make check` | The same checks run directly in the dev shell. Faster, no sandbox round-trip. | The edit loop, and automatically on `git push` |

Install the git hooks once per clone:

```bash
make hooks
```

That symlinks two hooks into `.git/hooks`:

- **pre-commit** — formatting only, so it stays fast enough not to be bypassed.
- **pre-push** — `make check` in full. This is the thing standing between a
  broken tree and `origin`.

Set `JAWS_SKIP_HOOKS=1` to bypass either one.

### Targets

```
make check      # fmt + clippy + test + docs-check + audit  (the full gate)
make fmt        # cargo fmt --all, then nix fmt
make fmt-check  # fail if anything is unformatted
make lint       # clippy with warnings denied
make test       # cargo test
make docs       # regenerate docs/commands.md from the binary
make docs-check # fail if docs/commands.md is stale
make audit      # cargo deny check + cargo audit  (needs network)
make build      # cargo build --release
make flake      # nix flake check
make hooks      # install the git hooks
make clean      # cargo clean + rm -rf dist result
make help       # list all of the above
```

`make` goes through `nix develop -c` automatically when `cargo` is not already
on `PATH`, so the targets work from inside or outside the dev shell.

### What `nix flake check` covers

`nix/checks.nix` defines five derivations:

| Check | Runs |
|---|---|
| `fmt` | `rustfmt --check` over `src/` and `tests/` |
| `clippy` | `cargo clippy --all-targets -- -D warnings` |
| `test` | the package itself — `buildRustPackage` runs `cargo test` in its `checkPhase` |
| `deny` | `cargo deny check licenses bans sources` |
| `nixfmt` | `nixfmt --check` over every `*.nix` |

**`cargo audit` and `cargo deny check advisories` are deliberately absent from
`nix flake check`.** Both fetch an advisory database over the network, and the
Nix build sandbox has none. They run in `make audit` and in
`scripts/release.sh` instead — a check that needs the network cannot be
hermetic, so pretending otherwise would just make `nix flake check` fail
offline.

### Lints

`[lints]` in `Cargo.toml` denies `clippy::all` and `unsafe_op_in_unsafe_fn`.
Keeping them there rather than on the command line means `cargo clippy`,
`make lint`, `nix flake check` and rust-analyzer in your editor all agree.

An `#[allow]` is fine when the lint is genuinely wrong for the site — with a
one-line comment saying why. Without the reason it is indistinguishable from
giving up.

### `nix fmt`

Formats Rust and Nix in one pass (`nix/formatter.nix`). It drives `rustfmt`
directly rather than `cargo fmt`, matching the `fmt` check exactly — a
formatter and its own check must not be able to disagree.

---

## Building from Source

### Native build

```bash
cargo build --release
```

### Using Nix

```bash
nix build
```

### Development build with auto-reload

```bash
bacon
```

---

## Running Tests

```bash
cargo test
```

What the suite actually covers today:

- Config KDL serialization round-trip, including the escaping that stops a
  remote server injecting config nodes (`src/config/loader.rs`)
- `ProviderKind` alias parsing (`src/config/types.rs`)
- File and directory permission helpers (`src/utils/permissions.rs`)
- Secret path handling and the save/push workflows (`src/secrets/storage.rs`,
  `tests/test_save_workflow.rs`, `tests/test_push_workflow.rs`)
- Display-path vs API-reference separation, including the remote-provider case
  (`tests/test_secret_ref.rs`)
- Enrollment token single-use under concurrency, and the revocation property
  (`tests/test_enrollment.rs`)
- Archive passphrase encryption round-trip (`src/archive.rs`)
- Template injection fallback logic (`tests/test_pull_inject.rs`)
- `server_name` validation (`src/client/mod.rs`)
- Schema creation and the full v1 -> v6 migration chain, including row
  survival, that a failed migration rolls back, that a future schema version
  is refused, and that a database whose tables run ahead of its recorded
  version still migrates (`tests/test_db_schema.rs`)

Still untested, in rough order of risk: the 1Password FFI layer
(`src/secrets/providers/onepassword/ffi.rs`, ~970 lines and 33 `unsafe`
blocks), the gRPC service and mTLS handshake, the AWS/GCP/Bitwarden providers,
and most of `src/commands/`. `src/db/repository.rs` has its schema covered but
not its queries.

---

## Dependency Auditing

Check for known vulnerabilities in dependencies:

```bash
cargo audit
```

Run comprehensive dependency policy checks (licenses, advisories, bans):

```bash
cargo deny check
```

`deny.toml` holds the license allowlist and the advisory ignore list, each entry
with the reason it cannot be fixed from this repository. `.cargo/audit.toml`
mirrors that ignore list, because `cargo audit` does not read `deny.toml` and
the two tools otherwise disagree. **Keep them in sync** -- if you add an ignore
to one, add it to the other.

Both run as part of `make audit` and `scripts/release.sh`. Neither is in
`nix flake check`: they fetch an advisory database, and the Nix build sandbox
has no network.

### Known unfixable advisories

The Bitwarden SDK constrains two of them:

- `bitwarden-state` requires `rusqlite ">=0.37.0, <0.40"`, which caps
  `libsqlite3-sys` below the `0.39` that bundles the SQLite release patching
  CVE-2026-119375 (RUSTSEC-2026-0459). `rusqlite` is already pinned to the
  highest version that cap allows.
- `curve25519-dalek` needs `>= 5.1.0` to clear RUSTSEC-2026-0620; the Bitwarden
  crates pull `4.1.3` and `5.0.0-rc.1`.

Dropping the Bitwarden provider would resolve both, along with the GPL-3.0
licence constraint. The rest are unmaintained-crate warnings with no
vulnerability attached.

---

## Demo GIF Generation

Regenerate the demo GIF (requires the nix dev shell):

```bash
./scripts/demo.sh
```

The tape file at `scripts/demo.tape` defines the recorded session. Edit it to change what the demo shows.

Requirements:
- `vhs` — terminal recorder
- `ttyd` — terminal sharing daemon
- `ffmpeg` — video encoding
- `jaws` binary in `$PATH`

---

## Cross-Compilation

The project supports cross-compilation using `cargo-zigbuild` for Linux targets and native cargo for Darwin targets:

```bash
# Build all cross-compiled binaries
./scripts/release.sh --build-only

# Full release process (bumps version, builds all targets, creates tag)
./scripts/release.sh 1.5.0
```

Supported targets:

| Target | Command |
|--------|---------|
| x86_64 Linux | `nix build .#jaws-x86_64-linux` |
| aarch64 Linux | `nix build .#jaws-aarch64-linux` |
| x86_64 Darwin | `nix build .#jaws-x86_64-darwin` |
| aarch64 Darwin | `nix build .#jaws-aarch64-darwin` |

Release binaries are output to `dist/`:

```
dist/
├── jaws-x86_64-linux.tar.gz
├── jaws-aarch64-linux.tar.gz
├── jaws-x86_64-darwin.tar.gz
└── jaws-aarch64-darwin.tar.gz
```

---

## Release Process

1. Update `CHANGELOG.md`
2. Run `make check` and `nix flake check`
3. Run `./scripts/release.sh <VERSION>`:
   - Bumps `Cargo.toml` and the README version badge
   - Gates on `cargo fmt --check`, `clippy -D warnings`, `test`, the
     `docs/commands.md` drift check, `deny check` and `audit` -- the same
     gates as `make check`, spelled out so a release does not depend on `make`
     being installed
   - Verifies the Nix native build
   - Cross-compiles for all targets
   - Warns if `CHANGELOG.md` has no section for the new version
   - Commits and tags

`CHANGELOG.md` is hand-written in Keep a Changelog format and is **not**
generated. An earlier version of the script ran `git cliff > CHANGELOG.md`,
which would have replaced the curated entries with raw commit subjects.

---

## Documentation Generation

Auto-generate the command reference from `--help` output:

```bash
./scripts/generate-docs.sh
```

This updates `docs/commands.md` with the current CLI flags and options. Run it
whenever you add or change a command -- `make check` fails if the committed
file no longer matches the binary, so this is not something you have to
remember. `make docs` is the same thing.

That gate exists because the file once documented a `-d` short flag for
`jaws create --description` that collided with the global `-d, --debug` and
made the command panic on every debug build.

---

See also:
- [Nix](nix.md) — flake, overlay, Home Manager module
- [Architecture](architecture.md) — codebase structure for contributors
