#![cfg_attr(all(target_os = "linux", target_env = "gnu", panic = "abort"), no_main, no_std)]

#[path = "../entry.rs"]
mod entry;

entry::tool_main!("uoppackage-cli", "uocf_rt_cli", c"uot_cli_run_uoppackage_v1");
