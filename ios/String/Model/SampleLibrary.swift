import Foundation

/// A made-up library for the mockups: every artist, album and song here is invented. It carries the awkward cases the
/// screens must survive: two albums by one artist, a one-song single, a 70-character album title, a Japanese album,
/// an hour-long song, and an empty playlist.
enum SampleLibrary {
    static let library: Library = {
        var songs: [Song] = []
        var albums: [Album] = []
        for a in albums_ {
            let key = albumKey(a.name, a.artist)
            let ids = a.tracks.indices.map { "\(key)/\($0 + 1)" }
            for (i, t) in a.tracks.enumerated() {
                songs.append(
                    Song(
                        id: ids[i], title: t.title, artist: a.artist, album: a.name, albumKey: key,
                        artistKey: a.artist.lowercased(), duration: t.seconds, number: i + 1, disc: 1, year: a.year))
            }
            albums.append(Album(key: key, name: a.name, artist: a.artist, year: a.year, songs: ids))
        }
        var artists: [Artist] = []
        for song in songs {
            if let i = artists.firstIndex(where: { $0.key == song.artistKey }) {
                artists[i] = Artist(key: song.artistKey, name: song.artist, songs: artists[i].songs + [song.id])
            } else {
                artists.append(Artist(key: song.artistKey, name: song.artist, songs: [song.id]))
            }
        }
        let pick = { (positions: [Int]) in positions.map { songs[$0].id } }
        let liked = Array(
            pick([0, 2, 3, 9, 12, 17, 20, 25, 29, 33, 38, 41]).enumerated().map { i, id in
                Like(song: id, at: Date(timeIntervalSince1970: 1_764_000_000 + Double(i) * 259_200))
            }.reversed())
        let playlists = [
            Playlist(id: "p-night", name: "Night drive", songs: pick([2, 10, 17, 24, 30, 31, 36, 41, 44, 5])),
            Playlist(id: "p-rain", name: "Rain on the window", songs: pick([7, 13, 27, 34, 39, 42])),
            Playlist(id: "p-new", name: "New playlist", songs: []),
        ]
        var library = Library(
            songs: songs, albums: albums, artists: artists, liked: liked, playlists: playlists, tint: .mono,
            art: .tinted)
        // Now Playing's song loops its middle, as one set on the PC would.
        library.loops = [songs[2].id: SongLoop(a: 62, b: 118)]
        return library
    }()

    /// Track three of Glass Harbour, a minute and a quarter in.
    static let nowPlaying = NowPlaying(song: library.songs[2], position: 74, playing: true)

    /// The albums Home lists as played lately, newest first.
    static let recent: [String] = [
        albumKey("Glass Harbour", "Morrow Lane"),
        albumKey("夜明けの手紙", "Shiokaze Ensemble"),
        albumKey(longTitle, "Atlas Kite"),
        albumKey("Kiln", "The Quiet Engines"),
        albumKey("Paper Weather", "Fennick & the Low Hours"),
    ]

    /// String's album key: the album and its artist, lowercased, with U+0001 between them.
    private static func albumKey(_ name: String, _ artist: String) -> String {
        "\(name.lowercased())\u{1}\(artist.lowercased())"
    }

    private static let longTitle = "Songs for the Long Drive Home, After the Last Ferry Has Left the Docks"

    private struct Made: Sendable {
        let name, artist: String
        let year: Int
        let tracks: [(title: String, seconds: Double)]
    }

    private static let albums_: [Made] = [
        Made(
            name: "Glass Harbour", artist: "Morrow Lane", year: 2019,
            tracks: [
                ("Tidewater", 214), ("Lamps Along the Quay", 251), ("Glass Harbour", 287), ("Undertow", 198),
                ("Salt in the Engine", 305), ("Breakwater", 176), ("Gulls at Four", 233), ("North Light", 262),
                ("Last Ferry", 371),
            ]),
        Made(
            name: "Salt and Signal", artist: "Morrow Lane", year: 2022,
            tracks: [
                ("Signal Fires", 224), ("Copper Wire", 189), ("Harbourmaster", 247), ("Fog Bell", 301),
                ("Little Weather", 166), ("The Long Way Round", 412), ("Salt and Signal", 279),
            ]),
        Made(
            name: "Kiln", artist: "The Quiet Engines", year: 2016,
            tracks: [
                ("Firebrick", 241), ("Slow Glaze", 318), ("Ash Road", 205), ("Kiln", 356), ("Cooling", 192),
                ("Hands of Clay", 268), ("Ember Count", 233), ("Morning Shift", 274),
            ]),
        Made(
            name: "Lowlight Ferry", artist: "Cinder Bloom", year: 2024,
            tracks: [("Lowlight Ferry", 203)]),
        Made(
            name: longTitle, artist: "Atlas Kite", year: 2021,
            tracks: [
                ("Mile Marker", 238), ("Overpass Lights", 264), ("Rest Stop, 3 a.m.", 197), ("Headlights on Pines", 289),
                ("Radio Between Towns", 251), ("Slow Tide (Full Night)", 3723),
            ]),
        Made(
            name: "夜明けの手紙", artist: "Shiokaze Ensemble", year: 2020,
            tracks: [("海辺の駅", 246), ("白い雨", 219), ("遠回り", 281), ("灯台守", 263), ("夜明けの手紙", 334)]),
        Made(
            name: "Paper Weather", artist: "Fennick & the Low Hours", year: 2017,
            tracks: [
                ("Paper Weather", 221), ("Kitchen Radio", 187), ("Moth Season", 243), ("Two Coats", 208),
                ("Small Hours", 297),
            ]),
        Made(
            name: "Field Recordings", artist: "Fennick & the Low Hours", year: 2023,
            tracks: [("Rain on Tin", 154), ("Train, Far Off", 182), ("Birch Wind", 171), ("Night Pond", 209)]),
    ]
}
