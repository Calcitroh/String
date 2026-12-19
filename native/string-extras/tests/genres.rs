use string_extras::genres::clean::{MAX_PER_SONG, canonical, from_lastfm, from_tag};

fn tags(list: &[(&str, u32)]) -> Vec<(String, u32)> {
    list.iter().map(|(n, c)| (n.to_string(), *c)).collect()
}

#[test]
fn catch_all_tags_are_not_genres() {
    for tag in [
        "Music",
        "People & Blogs",
        "Gaming",
        "Entertainment",
        "Film & Animation",
        "Other",
        "unknown",
        "",
        "   ",
    ] {
        assert_eq!(from_tag(tag), Vec::<String>::new(), "{tag:?}");
    }
}

#[test]
fn keyword_piles_are_not_genres() {
    assert_eq!(
        from_tag("harbor, lights, lyrics, live, english"),
        Vec::<String>::new()
    );
    assert_eq!(
        from_tag("Lantern, Glass, Orbit, III, North, Tide, rpg"),
        Vec::<String>::new()
    );
}

#[test]
fn real_tags_split() {
    assert_eq!(from_tag("J-Rock; Anime"), ["j-rock", "anime"]);
    assert_eq!(from_tag("Rock"), ["rock"]);
    assert_eq!(
        from_tag("Electronic/Drum & Bass"),
        ["electronic", "drum and bass"]
    );
    assert_eq!(
        from_tag("Rock, Music"),
        ["rock"],
        "a catch-all among real ones goes"
    );
    assert_eq!(from_tag("Metal; metal"), ["metal"], "once each");
    assert_eq!(
        from_tag("Pop | Rock | Jazz | Funk"),
        ["pop", "rock", "jazz"],
        "four parts still count, at most three kept"
    );
}

#[test]
fn spellings_merge() {
    assert_eq!(canonical("Hip Hop"), "hip-hop");
    assert_eq!(canonical("hiphop"), "hip-hop");
    assert_eq!(canonical("VGM"), "video game music");
    assert_eq!(canonical("Video Game Soundtrack"), "video game music");
    assert_eq!(canonical("JRock"), "j-rock");
    assert_eq!(canonical("j pop"), "j-pop");
    assert_eq!(canonical("K-Pop"), "k-pop");
    assert_eq!(canonical("OST"), "soundtrack");
    assert_eq!(canonical("Original Soundtrack"), "soundtrack");
    assert_eq!(canonical("Drum n Bass"), "drum and bass");
    assert_eq!(canonical("dnb"), "drum and bass");
    assert_eq!(canonical("RnB"), "r&b");
    assert_eq!(canonical("Lo Fi"), "lo-fi");
    assert_eq!(canonical("Electronica"), "electronic");
    assert_eq!(canonical("  Symphonic__Metal "), "symphonic metal");
}

#[test]
fn lastfm_tags_cleaned() {
    let got = from_lastfm(
        &tags(&[
            ("seen live", 100),
            ("JPop", 90),
            ("2010s", 80),
            ("Lantern Choir", 70),
            ("anime", 60),
            ("soundtrack", 55),
            ("ost", 40),
            ("rock", 5),
        ]),
        "Lantern Choir",
    );
    assert_eq!(got, ["j-pop", "anime", "soundtrack"]);
    assert_eq!(MAX_PER_SONG, 3);
}

#[test]
fn lastfm_drops_years_decades_and_weak_tags() {
    let got = from_lastfm(
        &tags(&[
            ("90s", 100),
            ("1997", 90),
            ("'80s", 85),
            ("female vocalists", 80),
            ("favorites", 70),
            ("metal", 9),
            ("Power Metal", 10),
        ]),
        "Someone",
    );
    assert_eq!(got, ["power metal"]);
}

#[test]
fn lastfm_merged_spellings_keep_the_stronger_count() {
    let got = from_lastfm(
        &tags(&[("ost", 20), ("Soundtrack", 60), ("anime", 40)]),
        "X",
    );
    assert_eq!(got, ["soundtrack", "anime"]);
}

mod lastfm {
    use std::{
        io::{BufRead, BufReader, Write},
        net::TcpListener,
        thread,
    };
    use string_extras::genres::lastfm::{LastFm, Lookup};

    /// A Last.fm on loopback giving `answers` (status, body) in order; hands back each request's head.
    fn fake(answers: Vec<(u16, &'static str)>) -> (String, thread::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}/2.0/", listener.local_addr().unwrap());
        let worker = thread::spawn(move || {
            let mut seen = Vec::new();
            for (status, body) in answers {
                let (stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream);
                let mut head = String::new();
                while !head.ends_with("\r\n\r\n") {
                    if reader.read_line(&mut head).unwrap() == 0 {
                        break;
                    }
                }
                let answer = format!(
                    "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                reader.get_mut().write_all(answer.as_bytes()).unwrap();
                seen.push(head.to_ascii_lowercase());
            }
            seen
        });
        (base, worker)
    }

    const TWO: &str = r#"{"toptags":{"tag":[{"name":"anime","count":100,"url":"x"},{"name":"j-pop","count":60,"url":"y"}],"@attr":{"artist":"Lantern Choir","track":"Glass Orbit"}}}"#;

    #[test]
    fn track_tags_parse() {
        let (base, worker) = fake(vec![(200, TWO)]);
        let got = LastFm::with_base(&base, "k").track_tags("Lantern Choir", "Glass Orbit & Co");
        assert_eq!(
            got,
            Lookup::Tags(vec![("anime".into(), 100), ("j-pop".into(), 60)])
        );
        let head = &worker.join().unwrap()[0];
        let line = head.lines().next().unwrap();
        for part in [
            "get /2.0/?",
            "method=track.gettoptags",
            "artist=lantern+choir",
            "track=glass+orbit+%26+co",
            "autocorrect=1",
            "api_key=k",
            "format=json",
        ] {
            assert!(line.contains(part), "{part} in {line}");
        }
        assert!(head.contains("user-agent: string/"), "{head}");
    }

    #[test]
    fn single_tag_object_parses() {
        let (base, worker) = fake(vec![(
            200,
            r#"{"toptags":{"tag":{"name":"anime","count":"100"}}}"#,
        )]);
        assert_eq!(
            LastFm::with_base(&base, "k").track_tags("A", "B"),
            Lookup::Tags(vec![("anime".into(), 100)])
        );
        worker.join().unwrap();
    }

    #[test]
    fn not_found() {
        let (base, worker) = fake(vec![(200, r#"{"error":6,"message":"Track not found"}"#)]);
        assert_eq!(
            LastFm::with_base(&base, "k").track_tags("A", "B"),
            Lookup::NotFound
        );
        assert_eq!(worker.join().unwrap().len(), 1, "no brackets: asked once");
        let (base, worker) = fake(vec![(200, r#"{"toptags":{"tag":[]}}"#)]);
        assert_eq!(
            LastFm::with_base(&base, "k").track_tags("A", "B"),
            Lookup::NotFound
        );
        worker.join().unwrap();
    }

    #[test]
    fn bracket_retry() {
        let (base, worker) = fake(vec![
            (200, r#"{"error":6,"message":"Track not found"}"#),
            (200, TWO),
        ]);
        let got =
            LastFm::with_base(&base, "k").track_tags("A", "Song (Official Video) [full ver.]");
        assert!(matches!(got, Lookup::Tags(_)), "{got:?}");
        let seen = worker.join().unwrap();
        assert!(
            seen[1].lines().next().unwrap().contains("track=song&"),
            "{}",
            seen[1]
        );
    }

    #[test]
    fn incomplete_tags_are_retryable() {
        for body in [r#"{"toptags":null}"#, r#"{"toptags":{"tag":false}}"#] {
            let (base, worker) = fake(vec![(200, body)]);
            assert!(matches!(
                LastFm::with_base(&base, "k").track_tags("A", "B"),
                Lookup::Failed(_)
            ));
            worker.join().unwrap();
        }
    }

    #[test]
    fn bad_key() {
        let (base, worker) = fake(vec![(200, r#"{"error":10,"message":"Invalid API key"}"#)]);
        assert_eq!(
            LastFm::with_base(&base, "k").track_tags("A", "B"),
            Lookup::BadKey
        );
        worker.join().unwrap();
        let (base, worker) = fake(vec![(403, r#"{"error":26,"message":"Suspended API key"}"#)]);
        assert_eq!(
            LastFm::with_base(&base, "k").artist_tags("A"),
            Lookup::BadKey
        );
        worker.join().unwrap();
    }

    #[test]
    fn rate_limited_is_failed() {
        let (base, worker) = fake(vec![(
            200,
            r#"{"error":29,"message":"Rate limit exceeded"}"#,
        )]);
        assert!(matches!(
            LastFm::with_base(&base, "k").track_tags("A", "B"),
            Lookup::Failed(_)
        ));
        worker.join().unwrap();
        let (base, worker) = fake(vec![(503, "busy")]);
        assert!(matches!(
            LastFm::with_base(&base, "k").track_tags("A", "B"),
            Lookup::Failed(_)
        ));
        worker.join().unwrap();
    }

    #[test]
    fn artist_tags_ask_for_the_artist() {
        let (base, worker) = fake(vec![(200, TWO)]);
        assert!(matches!(
            LastFm::with_base(&base, "k").artist_tags("Lantern Choir"),
            Lookup::Tags(_)
        ));
        let line = worker.join().unwrap()[0]
            .lines()
            .next()
            .unwrap()
            .to_string();
        assert!(
            line.contains("method=artist.gettoptags") && line.contains("artist=lantern+choir"),
            "{line}"
        );
        assert!(!line.contains("track="), "{line}");
    }

    #[test]
    fn offline_is_failed() {
        assert!(matches!(
            LastFm::with_base("http://127.0.0.1:9/2.0/", "k").artist_tags("A"),
            Lookup::Failed(_)
        ));
    }

    #[test]
    fn the_real_address_by_default() {
        assert_eq!(
            LastFm::new("k").base(),
            "https://ws.audioscrobbler.com/2.0/"
        );
    }
}

mod store {
    use std::fs;
    use string_extras::genres::store::{Entry, GenreStore, due};

    const DAY: i64 = 24 * 60 * 60 * 1000;

    fn entry(genres: &[&str], at: i64) -> Entry {
        Entry {
            genres: genres.iter().map(|g| g.to_string()).collect(),
            at,
            none: genres.is_empty(),
        }
    }

    #[test]
    fn round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = GenreStore::load(dir.path());
        assert_eq!(s.revision(), 0);
        s.set_song("Lantern Choir", "Glass Orbit", entry(&["j-pop"], 1000));
        s.set_artist("Lantern Choir", entry(&["j-pop", "anime"], 2000));
        s.set_song("Nobody", "Nothing", entry(&[], 3000));
        assert_eq!(s.revision(), 3);
        s.save(dir.path()).unwrap();
        let s = GenreStore::load(dir.path());
        assert_eq!(
            s.song("Lantern Choir", "Glass Orbit"),
            Some(&entry(&["j-pop"], 1000))
        );
        assert_eq!(
            s.artist("Lantern Choir"),
            Some(&entry(&["j-pop", "anime"], 2000))
        );
        assert_eq!(s.song("Nobody", "Nothing"), Some(&entry(&[], 3000)));
        assert!(s.song("Nobody", "Nothing").unwrap().none);
        let json: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(dir.path().join("genres.json")).unwrap())
                .unwrap();
        assert_eq!(json["v"], 1);
        assert_eq!(json["songs"]["lantern choir\nglass orbit"]["g"][0], "j-pop");
    }

    #[test]
    fn compact_save_keeps_the_previous_alphabetic_format_and_escaped_names() {
        use string_extras::genres::store::CatalogIds;
        let dir = tempfile::tempdir().unwrap();
        let mut store = GenreStore::default();
        store.set_artist("Zoë", entry(&["Soul"], 44));
        store.set_artist("A", entry(&[], 32));
        store.set_song("Zoë", "Blue", entry(&["Nu Jazz", "R&B"], 17));
        store.set_catalog_ids(
            "Zoë",
            "Blue",
            CatalogIds {
                mb_recording: Some("rec".into()),
                mb_artist: Some("band".into()),
            },
        );
        store.save(dir.path()).unwrap();
        let path = dir.path().join("genres.json");
        let text = fs::read_to_string(&path).unwrap();
        assert_eq!(
            text,
            r#"{"artists":{"a":{"at":32,"g":[],"none":true},"zoë":{"at":44,"g":["Soul"],"none":false}},"ids":{"zoë\nblue":{"mb_artist":"band","mb_recording":"rec"}},"songs":{"zoë\nblue":{"at":17,"g":["Nu Jazz","R&B"],"none":false}},"v":1}"#
        );
        let reopened = GenreStore::load(dir.path());
        assert_eq!(reopened.revision(), 0);
        assert_eq!(
            reopened.catalog_ids("Zoë", "Blue"),
            store.catalog_ids("Zoë", "Blue")
        );
        reopened.save(dir.path()).unwrap();
        assert_eq!(fs::read_to_string(path).unwrap(), text);
    }

    #[test]
    fn mixed_legacy_fields_still_recover_valid_genres_and_ids() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("genres.json");
        fs::write(&path,r#"{"artists":{"name":[1,["not an object"],true],"b":{"unknown":"field","g":["One"]}},"songs":{"name\na":{"at":"?","g":["Trance",2,"Soul"],"none":0},"name\nb":null},"ids":{"name\na":{"mb_artist":5},"name\nb":{"mb_artist":"good"}},"revision":99}"#).unwrap();
        let store = GenreStore::load(dir.path());
        assert_eq!(store.revision(), 0);
        assert_eq!(store.artist("name"), Some(&Entry::default()));
        assert_eq!(store.artist("B"), Some(&entry(&["One"], 0)));
        assert_eq!(
            store.song("Name", "A"),
            Some(&entry(&["Trance", "Soul"], 0))
        );
        assert_eq!(store.song("Name", "B"), Some(&Entry::default()));
        assert!(store.catalog_ids("name", "a").is_none());
        assert_eq!(
            store.catalog_ids("name", "b").unwrap().mb_artist.as_deref(),
            Some("good")
        );
    }

    #[test]
    fn suggestions_and_saves_keep_consistent_versions_while_genres_arrive() {
        use string_extras::genres::store::CatalogIds;
        let mut live = GenreStore::default();
        live.set_artist("Band", entry(&["Pop"], 1));
        live.set_song("Band", "Single", entry(&["Dance"], 2));
        live.set_catalog_ids(
            "Band",
            "Single",
            CatalogIds {
                mb_artist: Some("artist".into()),
                ..Default::default()
            },
        );
        let old = live.clone();
        live.set_artist("Band", entry(&["Jazz"], 3));
        live.set_song("Band", "Single", entry(&["Soul"], 4));
        live.set_catalog_ids(
            "Band",
            "Single",
            CatalogIds {
                mb_artist: Some("next".into()),
                ..Default::default()
            },
        );
        let mid = live.clone();
        live.set_catalog_ids(
            "Band",
            "Single",
            CatalogIds {
                mb_recording: Some("first".into()),
                ..Default::default()
            },
        );
        live.set_song("Band", "Other", entry(&["Rock"], 5));
        assert!(
            old.catalog_ids("Band", "Single")
                .unwrap()
                .mb_artist.as_deref() == Some("artist")
        );
        assert!(
            mid.catalog_ids("Band", "Single")
                .unwrap()
                .mb_recording
                .is_none()
        );
        assert!(mid.song("Band", "Other").is_none());
        assert_eq!(old.artist("Band"), Some(&entry(&["Pop"], 1)));
        assert_eq!(old.song("Band", "Single"), Some(&entry(&["Dance"], 2)));
        let dir = tempfile::tempdir().unwrap();
        live.save(dir.path()).unwrap();
        let loaded = GenreStore::load(dir.path());
        assert_eq!(loaded.song("Band", "Single"), Some(&entry(&["Soul"], 4)));
        assert_eq!(loaded.song("Band", "Other"), Some(&entry(&["Rock"], 5)));
        assert_eq!(loaded.artist("Band"), Some(&entry(&["Jazz"], 3)));
        assert_eq!(
            loaded.catalog_ids("Band", "Single"),
            Some(&CatalogIds {
                mb_artist: Some("next".into()),
                mb_recording: Some("first".into())
            })
        );
    }

    #[test]
    fn keys_ignore_case_and_spaces() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = GenreStore::load(dir.path());
        s.set_song(" LANTERN CHOIR ", "Glass Orbit ", entry(&["j-pop"], 1));
        assert!(s.song("lantern choir", "glass orbit").is_some());
        s.set_artist("ÉMILIE ", entry(&["pop"], 1));
        assert!(s.artist("émilie").is_some());
    }

    #[test]
    fn due_after_30_days_for_none_only() {
        let now = 100 * DAY;
        assert!(due(None, now), "never asked");
        assert!(
            !due(Some(&entry(&["rock"], 0)), now),
            "found genres are kept for good"
        );
        assert!(!due(Some(&entry(&[], now - 29 * DAY)), now));
        assert!(due(Some(&entry(&[], now - 31 * DAY)), now));
    }

    #[test]
    fn broken_file_loads_empty() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("genres.json"), "{").unwrap();
        let mut s = GenreStore::load(dir.path());
        assert!(s.song("a", "b").is_none());
        s.set_song("a", "b", entry(&["rock"], 1));
        s.save(dir.path()).unwrap();
        assert!(GenreStore::load(dir.path()).song("a", "b").is_some());
    }
}

#[test]
fn own_words_keep_every_genre() {
    use string_extras::genres::clean::split_own;
    assert_eq!(split_own("Comedy; Live"), ["comedy", "live"]);
    assert_eq!(split_own("Music"), ["music"], "what a person typed is kept");
    assert_eq!(split_own(" ; "), Vec::<String>::new());
    assert_eq!(split_own("a, b, c, d, e"), ["a", "b", "c"]);
}
