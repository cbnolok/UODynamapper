# User Troubleshooting Guide

Welcome to UODynamapper! This guide is designed to help you resolve common issues when running the client for the first time.

---

## 1. Startup & File Issues

### Symptom: "Error: Too many open files" (Linux Only)
- **Error message**: `Failed to create file watcher from path ... Error { kind: Io(Os { code: 24, ... message: "Too many open files" }) }`
- **Cause**: The application is attempting to monitor too many files (hot-reloading) and has hit the Linux `inotify` limit.
- **Impact**: The application can continue running, but asset hot-reloading is disabled for that run.
- **Fix**: Increase the `max_user_instances` limit by running the following command in your terminal:
  ```bash
  su -c "echo 256 > /proc/sys/fs/inotify/max_user_instances"
  ```

### Symptom: DirectX 12 can't be enabled, or the GPU is missing (Windows Only)
- **Cause**: On Windows the app picks Vulkan first when the GPU has a Vulkan driver. It runs DirectX 12 when the
  environment variable `WGPU_BACKEND` is `dx12`, or when Vulkan has no driver. DirectX 12 needs Microsoft's shader
  compiler, `dxcompiler.dll`, beside `dynamapper.exe` (the Windows packages carry it), and a GPU driver with shader
  model 6.0 or newer.
- **Impact**: When DirectX 12 was asked for and can't be enabled, the app says why (in a box, or in the terminal that
  started it) and uses Vulkan. When Vulkan finds no GPU either, it says that no GPU can be used, and why, and stops.
- **Fix**: Put back `dxcompiler.dll` from the release package beside `dynamapper.exe`, update the GPU driver, or unset
  `WGPU_BACKEND`.
- **The tools**: the GUI tools, and the tools that encode on the GPU, need `dxcompiler.dll` for DirectX 12 too: the one
  in the `bin/` folder of the tools package, beside the tool launchers. Without it they use Vulkan.

---

## 2. Reporting a Bug (no feature requests for now)
If your issue isn't listed here, please provide the following when reporting a bug:
1. Your Operating System (Windows/Linux/OSX).
2. Your GPU model (e.g., NVIDIA RTX 3060).
3. The content of the `logs/log.txt` file after the crash.
