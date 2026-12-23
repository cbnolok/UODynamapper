//! The program's arguments: `--scene <folder>` loads a scene folder once the map data is open
//! (`world::scene_folder`), `--help` prints the usage. A wrong argument ends the program before its window opens.

use std::ffi::OsString;
use std::path::PathBuf;

use crate::world::scene_folder::SCENE_EXPORT_REFUSAL;

const SCENE_OPTION: &str = "--scene";
const SCENE_OPTION_JOINED: &str = "--scene=";
const HELP_OPTION: &str = "--help";
/// What `--help` prints, and what follows an argument's error.
pub const START_USAGE: &str = "usage: dynamapper [--scene <folder>]
  --scene <folder>  load the map files of a scene folder, map0.kdl to map5.kdl (docs/scene_files.md)
  --help            print this and quit";

#[derive(Debug, Default, PartialEq, Eq)]
pub struct StartOptions {
    /// The scene folder to load in place of the last session's.
    pub scene: Option<PathBuf>,
    pub help: bool,
}

/// Reads the program's arguments `args`, its name left out.
pub fn parse_start_options(args: impl IntoIterator<Item = OsString>) -> Result<StartOptions, String> {
    let mut options = StartOptions::default();
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        let folder = match arg.to_str() {
            Some(HELP_OPTION) => {
                options.help = true;
                continue;
            }
            Some(SCENE_OPTION) => args.next().map(PathBuf::from),
            Some(text) if text.starts_with(SCENE_OPTION_JOINED) => {
                Some(PathBuf::from(&text[SCENE_OPTION_JOINED.len()..])).filter(|folder| !folder.as_os_str().is_empty())
            }
            _ => return Err(format!("unknown argument \"{}\"", arg.to_string_lossy())),
        };
        let folder = folder.ok_or_else(|| format!("{SCENE_OPTION} needs a folder"))?;
        if options.scene.replace(folder).is_some() {
            return Err(format!("{SCENE_OPTION} is given twice"));
        }
    }
    Ok(options)
}

/// Refuses `--scene` with an export job (`export`): a webmap export draws the map files alone.
pub fn refuse_scene_in_export(options: &StartOptions, export: bool) -> Result<(), String> {
    match options.scene {
        Some(_) if export => Err(SCENE_EXPORT_REFUSAL.to_string()),
        _ => Ok(()),
    }
}

/// Refuses a `--scene` that names no folder; the files in it are read later, and their errors do not stop the program.
pub fn check_scene_folder(options: &StartOptions) -> Result<(), String> {
    match options.scene.as_deref() {
        Some(folder) if !folder.is_dir() => Err(format!("{SCENE_OPTION} {}: not a folder", folder.display())),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<StartOptions, String> {
        parse_start_options(args.iter().map(OsString::from))
    }

    fn scene(folder: &str) -> StartOptions {
        StartOptions { scene: Some(PathBuf::from(folder)), help: false }
    }

    #[test]
    fn the_arguments_name_a_scene_or_ask_for_help() {
        assert_eq!(parse(&[]), Ok(StartOptions::default()));
        assert_eq!(parse(&["--scene", "my scene"]), Ok(scene("my scene")));
        assert_eq!(parse(&["--scene=my scene"]), Ok(scene("my scene")));
        assert_eq!(parse(&["--help"]), Ok(StartOptions { scene: None, help: true }));
        assert_eq!(parse(&["--scene"]), Err("--scene needs a folder".to_string()));
        assert_eq!(parse(&["--scene="]), Err("--scene needs a folder".to_string()));
        assert_eq!(parse(&["--scene", "a", "--scene=b"]), Err("--scene is given twice".to_string()));
        assert_eq!(parse(&["--scenes", "a"]), Err("unknown argument \"--scenes\"".to_string()));
        assert_eq!(parse(&["a"]), Err("unknown argument \"a\"".to_string()));
    }

    #[test]
    fn an_export_job_refuses_a_scene() {
        assert_eq!(refuse_scene_in_export(&scene("a"), true), Err(SCENE_EXPORT_REFUSAL.to_string()));
        assert_eq!(refuse_scene_in_export(&scene("a"), false), Ok(()));
        assert_eq!(refuse_scene_in_export(&StartOptions::default(), true), Ok(()));
    }

    #[test]
    fn a_scene_names_a_folder() {
        assert_eq!(check_scene_folder(&scene(env!("CARGO_MANIFEST_DIR"))), Ok(()));
        let file = concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml");
        assert_eq!(check_scene_folder(&scene(file)), Err(format!("--scene {file}: not a folder")));
        assert_eq!(check_scene_folder(&StartOptions::default()), Ok(()));
    }
}
