//! The land's static lights: the `LAND_STATIC_LIGHT_MAX` collected static lights (`RenderStaticLightInstances`) the
//! land material's uniform holds, those that score best around the player, and the index of map cells that lets the
//! choice score only the lights that can be among them.

use super::mesh_material::{LandStaticLightUniform, LAND_STATIC_LIGHT_MAX};
use crate::render::lighting::static_lights::StaticLightInstance;
use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use std::cmp::{Ordering, Reverse};
use std::collections::BinaryHeap;
use std::ops::Range;

/// The side of the index's cells in world units (tiles). A selection bounds every cell and scores the lights of the
/// cells that can beat the lights it has: of 27,000 lights spread as towns over 1,100 x 600 tiles, a selection took
/// about 30 times less than scoring them all with cells of 16 tiles, up to 2.2 times longer with 8 (more cells) and up
/// to 3 times with 32 and 64 (more lights a cell in dense towns). In the app the index skips less: Enhanced at zoom 25
/// in Britain (27,025 lights) takes 155 µs a selection instead of 660 (2026-12-11).
const LAND_STATIC_LIGHT_CELL_SIDE: f32 = 16.0;

/// The static lights by map cell, made when they change (`LandStaticLightState` in terrain.rs): each cell bounds the
/// score of its lights (`LandStaticLightCell::score_bound`), so the selection skips the cells that cannot beat the
/// `LAND_STATIC_LIGHT_MAX`th light it has.
#[derive(Default)]
pub struct LandStaticLightIndex {
    /// The cells that hold lights.
    cells: Vec<LandStaticLightCell>,
    /// The lights' indices, a cell's after another's (`LandStaticLightCell::lights`).
    lights: Vec<usize>,
    /// The lights whose place or strength is not finite, which no bound holds: every selection scores them.
    unplaced: Vec<usize>,
    /// How many lights it was made from.
    light_count: usize,
}

struct LandStaticLightCell {
    /// The least and greatest place of its lights (world x and z).
    min: Vec2,
    max: Vec2,
    /// Its strongest light's strength (`land_static_light_strength`).
    strength: f32,
    /// Its lights in `LandStaticLightIndex::lights`.
    lights: Range<usize>,
}

impl LandStaticLightIndex {
    pub fn new(lights: &[StaticLightInstance]) -> Self {
        let mut cell_at = HashMap::<IVec2, usize>::new();
        let mut cells = Vec::<LandStaticLightCell>::new();
        let mut light_cells = Vec::with_capacity(lights.len());
        let mut unplaced = Vec::new();
        for (light_index, light) in lights.iter().enumerate() {
            // A dark light lights no land: no selection scores it.
            if !light.lights_around() {
                light_cells.push(None);
                continue;
            }
            let place = Vec2::new(light.world_x, light.world_z);
            let strength = land_static_light_strength(light);
            if !place.is_finite() || !strength.is_finite() {
                unplaced.push(light_index);
                light_cells.push(None);
                continue;
            }
            // The ranges count the cell's lights until they are laid out below.
            let cell_key = (place / LAND_STATIC_LIGHT_CELL_SIDE).floor().as_ivec2();
            let cell_index = *cell_at.entry(cell_key).or_insert_with(|| {
                cells.push(LandStaticLightCell { min: place, max: place, strength, lights: 0..0 });
                cells.len() - 1
            });
            let cell = &mut cells[cell_index];
            cell.min = cell.min.min(place);
            cell.max = cell.max.max(place);
            cell.strength = cell.strength.max(strength);
            cell.lights.end += 1;
            light_cells.push(Some(cell_index));
        }
        let mut start = 0;
        for cell in &mut cells {
            let count = cell.lights.end;
            cell.lights = start..start;
            start += count;
        }
        let mut cell_lights = vec![0; start];
        for (light_index, cell_index) in light_cells.into_iter().enumerate() {
            if let Some(cell_index) = cell_index {
                let cell = &mut cells[cell_index];
                cell_lights[cell.lights.end] = light_index;
                cell.lights.end += 1;
            }
        }
        Self { cells, lights: cell_lights, unplaced, light_count: lights.len() }
    }
}

impl LandStaticLightCell {
    /// The highest selection score a light of the cell can have (`land_static_light_selection_score`): the strongest
    /// light's strength at the cell's nearest point to the focus. The score rises with the strength and falls with the
    /// distance, and so does it computed in `f32`, every step rounding monotonically: no light's score is above it.
    fn score_bound(&self, focus_xz: Option<Vec2>) -> f32 {
        let Some(focus_xz) = focus_xz else {
            return self.strength;
        };
        let nearest = focus_xz.clamp(self.min, self.max);
        land_static_light_score(self.strength, land_static_light_distance_sq(nearest, focus_xz))
    }
}

/// An `f32` ordered as `total_cmp` orders it, as the selection orders scores.
#[derive(Clone, Copy)]
struct TotalOrder(f32);

impl PartialEq for TotalOrder {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for TotalOrder {}

impl PartialOrd for TotalOrder {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for TotalOrder {
    fn cmp(&self, other: &Self) -> Ordering {
        self.0.total_cmp(&other.0)
    }
}

/// The lights a selection scored, and the `LAND_STATIC_LIGHT_MAX` best scores among them, the least on top.
#[derive(Default)]
struct LandStaticLightRanking {
    ranked: Vec<(f32, usize)>,
    best_scores: BinaryHeap<Reverse<TotalOrder>>,
}

impl LandStaticLightRanking {
    fn score(&mut self, lights: &[StaticLightInstance], light_index: usize, focus_xz: Option<Vec2>) {
        let score = land_static_light_selection_score(&lights[light_index], focus_xz);
        self.ranked.push((score, light_index));
        if self.best_scores.len() < LAND_STATIC_LIGHT_MAX {
            self.best_scores.push(Reverse(TotalOrder(score)));
        } else if let Some(mut least) = self.best_scores.peek_mut().filter(|least| TotalOrder(score) > least.0) {
            *least = Reverse(TotalOrder(score));
        }
    }

    /// Whether `LAND_STATIC_LIGHT_MAX` lights scored already beat every light whose score is at most `bound`.
    fn excludes(&self, bound: f32) -> bool {
        self.best_scores.len() == LAND_STATIC_LIGHT_MAX
            && self.best_scores.peek().is_some_and(|Reverse(least)| TotalOrder(bound) < *least)
    }
}

/// The indices of the `LAND_STATIC_LIGHT_MAX` lights of `lights` the land catches, best first: the highest selection
/// scores, ties in tile order (`land_static_light_tile_order`), then in the lights' order. `index` is `lights`' own.
/// The lights are scored cell by cell, the highest bound first, until the next cell's bound is below the
/// `LAND_STATIC_LIGHT_MAX`th score found: the lights left can only follow those. Only the chosen are sorted.
pub fn select_land_static_lights(
    lights: &[StaticLightInstance],
    index: &LandStaticLightIndex,
    focus_xz: Option<Vec2>,
) -> Vec<usize> {
    debug_assert_eq!(index.light_count, lights.len(), "the index of other lights");
    let mut ranking = LandStaticLightRanking::default();
    for &light_index in &index.unplaced {
        ranking.score(lights, light_index, focus_xz);
    }
    // With the focus at NaN every score is a NaN, which no bound orders: every cell is scored.
    let bounded = !focus_xz.is_some_and(Vec2::is_nan);
    let mut cells = index
        .cells
        .iter()
        .enumerate()
        .map(|(cell_index, cell)| (TotalOrder(cell.score_bound(focus_xz)), cell_index))
        .collect::<BinaryHeap<_>>();
    while let Some((TotalOrder(bound), cell_index)) = cells.pop() {
        if bounded && ranking.excludes(bound) {
            break;
        }
        for &light_index in &index.lights[index.cells[cell_index].lights.clone()] {
            ranking.score(lights, light_index, focus_xz);
        }
    }

    let mut ranked = ranking.ranked;
    // The index last makes the order total: the chosen are those a stable sort of all would put first.
    let order = |a: &(f32, usize), b: &(f32, usize)| {
        b.0.total_cmp(&a.0)
            .then_with(|| land_static_light_tile_order(&lights[a.1], &lights[b.1]))
            .then_with(|| a.1.cmp(&b.1))
    };
    if ranked.len() > LAND_STATIC_LIGHT_MAX {
        ranked.select_nth_unstable_by(LAND_STATIC_LIGHT_MAX - 1, order);
        ranked.truncate(LAND_STATIC_LIGHT_MAX);
    }
    ranked.sort_unstable_by(order);
    ranked.into_iter().map(|(_, light_index)| light_index).collect()
}

/// The land material's static light uniform: the lights `select_land_static_lights` chooses around `focus_xz`, in tile
/// order rather than best first. The land shader sums them, so the order changes only the sum's rounding, and the
/// uniform's bytes change only when the chosen lights do: only then is the material modified (terrain.rs
/// `sys_update_shared_land_material`).
pub fn build_land_static_light_uniform(
    lights: &[StaticLightInstance],
    index: &LandStaticLightIndex,
    focus_xz: Option<Vec2>,
) -> LandStaticLightUniform {
    let mut uniform = LandStaticLightUniform::default();
    let mut selected_lights = select_land_static_lights(lights, index, focus_xz);
    selected_lights.sort_unstable_by(|&a, &b| land_static_light_tile_order(&lights[a], &lights[b]).then(a.cmp(&b)));
    let light_count = selected_lights.len();
    for ((dst, color_dst), light) in uniform
        .lights
        .iter_mut()
        .zip(uniform.colors.iter_mut())
        .zip(selected_lights.into_iter().map(|light_index| &lights[light_index]))
    {
        let radius = land_static_light_radius(light);
        *dst = Vec4::new(light.world_x, light.world_y, light.world_z, radius);
        *color_dst = Vec4::new(light.color_rgb[0], light.color_rgb[1], light.color_rgb[2], 0.0);
    }
    uniform.params = UVec4::new(light_count as u32, 0, 0, 0);
    uniform
}

/// The order of two static lights' tiles, the selection's order among lights of equal scores and the uniform's: the
/// lower tile y, x and z first, then graphic, light and hue.
fn land_static_light_tile_order(a: &StaticLightInstance, b: &StaticLightInstance) -> Ordering {
    a.key
        .tile_y
        .cmp(&b.key.tile_y)
        .then_with(|| a.key.tile_x.cmp(&b.key.tile_x))
        .then_with(|| a.key.z.cmp(&b.key.z))
        .then_with(|| a.key.graphic.cmp(&b.key.graphic))
        .then_with(|| a.key.light_id.cmp(&b.key.light_id))
        .then_with(|| a.key.hue_id.cmp(&b.key.hue_id))
}

fn land_static_light_radius(light: &StaticLightInstance) -> f32 {
    light.width_world.max(light.height_world).max(1.0) * 0.62 + 1.25
}

/// A light's strength: its radius squared.
fn land_static_light_strength(light: &StaticLightInstance) -> f32 {
    let radius = land_static_light_radius(light);
    radius * radius
}

fn land_static_light_distance_sq(place: Vec2, focus_xz: Vec2) -> f32 {
    let dx = place.x - focus_xz.x;
    let dz = place.y - focus_xz.y;
    dx * dx + dz * dz
}

/// The selection score of a light of strength `strength` at `distance_sq` from the focus.
fn land_static_light_score(strength: f32, distance_sq: f32) -> f32 {
    strength / (1.0 + distance_sq / strength.max(1.0))
}

fn land_static_light_selection_score(light: &StaticLightInstance, focus_xz: Option<Vec2>) -> f32 {
    let strength = land_static_light_strength(light);
    let Some(focus_xz) = focus_xz else {
        return strength;
    };
    land_static_light_score(strength, land_static_light_distance_sq(Vec2::new(light.world_x, light.world_z), focus_xz))
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::render::lighting::static_lights::StaticLightKey;

    pub(in crate::render::terrain) fn test_light(tile_x: u32, tile_y: u32, width_world: f32) -> StaticLightInstance {
        StaticLightInstance {
            key: StaticLightKey {
                map_id: 0,
                tile_x,
                tile_y,
                z: 0,
                graphic: tile_x as u16,
                light_id: tile_x,
                hue_id: 0,
                placed: None,
            },
            light_id: tile_x,
            hue_id: 0,
            color_rgb: [1.0, 0.72, 0.42],
            intensity: crate::world::placed::NEUTRAL_LIGHT_INTENSITY,
            world_x: tile_x as f32,
            world_z: tile_y as f32,
            world_y: 0.0,
            width_world,
            height_world: width_world,
            ceiling: None,
            cave_outside: false,
            dark: false,
        }
    }

    fn uniform_of(lights: &[StaticLightInstance], focus_xz: Option<Vec2>) -> LandStaticLightUniform {
        build_land_static_light_uniform(lights, &LandStaticLightIndex::new(lights), focus_xz)
    }

    /// A dark light lights no land: it takes no place among the land's lights, however near and large.
    #[test]
    fn a_dark_light_lights_no_land() {
        const LIT_X: u32 = 5;
        let dark = StaticLightInstance { dark: true, ..test_light(0, 0, 8.0) };
        let uniform = uniform_of(&[dark, test_light(LIT_X, 0, 1.0)], Some(Vec2::ZERO));
        assert_eq!(uniform.params.x, 1);
        assert_eq!(uniform.lights[0].x, LIT_X as f32);
    }

    #[test]
    fn land_static_light_uniform_prefers_near_focus_lights() {
        let mut lights = vec![test_light(1000, 1000, 1.0)];
        for i in 0..LAND_STATIC_LIGHT_MAX {
            lights.push(test_light(i as u32, 0, 1.0));
        }

        let uniform = uniform_of(&lights, Some(Vec2::ZERO));

        assert_eq!(uniform.params.x, LAND_STATIC_LIGHT_MAX as u32);
        assert!(
            uniform
                .lights
                .iter()
                .take(uniform.params.x as usize)
                .all(|light| light.x < 1000.0)
        );
    }

    #[test]
    fn land_static_light_uniform_without_focus_prefers_stronger_lights() {
        let mut lights = (0..LAND_STATIC_LIGHT_MAX)
            .map(|i| test_light(i as u32, 0, 1.0))
            .collect::<Vec<_>>();
        lights.push(test_light(1000, 1000, 8.0));

        let uniform = uniform_of(&lights, None);

        assert_eq!(uniform.params.x, LAND_STATIC_LIGHT_MAX as u32);
        assert!(
            uniform
                .lights
                .iter()
                .take(uniform.params.x as usize)
                .any(|light| light.x == 1000.0)
        );
    }

    /// The selection as it was made until 2026-12-10, the reference of the one made now: every light scored as then
    /// and sorted (a stable sort), both lights scored in each comparison. The indices of the first
    /// `LAND_STATIC_LIGHT_MAX`, best first.
    fn reference_land_static_light_selection(lights: &[StaticLightInstance], focus_xz: Option<Vec2>) -> Vec<usize> {
        let score = |light: &StaticLightInstance| {
            let radius = light.width_world.max(light.height_world).max(1.0) * 0.62 + 1.25;
            let strength = radius * radius;
            let Some(focus_xz) = focus_xz else {
                return strength;
            };
            let dx = light.world_x - focus_xz.x;
            let dz = light.world_z - focus_xz.y;
            let distance_sq = dx * dx + dz * dz;
            strength / (1.0 + distance_sq / strength.max(1.0))
        };
        let mut selected = (0..lights.len()).collect::<Vec<_>>();
        selected.sort_by(|&a, &b| {
            let (a, b) = (&lights[a], &lights[b]);
            score(b)
                .total_cmp(&score(a))
                .then_with(|| a.key.tile_y.cmp(&b.key.tile_y))
                .then_with(|| a.key.tile_x.cmp(&b.key.tile_x))
                .then_with(|| a.key.z.cmp(&b.key.z))
                .then_with(|| a.key.graphic.cmp(&b.key.graphic))
                .then_with(|| a.key.light_id.cmp(&b.key.light_id))
                .then_with(|| a.key.hue_id.cmp(&b.key.hue_id))
        });
        selected.truncate(LAND_STATIC_LIGHT_MAX);
        selected
    }

    /// The uniform of the reference selection, its lights in tile order (a stable sort of the lights' order).
    pub(in crate::render::terrain) fn reference_land_static_light_uniform(lights: &[StaticLightInstance],
        focus_xz: Option<Vec2>) -> LandStaticLightUniform {
        let mut uniform = LandStaticLightUniform::default();
        let mut selected = reference_land_static_light_selection(lights, focus_xz);
        selected.sort();
        selected.sort_by(|&a, &b| {
            let (a, b) = (&lights[a].key, &lights[b].key);
            (a.tile_y, a.tile_x, a.z, a.graphic, a.light_id, a.hue_id)
                .cmp(&(b.tile_y, b.tile_x, b.z, b.graphic, b.light_id, b.hue_id))
        });
        for ((dst, color_dst), light) in uniform.lights.iter_mut().zip(uniform.colors.iter_mut())
            .zip(selected.iter().map(|&light_index| &lights[light_index])) {
            let radius = light.width_world.max(light.height_world).max(1.0) * 0.62 + 1.25;
            *dst = Vec4::new(light.world_x, light.world_y, light.world_z, radius);
            *color_dst = Vec4::new(light.color_rgb[0], light.color_rgb[1], light.color_rgb[2], 0.0);
        }
        uniform.params = UVec4::new(selected.len() as u32, 0, 0, 0);
        uniform
    }

    /// The uniform's bytes, which `PartialEq` would not tell apart for a NaN or a signed zero.
    pub(in crate::render::terrain) fn uniform_bytes(uniform: &LandStaticLightUniform) -> Vec<u8> {
        bytemuck::bytes_of(uniform).to_vec()
    }

    /// Checks the selection and the uniform of `lights` around each focus against the reference's.
    fn check_against_reference(lights: &[StaticLightInstance], foci: &[Option<Vec2>], case: &str) {
        let index = LandStaticLightIndex::new(lights);
        for &focus in foci {
            assert_eq!(select_land_static_lights(lights, &index, focus),
                reference_land_static_light_selection(lights, focus), "{case}: {} lights, focus {focus:?}",
                lights.len());
            assert_eq!(uniform_bytes(&build_land_static_light_uniform(lights, &index, focus)),
                uniform_bytes(&reference_land_static_light_uniform(lights, focus)),
                "{case}: {} lights, focus {focus:?}", lights.len());
        }
    }

    /// A fixed sequence (xorshift), so that a failure repeats: the next number below `bound`.
    struct Sequence(u64);

    impl Sequence {
        fn next(&mut self, bound: u32) -> u32 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 % u64::from(bound)) as u32
        }
    }

    const COUNTS: [usize; 8] = [0, 1, LAND_STATIC_LIGHT_MAX - 1, LAND_STATIC_LIGHT_MAX, LAND_STATIC_LIGHT_MAX + 1,
        3 * LAND_STATIC_LIGHT_MAX, 500, 5000];

    /// The selection takes the lights a full sort put first, in its order, and the uniform holds them in tile order,
    /// bit for bit: lights in few tiles, with few sizes, graphics, lights and hues, so that scores and keys tie, and
    /// lights alike in all the order reads (their map and colour aside), which keep the order they came in; with and
    /// without a focus, fewer lights than the uniform holds, as many, and many more, one placed at NaN.
    #[test]
    fn the_land_static_light_selection_is_the_full_sorts() {
        const CELLS: u32 = 6;
        const WIDTHS: [f32; 4] = [1.0, 2.0, 2.0, 8.0];
        const FOCI: [Option<Vec2>; 4] = [None, Some(Vec2::ZERO), Some(Vec2::new(2.5, 3.5)), Some(Vec2::new(3.0, 3.0))];
        let mut sequence = Sequence(0x2545_f491_4f6c_dd1d);
        for count in COUNTS {
            let mut lights = (0..count).map(|i| {
                let width = WIDTHS[sequence.next(WIDTHS.len() as u32) as usize];
                let mut light = test_light(sequence.next(CELLS), 0, width);
                light.key.tile_y = sequence.next(CELLS);
                light.world_z = light.key.tile_y as f32;
                light.key.graphic = sequence.next(2) as u16;
                light.key.light_id = sequence.next(2);
                light.key.hue_id = sequence.next(2) as u16;
                light.key.map_id = sequence.next(2);
                light.color_rgb = [i as f32, 0.0, 0.0];
                light
            }).collect::<Vec<_>>();
            if count > LAND_STATIC_LIGHT_MAX {
                lights[count / 2].world_x = f32::NAN;
            }
            check_against_reference(&lights, &FOCI, "few tiles");
        }
    }

    /// The same over many of the index's cells: lights at random places of a wide square, negative ones too, of sizes
    /// from a tile to a hall's, a few at an infinite or NaN place or size; the focus inside, outside, on a cell's
    /// corner, far away, infinite and NaN.
    #[test]
    fn the_land_static_light_selection_over_many_cells_is_the_full_sorts() {
        const SPAN_QUARTERS: u32 = 4 * 120;
        const QUARTER: f32 = 0.25;
        const ORIGIN: f32 = -20.0;
        const KEY_TILES: u32 = 4;
        const WIDTHS: [f32; 6] = [1.0, 2.0, 2.0, 3.5, 8.0, 40.0];
        const FOCI: [Option<Vec2>; 12] = [None, Some(Vec2::ZERO), Some(Vec2::new(37.3, 61.9)),
            Some(Vec2::splat(LAND_STATIC_LIGHT_CELL_SIDE)), Some(Vec2::new(-19.75, 99.5)),
            Some(Vec2::new(-200.0, 30.0)), Some(Vec2::new(1.0e6, -1.0e6)), Some(Vec2::new(f32::INFINITY, 0.0)),
            Some(Vec2::new(0.0, f32::NEG_INFINITY)), Some(Vec2::new(f32::NAN, 0.0)), Some(Vec2::new(55.5, f32::NAN)),
            Some(Vec2::new(-0.0, 0.0))];
        let mut sequence = Sequence(0x9e37_79b9_7f4a_7c15);
        for count in COUNTS {
            let mut lights = (0..count).map(|i| {
                let mut light = test_light(sequence.next(KEY_TILES), sequence.next(KEY_TILES),
                    WIDTHS[sequence.next(WIDTHS.len() as u32) as usize]);
                light.world_x = ORIGIN + sequence.next(SPAN_QUARTERS) as f32 * QUARTER;
                light.world_z = ORIGIN + sequence.next(SPAN_QUARTERS) as f32 * QUARTER;
                light.key.z = sequence.next(2) as i16;
                light.key.graphic = sequence.next(2) as u16;
                light.key.light_id = sequence.next(2);
                light.color_rgb = [i as f32, 0.0, 0.0];
                light
            }).collect::<Vec<_>>();
            if count > LAND_STATIC_LIGHT_MAX {
                lights[count / 2].world_x = f32::NAN;
                lights[count / 3].world_z = f32::INFINITY;
                lights[count / 4].width_world = f32::INFINITY;
                lights[count / 5].width_world = f32::NAN;
                lights[count / 5].height_world = f32::NAN;
                lights[count / 6].world_x = f32::NEG_INFINITY;
                lights[count / 6].width_world = f32::INFINITY;
            }
            check_against_reference(&lights, &FOCI, "many cells");
        }
    }

    /// Lights of one strength on rings around a cell's corner: each ring's lights score alike, in the four cells, and
    /// the 16th place falls within the second ring, which the tile order splits, then the lights' order among
    /// duplicates; a strong light far away beats them, which its cell's bound must not skip.
    #[test]
    fn the_land_static_light_selection_splits_ties_across_cells_as_the_full_sort() {
        // Offsets with equal squared lengths: 25 (12 of them), 50 (12) and 65 (16).
        const RINGS: [&[(i32, i32)]; 3] = [
            &[(5, 0), (-5, 0), (0, 5), (0, -5), (3, 4), (-3, 4), (3, -4), (-3, -4), (4, 3), (-4, 3), (4, -3), (-4, -3)],
            &[(5, 5), (-5, 5), (5, -5), (-5, -5), (1, 7), (-1, 7), (1, -7), (-1, -7), (7, 1), (-7, 1), (7, -1),
                (-7, -1)],
            &[(1, 8), (-1, 8), (1, -8), (-1, -8), (8, 1), (-8, 1), (8, -1), (-8, -1), (4, 7), (-4, 7), (4, -7),
                (-4, -7), (7, 4), (-7, 4), (7, -4), (-7, -4)],
        ];
        const SECOND_RING_DISTANCE_SQ: f32 = 50.0;
        const CORNER: u32 = 2 * LAND_STATIC_LIGHT_CELL_SIDE as u32;
        const FAR: u32 = 10 * CORNER;
        const FAR_WIDTH: f32 = 30.0;
        let mut lights = RINGS.iter().rev().flat_map(|ring| ring.iter()).map(|&(dx, dz)| {
            test_light((CORNER as i32 + dx) as u32, (CORNER as i32 + dz) as u32, 2.0)
        }).collect::<Vec<_>>();
        // Duplicates of the second ring's lights, which only the lights' order tells apart.
        let duplicates = lights.iter().filter(|light| {
            let (dx, dz) = (light.world_x - CORNER as f32, light.world_z - CORNER as f32);
            dx * dx + dz * dz == SECOND_RING_DISTANCE_SQ
        }).copied().collect::<Vec<_>>();
        lights.extend(duplicates);
        lights.push(test_light(FAR, FAR, FAR_WIDTH));
        let corner = Vec2::splat(CORNER as f32);
        check_against_reference(&lights, &[Some(corner), Some(corner + Vec2::new(0.0, 0.5)), None], "rings");
    }

    /// Whatever the focus, the uniform of no more lights than it holds is the same, bit for bit.
    #[test]
    fn the_land_static_light_uniform_keeps_its_bytes_while_the_chosen_lights_stay() {
        let lights =
            (0..LAND_STATIC_LIGHT_MAX as u32).map(|i| test_light(i, i % 3, 1.0 + i as f32)).collect::<Vec<_>>();
        let first = uniform_bytes(&uniform_of(&lights, Some(Vec2::ZERO)));
        for focus in [None, Some(Vec2::new(15.0, 2.0)), Some(Vec2::new(7.5, -40.0))] {
            assert_eq!(uniform_bytes(&uniform_of(&lights, focus)), first, "focus {focus:?}");
        }
    }
}
