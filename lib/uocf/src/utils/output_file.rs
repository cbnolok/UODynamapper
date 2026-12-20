//! Writing output files beside the files they were made from, without ever damaging those: an output that is a
//! source is refused by file identity ([`refuse_same_file`]), and an output is written whole to a temporary file
//! in its folder before it replaces anything ([`write_through_temp`], [`write_all_through_temp`] for outputs made
//! together).

use std::io;
use std::path::{Path, PathBuf};

crate::eyre_imports!();

/// The suffix of the temporary file [`write_through_temp`] writes first.
const TEMP_SUFFIX: &str = "uocf-partial";

/// Whether `output` is the file `source`: the same path, a symbolic link to it or a hard link, compared by file
/// identity (device and inode, or the Windows volume serial number and file index). A missing `output` is not.
pub fn is_same_file(source: &Path, output: &Path) -> eyre::Result<bool> {
    match std::fs::metadata(output) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error).wrap_err_with(|| format!("failed to read {}", output.display())),
        Ok(_) => {}
    }
    same_file::is_same_file(source, output)
        .wrap_err_with(|| format!("failed to compare {} with {}", output.display(), source.display()))
}

/// Fails when `output` is any of `sources` ([`is_same_file`]); `what` names the sources in the message.
pub fn refuse_same_file<'a>(sources: impl IntoIterator<Item = &'a Path>, output: &Path, what: &str) -> eyre::Result<()> {
    for source in sources {
        if is_same_file(source, output)? {
            eyre::bail!(
                "refusing to overwrite the {what} {}: {} is that file (or a link to it); write to a new path",
                source.display(),
                output.display()
            );
        }
    }
    Ok(())
}

/// The temporary file [`write_through_temp`] writes for `output`: hidden, in the same folder.
fn temp_path(output: &Path) -> eyre::Result<PathBuf> {
    let name = output.file_name().ok_or_else(|| eyre!("{} names no file", output.display()))?;
    Ok(output.with_file_name(format!(".{}.{}.{TEMP_SUFFIX}", name.to_string_lossy(), std::process::id())))
}

/// Temporary files not moved over their outputs yet; dropped, they are removed, after an error and when a panic
/// unwinds through the write.
struct TempFiles(Vec<PathBuf>);

impl Drop for TempFiles {
    fn drop(&mut self) {
        for temp in &self.0 {
            let _ = std::fs::remove_file(temp);
        }
    }
}

/// Writes `output` with `write`, which is handed a temporary path in the same folder; once it succeeds, the
/// temporary file is renamed over `output`. When it fails, or a panic unwinds through it, the temporary file is
/// removed and `output` is left as it was.
pub fn write_through_temp<T>(output: &Path, write: impl FnOnce(&Path) -> eyre::Result<T>) -> eyre::Result<T> {
    write_all_through_temp(&[output], |temps| write(&temps[0]))
}

/// [`write_through_temp`] for outputs made together: `write` is handed a temporary path for each of `outputs`, in
/// order, and must write them all; once it succeeds, each is renamed over its output. When it fails, or a panic
/// unwinds through it, the temporary files are removed and every output is left as it was.
pub fn write_all_through_temp<T>(outputs: &[&Path], write: impl FnOnce(&[PathBuf]) -> eyre::Result<T>)
    -> eyre::Result<T> {
    let mut temps = TempFiles(outputs.iter().map(|output| temp_path(output)).collect::<eyre::Result<_>>()?);
    let value = write(&temps.0)?;
    for (temp, output) in temps.0.iter().zip(outputs) {
        std::fs::rename(temp, output)
            .wrap_err_with(|| format!("failed to move {} to {}", temp.display(), output.display()))?;
    }
    temps.0.clear();
    Ok(value)
}

/// Makes the next [`write_through_temp`] of `output` fail before it replaces anything, as a full disk does: a folder
/// stands where its temporary file goes.
#[cfg(test)]
pub(crate) fn block_temp_file(output: &Path) {
    std::fs::create_dir_all(temp_path(output).unwrap()).unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_links_and_writes_whole_files() {
        let dir = std::env::temp_dir().join(format!("uocf_output_file_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let source = dir.join("source.bin");
        std::fs::write(&source, b"source").unwrap();
        let hard_link = dir.join("hard_link.bin");
        std::fs::hard_link(&source, &hard_link).unwrap();
        let other = dir.join("other.bin");
        std::fs::write(&other, b"other").unwrap();

        assert!(is_same_file(&source, &source).unwrap());
        assert!(is_same_file(&source, &hard_link).unwrap(), "a hard link is the same file");
        assert!(!is_same_file(&source, &other).unwrap());
        assert!(!is_same_file(&source, &dir.join("missing.bin")).unwrap());
        #[cfg(unix)]
        {
            let symlink = dir.join("symlink.bin");
            std::os::unix::fs::symlink(&source, &symlink).unwrap();
            assert!(is_same_file(&source, &symlink).unwrap(), "a symbolic link is the same file");
        }
        let error = refuse_same_file([other.as_path(), source.as_path()], &hard_link, "source file").unwrap_err().to_string();
        assert!(error.contains("refusing to overwrite the source file"), "{error}");

        // A failed write leaves the output as it was, and no temporary file.
        let failed = write_through_temp(&other, |temp| -> eyre::Result<()> {
            std::fs::write(temp, b"half")?;
            eyre::bail!("failed halfway")
        });
        assert!(failed.is_err());
        assert_eq!(std::fs::read(&other).unwrap(), b"other");
        assert!(!temp_path(&other).unwrap().exists());
        write_through_temp(&other, |temp| Ok(std::fs::write(temp, b"new")?)).unwrap();
        assert_eq!(std::fs::read(&other).unwrap(), b"new");
        assert_eq!(std::fs::read(&source).unwrap(), b"source");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Outputs made together replace their files all at once, or none: a failure or a panic in the write (the
    /// converter GUI stops a job by unwinding) leaves every file as it was, and no temporary file.
    #[test]
    fn outputs_written_together_replace_their_files_all_or_none() {
        let dir = std::env::temp_dir().join(format!("uocf_output_files_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (first, second) = (dir.join("first.bin"), dir.join("second.bin"));
        std::fs::write(&first, b"first").unwrap();
        std::fs::write(&second, b"second").unwrap();
        let outputs = [first.as_path(), second.as_path()];
        let files_in_dir = || {
            let mut names = std::fs::read_dir(&dir).unwrap()
                .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned()).collect::<Vec<_>>();
            names.sort();
            names
        };
        let unchanged = || {
            assert_eq!(std::fs::read(&first).unwrap(), b"first");
            assert_eq!(std::fs::read(&second).unwrap(), b"second");
            assert_eq!(files_in_dir(), ["first.bin", "second.bin"]);
        };

        let failed = write_all_through_temp(&outputs, |temps| -> eyre::Result<()> {
            std::fs::write(&temps[0], b"new first")?;
            eyre::bail!("the second output failed")
        });
        assert!(failed.is_err());
        unchanged();
        let panicked = std::panic::catch_unwind(|| {
            write_all_through_temp(&outputs, |temps| -> eyre::Result<()> {
                std::fs::write(&temps[0], b"new first")?;
                std::fs::write(&temps[1], b"new second")?;
                panic!("stopped")
            })
        });
        assert!(panicked.is_err());
        unchanged();
        let panicked = std::panic::catch_unwind(|| {
            write_through_temp(&first, |temp| -> eyre::Result<()> {
                std::fs::write(temp, b"new first")?;
                panic!("stopped")
            })
        });
        assert!(panicked.is_err());
        unchanged();

        write_all_through_temp(&outputs, |temps| {
            std::fs::write(&temps[0], b"new first")?;
            Ok(std::fs::write(&temps[1], b"new second")?)
        }).unwrap();
        assert_eq!(std::fs::read(&first).unwrap(), b"new first");
        assert_eq!(std::fs::read(&second).unwrap(), b"new second");
        assert_eq!(files_in_dir(), ["first.bin", "second.bin"]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
