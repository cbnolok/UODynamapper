//! The frames of the simulations as triangles for the GPU: one vertex record for sprites and meshes, one state record
//! for what a vertex is drawn with. Placed, lit and transformed by particle-sim's own functions, so a renderer is left
//! with sampling the textures, combining them as [`particle_sim::render::combine_textures`] does, and blending.

use std::f32::consts::FRAC_1_SQRT_2;
use std::ops::Range;

use bytemuck::{Pod, Zeroable};
use particle_sim::nif::default_camera;
use particle_sim::nif::desc::{TextureAddressing, TextureApplyMode, TextureSlot};
use particle_sim::raster::OPAQUE_BLEND;
use particle_sim::render::{
    AlphaTest, BlendFactor, BlendState, CLIENT_EFFECT_LIGHTING, CameraFrame, Drawable, MeshDraw, QUAD_INDICES,
    QuadVertex, TRIANGLE_VERTICES, TextureStage, UvTransform, expand_sprite, mesh_env_uvs, mesh_stage_uvs,
    mesh_vertices,
};
use particle_sim::{EffectInstance, RenderFrame, Vec3};

use crate::textures::{TextureLayers, TextureWord};

/// The most textures a drawable of the package has, those left out not counted ([`StageRole::of_slot`]).
pub const MAX_EFFECT_STAGES: usize = 4;
/// The height of an effect unit in the renderer's world. To the right, along the plane of upright art, a unit is 1.
pub const EFFECT_UNIT_WORLD_Y: f32 = FRAC_1_SQRT_2;

/// A vertex, an element of a vertex buffer: position at byte 0, state 8, uvs 12, color 44.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct EffectVertex {
    /// Right along the plane of upright art and up in the renderer's world, from the anchor of the effect.
    pub position: [f32; 2],
    /// Index in [`FlatFrame::states`].
    pub state: u32,
    /// The texture coordinates of each stage of the state, its transform applied.
    pub uvs: [[f32; 2]; MAX_EFFECT_STAGES],
    /// The lit colour, not clamped: the client clamps after the textures.
    pub color: [f32; 4],
}

/// What a triangle is drawn with, an element of a storage buffer: stages at byte 0, flags 16, padding 20.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Pod, Zeroable)]
pub struct EffectState {
    pub stages: [TextureWord; MAX_EFFECT_STAGES],
    /// Bits 0-3 the [`EffectOutput`], 4 whether a pixel of alpha 0 is left out, 8-19 the [`StageRole`] of each stage in
    /// 3 bits.
    pub flags: u32,
    pub _padding: [u32; 3],
}

const _: () = assert!(size_of::<EffectVertex>() == 60 && size_of::<EffectState>() == 32);

const OUTPUT_MASK: u32 = 0b1111;
const ALPHA_TEST_BIT: u32 = 1 << 4;
const ROLES_SHIFT: usize = 8;
const ROLE_BITS: usize = 3;
const ROLE_MASK: u32 = (1 << ROLE_BITS) - 1;

impl EffectState {
    pub fn new(output: EffectOutput, alpha_test: bool, stages: impl Iterator<Item = (StageRole, TextureWord)>) -> Self {
        let mut state = Self::zeroed();
        state.flags = output as u32 | if alpha_test { ALPHA_TEST_BIT } else { 0 };
        for (index, (role, word)) in stages.take(MAX_EFFECT_STAGES).enumerate() {
            state.stages[index] = word;
            state.flags |= (role as u32) << (ROLES_SHIFT + index * ROLE_BITS);
        }
        state
    }

    /// The [`EffectOutput`].
    pub fn output(&self) -> u32 {
        self.flags & OUTPUT_MASK
    }

    /// Whether a pixel of alpha 0 is left out.
    pub fn drops_alpha_0(&self) -> bool {
        self.flags & ALPHA_TEST_BIT != 0
    }

    /// The [`StageRole`] of a stage, 0 for one that is not used.
    pub fn role(&self, stage: usize) -> u32 {
        (self.flags >> (ROLES_SHIFT + stage * ROLE_BITS)) & ROLE_MASK
    }
}

/// What a stage does to the colour. The decals act in the order of their stages; for the others it does not matter.
#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StageRole {
    Base = 1,
    Dark = 2,
    Detail = 3,
    Decal = 4,
    Glow = 5,
    /// Scales the environment map.
    Gloss = 6,
    Environment = 7,
}

impl StageRole {
    /// `None` for a map that changes nothing: a bump map, and a gloss map without an environment map.
    fn of_slot(slot: TextureSlot, with_environment: bool) -> Option<Self> {
        match slot {
            TextureSlot::Base => Some(Self::Base),
            TextureSlot::Dark => Some(Self::Dark),
            TextureSlot::Detail => Some(Self::Detail),
            TextureSlot::Decal(_) => Some(Self::Decal),
            TextureSlot::Glow => Some(Self::Glow),
            TextureSlot::Gloss => with_environment.then_some(Self::Gloss),
            TextureSlot::Bump => None,
        }
    }
}

/// The blending of the GPU: `out` is what the fragment shader puts out, `d` the picture. The effects of the package
/// need the first three, the Classic client's frames all but `Screen`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EffectBlend {
    /// `out.rgb + d (1 - out.a)`
    Over,
    /// `d out`
    Multiply,
    /// `out + d (1 - out)`
    Screen,
    /// `out - d`
    Subtract,
    /// `d - out`
    ReverseSubtract,
}

/// What the fragment shader puts out for the colour `s`, clamped to 0..1, and the alpha `a` that the textures and the
/// vertex colour give.
#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EffectOutput {
    /// `(s, 0)`
    Color = 0,
    /// `(s a, 0)`
    ColorByAlpha = 1,
    /// `(s a, a)`
    ColorByAlphaOver = 2,
    /// `(s (1 - a), a)`
    ColorByInverseAlphaOver = 3,
    /// `(s s, 0)`
    ColorSquared = 4,
    /// `(s s, a)`
    ColorSquaredOver = 5,
    /// `(s, 1)`
    Opaque = 6,
    /// `s`, for [`EffectBlend::Multiply`] and [`EffectBlend::Screen`].
    Factor = 7,
}

impl EffectOutput {
    /// How the client's `blend` is drawn. The alpha of the client's picture is always 1, so a factor of it is one or
    /// zero. `None` for a blend that no effect has.
    pub fn of_client(blend: BlendState) -> Option<(EffectBlend, Self)> {
        use BlendFactor::*;
        Some(match (blend.src, blend.dst) {
            (One, One) => (EffectBlend::Over, Self::Color),
            (SrcAlpha, One | DestAlpha) => (EffectBlend::Over, Self::ColorByAlpha),
            (SrcAlpha, InvSrcAlpha) => (EffectBlend::Over, Self::ColorByAlphaOver),
            (InvSrcAlpha, InvSrcAlpha) => (EffectBlend::Over, Self::ColorByInverseAlphaOver),
            (SrcColor, One | DestAlpha) => (EffectBlend::Over, Self::ColorSquared),
            (SrcColor, InvSrcAlpha) => (EffectBlend::Over, Self::ColorSquaredOver),
            (One, Zero) => (EffectBlend::Over, Self::Opaque),
            (Zero, SrcColor) => (EffectBlend::Multiply, Self::Factor),
            // With `InvSrcAlpha` the picture would be scaled by the alpha instead of the colour, which this blending
            // cannot do. One mesh of the package has it.
            (InvDestColor, One | DestAlpha | InvSrcAlpha) => (EffectBlend::Screen, Self::Factor),
            _ => return None,
        })
    }

    /// Whether a vertex colour of alpha 0 draws nothing, whatever the textures.
    fn needs_alpha(self) -> bool {
        matches!(self, Self::ColorByAlpha | Self::ColorByAlphaOver)
    }
}

/// How a blend that no effect has is drawn.
const FALLBACK_BLEND: (EffectBlend, EffectOutput) = (EffectBlend::Over, EffectOutput::ColorByAlphaOver);

/// Triangles that are drawn with one blending, one after the other.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EffectRun {
    pub blend: EffectBlend,
    /// In [`FlatFrame::indices`].
    pub indices: Range<u32>,
}

/// A rectangle around an effect's anchor, in the units of [`EffectVertex::position`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EffectBox {
    pub min: [f32; 2],
    pub max: [f32; 2],
}

impl EffectBox {
    /// Holds nothing: a union with it is the other box.
    const EMPTY: Self = Self { min: [f32::INFINITY; 2], max: [f32::NEG_INFINITY; 2] };

    pub fn union(self, other: Self) -> Self {
        Self {
            min: [self.min[0].min(other.min[0]), self.min[1].min(other.min[1])],
            max: [self.max[0].max(other.max[0]), self.max[1].max(other.max[1])],
        }
    }

    fn include(&mut self, point: [f32; 2]) {
        *self = self.union(Self { min: point, max: point });
    }
}

/// What one simulation left in a [`FlatFrame`].
#[derive(Clone, Debug, PartialEq)]
pub struct FlatSpan {
    /// In [`FlatFrame::runs`], in the order to draw them.
    pub runs: Range<usize>,
    pub bounds: EffectBox,
    /// The mean depth of what was drawn, along the client's view in effect units; larger is farther. Orders the parts
    /// of one effect, which the client sorts together.
    pub depth: f32,
}

/// Which part of a frame is drawn, and from where.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FlattenOptions {
    /// The nearest and the farthest depth drawn, by the middle of each sprite and triangle; `None` draws all.
    pub depth_cut: Option<[f32; 2]>,
    /// What the positions are relative to: right and up on the client's view, in effect units.
    pub origin: [f32; 2],
}

/// The frames of all simulations to draw. Kept from frame to frame, it keeps its room.
#[derive(Debug, Default)]
pub struct FlatFrame {
    pub vertices: Vec<EffectVertex>,
    /// Triangles, by index in [`Self::vertices`]. Both faces are to be drawn: the hidden ones are left out.
    pub indices: Vec<u32>,
    pub states: Vec<EffectState>,
    pub runs: Vec<EffectRun>,
    /// Room for the work on one frame.
    rendered: RenderFrame,
    order: Vec<Drawable>,
    vertex_depths: Vec<f32>,
}

impl FlatFrame {
    /// Empties it for the next frame.
    pub fn clear(&mut self) {
        self.vertices.clear();
        self.indices.clear();
        self.states.clear();
        self.runs.clear();
    }

    /// Adds what `effect` draws at present ([`Self::append`]).
    pub fn append_effect(
        &mut self,
        effect: &EffectInstance,
        options: &FlattenOptions,
        textures: &TextureLayers,
    ) -> Option<FlatSpan> {
        let mut frame = std::mem::take(&mut self.rendered);
        frame.clear();
        effect.render(&mut frame);
        let span = self.append(&frame, options, textures);
        self.rendered = frame;
        span
    }

    /// Adds the frame of a simulation in the client's draw order, in runs of its own. `None` when nothing of it can be
    /// seen, whatever its textures hold: hidden faces, sprites without alpha or without an area, and all that lies
    /// outside the depth cut is left out.
    pub fn append(
        &mut self,
        frame: &RenderFrame,
        options: &FlattenOptions,
        textures: &TextureLayers,
    ) -> Option<FlatSpan> {
        let camera = default_camera();
        let mut order = std::mem::take(&mut self.order);
        frame.draw_order(camera.direction, &mut order);
        let first_run = self.runs.len();
        let (mut drawn, mut depth) = (0, 0.0);
        let mut appender = Appender { flat: self, camera, options, textures, bounds: EffectBox::EMPTY };
        for &drawable in &order {
            let first_index = appender.flat.indices.len();
            let blend = match drawable {
                Drawable::Mesh(index) => appender.mesh(&frame.mesh_draws[index]),
                Drawable::Batch(index) => appender.batch(frame, index),
            };
            if appender.flat.close_run(first_run, first_index, blend) {
                drawn += 1;
                depth += frame.sort_key(drawable).center.dot(camera.direction);
            }
        }
        let bounds = appender.bounds;
        self.order = order;
        (drawn > 0).then(|| FlatSpan { runs: first_run..self.runs.len(), bounds, depth: depth / drawn as f32 })
    }

    /// Puts the indices from `first_index` on into the last run, or into a new one when they are of another blending or
    /// the last run is before `first_run`. False when there are none.
    fn close_run(&mut self, first_run: usize, first_index: usize, blend: EffectBlend) -> bool {
        let (start, end) = (first_index as u32, self.indices.len() as u32);
        if start == end {
            return false;
        }
        match self.runs[first_run..].last_mut() {
            Some(run) if run.blend == blend => run.indices.end = end,
            _ => self.runs.push(EffectRun { blend, indices: start..end }),
        }
        true
    }

    /// The index of a state; neighbours that are equal share one.
    fn add_state(&mut self, state: EffectState) -> u32 {
        if self.states.last() != Some(&state) {
            self.states.push(state);
        }
        self.states.len() as u32 - 1
    }
}

/// Adds the drawables of one frame to a [`FlatFrame`].
struct Appender<'a> {
    flat: &'a mut FlatFrame,
    camera: CameraFrame,
    options: &'a FlattenOptions,
    textures: &'a TextureLayers,
    /// Around the triangles added.
    bounds: EffectBox,
}

impl Appender<'_> {
    /// Adds the triangles of a mesh that are seen and tells how they blend.
    fn mesh(&mut self, draw: &MeshDraw) -> EffectBlend {
        let (blend, output) = EffectOutput::of_client(draw.blend.unwrap_or(OPAQUE_BLEND)).unwrap_or(FALLBACK_BLEND);
        let vertex_count = draw.local_positions().len();
        let environment_uv = mesh_env_uvs(draw, self.camera.position);
        // A map that is missing, or that a vertex has no coordinates for, is not drawn.
        let environment = draw.env_map.as_ref().and_then(|map| {
            let word = addressed(self.textures.word(&map.texture)?, map.addressing);
            (0..vertex_count).all(|index| environment_uv(index).is_some()).then_some(word)
        });
        let stages = drawn_stages(&draw.textures, environment.is_some());
        let words = stages.clone().map(|(role, stage)| (role, self.stage_word(stage)));
        let words = words.chain(environment.map(|word| (StageRole::Environment, word)));
        let state = self.flat.add_state(EffectState::new(output, drops_alpha_0(draw.alpha_test), words));

        let first = self.flat.vertices.len();
        self.flat.vertex_depths.clear();
        for vertex in (0..vertex_count).map(mesh_vertices(draw, &CLIENT_EFFECT_LIGHTING)) {
            let position = self.position(vertex.position);
            self.flat.vertex_depths.push(vertex.position.dot(self.camera.direction));
            self.flat.vertices.push(EffectVertex { position, state, uvs: Zeroable::zeroed(), color: vertex.color });
        }
        let vertices = &mut self.flat.vertices[first..];
        let mut stage_count = 0;
        for (index, (_, stage)) in stages.enumerate().take(MAX_EFFECT_STAGES) {
            let uv = mesh_stage_uvs(draw, stage);
            vertices.iter_mut().zip(0..).for_each(|(vertex, at)| vertex.uvs[index] = uv(at));
            stage_count = index + 1;
        }
        if environment.is_some() && stage_count < MAX_EFFECT_STAGES {
            let uvs = (0..vertex_count).filter_map(environment_uv);
            vertices.iter_mut().zip(uvs).for_each(|(vertex, uv)| vertex.uvs[stage_count] = uv);
        }

        let first_index = self.flat.indices.len();
        for triangle in draw.triangles() {
            let corners = triangle.map(|index| self.flat.vertices[first + index].position);
            let depth = triangle.iter().map(|&index| self.flat.vertex_depths[index]).sum::<f32>();
            let area = doubled_area(corners);
            if area == 0.0 || !draw.cull.draws(area > 0.0) || !self.is_kept(depth / TRIANGLE_VERTICES as f32) {
                continue;
            }
            corners.into_iter().for_each(|corner| self.bounds.include(corner));
            self.flat.indices.extend(triangle.map(|index| (first + index) as u32));
        }
        if self.flat.indices.len() == first_index {
            self.flat.vertices.truncate(first);
        }
        blend
    }

    /// Adds the sprites of a batch that are seen and tells how they blend.
    fn batch(&mut self, frame: &RenderFrame, index: usize) -> EffectBlend {
        let batch = &frame.batches[index];
        let (blend, output) = EffectOutput::of_client(batch.blend).unwrap_or(FALLBACK_BLEND);
        let batch_state = frame.batch_state(index);
        let mut transforms = [UvTransform::IDENTITY; MAX_EFFECT_STAGES];
        let state = match batch_state {
            Some(batch_state) => {
                let stages = drawn_stages(&batch_state.textures, false);
                stages.clone().zip(&mut transforms).for_each(|((_, stage), own)| *own = stage.uv_transform);
                let words = stages.map(|(role, stage)| (role, self.stage_word(stage)));
                EffectState::new(output, drops_alpha_0(batch_state.alpha_test), words)
            }
            // A Chaos batch: its texture as the base map, wrapping.
            None => {
                let word = (!batch.texture.is_empty()).then(|| self.word(&batch.texture));
                EffectState::new(output, false, word.into_iter().map(|word| (StageRole::Base, word)))
            }
        };
        let state = self.flat.add_state(state);
        let replaces = batch_state.is_some_and(|state| state.apply_mode == TextureApplyMode::Replace);
        for sprite in &frame.sprites[batch.sprites.clone()] {
            let quad = expand_sprite(batch.kind, sprite, &self.camera);
            let color = if replaces { [1.0; 4] } else { sprite.color };
            self.quad(&quad, color, state, &transforms, output);
        }
        blend
    }

    fn quad(
        &mut self,
        quad: &[QuadVertex; 4],
        color: [f32; 4],
        state: u32,
        transforms: &[UvTransform; MAX_EFFECT_STAGES],
        output: EffectOutput,
    ) {
        let corners = quad.map(|vertex| self.position(vertex.position));
        let [_, _, _, alpha] = color;
        // The middle of a parallelogram is that of its diagonal; a triangle is half of it.
        let middle = (quad[0].position + quad[2].position) * 0.5;
        let seen = !(output.needs_alpha() && alpha <= 0.0) && doubled_area([corners[0], corners[1], corners[2]]) != 0.0;
        if !seen || !self.is_kept(middle.dot(self.camera.direction)) {
            return;
        }
        let first = self.flat.vertices.len() as u32;
        for (vertex, position) in quad.iter().zip(corners) {
            self.bounds.include(position);
            let uvs = transforms.map(|transform| transform.apply(vertex.uv));
            self.flat.vertices.push(EffectVertex { position, state, uvs, color });
        }
        self.flat.indices.extend(QUAD_INDICES.map(|corner| first + corner));
    }

    /// Right and up from the origin, up in the renderer's height.
    fn position(&self, point: Vec3) -> [f32; 2] {
        let [right, up] = self.options.origin;
        [point.dot(self.camera.right) - right, (point.dot(self.camera.up) - up) * EFFECT_UNIT_WORLD_Y]
    }

    fn is_kept(&self, depth: f32) -> bool {
        self.options.depth_cut.is_none_or(|[near, far]| (near..=far).contains(&depth))
    }

    /// The client draws a texture white that it does not find.
    fn word(&self, texture: &str) -> TextureWord {
        self.textures.word(texture).unwrap_or(TextureWord::WHITE)
    }

    fn stage_word(&self, stage: &TextureStage) -> TextureWord {
        addressed(self.word(&stage.texture), stage.addressing)
    }
}

/// The maps that act on the colour.
fn drawn_stages(
    textures: &[TextureStage],
    with_environment: bool,
) -> impl Iterator<Item = (StageRole, &TextureStage)> + Clone {
    textures.iter().filter_map(move |stage| Some((StageRole::of_slot(stage.slot, with_environment)?, stage)))
}

fn addressed(word: TextureWord, addressing: TextureAddressing) -> TextureWord {
    word.addressed(!addressing.wrap_s, !addressing.wrap_t)
}

/// Whether the test leaves out the pixels without alpha: the only thing a test of the package does.
fn drops_alpha_0(test: Option<AlphaTest>) -> bool {
    test.is_some_and(|test| !test.function.passes(0.0, test.reference))
}

/// Twice the area of a triangle, positive when its corners run counter-clockwise: when it shows its front.
fn doubled_area([a, b, c]: [[f32; 2]; TRIANGLE_VERTICES]) -> f32 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use particle_sim::nif::desc::{
        CompareFunction, CullMode, LightingMode, NifVertexColor, TextureCoordGen, TextureFilter, VertexColorSource,
    };
    use particle_sim::raster::blend_factor;
    use particle_sim::render::{
        BatchState, DEFAULT_MATERIAL_COLORS, DrawBatch, EnvironmentMap, MeshGeometry, PARTICLE_DEPTH_STATE, SortKey,
        SpriteInstance, SpriteKind, UvRect, expand_mesh_draw, expand_mesh_env_uvs, expand_mesh_stage_uvs,
    };
    use particle_sim::Mat3;

    use super::*;
    use crate::test_package::{TestPackage, open};

    const ADDITIVE: BlendState = BlendState { src: BlendFactor::SrcAlpha, dst: BlendFactor::One };
    const ALPHA: BlendState = BlendState { src: BlendFactor::SrcAlpha, dst: BlendFactor::InvSrcAlpha };
    /// The textures of the test package.
    const SPARK: &str = "spark.tga";
    const UNUSED: &str = "unused.tga";
    const MISSING: &str = "gone.tga";

    fn textures() -> TextureLayers {
        let (package, _) = open(TestPackage::standard());
        TextureLayers::load(&package).unwrap().0
    }

    fn sprite(position: Vec3) -> SpriteInstance {
        SpriteInstance {
            position,
            size: 1.5,
            rotation: 0.0,
            color: [0.25, 0.5, 2.0, 0.75],
            uv: UvRect { u0: 0.25, v0: 0.0, u1: 0.5, v1: 0.5 },
            direction: Vec3::ZERO,
            length: 0.0,
        }
    }

    /// Adds a batch that is drawn in scene order.
    fn push_batch(frame: &mut RenderFrame, kind: SpriteKind, blend: BlendState, sprites: &[SpriteInstance]) {
        let first = frame.sprites.len();
        frame.sprites.extend_from_slice(sprites);
        frame.batches.push(DrawBatch {
            texture: Arc::from(SPARK),
            blend,
            depth: PARTICLE_DEPTH_STATE,
            two_sided: false,
            kind,
            sprites: first..frame.sprites.len(),
            sort: SortKey::unsorted(Vec3::ZERO),
        });
    }

    fn stage(slot: TextureSlot, texture: &str, uv_transform: UvTransform) -> TextureStage {
        TextureStage {
            slot,
            texture: Arc::from(texture),
            uv_set: 0,
            uv_transform,
            addressing: TextureAddressing { wrap_s: false, wrap_t: true },
            filter: TextureFilter::TRILERP,
        }
    }

    const SCROLLED: UvTransform = UvTransform { rows: [[2.0, 0.0, 0.125], [0.0, 1.0, -0.5]] };

    /// A turned square of two triangles, both faces drawn.
    fn mesh() -> MeshDraw {
        let geometry = MeshGeometry {
            positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 0.5, 1.0], [0.0, 0.5, 1.0]],
            normals: vec![[0.0, -1.0, 0.0]; 4],
            colors: vec![[1.0, 0.5, 0.25, 1.0], [1.0; 4], [0.0, 1.0, 0.0, 0.5], [0.5; 4]],
            uv_sets: vec![vec![[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]]],
            triangles: vec![[0, 1, 2], [0, 2, 3]],
        };
        MeshDraw {
            order: 0,
            name: Arc::from(""),
            geometry: Arc::new(geometry),
            positions: None,
            rotation: Mat3::from_rows([[0.8, 0.0, 0.6], [0.0, 1.0, 0.0], [-0.6, 0.0, 0.8]]),
            translation: Vec3::new(0.25, 0.5, -1.0),
            scale: 2.0,
            material: DEFAULT_MATERIAL_COLORS,
            vertex_color: NifVertexColor { lighting: LightingMode::Emissive, source: VertexColorSource::Emissive },
            apply_mode: TextureApplyMode::Modulate,
            textures: vec![
                stage(TextureSlot::Base, SPARK, UvTransform::IDENTITY),
                stage(TextureSlot::Glow, UNUSED, SCROLLED),
            ],
            blend: Some(ADDITIVE),
            alpha_test: Some(AlphaTest { function: CompareFunction::Greater, reference: 0.0 }),
            depth: PARTICLE_DEPTH_STATE,
            depth_function: CompareFunction::LessEqual,
            cull: CullMode::None,
            lights: Vec::new(),
            env_map: None,
            sort: SortKey::unsorted(Vec3::Y),
        }
    }

    fn flattened(frame: &RenderFrame, options: &FlattenOptions) -> (FlatFrame, Option<FlatSpan>) {
        let mut flat = FlatFrame::default();
        let span = flat.append(frame, options, &textures());
        (flat, span)
    }

    /// The vertices in the order of the triangles.
    fn corners(flat: &FlatFrame) -> Vec<EffectVertex> {
        flat.indices.iter().map(|&index| flat.vertices[index as usize]).collect()
    }

    /// Checks what a vertex shares with the simulator's own.
    fn assert_same(flat: &[EffectVertex], expected: &[QuadVertex]) {
        assert_eq!(flat.len(), expected.len());
        for (vertex, expected) in flat.iter().zip(expected) {
            assert_eq!(vertex.position, [expected.position.x, expected.position.z * EFFECT_UNIT_WORLD_Y]);
            assert_eq!(vertex.color, expected.color);
        }
    }

    #[test]
    fn flat_quads_are_expand_sprite() {
        let axial = SpriteInstance { direction: Vec3::new(0.6, 0.0, 0.8), length: 3.0, ..sprite(Vec3::X) };
        let mut frame = RenderFrame::default();
        let billboards = [sprite(Vec3::ZERO), sprite(Vec3::new(1.0, 0.5, 2.0))];
        push_batch(&mut frame, SpriteKind::Billboard, ADDITIVE, &billboards);
        push_batch(&mut frame, SpriteKind::Axial, ALPHA, &[axial]);
        let stages = vec![
            stage(TextureSlot::Base, MISSING, UvTransform::IDENTITY),
            stage(TextureSlot::Bump, SPARK, UvTransform::IDENTITY),
            stage(TextureSlot::Detail, SPARK, SCROLLED),
        ];
        frame.batch_states.push(BatchState { batch: 1, order: 1, textures: stages, ..BatchState::default() });
        let (flat, span) = flattened(&frame, &FlattenOptions::default());

        let quad = |kind, sprite| {
            let quad = expand_sprite(kind, sprite, &default_camera());
            QUAD_INDICES.map(|corner| quad[corner as usize])
        };
        let sprites = &frame.sprites;
        let expected = [
            quad(SpriteKind::Billboard, &sprites[0]),
            quad(SpriteKind::Billboard, &sprites[1]),
            quad(SpriteKind::Axial, &sprites[2]),
        ]
        .concat();
        let corners = corners(&flat);
        assert_same(&corners, &expected);
        assert_eq!(flat.vertices.len(), 4 * sprites.len(), "a quad shares its corners");
        for (vertex, expected) in corners.iter().zip(&expected) {
            assert_eq!(vertex.uvs[0], expected.uv);
        }
        let axial = QUAD_INDICES.len() * 2;
        for (vertex, expected) in corners[axial..].iter().zip(&expected[axial..]) {
            assert_eq!(vertex.uvs[1], SCROLLED.apply(expected.uv));
        }

        let spark = textures().word(SPARK).unwrap();
        let [plain, layered] = flat.states[..] else { panic!("a state for each batch: {:?}", flat.states) };
        assert_eq!((plain.stages[0], plain.role(0), plain.role(1)), (spark, StageRole::Base as u32, 0));
        assert_eq!(layered.stages[..2], [TextureWord::WHITE.addressed(true, false), spark.addressed(true, false)]);
        assert_eq!([0, 1, 2].map(|stage| layered.role(stage)), [StageRole::Base as u32, StageRole::Detail as u32, 0]);
        assert_eq!(layered.output(), EffectOutput::ColorByAlphaOver as u32);

        let bounds = span.unwrap().bounds;
        for vertex in &flat.vertices {
            let [right, up] = vertex.position;
            assert!((bounds.min[0]..=bounds.max[0]).contains(&right) && (bounds.min[1]..=bounds.max[1]).contains(&up));
        }
    }

    #[test]
    fn flat_meshes_are_expand_mesh_draw() {
        let env_map = EnvironmentMap {
            texture: Arc::from(UNUSED),
            coord_gen: TextureCoordGen::SphereMap,
            projection: Mat3::IDENTITY,
            translation: Vec3::ZERO,
            addressing: TextureAddressing { wrap_s: true, wrap_t: true },
            filter: TextureFilter::TRILERP,
        };
        let draw = MeshDraw { env_map: Some(env_map), ..mesh() };
        let (mut expected, mut uvs) = (Vec::new(), [const { Vec::new() }; 3]);
        expand_mesh_draw(&draw, &CLIENT_EFFECT_LIGHTING, &mut expected);
        expand_mesh_stage_uvs(&draw, &draw.textures[0], &mut uvs[0]);
        expand_mesh_stage_uvs(&draw, &draw.textures[1], &mut uvs[1]);
        expand_mesh_env_uvs(&draw, default_camera().position, &mut uvs[2]);

        let frame = RenderFrame { mesh_draws: vec![draw], ..RenderFrame::default() };
        let (flat, span) = flattened(&frame, &FlattenOptions::default());
        let corners = corners(&flat);
        assert_same(&corners, &expected);
        for (stage, uvs) in uvs.iter().enumerate() {
            assert_eq!(corners.iter().map(|vertex| vertex.uvs[stage]).collect::<Vec<_>>(), *uvs, "stage {stage}");
        }
        assert_eq!(flat.vertices.len(), 4, "the triangles share their vertices");
        let state = flat.states[0];
        let roles = [StageRole::Base, StageRole::Glow, StageRole::Environment].map(|role| role as u32);
        assert_eq!([0, 1, 2].map(|stage| state.role(stage)), roles);
        assert!(state.drops_alpha_0() && state.output() == EffectOutput::ColorByAlpha as u32);
        assert_eq!(span.unwrap().depth, 1.0, "of the middle of its bound");
    }

    #[test]
    fn runs_split_only_where_the_blend_changes() {
        let mut frame = RenderFrame::default();
        for blend in [ADDITIVE, ALPHA, ADDITIVE] {
            push_batch(&mut frame, SpriteKind::Billboard, blend, &[sprite(Vec3::ZERO)]);
        }
        let multiply = BlendState { src: BlendFactor::Zero, dst: BlendFactor::SrcColor };
        push_batch(&mut frame, SpriteKind::Billboard, multiply, &[sprite(Vec3::ZERO)]);
        let (mut flat, span) = flattened(&frame, &FlattenOptions::default());
        let run = |blend, indices| EffectRun { blend, indices };
        assert_eq!(flat.runs, [run(EffectBlend::Over, 0..18), run(EffectBlend::Multiply, 18..24)]);
        assert_eq!(span.unwrap().runs, 0..2);

        // What is drawn elsewhere has its own runs.
        frame.batches.truncate(1);
        let next = flat.append(&frame, &FlattenOptions::default(), &textures()).unwrap();
        assert_eq!((next.runs, &flat.runs[2]), (2..3, &run(EffectBlend::Over, 24..30)));
        assert_eq!(flat.vertices.len(), 20);
        flat.clear();
        assert!(flat.append(&frame, &FlattenOptions::default(), &textures()).is_some_and(|span| span.runs == (0..1)));
    }

    #[test]
    fn what_cannot_be_seen_is_left_out() {
        let cut = FlattenOptions { depth_cut: Some([-1.0, 1.0]), ..FlattenOptions::default() };
        let near = sprite(Vec3::Y * -2.0);
        let clear = SpriteInstance { color: [1.0, 1.0, 1.0, 0.0], ..sprite(Vec3::ZERO) };
        let without_area = SpriteInstance { size: 0.0, ..sprite(Vec3::ZERO) };
        let with = |sprites: &[SpriteInstance]| {
            let mut frame = RenderFrame::default();
            push_batch(&mut frame, SpriteKind::Billboard, ALPHA, sprites);
            flattened(&frame, &cut)
        };
        assert_eq!(with(&[near, clear, without_area]).1, None);
        assert_eq!(with(&[near, sprite(Vec3::ZERO), clear]).0.vertices.len(), 4);

        let with = |cull, translation| {
            let mesh = MeshDraw { cull, translation, ..mesh() };
            let frame = RenderFrame { mesh_draws: vec![mesh], ..Default::default() };
            let (flat, span) = flattened(&frame, &cut);
            assert_eq!(flat.vertices.is_empty(), span.is_none());
            flat.indices.len()
        };
        let sides = [CullMode::Back, CullMode::Front, CullMode::None].map(|cull| with(cull, Vec3::ZERO));
        assert!(sides == [6, 0, 6] || sides == [0, 6, 6], "one of the faces shows: {sides:?}");
        assert_eq!(with(CullMode::None, Vec3::Y * 2.0), 0);
    }

    #[test]
    fn positions_are_relative_to_the_origin() {
        let mut frame = RenderFrame::default();
        push_batch(&mut frame, SpriteKind::Billboard, ALPHA, &[sprite(Vec3::new(5.0, 0.0, 3.0))]);
        let options = FlattenOptions { origin: [5.0, 3.0], ..FlattenOptions::default() };
        let bounds = flattened(&frame, &options).1.unwrap().bounds;
        let half = 0.75;
        assert_eq!((bounds.min[0], bounds.max[0]), (-half, half));
        assert_eq!((bounds.min[1], bounds.max[1]), (-half * EFFECT_UNIT_WORLD_Y, half * EFFECT_UNIT_WORLD_Y));
    }

    /// What the fragment shader puts out.
    fn shader_output(output: EffectOutput, s: f32, a: f32) -> [f32; 2] {
        match output {
            EffectOutput::Color => [s, 0.0],
            EffectOutput::ColorByAlpha => [s * a, 0.0],
            EffectOutput::ColorByAlphaOver => [s * a, a],
            EffectOutput::ColorByInverseAlphaOver => [s * (1.0 - a), a],
            EffectOutput::ColorSquared => [s * s, 0.0],
            EffectOutput::ColorSquaredOver => [s * s, a],
            EffectOutput::Opaque => [s, 1.0],
            EffectOutput::Factor => [s, a],
        }
    }

    /// Every blend of the package gives the client's colour on every ground, but for one whose picture would be scaled
    /// by two different factors.
    #[test]
    fn every_client_blend_has_an_output() {
        const STEPS: u8 = 8;
        let approximated = BlendState { src: BlendFactor::InvDestColor, dst: BlendFactor::InvSrcAlpha };
        let blends = BlendFactor::ALL.into_iter().flat_map(|src| BlendFactor::ALL.map(|dst| BlendState { src, dst }));
        let drawn: Vec<_> =
            blends.filter_map(|blend| Some((blend, EffectOutput::of_client(blend)?))).collect();
        assert_eq!(drawn.len(), 13);
        let levels = || (0..=STEPS).map(|step| f32::from(step) / f32::from(STEPS));
        for (client, (blend, output)) in drawn.into_iter().filter(|(client, _)| *client != approximated) {
            for (s, a, d) in levels().flat_map(|s| levels().flat_map(move |a| levels().map(move |d| (s, a, d)))) {
                let (source, ground) = ([s, s, s, a], [d, d, d, 1.0]);
                let factor = |factor| blend_factor(factor, source, ground)[0];
                let expected = (s * factor(client.src) + d * factor(client.dst)).min(1.0);
                let [out, out_alpha] = shader_output(output, s, a);
                let drawn = match blend {
                    EffectBlend::Over => out + d * (1.0 - out_alpha),
                    EffectBlend::Multiply => d * out,
                    EffectBlend::Screen => out + d * (1.0 - out),
                    EffectBlend::Subtract | EffectBlend::ReverseSubtract => panic!("no effect subtracts"),
                };
                assert!((drawn.min(1.0) - expected).abs() < 1e-6, "{client:?} of {s} {a} on {d}: {drawn}, {expected}");
            }
        }
    }
}
