//! Use the platform C entry point for optimized GNU/Linux launchers.

#[cfg(all(target_os = "linux", target_env = "gnu", panic = "abort"))]
#[path = "linux.rs"]
pub(crate) mod linux;

macro_rules! tool_main {
    ($tool:literal, $runtime:literal, $entry:literal) => {
        $crate::entry::tool_main!($tool, $runtime, $entry, launch);
    };
    // A GUI tool passes `launch_gui`, and its file starts with `#![windows_subsystem = "windows"]`.
    ($tool:literal, $runtime:literal, $entry:literal, $launch:ident) => {
        #[cfg(all(target_os = "linux", target_env = "gnu", panic = "abort"))]
        #[unsafe(no_mangle)]
        pub extern "C" fn main() -> core::ffi::c_int {
            $crate::entry::linux::launch($tool, concat!("lib", $runtime, ".so\0").as_bytes(), $entry)
        }

        #[cfg(not(all(target_os = "linux", target_env = "gnu", panic = "abort")))]
        fn main() {
            uot_tool_launcher::$launch($tool, $runtime, $entry);
        }
    };
}

pub(crate) use tool_main;
