//! Tags into genres: one spelling per genre, catch-all words and keyword piles left out, at most three per song.

/// Genres kept per song.
pub const MAX_PER_SONG: usize = 3;
/// More parts than this in one tag is a pile of keywords, not genres.
const PILE: usize = 4;
/// Last.fm tags weaker than this (its counts run 0 to 100 per song) are left out.
const WEAK: u32 = 10;

/// Words some downloaders write where a genre goes.
const CATCH_ALL: &[&str] = &[
    "music",
    "gaming",
    "entertainment",
    "people & blogs",
    "film & animation",
    "comedy",
    "education",
    "howto & style",
    "news & politics",
    "science & technology",
    "sports",
    "travel & events",
    "autos & vehicles",
    "pets & animals",
    "nonprofits & activism",
    "other",
    "others",
    "unknown",
    "genre",
    "misc",
    "miscellaneous",
    "none",
    "default",
];

/// Tags listeners give that say nothing about the sound.
const NOT_GENRES: &[&str] = &[
    "seen live",
    "favorites",
    "favourites",
    "favorite",
    "favourite",
    "love",
    "loved",
    "awesome",
    "beautiful",
    "cool",
    "amazing",
    "my music",
    "spotify",
    "albums i own",
    "check out",
    "under 2000 listeners",
    "all",
    "female vocalists",
    "male vocalists",
];

/// Lower case, runs of spaces and underscores as one space, and one spelling for genres written several ways.
pub fn canonical(name: &str) -> String {
    let squashed = name
        .to_lowercase()
        .replace('_', " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let key: String = squashed.chars().filter(|c| c.is_alphanumeric()).collect();
    let merged = match key.as_str() {
        "hiphop" => "hip-hop",
        "drumandbass" | "drumnbass" | "drumbass" | "dnb" => "drum and bass",
        "vgm" | "videogamemusic" | "gamemusic" | "videogamesoundtrack" | "gamesoundtrack" => {
            "video game music"
        }
        "ost" | "soundtrack" | "originalsoundtrack" | "score" => "soundtrack",
        "jrock" => "j-rock",
        "jpop" => "j-pop",
        "kpop" => "k-pop",
        "rb" | "rnb" | "randb" => "r&b",
        "lofi" => "lo-fi",
        "electronica" => "electronic",
        _ => return squashed,
    };
    merged.to_string()
}

fn catch_all(genre: &str) -> bool {
    genre.is_empty() || CATCH_ALL.contains(&genre)
}

/// "90s", "'80s", "1997", "2010s".
fn year(genre: &str) -> bool {
    let g = genre.strip_prefix('\'').unwrap_or(genre);
    let g = g.strip_suffix('s').unwrap_or(g);
    (2..=4).contains(&g.len()) && g.chars().all(|c| c.is_ascii_digit())
}

/// Genres a person typed (Edit info): split and spelled the usual way, but every one kept, even a catch-all word.
pub fn split_own(tag: &str) -> Vec<String> {
    let mut out = Vec::new();
    for part in tag.split([';', '/', ',', '|']) {
        let genre = canonical(part);
        if genre.is_empty() || out.contains(&genre) {
            continue;
        }
        out.push(genre);
        if out.len() == MAX_PER_SONG {
            break;
        }
    }
    out
}

/// A song's own genre tag: "J-Rock; Anime" is two genres, "Music" none, a pile of keywords none.
pub fn from_tag(tag: &str) -> Vec<String> {
    let parts: Vec<&str> = tag
        .split([';', '/', ',', '|'])
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .collect();
    if parts.len() > PILE {
        return Vec::new();
    }
    let mut out = Vec::new();
    for part in parts {
        let genre = canonical(part);
        if catch_all(&genre) || out.contains(&genre) {
            continue;
        }
        out.push(genre);
        if out.len() == MAX_PER_SONG {
            break;
        }
    }
    out
}

/// Last.fm's tags for a song or artist (name, strength 0–100), strongest first after clean-up.
pub fn from_lastfm(tags: &[(String, u32)], artist: &str) -> Vec<String> {
    let artist = canonical(artist);
    let mut kept: Vec<(String, u32)> = Vec::new();
    for (name, count) in tags {
        if *count < WEAK {
            continue;
        }
        let genre = canonical(name);
        if catch_all(&genre)
            || NOT_GENRES.contains(&genre.as_str())
            || year(&genre)
            || genre == artist
        {
            continue;
        }
        match kept.iter_mut().find(|(g, _)| *g == genre) {
            Some(k) => k.1 = k.1.max(*count),
            None => kept.push((genre, *count)),
        }
    }
    kept.sort_by(|a, b| b.1.cmp(&a.1));
    kept.into_iter()
        .take(MAX_PER_SONG)
        .map(|(g, _)| g)
        .collect()
}
