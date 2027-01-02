//! Reading the text of documents in a process of its own. The parsers, above all the one for PDF, may
//! panic or never end with damaged files, and that must not end the app or stop a copy.
use std::ffi::OsString;
use std::io::{self, Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use cmdr_core::{Cancel, read_text_preview};
use cmdr_index::{document, is_document, is_plain};

pub const ARGUMENT: &str = "--read-text";
/// Before the text, because the parser for PDF prints remarks of its own.
const MARK: &[u8] = b"\x01text\x01";
/// Exit code: the file could not be read, perhaps because it is in use.
const UNREADABLE: i32 = 2;
const LONGEST: Duration = Duration::from_secs(60);

/// The other process. Returns its exit code.
pub fn serve(path: Option<OsString>) -> i32 {
    let text = match path.map(|path| document(Path::new(&path))) {
        Some(Ok(Some(text))) => text,
        Some(Err(_)) => return UNREADABLE,
        _ => return 1,
    };
    let mut out = io::stdout().lock();
    let written = out.write_all(MARK).and_then(|()| out.write_all(text.as_bytes())).and_then(|()| out.flush());
    i32::from(written.is_err())
}

/// The text of a document, None if it has none that can be read.
pub fn read(path: &Path, cancel: &Cancel) -> io::Result<Option<String>> {
    if is_plain(&path.file_name().unwrap_or_default().to_string_lossy()) {
        return document(path);
    }
    let mut child = Command::new(std::env::current_exe()?)
        .arg(ARGUMENT)
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut out = child.stdout.take().ok_or(io::ErrorKind::BrokenPipe)?;
    // Read at the same time, or a long text would fill the pipe and the process would wait.
    let text = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        out.read_to_end(&mut bytes).map(|_| bytes)
    });
    let since = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if cancel.requested() || since.elapsed() > LONGEST {
            child.kill().ok();
            break child.wait()?;
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    let bytes = text.join().map_err(|_| io::ErrorKind::Other)??;
    if status.code() == Some(UNREADABLE) {
        return Err(io::ErrorKind::Other.into());
    }
    Ok(if status.success() { after_mark(&bytes) } else { None })
}

/// The text of any file with text in it: documents, and also source code and the like.
pub fn read_any(path: &Path, cancel: &Cancel) -> io::Result<Option<String>> {
    if is_document(&path.file_name().unwrap_or_default().to_string_lossy()) {
        return read(path, cancel);
    }
    let text = read_text_preview(&path.to_string_lossy(), 1024 * 1024).map_err(io::Error::other)?;
    Ok((!text.binary && !text.text.trim().is_empty()).then_some(text.text))
}

fn after_mark(bytes: &[u8]) -> Option<String> {
    let at = bytes.windows(MARK.len()).position(|w| w == MARK)? + MARK.len();
    Some(String::from_utf8_lossy(&bytes[at..]).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remarks_of_the_parser_are_left_out() {
        assert_eq!(after_mark("missing char\n\u{1}text\u{1}환불".as_bytes()).as_deref(), Some("환불"));
        assert_eq!(after_mark(b"panic"), None);
    }
}
