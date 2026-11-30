//! Selects local or shared-library implementations at the frontend entry point.

use std::path::{Path, PathBuf};

use color_eyre::eyre;
use serde::{Serialize, de::DeserializeOwned};
use udd_conv::atlas::{bc7_rdo_device::bc7_rdo_device, bc_encode_device::bc_encode_device};
use udd_conv::cc_gumps::{CcGumpsBuildSummary, CcGumpsOptions, convert_gumps_to_uddp_from_sources_with_control};
use udd_conv::classic_patches::ClassicPatchOptions;
use udd_conv::ec_gumps::{EcGumpsBuildSummary, EcGumpsOptions, convert_ec_gumps_to_uddp_from_sources_with_control};
use udd_conv::mobile_anim_cc::{MobileAnimCcAtlasOptions, MobileAnimCcBuildSummary,
    convert_anim_mul_to_mobile_anim_cc_uddp_from_sources_with_control};
use udd_conv::mobile_anim_ec::{MobileAnimEcAtlasOptions, MobileAnimEcBuildSummary,
    convert_animationframe_uop_to_mobile_anim_ec_uddp_from_sources_with_control};
use udd_conv::package_progress::ConversionCancelled;
use udd_conv::runtime_jobs::{self, Progress, ProgressEvent, Request};
use uot_tool_launcher::common::{self, CLASSIC_GUMPS, CLASSIC_MOBILES, ENHANCED_GUMPS, ENHANCED_MOBILES, JobError};

use crate::effects_job::{EffectsPacker, pack_effects_in_runtime, pack_effects_locally};

type Pack<T, S> = fn(&[PathBuf], &Path, &T, Progress<'_>) -> eyre::Result<S>;
type ClassicGumpsPack = fn(&[PathBuf], &Path, &ClassicPatchOptions, &CcGumpsOptions, Progress<'_>)
    -> eyre::Result<CcGumpsBuildSummary>;

#[derive(Clone, Copy)]
pub struct PackJobs {
    pub effects: EffectsPacker,
    pub classic_gumps: ClassicGumpsPack,
    pub enhanced_gumps: Pack<EcGumpsOptions, EcGumpsBuildSummary>,
    pub classic_mobiles: Pack<MobileAnimCcAtlasOptions, MobileAnimCcBuildSummary>,
    pub enhanced_mobiles: Pack<MobileAnimEcAtlasOptions, MobileAnimEcBuildSummary>,
}

impl PackJobs {
    pub const LOCAL: Self = Self {
        effects: pack_effects_locally,
        classic_gumps: |sources, output, patches, options, progress| {
            convert_gumps_to_uddp_from_sources_with_control(sources, output, patches, options,
                |event| progress.payload(event), |event| progress.package(event), progress.cancelled)
        },
        enhanced_gumps: |sources, output, options, progress| {
            convert_ec_gumps_to_uddp_from_sources_with_control(sources, output, options,
                |event| progress.payload(event), |event| progress.package(event), progress.cancelled)
        },
        classic_mobiles: |sources, output, options, progress| {
            convert_anim_mul_to_mobile_anim_cc_uddp_from_sources_with_control(sources, output, options,
                |event| progress.payload(event), |event| progress.package(event), progress.cancelled)
        },
        enhanced_mobiles: |sources, output, options, progress| {
            convert_animationframe_uop_to_mobile_anim_ec_uddp_from_sources_with_control(sources, output, options,
                |event| progress.payload(event), |event| progress.package(event), progress.cancelled)
        },
    };

    pub const SHARED: Self = Self {
        effects: pack_effects_in_runtime,
        classic_gumps: |sources, output, patches, options, progress| {
            run_shared(CLASSIC_GUMPS, sources, output, (patches, options), progress)
        },
        enhanced_gumps: |sources, output, options, progress| {
            run_shared(ENHANCED_GUMPS, sources, output, options, progress)
        },
        classic_mobiles: |sources, output, options, progress| {
            run_shared(CLASSIC_MOBILES, sources, output, options, progress)
        },
        enhanced_mobiles: |sources, output, options, progress| {
            run_shared(ENHANCED_MOBILES, sources, output, options, progress)
        },
    };
}

fn run_shared<T: Serialize, S: DeserializeOwned>(
    kind: u8, sources: &[PathBuf], output: &Path, options: T, progress: Progress<'_>,
) -> eyre::Result<S> {
    let request = runtime_jobs::encode(&Request {
        sources: sources.to_vec(), output: output.to_path_buf(), options,
        encode_device: bc_encode_device(), rdo_device: bc7_rdo_device(),
    })?;
    let forward = |data: &[u8]| {
        if let Some(report) = progress.report {
            match runtime_jobs::decode::<ProgressEvent>(data) {
                Ok(event) => report(event),
                Err(error) => log::warn!("could not read shared pack progress: {error:#}"),
            }
        }
    };
    let events: &(dyn Fn(&[u8]) + Sync) = &forward;
    let result = common::pack_job(kind, &request, progress.report.is_some().then_some(events), progress.cancelled)
        .map_err(|error| match error {
            JobError::Cancelled => eyre::Report::new(ConversionCancelled),
            JobError::Failed(message) => eyre::eyre!(message),
        })?;
    runtime_jobs::decode(&result)
}
