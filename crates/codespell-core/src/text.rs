//! Reading, decoding and line splitting, matching Python's `open(..., newline="")`
//! behaviour and codespell's `FileOpener`.

use std::borrow::Cow;
use std::fmt::Write as _;

/// How a file was decoded, and therefore how it must be encoded on write.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Encoding {
    Utf8,
    Latin1,
    /// A chardet-detected charset, only reachable with `-e`.
    Detected {
        label: &'static str,
        index: u8,
    },
}

impl Encoding {
    /// The name Python would report as `f.encoding`.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Encoding::Utf8 => "utf-8",
            Encoding::Latin1 => "iso-8859-1",
            Encoding::Detected { label, .. } => label,
        }
    }
}

/// Python's `str.rstrip()` with no arguments: strips characters for which
/// `str.isspace()` is true, which is the Unicode `White_Space` property plus the
/// four C0 separators Python treats as space.
#[must_use]
pub fn rstrip(s: &str) -> &str {
    s.trim_end_matches(py_isspace)
}

/// Python's `str.strip()`.
#[must_use]
pub fn strip(s: &str) -> &str {
    s.trim_matches(py_isspace)
}

/// Python's `str.lstrip()`.
#[must_use]
pub fn lstrip(s: &str) -> &str {
    s.trim_start_matches(py_isspace)
}

fn py_isspace(c: char) -> bool {
    c.is_whitespace() || matches!(c, '\u{1c}' | '\u{1d}' | '\u{1e}' | '\u{1f}')
}

/// Split text into lines the way `TextIOWrapper.readlines()` does in universal
/// newline mode with `newline=""`: break after `\r\n`, `\r` or `\n`, keeping the
/// terminator, and leave a trailing unterminated line as its own line.
#[must_use]
pub fn split_lines_keep_ends(text: &str) -> Vec<&str> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut start = 0;
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\n' => {
                out.push(&text[start..=i]);
                i += 1;
                start = i;
            }
            b'\r' => {
                if i + 1 < bytes.len() && bytes[i + 1] == b'\n' {
                    out.push(&text[start..i + 2]);
                    i += 2;
                } else {
                    out.push(&text[start..=i]);
                    i += 1;
                }
                start = i;
            }
            _ => i += 1,
        }
    }
    if start < bytes.len() {
        out.push(&text[start..]);
    }
    out
}

/// `is_text_file`: a file is binary when the first 1024 bytes contain a NUL.
#[must_use]
pub fn is_text_file(bytes: &[u8]) -> bool {
    let head = &bytes[..bytes.len().min(1024)];
    !head.contains(&0)
}

/// Decode bytes the way `FileOpener.open_with_internal` does: UTF-8 first, then
/// ISO-8859-1, emitting the same warnings on the way.
///
/// Returns the decoded text, the encoding, and the warnings that the oracle
/// would have written to stderr (in order).
#[must_use]
pub fn decode_internal(
    filename: &str,
    bytes: &[u8],
    quiet_level: u32,
) -> (String, Encoding, String) {
    let mut warn = String::new();
    if let Ok(s) = std::str::from_utf8(bytes) {
        (s.to_string(), Encoding::Utf8, warn)
    } else {
        // `open_with_internal`: the UnicodeDecodeError warning is printed
        // while still on the utf-8 attempt, then the next attempt announces
        // itself.
        encoding_warning(filename, quiet_level, &mut warn);
        (decode_latin1(bytes), Encoding::Latin1, warn)
    }
}

/// Same result as [`decode_internal`], but consumes the byte buffer so the
/// valid-UTF-8 path reuses its allocation instead of copying a whole file.
#[must_use]
pub fn decode_internal_owned(
    filename: &str,
    bytes: Vec<u8>,
    quiet_level: u32,
) -> (String, Encoding, String) {
    let mut warn = String::new();
    match String::from_utf8(bytes) {
        Ok(s) => (s, Encoding::Utf8, warn),
        Err(e) => {
            encoding_warning(filename, quiet_level, &mut warn);
            let bytes = e.into_bytes();
            (decode_latin1(&bytes), Encoding::Latin1, warn)
        }
    }
}

fn encoding_warning(filename: &str, quiet_level: u32, warn: &mut String) {
    if quiet_level & crate::report::Quiet::ENCODING == 0 {
        let _ = writeln!(
            warn,
            "WARNING: Cannot decode file using encoding \"utf-8\": {filename}"
        );
        warn.push_str("WARNING: Trying next encoding \"iso-8859-1\"\n");
    }
}

/// ISO-8859-1 decoding never fails: every byte is its own code point.
#[must_use]
pub fn decode_latin1(bytes: &[u8]) -> String {
    bytes.iter().map(|&b| char::from(b)).collect()
}

/// Encode text back the way Python's `open(encoding=..., newline="")` would.
#[must_use]
pub fn encode(text: &str, encoding: Encoding) -> Cow<'_, [u8]> {
    match encoding {
        Encoding::Utf8 | Encoding::Detected { index: 0, .. } => Cow::Borrowed(text.as_bytes()),
        Encoding::Latin1 => {
            let mut out = Vec::with_capacity(text.len());
            for c in text.chars() {
                out.push(u8::try_from(u32::from(c)).unwrap_or(b'?'));
            }
            Cow::Owned(out)
        }
        Encoding::Detected { index, .. } => match index {
            1 => {
                let mut out = Vec::with_capacity(text.len());
                for c in text.chars() {
                    out.push(u8::try_from(u32::from(c)).unwrap_or(b'?'));
                }
                Cow::Owned(out)
            }
            _ => Cow::Owned(encode_utf16le(text)),
        },
    }
}

fn encode_utf16le(text: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len() * 2);
    for unit in text.encode_utf16() {
        out.extend_from_slice(&unit.to_le_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_on_all_three_newline_styles() {
        assert_eq!(
            split_lines_keep_ends("a\nb\r\nc\rd"),
            vec!["a\n", "b\r\n", "c\r", "d"]
        );
        assert_eq!(split_lines_keep_ends("a\n"), vec!["a\n"]);
        assert_eq!(split_lines_keep_ends(""), Vec::<&str>::new());
        assert_eq!(split_lines_keep_ends("\n\n"), vec!["\n", "\n"]);
    }

    #[test]
    fn only_the_first_kilobyte_decides_binaryness() {
        let mut v = vec![b'a'; 2048];
        v[1500] = 0;
        assert!(is_text_file(&v));
        v[1000] = 0;
        assert!(!is_text_file(&v));
    }

    #[test]
    fn latin1_fallback_is_lossless_for_bytes() {
        let raw = b"caf\xe9\n";
        let (text, enc, warn) = decode_internal("f", raw, 0);
        assert_eq!(text, "café\n");
        assert_eq!(enc, Encoding::Latin1);
        assert!(warn.contains("Cannot decode file using encoding \"utf-8\": f"));
        assert!(warn.contains("Trying next encoding"));
        assert_eq!(encode(&text, enc).as_ref(), raw);
    }

    #[test]
    fn encoding_warnings_can_be_quieted() {
        let raw = b"caf\xe9\n";
        let (_, _, warn) = decode_internal("f", raw, crate::report::Quiet::ENCODING);
        assert_eq!(warn, "");
    }
}
