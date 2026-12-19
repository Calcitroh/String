//! String's logo as a small record in the sidebar's logo box. It turns with the Now Playing record while music plays
//! and coasts to a stop on pause (the record's angle, `Viz::spin`), so it only moves when the music does.
use crate::viz::FrameMesh;
use egui::epaint::Vertex;
use egui::{
    Color32, Context, Painter, Pos2, Shape, TextureHandle, TextureId, TextureOptions, Vec2,
    emath::Rot2, pos2,
};
use std::{cell::RefCell, f32::consts::TAU, sync::LazyLock};

const SEGMENTS: usize = 48;

/// The fan's directions, worked out once rather than every frame.
static UNIT: LazyLock<[Vec2; SEGMENTS]> =
    LazyLock::new(|| std::array::from_fn(|i| Vec2::angled(TAU * i as f32 / SEGMENTS as f32)));

static INDICES: LazyLock<Vec<u32>> = LazyLock::new(|| {
    (0..SEGMENTS as u32)
        .flat_map(|i| [0, 1 + i, 1 + (i + 1) % SEGMENTS as u32])
        .collect()
});

/// The player owns the logo for its own window. Keeping the handle here
/// avoids a texture manager retain/release on every turn of the record.
#[derive(Default)]
pub struct Logo {
    texture: RefCell<Option<(u32, TextureHandle)>>,
    mesh: FrameMesh,
}

/// String's logo as a picture file, for whatever else draws it (a listener's record has it as its label).
pub const PNG: &[u8] = include_bytes!("../../assets/String.png");

impl Logo {
    /// Resize only on a change of scale, at one texel per pixel to prevent shimmer.
    fn texture(&self, ctx: &Context, px: u32) -> Option<TextureId> {
        let mut cache = self.texture.borrow_mut();
        if let Some((size, t)) = cache.as_ref()
            && *size == px
        {
            return Some(t.id());
        }
        let logo = image::load_from_memory(PNG).ok()?.into_rgba8();
        let im = image::imageops::resize(&logo, px, px, image::imageops::FilterType::Lanczos3);
        let t = ctx.load_texture(
            "sidebar logo",
            egui::ColorImage::from_rgba_unmultiplied([px as usize; 2], im.as_raw()),
            TextureOptions::LINEAR,
        );
        let id = t.id();
        *cache = Some((px, t));
        Some(id)
    }

    /// The disc at `c` with radius `r`: the logo cut round and turned `spin` degrees, with a hairline rim like the
    /// record's (which also hides the fan's unsmoothed edge).
    pub fn paint(&self, p: &Painter, c: Pos2, r: f32, spin: f32, rim: Color32) {
        let ctx = p.ctx();
        let px = ((2. * r * ctx.pixels_per_point()).ceil() as u32).clamp(8, 512);
        match self.texture(ctx, px) {
            Some(texture) => {
                // the same mapping as the Now Playing record, so both turn the same way
                let rot = Rot2::from_angle(-spin.to_radians());
                let mid = pos2(0.5, 0.5);
                let mesh =
                    self.mesh
                        .prepare(texture, 1 + SEGMENTS, &INDICES, p.opacity() == 1., |mesh| {
                            mesh.vertices.push(Vertex {
                                pos: c,
                                uv: mid,
                                color: Color32::WHITE,
                            });
                            for &v in UNIT.iter() {
                                mesh.vertices.push(Vertex {
                                    pos: c + v * r,
                                    uv: mid + rot * v * 0.5,
                                    color: Color32::WHITE,
                                });
                            }
                        });
                p.add(Shape::Mesh(mesh));
            }
            None => {
                p.circle_filled(c, r, Color32::from_rgb(13, 13, 15));
            }
        }
        p.circle_stroke(c, r, (1., rim));
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_logo_decodes_and_shrinks_to_any_disc_size() {
        let ctx = egui::Context::default();
        let logo = super::Logo::default();
        for px in [8, 28, 42, 56, 512] {
            let t = logo.texture(&ctx, px).expect("the built-in logo decodes");
            assert_eq!(
                logo.texture.borrow().as_ref().unwrap().1.size(),
                [px as usize; 2]
            );
            assert_eq!(logo.texture(&ctx, px), Some(t));
        }
        let other = super::Logo::default();
        assert_ne!(logo.texture(&ctx, 42), other.texture(&ctx, 42));
    }
}
