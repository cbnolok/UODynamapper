//! The KR client's grunge on static items: the Client Grunge shader setting (art/client_grunge.wesl).
//!
//! The KR sprite shader multiplies a static's colour, after the hue, by its grunge texture `01000045_noise` when the
//! tileart block it draws binds that texture as shader map 1 (research P3.6 in
//! `docs/client_research/ghidra-kr-atmosphere/results/uokr_atmosphere.md`). Which items are grunged comes
//! from tilemeta by item id, whatever art the renderer draws ([`udd_assets::tilemeta::item_refs_have_client_grunge`]),
//! and the grunge is mapped from the item's map position, so CC and EC art at the same place get the same grunge.
//!
//! The texture is KR's: the optional grunge entry of the Kingdom Reborn land in
//! `tex_land_ec.uddp`. Without it the Enhanced Client's image of the
//! same id in `tex_aux_ec.uddp` stands in (a different picture, mean 0.898 against KR's 0.840); without either, one
//! warning, and a white texture that leaves the colour as it is.
//!
//! Farther out than the client's view the grunge fades to the bound texture's mean ([`ClientGrungeMean`]), made here
//! once when the texture is built. Each grunged static is marked architecture or not by its tile data flags
//! ([`client_grunge_fades`]), so the shader can keep the plants' full grunge (CLIENT_GRUNGE_PLANTS_KEEP_FULL in
//! art/client_grunge.wesl, off: every grunged static fades).

use crate::console_logger::{self, LogAbout, LogSev};
use crate::content::{TexAuxEcPackageRes, TexLandKrPackageRes};
use bevy::asset::RenderAssetUsages;
use bevy::ecs::system::SystemParam;
use bevy::image::{ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor};
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use udd_assets::tilemeta::CLIENT_GRUNGE_TEXTURE_ID;
use uocf::enhanced::tileart::TaeFlag;

/// `SpriteInstance::is_wet_flags` bit: the KR client grunges this static. Kept in sync with art/client_grunge.wesl.
pub(crate) const STATIC_FLAG_CLIENT_GRUNGE: u32 = 1 << 10;
/// `SpriteInstance` and `GroundTileInstance::is_wet_flags` bit, beside `STATIC_FLAG_CLIENT_GRUNGE`: the grunged static
/// is architecture ([`client_grunge_fades`]), whose grunge fades out past the client's view even when the shader keeps
/// the plants' full grunge (CLIENT_GRUNGE_PLANTS_KEEP_FULL, off). Kept in sync with art/client_grunge.wesl.
pub(crate) const STATIC_FLAG_CLIENT_GRUNGE_FADES: u32 = 1 << 27;
/// The tile data flags of the architecture, whose grunge fades out past the client's view whatever the plants': roofs,
/// walls, floors and the other surfaces, bridges, and doors and gates (the grunged items with Door and none of the
/// others are 124 gates and doors). Over the 34,897 items the KR client grunges, 12,039 carry one of them and none of
/// the 2,422 Foliage items; the only plants among them are nine ground plants with Surface, the flowers 0x0D29, the
/// morning glories 0x0D34, the grasses 0x0CB9, 0x0CBA, 0x0CBC, 0x0CBD, 0x0D32 and 0x0D33 and the cactus 0x0D2A (the
/// tile data of tilemeta.uddp, 2026-12-12).
const CLIENT_GRUNGE_FADING_FLAGS: u64 = TaeFlag::Roof.bits() | TaeFlag::Wall.bits() | TaeFlag::Surface.bits()
    | TaeFlag::Bridge.bits() | TaeFlag::Door.bits();

/// The texture with no grunge: one white texel, so the multiply leaves the colour as it is.
const NO_GRUNGE_SIDE: u32 = 1;
const NO_GRUNGE_TEXEL: [u8; 4] = [u8::MAX; 4];
/// The mean of the texture with no grunge.
const NO_GRUNGE_MEAN: f32 = 1.0;
/// An Rgba8Unorm texel's bytes, of which the first three are the colour the shader multiplies by.
const RGBA_BYTES: usize = 4;
const RGB_CHANNELS: usize = 3;

/// Where the grunge texture came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ClientGrungeSource {
    /// KR's own image, the Kingdom Reborn land in `tex_land_ec.uddp`.
    KrLand,
    /// The Enhanced Client's image of the same id, `tex_aux_ec.uddp`.
    EcAux,
    /// Neither package carries it.
    None,
}

/// The mean of the bound grunge texture, which the grunge fades to as the view zooms out (art/client_grunge.wesl), so a
/// grunged static keeps its mean brightness. It is the mean of the texture's colour as the shader samples it: the
/// 8-bit values as they are (Rgba8Unorm, which the shader multiplies the colour's sRGB encoding by, so no decode), over
/// the red, green and blue texels alike, one value for the three, the textures being close to grey. KR's texture
/// gives 0.840, the Enhanced Client's 0.898, the white texture 1. The shaders read it as
/// `LandEffectsUniform::client_grunge_mean`, which the art materials take from it (`update_art_material_uniforms`).
#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub struct ClientGrungeMean(pub f32);

impl Default for ClientGrungeMean {
    /// The white texture's, until a texture is built.
    fn default() -> Self {
        Self(NO_GRUNGE_MEAN)
    }
}

impl ClientGrungeMean {
    /// The mean of `image`, a grunge texture as [`client_grunge_image`] builds it, its texels still on the CPU.
    pub(crate) fn of(image: &Image) -> Self {
        let Some(texels) = image.data.as_deref().filter(|texels| !texels.is_empty()) else {
            return Self(NO_GRUNGE_MEAN);
        };
        let sum: u64 = texels.chunks_exact(RGBA_BYTES)
            .flat_map(|texel| &texel[..RGB_CHANNELS])
            .map(|&value| u64::from(value))
            .sum();
        let channels = (texels.len() / RGBA_BYTES * RGB_CHANNELS) as f64;
        Self((sum as f64 / (channels * f64::from(u8::MAX))) as f32)
    }
}

/// Whether the grunge of a static with these tile data `flags` fades out past the client's view
/// (art/client_grunge.wesl) even when the shader keeps the plants' full grunge: the architecture's
/// ([`CLIENT_GRUNGE_FADING_FLAGS`]), whose blotches swamp the straw and grain of a roof or a wall as they shrink.
/// With CLIENT_GRUNGE_PLANTS_KEEP_FULL on, the plants (trees with their trunks, leaves, palms, ferns, grasses,
/// flowers) and the other grunged statics, such as crates and barrels, keep the client's grunge at every zoom, as the
/// KR client draws them; it is off, every grunged static fading (the user's choice, 2026-12-12).
pub(crate) fn client_grunge_fades(flags: u64) -> bool {
    flags & CLIENT_GRUNGE_FADING_FLAGS != 0
}

/// The packages the grunge texture can come from, in order.
#[derive(SystemParam)]
pub struct ClientGrungePackages<'w> {
    kr_land: Option<Res<'w, TexLandKrPackageRes>>,
    tex_aux: Option<Res<'w, TexAuxEcPackageRes>>,
}

impl ClientGrungePackages<'_> {
    /// [`client_grunge_image`] of these packages.
    pub(crate) fn image(&self) -> (Image, ClientGrungeSource) {
        client_grunge_image(self.kr_land.as_deref(), self.tex_aux.as_deref())
    }
}

/// The grunge texture from the first package that carries it, and which one that was.
pub(crate) fn client_grunge_image(
    kr_land: Option<&TexLandKrPackageRes>,
    tex_aux: Option<&TexAuxEcPackageRes>,
) -> (Image, ClientGrungeSource) {
    if let Some(grunge) = kr_land.and_then(|package| {
        package.0.grunge_rgba()
            .inspect_err(|error| log::warn!("Cannot read the KR grunge texture from the Kingdom Reborn land: {error:#}"))
            .ok()
            .flatten()
    }) {
        return (client_grunge_texture(grunge.width, grunge.height, grunge.rgba), ClientGrungeSource::KrLand);
    }
    if let Some((width, height, rgba)) = tex_aux.and_then(|package| ec_aux_grunge(package)) {
        return (client_grunge_texture(width, height, rgba), ClientGrungeSource::EcAux);
    }
    log::warn!(
        "No package carries the KR client grunge texture ({CLIENT_GRUNGE_TEXTURE_ID:08}): neither the Kingdom Reborn \
         land of tex_land_ec.uddp nor tex_aux_ec.uddp. Client Grunge draws nothing; repack tex_land_ec.uddp to get it."
    );
    (client_grunge_texture(NO_GRUNGE_SIDE, NO_GRUNGE_SIDE, NO_GRUNGE_TEXEL.to_vec()), ClientGrungeSource::None)
}

/// The Enhanced Client's image of the grunge id, when `tex_aux_ec.uddp` holds its pixels.
fn ec_aux_grunge(package: &TexAuxEcPackageRes) -> Option<(u32, u32, Vec<u8>)> {
    let slot = package.0.slot_for_texture_id(CLIENT_GRUNGE_TEXTURE_ID).filter(|slot| !slot.is_missing_source())?;
    let rgba = package.0.load_rgba(CLIENT_GRUNGE_TEXTURE_ID)
        .inspect_err(|error| log::warn!("Cannot read texture {CLIENT_GRUNGE_TEXTURE_ID:08} from tex_aux_ec.uddp: {error:#}"))
        .ok()
        .flatten()?;
    console_logger::one(
        LogSev::Info,
        LogAbout::RenderWorldArt,
        &format!("Client Grunge: no Kingdom Reborn land grunge texture; using the Enhanced Client's \
            {CLIENT_GRUNGE_TEXTURE_ID:08} from tex_aux_ec.uddp, a different image."),
    );
    Some((u32::from(slot.width), u32::from(slot.height), rgba))
}

/// The grunge as the client samples it: its 8-bit values as they are (no sRGB decode: the client multiplies the 8-bit
/// colour), wrapping, bilinear, one level.
fn client_grunge_texture(width: u32, height: u32, rgba: Vec<u8>) -> Image {
    let mut image = Image::new(
        Extent3d { width, height, depth_or_array_layers: 1 },
        TextureDimension::D2,
        rgba,
        TextureFormat::Rgba8Unorm,
        RenderAssetUsages::RENDER_WORLD,
    );
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::Repeat,
        address_mode_v: ImageAddressMode::Repeat,
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        ..default()
    });
    image
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_a_package_the_grunge_is_one_white_texel() {
        let (image, source) = client_grunge_image(None, None);
        assert_eq!(source, ClientGrungeSource::None);
        assert_eq!(image.width(), NO_GRUNGE_SIDE);
        assert_eq!(image.data.as_deref(), Some(NO_GRUNGE_TEXEL.as_slice()));
        assert_eq!(image.texture_descriptor.format, TextureFormat::Rgba8Unorm);
        assert_eq!(ClientGrungeMean::of(&image), ClientGrungeMean(NO_GRUNGE_MEAN));
    }

    /// The grunge fades on the architecture alone: the flags of grunged items in tilemeta.uddp's tile data, named by
    /// those that matter here (the article and ArtUsed flags left out).
    #[test]
    fn the_grunge_fades_on_the_architecture_alone() {
        const ARCHITECTURE: [(&str, u64); 6] = [
            ("thatch roof 0x05A8: NoShoot, Roof", 0x1400_6000),
            ("wooden wall 0x00A7: Wall, Impassable, NoShoot", 0x6050),
            ("wooden plank 0x07CD, a walkway top: Background, Surface, NoShoot", 0x6201),
            ("wooden gate 0x0839: Impassable, Door", 0x2000_4040),
            ("wooden logs 0x04C1: Background, Surface, Bridge, NoShoot, Rotated", 0x4_0400_2601),
            ("Bridge alone", TaeFlag::Bridge.bits()),
        ];
        const KEPT: [(&str, u64); 7] = [
            ("tree trunk 0x0CCA: Background, Impassable", 0x4041),
            ("leaves 0x0CCE: Impassable, Foliage", 0x2_0040),
            ("walnut tree 0x0CE3: Background, Impassable, AlphaBlend", 0x8_0000_4041),
            ("cattails 0x0CB8: AlphaBlend", 0x8_0000_0000),
            ("crate 0x0E3D: Impassable, Container, ArtUsed", 0x420_4040),
            ("barrel 0x0FAE: Impassable, Container", 0x20_4040),
            ("no flags", 0),
        ];
        for (item, flags) in ARCHITECTURE {
            assert!(client_grunge_fades(flags), "{item}");
        }
        for (item, flags) in KEPT {
            assert!(!client_grunge_fades(flags), "{item}");
        }
    }

    /// The mean is of the red, green and blue bytes as the shader samples them, alpha left out.
    #[test]
    fn the_mean_is_of_the_colour_bytes_as_sampled() {
        const WHITE_CLEAR: [u8; RGBA_BYTES] = [u8::MAX, u8::MAX, u8::MAX, 0];
        const DARK_OPAQUE: [u8; RGBA_BYTES] = [0, 51, 102, u8::MAX];
        // (3 × 255 + 0 + 51 + 102) / (6 × 255)
        const MEAN: f32 = 0.6;
        let image = client_grunge_texture(2, 1, [WHITE_CLEAR, DARK_OPAQUE].concat());
        assert!((ClientGrungeMean::of(&image).0 - MEAN).abs() < f32::EPSILON);
    }

    /// The packages' grunge textures have the means the KR research measured (uokr_atmosphere.md, the grunge noise):
    /// KR's 0.840 and the Enhanced Client's 0.898.
    #[test]
    #[ignore = "requires current canonical packages in DYNAMAPPER_TEST_PACKAGES"]
    fn canonical_grunge_textures_have_the_measured_means() {
        use std::sync::Arc;
        use udd_assets::{tex_aux_ec::TexAuxEcPackage, tex_land_ec::TexLandEcPackage, AtlasCacheOptions};
        use udd_container::UddpReaderOptions;
        const KR_MEAN: f32 = 0.840;
        const EC_MEAN: f32 = 0.898;
        // The research's three decimals.
        const TOLERANCE: f32 = 0.0005;
        let root = std::path::PathBuf::from(std::env::var_os("DYNAMAPPER_TEST_PACKAGES")
            .expect("set DYNAMAPPER_TEST_PACKAGES to the matching current package directory"));
        let land = TexLandEcPackage::load(root.join("tex_land_ec.uddp")).unwrap();
        let kr_land = land.kr_land(UddpReaderOptions::disabled(), AtlasCacheOptions::enabled()).unwrap()
            .expect("the Kingdom Reborn land");
        let aux = TexAuxEcPackageRes(Arc::new(TexAuxEcPackage::load(root.join("tex_aux_ec.uddp")).unwrap()));

        let (kr, source) = client_grunge_image(Some(&TexLandKrPackageRes(Arc::new(kr_land))), Some(&aux));
        assert_eq!(source, ClientGrungeSource::KrLand);
        let kr_mean = ClientGrungeMean::of(&kr).0;
        assert!((kr_mean - KR_MEAN).abs() < TOLERANCE, "KR's grunge mean {kr_mean}");
        let (ec, source) = client_grunge_image(None, Some(&aux));
        assert_eq!(source, ClientGrungeSource::EcAux);
        let ec_mean = ClientGrungeMean::of(&ec).0;
        assert!((ec_mean - EC_MEAN).abs() < TOLERANCE, "the Enhanced Client's grunge mean {ec_mean}");
    }
}
