//! The one-shot effects as a server asks for them, and what the clients make of them: the fields of the packets 0x70,
//! 0xC0 and 0xC7 ([`EffectRequest`]), the pictures or particles that show one in a render style
//! ([`resolve_request`]), its duration, its flight ([`Flight`]) and what follows the flight
//! ([`EffectRequest::after_flight`]). Nothing here draws or keeps what plays.
//!
//! Every effect number here is a packet's; the package numbers its collection entries one lower
//! ([`effect_collection_id`]).

use std::collections::BTreeSet;
use std::f32::consts::SQRT_2;
use std::ops::RangeInclusive;
use std::time::Duration;

use bevy::math::{Vec2, Vec3, Vec3Swizzles};
use parking_lot::Mutex;
use udd_assets::EffectsEcPackage;
use udd_assets::tilemeta::item_animations::TileMetaClassicItemAnimation;

use super::coords::{UOVec3, UOVec4, scale_uo_z_to_bevy_units};
use super::placed::{PlacedId, PlacedKind, PlacedObjects};
use crate::console_logger::{self, LogAbout, LogSev};
use crate::render::view::camera::UO_TILE_PIXEL_SIZE;

/// The tick the Classic client counts the durations and the frames of effects in, half a tick of its animated statics.
pub const EFFECT_TICK: Duration = Duration::from_millis(50);

/// The `effect` of a request that shows nothing in the Enhanced Client.
pub const EFFECT_NONE: u16 = 9501;
/// The `effect` of a request that shows its item without the item's particles.
pub const EFFECT_ITEM_ALONE: u16 = 9502;
/// The effect the Enhanced Client plays for a lightning.
pub const EFFECT_LIGHTNING: u16 = 667;
/// How long the Classic client shows a lightning.
pub const LIGHTNING_TICKS: u8 = 6;

/// The explosion at the end of a flight that names no effect for it.
pub const EXPLOSION_ITEM: u16 = 0x36CB;
/// The same in the Classic client when the flight ends on a cell. The client names 0x36B1, the second frame of this
/// item, which has no animation of its own, for as many ticks as the frames of this one take.
pub const EXPLOSION_ITEM_ON_CELL: u16 = 0x36B0;

/// How far above its cell's corner a mobile is hit, and shoots from: the chest of a human on foot, the middle of a
/// rider's picture. The Classic client takes the middle of the picture too. The Enhanced one takes 15, where flights
/// pass over the heads of all humans and hit nothing.
pub const MOBILE_AIM_Z: i16 = 4;
/// The effects made for the hands of a caster, the trails of the elements. They draw around and below their origin.
const CAST_HANDS_TRAILS: RangeInclusive<u16> = 9001..=9070;
/// Sparks and a cloud numbered among them that draw above their origin already.
const NOT_CAST_HANDS_TRAILS: [u16; 2] = [9043, 9053];
/// How far above the feet the trails play, to be around the hands. The Enhanced Client plays them where the object
/// stands, whichever hand the packet names.
pub const CAST_HANDS_Z: i16 = 10;

/// How near its target, in screen pixels, a flight of the Classic client ends.
const CLASSIC_ARRIVAL_PX: f32 = 24.0;

/// Screen pixels in an effect unit, the length on screen of a cell's edge.
const PX_PER_EFFECT_UNIT: f32 = UO_TILE_PIXEL_SIZE / SQRT_2;

/// The type of an effect packet.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EffectKind {
    /// Flies from the source to the target.
    Moving,
    /// Strikes the source.
    Lightning,
    /// Plays at the source's cell and stays there.
    AtCell,
    /// Plays on the source and follows it.
    OnObject,
}

/// A mobile that effects play on and fly between.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EffectObject {
    Player,
    Placed(PlacedId),
}

/// One end of an effect: the object while it exists, else the cell.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct EffectEnd {
    pub object: Option<EffectObject>,
    pub x: u16,
    pub y: u16,
    pub z: i16,
}

impl EffectEnd {
    /// The player, whose cell is `at`.
    pub fn player(at: UOVec4) -> Self {
        Self { object: Some(EffectObject::Player), ..Self::cell(at) }
    }

    /// The mobile `id` of those `placed`, if it is on the map `map_id`.
    pub fn placed_mobile(placed: &PlacedObjects, id: PlacedId, map_id: u8) -> Option<Self> {
        let object = placed.get(id)
            .filter(|object| object.map_id == map_id && matches!(object.kind, PlacedKind::Mobile { .. }))?;
        Some(Self { object: Some(EffectObject::Placed(id)), x: object.x, y: object.y, z: object.z })
    }

    pub fn cell(at: UOVec4) -> Self {
        Self { object: None, x: at.x, y: at.y, z: at.z }
    }

    /// Its cell, in world space.
    pub fn cell_corner(&self) -> Vec3 {
        UOVec3::new(self.x, self.y, self.z).to_vec3()
    }

    /// How far above its object or its cell a flight starts or ends, in world units.
    pub fn aim_height(&self) -> f32 {
        let aim_z = if self.object.is_some() { MOBILE_AIM_Z } else { 0 };
        scale_uo_z_to_bevy_units(aim_z.into())
    }
}

/// What a packet 0x70, 0xC0 or 0xC7 asks for, field by field. Left out are the sound of the explosion, and the second
/// serial and the layer, which the client copies and never uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct EffectRequest {
    pub kind: EffectKind,
    pub map_id: u8,
    /// Where the effect plays, or starts when it is moving.
    pub source: EffectEnd,
    /// Where a moving effect ends.
    pub target: EffectEnd,
    /// The item whose frames or particles show; 0 for none.
    pub item: u16,
    /// Of a moving effect; the clients read it differently ([`Flight::new`]).
    pub speed: u8,
    /// In ticks of [`EFFECT_TICK`]; 0 for one pass of the frames ([`Self::time_limit`]).
    pub duration: u8,
    /// The frames of a moving effect are not turned to its flight.
    pub fixed_direction: bool,
    /// Bit 0 of the packet's explode byte: an explosion follows the flight.
    pub explodes: bool,
    /// Bit 1 of the packet's explode byte: the effect flies back to the source.
    pub returns: bool,
    /// As sent: the frames are drawn with the hue one higher, and with none for 0.
    pub hue: u16,
    pub render_mode: u8,
    /// The particle effect of a fixed one; 0 for the item's own.
    pub effect: u16,
    /// The particle effect of the explosion; 0 for none given.
    pub explode_effect: u16,
}

impl EffectRequest {
    /// The item on the object of `end`, or at its cell when it has none.
    pub fn fixed(map_id: u8, item: u16, end: EffectEnd) -> Self {
        let kind = if end.object.is_some() { EffectKind::OnObject } else { EffectKind::AtCell };
        Self {
            kind,
            map_id,
            source: end,
            target: end,
            item,
            speed: 0,
            duration: 0,
            fixed_direction: false,
            explodes: false,
            returns: false,
            hue: 0,
            render_mode: 0,
            effect: 0,
            explode_effect: 0,
        }
    }

    /// The item flying between two ends.
    pub fn moving(map_id: u8, item: u16, speed: u8, from: EffectEnd, to: EffectEnd) -> Self {
        Self { kind: EffectKind::Moving, target: to, speed, ..Self::fixed(map_id, item, from) }
    }

    /// A lightning striking `end`.
    pub fn lightning(map_id: u8, end: EffectEnd) -> Self {
        Self { kind: EffectKind::Lightning, ..Self::fixed(map_id, 0, end) }
    }

    /// How far above the feet of its object, or above its cell, a fixed effect plays, in world units.
    pub fn stand_height(&self) -> f32 {
        let is_trail = CAST_HANDS_TRAILS.contains(&self.effect) && !NOT_CAST_HANDS_TRAILS.contains(&self.effect);
        scale_uo_z_to_bevy_units(if is_trail { CAST_HANDS_Z } else { 0 }.into())
    }

    /// Whether it shows particles in `style` when the effects package has them; what it shows does not depend on the
    /// package otherwise. Without an item there are no sprites to show in their place.
    pub fn may_show_particles(&self, style: EffectStyle) -> bool {
        let has_sprites = self.item != 0 || self.kind == EffectKind::Lightning;
        style.enhanced_art && !(style.sprites && has_sprites)
    }

    /// The hue of its frames, as the hues are numbered elsewhere.
    pub fn frames_hue(&self) -> Option<u16> {
        self.hue.checked_add(1).filter(|_| self.hue != 0)
    }

    /// The hue that the particles of `entry` are chosen by, 0 for none: those of an item have the hue of its frames,
    /// those of a collection effect none.
    pub fn particle_hue(&self, entry: EntryRef) -> u32 {
        match entry {
            EntryRef::Item(_) => self.frames_hue().unwrap_or(0).into(),
            EntryRef::Collection(_) => 0,
        }
    }

    /// When its frames and its looping particles stop, counted from its start; particles that do not loop end by
    /// themselves. `None`: when it is cleared, its object goes or its flight is over. `frames_pass` is how long the
    /// frames of its item take ([`FrameClock::pass`]).
    pub fn time_limit(&self, show: EffectShow, frames_pass: Duration) -> Option<Duration> {
        let ticks = |count: u8| EFFECT_TICK * u32::from(count);
        match show {
            _ if self.kind == EffectKind::Moving => None,
            EffectShow::LightningGumps => Some(ticks(LIGHTNING_TICKS)),
            EffectShow::Shown { frames: Some(_), .. } if self.duration == 0 => Some(frames_pass),
            _ => (self.duration != 0).then(|| ticks(self.duration)),
        }
    }

    /// Whether an explosion follows its flight. One that flies back ends without.
    pub fn ends_in_explosion(&self) -> bool {
        self.kind == EffectKind::Moving && self.explodes && !self.returns
    }

    /// The request to play where the flight of this one ends, if any: the flight back, which is the last, or the
    /// explosion.
    pub fn after_flight(&self, style: EffectStyle) -> Option<Self> {
        if self.kind == EffectKind::Moving && self.returns {
            let (source, target) = (self.target, self.source);
            return Some(Self { source, target, returns: false, explodes: false, ..*self });
        }
        if !self.ends_in_explosion() {
            return None;
        }
        let on_cell = self.target.object.is_none();
        let item = if on_cell && !style.enhanced_art { EXPLOSION_ITEM_ON_CELL } else { EXPLOSION_ITEM };
        // As the effect of an explosion, the number that means the item alone elsewhere is an entry without a file.
        let effect = if self.explode_effect == EFFECT_ITEM_ALONE { EFFECT_NONE } else { self.explode_effect };
        let explosion = Self::fixed(self.map_id, item, self.target);
        Some(Self { effect, hue: self.hue, render_mode: self.render_mode, ..explosion })
    }
}

/// The package's id of the collection entry that packets call `packet_id`; `None` for 0, which names none.
pub fn effect_collection_id(packet_id: u16) -> Option<u32> {
    packet_id.checked_sub(1).map(u32::from)
}

/// What a request depends on in how the world is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EffectStyle {
    /// The world is drawn with the Enhanced art, not the Classic one.
    pub enhanced_art: bool,
    /// The setting that shows sprites instead of particles.
    pub sprites: bool,
}

/// An entry of the effects package, by the package's id.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryRef {
    Collection(u32),
    Item(u16),
}

/// What a request shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EffectShow {
    Nothing,
    /// The frames of an item, the particles of an entry, or both.
    Shown { frames: Option<u16>, particles: Option<EntryRef> },
    /// The lightning of the Classic client.
    LightningGumps,
}

/// What `request` shows in `style`; `package` is the effects package, if there is one. The Classic client knows only
/// the frames of items. The Enhanced Client draws a fixed effect that names one as that effect alone, and a moving one
/// as the particles of its item, whatever effect it names.
pub fn resolve_request(
    request: &EffectRequest,
    style: EffectStyle,
    package: Option<&EffectsEcPackage>,
) -> EffectShow {
    let item_frames = Some(request.item).filter(|&item| item != 0);
    let package = package.filter(|_| request.may_show_particles(style));
    let collection_entry = |effect: u16| {
        let id = effect_collection_id(effect)?;
        package?.collection_roots(id).map(|_| EntryRef::Collection(id))
    };
    let item_entry = || package?.tileart_roots(request.item.into()).map(|_| EntryRef::Item(request.item));

    let (frames, particles) = match (request.kind, request.effect) {
        (EffectKind::Lightning, _) => match collection_entry(EFFECT_LIGHTNING) {
            Some(lightning) => (None, Some(lightning)),
            None => return EffectShow::LightningGumps,
        },
        // The Classic form, and all there is without a package.
        _ if package.is_none() => (item_frames, None),
        (_, EFFECT_ITEM_ALONE) => (item_frames, None),
        (EffectKind::Moving, _) => match item_entry() {
            Some(particles) => (None, Some(particles)),
            None => (item_frames, None),
        },
        (_, EFFECT_NONE) => (None, None),
        (_, 0) => (item_frames, item_entry()),
        (_, effect) => match collection_entry(effect) {
            Some(particles) => (None, Some(particles)),
            None => {
                warn_of_missing_effect(effect);
                (item_frames, None)
            }
        },
    };
    match (frames, particles) {
        (None, None) => EffectShow::Nothing,
        _ => EffectShow::Shown { frames, particles },
    }
}

/// Once for each effect.
fn warn_of_missing_effect(effect: u16) {
    static WARNED: Mutex<BTreeSet<u16>> = Mutex::new(BTreeSet::new());
    if WARNED.lock().insert(effect) {
        console_logger::one(LogSev::Warn, LogAbout::Renderer,
            &format!("Effect {effect} is not in the effects package: at most the item of its request shows."));
    }
}

/// How the frames of an item follow each other in an effect: its `animdata.mul` record, counted in [`EFFECT_TICK`]s
/// from the effect's start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameClock {
    frame_count: u8,
    /// How long a frame stays.
    frame_time: Duration,
    /// The last frame stays (the tile flag PlayAnimOnce), else the frames start again.
    play_once: bool,
}

impl FrameClock {
    /// The Classic lightning's: a picture each tick.
    pub const LIGHTNING: Self = Self { frame_count: LIGHTNING_TICKS, frame_time: EFFECT_TICK, play_once: true };

    /// `record` is `None` for an item that does not animate: one frame of one tick.
    pub fn new(record: Option<&TileMetaClassicItemAnimation>, play_once: bool) -> Self {
        let (frame_count, ticks) = record.map_or((1, 1), |record| (record.frame_count, record.frame_interval.max(1)));
        Self { frame_count, frame_time: EFFECT_TICK * u32::from(ticks), play_once }
    }

    /// How long all frames take.
    pub fn pass(&self) -> Duration {
        self.frame_time * u32::from(self.frame_count)
    }

    /// Which of the item's frames shows at `age`.
    pub fn frame(&self, age: Duration) -> usize {
        let count = usize::from(self.frame_count);
        let begun = (age.as_nanos() / self.frame_time.as_nanos()) as usize;
        if self.play_once { begun.min(count - 1) } else { begun % count }
    }
}

/// Where a moving effect is, in world space. Its target may move under it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Flight {
    position: Vec3,
    /// Right and down on screen, of length 1; 0 while it has not had a way to go.
    heading: Vec2,
    pace: FlightPace,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum FlightPace {
    /// The Classic client's: this many screen pixels a second.
    Pixels(f32),
    /// The Enhanced Client's: this much time is left.
    Time(Duration),
}

impl Flight {
    /// A flight of a request's `speed` at the pace of the client whose art is drawn. Its ends lie
    /// [`EffectEnd::aim_height`] above their object or cell.
    pub fn new(speed: u8, style: EffectStyle, from: Vec3, to: Vec3) -> Self {
        let pace = if style.enhanced_art {
            FlightPace::Time(Duration::from_secs_f32(enhanced_flight_seconds(from.xz().distance(to.xz()), speed)))
        } else {
            FlightPace::Pixels(classic_flight_px_per_second(speed))
        };
        Self { position: from, heading: screen_px(to - from).normalize_or_zero(), pace }
    }

    /// Moves on towards `target`; whether it has arrived.
    pub fn step(&mut self, elapsed: Duration, target: Vec3) -> bool {
        let way = target - self.position;
        let way_px = screen_px(way);
        self.heading = way_px.normalize_or(self.heading);
        let (share, arrived) = match &mut self.pace {
            FlightPace::Pixels(per_second) => {
                let left_px = way_px.length() - *per_second * elapsed.as_secs_f32();
                (1.0 - (left_px / way_px.length()).max(0.0), left_px <= CLASSIC_ARRIVAL_PX)
            }
            FlightPace::Time(left) => {
                let share = elapsed.as_secs_f32() / left.as_secs_f32();
                *left = left.saturating_sub(elapsed);
                (share.min(1.0), left.is_zero())
            }
        };
        self.position += way * share;
        arrived
    }

    pub fn position(&self) -> Vec3 {
        self.position
    }

    /// The direction on screen it flies in, right and down, of length 1; 0 when it had no way to go.
    pub fn screen_direction(&self) -> [f32; 2] {
        self.heading.to_array()
    }
}

/// How far apart two places are on screen that are `delta` apart in the world: right and up in effect units, as
/// `effect_player`'s `OneShot::step` takes the way an effect has come.
pub fn screen_effect_units(delta: Vec3) -> [f32; 2] {
    let moved = screen_px(delta) / PX_PER_EFFECT_UNIT;
    [moved.x, -moved.y]
}

/// How far apart two places are on screen that are `delta` apart in the world: right and down, in pixels at zoom 1.
fn screen_px(delta: Vec3) -> Vec2 {
    let half_tile = UO_TILE_PIXEL_SIZE / 2.0;
    Vec2::new((delta.x - delta.z) * half_tile, (delta.x + delta.z) * half_tile - delta.y * UO_TILE_PIXEL_SIZE)
}

/// The Classic client moves an effect by twice its speed and 6 more pixels each tick.
fn classic_flight_px_per_second(speed: u8) -> f32 {
    const PX_PER_TICK_PER_SPEED: f32 = 2.0;
    const SPEED_OFFSET: f32 = 3.0;
    (f32::from(speed) + SPEED_OFFSET) * PX_PER_TICK_PER_SPEED / EFFECT_TICK.as_secs_f32()
}

/// How long the Enhanced Client takes for `cells` cells of ground, at least 1.
fn enhanced_flight_seconds(cells: f32, speed: u8) -> f32 {
    const CELLS_PER_SECOND_PER_SPEED: f32 = 2.0;
    const CELLS_PER_SECOND_ADDED: f32 = 6.0;
    cells.max(1.0) / (CELLS_PER_SECOND_PER_SPEED * f32::from(speed.max(1)) + CELLS_PER_SECOND_ADDED)
}

#[cfg(test)]
mod tests {
    use super::*;
    use effect_player::test_package::{self, TestPackage, ids};

    const MAP: u8 = 0;
    const CELL: EffectEnd = EffectEnd { object: None, x: 1420, y: 1690, z: 5 };
    const PLAYER: EffectEnd = EffectEnd { object: Some(EffectObject::Player), x: 1410, y: 1690, z: 0 };

    const CLASSIC: EffectStyle = EffectStyle { enhanced_art: false, sprites: false };
    const SPRITES: EffectStyle = EffectStyle { enhanced_art: true, sprites: true };
    const PARTICLES: EffectStyle = EffectStyle { enhanced_art: true, sprites: false };

    /// An item with an effect in the test package, and one without.
    const EFFECT_ITEM: u16 = ids::TILE as u16;
    const PLAIN_ITEM: u16 = EFFECT_ITEM - 1;
    /// A collection effect of the test package as packets call it, and one it lacks.
    const EFFECT: u16 = ids::PLAIN as u16 + 1;
    const MISSING_EFFECT: u16 = 5048;

    const FRAMES: Option<EntryRef> = None;
    const ITEM_PARTICLES: Option<EntryRef> = Some(EntryRef::Item(EFFECT_ITEM));
    const EFFECT_PARTICLES: Option<EntryRef> = Some(EntryRef::Collection(ids::PLAIN));

    fn shown(frames: u16, particles: Option<EntryRef>) -> EffectShow {
        EffectShow::Shown { frames: Some(frames), particles }
    }

    fn particles_alone(particles: Option<EntryRef>) -> EffectShow {
        EffectShow::Shown { frames: None, particles }
    }

    #[test]
    fn resolve_request_follows_the_table() {
        let (package, _) = test_package::open(TestPackage::standard());
        let show = |request: EffectRequest, style| resolve_request(&request, style, Some(&package));
        let fixed = |item, effect| EffectRequest { effect, ..EffectRequest::fixed(MAP, item, CELL) };
        let moving = |item, effect| EffectRequest { effect, ..EffectRequest::moving(MAP, item, 5, PLAYER, CELL) };

        // The request, then what the Classic form and the particles show.
        let rows = [
            (fixed(EFFECT_ITEM, EFFECT_NONE), shown(EFFECT_ITEM, FRAMES), EffectShow::Nothing),
            (fixed(EFFECT_ITEM, EFFECT_ITEM_ALONE), shown(EFFECT_ITEM, FRAMES), shown(EFFECT_ITEM, FRAMES)),
            (fixed(EFFECT_ITEM, 0), shown(EFFECT_ITEM, FRAMES), shown(EFFECT_ITEM, ITEM_PARTICLES)),
            (fixed(PLAIN_ITEM, 0), shown(PLAIN_ITEM, FRAMES), shown(PLAIN_ITEM, FRAMES)),
            (fixed(EFFECT_ITEM, EFFECT), shown(EFFECT_ITEM, FRAMES), particles_alone(EFFECT_PARTICLES)),
            (fixed(EFFECT_ITEM, MISSING_EFFECT), shown(EFFECT_ITEM, FRAMES), shown(EFFECT_ITEM, FRAMES)),
            (moving(EFFECT_ITEM, 0), shown(EFFECT_ITEM, FRAMES), particles_alone(ITEM_PARTICLES)),
            (moving(EFFECT_ITEM, EFFECT), shown(EFFECT_ITEM, FRAMES), particles_alone(ITEM_PARTICLES)),
            (moving(EFFECT_ITEM, EFFECT_ITEM_ALONE), shown(EFFECT_ITEM, FRAMES), shown(EFFECT_ITEM, FRAMES)),
            (moving(PLAIN_ITEM, 0), shown(PLAIN_ITEM, FRAMES), shown(PLAIN_ITEM, FRAMES)),
        ];
        for (request, classic, particles) in rows {
            assert_eq!(show(request, CLASSIC), classic, "{request:?}");
            assert_eq!(show(request, SPRITES), classic, "{request:?}");
            assert_eq!(show(request, PARTICLES), particles, "{request:?}");
        }

        // An effect without an item has no sprites: only the Classic art shows nothing.
        let alone = fixed(0, EFFECT);
        assert_eq!(show(alone, CLASSIC), EffectShow::Nothing);
        assert_eq!(show(alone, SPRITES), particles_alone(EFFECT_PARTICLES));
        assert_eq!(show(alone, PARTICLES), particles_alone(EFFECT_PARTICLES));
        for effect in [0, EFFECT_NONE, EFFECT_ITEM_ALONE, MISSING_EFFECT] {
            assert_eq!(show(fixed(0, effect), PARTICLES), EffectShow::Nothing, "{effect}");
        }

        // The test package has no lightning. Without a package everything has its Classic form.
        let lightning = EffectRequest::lightning(MAP, CELL);
        for style in [CLASSIC, SPRITES, PARTICLES] {
            assert_eq!(show(lightning, style), EffectShow::LightningGumps);
        }
        assert_eq!(resolve_request(&fixed(EFFECT_ITEM, EFFECT), PARTICLES, None), shown(EFFECT_ITEM, FRAMES));
    }

    #[test]
    fn packets_number_the_collection_one_higher() {
        assert_eq!(effect_collection_id(0), None);
        assert_eq!(effect_collection_id(1), Some(0));
        assert_eq!(effect_collection_id(EFFECT_LIGHTNING), Some(666));
    }

    #[test]
    fn a_fixed_effect_follows_an_object_and_stays_on_a_cell() {
        assert_eq!(EffectRequest::fixed(MAP, EFFECT_ITEM, CELL).kind, EffectKind::AtCell);
        assert_eq!(EffectRequest::fixed(MAP, EFFECT_ITEM, PLAYER).kind, EffectKind::OnObject);
    }

    #[test]
    fn the_casting_trails_play_above_the_feet() {
        let height = |effect| EffectRequest { effect, ..EffectRequest::fixed(MAP, 0, PLAYER) }.stand_height();
        for effect in [9001, 9042, 9070] {
            assert_eq!(height(effect), scale_uo_z_to_bevy_units(CAST_HANDS_Z.into()), "{effect}");
        }
        // 5067 is the cast of Mysticism, which draws at the height of the hands by itself.
        for effect in [0, 5067, 9043, 9053, 9071] {
            assert_eq!(height(effect), 0.0, "{effect}");
        }
    }

    /// The seconds the flight takes in steps of `step`, with the target where it was.
    fn flight_seconds(mut flight: Flight, target: Vec3, step: Duration) -> f32 {
        let mut steps = 1;
        while !flight.step(step, target) {
            steps += 1;
        }
        (step * steps).as_secs_f32()
    }

    #[test]
    fn flights_take_the_clients_times() {
        const STEP: Duration = Duration::from_millis(1);
        const SLACK: f32 = 0.002;
        // Ten cells east: 220 pixels right and 220 down. Far from the origin such short steps would be rounded.
        let from = Vec3::ZERO;
        let to = Vec3::X * 10.0;

        // Speeds 5, 7 and 10 are 16, 20 and 26 cells a second in the Enhanced Client; 0 counts as 1.
        for (speed, cells_per_second) in [(5, 16.0), (7, 20.0), (10, 26.0), (1, 8.0), (0, 8.0)] {
            assert_eq!(enhanced_flight_seconds(10.0, speed), 10.0 / cells_per_second);
            let seconds = flight_seconds(Flight::new(speed, PARTICLES, from, to), to, STEP);
            assert!((seconds - 10.0 / cells_per_second).abs() < SLACK, "speed {speed}: {seconds}");
        }
        assert_eq!(enhanced_flight_seconds(0.2, 5), enhanced_flight_seconds(1.0, 5));

        // The Classic client flies (speed + 3) x 2 pixels each 50 ms and stops 24 pixels short.
        for (speed, px_per_second) in [(5, 320.0), (7, 400.0), (10, 520.0), (0, 120.0)] {
            assert!((classic_flight_px_per_second(speed) - px_per_second).abs() < 1e-3);
            let way_px = 220.0 * SQRT_2 - CLASSIC_ARRIVAL_PX;
            let seconds = flight_seconds(Flight::new(speed, CLASSIC, from, to), to, STEP);
            assert!((seconds - way_px / px_per_second).abs() < SLACK, "speed {speed}: {seconds}");
        }
        // A flight that starts at its target is over at once.
        assert!(Flight::new(5, CLASSIC, from, from).step(STEP, from));
    }

    #[test]
    fn a_flight_follows_its_target_and_ends_there() {
        let from = Vec3::new(1400.0, 0.0, 1600.0);
        let to = from + Vec3::X * 8.0;
        let mut flight = Flight::new(1, PARTICLES, from, to);
        assert!(!flight.step(Duration::from_millis(500), to));
        assert!(flight.position().distance(from + Vec3::X * 4.0) < 1e-3, "{flight:?}");
        let [right, down] = flight.screen_direction();
        assert!((right - 1.0 / SQRT_2).abs() < 1e-6 && (down - 1.0 / SQRT_2).abs() < 1e-6);

        // The target goes four cells south: the rest of the way leads straight down on screen.
        let moved = to + Vec3::Z * 4.0;
        assert!(flight.step(Duration::from_millis(500), moved));
        assert!(flight.position().distance(moved) < 1e-3, "{flight:?}");
        let [right, down] = flight.screen_direction();
        assert!(right.abs() < 1e-6 && (down - 1.0).abs() < 1e-6, "{right}, {down}");
    }

    /// A cell east is as far right as down, and a step of z the 0.12856 up that the client's offsets take for it.
    #[test]
    fn particles_move_in_effect_units() {
        let [right, up] = screen_effect_units(UOVec3::new(3, 0, 10).to_vec3());
        assert!((right - 3.0 / SQRT_2).abs() < 1e-4, "{right}");
        assert!((up - (1.2856 - 3.0 / SQRT_2)).abs() < 1e-4, "{up}");
    }

    #[test]
    fn a_mobile_is_aimed_at_above_its_cell() {
        assert_eq!(CELL.cell_corner(), UOVec3::new(1420, 1690, 5).to_vec3());
        assert_eq!(CELL.aim_height(), 0.0);
        assert_eq!(PLAYER.aim_height(), scale_uo_z_to_bevy_units(f32::from(MOBILE_AIM_Z)));
    }

    #[test]
    fn only_the_particles_of_an_item_take_the_hue() {
        let request = |hue| EffectRequest { hue, ..EffectRequest::fixed(MAP, EFFECT_ITEM, CELL) };
        assert_eq!(request(0).particle_hue(EntryRef::Item(EFFECT_ITEM)), 0);
        assert_eq!(request(32).particle_hue(EntryRef::Item(EFFECT_ITEM)), 33);
        assert_eq!(request(32).particle_hue(EntryRef::Collection(ids::PLAIN)), 0);
    }

    #[test]
    fn a_returning_effect_does_not_explode() {
        let there = EffectRequest {
            returns: true,
            explodes: true,
            explode_effect: EFFECT,
            ..EffectRequest::moving(MAP, EFFECT_ITEM, 5, PLAYER, CELL)
        };
        let back = there.after_flight(PARTICLES).expect("it flies back");
        assert_eq!((back.kind, back.source, back.target), (EffectKind::Moving, CELL, PLAYER));
        assert_eq!((back.item, back.speed), (there.item, there.speed));
        assert_eq!(back.after_flight(PARTICLES), None);
    }

    #[test]
    fn a_flight_ends_in_its_explosion() {
        let to_cell = EffectRequest {
            explodes: true,
            explode_effect: EFFECT,
            hue: 32,
            render_mode: 3,
            ..EffectRequest::moving(MAP, EFFECT_ITEM, 5, PLAYER, CELL)
        };
        let to_object = EffectRequest { target: PLAYER, ..to_cell };
        for (flight, style, item) in [
            (to_cell, CLASSIC, EXPLOSION_ITEM_ON_CELL),
            (to_cell, SPRITES, EXPLOSION_ITEM),
            (to_cell, PARTICLES, EXPLOSION_ITEM),
            (to_object, CLASSIC, EXPLOSION_ITEM),
            (to_object, PARTICLES, EXPLOSION_ITEM),
        ] {
            let explosion = flight.after_flight(style).expect("it explodes");
            let expected = EffectRequest::fixed(MAP, item, flight.target);
            assert_eq!(explosion, EffectRequest { effect: EFFECT, hue: 32, render_mode: 3, ..expected });
            assert_eq!(explosion.after_flight(style), None);
        }
        assert_eq!(EffectRequest { explodes: false, ..to_cell }.after_flight(PARTICLES), None);
    }

    /// 9502 asks for the item alone as the effect of a fixed request, but not as that of an explosion.
    #[test]
    fn an_explosion_without_a_file_shows_nothing_as_particles() {
        let (package, _) = test_package::open(TestPackage::standard());
        for explode_effect in [EFFECT_NONE, EFFECT_ITEM_ALONE] {
            let flight = EffectRequest::moving(MAP, 0, 5, CELL, CELL);
            let flight = EffectRequest { explodes: true, explode_effect, ..flight };
            let show = |style| resolve_request(&flight.after_flight(style).unwrap(), style, Some(&package));
            assert_eq!(show(PARTICLES), EffectShow::Nothing);
            assert_eq!(show(CLASSIC), shown(EXPLOSION_ITEM_ON_CELL, FRAMES));
        }
    }

    fn frame_clock(frame_count: u8, frame_interval: u8, play_once: bool) -> FrameClock {
        let record = TileMetaClassicItemAnimation { frame_count, frame_interval, ..Default::default() };
        FrameClock::new(Some(&record), play_once)
    }

    #[test]
    fn duration_zero_is_one_pass_of_the_frames() {
        let pass = frame_clock(16, 2, false).pass();
        assert_eq!(pass, EFFECT_TICK * 32);
        let request = EffectRequest::fixed(MAP, EFFECT_ITEM, CELL);
        let frames = shown(EFFECT_ITEM, ITEM_PARTICLES);
        assert_eq!(request.time_limit(frames, pass), Some(pass));
        let timed = EffectRequest { duration: 15, ..request };
        assert_eq!(timed.time_limit(frames, pass), Some(EFFECT_TICK * 15));

        // Particles alone go on until they are cleared, unless the request gives them a duration.
        let particles = particles_alone(EFFECT_PARTICLES);
        assert_eq!(request.time_limit(particles, pass), None);
        assert_eq!(timed.time_limit(particles, pass), Some(EFFECT_TICK * 15));

        let lightning = EffectRequest::lightning(MAP, CELL);
        assert_eq!(lightning.time_limit(EffectShow::LightningGumps, pass), Some(Duration::from_millis(300)));
        let flight = EffectRequest { duration: 15, ..EffectRequest::moving(MAP, EFFECT_ITEM, 5, PLAYER, CELL) };
        assert_eq!(flight.time_limit(shown(EFFECT_ITEM, FRAMES), pass), None);
    }

    #[test]
    fn frames_loop_or_hold_the_last() {
        let looping = frame_clock(3, 2, false);
        let once = frame_clock(3, 2, true);
        let ages = [0, 99, 100, 299, 300, 450].map(Duration::from_millis);
        assert_eq!(ages.map(|age| looping.frame(age)), [0, 0, 1, 2, 0, 1]);
        assert_eq!(ages.map(|age| once.frame(age)), [0, 0, 1, 2, 2, 2]);
        // An interval of 0 is in the files, and an item without a record is a still picture.
        assert_eq!(frame_clock(4, 0, false).pass(), EFFECT_TICK * 4);
        let still = FrameClock::new(None, false);
        assert_eq!((still.pass(), still.frame(Duration::from_secs(1))), (EFFECT_TICK, 0));
    }
}
