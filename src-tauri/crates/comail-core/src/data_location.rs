//! Where comail keeps its data, and moving it to another folder.
//!
//! The default data folder (`<OS data dir>/comail`) always holds a tiny
//! pointer file, `data-location.json`. When the user picked another folder in
//! Settings it names that folder; it is read once at startup, before the
//! database opens. Logs, the keyring lock and the pointer itself always stay in
//! the default folder, and secrets live in the OS keyring, so none of them move.
//!
//! Data is never moved while the app runs (the database, sync actors and the
//! embedding worker all hold files open). Settings records a *pending* move in
//! the pointer and restarts; the next launch, before anything opens the
//! database, copies the data, verifies it byte for byte, switches the pointer,
//! and only then removes the old copy (when asked to). Any failure before the
//! switch removes the partial copy and keeps using the old folder untouched.
//!
//! If the configured folder is missing or unusable at startup (an unplugged
//! drive, say), comail falls back to the default folder and reports it to the
//! UI instead of creating an empty mailbox in the configured place. The pointer
//! is left alone, so the next launch uses the folder again once it is back.

use crate::config::Paths;
use crate::error::{CoreError, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

/// Pointer file name, kept in the default data folder.
pub const POINTER_FILE: &str = "data-location.json";
/// Serializes startup moves between processes launched at the same time
/// (the single-instance guard is not up yet when the move runs).
const LOCK_FILE: &str = "data-location.lock";
/// Written into a destination while a copy is in progress. A folder holding it
/// is never treated as usable comail data, and the next attempt may clear it.
const INCOMPLETE_MARKER: &str = ".comail-move-incomplete";
const DB_FILE: &str = "comail.db";

/// Everything comail stores in a data folder. Only these entries are copied,
/// verified and (after a successful move) removed; anything else a user keeps
/// in the same folder is never touched.
const DATA_ENTRIES: &[&str] = &[
    "comail.db",
    "comail.db-wal",
    "comail.db-journal",
    "mail",
    "attachments",
    "draft_attachments",
    "models",
    "avatars",
    "tmp",
];
/// Rebuilt by SQLite on open; removed with the old copy but never copied.
const DB_SHM: &str = "comail.db-shm";

/// Entries that do not make a folder "not empty": OS clutter, and the files
/// that always live in the default folder (logs, keyring lock, pointer).
fn ignorable(name: &str) -> bool {
    name.starts_with('.')
        || matches!(
            name,
            "Thumbs.db"
                | "desktop.ini"
                | "$RECYCLE.BIN"
                | "System Volume Information"
                | "logs"
                | "keyring.lock"
                | POINTER_FILE
                | LOCK_FILE
        )
        || name.starts_with("data-location.json")
}

// ---------------------------------------------------------------------------
// Pointer file
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MoveMode {
    /// Copy the current data into an empty folder.
    Copy,
    /// The folder already holds comail data: switch to it, copy nothing.
    UseExisting,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingMove {
    /// Destination folder; `None` means the default folder.
    #[serde(default)]
    pub to: Option<PathBuf>,
    pub mode: MoveMode,
    /// Remove the old copy once the new one is verified and in use.
    #[serde(default)]
    pub delete_old: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Pointer {
    /// Custom data folder; `None` means the default folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data_dir: Option<PathBuf>,
    /// A move to carry out at the next launch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_move: Option<PendingMove>,
}

/// Read the pointer from the default folder. A missing file is the default
/// location; an unreadable or malformed one is an error (we don't know where
/// the data is, so we must not guess silently).
pub fn read_pointer(default_dir: &Path) -> io::Result<Pointer> {
    match fs::read(default_dir.join(POINTER_FILE)) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Pointer::default()),
        Err(e) => Err(e),
    }
}

/// Atomically replace the pointer (write a temp file, flush, rename). The
/// default location with nothing pending removes the file instead.
pub fn write_pointer(default_dir: &Path, pointer: &Pointer) -> io::Result<()> {
    let path = default_dir.join(POINTER_FILE);
    if *pointer == Pointer::default() {
        return match fs::remove_file(&path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    fs::create_dir_all(default_dir)?;
    let tmp = default_dir.join(format!("{POINTER_FILE}.tmp"));
    {
        use std::io::Write;
        let mut file = fs::File::create(&tmp)?;
        file.write_all(&serde_json::to_vec_pretty(pointer).map_err(io::Error::other)?)?;
        file.sync_all()?;
    }
    fs::rename(&tmp, &path)
}

/// Exclusive lock on `<default>/data-location.lock`, held while the startup
/// move runs and while Settings rewrites the pointer.
pub struct LocationLock(#[allow(dead_code)] Option<fs::File>);

pub fn lock(default_dir: &Path) -> LocationLock {
    let file = fs::create_dir_all(default_dir).and_then(|_| {
        fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(default_dir.join(LOCK_FILE))
    });
    match file {
        Ok(file) => match file.lock() {
            Ok(()) => LocationLock(Some(file)),
            Err(error) => {
                tracing::warn!(%error, "data location lock unavailable");
                LocationLock(None)
            }
        },
        Err(error) => {
            tracing::warn!(%error, "data location lock unavailable");
            LocationLock(None)
        }
    }
}

// ---------------------------------------------------------------------------
// Folder inspection
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FolderState {
    Missing,
    /// Empty apart from OS clutter and default-folder housekeeping files.
    Empty,
    /// Holds a comail database.
    ComailData,
    /// A copy into this folder was interrupted; its comail entries are ours.
    IncompleteMove,
    /// Holds something else.
    Other,
}

pub fn inspect(dir: &Path) -> io::Result<FolderState> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(FolderState::Missing),
        Err(e) => return Err(e),
    };
    let mut names = Vec::new();
    for entry in entries {
        names.push(entry?.file_name().to_string_lossy().into_owned());
    }
    if names.iter().any(|n| n == INCOMPLETE_MARKER) {
        return Ok(FolderState::IncompleteMove);
    }
    if dir.join(DB_FILE).is_file() {
        return Ok(FolderState::ComailData);
    }
    if names.iter().all(|n| ignorable(n)) {
        Ok(FolderState::Empty)
    } else {
        Ok(FolderState::Other)
    }
}

/// Does `dir` hold any entry a copy would write?
fn has_data_entries(dir: &Path) -> bool {
    DATA_ENTRIES
        .iter()
        .chain(&[DB_SHM])
        .any(|name| fs::symlink_metadata(dir.join(name)).is_ok())
}

/// Create and remove a probe file to prove the folder accepts writes.
fn probe_writable(dir: &Path) -> io::Result<()> {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    let probe = dir.join(format!(".comail-write-test-{}-{nanos}", std::process::id()));
    let result = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
        .and_then(|mut f| {
            use std::io::Write;
            f.write_all(b"comail")?;
            f.sync_all()
        });
    let _ = fs::remove_file(&probe);
    result
}

/// Can comail run from this existing data folder right now?
pub fn check_usable(dir: &Path) -> std::result::Result<(), String> {
    match inspect(dir) {
        Ok(FolderState::ComailData) => {}
        Ok(FolderState::Missing) => return Err("folder not found".into()),
        Ok(FolderState::IncompleteMove) => return Err("an earlier copy was not finished".into()),
        Ok(_) => return Err("no comail data in the folder".into()),
        Err(e) => return Err(format!("can't read the folder: {e}")),
    }
    fs::File::open(dir.join(DB_FILE)).map_err(|e| format!("can't read the database: {e}"))?;
    probe_writable(dir).map_err(|e| format!("can't write to the folder: {e}"))
}

/// Best-effort "same folder" check that sees through symlinks and, on
/// case-insensitive file systems, case differences.
fn normalized(path: &Path) -> PathBuf {
    if let Ok(path) = fs::canonicalize(path) {
        return path;
    }
    // Not created yet: resolve the part that exists.
    match (path.parent(), path.file_name()) {
        (Some(parent), Some(name)) => normalized(parent).join(name),
        _ => path.to_path_buf(),
    }
}

pub fn same_dir(a: &Path, b: &Path) -> bool {
    a == b || normalized(a) == normalized(b)
}

fn nested(inner: &Path, outer: &Path) -> bool {
    let (inner, outer) = (normalized(inner), normalized(outer));
    inner != outer && inner.starts_with(&outer)
}

// ---------------------------------------------------------------------------
// Choosing a destination
// ---------------------------------------------------------------------------

/// Why a destination was refused. `code()` is the i18n key suffix.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TargetError {
    NotAbsolute,
    Missing,
    SameFolder,
    InsideCurrent,
    ContainsCurrent,
    NotEmpty,
    NotWritable(String),
    Unreadable(String),
}

impl TargetError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::NotAbsolute | Self::Missing => "data_location_missing",
            Self::SameFolder => "data_location_same",
            Self::InsideCurrent | Self::ContainsCurrent => "data_location_nested",
            Self::NotEmpty => "data_location_not_empty",
            Self::NotWritable(_) => "data_location_not_writable",
            Self::Unreadable(_) => "data_location_unreadable",
        }
    }
}

impl std::fmt::Display for TargetError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotAbsolute => write!(f, "choose a full folder path"),
            Self::Missing => write!(f, "folder not found"),
            Self::SameFolder => write!(f, "comail already uses this folder"),
            Self::InsideCurrent => write!(f, "the folder is inside the current data folder"),
            Self::ContainsCurrent => write!(f, "the folder contains the current data folder"),
            Self::NotEmpty => write!(f, "the folder isn't empty"),
            Self::NotWritable(e) => write!(f, "can't write to the folder: {e}"),
            Self::Unreadable(e) => write!(f, "can't read the folder: {e}"),
        }
    }
}

impl From<TargetError> for CoreError {
    fn from(error: TargetError) -> Self {
        let code = error.code();
        CoreError::Other(error.to_string()).localized(code)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TargetCheck {
    /// The folder the data would live in (may be `<picked>/comail`).
    pub target: PathBuf,
    pub is_default: bool,
    pub mode: MoveMode,
}

/// Validate a destination. `picked == None` means the default folder.
///
/// An empty folder (or one holding a previous comail data folder) is used as
/// is; any other non-empty folder gets a `comail` subfolder so the data never
/// mixes with the user's own files.
pub fn check_target(
    default_dir: &Path,
    current_dir: &Path,
    picked: Option<&Path>,
) -> std::result::Result<TargetCheck, TargetError> {
    let is_default = picked.is_none_or(|p| same_dir(p, default_dir));
    let picked = picked.unwrap_or(default_dir);
    if !picked.is_absolute() {
        return Err(TargetError::NotAbsolute);
    }
    let read = |dir: &Path| inspect(dir).map_err(|e| TargetError::Unreadable(e.to_string()));
    let mut target = picked.to_path_buf();
    let mut state = read(picked)?;
    match state {
        // A new folder is fine (the move creates it) when its parent exists,
        // e.g. the `<picked>/comail` suggested by an earlier check.
        FolderState::Missing if !is_default && !picked.parent().is_some_and(Path::is_dir) => {
            return Err(TargetError::Missing);
        }
        FolderState::Other if !is_default => {
            target = picked.join("comail");
            state = read(&target)?;
            if state == FolderState::Other {
                return Err(TargetError::NotEmpty);
            }
        }
        // The default folder is comail's own: leftovers from older versions
        // are fine as long as nothing would be overwritten.
        FolderState::Other if has_data_entries(picked) => return Err(TargetError::NotEmpty),
        _ => {}
    }
    if same_dir(&target, current_dir) {
        return Err(TargetError::SameFolder);
    }
    if nested(&target, current_dir) {
        return Err(TargetError::InsideCurrent);
    }
    if nested(current_dir, &target) {
        return Err(TargetError::ContainsCurrent);
    }
    let mode = match state {
        FolderState::ComailData => {
            check_usable(&target).map_err(TargetError::Unreadable)?;
            MoveMode::UseExisting
        }
        // Empty, missing, or only our own unfinished copy (cleared first).
        _ => MoveMode::Copy,
    };
    // Probe the folder itself, or the folder it will be created in.
    let probe_in = if target.exists() {
        target.as_path()
    } else {
        picked
    };
    if probe_in.exists() {
        probe_writable(probe_in).map_err(|e| TargetError::NotWritable(e.to_string()))?;
    } else if let Some(parent) = probe_in.parent().filter(|p| p.exists()) {
        probe_writable(parent).map_err(|e| TargetError::NotWritable(e.to_string()))?;
    }
    Ok(TargetCheck {
        target,
        is_default,
        mode,
    })
}

// ---------------------------------------------------------------------------
// Copy / verify / remove
// ---------------------------------------------------------------------------

/// Totals for a copied tree.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CopyStats {
    pub files: u64,
    pub bytes: u64,
}

/// Size of the comail data in `dir` (only the entries comail owns).
pub fn data_usage(dir: &Path) -> CopyStats {
    fn walk(path: &Path, stats: &mut CopyStats) {
        let Ok(meta) = fs::metadata(path) else { return };
        if meta.is_dir() {
            if let Ok(entries) = fs::read_dir(path) {
                for entry in entries.flatten() {
                    walk(&entry.path(), stats);
                }
            }
        } else {
            stats.files += 1;
            stats.bytes += meta.len();
        }
    }
    let mut stats = CopyStats::default();
    for name in DATA_ENTRIES {
        walk(&dir.join(name), &mut stats);
    }
    stats
}

/// Files whose loss can't be repaired by downloading again: flush them to
/// disk before the pointer switches. Caches are re-fetched if a crash eats them.
fn must_sync(rel: &Path) -> bool {
    rel.components()
        .next()
        .and_then(|c| c.as_os_str().to_str())
        .is_some_and(|first| first.starts_with(DB_FILE) || first == "draft_attachments")
}

fn copy_tree(src: &Path, dst: &Path, rel: &Path, stats: &mut CopyStats) -> io::Result<()> {
    // Follow symlinks: the copy must hold the data itself.
    let meta = fs::metadata(src)?;
    if meta.is_dir() {
        fs::create_dir(dst)?;
        for entry in fs::read_dir(src)? {
            let entry = entry?;
            let name = entry.file_name();
            copy_tree(&entry.path(), &dst.join(&name), &rel.join(&name), stats)?;
        }
    } else {
        let bytes = fs::copy(src, dst)?;
        if must_sync(rel) {
            fs::OpenOptions::new().write(true).open(dst)?.sync_all()?;
        }
        stats.files += 1;
        stats.bytes += bytes;
    }
    Ok(())
}

fn same_contents(a: &Path, b: &Path) -> io::Result<bool> {
    let (mut fa, mut fb) = (fs::File::open(a)?, fs::File::open(b)?);
    if fa.metadata()?.len() != fb.metadata()?.len() {
        return Ok(false);
    }
    let mut ba = vec![0u8; 1 << 20];
    let mut bb = vec![0u8; 1 << 20];
    loop {
        let n = read_full(&mut fa, &mut ba)?;
        let m = read_full(&mut fb, &mut bb)?;
        if n != m || ba[..n] != bb[..m] {
            return Ok(false);
        }
        if n == 0 {
            return Ok(true);
        }
    }
}

fn read_full(file: &mut fs::File, buf: &mut [u8]) -> io::Result<usize> {
    let mut filled = 0;
    while filled < buf.len() {
        match file.read(&mut buf[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(filled)
}

/// Check that every file under `src` exists under `dst` with identical bytes.
fn verify_tree(src: &Path, dst: &Path, stats: &mut CopyStats) -> io::Result<()> {
    let meta = fs::metadata(src)?;
    if meta.is_dir() {
        if !fs::metadata(dst)?.is_dir() {
            return Err(io::Error::other(format!(
                "{} is not a folder",
                dst.display()
            )));
        }
        for entry in fs::read_dir(src)? {
            let entry = entry?;
            verify_tree(&entry.path(), &dst.join(entry.file_name()), stats)?;
        }
    } else {
        if !same_contents(src, dst)? {
            return Err(io::Error::other(format!(
                "{} differs from the original",
                dst.display()
            )));
        }
        stats.files += 1;
        stats.bytes += meta.len();
    }
    Ok(())
}

/// Remove the entries comail owns from `dir`. Returns the first error but
/// tries every entry.
pub fn remove_data_entries(dir: &Path) -> io::Result<()> {
    let mut first_error = None;
    for name in DATA_ENTRIES.iter().chain(&[DB_SHM]) {
        let path = dir.join(name);
        let result = match fs::symlink_metadata(&path) {
            Ok(meta) if meta.is_dir() => fs::remove_dir_all(&path),
            Ok(_) => fs::remove_file(&path),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e),
        };
        if let Err(e) = result {
            first_error.get_or_insert(e);
        }
    }
    first_error.map_or(Ok(()), Err)
}

/// Fold the WAL into the database so the copy is one consistent file, then
/// close. Waits for a straggling writer (the previous process exiting).
fn checkpoint(db: &Path) -> Result<()> {
    if !db.is_file() {
        return Ok(());
    }
    let conn = rusqlite::Connection::open(db)?;
    conn.busy_timeout(std::time::Duration::from_secs(30))?;
    let _: (i64, i64, i64) = conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| {
        Ok((r.get(0)?, r.get(1)?, r.get(2)?))
    })?;
    conn.close().map_err(|(_, e)| e)?;
    Ok(())
}

/// Copy comail's data from `source` into `target`, then verify it byte for
/// byte. `target` must be empty (or hold only our own unfinished copy). On any
/// error the partial copy is removed and `source` is left as it was.
pub fn copy_data(source: &Path, target: &Path) -> Result<CopyStats> {
    fs::create_dir_all(target)?;
    // Only ever write (and on failure remove) names that weren't there before,
    // so nothing already in the destination can be overwritten or deleted.
    match inspect(target)? {
        FolderState::IncompleteMove => remove_data_entries(target)?,
        FolderState::ComailData => {
            return Err(CoreError::Other(
                "the destination already holds comail data".into(),
            ));
        }
        _ if has_data_entries(target) => {
            return Err(CoreError::Other("the destination isn't empty".into()));
        }
        _ => {}
    }
    let marker = target.join(INCOMPLETE_MARKER);
    fs::write(&marker, b"comail is copying its data here\n")?;

    let run = || -> Result<CopyStats> {
        checkpoint(&source.join(DB_FILE))?;
        let mut copied = CopyStats::default();
        for name in DATA_ENTRIES {
            let src = source.join(name);
            if fs::symlink_metadata(&src).is_ok() {
                copy_tree(&src, &target.join(name), Path::new(name), &mut copied)?;
            }
        }
        // Re-read both sides: also catches the source changing mid-copy.
        let mut verified = CopyStats::default();
        for name in DATA_ENTRIES {
            let src = source.join(name);
            if fs::symlink_metadata(&src).is_ok() {
                verify_tree(&src, &target.join(name), &mut verified)?;
            }
        }
        if verified != copied {
            return Err(CoreError::Other(
                "the data changed while it was being copied".into(),
            ));
        }
        Ok(copied)
    };
    match run() {
        Ok(stats) => {
            fs::remove_file(&marker)?;
            Ok(stats)
        }
        Err(error) => {
            if let Err(cleanup) = remove_data_entries(target) {
                tracing::warn!(%cleanup, "could not remove a partial data copy");
            }
            let _ = fs::remove_file(&marker);
            Err(error)
        }
    }
}

// ---------------------------------------------------------------------------
// Swapping the data for a copy of a server's
// ---------------------------------------------------------------------------

const SWAP_FILE: &str = "server-switch.json";

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Swap {
    staging: PathBuf,
    backup: PathBuf,
    /// The old data is out of the way; what is in the folder now is new.
    cleared: bool,
}

/// What a swap exchanges. Downloaded models stay: any mailbox can use them.
fn swapped() -> impl Iterator<Item = &'static str> {
    DATA_ENTRIES
        .iter()
        .copied()
        .filter(|name| *name != "models")
}

/// Put the data in `staging` in the place of the data in `data_dir`, which
/// goes to the new folder `backup`. Both databases must be closed, and all
/// three on one disk. Once this has begun, [`finish_swap`] completes it.
pub fn swap(data_dir: &Path, staging: &Path, backup: &Path) -> Result<()> {
    if backup.exists() {
        return Err(CoreError::Other("the backup folder exists already".into()));
    }
    if !staging.join(DB_FILE).is_file() {
        return Err(CoreError::Other("there is no new data to use".into()));
    }
    checkpoint(&staging.join(DB_FILE))?;
    checkpoint(&data_dir.join(DB_FILE))?;
    fs::create_dir_all(backup)?;
    write_swap(
        data_dir,
        &Swap {
            staging: staging.to_owned(),
            backup: backup.to_owned(),
            cleared: false,
        },
    )?;
    finish_swap(data_dir)
}

/// Delete the data in a folder, the database first: what a crash leaves behind
/// belongs to no database. Downloaded models, logs and backups stay. The
/// database must be closed.
pub fn erase(data_dir: &Path) -> Result<()> {
    let first = [DB_FILE, DB_SHM];
    for name in first.into_iter().chain(swapped()) {
        let path = data_dir.join(name);
        let gone = match fs::symlink_metadata(&path) {
            Ok(meta) if meta.is_dir() => fs::remove_dir_all(&path),
            Ok(_) => fs::remove_file(&path),
            Err(e) => Err(e),
        };
        match gone {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e.into()),
            _ => {}
        }
    }
    Ok(())
}

fn write_swap(data_dir: &Path, swap: &Swap) -> Result<()> {
    let temp = data_dir.join(format!("{SWAP_FILE}.tmp"));
    let mut file = fs::File::create(&temp)?;
    io::Write::write_all(&mut file, &serde_json::to_vec(swap)?)?;
    file.sync_all()?;
    fs::rename(&temp, data_dir.join(SWAP_FILE))?;
    Ok(())
}

/// Complete a [`swap`] that was interrupted. Does nothing when none was.
pub fn finish_swap(data_dir: &Path) -> Result<()> {
    let mut swap: Swap = match fs::read(data_dir.join(SWAP_FILE)) {
        Ok(bytes) => serde_json::from_slice(&bytes)?,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.into()),
    };
    let shift = |from: &Path, to: &Path| -> io::Result<()> {
        // An index of the closed database; it must not meet another one.
        let _ = fs::remove_file(from.join(DB_SHM));
        for name in swapped() {
            if fs::symlink_metadata(from.join(name)).is_ok() {
                fs::rename(from.join(name), to.join(name))?;
            }
        }
        Ok(())
    };
    if !swap.cleared {
        shift(data_dir, &swap.backup)?;
        swap.cleared = true;
        write_swap(data_dir, &swap)?;
    }
    shift(&swap.staging, data_dir)?;
    let _ = fs::remove_dir_all(&swap.staging);
    fs::remove_file(data_dir.join(SWAP_FILE))?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Startup
// ---------------------------------------------------------------------------

/// Something the UI should tell the user about the data folder this launch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum Notice {
    /// The data was copied to `to` and is in use there.
    Moved {
        from: PathBuf,
        to: PathBuf,
        old_removed: bool,
        cleanup_error: Option<String>,
    },
    /// Switched to a folder that already held comail data.
    SwitchedToExisting { from: PathBuf, to: PathBuf },
    /// The move failed; the old folder is still in use and unchanged.
    MoveFailed { to: PathBuf, error: String },
    /// The configured folder can't be used; running from the default folder.
    Unavailable { configured: PathBuf, reason: String },
    /// The pointer file is damaged; running from the default folder.
    PointerUnreadable { reason: String },
}

/// The data location for this launch, as the UI sees it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocationReport {
    pub default_dir: PathBuf,
    /// The folder in use this launch.
    pub data_dir: PathBuf,
    /// The custom folder named by the pointer (may differ from `data_dir`
    /// when it was unavailable at startup).
    pub configured_dir: Option<PathBuf>,
    pub pending_move: Option<PendingMove>,
    pub notice: Option<Notice>,
}

impl LocationReport {
    /// Running from the default folder only because the configured one failed.
    pub fn fell_back(&self) -> bool {
        matches!(
            self.notice,
            Some(Notice::Unavailable { .. } | Notice::PointerUnreadable { .. })
        )
    }
}

/// Resolve the data folder for this launch, carrying out a pending move first.
/// Never fails: worst case it runs from the default folder and says why.
pub fn resolve_at_startup(default_dir: &Path) -> (Paths, LocationReport) {
    let _lock = lock(default_dir);
    let report = resolve_locked(default_dir);
    (Paths::at(report.data_dir.clone()), report)
}

fn resolve_locked(default_dir: &Path) -> LocationReport {
    let mut report = LocationReport {
        default_dir: default_dir.to_path_buf(),
        data_dir: default_dir.to_path_buf(),
        configured_dir: None,
        pending_move: None,
        notice: None,
    };
    let mut pointer = match read_pointer(default_dir) {
        Ok(pointer) => pointer,
        Err(error) => {
            tracing::error!(%error, "data location pointer unreadable; using the default folder");
            report.notice = Some(Notice::PointerUnreadable {
                reason: error.to_string(),
            });
            return report;
        }
    };
    report.configured_dir = pointer.data_dir.clone();
    if let Some(dir) = &pointer.data_dir {
        match check_usable(dir) {
            Ok(()) => report.data_dir = dir.clone(),
            Err(reason) => {
                tracing::error!(dir = %dir.display(), %reason, "data folder unavailable; using the default folder");
                report.notice = Some(Notice::Unavailable {
                    configured: dir.clone(),
                    reason,
                });
            }
        }
    }
    let Some(pending) = pointer.pending_move.take() else {
        return report;
    };
    if report.notice.is_some() {
        // The data to move isn't reachable; drop the move rather than retry
        // it on every launch. The user can schedule it again.
        if let Err(error) = write_pointer(default_dir, &pointer) {
            tracing::warn!(%error, "could not clear the pending data move");
        }
        return report;
    }
    // Its folders are named by their full paths, so it can't wait until after.
    if let Err(error) = finish_swap(&report.data_dir) {
        tracing::error!(%error, "changing over to a server is unfinished; moving the data later");
        report.pending_move = Some(pending);
        return report;
    }
    let (data_dir, notice) = run_move(default_dir, &report.data_dir, &pending, &mut pointer);
    report.data_dir = data_dir;
    report.configured_dir = pointer.data_dir.clone();
    report.notice = notice;
    report
}

/// Carry out `pending` from `source`. Returns the folder to use and what to
/// tell the user. The pointer is rewritten either way (pending cleared).
fn run_move(
    default_dir: &Path,
    source: &Path,
    pending: &PendingMove,
    pointer: &mut Pointer,
) -> (PathBuf, Option<Notice>) {
    let target = pending
        .to
        .clone()
        .unwrap_or_else(|| default_dir.to_path_buf());
    let failed = |pointer: &Pointer, error: String| {
        tracing::error!(to = %target.display(), %error, "data move failed; keeping the current folder");
        if let Err(error) = write_pointer(default_dir, pointer) {
            tracing::warn!(%error, "could not clear the pending data move");
        }
        (
            source.to_path_buf(),
            Some(Notice::MoveFailed {
                to: target.clone(),
                error,
            }),
        )
    };
    if same_dir(&target, source) {
        let _ = write_pointer(default_dir, pointer);
        return (source.to_path_buf(), None);
    }
    let switched = Pointer {
        data_dir: (!same_dir(&target, default_dir)).then(|| target.clone()),
        pending_move: None,
    };
    match pending.mode {
        MoveMode::UseExisting => {
            if let Err(reason) = check_usable(&target) {
                return failed(&*pointer, reason);
            }
            if let Err(error) = write_pointer(default_dir, &switched) {
                return failed(&*pointer, error.to_string());
            }
            *pointer = switched;
            tracing::info!(from = %source.display(), to = %target.display(), "switched to an existing data folder");
            (
                target.clone(),
                Some(Notice::SwitchedToExisting {
                    from: source.to_path_buf(),
                    to: target,
                }),
            )
        }
        MoveMode::Copy => {
            let started = std::time::Instant::now();
            tracing::info!(from = %source.display(), to = %target.display(), "moving the data folder");
            let stats = match copy_data(source, &target) {
                Ok(stats) => stats,
                Err(error) => return failed(&*pointer, error.to_string()),
            };
            if let Err(error) = write_pointer(default_dir, &switched) {
                // The pointer still names the old folder: drop the new copy.
                let _ = remove_data_entries(&target);
                return failed(&*pointer, error.to_string());
            }
            *pointer = switched;
            tracing::info!(
                files = stats.files,
                bytes = stats.bytes,
                secs = started.elapsed().as_secs(),
                "data folder copied and verified"
            );
            let (old_removed, cleanup_error) = if pending.delete_old {
                match remove_data_entries(source) {
                    Ok(()) => (true, None),
                    Err(error) => {
                        tracing::warn!(%error, "could not remove the old data copy");
                        (false, Some(error.to_string()))
                    }
                }
            } else {
                (false, None)
            };
            (
                target.clone(),
                Some(Notice::Moved {
                    from: source.to_path_buf(),
                    to: target,
                    old_removed,
                    cleanup_error,
                }),
            )
        }
    }
}

// ---------------------------------------------------------------------------
// Settings actions (the app is running from `report.data_dir`)
// ---------------------------------------------------------------------------

/// Validate `picked` (None = default folder) and record a move for the next
/// launch. The caller restarts the app to carry it out.
pub fn schedule_move(
    report: &LocationReport,
    picked: Option<&Path>,
    delete_old: bool,
) -> Result<PendingMove> {
    if report.fell_back() {
        return Err(CoreError::Other(
            "the data folder is unavailable; fix it or reset to the default first".into(),
        )
        .localized("data_location_unavailable"));
    }
    let check = check_target(&report.default_dir, &report.data_dir, picked)?;
    let _lock = lock(&report.default_dir);
    let mut pointer = read_pointer(&report.default_dir)?;
    let pending = PendingMove {
        to: (!check.is_default).then(|| check.target.clone()),
        mode: check.mode,
        delete_old: delete_old && check.mode == MoveMode::Copy,
    };
    pointer.pending_move = Some(pending.clone());
    write_pointer(&report.default_dir, &pointer)?;
    Ok(pending)
}

/// Drop a move scheduled for the next launch.
pub fn cancel_move(default_dir: &Path) -> Result<()> {
    let _lock = lock(default_dir);
    let mut pointer = read_pointer(default_dir)?;
    pointer.pending_move = None;
    write_pointer(default_dir, &pointer)?;
    Ok(())
}

/// After a fallback: stop pointing at the unavailable folder and keep using
/// the default one (whose data is what's running now). Nothing is deleted.
pub fn forget_custom(default_dir: &Path) -> Result<()> {
    let _lock = lock(default_dir);
    write_pointer(default_dir, &Pointer::default())?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Absolute paths stored in the database
// ---------------------------------------------------------------------------

/// Columns holding absolute paths of files inside the data folder.
const PATH_COLUMNS: &[(&str, &str)] = &[
    ("messages", "raw_path"),
    ("attachments", "file_path"),
    ("draft_attachments", "file_path"),
];
const ROOT_KEY: &str = "data_root";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Root {
    plain: String,
    /// Symlink-resolved form (draft attachments store canonical paths).
    canonical: String,
}

impl Root {
    fn of(dir: &Path) -> Self {
        let plain = dir.to_string_lossy().into_owned();
        let canonical = fs::canonicalize(dir)
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|_| plain.clone());
        Root { plain, canonical }
    }
}

/// The database stores absolute paths to cached files. Remember which folder
/// they were written under, and when the data now lives elsewhere (moved, or
/// the folder was copied by hand), rewrite them to the new folder. Returns the
/// number of rows changed.
pub fn rebase_stored_paths(conn: &mut rusqlite::Connection, data_dir: &Path) -> Result<usize> {
    let now = Root::of(data_dir);
    let stored: Option<String> = match conn.query_row(
        "SELECT value FROM app_settings WHERE key = ?1",
        [ROOT_KEY],
        |r| r.get(0),
    ) {
        Ok(v) => Some(v),
        Err(rusqlite::Error::QueryReturnedNoRows) => None,
        Err(e) => return Err(e.into()),
    };
    let previous = stored.and_then(|s| serde_json::from_str::<Root>(&s).ok());
    if previous.as_ref() == Some(&now) {
        return Ok(0);
    }
    let tx = conn.transaction()?;
    let mut changed = 0;
    if let Some(prev) = previous {
        let sep = std::path::MAIN_SEPARATOR;
        let pairs = [
            (
                format!("{}{sep}", prev.plain),
                format!("{}{sep}", now.plain),
            ),
            (
                format!("{}{sep}", prev.canonical),
                format!("{}{sep}", now.canonical),
            ),
        ];
        for (table, column) in PATH_COLUMNS {
            // One statement per table so a row is rewritten at most once.
            let sql = format!(
                "UPDATE {table} SET {column} = CASE
                   WHEN substr({column}, 1, ?3) = ?1 THEN ?2 || substr({column}, ?3 + 1)
                   ELSE ?5 || substr({column}, ?6 + 1) END
                 WHERE substr({column}, 1, ?3) = ?1 OR substr({column}, 1, ?6) = ?4"
            );
            changed += tx.execute(
                &sql,
                rusqlite::params![
                    pairs[0].0,
                    pairs[0].1,
                    pairs[0].0.chars().count() as i64,
                    pairs[1].0,
                    pairs[1].1,
                    pairs[1].0.chars().count() as i64,
                ],
            )?;
        }
    }
    tx.execute(
        "INSERT INTO app_settings (key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        rusqlite::params![ROOT_KEY, serde_json::to_string(&now)?],
    )?;
    tx.commit()?;
    Ok(changed)
}

#[cfg(test)]
#[path = "data_location_tests.rs"]
mod tests;
