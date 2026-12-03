use egui::{Context, TextureHandle, TextureOptions};
use serde::Deserialize;
use std::{fs::File, io::Read, path::Path};

pub const HANDLE: &str = "TesterKitty";

#[derive(Deserialize)]
pub struct Track {
    pub title: String,
    pub detail: String,
    pub minutes: u64,
}

pub struct Demo {
    pub tracks: Vec<Track>,
    pub picture: Option<TextureHandle>,
}

impl Demo {
    pub fn load(root: &Path, ctx: &Context) -> Option<Self> {
        let tracks: Vec<Track> =
            serde_json::from_slice(&bounded(root, "profile-demo.json", 8192)?).ok()?;
        if tracks.is_empty()
            || tracks.len() > 5
            || tracks.iter().any(|track| {
                !valid_text(&track.title)
                    || !valid_text(&track.detail)
                    || track.minutes > 9_999_999_999
            })
        {
            return None;
        }
        let picture = bounded(root, "profile-demo.jpg", 65_536)
            .and_then(|bytes| crate::accounts::decode_picture(&bytes))
            .map(|image| ctx.load_texture("Demo profile picture", image, TextureOptions::LINEAR));
        Some(Self { tracks, picture })
    }
}

fn bounded(root: &Path, name: &str, limit: usize) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(root.join(name))
        .ok()?
        .take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() <= limit).then_some(bytes)
}

fn valid_text(text: &str) -> bool {
    !text.trim().is_empty() && text.chars().count() <= 100 && !text.chars().any(char::is_control)
}

pub fn matches(query: &str) -> bool {
    "testerkitty".contains(&query.trim().trim_start_matches('@').to_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_demo_is_searchable_and_fixture_is_bounded() {
        assert!(matches(" @TesterK "));
        assert!(!matches("not a demo"));
        let folder = tempfile::tempdir().unwrap();
        let ctx = Context::default();
        let path = folder.path().join("profile-demo.json");
        assert!(Demo::load(folder.path(), &ctx).is_none());
        std::fs::write(
            &path,
            r#"[{"title":"Sample","detail":"Test Signal","minutes":7200}]"#,
        )
        .unwrap();
        let demo = Demo::load(folder.path(), &ctx).unwrap();
        assert_eq!(demo.tracks[0].minutes, 7200);
        std::fs::write(&path, vec![b' '; 8193]).unwrap();
        assert!(Demo::load(folder.path(), &ctx).is_none());
    }
}
