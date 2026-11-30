use uot_image_postprocess::palette::{
    palette_safe_upscale, DitherPolicy, PaletteModel, PaletteUpscaleConfig, RgbaFilterScaler, SnapMode,
    TransparencyPolicy,
};
use uot_image_postprocess::upscaling::{
    EnhancementFilter, UpscaleFilter, UpscalePass as FilterUpscalePass,
};

#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum UpscalePass {
    Filter(FilterUpscalePass),
    PaletteSnapStrict,
    PaletteSnapRampAware,
    PaletteSnapExpanded { max_derived_colors: usize },
    PaletteDitherReinsertCheckerboard,
}

impl From<UpscaleFilter> for UpscalePass {
    fn from(value: UpscaleFilter) -> Self {
        Self::Filter(FilterUpscalePass::from(value))
    }
}

impl From<EnhancementFilter> for UpscalePass {
    fn from(value: EnhancementFilter) -> Self {
        Self::Filter(FilterUpscalePass::from(value))
    }
}

impl UpscalePass {
    pub fn filter(self) -> Option<UpscaleFilter> {
        match self {
            Self::Filter(pass) => pass.filter(),
            Self::PaletteSnapStrict
            | Self::PaletteSnapRampAware
            | Self::PaletteSnapExpanded { .. }
            | Self::PaletteDitherReinsertCheckerboard => None,
        }
    }

    pub fn scale_factor(self) -> u32 {
        self.filter().map_or(1, UpscaleFilter::scale_factor)
    }

    fn palette_config(self) -> Option<PaletteUpscaleConfig> {
        let mut config = PaletteUpscaleConfig::default();
        config.snap_mode = match self {
            Self::PaletteSnapStrict => SnapMode::StrictSnap,
            Self::PaletteSnapRampAware => SnapMode::RampAwareSnap,
            Self::PaletteSnapExpanded { max_derived_colors } => {
                SnapMode::ExpandedPalette { max_derived_colors }
            }
            Self::PaletteDitherReinsertCheckerboard => {
                config.dither_policy = DitherPolicy::ReinsertCheckerboard;
                SnapMode::StrictSnap
            }
            Self::Filter(_) => return None,
        };
        Some(config)
    }
}

pub fn apply_upscale_passes(
    width: u32,
    height: u32,
    rgba: &[u8],
    passes: &[UpscalePass],
) -> (u32, u32, Vec<u8>, u32, UpscaleFilter) {
    apply_upscale_passes_owned(width, height, rgba.to_vec(), passes)
}

pub fn apply_upscale_passes_owned(
    width: u32,
    height: u32,
    rgba: Vec<u8>,
    passes: &[UpscalePass],
) -> (u32, u32, Vec<u8>, u32, UpscaleFilter) {
    let transparency = TransparencyPolicy::default();
    let source_palette = PaletteModel::from_rgba(width, height, &rgba, &transparency).ok();
    let mut width = width;
    let mut height = height;
    let mut rgba = rgba;
    let mut scale_factor = 1u32;
    let mut last_filter = UpscaleFilter::None;
    let mut index = 0usize;

    while index < passes.len() {
        let pass = passes[index];
        if let Some(config) = pass.palette_config() {
            if let Ok((next_width, next_height, next_rgba)) =
                apply_palette_snap_pass(width, height, &rgba, source_palette.as_ref(), &config, UpscaleFilter::None)
            {
                width = next_width;
                height = next_height;
                rgba = next_rgba;
            }
            index += 1;
            continue;
        }

        if matches!(pass, UpscalePass::Filter(FilterUpscalePass::None)) {
            index += 1;
            continue;
        }

        if let Some(filter) = pass.filter() {
            if !matches!(filter, UpscaleFilter::None) {
                if let Some(next_pass) = passes.get(index + 1).copied() {
                    if let Some(config) = next_pass.palette_config() {
                        if let Ok((next_width, next_height, next_rgba)) =
                            apply_palette_snap_pass(width, height, &rgba, source_palette.as_ref(), &config, filter)
                        {
                            width = next_width;
                            height = next_height;
                            rgba = next_rgba;
                            scale_factor = scale_factor.saturating_mul(filter.scale_factor());
                            last_filter = filter;
                            index += 2;
                            continue;
                        }
                    }
                }
            }
        }

        let (next_width, next_height, next_rgba) = match pass {
            UpscalePass::Filter(pass) => pass.apply_owned(width, height, rgba),
            UpscalePass::PaletteSnapStrict
            | UpscalePass::PaletteSnapRampAware
            | UpscalePass::PaletteSnapExpanded { .. }
            | UpscalePass::PaletteDitherReinsertCheckerboard => unreachable!(),
        };
        width = next_width;
        height = next_height;
        rgba = next_rgba;
        scale_factor = scale_factor.saturating_mul(pass.scale_factor());
        if let Some(filter) = pass.filter() {
            last_filter = filter;
        }
        index += 1;
    }

    (width, height, rgba, scale_factor, last_filter)
}

fn apply_palette_snap_pass(
    width: u32,
    height: u32,
    rgba: &[u8],
    source_palette: Option<&PaletteModel>,
    config: &PaletteUpscaleConfig,
    filter: UpscaleFilter,
) -> Result<(u32, u32, Vec<u8>), ()> {
    let scaler = RgbaFilterScaler::new(filter);
    palette_safe_upscale(width, height, rgba, source_palette, &scaler, config)
        .map(|result| (result.width, result.height, result.rgba))
        .map_err(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strict_palette_snap_restricts_bilinear_output_to_source_colors() {
        let rgba = vec![
            255, 0, 0, 255, 0, 0, 255, 255,
            0, 0, 255, 255, 255, 0, 0, 255,
        ];
        let passes = [
            UpscalePass::from(UpscaleFilter::Bilinear2x),
            UpscalePass::PaletteSnapStrict,
        ];

        let (width, height, pixels, scale, last_filter) =
            apply_upscale_passes(2, 2, &rgba, &passes);

        assert_eq!((width, height), (4, 4));
        assert_eq!(scale, 2);
        assert_eq!(last_filter, UpscaleFilter::Bilinear2x);
        for pixel in pixels.chunks_exact(4) {
            assert!(pixel == [255, 0, 0, 255] || pixel == [0, 0, 255, 255]);
        }
    }

    #[test]
    fn standalone_palette_snap_has_unit_scale() {
        let rgba = vec![255, 0, 0, 255, 254, 0, 0, 255];
        let passes = [UpscalePass::PaletteSnapStrict];

        let (width, height, pixels, scale, last_filter) =
            apply_upscale_passes(2, 1, &rgba, &passes);

        assert_eq!((width, height), (2, 1));
        assert_eq!(scale, 1);
        assert_eq!(last_filter, UpscaleFilter::None);
        assert_eq!(pixels, rgba);
    }

    #[test]
    fn palette_dither_pass_reinserts_checkerboard_after_smoothing() {
        let rgba = vec![
            24, 24, 24, 255, 224, 224, 224, 255,
            224, 224, 224, 255, 24, 24, 24, 255,
        ];
        let passes = [
            UpscalePass::from(UpscaleFilter::Bilinear2x),
            UpscalePass::PaletteDitherReinsertCheckerboard,
        ];

        let (width, height, pixels, scale, last_filter) =
            apply_upscale_passes(2, 2, &rgba, &passes);

        assert_eq!((width, height), (4, 4));
        assert_eq!(scale, 2);
        assert_eq!(last_filter, UpscaleFilter::Bilinear2x);
        let first = [pixels[0], pixels[1], pixels[2], pixels[3]];
        let second = if first == [24, 24, 24, 255] {
            [224, 224, 224, 255]
        } else {
            assert_eq!(first, [224, 224, 224, 255]);
            [24, 24, 24, 255]
        };
        for y in 0..height {
            for x in 0..width {
                let idx = ((y * width + x) as usize) * 4;
                let expected = if (x + y) & 1 == 0 {
                    &first
                } else {
                    &second
                };
                assert_eq!(&pixels[idx..idx + 4], expected);
            }
        }
    }
}
