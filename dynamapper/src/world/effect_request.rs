//! The one-shot effects as a server asks for them, and what the clients make of them: the fields of the packets 0x70,
//! 0xC0 and 0xC7 ([`EffectRequest`]), the settings that choose how effects are drawn ([`EffectDisplay`],
//! [`EffectFrameArt`]), the pictures and particles that show a request in a render style ([`resolve_request`]), its
//! duration, its flight ([`Flight`]) and what follows the flight ([`EffectRequest::after_flight`]). Nothing here draws
//! or keeps what plays.
//!
//! Every effect number here is a packet's; the package numbers its collection entries one lower
//! ([`effect_collection_id`]).

use std::collections::BTreeSet;
use std::f32::consts::SQRT_2;
use std::ops::RangeInclusive;
use std::time::Duration;

use bevy::math::{Vec2, Vec3, Vec3Swizzles};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use udd_assets::tilemeta::item_animations::TileMetaClassicItemAnimation;

use super::coords::{UOVec3, UOVec4, scale_uo_z_to_bevy_units};
use super::effect_package::EffectPackage;
use super::placed::{PlacedEffect, PlacedFlight, PlacedId, PlacedKind, PlacedObject, PlacedObjects};
use crate::console_logger::{self, LogAbout, LogSev};
use crate::render::statics::static_batches::STATIC_HUE_ID_MASK;
use crate::render::view::camera::UO_TILE_PIXEL_SIZE;

/// The tick the Classic client counts the durations and the frames of effects in, half a tick of its animated statics.
pub const EFFECT_TICK: Duration = Duration::from_millis(50);

/// The `parteffect` of a request that shows nothing in the Enhanced Client.
pub const EFFECT_NONE: u16 = 9501;
/// The `parteffect` of a request that shows its item without the item's particles.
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

/// Two pieces of the lava falls whose records name files that no client has, each with the piece whose effect it plays:
/// the wall below it, which looks the same, and the other end of the foot, as with the falls that face the other way.
/// The client has holes there, and the stand-in pictures would shine out of the duller effects around them.
pub const LAVA_WITHOUT_EFFECT: [(u16, u16); 2] = [(0x1A1E, 0x1A23), (0x1A6D, 0x1A65)];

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

/// How the KDL files that hold effects name their fields: the spells' (`super::spells`) and the scene files'
/// (`super::scene_file`).
pub mod properties {
    pub const EFFECT_PROPERTY: &str = "effect";
    pub const PARTEFFECT_PROPERTY: &str = "parteffect";
    pub const HUE_PROPERTY: &str = "hue";
    pub const DURATION_PROPERTY: &str = "duration";
    pub const MODE_PROPERTY: &str = "mode";
    pub const SPEED_PROPERTY: &str = "speed";
    pub const EXPLODE_PARTEFFECT_PROPERTY: &str = "explode-parteffect";
}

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

    /// Where a flight starts or ends while its object is on its cell, in world space.
    fn aim(&self) -> Vec3 {
        self.cell_corner() + Vec3::Y * self.aim_height()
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
    /// The animated item whose frames or particles show; 0 for none.
    pub effect: u16,
    /// Of a moving effect; the clients read it differently ([`Flight::new`]).
    pub speed: u8,
    /// In ticks of [`EFFECT_TICK`]; 0 for one pass of the frames ([`Self::frames_limit`]).
    pub duration: u8,
    /// The frames of a moving effect are not turned to its flight.
    pub fixed_direction: bool,
    /// Bit 0 of the packet's explode byte: an explosion follows the flight.
    pub explodes: bool,
    /// Bit 1 of the packet's explode byte: the effect flies back to the source.
    pub returns: bool,
    /// The hue drawn, as the hues are numbered elsewhere, 0 for none; the packets' is another ([`hue_drawn`]).
    pub hue: u16,
    pub render_mode: u8,
    /// The particle effect of a fixed one; 0 for the item's own.
    pub parteffect: u16,
    /// The particle effect of the explosion; 0 for none given.
    pub explode_parteffect: u16,
}

impl EffectRequest {
    /// The item `effect` on the object of `end`, or at its cell when it has none.
    pub fn fixed(map_id: u8, effect: u16, end: EffectEnd) -> Self {
        let kind = if end.object.is_some() { EffectKind::OnObject } else { EffectKind::AtCell };
        Self {
            kind,
            map_id,
            source: end,
            target: end,
            effect,
            speed: 0,
            duration: 0,
            fixed_direction: false,
            explodes: false,
            returns: false,
            hue: 0,
            render_mode: 0,
            parteffect: 0,
            explode_parteffect: 0,
        }
    }

    /// The item `effect` flying between two ends.
    pub fn moving(map_id: u8, effect: u16, speed: u8, from: EffectEnd, to: EffectEnd) -> Self {
        Self { kind: EffectKind::Moving, target: to, speed, ..Self::fixed(map_id, effect, from) }
    }

    /// A lightning striking `end`.
    pub fn lightning(map_id: u8, end: EffectEnd) -> Self {
        Self { kind: EffectKind::Lightning, ..Self::fixed(map_id, 0, end) }
    }

    /// What the placed effect `object` plays; `None` for an object of another kind, and for a flight that ends off the
    /// cells, which the store refuses.
    pub fn of_placed(object: &PlacedObject) -> Option<Self> {
        let PlacedKind::Effect(placed) = object.kind else { return None };
        let start = EffectEnd { object: None, x: object.x, y: object.y, z: object.z };
        let request = match placed.flight {
            None => Self::fixed(object.map_id, placed.effect, start),
            Some(PlacedFlight { to: [x, y, z], speed, explode_parteffect }) => {
                let end = EffectEnd {
                    object: None,
                    x: u16::try_from(i32::from(start.x) + x).ok()?,
                    y: u16::try_from(i32::from(start.y) + y).ok()?,
                    z: i16::try_from(i32::from(start.z) + z).ok()?,
                };
                Self {
                    explodes: explode_parteffect.is_some(),
                    explode_parteffect: explode_parteffect.unwrap_or_default(),
                    ..Self::moving(object.map_id, placed.effect, speed, start, end)
                }
            }
        };
        let PlacedEffect { parteffect, duration, render_mode, .. } = placed;
        Some(Self { parteffect, duration, render_mode, hue: object.hue, ..request })
    }

    /// How far above the feet of its object, or above its cell, a fixed effect plays, in world units.
    pub fn stand_height(&self) -> f32 {
        let is_trail =
            CAST_HANDS_TRAILS.contains(&self.parteffect) && !NOT_CAST_HANDS_TRAILS.contains(&self.parteffect);
        scale_uo_z_to_bevy_units(if is_trail { CAST_HANDS_Z } else { 0 }.into())
    }

    /// Whether it shows particles in `style` when the effects package has them; what it shows does not depend on the
    /// package otherwise. Without frames there is nothing to show in their place.
    pub fn may_show_particles(&self, style: EffectStyle) -> bool {
        style.enhanced_art && (style.display.shows_particles() || self.frame_form().is_none())
    }

    /// The frames it has.
    fn frame_form(&self) -> Option<FrameForm> {
        match (self.kind, self.effect) {
            (EffectKind::Lightning, _) => Some(FrameForm::Lightning),
            (_, 0) => None,
            (_, item) => Some(FrameForm::Item(item)),
        }
    }

    /// The hue that the particles of `entry` are chosen by, 0 for none: those of an item have the hue of its frames,
    /// those of a collection effect none.
    pub fn particle_hue(&self, entry: EntryRef) -> u32 {
        match entry {
            EntryRef::Item(_) => (self.hue & STATIC_HUE_ID_MASK).into(),
            EntryRef::Collection(_) => 0,
        }
    }

    /// When its frames stop, counted from its start. `None`: when it is cleared, its object goes or its flight is over.
    /// `frames_pass` is how long the frames of its item take ([`FrameClock::pass`]).
    pub fn frames_limit(&self, frames_pass: Duration) -> Option<Duration> {
        match self.kind {
            EffectKind::Moving => None,
            EffectKind::Lightning => Some(EFFECT_TICK * u32::from(LIGHTNING_TICKS)),
            EffectKind::AtCell | EffectKind::OnObject => self.sent_duration().or(Some(frames_pass)),
        }
    }

    /// As [`Self::frames_limit`], for the particles of `entry` when they loop; the others end by themselves. Those of
    /// its item stop with its frames.
    pub fn particles_limit(&self, entry: EntryRef, frames_pass: Duration) -> Option<Duration> {
        match (self.kind, entry) {
            (EffectKind::Moving, _) => None,
            (_, EntryRef::Item(_)) => self.sent_duration().or(Some(frames_pass)),
            (_, EntryRef::Collection(_)) => self.sent_duration(),
        }
    }

    fn sent_duration(&self) -> Option<Duration> {
        (self.duration != 0).then(|| EFFECT_TICK * u32::from(self.duration))
    }

    /// How long it has to show something, if its fields say so: a flight the time it takes, the others their duration.
    fn sent_time(&self, style: EffectStyle) -> Option<Duration> {
        if self.kind != EffectKind::Moving {
            return self.sent_duration();
        }
        let (from, to) = (self.source.aim(), self.target.aim());
        Some(Flight::new(self.speed, style, from, to).time_left(to))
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
        let effect = if on_cell && !style.enhanced_art { EXPLOSION_ITEM_ON_CELL } else { EXPLOSION_ITEM };
        // As the effect of an explosion, the number that means the item alone elsewhere is an entry without a file.
        let parteffect =
            if self.explode_parteffect == EFFECT_ITEM_ALONE { EFFECT_NONE } else { self.explode_parteffect };
        let explosion = Self::fixed(self.map_id, effect, self.target);
        Some(Self { parteffect, hue: self.hue, render_mode: self.render_mode, ..explosion })
    }
}

/// The package's id of the collection entry that packets call `packet_id`; `None` for 0, which names none.
pub fn effect_collection_id(packet_id: u16) -> Option<u32> {
    packet_id.checked_sub(1).map(u32::from)
}

/// How effects are drawn in the Enhanced art styles (`world_rendering.effect_display`), those of the placed items and
/// the requested ones. Classic art draws their frames ([`EffectStyle::new`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EffectDisplay {
    /// The pictures of their items, one after the other.
    #[default]
    Frames,
    /// The particles of the Enhanced Client; what has none shows its frames, and what has only a trail in flight both.
    Particles,
    /// The particles over the frames.
    Both,
}

impl EffectDisplay {
    pub const ALL: [Self; 3] = [Self::Frames, Self::Particles, Self::Both];

    pub fn label(self) -> &'static str {
        match self {
            Self::Frames => "Animation Frames",
            Self::Particles => "Particle Effects",
            Self::Both => "Both",
        }
    }

    /// Whether all that has particles shows its frames too.
    pub fn shows_frames(self) -> bool {
        self != Self::Particles
    }

    /// Whether what has frames shows its particles too.
    pub fn shows_particles(self) -> bool {
        self != Self::Frames
    }
}

/// Which pictures the frames of an effect are in the Enhanced art styles (`world_rendering.effect_frames`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EffectFrameArt {
    /// Those of the Classic client.
    Classic,
    /// The painted ones of the Enhanced Client, where it has one for every frame; else those of the Classic client.
    #[default]
    Enhanced,
}

impl EffectFrameArt {
    pub const ALL: [Self; 2] = [Self::Classic, Self::Enhanced];

    pub fn label(self) -> &'static str {
        match self {
            Self::Classic => "Classic",
            Self::Enhanced => "Enhanced",
        }
    }
}

/// The hue that is drawn for the hue `sent` in a packet, which numbers them one lower: 0 is none, in both.
pub const fn hue_drawn(sent: u16) -> u16 {
    if sent == 0 { 0 } else { sent.wrapping_add(1) }
}

/// What an effect depends on in how the world is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EffectStyle {
    /// The world is drawn with the Enhanced art, not the Classic one.
    pub enhanced_art: bool,
    pub display: EffectDisplay,
    pub frame_art: EffectFrameArt,
}

impl EffectStyle {
    /// Classic art has only the Classic frames, whatever is set.
    pub const fn new(enhanced_art: bool, display: EffectDisplay, frame_art: EffectFrameArt) -> Self {
        if enhanced_art {
            Self { enhanced_art, display, frame_art }
        } else {
            Self { enhanced_art, display: EffectDisplay::Frames, frame_art: EffectFrameArt::Classic }
        }
    }
}

/// An entry of the effects package, by the package's id.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryRef {
    Collection(u32),
    Item(u16),
}

/// The frames of a request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameForm {
    Item(u16),
    /// The gumps of the Classic client's lightning.
    Lightning,
}

/// What a request shows: frames, particles, the particles over the frames, or neither for nothing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EffectShow {
    pub frames: Option<FrameForm>,
    pub particles: Option<EntryRef>,
}

/// What `request` shows in `style`; `package` is the effects package, if there is one. A request has the frames of its
/// item, and as the Enhanced Client draws it the particles of the effect it names, or of its item when it names none or
/// is a moving one. The style shows either or both, and what has only one of the two shows that. Particles of which
/// nothing would be seen ([`EffectPackage::draws`]) are none, and those that are a mere trail
/// ([`EffectPackage::draws_only_a_trail`]) never show without the frames of what flies.
pub fn resolve_request(
    request: &EffectRequest,
    style: EffectStyle,
    package: Option<&EffectPackage>,
) -> EffectShow {
    let frames = request.frame_form();
    let package = package.filter(|_| request.may_show_particles(style));
    let (flies, time) = (request.kind == EffectKind::Moving, request.sent_time(style));
    let draws = |&entry: &EntryRef| {
        package.is_some_and(|package| package.draws(entry, request.particle_hue(entry), flies, time))
    };
    let collection_entry = |parteffect: u16| {
        let id = effect_collection_id(parteffect)?;
        if package?.tables.collection_roots(id).is_none() {
            warn_of_missing_effect(parteffect);
        }
        Some(EntryRef::Collection(id)).filter(draws)
    };
    let item_entry = || {
        let like = LAVA_WITHOUT_EFFECT.iter().find(|(item, _)| *item == request.effect).map(|(_, like)| *like);
        [Some(request.effect), like].into_iter().flatten().map(EntryRef::Item).find(draws)
    };

    let particles = match (request.kind, request.parteffect) {
        (EffectKind::Lightning, _) => collection_entry(EFFECT_LIGHTNING),
        (_, EFFECT_ITEM_ALONE) => None,
        (EffectKind::Moving, _) => item_entry(),
        (_, EFFECT_NONE) => None,
        (_, 0) => item_entry(),
        (_, parteffect) => collection_entry(parteffect),
    };
    // The Enhanced Client hides the item of a fixed request with this number. The frames show where they are chosen.
    let hides_item = request.parteffect == EFFECT_NONE
        && matches!(request.kind, EffectKind::AtCell | EffectKind::OnObject)
        && package.is_some();
    let is_trail = flies && particles.zip(package).is_some_and(|(entry, package)| {
        package.draws_only_a_trail(entry, request.particle_hue(entry))
    });
    let shows_frames = style.display.shows_frames() || is_trail || particles.is_none() && !hides_item;
    EffectShow { frames: frames.filter(|_| shows_frames), particles }
}

/// Once for each effect.
fn warn_of_missing_effect(parteffect: u16) {
    static WARNED: Mutex<BTreeSet<u16>> = Mutex::new(BTreeSet::new());
    if WARNED.lock().insert(parteffect) {
        console_logger::one(LogSev::Warn, LogAbout::Renderer,
            &format!("The particle effect {parteffect} is not in the effects package: at most frames show."));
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

    /// Whether the last frame stays; else they start again.
    pub fn plays_once(&self) -> bool {
        self.play_once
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

    /// How long it still takes to `target`, if that stays where it is.
    pub fn time_left(&self, target: Vec3) -> Duration {
        match self.pace {
            FlightPace::Pixels(per_second) => {
                let way_px = screen_px(target - self.position).length() - CLASSIC_ARRIVAL_PX;
                Duration::from_secs_f32(way_px.max(0.0) / per_second)
            }
            FlightPace::Time(left) => left,
        }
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
    use crate::world::effect_package::tests::effect_package;
    use crate::world::placed::tests::{item, placed_effect, store_of_map};
    use effect_player::test_package::{CASE_HUE, ids};

    const MAP: u8 = 0;
    const CELL: EffectEnd = EffectEnd { object: None, x: 1420, y: 1690, z: 5 };
    const PLAYER: EffectEnd = EffectEnd { object: Some(EffectObject::Player), x: 1410, y: 1690, z: 0 };

    const CLASSIC: EffectStyle = style(false, EffectDisplay::Both);
    const FRAMES: EffectStyle = style(true, EffectDisplay::Frames);
    const PARTICLES: EffectStyle = style(true, EffectDisplay::Particles);
    const BOTH: EffectStyle = style(true, EffectDisplay::Both);

    const fn style(enhanced_art: bool, display: EffectDisplay) -> EffectStyle {
        EffectStyle::new(enhanced_art, display, EffectFrameArt::Enhanced)
    }

    /// An item with an effect in the test package, and one without.
    const EFFECT_ITEM: u16 = ids::TILE as u16;
    const PLAIN_ITEM: u16 = EFFECT_ITEM - 1;
    /// Two items whose particles draw only in flight: the trail of an arrow, and an eagle as a whole.
    const TRAIL_ITEM: u16 = ids::TRAIL_TILE as u16;
    const THROWN_ITEM: u16 = ids::THROWN_TILE as u16;
    /// A collection effect of the test package as packets call it, and one it lacks.
    const EFFECT: u16 = ids::PLAIN as u16 + 1;
    const MISSING_EFFECT: u16 = 5048;

    const ITEM_PARTICLES: EntryRef = EntryRef::Item(EFFECT_ITEM);
    const EFFECT_PARTICLES: EntryRef = EntryRef::Collection(ids::PLAIN);
    const NOTHING: EffectShow = EffectShow { frames: None, particles: None };

    fn frames_of(item: u16) -> EffectShow {
        EffectShow { frames: Some(FrameForm::Item(item)), particles: None }
    }

    fn particles_of(entry: EntryRef) -> EffectShow {
        EffectShow { frames: None, particles: Some(entry) }
    }

    /// The rows of the table in docs/dev_wiki/rendering/PARTICLE_EFFECTS.md, "What shows for a request".
    #[test]
    fn resolve_request_follows_the_table() {
        let package = effect_package();
        let show = |request: EffectRequest, style| resolve_request(&request, style, Some(&package));
        let fixed = |effect, parteffect| EffectRequest { parteffect, ..EffectRequest::fixed(MAP, effect, CELL) };
        let on_object = |effect, parteffect| EffectRequest { parteffect, ..EffectRequest::fixed(MAP, effect, PLAYER) };
        let moving = |effect, parteffect| {
            EffectRequest { parteffect, ..EffectRequest::moving(MAP, effect, 5, PLAYER, CELL) }
        };
        let after = |explode_parteffect| {
            let flight = EffectRequest { explodes: true, explode_parteffect, ..moving(PLAIN_ITEM, 0) };
            flight.after_flight(PARTICLES).expect("it explodes")
        };
        let lightning = EffectRequest::lightning(MAP, CELL);
        let gumps = EffectShow { frames: Some(FrameForm::Lightning), particles: None };

        let (item, plain) = (frames_of(EFFECT_ITEM), frames_of(PLAIN_ITEM));
        let (item_particles, effect_particles) = (particles_of(ITEM_PARTICLES), particles_of(EFFECT_PARTICLES));
        let explosion = frames_of(EXPLOSION_ITEM);
        let arrow = frames_of(TRAIL_ITEM);
        let arrow_and_trail = EffectShow { particles: Some(EntryRef::Item(TRAIL_ITEM)), ..arrow };
        let eagle = particles_of(EntryRef::Item(THROWN_ITEM));
        // The request, its frames, and what shows with the particles.
        let rows = [
            ("the item's own effect", fixed(EFFECT_ITEM, 0), item, item_particles),
            ("the same on an object", on_object(EFFECT_ITEM, 0), item, item_particles),
            ("an item without one", fixed(PLAIN_ITEM, 0), plain, plain),
            ("a number of the package", fixed(EFFECT_ITEM, EFFECT), item, effect_particles),
            ("the same on an object", on_object(EFFECT_ITEM, EFFECT), item, effect_particles),
            ("a missing number", fixed(EFFECT_ITEM, MISSING_EFFECT), item, item),
            ("nothing", fixed(EFFECT_ITEM, EFFECT_NONE), item, NOTHING),
            ("nothing, on an object", on_object(EFFECT_ITEM, EFFECT_NONE), item, NOTHING),
            ("the item alone", fixed(EFFECT_ITEM, EFFECT_ITEM_ALONE), item, item),
            ("a flight of the item alone", moving(EFFECT_ITEM, EFFECT_ITEM_ALONE), item, item),
            ("a flight", moving(EFFECT_ITEM, 0), item, item_particles),
            ("a flight with a number", moving(EFFECT_ITEM, EFFECT), item, item_particles),
            ("a flight that sends nothing", moving(EFFECT_ITEM, EFFECT_NONE), item, item_particles),
            ("a flight that leaves a trail", moving(TRAIL_ITEM, 0), arrow, arrow_and_trail),
            ("the same of the item alone", moving(TRAIL_ITEM, EFFECT_ITEM_ALONE), arrow, arrow),
            ("the same item in one place", fixed(TRAIL_ITEM, 0), arrow, arrow),
            ("a flight that its particles show whole", moving(THROWN_ITEM, 0), frames_of(THROWN_ITEM), eagle),
            ("a flight of an item without an effect", moving(PLAIN_ITEM, 0), plain, plain),
            ("the same, sending nothing", moving(PLAIN_ITEM, EFFECT_NONE), plain, plain),
            ("a lightning", lightning, gumps, particles_of(EntryRef::Collection(ids::LIGHTNING))),
            ("an explosion", after(EFFECT), explosion, effect_particles),
            ("an explosion of nothing", after(EFFECT_NONE), explosion, NOTHING),
            ("an explosion of the item alone", after(EFFECT_ITEM_ALONE), explosion, NOTHING),
        ];
        for (name, request, frames, particles) in rows {
            assert_eq!(show(request, CLASSIC), frames, "{name}");
            assert_eq!(show(request, FRAMES), frames, "{name}");
            assert_eq!(show(request, PARTICLES), particles, "{name}");
            let both = EffectShow { particles: particles.particles, ..frames };
            assert_eq!(show(request, BOTH), both, "{name}");
            for style in [FRAMES, PARTICLES, BOTH] {
                assert_eq!(resolve_request(&request, style, None), frames, "{name}, without the package");
            }
        }

        // Without an item there are no frames: the particles show whatever is chosen, but in Classic art.
        for style in [FRAMES, PARTICLES, BOTH] {
            assert_eq!(show(fixed(0, EFFECT), style), effect_particles, "{style:?}");
            for parteffect in [0, EFFECT_NONE, EFFECT_ITEM_ALONE, MISSING_EFFECT] {
                assert_eq!(show(fixed(0, parteffect), style), NOTHING, "{parteffect}, {style:?}");
            }
            assert_eq!(show(moving(0, EFFECT), style), NOTHING, "{style:?}");
            assert_eq!(resolve_request(&fixed(0, EFFECT), style, None), NOTHING, "{style:?}");
        }
        assert_eq!(show(fixed(0, EFFECT), CLASSIC), NOTHING);
    }

    /// The frames of an item show in the place of particles that nobody would see: none for the hue, none that draw
    /// anything, or none before the flight or the duration is over.
    #[test]
    fn frames_show_where_the_particles_draw_nothing() {
        const DYED_ITEM: u16 = ids::DYED_TILE as u16;
        const SMOKE_ITEM: u16 = ids::SMOKE_TILE as u16;
        const EMPTY_EFFECT: u16 = ids::CYCLE as u16 + 1;
        let package = effect_package();
        let near = EffectEnd { x: CELL.x + 1, ..CELL };
        let fixed = |effect, hue| EffectRequest { hue, ..EffectRequest::fixed(MAP, effect, CELL) };
        let moving = |effect, speed, target| EffectRequest::moving(MAP, effect, speed, CELL, target);
        let particles = |item| Some(EntryRef::Item(item));
        for (name, request, expected) in [
            ("a case for the hue", fixed(DYED_ITEM, CASE_HUE as u16), particles(DYED_ITEM)),
            ("no case for the hue", fixed(DYED_ITEM, CASE_HUE as u16 + 1), None),
            ("the same in flight", EffectRequest { hue: CASE_HUE as u16 + 1, ..moving(DYED_ITEM, 5, PLAYER) }, None),
            ("particles that draw nothing", fixed(SMOKE_ITEM, 0), None),
            ("the same in flight", moving(SMOKE_ITEM, 5, PLAYER), None),
            ("a named effect of nothing", EffectRequest { parteffect: EMPTY_EFFECT, ..fixed(EFFECT_ITEM, 0) }, None),
            ("a flight", moving(EFFECT_ITEM, 1, near), particles(EFFECT_ITEM)),
            ("a flight that is over before the first spark", moving(EFFECT_ITEM, u8::MAX, near), None),
            ("a flight that is over before its trail begins", moving(TRAIL_ITEM, u8::MAX, near), None),
            ("a duration", EffectRequest { duration: 20, ..fixed(EFFECT_ITEM, 0) }, particles(EFFECT_ITEM)),
        ] {
            let frames = request.frame_form();
            let show = |style| resolve_request(&request, style, Some(&package));
            assert_eq!(show(FRAMES), EffectShow { frames, particles: None }, "{name}");
            let shown_frames = frames.filter(|_| expected.is_none());
            assert_eq!(show(PARTICLES), EffectShow { frames: shown_frames, particles: expected }, "{name}");
            assert_eq!(show(BOTH), EffectShow { frames, particles: expected }, "{name}");
        }
        let hidden = EffectRequest { parteffect: EFFECT_NONE, ..fixed(SMOKE_ITEM, 0) };
        assert_eq!(resolve_request(&hidden, PARTICLES, Some(&package)), NOTHING, "it asks for nothing");
    }

    #[test]
    fn classic_art_has_the_classic_frames_alone() {
        for display in EffectDisplay::ALL {
            for frame_art in EffectFrameArt::ALL {
                let classic = EffectStyle::new(false, display, frame_art);
                assert_eq!((classic.display, classic.frame_art), (EffectDisplay::Frames, EffectFrameArt::Classic));
                let enhanced = EffectStyle::new(true, display, frame_art);
                assert_eq!((enhanced.display, enhanced.frame_art), (display, frame_art));
            }
        }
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
        let height = |parteffect| EffectRequest { parteffect, ..EffectRequest::fixed(MAP, 0, PLAYER) }.stand_height();
        for parteffect in [9001, 9042, 9070] {
            assert_eq!(height(parteffect), scale_uo_z_to_bevy_units(CAST_HANDS_Z.into()), "{parteffect}");
        }
        // 5067 is the cast of Mysticism, which draws at the height of the hands by itself.
        for parteffect in [0, 5067, 9043, 9053, 9071] {
            assert_eq!(height(parteffect), 0.0, "{parteffect}");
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
        assert_eq!(request(33).particle_hue(EntryRef::Item(EFFECT_ITEM)), 33);
        assert_eq!(request(0x8021).particle_hue(EntryRef::Item(EFFECT_ITEM)), 33, "the flag of a hue is none");
        assert_eq!(request(32).particle_hue(EntryRef::Collection(ids::PLAIN)), 0);
    }

    #[test]
    fn a_sent_hue_is_one_less_than_the_hue_drawn() {
        assert_eq!([0, 1, 32, 0xFFFE, 0xFFFF].map(hue_drawn), [0, 2, 33, 0xFFFF, 0]);
    }

    /// The request of a placed effect: a fixed one on its cell, or a flight whose end moves with it.
    #[test]
    fn a_placed_effect_asks_for_what_a_packet_would() {
        const HUE: u16 = 0x21;
        let store = store_of_map(4096, 0x4000);
        let object = |effect| PlacedObject { hue: HUE, ..placed_effect(MAP, CELL.x, CELL.y, CELL.z, effect) };
        let shown = PlacedEffect { effect: EFFECT_ITEM, parteffect: EFFECT, duration: 20, render_mode: 3,
            ..Default::default() };
        let fixed = EffectRequest { parteffect: EFFECT, duration: 20, render_mode: 3, hue: HUE,
            ..EffectRequest::fixed(MAP, EFFECT_ITEM, CELL) };
        assert_eq!(EffectRequest::of_placed(&object(shown)), Some(fixed));
        assert_eq!(fixed.kind, EffectKind::AtCell);

        for explode_parteffect in [None, Some(0), Some(EFFECT)] {
            let flight = Some(PlacedFlight { to: [8, -4, 5], speed: 7, explode_parteffect });
            let mut object = object(PlacedEffect { effect: EFFECT_ITEM, flight, ..Default::default() });
            for (x, y, z) in [(CELL.x, CELL.y, CELL.z), (100, 200, -5)] {
                (object.x, object.y, object.z) = (x, y, z);
                let end = |x, y, z| EffectEnd { object: None, x, y, z };
                let flies = EffectRequest { hue: HUE, explodes: explode_parteffect.is_some(),
                    explode_parteffect: explode_parteffect.unwrap_or_default(),
                    ..EffectRequest::moving(MAP, EFFECT_ITEM, 7, end(x, y, z), end(x + 8, y - 4, z + 5)) };
                assert_eq!(EffectRequest::of_placed(&object), Some(flies));
                assert_eq!(flies.after_flight(PARTICLES).is_some(), explode_parteffect.is_some());
                assert_eq!(store.context().unwrap().check(&object), Ok(()));
            }
        }
        assert_eq!(EffectRequest::of_placed(&item(MAP, CELL.x, CELL.y, CELL.z, EFFECT_ITEM)), None);
    }

    /// What is left is what the flight then takes, and half of that is halfway.
    #[test]
    fn a_flight_knows_the_time_left() {
        const STEP: Duration = Duration::from_millis(10);
        let (from, to) = (CELL.cell_corner(), CELL.cell_corner() + Vec3::new(10.0, 0.0, 4.0));
        for style in [CLASSIC, PARTICLES] {
            let flight = Flight::new(5, style, from, to);
            let left = flight.time_left(to);
            assert!((flight_seconds(flight, to, STEP) - left.as_secs_f32()).abs() <= 2.0 * STEP.as_secs_f32());
            let mut halfway = flight;
            assert!(!halfway.step(left / 2, to));
            assert!((halfway.time_left(to).as_secs_f32() - left.as_secs_f32() / 2.0).abs() < 1e-3, "{style:?}");
        }
        assert_eq!(Flight::new(5, CLASSIC, from, from).time_left(from), Duration::ZERO);
    }

    #[test]
    fn a_returning_effect_does_not_explode() {
        let there = EffectRequest {
            returns: true,
            explodes: true,
            explode_parteffect: EFFECT,
            ..EffectRequest::moving(MAP, EFFECT_ITEM, 5, PLAYER, CELL)
        };
        let back = there.after_flight(PARTICLES).expect("it flies back");
        assert_eq!((back.kind, back.source, back.target), (EffectKind::Moving, CELL, PLAYER));
        assert_eq!((back.effect, back.speed), (there.effect, there.speed));
        assert_eq!(back.after_flight(PARTICLES), None);
    }

    #[test]
    fn a_flight_ends_in_its_explosion() {
        let to_cell = EffectRequest {
            explodes: true,
            explode_parteffect: EFFECT,
            hue: 32,
            render_mode: 3,
            ..EffectRequest::moving(MAP, EFFECT_ITEM, 5, PLAYER, CELL)
        };
        let to_object = EffectRequest { target: PLAYER, ..to_cell };
        for (flight, style, item) in [
            (to_cell, CLASSIC, EXPLOSION_ITEM_ON_CELL),
            (to_cell, FRAMES, EXPLOSION_ITEM),
            (to_cell, PARTICLES, EXPLOSION_ITEM),
            (to_object, CLASSIC, EXPLOSION_ITEM),
            (to_object, PARTICLES, EXPLOSION_ITEM),
        ] {
            let explosion = flight.after_flight(style).expect("it explodes");
            let expected = EffectRequest::fixed(MAP, item, flight.target);
            assert_eq!(explosion, EffectRequest { parteffect: EFFECT, hue: 32, render_mode: 3, ..expected });
            assert_eq!(explosion.after_flight(style), None);
        }
        assert_eq!(EffectRequest { explodes: false, ..to_cell }.after_flight(PARTICLES), None);
    }

    /// 9502 asks for the item alone as the effect of a fixed request, but not as that of an explosion.
    #[test]
    fn an_explosion_without_a_file_shows_nothing_as_particles() {
        let package = effect_package();
        for explode_parteffect in [EFFECT_NONE, EFFECT_ITEM_ALONE] {
            let flight = EffectRequest::moving(MAP, 0, 5, CELL, CELL);
            let flight = EffectRequest { explodes: true, explode_parteffect, ..flight };
            let show = |style| resolve_request(&flight.after_flight(style).unwrap(), style, Some(&package));
            assert_eq!(show(PARTICLES), NOTHING);
            assert_eq!(show(CLASSIC), frames_of(EXPLOSION_ITEM_ON_CELL));
        }
    }

    fn frame_clock(frame_count: u8, frame_interval: u8, play_once: bool) -> FrameClock {
        let record = TileMetaClassicItemAnimation { frame_count, frame_interval, ..Default::default() };
        FrameClock::new(Some(&record), play_once)
    }

    #[test]
    fn the_frames_and_the_particles_have_their_own_limits() {
        const TICKS: u8 = 15;
        let pass = frame_clock(16, 2, false).pass();
        assert_eq!(pass, EFFECT_TICK * 32);
        let sent = EFFECT_TICK * u32::from(TICKS);
        let limits = |request: EffectRequest| {
            let [item, effect] = [ITEM_PARTICLES, EFFECT_PARTICLES].map(|entry| request.particles_limit(entry, pass));
            [request.frames_limit(pass), item, effect]
        };
        let with_duration = |request| EffectRequest { duration: TICKS, ..request };

        // A collection effect goes on until it is cleared, unless the request gives it a duration.
        let fixed = EffectRequest::fixed(MAP, EFFECT_ITEM, CELL);
        assert_eq!(limits(fixed), [Some(pass), Some(pass), None]);
        assert_eq!(limits(with_duration(fixed)), [Some(sent); 3]);

        let lightning = EffectRequest::lightning(MAP, CELL);
        let lightning_limits = |request| {
            let [frames, _, effect] = limits(request);
            [frames, effect]
        };
        let gumps = Some(Duration::from_millis(300));
        assert_eq!(lightning_limits(lightning), [gumps, None]);
        assert_eq!(lightning_limits(with_duration(lightning)), [gumps, Some(sent)]);

        let flight = EffectRequest::moving(MAP, EFFECT_ITEM, 5, PLAYER, CELL);
        assert_eq!(limits(with_duration(flight)), [None; 3]);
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
