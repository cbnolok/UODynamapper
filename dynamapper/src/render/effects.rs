//! The Enhanced client's particle effects, over the tonemapped frame. What an entry of `effects_ec.uddp` plays and how
//! it looks is effect-player's and particle-sim's (`lib/ec-effects`); here the package is loaded once its effects are
//! wanted (`load`), with what the items of the map play (`items`), its textures become texture arrays (`textures`),
//! the statics in view and the effects that are asked for (`requests`), by the store of placed objects too (`mirror`),
//! these also in their Classic form (`frames`), fill a frame (`world`, `frame`), and that is drawn in one pass
//! (`pass`).

pub(crate) mod frame;
mod frames;
pub(crate) mod items;
pub(crate) mod load;
mod mirror;
pub(crate) mod pass;
pub(crate) mod requests;
mod textures;
pub(crate) mod world;

#[cfg(test)]
mod pass_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod world_tests;

use bevy::camera::CameraUpdateSystems;
use bevy::prelude::*;

use crate::prelude::*;
use crate::world::spells::Spells;

pub struct EffectsPlugin {
    pub registered_by: &'static str,
}
impl_tracked_plugin!(EffectsPlugin);

impl Plugin for EffectsPlugin {
    fn build(&self, app: &mut App) {
        log_plugin_build(self);
        app.add_plugins(pass::EffectsPassPlugin { registered_by: "EffectsPlugin" })
            .init_resource::<load::EffectAssetsState>()
            .init_resource::<world::EffectCounts>()
            .init_resource::<requests::ActiveEffects>()
            .init_resource::<mirror::EffectMirror>()
            .insert_resource(Spells::load())
            .add_systems(Update, load::sys_load_effects)
            .add_systems(
                PostUpdate,
                (mirror::sys_mirror_placed_effects, requests::sys_update_requests, world::sys_update_effects)
                    .chain()
                    .after(CameraUpdateSystems)
                    .run_if(in_state(AppState::InGame)),
            );
    }
}
