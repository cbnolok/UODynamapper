mod gumps;
#[cfg(feature = "mobile-frames")]
mod mobile_frames;
mod package_compare;
mod paperdoll;
mod video_pace;

use clap::{Parser, Subcommand};
use color_eyre::eyre;

#[derive(Parser, Debug)]
#[command(version, about = "Converted asset validation and research diagnostics")]
struct Arguments {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Compare decoded package records and optionally time their texture reads.
    PackageCompare(package_compare::Arguments),
    /// Gump pixel equality, quality scores and storage statistics.
    Gumps(gumps::Arguments),
    /// Compare baked paperdolls with archived pre-bake composition baselines.
    PaperdollCompare(paperdoll::Arguments),
    /// The ground speed and the walker's cycle rate in a walking recording, decoded through ffmpeg.
    VideoPace(video_pace::Arguments),
    /// Export the five native views of one body and action for offline reconstruction.
    #[cfg(feature = "mobile-frames")]
    MobileFrames(mobile_frames::Arguments),
    /// Export RIFE midpoint flows between native mobile frames for offline motion analysis.
    #[cfg(feature = "mobile-flow")]
    MobileFlow(mobile_frames::motion::Arguments),
}

fn main() -> eyre::Result<()> {
    color_eyre::install()?;
    match Arguments::parse().command {
        Command::PackageCompare(args) => package_compare::run(args),
        Command::Gumps(args) => gumps::run(args),
        Command::PaperdollCompare(args) => paperdoll::run(args),
        Command::VideoPace(args) => video_pace::run(args),
        #[cfg(feature = "mobile-frames")]
        Command::MobileFrames(args) => mobile_frames::run(args),
        #[cfg(feature = "mobile-flow")]
        Command::MobileFlow(args) => mobile_frames::motion::run(args),
    }
}
