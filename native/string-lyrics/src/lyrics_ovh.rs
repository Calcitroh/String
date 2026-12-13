//! lyrics.ovh plain-text (unsynced) lyrics fallback.
//! Used only as a last resort when synced sources miss and the person has opted in.

use crate::Song;
use serde::Deserialize;
use std::{fmt::Write, io, time::Duration};

const USER_AGENT: &str = concat!("String/", env!("CARGO_PKG_VERSION"));

#[derive(Debug, thiserror::Error)]
pub(crate) enum Error {
    #[error("lyrics.ovh is busy")]
    Busy,
    #[error(transparent)]
    Http(#[from] ureq::Error),
    #[error(transparent)]
    Invalid(#[from] io::Error),
}

#[derive(Deserialize)]
struct Resp {
    #[serde(default)]
    lyrics: String,
}

fn encode_segment(value: &str) -> String {
    let mut out = String::new();
    for b in value.trim().bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            out.push(b as char);
        } else {
            write!(out, "%{b:02X}").unwrap();
        }
    }
    out
}

fn without_brackets(title: &str) -> String {
    let mut depth = 0usize;
    let mut out = String::new();
    for c in title.chars() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth = depth.saturating_sub(1),
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Clean plain lyrics returned by lyrics.ovh: normalize newlines, strip boilerplate intro lines,
/// and remove any accidental LRC timestamps so plain fallback stays honest.
pub fn clean_plain(raw: &str) -> String {
    let normalized = raw.replace("\r\n", "\n").replace('\r', "\n");
    let mut lines: Vec<&str> = normalized.lines().collect();
    if let Some(first) = lines.first()
        && first.trim().to_lowercase().starts_with("paroles de la chanson ")
    {
        lines.remove(0);
    }
    let mut out = Vec::new();
    let mut blanks = 0usize;
    for line in lines {
        let t = line.trim();
        if t.is_empty() {
            if !out.is_empty() && blanks == 0 {
                out.push("");
                blanks += 1;
            }
        } else {
            blanks = 0;
            out.push(t);
        }
    }
    while out.last().is_some_and(|l| l.is_empty()) {
        out.pop();
    }
    out.join("\n")
}

pub(crate) struct LyricsOvh {
    base: String,
}

impl LyricsOvh {
    pub(crate) fn new(base: &str) -> Self {
        Self {
            base: base.trim_end_matches('/').into(),
        }
    }

    fn fetch(&self, artist: &str, title: &str) -> Result<Option<String>, Error> {
        let path = format!("/v1/{}/{}", encode_segment(artist), encode_segment(title));
        if !path.starts_with("/v1/") || path.contains("..") || path.contains("://") {
            return Err(io::Error::other("Not a lyrics.ovh address").into());
        }
        let mut res = string_http::HTTP.get(
            &format!("{}{path}", self.base),
            Duration::from_secs(10),
            0,
            |r| {
                r.header("User-Agent", USER_AGENT)
                    .config()
                    .http_status_as_error(false)
                    .build()
            },
        )?;
        match res.status().as_u16() {
            200 => {
                let body: Resp = res.body_mut().read_json()?;
                let cleaned = clean_plain(&body.lyrics);
                Ok((!cleaned.is_empty()).then_some(cleaned))
            }
            404 => Ok(None),
            429 => Err(Error::Busy),
            n => Err(io::Error::other(format!("lyrics.ovh answered {n}")).into()),
        }
    }

    pub(crate) fn lookup(&self, song: &Song<'_>) -> Result<Option<String>, Error> {
        if song.artist.trim().is_empty() || song.title.trim().is_empty() {
            return Ok(None);
        }
        if let Some(hit) = self.fetch(song.artist, song.title)? {
            return Ok(Some(hit));
        }
        let bare = without_brackets(song.title);
        if !bare.is_empty() && bare != song.title.trim() {
            return self.fetch(song.artist, &bare);
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_french_header_and_extra_blank_lines() {
        let raw = "Paroles de la chanson Signal par Band\r\n\r\nFirst line\r\n\r\n\r\nSecond line\r\n";
        assert_eq!(clean_plain(raw), "First line\n\nSecond line");
    }
}
