#![cfg_attr(all(target_os = "linux", target_env = "gnu", panic = "abort"), no_main, no_std)]

#[path = "../entry.rs"]
mod entry;

entry::tool_main!("webmap-export-cli", "uocf_rt_cli", c"uot_cli_run_webmap_export_v1");
