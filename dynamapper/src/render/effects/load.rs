//! Loading `effects_ec.uddp` once its effects are wanted: while the world shows Enhanced art and the items that an
//! effect alone shows are not to be drawn as painted sprites. A start that wants none reads nothing.

use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use bevy::prelude::*;
use bevy::render::render_resource::WgpuFeatures;
use bevy::render::renderer::{RenderDevice, RenderQueue};
use color_eyre::eyre::{self, ensure};
use effect_player::textures::TextureLayers;
use udd_assets::EffectsEcPackage;

use super::textures::EffectTextures;
use crate::app::background::{Priority, Task, TaskPoll, background_pool};
use crate::content::EffectsEcPathRes;
use crate::prelude::*;
use crate::render::statics::static_source::StaticArtSourceState;
use crate::settings::ClientTextureSource;

/// The effects of the package, ready to play.
#[allow(dead_code)] // Loaded for the drawing of the effects; nothing plays them yet.
pub(crate) struct EffectAssets {
    pub package: Arc<EffectsEcPackage>,
    /// Where the texture arrays hold each texture.
    pub textures: Arc<TextureLayers>,
}

#[derive(Resource, Default)]
pub(crate) enum EffectAssetsState {
    #[default]
    NotAsked,
    Loading(Task<eyre::Result<(EffectAssets, EffectTextures)>>),
    #[allow(dead_code)] // As `EffectAssets`.
    Ready(EffectAssets),
    /// There is no package, or it does not load.
    Missing,
}

/// Starts the load when the effects are first wanted, and hands on what it loaded. What is loaded stays.
pub(super) fn sys_load_effects(
    mut commands: Commands,
    mut state: ResMut<EffectAssetsState>,
    source_state: Res<StaticArtSourceState>,
    package_path: Option<Res<EffectsEcPathRes>>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
) {
    match &mut *state {
        EffectAssetsState::NotAsked => {
            let wanted = source_state.active_source == Some(ClientTextureSource::Ec)
                && !source_state.effect_items_as_sprites;
            let Some(package_path) = package_path.filter(|_| wanted) else {
                return;
            };
            *state = match package_path.0.clone() {
                Some(path) => {
                    let (device, queue) = (device.clone(), queue.clone());
                    let job = move || load_effects(&path, &device, &queue);
                    EffectAssetsState::Loading(background_pool().spawn(Priority::Ahead, "effects package", job))
                }
                None => EffectAssetsState::Missing,
            };
        }
        EffectAssetsState::Loading(task) => {
            let failure = match task.poll() {
                TaskPoll::Pending => return,
                TaskPoll::Ready(Ok((assets, textures))) => {
                    commands.insert_resource(textures);
                    *state = EffectAssetsState::Ready(assets);
                    return;
                }
                TaskPoll::Ready(Err(error)) => format!("{error:#}"),
                TaskPoll::Failed => "the load panicked".to_owned(),
            };
            console_logger::one(LogSev::Error, LogAbout::RenderWorldArt,
                &format!("The particle effects are not drawn: {failure}"));
            *state = EffectAssetsState::Missing;
        }
        EffectAssetsState::Ready(_) | EffectAssetsState::Missing => {}
    }
}

fn load_effects(
    path: &Path,
    device: &RenderDevice,
    queue: &RenderQueue,
) -> eyre::Result<(EffectAssets, EffectTextures)> {
    ensure!(
        device.features().contains(WgpuFeatures::TEXTURE_COMPRESSION_BC),
        "the graphics device cannot read their block-compressed textures"
    );
    let start = Instant::now();
    let package = EffectsEcPackage::load(path)?;
    let (layers, uploads) = TextureLayers::load(&package)?;
    let textures = EffectTextures::upload(device, queue, &layers, &uploads);
    let bytes: usize = uploads.iter().flat_map(|upload| &upload.mips).map(|mip| mip.bytes.len()).sum();
    console_logger::one(LogSev::Info, LogAbout::RenderWorldArt, &format!(
        "Particle effects loaded: {} textures, {:.1} MB, {} ms",
        uploads.len(), bytes as f64 / 1e6, start.elapsed().as_millis(),
    ));
    Ok((EffectAssets { package: Arc::new(package), textures: Arc::new(layers) }, textures))
}
