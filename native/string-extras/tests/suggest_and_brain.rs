use serde_json::json;
use std::{
    collections::HashSet,
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    thread,
};
use string_extras::{
    audio_brain::{
        mel::mel_patches,
        store::{AudioBrainStore, AudioProfile, cosine_similarity, quantize_embedding},
    },
    genres::{
        clean::{from_curated, from_discogs_label},
        discogs::{Discogs, DiscogsLookup},
        listenbrainz::ListenBrainz,
        musicbrainz::{MbLookup, MusicBrainz},
    },
    suggest::{
        DiscoverClients, DiscoverSeed, FeedbackStore, LibrarySong, discover_new,
        discover_track_key, rank_library,
    },
};

fn mock_http(handler: impl Fn(&str) -> (u16, String) + Send + 'static) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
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
            let (status, body) = handler(path);
            let _ = reader.get_mut().write_all(
                format!(
                    "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .as_bytes(),
            );
        }
    });
    format!("http://{addr}")
}

#[test]
fn discogs_labels_and_curated_cleaning_drop_junk() {
    assert_eq!(
        from_discogs_label("Electronic---Synth-pop"),
        ("synth-pop".into(), "electronic".into())
    );
    let cleaned = from_curated(
        &[
            "british".into(),
            "Synthpop".into(),
            "sad".into(),
            "EBM".into(),
            "Alt Rock".into(),
            "driving".into(),
        ],
        "Some Band",
    );
    assert_eq!(cleaned, ["synth-pop", "ebm", "alternative rock"]);
}

#[test]
fn mel_patches_and_audio_brain_store_roundtrip() {
    // 4 seconds of 440 Hz sine wave at 16 kHz.
    let samples: Vec<f32> = (0..64_000)
        .map(|i| (2.0 * std::f32::consts::PI * 440.0 * i as f32 / 16_000.0).sin() * 0.5)
        .collect();
    let (n, data) = mel_patches(&samples).unwrap();
    assert!(n >= 1);
    assert_eq!(data.len(), n * 128 * 96);

    let dir = tempfile::tempdir().unwrap();
    let mut store = AudioBrainStore::load(dir.path());
    let emb = quantize_embedding(&[1.0, 0.5, -0.5, 0.0]);
    store.insert(
        "track1".into(),
        AudioProfile {
            size: 1234,
            mtime: 5678,
            genres: vec!["synth-pop".into(), "ebm".into()],
            styles: vec![("Electronic---Synth-pop".into(), 0.72)],
            embedding: emb.clone(),
        },
    );
    store.save(dir.path()).unwrap();
    let reloaded = AudioBrainStore::load(dir.path());
    assert!(reloaded.is_fresh("track1", 1234, 5678));
    assert!(!reloaded.is_fresh("track1", 9999, 5678));
    assert!(cosine_similarity(&reloaded.get("track1").unwrap().embedding, &emb) > 0.99);
}

#[test]
fn audio_similarity_outweighs_genre_disagreement_and_respects_3x_dismiss() {
    let mut audio = AudioBrainStore::default();
    let seed_emb = quantize_embedding(&[1.0, 0.9, 0.1, 0.0]);
    let sound_twin_diff_genre = quantize_embedding(&[0.98, 0.92, 0.12, 0.0]);
    let same_genre_wrong_sound = quantize_embedding(&[0.0, 0.0, 0.9, 1.0]);

    let make = |emb: Vec<i8>| AudioProfile {
        size: 1,
        mtime: 1,
        genres: vec![],
        styles: vec![],
        embedding: emb,
    };
    audio.insert("seed".into(), make(seed_emb));
    audio.insert("twin".into(), make(sound_twin_diff_genre));
    audio.insert("same_genre".into(), make(same_genre_wrong_sound));

    let songs = vec![
        LibrarySong {
            id: "seed".into(),
            title: "Drive".into(),
            artist: "Alpha".into(),
            genres: vec!["synth-pop".into()],
            heard_secs: 300.0,
            days_since_played: Some(1),
            session_affinity: 0.0,
            playlist_affinity: 0.0,
        },
        LibrarySong {
            id: "twin".into(),
            title: "Pulse".into(),
            artist: "Beta".into(),
            genres: vec!["stoner rock".into()], // Completely different genre tag!
            heard_secs: 900.0,
            days_since_played: Some(120),
            session_affinity: 0.0,
            playlist_affinity: 0.0,
        },
        LibrarySong {
            id: "same_genre".into(),
            title: "Slow Ballad".into(),
            artist: "Gamma".into(),
            genres: vec!["synth-pop".into()], // Same genre tag, totally different sound!
            heard_secs: 100.0,
            days_since_played: Some(5),
            session_affinity: 0.0,
            playlist_affinity: 0.0,
        },
    ];

    let mut fb = FeedbackStore::default();
    let ranked = rank_library(
        "pl1",
        &["seed".into()],
        &songs,
        &audio,
        &fb,
        5,
        &HashSet::new(),
    );
    assert_eq!(
        ranked.len(),
        1,
        "same_genre wrong sound should be below bar"
    );
    assert_eq!(ranked[0].id, "twin");

    // Dismiss artist Beta 3 times -> suppressed completely.
    fb.dismiss("pl1", "other1", "Beta");
    fb.dismiss("pl1", "other2", "Beta");
    fb.dismiss("pl1", "other3", "Beta");
    let ranked_after = rank_library(
        "pl1",
        &["seed".into()],
        &songs,
        &audio,
        &fb,
        5,
        &HashSet::new(),
    );
    assert!(ranked_after.is_empty());
}

#[test]
fn discover_new_returns_recording_links_and_filters_conflicts() {
    const PICK: &str = "11111111-2222-3333-4444-555555555555";
    const SKIP: &str = "22222222-2222-3333-4444-555555555555";
    const SEED: &str = "33333333-2222-3333-4444-555555555555";
    let lb_url = mock_http(|p| {
        assert!(p.starts_with("/similar-recordings/json?"));
        assert!(p.contains(SEED));
        (200, json!([
          {"artist_credit_name":"Other Band","recording_name":"Dust","recording_mbid":SKIP,"score":90},
          {"artist_credit_name":"True Match Band","recording_name":"Neon Pulse","release_name":"Night","recording_mbid":PICK,"score":80},
          {"artist_credit_name":"Untrusted","recording_name":"Invalid","recording_mbid":"../bad","score":85},
          {"artist_credit_name":"Weak","recording_name":"Noise","recording_mbid":PICK,"score":1},
        ]).to_string())
    });
    let mb_url = mock_http(|p| {
        let genre = if p.contains(SKIP) {
            "country"
        } else {
            "synth-pop"
        };
        (
            200,
            json!({"length":182000,"genres":[{"name":genre,"count":3}]}).to_string(),
        )
    });
    let clients = DiscoverClients {
        listenbrainz: ListenBrainz::with_base(&lb_url),
        musicbrainz: MusicBrainz::with_base(&mb_url),
        lastfm: None,
    };

    let seeds = vec![DiscoverSeed {
        artist: "Seed Band".into(),
        title: "Seed Song".into(),
        genres: vec!["ebm".into(), "synth-pop".into()],
        mb_recording: Some(SEED.into()),
    }];

    let owned = HashSet::from([discover_track_key("Seed Band", "Seed Song")]);
    let picks = discover_new(
        "pl1",
        &seeds,
        &owned,
        &FeedbackStore::default(),
        &clients,
        6,
        || false,
    )
    .unwrap();
    assert_eq!(picks.len(), 1);
    assert_eq!(picks[0].artist, "True Match Band");
    assert_eq!(picks[0].title, "Neon Pulse");
    assert_eq!(picks[0].duration, 182);
    assert_eq!(
        picks[0].link,
        format!("https://musicbrainz.org/recording/{PICK}")
    );
    assert_eq!(picks[0].album, "Night");
    let mut suppressed = FeedbackStore::default();
    suppressed.dismiss(
        "pl1",
        &discover_track_key("True Match Band", "Neon Pulse"),
        "True Match Band",
    );
    assert!(
        discover_new("pl1", &seeds, &owned, &suppressed, &clients, 6, || false)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn discovery_distinguishes_outages_from_no_matches_and_can_stop() {
    let seeds = [DiscoverSeed {
        artist: "Test".into(),
        title: "Example".into(),
        genres: vec![],
        mb_recording: Some("33333333-2222-3333-4444-555555555555".into()),
    }];
    let make_clients = |status| {
        let base = mock_http(move |_| (status, "[]".into()));
        DiscoverClients {
            listenbrainz: ListenBrainz::with_base(&base),
            musicbrainz: MusicBrainz::with_base(&base),
            lastfm: None,
        }
    };
    let run = |status, cancelled| {
        discover_new(
            "test",
            &seeds,
            &HashSet::new(),
            &FeedbackStore::default(),
            &make_clients(status),
            6,
            || cancelled,
        )
    };
    assert!(run(503, false).is_err());
    assert!(run(200, false).unwrap().is_empty());
    assert!(run(503, true).unwrap().is_empty());
}

#[test]
fn musicbrainz_and_discogs_clients_parse_curated_genres() {
    let mb_url = mock_http(|p| {
        if p.starts_with("/recording/") {
            (
                200,
                json!({
                    "recordings": [{
                        "id": "rec-1",
                        "score": 100,
                        "artist-credit": [{"artist": {"id": "art-1"}}],
                        "genres": [{"name": "stoner rock", "count": 12}]
                    }]
                })
                .to_string(),
            )
        } else {
            (404, "{}".into())
        }
    });
    let mb = MusicBrainz::with_base(&mb_url);
    let MbLookup::Found(rec) = mb.find_recording("Band", "Song") else {
        panic!("expected MB recording");
    };
    assert_eq!(rec.recording_mbid, "rec-1");
    assert_eq!(rec.artist_mbid.as_deref(), Some("art-1"));
    assert_eq!(rec.genres, ["stoner rock"]);

    let dc_url = mock_http(|_| {
        (
            200,
            json!({
                "results": [
                    {"style": ["Synth-pop", "EBM"], "genre": ["Electronic"]},
                    {"style": ["EBM"], "genre": ["Electronic"]}
                ]
            })
            .to_string(),
        )
    });
    let dc = Discogs::with_base(&dc_url, "tok");
    assert_eq!(
        dc.track_styles("Band", "Song"),
        DiscogsLookup::Styles(vec!["EBM".into(), "Synth-pop".into(), "Electronic".into()])
    );
}

#[test]
#[ignore = "downloads 18 MB Essentia model + onnxruntime.dll to verify end-to-end ort inference"]
fn live_verify_discogs_effnet_onnx_loads_and_runs_in_ort() {
    use std::sync::atomic::AtomicBool;
    use string_extras::audio_brain::model::download;
    let dir = tempfile::tempdir().unwrap();
    let cancel = AtomicBool::new(false);
    download(dir.path(), &cancel, |_| {}).expect("download effnet model");
    load_and_run_effnet(dir.path());
}

/// The same with the three pinned files from a server of your own, e.g. `python -m http.server` in a folder holding
/// them, so the check costs no download: set `STRING_AUDIO_MODELS_URL` to its address (no trailing slash).
#[test]
#[ignore = "needs STRING_AUDIO_MODELS_URL: a local server holding the model, its JSON and the runtime zip"]
fn pinned_models_from_a_local_server_load_and_run() {
    use std::sync::atomic::AtomicBool;
    use string_extras::audio_brain::model::download_from;
    let base = std::env::var("STRING_AUDIO_MODELS_URL").expect("STRING_AUDIO_MODELS_URL");
    let dir = tempfile::tempdir().unwrap();
    let cancel = AtomicBool::new(false);
    let mut seen = 0u64;
    download_from(
        dir.path(),
        &format!("{base}/discogs-effnet-bsdynamic-1.onnx"),
        &format!("{base}/discogs-effnet-bsdynamic-1.json"),
        &format!("{base}/onnxruntime-win-x64-1.22.0.zip"),
        &cancel,
        &mut |p| seen = seen.max(p.bytes_done),
    )
    .expect("download the pinned files");
    assert!(seen > 0, "progress was told");
    let models = dir.path().join("models");
    let mut left: Vec<_> = std::fs::read_dir(&models)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    left.sort();
    assert_eq!(
        left,
        [
            "discogs-effnet-bsdynamic-1.json",
            "discogs-effnet-bsdynamic-1.onnx",
            "onnxruntime.dll"
        ],
        "no zip or .part left behind"
    );
    load_and_run_effnet(dir.path());
}

fn load_and_run_effnet(data: &std::path::Path) {
    use string_extras::audio_brain::model::AudioBrainModel;
    let dir = tempfile::tempdir().unwrap();
    let mut model = AudioBrainModel::load(data).expect("load effnet onnx in ort");
    // Write a tiny valid 4-second WAV file (440 Hz tone) to verify end-to-end decode + mel + inference.
    let wav_path = dir.path().join("tone.wav");
    let sr: u32 = 16_000;
    let samples = sr * 4;
    let mut wav = Vec::with_capacity(44 + (samples as usize) * 2);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + samples * 2).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
    wav.extend_from_slice(&1u16.to_le_bytes()); // mono
    wav.extend_from_slice(&sr.to_le_bytes());
    wav.extend_from_slice(&(sr * 2).to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&(samples * 2).to_le_bytes());
    for i in 0..samples {
        let s =
            ((2.0 * std::f32::consts::PI * 440.0 * i as f32 / sr as f32).sin() * 12000.0) as i16;
        wav.extend_from_slice(&s.to_le_bytes());
    }
    std::fs::write(&wav_path, wav).unwrap();
    let prof = model
        .analyze_file(&wav_path, 0, 0, || false)
        .expect("analyze wav with Discogs-EffNet");
    assert_eq!(prof.embedding.len(), 1280, "expected 1280-dim embedding");
    assert!(
        prof.embedding.iter().any(|&v| v != 0),
        "embedding should be non-zero"
    );
}
