use std::collections::BTreeSet;
use std::path::Path;

use udd_assets::mobile_anim_ec::{
    MobileAnimEcPackage, FRAME_HUE_ALL, FRAME_HUE_MASKED, FRAME_HUE_NONE, MISSING_PAGE_INDEX,
};
use udd_assets::tex_art_cc::PagePixelFormat;
use udd_container::{FileKey, FileRecord, UddpReader};
use uocf::animation_sequence::{AnimationSequence, MoveActions, MOVE_RUN, MOVE_WALK};
use uocf::enhanced::animationframe::{index_frames, AmouFile, AnimationFrame, RgbaFrame};
use uocf::enhanced::mobile_body::MobileBodyMap;
use uocf::uop_container::package::NewEntryCompression;

use super::super::tests::{push_sources, sequence, temp_test_dir};
use super::super::*;
use super::*;
use crate::animation::creature_light::table::MobileCreatureLight;
use crate::package_progress::ConversionCancelled;

const EVENED_BODY: u32 = 231;
const LEFT_OUT_BODY: u32 = 15;
/// Stored sequence id that is not one of people.
const CREATURE_SEQUENCE: u32 = 704;
const STAND: u16 = 25;
const WALK: u16 = 22;
const ATTACK: u16 = 7;
const DEATH: u16 = 2;
/// The actions of both bodies, with their frames per facing.
const ACTIONS: [(u16, u16); 3] = [(ATTACK, 4), (WALK, 6), (STAND, 1)];
const FACINGS: u16 = 5;
/// Box of the frames of the test bodies; the body does not fill it.
const SIDE: u16 = 48;
/// A page that takes a dozen of these frames, so that the clips of six are split.
const SMALL_PAGE: u32 = 128;
const EVEN_ALL: &str = "default light=true fill=true darken=true\n";

/// A scaly round body lit from the left, where it burns, with a half-covered rim. `phase` moves the scales.
fn creature(phase: f32, hue_mask: Option<Vec<u8>>) -> RgbaFrame {
    let side = f32::from(SIDE);
    let mut rgba = Vec::new();
    for i in 0..u32::from(SIDE) * u32::from(SIDE) {
        let (column, row) = (i % u32::from(SIDE), i / u32::from(SIDE));
        let (x, y) = (column as f32 / side * 2.0 - 1.0, row as f32 / side * 2.0 - 1.0);
        let light = (0.4 - 1.2 * x + 0.15 * (13.0 * x + phase).sin() * (11.0 * y).cos()).exp();
        let colour = [0.5f32, 0.3, 0.2].map(|paint| ((paint * light).powf(0.45) * 255.0).min(255.0) as u8);
        let alpha = match (x * x + y * y).sqrt() {
            0.0..0.7 => u8::MAX,
            0.7..0.75 => 128,
            _ => 0,
        };
        rgba.extend([colour[0], colour[1], colour[2], alpha]);
    }
    RgbaFrame { width: SIDE, height: SIDE, center_x: 24, center_y: 40, rgba, hue_mask }
}

/// Frame `number` of `action`: one attack frame is hueable all over, one in its upper half, and one is blank.
fn action_frame(action: u16, number: u16) -> RgbaFrame {
    let texels = usize::from(SIDE) * usize::from(SIDE);
    let mut hue_mask = vec![0; texels];
    match (action, number) {
        (ATTACK, 2) => return creature(0.0, None),
        (ATTACK, 3) => hue_mask[..texels / 2].fill(HUE_MASK_HUEABLE),
        _ => {}
    }
    let mut frame = creature(0.4 * f32::from(number), Some(hue_mask));
    if (action, number) == (ATTACK, 4) {
        frame.rgba.iter_mut().skip(RGBA_ALPHA_CHANNEL).step_by(RGBA_CHANNELS).for_each(|alpha| *alpha = 0);
    }
    frame
}

/// The sequence of a body with `actions`, which stands in `STAND` and walks and runs in `WALK`.
fn creature_sequence(actions: &[(u16, u16)]) -> AnimationSequence {
    let actions: Vec<_> =
        actions.iter().map(|&(action, count)| (action.into(), count.into(), None, 10.0, &[][..])).collect();
    let mut sequence = sequence(CREATURE_SEQUENCE, &actions, STAND.into());
    let moves = &mut sequence.groups.get_mut(&GROUP_PEACE).unwrap().moves;
    for movement in [MOVE_WALK, MOVE_RUN] {
        moves.insert(movement, MoveActions { action: WALK.into(), alternate: WALK.into() });
    }
    sequence
}

/// A client folder with two bodies of the same frames and the table that leaves one of them out.
struct TestClient {
    dir: PathBuf,
}

impl Drop for TestClient {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl TestClient {
    fn new(name: &str) -> Self {
        let dir = temp_test_dir(name);
        std::fs::create_dir_all(&dir).unwrap();
        let compression = NewEntryCompression::LikePackage;
        let (mut frames_uop, mut sequences_uop) = (UopPackage::new_default(), UopPackage::new_default());
        let sequence = creature_sequence(&ACTIONS).to_bytes().unwrap();
        for body in [EVENED_BODY, LEFT_OUT_BODY] {
            for (action, count) in ACTIONS {
                let numbers = 1..=count * FACINGS;
                let frames: Vec<_> = numbers.clone().map(|number| action_frame(action, number)).collect();
                let (colours, indexed, _) = index_frames(&frames, None).unwrap();
                let indexed: Vec<_> =
                    numbers.zip(indexed).map(|(number, frame)| (action, number, frame)).collect();
                let file = AmouFile::from_indexed_frames(body, colours, &indexed).unwrap().to_bytes().unwrap();
                frames_uop.add_entry(AnimationFrame::animationframe_hash(body, action), &file, compression).unwrap();
            }
            sequences_uop.add_entry_by_name(&AnimationSequence::entry_path(body), &sequence, compression).unwrap();
        }
        frames_uop.finalize_and_save(dir.join("AnimationFrame1.uop")).unwrap();
        sequences_uop.finalize_and_save(dir.join("AnimationSequence.uop")).unwrap();
        let client = Self { dir };
        client.write_table(&format!("{EVEN_ALL}body {LEFT_OUT_BODY} light=false\n"));
        client
    }

    fn table_path(&self) -> PathBuf {
        self.dir.join("MobileCreatureLight.kdl")
    }

    fn write_table(&self, text: &str) {
        std::fs::write(self.table_path(), text).unwrap();
    }

    fn evening(&self) -> Option<CreatureLightOptions> {
        Some(CreatureLightOptions { table_path: Some(self.table_path()) })
    }

    /// Packs to `name` with pages of `page_side`, and gives the package's path.
    fn pack(&self, name: &str, page_side: u32, creature_light: Option<CreatureLightOptions>) -> PathBuf {
        let options = MobileAnimEcAtlasOptions { creature_light, ..options(page_side) };
        let path = self.dir.join(name);
        convert_animationframe_uop_to_mobile_anim_ec_uddp_from_sources(&[self.dir.clone()], &path, &options).unwrap();
        path
    }
}

fn options(page_side: u32) -> MobileAnimEcAtlasOptions {
    MobileAnimEcAtlasOptions {
        atlas_width: page_side,
        atlas_height: page_side,
        pixel_format: PagePixelFormat::Rgba8888,
        ..Default::default()
    }
}

/// A frame as the package gives it.
#[derive(Debug, Clone, PartialEq)]
struct PackedFrame {
    size: (u16, u16),
    center: (i16, i16),
    hue_mode: u8,
    hue_mask: Option<Vec<u8>>,
    rgba: Vec<u8>,
}

impl PackedFrame {
    /// The frame without its colours.
    fn shape(&self) -> Self {
        let mut shape = self.clone();
        shape.rgba = self.rgba.iter().copied().skip(RGBA_ALPHA_CHANNEL).step_by(RGBA_CHANNELS).collect();
        shape
    }
}

/// The frames of the package at `path`, by body, action and frame number.
fn packed_frames(path: &Path) -> BTreeMap<(u32, u16, u16), PackedFrame> {
    let package = MobileAnimEcPackage::load(path).unwrap();
    package
        .frames()
        .iter()
        .map(|frame| {
            let body = package.animations()[frame.animation_index as usize].source_body_id;
            let packed = PackedFrame {
                size: (frame.width, frame.height),
                center: (frame.center_x, frame.center_y),
                hue_mode: frame.hue_mode,
                hue_mask: package.read_frame_hue_mask(frame).unwrap(),
                rgba: package.read_frame_rgba(frame).unwrap(),
            };
            ((body, frame.source_action, frame.source_frame_number), packed)
        })
        .collect()
}

fn assert_only_the_colours_of_the_evened_body_change(
    plain: &BTreeMap<(u32, u16, u16), PackedFrame>,
    evened: &BTreeMap<(u32, u16, u16), PackedFrame>,
) {
    assert!(plain.keys().eq(evened.keys()));
    for (&key, before) in plain {
        let after = &evened[&key];
        let (body, action, number) = key;
        if body == LEFT_OUT_BODY || (action, number) == (ATTACK, 4) {
            assert_eq!(before, after, "{key:?}");
        } else {
            assert_eq!(before.shape(), after.shape(), "{key:?}");
            assert_ne!(before.rgba, after.rgba, "{key:?}");
        }
    }
}

#[test]
fn only_the_colours_of_the_evened_body_change() {
    let client = TestClient::new("evened_body");
    let plain = packed_frames(&client.pack("plain.uddp", DEFAULT_ATLAS_PAGE_WIDTH, None));
    let evened = packed_frames(&client.pack("evened.uddp", DEFAULT_ATLAS_PAGE_WIDTH, client.evening()));
    assert_only_the_colours_of_the_evened_body_change(&plain, &evened);

    let hue_modes = [1, 2, 3].map(|number| evened[&(EVENED_BODY, ATTACK, number)].hue_mode);
    assert_eq!(hue_modes, [FRAME_HUE_NONE, FRAME_HUE_ALL, FRAME_HUE_MASKED]);
    for (key, before) in &plain {
        let after = &evened[key];
        for (before, after) in before.rgba.as_chunks::<RGBA_CHANNELS>().0.iter().zip(after.rgba.as_chunks().0) {
            assert!(before[RGBA_ALPHA_CHANNEL] != 0 || before == after, "{key:?}: a transparent texel changed");
        }
    }
}

#[test]
fn upscaled_frames_are_made_from_the_evened_ones() {
    let client = TestClient::new("evened_upscale");
    let [plain, evened] = [("plain.uddp", None), ("evened.uddp", client.evening())].map(|(name, creature_light)| {
        let upscale_passes = vec![UpscaleFilter::Bilinear2x.into()];
        let options = MobileAnimEcAtlasOptions { creature_light, upscale_passes, ..options(DEFAULT_ATLAS_PAGE_WIDTH) };
        let path = client.dir.join(name);
        convert_animationframe_uop_to_mobile_anim_ec_uddp_from_sources(&[client.dir.clone()], &path, &options).unwrap();
        packed_frames(&path)
    });
    assert_only_the_colours_of_the_evened_body_change(&plain, &evened);
}

/// Leaving every body out takes the same way through the packer as not asking for the evening.
#[test]
fn a_table_that_evens_nothing_gives_the_package_without_it() {
    let client = TestClient::new("evened_nothing");
    let plain = std::fs::read(client.pack("plain.uddp", SMALL_PAGE, None)).unwrap();
    client.write_table("default light=false fill=true darken=true\n");
    assert!(plain == std::fs::read(client.pack("left_out.uddp", SMALL_PAGE, client.evening())).unwrap());
}

/// Every entry of the package at `path`, by the hash of its name.
fn entries(path: &Path) -> BTreeMap<u64, Vec<u8>> {
    let package = UddpReader::load(path).unwrap();
    let entry = |record: FileRecord| match record.key {
        FileKey::PathHash(hash) => (hash, package.read_file_by_path_hash(hash).unwrap()),
        FileKey::Id(id) => panic!("entry {id} without a name"),
    };
    package.records().into_iter().map(entry).collect()
}

/// The pages are added to the package in groups of as many as there are threads, which moves the entries about.
#[test]
fn the_threads_do_not_change_the_entries_of_the_package() {
    let client = TestClient::new("evened_threads");
    let [one, eight] = [1, 8].map(|threads| {
        let pool = rayon::ThreadPoolBuilder::new().num_threads(threads).build().unwrap();
        let name = format!("threads{threads}.uddp");
        entries(&pool.install(|| client.pack(&name, SMALL_PAGE, client.evening())))
    });
    assert!(one == eight);
}

#[test]
fn a_clip_split_over_two_pages_is_evened_as_on_one() {
    let client = TestClient::new("evened_split");
    let split = client.pack("split.uddp", SMALL_PAGE, client.evening());
    let whole = client.pack("whole.uddp", DEFAULT_ATLAS_PAGE_WIDTH, client.evening());

    let package = MobileAnimEcPackage::load(&split).unwrap();
    assert!(package.frames().iter().all(|frame| frame.page_index != MISSING_PAGE_INDEX));
    let is_split = |clip: &[MobileAnimEcFrameRecord]| clip.iter().any(|frame| frame.page_index != clip[0].page_index);
    let mut clips = package.frames().chunk_by(|left, right| left.animation_index == right.animation_index);
    assert!(clips.any(|clip| {
        package.animations()[clip[0].animation_index as usize].source_body_id == EVENED_BODY && is_split(clip)
    }));
    assert_eq!(packed_frames(&split), packed_frames(&whole));
}

#[test]
fn the_evening_reports_every_frame_and_can_be_cancelled() {
    let frame_count = u64::from(ACTIONS.iter().map(|(_, count)| count * FACINGS).sum::<u16>());
    let client = TestClient::new("evened_progress");
    let options = MobileAnimEcAtlasOptions { creature_light: client.evening(), ..options(SMALL_PAGE) };
    let out = client.dir.join("progress.uddp");
    let last = AtomicU64::new(0);
    let pack = |is_cancelled: &(dyn Fn() -> bool + Sync)| {
        convert_animationframe_uop_to_mobile_anim_ec_uddp_from_sources_with_control(
            &[client.dir.clone()],
            &out,
            &options,
            |progress| {
                if progress.stage == AssetTaskProgressStage::EveningLight {
                    assert_eq!(progress.total, frame_count);
                    last.fetch_max(progress.completed, Ordering::Relaxed);
                }
            },
            |_| {},
            is_cancelled,
        )
    };
    pack(&|| false).unwrap();
    assert_eq!(last.swap(0, Ordering::Relaxed), frame_count);

    // Asked to stop as soon as the first clip is done.
    let error = pack(&|| last.load(Ordering::Relaxed) > 0).err().unwrap();
    assert!(error.downcast_ref::<ConversionCancelled>().is_some(), "{error:#}");
}

/// The plan of `frames` of one body, with every body evened.
fn plan_of(frames: Vec<SourceFrameIdentity>, sequence: Option<AnimationSequence>) -> Vec<ClipPlan> {
    let layout = build_animation_layout(
        &BTreeMap::from([(EVENED_BODY, frames)]),
        &sequence.map(|sequence| (EVENED_BODY, sequence)).into_iter().collect(),
        &MobileBodyMap::default(),
    )
    .unwrap();
    let light = MobileCreatureLight::parse("table", EVEN_ALL).unwrap().resolve(&layout.bodies).unwrap();
    CreatureLightPlan::new(&layout, &light).bodies.remove(&EVENED_BODY).unwrap().clips
}

/// Action, frames, looping and standing of each clip.
fn summary(clips: &[ClipPlan]) -> Vec<(u16, &[u16], bool, bool)> {
    clips.iter().map(|clip| (clip.action, &clip.frames[..], clip.looping, clip.standing)).collect()
}

#[test]
fn clips_are_the_facings_of_the_sequence_in_play_order() {
    let mut frames = Vec::new();
    // Stored out of order, with a number beyond the facings and one given twice.
    push_sources(&mut frames, WALK, [10, 9, 8, 7, 6, 5, 4, 3, 2, 1, 11, 1]);
    push_sources(&mut frames, STAND, 1..=5);
    let clips = plan_of(frames, Some(creature_sequence(&[(WALK, 2), (STAND, 1)])));
    assert_eq!(summary(&clips), [
        (WALK, &[9, 8][..], true, false),
        (WALK, &[7, 6], true, false),
        (WALK, &[5, 4], true, false),
        (WALK, &[3, 2], true, false),
        (WALK, &[1, 0], true, false),
        (STAND, &[12], true, true),
        (STAND, &[13], true, true),
        (STAND, &[14], true, true),
        (STAND, &[15], true, true),
        (STAND, &[16], true, true),
    ]);
}

#[test]
fn standing_and_walking_are_usual() {
    let mut frames = Vec::new();
    for action in [ATTACK, WALK, STAND] {
        push_sources(&mut frames, action, 1..=5);
    }
    let usual = |clips: &[ClipPlan]| -> BTreeSet<u16> {
        clips.iter().filter(|clip| clip.usual).map(|clip| clip.action).collect()
    };
    let sequence = creature_sequence(&[(ATTACK, 1), (WALK, 1), (STAND, 1)]);
    // A body without a peace group: the next group that names a clip says it.
    let mut at_war = sequence.clone();
    let peace = at_war.groups.remove(&GROUP_PEACE).unwrap();
    at_war.groups.insert(GROUP_WAR, peace);
    for sequence in [sequence, at_war] {
        assert_eq!(usual(&plan_of(frames.clone(), Some(sequence))), BTreeSet::from([WALK, STAND]));
    }
    assert!(usual(&plan_of(frames, None)).is_empty());
}

#[test]
fn a_body_without_a_sequence_gets_a_fifth_of_its_frames_per_facing() {
    let mut frames = Vec::new();
    push_sources(&mut frames, 1, 1..=10);
    // Three frames have no facing: one clip.
    push_sources(&mut frames, DEATH, 1..=3);
    let clips = plan_of(frames, None);
    assert_eq!(summary(&clips), [
        (1, &[0, 1][..], false, true),
        (1, &[2, 3], false, true),
        (1, &[4, 5], false, true),
        (1, &[6, 7], false, true),
        (1, &[8, 9], false, true),
        (DEATH, &[10, 11, 12], false, false),
    ]);
}

#[test]
fn a_body_without_a_usual_standing_action_stands_in_its_first_clip() {
    let mut frames = Vec::new();
    push_sources(&mut frames, DEATH, 1..=3);
    push_sources(&mut frames, ATTACK, 1..=3);
    assert_eq!(summary(&plan_of(frames, None)), [
        (DEATH, &[0, 1, 2][..], false, true),
        (ATTACK, &[3, 4, 5], false, false),
    ]);
}
