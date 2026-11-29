//! Every table a fresh vault creates has a scope (`helios_vault::scope`),
//! and every table declared there exists.

use std::collections::BTreeSet;

use helios_vault::scope::{Kind, SCOPES};
use helios_vault_sqlite::SqliteStore;
use rusqlite::Connection;

#[test]
fn every_table_of_a_fresh_vault_has_a_scope() {
    let dir = std::env::temp_dir().join(format!("helios-vault-scope-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("vault.db");
    drop(SqliteStore::open(&path).unwrap());

    let db = Connection::open(&path).unwrap();
    let mut statement = db
        .prepare("SELECT name FROM sqlite_schema WHERE type = 'table' AND name NOT LIKE 'sqlite_%'")
        .unwrap();
    let tables: BTreeSet<String> = statement
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    drop(statement);
    drop(db);
    let _ = std::fs::remove_dir_all(&dir);

    let declared: BTreeSet<String> = SCOPES
        .iter()
        .filter(|e| e.kind == Kind::Table)
        .map(|e| e.name.to_string())
        .collect();
    let missing: Vec<_> = tables.difference(&declared).collect();
    assert!(
        missing.is_empty(),
        "tables a fresh vault creates with no scope: {missing:?}; add each to \
         `helios_vault::scope::SCOPES` with its scope (Scope::Library or \
         Scope::Node) and a one-line reason; when unsure, Scope::Library"
    );
    let gone: Vec<_> = declared.difference(&tables).collect();
    assert!(
        gone.is_empty(),
        "tables declared in `helios_vault::scope::SCOPES` that no migration \
         creates: {gone:?}; remove them"
    );
}
