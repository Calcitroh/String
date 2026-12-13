//! Genres and similarity metadata: a song's own genre tag when it is a real one, else curated
//! lookups (MusicBrainz, Discogs, cleaned Last.fm) and local Essentia Discogs-EffNet
//! audio analysis.
pub mod clean;
pub mod discogs;
pub mod lastfm;
pub mod listenbrainz;
pub mod musicbrainz;
pub mod store;
