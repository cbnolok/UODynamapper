// ============================================================================
// art::item_frames - The frames of the animated items (item_frames.rs): the statics' instances as they are drawn, an
// animated item's with the frame its record of `item_frames` holds.
// ============================================================================

import package::shaders::world::art::art_bindings::{SpriteInstance, instances, item_frames};

// The number of the atlas layer in an instance's layer, and above it, up to the Enhanced atlas's bit
// (art/atlas_pages.wesl), the record of its animation + 1, 0 for none (item_frames.rs `item_record_bits`; keep in
// sync).
const ITEM_RECORD_SHIFT: u32 = 12u;
const ITEM_RECORD_BITS: u32 = 19u;
// The layer of a record that holds no frame: its statics are drawn as they are (item_frames.rs; keep in sync).
const ITEM_FRAME_AS_IS: u32 = 0xffffffffu;
// Set on is_wet_flags of an instance drawn with a frame of its animation: its water moves by its frames, not by the
// water animation. A bit static_batches.rs `SpriteInstance::is_wet_flags` leaves free.
const STATIC_FLAG_PLAYS_FRAMES: u32 = 1u << 29u;

// The static instance `index`, as every pass that draws the statics takes it.
@if(!MOBILE_FRAMES)
fn static_instance(index: u32) -> SpriteInstance {
    var sprite = instances[index];
    let record = extractBits(sprite.layer, ITEM_RECORD_SHIFT, ITEM_RECORD_BITS);
    sprite.layer = insertBits(sprite.layer, 0u, ITEM_RECORD_SHIFT, ITEM_RECORD_BITS);
    if (record != 0u) {
        let frame = item_frames[record - 1u];
        if (frame.layer != ITEM_FRAME_AS_IS) {
            sprite.layer = frame.layer;
            sprite.art_stats = frame.art_stats;
            sprite.material_item_id = frame.material_item_id;
            sprite.texture_stretch = frame.texture_stretch;
            sprite.uv_min = frame.uv_min;
            sprite.uv_max = frame.uv_max;
            sprite.local_min = frame.local_min;
            sprite.local_max = frame.local_max;
            sprite.is_wet_flags |= STATIC_FLAG_PLAYS_FRAMES;
        }
    }
    return sprite;
}
