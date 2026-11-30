//! Where the packers' BC7 page encode and BC1 gump encode run ([`set_bc_encode_device`]): on the CPU, on the GPU
//! (uot_gpu_compute::page_encode), or by default (Auto) both on the GPU when a wgpu adapter is there, falling back on
//! the CPU without one or when the GPU fails (the user, 2026-11-22: the GPU's whole BC7 packs come out 0.5 % smaller
//! after Zstd than the CPU's, its encode 2.3 to 2.9 times as fast with the CPU's threads free, the pack time level).
//! The GPU encodes BC7 at [`GPU_BC7_QUALITY`], the profile whose quality matches the CPU encoder's, with blocks of its
//! own; both give the same blocks from run to run. The mobile animation pages take a [`Bc7EncodeQuality`] of their own
//! ([`MOBILE_ANIM_BC7_QUALITY`] unless the packer is asked for another, [`on_bc7_devices_at`]). The GPU's BC1
//! ([`encode_bc1_on_device`]: the single Classic gumps) keeps the CPU's one bit of alpha on every texel, ten times
//! faster, half a dB below its colour (docs/agent_notes/atlas_page_compression.md, "GPU block encoding"). The device
//! starts at the first image encoded and stays for the process, compiling each format's pipeline at its first image;
//! the images encoded at once share it.
//! The BC7 RDO runs after the encode, on its own device (`bc7_rdo_device`).

use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, OnceLock};

use crate::atlas::bc7_rdo_device::on_bc7_rdo_device;
use uot_gpu_compute::block_encode::Bc7Quality;
use uot_gpu_compute::page_encode::PageEncoderGpu;
use uot_texture_codecs::bc1::encode_bc1;
use uot_texture_codecs::bc7::{
    encode_to_bc7_with_rdo_options_and_stage_progress, preferred_bc7_encoder_backend, Bc7EncodeAccelerator,
    Bc7RdoOptions, ImageExtent, RawImageFormat, DEFAULT_BC7_RDO_LOOKBACK_BLOCKS, NO_BC7_RDO_LAMBDA,
};

/// Bytes of a BC7 block.
const BLOCK_BYTES: usize = 16;

/// How hard the BC7 page encode searches each block: the GPU encoder's profile of that name. The CPU encoder has one
/// search, about UltraFast's, and ignores the choice.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum Bc7EncodeQuality {
    /// The one-subset modes alone (and the two-plane ones on blocks with alpha): the CPU encoder's quality, the
    /// fastest.
    UltraFast,
    /// The two-subset modes too, on a few of their partitions.
    VeryFast,
    /// More of the two-subset partitions: the fewest blocks washed across a change of hue. The mobile animation
    /// packers' default.
    #[default]
    Fast,
}

/// The quality of the mobile animation pages unless their packer is asked for another (the user, 2026-11-28): the
/// 4x4 blocks across the Enhanced hooves' change from orange to grey come out washed at UltraFast, which SPAN 2x
/// shows (docs/agent_notes/mobile_animation_motion.md, "Pale patches on the hooves at SPAN 2x").
pub const MOBILE_ANIM_BC7_QUALITY: Bc7EncodeQuality = Bc7EncodeQuality::Fast;

/// The quality of every other BC7 page (art, land, auxiliary textures, the 2x pages of `--prescale`): the GPU profile
/// whose quality matches the CPU encoder's (docs/agent_notes/atlas_page_compression.md, "BC7 encode on the GPU").
pub const GPU_BC7_QUALITY: Bc7EncodeQuality = Bc7EncodeQuality::UltraFast;

impl Bc7EncodeQuality {
    pub const ALL: [Self; 3] = [Self::UltraFast, Self::VeryFast, Self::Fast];

    /// The name the CLI and the GUI config use.
    pub const fn name(self) -> &'static str {
        match self {
            Self::UltraFast => "ultrafast",
            Self::VeryFast => "veryfast",
            Self::Fast => "fast",
        }
    }

    /// The GPU encoder's profile.
    pub const fn gpu_quality(self) -> Bc7Quality {
        match self {
            Self::UltraFast => Bc7Quality::UltraFast,
            Self::VeryFast => Bc7Quality::VeryFast,
            Self::Fast => Bc7Quality::Fast,
        }
    }
}

/// Where the BC7 page encode and the BC1 gump encode run.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[repr(u8)]
pub enum BcEncodeDevice {
    /// Both on the GPU when an adapter is there, the CPU otherwise (and when the GPU fails).
    #[default]
    Auto = 0,
    Cpu = 1,
    /// The GPU for both, failing the pack without one.
    Gpu = 2,
}

/// The formats the device setting places.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EncodedFormat {
    Bc7,
    Bc1,
}

/// Where the images of one format are encoded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EncodeOn {
    Cpu,
    /// The GPU, the CPU when there is none or it fails.
    GpuOrCpu,
    /// The GPU, failing without one.
    Gpu,
}

impl BcEncodeDevice {
    fn from_u8(value: u8) -> Self {
        match value {
            1 => Self::Cpu,
            2 => Self::Gpu,
            _ => Self::Auto,
        }
    }

    /// Where `format`'s images are encoded: Auto puts both formats on the GPU, falling back on the CPU, the user's
    /// choice (docs/agent_notes/atlas_page_compression.md, "BC7 encode on the GPU").
    fn encode_on(self, format: EncodedFormat) -> EncodeOn {
        match (self, format) {
            (Self::Cpu, _) => EncodeOn::Cpu,
            (Self::Auto, _) => EncodeOn::GpuOrCpu,
            (Self::Gpu, _) => EncodeOn::Gpu,
        }
    }
}

/// Where the encode runs until [`set_bc_encode_device`]: the crate's own tests stay off the GPU, like its other GPU
/// work.
const INITIAL_DEVICE: BcEncodeDevice = if cfg!(test) { BcEncodeDevice::Cpu } else { BcEncodeDevice::Auto };

static DEVICE: AtomicU8 = AtomicU8::new(INITIAL_DEVICE as u8);

/// Sets where the packers' BC7 page encode and BC1 gump encode run (Auto by default, the CPU in this crate's tests).
pub fn set_bc_encode_device(device: BcEncodeDevice) {
    DEVICE.store(device as u8, Ordering::Relaxed);
}

/// Where the packers' BC7 page encode and BC1 gump encode run.
pub fn bc_encode_device() -> BcEncodeDevice {
    BcEncodeDevice::from_u8(DEVICE.load(Ordering::Relaxed))
}

/// `options` with the page encoded on the device [`bc_encode_device`] names, at [`GPU_BC7_QUALITY`].
pub fn on_bc_encode_device(options: Bc7RdoOptions) -> Bc7RdoOptions {
    options.with_encoder(bc7_encoder(bc_encode_device(), GPU_BC7_QUALITY))
}

/// The BC7 encoder `device` places the pages on, at `quality`: none for the CPU's own.
fn bc7_encoder(device: BcEncodeDevice, quality: Bc7EncodeQuality) -> Option<Arc<dyn Bc7EncodeAccelerator>> {
    match device.encode_on(EncodedFormat::Bc7) {
        EncodeOn::Cpu => None,
        EncodeOn::GpuOrCpu => Some(Arc::new(GpuEncode { fall_back: true, quality })),
        EncodeOn::Gpu => Some(Arc::new(GpuEncode { fall_back: false, quality })),
    }
}

/// `options` with the encode on the device [`bc_encode_device`] names and the RDO on the one
/// [`bc7_rdo_device`](crate::atlas::bc7_rdo_device::bc7_rdo_device) names: what the packers encode their pages with,
/// at [`GPU_BC7_QUALITY`].
pub fn on_bc7_devices(options: Bc7RdoOptions) -> Bc7RdoOptions {
    on_bc7_devices_at(options, GPU_BC7_QUALITY)
}

/// [`on_bc7_devices`] with the GPU encoding at `quality`: the mobile animation pages'.
pub fn on_bc7_devices_at(options: Bc7RdoOptions, quality: Bc7EncodeQuality) -> Bc7RdoOptions {
    on_bc7_rdo_device(options).with_encoder(bc7_encoder(bc_encode_device(), quality))
}

/// Encodes `rgba` (straight RGBA8888 of `extent`) to BC1 blocks on the device [`bc_encode_device`] names: the GPU's
/// BC1 or the CPU's, both with BC1's one bit of alpha (below one half is transparent black). Auto takes the GPU's,
/// falling back on the CPU without one or when it fails.
pub fn encode_bc1_on_device(rgba: &[u8], extent: ImageExtent) -> Result<Vec<u8>, String> {
    let fall_back = match bc_encode_device().encode_on(EncodedFormat::Bc1) {
        EncodeOn::Cpu => return encode_bc1(rgba, extent).map_err(|error| error.to_string()),
        EncodeOn::GpuOrCpu => true,
        EncodeOn::Gpu => false,
    };
    let result = match gpu() {
        Ok(gpu) => gpu.encode_bc1(rgba, extent.width(), extent.height())
            .map(|blocks| blocks.as_flattened().to_vec()).map_err(|error| format!("{error:#}")),
        Err(error) => Err(error.clone()),
    };
    match result {
        Err(error) if fall_back => {
            if gpu().is_ok() {
                log::warn!("BC1 encode on the GPU failed, the CPU encodes the image: {error}");
            }
            encode_bc1(rgba, extent).map_err(|error| error.to_string())
        }
        result => result,
    }
}

/// The process's GPU encoder, or why there is none.
fn gpu() -> &'static Result<PageEncoderGpu, String> {
    static GPU: OnceLock<Result<PageEncoderGpu, String>> = OnceLock::new();
    GPU.get_or_init(|| {
        let gpu = PageEncoderGpu::new().map_err(|error| format!("{error:#}"));
        match &gpu {
            Ok(gpu) => log::info!("BC encode on the GPU: {}", gpu.adapter()),
            Err(error) => log::warn!("BC encode: no GPU ({error})"),
        }
        gpu
    })
}

/// The GPU encode at `quality`, falling back on the CPU's when told to.
struct GpuEncode {
    fall_back: bool,
    quality: Bc7EncodeQuality,
}

impl Bc7EncodeAccelerator for GpuEncode {
    fn encode(&self, rgba: &[u8], extent: ImageExtent, progress: &(dyn Fn(usize) + Sync))
        -> Result<Vec<[u8; BLOCK_BYTES]>, String> {
        let result = match gpu() {
            Ok(gpu) => gpu.encode(rgba, extent.width(), extent.height(), self.quality.gpu_quality())
                .map_err(|error| format!("{error:#}")),
            Err(error) => Err(error.clone()),
        };
        match result {
            Ok(blocks) => {
                progress(blocks.len());
                Ok(blocks)
            }
            Err(error) if self.fall_back => {
                if gpu().is_ok() {
                    log::warn!("BC7 encode on the GPU failed, the CPU encodes the page: {error}");
                }
                let plain = Bc7RdoOptions::new(NO_BC7_RDO_LAMBDA, DEFAULT_BC7_RDO_LOOKBACK_BLOCKS);
                let texture = encode_to_bc7_with_rdo_options_and_stage_progress(rgba, extent,
                    RawImageFormat::Rgba8888, preferred_bc7_encoder_backend(), &plain, |_, done| progress(done))
                    .map_err(|error| error.to_string())?;
                Ok(texture.blocks().chunks_exact(BLOCK_BYTES)
                    .map(|block| block.try_into().expect("whole BC7 blocks")).collect())
            }
            Err(error) => Err(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The crate's tests start on the CPU, where every packer test encodes, and the device takes each setting.
    #[test]
    fn the_encode_starts_on_the_cpu_in_tests_and_takes_each_device() {
        assert_eq!(INITIAL_DEVICE, BcEncodeDevice::Cpu);
        for device in [BcEncodeDevice::Auto, BcEncodeDevice::Cpu, BcEncodeDevice::Gpu] {
            assert_eq!(BcEncodeDevice::from_u8(device as u8), device);
        }
        assert!(on_bc_encode_device(Bc7RdoOptions::default()).encoder.is_none());
    }

    /// Auto encodes the BC1 and the BC7 on the GPU (the CPU without one); GPU forces both onto the GPU, CPU both onto
    /// the CPU.
    #[test]
    fn auto_puts_the_bc1_and_the_bc7_on_the_gpu() {
        use EncodeOn::{Cpu, Gpu, GpuOrCpu};
        for (device, bc7, bc1) in [(BcEncodeDevice::Auto, GpuOrCpu, GpuOrCpu), (BcEncodeDevice::Cpu, Cpu, Cpu),
            (BcEncodeDevice::Gpu, Gpu, Gpu)] {
            assert_eq!(device.encode_on(EncodedFormat::Bc7), bc7, "{device:?} BC7");
            assert_eq!(device.encode_on(EncodedFormat::Bc1), bc1, "{device:?} BC1");
            assert_eq!(bc7_encoder(device, GPU_BC7_QUALITY).is_some(), bc7 != Cpu, "{device:?} BC7 encoder");
        }
    }

    /// The mobile animation pages take Fast, every other BC7 page UltraFast; each quality is the GPU profile of its
    /// name.
    #[test]
    fn the_mobile_pages_encode_at_fast_and_the_others_at_ultrafast() {
        assert_eq!(Bc7EncodeQuality::default(), MOBILE_ANIM_BC7_QUALITY);
        assert_eq!(MOBILE_ANIM_BC7_QUALITY, Bc7EncodeQuality::Fast);
        assert_eq!(GPU_BC7_QUALITY, Bc7EncodeQuality::UltraFast);
        for (quality, gpu, name) in [(Bc7EncodeQuality::UltraFast, Bc7Quality::UltraFast, "ultrafast"),
            (Bc7EncodeQuality::VeryFast, Bc7Quality::VeryFast, "veryfast"),
            (Bc7EncodeQuality::Fast, Bc7Quality::Fast, "fast")] {
            assert_eq!(quality.gpu_quality(), gpu);
            assert_eq!(quality.name(), name);
        }
        assert_eq!(Bc7EncodeQuality::ALL.len(), 3);
    }
}
