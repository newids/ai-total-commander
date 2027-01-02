//! Reading any part of a file, for the viewer.
use crate::archive;
use crate::decode;
use crate::error::CoreError;
use crate::listing::{absolute, is_cloud_only, open_archive};
use encoding_rs::Encoding;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

/// How much of a file inside an archive is unpacked. Such files cannot be read from the middle.
const HELD_MAX: usize = 32 * 1024 * 1024;

/// How much is looked at to tell text from other content.
const SNIFF: usize = 256 * 1024;

/// Whole lines of a text file, as far as there are line ends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextPart {
    pub text: String,
    /// Where it is in the file.
    pub start: u64,
    pub end: u64,
}

/// An open file. Nothing is kept in memory, except for files inside an archive.
pub struct FileBytes {
    path: PathBuf,
    source: Source,
    size: u64,
    /// None if it is not text.
    encoding: Option<&'static Encoding>,
}

enum Source {
    Disk(Mutex<File>),
    Held(Vec<u8>),
}

impl FileBytes {
    /// Refuses files that are only in the cloud, because reading them downloads them.
    pub fn open(path: &str) -> Result<Self, CoreError> {
        let file_path = absolute(path)?;
        let io = |e| CoreError::io(&file_path, e);
        let (source, size) = match std::fs::metadata(&file_path) {
            Ok(meta) => {
                // Checked before opening: opening a FIFO would block.
                if !meta.is_file() {
                    return Err(CoreError::NotAFile(path.into()));
                }
                if is_cloud_only(&meta) {
                    return Err(CoreError::CloudOnly(path.into()));
                }
                let file = File::open(&file_path).map_err(io)?;
                (Source::Disk(Mutex::new(file)), meta.len())
            }
            Err(e) => match archive::split(&file_path) {
                Some((file, inner)) => {
                    let (bytes, size) = open_archive(&file)?.read(&inner, HELD_MAX)?;
                    (Source::Held(bytes), size)
                }
                None => return Err(io(e)),
            },
        };
        let mut this = Self {
            path: file_path,
            source,
            size,
            encoding: None,
        };
        let head = this.read(0, SNIFF)?;
        this.encoding = decode::sniff(&head, (head.len() as u64) < size);
        Ok(this)
    }

    /// Of the whole file, as of when it was opened.
    pub fn size(&self) -> u64 {
        self.size
    }

    /// How much of it can be read: less than `size` only for a large file inside an archive.
    pub fn readable(&self) -> u64 {
        match &self.source {
            Source::Disk(_) => self.size,
            Source::Held(bytes) => bytes.len() as u64,
        }
    }

    pub fn is_text(&self) -> bool {
        self.encoding.is_some()
    }

    /// The text that starts at `start`, which is 0 or the end of another part. At most `max` bytes.
    /// Empty if this is not text.
    pub fn text_from(&self, start: u64, max: usize) -> Result<TextPart, CoreError> {
        let mut bytes = self.read(start, max)?;
        let Some(encoding) = self.encoding else {
            return Ok(TextPart::empty(start));
        };
        if start + (bytes.len() as u64) < self.readable() {
            let whole = decode::whole(&bytes, encoding);
            bytes.truncate(whole);
        }
        Ok(TextPart {
            text: decode::part(&bytes, encoding, start == 0),
            start,
            end: start + bytes.len() as u64,
        })
    }

    /// The text that ends at `end`, which is the size or the start of another part.
    pub fn text_before(&self, end: u64, max: usize) -> Result<TextPart, CoreError> {
        // Even, for texts that take two bytes for a character.
        let from = end.saturating_sub(max as u64).next_multiple_of(2).min(end);
        let bytes = self.read(from, usize::try_from(end - from).unwrap_or(max))?;
        let Some(encoding) = self.encoding else {
            return Ok(TextPart::empty(end));
        };
        let mut skip = 0;
        if from > 0 {
            skip = decode::first_start(&bytes, encoding);
            // One line that is longer than all of this.
            if skip == bytes.len() {
                skip = 0;
            }
        }
        Ok(TextPart {
            text: decode::part(&bytes[skip..], encoding, from == 0),
            start: from + skip as u64,
            end: from + bytes.len() as u64,
        })
    }

    /// The text from the line that `offset` is in, or from `offset` if that line is very long.
    pub fn text_at(&self, offset: u64, max: usize) -> Result<TextPart, CoreError> {
        let offset = offset.min(self.readable());
        let from = offset
            .saturating_sub(max as u64 / 4)
            .next_multiple_of(2)
            .min(offset);
        let before = self.read(from, usize::try_from(offset - from).unwrap_or(0))?;
        let Some(encoding) = self.encoding else {
            return Ok(TextPart::empty(offset));
        };
        let start = match decode::whole(&before, encoding) {
            _ if from == 0 && !before.contains(&b'\n') => 0,
            at if decode::first_start(&before, encoding) <= at && before.contains(&b'\n') => {
                from + at as u64
            }
            _ => {
                let offset = offset & !1;
                let head = self.read(offset, 8)?;
                // Only the character, not the next line.
                let head = head.split(|b| *b == b'\n').next().unwrap_or_default();
                offset + decode::first_start(head, encoding) as u64
            }
        };
        self.text_from(start, max)
    }

    /// Fewer bytes than asked for where the file ends.
    pub fn read(&self, offset: u64, len: usize) -> Result<Vec<u8>, CoreError> {
        match &self.source {
            Source::Held(bytes) => {
                let from = usize::try_from(offset)
                    .unwrap_or(usize::MAX)
                    .min(bytes.len());
                let to = from.saturating_add(len).min(bytes.len());
                Ok(bytes[from..to].to_vec())
            }
            Source::Disk(file) => {
                let mut file = file.lock().unwrap_or_else(PoisonError::into_inner);
                let mut bytes = Vec::new();
                file.seek(SeekFrom::Start(offset))
                    .and_then(|_| (&mut *file).take(len as u64).read_to_end(&mut bytes))
                    .map_err(|e| CoreError::io(&self.path, e))?;
                Ok(bytes)
            }
        }
    }
}

impl TextPart {
    fn empty(at: u64) -> Self {
        Self {
            text: String::new(),
            start: at,
            end: at,
        }
    }
}
