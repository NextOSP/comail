//! SQLite access. WAL mode: one dedicated writer thread + one reader thread,
//! each owning a Connection. Async callers submit closures and await results,
//! so all repo code is plain synchronous rusqlite.

pub mod migrations;
pub mod repo;

use crate::error::{CoreError, Result};
use crate::files::Files;
use rusqlite::functions::FunctionFlags;
use rusqlite::{Connection, OpenFlags};
use std::path::Path;
use std::sync::mpsc;
use tokio::sync::oneshot;

type Job = Box<dyn FnOnce(&mut Connection) + Send + 'static>;

#[derive(Clone)]
pub struct Db {
    write_tx: mpsc::Sender<Job>,
    read_tx: mpsc::Sender<Job>,
    files: Files,
}

/// Encrypts a database and the files next to it. 32 random bytes; not a
/// password, which would need stretching first.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct DbKey([u8; 32]);

impl DbKey {
    pub fn new(bytes: [u8; 32]) -> Self {
        DbKey(bytes)
    }

    pub(crate) fn bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

impl std::fmt::Debug for DbKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("DbKey(hidden)")
    }
}

#[derive(Debug, Clone, Copy)]
pub struct DbOptions {
    /// Memory each of the database's two connections may use for reads.
    pub page_cache_kib: i64,
    /// Address space each connection maps. No effect with a key.
    pub mmap_bytes: i64,
    /// Encrypts everything on disk. It only works on a database created with
    /// it, and needs the `encryption` feature; a build without it refuses to
    /// start instead of storing mail in the clear.
    pub key: Option<DbKey>,
}

impl Default for DbOptions {
    /// Sized for a desktop with one database open.
    fn default() -> Self {
        DbOptions {
            page_cache_kib: 65_536,
            mmap_bytes: 268_435_456,
            key: None,
        }
    }
}

fn spawn_conn_thread(
    path: std::path::PathBuf,
    name: &str,
    options: DbOptions,
) -> Result<mpsc::Sender<Job>> {
    let (tx, rx) = mpsc::channel::<Job>();
    let mut conn = open_connection(&path, options)?;
    std::thread::Builder::new()
        .name(format!("comail-db-{name}"))
        .spawn(move || {
            while let Ok(job) = rx.recv() {
                run_job(&mut conn, job);
            }
        })
        .map_err(CoreError::Io)?;
    Ok(tx)
}

/// Run one job, keeping the connection thread alive if it panics. A dead
/// writer thread would fail every later write until relaunch. The panicking
/// job's reply sender is dropped while unwinding, so its caller gets an error.
fn run_job(conn: &mut Connection, job: Job) {
    if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| job(conn))).is_err() {
        // Unwinding dropped any rusqlite Transaction (which rolls back); a raw
        // BEGIN would still be open, so close it here.
        if !conn.is_autocommit() {
            let _ = conn.execute_batch("ROLLBACK");
        }
        // Fixed text: the panic payload may quote message content.
        tracing::error!("database job panicked; rolled back and continuing");
    }
}

fn files_for(options: &DbOptions) -> Files {
    options
        .key
        .as_ref()
        .map(Files::encrypted)
        .unwrap_or_default()
}

fn open_connection(path: &Path, options: DbOptions) -> Result<Connection> {
    // Before anything that writes, so a wrong key leaves the file as it is.
    let conn = unlock(path, options.key)?;
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.pragma_update(None, "foreign_keys", "ON")?;
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    // Read-latency tuning: mmap the db file (256 MB window by default) so page reads
    // skip the syscall path, keep a page cache (64 MB by default), and spill temp
    // b-trees (sorts, group-bys) to memory instead of disk.
    conn.pragma_update(None, "mmap_size", options.mmap_bytes)?;
    conn.pragma_update(None, "cache_size", -options.page_cache_kib)?;
    conn.pragma_update(None, "temp_store", "MEMORY")?;
    conn.busy_timeout(std::time::Duration::from_secs(10))?;
    let files = files_for(&options);
    conn.create_scalar_function(
        "blob_name",
        1,
        FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
        move |args| {
            let id: String = args.get(0)?;
            Ok(comail_protocol::blob::BlobId::parse(&id)
                .map_or_else(|| "missing".to_owned(), |id| files.blob_name(&id)))
        },
    )?;
    Ok(conn)
}

/// Open a database and prove that it can be read. A missing database is
/// created; one that is there never is, whatever is wrong with it.
fn unlock(path: &Path, key: Option<DbKey>) -> Result<Connection> {
    let mut flags = OpenFlags::default();
    if path.exists() {
        flags.remove(OpenFlags::SQLITE_OPEN_CREATE);
    }
    if key.is_some() && !cfg!(feature = "encryption") {
        return Err(CoreError::Other(
            "this build can't open encrypted databases".into(),
        ));
    }
    // Before SQLCipher does it: this way OpenSSL doesn't take itself apart when
    // the process exits. A database thread that is still closing would crash.
    #[cfg(feature = "encryption")]
    openssl_sys::init();
    let conn = Connection::open_with_flags(path, flags)?;
    if let Some(key) = key {
        let hex: String = key.0.iter().map(|b| format!("{b:02x}")).collect();
        // Not `pragma_update`: an error there could quote the statement.
        conn.execute_batch(&format!("PRAGMA key = \"x'{hex}'\";"))
            .map_err(|_| CoreError::Other("the database key was refused".into()))?;
        // Plain SQLite ignores the key without a word.
        let version: Option<String> = conn
            .query_row("PRAGMA cipher_version", [], |r| r.get(0))
            .ok();
        if version.is_none_or(|v| v.is_empty()) {
            return Err(CoreError::Other(
                "this build can't open encrypted databases".into(),
            ));
        }
    }
    match conn.query_row("SELECT COUNT(*) FROM sqlite_schema", [], |_| Ok(())) {
        Ok(()) => Ok(conn),
        Err(e) if e.sqlite_error_code() == Some(rusqlite::ErrorCode::NotADatabase) => {
            Err(CoreError::Other(
                match (key.is_some(), is_plain(path)) {
                    (true, true) => "this database is not encrypted, but a key was given",
                    (true, false) => "the key does not open this database",
                    (false, _) => "this database is encrypted or damaged",
                }
                .into(),
            )
            .localized("database_key"))
        }
        Err(e) => Err(e.into()),
    }
}

fn is_plain(path: &Path) -> bool {
    use std::io::Read;
    let mut head = [0u8; 16];
    std::fs::File::open(path)
        .and_then(|mut f| f.read_exact(&mut head))
        .is_ok()
        && &head == b"SQLite format 3\0"
}

impl Db {
    pub(crate) fn set_missing_file(
        &mut self,
        missing: Option<std::sync::Arc<dyn crate::files::MissingFile>>,
    ) {
        self.files.set_missing(missing);
    }

    /// The files kept next to this database.
    pub fn files(&self) -> &Files {
        &self.files
    }

    pub fn open(path: &Path) -> Result<Self> {
        Self::open_with(path, DbOptions::default())
    }

    pub fn open_with(path: &Path, options: DbOptions) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        // Run migrations on a throwaway connection before the threads start.
        {
            let mut conn = open_connection(path, options)?;
            migrations::run(&mut conn)?;
            repo::contacts::backfill_folded(&conn)?;
        }
        let write_tx = spawn_conn_thread(path.to_path_buf(), "writer", options)?;
        let read_tx = spawn_conn_thread(path.to_path_buf(), "reader", options)?;
        Ok(Db {
            write_tx,
            read_tx,
            files: files_for(&options),
        })
    }

    /// Whose mailbox the database at `path` holds. `None`: this device's own, or
    /// there is no database yet. Nothing is changed or upgraded.
    pub fn role(
        path: &Path,
        options: DbOptions,
    ) -> Result<Option<crate::replication::schema::Role>> {
        if !path.is_file() {
            return Ok(None);
        }
        let conn = open_connection(path, options)?;
        let known: bool = conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM sqlite_schema WHERE name = 'sync_state')",
            [],
            |r| r.get(0),
        )?;
        match known {
            true => crate::replication::schema::role(&conn),
            false => Ok(None),
        }
    }

    /// The settings of this device in the database at `path`, which nothing else
    /// has open. Nothing is changed or upgraded.
    pub fn device_settings(
        path: &Path,
        options: DbOptions,
    ) -> Result<serde_json::Map<String, serde_json::Value>> {
        if !path.is_file() {
            return Ok(Default::default());
        }
        crate::replication::schema::device_settings(&open_connection(path, options)?)
    }

    /// Close the files, whoever still holds this. Every later call fails.
    pub async fn close(&self) -> Result<()> {
        // The writer last: it then clears the write-ahead log.
        for tx in [&self.read_tx, &self.write_tx] {
            self.call(tx, |conn| {
                *conn = Connection::open_in_memory()?;
                Ok(())
            })
            .await?;
        }
        Ok(())
    }

    async fn call<T, F>(&self, tx: &mpsc::Sender<Job>, f: F) -> Result<T>
    where
        T: Send + 'static,
        F: FnOnce(&mut Connection) -> Result<T> + Send + 'static,
    {
        let (reply_tx, reply_rx) = oneshot::channel();
        tx.send(Box::new(move |conn| {
            let _ = reply_tx.send(f(conn));
        }))
        .map_err(|_| CoreError::Other("db thread gone".into()))?;
        // Fails when the job panicked (see `run_job`) before replying.
        reply_rx
            .await
            .map_err(|_| CoreError::Other("db call dropped".into()))?
    }

    /// Run a write (or transactional) closure on the writer connection.
    pub async fn write<T, F>(&self, f: F) -> Result<T>
    where
        T: Send + 'static,
        F: FnOnce(&mut Connection) -> Result<T> + Send + 'static,
    {
        // Only a server and its copies run commands as ops.
        match crate::replication::current_op() {
            Some(op) => {
                self.call(&self.write_tx, move |conn| {
                    crate::replication::marked(conn, &op, f)
                })
                .await
            }
            None => self.call(&self.write_tx, f).await,
        }
    }

    /// Run a read-only closure on the reader connection.
    pub async fn read<T, F>(&self, f: F) -> Result<T>
    where
        T: Send + 'static,
        F: FnOnce(&mut Connection) -> Result<T> + Send + 'static,
    {
        self.call(&self.read_tx, f).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn panicking_job_errors_and_writer_keeps_running() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("t.db")).unwrap();
        db.write(|c| Ok(c.execute_batch("CREATE TABLE t (v INTEGER)")?))
            .await
            .unwrap();

        // Panic mid-transaction, both with a rusqlite Transaction and a raw
        // BEGIN: the caller sees an error and nothing is committed.
        let res = db
            .write(|c| -> Result<()> {
                let tx = c.transaction()?;
                tx.execute("INSERT INTO t VALUES (1)", [])?;
                panic!("boom");
            })
            .await;
        assert!(res.is_err());
        let res = db
            .write(|c| -> Result<()> {
                c.execute_batch("BEGIN; INSERT INTO t VALUES (2);")?;
                panic!("boom");
            })
            .await;
        assert!(res.is_err());

        // The writer thread survived and the connection is usable again.
        let (autocommit, count) = db
            .write(|c| {
                let autocommit = c.is_autocommit();
                c.execute("INSERT INTO t VALUES (3)", [])?;
                let n: i64 = c.query_row("SELECT COUNT(*) FROM t", [], |r| r.get(0))?;
                Ok((autocommit, n))
            })
            .await
            .unwrap();
        assert!(autocommit);
        assert_eq!(count, 1);
    }
}

#[cfg(test)]
pub(crate) mod testutil {
    use rusqlite::{Connection, params};

    /// In-memory DB with all migrations applied.
    pub fn conn() -> Connection {
        let mut c = Connection::open_in_memory().unwrap();
        super::migrations::run(&mut c).unwrap();
        c
    }

    /// Account 1 with an inbox folder 1, the minimum most repos need.
    pub fn seed_account(c: &Connection) {
        c.execute(
            "INSERT INTO accounts (id, email, provider, auth_kind, username,
             imap_host, imap_port, smtp_host, smtp_port, created_at)
             VALUES (1,'me@test.dev','imap','password','me','h',993,'h',587,0)",
            [],
        )
        .unwrap();
        c.execute(
            "INSERT INTO folders (id, account_id, imap_name, role) VALUES (1,1,'INBOX','inbox')",
            [],
        )
        .unwrap();
    }

    /// One incoming message in its own thread; returns (thread_id, message_id).
    pub fn seed_message(
        c: &Connection,
        from_addr: &str,
        subject: &str,
        is_automated: bool,
    ) -> (i64, i64) {
        c.execute(
            "INSERT INTO threads (account_id, subject_norm, unread_count, last_message_at)
             VALUES (1, ?1, 1, 1000)",
            params![subject.to_lowercase()],
        )
        .unwrap();
        let thread_id = c.last_insert_rowid();
        c.execute(
            "INSERT INTO messages (thread_id, account_id, folder_id, uid, message_id, subject,
             from_addr, date, is_read, is_automated, is_draft, is_outgoing)
             VALUES (?1, 1, 1, ?1, 'mid-' || ?1, ?2, ?3, 1000, 0, ?4, 0, 0)",
            params![thread_id, subject, from_addr, is_automated as i64],
        )
        .unwrap();
        let msg_id = c.last_insert_rowid();
        (thread_id, msg_id)
    }
}
