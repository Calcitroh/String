//! Remember the rectangles egui built for visible artwork last pass.
//! Texture IDs are just numbers. No cover data or texture handles are held.
use egui::{Color32, Mesh, Painter, Rect, Shape, TextureId};
use std::{cell::RefCell, sync::Arc};

const LIMIT: usize = 128;

#[derive(Clone, Copy, PartialEq)]
struct Image {
    id: TextureId,
    rect: Rect,
    uv: Rect,
    tint: Color32,
}

#[derive(Default)]
struct Images {
    slots: Vec<(Image, Arc<Mesh>)>,
    used: usize,
    depth: usize,
}
thread_local! {
    static IMAGES: RefCell<Images> = RefCell::default();
}

#[must_use]
pub(crate) struct Pass;
pub(crate) fn begin() -> Pass {
    IMAGES.with_borrow_mut(|state| state.depth += 1);
    Pass
}
impl Drop for Pass {
    fn drop(&mut self) {
        IMAGES.with_borrow_mut(|state| {
            state.depth -= 1;
            if state.depth == 0 {
                state.slots.truncate(state.used);
                state.used = 0;
            }
        });
    }
}

impl Image {
    fn shape(self) -> Shape {
        let make = || Shape::image(self.id, self.rect, self.uv, self.tint);
        IMAGES.with_borrow_mut(|state| {
            if state.depth != 1 || state.used == LIMIT {
                return make();
            }
            let i = state.used;
            state.used += 1;
            if let Some((prev, mesh)) = state.slots.get(i)
                && *prev == self
            {
                return Shape::Mesh(mesh.clone());
            }
            let shape = make();
            if let Shape::Mesh(mesh) = &shape {
                let entry = (self, mesh.clone());
                if let Some(slot) = state.slots.get_mut(i) {
                    *slot = entry;
                } else {
                    state.slots.push(entry);
                }
            }
            shape
        })
    }
}

pub(crate) fn paint(p: &Painter, id: TextureId, rect: Rect, uv: Rect, tint: Color32) {
    // During a fade egui adjusts the vertex colors. Give it an exclusive
    // shape so it can do that in place.
    if p.opacity() < 1. {
        p.image(id, rect, uv, tint);
    } else {
        p.add(Image { id, rect, uv, tint }.shape());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{pos2, vec2};

    #[test]
    fn placements_match_egui_and_follow_every_image_input() {
        let first = Image {
            id: TextureId::Managed(43),
            rect: Rect::from_min_max(pos2(6.25, 8.), pos2(47.5, 50.)),
            uv: Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)),
            tint: Color32::WHITE,
        };
        let frame = |image: Image| {
            let _pass = begin();
            let Shape::Mesh(mesh) = image.shape() else {
                panic!()
            };
            let Shape::Mesh(actual) = Shape::image(image.id, image.rect, image.uv, image.tint)
            else {
                panic!()
            };
            assert_eq!(mesh.texture_id, actual.texture_id);
            assert_eq!(mesh.vertices, actual.vertices);
            assert_eq!(mesh.indices, actual.indices);
            mesh
        };
        for image in [
            Image {
                id: TextureId::User(43),
                ..first
            },
            Image {
                rect: first.rect.translate(vec2(0., 0.001)),
                ..first
            },
            Image {
                rect: first.rect.expand(0.01),
                ..first
            },
            Image {
                uv: first.uv.shrink(0.04),
                ..first
            },
            Image {
                tint: Color32::from_white_alpha(122),
                ..first
            },
        ] {
            let a = frame(first);
            assert!(Arc::ptr_eq(&a, &frame(first)));
            assert!(!Arc::ptr_eq(&a, &frame(image)));
        }
        let a = frame(first);
        drop(begin());
        assert!(!Arc::ptr_eq(&a, &frame(first)));
        {
            let _pass = begin();
            for _ in 0..LIMIT + 40 {
                let _ = first.shape();
            }
            IMAGES.with_borrow(|state| assert_eq!(state.slots.len(), LIMIT));
        }
        drop(begin());
        IMAGES.with_borrow(|state| assert!(state.slots.is_empty()));
    }
}
