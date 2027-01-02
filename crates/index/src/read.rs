//! The text of a document.
use std::fs::File;
use std::io::{self, Read};
use std::path::Path;

use cmdr_core::decode_text;
use flate2::read::DeflateDecoder;
use quick_xml::Reader;
use quick_xml::events::Event;
use zip::ZipArchive;

/// Read as they are. Not source code, settings or data, which may hold passwords and mean little.
const PLAIN: [&str; 8] = ["txt", "md", "markdown", "rst", "csv", "tsv", "htm", "html"];
const OTHER: [&str; 9] = [
    "docx", "pptx", "xlsx", "odt", "odp", "ods", "hwpx", "hwp", "pdf",
];
/// Bytes of a text, and of one part of a document after decompression.
const LARGEST: u64 = 32 * 1024 * 1024;
/// More text than is ever used.
const ENOUGH: usize = 1024 * 1024;

fn extension(name: &str) -> String {
    let (base, ext) = name.rsplit_once('.').unwrap_or_default();
    if base.is_empty() {
        return String::new();
    }
    ext.to_ascii_lowercase()
}

pub fn is_document(name: &str) -> bool {
    let ext = extension(name);
    // "~$report.docx" is a lock of Word.
    !name.starts_with("~$") && (PLAIN.contains(&ext.as_str()) || OTHER.contains(&ext.as_str()))
}

/// Needs no parser that a damaged file could bring down.
pub fn is_plain(name: &str) -> bool {
    PLAIN.contains(&extension(name).as_str())
}

/// The text of a document. None if there is none that can be read, because of a password for example.
///
/// The parsers, above all the one for PDF, may panic or take for ever with damaged files. Call this in
/// a process of its own unless [`is_plain`].
pub fn document(path: &Path) -> io::Result<Option<String>> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let text = match extension(&name).as_str() {
        "htm" | "html" => plain(path)?.map(|text| html(&text)),
        ext if PLAIN.contains(&ext) => plain(path)?,
        "docx" => zipped(path, |n| n == "word/document.xml")?,
        "pptx" => zipped(path, |n| n.starts_with("ppt/slides/slide"))?,
        "xlsx" => zipped(path, |n| n == "xl/sharedStrings.xml")?,
        "hwpx" => zipped(path, |n| n.starts_with("Contents/section"))?,
        "odt" | "odp" | "ods" => zipped(path, |n| n == "content.xml")?,
        "hwp" => hwp(path)?,
        // The parser does not tell a file in use from a damaged one.
        "pdf" => File::open(path).map(|_| pdf_extract::extract_text(path).ok())?,
        _ => None,
    };
    Ok(text.filter(|text| !text.trim().is_empty()))
}

fn plain(path: &Path) -> io::Result<Option<String>> {
    let mut bytes = Vec::new();
    File::open(path)?
        .take(ENOUGH as u64)
        .read_to_end(&mut bytes)?;
    Ok(decode_text(&bytes, bytes.len() == ENOUGH))
}

/// Without tags, scripts and styles. Good enough to find a page by; not for showing it.
fn html(text: &str) -> String {
    let lower = text.to_ascii_lowercase();
    let mut out = String::new();
    let mut at = 0;
    while let Some(open) = text[at..].find('<').map(|i| at + i) {
        out.push_str(&text[at..open]);
        let skipped = ["script", "style"]
            .into_iter()
            .find(|tag| lower[open + 1..].starts_with(tag));
        let end = match skipped {
            Some(tag) => lower[open..].find(&format!("</{tag}")).map(|i| open + i),
            None if lower[open..].starts_with("<!--") => text[open..].find("-->").map(|i| open + i),
            None => Some(open),
        };
        let Some(close) = end.and_then(|end| text[end..].find('>').map(|i| end + i)) else {
            return entities(&out);
        };
        let inline = ["b>", "i>", "a ", "a>", "span", "em>", "strong", "font"];
        let tag = lower[open + 1..].trim_start_matches('/');
        if !inline.iter().any(|name| tag.starts_with(name)) {
            out.push('\n');
        }
        at = close + 1;
    }
    out.push_str(&text[at..]);
    entities(&out)
}

fn entities(text: &str) -> String {
    text.replace("&nbsp;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
}

/// Documents that are XML files in a ZIP file.
fn zipped(path: &Path, wanted: impl Fn(&str) -> bool) -> io::Result<Option<String>> {
    // Not a ZIP file: Office documents with a password.
    let Ok(mut zip) = ZipArchive::new(File::open(path)?) else {
        return Ok(None);
    };
    let mut parts: Vec<String> = zip
        .file_names()
        .filter_map(Result::ok)
        .filter(|name| name.ends_with(".xml") && wanted(name))
        .map(Into::into)
        .collect();
    // slide2 before slide10.
    parts.sort_by_key(|name| (name.len(), name.clone()));
    let mut out = String::new();
    for part in parts {
        let Ok(file) = zip.by_name(&part) else {
            continue;
        };
        let mut xml = String::new();
        if file.take(LARGEST).read_to_string(&mut xml).is_err() {
            continue;
        }
        xml_text(&xml, part == "content.xml", &mut out);
        if out.len() > ENOUGH {
            break;
        }
    }
    Ok(Some(out))
}

/// `all` takes every text; otherwise only what is in an element `t`, as in Office and HWPX.
fn xml_text(xml: &str, all: bool, out: &mut String) {
    let mut reader = Reader::from_str(xml);
    let mut inside = 0usize;
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) if e.local_name().as_ref() == "t" => inside += 1,
            Ok(Event::End(e)) => match e.local_name().as_ref() {
                "t" => inside = inside.saturating_sub(1),
                // Paragraphs, headings, cells of a table.
                "p" | "h" | "si" => out.push('\n'),
                _ => {}
            },
            Ok(Event::Empty(e)) => {
                if matches!(
                    e.local_name().as_ref(),
                    "tab" | "br" | "s" | "line-break" | "lineBreak"
                ) {
                    out.push(' ');
                }
            }
            Ok(Event::Text(text)) if all || inside > 0 => {
                out.push_str(&text.xml10_content());
            }
            Ok(Event::GeneralRef(name)) if all || inside > 0 => {
                if let Ok(Some(c)) = name.resolve_char_ref() {
                    out.push(c);
                } else {
                    let name = name.xml10_content();
                    out.push_str(&entities(&format!("&{name};").replace("&apos;", "&#39;")));
                }
            }
            Ok(Event::Eof) | Err(_) => return,
            Ok(_) => {}
        }
    }
}

/// HWP 5: an OLE file with a stream of records for each section.
fn hwp(path: &Path) -> io::Result<Option<String>> {
    let Ok(mut file) = cfb::open(path) else {
        return Ok(None);
    };
    let mut header = Vec::new();
    file.open_stream("/FileHeader")?
        .take(256)
        .read_to_end(&mut header)?;
    let Some(flags) = header.get(36) else {
        return Ok(None);
    };
    let (packed, password, distributed) = (flags & 1 != 0, flags & 2 != 0, flags & 4 != 0);
    if !header.starts_with(b"HWP Document File") || password || distributed {
        return Ok(None);
    }
    let mut out = String::new();
    for section in 0.. {
        let Ok(stream) = file.open_stream(format!("/BodyText/Section{section}")) else {
            break;
        };
        let mut records = Vec::new();
        if packed {
            DeflateDecoder::new(stream)
                .take(LARGEST)
                .read_to_end(&mut records)?;
        } else {
            stream.take(LARGEST).read_to_end(&mut records)?;
        }
        hwp_text(&records, &mut out);
        if out.len() > ENOUGH {
            break;
        }
    }
    Ok(Some(out))
}

fn hwp_text(mut records: &[u8], out: &mut String) {
    const PARAGRAPH: u32 = 67;
    while let Some((head, rest)) = records.split_first_chunk::<4>() {
        let head = u32::from_le_bytes(*head);
        let (tag, mut size) = (head & 0x3FF, (head >> 20) as usize);
        records = rest;
        if size == 0xFFF {
            let Some((long, rest)) = records.split_first_chunk::<4>() else {
                return;
            };
            size = u32::from_le_bytes(*long) as usize;
            records = rest;
        }
        let body;
        (body, records) = records.split_at(size.min(records.len()));
        if tag != PARAGRAPH {
            continue;
        }
        let units = body.as_chunks::<2>().0;
        let units: Vec<u16> = units.iter().map(|u| u16::from_le_bytes(*u)).collect();
        let mut text = Vec::new();
        let mut at = 0;
        while at < units.len() {
            match units[at] {
                // Characters that take one place.
                10 | 13 => text.push(u16::from(b'\n')),
                24 => text.push(u16::from(b'-')),
                30 | 31 => text.push(u16::from(b' ')),
                0 | 25..=29 => {}
                9 => {
                    text.push(u16::from(b' '));
                    at += 7;
                }
                // Tables, pictures, fields: a reference that takes eight places.
                1..=23 => at += 7,
                unit => text.push(unit),
            }
            at += 1;
        }
        out.push_str(&String::from_utf16_lossy(&text));
        out.push('\n');
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    #[test]
    fn names() {
        for name in ["a.txt", "보고서.HWP", "a.b.docx", "x.md"] {
            assert!(is_document(name), "{name}");
        }
        for name in ["a.rs", ".env", ".txt", "pdf", "~$a.docx", "a.json", "a.zip"] {
            assert!(!is_document(name), "{name}");
        }
    }

    fn lines(text: &str) -> Vec<&str> {
        text.lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect()
    }

    #[test]
    fn pages() {
        let page = "<html><style>p { color: red }</style><script>if (1 < 2) x()</script>\
            <h1>환불 <b>안내</b></h1><!-- <p>숨김</p> --><p>A &amp; B</p>끝";
        assert_eq!(lines(&html(page)), ["환불 안내", "A & B", "끝"]);
        assert_eq!(lines(&html("a < b <p")), ["a"]);
    }

    fn zip_file(path: &Path, parts: &[(&str, &str)]) {
        let mut zip = zip::ZipWriter::new(File::create(path).unwrap());
        for (name, text) in parts {
            zip.start_file(*name, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(text.as_bytes()).unwrap();
        }
        zip.finish().unwrap();
    }

    #[test]
    fn office_documents() {
        let dir = tempfile::tempdir().unwrap();
        let read = |name: &str, parts: &[(&str, &str)]| {
            let path = dir.path().join(name);
            zip_file(&path, parts);
            document(&path).unwrap().unwrap()
        };
        let word = "<w:document><w:p><w:r><w:t>환불</w:t></w:r><w:r><w:t xml:space=\"preserve\"> 조건 &amp; &#44032;</w:t></w:r></w:p>\
            <w:p><w:instrText>PAGE</w:instrText><w:t>둘째</w:t></w:p></w:document>";
        let text = read(
            "a.docx",
            &[("word/document.xml", word), ("x.xml", "<t>no</t>")],
        );
        assert_eq!(lines(&text), ["환불 조건 & 가", "둘째"]);
        let slide = |t: &str| format!("<p:sld><a:p><a:t>{t}</a:t></a:p></p:sld>");
        let text = read(
            "a.pptx",
            &[
                ("ppt/slides/slide10.xml", &slide("열")),
                ("ppt/slides/slide2.xml", &slide("둘")),
            ],
        );
        assert_eq!(lines(&text), ["둘", "열"]);
        let sheet = "<sst><si><t>금액</t></si><si><t>합계</t></si></sst>";
        let text = read("a.xlsx", &[("xl/sharedStrings.xml", sheet)]);
        assert_eq!(lines(&text), ["금액", "합계"]);
        let page = "<hs:sec><hp:p><hp:run><hp:t>한글 문서</hp:t></hp:run></hp:p></hs:sec>";
        let text = read("a.hwpx", &[("Contents/section0.xml", page)]);
        assert_eq!(lines(&text), ["한글 문서"]);
        let odt = "<office:text><text:h>제목</text:h><text:p>본<text:span>문</text:span></text:p></office:text>";
        let text = read("a.odt", &[("content.xml", odt)]);
        assert_eq!(lines(&text), ["제목", "본문"]);
    }

    #[test]
    fn hwp_documents() {
        let dir = tempfile::tempdir().unwrap();
        let record = |tag: u32, body: &[u8]| {
            let mut out = Vec::new();
            if body.len() < 0xFFF {
                out.extend((tag | (body.len() as u32) << 20).to_le_bytes());
            } else {
                out.extend((tag | 0xFFF << 20).to_le_bytes());
                out.extend((body.len() as u32).to_le_bytes());
            }
            out.extend(body);
            out
        };
        let units = |text: &str| {
            text.encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect::<Vec<_>>()
        };
        // A section definition takes eight places.
        let mut first = units("\u{2}abcdef\u{2}");
        first.extend(units("환불 규정\r"));
        let long = "가".repeat(3000);
        let records = [
            record(66, &[0; 22]),
            record(67, &first),
            record(67, &units(&long)),
        ]
        .concat();
        let write = |name: &str, flags: u8| {
            let path = dir.path().join(name);
            let mut file = cfb::create(&path).unwrap();
            let mut header = b"HWP Document File".to_vec();
            header.resize(256, 0);
            header[36] = flags;
            file.create_stream("/FileHeader")
                .unwrap()
                .write_all(&header)
                .unwrap();
            file.create_storage("/BodyText").unwrap();
            let mut stream = file.create_stream("/BodyText/Section0").unwrap();
            if flags & 1 != 0 {
                let mut packer =
                    flate2::write::DeflateEncoder::new(stream, flate2::Compression::default());
                packer.write_all(&records).unwrap();
                packer.finish().unwrap();
            } else {
                stream.write_all(&records).unwrap();
                drop(stream);
            }
            file.flush().unwrap();
            drop(file);
            document(&path).unwrap()
        };
        for flags in [0, 1] {
            let text = write("a.hwp", flags).unwrap();
            assert_eq!(lines(&text), ["환불 규정", long.as_str()]);
        }
        assert_eq!(write("b.hwp", 2), None, "needs a password");
    }

    #[test]
    fn damaged_documents_have_no_text() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["a.docx", "a.hwp", "a.txt"] {
            let path = dir.path().join(name);
            std::fs::write(&path, b"\0\x01garbage").unwrap();
            assert_eq!(document(&path).unwrap(), None, "{name}");
        }
    }
}
