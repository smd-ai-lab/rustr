use std::{
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};

use rusqlite::{Connection, TransactionBehavior, params};

use crate::Result;

/// One SQLite file, one connection, shared by all domains.
///
/// Calls are short and synchronous. Never call `with` from inside a `with`
/// closure: the lock is not reentrant.
#[derive(Clone)]
pub struct Db(Arc<Mutex<Connection>>);

impl Db {
    pub fn open(path: &Path) -> Result<Db> {
        let conn = Connection::open(path)?;
        // The CLI and the server are separate processes on the same file.
        conn.busy_timeout(Duration::from_secs(5))?;
        conn.pragma_update_and_check(None, "journal_mode", "WAL", |r| r.get::<_, String>(0))?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        Ok(Db(Arc::new(Mutex::new(conn))))
    }

    pub fn with<T>(&self, f: impl FnOnce(&mut Connection) -> Result<T>) -> Result<T> {
        let mut conn = self.0.lock().unwrap_or_else(|p| p.into_inner());
        f(&mut conn)
    }

    /// Apply the steps of one domain that are not applied yet. Step `i` is version `i + 1`.
    /// Steps are append-only: never edit a step that was released.
    pub fn migrate(&self, domain: &str, steps: &[&str]) -> Result<()> {
        self.with(|conn| {
            conn.execute_batch(
                "CREATE TABLE IF NOT EXISTS kernel_migrations (
                    domain TEXT NOT NULL,
                    version INTEGER NOT NULL,
                    PRIMARY KEY (domain, version)
                )",
            )?;
            for (i, sql) in steps.iter().enumerate() {
                let version = i as i64 + 1;
                // Immediate: two processes starting together must not apply a step twice.
                let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
                let done: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM kernel_migrations WHERE domain = ?1 AND version = ?2)",
                    params![domain, version],
                    |r| r.get(0),
                )?;
                if !done {
                    tx.execute_batch(sql)?;
                    tx.execute(
                        "INSERT INTO kernel_migrations (domain, version) VALUES (?1, ?2)",
                        params![domain, version],
                    )?;
                }
                tx.commit()?;
            }
            Ok(())
        })
    }
}
