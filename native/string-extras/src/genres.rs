//! Genres for the genre shuffle: a song's own genre tag when it is a real one, else the tags Last.fm's listeners gave
//! the song or its artist, cleaned into a few plain genres.
pub mod clean;
pub mod lastfm;
pub mod store;
