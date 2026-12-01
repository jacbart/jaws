//! Enrollment token management for client registration.
//!
//! Enrollment tokens are single-use, time-limited tokens that authorize a
//! client to receive a signed certificate from the server's CA.
//!
//! The database is the single source of truth. An earlier version also kept an
//! in-memory map of tokens issued during the current server session and checked
//! that first, which meant two stores could disagree and, more importantly,
//! that validating a token and marking it used were separate steps. SQLite can
//! do both in one conditional UPDATE, which is what makes a token genuinely
//! single-use under concurrent enrollment.

use crate::db::SecretRepository;
use crate::debug_eprintln;
use crate::error::JawsError;
use crate::server::pki;
use chrono::{Duration, Utc};

/// Default enrollment token validity (15 minutes).
const DEFAULT_TOKEN_LIFETIME_SECS: i64 = 900;

/// Manages enrollment tokens and processes client enrollment.
pub struct EnrollmentManager {
    /// CA certificate PEM (for signing client certs and returning to clients).
    ca_cert_pem: String,
    /// CA private key PEM (for signing client certs).
    ca_key_pem: String,
    /// Database repository: the authoritative store for tokens and clients.
    repo: SecretRepository,
}

impl EnrollmentManager {
    pub fn new(ca_cert_pem: String, ca_key_pem: String, repo: SecretRepository) -> Self {
        Self {
            ca_cert_pem,
            ca_key_pem,
            repo,
        }
    }

    /// Generate a new enrollment token. Returns the token string.
    pub fn generate_token(&self) -> Result<String, JawsError> {
        let token = uuid::Uuid::new_v4().to_string();
        let now = Utc::now();
        let expires_at = now + Duration::seconds(DEFAULT_TOKEN_LIFETIME_SECS);

        // Not `let _ =`: a token we failed to persist cannot later be claimed
        // atomically, so handing it to the user would be a broken promise.
        self.repo
            .store_enrollment_token(&token, &now.to_rfc3339(), &expires_at.to_rfc3339())?;

        Ok(token)
    }

    /// Process a client enrollment request.
    ///
    /// Claims the token, signs the CSR, and records the client. Returns
    /// `(client_cert_pem, ca_cert_pem)`.
    ///
    /// The token is claimed *before* anything else happens, so a token can only
    /// ever produce one certificate even under concurrent requests.
    pub fn process_enrollment(
        &self,
        token: &str,
        client_name: &str,
        csr_pem: &str,
    ) -> Result<(String, String), JawsError> {
        // Refuse to enroll over a revoked client record. Previously this path
        // called delete_client_by_name unconditionally, so anyone holding a
        // fresh token could re-enroll under a revoked name and delete the
        // revoked=1 row -- a revocation bypass. Because client names default to
        // hostnames, it also let one client knock another out by guessing.
        match self.repo.get_client_revoked_by_name(client_name)? {
            Some(true) => {
                return Err(JawsError::validation(format!(
                    "Client '{}' has been revoked and cannot re-enroll. \
                     Choose a different name with --name, or un-revoke it on the server first.",
                    client_name
                )));
            }
            Some(false) => {
                debug_eprintln!(
                    "  Client '{}' already enrolled; replacing its certificate",
                    client_name
                );
            }
            None => {}
        }

        let client_id = uuid::Uuid::new_v4().to_string();

        // Claim the token first: one statement, so concurrent callers cannot
        // both succeed. Everything after this point is a committed enrollment.
        if !self.repo.claim_enrollment_token(token, &client_id)? {
            // Deliberately does not distinguish unknown / used / expired --
            // that is not information an unauthenticated caller needs.
            return Err(JawsError::validation(
                "Invalid, expired, or already-used enrollment token",
            ));
        }

        // Sign the CSR
        let client_cert_pem =
            pki::sign_csr(&self.ca_cert_pem, &self.ca_key_pem, csr_pem, client_name)?;

        // Compute certificate fingerprint
        let fingerprint = pki::cert_fingerprint(&client_cert_pem)?;

        // Replace the previous (non-revoked) record for this name, if any. The
        // revoked case was rejected above, so this cannot clear a revocation.
        if let Ok(n) = self.repo.delete_client_by_name(client_name)
            && n > 0
        {
            debug_eprintln!(
                "  Replaced existing client '{}' ({} old record(s) removed)",
                client_name,
                n
            );
        }

        // Record the new client in the database
        self.repo
            .store_client(&client_id, client_name, &fingerprint, &client_cert_pem)?;

        // Log the enrollment
        let _ = self.repo.log_operation(
            "client_enrolled",
            "server",
            client_name,
            Some(&format!("fingerprint: {}", &fingerprint[..16])),
        );

        debug_eprintln!(
            "  Client '{}' enrolled successfully (fingerprint: {}...)",
            client_name,
            &fingerprint[..16]
        );

        Ok((client_cert_pem, self.ca_cert_pem.clone()))
    }

    /// List all enrolled clients.
    pub fn list_clients(&self) -> Result<Vec<(String, String, bool)>, JawsError> {
        self.repo.list_clients()
    }

    /// Revoke a client by name.
    pub fn revoke_client(&self, client_name: &str) -> Result<bool, JawsError> {
        self.repo.revoke_client(client_name)
    }
}
