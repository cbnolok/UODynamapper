//! `uoppackage-cli replace` and `rebuild` save the package as `--output` and refuse the source package there, which stays
//! as it was.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use uocf::uop_container::file::CompressionFlag;
use uocf::uop_container::package::{NewEntryCompression, UopPackage};

const ENTRY_NAME: &str = "build/test/entry.bin";
const OLD_PAYLOAD: &[u8] = b"old payload";
const NEW_PAYLOAD: &[u8] = b"new payload, longer than the old one";

fn temp_dir(name: &str) -> PathBuf {
    let unique = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
    let path = std::env::temp_dir().join(format!("uoppackage-cli-{name}-{}-{unique}", std::process::id()));
    fs::create_dir_all(&path).expect("create temp dir");
    path
}

/// A package with one zlib entry `ENTRY_NAME` holding `OLD_PAYLOAD`; returns the entry's hash.
fn write_source(path: &Path) -> u64 {
    let mut package = UopPackage::new_default();
    let hash = package
        .add_entry_by_name(ENTRY_NAME, OLD_PAYLOAD, NewEntryCompression::Flag(CompressionFlag::Zlib))
        .expect("add entry");
    package.finalize_and_save(path).expect("save package");
    hash
}

fn payload(path: &Path, hash: u64) -> Vec<u8> {
    let package = UopPackage::load(path).expect("load package");
    package.get_file_by_hash(hash).expect("entry").unpack().expect("unpack entry")
}

fn uoppackage_cli(args: &[&std::ffi::OsStr]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_uoppackage-cli")).args(args).output().expect("run uoppackage-cli")
}

#[test]
fn replace_and_rebuild_write_a_new_package_and_leave_the_source() {
    let dir = temp_dir("edit");
    let source = dir.join("Source.uop");
    let hash = write_source(&source);
    let source_bytes = fs::read(&source).unwrap();
    let new_file = dir.join("new.bin");
    fs::write(&new_file, NEW_PAYLOAD).unwrap();
    let hash_arg = format!("{hash:016x}");
    let replace = |output: &Path| {
        uoppackage_cli(&["replace".as_ref(), source.as_os_str(), hash_arg.as_ref(), new_file.as_os_str(), "--output".as_ref(), output.as_os_str()])
    };
    let rebuild = |output: &Path| uoppackage_cli(&["rebuild".as_ref(), source.as_os_str(), "--output".as_ref(), output.as_os_str()]);

    for refused in [replace(&source), rebuild(&source)] {
        assert!(!refused.status.success());
        let stderr = String::from_utf8_lossy(&refused.stderr);
        assert!(stderr.contains("refusing to overwrite the source package"), "{stderr}");
    }
    assert_eq!(fs::read(&source).unwrap(), source_bytes);

    let replaced = dir.join("Replaced.uop");
    let run = replace(&replaced);
    assert!(run.status.success(), "{}", String::from_utf8_lossy(&run.stderr));
    assert_eq!(payload(&replaced, hash), NEW_PAYLOAD);

    let rebuilt = dir.join("Rebuilt.uop");
    let run = rebuild(&rebuilt);
    assert!(run.status.success(), "{}", String::from_utf8_lossy(&run.stderr));
    assert_eq!(payload(&rebuilt, hash), OLD_PAYLOAD);

    assert_eq!(fs::read(&source).unwrap(), source_bytes);
    let _ = fs::remove_dir_all(dir);
}
