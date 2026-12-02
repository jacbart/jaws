//! Schema creation and migration properties for `src/db/`.
//!
//! `src/db/` owns every piece of metadata jaws has — which secrets exist, where
//! their version archives live, and the encrypted provider credentials — and had
//! no test coverage at all. The migration chain in particular had never been
//! executed by anything: `init_db` only reaches `migrate()` for a database
//! written by an older jaws, which no test ever constructed.

use rusqlite::Connection;
use std::path::Path;

use jaws::db::init_db;

/// Must match `SCHEMA_VERSION` in `src/db/schema.rs`, which is private.
///
/// `fresh_database_is_at_the_current_schema_version` asserts a brand-new
/// database reports this, so bumping the schema without bumping this constant
/// fails the suite rather than passing silently.
const CURRENT_SCHEMA_VERSION: i32 = 6;

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn schema_version(conn: &Connection) -> i32 {
    conn.query_row("SELECT version FROM schema_version", [], |r| r.get(0))
        .expect("read schema_version")
}

fn table_exists(conn: &Connection, name: &str) -> bool {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1)",
        [name],
        |r| r.get(0),
    )
    .expect("query sqlite_master")
}

fn index_exists(conn: &Connection, name: &str) -> bool {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='index' AND name=?1)",
        [name],
        |r| r.get(0),
    )
    .expect("query sqlite_master")
}

fn column_exists(conn: &Connection, table: &str, column: &str) -> bool {
    let mut stmt = conn
        .prepare(&format!("PRAGMA table_info({})", table))
        .expect("prepare table_info");
    let names: Vec<String> = stmt
        .query_map([], |r| r.get::<_, String>(1))
        .expect("table_info rows")
        .collect::<rusqlite::Result<Vec<_>>>()
        .expect("collect table_info");
    names.iter().any(|n| n == column)
}

/// Open the database directly, bypassing `init_db` so no migration runs.
fn open_raw(path: &Path) -> Connection {
    Connection::open(path).expect("open raw")
}

/// Write a schema-v1 database: the shape jaws shipped before `description`,
/// `operations`, `credentials`, `clients`, `enrollment_tokens`,
/// `downloads.filename` and `downloads.pushed_at` existed.
///
/// `extra_ddl` runs after the base schema, so a test can plant exactly the
/// conflict it wants to provoke.
fn write_v1_database(path: &Path, extra_ddl: &str) {
    let conn = Connection::open(path).expect("create v1 db");
    conn.execute_batch(
        r#"
        CREATE TABLE schema_version (
            id INTEGER PRIMARY KEY CHECK (id = 1),
            version INTEGER NOT NULL
        );

        CREATE TABLE providers (
            id TEXT PRIMARY KEY,
            kind TEXT NOT NULL,
            last_sync_at TEXT,
            config_json TEXT
        );

        CREATE TABLE secrets (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            provider_id TEXT NOT NULL REFERENCES providers(id) ON DELETE CASCADE,
            api_ref TEXT NOT NULL,
            display_name TEXT NOT NULL,
            hash TEXT NOT NULL,
            remote_updated_at TEXT,
            created_at TEXT NOT NULL DEFAULT (datetime('now')),
            UNIQUE(provider_id, api_ref)
        );

        CREATE TABLE downloads (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            secret_id INTEGER NOT NULL REFERENCES secrets(id) ON DELETE CASCADE,
            version INTEGER NOT NULL,
            downloaded_at TEXT NOT NULL DEFAULT (datetime('now')),
            file_hash TEXT,
            UNIQUE(secret_id, version)
        );

        CREATE INDEX idx_secrets_hash ON secrets(hash);
        CREATE INDEX idx_secrets_provider ON secrets(provider_id);
        CREATE INDEX idx_downloads_secret ON downloads(secret_id);

        INSERT INTO schema_version (id, version) VALUES (1, 1);
        "#,
    )
    .expect("v1 base schema");
    if !extra_ddl.is_empty() {
        conn.execute_batch(extra_ddl).expect("extra ddl");
    }
}

/// Seed the v1 fixture with one provider, one secret and one download whose
/// `filename` column does not exist yet.
fn seed_v1_rows(path: &Path) {
    let conn = Connection::open(path).expect("open v1 db");
    conn.execute_batch(
        r#"
        INSERT INTO providers (id, kind) VALUES ('aws-prod', 'aws');
        INSERT INTO secrets (provider_id, api_ref, display_name, hash)
            VALUES ('aws-prod', 'arn:aws:secret:db-password', 'db-password', 'deadbeefdeadbeef');
        INSERT INTO downloads (secret_id, version, downloaded_at, file_hash)
            VALUES (1, 3, '2024-01-01T00:00:00Z', 'cafebabe');
        "#,
    )
    .expect("seed rows");
}

/// Write a schema-v5 database: everything v6 has except `downloads.pushed_at`
/// and the two indexes v6 adds. Seeded with one download whose `filename` holds
/// `filename`, so a test can choose between the legacy bare form and the new
/// relative-archive form.
fn write_v5_database(path: &Path, filename: &str) {
    let conn = Connection::open(path).expect("create v5 db");
    conn.execute_batch(
        r#"
        CREATE TABLE schema_version (
            id INTEGER PRIMARY KEY CHECK (id = 1),
            version INTEGER NOT NULL
        );

        CREATE TABLE providers (
            id TEXT PRIMARY KEY,
            kind TEXT NOT NULL,
            last_sync_at TEXT,
            config_json TEXT
        );

        CREATE TABLE secrets (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            provider_id TEXT NOT NULL REFERENCES providers(id) ON DELETE CASCADE,
            api_ref TEXT NOT NULL,
            display_name TEXT NOT NULL,
            hash TEXT NOT NULL,
            description TEXT,
            remote_updated_at TEXT,
            created_at TEXT NOT NULL DEFAULT (datetime('now')),
            UNIQUE(provider_id, api_ref)
        );

        CREATE TABLE downloads (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            secret_id INTEGER NOT NULL REFERENCES secrets(id) ON DELETE CASCADE,
            version INTEGER NOT NULL,
            filename TEXT NOT NULL DEFAULT '',
            downloaded_at TEXT NOT NULL DEFAULT (datetime('now')),
            file_hash TEXT,
            UNIQUE(secret_id, version)
        );

        CREATE TABLE operations (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            operation_type TEXT NOT NULL,
            provider_id TEXT NOT NULL,
            secret_name TEXT NOT NULL,
            details TEXT,
            created_at TEXT NOT NULL DEFAULT (datetime('now'))
        );

        CREATE TABLE credentials (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            provider_id TEXT NOT NULL,
            credential_key TEXT NOT NULL,
            encrypted_value BLOB NOT NULL,
            encryption_method TEXT NOT NULL,
            ssh_pubkey_fingerprint TEXT,
            created_at TEXT NOT NULL DEFAULT (datetime('now')),
            updated_at TEXT NOT NULL DEFAULT (datetime('now')),
            UNIQUE(provider_id, credential_key)
        );

        CREATE TABLE clients (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            cert_fingerprint TEXT NOT NULL UNIQUE,
            cert_pem TEXT NOT NULL,
            issued_at TEXT NOT NULL DEFAULT (datetime('now')),
            revoked INTEGER NOT NULL DEFAULT 0
        );

        CREATE TABLE enrollment_tokens (
            token TEXT PRIMARY KEY,
            created_at TEXT NOT NULL,
            expires_at TEXT NOT NULL,
            used INTEGER NOT NULL DEFAULT 0,
            used_by_client_id TEXT
        );

        INSERT INTO schema_version (id, version) VALUES (1, 5);
        INSERT INTO providers (id, kind) VALUES ('aws-prod', 'aws');
        INSERT INTO secrets (provider_id, api_ref, display_name, hash)
            VALUES ('aws-prod', 'arn:aws:secret:db-password', 'db-password', 'deadbeefdeadbeef');
        "#,
    )
    .expect("v5 schema");
    conn.execute(
        "INSERT INTO downloads (secret_id, version, filename, downloaded_at, file_hash)
         VALUES (1, 3, ?1, '2024-01-01T00:00:00Z', 'cafebabe')",
        [filename],
    )
    .expect("seed v5 download");
}

/// `downloads.filename` for the single seeded row.
fn stored_filename(conn: &Connection) -> String {
    conn.query_row(
        "SELECT filename FROM downloads WHERE secret_id = 1",
        [],
        |r| r.get(0),
    )
    .expect("filename")
}
// ---------------------------------------------------------------------------
// Fresh database
// ---------------------------------------------------------------------------

#[test]
fn fresh_database_is_at_the_current_schema_version() {
    let dir = tempfile::tempdir().expect("tempdir");
    let conn = init_db(&dir.path().join("jaws.db")).expect("init_db");

    assert_eq!(
        schema_version(&conn),
        CURRENT_SCHEMA_VERSION,
        "a fresh database must report the current schema version; \
         if the schema was bumped, bump CURRENT_SCHEMA_VERSION in this test too"
    );

    for table in [
        "schema_version",
        "providers",
        "secrets",
        "downloads",
        "operations",
        "credentials",
        "clients",
        "enrollment_tokens",
    ] {
        assert!(table_exists(&conn, table), "missing table {}", table);
    }

    for index in [
        "idx_secrets_hash",
        "idx_secrets_provider",
        "idx_secrets_provider_name",
        "idx_downloads_secret",
        "idx_downloads_unpushed",
        "idx_operations_created",
        "idx_operations_provider",
        "idx_credentials_provider",
        "idx_clients_name",
        "idx_clients_fingerprint",
    ] {
        assert!(index_exists(&conn, index), "missing index {}", index);
    }
}

#[test]
fn opening_an_existing_database_again_changes_nothing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("jaws.db");

    let first = init_db(&path).expect("first init_db");
    let before = schema_version(&first);
    drop(first);

    let second = init_db(&path).expect("second init_db must not error");
    assert_eq!(schema_version(&second), before);
}

// ---------------------------------------------------------------------------
// Migration chain
// ---------------------------------------------------------------------------

#[test]
fn a_v1_database_migrates_all_the_way_up() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("jaws.db");
    write_v1_database(&path, "");

    let conn = init_db(&path).expect("init_db must migrate a v1 database");

    assert_eq!(schema_version(&conn), CURRENT_SCHEMA_VERSION);

    // v1 -> v2
    assert!(column_exists(&conn, "secrets", "description"));
    assert!(table_exists(&conn, "operations"));
    // v2 -> v3
    assert!(table_exists(&conn, "credentials"));
    // v3 -> v4
    assert!(table_exists(&conn, "clients"));
    assert!(table_exists(&conn, "enrollment_tokens"));
    // v4 -> v5
    assert!(column_exists(&conn, "downloads", "filename"));
    // v5 -> v6
    assert!(column_exists(&conn, "downloads", "pushed_at"));
    assert!(index_exists(&conn, "idx_secrets_provider_name"));
    assert!(index_exists(&conn, "idx_downloads_unpushed"));
}

#[test]
fn a_database_whose_tables_are_ahead_of_its_version_still_migrates() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("jaws.db");

    // This shape exists in the field. `create_tables` has always written the
    // latest schema, but SCHEMA_VERSION was not always bumped alongside it, so
    // databases record version 2 while already having `downloads.filename`.
    // The v4 -> v5 arm then tried to add it again and the database became
    // permanently unopenable: `duplicate column name: filename`, every open,
    // forever.
    write_v1_database(
        &path,
        r#"
        ALTER TABLE secrets ADD COLUMN description TEXT;
        ALTER TABLE downloads ADD COLUMN filename TEXT NOT NULL DEFAULT '';
        UPDATE schema_version SET version = 2;
        "#,
    );

    let conn = init_db(&path).expect(
        "a database whose tables run ahead of its recorded version must still \
         migrate -- the ADD COLUMN steps have to be conditional",
    );

    assert_eq!(schema_version(&conn), CURRENT_SCHEMA_VERSION);
    assert!(column_exists(&conn, "downloads", "filename"));
    assert!(column_exists(&conn, "downloads", "pushed_at"));
    assert!(column_exists(&conn, "secrets", "description"));
    assert!(table_exists(&conn, "credentials"));
    assert!(table_exists(&conn, "clients"));
}

#[test]
fn migration_preserves_rows_and_backfills_pushed_at() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("jaws.db");
    write_v1_database(&path, "");
    seed_v1_rows(&path);

    let conn = init_db(&path).expect("init_db");

    let (name, api_ref): (String, String) = conn
        .query_row(
            "SELECT display_name, api_ref FROM secrets WHERE provider_id = 'aws-prod'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .expect("secret row survived the migration");
    assert_eq!(name, "db-password");
    assert_eq!(api_ref, "arn:aws:secret:db-password");

    // The v5 -> v6 arm treats every pre-existing row as already pushed, because
    // the old model had no split between "saved locally" and "uploaded".
    let (downloaded_at, pushed_at): (String, Option<String>) = conn
        .query_row(
            "SELECT downloaded_at, pushed_at FROM downloads WHERE secret_id = 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .expect("download row survived the migration");
    assert_eq!(
        pushed_at.as_deref(),
        Some(downloaded_at.as_str()),
        "pushed_at must be backfilled from downloaded_at"
    );
}

#[test]
fn the_v6_step_rewrites_legacy_filenames() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("jaws.db");
    // The pre-v6 form: a bare `{name}_{hash}_{version}` filename.
    write_v5_database(&path, "db-password_deadbeefdeadbeef_3");

    let conn = init_db(&path).expect("init_db");
    assert_eq!(
        stored_filename(&conn),
        ".versions/aws-prod/db-password/v3",
        "legacy bare filenames must become relative archive paths"
    );
}

#[test]
fn the_v6_filename_rewrite_is_idempotent() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("jaws.db");
    // Already in the new form, as it would be for a database that reached v6
    // once and had its version rewound, or one written by a partial upgrade.
    // `rewrite_filenames_to_v6` documents itself as idempotent; nothing checked.
    write_v5_database(&path, ".versions/aws-prod/db-password/v3");

    let conn = init_db(&path).expect("init_db");
    assert_eq!(
        stored_filename(&conn),
        ".versions/aws-prod/db-password/v3",
        "a filename already in the new form must be left alone"
    );
}

// ---------------------------------------------------------------------------
// Failure modes
// ---------------------------------------------------------------------------

#[test]
fn a_future_schema_version_is_rejected() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("jaws.db");

    let conn = init_db(&path).expect("init_db");
    drop(conn);

    let raw = open_raw(&path);
    raw.execute("UPDATE schema_version SET version = 99", [])
        .expect("set future version");
    drop(raw);

    let err = init_db(&path).expect_err(
        "a database from a newer jaws must be refused, not opened and operated on blindly",
    );
    let msg = err.to_string();
    assert!(
        msg.contains("99"),
        "error should name the found version: {}",
        msg
    );
    assert!(
        msg.contains(&CURRENT_SCHEMA_VERSION.to_string()),
        "error should name the supported version: {}",
        msg
    );
}

#[test]
fn a_failed_migration_leaves_the_database_untouched() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("jaws.db");

    // A v1 database that already has a `credentials` table. The v1 -> v2 arm
    // succeeds (adds secrets.description, creates `operations`); the v2 -> v3
    // arm then fails on the duplicate table. Everything the first arm did must
    // be rolled back.
    write_v1_database(
        &path,
        "CREATE TABLE credentials (id INTEGER PRIMARY KEY, bogus TEXT);",
    );

    let err = init_db(&path).expect_err("the conflicting migration must fail");
    assert!(
        err.to_string().to_lowercase().contains("credentials"),
        "error should point at the conflict: {}",
        err
    );

    let raw = open_raw(&path);
    assert_eq!(
        schema_version(&raw),
        1,
        "a failed migration must not advance the recorded version"
    );
    assert!(
        !column_exists(&raw, "secrets", "description"),
        "the v1 -> v2 column was committed despite a later failure: the \
         migration is not running in a transaction"
    );
    assert!(
        !table_exists(&raw, "operations"),
        "the v1 -> v2 table was committed despite a later failure: the \
         migration is not running in a transaction"
    );
    drop(raw);

    // And it must fail the same way on a retry rather than hitting a different
    // error from half-applied DDL -- that was the original bug.
    let again = init_db(&path).expect_err("retry must fail identically");
    assert_eq!(again.to_string(), err.to_string());
}
