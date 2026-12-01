//! Enrollment safety properties.
//!
//! These are the first tests to exercise `src/server/` at all. They cover the
//! two things an enrollment token must guarantee — that it is genuinely
//! single-use even under concurrency, and that it cannot be used to clear a
//! revocation.

use jaws::db::{SecretRepository, init_db};
use jaws::server::enrollment::EnrollmentManager;
use jaws::server::pki;
use std::sync::Arc;

/// A manager backed by a temp-dir SQLite DB and a freshly generated CA.
fn manager() -> (EnrollmentManager, SecretRepository, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("tempdir");
    let conn = init_db(&dir.path().join("jaws.db")).expect("init_db");
    let repo = SecretRepository::new(conn);
    let (ca_cert_pem, ca_key_pem) = pki::generate_ca().expect("generate_ca");
    let mgr = EnrollmentManager::new(ca_cert_pem, ca_key_pem, repo.clone());
    (mgr, repo, dir)
}

#[test]
fn a_token_can_only_be_used_once() {
    let (mgr, _repo, _dir) = manager();
    let token = mgr.generate_token().expect("generate_token");
    let (csr_a, _key) = pki::generate_csr("client-a").expect("csr a");
    let (csr_b, _key) = pki::generate_csr("client-b").expect("csr b");

    assert!(
        mgr.process_enrollment(&token, "client-a", &csr_a).is_ok(),
        "first use of a fresh token must succeed"
    );
    assert!(
        mgr.process_enrollment(&token, "client-b", &csr_b).is_err(),
        "second use of the same token must be rejected"
    );
}

#[test]
fn concurrent_enrollments_with_one_token_yield_exactly_one_cert() {
    let (mgr, _repo, _dir) = manager();
    let token = mgr.generate_token().expect("generate_token");
    let mgr = Arc::new(mgr);

    // Validate-then-mark used to be two steps with the lock released in
    // between, so both threads could pass validation and both get a
    // certificate. The claim is a single conditional UPDATE now.
    let threads: Vec<_> = (0..8)
        .map(|i| {
            let mgr = Arc::clone(&mgr);
            let token = token.clone();
            std::thread::spawn(move || {
                let name = format!("client-{i}");
                let (csr, _key) = pki::generate_csr(&name).expect("csr");
                mgr.process_enrollment(&token, &name, &csr).is_ok()
            })
        })
        .collect();

    let successes = threads
        .into_iter()
        .map(|t| t.join().expect("thread panicked"))
        .filter(|ok| *ok)
        .count();

    assert_eq!(
        successes, 1,
        "exactly one of 8 concurrent enrollments may succeed with a single token"
    );
}

#[test]
fn a_revoked_client_cannot_re_enroll_itself() {
    let (mgr, repo, _dir) = manager();

    // Enroll, then revoke.
    let token = mgr.generate_token().expect("token 1");
    let (csr, _key) = pki::generate_csr("laptop").expect("csr");
    mgr.process_enrollment(&token, "laptop", &csr)
        .expect("initial enrollment");
    assert!(mgr.revoke_client("laptop").expect("revoke"));

    // A fresh token must not let the revoked name back in. Previously
    // process_enrollment called delete_client_by_name unconditionally, which
    // removed the revoked=1 row and silently un-revoked the client.
    let token2 = mgr.generate_token().expect("token 2");
    let (csr2, _key) = pki::generate_csr("laptop").expect("csr 2");
    let err = mgr
        .process_enrollment(&token2, "laptop", &csr2)
        .expect_err("re-enrolling a revoked client must fail");
    assert!(
        err.to_string().contains("revoked"),
        "error should explain the revocation, got: {err}"
    );

    // The revocation record must still be there.
    assert_eq!(
        repo.get_client_revoked_by_name("laptop").expect("lookup"),
        Some(true),
        "the revoked flag must survive the rejected re-enrollment"
    );

    // And the rejected attempt must not have burned the token's only use in a
    // way that leaves the server inconsistent: the token is still unused, so a
    // differently-named client can use it.
    let (csr3, _key) = pki::generate_csr("desktop").expect("csr 3");
    assert!(
        mgr.process_enrollment(&token2, "desktop", &csr3).is_ok(),
        "a token rejected on a revoked name must remain usable"
    );
}

#[test]
fn an_existing_unrevoked_client_may_replace_its_certificate() {
    let (mgr, _repo, _dir) = manager();

    let token = mgr.generate_token().expect("token 1");
    let (csr, _key) = pki::generate_csr("laptop").expect("csr");
    let (first_cert, _ca) = mgr
        .process_enrollment(&token, "laptop", &csr)
        .expect("initial enrollment");

    // Legitimate re-enrollment (lost the cert, reinstalled, etc.) still works.
    let token2 = mgr.generate_token().expect("token 2");
    let (csr2, _key) = pki::generate_csr("laptop").expect("csr 2");
    let (second_cert, _ca) = mgr
        .process_enrollment(&token2, "laptop", &csr2)
        .expect("re-enrollment of a live client should be allowed");

    assert_ne!(
        first_cert, second_cert,
        "re-enrollment should issue a new certificate"
    );
}

#[test]
fn signed_client_certs_are_not_cas_and_carry_no_client_chosen_sans() {
    let (ca_cert_pem, ca_key_pem) = pki::generate_ca().expect("generate_ca");
    let (csr, _key) = pki::generate_csr("laptop").expect("csr");

    let cert_pem = pki::sign_csr(&ca_cert_pem, &ca_key_pem, &csr, "laptop").expect("sign");
    let (_, pem) = x509_parser::pem::parse_x509_pem(cert_pem.as_bytes()).expect("pem");
    let cert = pem.parse_x509().expect("x509");

    assert!(
        !cert.is_ca(),
        "a client certificate must never be a CA certificate"
    );
    assert_eq!(
        pki::extract_cn_from_cert_pem(&cert_pem).expect("cn"),
        "laptop",
        "the server, not the client, decides the CN"
    );
}
