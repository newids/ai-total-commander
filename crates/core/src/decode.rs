//! Bytes as text. Files in Korean are often UTF-8, often CP949 and sometimes UTF-16.
use encoding_rs::{EUC_KR, Encoding, UTF_8, UTF_16BE, UTF_16LE};
use icu_normalizer::ComposingNormalizerBorrowed;
use std::borrow::Cow;

/// The encoding of a text that starts with `bytes`. None if it is not text. `cut` says that the text
/// goes on, so its last character may be incomplete.
pub fn sniff(bytes: &[u8], cut: bool) -> Option<&'static Encoding> {
    match bytes {
        [0xFF, 0xFE, ..] => return Some(UTF_16LE),
        [0xFE, 0xFF, ..] => return Some(UTF_16BE),
        _ if bytes.contains(&0) => return None,
        _ => {}
    }
    match std::str::from_utf8(bytes) {
        Ok(_) => return Some(UTF_8),
        Err(e) if cut && e.error_len().is_none() => return Some(UTF_8),
        Err(_) => {}
    }
    let korean = is_korean(bytes) || (cut && is_korean(&bytes[..bytes.len() - 1]));
    Some(if korean { EUC_KR } else { UTF_8 })
}

fn is_korean(bytes: &[u8]) -> bool {
    !EUC_KR.decode_without_bom_handling(bytes).1
}

/// Bytes from the middle of a text. `start` says that they are its beginning, which may have a byte
/// order mark. The first bytes of the file may not have shown that it is Korean.
pub fn part(bytes: &[u8], encoding: &'static Encoding, start: bool) -> String {
    let korean = encoding == UTF_8 && std::str::from_utf8(bytes).is_err() && is_korean(bytes);
    let encoding = if korean { EUC_KR } else { encoding };
    let text = if start {
        encoding.decode_with_bom_removal(bytes).0
    } else {
        encoding.decode_without_bom_handling(bytes).0
    };
    text.into_owned()
}

fn unit(encoding: &'static Encoding) -> usize {
    if encoding == UTF_16LE || encoding == UTF_16BE {
        2
    } else {
        1
    }
}

/// Where the lines that begin in `bytes` begin. Only "\n" counts.
fn line_starts(
    bytes: &[u8],
    encoding: &'static Encoding,
) -> impl DoubleEndedIterator<Item = usize> {
    let size = unit(encoding);
    let end: &'static [u8] = match size {
        1 => b"\n",
        _ if encoding == UTF_16LE => b"\n\0",
        _ => b"\0\n",
    };
    let units = bytes.chunks_exact(size).enumerate();
    units.filter_map(move |(i, unit)| (unit == end).then_some((i + 1) * size))
}

/// The first place in `bytes` where a line begins, or else a character. `bytes` start at an even
/// offset.
pub fn first_start(bytes: &[u8], encoding: &'static Encoding) -> usize {
    if let Some(at) = line_starts(bytes, encoding).next() {
        return at;
    }
    let at = match encoding {
        // A second surrogate belongs to the first one.
        e if e == UTF_16LE => 2 * usize::from(bytes.get(1).is_some_and(|b| b & 0xFC == 0xDC)),
        e if e == UTF_16BE => 2 * usize::from(bytes.first().is_some_and(|b| b & 0xFC == 0xDC)),
        e if e == UTF_8 => bytes
            .iter()
            .take(3)
            .take_while(|b| **b & 0xC0 == 0x80)
            .count(),
        // Such a byte ends a character, whether it is its only or its second one.
        _ => bytes.iter().position(|b| *b <= 0x80).map_or(0, |at| at + 1),
    };
    at.min(bytes.len())
}

/// How much of `bytes` are whole lines, or else whole characters. They start with a character.
pub fn whole(bytes: &[u8], encoding: &'static Encoding) -> usize {
    if let Some(at) = line_starts(bytes, encoding).next_back() {
        return at;
    }
    let len = bytes.len();
    match encoding {
        e if e == UTF_16LE || e == UTF_16BE => {
            let even = len & !1;
            let high = if e == UTF_16LE { 1 } else { 2 };
            let cut = even >= 2 && bytes[even - high] & 0xFC == 0xD8;
            if cut { even - 2 } else { even }
        }
        e if e == UTF_8 => match std::str::from_utf8(bytes) {
            Err(e) if e.error_len().is_none() => e.valid_up_to(),
            _ => len,
        },
        _ => {
            let mut at = 0;
            while at < len {
                let size = if bytes[at] > 0x80 { 2 } else { 1 };
                if at + size > len {
                    break;
                }
                at += size;
            }
            at
        }
    }
}

/// The text without its byte order mark. None if it is not text.
pub fn text(bytes: &[u8], cut: bool) -> Option<String> {
    let encoding = sniff(bytes, cut)?;
    let mut out = String::new();
    let mut decoder = encoding.new_decoder_with_bom_removal();
    let room = decoder.max_utf8_buffer_length(bytes.len());
    out.reserve(room.unwrap_or(bytes.len()));
    // Without the last flag an incomplete character at the end is left out.
    let _ = decoder.decode_to_string(bytes, &mut out, !cut);
    Some(out)
}

/// Composed form: macOS stores the letters of a Hangul syllable one by one, other systems do not.
pub fn nfc(text: &str) -> Cow<'_, str> {
    if text.is_ascii() {
        return Cow::Borrowed(text);
    }
    ComposingNormalizerBorrowed::new_nfc().normalize(text)
}
