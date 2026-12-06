use super::{serve::Reply, snapshot::Source};
use serde::Deserialize;
use serde_json::json;
use std::{
    sync::{Arc, Mutex, mpsc},
    thread,
    time::Duration,
};
use string_lyrics::{Lookup, Lyrics};

#[derive(Deserialize, PartialEq, Clone)]
#[serde(rename_all = "camelCase")]
struct Ask {
    song: String,
    local_only: bool,
}

struct Job {
    ask: Ask,
    source: Arc<Source>,
    answer: mpsc::Receiver<Reply>,
}

pub(super) struct PhoneLyrics {
    service: Arc<Lyrics>,
    job: Mutex<Option<Job>>,
}

fn looking() -> Reply {
    Reply::json(200, json!({"status": "looking"}))
}

impl PhoneLyrics {
    pub(super) fn new(service: Lyrics) -> Self {
        Self {
            service: Arc::new(service),
            job: Mutex::new(None),
        }
    }

    pub(super) fn answer(&self, source: Arc<Source>, body: &[u8]) -> Reply {
        let Ok(ask) = serde_json::from_slice::<Ask>(body) else {
            return Reply::error(400, "Send a song ID and localOnly.");
        };
        if source.lyrics_song(&ask.song).is_none() {
            return Reply::error(404, "This song isn't in String's library.");
        }
        let mut slot = self.job.lock().unwrap();
        if let Some(job) = slot.as_ref() {
            match job.answer.try_recv() {
                Err(mpsc::TryRecvError::Empty) => return looking(),
                Ok(reply) if job.ask == ask && Arc::ptr_eq(&source, &job.source) => {
                    *slot = None;
                    return reply;
                }
                _ => *slot = None,
            }
        }
        // One outstanding lookup, with no queue of songs the listener has already skipped.
        let (tx, answer) = mpsc::channel();
        let (service, copy, request) = (self.service.clone(), source.clone(), ask.clone());
        if thread::Builder::new()
            .name("string-phone-lyrics".into())
            .spawn(move || {
                let _ = tx.send(lookup(&service, &copy, &request));
            })
            .is_err()
        {
            return Reply::error(503, "String couldn't start the lyrics lookup.");
        }
        match answer.recv_timeout(Duration::from_millis(80)) {
            Ok(reply) => reply,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                *slot = Some(Job {
                    ask,
                    source,
                    answer,
                });
                looking()
            }
            Err(_) => Reply::error(503, "String couldn't finish the lyrics lookup."),
        }
    }
}

fn lookup(service: &Lyrics, source: &Source, ask: &Ask) -> Reply {
    let song = source
        .lyrics_song(&ask.song)
        .expect("validated against this immutable copy");
    let online = source.lyrics_online && !ask.local_only;
    let mode = if online {
        Lookup::Online
    } else {
        Lookup::BeforeOnlineDelay
    };
    let (found, pending) = service.lookup_with_pending(&song, mode, false);
    if found.lines.is_empty() && (found.retry || (online && pending)) {
        return Reply::error(502, "String couldn't finish looking for lyrics.");
    }
    let status = if source.lyrics_online && pending {
        // Local words can be shown offline, but opening Lyrics may still find a synced version.
        "unsearched"
    } else if found.lines.is_empty() || found.instrumental {
        "none"
    } else if found.synced {
        "synced"
    } else {
        "plain"
    };
    let mut reply = json!({"status": status, "lines": found.lines, "shift": source.shift(&ask.song)});
    // A translation String already made of these words (never a new one: Ollama isn't asked), one per line.
    if let Some((lang, model)) = &source.translation
        && !found.lines.is_empty()
    {
        let words: Vec<&str> = found.lines.iter().map(|l| l.text.as_str()).collect();
        if let Some(tr) = service.translated(&words, lang, model) {
            reply["tr"] = json!(tr);
        }
    }
    Reply::json(200, reply)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::playback::Session;
    use serde_json::Value;
    use std::{fs, path::Path};
    use tempfile::tempdir;

    fn library(dir: &Path, online: bool) -> (Arc<Source>, String) {
        let tracks = json!({"v": 1, "tracks": [{
            "path": dir.join("tone.flac"), "title":"Signal", "artist":"Duo", "duration":24
        }]});
        let mut s = Session::new(
            Default::default(),
            Default::default(),
            serde_json::from_value(tracks).unwrap(),
        );
        let id = s.models.songs[0].clone();
        s.set_field("lyricsShift", json!({&id: 0.6}));
        s.set_setting("lyricsOnline", online.into());
        (Arc::new(Source::from_session(&s, true)), id)
    }

    fn ask(song: &str, local_only: bool) -> Vec<u8> {
        serde_json::to_vec(&json!({"song": song, "localOnly": local_only})).unwrap()
    }

    fn value(reply: Reply) -> Value {
        assert_eq!(
            reply.status,
            200,
            "{}",
            String::from_utf8_lossy(&reply.body)
        );
        serde_json::from_slice(&reply.body).unwrap()
    }

    fn settled(phone: &PhoneLyrics, source: &Arc<Source>, request: &[u8]) -> Reply {
        for _ in 0..100 {
            let reply = phone.answer(source.clone(), request);
            if reply.status != 200
                || serde_json::from_slice::<Value>(&reply.body).unwrap()["status"] != "looking"
            {
                return reply;
            }
            thread::sleep(Duration::from_millis(10));
        }
        panic!("lookup did not settle");
    }

    #[test]
    fn local_words_timing_and_misses_follow_pc_consent() {
        let tmp = tempdir().unwrap();
        let phone = PhoneLyrics::new(Lyrics::with_base_url(tmp.path(), "http://127.0.0.1:0"));
        let (off, id) = library(tmp.path(), false);
        let (on, _) = library(tmp.path(), true);
        let full = ask(&id, false);
        let local = ask(&id, true);
        fs::write(tmp.path().join("tone.lrc"), "[00:02]Wake\n[00:05]Shine").unwrap();
        let got = value(settled(&phone, &on, &local));
        assert_eq!(
            got,
            json!({"status":"synced","shift":0.6,"lines":[{"t":2.,"text":"Wake"},{"t":5.,"text":"Shine"}]})
        );
        fs::write(tmp.path().join("tone.lrc"), "Plain words").unwrap();
        assert_eq!(value(settled(&phone, &off, &full))["status"], "plain");
        assert_eq!(value(settled(&phone, &on, &local))["status"], "unsearched");
        fs::remove_file(tmp.path().join("tone.lrc")).unwrap();
        assert_eq!(value(settled(&phone, &off, &full))["status"], "none");
        assert_eq!(value(settled(&phone, &on, &local))["status"], "unsearched");
        assert_eq!(settled(&phone, &on, &full).status, 502);
    }

    #[test]
    fn a_translation_made_on_the_pc_goes_with_the_words_while_translate_is_on() {
        let tmp = tempdir().unwrap();
        let phone = PhoneLyrics::new(Lyrics::with_base_url(tmp.path(), "http://127.0.0.1:0"));
        fs::write(tmp.path().join("tone.lrc"), "[00:02]Wake\n[00:05]Shine").unwrap();
        // Saved as String saves one: named by the model, language and words (FNV-1a over UTF-16), 2 = cache version.
        let text = "Wake\nShine";
        let key = format!("qwen3:14b\nSpanish\n{text}")
            .encode_utf16()
            .fold(2166136261u32, |h, c| (h ^ u32::from(c)).wrapping_mul(16777619));
        let dir = tmp.path().join("translations");
        fs::create_dir_all(&dir).unwrap();
        let record = json!({"v": 2, "model": "qwen3:14b", "lang": "Spanish", "same": false,
            "out": ["Despierta", "Brilla"], "at": 1});
        fs::write(dir.join(format!("{key:x}-{}.json", text.encode_utf16().count())), record.to_string()).unwrap();
        let (source, id) = library(tmp.path(), false);
        let with = |on: bool, lang: &str| {
            let mut s = Session::new(
                Default::default(),
                Default::default(),
                serde_json::from_value(json!({"v": 1, "tracks": [{
                    "path": tmp.path().join("tone.flac"), "title":"Signal", "artist":"Duo", "duration":24
                }]}))
                .unwrap(),
            );
            s.set_setting("translate", on.into());
            s.set_setting("trLang", lang.into());
            Arc::new(Source::from_session(&s, true))
        };
        let request = ask(&id, true);
        assert!(value(settled(&phone, &source, &request)).get("tr").is_none());
        let on = value(settled(&phone, &with(true, "Spanish"), &request));
        assert_eq!(on["tr"], json!(["Despierta", "Brilla"]));
        assert_eq!(on["lines"][1]["text"], "Shine");
        assert!(value(settled(&phone, &with(true, "French"), &request)).get("tr").is_none());
        assert!(value(settled(&phone, &with(false, "Spanish"), &request)).get("tr").is_none());
    }

    #[test]
    fn slow_lookup_is_shared_with_the_pc_and_polled_without_duplicate_requests() {
        let tmp = tempdir().unwrap();
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let base = format!("http://{}", server.server_addr());
        let phone = PhoneLyrics::new(Lyrics::with_base_url(tmp.path(), &base));
        let desktop = Lyrics::with_base_url(tmp.path(), &base);
        let (source, id) = library(tmp.path(), true);
        let full = ask(&id, false);
        assert_eq!(
            value(settled(&phone, &source, &ask(&id, true)))["status"],
            "unsearched"
        );
        assert!(server.try_recv().unwrap().is_none());
        assert_eq!(
            value(phone.answer(source.clone(), &full))["status"],
            "looking"
        );
        let request = server
            .recv_timeout(Duration::from_secs(2))
            .unwrap()
            .unwrap();
        assert!(request.url().starts_with("/api/get?"));
        assert_eq!(
            value(phone.answer(source.clone(), &full))["status"],
            "looking"
        );
        thread::scope(|scope| {
            let pc = scope.spawn(|| desktop.get(&source.lyrics_song(&id).unwrap(), true, false));
            request
                .respond(tiny_http::Response::from_string(
                    r#"{"syncedLyrics":"[00:01]Glow"}"#,
                ))
                .unwrap();
            assert_eq!(value(settled(&phone, &source, &full))["status"], "synced");
            assert!(pc.join().unwrap().synced);
        });
        assert!(server.try_recv().unwrap().is_none());
    }
}
