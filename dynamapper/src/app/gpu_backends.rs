//! The GPU backends the app lets Bevy choose from. On Windows, DirectX 12 compiles its shaders only with Microsoft's
//! DXC, from [`DXC_LIBRARY`] beside the app, which every Windows package carries. Where the library is missing, or
//! where `WGPU_BACKEND` asks for DirectX 12 and no GPU can be used through it, DirectX 12 is off and the app uses
//! Vulkan. When no backend is left with a GPU, the app stops before it is built, with an error that says why, instead
//! of Bevy's panic.
//!
//! wgpu sorts the adapters it finds by device type with a stable sort, and Vulkan's come before DirectX 12's: on
//! Windows DirectX 12 runs only when Vulkan has no GPU, or when `WGPU_BACKEND` names `dx12` without `vulkan`. So
//! only that request is probed, and a normal start costs nothing more.
use super::APP_TITLE;
use bevy::log::{error, info, warn};
use std::fmt;
use std::path::{Path, PathBuf};
use wgpu::{Backends, Dx12Compiler};

/// The library of Microsoft's DirectX shader compiler (DXC), which every Windows package puts beside the app.
pub const DXC_LIBRARY: &str = "dxcompiler.dll";

/// The exit code of a start where no backend finds a GPU.
pub const NO_GPU_EXIT_CODE: u8 = 3;

/// DXC's library, looked for beside the app. Bevy's own choice looks in the working directory instead, which a shortcut
/// or a terminal can set anywhere.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DxcLibrary {
    /// The app's folder, where the library is looked for; `None` when the app's path is unknown.
    folder: Option<PathBuf>,
    /// The library's path, when the folder holds it.
    path: Option<String>,
}

impl DxcLibrary {
    /// The library in the folder of the running app.
    pub fn beside_app() -> Self {
        Self::in_folder(std::env::current_exe().ok().and_then(|exe| exe.parent().map(Path::to_path_buf)))
    }

    /// The library in `folder`.
    fn in_folder(folder: Option<PathBuf>) -> Self {
        let path = folder
            .as_deref()
            .map(|folder| folder.join(DXC_LIBRARY))
            .filter(|library| library.is_file())
            .and_then(|library| library.into_os_string().into_string().ok());
        Self { folder, path }
    }

    /// Whether the folder holds the library.
    fn found(&self) -> bool {
        self.path.is_some()
    }

    /// The DirectX 12 shader compiler: always DXC, from this library. Where the library is missing, DirectX 12 is off
    /// on Windows, and the bare file name given here is never loaded.
    pub fn compiler(&self) -> Dx12Compiler {
        Dx12Compiler::DynamicDxc { dxc_path: self.path.clone().unwrap_or_else(|| DXC_LIBRARY.to_string()) }
    }
}

/// Why DirectX 12 can't be enabled. The text follows "DirectX 12 can't be enabled because".
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Dx12Unavailable {
    /// DXC's library is not in the app's folder (`None` when the app's path is unknown).
    CompilerMissing { folder: Option<PathBuf> },
    /// The probe found no GPU that DirectX 12 can use with DXC.
    NoGpu,
}

impl fmt::Display for Dx12Unavailable {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::CompilerMissing { folder: Some(folder) } => write!(
                formatter,
                "its shader compiler, {DXC_LIBRARY}, is not in the app's folder, {}",
                folder.display()
            ),
            Self::CompilerMissing { folder: None } => write!(
                formatter,
                "its shader compiler, {DXC_LIBRARY}, is looked for in the app's folder, and the app's folder is unknown"
            ),
            Self::NoGpu => write!(
                formatter,
                "no GPU can be used through it: Direct3D 12 or {DXC_LIBRARY} could not be loaded, or the GPU's driver \
                 does not support shader model 6.0, which {DXC_LIBRARY} needs"
            ),
        }
    }
}

/// How the app tells that DirectX 12 is off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoticeLevel {
    /// `WGPU_BACKEND` asked for DirectX 12: a warning in the log, and in a box where nothing else shows it.
    Warning,
    /// DirectX 12 was one backend among others: a line in the log.
    Info,
}

/// DirectX 12 is off, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dx12Off {
    pub reason: Dx12Unavailable,
    pub level: NoticeLevel,
}

/// The backends for Bevy, and whether DirectX 12 is off where it could have run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackendChoice {
    /// `None` leaves Bevy's own choice: `WGPU_BACKEND`, else every backend.
    pub backends: Option<Backends>,
    pub dx12_off: Option<Dx12Off>,
}

/// The backends for Bevy. Away from Windows nothing changes. On Windows the base set is `requested` (`WGPU_BACKEND`),
/// else every backend; when it holds DirectX 12, DirectX 12 is off where `dxc` is missing, or where DirectX 12 is
/// asked for (`requested` holds DirectX 12 and not Vulkan) and `dx12_has_gpu` answers no. It is called only then.
/// DirectX 12 off leaves the base set without it, with Vulkan added when DirectX 12 was asked for.
pub fn decide_backends(
    on_windows: bool,
    requested: Option<Backends>,
    dxc: &DxcLibrary,
    dx12_has_gpu: impl FnOnce() -> bool,
) -> BackendChoice {
    if !on_windows {
        return BackendChoice { backends: None, dx12_off: None };
    }
    let base = requested.unwrap_or(Backends::all());
    if !base.contains(Backends::DX12) {
        return BackendChoice { backends: Some(base), dx12_off: None };
    }
    let asked_for =
        requested.is_some_and(|requested| requested.contains(Backends::DX12) && !requested.contains(Backends::VULKAN));
    let reason = if !dxc.found() {
        Some(Dx12Unavailable::CompilerMissing { folder: dxc.folder.clone() })
    } else if asked_for && !dx12_has_gpu() {
        Some(Dx12Unavailable::NoGpu)
    } else {
        None
    };
    let Some(reason) = reason else {
        return BackendChoice { backends: Some(base), dx12_off: None };
    };
    let mut backends = base.difference(Backends::DX12);
    if asked_for {
        backends |= Backends::VULKAN;
    }
    let level = if asked_for { NoticeLevel::Warning } else { NoticeLevel::Info };
    BackendChoice { backends: Some(backends), dx12_off: Some(Dx12Off { reason, level }) }
}

/// No backend finds a GPU; the error is in the log, and in a box where nothing else shows it.
pub struct NoGpu;

/// The backends for Bevy (`None` leaves Bevy's own choice), from [`decide_backends`] for this machine. When DirectX 12
/// is off, it says so, and checks that the backends left find a GPU.
pub fn choose_backends(dxc: &DxcLibrary) -> Result<Option<Backends>, NoGpu> {
    let choice = decide_backends(cfg!(target_os = "windows"), Backends::from_env(), dxc, || {
        has_adapter(Backends::DX12, dxc.compiler())
    });
    let (Some(backends), Some(off)) = (choice.backends, choice.dx12_off) else {
        return Ok(choice.backends);
    };
    match off.level {
        NoticeLevel::Warning => {
            let message = format!(
                "WGPU_BACKEND asks for DirectX 12, but DirectX 12 can't be enabled because {}.\n\n{APP_TITLE} uses \
                 Vulkan instead.",
                off.reason
            );
            warn!("{message}");
            uot_error_box::show_warning(APP_TITLE, &message);
        }
        NoticeLevel::Info => {
            info!("DirectX 12 can't be enabled because {}. {APP_TITLE} uses Vulkan instead.", off.reason);
        }
    }
    if has_adapter(backends, dxc.compiler()) {
        return Ok(Some(backends));
    }
    let message = format!(
        "No GPU can be used: Vulkan found none, and DirectX 12 can't be enabled because {}.\n\nInstalling or \
         updating the GPU's driver may help.",
        off.reason
    );
    error!("{message}");
    uot_error_box::show_error(APP_TITLE, &message);
    Err(NoGpu)
}

/// Whether `backends` find a GPU, through an instance of their own that the renderer doesn't keep.
fn has_adapter(backends: Backends, dx12_compiler: Dx12Compiler) -> bool {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends,
        flags: wgpu::InstanceFlags::default().with_env(),
        backend_options: wgpu::BackendOptions {
            dx12: wgpu::Dx12BackendOptions { shader_compiler: dx12_compiler, ..Default::default() },
            ..Default::default()
        },
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    });
    !bevy::tasks::block_on(instance.enumerate_adapters(backends)).is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;

    const APP_FOLDER: &str = "C:/Games/UODynamapper";

    fn library(found: bool) -> DxcLibrary {
        DxcLibrary {
            folder: Some(PathBuf::from(APP_FOLDER)),
            path: found.then(|| format!("{APP_FOLDER}/{DXC_LIBRARY}")),
        }
    }

    fn missing() -> Dx12Unavailable {
        Dx12Unavailable::CompilerMissing { folder: Some(PathBuf::from(APP_FOLDER)) }
    }

    fn not_probed() -> bool {
        panic!("DirectX 12 was probed though it wasn't asked for")
    }

    #[test]
    fn nothing_changes_away_from_windows() {
        for requested in [None, Some(Backends::DX12)] {
            let choice = decide_backends(false, requested, &library(false), not_probed);
            assert_eq!(choice, BackendChoice { backends: None, dx12_off: None });
        }
    }

    #[test]
    fn with_its_compiler_directx_12_stays_unprobed_unless_asked_for() {
        for requested in [None, Some(Backends::DX12 | Backends::VULKAN)] {
            let choice = decide_backends(true, requested, &library(true), not_probed);
            assert_eq!(choice, BackendChoice { backends: Some(requested.unwrap_or(Backends::all())), dx12_off: None });
        }
    }

    #[test]
    fn without_its_compiler_directx_12_is_dropped_and_told_in_the_log() {
        let choice = decide_backends(true, None, &library(false), not_probed);
        let dx12_off = Some(Dx12Off { reason: missing(), level: NoticeLevel::Info });
        assert_eq!(choice, BackendChoice { backends: Some(Backends::all().difference(Backends::DX12)), dx12_off });

        let choice = decide_backends(true, Some(Backends::DX12 | Backends::VULKAN), &library(false), not_probed);
        assert_eq!(choice.backends, Some(Backends::VULKAN));
        assert_eq!(choice.dx12_off.map(|off| off.level), Some(NoticeLevel::Info));
    }

    #[test]
    fn asked_for_without_its_compiler_directx_12_gives_way_to_vulkan_with_a_warning() {
        let choice = decide_backends(true, Some(Backends::DX12), &library(false), not_probed);
        let dx12_off = Some(Dx12Off { reason: missing(), level: NoticeLevel::Warning });
        assert_eq!(choice, BackendChoice { backends: Some(Backends::VULKAN), dx12_off });
    }

    #[test]
    fn asked_for_directx_12_is_probed_and_gives_way_to_vulkan_when_it_finds_no_gpu() {
        let mut probes = 0;
        let choice = decide_backends(true, Some(Backends::DX12), &library(true), || {
            probes += 1;
            false
        });
        assert_eq!(probes, 1);
        let dx12_off = Some(Dx12Off { reason: Dx12Unavailable::NoGpu, level: NoticeLevel::Warning });
        assert_eq!(choice, BackendChoice { backends: Some(Backends::VULKAN), dx12_off });
    }

    #[test]
    fn asked_for_directx_12_stays_when_the_probe_finds_a_gpu() {
        let mut probes = 0;
        let choice = decide_backends(true, Some(Backends::DX12), &library(true), || {
            probes += 1;
            true
        });
        assert_eq!(probes, 1);
        assert_eq!(choice, BackendChoice { backends: Some(Backends::DX12), dx12_off: None });
    }

    #[test]
    fn vulkan_alone_leaves_directx_12_out_of_it() {
        for found in [false, true] {
            let choice = decide_backends(true, Some(Backends::VULKAN), &library(found), not_probed);
            assert_eq!(choice, BackendChoice { backends: Some(Backends::VULKAN), dx12_off: None });
        }
    }

    #[test]
    fn a_missing_compiler_is_named_with_its_folder() {
        let text = missing().to_string();
        assert!(text.contains(DXC_LIBRARY) && text.ends_with(APP_FOLDER), "{text}");
        let text = Dx12Unavailable::NoGpu.to_string();
        assert!(text.contains(DXC_LIBRARY) && text.contains("shader model 6.0"), "{text}");
    }

    #[test]
    fn dxc_is_found_only_where_its_library_lies() {
        let dir = std::env::temp_dir().join(format!("dynamapper-dxc-choice-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(!DxcLibrary::in_folder(None).found());
        assert!(!DxcLibrary::in_folder(Some(dir.clone())).found());

        let library = dir.join(DXC_LIBRARY);
        std::fs::write(&library, b"").unwrap();
        let found = DxcLibrary::in_folder(Some(dir.clone()));
        std::fs::remove_dir_all(&dir).unwrap();
        match found.compiler() {
            Dx12Compiler::DynamicDxc { dxc_path } => assert_eq!(Path::new(&dxc_path), library),
            other => panic!("expected DXC from {}, got {other:?}", library.display()),
        }
    }
}
