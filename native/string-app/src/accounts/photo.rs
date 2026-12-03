//! A profile picture as String shows it: in colour, or (with covers tinted, Settings → Cover art) its brightness in
//! the tint, the same way album covers are drawn.
use crate::theme::Tint;
use egui::{Color32, ColorImage, Context, TextureFilter, TextureHandle, TextureId, TextureOptions};
use std::sync::{Arc, Mutex};

/// Mipmapped, so a 256 px picture stays smooth from a 44 pt mark to a 240 pt sleeve.
fn options() -> TextureOptions {
    TextureOptions {
        mipmap_mode: Some(TextureFilter::Linear),
        ..TextureOptions::LINEAR
    }
}

#[derive(Clone)]
pub struct Photo {
    colour: TextureHandle,
    pixels: Arc<ColorImage>,
}

/// The tinted copies made so far (by the colour picture and the tint), the last few kept.
static TINTED: Mutex<Vec<(TextureId, [u8; 3], TextureHandle)>> = Mutex::new(Vec::new());

impl Photo {
    pub fn load(ctx: &Context, name: &str, image: ColorImage) -> Self {
        Self {
            colour: ctx.load_texture(name, image.clone(), options()),
            pixels: Arc::new(image),
        }
    }

    /// The picture to draw: in colour, or tinted like the covers when `tint` is given.
    pub fn texture(&self, ctx: &Context, tint: Option<Tint>) -> TextureId {
        let Some(tint) = tint else {
            return self.colour.id();
        };
        let rgb = tint.rgb();
        let key = self.colour.id();
        let mut made = TINTED.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, _, t)) = made.iter().find(|(k, c, _)| *k == key && *c == rgb) {
            return t.id();
        }
        let t = ctx.load_texture(
            "Tinted profile picture",
            tinted(&self.pixels, rgb),
            options(),
        );
        let id = t.id();
        made.push((key, rgb, t));
        if made.len() > 8 {
            drop(made.remove(0));
        }
        id
    }
}

/// Each pixel's brightness in the tint (as `covers::process_image` does for album covers).
fn tinted(image: &ColorImage, [r, g, b]: [u8; 3]) -> ColorImage {
    let pixels = image
        .pixels
        .iter()
        .map(|p| {
            let v = ((0.213 * p.r() as f32 + 0.715 * p.g() as f32 + 0.072 * p.b() as f32) / 242.)
                .min(1.);
            Color32::from_rgb(
                (v * r as f32) as u8,
                (v * g as f32) as u8,
                (v * b as f32) as u8,
            )
        })
        .collect();
    ColorImage::new(image.size, pixels)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tinted_picture_keeps_brightness_and_loses_colour() {
        let image = ColorImage::new(
            [2, 1],
            vec![
                Color32::from_rgb(255, 0, 0),
                Color32::from_rgb(255, 255, 255),
            ],
        );
        let out = tinted(&image, Tint::Mono.rgb());
        let red = out.pixels[0];
        assert!(
            red.r() == red.g() || red.r().abs_diff(red.g()) < 8,
            "{red:?}"
        );
        assert!(out.pixels[1].r() > 200, "white stays bright");
    }
}
