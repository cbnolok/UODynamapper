# Agent notes: index

Which note answers which question. Open the one that fits, not all of them. The user pages are listed in
[docs/README.md](../README.md), what is left to do is in [TODO.md](../TODO.md), and traces of the original clients with
their scripts are in [client_research](../client_research/README.md). When you add, merge or delete a note, change its
line here in the same commit.

## Rules of the picture

- [STYLE_RULES](../dev_wiki/rendering/STYLE_RULES.md): what each render style must do, with source, code and test. Check here first.
- [LAND_TEXTURES_AND_TRANSITIONS](../dev_wiki/rendering/LAND_TEXTURES_AND_TRANSITIONS.md): which source draws a land id, what stands in for a missing one, which cells never blend.
- [DEPTH_SCALE_AND_KR_CLIENT](../dev_wiki/rendering/DEPTH_SCALE_AND_KR_CLIENT.md): what is drawn in front of what, how ties are settled, how the KR client differs.
- [PARTICLE_EFFECTS](../dev_wiki/rendering/PARTICLE_EFFECTS.md): which particle effects play and when, how they get into the frame, what they cost.
- [CLIENT_NIGHT_LIGHTING_AND_SHADOWS](../dev_wiki/rendering/CLIENT_NIGHT_LIGHTING_AND_SHADOWS.md): how the clients make the night, light sprites, static shadows, sun and roof cover, and how we do.
- [EC_WORLD_SPACE_UV_EVIDENCE_MAP](../dev_wiki/rendering/EC_WORLD_SPACE_UV_EVIDENCE_MAP.md): where an Enhanced texture's coordinates and role come from, and what counts as evidence.
- [shader_settings_audit](shader_settings_audit.md): which preset settings do nothing, or only under a condition, and how to measure one.
- [krlike_reference_tuning](krlike_reference_tuning.md): why KR-like's chroma knee and ambient have their values.

## Land and water

- [ec_original_water_code](ec_original_water_code.md): how the Enhanced Client composes water, terrain coverage and terrain-like items.
- [water_terrain_static_resolution](water_terrain_static_resolution.md): why wet land and water statics look like one surface, which statics take the land's style, which seams are painted.
- [ec_source_terrain_routing](ec_source_terrain_routing.md): which table maps a land id to an Enhanced material.
- [effect_visibility_validation](effect_visibility_validation.md): which image of a terrain material is a bump map, mask or colour, and why a land effect shows nothing.
- [terrain_transition_controls](terrain_transition_controls.md): what the two terrain transition settings do.
- [ec_static_ground_transitions](ec_static_ground_transitions.md): how ground patches laid as items fade into the land.
- [ec_liquid_bank_transitions](ec_liquid_bank_transitions.md): how liquids stop at a rising bank.
- [ec_terrain_filtering](ec_terrain_filtering.md): two traps with derivatives in the Enhanced land's shader.
- [ec_terrain_stack_cache](ec_terrain_stack_cache.md): how the sorted material list per chunk is cached, budgeted and kept coherent.
- [tile_metadata_atlas](tile_metadata_atlas.md): what the land shaders read past a map's edge, and how the page table works.

## Statics, lights, picking and cameras

- [ec_sprite_descriptor_geometry](ec_sprite_descriptor_geometry.md): where an Enhanced sprite's size, crop and position come from, and what replaces missing art.
- [tex_art_ec_trimming](../dev_wiki/rendering/tex_art_ec_trimming.md): how the packer trims Enhanced art and where the trim is kept.
- [static_height_calibration](static_height_calibration.md): how z and source pixels become screen pixels.
- [art_alpha_passes](art_alpha_passes.md): how sprites with soft edges are drawn in two passes, and why edges keep their colour.
- [effect_item_pictures](effect_item_pictures.md): what the falls, fires and swamps that the Enhanced Client shows by effects look like here, with the places and reasons behind each rule.
- [classic_static_translucency](classic_static_translucency.md): how strongly the Classic Client draws translucent art.
- [ec_hue_palette_conversion](ec_hue_palette_conversion.md): how the Enhanced Client hues a sprite, and which item shaders its data uses.
- [static_light_visibility](static_light_visibility.md): why a placed light does not show.
- [light_sprite_proposal](light_sprite_proposal.md): how the Enhanced and KR clients place and draw light sprites.
- [static_hover_geometry](static_hover_geometry.md): how the static under the pointer is found.
- [terrain_cursor_surface](terrain_cursor_surface.md): how the land cell and height under the pointer are found.
- [isometric_perspective_projection](isometric_perspective_projection.md): how the perspective camera keeps isometric art together.

## Mobiles and paperdolls

- [mobile_animation_motion](mobile_animation_motion.md): how animations are smoothed, paced, upscaled and sharpened, and what was rejected.
- [uddp_anim_format_requirements](uddp_anim_format_requirements.md): what the animation, gump and land packages must hold, and the user's decisions on them.
- [ec_frame_quantization](ec_frame_quantization.md): where the specks in Enhanced creature frames come from.
- [ec_creature_light](ec_creature_light.md): why the packer evens the light painted into Enhanced creatures, what was dropped, and its weak spots.
- [ec_paperdoll_robe_override](ec_paperdoll_robe_override.md): which garments are taken off under a robe, and why.

## Speed, memory and the engine

- [fps_and_cpu_targets](fps_and_cpu_targets.md): what the targets are and where each style stands. Read before performance work.
- [gpu_frame_profile](gpu_frame_profile.md): where GPU time goes, what was optimized, what was measured and turned down.
- [hidden_pixel_work](hidden_pixel_work.md): how hidden pixels and unseen tiles are avoided.
- [STATIC_ART_PERFORMANCE](../dev_wiki/rendering/STATIC_ART_PERFORMANCE.md): rules that keep the statics' per-frame systems cheap.
- [shader_compile_progress](shader_compile_progress.md): when shaders compile, and how to keep the land shader's registers low.
- [wgsl_loop_bounding_blocks_unrolling](wgsl_loop_bounding_blocks_unrolling.md): why a compute loop runs far below its speed.
- [bevy_pbr_overhead](bevy_pbr_overhead.md): why we keep Bevy's material pipeline.
- [engine_upgrade_gotchas](engine_upgrade_gotchas.md): what a Bevy, egui or WESL update breaks without a compile error.
- [map_switch](map_switch.md): what happens to loaded data on a map change, and when idle memory comes back.
- [wide_z_range_cost](wide_z_range_cost.md): what the 10-bit z of custom maps costs, and the cameras' depth ranges.
- [renderer_control_channel](renderer_control_channel.md): what the control socket's commands and replies mean, and where they mislead.
- [tool_runtime_boundary](tool_runtime_boundary.md): how the desktop launchers load the shared library, and when its interface version changes.

## Packages and compression

- [atlas_page_compression](atlas_page_compression.md): how atlas pages are stored and encoded, and which codecs were turned down.
- [bc7_anim_supercompression](bc7_anim_supercompression.md): how the animation pages are made smaller, and what reading them costs.
- [bc7_alpha_plane_search](bc7_alpha_plane_search.md): how the CPU encoder treats alpha and solid blocks, and which of its modes are broken.
- [bc7_rdo_optimization_notes](bc7_rdo_optimization_notes.md): which speed-ups of the rate-distortion pass did not work.
- [tex_aux_ec_coverage](tex_aux_ec_coverage.md): what `tex_aux_ec.uddp` holds, and which images the client itself lacks.
- [kr_sections_in_ec_packages](kr_sections_in_ec_packages.md): what the Kingdom Reborn sections hold, and how the packers tell a redrawn image from one compressed again.
- [PALETTE_SAFE_UPSCALING](../dev_wiki/rendering/PALETTE_SAFE_UPSCALING.md): how to enlarge Classic art when packing without new colours.

## Client files

- [cc_file_coverage](cc_file_coverage.md) and [ec_uop_coverage](ec_uop_coverage.md): what `uocf` reads and writes of each Classic file, and of each Enhanced and KR package.
- [cc_ec_shared_uop_formats](cc_ec_shared_uop_formats.md): which UOP files the two clients share, and where one parser is not enough.
- [classic_facet_difs](classic_facet_difs.md): which map, statics and dif files make up a facet in each edition.
- [ec_audio_formats](ec_audio_formats.md): what the audio files hold and how the clients pick them.
- [miles_playback_reference](miles_playback_reference.md): what playback must do to sound like the clients. Not built yet.

## Proposals and decided studies

- [2026-11-01-classic-map-writers](proposals/2026-11-01-classic-map-writers.md): how the Classic map, statics and dif files are laid out, and what our writers keep.
- [2026-11-01-mobile-anim-codec](proposals/2026-11-01-mobile-anim-codec.md): what each way of storing animations costs. Read before trying another codec.
- [2026-11-01-web-map-export](proposals/2026-11-01-web-map-export.md): how a facet becomes a Leaflet tile pyramid, and why neighbouring frames match.
- [2026-12-23-effects-storage-format](proposals/2026-12-23-effects-storage-format.md): why the particle effects keep their storage format, and what would reopen that.
- [fsr-upscaling](proposals/fsr-upscaling/README.md): the FSR 1.0 land sampler, kept but not wired.
