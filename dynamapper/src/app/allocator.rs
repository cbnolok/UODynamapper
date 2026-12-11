//! Gives back to the system the memory that the idle evictions of world data free (`world::IDLE_WORLD_DATA_TIMEOUT`),
//! which the process allocator (`main.rs`) would keep resident.
//!
//! mimalloc 3.1.5 (libmimalloc-sys 0.1.44) purges the pages freed into its arenas once its purge delay (1 s) has
//! passed, checked whenever a page is freed. In a busy process the schedule loses an arena's pending purge after the
//! first one (mimalloc 3.7.0 notes "fix lost arena purges"), so freed pages stay resident until a forced collect.
//! glibc's allocator, in the builds with `bevy_development_opts`, gives back by itself only the top of its heaps.

use crate::app::background::{background_pool, Priority};
use crate::console_logger::{self, LogAbout, LogSev};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

/// Set by an idle eviction that freed world data; the next check gives the allocator's free pages back.
static WORLD_DATA_FREED: AtomicBool = AtomicBool::new(false);

/// Notes that an idle eviction freed world data.
pub fn note_world_data_freed() {
    WORLD_DATA_FREED.store(true, Ordering::Release);
}

/// At each idle world data check (`world::IDLE_WORLD_DATA_CHECK_INTERVAL`) after one that freed world data: gives the
/// allocator's free pages back to the system, on the background pool at idle priority. It runs before the evictions,
/// so it follows them by a check, after the static chunk builds' eviction job has run too.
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
#[cfg(not(feature = "bevy_development_opts"))]
fn return_free_pages() {
    unsafe extern "C" {
        /// `void mi_collect(bool force)` of mimalloc.h, linked in with the global allocator.
        fn mi_collect(force: bool);
    }
    // SAFETY: mimalloc's collect is thread-safe and takes no pointers.
    unsafe { mi_collect(true) };
}

/// Gives back the free pages of every glibc arena, not only the top of each heap.
#[cfg(all(feature = "bevy_development_opts", target_os = "linux", target_env = "gnu"))]
fn return_free_pages() {
    unsafe extern "C" {
        /// `int malloc_trim(size_t pad)` of glibc's malloc.h.
        fn malloc_trim(pad: usize) -> std::ffi::c_int;
    }
    // SAFETY: malloc_trim is thread-safe and takes no pointers.
    unsafe { malloc_trim(0) };
}

#[cfg(all(feature = "bevy_development_opts", not(all(target_os = "linux", target_env = "gnu"))))]
fn return_free_pages() {}
