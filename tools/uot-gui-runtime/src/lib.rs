//! Private entry points for the GUI release launchers, called on the process's main thread.

use std::ffi::c_int;
use uot_tool_launcher::runtime::run_tool;

#[unsafe(no_mangle)]
pub extern "C" fn uot_gui_run_udd_conv_v1() -> c_int {
    run_tool(|| udd_conv_gui::run_with_effects_packer(udd_conv_cli::effects_job::pack_effects_in_runtime))
}

#[unsafe(no_mangle)]
pub extern "C" fn uot_gui_run_uddp_inspector_v1() -> c_int {
    run_tool(uddp_inspector_gui::run)
}

#[unsafe(no_mangle)]
pub extern "C" fn uot_gui_run_uocf_editor_v1() -> c_int {
    run_tool(uocf_editor_gui::run)
}

#[unsafe(no_mangle)]
pub extern "C" fn uot_gui_run_uo_client_patcher_v1() -> c_int {
    run_tool(uo_client_patcher_gui::run)
}

#[unsafe(no_mangle)]
pub extern "C" fn uot_gui_run_uop_dict_populator_v1() -> c_int {
    run_tool(uop_dict_populator_gui::run)
}
