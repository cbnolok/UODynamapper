# Static art: rules for the per-frame systems

What keeps the statics cheap on the CPU while nothing changes. Follow these when you change the collection
(`dynamapper/src/render/statics/statics_collect.rs`), the draw batches (`statics_draw.rs`) or a system that feeds them.
Measured costs are in [fps_and_cpu_targets.md](../../agent_notes/fps_and_cpu_targets.md#the-cpu-at-the-cap).

1. **An unchanged frame returns from the cache and leaves its outputs untouched.** `StaticChunkRenderCache` keeps what each
   chunk built. Prove first that the visible chunks, the settings or the resident pages changed; only then clear and fill
   an output. Writing an equal value through `ResMut` still marks it changed and wakes every system downstream.
2. **Cache the misses too.** Many tiles share one graphic, so a graphic without an EC mapping is looked up as often as one
   with it (`StaticSurfaceLikeResolutionCache`).
3. **No package parsing and no decompression in a per-frame system.** Decode small shared payloads once at load and borrow
   them, as `HuesPackage::texture_bytes()` does; `read_texture_bytes()` copies them. Large texture collections go
   through a page cache.
4. **An effect that changes by the frame never touches the instances.** The animated items show how: an instance names its
   animation, and `sys_write_item_frames` (`item_frames.rs`) writes the frame shown to one small buffer the shaders read.
   A light that changes rebuilds statics only with `enable_static_art_local_lights`, which bakes lights into them on the
   CPU and is off by default.
5. **Compare before issuing entity commands.** `StaticBatchEntitySyncState` holds a signature of the wanted batches, and
   an equal one returns before any map is built.
6. **An optional feature needs two gates:** its package is not loaded by default, and its systems do nothing while it is
   off. Bevy's `WireframePlugin` shows why: with `WireframeConfig.global = false` it still extracts, specializes and
   queues, so `app.rs` adds it only when `map_render_wireframe` is on at startup.

To check a change, watch the path counters of `StaticArtCollectDebugState`, logged at `DebugVerbose`. A still camera
counts up `complete_fast_path`, or `incomplete_wait_fast_path` while pages load; `slow_rebuild` with large copied instance counts
means that something marks its input changed every frame.
