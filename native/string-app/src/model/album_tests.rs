use super::*;
use serde_json::json;

fn song(path: &str, title: &str, artist: &str, album: &str, album_artist: &str) -> Track {
    let mut t = Track {
        path: path.into(),
        ..Default::default()
    };
    t.tags.title = title.into();
    t.tags.artist = artist.into();
    t.tags.album = album.into();
    t.tags.album_artist = album_artist.into();
    t
}

fn model(tracks: &[Track]) -> Models {
    let mut lib = Library::default();
    lib.tracks = tracks.to_vec();
    Models::build(&lib, &State::default())
}

#[test]
fn shared_album_credits_preserve_ties_various_artists_and_custom_tags() {
    let mut lib = Library::default();
    lib.tracks = vec![
        song("a", "A", "Zoë", "First", ""),
        song("b", "B", "Bee", "First", ""),
        song("c", "C", "Sea", "First", ""),
        song("d", "D", "Bee", "First", ""),
        song("e", "E", "Duo", "First", "Trio"),
        song("f", "F", "", "First", ""),
    ];
    let state = State::default();
    let m = Models::build(&lib, &state);
    let credit =
        |rows: &[u32]| AlbumInfo::from_group(rows, &m.by_id, &lib, &state, &mut Names::default());
    let tie = credit(&[0, 1]);
    assert_eq!(tie.artist.as_ref(), "Zoë");
    assert!(Arc::ptr_eq(&tie.artist, &m.by_id.at(0).artist));
    assert!(Arc::ptr_eq(&tie.artist_key, &m.by_id.at(0).artist_key));
    let various = credit(&[0, 1, 2, 3]);
    assert_eq!(various.artist.as_ref(), "Various artists");
    assert_eq!(various.artist_key.as_ref(), "bee");
    let tagged = credit(&[4]);
    assert_eq!(tagged.artist.as_ref(), "Trio");
    assert_eq!(tagged.artist_key.as_ref(), "trio");
    let unknown = credit(&[5]);
    assert_eq!(unknown.artist.as_ref(), "Unknown artist");
    assert!(unknown.artist_key.is_empty());
}

/// Each album with this name, as its songs' titles.
fn albums(m: &Models, name: &str) -> Vec<Vec<String>> {
    let mut found: Vec<Vec<String>> = m
        .catalog
        .albums
        .iter()
        .filter(|g| norm(&g.name) == norm(name))
        .map(|g| {
            let mut titles: Vec<String> = g
                .ids
                .iter()
                .map(|id| m.by_id[id].title.to_string())
                .collect();
            titles.sort();
            titles
        })
        .collect();
    found.sort();
    found
}

/// A folder holding songs of many albums, none with an album artist.
const FLAT: &str = r"C:\Music\Flat";

fn flat(title: &str, artist: &str, album: &str) -> Track {
    song(
        &format!(r"{FLAT}\{artist} - {title}.opus"),
        title,
        artist,
        album,
        "",
    )
}

/// A song with an album artist, in a folder of its own kind.
fn tagged(file: &str, title: &str, artist: &str, album: &str, album_artist: &str) -> Track {
    song(
        &format!(r"C:\Music\Tagged\{file}.m4a"),
        title,
        artist,
        album,
        album_artist,
    )
}

#[test]
fn a_tag_with_the_key_separator_keeps_its_full_album_name() {
    let tracks = [
        song("a/1", "West", "Alpha", "North\u{1}Wind", "Alpha"),
        song("a/2", "East", "Alpha", "North\u{1}Wind", "Alpha"),
        song("b/1", "West", "Alpha", "North", ""),
        song("c/1", "West", "Alpha", "NÓRTH\u{1}wind", ""),
    ];
    let m = model(&tracks);
    let key = |index: usize| &m.by_id[&tracks[index].id()].album_key;
    assert_eq!(key(0), key(1));
    assert_eq!(key(0), key(3));
    assert_ne!(key(0), key(2));
    assert_eq!(m.catalog.albums.len(), 2);
}

#[test]
fn a_single_by_another_artist_is_not_put_in_an_album_of_its_name() {
    let tracks = [
        flat("Quilt", "Mara", "Lantern"),
        flat("Lantern", "Oren", "Lantern"),
        flat("Rust", "Tide", "Harbor"),
        flat("Harbor", "Vela", "Harbor"),
        flat("Ember - From \"Night Road\"", "Corin", "Ember"),
        flat("EMBER - second light", "Ash", "EMBER"),
        flat("cold hands (haste)", "lumen", "cold hands"),
        flat("Cold Hands - Slowed", "nowhere", "Cold Hands"),
    ];
    let m = model(&tracks);
    assert_eq!(albums(&m, "Lantern"), [["Lantern"], ["Quilt"]]);
    assert_eq!(albums(&m, "Harbor"), [["Harbor"], ["Rust"]]);
    assert_eq!(
        albums(&m, "Ember"),
        [["EMBER - second light"], ["Ember - From \"Night Road\""]]
    );
    assert_eq!(albums(&m, "cold hands").len(), 2);
    // The album that stays keeps the key it always had, so saved shortcuts to it still open it.
    let quilt = &m.by_id[&tracks[0].id()];
    assert_eq!(&*quilt.album_key, format!("lantern\u{1}{}", norm(FLAT)));
    let single = &m.by_id[&tracks[1].id()];
    assert_ne!(single.album_key, quilt.album_key);
}

#[test]
fn a_single_still_opens_from_the_key_it_had_before() {
    let tracks = [
        flat("Lantern", "Oren", "Lantern"),
        flat("Rust", "Tide", "Harbor"),
        flat("Other", "Someone", "Elsewhere"),
    ];
    let m = model(&tracks);
    let single = &m.by_id[&tracks[0].id()].album_key;
    // 2.1.1 named it after its folder; nothing else in that folder is called "Lantern"
    let old = format!("lantern\u{1}{}", norm(FLAT));
    assert_ne!(single.as_ref(), &old);
    assert_eq!(m.catalog.resolve_album_key(&old), &**single);
}

#[test]
fn a_folder_key_another_album_still_has_stays_with_it() {
    let tracks = [
        flat("Quilt", "Mara", "Lantern"),
        flat("Lantern", "Oren", "Lantern"),
        flat("Rust", "Tide", "Harbor"),
    ];
    let m = model(&tracks);
    let old = format!("lantern\u{1}{}", norm(FLAT));
    assert_eq!(&*m.by_id[&tracks[0].id()].album_key, old);
    assert_eq!(m.catalog.resolve_album_key(&old), &old);
}

#[test]
fn an_untagged_copy_does_not_join_an_album_and_a_compilation() {
    let tracks = [
        tagged("1", "Hit", "North", "Greatest Hits", "North"),
        tagged("2", "Guest Spot", "North", "Greatest Hits", "Various Artists"),
        tagged("3", "Other Act", "South", "Greatest Hits", "Various Artists"),
        flat("Loose Copy", "North", "Greatest Hits"),
        flat("Other", "Someone", "Elsewhere"),
    ];
    let m = model(&tracks);
    assert_eq!(
        albums(&m, "Greatest Hits"),
        [vec!["Guest Spot", "Other Act"], vec!["Hit", "Loose Copy"]]
    );
}

#[test]
fn loose_copies_by_both_releases_artists_do_not_join_them() {
    let tracks = [
        tagged("1", "Hit", "North", "Greatest Hits", "North"),
        tagged("2", "Guest Spot", "North", "Greatest Hits", "Various Artists"),
        tagged("3", "Other Act", "South", "Greatest Hits", "Various Artists"),
        // two loose copies in one folder: one album there
        flat("Loose Copy", "North", "Greatest Hits"),
        flat("Loose South", "South", "Greatest Hits"),
        flat("Other", "Someone", "Elsewhere"),
    ];
    let m = model(&tracks);
    let found = albums(&m, "Greatest Hits");
    assert!(
        found.iter().all(|a| !(a.contains(&"Hit".to_owned()) && a.contains(&"Other Act".to_owned()))),
        "the solo album and the compilation stay apart: {found:?}"
    );
}

#[test]
fn album_artists_with_one_lead_are_still_two_releases() {
    let tracks = [
        tagged("1", "Solo", "North", "Night Score", "North"),
        tagged("2", "Together", "North", "Night Score", "North & West"),
        flat("Loose Copy", "North", "Night Score"),
        flat("Other", "Someone", "Elsewhere"),
    ];
    let m = model(&tracks);
    let found = albums(&m, "Night Score");
    assert!(
        found.iter().all(|a| !(a.contains(&"Solo".to_owned()) && a.contains(&"Together".to_owned()))),
        "{found:?}"
    );
}

#[test]
fn an_untagged_copy_between_two_labels_joins_neither() {
    let tracks = [
        tagged("1", "Song A", "North", "Night Score", "Label One"),
        tagged("2", "Song B", "North", "Night Score", "Label Two"),
        flat("Loose Copy", "North", "Night Score"),
        flat("Other", "Someone", "Elsewhere"),
    ];
    let m = model(&tracks);
    assert_eq!(
        albums(&m, "Night Score"),
        [["Loose Copy"], ["Song A"], ["Song B"]]
    );
}

#[test]
fn a_title_track_stays_with_its_album() {
    let tracks = [
        // A folder holding one album keeps every song in it together, as before.
        song(
            r"C:\Music\Velvet\1.opus",
            "VELVET",
            "Ena, Yui",
            "VELVET",
            "",
        ),
        song(
            r"C:\Music\Velvet\2.opus",
            "Drift Drift",
            "Ena, Kai",
            "VELVET",
            "",
        ),
        song(
            r"C:\Music\Velvet\3.opus",
            "Ode",
            "Guest Singer",
            "VELVET",
            "",
        ),
        // In a folder of many albums, the title track joins the songs by its own artist.
        flat("Bloom", "North", "Bloom"),
        flat("Seed", "North & West", "Bloom"),
        flat("Other", "Someone", "Elsewhere"),
    ];
    let m = model(&tracks);
    assert_eq!(albums(&m, "VELVET"), [["Drift Drift", "Ode", "VELVET"]]);
    assert_eq!(albums(&m, "Bloom"), [["Bloom", "Seed"]]);
}

#[test]
fn a_soundtrack_by_many_artists_in_one_folder_stays_one_album() {
    let tracks = [
        flat("Opening Night", "Ena", "Cinder Hall"),
        flat("Stay Away", "Yui", "Cinder Hall"),
        flat("Final Bow", "Kai", "Cinder Hall"),
        flat("Other", "Someone", "Elsewhere"),
    ];
    let m = model(&tracks);
    assert_eq!(
        albums(&m, "Cinder Hall"),
        [["Final Bow", "Opening Night", "Stay Away"]]
    );
}

#[test]
fn copies_of_one_album_in_several_folders_are_one_album() {
    let tracks = [
        tagged("1", "Brass", "North", "Iron Garden", "North"),
        tagged("2", "Tin Bell", "North", "Iron Garden", "North"),
        flat("Copper", "North", "Iron Garden"),
        flat("Rain Gauge", "North", "Iron Garden"),
        flat("Other", "Someone", "Elsewhere"),
        // The same album, no album artist, two disc folders.
        song(
            r"C:\Music\South\CD1\a.flac",
            "Glow",
            "South",
            "Milk Moon",
            "",
        ),
        song(
            r"C:\Music\South\CD2\b.flac",
            "Slot",
            "South",
            "Milk Moon",
            "",
        ),
        // An album artist that's a label: a song by one of its artists joins.
        tagged("3", "Paper Road", "Lyra", "Glass Tower OST", "Harbor Records"),
        flat("Velour", "Lyra", "Glass Tower OST"),
    ];
    let m = model(&tracks);
    assert_eq!(
        albums(&m, "Iron Garden"),
        [["Brass", "Copper", "Rain Gauge", "Tin Bell"]]
    );
    assert_eq!(albums(&m, "Milk Moon"), [["Glow", "Slot"]]);
    assert_eq!(albums(&m, "Glass Tower OST"), [["Paper Road", "Velour"]]);
    // A shortcut saved with the folder's old key opens the joined album.
    let old = json!({"kind":"album","key":format!("iron garden\u{1}{}", norm(FLAT))});
    assert_eq!(m.context_ids(&old).len(), 4);
    let joined = &m.by_id[&tracks[0].id()].album_key;
    assert_eq!(
        m.catalog.resolve_album_key(old["key"].as_str().unwrap()),
        joined.as_ref()
    );
    for t in &tracks[..4] {
        assert_eq!(&m.by_id[&t.id()].album_key, joined);
        assert_eq!(&m.by_id[&t.id()].cover.seed, joined);
    }
}

#[test]
fn albums_of_one_name_by_different_artists_stay_apart() {
    let tracks = [
        tagged("1", "Fallow", "Ena", "Fallow", "Ena"),
        flat("Lowland", "Mara", "Fallow"),
        tagged("2", "Ring Me", "Tide", "Ring Me", "Tide"),
        flat("Ring Me - Slowed", "lumen", "Ring Me"),
        song(
            r"C:\Music\A\x.mp3",
            "One",
            "North",
            "Greatest Hits",
            "North",
        ),
        song(
            r"C:\Music\B\y.mp3",
            "Two",
            "South",
            "Greatest Hits",
            "South",
        ),
    ];
    let m = model(&tracks);
    assert_eq!(albums(&m, "Fallow").len(), 2);
    assert_eq!(albums(&m, "Ring Me").len(), 2);
    assert_eq!(albums(&m, "Greatest Hits").len(), 2);
}

#[test]
fn artist_links_join_a_name_written_in_another_script() {
    let tracks = [
        tagged("1", "Tide Song", "Ena", "Moon Songs", "Ena"),
        tagged("2", "Low Tide", "Ena", "Moon Songs", "Ena"),
        flat("Night Song", "江奈", "Moon Songs"),
        flat("Other", "Someone", "Elsewhere"),
        // A credit the linked name leads.
        song(
            r"C:\Music\Duets\d.opus",
            "Two Voices",
            "江奈, Yui",
            "Moon Songs",
            "",
        ),
        // A label's album with the linked name as one of its artists.
        tagged("3", "Theme", "Ena", "Sea Score", "Various Artists"),
        song(r"C:\Music\Sea\x.opus", "Curtain", "江奈", "Sea Score", ""),
    ];
    let mut lib = Library::default();
    lib.tracks = tracks.to_vec();
    let state = State::default();
    assert_eq!(albums(&Models::build(&lib, &state), "Moon Songs").len(), 2);
    let links = ArtistLinks::new([
        ("江奈".to_owned(), "Ena".to_owned()),
        (String::new(), "Ena".to_owned()),
        ("Someone".to_owned(), String::new()),
    ]);
    let m = Models::build_linked(&lib, &state, &links);
    assert_eq!(
        albums(&m, "Moon Songs"),
        [["Low Tide", "Night Song", "Tide Song", "Two Voices"]]
    );
    assert_eq!(albums(&m, "Sea Score"), [["Curtain", "Theme"]]);
    assert_eq!(albums(&m, "Elsewhere"), [["Other"]]);
    // Only albums join: the songs keep their names.
    assert_eq!(m.by_id[&tracks[2].id()].artist.as_ref(), "江奈");
}
