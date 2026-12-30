//! The simulations. The placed copies of an effect share a few that never end ([`LoopingVariant`]); an effect that is
//! played has its own from its start ([`OneShot`]).

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use color_eyre::eyre;
use particle_sim::chaos::MeshSource;
use particle_sim::chaos::desc::ChaosParticleType;
use particle_sim::hued::HUED_EFFECT_TIME_SCALE;
use particle_sim::nif::default_camera;
use particle_sim::nif::desc::NifTextureSource;
use particle_sim::{
    ChaosEffectInstance, ChaosSystem, EffectInstance, EffectPlacement, Mt19937, NifEffect, NifEffectInstance,
    ParticleEffectParams, ParticleSystemInstance,
};
use udd_assets::EffectsEcPackage;
use udd_assets::effects_ec::{SYSTEM_KIND_CHAOS, SYSTEM_KIND_NIF, normalize_resource_name};

use crate::clock::steps;
use crate::flatten::{EffectBox, FlatFrame, FlatSpan, FlattenOptions};
use crate::resolve::VariantKey;
use crate::textures::TextureLayers;

/// The age at which a placed effect is first shown. No particle of a looping effect of the package lives longer. Some
/// NIFs have a cycle of up to 12 s, though, and can be in an empty part of it.
pub const WARM_UP_MS: u32 = 7_000;
/// The simulations of a variant with random numbers, so that its copies differ.
pub const MAX_SEEDS_PER_VARIANT: u32 = 8;
/// The near and the far plane of the client's camera as depths of an effect in the middle of its screen: what lies
/// outside them is not drawn. (UOSA.exe 4.0.102.3, 0x0046f870 and 0x004712f0: the camera stands 10 units off, its
/// planes are 8 and 12 units before it, and the draw order moves an item of height 0 nearer by 0.13.)
pub const CLIENT_DEPTH_CUT: [f32; 2] = [-1.87, 2.13];

/// The seed of what a script draws once for all its simulations.
const PREPARE_SEED: u32 = 1;
/// What a variant draws, and how far it reaches, is measured at every one of so many updates.
const UPDATES_PER_MEASUREMENT: usize = 8;
/// A placed variant is cut at [`CLIENT_DEPTH_CUT`] when at least this share of its triangles lies between the planes.
/// Of the others some simulations would show nothing and the rest a stray sprite.
const MIN_SHARE_WITHIN_CUT: f32 = 0.1;

/// A variant's compiled system, from which its simulations are made.
pub struct PreparedVariant {
    key: VariantKey,
    system: PreparedSystem,
}

enum PreparedSystem {
    /// With the effects that its mesh particles are.
    Chaos { system: Arc<ChaosSystem>, meshes: MeshSource },
    Nif(Arc<NifEffect>),
}

impl PreparedVariant {
    pub fn load(package: &EffectsEcPackage, key: VariantKey) -> eyre::Result<Self> {
        let system = if package.system(key.system).kind == SYSTEM_KIND_CHAOS {
            load_chaos(package, key.system)?
        } else {
            PreparedSystem::Nif(load_nif(package, key.system)?)
        };
        Ok(Self { key, system })
    }

    /// The share of its triangles that lies between two depths, over all its simulations up to the age of
    /// [`WARM_UP_MS`]. 0 for a variant that draws nothing.
    fn share_within(&self, depths: [f32; 2]) -> f32 {
        let placement = moved_by([0.0; 2]);
        let (mut flat, no_textures) = (FlatFrame::default(), TextureLayers::default());
        let mut drawn_indices = |effect: &EffectInstance, depth_cut: Option<[f32; 2]>| {
            flat.clear();
            flat.append_effect(effect, &FlattenOptions { depth_cut, ..FlattenOptions::default() }, &no_textures);
            flat.indices.len()
        };
        let (mut all, mut within) = (0, 0);
        for seed in 0..self.seed_count() {
            let mut effect = self.instance(seed);
            for (update, step_ms) in steps(WARM_UP_MS).enumerate() {
                effect.update(step_ms, &placement);
                if effect.is_drained() {
                    break;
                }
                if update % UPDATES_PER_MEASUREMENT == 0 {
                    all += drawn_indices(&effect, None);
                    within += drawn_indices(&effect, Some(depths));
                }
            }
        }
        within as f32 / all.max(1) as f32
    }

    /// The nearest and the farthest depth drawn of a placed effect: [`CLIENT_DEPTH_CUT`], or `None` for a variant that
    /// is drawn whole, as the cut would leave next to nothing of it. The sparkles of the crystals are one: the client
    /// shows them near the top of the screen, if at all. Measured here, over all its simulations.
    pub fn depth_cut(&self) -> Option<[f32; 2]> {
        (self.share_within(CLIENT_DEPTH_CUT) >= MIN_SHARE_WITHIN_CUT).then_some(CLIENT_DEPTH_CUT)
    }

    /// Whether it draws meshes, beside its sprites or without any.
    pub fn has_meshes(&self) -> bool {
        match &self.system {
            PreparedSystem::Chaos { system, .. } => {
                system.desc().sequences.iter().any(|sequence| sequence.particle_type == ChaosParticleType::Mesh)
            }
            PreparedSystem::Nif(effect) => !effect.desc().meshes.is_empty(),
        }
    }

    /// How many simulations its copies share: one when all would be alike. The falls run in step that way, as pieces of
    /// one water.
    pub fn seed_count(&self) -> u32 {
        match &self.system {
            PreparedSystem::Nif(effect) if effect.desc().particle_systems.is_empty() => 1,
            _ => MAX_SEEDS_PER_VARIANT,
        }
    }

    /// A simulation at its start. Equal seeds give equal simulations.
    pub fn instance(&self, seed: u32) -> EffectInstance {
        let system: Box<dyn ParticleSystemInstance> = match &self.system {
            PreparedSystem::Chaos { system, meshes } => {
                let mut instance = ChaosEffectInstance::with_seed(Arc::clone(system), seed);
                instance.set_mesh_source(meshes);
                Box::new(instance)
            }
            PreparedSystem::Nif(effect) => {
                let mut instance = NifEffectInstance::with_seed(Arc::clone(effect), seed);
                if self.key.hued {
                    instance.set_time_scale(HUED_EFFECT_TIME_SCALE);
                }
                Box::new(instance)
            }
        };
        let params = ParticleEffectParams {
            scale: self.key.scale(),
            duration_s: self.key.duration(),
            looping: self.key.looping,
            ..ParticleEffectParams::default()
        };
        let mut effect = EffectInstance::new(params, system);
        effect.start();
        effect
    }

    /// The time after which what is not random repeats: a NIF's clock, or the longest pause between two bursts of a
    /// script. At most [`WARM_UP_MS`], and 0 when nothing repeats.
    fn cycle_ms(&self) -> u32 {
        let seconds = match &self.system {
            PreparedSystem::Chaos { system, .. } => {
                let pauses = system.desc().sequences.iter().map(|sequence| sequence.emit_rate.max.recip());
                pauses.filter(|pause| pause.is_finite()).fold(0.0, f32::max)
            }
            PreparedSystem::Nif(effect) => {
                let duration = self.key.duration();
                let length = if duration > 0.0 { duration } else { effect.desc().animation_length() };
                if self.key.hued { length / HUED_EFFECT_TIME_SCALE } else { length }
            }
        };
        Duration::try_from_secs_f32(seconds).map_or(0, |cycle| cycle.as_millis().min(WARM_UP_MS.into()) as u32)
    }
}

/// A script and the effects its mesh sequences name. A mesh that the package lacks is not drawn. The resources get the
/// package's spelling, by which [`TextureLayers::word`] finds them at once.
fn load_chaos(package: &EffectsEcPackage, index: u32) -> eyre::Result<PreparedSystem> {
    let mut desc = package.read_chaos_desc(index)?;
    let mut meshes = HashMap::new();
    for sequence in &mut desc.sequences {
        sequence.resource = normalize_resource_name(&sequence.resource);
        if sequence.particle_type != ChaosParticleType::Mesh || meshes.contains_key(&sequence.resource) {
            continue;
        }
        let can_be_read = |&index: &u32| {
            let system = package.system(index);
            system.kind == SYSTEM_KIND_NIF && system.has_payload()
        };
        if let Some(mesh) = package.system_by_name(&sequence.resource).filter(can_be_read) {
            meshes.insert(sequence.resource.clone(), load_nif(package, mesh)?);
        }
    }
    Ok(PreparedSystem::Chaos {
        system: Arc::new(ChaosSystem::prepare(desc, &mut Mt19937::new(PREPARE_SEED))),
        meshes: MeshSource::new(move |name| meshes.get(name).cloned()),
    })
}

/// A scene, its textures in the package's spelling as in [`load_chaos`].
fn load_nif(package: &EffectsEcPackage, index: u32) -> eyre::Result<Arc<NifEffect>> {
    let mut desc = package.read_nif_desc(index)?;
    for texture in &mut desc.textures {
        if let NifTextureSource::External { file_name } = &mut texture.source {
            *file_name = normalize_resource_name(file_name);
        }
    }
    Ok(Arc::new(NifEffect::prepare(desc)))
}

/// The placement of an effect moved right and up from its start, in effect units.
fn moved_by([right, up]: [f32; 2]) -> EffectPlacement {
    let camera = default_camera();
    EffectPlacement::seen_by(camera.right * right + camera.up * up, &camera)
}

/// A placed effect's variant: the simulations that its copies share. Meant for a [`VariantKey::looping`] key; most
/// others have ended when they would be shown.
pub struct LoopingVariant {
    seeds: Vec<EffectInstance>,
    depth_cut: Option<[f32; 2]>,
    reach: Option<EffectBox>,
}

impl LoopingVariant {
    /// Runs the first simulation to the age of [`WARM_UP_MS`] and each further one for a part of its cycle more: what
    /// is not random would else happen in all of them at once.
    pub fn warm_up(prepared: &PreparedVariant) -> Self {
        let (seed_count, cycle_ms) = (prepared.seed_count(), prepared.cycle_ms());
        let seeds = (0..seed_count).map(|seed| prepared.instance(seed)).collect();
        let mut variant = Self { seeds, depth_cut: prepared.depth_cut(), reach: None };
        let placement = moved_by([0.0; 2]);
        let (mut flat, no_textures) = (FlatFrame::default(), TextureLayers::default());
        for seed in 0..seed_count {
            for (update, step_ms) in steps(WARM_UP_MS + cycle_ms * seed / seed_count).enumerate() {
                variant.seeds[seed as usize].update(step_ms, &placement);
                if update % UPDATES_PER_MEASUREMENT == 0 {
                    flat.clear();
                    variant.flatten(seed, &no_textures, &mut flat);
                }
            }
        }
        variant
    }

    /// How many simulations there are, for [`seed_of_cell`].
    pub fn seed_count(&self) -> u32 {
        self.seeds.len() as u32
    }

    pub fn step(&mut self, step_ms: u32) {
        let placement = moved_by([0.0; 2]);
        self.seeds.iter_mut().for_each(|effect| effect.update(step_ms, &placement));
    }

    /// Adds what simulation `seed` draws at present; `None` when that is nothing. The reach grows with it.
    pub fn flatten(&mut self, seed: u32, textures: &TextureLayers, out: &mut FlatFrame) -> Option<FlatSpan> {
        let options = FlattenOptions { depth_cut: self.depth_cut, ..FlattenOptions::default() };
        let span = out.append_effect(&self.seeds[seed as usize], &options, textures)?;
        self.reach = Some(self.reach.map_or(span.bounds, |reach| reach.union(span.bounds)));
        Some(span)
    }

    /// The box of what was measured during the warm-up and of what was drawn since; `None` for a variant that never
    /// drew anything. A later frame can still leave it.
    pub fn reach(&self) -> Option<EffectBox> {
        self.reach
    }
}

/// Which of `seeds` simulations the effect on a cell shows: always the same one, and neighbours mostly different ones.
pub fn seed_of_cell(x: u16, y: u16, seeds: u32) -> u32 {
    // The finalizer of MurmurHash3: every bit of the cell changes every bit of the hash.
    let mut hash = (u32::from(x) << u16::BITS) | u32::from(y);
    hash = (hash ^ (hash >> 16)).wrapping_mul(0x85eb_ca6b);
    hash = (hash ^ (hash >> 13)).wrapping_mul(0xc2b2_ae35);
    (hash ^ (hash >> 16)) % seeds
}

/// An effect with a simulation of its own, from its start. It is drawn whole, whatever [`CLIENT_DEPTH_CUT`] leaves of
/// it: the cut takes all of the client's own Greater Heal and Stone Wall, the smoke of its Flame Strike and most of the
/// ring of its Heal, which nobody can have meant.
pub struct OneShot {
    effect: EffectInstance,
    /// Right and up from its start, in effect units; `None` before the first step, which places the effect.
    position: Option<[f32; 2]>,
    /// The time after which a looping one is stopped.
    left_ms: Option<u32>,
}

impl OneShot {
    /// `lifetime` is for a looping effect, which plays until it is stopped without one; the others end by themselves.
    pub fn start(prepared: &PreparedVariant, seed: u32, lifetime: Option<Duration>) -> Self {
        let left_ms = lifetime.filter(|_| prepared.key.looping).map(|lifetime| lifetime.as_millis() as u32);
        Self { effect: prepared.instance(seed), position: None, left_ms }
    }

    /// `position` is where the effect has moved from its start, right and up in effect units. Particles that are free
    /// of their emitter stay behind.
    pub fn step(&mut self, step_ms: u32, position: [f32; 2]) {
        self.position = Some(position);
        self.effect.update(step_ms, &moved_by(position));
        if let Some(left_ms) = self.left_ms {
            self.left_ms = left_ms.checked_sub(step_ms).filter(|&left_ms| left_ms > 0);
            if self.left_ms.is_none() {
                self.stop();
            }
        }
    }

    /// Ends the emission: a NIF is over at once, the free particles of a script live on.
    pub fn stop(&mut self) {
        self.effect.stop();
    }

    /// Adds what it draws at present, relative to where it is; `None` when that is nothing, as before the first
    /// [`Self::step`] and when it is over. The simulation of a NIF would draw its last picture then.
    pub fn flatten(&self, textures: &TextureLayers, out: &mut FlatFrame) -> Option<FlatSpan> {
        let origin = self.position.filter(|_| !self.is_over())?;
        let options = FlattenOptions { origin, ..FlattenOptions::default() };
        out.append_effect(&self.effect, &options, textures)
    }

    /// Nothing is left to draw, now or later.
    pub fn is_over(&self) -> bool {
        self.effect.is_drained()
    }
}

#[cfg(test)]
mod tests {
    use particle_sim::chaos::compile::compile_chaos_source;
    use particle_sim::nif::NifEffectDesc;
    use particle_sim::nif::desc::{NifMesh, NifNode, NifNodeKind, NifRenderState, NifTransform};
    use particle_sim::render::MeshGeometry;

    use super::*;
    use crate::resolve::{ResolveContext, resolve};
    use crate::test_package::{TestPackage, ids, open, systems};

    /// The variants of an entry of the test package.
    fn variants_of(entry: u32) -> Vec<PreparedVariant> {
        let (package, _) = open(TestPackage::standard());
        let entry = package.collection().iter().find(|record| record.collection_id == entry).unwrap();
        let roots = package.list(entry.list_first, entry.list_count);
        let context = ResolveContext { hue: crate::test_package::CASE_HUE, ..Default::default() };
        let parts = resolve(&package, roots, &context);
        parts.iter().map(|part| PreparedVariant::load(&package, part.variant).unwrap()).collect()
    }

    /// Sparks that rise and scatter to the sides, for a second each.
    fn spark() -> PreparedVariant {
        variants_of(ids::PLAIN).into_iter().find(|variant| variant.key.system == systems::SPARK).unwrap()
    }

    /// A variant of a script of one's own.
    fn scripted(script: &str) -> PreparedVariant {
        let report = compile_chaos_source(script.as_bytes());
        let desc = report.desc.unwrap_or_else(|| panic!("{:?}", report.issues));
        let system = Arc::new(ChaosSystem::prepare(desc, &mut Mt19937::new(PREPARE_SEED)));
        let system = PreparedSystem::Chaos { system, meshes: MeshSource::new(|_| None) };
        PreparedVariant { key: spark().key, system }
    }

    /// A variant of a NIF that shows one triangle, up to a unit to the right and up.
    fn triangle(key: VariantKey) -> PreparedVariant {
        let node = NifNode {
            name: "triangle".to_owned(),
            parent: None,
            children: Vec::new(),
            transform: NifTransform::IDENTITY,
            flags: 0,
            kind: NifNodeKind::Mesh { mesh: 0 },
            extra_strings: Vec::new(),
            in_scene: true,
            lights: Vec::new(),
            texture_effects: Vec::new(),
            sort_adjust: None,
        };
        let geometry = MeshGeometry {
            positions: vec![[0.0; 3], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
            triangles: vec![[0, 1, 2]],
            ..MeshGeometry::default()
        };
        let render_state = NifRenderState::default();
        let mesh = NifMesh { node: 0, geometry, bound_center: [0.0; 3], morph: None, render_state };
        let desc = NifEffectDesc { nodes: vec![node], root: Some(0), meshes: vec![mesh], ..NifEffectDesc::default() };
        PreparedVariant { key, system: PreparedSystem::Nif(Arc::new(NifEffect::prepare(desc))) }
    }

    fn play(shot: &mut OneShot, time_ms: u32, position: [f32; 2]) {
        steps(time_ms).for_each(|step_ms| shot.step(step_ms, position));
    }

    fn flat(shot: &OneShot) -> (FlatFrame, Option<FlatSpan>) {
        let mut flat = FlatFrame::default();
        let span = shot.flatten(&TextureLayers::default(), &mut flat);
        (flat, span)
    }

    #[test]
    fn equal_seeds_give_equal_frames() {
        let spark = spark();
        let vertices = |seed| {
            let mut shot = OneShot::start(&spark, seed, None);
            play(&mut shot, 500, [0.0; 2]);
            flat(&shot).0.vertices
        };
        assert!(!vertices(1).is_empty());
        assert_eq!(vertices(1), vertices(1));
        assert_ne!(vertices(1), vertices(2));
    }

    #[test]
    fn only_random_effects_have_several_simulations() {
        assert_eq!(spark().seed_count(), MAX_SEEDS_PER_VARIANT);
        let smoke = variants_of(ids::HUE_SWITCH).remove(0);
        assert_eq!((smoke.key.system, smoke.seed_count()), (systems::SMOKE, 1));
    }

    #[test]
    fn a_cell_keeps_its_seed() {
        const SIDE: u16 = 64;
        const SEEDS: u32 = MAX_SEEDS_PER_VARIANT;
        assert_eq!(seed_of_cell(1495, 1697, SEEDS), seed_of_cell(1495, 1697, SEEDS));
        assert_eq!(seed_of_cell(1495, 1697, 1), 0);
        let cells = (0..SIDE).flat_map(|y| (0..SIDE).map(move |x| (x, y)));
        let (mut cells_of, mut alike) = ([0; SEEDS as usize], [0; 2]);
        for (x, y) in cells {
            let seed = seed_of_cell(x, y, SEEDS);
            cells_of[seed as usize] += 1;
            alike[0] += u32::from(seed == seed_of_cell(x + 1, y, SEEDS));
            alike[1] += u32::from(seed == seed_of_cell(x, y + 1, SEEDS));
        }
        // As with dice: a cell of each seed in eight, and as many neighbours that are alike.
        let expected = u32::from(SIDE).pow(2) / SEEDS;
        for count in cells_of.into_iter().chain(alike) {
            assert!(count.abs_diff(expected) < expected / 4, "{cells_of:?}, alike neighbours {alike:?}");
        }
    }

    #[test]
    fn a_shared_simulation_is_warm_and_knows_its_reach() {
        let mut shared = LoopingVariant::warm_up(&spark());
        let (mut flat, textures) = (FlatFrame::default(), TextureLayers::default());
        for seed in 0..shared.seed_count() {
            let span = shared.flatten(seed, &textures, &mut flat).unwrap();
            assert!(span.bounds.max[1] > 1.0, "the oldest sparks are high up: {span:?}");
        }
        assert_eq!(flat.runs.len(), MAX_SEEDS_PER_VARIANT as usize);
        let reach = shared.reach().unwrap();
        // One unit to each side and two up in their second, and half their size more.
        assert!(reach.min[0] < -1.0 && reach.max[0] > 1.0 && reach.min[0] > -1.6 && reach.max[0] < 1.6, "{reach:?}");
    }

    /// Sparks that stay where they are born, at `depth`.
    fn sparks_at_depth(depth: &str) -> PreparedVariant {
        scripted(&format!(
            "particlesystem \"far\" 1\n{{\neventsequence \"a\"\n{{\ntype = point\ntexture = \"spark.tga\"\n\
             lifetime = 1\nemitRate = 40\nnumParticles = 64\nchaosLocation = XYZ(0, {depth}, 0)\n\
             initial scale = 1\n}}\n}}\n"
        ))
    }

    #[test]
    fn a_variant_mostly_outside_the_planes_is_drawn_whole() {
        // At one depth, and evenly over a stretch: half of it between the planes, and a thirtieth.
        for (depth, is_cut) in [("0", true), ("-5", false), ("random(-3.74, 0)", true), ("random(-56, 0)", false)] {
            let variant = sparks_at_depth(depth);
            assert_eq!(variant.depth_cut(), is_cut.then_some(CLIENT_DEPTH_CUT), "sparks at the depth {depth}");
            assert!(LoopingVariant::warm_up(&variant).reach().is_some());
        }
    }

    #[test]
    fn a_one_shot_is_not_cut_at_the_planes() {
        let variant = sparks_at_depth("random(-3.74, 0)");
        assert!(variant.depth_cut().is_some(), "half of the sparks lie before the near plane");
        let mut shot = OneShot::start(&variant, 0, None);
        play(&mut shot, 500, [0.0; 2]);
        let mut whole = FlatFrame::default();
        whole.append_effect(&shot.effect, &FlattenOptions::default(), &TextureLayers::default());
        assert_eq!(flat(&shot).0.indices, whole.indices);
    }

    #[test]
    fn a_moving_node_leaves_its_trail_behind() {
        let mut shot = OneShot::start(&spark(), 1, None);
        play(&mut shot, 500, [0.0; 2]);
        let moved = [20.0, 0.0];
        play(&mut shot, 100, moved);
        let (_, span) = flat(&shot);
        let bounds = span.unwrap().bounds;
        assert!(bounds.min[0] < -moved[0] + 2.0, "the first sparks stay where they were: {bounds:?}");
        assert!(bounds.max[0] > -2.0 && bounds.max[0] < 2.0, "new ones start where it is: {bounds:?}");
    }

    #[test]
    fn a_looping_one_shot_ends_after_its_lifetime() {
        const LIFETIME: Duration = Duration::from_millis(500);
        let spark = spark();
        let mut timed = OneShot::start(&spark, 1, Some(LIFETIME));
        let mut endless = OneShot::start(&spark, 1, None);
        for shot in [&mut timed, &mut endless] {
            play(shot, 1_000, [0.0; 2]);
            assert!(!shot.is_over(), "the last sparks live for a second");
            play(shot, 1_000, [0.0; 2]);
        }
        assert!(timed.is_over() && flat(&timed).1.is_none());
        assert!(!endless.is_over());
        endless.stop();
        play(&mut endless, 1_500, [0.0; 2]);
        assert!(endless.is_over());
    }

    #[test]
    fn a_nif_shows_nothing_before_its_first_step_and_after_its_end() {
        const DURATION_S: f32 = 0.5;
        const SCALE: f32 = 2.0;
        let (duration, scale) = (DURATION_S.to_bits(), SCALE.to_bits());
        let ending = triangle(VariantKey { duration, scale, looping: false, ..spark().key });
        let mut ended = OneShot::start(&ending, 0, None);
        let mut stopped = OneShot::start(&triangle(VariantKey { looping: true, ..ending.key }), 0, None);
        for shot in [&mut ended, &mut stopped] {
            assert!(flat(shot).1.is_none(), "it has no place and no size yet");
            play(shot, 1, [3.0, 0.0]);
            let bounds = flat(shot).1.unwrap().bounds;
            assert!((bounds.max[0] - SCALE).abs() < 1e-5, "{bounds:?}");
            play(shot, 400, [3.0, 0.0]);
            assert!(!shot.is_over() && flat(shot).1.is_some());
        }
        play(&mut ended, 200, [3.0, 0.0]);
        stopped.stop();
        for shot in [&ended, &stopped] {
            assert!(shot.is_over() && flat(shot).1.is_none());
        }
    }
}
