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
