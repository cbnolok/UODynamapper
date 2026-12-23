//! GPU compute on plain wgpu, with no app or package format around it: the RIFE frame interpolation network
//! ([`rife`]), the SPAN upscaler ([`upscale`]), the BC1/BC7 block encoder of frames ([`block_encode`]), and the
//! measurement of a walk cycle's stride with RIFE's flow ([`strides`]), and RIFE in-betweens of a clip's plain RGBA
//! frames ([`in_betweens`]), and the BC7 and BC1 encode ([`page_encode`]) and RDO ([`bc7_rdo`]) of texture pages, and
//! the statistics and shrunk levels of an atlas's sprites ([`sprite_stats`]), and the blurred copies of its repeating
//! textures ([`tile_levels`]). Dynamapper runs the networks, the sprite statistics and the copies on its own device;
//! the udd tools measure the strides of the animation packages, preview the in-betweens and encode and RDO the
//! packages' pages on a device of their own. [`warm_up`] compiles the networks' pipelines ahead of use (the block
//! encoder and the RDO compile on their own). Shaders are embedded. The model weights are loaded from the bundled
//! safetensors files when each model is initialized.

pub mod bc7_rdo;
pub mod block_encode;
pub mod frame_upscales;
pub mod in_betweens;
mod model_files;
pub mod page_encode;
pub mod rife;
pub mod sprite_stats;
pub mod strides;
pub mod tile_levels;
pub mod upscale;
pub mod warm_up;

pub use warm_up::{warm_up, warm_up_compiles, PipelineCompile, WarmPipelines};

use color_eyre::eyre::{self, WrapErr};
use uot_wgpu_backends::{backend_options, decide_backends, preferred_adapter, DxcLibrary};

/// A device of a tool's own, and its queue.
pub(crate) struct Gpu {
    pub(crate) device: wgpu::Device,
    pub(crate) queue: wgpu::Queue,
}

/// A device of the preferred adapter ([`own_device_and_units`]), and the adapter's description.
pub(crate) fn own_device() -> eyre::Result<(Gpu, String)> {
    own_device_and_units().map(|(gpu, adapter, _)| (gpu, adapter))
}

/// A device of the preferred adapter, with the matrix units' features when it has them, the adapter's description,
/// and where the networks' convolutions run on it. The adapter is the most powerful kind of device, Vulkan first for
/// the same kind ([`preferred_adapter`]); on Windows DirectX 12 compiles only with DXC beside the program, and is off
/// without it ([`decide_backends`], with no box: this runs in the CLIs and the GUIs alike).
pub(crate) fn own_device_and_units() -> eyre::Result<(Gpu, String, ConvUnits)> {
    pollster::block_on(async {
        let dxc = DxcLibrary::beside_app();
        let backends = decide_backends(cfg!(target_os = "windows"), wgpu::Backends::from_env(), &dxc, || true)
            .backends
            .or_else(wgpu::Backends::from_env)
            .unwrap_or(wgpu::Backends::all());
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends,
            backend_options: backend_options(&dxc),
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let adapters = instance.enumerate_adapters(backends).await;
        let adapter = preferred_adapter(&adapters, wgpu::PowerPreference::HighPerformance, |_| true)
            .ok_or_else(|| eyre::eyre!("no GPU adapter"))?;
        let info = adapter.get_info();
        let adapter_name = format!("{} ({:?}, {})", info.name, info.backend, info.driver_info);
        let (device, queue) = adapter.request_device(&wgpu::DeviceDescriptor {
            required_features: adapter.features() & ConvUnits::MATRIX_FEATURES,
            required_limits: adapter.limits(),
            // SAFETY: the cooperative matrices are a wgpu experimental feature; the networks use them only where
            // ConvUnits::of finds the product they need supported.
            experimental_features: unsafe { wgpu::ExperimentalFeatures::enabled() },
            ..Default::default()
        }).await.wrap_err("no GPU device")?;
        let units = ConvUnits::of(&adapter, &device);
        Ok((Gpu { device, queue }, adapter_name, units))
    })
}

/// Where a frame lies in a source texture array (an atlas): its layer, and its texels on the layer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SourceRect {
    pub layer: u32,
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// Where the networks' convolutions do their multiply-adds.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ConvUnits {
    /// The shader cores, in f32: any device.
    ShaderCores,
    /// The matrix units: 16x16x16 products of fp16 matrices into f32 sums (wgpu's experimental cooperative
    /// matrices: AMD's WMMA on RDNA 3, NVIDIA's tensor cores). Only SPAN uses them: on a Radeon 880M it runs 1.4 to 2
    /// times as fast, within 0.3/255 of PyTorch's colour instead of 0.2/255
    /// (docs/agent_notes/mobile_animation_motion.md).
    Matrix,
}

impl ConvUnits {
    /// The features a device needs for [`ConvUnits::Matrix`], besides wgpu's experimental features enabled.
    pub const MATRIX_FEATURES: wgpu::Features = wgpu::Features::SHADER_F16.union(wgpu::Features::SUBGROUP)
        .union(wgpu::Features::EXPERIMENTAL_COOPERATIVE_MATRIX);

    /// The matrix units when `device` (of `adapter`) has [`ConvUnits::MATRIX_FEATURES`] and the adapter multiplies
    /// 16x16x16 fp16 matrices into f32 sums; the shader cores otherwise.
    pub fn of(adapter: &wgpu::Adapter, device: &wgpu::Device) -> Self {
        use wgpu::CooperativeScalarType::{F16, F32};
        let product = adapter.cooperative_matrix_properties().into_iter().any(|properties| {
            (properties.m_size, properties.n_size, properties.k_size) == (MATRIX_SIDE, MATRIX_SIDE, MATRIX_SIDE)
                && properties.ab_type == F16 && properties.cr_type == F32
        });
        if device.features().contains(Self::MATRIX_FEATURES) && product { Self::Matrix } else { Self::ShaderCores }
    }
}

/// The side of the matrix units' matrices the networks use.
pub(crate) const MATRIX_SIDE: u32 = 16;

/// The extensions a shader on the matrix units declares, ahead of everything else in its source.
pub(crate) const MATRIX_EXTENSIONS: &str = "enable f16;\nenable wgpu_cooperative_matrix;\n";

/// Compiles a compute shader of the networks (RIFE, the upscaler) without the loop counters naga adds by default to
/// end infinite loops: they keep the driver from unrolling the convolutions' constant loops, which turns each
/// multiply-add into a counter update and a branch and makes the networks several times slower
/// (docs/agent_notes/wgsl_loop_bounding_blocks_unrolling.md). The bounds checks stay.
///
/// # Safety
///
/// Every loop in `source` must end: each runs to a compile-time constant or to a uniform's value, counting up by a
/// positive step.
pub unsafe fn network_shader_module(device: &wgpu::Device, label: &str, source: String) -> wgpu::ShaderModule {
    #[cfg(test)]
    let source = test_poison::apply(source);
    let descriptor = wgpu::ShaderModuleDescriptor { label: Some(label), source: wgpu::ShaderSource::Wgsl(source.into()) };
    let checks = wgpu::ShaderRuntimeChecks { force_loop_bounding: false, ..wgpu::ShaderRuntimeChecks::checked() };
    // SAFETY: the caller guarantees every loop ends, which is all the loop bounding protects against.
    unsafe { device.create_shader_module_trusted(descriptor, checks) }
}

/// The GPU tests' wait for a device and readback of a buffer.
#[cfg(test)]
mod test_readback {
    use std::time::Duration;

    /// As long as the page encoder and the RDO wait: on CI's Windows runner, without a GPU, WARP compiles a shader
    /// during the poll, seen to take over 60 s.
    pub(crate) const POLL_TIMEOUT: Duration = Duration::from_secs(600);

    /// Waits for the device's work; a timeout is reported at the caller's line.
    #[track_caller]
    pub(crate) fn wait(device: &wgpu::Device) {
        device.poll(wgpu::PollType::Wait { submission_index: None, timeout: Some(POLL_TIMEOUT) })
            .expect("wait for the GPU");
    }

    /// The contents of `buffer`, a readback; a failure is reported at the caller's line. The map callback only passes
    /// its result on: a test that fails with the map pending (a wait that times out) drops the buffer as it unwinds,
    /// which calls the callback with an error, and a panic there would abort the test binary and lose the output of
    /// all its tests.
    #[track_caller]
    pub(crate) fn read_back<T: bytemuck::Pod>(device: &wgpu::Device, buffer: &wgpu::Buffer) -> Vec<T> {
        let slice = buffer.slice(..);
        let (sender, receiver) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |result| {
            let _ = sender.send(result);
        });
        wait(device);
        receiver.recv().expect("the readback's map callback was dropped").expect("map the readback");
        let values = bytemuck::cast_slice(&slice.get_mapped_range().expect("read the readback")).to_vec();
        buffer.unmap();
        values
    }
}

/// Poisoned workgroup memory, for the GPU tests that the shaders compiled without zeroing it write every element
/// before they read it: a shader that does gives the same output with the poison as without.
#[cfg(test)]
mod test_poison {
    use std::cell::Cell;

    /// The bits of a NaN.
    const POISON: u32 = u32::MAX;
    /// What precedes the name of a thread's index among an entry point's arguments.
    const THREAD_ARGUMENT: &str = "@builtin(local_invocation_index) ";

    thread_local! {
        static POISONED: Cell<bool> = const { Cell::new(false) };
    }

    /// Runs `make`, whose shaders ([`crate::network_shader_module`]) start by filling their workgroup memory with
    /// NaNs.
    pub(crate) fn poisoned<T>(make: impl FnOnce() -> T) -> T {
        POISONED.set(true);
        let made = make();
        POISONED.set(false);
        made
    }

    /// `source` as it is or, inside [`poisoned`], with its workgroup variables filled at the start of the entry point
    /// that uses them: the one that takes the thread's index.
    pub(super) fn apply(source: String) -> String {
        if !POISONED.get() {
            return source;
        }
        let fills: String = source.lines().filter_map(|line| line.strip_prefix("var<workgroup> ")).map(fill).collect();
        if fills.is_empty() {
            return source;
        }
        let (before, entry) = source.split_once(THREAD_ARGUMENT).expect("an entry point with the thread's index");
        let (arguments, body) = entry.split_once("{\n").expect("the entry point's body");
        assert!(!body.contains(THREAD_ARGUMENT), "one entry point uses the workgroup memory");
        let (thread, _) = arguments.split_once(':').expect("the thread's index");
        // The bits go through a variable: WGSL refuses a constant NaN.
        format!("{before}{THREAD_ARGUMENT}{arguments}{{\nvar poison = {POISON}u;\nif ({thread} == 0u) {{\n{fills}}}\n\
            workgroupBarrier();\n{body}")
    }

    /// The statement that fills the workgroup variable of `declaration`, "name: type;".
    fn fill(declaration: &str) -> String {
        let (name, kind) = declaration.trim_end_matches(';').split_once(": ").expect("a workgroup variable's type");
        let (element, count) = kind.strip_prefix("array<").and_then(|array| array.strip_suffix('>'))
            .and_then(|array| array.rsplit_once(", ")).expect("an array's element type and count");
        let value = match element {
            "f32" => "bitcast<f32>(poison)",
            "vec4<f32>" => "vec4<f32>(bitcast<f32>(poison))",
            _ => panic!("no poison for {name}: {kind}"),
        };
        format!("for (var at = 0u; at < {count}; at++) {{ {name}[at] = {value}; }}\n")
    }
}
