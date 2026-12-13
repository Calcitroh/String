use serde_json::json;
use std::{
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
};
use string_lyrics::{Lookup, Lyrics, Providers, Song, Source};
use tempfile::tempdir;

/// Minimal loopback HTTP server for testing NetEase / lyrics.ovh / LRCLIB fallbacks.
fn mock_server(handler: impl Fn(&str) -> (u16, String) + Send + 'static) -> (String, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let hits = Arc::new(AtomicUsize::new(0));
    let count = hits.clone();
    thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { return };
            let mut reader = BufReader::new(stream);
            let mut head = String::new();
            while !head.ends_with("\r\n\r\n") {
                if reader.read_line(&mut head).unwrap_or(0) == 0 {
                    break;
                }
            }
            let first = head.lines().next().unwrap_or("");
            let path = first.split_whitespace().nth(1).unwrap_or("/");
            count.fetch_add(1, Ordering::Relaxed);
            let (status, body) = handler(path);
            let reason = match status {
                200 => "OK",
                404 => "Not Found",
                429 => "Too Many Requests",
                _ => "Error",
            };
            let _ = reader.get_mut().write_all(
                format!(
                    "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .as_bytes(),
            );
        }
    });
    (format!("http://{addr}"), hits)
}

#[test]
fn lrclib_miss_falls_back_to_netease_only_with_consent() {
    let tmp = tempdir().unwrap();
    let path = tmp.path().join("flow.mp3");
    let song = Song {
        id: "flow",
        path: &path,
        title: "Night Drive",
        artist: "Signal Band",
        album: "Echoes",
        duration: 185.0,
    };

    let (lrclib_url, lrclib_hits) = mock_server(|_| (404, "null".into()));
    let (netease_url, netease_hits) = mock_server(|p| {
        if p.starts_with("/api/search/get") {
            (
                200,
                json!({
                    "result": {
                        "songs": [{
                            "id": 4242,
                            "name": "Night Drive",
                            "artists": [{"name": "Signal Band"}],
                            "duration": 185000
                        }]
                    }
                })
                .to_string(),
            )
        } else if p.starts_with("/api/song/lyric?id=4242") {
            (
                200,
                json!({
                    "lrc": {
                        "lyric": "[00:00.00] 作词 : Writer\n[00:10.00] Riding through the neon fog\n[00:14.50] Engines hum along"
                    }
                })
                .to_string(),
            )
        } else {
            (404, "{}".into())
        }
    });
    let (ovh_url, ovh_hits) = mock_server(|_| (404, "{}".into()));

    let lyrics = Lyrics::with_endpoints(tmp.path(), &lrclib_url, &netease_url, &ovh_url);

    // 1. With only LRCLIB enabled, NetEase is NEVER called.
    let r1 = lyrics.lookup_with(&song, Lookup::Online, Providers::lrclib_only(), false);
    assert_eq!(r1.source, Source::None);
    assert!(lrclib_hits.load(Ordering::Relaxed) >= 1);
    assert_eq!(netease_hits.load(Ordering::Relaxed), 0);
    assert_eq!(ovh_hits.load(Ordering::Relaxed), 0);

    // 2. When NetEase consent is enabled later, String skips LRCLIB (already asked) and hits NetEase!
    let lrclib_before = lrclib_hits.load(Ordering::Relaxed);
    let r2 = lyrics.lookup_with(
        &song,
        Lookup::Online,
        Providers {
            lrclib: true,
            netease: true,
            lyrics_ovh: false,
        },
        false,
    );
    assert_eq!(r2.source, Source::Netease);
    assert!(r2.synced);
    assert_eq!(r2.lines.len(), 2);
    assert_eq!(r2.lines[0].text, "Riding through the neon fog");
    assert_eq!(lrclib_hits.load(Ordering::Relaxed), lrclib_before);
    assert_eq!(netease_hits.load(Ordering::Relaxed), 2);
    assert_eq!(ovh_hits.load(Ordering::Relaxed), 0);
}

#[test]
fn plain_lyrics_ovh_fallback_is_unsynced_and_never_overrides_synced() {
    let tmp = tempdir().unwrap();
    let path = tmp.path().join("plain.mp3");
    let song = Song {
        id: "plain",
        path: &path,
        title: "Quiet Road (Remastered)",
        artist: "Static Duo",
        album: "Tape",
        duration: 210.0,
    };

    let (lrclib_url, _) = mock_server(|_| (404, "null".into()));
    let (netease_url, _) = mock_server(|_| (200, json!({"result":{"songs":[]}}).to_string()));
    let (ovh_url, ovh_hits) = mock_server(|p| {
        if p.contains("Quiet%20Road") && !p.contains("Remastered") {
            (
                200,
                json!({
                    "lyrics": "Paroles de la chanson Quiet Road par Static Duo\r\n\r\nLine one\r\nLine two"
                })
                .to_string(),
            )
        } else {
            (404, "{}".into())
        }
    });

    let lyrics = Lyrics::with_endpoints(tmp.path(), &lrclib_url, &netease_url, &ovh_url);
    let r = lyrics.lookup_with(
        &song,
        Lookup::Online,
        Providers {
            lrclib: true,
            netease: true,
            lyrics_ovh: true,
        },
        false,
    );
    assert_eq!(r.source, Source::LyricsOvh);
    assert!(!r.synced);
    assert_eq!(r.text, "Line one\nLine two");
    assert_eq!(ovh_hits.load(Ordering::Relaxed), 2);
}
