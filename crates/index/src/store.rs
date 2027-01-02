//! `meaning.db`: the passages and their vectors. Only on this computer.
use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use cmdr_ai::{Client, Secret, Service, embed};
use cmdr_core::{Cancel, is_online_only, is_protected};
use rusqlite::{Connection, OptionalExtension, params};

use crate::Error;
use crate::passages::passages;
use crate::read::is_document;

/// Larger files are left out.
const LARGEST: u64 = 100 * 1024 * 1024;
/// Passages in one request.
const BATCH: usize = 32;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS folders (
    path TEXT PRIMARY KEY,
    scanned_ms INTEGER
);
CREATE TABLE IF NOT EXISTS files (
    id INTEGER PRIMARY KEY,
    path TEXT NOT NULL UNIQUE,
    folder TEXT NOT NULL REFERENCES folders(path) ON DELETE CASCADE,
    size INTEGER NOT NULL,
    modified_ms INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS files_of_folder ON files(folder);
CREATE TABLE IF NOT EXISTS passages (
    id INTEGER PRIMARY KEY,
    file INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
    text TEXT NOT NULL,
    -- The model the vector is from.
    model TEXT,
    vector BLOB
);
CREATE INDEX IF NOT EXISTS passages_of_file ON passages(file);
";

/// Reads the text of a document; see [`crate::document`].
pub type Reader<'a> = &'a dyn Fn(&Path) -> io::Result<Option<String>>;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Folder {
    pub path: String,
    /// None before the first scan ended.
    pub scanned_ms: Option<i64>,
    /// With text.
    pub documents: usize,
    pub passages: usize,
    /// Passages that still need a vector of the model asked about.
    pub waiting: usize,
}

/// What a scan left out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Left {
    /// Damaged, with a password, or without text.
    pub unreadable: usize,
    /// Only in the cloud. Reading would download them.
    pub cloud: usize,
    pub large: usize,
    /// Of very long documents only the beginning is used.
    pub cut: usize,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Scanned {
    pub documents: usize,
    pub left: Left,
}

/// What would be sent.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Waiting {
    pub documents: usize,
    pub passages: usize,
    pub characters: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub path: String,
    /// The passage that fits best.
    pub text: String,
    /// At most 1. Only for comparing hits of one search.
    pub score: f32,
}

/// How much a transfer has sent, also if it failed later.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sent {
    pub documents: usize,
    pub tokens: u64,
    pub bytes: usize,
}

/// Who makes the vectors.
#[derive(Clone, Copy)]
pub struct Server<'a> {
    pub client: Client,
    pub service: &'a Service,
    pub key: Option<&'a Secret>,
}

pub struct Index {
    db: Connection,
}

/// Whether `path` is `folder` or in it.
pub fn covers(folder: &str, path: &str) -> bool {
    Path::new(path).starts_with(Path::new(folder))
}

impl Index {
    pub fn open(dir: &Path) -> Result<Self, Error> {
        let path = dir.join("meaning.db");
        // It holds the text of documents, so nobody else may read it. Its log gets the same mode.
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            let mut file = std::fs::OpenOptions::new();
            file.write(true).create(true).truncate(false).mode(0o600);
            file.open(&path).map_err(Error::Folder)?;
        }
        let db = Connection::open(path)?;
        db.busy_timeout(std::time::Duration::from_secs(10))?;
        db.pragma_update_and_check(None, "journal_mode", "WAL", |_| Ok(()))?;
        db.pragma_update(None, "synchronous", "NORMAL")?;
        db.pragma_update(None, "foreign_keys", true)?;
        // Deleted text must not stay in the file.
        db.pragma_update_and_check(None, "secure_delete", true, |_| Ok(()))?;
        db.execute_batch(SCHEMA)?;
        Ok(Self { db })
    }

    /// `model` is from [`embed::space`].
    pub fn folders(&self, model: &str) -> Result<Vec<Folder>, Error> {
        let mut query = self.db.prepare(
            "SELECT f.path, f.scanned_ms,
                (SELECT COUNT(DISTINCT p.file) FROM passages p JOIN files d ON d.id = p.file WHERE d.folder = f.path),
                (SELECT COUNT(*) FROM passages p JOIN files d ON d.id = p.file WHERE d.folder = f.path),
                (SELECT COUNT(*) FROM passages p JOIN files d ON d.id = p.file
                    WHERE d.folder = f.path AND p.model IS NOT ?1)
             FROM folders f ORDER BY f.path",
        )?;
        let rows = query.query_map([model], |row| {
            Ok(Folder {
                path: row.get(0)?,
                scanned_ms: row.get(1)?,
                documents: count(row, 2)?,
                passages: count(row, 3)?,
                waiting: count(row, 4)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// False if a folder above it is there already. Folders inside it are taken over.
    pub fn add(&mut self, folder: &str) -> Result<bool, Error> {
        let there = self.folders("")?;
        if there.iter().any(|f| covers(&f.path, folder)) {
            return Ok(false);
        }
        let tx = self.db.transaction()?;
        tx.execute("INSERT INTO folders (path) VALUES (?1)", [folder])?;
        for inner in there.iter().filter(|f| covers(folder, &f.path)) {
            tx.execute(
                "UPDATE files SET folder = ?1 WHERE folder = ?2",
                [folder, &inner.path],
            )?;
            tx.execute("DELETE FROM folders WHERE path = ?1", [&inner.path])?;
        }
        tx.commit()?;
        Ok(true)
    }

    /// Forgets the folder and everything read from it.
    pub fn remove(&mut self, folder: &str) -> Result<(), Error> {
        self.db
            .execute("DELETE FROM folders WHERE path = ?1", [folder])?;
        // So that the text is gone from the log too.
        self.db
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
        Ok(())
    }

    /// Reads what is new or has changed. Sends nothing. `progress` gets the number of documents.
    pub fn scan(
        &mut self,
        folder: &str,
        read: Reader,
        cancel: &Cancel,
        progress: &dyn Fn(usize),
    ) -> Result<Scanned, Error> {
        let mut known: HashMap<String, (i64, i64, i64)> = HashMap::new();
        {
            let mut query = self
                .db
                .prepare("SELECT path, id, size, modified_ms FROM files WHERE folder = ?1")?;
            let mut rows = query.query([folder])?;
            while let Some(row) = rows.next()? {
                known.insert(row.get(0)?, (row.get(1)?, row.get(2)?, row.get(3)?));
            }
        }
        let mut result = Scanned::default();
        let mut folders = vec![PathBuf::from(folder)];
        // A folder that cannot be read says nothing about whether its documents are gone.
        let mut closed: Vec<PathBuf> = Vec::new();
        while let Some(dir) = folders.pop() {
            let items = match std::fs::read_dir(&dir) {
                Ok(items) => items,
                Err(e) if dir == Path::new(folder) => return Err(Error::Folder(e)),
                Err(_) => {
                    closed.push(dir);
                    continue;
                }
            };
            for item in items.filter_map(Result::ok) {
                if cancel.requested() {
                    return Err(Error::Cancelled);
                }
                let (path, name) = (item.path(), item.file_name());
                let name = name.to_string_lossy();
                // Links are not followed.
                let (Ok(kind), Ok(meta)) = (item.file_type(), item.metadata()) else {
                    continue;
                };
                if name.starts_with('.') || is_hidden(&meta) || is_protected(&path) {
                    continue;
                }
                if kind.is_dir() {
                    folders.push(path);
                    continue;
                }
                if !kind.is_file() || !is_document(&name) {
                    continue;
                }
                // A path that is not Unicode could not be opened again.
                let Some(path) = path.to_str() else {
                    result.left.unreadable += 1;
                    continue;
                };
                let old = known.remove(path);
                if is_online_only(&meta) {
                    result.left.cloud += 1;
                    continue;
                }
                if meta.len() > LARGEST {
                    result.left.large += 1;
                    self.forget(old.map(|old| old.0))?;
                    continue;
                }
                result.documents += 1;
                progress(result.documents);
                let size = meta.len() as i64;
                let modified = meta.modified().map_or(0, epoch_ms);
                if let Some((id, size_then, modified_then)) = old
                    && (size_then, modified_then) == (size, modified)
                {
                    let empty = self.is_empty(id)?;
                    result.left.unreadable += usize::from(empty);
                    result.documents -= usize::from(empty);
                    continue;
                }
                let text = read(Path::new(path));
                if cancel.requested() {
                    return Err(Error::Cancelled);
                }
                // In use by another program, for example. What is known of it stays, and the next scan
                // tries again.
                let Ok(text) = text else {
                    result.left.unreadable += 1;
                    result.documents -= 1;
                    continue;
                };
                let (parts, cut) = text.as_deref().map(passages).unwrap_or_default();
                self.replace(folder, path, size, modified, &parts)?;
                result.left.cut += usize::from(cut);
                if parts.is_empty() {
                    result.left.unreadable += 1;
                    result.documents -= 1;
                }
            }
        }
        for (path, old) in known {
            if !closed.iter().any(|dir| Path::new(&path).starts_with(dir)) {
                self.forget(Some(old.0))?;
            }
        }
        self.db.execute(
            "UPDATE folders SET scanned_ms = ?2 WHERE path = ?1",
            params![folder, epoch_ms(SystemTime::now())],
        )?;
        Ok(result)
    }

    fn is_empty(&self, file: i64) -> Result<bool, Error> {
        let sql = "SELECT NOT EXISTS (SELECT 1 FROM passages WHERE file = ?1)";
        Ok(self.db.query_row(sql, [file], |row| row.get(0))?)
    }

    fn forget(&self, file: Option<i64>) -> Result<(), Error> {
        if let Some(id) = file {
            self.db.execute("DELETE FROM files WHERE id = ?1", [id])?;
        }
        Ok(())
    }

    /// Passages that are the same as before keep their vector and need not be sent again.
    fn replace(
        &mut self,
        folder: &str,
        path: &str,
        size: i64,
        modified: i64,
        parts: &[String],
    ) -> Result<(), Error> {
        type Vector = (Option<String>, Option<Vec<u8>>);
        let tx = self.db.transaction()?;
        let file: i64 = tx.query_row(
            "INSERT INTO files (path, folder, size, modified_ms) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (path) DO UPDATE SET folder = ?2, size = ?3, modified_ms = ?4
             RETURNING id",
            params![path, folder, size, modified],
            |row| row.get(0),
        )?;
        let mut old: HashMap<String, Vector> = HashMap::new();
        {
            let mut query =
                tx.prepare("SELECT text, model, vector FROM passages WHERE file = ?1")?;
            let mut rows = query.query([file])?;
            while let Some(row) = rows.next()? {
                old.insert(row.get(0)?, (row.get(1)?, row.get(2)?));
            }
        }
        tx.execute("DELETE FROM passages WHERE file = ?1", [file])?;
        for text in parts {
            let (model, vector) = old.get(text).cloned().unwrap_or_default();
            tx.execute(
                "INSERT INTO passages (file, text, model, vector) VALUES (?1, ?2, ?3, ?4)",
                params![file, text, model, vector],
            )?;
        }
        Ok(tx.commit()?)
    }

    pub fn waiting(&self, folder: &str, model: &str) -> Result<Waiting, Error> {
        let sql = "SELECT COUNT(DISTINCT p.file), COUNT(*), COALESCE(SUM(LENGTH(p.text)), 0)
             FROM passages p JOIN files d ON d.id = p.file
             WHERE d.folder = ?1 AND p.model IS NOT ?2";
        Ok(self.db.query_row(sql, [folder, model], |row| {
            Ok(Waiting {
                documents: count(row, 0)?,
                passages: count(row, 1)?,
                characters: count(row, 2)?,
            })
        })?)
    }

    /// The first passages that would be sent, with the paths of their documents, in this order.
    pub fn sample(
        &self,
        folder: &str,
        model: &str,
        most: usize,
    ) -> Result<Vec<(String, String)>, Error> {
        let batch = self.batch(folder, model, most)?;
        Ok(batch.into_iter().map(|p| (p.path, p.text)).collect())
    }

    /// Documents of which something would be sent.
    pub fn documents_waiting(&self, folder: &str, model: &str) -> Result<Vec<String>, Error> {
        let mut query = self.db.prepare(
            "SELECT DISTINCT d.path FROM files d JOIN passages p ON p.file = d.id
             WHERE d.folder = ?1 AND p.model IS NOT ?2 ORDER BY d.path",
        )?;
        let rows = query.query_map([folder, model], |row| row.get(0))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    fn batch(&self, folder: &str, model: &str, most: usize) -> Result<Vec<Passage>, Error> {
        let mut query = self.db.prepare_cached(
            "SELECT p.id, d.path, p.text FROM passages p JOIN files d ON d.id = p.file
             WHERE d.folder = ?1 AND p.model IS NOT ?2 ORDER BY p.id LIMIT ?3",
        )?;
        let rows = query.query_map(params![folder, model, most as i64], |row| {
            Ok(Passage {
                id: row.get(0)?,
                path: row.get(1)?,
                text: row.get(2)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Sends the passages of a folder that have no vector of this model yet, together with the names
    /// of their documents. Each answer is kept at once. `sent` and `progress` count up.
    pub fn send(
        &mut self,
        folder: &str,
        to: Server,
        cancel: &Cancel,
        sent: &mut Sent,
        progress: &dyn Fn(usize),
    ) -> Result<(), Error> {
        let model = embed::space(to.service);
        let mut done = 0;
        let mut documents = HashSet::new();
        loop {
            let batch = self.batch(folder, &model, BATCH)?;
            if batch.is_empty() {
                return Ok(());
            }
            let texts: Vec<_> = batch.iter().map(Passage::sent).collect();
            let (vectors, used) =
                to.client
                    .embed(to.service, to.key, &texts, embed::Purpose::Document, cancel)?;
            documents.extend(batch.iter().map(|passage| passage.path.clone()));
            sent.documents = documents.len();
            sent.tokens += used.input;
            sent.bytes += texts.iter().map(String::len).sum::<usize>();
            let tx = self.db.transaction()?;
            for (passage, vector) in batch.iter().zip(&vectors) {
                tx.execute(
                    "UPDATE passages SET model = ?2, vector = ?3 WHERE id = ?1",
                    params![passage.id, model, pack(vector)],
                )?;
            }
            tx.commit()?;
            done += batch.len();
            progress(done);
        }
    }

    /// The best passage of each document, best first. `question` is the vector of the question.
    pub fn search(&self, model: &str, question: &[f32], most: usize) -> Result<Vec<Hit>, Error> {
        let question = unit(question);
        let mut best: HashMap<i64, (f32, i64)> = HashMap::new();
        let mut query = self
            .db
            .prepare("SELECT id, file, vector FROM passages WHERE model = ?1")?;
        let mut rows = query.query([model])?;
        while let Some(row) = rows.next()? {
            let (id, file) = (row.get(0)?, row.get(1)?);
            let Some(score) = compare(&question, row.get_ref(2)?.as_blob().unwrap_or_default())
            else {
                continue;
            };
            let there = best.entry(file).or_insert((score, id));
            if score > there.0 {
                *there = (score, id);
            }
        }
        let mut best: Vec<_> = best.into_values().collect();
        best.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        best.truncate(most);
        let mut query = self.db.prepare(
            "SELECT d.path, p.text FROM passages p JOIN files d ON d.id = p.file WHERE p.id = ?1",
        )?;
        let mut hits = Vec::new();
        for (score, id) in best {
            let found = query
                .query_row([id], |row| Ok((row.get(0)?, row.get(1)?)))
                .optional()?;
            hits.extend(found.map(|(path, text)| Hit { path, text, score }));
        }
        Ok(hits)
    }
}

fn count(row: &rusqlite::Row, at: usize) -> rusqlite::Result<usize> {
    Ok(row.get::<_, i64>(at)? as usize)
}

struct Passage {
    id: i64,
    path: String,
    text: String,
}

impl Passage {
    /// The name often says what the text is about. The folders above it are nobody's business.
    fn sent(&self) -> String {
        let name = Path::new(&self.path).file_name().unwrap_or_default();
        format!("{}\n{}", name.to_string_lossy(), self.text)
    }
}

fn epoch_ms(time: SystemTime) -> i64 {
    time.duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

#[cfg(windows)]
fn is_hidden(meta: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const HIDDEN: u32 = 2;
    meta.file_attributes() & HIDDEN != 0
}

#[cfg(not(windows))]
fn is_hidden(_: &std::fs::Metadata) -> bool {
    false
}

fn unit(vector: &[f32]) -> Vec<f32> {
    let length = vector.iter().map(|x| x * x).sum::<f32>().sqrt();
    vector
        .iter()
        .map(|x| if length > 0. { x / length } else { 0. })
        .collect()
}

/// A scale, then one byte per number. A quarter of the space, and the order of the results stays.
fn pack(vector: &[f32]) -> Vec<u8> {
    let vector = unit(vector);
    let largest = vector.iter().fold(0f32, |most, x| most.max(x.abs()));
    let scale = if largest > 0. { largest / 127. } else { 1. };
    let mut out = scale.to_le_bytes().to_vec();
    out.extend(vector.iter().map(|x| (x / scale).round() as i8 as u8));
    out
}

/// The cosine. None if the lengths differ.
fn compare(question: &[f32], packed: &[u8]) -> Option<f32> {
    let (scale, packed) = packed.split_first_chunk::<4>()?;
    if packed.len() != question.len() {
        return None;
    }
    let sum: f32 = question
        .iter()
        .zip(packed)
        .map(|(a, b)| a * f32::from(*b as i8))
        .sum();
    Some(sum * f32::from_le_bytes(*scale))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn packed_vectors_compare_like_the_originals() {
        let a: Vec<f32> = (0..256).map(|i| ((i * 7) as f32).sin()).collect();
        let b: Vec<f32> = (0..256).map(|i| ((i * 7) as f32).sin() + 0.3).collect();
        let exact: f32 = unit(&a).iter().zip(unit(&b)).map(|(a, b)| a * b).sum();
        let found = compare(&unit(&a), &pack(&b)).unwrap();
        assert!((exact - found).abs() < 0.005, "{exact} {found}");
        assert_eq!(compare(&[1.], &pack(&b)), None);
        assert_eq!(compare(&unit(&[0., 0.]), &pack(&[0., 0.])), Some(0.));
    }
}
