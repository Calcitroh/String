use super::{Model, State, invalid};
use serde_json::value::RawValue;
use std::{borrow::Cow, io};

/// Redact only the credential's value. Recovery copies retain formatting, duplicate
/// properties, unknown fields, and even the original escaping of Windows file names.
pub(super) fn public_bytes<'a>(name: &str, bytes: &'a [u8]) -> io::Result<Cow<'a, [u8]>> {
    if name != State::NAME
        || (memchr::memmem::find(bytes, b"lfmKey").is_none()
            && memchr::memmem::find(bytes, b"discogsToken").is_none()
            && memchr::memmem::find(bytes, br"\u").is_none())
    {
        return Ok(Cow::Borrowed(bytes));
    }
    let start = if bytes.starts_with(&[0xef, 0xbb, 0xbf]) {
        3
    } else {
        0
    };
    // An ambiguous, damaged state stays in the profile instead of being sent to Documents.
    serde_json::from_slice::<&RawValue>(&bytes[start..]).map_err(invalid)?;
    let mut result = Vec::new();
    let mut copied = 0;
    let mut at = start;
    let mut depth = 0;
    let mut settings = false;
    while at < bytes.len() {
        match bytes[at] {
            b'{' | b'[' => depth += 1,
            b'}' | b']' => {
                if depth == 2 {
                    settings = false;
                }
                depth -= 1;
            }
            _ => {}
        }
        if bytes[at] != b'"' {
            at += 1;
            continue;
        }
        let first = at;
        at = first + 1;
        while bytes[at] != b'"' {
            at += if bytes[at] == b'\\' { 2 } else { 1 };
        }
        at += 1;
        let token = &bytes[first..at];
        if depth != 1 && !(settings && depth == 2) {
            continue;
        }
        let mut value = at;
        while bytes.get(value).is_some_and(u8::is_ascii_whitespace) {
            value += 1;
        }
        if bytes.get(value) != Some(&b':') {
            continue;
        }
        value += 1;
        while bytes.get(value).is_some_and(u8::is_ascii_whitespace) {
            value += 1;
        }
        let matches = if depth == 1 {
            &token[1..token.len() - 1] == b"set"
                || (token.contains(&b'\\')
                    && serde_json::from_slice::<String>(token).is_ok_and(|s| s == "set"))
        } else {
            let inner = &token[1..token.len() - 1];
            inner == b"lfmKey"
                || inner == b"discogsToken"
                || (token.contains(&b'\\')
                    && serde_json::from_slice::<String>(token)
                        .is_ok_and(|s| s == "lfmKey" || s == "discogsToken"))
        };
        if depth == 1 {
            settings = matches && bytes.get(value) == Some(&b'{');
            continue;
        }
        if !matches {
            continue;
        }
        let mut reader =
            serde_json::Deserializer::from_slice(&bytes[value..]).into_iter::<&RawValue>();
        reader
            .next()
            .ok_or_else(|| invalid("missing setting"))?
            .map_err(invalid)?;
        at = value + reader.byte_offset();
        result.extend_from_slice(&bytes[copied..value]);
        result.extend_from_slice(br#""""#);
        copied = at;
    }
    if copied == 0 {
        return Ok(Cow::Borrowed(bytes));
    }
    result.extend_from_slice(&bytes[copied..]);
    Ok(Cow::Owned(result))
}
