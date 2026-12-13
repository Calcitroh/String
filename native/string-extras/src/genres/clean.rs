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

/// Tags listeners give that say nothing about the genre/style of the music.
const NOT_GENRES: &[&str] = &[
    "seen live",
    "favorites",
    "favourites",
    "favorite",
    "favourite",
    "favorite songs",
    "favourite songs",
    "my favorites",
    "my favourites",
    "love",
    "loved",
    "awesome",
    "beautiful",
    "cool",
    "amazing",
    "great",
    "good",
    "best",
    "epic",
    "catchy",
    "underrated",
    "classic",
    "classics",
    "my music",
    "spotify",
    "albums i own",
    "check out",
    "under 2000 listeners",
    "all",
    "female vocalists",
    "male vocalists",
    "female vocalist",
    "male vocalist",
    "vocal",
    "vocals",
    "singer",
    "british",
    "american",
    "english",
    "german",
    "japanese",
    "swedish",
    "french",
    "canadian",
    "australian",
    "korean",
    "finnish",
    "norwegian",
    "italian",
    "spanish",
    "russian",
    "uk",
    "usa",
    "sad",
    "happy",
    "chill",
    "calm",
    "angry",
    "dark",
    "melancholic",
    "melancholy",
    "relaxed",
    "relaxing",
    "upbeat",
    "party",
    "workout",
    "driving",
    "study",
    "sleep",
    "night",
    "summer",
    "winter",
    "guitar",
    "piano",
    "drums",
    "bass",
    "violin",
    "cover",
    "covers",
    "live",
    "remix",
    "single",
    "album",
    "track",
    "song",
    "songs",
    "favorite artists",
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
        "rb" | "rnb" | "randb" | "rhythmandblues" => "r&b",
        "lofi" => "lo-fi",
        "electronica" => "electronic",
        "altrock" | "alternativerock" => "alternative rock",
        "altmetal" | "alternativemetal" => "alternative metal",
        "synthpop" => "synth-pop",
        "postpunk" => "post-punk",
        "postrock" => "post-rock",
        "posthardcore" => "post-hardcore",
        "postmetal" => "post-metal",
        "numetal" => "nu metal",
        "shoegazing" | "shoegaze" => "shoegaze",
        "electropop" => "electropop",
        "darkwave" => "darkwave",
        "coldwave" => "coldwave",
        "newwave" => "new wave",
        "synthwave" => "synthwave",
        "retrowave" => "synthwave",
        "triphop" => "trip-hop",
        "dreampop" => "dream pop",
        "psychrock" | "psychedelicrock" => "psychedelic rock",
        "progrock" | "progressiverock" => "progressive rock",
        "progmetal" | "progressivemetal" => "progressive metal",
        "indierock" => "indie rock",
        "indiepop" => "indie pop",
        "hardrock" => "hard rock",
        "stonerrock" => "stoner rock",
        "desertrock" => "desert rock",
        "industrialrock" => "industrial rock",
        "industrialmetal" => "industrial metal",
        "ebm" | "electronicbodymusic" => "ebm",
        "futurepop" => "futurepop",
        "heavymetal" => "heavy metal",
        "blackmetal" => "black metal",
        "deathmetal" => "death metal",
        "powermetal" => "power metal",
        "doommetal" => "doom metal",
        "thrashmetal" => "thrash metal",
        "gothic" | "gothrock" | "gothicrock" => "gothic rock",
        "punkrock" => "punk rock",
        "poppunk" => "pop punk",
        "poprock" => "pop rock",
        "artrock" => "art rock",
        "artpop" => "art pop",
        "folkrock" => "folk rock",
        "bluesrock" => "blues rock",
        "garage" | "garagerock" => "garage rock",
        "deephouse" => "deep house",
        "techhouse" => "tech house",
        "acidhouse" => "acid house",
        "idm" | "intelligentdancemusic" => "idm",
        "chiptune" | "8bit" => "chiptune",
        "citypop" => "city pop",
        "mathrock" => "math rock",
        "noiserock" => "noise rock",
        _ => return squashed,
    };
    merged.to_string()
}

/// Split an Essentia Discogs-400 label like `"Electronic---Synth-pop"` into `(style, broad)`.
pub fn from_discogs_label(label: &str) -> (String, String) {
    if let Some((broad, style)) = label.split_once("---") {
        (canonical(style), canonical(broad))
    } else {
        let c = canonical(label);
        (c.clone(), c)
    }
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

/// Clean curated genre/style names from MusicBrainz, Discogs, or Discogs-EffNet.
pub fn from_curated(genres: &[String], artist: &str) -> Vec<String> {
    let artist = canonical(artist);
    let mut out = Vec::new();
    for raw in genres {
        let genre = canonical(raw);
        if catch_all(&genre)
            || NOT_GENRES.contains(&genre.as_str())
            || year(&genre)
            || (!artist.is_empty() && genre == artist)
            || out.contains(&genre)
        {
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
