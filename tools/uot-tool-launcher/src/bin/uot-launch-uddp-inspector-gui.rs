#![cfg_attr(all(target_os = "linux", target_env = "gnu", panic = "abort"), no_main, no_std)]

#[path = "../entry.rs"]
mod entry;

entry::tool_main!("uddp-inspector-gui", "uocf_rt_gui", c"uot_gui_run_uddp_inspector_v1");
