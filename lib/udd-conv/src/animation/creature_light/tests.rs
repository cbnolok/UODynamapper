use std::sync::atomic::{AtomicUsize, Ordering};

use super::colour::{encode, lightness, CodeLight, Rgb, ALPHA_CHANNEL, RGB_CHANNELS};
use super::repair::{ChannelRatios, RatioSums, Repair};
use super::table::CreatureLightChoice;
use super::*;
use crate::package_progress::ConversionCancelled;

const SIDE: usize = 64;
const ALL_ON: CreatureLightChoice = CreatureLightChoice { fill: true, darken: true };
const HUEABLE: u8 = 1;
/// Alpha of the rim of the test bodies.
const RIM_ALPHA: u8 = 100;
/// Bytes of a transparent texel, which nothing may change.
const TRANSPARENT: Texel = [9, 8, 7, 0];
/// A brown skin, as linear light.
const SKIN: Rgb = [0.5, 0.3, 0.2];

/// A round body of `SIDE` texels with a half-covered rim. `light` gives its linear light by the place from the centre,
/// -1 to 1 across and down; what is above white is cut off.
pub(super) fn round_frame(light: impl Fn(f32, f32) -> Rgb) -> CreatureFrame {
    let centre = SIDE as f32 / 2.0 - 0.5;
    let radius = centre - 1.0;
    let mut rgba = Vec::new();
    for i in 0..SIDE * SIDE {
        let (x, y) = (((i % SIDE) as f32 - centre) / radius, ((i / SIDE) as f32 - centre) / radius);
        let distance = (x * x + y * y).sqrt();
        let [red, green, blue] = light(x, y).map(encode);
        rgba.extend(match distance {
            0.0..0.95 => [red, green, blue, u8::MAX],
            0.95..1.0 => [red, green, blue, RIM_ALPHA],
            _ => TRANSPARENT,
        });
    }
    let anchor = (SIDE as i32 / 2, SIDE as i32 / 2);
    CreatureFrame { width: SIDE, height: SIDE, anchor, rgba, hue_mask: Vec::new() }
}

fn scaled(colour: Rgb, factor: f32) -> Rgb {
    colour.map(|value| value * factor)
}

/// Skin with scales, lit from the left: the left part burns. `phase` moves the scales.
pub(super) fn scaly_skin(phase: f32) -> impl Fn(f32, f32) -> Rgb {
    move |x, y| {
        let scales = 0.15 * ((13.0 * x + phase).sin() + (11.0 * y).cos() * (9.0 * x - phase).sin());
        scaled(SKIN, (0.2 - 1.2 * x + scales).exp())
    }
}

fn repair_from(frame: &CreatureFrame, fill: bool) -> Repair {
    Repair { height: SIDE as f32, ratios: ChannelRatios::from_sums(&RatioSums::of(frame)), fill }
}

/// Evens frames that make up one clip, the first being the standing one.
fn evened(mut frames: Vec<CreatureFrame>, looping: bool, choice: CreatureLightChoice) -> Vec<CreatureFrame> {
    let clip = CreatureClip { frames: (0..frames.len()).collect(), looping, usual: true };
    even_creature(&mut frames, &[clip], &[0], choice, &|| false, &|_| {}).unwrap();
    frames
}

/// A clip of `count` frames of scaly skin in motion.
fn moving_clip(count: usize) -> Vec<CreatureFrame> {
    (0..count).map(|i| round_frame(scaly_skin(0.3 * i as f32))).collect()
}

fn is_solid(texel: &Texel) -> bool {
    texel[ALPHA_CHANNEL] >= SOLID_ALPHA
}

#[test]
fn the_repair_leaves_unburnt_texels() {
    let frame = round_frame(scaly_skin(0.0));
    let light = repair_from(&frame, true).light_of(&frame);
    let mut repaired = 0;
    for (texel, light) in frame.texels().iter().zip(&light) {
        let client = CodeLight::get().light(texel);
        if texel[ALPHA_CHANNEL] == 0 || !has_burnt_channel(texel) {
            assert_eq!(*light, client);
        } else if *light != client {
            repaired += 1;
        }
    }
    assert!(repaired > 100, "{repaired}");
}

#[test]
fn clipped_channels_of_a_gradient_are_recovered() {
    /// The largest and the mean error allowed, as parts of the true light.
    const MOST: f32 = 0.10;
    const MEAN: f32 = 0.03;
    // Red burns from 1 on; green follows at 1.67 times that light, where blue is still sound.
    let gradient = |x: f32, _: f32| scaled(SKIN, 2.0 * (-0.7 * (x + 1.0)).exp() * 1.9);
    let frame = round_frame(gradient);
    let light = repair_from(&frame, true).light_of(&frame);
    for burnt in 1..=2 {
        let (mut most, mut sum, mut count) = (0f32, 0f32, 0);
        for (i, texel) in frame.texels().iter().enumerate() {
            let burnt_here = texel[..RGB_CHANNELS].iter().filter(|&&code| is_burnt(code)).count();
            if !is_solid(texel) || burnt_here != burnt {
                continue;
            }
            let centre = SIDE as f32 / 2.0 - 0.5;
            let truth = gradient(((i % SIDE) as f32 - centre) / (centre - 1.0), 0.0);
            for channel in 0..RGB_CHANNELS {
                let error = (light[i][channel] / truth[channel] - 1.0).abs();
                most = most.max(error);
                sum += error;
                count += 1;
            }
        }
        assert!(count > 300, "{burnt} burnt: {count} channels");
        let mean = sum / count as f32;
        assert!(most < MOST && mean < MEAN, "{burnt} burnt: most {most}, mean {mean}");
    }
}

#[test]
fn pure_white_is_filled_only_when_asked_for() {
    // A white patch in the middle of the skin.
    let frame = round_frame(|x, y| if x.abs() < 0.3 && y.abs() < 0.3 { [1.0; RGB_CHANNELS] } else { SKIN });
    let white = |i: usize| frame.texels()[i][..RGB_CHANNELS] == [u8::MAX; RGB_CHANNELS];
    let unfilled = repair_from(&frame, false).light_of(&frame);
    let filled = repair_from(&frame, true).light_of(&frame);
    for i in (0..SIDE * SIDE).filter(|&i| white(i)) {
        assert_eq!(unfilled[i], [1.0; RGB_CHANNELS]);
        let [red, green, blue] = filled[i];
        assert!(red > green && green > blue, "{:?}", filled[i]);
    }
}

#[test]
fn hue_coded_texels_of_a_mixed_frame_are_left_out_of_the_repair() {
    let mut frame = round_frame(scaly_skin(0.0));
    frame.hue_mask = (0..SIDE * SIDE).map(|i| if i / SIDE < SIDE / 2 { HUEABLE } else { 0 }).collect();
    let client: Vec<Rgb> = frame.texels().iter().map(|texel| CodeLight::get().light(texel)).collect();
    let changed = |frame: &CreatureFrame, marked: bool| {
        let light = repair_from(frame, true).light_of(frame);
        (0..SIDE * SIDE).filter(|&i| (frame.hue_mask[i] != 0) == marked && light[i] != client[i]).count()
    };
    assert_eq!(changed(&frame, true), 0);
    assert!(changed(&frame, false) > 50);

    // Marked everywhere, there is nothing to tell apart.
    frame.hue_mask = vec![HUEABLE; SIDE * SIDE];
    assert!(changed(&frame, true) > 100);
}

#[test]
fn alpha_and_transparent_texels_never_change() {
    let source = moving_clip(5);
    let result = evened(source.clone(), true, ALL_ON);
    let mut changed = 0;
    for (source, result) in source.iter().zip(&result) {
        for (before, after) in source.texels().iter().zip(result.texels()) {
            assert_eq!(before[ALPHA_CHANNEL], after[ALPHA_CHANNEL]);
            if before[ALPHA_CHANNEL] == 0 {
                assert_eq!(before, after);
            } else if before != after {
                changed += 1;
            }
        }
    }
    assert!(changed > 1000);
}

#[test]
fn a_clip_of_one_frame_works() {
    let source = moving_clip(1);
    for looping in [false, true] {
        assert_ne!(evened(source.clone(), looping, ALL_ON)[0].rgba, source[0].rgba);
    }
}

#[test]
fn the_first_frame_reads_the_last_only_in_a_looping_clip() {
    // The last of 6 frames is not one of those that fill the tables: it reaches the first as a neighbour alone.
    let clip = moving_clip(6);
    let mut other_end = clip.clone();
    other_end[5] = round_frame(|x, y| {
        let [red, green, blue] = scaly_skin(1.5)(x, y);
        [blue, red, green]
    });
    for looping in [false, true] {
        let first = evened(clip.clone(), looping, ALL_ON).swap_remove(0);
        let first_other = evened(other_end.clone(), looping, ALL_ON).swap_remove(0);
        assert_eq!(first.rgba != first_other.rgba, looping);
    }
}

#[test]
fn the_usual_clips_say_what_is_usual() {
    /// Frames of the usual clip, before those of the other one.
    const USUAL: usize = 8;
    let usual = moving_clip(USUAL);
    // The same skin in less light, three times as often.
    let dim = |phase: f32| round_frame(move |x, y| scaled(scaly_skin(phase)(x, y), 0.4));
    let all: Vec<CreatureFrame> = usual.iter().cloned().chain((0..3 * USUAL).map(|i| dim(0.3 * i as f32))).collect();
    let plain = CreatureLightChoice { fill: true, darken: false };
    let alone = evened(usual, false, plain);
    // How far the other clip moves the codes of the usual one.
    let moved = |marked: bool| {
        let mut frames = all.clone();
        let clips = [(0..USUAL, marked), (USUAL..all.len(), false)]
            .map(|(frames, usual)| CreatureClip { frames: frames.collect(), looping: false, usual });
        even_creature(&mut frames, &clips, &[0], plain, &|| false, &|_| {}).unwrap();
        let codes = |frames: &[CreatureFrame]| frames.iter().flat_map(|frame| frame.rgba.clone()).collect::<Vec<u8>>();
        let pairs = codes(&frames[..USUAL]).into_iter().zip(codes(&alone));
        pairs.map(|(with, without)| u64::from(with.abs_diff(without))).sum::<u64>()
    };
    let (marked, unmarked) = (moved(true), moved(false));
    assert!(0 < marked && 4 * marked < unmarked, "{marked} and {unmarked}");
}

#[test]
fn the_height_is_that_of_the_usual_clips() {
    let standing = round_frame(|_, _| SKIN);
    let mut lying = standing.clone();
    lying.rgba[..SIDE * SIDE / 2 * size_of::<Texel>()].fill(0);
    let frames = [standing, lying.clone(), lying];
    let height = |usual: [bool; 3]| body_height(&frames, &usual).unwrap();
    assert_eq!(height([true, false, false]), 2.0 * height([false, true, true]));
    assert_eq!(height([false; 3]), height([false, true, true]));
}

#[test]
fn white_paint_keeps_its_lightness_and_grey_paint_does_not_gain_any() {
    let lit = |paint: Rgb| round_frame(move |x, y| scaled(paint, (-0.5 * x - 0.4 * y).exp()));
    let mean = |frame: &CreatureFrame| {
        let solid = frame.texels().iter().filter(|texel| is_solid(texel));
        let (sum, count) =
            solid.fold((0.0, 0), |(sum, count), texel| (sum + lightness(&CodeLight::get().light(texel)), count + 1));
        sum / count as f32
    };
    let [white, grey] = [[0.66, 0.68, 0.7], [0.2, 0.21, 0.22]].map(|paint| {
        let source = lit(paint);
        (mean(&source), mean(&evened(vec![source], false, ALL_ON)[0]))
    });
    assert!(white.1 >= white.0, "{white:?}");
    assert!(grey.1 <= grey.0, "{grey:?}");
}

#[test]
fn a_body_lit_from_one_side_gets_flatter() {
    let source = round_frame(|x, y| scaled(SKIN, (-0.8 * x - 0.5 * y - 0.5).exp()));
    let result = evened(vec![source.clone()], false, CreatureLightChoice { fill: true, darken: false }).swap_remove(0);
    // The spread of the lightness over the body.
    let spread = |frame: &CreatureFrame| {
        let values: Vec<f32> = frame
            .texels()
            .iter()
            .filter(|texel| is_solid(texel))
            .map(|texel| lightness(&CodeLight::get().light(texel)))
            .collect();
        let mean = values.iter().sum::<f32>() / values.len() as f32;
        (values.iter().map(|value| (value - mean).powi(2)).sum::<f32>() / values.len() as f32).sqrt()
    };
    let (before, after) = (spread(&source), spread(&result));
    assert!(after < 0.6 * before, "{before} to {after}");
}

#[test]
fn a_bright_body_is_darkened_only_when_asked_for() {
    let source = vec![round_frame(|x, _| scaled([0.6, 0.55, 0.5], (-0.3 * x).exp()))];
    let sum = |frames: &[CreatureFrame]| -> u64 { frames[0].rgba.iter().map(|&code| u64::from(code)).sum() };
    let plain = evened(source.clone(), false, CreatureLightChoice { fill: true, darken: false });
    let darkened = evened(source, false, ALL_ON);
    assert!(sum(&darkened) < sum(&plain));
}

#[test]
fn grey_texels_stay_grey() {
    // Grey plates on the skin, in the shade and in the light.
    let plate = |x: f32, y: f32| ((x + 1.0) * 4.0) as usize % 2 == 0 && y.abs() < 0.4;
    let source = round_frame(|x, y| if plate(x, y) { [0.3 - 0.2 * x; RGB_CHANNELS] } else { scaly_skin(0.0)(x, y) });
    let result = evened(vec![source.clone()], false, ALL_ON).swap_remove(0);
    let grey = |texel: &Texel| texel[ALPHA_CHANNEL] > 0 && texel[0] == texel[1] && texel[1] == texel[2];
    let mut count = 0;
    for (before, after) in source.texels().iter().zip(result.texels()) {
        if grey(before) && !has_burnt_channel(before) {
            assert!(grey(after), "{before:?} to {after:?}");
            count += 1;
        }
    }
    assert!(count > 300, "{count}");
}

#[test]
fn a_body_without_solid_texels_stays_as_it_is() {
    let mut ghost = moving_clip(5);
    for frame in &mut ghost {
        for texel in frame.rgba.as_chunks_mut::<{ size_of::<Texel>() }>().0 {
            texel[ALPHA_CHANNEL] = texel[ALPHA_CHANNEL].min(SOLID_ALPHA - 1);
        }
    }
    let result = evened(ghost.clone(), true, ALL_ON);
    for (before, after) in ghost.iter().zip(&result) {
        assert_eq!(before.rgba, after.rgba);
    }
}

#[test]
fn the_result_does_not_depend_on_the_threads() {
    let clips = [(0..7, true), (7..12, false), (12..13, false)]
        .map(|(frames, looping)| CreatureClip { frames: frames.collect(), looping, usual: looping });
    let result = |threads: usize| {
        let mut frames = moving_clip(13);
        let pool = rayon::ThreadPoolBuilder::new().num_threads(threads).build().unwrap();
        pool.install(|| even_creature(&mut frames, &clips, &[0, 7], ALL_ON, &|| false, &|_| {})).unwrap();
        frames.into_iter().map(|frame| frame.rgba).collect::<Vec<_>>()
    };
    assert!(result(1) == result(8));
}

#[test]
fn empty_frames_are_passed_over() {
    let empty = CreatureFrame { width: 0, height: 0, anchor: (0, 0), rgba: Vec::new(), hue_mask: Vec::new() };
    let mut frames = moving_clip(3);
    frames.insert(0, empty);
    let result = evened(frames.clone(), true, ALL_ON);
    assert!(result[0].rgba.is_empty());
    assert_ne!(result[1].rgba, frames[1].rgba);
}

#[test]
fn every_frame_is_in_one_clip() {
    let error = |clips: &[&[usize]]| {
        let clips: Vec<CreatureClip> =
            clips.iter().map(|frames| CreatureClip { frames: frames.to_vec(), looping: false, usual: true }).collect();
        even_creature(&mut moving_clip(3), &clips, &[0], ALL_ON, &|| false, &|_| {}).unwrap_err().to_string()
    };
    assert_eq!(error(&[&[0, 1]]), "creature light: frame 2 is in no clip");
    assert_eq!(error(&[&[0, 1], &[1, 2]]), "creature light: frame 1 is missing or in two clips");
    assert_eq!(error(&[&[0, 1, 2, 3]]), "creature light: frame 3 is missing or in two clips");
}

#[test]
fn cancelling_stops_between_clips() {
    let clips: Vec<CreatureClip> =
        (0..4).map(|i| CreatureClip { frames: vec![i], looping: false, usual: true }).collect();
    let mut frames = moving_clip(4);
    let source = frames.clone();
    let done = AtomicUsize::new(0);
    let is_cancelled = || done.load(Ordering::Relaxed) >= 2;
    let finished = |count| {
        done.fetch_add(count, Ordering::Relaxed);
    };
    let pool = rayon::ThreadPoolBuilder::new().num_threads(1).build().unwrap();
    let error = pool
        .install(|| even_creature(&mut frames, &clips, &[0], ALL_ON, &is_cancelled, &finished))
        .unwrap_err();
    assert!(error.downcast_ref::<ConversionCancelled>().is_some());
    let changed = frames.iter().zip(&source).filter(|(frame, source)| frame.rgba != source.rgba).count();
    assert_eq!(changed, 2);
}

#[test]
fn cancelling_stops_between_the_frames_of_a_clip() {
    let clips = [CreatureClip { frames: (0..4).collect(), looping: false, usual: true }];
    // Asked once for the only group of sampled frames, once for the standing one, and then twice for every frame of the
    // clip: before the repair of each, and before the averaging of each. Stopped at the second frame of either.
    for asked_before in [3, 7] {
        let asked = AtomicUsize::new(0);
        let is_cancelled = || asked.fetch_add(1, Ordering::Relaxed) >= asked_before;
        let error =
            even_creature(&mut moving_clip(4), &clips, &[0], ALL_ON, &is_cancelled, &|_| {}).unwrap_err();
        assert!(error.downcast_ref::<ConversionCancelled>().is_some());
        assert_eq!(asked.into_inner(), asked_before + 1);
    }
}
