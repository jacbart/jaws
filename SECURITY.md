# Security Policy

## Reporting a vulnerability

Please report security issues privately rather than opening a public issue.

- Use [GitHub private vulnerability reporting](https://github.com/jacbart/jaws/security/advisories/new), or
- Open an issue containing only "security report, please provide a contact
  address" and no details.

Please include what you need to demonstrate the issue — affected version
(`jaws --version`), configuration shape, and the steps involved. A proof of
concept helps but is not required.

Expect an acknowledgement within a week. There is no bug bounty; this is a
personal project.

## Supported versions

Only the latest release receives fixes.

## What is in scope

`jaws` handles secret material, so the interesting boundaries are:

- **Secrets reaching disk or other processes unprotected** — anything that
  leaves a secret, private key, or token readable by another local user, or
  that leaks it into a child process's environment or arguments.
- **The remote-sharing trust boundary** (`jaws serve` / `jaws connect`) — a
  malicious or MITM'd server influencing the client's config or filesystem,
  enrollment tokens being reusable, certificate validation being bypassable, or
  a revoked client regaining access.
- **The credential store** — recovering a stored provider credential without
  the passphrase or SSH key it was encrypted to.
- **Archive import** (`jaws import`) — a crafted `.barrel` writing outside the
  secrets directory or with weakened permissions.

## Known limitations

These are design choices, not vulnerabilities:

- **Secrets are stored as plaintext files** under `secrets_path`, by design:
  the whole point is that a secret is editable with `$EDITOR`. They are mode
  0600 inside 0700 directories. Anyone who can read your files as you can read
  your secrets.
- **The SQLite database is not encrypted.** Stored *credentials* inside it are
  encrypted, but secret names, API references and the operation log are not.
- **No per-client authorization.** Any enrolled client may read and write every
  secret on the server; enrollment is all-or-nothing.
- **Revocation is server-side only.** A revoked client's certificate stays
  cryptographically valid; the server rejects it by fingerprint on every
  request, but there is no CRL or OCSP.
- **`jaws pull --print` and `--inject` put secrets in stdout and in files** at
  your request. Shell history and pipelines are yours to manage.
