//! Study: the paperdoll's pictures as BC7 with a stored mask of the hueable texels, against lossless layouts.
use color_eyre::eyre;
use rayon::prelude::*;
use ssimulacra2::{ColorPrimaries, LinearRgb, Rgb, TransferCharacteristic, compute_frame_ssimulacra2};
use std::fmt::Write as _;
use udd_assets::{GumpsPackage, HuesPackage, PaperdollEcPackage};
use uot_texture_codecs::bc7::{
    ImageExtent, RawImageFormat, decode_bc7_to_rgba8888, encode_to_bc7, preferred_bc7_encoder_backend,
};
use uot_texture_codecs::premultiplied::{premultiply_rgba8888, unpremultiply_rgba8888};

struct Picture {
    name: String,
    width: u32,
    height: u32,
    rgba: Vec<u8>,
    mask: Vec<bool>,
}

struct Coded {
    blocks: Vec<u8>,
    rgba: Vec<u8>,
}

fn is_grey(p: &[u8]) -> bool {
    p[3] != 0 && p[0] == p[1] && p[0] == p[2]
}

fn encode(picture: &Picture) -> eyre::Result<Coded> {
    let extent = ImageExtent::new(picture.width, picture.height).map_err(|e| eyre::eyre!("{e}"))?;
    let mut rgba = picture.rgba.clone();
    premultiply_rgba8888(&mut rgba);
    let blocks = encode_to_bc7(&rgba, extent, RawImageFormat::Rgba8888, preferred_bc7_encoder_backend())
        .map_err(|e| eyre::eyre!("{e}"))?
        .into_blocks();
    let mut rgba = decode_bc7_to_rgba8888(&blocks, extent).map_err(|e| eyre::eyre!("{e}"))?;
    unpremultiply_rgba8888(&mut rgba);
    Ok(Coded { blocks, rgba })
}

fn zstd(bytes: &[u8], level: i32) -> usize {
    zstd::bulk::compress(bytes, level).expect("zstd").len()
}

fn bits(mask: &[bool]) -> Vec<u8> {
    mask.chunks(8).map(|c| c.iter().enumerate().fold(0, |b, (i, &m)| b | (u8::from(m) << i))).collect()
}

/// A lossless layout: green, red - green, blue - green and alpha in planes, each predicted by Paeth, transparent texels
/// black.
fn planes(picture: &Picture, predict: bool) -> Vec<u8> {
    let (w, h) = (picture.width as usize, picture.height as usize);
    let texel = |i: usize| -> [u8; 4] {
        let p = &picture.rgba[i * 4..i * 4 + 4];
        if p[3] == 0 { [0; 4] } else { [p[1], p[0].wrapping_sub(p[1]), p[2].wrapping_sub(p[1]), p[3]] }
    };
    let mut out = Vec::with_capacity(w * h * 4);
    for channel in 0..4 {
        for y in 0..h {
            for x in 0..w {
                let at = |dx: usize, dy: usize| -> i32 {
                    if x < dx || y < dy { 0 } else { i32::from(texel((y - dy) * w + x - dx)[channel]) }
                };
                let value = texel(y * w + x)[channel];
                let predicted = if !predict {
                    0
                } else {
                    let (a, b, c) = (at(1, 0), at(0, 1), at(1, 1));
                    let p = a + b - c;
                    let (pa, pb, pc) = ((p - a).abs(), (p - b).abs(), (p - c).abs());
                    (if pa <= pb && pa <= pc { a } else if pb <= pc { b } else { c }) as u8
                };
                out.push(value.wrapping_sub(predicted));
            }
        }
    }
    out
}

fn canvas(picture: &Picture, rgba: &[u8]) -> LinearRgb {
    const MIN_SIDE: u32 = 64;
    let (cw, ch) = (picture.width.max(MIN_SIDE), picture.height.max(MIN_SIDE));
    let mut data = vec![[0.5f32; 3]; (cw * ch) as usize];
    for y in 0..picture.height {
        for x in 0..picture.width {
            let p = &rgba[((y * picture.width + x) * 4) as usize..][..4];
            let a = f32::from(p[3]) / 255.0;
            for c in 0..3 {
                data[(y * cw + x) as usize][c] = 0.5 * (1.0 - a) + f32::from(p[c]) / 255.0 * a;
            }
        }
    }
    let rgb = Rgb::new(data, cw as usize, ch as usize, TransferCharacteristic::SRGB, ColorPrimaries::BT709).unwrap();
    LinearRgb::try_from(rgb).unwrap()
}

fn hue(rgba: &[u8], mask: &[bool], table: &[[u8; 4]; 256]) -> Vec<u8> {
    let mut out = rgba.to_vec();
    for (p, &m) in out.chunks_exact_mut(4).zip(mask) {
        if m && p[3] != 0 {
            let entry = table[usize::from(p[0])];
            p[..3].copy_from_slice(&entry[..3]);
        }
    }
    out
}

fn percentile(sorted: &[f64], at: f64) -> f64 {
    if sorted.is_empty() { f64::NAN } else { sorted[((sorted.len() - 1) as f64 * at).round() as usize] }
}

fn main() -> eyre::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let (dir, out) = (&args[1], &args[2]);
    let hues = HuesPackage::load(format!("{dir}/hues.uddp"))?;
    let tables = hues.ec_hue_tables();
    // Every 120th hue the package holds: a spread over dark, light, metal and skin tables.
    let sample: Vec<(u16, [[u8; 4]; 256])> =
        tables.tables.iter().step_by(120).map(|(&id, table)| (id, table.entries)).collect();
    println!("{} hue tables, {} sampled", tables.tables.len(), sample.len());

    let mut sets: Vec<(&str, Vec<Picture>, bool)> = Vec::new();
    for name in ["gumps_ec", "gumps_cc"] {
        let package = GumpsPackage::load(format!("{dir}/{name}.uddp"))?;
        let pictures = package
            .atlas_slots()
            .iter()
            .filter(|slot| slot.width > 0 && slot.height > 0)
            .map(|slot| -> eyre::Result<Picture> {
                let image = package.read_gump_image(slot.gump_id)?;
                let mask = image.stored_rgba.chunks_exact(4).map(is_grey).collect();
                Ok(Picture {
                    name: slot.gump_id.to_string(),
                    width: image.stored_rect.width,
                    height: image.stored_rect.height,
                    rgba: image.stored_rgba,
                    mask,
                })
            })
            .collect::<eyre::Result<Vec<_>>>()?;
        sets.push((name, pictures, true));
    }
    let package = PaperdollEcPackage::load(format!("{dir}/paperdoll_ec.uddp"))?;
    let pictures = package
        .frames()
        .iter()
        .filter(|frame| frame.pixel_count() > 0)
        .map(|frame| -> eyre::Result<Picture> {
            let rgba = package.read_frame_rgba(frame)?;
            let mask = package.read_frame_hue_mask(frame, &rgba)?.iter().map(|&m| m != 0).collect();
            Ok(Picture {
                name: format!("{}-{}", frame.set, frame.frame_number),
                width: u32::from(frame.width),
                height: u32::from(frame.height),
                rgba,
                mask,
            })
        })
        .collect::<eyre::Result<Vec<_>>>()?;
    sets.push(("paperdoll_ec", pictures, false));

    for (name, pictures, joined) in &sets {
        let coded = pictures.par_iter().map(encode).collect::<eyre::Result<Vec<_>>>()?;
        let texels: usize = pictures.iter().map(|p| p.mask.len()).sum();
        let drawn: usize = pictures.iter().map(|p| p.rgba.chunks_exact(4).filter(|p| p[3] != 0).count()).sum();
        let hueable: usize = pictures.iter().map(|p| p.mask.iter().filter(|&&m| m).count()).sum();
        println!("\n== {name}: {} pictures, {texels} texels, {drawn} drawn, {hueable} hueable", pictures.len());

        // Sizes: the gumps joined as a page holds them, the frames one by one as the package stores them.
        let streams: Vec<(&str, Vec<Vec<u8>>)> = vec![
            ("RGBA", pictures.iter().map(|p| p.rgba.clone()).collect()),
            ("planes g,r-g,b-g,a", pictures.par_iter().map(|p| planes(p, false)).collect()),
            ("planes + Paeth", pictures.par_iter().map(|p| planes(p, true)).collect()),
            ("BC7", coded.iter().map(|c| c.blocks.clone()).collect()),
            ("BC7 fields", coded.par_iter().map(|c| {
                let mut out = Vec::new();
                udd_container::bc7_fields::forward(&c.blocks, &mut out);
                out
            }).collect()),
            ("hue mask bits", pictures.iter().map(|p| {
                let drawn_all = p.rgba.chunks_exact(4).zip(&p.mask).all(|(t, &m)| t[3] == 0 || m);
                if drawn_all || !p.mask.iter().any(|&m| m) { Vec::new() } else { bits(&p.mask) }
            }).collect()),
        ];
        for (label, parts) in &streams {
            let raw: usize = parts.iter().map(Vec::len).sum();
            let packed = if *joined {
                zstd(&parts.concat(), 19)
            } else {
                parts.par_iter().map(|p| if p.is_empty() { 0 } else { zstd(p, 19) }).sum()
            };
            println!("  {label:20} raw {raw:>10}  zstd 19 {packed:>9}");
        }
        let one_by_one: usize = streams[2].1.par_iter().map(|p| if p.is_empty() { 0 } else { zstd(p, 19) }).sum();
        println!("  planes + Paeth, each picture alone {one_by_one:>9}");

        // The red byte that picks the hue's colour.
        let mut shift = [0usize; 256];
        let (mut lost, mut gained) = (0usize, 0usize);
        for (p, c) in pictures.iter().zip(&coded) {
            for ((a, b), &m) in p.rgba.chunks_exact(4).zip(c.rgba.chunks_exact(4)).zip(&p.mask) {
                if m {
                    shift[usize::from(a[0].abs_diff(b[0]))] += 1;
                    lost += usize::from(!is_grey(b));
                } else if a[3] != 0 {
                    gained += usize::from(is_grey(b));
                }
            }
        }
        let cumulative = |limit: usize| 100.0 * shift[..=limit].iter().sum::<usize>() as f64 / hueable.max(1) as f64;
        println!(
            "  red byte of hueable texels: exact {:.1} %, within 2 {:.1} %, 4 {:.1} %, 8 {:.2} %, 16 {:.3} %, max {}",
            cumulative(0), cumulative(2), cumulative(4), cumulative(8), cumulative(16),
            shift.iter().rposition(|&n| n > 0).unwrap_or(0)
        );
        println!(
            "  without a mask: {:.1} % of the hueable texels are no longer exact greys, {} others become greys",
            100.0 * lost as f64 / hueable.max(1) as f64, gained
        );

        // Pictures: as they are, and hued.
        let rows: Vec<(f64, Vec<f64>, Vec<f64>)> = pictures
            .par_iter()
            .zip(&coded)
            .map(|(p, c)| {
                let score = |a: &[u8], b: &[u8]| compute_frame_ssimulacra2(canvas(p, a), canvas(p, b)).unwrap_or(f64::NAN);
                let plain = score(&p.rgba, &c.rgba);
                if !p.mask.iter().any(|&m| m) { return (plain, Vec::new(), Vec::new()); }
                let test: Vec<bool> = c.rgba.chunks_exact(4).map(is_grey).collect();
                let hued = |mask: &[bool]| sample.iter().map(|(_, t)| score(&hue(&p.rgba, &p.mask, t), &hue(&c.rgba, mask, t))).collect();
                let unmasked = if *joined { hued(&test) } else { Vec::new() };
                (plain, hued(&p.mask), unmasked)
            })
            .collect();
        let report = |label: &str, mut values: Vec<f64>| {
            values.retain(|v| v.is_finite());
            values.sort_by(f64::total_cmp);
            println!(
                "  SSIMULACRA2 {label:28} n {:>6}  worst {:6.1}  1 % {:6.1}  10 % {:6.1}  median {:6.1}",
                values.len(), percentile(&values, 0.0), percentile(&values, 0.01), percentile(&values, 0.1), percentile(&values, 0.5)
            );
        };
        report("not hued", rows.iter().map(|r| r.0).collect());
        report("hued, stored mask", rows.iter().flat_map(|r| r.1.clone()).collect());
        report("hued, grey test after BC7", rows.iter().flat_map(|r| r.2.clone()).collect());
        let mut csv = String::from("name,width,height,plain,hued_worst,hued_mean\n");
        for (p, r) in pictures.iter().zip(&rows) {
            let worst = r.1.iter().copied().fold(f64::INFINITY, f64::min);
            let mean = r.1.iter().sum::<f64>() / r.1.len().max(1) as f64;
            writeln!(csv, "{},{},{},{:.2},{worst:.2},{mean:.2}", p.name, p.width, p.height, r.0)?;
        }
        std::fs::write(format!("{out}/{name}.csv"), csv)?;
    }
    Ok(())
}
