//! The GPU backends the app and the tools run on, and the adapter of the tools. On Windows, DirectX 12 compiles its
//! shaders only with Microsoft's DXC, from [`DXC_LIBRARY`] beside the program, which every Windows package carries
//! beside the app and beside the tool launchers: where the library is missing, DirectX 12 is off ([`decide_backends`]),
//! and [`backend_options`] gives wgpu no other compiler, so `WGPU_DX12_COMPILER` can't pick FXC. Among the adapters
//! left, [`preferred_adapter`] takes the kind of device wgpu would take, and for the same kind Vulkan first
//! ([`adapter_rank`]).
//!
//! The app (dynamapper) gives Bevy the backends and the compiler, and probes DirectX 12 when `WGPU_BACKEND` asks for
//! it; it leaves the adapter to wgpu's own request, which already puts Vulkan first for the same kind of device. The
//! GUI tools (`uot-gui`) and the compute device of the tools (`uot-gpu-compute`) pick theirs with
//! [`preferred_adapter`].
use std::fmt;
use std::path::{Path, PathBuf};
use wgpu::{Backend, BackendOptions, Backends, DeviceType, Dx12Compiler, PowerPreference};

/// The library of Microsoft's DirectX shader compiler (DXC), which every Windows package puts beside the app and
/// beside the tool launchers.
pub const DXC_LIBRARY: &str = "dxcompiler.dll";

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

/// The backends for wgpu, and whether DirectX 12 is off where it could have run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackendChoice {
    /// `None` leaves the caller's own choice (Bevy's and egui's: `WGPU_BACKEND`, else their default set).
    pub backends: Option<Backends>,
    pub dx12_off: Option<Dx12Off>,
}

/// The backends for wgpu. Away from Windows nothing changes. On Windows the base set is `requested` (`WGPU_BACKEND`),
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

/// The backend options of a wgpu instance: wgpu's own, from the environment, but with DirectX 12's shader compiler
/// always DXC from `dxc` ([`DxcLibrary::compiler`]), so `WGPU_DX12_COMPILER` can't pick FXC or a DXC from elsewhere.
pub fn backend_options(dxc: &DxcLibrary) -> BackendOptions {
    let mut options = BackendOptions::from_env_or_default();
    options.dx12.shader_compiler = dxc.compiler();
    options
}

/// The kinds of device, the preferred first, for [`PowerPreference::HighPerformance`]: wgpu-core 30's order
/// (`get_order` in `Instance::request_adapter`, wgpu-core-30.0.1/src/instance.rs, which gives each kind its place
/// here plus one). A real GPU first, then `Other` (which may be an API that tells no kind, such as OpenGL), then a
/// virtual GPU, then a software one.
const HIGH_PERFORMANCE_DEVICE_ORDER: [DeviceType; 5] =
    [DeviceType::DiscreteGpu, DeviceType::IntegratedGpu, DeviceType::Other, DeviceType::VirtualGpu, DeviceType::Cpu];

/// The kinds of device, the preferred first, for [`PowerPreference::LowPower`]: wgpu-core 30's order, as above, with
/// the integrated GPU before the discrete one.
const LOW_POWER_DEVICE_ORDER: [DeviceType; 5] =
    [DeviceType::IntegratedGpu, DeviceType::DiscreteGpu, DeviceType::Other, DeviceType::VirtualGpu, DeviceType::Cpu];

/// Every kind of device's place for [`PowerPreference::None`]: wgpu-core then leaves the adapters in the order it
/// found them, so the kind does not count.
const UNSORTED_DEVICE_PLACE: usize = 0;

/// The backends, the preferred first, among adapters of the same rank of device; any other backend comes after them.
const BACKEND_ORDER: [Backend; 4] = [Backend::Vulkan, Backend::Metal, Backend::Dx12, Backend::Gl];

/// Where an adapter stands among others: the lower, the more preferred. Its kind of device comes first, then its
/// backend.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct AdapterRank {
    /// The kind of device's place in wgpu's order for the power preference.
    device: usize,
    /// The backend's place in [`BACKEND_ORDER`].
    backend: usize,
}

/// The place of `item` in `order`, or after every item of it.
fn place<T: PartialEq>(order: &[T], item: &T) -> usize {
    order.iter().position(|candidate| candidate == item).unwrap_or(order.len())
}

/// The rank of an adapter of `device_type` through `backend`, when the adapter wanted is `power_preference`'s. The
/// kind of device is ranked as wgpu-core 30 sorts it, so a software Vulkan adapter does not come before a real DirectX
/// 12 GPU; for the same kind, Vulkan comes first, then Metal, DirectX 12 and OpenGL.
pub fn adapter_rank(device_type: DeviceType, backend: Backend, power_preference: PowerPreference) -> AdapterRank {
    let device = match power_preference {
        PowerPreference::HighPerformance => place(&HIGH_PERFORMANCE_DEVICE_ORDER, &device_type),
        PowerPreference::LowPower => place(&LOW_POWER_DEVICE_ORDER, &device_type),
        PowerPreference::None => UNSORTED_DEVICE_PLACE,
    };
    AdapterRank { device, backend: place(&BACKEND_ORDER, &backend) }
}

/// The adapter of `adapters` with the lowest [`adapter_rank`] among those `accept` takes, the first of equals; `None`
/// when `accept` takes none. With [`PowerPreference::None`] the kind of device does not count, as in wgpu-core, so a
/// software Vulkan adapter comes before a DirectX 12 GPU.
pub fn preferred_adapter(
    adapters: &[wgpu::Adapter],
    power_preference: PowerPreference,
    accept: impl Fn(&wgpu::Adapter) -> bool,
) -> Option<wgpu::Adapter> {
    adapters
        .iter()
        .filter(|adapter| accept(adapter))
        .min_by_key(|adapter| {
            let info = adapter.get_info();
            adapter_rank(info.device_type, info.backend, power_preference)
        })
        .cloned()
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

    /// Every kind of device, in the order wgpu declares them.
    const KINDS_OF_DEVICE: [DeviceType; 5] = [
        DeviceType::Other,
        DeviceType::IntegratedGpu,
        DeviceType::DiscreteGpu,
        DeviceType::VirtualGpu,
        DeviceType::Cpu,
    ];
    const POWER_PREFERENCES: [PowerPreference; 3] =
        [PowerPreference::HighPerformance, PowerPreference::LowPower, PowerPreference::None];

    #[test]
    fn the_backend_options_compile_directx_12_with_dxc_from_its_library() {
        match backend_options(&library(true)).dx12.shader_compiler {
            Dx12Compiler::DynamicDxc { dxc_path } => assert_eq!(dxc_path, format!("{APP_FOLDER}/{DXC_LIBRARY}")),
            other => panic!("expected DXC from {APP_FOLDER}, got {other:?}"),
        }
    }

    #[test]
    fn vulkan_comes_before_directx_12_on_the_same_kind_of_device() {
        for power_preference in POWER_PREFERENCES {
            for kind in KINDS_OF_DEVICE {
                let rank = |backend| adapter_rank(kind, backend, power_preference);
                assert!(rank(Backend::Vulkan) < rank(Backend::Dx12), "{kind:?}, {power_preference:?}");
                assert!(rank(Backend::Vulkan) < rank(Backend::Metal), "{kind:?}, {power_preference:?}");
            }
        }
    }

    #[test]
    fn a_directx_12_gpu_comes_before_a_software_vulkan_adapter() {
        for power_preference in [PowerPreference::HighPerformance, PowerPreference::LowPower] {
            let software_vulkan = adapter_rank(DeviceType::Cpu, Backend::Vulkan, power_preference);
            for gpu in [DeviceType::DiscreteGpu, DeviceType::IntegratedGpu] {
                let directx_12 = adapter_rank(gpu, Backend::Dx12, power_preference);
                assert!(directx_12 < software_vulkan, "{gpu:?}, {power_preference:?}");
            }
        }
    }

    #[test]
    fn opengl_comes_last_of_the_known_backends_and_the_others_after_it() {
        for kind in KINDS_OF_DEVICE {
            let rank = |backend| adapter_rank(kind, backend, PowerPreference::HighPerformance);
            for known in [Backend::Vulkan, Backend::Metal, Backend::Dx12] {
                assert!(rank(known) < rank(Backend::Gl), "{known:?} on {kind:?}");
            }
            for other in [Backend::BrowserWebGpu, Backend::Noop] {
                assert!(rank(Backend::Gl) < rank(other), "{other:?} on {kind:?}");
            }
        }
    }

    #[test]
    fn the_kinds_of_device_rank_as_wgpu_sorts_them() {
        let sorted = |power_preference| {
            let mut kinds = KINDS_OF_DEVICE;
            kinds.sort_by_key(|&kind| adapter_rank(kind, Backend::Vulkan, power_preference));
            kinds
        };
        // wgpu-core-30.0.1's `get_order` (src/instance.rs), copied, so a wrong order constant above fails here.
        let wgpu_core_order = |kind, prefer_integrated_gpu| match kind {
            DeviceType::DiscreteGpu if prefer_integrated_gpu => 2,
            DeviceType::IntegratedGpu if prefer_integrated_gpu => 1,
            DeviceType::DiscreteGpu => 1,
            DeviceType::IntegratedGpu => 2,
            DeviceType::Other => 3,
            DeviceType::VirtualGpu => 4,
            DeviceType::Cpu => 5,
        };
        let sorted_by_wgpu = |prefer_integrated_gpu| {
            let mut kinds = KINDS_OF_DEVICE;
            kinds.sort_by_key(|&kind| wgpu_core_order(kind, prefer_integrated_gpu));
            kinds
        };
        assert_eq!(sorted(PowerPreference::HighPerformance), sorted_by_wgpu(false));
        let low_power = sorted(PowerPreference::LowPower);
        assert_eq!(low_power, sorted_by_wgpu(true));
        assert_eq!(low_power[..2], [DeviceType::IntegratedGpu, DeviceType::DiscreteGpu]);
        // Without a power preference wgpu doesn't sort them: only the backend counts.
        assert!(
            adapter_rank(DeviceType::Cpu, Backend::Vulkan, PowerPreference::None)
                < adapter_rank(DeviceType::DiscreteGpu, Backend::Dx12, PowerPreference::None)
        );
    }
}
