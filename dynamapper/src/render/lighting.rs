//! Lighting: the static lights and the client light sprites, what covers a light, the light scene they draw into,
//! the client night composite, the item light scales and the light id sprites. Bevy's own lights are not used.

pub mod static_lights;
pub mod client_light_sprites;
pub mod light_cover;
pub(crate) mod light_scene;
pub(crate) mod light_sprite_draw;
pub mod client_night;
pub mod light_scale;
pub mod light_id_sprites;

#[cfg(test)]
mod light_scene_tests;
