fn main() {
    // Scope this build script's inputs explicitly. Without any `rerun-if-*`
    // directive, Cargo re-runs the script whenever ANY file in the package
    // directory changes — including `assets/settings/*.toml`, which the app
    // rewrites on every run. That made each `cargo run` re-run build.rs and
    // relink the (large) binary even with no source change. Watch only this
    // script and the env var it actually reads.
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=CFG_RELEASE_CHANNEL");

    // Force full location detail for workspace crates on nightly.
    // This overrides any global `-Zlocation-detail=none` set in wrapper scripts.
    // Only has effect on nightly; silently ignored on stable/beta.
    let is_nightly = std::env::var("CFG_RELEASE_CHANNEL")
        .map(|channel| channel == "nightly")
        .unwrap_or(false);

    if is_nightly {
        println!("cargo:rustc-flag=-Zlocation-detail=full");
    }

    // With Bevy linked as a shared library (the `dynamic_linking` feature), the binary loads libbevy_dylib from the
    // build's deps/ folder and the toolchain's libstd at run time. `cargo run` and `cargo test` put both folders on
    // the library path; the rpath lets the binary start without them too (the preview helper, the regression harness,
    // a copy of the binary while its build folder stays). Only verified on Linux.
    let dynamic_linking = std::env::var_os("CARGO_FEATURE_DYNAMIC_LINKING").is_some();
    if dynamic_linking && std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "linux") {
        for folder in dynamic_linking_library_folders() {
            println!("cargo:rustc-link-arg-bins=-Wl,-rpath,{}", folder.display());
        }
    }
}

/// How far the profile's folder (`<build dir>/<profile>`, holding `deps/`) is above OUT_DIR
/// (`<build dir>/<profile>/build/dynamapper-<hash>/out`).
const PROFILE_FOLDER_ABOVE_OUT_DIR: usize = 3;

/// The folders of libbevy_dylib and of the toolchain's libstd.
fn dynamic_linking_library_folders() -> [std::path::PathBuf; 2] {
    let out_dir = std::path::PathBuf::from(std::env::var_os("OUT_DIR").expect("Cargo sets OUT_DIR"));
    let deps = out_dir.ancestors().nth(PROFILE_FOLDER_ABOVE_OUT_DIR).expect("OUT_DIR is below the profile's folder")
        .join("deps");
    assert!(deps.is_dir(), "no dependency folder at {} (OUT_DIR {})", deps.display(), out_dir.display());

    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let output = std::process::Command::new(&rustc).args(["--print", "sysroot"]).output()
        .unwrap_or_else(|error| panic!("can't run {rustc:?} --print sysroot: {error}"));
    assert!(output.status.success(), "{rustc:?} --print sysroot failed: {}", String::from_utf8_lossy(&output.stderr));
    let sysroot = String::from_utf8(output.stdout).expect("the sysroot path is UTF-8");
    let target = std::env::var("TARGET").expect("Cargo sets TARGET");
    let std_folder = std::path::Path::new(sysroot.trim()).join("lib/rustlib").join(target).join("lib");
    [deps, std_folder]
}
