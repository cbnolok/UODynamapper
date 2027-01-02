//! Which particle systems an entry of the package plays. An entry (a collection id, a tile or a frame of an animation)
//! is a list of definition nodes; a node is a particle, something that is not drawn, or a choice among children.
//!
//! [`walk`] reports every node that one play of the client reaches, with the choices it makes. [`resolve`] keeps the
//! particles a renderer can draw.

use particle_sim::hued::{HueMode, NO_HUE, hue_mode};
use particle_sim::nif::default_camera;
use particle_sim::{EffectPlacement, ParticleEffectParams, Vec3};
use udd_assets::EffectsEcPackage;
use udd_assets::effects_ec::{EffectNode, ParticleNode, SYSTEM_KIND_CHAOS};
use uocf::enhanced::effect_definition::{
    MAX_EFFECT_NESTING_DEPTH, PARTICLE_ATTACH_PROJECTILE_ONLY, PARTICLE_LOD_DEFAULT, PROPERTY_FLAG_OBJECT_HUE,
    RANDOM_WEIGHT_TOTAL,
};

/// What the choices of an entry depend on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResolveContext {
    /// Hue of the object the effect plays on ([`NO_HUE`]: none).
    pub hue: u32,
    /// The client's particle setting, 1 (low) to 3 (high).
    pub detail_level: u32,
    /// The effect is of an item that stands in the world. The client leaves out its particles of attach mode 2, which
    /// play when a packet shows the item's effect, flying or not.
    pub standing_item: bool,
}

impl Default for ResolveContext {
    fn default() -> Self {
        Self { hue: NO_HUE, detail_level: PARTICLE_LOD_DEFAULT, standing_item: false }
    }
}

/// A node that a play reaches.
#[derive(Clone, Copy, Debug)]
pub struct NodeVisit<'a> {
    /// Its index in the package.
    pub node: u32,
    /// The way to it from the root list, the taken branches included: `0`, `1/case 5/0`.
    pub path: &'a str,
    pub outcome: NodeOutcome<'a>,
}

/// What becomes of a node.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NodeOutcome<'a> {
    /// A particle. Whether its system can be drawn is not looked at: it may name none, or one without a payload.
    Plays(ParticleNode),
    /// A particle of attach mode 2, left out as its item stands in the world ([`ResolveContext::standing_item`]).
    ProjectileOnly(ParticleNode),
    /// A sound, an earthquake or a position offset.
    NotDrawn,
    /// The node plays `children`, which may be empty; their visits follow.
    Chose { choice: NodeChoice, children: &'a [u32] },
    /// The children the visit before this one chose lie deeper than `MAX_EFFECT_NESTING_DEPTH` and are left out: the
    /// list holds itself, or the package is damaged. The path is the children's.
    TooDeep,
}

/// How a node came to its children.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NodeChoice {
    /// The children take turns: the first play shows the first.
    FirstOfRoundRobin,
    /// The first play passes; the client holds back later ones that follow too soon.
    FirstPlayOfWait,
    /// Played whatever the user setting it asks for.
    UserPreference,
    /// The highest level not above the detail level; none plays when all lie above it.
    Level(Option<u32>),
    /// A test of the object's flags, of which nothing is known here: no children.
    FlagMask,
    /// A case by a property other than the hue, which is not known here: the default children.
    OtherProperty(u32),
    /// The case of the object's hue.
    HueCase,
    /// No case has the object's hue: the default children.
    HueDefault,
    /// The entry in whose share of `RANDOM_WEIGHT_TOTAL` the draw `rolled` fell; none when the shares end below it.
    RandomEntry { rolled: f32, entry: Option<usize> },
}

/// Calls `visit` for every node that one play of the root nodes `roots` reaches, a node before its children. `rand01`
/// draws from [0, 1) for each Random node.
pub fn walk(
    package: &EffectsEcPackage,
    roots: &[u32],
    context: &ResolveContext,
    rand01: &mut dyn FnMut() -> f32,
    visit: &mut dyn FnMut(NodeVisit<'_>),
) {
    let mut walker = Walker { package, context, rand01, visit };
    for (index, &node) in roots.iter().enumerate() {
        walker.node(node, &index.to_string(), 0);
    }
}

struct Walker<'w> {
    package: &'w EffectsEcPackage,
    context: &'w ResolveContext,
    rand01: &'w mut dyn FnMut() -> f32,
    visit: &'w mut dyn FnMut(NodeVisit<'_>),
}

impl Walker<'_> {
    /// `depth` is the number of nodes above this one.
    fn node(&mut self, node: u32, path: &str, depth: usize) {
        let package = self.package;
        let setting = self.context.detail_level;
        let hue = self.context.hue;
        // The choice, the children and what the choice adds to their path.
        let (choice, children, branch) = match package.node(node) {
            EffectNode::Particle(particle) => {
                let left_out = particle.attach_mode == PARTICLE_ATTACH_PROJECTILE_ONLY && self.context.standing_item;
                let outcome =
                    if left_out { NodeOutcome::ProjectileOnly(particle) } else { NodeOutcome::Plays(particle) };
                return (self.visit)(NodeVisit { node, path, outcome });
            }
            EffectNode::Sound { .. } | EffectNode::Earthquake { .. } | EffectNode::PositionOffset { .. } => {
                return (self.visit)(NodeVisit { node, path, outcome: NodeOutcome::NotDrawn });
            }
            EffectNode::RoundRobin { children } => {
                (NodeChoice::FirstOfRoundRobin, &children[..children.len().min(1)], String::new())
            }
            EffectNode::Wait { children, .. } => (NodeChoice::FirstPlayOfWait, children, String::new()),
            EffectNode::UserPreference { children, .. } => (NodeChoice::UserPreference, children, String::new()),
            // Levels ascend by key.
            EffectNode::Lod { levels } => match levels.iter().rev().find(|level| level.key <= setting) {
                Some(level) => (
                    NodeChoice::Level(Some(level.key)),
                    package.list(level.list_first, level.list_count),
                    format!("/level {}", level.key),
                ),
                None => (NodeChoice::Level(None), Default::default(), String::new()),
            },
            EffectNode::PropertyFlag { property_mode: false, .. } => {
                (NodeChoice::FlagMask, Default::default(), String::new())
            }
            EffectNode::PropertyFlag { property, default_children, cases, .. } => {
                let of_hue = property == PROPERTY_FLAG_OBJECT_HUE;
                match cases.iter().find(|case| of_hue && case.key == hue) {
                    Some(case) => {
                        (NodeChoice::HueCase, package.list(case.list_first, case.list_count), format!("/case {hue}"))
                    }
                    None => {
                        let choice = if of_hue { NodeChoice::HueDefault } else { NodeChoice::OtherProperty(property) };
                        (choice, default_children, "/default".to_owned())
                    }
                }
            }
            EffectNode::Random { entries } => {
                let rolled = (self.rand01)() * RANDOM_WEIGHT_TOTAL;
                let mut left = rolled;
                let entry = entries.iter().position(|entry| {
                    let hit = left < entry.weight();
                    left -= entry.weight();
                    hit
                });
                let choice = NodeChoice::RandomEntry { rolled, entry };
                match entry {
                    Some(index) => {
                        let list = entries[index];
                        (choice, package.list(list.list_first, list.list_count), format!("/entry {index}"))
                    }
                    None => (choice, Default::default(), String::new()),
                }
            }
        };
        (self.visit)(NodeVisit { node, path, outcome: NodeOutcome::Chose { choice, children } });
        let list_path = format!("{path}{branch}");
        if depth + 1 >= MAX_EFFECT_NESTING_DEPTH {
            if !children.is_empty() {
                (self.visit)(NodeVisit { node, path: &list_path, outcome: NodeOutcome::TooDeep });
            }
            return;
        }
        for (index, &child) in children.iter().enumerate() {
            self.node(child, &format!("{list_path}/{index}"), depth + 1);
        }
    }
}

/// The hues for which a node that one play of the root nodes `roots` reaches has a case, in ascending order. With any
/// other hue the play is the same.
pub fn hue_cases(package: &EffectsEcPackage, roots: &[u32], context: &ResolveContext) -> Vec<u32> {
    let mut hues = Vec::new();
    walk(package, roots, context, &mut || 0.0, &mut |visit| {
        if let EffectNode::PropertyFlag { property_mode: true, property: PROPERTY_FLAG_OBJECT_HUE, cases, .. } =
            package.node(visit.node)
        {
            hues.extend(cases.iter().map(|case| case.key));
        }
    });
    hues.sort_unstable();
    hues.dedup();
    hues
}

/// The parts that one play of the root nodes `roots` draws: the particles whose system has a payload. The others name a
/// system that the client lacks or cannot compile, and it plays nothing for them either. A Random node plays its first
/// entry.
pub fn resolve(package: &EffectsEcPackage, roots: &[u32], context: &ResolveContext) -> Vec<EffectPart> {
    let mut parts = Vec::new();
    walk(package, roots, context, &mut || 0.0, &mut |visit| {
        if let NodeOutcome::Plays(particle) = visit.outcome {
            parts.extend(EffectPart::of(package, &particle, context.hue));
        }
    });
    parts
}

/// What a simulation depends on: particles with equal keys can share one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct VariantKey {
    /// Index of the system in the package.
    pub system: u32,
    /// Bits of the `f32`s, which have no equality to hash by.
    pub(crate) scale: u32,
    pub(crate) duration: u32,
    pub looping: bool,
    /// Plays as the client's hued class ([`HueMode::Hued`]).
    pub hued: bool,
}

impl VariantKey {
    /// The definition's scale; its sign has no effect.
    pub fn scale(self) -> f32 {
        f32::from_bits(self.scale)
    }

    /// The definition's duration in seconds, 0 for none.
    pub fn duration(self) -> f32 {
        f32::from_bits(self.duration)
    }
}

/// A simulation at its place on what the effect is attached to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EffectPart {
    pub variant: VariantKey,
    /// Cells east.
    pub offset_x: f32,
    /// Cells south.
    pub offset_y: f32,
    /// Up on the client's view, in the units of [`particle_sim::effect::CAMERA_OFFSET_FACTOR`].
    pub camera_offset: f32,
    /// Attach mode 2: the flying item itself, as a boomerang or an eagle ([`ResolveContext::standing_item`]).
    pub projectile_only: bool,
}

impl EffectPart {
    /// `None` for a particle without a system that can be drawn.
    fn of(package: &EffectsEcPackage, particle: &ParticleNode, hue: u32) -> Option<Self> {
        let system = particle.system.filter(|&system| package.system(system).has_payload())?;
        let chaos = package.system(system).kind == SYSTEM_KIND_CHAOS;
        Some(Self {
            variant: VariantKey {
                system,
                scale: particle.scale.to_bits(),
                duration: particle.duration.to_bits(),
                looping: particle.looping,
                hued: hue_mode(chaos, particle.hued, hue) == HueMode::Hued,
            },
            offset_x: particle.offset_x,
            offset_y: particle.offset_y,
            camera_offset: particle.camera_offset,
            projectile_only: particle.attach_mode == PARTICLE_ATTACH_PROJECTILE_ONLY,
        })
    }

    /// Its offset right and up on the client's view, in effect units.
    pub fn view_offset(&self) -> [f32; 2] {
        let params = ParticleEffectParams {
            offset_x: self.offset_x,
            offset_y: self.offset_y,
            camera_offset: self.camera_offset,
            ..ParticleEffectParams::default()
        };
        let camera = default_camera();
        let offset = params.node_offset(&EffectPlacement::seen_by(Vec3::ZERO, &camera));
        [offset.dot(camera.right), offset.dot(camera.up)]
    }
}

#[cfg(test)]
mod tests {
    use particle_sim::effect::CAMERA_OFFSET_FACTOR;

    use super::*;
    use crate::test_package::{self, CASE_HUE, TestPackage, ids, systems};

    fn package() -> std::sync::Arc<EffectsEcPackage> {
        test_package::open(TestPackage::standard()).0
    }

    fn played(roots: Option<&[u32]>, package: &EffectsEcPackage, context: &ResolveContext) -> Vec<u32> {
        resolve(package, roots.unwrap(), context).iter().map(|part| part.variant.system).collect()
    }

    #[test]
    fn the_hue_picks_the_property_flag_case() {
        let package = package();
        let roots = package.collection_roots(ids::HUE_SWITCH);
        let of_hue = |hue: u32| ResolveContext { hue, ..Default::default() };
        assert_eq!(played(roots, &package, &of_hue(NO_HUE)), [systems::SPARK]);
        assert_eq!(played(roots, &package, &of_hue(CASE_HUE)), [systems::SMOKE]);
        assert!(resolve(&package, roots.unwrap(), &of_hue(CASE_HUE))[0].variant.hued);
        assert!(played(roots, &package, &of_hue(CASE_HUE + 1)).is_empty(), "the default child is a sound");
        assert_eq!(hue_cases(&package, roots.unwrap(), &ResolveContext::default()), [NO_HUE, CASE_HUE]);
        let plain = package.collection_roots(ids::PLAIN).unwrap();
        assert!(hue_cases(&package, plain, &ResolveContext::default()).is_empty());
    }

    #[test]
    fn a_standing_item_leaves_out_attach_mode_2() {
        let package = package();
        let roots = package.tileart_roots(ids::TILE);
        assert_eq!(played(roots, &package, &ResolveContext::default()), [systems::MESH, systems::SPARK]);
        let standing = ResolveContext { standing_item: true, ..Default::default() };
        assert_eq!(played(roots, &package, &standing), [systems::SPARK]);
    }

    #[test]
    fn lod_takes_the_level_of_the_setting() {
        let package = package();
        let roots = package.collection_roots(ids::CHOICES).unwrap();
        // The node lists a level 1 and a level 3.
        for (detail_level, expected) in [(0, None), (1, Some(1)), (2, Some(1)), (3, Some(3)), (4, Some(3))] {
            let mut level = None;
            let context = ResolveContext { detail_level, ..Default::default() };
            walk(&package, roots, &context, &mut || 0.0, &mut |visit| {
                if let NodeOutcome::Chose { choice: NodeChoice::Level(taken), .. } = visit.outcome {
                    level = Some(taken);
                }
            });
            assert_eq!(level, Some(expected), "detail level {detail_level}");
        }
    }

    #[test]
    fn a_random_node_plays_the_entry_its_draw_falls_on() {
        let package = package();
        let roots = package.collection_roots(ids::CHOICES).unwrap();
        // One entry holds the whole weight: every draw below 1 falls on it, a draw of 1 on none.
        for (draw, expected) in [(0.0, Some(0)), (0.99, Some(0)), (1.0, None)] {
            let mut taken = None;
            walk(&package, roots, &ResolveContext::default(), &mut || draw, &mut |visit| {
                if let NodeOutcome::Chose { choice: NodeChoice::RandomEntry { entry, .. }, children } = visit.outcome {
                    taken = Some(entry);
                    assert_eq!(children.is_empty(), entry.is_none());
                }
            });
            assert_eq!(taken, Some(expected), "draw {draw}");
        }
    }

    #[test]
    fn a_particle_without_a_payload_draws_nothing() {
        let package = package();
        // The list holds a spark, a system the client lacks, a sound and a particle that names no system.
        let roots = package.collection_roots(ids::PLAIN);
        assert_eq!(played(roots, &package, &ResolveContext::default()), [systems::SPARK]);
    }

    #[test]
    fn a_list_that_holds_itself_ends() {
        let package = package();
        let (mut nodes, mut too_deep) = (0, 0);
        let roots = package.collection_roots(ids::CYCLE).unwrap();
        walk(&package, roots, &ResolveContext::default(), &mut || 0.0, &mut |visit| match visit.outcome {
            NodeOutcome::TooDeep => too_deep += 1,
            _ => nodes += 1,
        });
        assert_eq!((nodes, too_deep), (MAX_EFFECT_NESTING_DEPTH, 1));
    }

    #[test]
    fn offsets_follow_the_cells_on_the_clients_view() {
        let variant = VariantKey { system: 0, scale: 0, duration: 0, looping: false, hued: false };
        let offset = |offset_x: f32, offset_y: f32, camera_offset: f32| {
            EffectPart { variant, offset_x, offset_y, camera_offset, projectile_only: false }.view_offset()
        };
        let [right, up] = offset(1.0, 0.0, 0.0);
        assert!(right > 0.0 && up < 0.0, "east lies right and down: {right}, {up}");
        let [right, up] = offset(0.0, 1.0, 0.0);
        assert!(right < 0.0 && up < 0.0, "south lies left and down: {right}, {up}");
        let [right, up] = offset(0.0, 0.0, 10.0);
        assert!(right.abs() < f32::EPSILON && (up - 10.0 * CAMERA_OFFSET_FACTOR).abs() < 1e-5, "{right}, {up}");
    }
}
