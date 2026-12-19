use super::*;
use serde_json::json;
use string_core::queue::{PlaybackOptions, Queue};

fn track(file: &str, artist: &str, album: &str, year: u32, added: i64) -> Track {
    let mut t = Track {
        path: format!(r"F:\{file}.mp3").into(),
        added: Some(added),
        ..Default::default()
    };
    t.tags.artist = artist.into();
    t.tags.album = album.into();
    t.tags.year = year;
    t
}

fn model(tracks: Vec<Track>, state: &State) -> Models {
    let mut lib = Library::default();
    lib.tracks = tracks;
    Models::build(&lib, state)
}

#[test]
fn liked_order_preserves_ties_hidden_songs_duplicates_and_legacy_values() {
    let mut state = State::default();
    let mut songs = vec![];
    let mut liked = serde_json::Map::new();
    let mut hidden = serde_json::Map::new();
    for i in 0..140 {
        let song = track(&format!("Track {i}"), "Band", "Set", 2025, (i * 7) % 23);
        if i % 5 == 0 {
            hidden.insert(song.id(), json!(true));
        }
        liked.insert(
            song.id(),
            match i % 9 {
                0 => json!(null),
                1 => json!(0),
                2 => json!(false),
                3 => json!(true),
                4 => json!("old"),
                5 => json!(2.5),
                _ => json!((i % 7) - 1),
            },
        );
        if i % 4 == 0 {
            songs.push(song.clone());
        }
        songs.push(song);
    }
    liked.insert("missing".into(), json!(9));
    state.fields.insert("liked".into(), liked.into());
    state.fields.insert("hidden".into(), hidden.into());
    let mut m = model(songs, &state);
    for key in ["title", "artist", "added", "duration", "album"] {
        for dir in [1, -1] {
            state
                .fields
                .insert("sort".into(), json!({"key":key,"dir":dir}));
            m.sort_songs(&state);
            m.refresh_likes(&state);
            let marks = &state.fields["liked"];
            let hidden = state.fields["hidden"]
                .as_object()
                .unwrap()
                .keys()
                .filter(|id| state.hidden(id))
                .filter_map(|id| m.by_id.get(id).map(|s| &s.id));
            let mut expected: Vec<_> = m
                .songs
                .iter()
                .chain(hidden)
                .filter(|id| {
                    marks
                        .get(id.as_str())
                        .is_some_and(|v| !v.is_null() && v != false && v.as_i64() != Some(0))
                })
                .cloned()
                .collect();
            expected.sort_by_key(|id| Reverse(marks[id.as_str()].as_i64().unwrap_or(0)));
            assert_eq!(&*m.liked, expected, "{key} {dir}");
        }
    }
    state.fields.insert("liked".into(), json!({}));
    m.refresh_likes(&state);
    assert!(m.liked.is_empty());
}

#[test]
fn like_playlist_and_fold_edits_only_rebuild_the_lists_they_change() {
    let mut lib = Library::default();
    let song = track("Song", "Band", "Record", 2025, 1);
    let id = song.id();
    lib.tracks.push(song);
    let mut state = State::default();
    state
        .fields
        .insert("playlistCats".into(), json!([{"id":"g","name":"Group"}]));
    state.fields.insert(
        "playlists".into(),
        json!([{"id":"p","name":"List","cat":"g","items":[id]}]),
    );
    let mut s = crate::playback::Session::new(state, Default::default(), lib);
    let before = s.models.playlist_revision;
    let contents = s.models.playlist_content_revision;
    let list = s.models.playlists[0].ids.clone();
    s.toggle_like(&[&id]);
    assert_eq!(s.models.playlist_revision, before);
    assert!(Arc::ptr_eq(&s.models.playlists[0].ids, &list));
    let liked = s.models.liked.clone();
    assert_eq!(liked[0], id);
    s.category_toggle("g");
    assert!(s.models.playlist_cats[0].closed);
    assert_ne!(s.models.playlist_revision, before);
    assert_eq!(s.models.playlist_content_revision, contents);
    assert!(Arc::ptr_eq(&s.models.playlists[0].ids, &list));
    s.playlist_rename("p", "New");
    assert_ne!(s.models.playlist_content_revision, contents);
    assert_eq!(s.models.playlists[0].name, "New");
    assert!(Arc::ptr_eq(&s.models.liked, &liked));
}

#[test]
fn playlists_search_and_sorted_rows_keep_one_path_and_distinct_occurrences() {
    let a = track("Long road", "Band", "Album", 2025, 1);
    let b = track("Another road", "Band", "Album", 2025, 2);
    let key = a.id();
    let mut state = State::default();
    state.fields.insert("liked".into(), json!({(&key):23}));
    state.fields.insert(
        "playlists".into(),
        json!([{"id":"p","name":"P","items":[
            {"id":key,"at":1},b.id(),"missing",{"id":key,"at":2}
        ]}]),
    );
    let mut m = model(vec![a, b], &state);
    let list = m.playlists[0].ids.clone();
    assert_eq!(
        titles(&m, &list),
        ["Long road", "Another road", "Long road"]
    );
    assert_eq!(list[0].as_ptr(), list[2].as_ptr());
    state
        .fields
        .insert("sort".into(), json!({"key":"added","dir":-1}));
    m.sort_songs(&state);
    for rows in [
        &m.songs,
        &list,
        &m.liked,
        &m.search("road"),
        &m.filtered(&m.songs, &["road"]),
    ] {
        assert!(!rows.is_empty());
        for id in rows.iter() {
            assert_eq!(id.as_ptr(), m.by_id[id].id.as_ptr());
        }
    }
    drop(m);
    assert_eq!(list[0], key);
}

#[test]
fn saved_names_are_shared_but_editor_values_are_distinct() {
    let mut t = track("Album\\One", "Orchestre de la Nuit", "α", 1997, 1);
    t.tags.title = "Ａ and B".into();
    t.tags.genre = "Jazz".into();
    let mut state = State::default();
    let id = t.id();
    let original = model(vec![t.clone()], &state);
    let song = &original.by_id[&id];
    assert!(Arc::ptr_eq(&song.title, &t.tags.title));
    assert!(Arc::ptr_eq(&song.artist, &t.tags.artist));
    assert!(Arc::ptr_eq(&song.album, &t.tags.album));
    assert!(Arc::ptr_eq(&song.genre, &t.tags.genre));
    state.fields.insert(
        "edits".into(),
        json!({(id.clone()):{"title":"A & B","artist":"Orchestre","album":"","genre":"JAZZ"}}),
    );
    let edited = model(vec![t.clone()], &state);
    let changed = &edited.by_id[&id];
    assert_eq!(&*changed.title, "A & B");
    assert_eq!(&*changed.genre, "JAZZ");
    assert_eq!(&*changed.artist, "Orchestre");
    assert!(Arc::ptr_eq(&changed.album, &t.tags.album));
    assert_eq!(&*song.title, "Ａ and B");
    assert_eq!(&*t.tags.genre, "Jazz");
}

#[test]
fn duplicate_metadata_shares_storage_but_keeps_its_display_text_and_original_path() {
    let mut a = track("My Album\\One", "The BAND", "The Record", 2025, 1);
    let mut b = track("My Album\\Two", "the band", "The Record", 2025, 2);
    a.art = json!({"p":1}).into();
    b.art = json!({"p":1}).into();
    a.cover = "My Album\\cover.png".into();
    b.cover = Arc::clone(&a.cover);
    let m = model(vec![a.clone(), b.clone()], &State::default());
    let (x, y) = (&m.by_id[&a.id()], &m.by_id[&b.id()]);
    assert_eq!(x.artist.as_ref(), "The BAND");
    assert_eq!(y.artist.as_ref(), "the band");
    assert_eq!(x.path, a.path);
    assert!(Arc::ptr_eq(&x.path, &a.path));
    assert!(Arc::ptr_eq(&y.path, &b.path));
    assert_eq!(x.id, a.id());
    assert_ne!(x.id.as_str(), x.path.as_ref());
    assert!(Arc::ptr_eq(&x.artist_key, &y.artist_key));
    assert!(Arc::ptr_eq(&x.album_key, &y.album_key));
    assert!(Arc::ptr_eq(&x.cover.seed, &y.album_key));
    assert!(Arc::ptr_eq(&x.cover.embedded, &x.path));
    assert!(x.cover.details.is_none());
    assert!(x.cover.has_image());
    assert!(Arc::ptr_eq(&x.cover.fallback, &a.cover));
    assert!(Arc::ptr_eq(&x.cover.fallback, &y.cover.fallback));
    assert!(!Arc::ptr_eq(&x.cover.embedded, &y.path));
    let (id, entry) = m.catalog.tracks.get_key_value(x.id.as_str()).unwrap();
    assert_eq!(id.as_ptr(), x.id.as_ptr());
    assert!(Arc::ptr_eq(&entry.artist_key, &x.artist_key));
}

fn titles<'a>(m: &'a Models, ids: &[impl AsRef<str>]) -> Vec<&'a str> {
    ids.iter().map(|id| m.by_id[id].title.as_ref()).collect()
}

fn continuation<'a>(m: &'a Models, ctx: Value, last: &str) -> &'a str {
    let mut q = Queue::default();
    assert!(q.play_ids(&[last.to_owned()], 0, ctx, &m.catalog));
    let plan = q.what_next(false, PlaybackOptions::default(), &m.catalog);
    assert!(plan.starts_list());
    &m.by_id[plan.id().unwrap()].title
}

#[test]
fn album_plays_filename_numbers_and_prefers_track_tags() {
    let mut tagged = track("01 - Fourth", "", "Record", 0, 0);
    tagged.tags.track = 4;
    let mut tracks = vec![tagged];
    for file in ["02 - Apple", "03 - Mango", "01 - Zebra"] {
        tracks.push(track(file, "", "Record", 0, 0));
    }
    let m = model(tracks, &State::default());
    assert_eq!(
        titles(&m, &m.catalog.albums[0].ids),
        ["Zebra", "Apple", "Mango", "Fourth"]
    );
    for (name, expected) in [
        (" 098)Song", 98),
        ("3 Song", 3),
        ("01_Song", 1),
        ("12\t-Name", 12),
        ("12\tName", 0),
        ("0001 - Name", 0),
        ("20th Century", 0),
    ] {
        assert_eq!(
            make(
                &track(name, "", "", 0, 0),
                &State::default(),
                0,
                &mut Names::default()
            )
            .number,
            expected,
            "{name}"
        );
    }
}

#[test]
fn id_only_filename_keeps_full_name() {
    assert_eq!(filename_title("[Ab12Cd34Ef5].mp3"), "[Ab12Cd34Ef5].mp3");
    assert_eq!(filename_title("[123456].mp3"), "[123456].mp3");
}

#[test]
fn root_album_shortcut_resolves() {
    let t = track("Song", "", "Record", 0, 0);
    let id = t.id();
    let m = model(vec![t], &State::default());
    let shortcut = json!({"kind":"album","key":"record\u{1}f:"});
    assert_eq!(m.by_id[&id].album_key.as_ref(), shortcut["key"]);
    assert_eq!(m.context_ids(&shortcut).as_ref(), [id]);
}

#[test]
fn earlier_root_shortcut_still_opens_and_continues() {
    let first = track("First", "A", "Middle", 1, 0);
    let mut m = model(
        vec![
            first.clone(),
            track("Next", "A", "Zulu", 2, 0),
            track("Other", "B", "Alpha", 1, 0),
        ],
        &State::default(),
    );
    let ctx = json!({"kind":"album","key":"middle\u{1}f:\\"});
    assert_eq!(m.context_ids(&ctx).as_ref(), [first.id()]);
    assert_eq!(continuation(&m, ctx.clone(), &first.id()), "Next");
    let mut exact = track("Credit", "B", "Middle", 0, 0);
    exact.tags.album_artist = r"F:\".into();
    m = model(vec![first, exact.clone()], &State::default());
    assert_eq!(m.context_ids(&ctx).as_ref(), [exact.id()]);
}

#[test]
fn album_continuation_uses_each_page_sort() {
    let tracks = [
        track("First", "A", "Alpha", 2001, 3),
        track("Second", "A", "Zulu", 2002, 1),
        track("Third", "B", "Middle", 2003, 2),
    ];
    let first = tracks[0].id();
    let mut state = State::default();
    let mut m = model(tracks.to_vec(), &state);
    for (mode, order, after_first) in [
        ("artist", ["Alpha", "Zulu", "Middle"], "Second"),
        ("name", ["Alpha", "Middle", "Zulu"], "Third"),
        ("year", ["Middle", "Zulu", "Alpha"], "Third"),
        ("recent", ["Alpha", "Middle", "Zulu"], "Third"),
    ] {
        state.fields.insert("albumSort".into(), json!(mode));
        m.sort_albums(&state);
        let ctx = json!({"kind":"album","key":m.by_id[&first].album_key.as_ref()});
        assert_eq!(continuation(&m, ctx, &first), after_first, "{mode}");
        assert_eq!(
            m.catalog
                .albums
                .iter()
                .map(|g| g.name.as_ref())
                .collect::<Vec<_>>(),
            order,
            "{mode}"
        );
    }
}

#[test]
fn artist_continuation_puts_unknown_last() {
    let tracks = [
        track("One", "Tango", "", 0, 0),
        track("Two", "", "", 0, 0),
        track("Three", "Zulu", "", 0, 0),
    ];
    let m = model(tracks.to_vec(), &State::default());
    assert_eq!(
        continuation(&m, json!({"kind":"artist","key":"tango"}), &tracks[0].id()),
        "Three"
    );
    assert_eq!(
        continuation(&m, json!({"kind":"artist","key":"zulu"}), &tracks[2].id()),
        "Two"
    );
}

#[test]
fn album_sort_uses_first_credited_artist_and_library_order_for_recent_ties() {
    let mut tracks = vec![
        track("Z", "Zed", "Mix", 2000, 1),
        track("A", "Ace", "Mix", 2000, 1),
        track("B", "Bee", "Solo", 2001, 1),
    ];
    tracks[2].tags.album_artist = "Middle".into();
    let mut state = State::default();
    let m = model(tracks.clone(), &state);
    assert_eq!(m.catalog.albums[0].name.as_ref(), "Solo");
    state.fields.insert("albumSort".into(), json!("recent"));
    assert_eq!(model(tracks, &state).catalog.albums[0].name.as_ref(), "Mix");
}

#[test]
fn artist_tracks_compare_track_before_title_and_ignore_disc() {
    let mut a = track("One", "Solo", "Record", 0, 0);
    a.tags.track = 1;
    a.tags.disc = 2;
    let mut b = track("Two", "Solo", "Record", 0, 0);
    b.tags.track = 2;
    b.tags.disc = 1;
    let m = model(vec![a, b], &State::default());
    assert_eq!(titles(&m, &m.catalog.artists[0].ids), ["One", "Two"]);
    assert_eq!(titles(&m, &m.catalog.albums[0].ids), ["Two", "One"]);
}

#[test]
fn songs_continuation_uses_page_ties_and_direction() {
    let mut a = track("Apple", "Solo", "Side", 0, 1);
    a.tags.disc = 2;
    a.tags.track = 1;
    let mut b = track("Banana", "Solo", "Side", 0, 2);
    b.tags.disc = 1;
    b.tags.track = 2;
    let c = track("Cherry", "Solo", "", 0, 3);
    let mut state = State::default();
    let mut m = model(vec![b, c.clone(), a], &state);
    for (key, dir, order) in [
        ("artist", 1, ["Cherry", "Apple", "Banana"]),
        ("album", 1, ["Banana", "Apple", "Cherry"]),
        ("title", -1, ["Cherry", "Banana", "Apple"]),
        ("added", 1, ["Cherry", "Banana", "Apple"]),
        ("duration", 1, ["Apple", "Banana", "Cherry"]),
    ] {
        state
            .fields
            .insert("sort".into(), json!({"key":key,"dir":dir}));
        m.sort_songs(&state);
        assert_eq!(titles(&m, &m.songs), order, "{key}");
        let expected = if order[0] == "Cherry" {
            order[1]
        } else {
            order[0]
        };
        assert_eq!(continuation(&m, json!({"kind":"songs"}), &c.id()), expected);
    }
}

#[test]
fn titles_and_search_use_numeric_base_collation() {
    let tracks = ["Take 10", "Écho", "echo", "Take 2", "1979", "99 Problems"]
        .map(|file| track(file, "", "", 0, 0));
    let m = model(tracks.to_vec(), &State::default());
    assert_eq!(
        titles(&m, &m.songs),
        ["99 Problems", "1979", "Écho", "echo", "Take 2", "Take 10"]
    );
    assert_eq!(titles(&m, &m.search("take")), ["Take 2", "Take 10"]);
}

#[test]
fn titles_follow_the_local_intl_alphabet() {
    let names = [
        "Zebra", "Ørb", "Osa", "Łane", "Lion", "Alfa", "Æther", "...And", "(Intro)",
    ];
    let script = "const a=JSON.parse(process.argv[1]);console.log(JSON.stringify(a.sort(new Intl.Collator(undefined,{numeric:true,sensitivity:'base'}).compare)))";
    let reference = std::process::Command::new("node")
        .args(["-e", script, &json!(names).to_string()])
        .output()
        .unwrap();
    assert!(reference.status.success());
    let expected: Vec<String> = serde_json::from_slice(&reference.stdout).unwrap();
    let m = model(
        names.map(|s| track(s, "", "", 0, 0)).to_vec(),
        &State::default(),
    );
    assert_eq!(titles(&m, &m.songs), expected);
}

#[test]
#[ignore = "release timing on generated song metadata"]
fn measure_twelve_thousand_songs() {
    use std::time::Instant;
    let mut state = State::default();
    let tracks = (0..12_000)
        .map(|i| {
            let n = i * 7919 % 12_000;
            let mut t = track(
                &format!("Táké {n}"),
                &format!("Artist {}", n % 80),
                &format!("Album {}", n % 600),
                2000 + n % 25,
                n as i64,
            );
            t.tags.duration = 60. + f64::from(n * 37 % 7200) / 10.;
            t
        })
        .collect();
    let start = Instant::now();
    let mut m = model(tracks, &state);
    println!("12,000-song model build: {:?}", start.elapsed());
    assert_eq!(m.songs.len(), 12_000);
    for key in ["artist", "album", "title", "duration", "added"] {
        state
            .fields
            .insert("sort".into(), json!({"key":key,"dir":1}));
        let start = Instant::now();
        m.sort_songs(&state);
        println!("12,000-song {key} sort: {:?}", start.elapsed());
    }
}

#[test]
fn title_index_is_shared_and_recent_ties_and_snapshots_survive_resorts() {
    let mut state = State::default();
    let mut m = model(
        (0..40)
            .rev()
            .map(|n| track(&format!("Song {n}"), "A", "B", 2000, 7))
            .collect(),
        &state,
    );
    assert!(Arc::ptr_eq(&m.songs, &m.title_order));
    let original = m.songs.clone();
    assert_eq!(m.recent_songs, original[..14]);
    for (key, dir) in [("title", -1), ("artist", 1), ("title", 1)] {
        state
            .fields
            .insert("sort".into(), json!({"key":key,"dir":dir}));
        m.sort_songs(&state);
        assert!(Arc::ptr_eq(&m.songs, &m.catalog.songs));
        if dir < 0 {
            assert!(m.songs.iter().eq(original.iter().rev()));
        }
        assert_eq!(m.recent_songs, original[..14]);
    }
    assert!(Arc::ptr_eq(&m.songs, &original));
}

#[test]
fn refresh_keeps_live_snapshots_and_updates_the_queue() {
    let mut lib = Library::default();
    lib.tracks = vec![
        track("One", "A", "B", 2026, 0),
        track("Two", "A", "B", 2026, 0),
    ];
    let mut s = crate::playback::Session::new(State::default(), Default::default(), lib);
    let old_ids = s.models.songs.clone();
    let old_cover = s.models.by_id[&old_ids[0]].cover.clone();
    let old_seed = old_cover.seed.clone();
    s.library.tracks[0].tags.album = "Other".into();
    s.library.tracks[1].tags.title = "A new title".into();
    s.rebuild();
    assert_eq!(titles(&s.models, &old_ids), ["One", "A new title"]);
    assert_eq!(s.models.songs[0], old_ids[1]);
    assert!(Arc::ptr_eq(&s.models.catalog.songs, &s.models.songs));
    assert_eq!(old_cover.seed, old_seed);
    assert_ne!(s.models.by_id[&old_ids[0]].cover.seed, old_seed);
    assert_eq!(s.models.catalog.albums.len(), 2);
}

#[test]
#[ignore = "isolated synthetic refresh and Windows memory counters"]
fn measure_library_refresh() {
    use std::time::Instant;
    use windows::Win32::System::{
        ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX2},
        Threading::GetCurrentProcess,
    };

    fn sample(label: &str, elapsed: f64) {
        let mut m = PROCESS_MEMORY_COUNTERS_EX2::default();
        m.cb = std::mem::size_of_val(&m) as u32;
        // SAFETY: the current process pseudo-handle is valid and cb covers the buffer.
        unsafe {
            GetProcessMemoryInfo(GetCurrentProcess(), std::ptr::addr_of_mut!(m).cast(), m.cb)
                .unwrap();
        }
        println!(
            "fw-refresh {label} {elapsed:.4} {} {} {} {}",
            m.PrivateWorkingSetSize, m.PrivateUsage, m.PeakWorkingSetSize, m.PeakPagefileUsage
        );
    }

    let mut lib = Library::default();
    lib.tracks = (0..12_000)
        .map(|i| {
            let n = i * 7919 % 12_000;
            let mut t = track(
                &format!(
                    r"Music\Generated Artist {}\Album {}\Táké {n}",
                    n % 80,
                    n % 600
                ),
                &format!("Generated Artist {}", n % 80),
                &format!("Album {}", n % 600),
                2000 + n % 25,
                n as i64,
            );
            t.tags.duration = 180.;
            t.art = json!({"p":1}).into();
            t
        })
        .collect();
    let start = Instant::now();
    let mut s = crate::playback::Session::new(State::default(), Default::default(), lib);
    sample("initial", start.elapsed().as_secs_f64() * 1000.);
    let snapshot = s.models.songs.clone();
    for n in 0..3 {
        s.library.tracks[n].tags.title = format!("Updated track {n}").into();
        let start = Instant::now();
        s.rebuild();
        sample("again", start.elapsed().as_secs_f64() * 1000.);
        assert_eq!(s.models.by_id.len(), 12_000);
        assert_eq!(s.models.songs.len(), snapshot.len());
        assert!(Arc::ptr_eq(&s.models.catalog.songs, &s.models.songs));
    }
    std::hint::black_box(snapshot);
}

#[test]
fn a_repeated_id_keeps_its_last_song_and_unnamed_songs_sort_last() {
    let state = |key: &str| {
        let mut state = State::default();
        state
            .fields
            .insert("sort".into(), json!({"key":key,"dir":1}));
        state
    };
    let mut tracks: Vec<_> = [
        ("One", "B", "Z"),
        ("Two", "", ""),
        ("Three", "a", "Y"),
        ("one", "C", "X"),
    ]
    .iter()
    .map(|(file, artist, album)| track(file, artist, album, 2000, 0))
    .collect();
    tracks[3].tags.title = "Last".into();
    let m = model(tracks, &state("artist"));
    assert_eq!(m.by_id.len(), 3);
    assert_eq!(titles(&m, &m.search("last")), ["Last", "Last"]);
    assert_eq!(titles(&m, &m.search("last  C")), ["Last", "Last"]);
    assert_eq!(m.by_id[r"f:\one.mp3"].title.as_ref(), "Last");
    assert_eq!(m.by_id.get(r"f:\one.mp3").unwrap().library_index, 3);
    assert!(m.by_id.get("missing").is_none() && !m.by_id.contains_key("missing"));
    assert_eq!(titles(&m, &m.songs), ["Three", "Last", "Last", "Two"]);

    for key in ["artist", "album"] {
        let tracks = ["Z", "", "y"]
            .iter()
            .enumerate()
            .map(|(i, name)| track(&i.to_string(), name, name, 2000, 0))
            .collect();
        let m = model(tracks, &state(key));
        assert_eq!(titles(&m, &m.songs), ["2", "0", "1"], "{key}");
    }
}

#[test]
fn search_ignores_hidden_rows_and_keeps_its_order_across_page_sorts() {
    let tracks = ["Take 10", "Take 2", "Take 3"].map(|name| track(name, "Singer", "", 0, 0));
    let mut state = State::default();
    state
        .fields
        .insert("hidden".into(), json!({(tracks[2].id()):true}));
    let mut m = model(tracks.to_vec(), &state);
    for key in ["artist", "added", "title"] {
        state
            .fields
            .insert("sort".into(), json!({"key":key,"dir":-1}));
        m.sort_songs(&state);
        assert_eq!(titles(&m, &m.search("singer TAKE")), ["Take 2", "Take 10"]);
    }
}

#[test]
fn unicode_search_keeps_the_original_whole_string_results() {
    fn check(original: &str) {
        let src: Vec<u16> = original.encode_utf16().collect();
        let estimate = unsafe { NormalizeString(NormalizationKD, &src, None) };
        let mut dst = vec![0; estimate.unsigned_abs() as usize];
        let written = unsafe { NormalizeString(NormalizationKD, &src, Some(&mut dst)) };
        let decomposed = if written > 0 {
            String::from_utf16_lossy(&dst[..written as usize])
        } else {
            original.to_owned()
        };
        let old = decomposed
            .replace(|c| ('\u{0300}'..='\u{036f}').contains(&c), "")
            .to_lowercase()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        assert_eq!(norm(original), old, "{original:?}");
    }
    for text in [
        "\u{0300}\u{036f}\tÉTÉ\u{00a0}A\u{2028}B  ",
        "ΟΣ  ΟΣΑ ΟΣ\u{301}Ά \u{1d6ba}",
        "İstanbul Ｍａｙ　   ØÜß \0a\u{b}b",
        "تهران \u{fdfa} mix 東京 — 한국 𝄞",
        "🎧\u{200d}🌙 \u{0300}\u{0301}K",
    ] {
        check(text);
        check(&text.repeat(111));
    }
    for n in [252, 253, 254, 255, 256, 257, 767, 768, 769] {
        check(&format!("{}é", "A".repeat(n)));
        check(&"\u{fdfa}".repeat(n));
    }
    // Cover every scalar, including compatibility characters that
    // decompose into a letter with context-dependent lowercasing.
    let mut batch = String::new();
    for ch in (0..=0x10ffff).filter_map(char::from_u32) {
        batch.push(ch);
        if batch.len() >= 233 {
            check(&batch);
            batch.clear();
        }
    }
    if !batch.is_empty() {
        check(&batch);
    }
}

#[test]
fn normalized_text_and_title_boundaries_keep_the_original_matching_rules() {
    let all_ascii: String = (0..=127).map(char::from).collect();
    for original in [
        &all_ascii[..],
        "  \t  \r\n",
        "S  T   RING",
        "\0AB\u{b}Cd\n  E",
    ] {
        assert_eq!(
            norm(original),
            original
                .to_lowercase()
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
        );
    }
    for title in [
        "",
        " \tABC  \u{b} DEF ",
        "e\u{301}lan",
        "ＡＢＣ",
        "東京",
        "ΟΣ",
        "İzmir",
        " \u{0301} ",
    ] {
        for credit in ["", "  A  feat.\tB ", "Δέλτα", "I\u{307}"] {
            let fields = [title, credit, "  Record", "", " jazz ", "Táké.mp3"];
            let (text, end) = search_text(fields);
            assert_eq!(&*text, norm(&fields.join(" ")));
            assert_eq!(&text[..end as usize], norm(title));
            let ascii = [title, credit, "Album", "  A ", " \t  ", "file.wav"];
            assert_eq!(&*search_text(ascii).0, norm(&ascii.join(" ")));
        }
    }
}

#[test]
fn hidden_gaps_and_case_only_repeats_keep_the_last_song_in_all_groups() {
    let mut tracks = vec![
        track("0", "Hidden", "Secret", 2000, 0),
        track("One", "Before", "Old", 2000, 1),
        track("Two", "Singer", "Current", 2000, 2),
        track("3", "Hidden", "Secret", 2000, 3),
        track("ONE", "Singer", "Current", 2002, 4),
        track("Three", "Singer", "Current", 2000, 5),
    ];
    for (i, t) in tracks.iter_mut().enumerate() {
        t.tags.title = ["X", "Y", "B", "Z", "A", "C"][i].into();
        t.tags.track = [0, 0, 1, 0, 2, 3][i];
        t.tags.duration = (i + 1) as f64;
    }
    let mut state = State::default();
    state.fields.insert(
        "hidden".into(),
        json!({(tracks[0].id()):true,(tracks[3].id()):true}),
    );
    let m = model(tracks, &state);
    assert_eq!(m.by_id.len(), 5);
    assert_eq!(titles(&m, &m.catalog.songs), ["A", "A", "B", "C"]);
    assert_eq!(m.duration, 19.);
    assert_eq!(m.catalog.artists.len(), 1);
    assert_eq!(m.catalog.albums.len(), 1);
    for group in [&m.catalog.artists[0], &m.catalog.albums[0]] {
        assert_eq!(titles(&m, &group.ids), ["B", "A", "A", "C"]);
    }
    let album = &m.catalog.albums[0];
    assert_eq!(album.name.as_ref(), "Current");
    assert_eq!(m.album_info[&album.key].duration, m.duration);
    assert_eq!(m.album_info[&album.key].year, 2002);
}

#[test]
fn fast_filter_and_ranking_preserve_repeated_hidden_and_sorted_rows() {
    let mut tracks = Vec::new();
    let mut state = State::default();
    for i in 0..136 {
        let mut t = track(
            &format!("List{}", i % 101),
            &format!("Artist {}", i % 7),
            &format!("Album {}", i % 6),
            1990 + i % 12,
            (i % 3).into(),
        );
        let names = [
            "A",
            "ab",
            "Táké A",
            "　",
            "日本 語",
            " A  B ",
            "A\u{301}",
            "ＡＢ",
            "ΣΣ",
            "artist 30",
            "ΣΣ A",
            "grüße",
            "Éé",
            "a artist",
        ];
        t.tags.title = names[i as usize % names.len()].into();
        t.tags.duration = f64::from(i % 13);
        tracks.push(t);
    }
    state
        .fields
        .insert("hidden".into(), json!({(tracks[2].id()):true}));
    let mut m = model(tracks, &state);
    for key in ["title", "artist", "album", "added", "duration"] {
        for dir in [-1, 1] {
            state
                .fields
                .insert("sort".into(), json!({"key":key, "dir":dir}));
            m.sort_songs(&state);
            for q in [
                "a",
                "A  B",
                "take",
                "語",
                "artist 3",
                "mp3",
                "absent",
                "σ",
                "ς",
                "ΣΣ",
                " a  artist ",
                "日本",
                "ße",
                "é",
                "ÉÉ",
                "AB",
                "ＡＢ",
                "a 3",
                "list",
                "3",
            ] {
                let q = norm(q);
                let terms = q.split_whitespace().collect::<Vec<_>>();
                let slow = m
                    .songs
                    .iter()
                    .filter(|id| m.by_id[*id].matches(&q))
                    .cloned()
                    .collect::<Ids>();
                assert_eq!(m.filtered(&m.songs, &terms), slow);
                let subset: Ids = m.songs.iter().rev().step_by(2).cloned().collect();
                assert_eq!(
                    m.filtered(&subset, &terms),
                    subset
                        .iter()
                        .filter(|id| m.by_id[*id].matches(&q))
                        .cloned()
                        .collect::<Ids>()
                );
                let mut ranked = slow.to_vec();
                ranked.sort_by_cached_key(|id| {
                    let s = &m.by_id[id];
                    let title = norm(&s.title);
                    let rank = if title == q {
                        0
                    } else if title.starts_with(&q) {
                        1
                    } else if title.contains(&q) {
                        2
                    } else if s.artist_key.contains(&q) {
                        3
                    } else {
                        4
                    };
                    (rank, s.title_rank, s.library_index)
                });
                assert_eq!(&*m.search(&q), ranked);
            }
        }
    }
}
