//! Checks on the packed client effects (ignored: they need `effects_ec.uddp` in [`TEST_PACKAGE_DIR`]). Run with
//! `cargo test -p effect-player --test real_package -- --ignored --nocapture`.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::Cursor;
use std::path::Path;
use std::sync::Arc;

use effect_player::clock::steps;
use effect_player::flatten::{
    EFFECT_UNIT_WORLD_Y, EffectBlend, EffectBox, EffectOutput, EffectRun, EffectState, EffectVertex, FlatFrame,
    FlattenOptions, MAX_EFFECT_STAGES, StageRole,
};
use effect_player::resolve::{NodeOutcome, ResolveContext, VariantKey, resolve, walk};
use effect_player::textures::{LayerData, LayerFormat, LayerMip, TEXTURE_CLASSES, TextureLayers, TextureWord};
use effect_player::variant::{LoopingVariant, PreparedVariant, WARM_UP_MS};
use particle_sim::nif::default_camera;
use particle_sim::nif::desc::{
    CompareFunction, CullMode, LightingMode, NifModifier, NifModifierKind, NifVertexColor, TextureAddressing,
    TextureApplyMode, TextureFilter, TextureSlot, VertexColorSource,
};
use particle_sim::raster::{Canvas, OPAQUE_BLEND, OrthoView, RasterTexture, SceneDrawOptions};
use particle_sim::render::{
    AlphaTest, BlendFactor, BlendState, CLIENT_EFFECT_LIGHTING, DEFAULT_MATERIAL_COLORS, MeshDraw, MeshGeometry,
    PARTICLE_DEPTH_STATE, SortKey, TextureStage, UvTransform,
};
use particle_sim::{EffectPlacement, Mat3, RenderFrame, Vec3};
use udd_assets::EffectsEcPackage;
use udd_assets::effects_ec::{
    EffectNode, RGBA8_BYTES_PER_PIXEL, SYSTEM_KIND_CHAOS, mip_extent, normalize_resource_name, texture_level_len,
};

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

/// The root list of every entry, and every hue that a case of the package names.
fn lists_and_hues(package: &EffectsEcPackage) -> (Vec<&[u32]>, BTreeSet<u32>) {
    let lists = (package.collection().iter().map(|entry| (entry.list_first, entry.list_count)))
        .chain(package.tileart().iter().map(|entry| (entry.list_first, entry.list_count)))
        .chain(package.sequence_frames().iter().map(|entry| (entry.list_first, entry.list_count)))
        .map(|(first, count)| package.list(first, count))
        .collect();
    let hues = (0..package.nodes().len() as u32)
        .filter_map(|node| match package.node(node) {
            EffectNode::PropertyFlag { property_mode: true, cases, .. } => Some(cases),
            _ => None,
        })
        .flatten()
        .map(|case| case.key)
        .chain([ResolveContext::default().hue])
        .collect();
    (lists, hues)
}

/// Every entry plays with every hue its cases name, down to parts whose system can be read.
#[test]
#[ignore]
fn every_entry_resolves() {
    let package = package();
    let (lists, hues) = lists_and_hues(&package);
    let mut variants: HashSet<VariantKey> = HashSet::new();
    let mut without_payload = 0;
    for roots in &lists {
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
    println!("{} entries, hues {hues:?}: {} variants, {hued} of them hued", lists.len(), variants.len());
    println!("{without_payload} times a particle without a payload");
}

/// Every simulation that an entry asks for, by the name of its system.
fn variants(package: &EffectsEcPackage) -> Vec<(String, VariantKey)> {
    let (lists, hues) = lists_and_hues(package);
    let contexts = hues.iter().map(|&hue| ResolveContext { hue, projectile: true, ..Default::default() });
    let keys: HashSet<VariantKey> = contexts
        .flat_map(|context| lists.iter().flat_map(move |roots| resolve(package, roots, &context)))
        .map(|part| part.variant)
        .collect();
    let mut variants: Vec<(String, VariantKey)> = keys.into_iter().map(|key| (label(package, key), key)).collect();
    variants.sort_by(|(a, _), (b, _)| a.cmp(b));
    variants
}

fn label(package: &EffectsEcPackage, key: VariantKey) -> String {
    let looping = if key.looping { " looping" } else { "" };
    let hued = if key.hued { " hued" } else { "" };
    format!("{} x{} {}s{looping}{hued}", package.system_name(key.system), key.scale(), key.duration())
}

/// What the installed package holds.
const VARIANTS_THAT_LOOP: usize = 219;
const VARIANTS_THAT_END: usize = 246;
const VARIANTS_THAT_NEVER_DRAW: usize = 7;
/// The part of its triangles below which a variant barely shows between the client's planes.
const BARELY_SHOWN: f32 = 0.1;
/// The longest effect that ends does so after 48 s.
const LONGEST_PLAY_MS: u32 = 60_000;
/// How long a shared simulation is drawn after its warm-up.
const SHOWN_MS: u32 = 3_000;
/// Every so many updates a simulation is drawn.
const UPDATES_PER_FRAME: usize = 5;

/// Every variant loads, plays and is flattened into finite numbers, with a word for each texture and an output for each
/// blend. Those with the loop flag never end, and the warm-up is as long as their particles live; the others end. Which
/// of them draw nothing is printed.
#[test]
#[ignore]
fn all_variants_load_warm_up_and_flatten() {
    let package = package();
    let (textures, _) = TextureLayers::load(&package).unwrap();
    let placement = EffectPlacement::seen_by(Vec3::ZERO, &default_camera());
    let variants = variants(&package);
    let (mut looping, mut ending, mut alike) = (0, 0, 0);
    let (mut never_drawn, mut drawn_whole, mut barely_shown) = (Vec::new(), Vec::new(), Vec::new());
    let (mut left_reach, mut frames, mut roles, mut longest_life) = (0, 0, BTreeMap::new(), 0.0_f32);
    let (mut simulated, mut flat) = (RenderFrame::default(), FlatFrame::default());
    for (name, key) in &variants {
        let prepared = PreparedVariant::load(&package, *key).unwrap_or_else(|error| panic!("{name}: {error:#}"));

        // From its start, as a spell plays.
        let (mut whole, mut kept) = (0, 0);
        let mut effect = prepared.instance(0);
        for (update, step_ms) in steps(LONGEST_PLAY_MS).enumerate() {
            effect.update(step_ms, &placement);
            if effect.is_drained() {
                break;
            }
            if update % UPDATES_PER_FRAME != 0 {
                continue;
            }
            simulated.clear();
            effect.render(&mut simulated);
            check_frame(name, &simulated, &textures);
            flat.clear();
            flat.append(&simulated, &FlattenOptions::default(), &textures);
            check_flat(name, &flat);
            count_roles(&flat, &mut roles);
            whole += flat.indices.len();
            flat.clear();
            let cut = FlattenOptions { depth_cut: prepared.depth_cut(), ..FlattenOptions::default() };
            flat.append(&simulated, &cut, &textures);
            kept += flat.indices.len();
        }
        assert_eq!(effect.is_drained(), !key.looping, "{name}: the loop flag tells whether it ends");
        if whole == 0 {
            never_drawn.push(name.as_str());
        } else if prepared.depth_cut().is_none() {
            drawn_whole.push(name.as_str());
        } else if (kept as f32) < whole as f32 * BARELY_SHOWN {
            barely_shown.push(name.as_str());
        }
        if !key.looping {
            ending += 1;
            continue;
        }

        // Shared, as placed effects are.
        looping += 1;
        let life = longest_life_s(&package, *key);
        assert!(life * 1_000.0 <= WARM_UP_MS as f32, "{name}: a particle lives for {life} s");
        longest_life = longest_life.max(life);
        let mut shared = LoopingVariant::warm_up(&prepared);
        assert_eq!(shared.seed_count(), prepared.seed_count());
        assert_eq!(shared.reach().is_some(), whole > 0, "{name}: a reach is of something drawn");
        for (update, step_ms) in steps(SHOWN_MS).enumerate() {
            shared.step(step_ms);
            if update % UPDATES_PER_FRAME != 0 {
                continue;
            }
            flat.clear();
            for seed in 0..shared.seed_count() {
                let reach = shared.reach();
                if let Some(span) = shared.flatten(seed, &textures, &mut flat) {
                    frames += 1;
                    left_reach += u32::from(reach != shared.reach());
                    let grown = shared.reach().unwrap();
                    assert_eq!(grown, grown.union(span.bounds), "{name}: the reach holds what is drawn");
                }
            }
            check_flat(name, &flat);
        }
        if shared.seed_count() == 1 {
            alike += 1;
            let [one, other] = [1, 2].map(|seed| flat_frame_of(&prepared, seed, &textures));
            assert_eq!(one, other, "{name}: one simulation stands for all seeds");
        }
    }
    println!("{} variants: {looping} loop, {ending} end; {alike} loop without random numbers", variants.len());
    println!("{} never draw anything: {}", never_drawn.len(), never_drawn.join(", "));
    println!("{} outside the client's planes, drawn whole: {}", drawn_whole.len(), drawn_whole.join(", "));
    println!("{} nearly outside, cut: {}", barely_shown.len(), barely_shown.join(", "));
    println!("{left_reach} of {frames} frames left the reach known before them; stages by their roles {roles:?}");
    println!("a particle of a looping one lives for {longest_life} s at most");
    assert_eq!([looping, ending, never_drawn.len()], [VARIANTS_THAT_LOOP, VARIANTS_THAT_END, VARIANTS_THAT_NEVER_DRAW]);
}

/// The longest time a particle lives, with the one that is born at its death where there is one.
fn longest_life_s(package: &EffectsEcPackage, key: VariantKey) -> f32 {
    if package.system(key.system).kind == SYSTEM_KIND_CHAOS {
        let desc = package.read_chaos_desc(key.system).unwrap();
        return desc.sequences.iter().map(|sequence| sequence.lifetime.max).fold(0.0, f32::max);
    }
    let desc = package.read_nif_desc(key.system).unwrap();
    // A life is drawn from the variation's width around the mean.
    let life = |mean: f32, variation: f32| mean + variation.abs() * 0.5;
    let of_system = |modifiers: &[NifModifier]| {
        let (mut first, mut born_later) = (0.0_f32, 0.0_f32);
        for modifier in modifiers {
            match &modifier.kind {
                NifModifierKind::Emitter(emitter) => first = first.max(life(emitter.life_span, emitter.life_span_var)),
                NifModifierKind::AgeDeath { spawn_on_death: true, spawn_modifier: Some((system, spawn)) } => {
                    let spawn = &desc.particle_systems[*system].modifiers[*spawn].kind;
                    let NifModifierKind::Spawn(spawn) = spawn else { panic!("{spawn:?} makes no particles") };
                    let generations = f32::from(spawn.num_spawn_generations);
                    born_later = born_later.max(life(spawn.life_span, spawn.life_span_var) * generations);
                }
                _ => {}
            }
        }
        first + born_later
    };
    desc.particle_systems.iter().map(|system| of_system(&system.modifiers)).fold(0.0, f32::max)
}

/// What `seed` draws after the warm-up.
fn flat_frame_of(prepared: &PreparedVariant, seed: u32, textures: &TextureLayers) -> (Vec<EffectVertex>, Vec<u32>) {
    let placement = EffectPlacement::seen_by(Vec3::ZERO, &default_camera());
    let mut effect = prepared.instance(seed);
    steps(WARM_UP_MS).for_each(|step_ms| effect.update(step_ms, &placement));
    let mut flat = FlatFrame::default();
    flat.append_effect(&effect, &FlattenOptions::default(), textures);
    (flat.vertices, flat.indices)
}

/// The rules the flat records are built on, which hold for this package.
fn check_frame(name: &str, frame: &RenderFrame, textures: &TextureLayers) {
    let check_stages = |stages: &[TextureStage], environment: Option<&str>| {
        let acts = |slot| slot != TextureSlot::Bump && (slot != TextureSlot::Gloss || environment.is_some());
        let count = stages.iter().filter(|stage| acts(stage.slot)).count() + usize::from(environment.is_some());
        assert!(count <= MAX_EFFECT_STAGES, "{name}: {count} stages");
        for texture in stages.iter().map(|stage| &*stage.texture).chain(environment) {
            assert!(textures.word(texture).is_some(), "{name}: no word for {texture}");
            assert_eq!(normalize_resource_name(texture), texture, "{name}: the package's spelling");
        }
    };
    let check_state = |blend: BlendState, test: Option<AlphaTest>| {
        assert!(EffectOutput::of_client(blend).is_some(), "{name}: {blend:?}");
        let known = |test: AlphaTest| test.function == CompareFunction::Greater && test.reference == 0.0;
        assert!(test.is_none_or(|test| test.function == CompareFunction::Always || known(test)), "{name}: {test:?}");
    };
    for (index, batch) in frame.batches.iter().enumerate() {
        let state = frame.batch_state(index);
        check_state(batch.blend, state.and_then(|state| state.alpha_test));
        check_stages(state.map_or(&[], |state| &state.textures), None);
        assert!(batch.texture.is_empty() || textures.word(&batch.texture).is_some(), "{name}: {}", batch.texture);
    }
    for draw in &frame.mesh_draws {
        check_state(draw.blend.unwrap_or(OPAQUE_BLEND), draw.alpha_test);
        check_stages(&draw.textures, draw.env_map.as_ref().map(|map| &*map.texture));
    }
    assert!(frame.meshes.is_empty(), "{name}: every mesh a script names is there");
}

fn check_flat(name: &str, flat: &FlatFrame) {
    let finite = |vertex: &EffectVertex| {
        let numbers = vertex.position.iter().chain(vertex.uvs.iter().flatten()).chain(&vertex.color);
        numbers.copied().all(f32::is_finite)
    };
    assert!(flat.vertices.iter().all(finite), "{name}");
    assert!(flat.vertices.iter().all(|vertex| (vertex.state as usize) < flat.states.len()), "{name}");
    assert!(flat.indices.iter().all(|&index| (index as usize) < flat.vertices.len()), "{name}");
    let runs_end = flat.runs.iter().fold(0, |end, run| {
        assert!(run.indices.start == end && run.indices.end > end, "{name}: the runs follow each other");
        run.indices.end
    });
    assert_eq!(runs_end as usize, flat.indices.len(), "{name}");
}

/// Counts the states by the roles of their stages.
fn count_roles(flat: &FlatFrame, counts: &mut BTreeMap<Vec<u32>, u32>) {
    for state in &flat.states {
        *counts.entry((0..MAX_EFFECT_STAGES).map(|stage| state.role(stage)).collect()).or_default() += 1;
    }
}

const COMPARED_SIDE_PX: usize = 128;
/// The pixels of an effect unit in the client at its usual zoom.
const CLIENT_PIXELS_PER_UNIT: f32 = 31.1;
const COMPARED_CAMERA_DISTANCE: f32 = 1_000.0;
const COMPARED_BACKGROUND: [f32; 4] = [0.35, 0.40, 0.20, 1.0];
/// The ages at which the two pictures of an effect are compared.
const COMPARED_AGES_MS: [u32; 4] = [250, 1_000, 3_000, 7_300];
/// The largest difference of a channel that counts as none: the corners of a triangle are rounded once more in the flat
/// frame, which shows where a texture is shrunk most.
const COMPARED_TOLERANCE: f32 = 6.0 / 255.0;
/// Pixels of a picture that may differ by more: that rounding can give a pixel on an edge to the neighbour.
const COMPARED_EDGE_PIXELS: usize = 8;
/// The one variant whose blend the flat frame only comes near to ([`EffectOutput::of_client`]).
const APPROXIMATED: &str = "lich_howl.nif";

/// A flat frame, turned back into meshes and drawn by the simulator's rasterizer, gives the picture the rasterizer
/// makes of the simulator's own frame: the triangles, their order, their coordinates, textures and blending are the
/// same.
#[test]
#[ignore]
fn a_flat_frame_draws_as_the_rasterizer() {
    let package = package();
    let (textures, uploads) = TextureLayers::load(&package).unwrap();
    let layers: HashMap<String, RasterTexture> = (0..package.textures().len() as u32)
        .map(|index| textures.word(package.texture_name(index)).unwrap())
        .map(|word| (layer_name(word), layer_texture(word, &uploads)))
        .collect();
    let placement = EffectPlacement::seen_by(Vec3::ZERO, &default_camera());
    let (mut simulated, mut flat) = (RenderFrame::default(), FlatFrame::default());
    let (mut pictures, mut drawn_pixels, mut different) = (0, 0, Vec::new());
    for (name, key) in variants(&package).into_iter().filter(|(name, _)| !name.starts_with(APPROXIMATED)) {
        let mut effect = PreparedVariant::load(&package, key).unwrap().instance(1);
        let mut age_ms = 0;
        for age in COMPARED_AGES_MS {
            steps(age - age_ms).for_each(|step_ms| effect.update(step_ms, &placement));
            age_ms = age;
            simulated.clear();
            effect.render(&mut simulated);
            flat.clear();
            let Some(span) = flat.append(&simulated, &FlattenOptions::default(), &textures) else { continue };
            let expected = picture(&simulated, span.bounds, &|name| layers.get(&layer_name(textures.word(name)?)));
            let actual = picture(&unflattened(&flat), span.bounds, &|name| layers.get(name));
            let distance = |a: &[f32; 4], b: &[f32; 4]| (0..3).map(|k| (a[k] - b[k]).abs()).fold(0.0, f32::max);
            let distances: Vec<f32> = expected.iter().zip(&actual).map(|(a, b)| distance(a, b)).collect();
            let off = distances.iter().filter(|&&distance| distance > COMPARED_TOLERANCE).count();
            pictures += 1;
            drawn_pixels += expected.iter().filter(|&&pixel| pixel != COMPARED_BACKGROUND).count();
            if off > COMPARED_EDGE_PIXELS {
                let worst = distances.iter().copied().fold(0.0, f32::max) * 255.0;
                different.push(format!("{name} at {age} ms: {off} pixels off, by up to {worst:.0}"));
            }
        }
    }
    println!("{pictures} pictures, {drawn_pixels} pixels drawn on");
    assert!(different.is_empty(), "{} differ:\n{}", different.len(), different.join("\n"));
}

/// The pixels of a frame in a view that shows `bounds`. What the two frames differ in on purpose is off: the flat frame
/// is drawn without a depth buffer and with one filter for all textures.
fn picture<'t>(
    frame: &RenderFrame,
    bounds: EffectBox,
    texture: &dyn Fn(&str) -> Option<&'t RasterTexture>,
) -> Vec<[f32; 4]> {
    let [width, height] = [0, 1].map(|axis| bounds.max[axis] - bounds.min[axis]);
    let [right, up] = [0, 1].map(|axis| (bounds.min[axis] + bounds.max[axis]) * 0.5);
    let center = Vec3::new(right, 0.0, up / EFFECT_UNIT_WORLD_Y);
    let side = COMPARED_SIDE_PX;
    let scale = (side as f32 / (width.max(height) * 1.5)).min(CLIENT_PIXELS_PER_UNIT);
    let view = OrthoView::client_view(center, COMPARED_CAMERA_DISTANCE, scale, side, side);
    let mut canvas = Canvas::new(side, side, COMPARED_BACKGROUND);
    let options = SceneDrawOptions {
        lighting: CLIENT_EFFECT_LIGHTING,
        depth_buffer: false,
        client_filtering: false,
        ..SceneDrawOptions::default()
    };
    canvas.draw_scene(&view, frame, texture, &options);
    canvas.pixels
}

/// The name [`unflattened`] gives the texture of a word.
fn layer_name(word: TextureWord) -> String {
    word.place().map_or_else(|| "white".to_owned(), |place| format!("{}/{}", place.class, place.layer))
}

/// One repeat of a layer.
fn layer_texture(word: TextureWord, uploads: &[LayerData]) -> RasterTexture {
    let place = word.place().unwrap();
    let class = TEXTURE_CLASSES[place.class];
    let layer = uploads.iter().find(|layer| (layer.class, layer.layer) == (place.class, place.layer)).unwrap();
    let [width, height] = place.repeats_log2.map(|repeats| class.size >> repeats);
    let levels: Vec<Vec<u8>> = (layer.mips.iter().zip(0..))
        .map(|(mip, level)| {
            let side = (class.size >> level) as usize;
            let (width, height) = mip_extent(width, height, level);
            let pixels = decoded(class.format, side as u32, side as u32, &mip.bytes);
            let rows = pixels.chunks_exact(side * RGBA8_BYTES_PER_PIXEL).take(height as usize);
            rows.flat_map(|row| &row[..width as usize * RGBA8_BYTES_PER_PIXEL]).copied().collect()
        })
        .collect();
    RasterTexture::from_rgba8_levels(width as usize, height as usize, &levels).unwrap()
}

/// The frame of the simulator that a flat frame stands for: a mesh for each stretch of triangles with one state and one
/// blending.
fn unflattened(flat: &FlatFrame) -> RenderFrame {
    let mut frame = RenderFrame::default();
    for EffectRun { blend, indices } in &flat.runs {
        let indices = &flat.indices[indices.start as usize..indices.end as usize];
        let triangles: Vec<&[u32]> = indices.chunks_exact(3).collect();
        let state = |triangle: &&[u32]| flat.vertices[triangle[0] as usize].state;
        for alike in triangles.chunk_by(|a, b| state(a) == state(b)) {
            // Short enough for the 16 bits of a mesh's indices.
            for part in alike.chunks(usize::from(u16::MAX) / 3) {
                let order = frame.mesh_draws.len() as u32;
                let corners = part.iter().flat_map(|triangle| triangle.iter());
                let vertices: Vec<EffectVertex> = corners.map(|&index| flat.vertices[index as usize]).collect();
                frame.mesh_draws.push(mesh_of(&vertices, &flat.states[state(&part[0]) as usize], *blend, order));
            }
        }
    }
    frame
}

fn mesh_of(vertices: &[EffectVertex], state: &EffectState, blend: EffectBlend, order: u32) -> MeshDraw {
    let of_stage = |stage| vertices.iter().map(|vertex| vertex.uvs[stage]).collect();
    let count = vertices.len() as u16;
    let place = |[right, up]: [f32; 2]| [right, 0.0, up / EFFECT_UNIT_WORLD_Y];
    let geometry = MeshGeometry {
        positions: vertices.iter().map(|vertex| place(vertex.position)).collect(),
        normals: Vec::new(),
        colors: vertices.iter().map(|vertex| vertex.color).collect(),
        uv_sets: (0..MAX_EFFECT_STAGES).map(of_stage).collect(),
        triangles: (0..count / 3).map(|triangle| [0, 1, 2].map(|corner| triangle * 3 + corner)).collect(),
    };
    let stages = (0..MAX_EFFECT_STAGES).filter_map(|stage| {
        let role = |role: StageRole| state.role(stage) == role as u32;
        let slot = match () {
            _ if role(StageRole::Base) => TextureSlot::Base,
            _ if role(StageRole::Dark) => TextureSlot::Dark,
            _ if role(StageRole::Detail) => TextureSlot::Detail,
            _ if role(StageRole::Decal) => TextureSlot::Decal(stage as u32),
            // Both are added at the end.
            _ if role(StageRole::Glow) || role(StageRole::Environment) => TextureSlot::Glow,
            _ => return None,
        };
        let word = state.stages[stage];
        let [clamp_s, clamp_t] = word.clamps();
        Some(TextureStage {
            slot,
            texture: Arc::from(layer_name(word)),
            uv_set: stage as u32,
            uv_transform: UvTransform::IDENTITY,
            addressing: TextureAddressing { wrap_s: !clamp_s, wrap_t: !clamp_t },
            filter: TextureFilter::TRILERP,
        })
    });
    MeshDraw {
        order,
        name: Arc::from(""),
        geometry: Arc::new(geometry),
        positions: None,
        rotation: Mat3::IDENTITY,
        translation: Vec3::ZERO,
        scale: 1.0,
        material: DEFAULT_MATERIAL_COLORS,
        vertex_color: NifVertexColor { lighting: LightingMode::Emissive, source: VertexColorSource::Emissive },
        apply_mode: TextureApplyMode::Modulate,
        textures: stages.collect(),
        blend: Some(client_blend(blend, state)),
        alpha_test: state.drops_alpha_0().then_some(AlphaTest { function: CompareFunction::Greater, reference: 0.0 }),
        depth: PARTICLE_DEPTH_STATE,
        depth_function: CompareFunction::LessEqual,
        cull: CullMode::None,
        lights: Vec::new(),
        env_map: None,
        sort: SortKey::unsorted(Vec3::ZERO),
    }
}

/// The client's blend that a state is drawn for.
fn client_blend(blend: EffectBlend, state: &EffectState) -> BlendState {
    let blends = BlendFactor::ALL.into_iter().flat_map(|src| BlendFactor::ALL.map(|dst| BlendState { src, dst }));
    let same = |&client: &BlendState| {
        EffectOutput::of_client(client).is_some_and(|(own, output)| own == blend && output as u32 == state.output())
    };
    blends.into_iter().find(same).unwrap()
}
