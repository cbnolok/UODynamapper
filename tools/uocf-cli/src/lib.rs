mod animdef;
mod animframe;
mod audio;
mod classic_image;
mod classicanim;
mod exe;
mod facet;
mod facet_convert;
mod facet_query;
mod housing;
mod hues;
mod image_census;
mod login;
mod mul_convert;
mod multimap;
mod sequence;
mod sound;
mod strings;
mod uop;

use clap::{Parser, Subcommand, ValueEnum};
use color_eyre::eyre::{self, Context};
use std::path::{Path, PathBuf};
use uocf::classic::michelangelo_uop_codec::{
    export_anim_blocks_from_mul, MichelangeloPatch, MichelangeloPatchEntry,
};
use uocf::classic::animation::animationframe_cc::AnimationFrameCc;
use uocf::classic::vd_codec::VdFile;
use uocf::enhanced::animation::animationframe::AnimationFrame;
use uocf::uop_container::hash::hash_file_name_single;
use uocf::uop_container::package::UopPackage;

#[derive(Parser, Debug)]
#[command(author, version, about, long_about = None)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand, Debug)]
enum Commands {
    /// Export animation payloads as .vd or Michelangelo/UOAnimTool .uop patches.
    ExportAnimPatch {
        /// Source animation format.
        #[arg(long, value_enum)]
        source: AnimationPatchSource,

        /// Source animation index file for classic-mul, for example anim.idx.
        #[arg(long)]
        idx: Option<PathBuf>,

        /// Source animation data file for classic-mul, for example anim.mul.
        #[arg(long)]
        mul: Option<PathBuf>,

        /// Raw animation block index for classic-mul. Repeat for multi-entry Michelangelo UOP output.
        #[arg(long, value_name = "INDEX")]
        block: Vec<i32>,

        /// Source body id used when remapping classic-mul block indices.
        #[arg(long, default_value_t = 0)]
        source_anim: i32,

        /// Target body id used when remapping classic-mul block indices. Defaults to source-anim.
        #[arg(long)]
        target_anim: Option<i32>,

        /// Source AnimationFrame*.uop package for cc-animation-frame or ec-animation-frame.
        #[arg(long)]
        uop: Option<PathBuf>,

        /// Animation body id for cc-animation-frame or ec-animation-frame sources.
        #[arg(long)]
        body: Option<u32>,

        /// AnimationFrame action (group) id of cc-animation-frame and ec-animation-frame sources, the {group} of
        /// build/animationlegacyframe/{body}/{group}.bin (Classic Client) or build/animationframe/{body}/{group}.bin
        /// (Enhanced Client).
        #[arg(long, default_value_t = 0)]
        group: u8,

        /// Patch entry index for AnimationFrame sources. Defaults to body.
        #[arg(long)]
        target_index: Option<i32>,

        /// Patch entry extra value for AnimationFrame sources.
        #[arg(long, default_value_t = 0)]
        extra: i32,

        /// Output patch format.
        #[arg(long, value_enum)]
        format: AnimationPatchExportFormat,

        /// Output .vd or Michelangelo/UOAnimTool .uop path.
        #[arg(short, long)]
        output: PathBuf,
    },
    /// Classic Client sounds (sound.mul/soundidx.mul or soundLegacyMUL.uop): export one as WAV, or import one.
    #[command(subcommand)]
    Sound(sound::SoundCmd),
    /// Classic art and gumps (art.mul/artidx.mul or artLegacyMUL.uop, gumpart.mul/gumpidx.mul or
    /// gumpartLegacyMUL.uop): export one as PNG, or import one into copies.
    #[command(subcommand)]
    ClassicImage(classic_image::ClassicImageCmd),
    /// Client audio (Audio.uop, Classic sounds, Music/): the census by content, the list, exports as stored
    /// and decoded to WAV, and Audio.uop entries replaced or added.
    #[command(subcommand)]
    Audio(audio::AudioCmd),
    /// Classic Client multimap.rle converter.
    #[command(subcommand)]
    Multimap(multimap::MultimapCmd),
    /// UO Legacy MUL/UOP format converter.
    #[command(subcommand)]
    MulConvert(mul_convert::MulConvertCmd),
    /// Convert housing.bin to a single KDL file or Classic house tables and rebuild it from either format.
    #[command(subcommand)]
    Housing(housing::HousingCmd),
    /// Classic hues.mul <-> Enhanced Client Hues.uop converter.
    #[command(subcommand)]
    Hues(hues::HuesCmd),
    /// Enhanced Client and Kingdom Reborn facets: facetN.uop squares, facetNN.dds radar images, facets.uop definitions.
    #[command(subcommand)]
    Facet(facet::FacetCmd),
    /// Client executables: the facet size table, the x = 5120 split and the built-in login server; patch a copy.
    #[command(subcommand)]
    Exe(exe::ExeCmd),
    /// Login server files of a client folder: where the client reads its server from; write an edited copy.
    #[command(subcommand)]
    Login(login::LoginCmd),
    /// Images in client UOP packages: the census by content (names checked against it), DDS formats and header
    /// conventions.
    #[command(subcommand)]
    Image(image_census::ImageCmd),
    /// Content-aware edits of UOP packages: replace a texture keeping its DDS format, replace or add any entry
    /// checked by its content.
    #[command(subcommand)]
    Uop(uop::UopCmd),
    /// Enhanced Client and Kingdom Reborn AnimationDefinition.uop (animated items): export and import KDL entries.
    #[command(subcommand)]
    Animdef(animdef::AnimdefCmd),
    /// Enhanced Client and Kingdom Reborn AnimationFrame*.uop (mobile frames): export a body/action as PNGs plus
    /// KDL, and import such a folder back into a copy of the package.
    #[command(subcommand)]
    Animframe(animframe::AnimframeCmd),
    /// Classic Client mobile frames (anim*.mul, AnimationFrame*.uop animationlegacyframe entries): export a
    /// body/action as PNGs plus KDL, and import such a folder back into a copy of the files.
    #[command(subcommand)]
    Classicanim(classicanim::ClassicanimCmd),
    /// AnimationSequence.uop (mobile action timing and groups, Classic, Enhanced Client and Kingdom Reborn): dump
    /// an entry, write a copy with one action edited, check a client folder against its frame packages.
    #[command(subcommand)]
    Sequence(sequence::SequenceCmd),
    /// String tables (LocalizedStrings.uop of the Enhanced Client and Kingdom Reborn, Classic Cliloc.<lang>):
    /// export as KDL, and import KDL back into a copy.
    #[command(subcommand)]
    Strings(strings::StringsCmd),
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum AnimationPatchSource {
    ClassicMul,
    CcAnimationFrame,
    EcAnimationFrame,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum AnimationPatchExportFormat {
    Vd,
    MichelangeloUop,
}

/// Runs the CLI using the current process arguments.
pub fn run() -> eyre::Result<()> {
    color_eyre::install()?;
    let _ = uot_logging::install_tracing_indicatif_logger();
    let cli = Cli::parse();

    match cli.command {
        Commands::ExportAnimPatch {
            source,
            idx,
            mul,
            block,
            source_anim,
            target_anim,
            uop,
            body,
            group,
            target_index,
            extra,
            format,
            output,
        } => {
            let patch = build_animation_patch(
                source,
                idx.as_deref(),
                mul.as_deref(),
                &block,
                source_anim,
                target_anim.unwrap_or(source_anim),
                uop.as_deref(),
                body,
                group,
                target_index,
                extra,
            )?;
            let entry_count = write_animation_patch(patch, format, &output)?;
            log::info!(
                "Exported {} animation patch entr{} to {}.",
                entry_count,
                if entry_count == 1 { "y" } else { "ies" },
                output.display()
            );
        }
        Commands::Sound(cmd) => sound::run(cmd)?,
        Commands::ClassicImage(cmd) => classic_image::run(cmd)?,
        Commands::Audio(cmd) => audio::run(cmd)?,
        Commands::Multimap(cmd) => multimap::run(cmd)?,
        Commands::MulConvert(cmd) => mul_convert::run(cmd)?,
        Commands::Housing(cmd) => housing::run(cmd)?,
        Commands::Hues(cmd) => hues::run(cmd)?,
        Commands::Facet(cmd) => facet::run(cmd)?,
        Commands::Exe(cmd) => exe::run(cmd)?,
        Commands::Login(cmd) => login::run(cmd)?,
        Commands::Image(cmd) => image_census::run(cmd)?,
        Commands::Uop(cmd) => uop::run(cmd)?,
        Commands::Animdef(cmd) => animdef::run(cmd)?,
        Commands::Animframe(cmd) => animframe::run(cmd)?,
        Commands::Classicanim(cmd) => classicanim::run(cmd)?,
        Commands::Sequence(cmd) => sequence::run(cmd)?,
        Commands::Strings(cmd) => strings::run(cmd)?,
    }

    Ok(())
}

fn build_animation_patch(
    source: AnimationPatchSource,
    idx: Option<&Path>,
    mul: Option<&Path>,
    block_ids: &[i32],
    source_anim: i32,
    target_anim: i32,
    uop: Option<&Path>,
    body: Option<u32>,
    group: u8,
    target_index: Option<i32>,
    extra: i32,
) -> eyre::Result<MichelangeloPatch> {
    match source {
        AnimationPatchSource::ClassicMul => {
            if source_anim < 0 {
                return Err(eyre::eyre!("source-anim cannot be negative: {source_anim}"));
            }
            if target_anim < 0 {
                return Err(eyre::eyre!("target-anim cannot be negative: {target_anim}"));
            }
            if block_ids.is_empty() {
                return Err(eyre::eyre!("classic-mul export requires at least one --block"));
            }
            let idx = idx.ok_or_else(|| eyre::eyre!("classic-mul export requires --idx"))?;
            let mul = mul.ok_or_else(|| eyre::eyre!("classic-mul export requires --mul"))?;
            export_anim_blocks_from_mul(idx.to_path_buf(), mul, block_ids, source_anim, target_anim)
        }
        AnimationPatchSource::CcAnimationFrame => {
            let body = body
                .ok_or_else(|| eyre::eyre!("cc-animation-frame export requires --body"))?;
            let uop = uop
                .ok_or_else(|| eyre::eyre!("cc-animation-frame export requires --uop"))?;
            let payload =
                read_animationframe_payload(uop, &AnimationFrameCc::animationframe_path(body, u16::from(group)))?;
            Ok(single_payload_patch(target_index.unwrap_or(body as i32), extra, payload))
        }
        AnimationPatchSource::EcAnimationFrame => {
            let body = body
                .ok_or_else(|| eyre::eyre!("ec-animation-frame export requires --body"))?;
            let uop = uop
                .ok_or_else(|| eyre::eyre!("ec-animation-frame export requires --uop"))?;
            let payload =
                read_animationframe_payload(uop, &AnimationFrame::animationframe_path(body, u16::from(group)))?;
            Ok(single_payload_patch(target_index.unwrap_or(body as i32), extra, payload))
        }
    }
}

fn write_animation_patch(
    patch: MichelangeloPatch,
    format: AnimationPatchExportFormat,
    output: &Path,
) -> eyre::Result<usize> {
    match format {
        AnimationPatchExportFormat::Vd => {
            if patch.entries.len() != 1 {
                return Err(eyre::eyre!(
                    ".vd export requires exactly one animation patch entry, got {}",
                    patch.entries.len()
                ));
            }
            let entry = patch.entries.into_iter().next().unwrap();
            VdFile::for_anim(entry.index, entry.extra, entry.data)?.save(output)?;
            Ok(1)
        }
        AnimationPatchExportFormat::MichelangeloUop => {
            let entry_count = patch.entries.len();
            patch.save(output)?;
            Ok(entry_count)
        }
    }
}

fn read_animationframe_payload(uop_path: &Path, internal_path: &str) -> eyre::Result<Vec<u8>> {
    let package = UopPackage::load(uop_path)
        .with_context(|| format!("failed to load {}", uop_path.display()))?;
    let hash = hash_file_name_single(internal_path);
    let file = package.get_file_by_hash(hash).ok_or_else(|| {
        eyre::eyre!(
            "AnimationFrame entry '{}' (0x{:016x}) not found in {}",
            internal_path,
            hash,
            uop_path.display()
        )
    })?;
    file.unpack()
        .with_context(|| format!("failed to unpack AnimationFrame entry '{internal_path}'"))
}

fn single_payload_patch(index: i32, extra: i32, payload: Vec<u8>) -> MichelangeloPatch {
    MichelangeloPatch {
        entries: vec![MichelangeloPatchEntry::anim(index, extra, payload)],
    }
}

