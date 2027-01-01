//! What the particle effects of a frame draw: filled in the main world, taken over whole by the render world.

use std::collections::HashMap;
use std::ops::Range;

use bevy::prelude::*;
use bevy::render::MainWorld;
use bevy::render::render_resource::DrawIndexedIndirectArgs;
use bytemuck::{Pod, Zeroable};
use effect_player::flatten::{EffectBlend, FlatFrame};
use effect_player::textures::TextureWord;

use crate::render::statics::static_batches::STATIC_FLAG_CAVE_OUTSIDE;

/// `EffectCopy::flags` bit: `EffectCopy::ceiling` counts. Keep in sync with particle_effects.wesl.
pub(crate) const EFFECT_COPY_HAS_CEILING: u32 = 1;

/// Where a copy of an effect stands, an element of an instance buffer. Keep in sync with EffectCopy in
/// particle_effects.wesl, whose locations 5 to 9 are these fields.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub(crate) struct EffectCopy {
    /// The world position of the effect's anchor.
    pub anchor: [f32; 3],
    /// `EFFECT_COPY_HAS_CEILING`, and the statics' `STATIC_FLAG_CAVE` and `STATIC_FLAG_CAVE_OUTSIDE`.
    pub flags: u32,
    /// The x and z that upright art there is ordered at, its priority z, and the world height of the ground there: the
    /// pixels below it lie on the ground.
    pub place: [f32; 4],
    /// The world height and the z of the ceiling over the effect: the pixels above that height go under it. The height
    /// is that of the plane the effect is drawn in, `world::CELL_TO_UPRIGHT_PLANE` above the ceiling's own.
    pub ceiling: [f32; 2],
    /// The z span of the map (`terrain::mesh_material::cave_lift_z`).
    pub cave_lift_z: f32,
}

impl EffectCopy {
    /// How the copy draws triangles whose blending is `blend`. Outside the player's cave light covers the ground
    /// instead of adding to it (particle_effects.wesl `cave_outside_cover`), light that is screened too.
    pub fn blend(&self, blend: EffectBlend) -> EffectBlend {
        let outside_cave = self.flags & STATIC_FLAG_CAVE_OUTSIDE != 0;
        if outside_cave && blend == EffectBlend::Screen { EffectBlend::Over } else { blend }
    }
}

/// Triangles of `EffectFrame::flat`, drawn once for each of some of its copies.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct EffectDraw {
    /// What `EffectCopy::blend` gives, the same for all of them.
    pub blend: EffectBlend,
    /// In `FlatFrame::indices`.
    pub indices: Range<u32>,
    /// In `EffectFrame::copies`.
    pub copies: Range<u32>,
}

impl EffectDraw {
    /// It as a draw whose arguments the GPU reads from a buffer.
    pub fn arguments(&self) -> DrawIndexedIndirectArgs {
        DrawIndexedIndirectArgs {
            index_count: self.indices.len() as u32,
            instance_count: self.copies.len() as u32,
            first_index: self.indices.start,
            base_vertex: 0,
            first_instance: self.copies.start,
        }
    }
}

/// Which picture it is: equal ones have the same texels.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum PictureId {
    /// The Classic art of an item, in this hue, 0 for none.
    Item { graphic: u16, hue: u16 },
    /// The Enhanced art in a slot of its package, in this hue, 0 for none.
    Painted { slot: u32, hue: u16 },
    /// A gump of the Classic client.
    Gump(u32),
}

/// The effects of a frame. The two worlds swap theirs, so the vectors keep their room.
#[derive(Resource, Default)]
pub(crate) struct EffectFrame {
    pub flat: FlatFrame,
    pub copies: Vec<EffectCopy>,
    /// In the order to draw them, the farthest first.
    pub draws: Vec<EffectDraw>,
    /// The pictures that `flat` draws (`TextureWord::picture`), one after the other: a word of the width and,
    /// from bit 16 on, the height, then the texels as RGBA8, red in the lowest byte.
    pub pictures: Vec<u32>,
    /// What names each of them in the states of `flat`.
    picture_words: HashMap<PictureId, TextureWord>,
    /// The pixels of the frame that the draws may touch; without them nothing is drawn, nor copied.
    pub area: Option<URect>,
    /// Effects are to be drawn soon: the pass gets ready, also without the textures of the package.
    pub wanted: bool,
}

impl EffectFrame {
    /// What names the picture `id` in a state. Its `texels` are copied only once, however many effects show it.
    pub fn picture_word(&mut self, id: PictureId, size: UVec2, texels: &[u32]) -> TextureWord {
        let pictures = &mut self.pictures;
        *self.picture_words.entry(id).or_insert_with(|| {
            let word = TextureWord::picture(pictures.len() as u32);
            pictures.push(size.x | size.y << u16::BITS);
            pictures.extend(texels);
            word
        })
    }

    /// Empties it for the next frame.
    pub fn clear(&mut self) {
        self.flat.clear();
        self.copies.clear();
        self.draws.clear();
        self.pictures.clear();
        self.picture_words.clear();
        self.area = None;
        self.wanted = false;
    }
}

/// Hands the main world's frame to the render world, and leaves the main world an empty one.
pub(super) fn extract_effect_frame(mut main_world: ResMut<MainWorld>, mut frame: ResMut<EffectFrame>) {
    let mut filled = main_world.resource_mut::<EffectFrame>();
    std::mem::swap(&mut *filled, &mut *frame);
    filled.clear();
}
