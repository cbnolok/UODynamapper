//! art/grey_filter.wesl, the levels of art/art_stats.wesl and art/hue.wesl together: a pixel of a hued sprite with a
//! grey mask is the mean of its texels, the grey ones hued first, under every filter.
use bevy::math::{IVec2, Vec2, Vec3};
use uot_gpu_compute::sprite_stats::{sprite_level_texels, SPRITE_FIRST_LEVEL, SPRITE_LAST_LEVEL};

use crate::util_lib::wesl_compute::{run_wesl_compute_with_textures, WeslTexture};

/// The sprite, on layer 1 of the atlas at `ORIGIN`: five columns of transparent texels, five of undyed cloth, greys,
/// and two of trim. What lies around it is `STRAY`, which no pixel may take.
const WIDTH: i32 = 12;
const HEIGHT: i32 = 4;
const CLOTH_START: i32 = 5;
const TRIM_START: i32 = 10;
const ORIGIN: IVec2 = IVec2::new(3, 2);
const ATLAS_WIDTH: u32 = 16;
const ATLAS_HEIGHT: u32 = 8;
const STRAY: [u8; 4] = [255, 0, 255, 255];
/// The hue multiplies a grey's linear value by this, so the hue of a mean grey is the mean of the hued greys.
const TINT: Vec3 = Vec3::new(0.25, 0.4, 0.95);
const HUE_ID: u32 = 1;
const HUE_STRIP_WIDTH: u32 = 256;
/// The most a pixel may differ from the expected colour, in the steps of an 8-bit sRGB channel: the hue strip's
/// rounding for a filter, and the level texels' for a level.
const FILTER_TOLERANCE: f32 = 1.0;
const LEVEL_TOLERANCE: f32 = 2.0;
/// How far the filters' colour may lie from that of the filters they stand for, linear, and the channels it shares
/// with theirs whatever the greys' cast: the red and the alpha.
const COLOUR_TOLERANCE: f32 = 1e-4;
const SHARED_CHANNELS: [usize; 2] = [0, 3];

fn decode(byte: u8) -> f32 {
    let value = f32::from(byte) / 255.0;
    if value <= 0.04045 { value / 12.92 } else { ((value + 0.055) / 1.055).powf(2.4) }
}

/// A linear value in the steps of an 8-bit sRGB channel.
fn encode(value: f32) -> f32 {
    255.0 * if value <= 0.0031308 { value * 12.92 } else { 1.055 * value.powf(1.0 / 2.4) - 0.055 }
}

/// What the block compression of an atlas page takes off the green and the blue of a grey beside the trim.
const CAST: [u8; 2] = [15, 35];

/// The stored texel of the sprite, sRGB, and whether its mask has it grey.
fn stored(texel: IVec2) -> ([u8; 4], bool) {
    if texel.x < CLOTH_START {
        ([0; 4], false)
    } else if texel.x < TRIM_START {
        let grey = 100 + 12 * ((texel.x * 3 + texel.y * 5) % 7) as u8;
        let [green, blue] = if texel.x == TRIM_START - 1 { CAST } else { [0; 2] };
        ([grey, grey - green, grey - blue, 255], true)
    } else {
        (if texel.y % 2 == 0 { [200, 150, 40, 255] } else { [170, 110, 60, 255] }, false)
    }
}

/// Texels weighted by their share of a pixel, those past the sprite's edges taken as the edge's.
type Taps = Vec<(IVec2, f32)>;

/// The four texels of a bilinear tap at `px`.
fn bilinear(px: Vec2) -> Taps {
    let corner = px - 0.5;
    let (first, fraction) = (corner.floor().as_ivec2(), corner - corner.floor());
    [IVec2::ZERO, IVec2::X, IVec2::Y, IVec2::ONE].map(|step| {
        let weight = Vec2::select(step.cmpeq(IVec2::ONE), fraction, 1.0 - fraction);
        (first + step, weight.x * weight.y)
    }).to_vec()
}

/// The client's emulated mip box for a pixel `footprint` texels wide that the client's view would draw 1 wide.
fn mip_box(px: Vec2, footprint: f32) -> Taps {
    let offset = (footprint - 1.0) / 4.0;
    [Vec2::new(-1.0, -1.0), Vec2::new(1.0, -1.0), Vec2::new(-1.0, 1.0), Vec2::ONE].into_iter()
        .flat_map(|side| bilinear(px + side * offset))
        .collect()
}

/// The three by three nearest texels over a pixel `footprint` texels wide.
fn pixel_art_box(px: Vec2, footprint: f32) -> Taps {
    (0..9).map(|tap| {
        let step = Vec2::new((tap % 3 - 1) as f32, (tap / 3 - 1) as f32);
        ((px + step * footprint / 3.0).floor().as_ivec2(), 1.0)
    }).collect()
}

/// The texels of the block of `side` texels a side at `px`, or without an opaque one the whole sprite's.
fn block(px: Vec2, side: i32) -> Taps {
    let texels = |first: IVec2, size: IVec2| -> Taps {
        (first.y..(first.y + size.y).min(HEIGHT)).flat_map(|y| (first.x..(first.x + size.x).min(WIDTH))
            .map(move |x| (IVec2::new(x, y), 1.0))).collect()
    };
    let taps = texels(px.as_ivec2() / side * side, IVec2::splat(side));
    if taps.iter().any(|&(texel, _)| stored(texel).0[3] > 0) { taps } else {
        texels(IVec2::ZERO, IVec2::new(WIDTH, HEIGHT))
    }
}

/// The mean of `taps`, linear, by the weight and alpha of each: its grey texels their red in every channel, hued by
/// `TINT` or not, the red of those by their share of the mean, and that share.
fn mean(taps: &Taps, hued: bool) -> (Vec3, Vec2) {
    let (mut sum, mut grey_sum, mut total) = (Vec3::ZERO, Vec2::ZERO, 0.0);
    for &(texel, weight) in taps {
        let ([red, green, blue, alpha], grey) = stored(texel.clamp(IVec2::ZERO, IVec2::new(WIDTH, HEIGHT) - 1));
        let weight = weight * f32::from(alpha) / 255.0;
        let color = if grey { Vec3::splat(decode(red)) } else { Vec3::new(decode(red), decode(green), decode(blue)) };
        sum += weight * if grey && hued { color * TINT } else { color };
        if grey {
            grey_sum += weight * Vec2::new(color.x, 1.0);
        }
        total += weight;
    }
    (sum / total, grey_sum / total)
}

/// The sprite's grey mask, then its levels and their grey, as sprite_stats.wgsl lays them out.
fn level_words() -> Vec<u32> {
    let mut words: Vec<u32> = (0..HEIGHT).map(|y| (0..WIDTH)
        .filter(|&x| stored(IVec2::new(x, y)).1)
        .fold(0, |bits, x| bits | 1 << x)).collect();
    let blocks: Vec<(Taps, bool)> = (SPRITE_FIRST_LEVEL..=SPRITE_LAST_LEVEL).flat_map(|level| {
        let side = 1 << level;
        (0..(HEIGHT as u32).div_ceil(side)).flat_map(move |y| (0..(WIDTH as u32).div_ceil(side)).map(move |x| {
            let px = Vec2::new((x * side) as f32, (y * side) as f32);
            (block(px, side as i32), (x + 1) * side <= CLOTH_START as u32)
        }))
    }).collect();
    assert_eq!(blocks.len() as u32, sprite_level_texels(WIDTH as u32, HEIGHT as u32));
    words.extend(blocks.iter().map(|(taps, empty)| {
        let [red, green, blue] = mean(taps, false).0.to_array().map(|channel| encode(channel).round() as u8);
        if *empty { 0 } else { u32::from_le_bytes([red, green, blue, 255]) }
    }));
    let grey_word = |taps: &Taps| {
        let [red, share] = mean(taps, false).1.to_array().map(|half| (half * f32::from(u16::MAX)).round() as u32);
        red | share << 16
    };
    words.extend(blocks.iter().map(|(taps, empty)| if *empty { 0 } else { grey_word(taps) }));
    words.push(grey_word(&block(Vec2::ZERO, WIDTH)));
    words
}

/// The filters of the cases, as the shader below numbers them.
#[derive(Clone, Copy, Debug)]
enum Filter {
    /// The client's filter, for a pixel this many texels wide.
    Client(f32),
    /// The pixel-art box, for a pixel this many texels wide.
    PixelArtBox(f32),
    /// The art's levels at this level of detail.
    Levels(f32),
}

const GREY_FILTER_WESL: &str = r#"
import package::shaders::world::art::art_stats::{art_levels_color, ArtGreyMask, ArtStats};
import package::shaders::world::art::atlas_pages::{art_page_pixel_art_box, ArtPage};
import package::shaders::world::art::grey_filter::{greyed_client_filtered, greyed_pixel_art_box, GreyedColor,
    GreySprite};
import package::shaders::world::art::hue::{apply_static_hue, STATIC_HUE_FLAG_APPLY};
import package::shaders::world::client_filter::client_filtered_rect;
@group(0) @binding(0) var<storage, read> cases: array<vec4<f32>>;
// A case's hued colour, its colour, and that of the filter without the grey.
@group(0) @binding(1) var<storage, read_write> result: array<vec4<f32>>;
@group(0) @binding(2) var atlas: texture_2d_array<f32>;
@group(0) @binding(3) var hues: texture_2d<f32>;
@group(0) @binding(4) var filtering: sampler;
@compute @workgroup_size(1)
fn main(@builtin(global_invocation_id) index: vec3<u32>) {
    let px = cases[index.x].xy;
    let span = cases[index.x].z;
    let origin = vec2<i32>(ORIGIN_X, ORIGIN_Y);
    let size = vec2<u32>(WIDTH, HEIGHT);
    let sprite = GreySprite(1, origin, ArtGreyMask(MASK_START, size));
    var greyed: GreyedColor;
    var plain: vec4<f32>;
    if (cases[index.x].w == 0.0) {
        let dx = vec2<f32>(span, 0.0);
        let dy = vec2<f32>(0.0, span);
        greyed = greyed_client_filtered(atlas, sprite, px, dx, dy, span);
        plain = client_filtered_rect(atlas, 1, origin, vec2<i32>(size), px, false, dx, dy, span);
    } else if (cases[index.x].w == 1.0) {
        let atlas_size = vec2<f32>(textureDimensions(atlas).xy);
        let uv_min = vec2<f32>(origin) / atlas_size;
        let uv_max = uv_min + vec2<f32>(size) / atlas_size;
        let dx = vec2<f32>(span, 0.0) / atlas_size;
        let dy = vec2<f32>(0.0, span) / atlas_size;
        let uv = uv_min + px / atlas_size;
        greyed = greyed_pixel_art_box(atlas, sprite, uv, uv_min, uv_max, dx, dy, atlas_size);
        plain = art_page_pixel_art_box(atlas, atlas, filtering, ArtPage(1, false), uv, uv_min, uv_max, dx, dy,
            atlas_size);
    } else {
        let stats = ArtStats(vec3<f32>(MEAN), 1.0, vec2<f32>(0.0), vec2<f32>(1.0), LEVELS_START, size);
        let level = art_levels_color(stats, px, span, true);
        greyed = GreyedColor(vec4<f32>(level.color, 1.0), level.grey);
        plain = vec4<f32>(art_levels_color(stats, px, span, false).color, 1.0);
    }
    result[3u * index.x] = apply_static_hue(greyed.color, HUE_ID, STATIC_HUE_FLAG_APPLY, 1u, greyed.grey, hues,
        filtering);
    result[3u * index.x + 1u] = greyed.color;
    result[3u * index.x + 2u] = plain;
}
"#;
const RESULTS_PER_CASE: usize = 3;

#[test]
#[ignore = "requires a Vulkan adapter; run explicitly for sprite hue and grey mask changes"]
fn gpu_a_pixel_is_the_mean_of_its_texels_the_grey_ones_hued_first() {
    let cases = [
        // A pixel on a transparent texel beside the cloth.
        (Filter::Client(1.5), Vec2::new(4.7, 1.5)),
        (Filter::Client(3.0), Vec2::new(4.4, 2.0)),
        // The border of the cloth and the trim, under the bilinear tap, then the mip box.
        (Filter::Client(1.5), Vec2::new(9.8, 1.6)),
        (Filter::Client(1.5), Vec2::new(10.2, 2.9)),
        (Filter::Client(2.5), Vec2::new(10.0, 2.2)),
        (Filter::Client(5.0), Vec2::new(9.6, 1.3)),
        // The cloth alone and the trim alone, and the sprite's last texel.
        (Filter::Client(2.5), Vec2::new(7.5, 2.0)),
        (Filter::Client(1.5), Vec2::new(11.0, 1.0)),
        (Filter::Client(2.5), Vec2::new(11.9, 3.9)),
        // The pixel-art box, over the cloth's edge, the cloth and both borders.
        (Filter::PixelArtBox(3.0), Vec2::new(5.3, 1.4)),
        (Filter::PixelArtBox(2.5), Vec2::new(7.4, 1.4)),
        (Filter::PixelArtBox(2.5), Vec2::new(10.1, 2.2)),
        (Filter::PixelArtBox(3.7), Vec2::new(9.2, 0.3)),
        // A level texel half cloth and half trim, one of the cloth, an empty one, two levels mixed, the whole sprite.
        (Filter::Levels(2.0), Vec2::new(9.0, 1.0)),
        (Filter::Levels(2.0), Vec2::new(6.0, 1.0)),
        (Filter::Levels(2.0), Vec2::new(1.0, 1.0)),
        (Filter::Levels(3.5), Vec2::new(9.0, 1.0)),
        (Filter::Levels(6.0), Vec2::new(9.0, 1.0)),
    ];
    let inputs = cases.map(|(filter, px)| match filter {
        Filter::Client(span) => [px.x, px.y, span, 0.0],
        Filter::PixelArtBox(span) => [px.x, px.y, span, 1.0],
        Filter::Levels(lod) => [px.x, px.y, lod, 2.0],
    });

    // Layer 0 is another page's.
    let mut atlas = STRAY.repeat((ATLAS_WIDTH * ATLAS_HEIGHT) as usize);
    atlas.extend((0..ATLAS_HEIGHT as i32).flat_map(|y| (0..ATLAS_WIDTH as i32).flat_map(move |x| {
        let texel = IVec2::new(x, y) - ORIGIN;
        let inside = texel.cmpge(IVec2::ZERO).all() && texel.cmplt(IVec2::new(WIDTH, HEIGHT)).all();
        if inside { stored(texel).0 } else { STRAY }
    })));
    // The hue's strip is the texture's row `HUE_ID`; the row before it is no hue's here.
    let mut hues = STRAY.repeat((HUE_ID * HUE_STRIP_WIDTH) as usize);
    hues.extend((0..=u8::MAX).flat_map(|red| {
        let [red, green, blue] = (decode(red) * TINT).to_array().map(|channel| encode(channel).round() as u8);
        [red, green, blue, 255]
    }));
    let words = level_words();
    let bindings = format!("var<private> art_stats_records: array<vec4<u32>, 1>;\n\
        var<private> art_levels: array<u32, {0}> = array<u32, {0}>({1});\n", words.len() + 1,
        std::iter::once(0).chain(words).map(|word| format!("{word}u")).collect::<Vec<_>>().join(", "));
    let whole_sprite = mean(&block(Vec2::ZERO, WIDTH), false).0;
    let source = [("ORIGIN_X", ORIGIN.x.to_string()), ("ORIGIN_Y", ORIGIN.y.to_string()),
        ("WIDTH", format!("{WIDTH}u")), ("HEIGHT", format!("{HEIGHT}u")), ("HUE_ID", format!("{HUE_ID}u")),
        ("MASK_START", "1u".into()), ("LEVELS_START", format!("{}u", 1 + HEIGHT)),
        ("MEAN", format!("{:?}, {:?}, {:?}", whole_sprite.x, whole_sprite.y, whole_sprite.z)),
    ].into_iter().fold(GREY_FILTER_WESL.to_owned(), |source, (name, value)| source.replace(name, &value));

    let found = run_wesl_compute_with_textures(&[
        (include_str!("../../../../assets/shaders/world/art/grey_filter.wesl"), "shaders/world/art/grey_filter.wesl"),
        (include_str!("../../../../assets/shaders/world/art/art_stats.wesl"), "shaders/world/art/art_stats.wesl"),
        (include_str!("../../../../assets/shaders/world/art/atlas_pages.wesl"), "shaders/world/art/atlas_pages.wesl"),
        (include_str!("../../../../assets/shaders/world/art/hue.wesl"), "shaders/world/art/hue.wesl"),
        (include_str!("../../../../assets/shaders/world/client_filter.wesl"), "shaders/world/client_filter.wesl"),
        (include_str!("../../../../assets/shaders/world/pixel_art_filters.wesl"),
            "shaders/world/pixel_art_filters.wesl"),
        (include_str!("../../../../assets/shaders/world/ec_item_surface.wesl"), "shaders/world/ec_item_surface.wesl"),
        (include_str!("../../../../assets/shaders/world/ec_liquid.wesl"), "shaders/world/ec_liquid.wesl"),
        (include_str!("../../../../assets/shaders/world/uo_coords.wesl"), "shaders/world/uo_coords.wesl"),
        (include_str!("../../../../assets/shaders/world/texture_data.wesl"), "shaders/world/texture_data.wesl"),
        (include_str!("../../../../assets/shaders/world/srgb.wesl"), "shaders/world/srgb.wesl"),
        (&bindings, "shaders/world/art/art_bindings.wesl"),
    ], &source, &inputs, &[
        WeslTexture {
            size: wgpu::Extent3d { width: ATLAS_WIDTH, height: ATLAS_HEIGHT, depth_or_array_layers: 2 },
            view: wgpu::TextureViewDimension::D2Array, format: wgpu::TextureFormat::Rgba8UnormSrgb, texels: &atlas,
        },
        WeslTexture {
            size: wgpu::Extent3d { width: HUE_STRIP_WIDTH, height: HUE_ID + 1, depth_or_array_layers: 1 },
            view: wgpu::TextureViewDimension::D2, format: wgpu::TextureFormat::Rgba8UnormSrgb, texels: &hues,
        },
    ], inputs.len(), RESULTS_PER_CASE * inputs.len());

    for ((filter, px), found) in cases.into_iter().zip(found.chunks(RESULTS_PER_CASE)) {
        let (expected, tolerance) = match filter {
            Filter::Client(span) if span < 2.0 => (mean(&bilinear(px), true).0, FILTER_TOLERANCE),
            Filter::Client(span) => (mean(&mip_box(px, span), true).0, FILTER_TOLERANCE),
            Filter::PixelArtBox(span) => (mean(&pixel_art_box(px, span), true).0, FILTER_TOLERANCE),
            Filter::Levels(lod) => {
                // A level past the last is the whole sprite, as a block of 2^6 texels here is.
                let level = |level: u32| mean(&block(px, 1 << level), true).0;
                (level(lod as u32).lerp(level(lod as u32 + 1), lod.fract()), LEVEL_TOLERANCE)
            }
        };
        for channel in 0..3 {
            let (hued, expected) = (encode(found[0][channel]), encode(expected[channel]));
            assert!((hued - expected).abs() <= tolerance,
                "{filter:?} at {px}, channel {channel}: {hued}, expected {expected}");
        }
        for channel in SHARED_CHANNELS {
            assert!((found[1][channel] - found[2][channel]).abs() <= COLOUR_TOLERANCE,
                "{filter:?} at {px}: the colour {:?} is not the plain filter's {:?}", found[1], found[2]);
        }
    }
}
