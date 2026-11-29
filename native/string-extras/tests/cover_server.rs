use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    thread,
};
use string_extras::cover_server::{self, CoverServer, Upload, Uploaded};

/// A server on loopback that answers `status` to `count` requests and hands back what each one was.
fn fake(status: u16, count: usize) -> (String, thread::JoinHandle<Vec<(String, Vec<u8>)>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let worker = thread::spawn(move || {
        let mut seen = Vec::new();
        for _ in 0..count {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream);
            let mut head = String::new();
            while !head.ends_with("\r\n\r\n") {
                if reader.read_line(&mut head).unwrap() == 0 {
                    break;
                }
            }
            let length = head
                .lines()
                .find_map(|l| {
                    l.to_ascii_lowercase()
                        .strip_prefix("content-length:")
                        .map(|v| v.trim().parse::<usize>().unwrap())
                })
                .unwrap_or(0);
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            let answer =
                format!("HTTP/1.1 {status} X\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            reader.get_mut().write_all(answer.as_bytes()).unwrap();
            seen.push((head.to_ascii_lowercase(), body));
        }
        seen
    });
    (base, worker)
}

fn write(dir: &std::path::Path, json: &str) {
    fs::write(dir.join("cover-server.json"), json).unwrap();
}

#[test]
fn picture_name_is_sha256_hex() {
    assert_eq!(
        cover_server::picture_name(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad.jpg"
    );
}

#[test]
fn address_is_trimmed() {
    let dir = tempfile::tempdir().unwrap();
    write(
        dir.path(),
        r#"{"address":" https://x.test/p/ ","key":" k "}"#,
    );
    let s = cover_server::load(dir.path()).unwrap();
    assert_eq!(s.address, "https://x.test/p");
    assert_eq!(s.key, "k");
    assert_eq!(
        cover_server::address_of(&s, "a.jpg"),
        "https://x.test/p/a.jpg"
    );
}

#[test]
fn only_https_or_loopback() {
    let dir = tempfile::tempdir().unwrap();
    for (address, ok) in [
        ("http://x.test", false),
        ("http://127.0.0.1:9", true),
        ("http://localhost:9/p", true),
        ("http://[::1]:9", true),
        ("ftp://x.test", false),
        ("https://x.test", true),
        ("x.test", false),
        ("", false),
    ] {
        write(
            dir.path(),
            &format!(r#"{{"address":"{address}","key":"k"}}"#),
        );
        assert_eq!(cover_server::load(dir.path()).is_some(), ok, "{address}");
    }
    write(dir.path(), r#"{"address":"https://x.test","key":"  "}"#);
    assert!(cover_server::load(dir.path()).is_none(), "an empty key");
    write(dir.path(), "{broken");
    assert!(cover_server::load(dir.path()).is_none(), "a broken file");
    assert!(cover_server::allowed("https://x.test/p"));
    assert!(!cover_server::allowed("http://x.test/p"));
}

#[test]
fn save_none_removes_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let s = CoverServer {
        address: "https://x.test/p".into(),
        key: "k".into(),
    };
    cover_server::save(dir.path(), Some(&s)).unwrap();
    assert_eq!(cover_server::load(dir.path()), Some(s));
    cover_server::save(dir.path(), None).unwrap();
    assert!(!dir.path().join("cover-server.json").exists());
    cover_server::save(dir.path(), None).unwrap();
}

#[test]
fn debug_hides_the_key() {
    let s = CoverServer {
        address: "https://x.test/p".into(),
        key: "very-secret".into(),
    };
    let shown = format!("{s:?}");
    assert!(!shown.contains("very-secret"), "{shown}");
    assert!(shown.contains("https://x.test/p"), "{shown}");
}

#[test]
fn upload_puts_the_picture() {
    let (base, worker) = fake(201, 1);
    let s = CoverServer {
        address: format!("{base}/p"),
        key: "k".into(),
    };
    let jpeg = b"\xFF\xD8\xFFpicture";
    let name = cover_server::picture_name(jpeg);
    assert_eq!(
        cover_server::upload(&s, jpeg),
        Upload::Stored(format!("{base}/p/{name}"))
    );
    let seen = worker.join().unwrap();
    let (head, body) = &seen[0];
    assert!(head.starts_with(&format!("put /p/{name} ")), "{head}");
    assert!(head.contains("authorization: bearer k\r\n"), "{head}");
    assert!(head.contains("content-type: image/jpeg\r\n"), "{head}");
    assert!(head.contains("user-agent: string/"), "{head}");
    assert_eq!(body, jpeg);
}

#[test]
fn a_picture_already_there_counts_as_stored() {
    let (base, worker) = fake(200, 1);
    let s = CoverServer {
        address: base.clone(),
        key: "k".into(),
    };
    assert!(matches!(
        cover_server::upload(&s, b"\xFF\xD8\xFF"),
        Upload::Stored(_)
    ));
    worker.join().unwrap();
}

#[test]
fn refused_upload_is_reported() {
    for status in [401, 403] {
        let (base, worker) = fake(status, 1);
        let s = CoverServer {
            address: base,
            key: "wrong".into(),
        };
        assert_eq!(
            cover_server::upload(&s, b"\xFF\xD8\xFF"),
            Upload::Refused(status)
        );
        worker.join().unwrap();
    }
}

#[test]
fn other_answers_fail() {
    let (base, worker) = fake(500, 1);
    let s = CoverServer {
        address: base,
        key: "k".into(),
    };
    assert!(matches!(
        cover_server::upload(&s, b"\xFF\xD8\xFF"),
        Upload::Failed(_)
    ));
    worker.join().unwrap();
}

#[test]
fn offline_upload_fails() {
    let s = CoverServer {
        address: "http://127.0.0.1:9".into(),
        key: "k".into(),
    };
    assert!(matches!(
        cover_server::upload(&s, b"\xFF\xD8\xFF"),
        Upload::Failed(_)
    ));
}

#[test]
fn uploaded_remembers_per_address_and_keeps_5000() {
    let dir = tempfile::tempdir().unwrap();
    let mut u = Uploaded::load(dir.path());
    assert!(!u.contains("https://a.test", "x.jpg"));
    for i in 0..5100 {
        u.insert("https://a.test", &format!("{i}.jpg"));
    }
    u.insert("https://b.test", "only.jpg");
    u.insert("https://b.test", "only.jpg");
    u.save(dir.path()).unwrap();
    let u = Uploaded::load(dir.path());
    assert!(!u.contains("https://a.test", "99.jpg"), "the oldest went");
    assert!(u.contains("https://a.test", "100.jpg"));
    assert!(u.contains("https://a.test", "5099.jpg"));
    assert!(!u.contains("https://a.test", "only.jpg"), "per address");
    assert!(u.contains("https://b.test", "only.jpg"));
    let text = fs::read_to_string(dir.path().join("own-covers.json")).unwrap();
    let json: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(json["https://a.test"].as_array().unwrap().len(), 5000);
    assert_eq!(json["https://b.test"].as_array().unwrap().len(), 1);
}

#[test]
fn a_broken_memory_starts_empty() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("own-covers.json"), "[1,2").unwrap();
    assert!(!Uploaded::load(dir.path()).contains("https://a.test", "x.jpg"));
}

#[test]
fn upload_sends_a_whole_picture() {
    let (base, worker) = fake(201, 1);
    let s = CoverServer {
        address: base,
        key: "k".into(),
    };
    let mut jpeg = b"\xFF\xD8\xFF".to_vec();
    jpeg.extend((0..60_000u32).map(|i| (i % 251) as u8));
    assert!(matches!(cover_server::upload(&s, &jpeg), Upload::Stored(_)));
    assert_eq!(worker.join().unwrap()[0].1, jpeg);
}
