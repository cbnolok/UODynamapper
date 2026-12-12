//! Gives back to the system the memory that the idle evictions of world data free (`world::IDLE_WORLD_DATA_TIMEOUT`)
//! and the memory a map switch frees, which the process allocator, mimalloc (`main.rs`), would keep resident.
//!
//! mimalloc 3.1.5 (libmimalloc-sys 0.1.44) purges the pages freed into its arenas once its purge delay (1 s) has
//! passed, checked whenever a page is freed. In a busy process the schedule loses an arena's pending purge after the
//! first one (mimalloc 3.7.0 notes "fix lost arena purges"), so freed pages stay resident until a forced collect.

use crate::app::background::{background_pool, Priority};
use crate::console_logger::{self, LogAbout, LogSev};
use crate::diagnostics::WorldmapRuntimeDiagnostics;
use crate::render::scene::SceneStateData;
use crate::render::statics::statics_collect::StaticArtCollectDebugState;
use crate::render::terrain::LCMesh;
use crate::settings::Settings;
use bevy::prelude::*;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

/// Set by an idle eviction that freed world data, and by a map switch once its view settled; the next check gives the
/// allocator's free pages back.
static WORLD_DATA_FREED: AtomicBool = AtomicBool::new(false);

/// Notes that an idle eviction freed world data.
pub fn note_world_data_freed() {
    WORLD_DATA_FREED.store(true, Ordering::Release);
}

/// The map the checks last saw, and whether the switch to it has yet to settle.
#[derive(Default)]
pub struct MapSwitchSettling {
    map_id: Option<u32>,
    settling: bool,
}

/// At each idle world data check, before `sys_return_freed_world_data`: once the view of the map switched to has
/// settled, notes what the switch freed (the map left, the loads' transient buffers), so that the same check gives it
/// back. Settled: the land chunk sync has nothing queued and every land chunk has its mesh, and the statics' last
/// collection, on that map, has every visible chunk built and every art page resident. The first map counts as a
/// switch too, for what the startup freed.
pub fn sys_note_settled_map_switch(
    scene: Res<SceneStateData>,
    land: Res<WorldmapRuntimeDiagnostics>,
    unbuilt_land: Query<(), (With<LCMesh>, Without<Mesh3d>)>,
    statics: Res<StaticArtCollectDebugState>,
    settings: Res<Settings>,
    mut switch: Local<MapSwitchSettling>,
) {
    let map_id = scene.map_id;
    if switch.map_id != Some(map_id) {
        *switch = MapSwitchSettling { map_id: Some(map_id), settling: true };
    }
    if !switch.settling {
        return;
    }
    let land_settled = land.map_id == map_id
        && land.live_chunks > 0
        && land.pending_spawns == 0
        && land.pending_despawns == 0
        && land.transition_target_scale.is_none()
        && unbuilt_land.is_empty();
    let statics_settled = !settings.world_rendering.enable_statics
        || statics.last.is_some_and(|stats| {
            stats.map_id == map_id && stats.pending_chunk_builds == 0 && stats.pending_pages == 0
        });
    if land_settled && statics_settled {
        switch.settling = false;
        note_world_data_freed();
    }
}

/// At each idle world data check (`world::IDLE_WORLD_DATA_CHECK_INTERVAL`) after one that freed world data or saw a
/// map switch settle: gives the allocator's free pages back to the system, on the background pool at idle priority.
/// It runs before the evictions, so it follows them by a check, after the static chunk builds' eviction job has run
/// too.
pub fn sys_return_freed_world_data() {
    if WORLD_DATA_FREED.swap(false, Ordering::AcqRel) {
        background_pool().spawn(Priority::Idle, "return freed memory", || {
            let started = Instant::now();
            return_free_pages();
            console_logger::one(LogSev::Info, LogAbout::Performance, &format!(
                "Gave the allocator's free pages back to the system in {} µs.", started.elapsed().as_micros()));
        }).detach();
    }
}

/// Purges now every mimalloc arena's free pages (for the whole process) and collects the calling thread's heap.
fn return_free_pages() {
    unsafe extern "C" {
        /// `void mi_collect(bool force)` of mimalloc.h, linked in with the global allocator.
        fn mi_collect(force: bool);
    }
    // SAFETY: mimalloc's collect is thread-safe and takes no pointers.
    unsafe { mi_collect(true) };
}

#[cfg(test)]
mod tests {
    /// mimalloc serves what libstd's own code allocates. Under `dynamic_linking` libstd is a shared library that
    /// allocates through malloc, so this holds only while mimalloc's `override` serves malloc too (`main.rs`).
    #[test]
    fn libstd_allocates_from_mimalloc() {
        unsafe extern "C" {
            /// `bool mi_is_in_heap_region(const void* p)` of mimalloc.h.
            fn mi_is_in_heap_region(p: *const std::ffi::c_void) -> bool;
        }
        // Allocated inside libstd (not generic, so not instantiated in this crate).
        let folder = std::env::current_dir().expect("the test has a current folder");
        let bytes = folder.as_os_str().as_encoded_bytes();
        // SAFETY: mimalloc only looks the address up.
        assert!(unsafe { mi_is_in_heap_region(bytes.as_ptr().cast()) },
            "libstd's allocation at {:p} is not mimalloc's", bytes.as_ptr());
    }
}
