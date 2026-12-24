//! Repairs the painted pictures that stand in for an effect (`effect_stand_ins`), so that they join one another and
//! blend into the land they lie on.
//!
//! As the client stores them, each tile of a fall has its own light and shade and a hard, ragged side, so a fall of
//! many shows as scales; its colour is not that of the water or lava it comes from; and the swamp's ripples are opaque
//! diamonds. The client never draws them so, as its effects cover them. Repaired here, once for all styles:
//!
//! - **A fall** is painted anew, in the outline of the item, from two things. Its [`Pattern`] is the light and shade of
//!   what is painted on it, the threads of the water or the crust of the lava, made to run on over every joint; parts
//!   that meet share one. Its run of [`Key`]s says how light and how opaque it is from the land above to the land
//!   below. The two lights are added up, and the liquid's ramp gives the sum its colour. The crust of the lava runs
//!   down from frame to frame, as the client paints it, and from the last to the first.
//! - **A burst** keeps its painted light, in the colours of the ramp, and fades round its rim.
//! - **Ripples** keep only their rings, as light and shade over the swamp.
//! - **Bubbles** stay as the client has them.
//!
//! The colours are those of the Enhanced land. What differs by land style is left to the drawing.
//!
//! A fall that runs down to the south-east is handled mirrored, so all run down to the south-west. Its texels are
//! numbered by *row*, constant along the joint to the tiles beside it, 0 the row above the tile's lowest corner, and
//! *column*, from the tile's left corner: the texel lies `row + column` texels below that corner. The tile beside it
//! has the same rows [`TILE_COLUMNS`] columns further.

use std::collections::BTreeMap;
use std::ops::{Range, RangeInclusive};

use log::warn;

const RGBA: usize = 4;
const ALPHA: usize = 3;
const OPAQUE: f32 = 255.0;
const LUMINANCE: Colour = [0.2126, 0.7152, 0.0722];
/// A tile's width in texels of the art.
const TILE_WIDTH: i32 = 66;
/// Texels between a tile and the next one along the joint.
const TILE_COLUMNS: i32 = 33;
/// The row past the last one of a tile, along its lower edge. Below it lies the land in front, which hides some of what
/// shows there.
const TILE_END: i32 = 1 - TILE_COLUMNS;
/// Rows between a wall and the one above it, ten z.
const WALL_STEP: i32 = 60;
/// The columns and the lines below the tile's lowest corner in which a picture lies.
const COLUMNS: Range<i32> = -20..112;
const LINES: Range<i32> = -280..40;

type Colour = [f32; 3];

/// A picture, and where it lies: its left edge from the tile's left corner, its lower one below the lowest corner.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct Picture {
    pub(crate) width: usize,
    pub(crate) height: usize,
    pub(crate) offset_x: i32,
    pub(crate) offset_y: i32,
    pub(crate) rgba: Vec<u8>,
}

/// An item with stand-ins: its frames are numbered on from it.
struct Item {
    first: u32,
    frames: u32,
    faces: Faces,
    part: Part,
}

#[derive(Clone, Copy, PartialEq)]
enum Faces {
    SouthWest,
    SouthEast,
}

#[derive(Clone, Copy)]
enum Part {
    Fall(&'static Fall),
    /// What closes the lava's foot `foot` at the side `end`.
    FootEnd { foot: u32, end: End },
    Burst(&'static Ramp),
    Ripples,
}

/// A side of a tile, in the handled direction.
#[derive(Clone, Copy, PartialEq)]
enum End {
    Right,
    Left,
}

const ITEMS: &[Item] = &{
    use End::{Left, Right};
    use Faces::{SouthEast, SouthWest};
    use Part::*;
    const fn item(first: u32, frames: u32, faces: Faces, part: Part) -> Item {
        Item { first, frames, faces, part }
    }
    [
        item(0x1A19, 5, SouthEast, Fall(&LAVA_CREST)),
        item(0x1A1E, 5, SouthEast, Fall(&LAVA_WALL)),
        item(0x1A23, 5, SouthEast, Fall(&LAVA_WALL)),
        item(0x1A28, 5, SouthEast, Fall(&LAVA_WALL)),
        item(0x1A2D, 5, SouthEast, Fall(&LAVA_WALL)),
        item(0x1A32, 5, SouthEast, Fall(&LAVA_WALL)),
        item(0x1A37, 4, SouthEast, FootEnd { foot: 0x1A3B, end: Right }),
        item(0x1A3B, 4, SouthEast, Fall(&LAVA_FOOT)),
        item(0x1A3F, 4, SouthEast, FootEnd { foot: 0x1A3B, end: Left }),
        item(0x1A43, 4, SouthEast, Burst(LAVA)),
        item(0x1A47, 5, SouthWest, Fall(&LAVA_CREST)),
        item(0x1A4C, 5, SouthWest, Fall(&LAVA_WALL)),
        item(0x1A51, 5, SouthWest, Fall(&LAVA_WALL)),
        item(0x1A56, 5, SouthWest, Fall(&LAVA_WALL)),
        item(0x1A5B, 5, SouthWest, Fall(&LAVA_WALL)),
        item(0x1A60, 5, SouthWest, Fall(&LAVA_WALL)),
        item(0x1A65, 4, SouthWest, FootEnd { foot: 0x1A69, end: Right }),
        item(0x1A69, 4, SouthWest, Fall(&LAVA_FOOT)),
        item(0x1A6D, 4, SouthWest, FootEnd { foot: 0x1A69, end: Left }),
        item(0x1A71, 4, SouthWest, Burst(LAVA)),
        item(0x3213, 6, SouthWest, Ripples),
        item(0x34ED, 6, SouthEast, Fall(&WATER_CREST)),
        item(0x34F3, 6, SouthEast, Fall(&WATER_CREST)),
        item(0x34F9, 6, SouthEast, Fall(&WATER_WALL)),
        item(0x34FF, 6, SouthEast, Fall(&WATER_FOOT)),
        item(0x3505, 6, SouthEast, Fall(&STIRRED_WATER)),
        item(0x350B, 6, SouthWest, Fall(&WATER_CREST)),
        item(0x3511, 6, SouthWest, Fall(&WATER_CREST)),
        item(0x3517, 6, SouthWest, Fall(&WATER_WALL)),
        item(0x351D, 6, SouthWest, Fall(&WATER_FOOT)),
        item(0x3523, 6, SouthWest, Fall(&STIRRED_WATER)),
        item(0x352D, 4, SouthWest, Burst(WATER)),
    ]
};

/// The colour of a liquid by its light, from dark to light: that of the Enhanced land where the fall meets it. Lava
/// lighter than the land has the colours of the client's own falls.
type Ramp = [(f32, Colour)];

const WATER: &Ramp = &[
    (0.0, [2.0, 8.0, 14.0]),
    (WATER_LAND, [15.0, 43.0, 65.0]),
    (FALLING_WATER, [22.0, 58.0, 92.0]),
    (104.0, [62.0, 112.0, 146.0]),
    (FOAM, [118.0, 160.0, 184.0]),
    (255.0, [236.0, 246.0, 250.0]),
];
const LAVA: &Ramp = &[
    (0.0, [20.0, 2.0, 1.0]),
    (LAVA_LAND, [131.0, 17.0, 1.0]),
    (70.0, [225.0, 34.0, 5.0]),
    (110.0, [250.0, 80.0, 8.0]),
    (150.0, [255.0, 134.0, 8.0]),
    (230.0, [255.0, 240.0, 20.0]),
    (255.0, [255.0, 250.0, 190.0]),
];
/// The light of the Enhanced land's water and lava, from which a fall comes and into which it runs.
const WATER_LAND: f32 = 38.0;
const LAVA_LAND: f32 = 40.0;
const FALLING_WATER: f32 = 53.0;
const FOAM: f32 = 153.0;
const FALLING_LAVA: f32 = 138.0;

/// A part of a fall.
struct Fall {
    ramp: &'static Ramp,
    pattern: PatternOf,
    /// Whether it shows its own painted light but for its ends, where the parts above and below join it.
    own: bool,
    side: Side,
    run: &'static [Key],
}

/// Where the sides of a part of a fall run.
#[derive(Clone, Copy, PartialEq)]
enum Side {
    /// Upright from the tile's corner: a wall, as high as its step, whatever its picture is.
    Upright,
    /// As painted.
    Painted,
    /// As painted, but moving in up the fall, until the fade beyond it is within the picture: the tile on that side can
    /// have a floor over the fall, which is drawn before it.
    MovingIn,
}

/// How the pattern shared by the parts of a fall is made: from the lowest step of the item `item`, smoothed along the
/// fall by `along` texels. A change of light wider than `across` texels is none of its threads or crust.
#[derive(Clone, Copy, PartialEq)]
struct PatternOf {
    item: u32,
    along: f32,
    across: f32,
    /// The rows the first frame runs down from a frame to the next; 0 if each frame shows what is painted on it.
    flow: i32,
}

const THREADS: PatternOf = PatternOf { item: 0x3517, along: 5.0, across: 4.5, flow: 0 };
const SPRAY: PatternOf = PatternOf { item: 0x351D, along: 0.8, across: 4.0, flow: 0 };
/// The client's lava runs down as fast as this, but its last frame does not lead into the first.
const CRUST: PatternOf = PatternOf { item: 0x1A4C, along: 5.0, across: 14.0, flow: 8 };

/// What a fall is at one row, counted from its uppermost one; between two of them it goes over smoothly.
#[derive(Clone, Copy)]
struct Key {
    row: f32,
    light: f32,
    /// How opaque it is, 1 at a wall.
    cover: f32,
    /// How far the pattern's light goes from the run's.
    contrast: f32,
}

const fn key(row: f32, light: f32, cover: f32, contrast: f32) -> Key {
    Key { row, light, cover, contrast }
}

/// A wall overlaps the part above by a few rows.
const WATER_WALL: Fall = Fall { ramp: WATER, pattern: THREADS, own: false, side: Side::Upright, run: &[
    key(-6.0, FALLING_WATER, 1.0, 12.0),
] };
/// A crest is opaque as soon as it can be: below it lies the rock of the edge, not water, up to its picture's top.
const WATER_CREST: Fall = Fall { ramp: WATER, pattern: THREADS, own: false, side: Side::MovingIn, run: &[
    key(-10.0, WATER_LAND, 0.0, 10.0),
    key(10.0, 48.0, 1.0, 14.0),
    key(40.0, 68.0, 1.0, 20.0),
    key(60.0, 104.0, 1.0, 26.0),
    key(112.0, FALLING_WATER, 1.0, 12.0),
] };
const WATER_FOOT: Fall = Fall { ramp: WATER, pattern: SPRAY, own: false, side: Side::Painted, run: &[
    key(0.0, 70.0, 0.0, 30.0),
    key(24.0, 104.0, 0.6, 34.0),
    key(39.0, FOAM, 1.0, 34.0),
    key(68.0, 100.0, 0.8, 26.0),
    key(92.0, 54.0, 0.4, 14.0),
    key(110.0, 44.0, 0.0, 10.0),
] };
const STIRRED_WATER: Fall = Fall { ramp: WATER, pattern: SPRAY, own: false, side: Side::Painted, run: &[
    key(0.0, 54.0, 0.0, 10.0),
    key(16.0, 54.0, 0.4, 10.0),
    key(60.0, 54.0, 0.2, 7.0),
    key(82.0, WATER_LAND, 0.0, 7.0),
] };

const LAVA_WALL: Fall = Fall { ramp: LAVA, pattern: CRUST, own: true, side: Side::Upright, run: &[
    key(-6.0, FALLING_LAVA, 1.0, 60.0),
] };
/// The picture starts at the land's edge: the lava comes in over the land before it.
const LAVA_CREST: Fall = Fall { ramp: LAVA, pattern: CRUST, own: true, side: Side::Painted, run: &[
    key(-34.0, LAVA_LAND, 0.0, 15.0),
    key(10.0, 52.0, 1.0, 30.0),
    key(70.0, 100.0, 1.0, 50.0),
    key(170.0, FALLING_LAVA, 1.0, 60.0),
] };
const LAVA_FOOT: Fall = Fall { ramp: LAVA, pattern: CRUST, own: false, side: Side::Painted, run: &[
    key(-10.0, 190.0, 0.0, 40.0),
    key(22.0, 240.0, 1.0, 20.0),
    key(54.0, 212.0, 1.0, 30.0),
    key(76.0, 130.0, 0.6, 30.0),
    key(94.0, LAVA_LAND, 0.0, 10.0),
] };
/// The columns on both sides of a joint to the tile beside, and the rows on both sides of one to the tile below, over
/// which what is painted there gives way to what runs on over it.
const JOINT_BESIDE: f32 = 7.0;
const JOINT_BELOW: f32 = 20.0;
/// The rows from an end of a part over which its own light takes over from what the parts share.
const OWN_FROM_END: [f32; 2] = [4.0, 26.0];
/// The share of the tile over which a foot ends.
const FOOT_END: [f32; 2] = [0.15, 0.92];
/// The columns beyond the tile over which its side fades out. They show where a fall ends, as the tile beside has the
/// same texels there.
const SIDE_FADE: i32 = 8;

/// Where a burst and ripples fade out, in half widths of the tile from its middle: within its edges.
const BURST_RIM: [f32; 2] = [0.1, 0.72];
const RIPPLES_RIM: [f32; 2] = [0.5, 0.72];
/// The rings' light and shade over the swamp, and how opaque they get.
const RING_LIGHT: Colour = [104.0, 150.0, 138.0];
const RING_SHADE: Colour = [8.0, 26.0, 24.0];
const RING_OPACITY: f32 = 0.6;
/// The difference to the mean of the frames, in light, from which a ring shows and at which it is as opaque as it gets.
const RING_CONTRAST: [f32; 2] = [3.0, 16.0];

/// Repairs `pictures`, the stand-ins by the item or frame they stand in for. The frames of an item leave with one size
/// and place. An item without all of them is left as it is.
pub(crate) fn repair(pictures: &mut BTreeMap<u32, Picture>) {
    // The Kingdom Reborn art has no stand-ins.
    if pictures.is_empty() {
        return;
    }
    let mut painted: BTreeMap<u32, Vec<Canvas>> = BTreeMap::new();
    for item in ITEMS {
        let frames: Option<Vec<Canvas>> = pictures.get(&item.first).and_then(|first| {
            (item.first..item.first + item.frames)
                .map(|frame| pictures.get(&frame).map(|picture| Canvas::of(picture, first, item.faces)))
                .collect()
        });
        match frames {
            Some(frames) => _ = painted.insert(item.first, frames),
            None => warn!("tex_art_ec: the stand-ins of {:#06x} stay unrepaired: frames are missing", item.first),
        }
    }
    let patterns = [THREADS, SPRAY, CRUST].map(|of| {
        (of, painted.get(&of.item).and_then(|frames| Pattern::new(frames, of, WALL_STEP)))
    });
    let part_of_fall = |frames: Option<&Vec<Canvas>>, part: &Fall, end: Option<End>| {
        let (_, pattern) = patterns.iter().find(|(of, _)| *of == part.pattern)?;
        fall(frames?, part, pattern.as_ref()?, end)
    };
    for item in ITEMS {
        let frames = painted.get(&item.first);
        let repaired = match item.part {
            Part::Fall(part) => part_of_fall(frames, part, None),
            Part::FootEnd { foot, end } => frames.and(part_of_fall(painted.get(&foot), &LAVA_FOOT, Some(end))),
            Part::Burst(ramp) => frames.map(|frames| burst(frames, ramp)),
            Part::Ripples => frames.map(|frames| rings(frames)),
        };
        if let Some(repaired) = repaired {
            pictures.extend((item.first..).zip(Canvas::pictures(&repaired, item.faces)));
        }
    }
}

fn smoothstep([from, to]: [f32; 2], at: f32) -> f32 {
    let share = ((at - from) / (to - from)).clamp(0.0, 1.0);
    share * share * (3.0 - 2.0 * share)
}

fn mix(one: f32, other: f32, share: f32) -> f32 {
    one * (1.0 - share) + other * share
}

/// From `one` to `other` by `share`, two details that have nothing in common, at the same contrast throughout.
fn cross(one: f32, other: f32, share: f32) -> f32 {
    mix(one, other, share) / (share * share + (1.0 - share) * (1.0 - share)).sqrt()
}

fn light(texel: [f32; RGBA]) -> f32 {
    texel.iter().zip(LUMINANCE).map(|(channel, share)| channel * share).sum()
}

/// The colour of `ramp` at `light`.
fn coloured(ramp: &Ramp, light: f32) -> Colour {
    let next = ramp.iter().position(|&(at, _)| at > light).unwrap_or(ramp.len() - 1).max(1);
    let ((from, one), (to, other)) = (ramp[next - 1], ramp[next]);
    let share = ((light - from) / (to - from)).clamp(0.0, 1.0);
    std::array::from_fn(|channel| mix(one[channel], other[channel], share))
}

/// The run `keys` at `row`.
fn at_row(keys: &[Key], row: f32) -> Key {
    let next = keys.iter().position(|key| key.row > row).unwrap_or(keys.len() - 1).max(1);
    let (Some(one), Some(other)) = (keys.get(next - 1), keys.get(next)) else { return keys[0] };
    let share = smoothstep([one.row, other.row], row);
    Key {
        row,
        light: mix(one.light, other.light, share),
        cover: mix(one.cover, other.cover, share),
        contrast: mix(one.contrast, other.contrast, share),
    }
}

/// The frames of `part` of a fall, in the outline of the `painted` ones; `None` if those are blank.
fn fall(painted: &[Canvas], part: &Fall, pattern: &Pattern, end: Option<End>) -> Option<Vec<Canvas>> {
    let outline = Outline::of(painted)?;
    let own = if part.own { Pattern::new(painted, part.pattern, outline.rows.len() as i32) } else { None };
    let (top, bottom) = if part.side == Side::Upright {
        (TILE_END - WALL_STEP, TILE_END)
    } else {
        (outline.rows.start, outline.rows.end.min(TILE_END))
    };
    let shown = top + part.run[0].row as i32..bottom;
    let frames = (0..painted.len())
        .map(|frame| Canvas::new(|column, line| {
            let row = line - column;
            let from_side = column - outline.side(row, part.side);
            let shared = pattern.shown(frame, painted.len(), row, from_side);
            let detail = own.as_ref().map_or(shared, |own| {
                let from_end = (row - top).min(bottom - 1 - row) as f32;
                cross(shared, own.shown(frame, painted.len(), row, from_side), smoothstep(OWN_FROM_END, from_end))
            });
            let key = at_row(part.run, (row - top) as f32);
            let along = (from_side as f32 + 0.5) / TILE_COLUMNS as f32;
            let beyond = (-from_side).max(from_side - TILE_COLUMNS + 1).max(0) as f32 / SIDE_FADE as f32;
            let ended = match end {
                Some(End::Right) => smoothstep(FOOT_END, along),
                Some(End::Left) => smoothstep(FOOT_END, 1.0 - along),
                None => 0.0,
            };
            // Over the see-through surface of the tile beside, the columns beyond the side would show twice.
            let beside = if beyond > 0.0 { key.cover * (1.0 - smoothstep([0.0, 1.0], beyond)) } else { 1.0 };
            let cover = if shown.contains(&row) { key.cover * beside * (1.0 - ended) } else { 0.0 };
            // Where the surface is seen through, the light of the pattern stays the longest.
            let opacity = (cover + 2.0 * cover * (1.0 - cover) * detail).clamp(0.0, 1.0);
            // A foot cools down to the land's lava where it ends.
            let run = mix(key.light, LAVA_LAND, ended);
            let [red, green, blue] = coloured(part.ramp, run + detail * key.contrast);
            [red, green, blue, opacity * OPAQUE]
        }))
        .collect();
    Some(frames)
}

/// The outline of a fall's tile, between the joints to the tiles beside.
struct Outline {
    rows: Range<i32>,
    /// The column of the tile's left side, by row.
    sides: Vec<i32>,
}

impl Outline {
    /// The fewest texels of a row of the tile.
    const MIN_ROW: usize = 7;
    /// The rows over which the ragged side is evened out, on both sides of a row.
    const SIDE_REACH: i32 = 8;
    /// How far within the tile the painted side is where a crest ends; without it the crest ends on its wall's side.
    const SIDE_WITHIN: i32 = 2;

    /// `None` for blank frames.
    fn of(frames: &[Canvas]) -> Option<Self> {
        let painted: Vec<(i32, i32)> = (LINES.start - COLUMNS.end..LINES.end - COLUMNS.start)
            .filter_map(|row| {
                let mut columns = COLUMNS.filter(|&column| {
                    let opaque = frames.iter().filter(|canvas| canvas.at(column, row + column)[ALPHA] > OPAQUE / 2.0);
                    opaque.count() * 2 > frames.len()
                });
                let first = columns.next()?;
                (columns.count() + 1 >= Self::MIN_ROW).then_some((row, first))
            })
            .collect();
        let rows = painted.first()?.0..painted.last()?.0 + 1;
        let ragged = |row: i32| painted[painted.partition_point(|&(at, _)| at < row.clamp(rows.start, rows.end - 1))].1;
        let sides = rows.clone()
            .map(|row| {
                let near = row - Self::SIDE_REACH..=row + Self::SIDE_REACH;
                let side = near.map(ragged).sum::<i32>() as f32 / (2 * Self::SIDE_REACH + 1) as f32;
                (side.round() as i32 - Self::SIDE_WITHIN).max(0)
            })
            .collect();
        Some(Self { rows, sides })
    }

    /// The column of the left side at `row`. Above the picture it goes on as it slants there, over the land the fall
    /// comes from.
    fn side(&self, row: i32, side: Side) -> i32 {
        let row = row - self.rows.start;
        let painted = |row: i32| self.sides[row.clamp(0, self.sides.len() as i32 - 1) as usize];
        let painted = if row < 0 { 2 * painted(0) - painted(-row) } else { painted(row) };
        match side {
            Side::Upright => 0,
            Side::Painted => painted,
            Side::MovingIn => painted + (painted / 2).min(SIDE_FADE),
        }
    }
}

/// What is painted on a fall, as light from -1 to 1 for each frame, row and column of a tile. It runs on over all four
/// sides into itself, so the parts of a fall that share one of a wall's step join.
struct Pattern {
    frames: usize,
    rows: i32,
    /// See [`PatternOf::flow`].
    flow: i32,
    values: Vec<f32>,
}

impl Pattern {
    /// The reach over which the contrast is made the same all over the tile, so that no mark stands out in each.
    const EVEN: f32 = 9.0;

    /// From the lowest `count` rows of `painted`; `None` if it has fewer.
    fn new(painted: &[Canvas], of: PatternOf, count: i32) -> Option<Self> {
        let Outline { rows, sides } = Outline::of(painted)?;
        let lowest = rows.end - count;
        if lowest < rows.start {
            return None;
        }
        let texel = |frame: usize, row: i32, column: i32| {
            let row = lowest + (row - lowest).rem_euclid(count);
            let column = sides[(row - rows.start) as usize] + column;
            let texel = painted[frame].at(column, row + column);
            (texel[ALPHA] > OPAQUE / 2.0).then(|| light(texel))
        };
        let light = Self::by(painted.len(), count, |frame, row, column| {
            // A hole takes the mean light of its row.
            texel(frame, row, column).unwrap_or_else(|| {
                let row: Vec<f32> = (0..TILE_COLUMNS).filter_map(|column| texel(frame, row, column)).collect();
                row.iter().sum::<f32>() / row.len().max(1) as f32
            })
        });
        let light = light.blurred(of.along, 0.0);
        let around = light.blurred(0.0, of.across);
        let detail = Self::by(light.frames, count, |frame, row, column| {
            light.at(frame, row, column) - around.at(frame, row, column)
        }).joined();
        let strength = Self::by(1, count, |_, row, column| {
            (0..detail.frames).map(|frame| detail.at(frame, row, column).powi(2)).sum::<f32>() / detail.frames as f32
        }).blurred(Self::EVEN, Self::EVEN);
        let pattern = Self::by(detail.frames, count, |frame, row, column| {
            (detail.at(frame, row, column) / strength.at(0, row, column).sqrt().max(f32::EPSILON)).tanh()
        });
        Some(Self { flow: of.flow, ..pattern })
    }

    fn by(frames: usize, rows: i32, value: impl Fn(usize, i32, i32) -> f32) -> Self {
        let value = &value;
        let values = (0..frames)
            .flat_map(|frame| (0..rows).flat_map(move |row| {
                (0..TILE_COLUMNS).map(move |column| value(frame, row, column))
            }))
            .collect();
        Self { frames, rows, flow: 0, values }
    }

    /// What the frame `frame` of `frames` shows. What runs down gives way, from the first frame to the last, to what
    /// follows it as many rows above as it runs in all of them, so the last leads into the first.
    fn shown(&self, frame: usize, frames: usize, row: i32, column: i32) -> f32 {
        if self.flow == 0 {
            return self.at(frame, row, column);
        }
        let (row, behind) = (row - frame as i32 * self.flow, frames as i32 * self.flow);
        cross(self.at(0, row, column), self.at(0, row + behind, column), frame as f32 / frames as f32)
    }

    fn at(&self, frame: usize, row: i32, column: i32) -> f32 {
        let row = (frame % self.frames) as i32 * self.rows + row.rem_euclid(self.rows);
        self.values[(row * TILE_COLUMNS + column.rem_euclid(TILE_COLUMNS)) as usize]
    }

    /// A Gaussian blur `along` and `across` the fall, over the joints.
    fn blurred(&self, along: f32, across: f32) -> Self {
        let weights = |sigma: f32| -> Vec<(i32, f32)> {
            let reach = (3.0 * sigma).ceil() as i32;
            let weight = |by: i32| if by == 0 { 1.0 } else { (-0.5 * (by as f32 / sigma).powi(2)).exp() };
            let sum: f32 = (-reach..=reach).map(weight).sum();
            (-reach..=reach).map(|by| (by, weight(by) / sum)).collect()
        };
        let (along, across) = (weights(along), weights(across));
        let rows = Self::by(self.frames, self.rows, |frame, row, column| {
            along.iter().map(|&(by, weight)| weight * self.at(frame, row + by, column)).sum()
        });
        Self::by(self.frames, self.rows, |frame, row, column| {
            across.iter().map(|&(by, weight)| weight * rows.at(frame, row, column + by)).sum()
        })
    }

    /// Run on over the joints: near them the middle of the tile shows as well.
    fn joined(&self) -> Self {
        let share = |at: i32, size: i32, joint: f32| smoothstep([0.0, joint], at.min(size - 1 - at) as f32 + 0.5);
        let beside = Self::by(self.frames, self.rows, |frame, row, column| {
            let middle = self.at(frame, row, column + TILE_COLUMNS / 2 + 1);
            cross(middle, self.at(frame, row, column), share(column, TILE_COLUMNS, JOINT_BESIDE))
        });
        Self::by(self.frames, self.rows, |frame, row, column| {
            let middle = beside.at(frame, row + self.rows / 2, column);
            cross(middle, beside.at(frame, row, column), share(row, self.rows, JOINT_BELOW))
        })
    }
}

/// A tile of burst lava or water in the colours of `ramp`, faded round its rim.
fn burst(frames: &[Canvas], ramp: &Ramp) -> Vec<Canvas> {
    frames.iter()
        .map(|painted| Canvas::new(|column, line| {
            let texel = painted.at(column, line);
            let [red, green, blue] = coloured(ramp, light(texel));
            [red, green, blue, texel[ALPHA] * rim(BURST_RIM, column, line)]
        }))
        .collect()
}

/// The rings of the ripples alone: what is lighter or darker in a frame than in the mean of all.
fn rings(frames: &[Canvas]) -> Vec<Canvas> {
    let still = |column, line| {
        frames.iter().map(|frame| light(frame.at(column, line))).sum::<f32>() / frames.len() as f32
    };
    frames.iter()
        .map(|painted| Canvas::new(|column, line| {
            let change = light(painted.at(column, line)) - still(column, line);
            let [red, green, blue] = if change > 0.0 { RING_LIGHT } else { RING_SHADE };
            let shown = smoothstep(RING_CONTRAST, change.abs());
            [red, green, blue, OPAQUE * RING_OPACITY * shown * rim(RIPPLES_RIM, column, line)]
        }))
        .collect()
}

/// How opaque a picture that lies on the land is at a texel: it fades out round the tile's middle over `fade`.
fn rim(fade: [f32; 2], column: i32, line: i32) -> f32 {
    let half = TILE_WIDTH as f32 / 2.0;
    let from_middle = ((column as f32 + 0.5) / half - 1.0).hypot((line as f32 + 0.5) / half + 1.0);
    1.0 - smoothstep(fade, from_middle)
}

/// The area a picture can lie in, [`COLUMNS`] by [`LINES`]: straight colour and alpha, 0 to 255.
struct Canvas {
    texels: Vec<[f32; RGBA]>,
}

impl Canvas {
    fn new(texel: impl Fn(i32, i32) -> [f32; RGBA]) -> Self {
        let texel = &texel;
        Self { texels: LINES.flat_map(|line| COLUMNS.map(move |column| texel(column, line))).collect() }
    }

    /// Blank beyond the area.
    fn at(&self, column: i32, line: i32) -> [f32; RGBA] {
        if !COLUMNS.contains(&column) || !LINES.contains(&line) {
            return [0.0; RGBA];
        }
        self.texels[(line - LINES.start) as usize * COLUMNS.len() + (column - COLUMNS.start) as usize]
    }

    /// `picture`, a frame of an item with the frame `first`. One of the same size lies where that does, whatever its
    /// own offset says, as the client draws all frames in one quad.
    fn of(picture: &Picture, first: &Picture, faces: Faces) -> Self {
        let same_size = [picture.width, picture.height] == [first.width, first.height];
        let place = if same_size { first } else { picture };
        Self::new(|column, line| {
            let column = turned(column, faces) - place.offset_x;
            let line = line - place.offset_y + picture.height as i32;
            let within = (0..picture.width as i32).contains(&column) && (0..picture.height as i32).contains(&line);
            if !within {
                return [0.0; RGBA];
            }
            let start = (line as usize * picture.width + column as usize) * RGBA;
            std::array::from_fn(|channel| f32::from(picture.rgba[start + channel]))
        })
    }

    /// `frames` cut to the one box that holds what any of them shows.
    fn pictures(frames: &[Self], faces: Faces) -> Vec<Picture> {
        let shown = |column: i32, line: i32| {
            frames.iter().any(|frame| frame.at(column, line)[ALPHA].round() > 0.0)
        };
        let columns = span(COLUMNS, |column| LINES.into_iter().any(|line| shown(column, line)));
        let lines = span(LINES, |line| COLUMNS.into_iter().any(|column| shown(column, line)));
        let columns = match faces {
            Faces::SouthWest => columns,
            Faces::SouthEast => turned(*columns.end(), faces)..=turned(*columns.start(), faces),
        };
        let (width, height) = (columns.clone().count(), lines.clone().count());
        frames.iter()
            .map(|frame| Picture {
                width,
                height,
                offset_x: *columns.start(),
                offset_y: lines.end() + 1,
                rgba: lines.clone()
                    .flat_map(|line| columns.clone().flat_map(move |column| frame.at(turned(column, faces), line)))
                    .map(|value| value.round().clamp(0.0, OPAQUE) as u8)
                    .collect(),
            })
            .collect()
    }
}

/// The column in the handled direction of one of a fall that `faces` so, and back.
fn turned(column: i32, faces: Faces) -> i32 {
    match faces {
        Faces::SouthWest => column,
        Faces::SouthEast => TILE_WIDTH - 1 - column,
    }
}

/// From the first to the last of `range` for which `holds`; its first alone if there is none.
fn span(range: Range<i32>, holds: impl Fn(i32) -> bool) -> RangeInclusive<i32> {
    let first = range.clone().find(|&at| holds(at)).unwrap_or(range.start);
    first..=range.rev().find(|&at| holds(at)).unwrap_or(first)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The parts that stand on each other on the maps, the upper one first.
    const STACKED: [(u32, u32); 17] = [
        (0x1A19, 0x1A1E), (0x1A19, 0x1A23), (0x1A1E, 0x1A23), (0x1A23, 0x1A28), (0x1A28, 0x1A2D), (0x1A2D, 0x1A32),
        (0x1A47, 0x1A4C), (0x1A47, 0x1A51), (0x1A4C, 0x1A51), (0x1A51, 0x1A56), (0x1A56, 0x1A5B), (0x1A5B, 0x1A60),
        (0x34F3, 0x34F9), (0x34F9, 0x34F9), (0x350B, 0x3517), (0x3511, 0x3517), (0x3517, 0x3517),
    ];
    const BUBBLES: u32 = 0x1A75;

    /// Pictures of all items as the client has them, in small: tiles that are lighter on one side than on the other and
    /// have marks of their own.
    fn painted() -> BTreeMap<u32, Picture> {
        let mark = |item: u32, at: i32| ((at as u32).wrapping_mul(2_654_435_761) ^ item.wrapping_mul(40_503)) >> 27;
        let mut pictures: BTreeMap<u32, Picture> = ITEMS.iter()
            .flat_map(|item| frames_of(item, |frame, row, column| {
                4 * column + mark(frame, (row + column) * 200 + column) as i32
            }))
            .collect();
        let bubble = Picture { width: 1, height: 1, offset_x: 3, offset_y: 4, rgba: vec![1, 2, 3, 4] };
        pictures.insert(BUBBLES, bubble);
        pictures
    }

    /// The frames of `item` with the light that `light` gives a frame at a row and column.
    fn frames_of(item: &Item, light: impl Fn(u32, i32, i32) -> i32) -> impl Iterator<Item = (u32, Picture)> {
        let height = match item.part {
            Part::Fall(part) => part.run[part.run.len() - 1].row.max(66.0) as i32,
            _ => 66,
        };
        let frames: Vec<Canvas> = (item.first..item.first + item.frames)
            .map(|frame| Canvas::new(|column, line| {
                let row = line - column;
                let shown = (0..TILE_COLUMNS).contains(&column) && (-32 - height..-32).contains(&row);
                let light = light(frame, row, column) as f32;
                [light, light, light, if shown { OPAQUE } else { 0.0 }]
            }))
            .collect();
        (item.first..).zip(Canvas::pictures(&frames, item.faces))
    }

    /// The item the pattern of the lava is taken from.
    fn lava_wall() -> &'static Item {
        ITEMS.iter().find(|item| item.first == CRUST.item).unwrap()
    }

    fn repaired(mut pictures: BTreeMap<u32, Picture>) -> BTreeMap<u32, Picture> {
        repair(&mut pictures);
        pictures
    }

    /// The picture of `frame`, in the handled direction.
    fn canvas(pictures: &BTreeMap<u32, Picture>, frame: u32) -> Canvas {
        let item = ITEMS.iter().find(|item| (item.first..item.first + item.frames).contains(&frame)).unwrap();
        Canvas::of(&pictures[&frame], &pictures[&item.first], item.faces)
    }

    /// The outline of the tile of `item` in the `painted` pictures.
    fn outline(painted: &BTreeMap<u32, Picture>, item: &Item) -> Outline {
        let frames: Vec<Canvas> = (item.first..item.first + item.frames).map(|frame| canvas(painted, frame)).collect();
        Outline::of(&frames).unwrap()
    }

    /// The mean change of light from the texel (row, column) `from` gives in `one` to that `to` gives in `other`, of
    /// those both show.
    fn change(
        texels: impl Iterator<Item = (i32, i32)>,
        one: &Canvas,
        other: &Canvas,
        to: impl Fn(i32, i32) -> (i32, i32),
    ) -> f32 {
        let changes: Vec<f32> = texels
            .filter_map(|(row, column)| {
                let (other_row, other_column) = to(row, column);
                let (from, to) = (one.at(column, row + column), other.at(other_column, other_row + other_column));
                (from[ALPHA] > 0.0 && to[ALPHA] > 0.0).then(|| (light(from) - light(to)).abs())
            })
            .collect();
        assert!(changes.len() > TILE_COLUMNS as usize / 2, "the texels compared are shown");
        changes.iter().sum::<f32>() / changes.len() as f32
    }

    /// By how much the light changes more over the joint of a fall's tile to the one beside than within the tile, whose
    /// columns start at `side`, by row.
    fn change_beside(
        pictures: &BTreeMap<u32, Picture>,
        first: u32,
        rows: Range<i32>,
        side: impl Fn(i32) -> i32,
    ) -> f32 {
        let canvas = canvas(pictures, first);
        let last = rows.clone().map(|row| (row, side(row) + TILE_COLUMNS - 1));
        let over = change(last, &canvas, &canvas, |row, column| (row, column + 1 - TILE_COLUMNS));
        let within = rows.flat_map(|row| (side(row)..side(row) + TILE_COLUMNS - 1).map(move |column| (row, column)));
        over / change(within, &canvas, &canvas, |row, column| (row, column + 1))
    }

    /// By how much the light changes more from `upper` to `lower`, which it stands on, than from row to row.
    fn change_below(pictures: &BTreeMap<u32, Picture>, upper: u32, lower: u32) -> f32 {
        let (upper, lower) = (canvas(pictures, upper), canvas(pictures, lower));
        let last = Outline::of(std::slice::from_ref(&upper)).unwrap().rows.end - 1;
        let row = || (0..TILE_COLUMNS).map(|column| (last, column));
        let over = change(row(), &upper, &lower, |row, column| (row + 1 - WALL_STEP, column));
        over / change(row(), &upper, &upper, |row, column| (row - 1, column))
    }

    fn falls() -> impl Iterator<Item = &'static Item> {
        ITEMS.iter().filter(|item| matches!(item.part, Part::Fall(_)))
    }

    /// Whether the parts that meet on the maps join, repaired from the `painted` ones: at a joint the light changes
    /// little more than elsewhere.
    fn assert_joined(pictures: &BTreeMap<u32, Picture>, painted: &BTreeMap<u32, Picture>) {
        const MOST: f32 = 2.0;
        for (upper, lower) in STACKED {
            let change = change_below(pictures, upper, lower);
            assert!(change < MOST, "{upper:#06x} on {lower:#06x}: {change}");
        }
        for item in falls() {
            let outline = outline(painted, item);
            let Part::Fall(part) = item.part else { unreachable!("a fall") };
            let side = |row: i32| outline.side(row, part.side);
            let change = change_beside(pictures, item.first, outline.rows.clone(), side);
            assert!(change < MOST, "{:#06x}: {change}", item.first);
        }
    }

    /// Whether the lava runs down from each frame to the next, and from the last to the first.
    fn assert_runs_down(pictures: &BTreeMap<u32, Picture>) {
        /// The change of light that is left when a frame is compared to where the next one has the same.
        const MOST: f32 = 0.8;
        let wall = lava_wall();
        let texels = || (TILE_END - WALL_STEP..TILE_END - CRUST.flow)
            .flat_map(|row| (0..TILE_COLUMNS).map(move |column| (row, column)));
        for frame in 0..wall.frames {
            let next = canvas(pictures, wall.first + (frame + 1) % wall.frames);
            let frame = canvas(pictures, wall.first + frame);
            let still = change(texels(), &frame, &next, |row, column| (row, column));
            let moved = change(texels(), &frame, &next, |row, column| (row + CRUST.flow, column));
            assert!(moved < still * MOST, "{moved} of {still}");
        }
    }

    #[test]
    fn neighbouring_tiles_of_a_fall_join() {
        let painted = painted();
        let wall = 0x3517;
        assert!(change_beside(&painted, wall, TILE_END - WALL_STEP..TILE_END, |_| 0) > 5.0, "the painted ones do not");
        assert_joined(&repaired(painted.clone()), &painted);
    }

    #[test]
    fn lava_runs_down_without_a_jump() {
        let mut painted = painted();
        // Crusts in rows of two, light and dark, the same in all frames.
        painted.extend(frames_of(lava_wall(), |_, row, column| 100 * ((row.div_euclid(10) + column / 17) & 1)));
        assert_runs_down(&repaired(painted));
    }

    #[test]
    fn a_tile_shows_beyond_its_sides_what_the_one_beside_has_there() {
        let pictures = repaired(painted());
        for item in falls() {
            let canvas = canvas(&pictures, item.first);
            // The texels compared on either side: what lies beyond the tile is the fainter one.
            let mut compared = [0; 2];
            for (column, line) in LINES.flat_map(|line| COLUMNS.map(move |column| (column, line))) {
                let (left, right) = (canvas.at(column, line), canvas.at(column + TILE_COLUMNS, line + TILE_COLUMNS));
                if left[ALPHA] > 0.0 && right[ALPHA] > 0.0 {
                    assert_eq!(left[..ALPHA], right[..ALPHA], "{:#06x} at {column},{line}", item.first);
                    compared[usize::from(left[ALPHA] > right[ALPHA])] += 1;
                }
            }
            assert!(compared.iter().all(|&texels| texels > WALL_STEP), "{:#06x}: {compared:?}", item.first);
        }
    }

    #[test]
    fn all_frames_of_an_item_leave_with_one_size_and_place() {
        let mut painted = painted();
        // As in the client, a frame is smaller than the others.
        let small = painted.get_mut(&0x1A48).unwrap();
        small.height -= 1;
        small.rgba.truncate(small.width * small.height * RGBA);
        small.offset_y -= 1;
        let pictures = repaired(painted);
        for item in ITEMS {
            let place = |frame: u32| {
                let picture = &pictures[&frame];
                (picture.width, picture.height, picture.offset_x, picture.offset_y)
            };
            for frame in item.first..item.first + item.frames {
                assert_eq!(place(frame), place(item.first), "{frame:#06x}");
                assert_eq!(pictures[&frame].rgba.len(), pictures[&frame].width * pictures[&frame].height * RGBA);
            }
        }
    }

    #[test]
    fn an_item_with_a_missing_frame_and_one_that_is_no_fall_leave_as_they_came() {
        let mut painted = painted();
        painted.remove(&0x1A48);
        let blank = 0x3511..0x3517;
        for frame in blank.clone() {
            painted.get_mut(&frame).unwrap().rgba.fill(0);
        }
        let pictures = repaired(painted.clone());
        let changed = |frame: u32| pictures[&frame] != painted[&frame];
        for frame in [0x1A47, 0x1A49, 0x1A4A, 0x1A4B, BUBBLES].into_iter().chain(blank) {
            assert!(!changed(frame), "{frame:#06x}");
        }
        assert!(!pictures.contains_key(&0x1A48));
        assert!(changed(0x1A4C) && changed(0x3517), "the others are repaired");
        // Without the item a pattern is taken from, no fall of that liquid is.
        painted.remove(&CRUST.item);
        let pictures = repaired(painted.clone());
        assert!(pictures[&0x1A51] == painted[&0x1A51] && pictures[&0x3517] != painted[&0x3517]);
    }

    #[test]
    #[ignore = "needs a real Enhanced Client: set UO_EC_CLIENT_DIR and run with --ignored"]
    fn the_falls_of_a_real_client_join() {
        use crate::textures::{effect_stand_ins::effect_stand_ins, tex_art_ec};
        let client = std::env::var_os("UO_EC_CLIENT_DIR").expect("UO_EC_CLIENT_DIR");
        let sources = tex_art_ec::load_tex_art_ec_sources(&[client.into()]).unwrap();
        let stand_ins = effect_stand_ins(&sources).unwrap();
        let painted = tex_art_ec::client_pictures(&stand_ins, &sources.world_textures).unwrap();
        let pictures = repaired(painted.clone());
        for item in ITEMS {
            for frame in item.first..item.first + item.frames {
                assert_ne!(pictures[&frame].rgba, painted[&frame].rgba, "{frame:#06x} is repaired");
            }
        }
        assert_joined(&pictures, &painted);
        assert_runs_down(&pictures);
    }
}
