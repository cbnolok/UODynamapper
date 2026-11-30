//! Same-release job messages for the desktop runtimes. No Rust layout crosses the ABI.

use std::path::{Path, PathBuf};

use color_eyre::eyre;
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::BuildProgress;
use crate::atlas::{bc_encode_device::BcEncodeDevice, bc7_rdo_device::Bc7RdoDevice};
use crate::package_progress::AssetTaskProgress;

#[derive(Deserialize, Serialize)]
pub struct Request<T> {
    #[serde(with = "native_path::list")]
    pub sources: Vec<PathBuf>,
    #[serde(with = "native_path")]
    pub output: PathBuf,
    pub options: T,
    pub encode_device: BcEncodeDevice,
    pub rdo_device: Bc7RdoDevice,
}

#[derive(Copy, Clone, Deserialize, Serialize)]
pub enum ProgressEvent {
    Payload(AssetTaskProgress),
    Package(BuildProgress),
}

#[derive(Clone, Copy)]
pub struct Progress<'a> {
    pub report: Option<&'a (dyn Fn(ProgressEvent) + Sync)>,
    pub cancelled: &'a (dyn Fn() -> bool + Sync),
}

impl Progress<'_> {
    pub const NONE: Self = Self { report: None, cancelled: &|| false };

    pub fn payload(&self, progress: AssetTaskProgress) {
        if let Some(report) = self.report {
            report(ProgressEvent::Payload(progress));
        }
    }

    pub fn package(&self, progress: BuildProgress) {
        if let Some(report) = self.report {
            report(ProgressEvent::Package(progress));
        }
    }
}

pub fn encode<T: Serialize>(value: &T) -> eyre::Result<Vec<u8>> {
    Ok(bincode::serde::encode_to_vec(value, bincode::config::standard())?)
}

pub fn decode<T: DeserializeOwned>(bytes: &[u8]) -> eyre::Result<T> {
    let (value, length) = bincode::serde::decode_from_slice(bytes, bincode::config::standard())?;
    eyre::ensure!(length == bytes.len(), "unexpected bytes after tool job message");
    Ok(value)
}

pub(crate) mod native_path {
    use super::*;
    use serde::{Deserializer, Serializer};

    #[cfg(unix)]
    type PathUnit = u8;
    #[cfg(windows)]
    type PathUnit = u16;

    #[cfg(unix)]
    fn to_units(path: &Path) -> Vec<PathUnit> {
        use std::os::unix::ffi::OsStrExt;
        path.as_os_str().as_bytes().to_vec()
    }

    #[cfg(windows)]
    fn to_units(path: &Path) -> Vec<PathUnit> {
        use std::os::windows::ffi::OsStrExt;
        path.as_os_str().encode_wide().collect()
    }

    #[cfg(unix)]
    fn from_units(units: Vec<PathUnit>) -> PathBuf {
        use std::os::unix::ffi::OsStringExt;
        std::ffi::OsString::from_vec(units).into()
    }

    #[cfg(windows)]
    fn from_units(units: Vec<PathUnit>) -> PathBuf {
        use std::os::windows::ffi::OsStringExt;
        std::ffi::OsString::from_wide(&units).into()
    }

    pub fn serialize<S: Serializer>(path: &Path, serializer: S) -> Result<S::Ok, S::Error> {
        to_units(path).serialize(serializer)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<PathBuf, D::Error> {
        Vec::<PathUnit>::deserialize(deserializer).map(from_units)
    }

    pub mod option {
        use super::*;

        pub fn serialize<S: Serializer>(path: &Option<PathBuf>, serializer: S) -> Result<S::Ok, S::Error> {
            path.as_deref().map(to_units).serialize(serializer)
        }

        pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<PathBuf>, D::Error> {
            Option::<Vec<PathUnit>>::deserialize(deserializer).map(|path| path.map(from_units))
        }
    }

    pub mod list {
        use super::*;

        pub fn serialize<S: Serializer>(paths: &[PathBuf], serializer: S) -> Result<S::Ok, S::Error> {
            let views: Vec<_> = paths.iter().map(|path| to_units(path)).collect();
            views.serialize(serializer)
        }

        pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<PathBuf>, D::Error> {
            Vec::<Vec<PathUnit>>::deserialize(deserializer).map(|paths| paths.into_iter().map(from_units).collect())
        }
    }
}
