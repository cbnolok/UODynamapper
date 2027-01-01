//! Takes the harsh light out of the creatures' frames of the Enhanced client, at pack time. The frames are renders with
//! a strong light: the lit side is bleached or burnt white, the other side is dark. The packer hands over all frames of
//! a body ([`even_creature`]), after their cleanup filter; `MobileCreatureLight.kdl` ([`table`]) says which bodies and
//! with which [`CreatureLightChoice`].
//!
//! 1. Burnt channels, at [`CLIP_LEVEL`] or above, get their light and so their colour back ([`repair`]).
//! 2. The repaired colours are averaged with those of the same skin in the frames before and after ([`neighbours`]).
//! 3. The light is evened over the body ([`evening`]): the lit and the dark side come closer together, markings stay.
//! 4. Bright bodies become a little darker, nearer to the Classic ones.
//!
//! The body is gone through twice: first a part of its frames fills the tables that say what its skin usually looks
//! like, then every frame is worked out. The table of colours, for the burnt channels, takes those frames alike. In the
//! table of brightness the clips the body stands and walks in count most: with raised wings or lying dead it shows the
//! same skin in other light, and its light and dark parts would be taken for one. Alpha, the hue mask and transparent
//! texels never change. The result is the same for any number of threads: sums are taken in the order of the frames.

mod colour;
mod evening;
mod grid;
mod neighbours;
mod repair;
pub mod table;

use color_eyre::eyre;
use rayon::prelude::*;

use self::colour::{encode, Rgb, Texel, ALPHA_CHANNEL, MAX_CODE, RGB_CHANNELS};
use self::evening::{
    at_luminance, darkened_luminance, darkening_of, lightness_inside, BrightnessSums, Evening, Surface, UsualBrightness,
};
use self::neighbours::steady_colours;
use self::repair::{ChannelRatios, RatioSums, Repair};
use self::table::CreatureLightChoice;
use super::frame_filters::CLIP_LEVEL;
use crate::package_progress::check_cancelled;

/// Alpha from which on a texel belongs to the body rather than to its edge.
const SOLID_ALPHA: u8 = 128;
/// Every how many frames one is read for the tables: the frames of a body resemble each other.
const TABLE_FRAME_STEP: usize = 4;
/// Frames read for the tables at a time: enough for all threads, and few enough to hold.
const TABLE_FRAME_GROUP: usize = 64;
/// Weight of a frame outside the usual clips in the table of brightness, to 1 within. Left out, skin that shows in no
/// usual clip would lie between two usual brightnesses, and patches of it would jump from one to the other.
const OTHER_FRAME_WEIGHT: f64 = 0.05;

/// A frame of a creature, cut to its visible texels.
#[derive(Debug, Clone)]
pub struct CreatureFrame {
    pub width: usize,
    pub height: usize,
    /// The point of the frame that stays in place while the creature moves, in texels from its top left corner.
    pub anchor: (i32, i32),
    /// Straight alpha RGBA8888.
    pub rgba: Vec<u8>,
    /// One byte per texel, not 0 where the texel takes the hue; may be empty when none does.
    pub hue_mask: Vec<u8>,
}

/// One action seen from one facing.
#[derive(Debug, Clone)]
pub struct CreatureClip {
    /// Indexes into the frames of the body, in play order.
    pub frames: Vec<usize>,
    /// The first frame follows the last.
    pub looping: bool,
    /// The clip shows the body as it is mostly seen. Without any such clip all count the same.
    pub usual: bool,
}

impl CreatureFrame {
    fn texels(&self) -> &[Texel] {
        self.rgba.as_chunks().0
    }

    /// The texels the repair leaves alone: those that take the hue in a frame where others don't. A frame that takes
    /// it everywhere has no such parts.
    fn keeps_hue_coded(&self) -> bool {
        let mut visible = self.hue_mask.iter().zip(self.texels()).filter(|(_, texel)| texel[ALPHA_CHANNEL] > 0);
        let Some((first, _)) = visible.next() else { return false };
        visible.any(|(mask, _)| (*mask != 0) != (*first != 0))
    }

    fn check(&self, index: usize) -> eyre::Result<()> {
        let texels = self.width * self.height;
        eyre::ensure!(
            self.rgba.len() == texels * size_of::<Texel>(),
            "creature light: frame {index} of {}x{} has {} RGBA bytes",
            self.width,
            self.height,
            self.rgba.len()
        );
        eyre::ensure!(
            self.hue_mask.is_empty() || self.hue_mask.len() == texels,
            "creature light: frame {index} of {}x{} has {} hue mask bytes",
            self.width,
            self.height,
            self.hue_mask.len()
        );
        Ok(())
    }

    /// Rows from the first to the last solid texel; `None` without any.
    fn solid_height(&self) -> Option<usize> {
        let mut solid = self.texels().iter().enumerate().filter(|(_, texel)| texel[ALPHA_CHANNEL] >= SOLID_ALPHA);
        let (first, _) = solid.next()?;
        let last = solid.last().map_or(first, |(last, _)| last);
        Some(last / self.width - first / self.width + 1)
    }
}

fn is_burnt(code: u8) -> bool {
    code >= CLIP_LEVEL
}

fn has_burnt_channel(texel: &Texel) -> bool {
    texel[..RGB_CHANNELS].iter().any(|&code| is_burnt(code))
}

/// The number of burnt channels of every texel that is to be repaired, 0 for the others.
fn burnt_channels(frame: &CreatureFrame) -> Vec<u8> {
    let hue_coded_stay = frame.keeps_hue_coded();
    frame
        .texels()
        .iter()
        .enumerate()
        .map(|(i, texel)| {
            if texel[ALPHA_CHANNEL] == 0 || (hue_coded_stay && frame.hue_mask[i] != 0) {
                return 0;
            }
            texel[..RGB_CHANNELS].iter().filter(|&&code| is_burnt(code)).count() as u8
        })
        .collect()
}

/// Light weighted by its coverage, with the coverage, as blurs need it.
fn premultiplied(frame: &CreatureFrame, light: &[Rgb]) -> Vec<[f32; RGB_CHANNELS + 1]> {
    frame
        .texels()
        .iter()
        .zip(light)
        .map(|(texel, &[red, green, blue])| {
            let alpha = f32::from(texel[ALPHA_CHANNEL]) / MAX_CODE;
            [red * alpha, green * alpha, blue * alpha, alpha]
        })
        .collect()
}

/// What the frames of a body are worked out with.
struct CreatureLight {
    repair: Repair,
    evening: Evening,
    /// Exponent of the darkening, 0 for none.
    darkening: f32,
}

/// Repairs, evens and darkens all frames of a body in place.
///
/// Every frame is in exactly one of `clips`. `standing` are the first standing frames of each facing: the body's
/// mean lightness, and so its darkening, is taken from them; without any it isn't darkened. A body without a solid
/// texel stays as it is. After an error, or when cancelled, some frames may have been changed and others not.
/// `finished` is told the number of frames of every clip that is done, from any thread.
pub fn even_creature(
    frames: &mut [CreatureFrame],
    clips: &[CreatureClip],
    standing: &[usize],
    choice: CreatureLightChoice,
    is_cancelled: &(dyn Fn() -> bool + Sync),
    finished: &(dyn Fn(usize) + Sync),
) -> eyre::Result<()> {
    for (index, frame) in frames.iter().enumerate() {
        frame.check(index)?;
    }
    let usual = in_usual_clips(frames.len(), clips);
    let Some(height) = body_height(frames, &usual) else {
        finished(frames.len());
        return Ok(());
    };
    let body = body_light(frames, &usual, standing, height, choice, is_cancelled)?;
    frames_by_clip(frames, clips)?.into_par_iter().try_for_each(|(mut frames, looping)| {
        body.even_clip(&mut frames, looping, is_cancelled)?;
        finished(frames.len());
        Ok(())
    })
}

/// Whether each of the frames is in a usual clip.
fn in_usual_clips(frames: usize, clips: &[CreatureClip]) -> Vec<bool> {
    let mut usual = vec![false; frames];
    for &index in clips.iter().filter(|clip| clip.usual).flat_map(|clip| &clip.frames) {
        if let Some(usual) = usual.get_mut(index) {
            *usual = true;
        }
    }
    usual
}

/// The median height of the solid part of the `usual` frames, or else of all, in texels.
fn body_height(frames: &[CreatureFrame], usual: &[bool]) -> Option<f32> {
    let usual_frames = frames.iter().zip(usual).filter(|(_, usual)| **usual).map(|(frame, _)| frame);
    let mut heights: Vec<usize> = usual_frames.filter_map(CreatureFrame::solid_height).collect();
    if heights.is_empty() {
        heights = frames.iter().filter_map(CreatureFrame::solid_height).collect();
    }
    heights.sort_unstable();
    let (low, high) = (*heights.get(heights.len().saturating_sub(1) / 2)?, heights[heights.len() / 2]);
    Some((low + high) as f32 / 2.0)
}

/// The first pass: the tables of the body, from a part of its frames, and its darkening.
fn body_light(
    frames: &[CreatureFrame],
    usual: &[bool],
    standing: &[usize],
    height: f32,
    choice: CreatureLightChoice,
    is_cancelled: &(dyn Fn() -> bool + Sync),
) -> eyre::Result<CreatureLight> {
    let weights = usual.iter().map(|&usual| if usual { 1.0 } else { OTHER_FRAME_WEIGHT });
    let sampled: Vec<(&CreatureFrame, f64)> =
        frames.iter().zip(weights).step_by(TABLE_FRAME_STEP).filter(|(frame, _)| !frame.rgba.is_empty()).collect();
    let mut ratios = RatioSums::empty();
    for group in sampled.chunks(TABLE_FRAME_GROUP) {
        let sums: Vec<RatioSums> = group.par_iter().map(|(frame, _)| RatioSums::of(frame)).collect();
        sums.iter().for_each(|sums| ratios.add(sums));
    }
    let repair = Repair { height, ratios: ChannelRatios::from_sums(&ratios), fill: choice.fill };

    let mut brightness = BrightnessSums::new();
    for group in sampled.chunks(TABLE_FRAME_GROUP) {
        check_cancelled(is_cancelled)?;
        let samples: Vec<_> = group
            .par_iter()
            .map(|(frame, _)| Surface::new(frame, &repair.light_of(frame), height).samples(frame))
            .collect();
        samples.iter().zip(group).for_each(|(samples, &(_, weight))| brightness.add(samples, weight));
    }
    let evening = Evening { height, usual: UsualBrightness::from_sums(&brightness) };

    let mut darkening = 0.0;
    if choice.darken {
        check_cancelled(is_cancelled)?;
        let standing = standing
            .iter()
            .map(|&index| frames.get(index).ok_or_else(|| eyre::eyre!("creature light: no standing frame {index}")))
            .collect::<eyre::Result<Vec<_>>>()?;
        let sums: Vec<(f64, u32)> = standing
            .par_iter()
            .filter(|frame| !frame.rgba.is_empty())
            .map(|frame| lightness_inside(frame, &evening.evened(frame, &repair.light_of(frame))))
            .collect();
        let (sum, count) = sums.iter().fold((0.0, 0), |(sum, count), (more, texels)| (sum + more, count + texels));
        darkening = darkening_of((sum / f64::from(count.max(1))) as f32);
    }
    Ok(CreatureLight { repair, evening, darkening })
}

/// The frames of every clip, with whether it loops. Empty frames are left out.
fn frames_by_clip<'a>(
    frames: &'a mut [CreatureFrame],
    clips: &[CreatureClip],
) -> eyre::Result<Vec<(Vec<&'a mut CreatureFrame>, bool)>> {
    let mut left: Vec<Option<&mut CreatureFrame>> = frames.iter_mut().map(Some).collect();
    let mut by_clip = Vec::with_capacity(clips.len());
    for clip in clips {
        let mut own = Vec::with_capacity(clip.frames.len());
        for &index in &clip.frames {
            let frame = left.get_mut(index).and_then(Option::take);
            own.push(frame.ok_or_else(|| eyre::eyre!("creature light: frame {index} is missing or in two clips"))?);
        }
        own.retain(|frame| !frame.rgba.is_empty());
        by_clip.push((own, clip.looping));
    }
    if let Some(index) = left.iter().position(Option::is_some) {
        eyre::bail!("creature light: frame {index} is in no clip");
    }
    Ok(by_clip)
}

impl CreatureLight {
    /// The second pass, for one clip. Every frame asks whether to go on: a clip of the largest bodies takes seconds.
    fn even_clip(
        &self,
        frames: &mut [&mut CreatureFrame],
        looping: bool,
        is_cancelled: &dyn Fn() -> bool,
    ) -> eyre::Result<()> {
        let mut light = Vec::with_capacity(frames.len());
        for frame in frames.iter() {
            check_cancelled(is_cancelled)?;
            light.push(self.repair.light_of(frame));
        }
        // Without the fill, white markings were left alone, and averaging would take their white to the skin around.
        if self.repair.fill {
            steady_colours(frames, &mut light, looping, is_cancelled)?;
        }
        for (frame, light) in frames.iter_mut().zip(light) {
            let evened = self.evening.evened(frame, &light);
            let texels = frame.rgba.as_chunks_mut::<{ size_of::<Texel>() }>().0;
            for ((texel, light), evened) in texels.iter_mut().zip(&light).zip(&evened) {
                if texel[ALPHA_CHANNEL] > 0 {
                    let finished = at_luminance(light, darkened_luminance(evened, self.darkening));
                    texel[..RGB_CHANNELS].copy_from_slice(&finished.map(encode));
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
