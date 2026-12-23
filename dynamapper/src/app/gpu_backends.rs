//! The GPU backends the app lets Bevy choose from, decided by [`decide_backends`]. On Windows, DirectX 12 compiles its
//! shaders only with Microsoft's DXC, from [`DXC_LIBRARY`](uot_wgpu_backends::DXC_LIBRARY) beside the app, which
//! every Windows package carries. Where the library is missing, or where `WGPU_BACKEND` asks for DirectX 12 and no
//! GPU can be used through it, DirectX 12 is off and the app uses Vulkan. When no backend is left with a GPU, the app
//! stops before it is built, with an error that says why, instead of Bevy's panic.
//!
//! wgpu sorts the adapters it finds by device type with a stable sort, and Vulkan's come before DirectX 12's: on
//! Windows DirectX 12 runs only when Vulkan has no GPU, or when `WGPU_BACKEND` names `dx12` without `vulkan`. So
//! only that request is probed, and a normal start costs nothing more.
use super::APP_TITLE;
use bevy::log::{error, info, warn};
use uot_wgpu_backends::{decide_backends, DxcLibrary, NoticeLevel};
use wgpu::{Backends, Dx12Compiler};

/// The exit code of a start where no backend finds a GPU.
pub const NO_GPU_EXIT_CODE: u8 = 3;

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
