//! Loading `effects_ec.uddp` once its effects are wanted: while the world shows Enhanced art and the items that an
//! effect alone shows are not to be drawn as painted sprites, or for a requested effect. A start that wants none reads
//! nothing.

use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use bevy::render::render_resource::WgpuFeatures;
use bevy::render::renderer::{RenderDevice, RenderQueue};
use color_eyre::eyre::{self, ensure};
use effect_player::textures::TextureLayers;
use effect_player::variant::LoopingVariant;
use udd_assets::EffectsEcPackage;

use super::items::{EffectItems, load_items};
use super::pass::EffectsDrawReady;
use super::requests::ActiveEffects;
use super::textures::EffectTextures;
use crate::app::background::{Priority, Task, TaskPoll, background_pool};
use crate::content::EffectsEcPathRes;
use crate::prelude::*;
use crate::render::statics::static_source::StaticArtSourceState;
use crate::settings::ClientTextureSource;
use crate::world::effect_request::EffectStyle;

/// The effects of the package, ready to play.
pub(crate) struct EffectAssets {
    /// The requested effects read theirs from it when they are played.
    pub package: Arc<EffectsEcPackage>,
    /// Where the texture arrays hold each texture.
    pub textures: TextureLayers,
    pub placed: PlacedEffectsState,
}

/// What the items of the map play.
#[derive(Default)]
pub(crate) struct PlacedEffects {
    pub items: Arc<EffectItems>,
    /// The simulations of their parts, which run while a copy is in view.
    pub variants: Vec<LoopingVariant>,
}

/// How far the load of [`PlacedEffects`] is. It follows that of the package, and starts only once the items are to play
/// them, so that no requested effect waits for it.
#[derive(Default)]
pub(crate) enum PlacedEffectsState {
    #[default]
    NotAsked,
    Loading(Task<PlacedEffects>),
    Ready(PlacedEffects),
}

impl PlacedEffectsState {
    /// Starts the load from `package`, and takes over what it loaded.
    fn load(&mut self, package: &Arc<EffectsEcPackage>) {
        match self {
            Self::NotAsked => {
                let package = package.clone();
                let job = move || load_placed(&package);
                *self = Self::Loading(background_pool().spawn(Priority::Ahead, "effects of items", job));
            }
            Self::Loading(task) => match task.poll() {
                TaskPoll::Pending => {}
                TaskPoll::Ready(placed) => *self = Self::Ready(placed),
                // The panic has been logged. The items keep their pictures.
                TaskPoll::Failed => *self = Self::Ready(PlacedEffects::default()),
            },
            Self::Ready(_) => {}
        }
    }
}

#[derive(Resource, Default)]
pub(crate) enum EffectAssetsState {
    #[default]
    NotAsked,
    Loading(Task<eyre::Result<(EffectAssets, EffectTextures)>>),
    Ready(EffectAssets),
    /// There is no package.
    Missing,
    /// There is one, but it did not load. The log says why.
    Failed,
}

impl EffectAssetsState {
    /// Whether no effect of the package will play.
    pub fn plays_none(&self) -> bool {
        matches!(self, Self::Missing | Self::Failed)
    }
}

/// What the look of requested effects depends on; `None` until the art source is known.
pub(crate) fn effect_style(settings: &Settings, source_state: &StaticArtSourceState) -> Option<EffectStyle> {
    let enhanced_art = source_state.active_source? == ClientTextureSource::Ec;
    Some(EffectStyle { enhanced_art, sprites: settings.world_rendering.effect_items_as_sprites })
}

/// Whether the effects are to be drawn: over Enhanced art, unless their items are drawn as sprites.
pub(super) fn effects_wanted(settings: &Settings, source_state: &StaticArtSourceState) -> bool {
    source_state.active_source == Some(ClientTextureSource::Ec) && !settings.world_rendering.effect_items_as_sprites
}

/// The effects as the statics ask for them.
#[derive(SystemParam)]
pub(crate) struct PlayableEffects<'w> {
    state: Option<Res<'w, EffectAssetsState>>,
    draw_ready: Option<Res<'w, EffectsDrawReady>>,
}

impl PlayableEffects<'_> {
    /// What the items play, once it is loaded and the pass draws it.
    pub(crate) fn items(&self) -> Option<Arc<EffectItems>> {
        match self.state.as_deref()? {
            EffectAssetsState::Ready(EffectAssets { placed: PlacedEffectsState::Ready(placed), .. })
                if self.draw_ready.as_ref()?.get() => Some(placed.items.clone()),
            _ => None,
        }
    }
}

/// Starts the load when the effects are first wanted, and hands on what it loaded. What is loaded stays.
pub(super) fn sys_load_effects(
    mut commands: Commands,
    mut state: ResMut<EffectAssetsState>,
    settings: Res<Settings>,
    source_state: Res<StaticArtSourceState>,
    requested: Res<ActiveEffects>,
    package_path: Option<Res<EffectsEcPathRes>>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
) {
    match &mut *state {
        EffectAssetsState::NotAsked => {
            let wanted = effects_wanted(&settings, &source_state)
                || effect_style(&settings, &source_state).is_some_and(|style| requested.want_package(style));
            let Some(package_path) = package_path.filter(|_| wanted) else { return };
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
            *state = EffectAssetsState::Failed;
        }
        EffectAssetsState::Ready(EffectAssets { package, placed, .. }) if effects_wanted(&settings, &source_state) => {
            placed.load(package);
        }
        EffectAssetsState::Ready(_) | EffectAssetsState::Missing | EffectAssetsState::Failed => {}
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
    let package = Arc::new(EffectsEcPackage::load(path)?);
    let (layers, uploads) = TextureLayers::load(&package)?;
    let textures = EffectTextures::upload(device, queue, &layers, &uploads);
    let bytes: usize = uploads.iter().flat_map(|upload| &upload.mips).map(|mip| mip.bytes.len()).sum();
    console_logger::one(LogSev::Info, LogAbout::RenderWorldArt, &format!(
        "Particle effects loaded: {} textures, {:.1} MB, {} ms",
        uploads.len(), bytes as f64 / 1e6, start.elapsed().as_millis(),
    ));
    Ok((EffectAssets { package, textures: layers, placed: PlacedEffectsState::default() }, textures))
}

fn load_placed(package: &EffectsEcPackage) -> PlacedEffects {
    let start = Instant::now();
    let (items, variants) = load_items(package);
    console_logger::one(LogSev::Info, LogAbout::RenderWorldArt, &format!(
        "{} effects of {} items made ready, {} ms", variants.len(), items.len(), start.elapsed().as_millis(),
    ));
    PlacedEffects { items: Arc::new(items), variants }
}
