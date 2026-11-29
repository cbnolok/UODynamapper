//! Model weights are bundled in `assets/models` for Dynamapper and `shared/models` for the tools.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

const MODELS_DIR: &str = "models";
const APP_ASSETS_DIR: &str = "assets";
const TOOLS_SHARED_DIR: &str = "shared";

pub(super) fn load<T>(name: &str, parse: impl FnOnce(&[u8]) -> Result<T, String>) -> Result<T, String> {
    let executable = std::env::current_exe().ok();
    let executable_dir = executable.as_deref().and_then(Path::parent);
    let checkout = Path::new(env!("CARGO_MANIFEST_DIR"));
    let (path, bytes) = read_from(name, executable_dir, checkout)?;
    parse(&bytes).map_err(|error| format!("could not parse model weights {} ({error})", path.display()))
}

fn read_from(name: &str, executable_dir: Option<&Path>, checkout: &Path) -> Result<(PathBuf, Vec<u8>), String> {
    let app_assets = executable_dir.map(|dir| dir.join(APP_ASSETS_DIR));
    let tools_shared = executable_dir.and_then(Path::parent).map(|dir| dir.join(TOOLS_SHARED_DIR));
    let mut missing = Vec::new();
    for dir in app_assets.into_iter().chain(tools_shared).chain(std::iter::once(checkout.to_path_buf())) {
        let path = dir.join(MODELS_DIR).join(name);
        match fs::read(&path) {
            Ok(bytes) => return Ok((path, bytes)),
            Err(error) if error.kind() == ErrorKind::NotFound => missing.push(path.display().to_string()),
            Err(error) => return Err(format!("could not read model weights {} ({error})", path.display())),
        }
    }
    Err(format!("could not find model weights {name}. Searched in {}", missing.join(", ")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct TestDir(PathBuf);

    impl TestDir {
        fn new() -> Self {
            let timestamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
            let path = std::env::temp_dir().join(format!("uot-model-files-{}-{timestamp}", std::process::id()));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn packaged_weights_take_precedence_and_read_errors_stop_the_search() {
        const WEIGHTS_FILE: &str = "test.safetensors";
        let root = TestDir::new();
        let executable_dir = root.0.join("bin");
        let checkout = root.0.join("checkout");
        let app_model = executable_dir.join(APP_ASSETS_DIR).join(MODELS_DIR).join(WEIGHTS_FILE);
        let tool_model = root.0.join(TOOLS_SHARED_DIR).join(MODELS_DIR).join(WEIGHTS_FILE);
        let source_model = checkout.join(MODELS_DIR).join(WEIGHTS_FILE);
        let read_model = || read_from(WEIGHTS_FILE, Some(&executable_dir), &checkout);
        let error = read_model().unwrap_err();
        for path in [&app_model, &tool_model, &source_model] {
            assert!(error.contains(&path.display().to_string()));
        }
        for (path, bytes) in [(&source_model, b"source".as_slice()), (&tool_model, b"tools"), (&app_model, b"app")] {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, bytes).unwrap();
            assert_eq!(read_model().unwrap(), (path.clone(), bytes.to_vec()));
        }
        fs::remove_file(&app_model).unwrap();
        fs::create_dir(&app_model).unwrap();
        let error = read_model().unwrap_err();
        assert!(error.contains("could not read model weights"));
        assert!(error.contains(&app_model.display().to_string()));
    }
}
