//! The Enhanced client's particle effects, over the tonemapped frame. What an entry of `effects_ec.uddp` plays and how
//! it looks is effect-player's and particle-sim's (`lib/ec-effects`); here the package is loaded once its effects are
//! wanted (`load`), its textures become texture arrays (`textures`), and what a frame shows (`frame`) is drawn in one
//! pass (`pass`).

pub(crate) mod frame;
pub(crate) mod load;
pub(crate) mod pass;
mod textures;

#[cfg(test)]
mod pass_tests;
#[cfg(test)]
mod tests;

use bevy::prelude::*;

use crate::prelude::*;

pub struct EffectsPlugin {
    pub registered_by: &'static str,
}
impl_tracked_plugin!(EffectsPlugin);

impl Plugin for EffectsPlugin {
    fn build(&self, app: &mut App) {
        log_plugin_build(self);
        app.add_plugins(pass::EffectsPassPlugin { registered_by: "EffectsPlugin" })
            .init_resource::<load::EffectAssetsState>()
            .add_systems(Update, load::sys_load_effects);
    }
}
