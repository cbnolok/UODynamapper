use std::path::PathBuf;
use serde::{Deserialize, Serialize};
use udd_conv::atlas::bc7_rdo_device::Bc7RdoDevice;
use udd_conv::atlas::bc_encode_device::{Bc7EncodeQuality, BcEncodeDevice, MOBILE_ANIM_BC7_QUALITY};
use udd_conv::classic_sources::SourceFormatPreference;
/// Which client folder the Classic gumps job reads, as `pack-gumps` chooses it: the Enhanced client's copy of the
/// Classic gumps only when chosen, never as a fallback for a Classic folder without gumps.
pub use udd_conv::classic_sources::ClassicGumpsClient;
use udd_conv::cc_radar::RadarFormat;
use udd_conv::ec_gumps::EC_GUMP_DEFAULT_MAX_ID;
use udd_conv::hues::HueRampMode;
use udd_conv::bc7_lossy::{Bc7LossyLevel, MOBILE_ANIM_BC7_LOSSY_LEVEL};
use udd_conv::page_compression::{
    BC7_PAGE_ZSTD_LEVEL, LOSSLESS_PAGE_ZSTD_LEVEL, MOBILE_ANIM_PAGE_CODING, MOBILE_ANIM_PAGE_ZSTD_LEVEL,
    MobileAnimPageCoding,
};
use udd_conv::upscale::UpscaleFilter;
use uocf::map_edition::MapEdition;

#[derive(Deserialize, Serialize, Clone, Copy, PartialEq, Eq, Debug)]
pub enum TextureOptimization {
    None,
    Bc7,
    Bc7Zstd,
}

/// How a mobile animation job codes its pages' compression pass (`--page-coding`, [`MobileAnimPageCoding`]).
#[derive(Deserialize, Serialize, Clone, Copy, PartialEq, Eq, Debug)]
pub enum MobilePageCoding {
    /// Plain Zstd of the BC7 blocks.
    Zstd,
    /// The BC7 field split, then Zstd: the default.
    FieldsZstd,
    /// The BC7 field split, then LZ4 HC, which takes no Zstd level.
    FieldsLz4Hc,
}

impl MobilePageCoding {
    pub const fn coding(self) -> MobileAnimPageCoding {
        match self {
            Self::Zstd => MobileAnimPageCoding::Zstd,
            Self::FieldsZstd => MobileAnimPageCoding::FieldsZstd,
            Self::FieldsLz4Hc => MobileAnimPageCoding::FieldsLz4Hc,
        }
    }
}

impl Default for MobilePageCoding {
    fn default() -> Self {
        match MOBILE_ANIM_PAGE_CODING {
            MobileAnimPageCoding::Zstd => Self::Zstd,
            MobileAnimPageCoding::FieldsZstd => Self::FieldsZstd,
            MobileAnimPageCoding::FieldsLz4Hc => Self::FieldsLz4Hc,
        }
    }
}

/// How much a mobile animation job conditions its BC7 pages after the encode (`--bc7-lossy`, [`Bc7LossyLevel`]); a
/// job writing RGBA8888 pages ignores it.
#[derive(Deserialize, Serialize, Clone, Copy, PartialEq, Eq, Debug)]
pub enum MobileBc7Lossy {
    /// The blocks as encoded: the default.
    Lossless,
    /// Decent compression and the best quality, with minimal loss.
    Minimal,
    /// Slight quality loss.
    Slight,
    /// Moderate quality loss.
    Moderate,
}

impl MobileBc7Lossy {
    pub const fn level(self) -> Bc7LossyLevel {
        match self {
            Self::Lossless => Bc7LossyLevel::Lossless,
            Self::Minimal => Bc7LossyLevel::Minimal,
            Self::Slight => Bc7LossyLevel::Slight,
            Self::Moderate => Bc7LossyLevel::Moderate,
        }
    }
}

impl Default for MobileBc7Lossy {
    fn default() -> Self {
        match MOBILE_ANIM_BC7_LOSSY_LEVEL {
            Bc7LossyLevel::Lossless => Self::Lossless,
            Bc7LossyLevel::Minimal => Self::Minimal,
            Bc7LossyLevel::Slight => Self::Slight,
            Bc7LossyLevel::Moderate => Self::Moderate,
        }
    }
}

/// How hard a mobile animation job's GPU encode searches each BC7 block (`--bc7-quality`, [`Bc7EncodeQuality`]); a
/// job writing RGBA8888 pages, or encoding on the CPU, ignores it.
#[derive(Deserialize, Serialize, Clone, Copy, PartialEq, Eq, Debug)]
pub enum MobileBc7Quality {
    /// The CPU encoder's quality, the fastest.
    UltraFast,
    VeryFast,
    /// The fewest washed blocks across a change of hue: the default.
    Fast,
}

impl MobileBc7Quality {
    pub const fn quality(self) -> Bc7EncodeQuality {
        match self {
            Self::UltraFast => Bc7EncodeQuality::UltraFast,
            Self::VeryFast => Bc7EncodeQuality::VeryFast,
            Self::Fast => Bc7EncodeQuality::Fast,
        }
    }
}

impl Default for MobileBc7Quality {
    fn default() -> Self {
        match MOBILE_ANIM_BC7_QUALITY {
            Bc7EncodeQuality::UltraFast => Self::UltraFast,
            Bc7EncodeQuality::VeryFast => Self::VeryFast,
            Bc7EncodeQuality::Fast => Self::Fast,
        }
    }
}

/// Whether a mobile animation job measures the walk and run strides of the package it wrote (`udd-cli tool strides
/// measure`). Either way the repack keeps the strides of the clips whose frames did not change, and fills the others
/// from the stride cache where they are made from client frames measured before.
#[derive(Deserialize, Serialize, Clone, Copy, PartialEq, Eq, Debug)]
pub enum StrideMeasurement {
    Off,
    /// The clips still without a stride (`measure changed`): none for an unmodified client.
    Changed,
    /// Every clip again (`measure full`; minutes).
    Full,
}

/// Whether a mobile animation job also packs 2x frames made ahead of time (`--prescale`, `--prescale-max-side`): off
/// by default and not recommended, the renderer making the same 2x frames at run time. On, the bodies
/// MobilePrescale.kdl lists as "always", and with `max_side` each body whose largest stored frame is at most that
/// many pixels wide and high, but those listed as "never".
#[derive(Deserialize, Serialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct MobilePrescale {
    pub enabled: bool,
    pub max_side: Option<u16>,
}

/// What the Enhanced gumps job does with the Classic gumps Interface.uop repeats.
#[derive(Deserialize, Serialize, Clone, Copy, PartialEq, Eq, Debug)]
pub enum GumpsEcSharing {
    /// Leave out each single gump the gumps_cc.uddp of the output folder draws the same (`pack-ec-gumps
    /// --share-with`), packing standalone when there is none.
    ShareWithGumpsCc,
    /// Keep every gump, so the package needs no gumps_cc.uddp.
    Standalone,
}

/// How the hues job spreads the 32 Classic `hues.mul` colours over a palette row (`pack-hues --hue-ramp`).
#[derive(Deserialize, Serialize, Clone, Copy, PartialEq, Eq, Debug)]
pub enum HueRamp {
    /// Colour i at x = 8i, ramping linearly to colour i + 1, as EA's Hues.uop does.
    Linear,
    /// Each colour repeated over 8 texels.
    Flat,
}

impl From<HueRamp> for HueRampMode {
    fn from(ramp: HueRamp) -> Self {
        match ramp {
            HueRamp::Linear => HueRampMode::Linear,
            HueRamp::Flat => HueRampMode::Flat,
        }
    }
}

/// Where a step of the BC7 pages runs: the encode (`udd-cli pack --bc-encode-device`) or the RDO
/// (`--bc7-rdo-device`).
#[derive(Deserialize, Serialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum ComputeDevice {
    /// The GPU when a wgpu adapter is there, else the CPU.
    #[default]
    Auto,
    Cpu,
    /// The GPU, failing the job without one.
    Gpu,
}

impl ComputeDevice {
    pub const ALL: [Self; 3] = [Self::Auto, Self::Cpu, Self::Gpu];

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Cpu => "CPU",
            Self::Gpu => "GPU",
        }
    }
}

impl From<ComputeDevice> for BcEncodeDevice {
    fn from(device: ComputeDevice) -> Self {
        match device {
            ComputeDevice::Auto => BcEncodeDevice::Auto,
            ComputeDevice::Cpu => BcEncodeDevice::Cpu,
            ComputeDevice::Gpu => BcEncodeDevice::Gpu,
        }
    }
}

impl From<ComputeDevice> for Bc7RdoDevice {
    fn from(device: ComputeDevice) -> Self {
        match device {
            ComputeDevice::Auto => Bc7RdoDevice::Auto,
            ComputeDevice::Cpu => Bc7RdoDevice::Cpu,
            ComputeDevice::Gpu => Bc7RdoDevice::Gpu,
        }
    }
}

/// The Zstd level of `--zstd` without a level, and of the packers' default Zstd (`CompressionFlag::ZstdNoDict`).
pub const DEFAULT_ZSTD_LEVEL: i32 = 7;

/// The GUI writes this file itself (on every change and on exit), so it is read leniently: keys missing from an
/// older file take their `Default` value and unknown keys are dropped, each with a warning
/// (see `logic::settings::load_settings_from_path`).
#[derive(Deserialize, Serialize, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct AppSettings {
    pub cc_dir: Option<PathBuf>,
    /// The Classic client executable the world tab's dif check reads instead of the folder's `client.exe`; cleared
    /// when the Classic folder changes.
    pub classic_client_exe: Option<PathBuf>,
    pub ec_dir: Option<PathBuf>,
    /// The Kingdom Reborn client folder the Enhanced jobs take the Kingdom Reborn data from; unset, the delta shipped
    /// with the tools.
    pub kr_dir: Option<PathBuf>,
    pub dynamapper_routing_dir: Option<PathBuf>,
    pub upscale_profile_path: Option<PathBuf>,
    pub input_uddp_dir: PathBuf,
    pub output_uddp_dir: PathBuf,
    pub link_uddp_dirs: bool,
    pub hide_verbose_packaging_logs: bool,
    pub opt_tex_art_cc: TextureOptimization,
    pub opt_tex_land_cc: TextureOptimization,
    pub opt_tex_art_ec: TextureOptimization,
    pub opt_tex_land_ec: TextureOptimization,
    pub opt_mobile_anim_cc: TextureOptimization,
    pub opt_mobile_anim_ec: TextureOptimization,
    pub opt_tex_aux_ec: TextureOptimization,
    pub zstd_tex_art_cc: i32,
    pub zstd_tex_land_cc: i32,
    pub zstd_tex_art_ec: i32,
    pub zstd_tex_land_ec: i32,
    pub zstd_tilemeta: i32,
    pub zstd_mobile_anim_cc: i32,
    pub zstd_mobile_anim_ec: i32,
    /// How each mobile animation package codes its pages' compression pass.
    pub page_coding_mobile_anim_cc: MobilePageCoding,
    pub page_coding_mobile_anim_ec: MobilePageCoding,
    /// How much each mobile animation package conditions its BC7 pages.
    pub bc7_lossy_mobile_anim_cc: MobileBc7Lossy,
    pub bc7_lossy_mobile_anim_ec: MobileBc7Lossy,
    /// How hard each mobile animation package's GPU encode searches its BC7 blocks.
    pub bc7_quality_mobile_anim_cc: MobileBc7Quality,
    pub bc7_quality_mobile_anim_ec: MobileBc7Quality,
    pub zstd_tex_aux_ec: i32,
    pub bc7_rdo_lambda: f32,
    pub bc7_rdo_lookback_blocks: usize,
    pub bc7_rdo_enabled: bool,
    /// Where the BC7 atlas pages are encoded (`udd-cli pack --bc-encode-device`).
    pub bc_encode_device: ComputeDevice,
    /// Where their BC7 RDO runs (`udd-cli pack --bc7-rdo-device`).
    pub bc7_rdo_device: ComputeDevice,
    pub upscale_tex_art_cc: UpscaleFilter,
    pub upscale_tex_land_cc_64: udd_conv::upscale::UpscaleConfig,
    pub upscale_tex_land_cc_128: udd_conv::upscale::UpscaleConfig,
    pub upscale_tex_art_ec: UpscaleFilter,
    pub upscale_tex_land_ec_64: udd_conv::upscale::UpscaleConfig,
    pub upscale_tex_land_ec_128: udd_conv::upscale::UpscaleConfig,
    pub upscale_tex_land_ec_256: udd_conv::upscale::UpscaleConfig,
    pub upscale_tex_land_ec_512: udd_conv::upscale::UpscaleConfig,
    pub upscale_mobile_anim_cc: UpscaleFilter,
    pub upscale_mobile_anim_ec: UpscaleFilter,
    pub upscale_tex_aux_ec: UpscaleFilter,
    pub radar_format: RadarFormat,
    pub radar_zstd: i32,
    pub map_preferences: [SourceFormatPreference; 6],
    pub include_verdata: bool,
    pub include_map_difs: bool,
    pub include_static_difs: bool,
    /// The edition of the Classic facet files the map, statics and radar conversions read.
    pub map_edition: MapEdition,
    pub ec_mobile_anim_allow_missing_kdl: bool,
    /// The Classic single gumps as BC1 (`pack-gumps --bc1`), else lossless RGBA8888.
    pub gumps_cc_bc1: bool,
    /// The Zstd level of the Classic single gumps and atlas pages (`pack-gumps --zstd=LEVEL`); `None` keeps the
    /// package's levels.
    pub zstd_gumps_cc: Option<i32>,
    pub upscale_gumps_cc_paperdoll: UpscaleFilter,
    pub upscale_gumps_cc_single: UpscaleFilter,
    /// The Classic gump files read first (`pack-gumps --uop` for UOP); the other format is the fallback.
    pub gumps_cc_source: SourceFormatPreference,
    /// The client folder the Classic gumps come from: the Classic one unless the Enhanced copy is chosen.
    pub gumps_cc_client: ClassicGumpsClient,
    /// The Enhanced single gumps lossy (`pack-ec-gumps --bc7`): BC7, the ones in the Classic colour space BC1.
    pub gumps_ec_bc7: bool,
    /// The Zstd level of the Enhanced single gumps and atlas pages (`pack-ec-gumps --zstd=LEVEL`); `None` keeps the
    /// package's levels.
    pub zstd_gumps_ec: Option<i32>,
    pub upscale_gumps_ec_paperdoll: UpscaleFilter,
    pub upscale_gumps_ec_single: UpscaleFilter,
    /// The highest gump id read from Interface.uop (`pack-ec-gumps --max-id`).
    pub gumps_ec_max_id: u32,
    /// An extracted gumpart folder the Enhanced gumps are read from instead of the Enhanced client folder.
    pub gumps_ec_gumpart_dir: Option<PathBuf>,
    pub gumps_ec_sharing: GumpsEcSharing,
    /// How hues.mul colours fill a palette row (`pack-hues --hue-ramp`); an Enhanced Hues.uop is copied as it is.
    pub hues_ramp: HueRamp,
    /// The hues package stored raw (`pack-hues --no-compression`).
    pub hues_no_compression: bool,
    /// The Zstd level of the hues package (`pack-hues --zstd=LEVEL`); `None` keeps the packer's level.
    pub zstd_hues: Option<i32>,
    /// The world lights package stored raw (`pack-lights --no-compression`).
    pub lights_no_compression: bool,
    /// The Zstd level of the world lights package (`pack-lights --zstd=LEVEL`); `None` keeps the packer's level.
    pub zstd_lights: Option<i32>,
    /// The multis package stored raw (`pack-multis --no-compression`).
    pub multis_no_compression: bool,
    /// The Zstd level of the multis package (`pack-multis --zstd=LEVEL`); `None` keeps the packer's level.
    pub zstd_multis: Option<i32>,
    /// The uncompressed Enhanced effect textures whose sides are multiples of 4 as BC7 (`pack-ec-effects --bc7`), else
    /// RGBA8.
    pub effects_ec_bc7: bool,
    /// The Zstd level of the Enhanced effects' manifests and textures (`pack-ec-effects --zstd=LEVEL`); `None` keeps
    /// the packer's level.
    pub zstd_effects_ec: Option<i32>,
    /// Fail on error findings instead of writing flagged records (`pack-ec-effects --strict`).
    pub effects_ec_strict: bool,
    /// The file the Enhanced effects packer writes its findings to (`pack-ec-effects --report`).
    pub effects_ec_report: Option<PathBuf>,
    /// The Zstd level of the Enhanced paperdoll frames and manifests (`pack-ec-paperdoll --zstd=LEVEL`); `None` keeps
    /// the packer's level.
    pub zstd_paperdoll_ec: Option<i32>,
    /// The file the Enhanced paperdoll packer writes its dress-layer findings to (`pack-ec-paperdoll --report`).
    pub paperdoll_ec_report: Option<PathBuf>,
    /// The Enhanced Land job's Kingdom Reborn source report (`pack-ec-textures --kr-land-report`).
    pub tex_land_kr_report: Option<PathBuf>,
    /// Validate each package a packing job writes, as `tool validate` does, once the job succeeds.
    pub validate_after_packing: bool,
    /// The stride measurement after packing each mobile animation package.
    pub measure_strides_mobile_anim_cc: StrideMeasurement,
    pub measure_strides_mobile_anim_ec: StrideMeasurement,
    /// Even the light painted into the Enhanced creatures (off: `pack-ec-mobile-anims --no-creature-light`).
    pub creature_light_mobile_anim_ec: bool,
    /// The 2x frames made ahead of time of each mobile animation package.
    pub prescale_mobile_anim_cc: MobilePrescale,
    pub prescale_mobile_anim_ec: MobilePrescale,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            cc_dir: None,
            classic_client_exe: None,
            ec_dir: None,
            kr_dir: None,
            dynamapper_routing_dir: None,
            upscale_profile_path: None,
            input_uddp_dir: PathBuf::from("packages"),
            output_uddp_dir: PathBuf::from("packages"),
            link_uddp_dirs: true,
            hide_verbose_packaging_logs: true,
            opt_tex_art_cc: TextureOptimization::Bc7Zstd,
            opt_tex_land_cc: TextureOptimization::None,
            opt_tex_art_ec: TextureOptimization::Bc7Zstd,
            opt_tex_land_ec: TextureOptimization::Bc7Zstd,
            opt_mobile_anim_cc: default_mobile_anim_optimization(),
            opt_mobile_anim_ec: default_mobile_anim_optimization(),
            opt_tex_aux_ec: TextureOptimization::Bc7Zstd,
            zstd_tex_art_cc: BC7_PAGE_ZSTD_LEVEL,
            zstd_tex_land_cc: LOSSLESS_PAGE_ZSTD_LEVEL,
            zstd_tex_art_ec: BC7_PAGE_ZSTD_LEVEL,
            zstd_tex_land_ec: BC7_PAGE_ZSTD_LEVEL,
            zstd_tilemeta: default_zstd_level(),
            zstd_mobile_anim_cc: MOBILE_ANIM_PAGE_ZSTD_LEVEL,
            zstd_mobile_anim_ec: MOBILE_ANIM_PAGE_ZSTD_LEVEL,
            page_coding_mobile_anim_cc: MobilePageCoding::default(),
            page_coding_mobile_anim_ec: MobilePageCoding::default(),
            bc7_lossy_mobile_anim_cc: MobileBc7Lossy::default(),
            bc7_lossy_mobile_anim_ec: MobileBc7Lossy::default(),
            bc7_quality_mobile_anim_cc: MobileBc7Quality::default(),
            bc7_quality_mobile_anim_ec: MobileBc7Quality::default(),
            zstd_tex_aux_ec: BC7_PAGE_ZSTD_LEVEL,
            bc7_rdo_lambda: default_bc7_rdo_lambda(),
            bc7_rdo_lookback_blocks: default_bc7_rdo_lookback_blocks(),
            bc7_rdo_enabled: default_bc7_rdo_enabled(),
            bc_encode_device: ComputeDevice::Auto,
            bc7_rdo_device: ComputeDevice::Auto,
            upscale_tex_art_cc: UpscaleFilter::None,
            upscale_tex_land_cc_64: udd_conv::upscale::UpscaleConfig::default(),
            upscale_tex_land_cc_128: udd_conv::upscale::UpscaleConfig::default(),
            upscale_tex_art_ec: UpscaleFilter::None,
            upscale_tex_land_ec_64: udd_conv::upscale::UpscaleConfig { target_size: 256, filter: UpscaleFilter::FsrEasu2x },
            upscale_tex_land_ec_128: udd_conv::upscale::UpscaleConfig { target_size: 256, filter: UpscaleFilter::FsrEasu2x },
            upscale_tex_land_ec_256: udd_conv::upscale::UpscaleConfig { target_size: 256, filter: UpscaleFilter::FsrEasu2x },
            upscale_tex_land_ec_512: udd_conv::upscale::UpscaleConfig { target_size: 512, filter: UpscaleFilter::None },
            upscale_mobile_anim_cc: UpscaleFilter::None,
            upscale_mobile_anim_ec: UpscaleFilter::None,
            upscale_tex_aux_ec: UpscaleFilter::None,
            radar_format: RadarFormat::Bc7,
            radar_zstd: 3,
            map_preferences: [SourceFormatPreference::Mul; 6],
            include_verdata: false,
            include_map_difs: false,
            include_static_difs: false,
            map_edition: MapEdition::Standard,
            ec_mobile_anim_allow_missing_kdl: false,
            gumps_cc_bc1: false,
            zstd_gumps_cc: None,
            upscale_gumps_cc_paperdoll: UpscaleFilter::None,
            upscale_gumps_cc_single: UpscaleFilter::None,
            gumps_cc_source: SourceFormatPreference::Mul,
            gumps_cc_client: ClassicGumpsClient::Classic,
            gumps_ec_bc7: true,
            zstd_gumps_ec: None,
            upscale_gumps_ec_paperdoll: UpscaleFilter::None,
            upscale_gumps_ec_single: UpscaleFilter::None,
            gumps_ec_max_id: EC_GUMP_DEFAULT_MAX_ID,
            gumps_ec_gumpart_dir: None,
            gumps_ec_sharing: GumpsEcSharing::ShareWithGumpsCc,
            hues_ramp: HueRamp::Linear,
            hues_no_compression: false,
            zstd_hues: None,
            lights_no_compression: false,
            zstd_lights: None,
            multis_no_compression: false,
            zstd_multis: None,
            effects_ec_bc7: true,
            zstd_effects_ec: None,
            effects_ec_strict: false,
            effects_ec_report: None,
            zstd_paperdoll_ec: None,
            paperdoll_ec_report: None,
            tex_land_kr_report: None,
            validate_after_packing: false,
            measure_strides_mobile_anim_cc: StrideMeasurement::Off,
            measure_strides_mobile_anim_ec: StrideMeasurement::Off,
            creature_light_mobile_anim_ec: true,
            prescale_mobile_anim_cc: MobilePrescale::default(),
            prescale_mobile_anim_ec: MobilePrescale::default(),
        }
    }
}

fn default_bc7_rdo_lambda() -> f32 {
    udd_conv::bc7::DEFAULT_BC7_RDO_LAMBDA
}

fn default_bc7_rdo_lookback_blocks() -> usize {
    udd_conv::bc7::DEFAULT_BC7_RDO_LOOKBACK_BLOCKS
}

fn default_bc7_rdo_enabled() -> bool {
    false
}

fn default_zstd_level() -> i32 {
    DEFAULT_ZSTD_LEVEL
}

fn default_mobile_anim_optimization() -> TextureOptimization {
    TextureOptimization::Bc7Zstd
}


#[derive(Clone)]
pub struct LogMessage {
    pub text: String,
    pub level: LogLevel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum QuickConvertMode {
    ClassicTextures,
    EnhancedTextures,
    Metadata,
    Everything,
}

impl QuickConvertMode {
    pub(crate) fn is_available(self, classic_ready: bool, enhanced_ready: bool) -> bool {
        match self {
            Self::ClassicTextures => classic_ready,
            Self::EnhancedTextures => enhanced_ready,
            Self::Metadata => classic_ready || enhanced_ready,
            Self::Everything => classic_ready && enhanced_ready,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AssetPackTask {
    QuickConvert,
    TexArtCc,
    TexLandCc,
    TexArtEc,
    TexLandEc,
    TexAuxEc,
    MobileAnimCc,
    MobileAnimEc,
    TileMeta,
    GumpsCc,
    GumpsEc,
    Hues,
    WorldLights,
    Multis,
    EffectsEc,
    PaperdollEc,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssetPackProgressState {
    Idle,
    Running,
    Succeeded,
    Cancelled,
    Failed,
}

#[derive(Debug, Clone)]
pub struct AssetPackProgress {
    pub state: AssetPackProgressState,
    pub fraction: f32,
    pub text: String,
}

impl AssetPackProgress {
    pub fn idle() -> Self {
        Self {
            state: AssetPackProgressState::Idle,
            fraction: 0.0,
            text: "Ready".to_string(),
        }
    }
}

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum LogLevel {
    Task,
    Info,
    Success,
    Warning,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum UpscalePreviewTarget {
    TexArtCc,
    TexLandCc64,
    TexLandCc128,
    TexArtEc,
    TexLandEc64,
    TexLandEc128,
    TexLandEc256,
    TexLandEc512,
}

pub struct UpscalePreviewState {
    pub target: UpscalePreviewTarget,
    pub id: u32,
    pub filter: UpscaleFilter,
    pub texture: Option<egui::TextureHandle>,
    pub upscaled_texture: Option<egui::TextureHandle>,
    pub upscaled_size: [u32; 2],
    pub original_size: [u32; 2],
    pub id_buffer: String,
    pub is_dirty: bool,
    pub zoom: f32,
}

#[derive(PartialEq, Clone, Copy)]
pub enum Tab {
    QuickConvert,
    Sources,
    Assets,
    World,
    Tools,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_settings_default_disables_optional_classic_patches() {
        let settings = AppSettings::default();

        assert!(!settings.include_verdata);
        assert!(!settings.include_map_difs);
        assert!(!settings.include_static_difs);
        assert_eq!(settings.map_edition, MapEdition::Standard);
        assert!(!settings.ec_mobile_anim_allow_missing_kdl);
        assert_eq!(settings.dynamapper_routing_dir, None);
        assert_eq!(settings.upscale_profile_path, None);
        assert_eq!(settings.classic_client_exe, None);
        assert!(!settings.bc7_rdo_enabled);
        assert_eq!(settings.bc_encode_device, ComputeDevice::Auto);
        assert_eq!(settings.bc7_rdo_device, ComputeDevice::Auto);
        assert_eq!(
            settings.bc7_rdo_lookback_blocks,
            udd_conv::bc7::DEFAULT_BC7_RDO_LOOKBACK_BLOCKS
        );
        assert_eq!(settings.opt_mobile_anim_cc, TextureOptimization::Bc7Zstd);
        assert_eq!(settings.opt_mobile_anim_ec, TextureOptimization::Bc7Zstd);
        assert_eq!(settings.zstd_mobile_anim_cc, MOBILE_ANIM_PAGE_ZSTD_LEVEL);
        assert_eq!(settings.zstd_mobile_anim_ec, MOBILE_ANIM_PAGE_ZSTD_LEVEL);
        assert_eq!(settings.page_coding_mobile_anim_cc, MobilePageCoding::FieldsZstd);
        assert_eq!(settings.page_coding_mobile_anim_ec, MobilePageCoding::FieldsZstd);
        assert_eq!(settings.bc7_lossy_mobile_anim_cc, MobileBc7Lossy::Lossless);
        assert_eq!(settings.bc7_lossy_mobile_anim_ec, MobileBc7Lossy::Lossless);
        assert_eq!(settings.bc7_quality_mobile_anim_cc, MobileBc7Quality::Fast);
        assert_eq!(settings.bc7_quality_mobile_anim_ec, MobileBc7Quality::Fast);
        assert_eq!(MobileBc7Quality::default().quality(), MOBILE_ANIM_BC7_QUALITY);
    }

    #[test]
    fn app_settings_default_packs_classic_land_lossless_and_enhanced_land_as_bc7_zstd() {
        let settings = AppSettings::default();

        assert_eq!(settings.opt_tex_land_cc, TextureOptimization::None);
        assert_eq!(settings.opt_tex_land_ec, TextureOptimization::Bc7Zstd);
        assert_eq!(settings.zstd_tex_land_cc, LOSSLESS_PAGE_ZSTD_LEVEL);
        assert_eq!(settings.zstd_tex_land_ec, BC7_PAGE_ZSTD_LEVEL);
    }

    #[test]
    fn app_settings_default_packs_art_and_aux_as_bc7_zstd() {
        let settings = AppSettings::default();

        assert_eq!(settings.opt_tex_art_cc, TextureOptimization::Bc7Zstd);
        assert_eq!(settings.opt_tex_art_ec, TextureOptimization::Bc7Zstd);
        assert_eq!(settings.opt_tex_aux_ec, TextureOptimization::Bc7Zstd);
        assert_eq!(settings.zstd_tex_art_cc, BC7_PAGE_ZSTD_LEVEL);
        assert_eq!(settings.zstd_tex_art_ec, BC7_PAGE_ZSTD_LEVEL);
        assert_eq!(settings.zstd_tex_aux_ec, BC7_PAGE_ZSTD_LEVEL);
    }

    #[test]
    fn app_settings_default_packs_classic_gumps_lossless_and_enhanced_ones_lossy_sharing_the_classic_twins() {
        let settings = AppSettings::default();

        assert!(!settings.gumps_cc_bc1);
        assert!(settings.gumps_ec_bc7);
        assert_eq!(settings.zstd_gumps_cc, None);
        assert_eq!(settings.zstd_gumps_ec, None);
        assert_eq!(settings.gumps_cc_source, SourceFormatPreference::Mul);
        assert_eq!(settings.gumps_ec_max_id, EC_GUMP_DEFAULT_MAX_ID);
        assert_eq!(settings.gumps_ec_gumpart_dir, None);
        assert_eq!(settings.gumps_ec_sharing, GumpsEcSharing::ShareWithGumpsCc);
    }

    /// The hues, world lights and Enhanced effects jobs default to the CLI without flags, and no job validates what
    /// it writes until asked.
    #[test]
    fn app_settings_default_packs_hues_lights_and_effects_as_the_cli_does() {
        let settings = AppSettings::default();

        assert_eq!(settings.hues_ramp, HueRamp::Linear);
        assert!(!settings.hues_no_compression);
        assert_eq!(settings.zstd_hues, None);
        assert!(!settings.lights_no_compression);
        assert_eq!(settings.zstd_lights, None);
        assert!(!settings.multis_no_compression);
        assert_eq!(settings.zstd_multis, None);
        assert!(settings.effects_ec_bc7);
        assert_eq!(settings.zstd_effects_ec, None);
        assert!(!settings.effects_ec_strict);
        assert_eq!(settings.effects_ec_report, None);
        assert_eq!(settings.zstd_paperdoll_ec, None);
        assert_eq!(settings.paperdoll_ec_report, None);
        assert!(!settings.validate_after_packing);
    }

    #[test]
    fn compute_devices_map_to_the_packer_devices() {
        for (device, encode, rdo) in [
            (ComputeDevice::Auto, BcEncodeDevice::Auto, Bc7RdoDevice::Auto),
            (ComputeDevice::Cpu, BcEncodeDevice::Cpu, Bc7RdoDevice::Cpu),
            (ComputeDevice::Gpu, BcEncodeDevice::Gpu, Bc7RdoDevice::Gpu),
        ] {
            assert_eq!(BcEncodeDevice::from(device), encode);
            assert_eq!(Bc7RdoDevice::from(device), rdo);
        }
    }

    #[test]
    fn hue_ramps_map_to_the_packer_modes() {
        assert_eq!(HueRampMode::from(HueRamp::Linear), HueRampMode::Linear);
        assert_eq!(HueRampMode::from(HueRamp::Flat), HueRampMode::Flat);
    }

    #[test]
    fn app_settings_roundtrips_hues_lights_effects_and_validate_fields() {
        const ZSTD_LEVEL: i32 = 15;
        let mut settings = AppSettings::default();
        settings.hues_ramp = HueRamp::Flat;
        settings.hues_no_compression = true;
        settings.zstd_hues = Some(ZSTD_LEVEL);
        settings.lights_no_compression = true;
        settings.zstd_lights = Some(ZSTD_LEVEL);
        settings.multis_no_compression = true;
        settings.zstd_multis = Some(ZSTD_LEVEL);
        settings.effects_ec_bc7 = false;
        settings.zstd_effects_ec = Some(ZSTD_LEVEL);
        settings.effects_ec_strict = true;
        settings.effects_ec_report = Some(PathBuf::from("reports/effects_ec.txt"));
        settings.zstd_paperdoll_ec = Some(ZSTD_LEVEL);
        settings.paperdoll_ec_report = Some(PathBuf::from("reports/paperdoll_ec.txt"));
        settings.validate_after_packing = true;
        settings.creature_light_mobile_anim_ec = false;

        let serialized = toml::to_string(&settings).expect("serialize settings");
        let restored: AppSettings = toml::from_str(&serialized).expect("deserialize settings");

        assert!(restored == settings);
    }

    #[test]
    fn app_settings_roundtrips_gump_fields() {
        const ZSTD_LEVEL: i32 = 12;
        const MAX_ID: u32 = 70_000;
        let mut settings = AppSettings::default();
        settings.gumps_cc_bc1 = true;
        settings.gumps_ec_bc7 = false;
        settings.zstd_gumps_cc = Some(ZSTD_LEVEL);
        settings.zstd_gumps_ec = Some(ZSTD_LEVEL);
        settings.upscale_gumps_cc_single = UpscaleFilter::Nearest2x;
        settings.upscale_gumps_ec_paperdoll = UpscaleFilter::Xbrz2x;
        settings.gumps_cc_source = SourceFormatPreference::Uop;
        settings.gumps_ec_max_id = MAX_ID;
        settings.gumps_ec_gumpart_dir = Some(PathBuf::from("extracted/gumpart"));
        settings.gumps_ec_sharing = GumpsEcSharing::Standalone;

        let serialized = toml::to_string(&settings).expect("serialize settings");
        let restored: AppSettings = toml::from_str(&serialized).expect("deserialize settings");

        assert!(restored == settings);
    }

    #[test]
    fn app_settings_roundtrips_enabled_patch_fields() {
        let mut settings = AppSettings::default();
        settings.include_verdata = true;
        settings.include_map_difs = true;
        settings.include_static_difs = true;
        settings.map_edition = MapEdition::Variant;
        settings.ec_mobile_anim_allow_missing_kdl = true;
        settings.dynamapper_routing_dir = Some(PathBuf::from("dynamapper/assets/cc_ec_convtables"));
        settings.upscale_profile_path = Some(PathBuf::from("profiles/mobile-upscale.toml"));
        settings.classic_client_exe = Some(PathBuf::from("/uo/classic/client_tc.exe"));
        settings.bc7_rdo_lookback_blocks = 128;
        settings.bc_encode_device = ComputeDevice::Gpu;
        settings.bc7_rdo_device = ComputeDevice::Cpu;

        let serialized = toml::to_string(&settings).expect("serialize settings");
        let restored: AppSettings = toml::from_str(&serialized).expect("deserialize settings");

        assert!(restored.include_verdata);
        assert!(restored.include_map_difs);
        assert!(restored.include_static_difs);
        assert_eq!(restored.map_edition, MapEdition::Variant);
        assert!(restored.ec_mobile_anim_allow_missing_kdl);
        assert_eq!(
            restored.dynamapper_routing_dir,
            Some(PathBuf::from("dynamapper/assets/cc_ec_convtables"))
        );
        assert_eq!(
            restored.upscale_profile_path,
            Some(PathBuf::from("profiles/mobile-upscale.toml"))
        );
        assert_eq!(restored.classic_client_exe, Some(PathBuf::from("/uo/classic/client_tc.exe")));
        assert_eq!(restored.bc7_rdo_lookback_blocks, 128);
        assert_eq!(restored.bc_encode_device, ComputeDevice::Gpu);
        assert_eq!(restored.bc7_rdo_device, ComputeDevice::Cpu);
    }
}
