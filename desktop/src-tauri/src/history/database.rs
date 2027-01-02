//! The file with the saved dictations.

use std::fs::{self, OpenOptions};
use std::io::ErrorKind;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use rusqlite::{Connection, params};
use serde::Serialize;

/// A row ID is the time of the dictation, in milliseconds since 1970.
///
/// The `secure_delete` of SQLite, set in `open`, overwrites deleted rows. FTS5 needs its own as well,
/// or it keeps the words of a deleted row in its index.
const SCHEMA: &str = "
    BEGIN;
    CREATE VIRTUAL TABLE dictations USING fts5(text);
    INSERT INTO dictations(dictations, rank) VALUES ('secure-delete', 1);
    COMMIT;
";

/// What RYM heard, for each dictation that the vocabulary or a language model changed. Apart from the
/// text, so that a file from before there were modes needs no conversion.
const ORIGINALS: &str =
    "CREATE TABLE IF NOT EXISTS originals (time INTEGER PRIMARY KEY, text TEXT NOT NULL)";

/// The file exists only while it has something to keep.
pub struct Database {
    path: PathBuf,
    connection: Option<Connection>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Entry {
    /// Milliseconds since 1970. No two entries have the same time.
    pub time: i64,
    pub text: String,
    /// What RYM heard, if `text` is not the same.
    pub original: Option<String>,
}

impl Database {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            connection: None,
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn exists(&self) -> bool {
        self.path.exists()
    }

    /// Moves the time to the next free millisecond if there is an entry with it already.
    pub fn insert(&mut self, entry: &Entry) -> Result<()> {
        let connection = self.open()?;
        let mut taken =
            connection.prepare("SELECT EXISTS (SELECT 1 FROM dictations WHERE rowid = ?1)")?;
        let mut time = entry.time;
        while taken.query_row([time], |row| row.get(0))? {
            time += 1;
        }
        let saving = connection.unchecked_transaction()?;
        saving.execute(
            "INSERT INTO dictations(rowid, text) VALUES (?1, ?2)",
            params![time, entry.text],
        )?;
        if let Some(original) = &entry.original {
            saving.execute(
                "INSERT INTO originals(time, text) VALUES (?1, ?2)",
                params![time, original],
            )?;
        }
        Ok(saving.commit()?)
    }

    /// The newest entries that have a word starting with each word of `query`.
    pub fn search(&mut self, query: &str, limit: u32) -> Result<Vec<Entry>> {
        if !self.exists() {
            return Ok(Vec::new());
        }
        let connection = self.open()?;
        let words: Vec<String> = query
            .split_whitespace()
            .map(|word| format!("\"{}\"*", word.replace('"', "\"\"")))
            .collect();
        let (filter, query) = match words.is_empty() {
            true => ("?1 = ''", String::new()),
            false => ("dictations MATCH ?1", words.join(" ")),
        };
        let mut select = connection.prepare(&format!(
            "SELECT rowid, text, (SELECT text FROM originals WHERE time = dictations.rowid)
             FROM dictations WHERE {filter} ORDER BY rowid DESC LIMIT ?2"
        ))?;
        let entries = select.query_map(params![query, limit], |row| {
            Ok(Entry {
                time: row.get(0)?,
                text: row.get(1)?,
                original: row.get(2)?,
            })
        })?;
        Ok(entries.collect::<rusqlite::Result<_>>()?)
    }

    pub fn delete(&mut self, time: i64) -> Result<()> {
        if !self.exists() {
            return Ok(());
        }
        let connection = self.open()?;
        let deleting = connection.unchecked_transaction()?;
        deleting.execute("DELETE FROM dictations WHERE rowid = ?1", [time])?;
        deleting.execute("DELETE FROM originals WHERE time = ?1", [time])?;
        deleting.commit()?;
        let empty = "SELECT NOT EXISTS (SELECT 1 FROM dictations)";
        if connection.query_row(empty, [], |row| row.get(0))? {
            self.clear()?;
        }
        Ok(())
    }

    /// Removes the file, which works even if SQLite cannot read it.
    pub fn clear(&mut self) -> Result<()> {
        self.close();
        // A crash can leave a journal, which holds text too.
        let mut journal = self.path.clone().into_os_string();
        journal.push("-journal");
        for path in [Path::new(&journal), &self.path] {
            match fs::remove_file(path) {
                Err(error) if error.kind() == ErrorKind::NotFound => {}
                removed => {
                    removed.with_context(|| format!("cannot remove {}", path.display()))?;
                }
            }
        }
        Ok(())
    }

    pub fn close(&mut self) {
        self.connection = None;
    }

    fn open(&mut self) -> Result<&Connection> {
        // Someone may have removed the file, and SQLite would go on in the one that is gone.
        if !self.exists() {
            self.connection = None;
        }
        if self.connection.is_none() {
            // Only this user may read it. SQLite gives its journal the same permissions.
            OpenOptions::new()
                .create(true)
                .append(true)
                .mode(0o600)
                .open(&self.path)
                .with_context(|| format!("cannot open {}", self.path.display()))?;
            let connection = Connection::open(&self.path)?;
            connection.execute_batch("PRAGMA secure_delete = ON")?;
            if !connection.table_exists(None, "dictations")? {
                connection.execute_batch(SCHEMA)?;
            }
            connection.execute_batch(ORIGINALS)?;
            self.connection = Some(connection);
        }
        Ok(self.connection.as_ref().expect("it was just opened"))
    }
}
