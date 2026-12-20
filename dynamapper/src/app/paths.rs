//! Where the app reads its bundled assets and writes its cache (the settings and spec files the user saves).
use color_eyre::eyre::{self, WrapErr};
use std::path::{Path, PathBuf};

/// What a file being written whole carries until it is renamed into place (`write_atomically`).
pub const TEMPORARY_SUFFIX: &str = ".tmp";

/// Writes `bytes` to `path` whole or not at all: into `path` + `TEMPORARY_SUFFIX`, then renamed over it, so a crash
/// or a full disk midway leaves the file as it was.
pub fn write_atomically(path: &Path, bytes: &[u8]) -> eyre::Result<()> {
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(TEMPORARY_SUFFIX);
    let temporary = PathBuf::from(temporary);
    std::fs::write(&temporary, bytes).wrap_err_with(|| format!("write {}", temporary.display()))?;
    std::fs::rename(&temporary, path).wrap_err_with(|| format!("rename {} into place", temporary.display()))
        .inspect_err(|_| { let _ = std::fs::remove_file(&temporary); })
}

/// Determines the default directory for assets.
///
/// The search order is:
/// 1. Current Working Directory (CWD): looks for an "assets" folder in the same directory where the process was started.
/// 2. Cargo Manifest Directory: if running via `cargo run`, looks for "assets" in the crate root.
/// 3. Executable Directory: if running as a standalone binary, looks for "assets" next to the .exe.
/// 4. Fallback: returns "assets" as a relative path.
pub fn valid_asset_dir() -> PathBuf {
    // 1. Check Current Working Directory first.
    if let Ok(cwd) = std::env::current_dir() {
        let cwd_assets = cwd.join("assets");
        if cwd_assets.is_dir() {
            return cwd_assets;
        }
    }

    // 2. Check Cargo Manifest directory (dev mode).
    if let Ok(manifest_dir) = std::env::var("CARGO_MANIFEST_DIR") {
        let manifest_assets = PathBuf::from(manifest_dir).join("assets");
        if manifest_assets.is_dir() {
            return manifest_assets;
        }
    }

    // 3. Check Executable directory.
    if let Ok(exe_path) = std::env::current_exe() {
        if let Some(parent) = exe_path.parent() {
            let exe_assets = parent.join("assets");
            if exe_assets.is_dir() {
                return exe_assets;
            }
        }
    }

    // 4. Fallback to relative "assets".
    PathBuf::from("assets")
}

/// Directory for every settings file the app saves.
///
/// These are written here — a `cache/` folder placed next to the resolved asset
/// dir — instead of into the read-only `assets/` tree, so the app never dirties
/// its own source/asset files (which used to trigger a rebuild+relink and keep
/// `git status` dirty). `assets/` holds the defaults a cached value overrides.
/// The directory is created on demand.
///
/// Tests get an empty directory of their own instead, one per test process, so they never read or rewrite (a
/// migration rewrites at once) the settings the user saved.
pub fn valid_cache_dir() -> PathBuf {
    #[cfg(not(test))]
    let cache = {
        let asset_dir = valid_asset_dir();
        let base = asset_dir
            .parent()
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        base.join("cache")
    };
    #[cfg(test)]
    let cache = std::env::temp_dir().join(format!("{TEST_CACHE_DIR_PREFIX}{}", std::process::id()));
    let _ = std::fs::create_dir_all(&cache);
    cache
}

/// The tests' cache directory, `<temp dir>/<prefix><process id>`.
#[cfg(test)]
const TEST_CACHE_DIR_PREFIX: &str = "dynamapper-test-cache-";
