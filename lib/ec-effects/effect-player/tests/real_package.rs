//! Checks on the packed client effects (ignored: they need `effects_ec.uddp` in [`TEST_PACKAGE_DIR`]). Run with
//! `cargo test -p effect-player --test real_package -- --ignored --nocapture`.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::io::Cursor;
use std::path::Path;

use effect_player::resolve::{NodeOutcome, ResolveContext, VariantKey, resolve, walk};
use effect_player::textures::{LayerFormat, LayerMip, TEXTURE_CLASSES, TextureLayers};
use udd_assets::EffectsEcPackage;
use udd_assets::effects_ec::{EffectNode, RGBA8_BYTES_PER_PIXEL, mip_extent, texture_level_len};

const TEST_PACKAGE_DIR: &str = "/home/claudio/test/uddp";
const PACKAGE: &str = "effects_ec.uddp";

fn package() -> EffectsEcPackage {
    EffectsEcPackage::load(Path::new(TEST_PACKAGE_DIR).join(PACKAGE)).expect("the package opens")
}

/// A level of an array's format as RGBA8 rows.
fn decoded(format: LayerFormat, width: u32, height: u32, bytes: &[u8]) -> Vec<u8> {
    let format = match format {
        LayerFormat::Bc7 => dds::Format::BC7_UNORM,
        LayerFormat::Bc3 => dds::Format::BC3_UNORM,
        LayerFormat::Bc1 => dds::Format::BC1_UNORM,
        LayerFormat::Rgba8 => return bytes.to_vec(),
    };
    let mut rgba = vec![0; width as usize * height as usize * RGBA8_BYTES_PER_PIXEL];
    let image = dds::ImageViewMut::new(&mut rgba, dds::Size::new(width, height), dds::ColorFormat::RGBA_U8).unwrap();
    dds::decode(&mut Cursor::new(bytes), image, format, &dds::DecodeOptions::default()).expect("the level decodes");
    rgba
}

/// Every texel of every level of a layer is the texel of its texture that wrapping brings there.
#[test]
#[ignore]
fn every_layer_holds_its_texture_repeated() {
    let package = package();
    let (layers, uploads) = TextureLayers::load(&package).unwrap();
    let mips: HashMap<(usize, u32), &[LayerMip]> =
        uploads.iter().map(|layer| ((layer.class, layer.layer), layer.mips.as_slice())).collect();
    assert_eq!(mips.len(), uploads.len(), "no layer is given twice");
    let (mut resampled, mut shortened) = (Vec::new(), Vec::new());
    for index in 0..package.textures().len() as u32 {
        let name = package.texture_name(index);
        let texture = package.read_texture(index).unwrap_or_else(|error| panic!("{name}: {error}"));
        let place = layers.word(name).unwrap_or_else(|| panic!("{name} has no word")).place().unwrap();
        let class = TEXTURE_CLASSES[place.class];
        let levels = mips[&(place.class, place.layer)];
        assert_eq!(levels.len() as u32, place.last_level + 1, "{name}");
        let filled = [texture.width << place.repeats_log2[0], texture.height << place.repeats_log2[1]];
        if filled != [class.size, class.size] {
            resampled.push(format!("{name} {}x{}", texture.width, texture.height));
            continue;
        }
        if texture.mip_count > place.last_level + 1 {
            shortened.push(format!("{name} {}x{}: {}", texture.width, texture.height, place.last_level + 1));
        }
        let mut offset = 0;
        for (level, mip) in levels.iter().enumerate() {
            let (width, height) = mip_extent(texture.width, texture.height, level as u32);
            let length = texture_level_len(texture.format, width, height).unwrap();
            let own = decoded(class.format, width, height, &texture.data[offset..offset + length]);
            offset += length;
            let side = class.size >> level;
            assert_eq!(mip.bytes.len() as u32, mip.bytes_per_row * mip.rows, "{name}");
            let layer = decoded(class.format, side, side, &mip.bytes);
            for (texel, pixel) in layer.chunks_exact(RGBA8_BYTES_PER_PIXEL).enumerate() {
                let (x, y) = (texel as u32 % side % width, texel as u32 / side % height);
                let own = &own[(y * width + x) as usize * RGBA8_BYTES_PER_PIXEL..][..RGBA8_BYTES_PER_PIXEL];
                assert_eq!(pixel, own, "{name}: level {level}, texel {texel}");
            }
        }
    }
    let bytes: usize = uploads.iter().flat_map(|layer| &layer.mips).map(|mip| mip.bytes.len()).sum();
    for (class, array) in TEXTURE_CLASSES.iter().enumerate() {
        println!("{:?} {}: {} layers", array.format, array.size, layers.layer_count(class));
    }
    println!("{} textures, {bytes} bytes to upload", package.textures().len());
    println!("resampled: {}", resampled.join(", "));
    println!("{} with fewer levels than the package has: {}", shortened.len(), shortened.join(", "));
}

/// Every entry plays with every hue its cases name, down to parts whose system can be read.
#[test]
#[ignore]
fn every_entry_resolves() {
    let package = package();
    let lists = (package.collection().iter().map(|entry| (entry.list_first, entry.list_count)))
        .chain(package.tileart().iter().map(|entry| (entry.list_first, entry.list_count)))
        .chain(package.sequence_frames().iter().map(|entry| (entry.list_first, entry.list_count)));
    let hues: BTreeSet<u32> = (0..package.nodes().len() as u32)
        .filter_map(|node| match package.node(node) {
            EffectNode::PropertyFlag { property_mode: true, cases, .. } => Some(cases),
            _ => None,
        })
        .flatten()
        .map(|case| case.key)
        .chain([ResolveContext::default().hue])
        .collect();
    let mut variants: HashSet<VariantKey> = HashSet::new();
    let (mut entries, mut without_payload) = (0, 0);
    for (first, count) in lists {
        let roots = package.list(first, count);
        entries += 1;
        for &hue in &hues {
            let context = ResolveContext { hue, projectile: true, ..Default::default() };
            let mut played = 0;
            walk(&package, roots, &context, &mut || 0.0, &mut |visit| match visit.outcome {
                NodeOutcome::Plays(_) => played += 1,
                NodeOutcome::ProjectileOnly(_) | NodeOutcome::TooDeep => panic!("{}: {:?}", visit.path, visit.outcome),
                NodeOutcome::NotDrawn | NodeOutcome::Chose { .. } => {}
            });
            let parts = resolve(&package, roots, &context);
            without_payload += played - parts.len();
            for part in parts {
                assert!(package.system(part.variant.system).has_payload());
                assert!(part.view_offset().iter().all(|offset| offset.is_finite()));
                assert!(part.variant.scale() != 0.0 && part.variant.duration() >= 0.0, "{part:?}");
                variants.insert(part.variant);
            }
        }
    }
    let hued = variants.iter().filter(|variant| variant.hued).count();
    println!("{entries} entries, hues {hues:?}: {} variants, {hued} of them hued", variants.len());
    println!("{without_payload} times a particle without a payload");
}
