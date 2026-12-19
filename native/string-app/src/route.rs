#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum Route {
    #[default]
    Home,
    Songs,
    Albums,
    Artists,
    Album(std::sync::Arc<str>),
    Artist(std::sync::Arc<str>),
    Playlist(String),
    Liked,
    Search,
    Stats,
    Isolator,
    Profile,
    People,
    PublicProfile(String),
    ProfileDemo,
    ProfilePreview,
    Settings,
    Dupes,
    /// One of the Albums page's shelves in full ("shelf/dust").
    Shelf(String),
}
fn encode(prefix: &str, s: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let plain = |b: u8| b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b);
    let extra = s.bytes().filter(|&b| !plain(b)).count() * 2;
    let mut path = String::with_capacity(prefix.len() + s.len() + extra);
    path.push_str(prefix);
    if extra == 0 {
        path.push_str(s);
    } else {
        for b in s.bytes() {
            if plain(b) {
                path.push(char::from(b));
            } else {
                path.push('%');
                path.push(char::from(HEX[(b >> 4) as usize]));
                path.push(char::from(HEX[(b & 15) as usize]));
            }
        }
    }
    path
}
fn decode(s: &str) -> Option<String> {
    let mut out = Vec::new();
    let mut bs = s.bytes();
    while let Some(b) = bs.next() {
        if b == b'%' {
            let n = |v: u8| char::from(v).to_digit(16).map(|d| d as u8);
            out.push(16 * n(bs.next()?)? + n(bs.next()?)?);
        } else {
            out.push(b);
        }
    }
    String::from_utf8(out).ok()
}
impl Route {
    pub fn parse(s: &str) -> Self {
        if let Some((kind, key)) = s.split_once('/')
            && let Some(key) = decode(key)
        {
            return match kind {
                "album" => Self::Album(key.into()),
                "artist" => Self::Artist(key.into()),
                "pl" => Self::Playlist(key),
                "shelf" => Self::Shelf(key),
                "person" if valid_handle(&key) => Self::PublicProfile(key),
                _ => Self::Home,
            };
        }
        match s {
            "songs" => Self::Songs,
            "albums" => Self::Albums,
            "artists" => Self::Artists,
            "liked" => Self::Liked,
            "search" => Self::Search,
            "stats" => Self::Stats,
            "isolator" => Self::Isolator,
            "profile" => Self::Profile,
            "people" => Self::People,
            "profile-demo" => Self::ProfileDemo,
            "profile-preview" => Self::ProfilePreview,
            "settings" => Self::Settings,
            "dupes" => Self::Dupes,
            _ => Self::Home,
        }
    }
    pub fn path(&self) -> String {
        match self {
            Self::Album(k) => encode("album/", k),
            Self::Artist(k) => encode("artist/", k),
            Self::Playlist(k) => encode("pl/", k),
            Self::Shelf(k) => encode("shelf/", k),
            Self::PublicProfile(handle) => encode("person/", handle),
            Self::ProfileDemo => "profile-demo".into(),
            Self::ProfilePreview => "profile-preview".into(),
            v => v.title().to_lowercase(),
        }
    }
    pub fn title(&self) -> &'static str {
        match self {
            Self::Home => "Home",
            Self::Songs => "Songs",
            Self::Albums | Self::Shelf(_) => "Albums",
            Self::Artists => "Artists",
            Self::Album(_) => "Album",
            Self::Artist(_) => "Artist",
            Self::Playlist(_) => "Playlist",
            Self::Liked => "Liked",
            Self::Search => "Search",
            Self::Stats => "Stats",
            Self::Isolator => "Isolator",
            Self::Profile | Self::PublicProfile(_) | Self::ProfileDemo | Self::ProfilePreview => {
                "Profile"
            }
            Self::People => "People",
            Self::Settings => "Settings",
            Self::Dupes => "Dupes",
        }
    }
}

pub fn valid_handle(handle: &str) -> bool {
    (3..=24).contains(&handle.len())
        && handle
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphabetic)
        && handle
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}
#[derive(Default)]
pub struct History {
    pub current: Route,
    back: Vec<Route>,
    forward: Vec<Route>,
}
impl History {
    pub fn go(&mut self, next: Route) {
        if next != self.current {
            self.back.push(std::mem::replace(&mut self.current, next));
            self.forward.clear()
        }
    }
    pub fn back(&mut self) {
        if let Some(r) = self.back.pop() {
            self.forward.push(std::mem::replace(&mut self.current, r));
        }
    }
    pub fn forward(&mut self) {
        if let Some(r) = self.forward.pop() {
            self.back.push(std::mem::replace(&mut self.current, r));
        }
    }
    pub fn has_back(&self) -> bool {
        !self.back.is_empty()
    }
    pub fn has_forward(&self) -> bool {
        !self.forward.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::Route;

    #[test]
    fn saved_paths_keep_the_exact_utf8_escaping_and_separators() {
        let mut key: String = (0..=127u8).map(char::from).collect();
        key.push_str("Été/Å\u{301} ΣΣ % 弦 🎶");
        let old: String = key
            .bytes()
            .map(|b| {
                if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
                    char::from(b).to_string()
                } else {
                    format!("%{b:02X}")
                }
            })
            .collect();
        for (route, kind) in [
            (Route::Artist(key.clone().into()), "artist"),
            (Route::Album(key.clone().into()), "album"),
            (Route::Shelf(key.clone()), "shelf"),
            (Route::Playlist(key.clone()), "pl"),
        ] {
            assert_eq!(route.path(), format!("{kind}/{old}"));
            assert_eq!(Route::parse(&route.path()), route);
        }
        assert_eq!(
            Route::Playlist("X-8.!_~*'()".into()).path(),
            "pl/X-8.!_~*'()"
        );
    }

    #[test]
    fn profile_round_trips_through_saved_navigation() {
        assert_eq!(Route::parse(&Route::Profile.path()), Route::Profile);
    }

    #[test]
    fn people_routes_round_trip() {
        for route in [
            Route::People,
            Route::PublicProfile("Quiet_Listener".into()),
            Route::ProfileDemo,
            Route::ProfilePreview,
        ] {
            assert_eq!(Route::parse(&route.path()), route);
        }
    }

    #[test]
    fn a_shelf_route_survives_its_path() {
        let shelf = Route::Shelf("dust".into());
        assert_eq!(shelf.path(), "shelf/dust");
        assert_eq!(Route::parse("shelf/dust"), shelf);
        assert_eq!(shelf.title(), "Albums");
    }
}
