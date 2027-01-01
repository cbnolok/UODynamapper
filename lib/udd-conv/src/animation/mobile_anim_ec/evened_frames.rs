//! The creature light stage of the Enhanced packer: evens the frames of a body ([`even_creature`]) before the atlas
//! pages that take them are built, and keeps them for the page builder.
//!
//! The light is evened over all frames of a body, and the pages take the frames body by body, so the bodies are worked
//! out whole and ahead, several at a time ([`BATCH_BOX_TEXELS`]). A frame is dropped when its page takes it.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use color_eyre::eyre;
use log::info;
use rayon::prelude::*;
use udd_assets::animation::move_actions::{
    GROUP_MOUNTED, GROUP_PEACE, GROUP_WAR, MOVE_ACTION_GROUPS, MOVE_ACTION_GROUP_COUNT, MOVE_ACTION_MOVEMENTS,
    MOVE_STAND, MOVE_WALK,
};
use udd_assets::mobile_anim_ec::MobileAnimEcBodyRecord;
use uocf::enhanced::animationframe::DecodedFrame;
use uocf::uop_container::package::UopPackage;

use super::{
    adjusted_frame_center, crop_hue_mask_window, crop_rgba_frame_window, decode_filtered_frame,
    decode_planned_animation_source_shared, AnimationLayout, PlannedMobileAnimEcFrame, RGBA_ALPHA_CHANNEL,
    RGBA_CHANNELS,
};
use crate::animation::creature_light::table::{CreatureLightChoice, ResolvedCreatureLight};
use crate::animation::creature_light::{even_creature, CreatureClip, CreatureFrame};
use crate::package_progress::check_cancelled;

/// Box texels of the bodies worked out together. Most bodies have 3 to 12 million: several of them keep all threads
/// busy. The largest have 140 million and are worked out alone. The evened frames wait for their pages at 4 bytes a
/// texel, half a gigabyte for a full batch.
const BATCH_BOX_TEXELS: u64 = 128_000_000;

/// The groups of move actions in order of preference: for the clip a body is taken to stand in, and for its usual clips.
const STANDING_GROUPS: [i8; MOVE_ACTION_GROUP_COUNT] = [GROUP_PEACE, GROUP_MOUNTED, GROUP_WAR];
/// The movements a body is mostly seen in: they say what its skin usually looks like.
const USUAL_MOVEMENTS: [u8; 2] = [MOVE_STAND, MOVE_WALK];
/// The actions most like standing, in order of preference, for a body whose records name no stand action.
const USUAL_STANDING_ACTIONS: [u16; 6] = [25, 4, 1, 0, 24, 22];

/// The bodies to even, by `AnimationFrame` body, and what the calculation has to know of their frames.
#[derive(Default)]
pub(super) struct CreatureLightPlan {
    bodies: BTreeMap<u32, BodyPlan>,
}

struct BodyPlan {
    choice: CreatureLightChoice,
    /// By action and facing.
    clips: Vec<ClipPlan>,
}

/// The frames of an action in one facing.
struct ClipPlan {
    action: u16,
    /// Source frame indexes in play order.
    frames: Vec<u16>,
    looping: bool,
    /// The body stands in this clip.
    standing: bool,
    /// The clip shows the body as it is mostly seen.
    usual: bool,
}

impl CreatureLightPlan {
    /// The clips are those of the animation records; a frame that two sequences show is in the clip of the first.
    pub(super) fn new(layout: &AnimationLayout, light: &ResolvedCreatureLight) -> Self {
        let mut bodies = BTreeMap::<u32, BodyPlan>::new();
        let mut in_a_clip = HashSet::new();
        for slots in layout.slots.chunk_by(|left, right| left.animation_index == right.animation_index) {
            let (frames_body, action) = (slots[0].source_body_id, slots[0].source_action);
            let Some(choice) = light.choice_for(frames_body) else {
                continue;
            };
            let frames: Vec<u16> = slots
                .iter()
                .filter_map(|slot| slot.source_frame_index)
                .filter(|&index| in_a_clip.insert((frames_body, index)))
                .collect();
            if !frames.is_empty() {
                let body = bodies.entry(frames_body).or_insert_with(|| BodyPlan { choice, clips: Vec::new() });
                body.clips.push(ClipPlan { action, frames, looping: false, standing: false, usual: false });
            }
        }

        let mut records = HashMap::<u32, Vec<&MobileAnimEcBodyRecord>>::new();
        for record in &layout.bodies {
            records.entry(record.frames_body_id).or_default().push(record);
        }
        let shown_action: HashMap<(u32, u16), u16> = layout
            .animations
            .iter()
            .map(|animation| ((animation.body_id, animation.action_id), animation.resolved_action_id))
            .collect();
        for (frames_body, body) in &mut bodies {
            body.mark_moves(records.get(frames_body).map_or(&[], Vec::as_slice), &shown_action);
        }
        info!(
            "Mobile creature light: {} AnimationFrame bodies with {} frames are evened",
            bodies.len(),
            in_a_clip.len()
        );
        Self { bodies }
    }

    pub(super) fn evens(&self, frames_body: u32) -> bool {
        self.bodies.contains_key(&frames_body)
    }
}

impl BodyPlan {
    /// Marks the clips the body stands, walks or runs in, and its usual ones, by the move actions of the `records`
    /// shown with its frames; `shown_action` gives the action whose frames a (server body, action) shows.
    fn mark_moves(&mut self, records: &[&MobileAnimEcBodyRecord], shown_action: &HashMap<(u32, u16), u16>) {
        let named = |group: i8, movement: u8| {
            records.iter().filter_map(move |record| {
                shown_action.get(&(record.body_id, record.move_action(group, movement)?)).copied()
            })
        };
        let looping: HashSet<u16> = MOVE_ACTION_GROUPS
            .iter()
            .flat_map(|&group| MOVE_ACTION_MOVEMENTS.iter().flat_map(move |&movement| named(group, movement)))
            .collect();
        let standing = STANDING_GROUPS
            .iter()
            .flat_map(|&group| named(group, MOVE_STAND))
            .chain(USUAL_STANDING_ACTIONS)
            .find(|&action| self.clips.iter().any(|clip| clip.action == action))
            .unwrap_or(self.clips[0].action);
        // Of the first group that names a clip of the body.
        let usual: HashSet<u16> = STANDING_GROUPS
            .iter()
            .map(|&group| USUAL_MOVEMENTS.iter().flat_map(|&movement| named(group, movement)).collect())
            .find(|actions: &HashSet<u16>| self.clips.iter().any(|clip| actions.contains(&clip.action)))
            .unwrap_or_default();
        for clip in &mut self.clips {
            clip.looping = looping.contains(&clip.action);
            clip.standing = clip.action == standing;
            clip.usual = usual.contains(&clip.action);
        }
    }
}

/// The evened frames the pages have not taken yet.
pub(super) struct EvenedFrames<'a> {
    plan: &'a CreatureLightPlan,
    animationframe_packages: &'a HashMap<Arc<PathBuf>, UopPackage>,
    /// Told how many frames are evened so far.
    report: &'a (dyn Fn(u64) + Sync),
    is_cancelled: &'a (dyn Fn() -> bool + Sync),
    evened_count: AtomicU64,
    /// By body and source frame index, cut to the planned window.
    ready: HashMap<(u32, u16), DecodedFrame>,
    /// The last body worked out; the pages take the bodies in ascending order.
    last_body: Option<u32>,
}

impl<'a> EvenedFrames<'a> {
    pub(super) fn new(
        plan: &'a CreatureLightPlan,
        animationframe_packages: &'a HashMap<Arc<PathBuf>, UopPackage>,
        report: &'a (dyn Fn(u64) + Sync),
        is_cancelled: &'a (dyn Fn() -> bool + Sync),
    ) -> Self {
        Self {
            plan,
            animationframe_packages,
            report,
            is_cancelled,
            evened_count: AtomicU64::new(0),
            ready: HashMap::new(),
            last_body: None,
        }
    }

    /// Works out the bodies of the next page, which takes the first `page_len` of the `remaining` frames, and with them
    /// as many of the following ones as fit a batch. `remaining` is in the order of the pages.
    pub(super) fn prepare(&mut self, remaining: &[PlannedMobileAnimEcFrame], page_len: usize) -> eyre::Result<()> {
        let (plan, last_body) = (self.plan, self.last_body);
        let is_to_do = |frame: &PlannedMobileAnimEcFrame| Some(frame.body_id) > last_body && plan.evens(frame.body_id);
        let Some(last_of_page) = remaining[..page_len].iter().rfind(|frame| is_to_do(frame)) else {
            return Ok(());
        };
        let mut bodies = remaining
            .chunk_by(|left, right| left.body_id == right.body_id)
            .filter(|frames| is_to_do(&frames[0]))
            .peekable();
        while bodies.peek().is_some_and(|frames| frames[0].body_id <= last_of_page.body_id) {
            let mut batch = Vec::new();
            let mut batch_texels = 0;
            while let Some(frames) = bodies
                .next_if(|frames| batch.is_empty() || batch_texels + box_texels(frames) <= BATCH_BOX_TEXELS)
            {
                batch_texels += box_texels(frames);
                self.last_body = Some(frames[0].body_id);
                batch.push(frames);
            }
            let evened = batch.into_par_iter().map(|frames| self.even_body(frames)).collect::<eyre::Result<Vec<_>>>()?;
            self.ready.extend(evened.into_iter().flatten());
        }
        Ok(())
    }

    pub(super) fn has(&self, frame: &PlannedMobileAnimEcFrame) -> bool {
        self.ready.contains_key(&(frame.body_id, frame.source_frame_index))
    }

    /// The evened pixels of `frame`, cut to its window; `None` for a frame of a body that stays as it is.
    pub(super) fn take(&mut self, frame: &PlannedMobileAnimEcFrame) -> Option<DecodedFrame> {
        self.ready.remove(&(frame.body_id, frame.source_frame_index))
    }

    /// Evens all frames of a body.
    fn even_body(&self, planned: &[PlannedMobileAnimEcFrame]) -> eyre::Result<Vec<((u32, u16), DecodedFrame)>> {
        let body_id = planned[0].body_id;
        let body = &self.plan.bodies[&body_id];
        let mut cleaned = self.cleaned_frames(planned)?;
        let mut done = Vec::with_capacity(planned.len());
        let mut indexes = Vec::with_capacity(planned.len());
        let mut frames = Vec::with_capacity(planned.len());
        let mut clips = Vec::with_capacity(body.clips.len());
        let mut standing = Vec::new();
        for clip in &body.clips {
            let start = frames.len();
            for &index in &clip.frames {
                match cleaned.remove(&index) {
                    // Nothing to even, and no neighbour for the frames beside it.
                    Some(frame) if is_blank(&frame) => done.push(((body_id, index), decoded_frame(frame))),
                    Some(frame) => {
                        indexes.push(index);
                        frames.push(frame);
                    }
                    None => {}
                }
            }
            if clip.standing && start < frames.len() {
                standing.push(start);
            }
            let frames = (start..frames.len()).collect();
            clips.push(CreatureClip { frames, looping: clip.looping, usual: clip.usual });
        }
        eyre::ensure!(
            cleaned.is_empty(),
            "EC mobile animation body {body_id}: {} frames belong to no animation",
            cleaned.len()
        );
        let report = |count: usize| {
            let count = count as u64;
            (self.report)(self.evened_count.fetch_add(count, Ordering::Relaxed) + count);
        };
        report(done.len());
        even_creature(&mut frames, &clips, &standing, body.choice, self.is_cancelled, &report)?;
        done.extend(indexes.into_iter().map(|index| (body_id, index)).zip(frames.into_iter().map(decoded_frame)));
        Ok(done)
    }

    /// The frames of a body after their cleanup filter, by source frame index. Frames sharing a source come in runs.
    fn cleaned_frames(&self, planned: &[PlannedMobileAnimEcFrame]) -> eyre::Result<HashMap<u16, CreatureFrame>> {
        let runs: Vec<&[PlannedMobileAnimEcFrame]> =
            planned.chunk_by(|left, right| left.source == right.source).collect();
        let cleaned = runs
            .into_par_iter()
            .map(|run| {
                check_cancelled(self.is_cancelled)?;
                let animation = decode_planned_animation_source_shared(&run[0].source, self.animationframe_packages)?;
                run.iter()
                    .map(|frame| {
                        let entry = frame.source_entry(&animation)?;
                        let decoded = decode_filtered_frame(&animation, &entry, frame.filter)?;
                        Ok((frame.source_frame_index, creature_frame(decoded, frame)?))
                    })
                    .collect::<eyre::Result<Vec<_>>>()
            })
            .collect::<eyre::Result<Vec<_>>>()?;
        Ok(cleaned.into_iter().flatten().collect())
    }
}

/// The window of `planned` in its `decoded` frame.
fn creature_frame(decoded: DecodedFrame, planned: &PlannedMobileAnimEcFrame) -> eyre::Result<CreatureFrame> {
    let window = planned.source_window();
    let hue_mask =
        if decoded.hue_mask.is_empty() { Vec::new() } else { crop_hue_mask_window(&decoded, window)? };
    Ok(CreatureFrame {
        width: window.width as usize,
        height: window.height as usize,
        anchor: (
            adjusted_frame_center(decoded.center_x, window.left, "EC mobile frame center_x")?.into(),
            adjusted_frame_center(decoded.center_y, window.top, "EC mobile frame center_y")?.into(),
        ),
        rgba: crop_rgba_frame_window(
            decoded.width,
            decoded.height,
            decoded.data,
            window.left,
            window.top,
            window.width,
            window.height,
        )?,
        hue_mask,
    })
}

/// No texel of the frame is visible.
fn is_blank(frame: &CreatureFrame) -> bool {
    frame.rgba.as_chunks::<RGBA_CHANNELS>().0.iter().all(|texel| texel[RGBA_ALPHA_CHANNEL] == 0)
}

/// An evened frame as the page builder takes it. Sizes and anchors came from 16-bit ones.
fn decoded_frame(frame: CreatureFrame) -> DecodedFrame {
    DecodedFrame {
        width: frame.width as u16,
        height: frame.height as u16,
        center_x: frame.anchor.0 as i16,
        center_y: frame.anchor.1 as i16,
        data: frame.rgba,
        hue_mask: frame.hue_mask,
    }
}

/// Texels of the boxes of `frames`, at the client's size.
fn box_texels(frames: &[PlannedMobileAnimEcFrame]) -> u64 {
    frames.iter().map(|frame| u64::from(frame.source_width) * u64::from(frame.source_height)).sum()
}

#[cfg(test)]
mod tests;
