//! Opt-in local test control. No socket or polling system exists unless the
//! caller supplies DYNAMAPPER_CONTROL_SOCKET. The protocol never executes code.
use crate::world::teleport::teleport_player;
use super::InjectedPointer;
mod effects;
mod input;
mod placed;
mod settings;
use effects::{CastSpell, ControlEffects, EffectPlaces, PlayEffect};
use input::{ControlInput, InputState, PointerButton, inject_control_input, focus_control_context};
use placed::{ControlPlaced, PlaceEffect};
use settings::{ControlSetting, ControlSettings};
use crate::settings::{ClientTextureSource, LandTextureSource};
use crate::render::terrain::{LCMesh, draw_mesh::{LandMeshHandles, PendingTextureBake, settled_land_mesh}};
use crate::render::assets::tile_atlas::{LandUploadTelemetry, TileAtlas};
use crate::render::terrain::coverage::EcTerrainBases;
use crate::app::{app_states::AppState, system_sets::MovementSystems};
use crate::render::scene::RecomputeVisibleChunksEvent;
use crate::render::view::camera::PlayerCamera;
use crate::world::player::Player;
use crate::world::placed::{ClipSecs, LightIntensity, LightSpriteScale, PlacedKind, PlacedObjects};
use crate::world::maps::WorldGeoData;
use crate::render::effects::world::EffectCounts;
use crate::render::mobiles::{draw::MobileDrawProgress, mirror::MobileMirror};
use crate::prelude::*;
use bevy::{input::{InputSystems, keyboard::KeyCode}, prelude::*, render::view::screenshot::{Screenshot, save_to_disk}, window::PrimaryWindow};
use bevy_egui::EguiPreUpdateSet;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{fs, io, os::unix::{fs::{MetadataExt, PermissionsExt}, net::UnixDatagram}, path::{Path, PathBuf}};

const MAX_COMMAND_BYTES: usize = 4096;
const COMMANDS_PER_FRAME: usize = 8;
/// A pending capture is dropped after this long without its file.
const CAPTURE_PENDING_SECONDS: f64 = 30.0;
/// The frame times one reply holds: with up to seven bytes each they fit the 16384 bytes control.py reads.
const FRAME_TIMES_PER_REPLY: usize = 2048;

#[derive(Deserialize)]
#[serde(tag = "command", rename_all = "snake_case", deny_unknown_fields)]
enum ControlCommand {
    Teleport { x: u16, y: u16, z: i16, map: u8 },
    Status {},
    /// The lengths of the frames after the `after`-th (`status.total_frames` counts them), `FRAME_TIMES_PER_REPLY` at
    /// most: asking again from the last one received reads every frame, however seldom the client asks.
    FrameTimes { after: u64 },
    Capture { path: PathBuf },
    Key { key: KeyCode, state: InputState, text: Option<String> },
    Text { text: String },
    Pointer { x: f32, y: f32 },
    Click { x: f32, y: f32, button: PointerButton, state: InputState },
    Scroll { x: f32, y: f32 },
    ResetInput {},
    /// The Shading window's Render Style (preset group) and the World Scene window's Time of Day.
    Preset { style: String, time: String },
    /// The preferences' Art and Land Texture Source.
    Sources { art: ClientTextureSource, land: LandTextureSource },
    /// One whitelisted setting (`settings::ControlSetting`), its value typed by the key.
    Set { key: String, value: Value },
    /// Drops the cached map blocks, as 60 seconds of idling does, and the cached statics chunks, so the statics are
    /// collected again from the land loaded now: a correct cache reports the same `status.art.digest` after it.
    ReloadLand {},
    /// The free camera, a preference, put at `position` in world units: the map's x, the height (4/44 a z unit) and the
    /// map's y. It looks at `look_at`, or along the isometric view turned by `turn` (`free_camera_pose`).
    FreeCameraPose { position: [f32; 3], turn: Option<[f32; 3]>, look_at: Option<[f32; 3]> },
    /// A mobile placed (`world::placed`), standing at the cell `x`, `y` and `z` and facing 0 (north) to 7
    /// (north-west): `body`, on the mount body `mount` (0 for none), held `clip_secs` into its standing clip (0 when
    /// left out), hued `hue` (0 for none; kept, not drawn yet), on the map `map` (the player's when left out). The
    /// mirror draws it while it is near the view (`render::mobiles::mirror`). The reply gives its placed `id`, which
    /// `move` and `remove` take.
    SpawnMobile { x: u16, y: u16, z: i16, body: u16, mount: u16, facing: u8, clip_secs: Option<f32>,
        #[serde(default)] hue: u16, map: Option<u8> },
    /// Every mobile the control channel placed removed, in one batch; the reply says how many.
    ClearMobiles {},
    /// An item placed (`world::placed`): `graphic` at the cell `x`, `y` and `z`, hued `hue` (0 for none), with the
    /// protocol's `flags` byte (0 when left out; 0x80 hidden draws it in `HIDDEN_ITEM_HUE`), on the map `map` (the
    /// player's when left out). The reply gives its `id`.
    PlaceItem { graphic: u16, x: u16, y: u16, z: i16, #[serde(default)] hue: u16, #[serde(default)] flags: u8,
        map: Option<u8> },
    /// A multi placed (`world::placed`): the multi `id` of the definitions (`multis.uddp`) anchored at the cell `x`,
    /// `y` and `z`, every part hued `hue` (0 for none), on the map `map` (the player's when left out). The reply
    /// gives its placed `id`, which `move` and `remove` take.
    PlaceMulti { id: u16, x: u16, y: u16, z: i16, #[serde(default)] hue: u16, map: Option<u8> },
    /// A light placed (`world::placed`): the light.mul light `light_id` at the cell `x`, `y` and `z`, tinted `hue`
    /// (0 for none), `intensity` times as bright (1 when left out), drawn in the light sprite styles as the light
    /// texture `texture` at the scale `scale` (each its light id's, `LightIdSprites.kdl`, when left out), on the map
    /// `map` (the player's when left out). The reply gives its placed `id`, which `move` and `remove` take.
    PlaceLight { light_id: u16, x: u16, y: u16, z: i16, #[serde(default)] hue: u16, intensity: Option<f32>,
        texture: Option<u16>, scale: Option<f32>, map: Option<u8> },
    /// An effect placed (`world::placed`), as a scene file's `effects` row is: on the map `map` (the player's when left
    /// out). The reply gives its placed `id`, which `move` and `remove` take.
    PlaceEffect(PlaceEffect),
    /// The placed object `id`, of any kind and source, moved to the cell `x`, `y` and `z` of the map `map` (its own
    /// when left out): it goes on top of its cell's equals, even where it was.
    Move { id: u64, x: u16, y: u16, z: i16, map: Option<u8> },
    /// The placed object `id` removed, of any kind and source.
    Remove { id: u64 },
    /// Every object the control channel placed removed, its mobiles too; the reply says how many.
    ClearPlaced {},
    /// The scene folder `path` loaded at once, in place of the one loaded (`world::scene_folder`): the reply gives each
    /// map file's objects and base, or its error. Refused in a webmap export.
    LoadScene { path: std::path::PathBuf },
    /// The scene folder unloaded: its objects removed, every base back to `world`.
    UnloadScene {},
    /// An effect played on the player's map as a server asks for it (`world::effect_request`), or held still. The
    /// reply gives its `id`, which `clear_effects` takes, and a `note` when it shows nothing in this style.
    PlayEffect(PlayEffect),
    /// The effects of a spell, as one after the other they are played (`world::spells`).
    CastSpell(CastSpell),
    /// The requested effect `id` taken away, or every one without an `id`, but no placed one; the reply says how many.
    ClearEffects { id: Option<u64> },
}

/// The map `map`, or when it is left out the one the player is on, for the command `command`.
fn map_or_players(map: Option<u8>, player_query: &Query<(&mut Player, &mut Transform)>, command: &str)
    -> Result<u8, String> {
    match map {
        Some(map) => Ok(map),
        None => Ok(player_query.single().map_err(|error| error.to_string())?.0.current_pos
            .ok_or_else(|| format!("{command} needs a map or the player placed on one"))?.m),
    }
}

/// Where the ends of an effect are looked up; an error while the player is on no map.
fn effect_places<'a>(player_query: &Query<(&mut Player, &mut Transform)>, world: &'a WorldGeoData,
    placed: &'a PlacedObjects) -> Result<EffectPlaces<'a>, String> {
    let player = player_query.single().map_err(|error| error.to_string())?.0.current_pos
        .ok_or("an effect needs the player placed on a map")?;
    Ok(EffectPlaces { player, world, placed })
}

/// The free camera's pose at `position`: the isometric view turned by `turn`, the yaw, pitch and roll in degrees about
/// the camera's own axes, in that order and the way its keys turn it, or looking at the point `look_at`.
fn free_camera_pose(position: [f32; 3], turn: Option<[f32; 3]>, look_at: Option<[f32; 3]>)
    -> Result<Transform, String> {
    let given = [Some(position), turn, look_at];
    if !given.iter().flatten().flatten().all(|value| value.is_finite()) {
        return Err("free_camera_pose takes finite numbers".into());
    }
    if turn.is_some() && look_at.is_some() {
        return Err("free_camera_pose takes turn or look_at, not both".into());
    }
    let pose = Transform::from_translation(position.into());
    if let Some(target) = look_at {
        if target == position {
            return Err("free_camera_pose look_at must lie away from the position".into());
        }
        return Ok(pose.looking_at(target.into(), Vec3::Y));
    }
    let mut pose = pose.looking_to(-PlayerCamera::BASE_OFFSET_FROM_PLAYER, Vec3::Y);
    let [yaw, pitch, roll] = turn.unwrap_or_default().map(f32::to_radians);
    pose.rotate_local_y(yaw);
    pose.rotate_local_x(pitch);
    pose.rotate_local_z(roll);
    Ok(pose)
}

/// The last accepted runtime switch (preset, sources, setting or pose): readiness after a switch counts frames from it.
#[derive(Default)]
struct ControlSwitch {
    serial: u64,
    frame: u64,
}

/// The status reply's digests, each kept until what it hashes changes: hashing every collected static instance (tens
/// of milliseconds at the far zooms) or light (2-3 ms each set at zoom 25) on every request would add to the frames a
/// polling client measures.
#[derive(Default)]
struct StatusDigests {
    art: Option<u64>,
    static_lights: Option<u64>,
    light_sprites: Option<u64>,
}

#[derive(Resource)]
struct ControlSocket {
    socket: UnixDatagram,
    path: PathBuf,
    identity: (u64, u64),
}

impl ControlSocket {
    fn bind(path: PathBuf) -> io::Result<Self> {
        if !path.is_absolute() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "control socket path must be absolute"));
        }
        // bind refuses existing files/sockets; never unlink a caller's file.
        let socket = UnixDatagram::bind(&path)?;
        let metadata = fs::symlink_metadata(&path)?;
        let bound = Self { socket, path, identity: (metadata.dev(), metadata.ino()) };
        fs::set_permissions(&bound.path, fs::Permissions::from_mode(0o600))?;
        bound.socket.set_nonblocking(true)?;
        Ok(bound)
    }
}

impl Drop for ControlSocket {
    fn drop(&mut self) {
        if let Ok(metadata) = fs::symlink_metadata(&self.path) {
            if (metadata.dev(), metadata.ino()) == self.identity {
                let _ = fs::remove_file(&self.path);
            }
        }
    }
}

pub struct DevControlPlugin {
    pub registered_by: &'static str,
}
impl_tracked_plugin!(DevControlPlugin);

impl Plugin for DevControlPlugin {
    fn build(&self, app: &mut App) {
        log_plugin_build(self);
        let Some(path) = std::env::var_os("DYNAMAPPER_CONTROL_SOCKET") else { return; };
        let socket = ControlSocket::bind(PathBuf::from(path))
            .unwrap_or_else(|error| panic!("Cannot bind development control socket: {error}"));
        log::info!("Development control socket: {}", socket.path.display());
        // Readiness after a switch includes the render pipelines it makes Bevy compile.
        crate::render::pipeline_readiness::count_waiting_render_pipelines(app);
        app.insert_resource(socket)
            .init_resource::<ControlInput>()
            .init_resource::<InjectedPointer>()
            .add_systems(PreUpdate, inject_control_input.before(InputSystems).run_if(in_state(AppState::InGame)))
            .add_systems(PreUpdate, focus_control_context.after(EguiPreUpdateSet::ProcessInput)
                .before(EguiPreUpdateSet::BeginPass).run_if(in_state(AppState::InGame)))
            .add_systems(Update,
            poll_control.in_set(MovementSystems::MovementActions).run_if(in_state(AppState::InGame)));
    }
}

fn capture_path(path: &Path) -> Result<(), String> {
    if !path.is_absolute() || path.extension().and_then(|v| v.to_str()) != Some("png") {
        return Err("capture requires an absolute .png path".into());
    }
    if path.exists() || path.symlink_metadata().is_ok() {
        return Err("capture destination already exists".into());
    }
    if !path.parent().is_some_and(Path::is_dir) {
        return Err("capture parent directory does not exist".into());
    }
    Ok(())
}

fn poll_control(
    socket: Res<ControlSocket>,
    mut commands: Commands,
    mut player_query: Query<(&mut Player, &mut Transform)>,
    world: Res<WorldGeoData>,
    mut recompute: MessageWriter<RecomputeVisibleChunksEvent>,
    frame_rate: Res<crate::diagnostics::frame_rate::MeasuredFrameRate>,
    atlas: Option<Res<TileAtlas>>,
    uploads: Option<Res<LandUploadTelemetry>>,
    terrain_bases: Option<Res<EcTerrainBases>>,
    view: (Query<(Entity, &Window), With<PrimaryWindow>>,
        Query<&Text, With<crate::ui::overlays::cursor::OverlayCursorInspectText>>,
        Query<(Option<&Mesh3d>, Has<PendingTextureBake>), With<LCMesh>>,
        Option<Res<LandMeshHandles>>, Option<Res<crate::diagnostics::WorldmapRuntimeDiagnostics>>,
        Option<Res<crate::render::assets::land::cache::LandTextureCache>>),
    mut input: ResMut<ControlInput>,
    pointer: Res<InjectedPointer>,
    locals: (Local<Option<(PathBuf, f64)>>, Local<ControlSwitch>, Local<StatusDigests>),
    time: Res<Time<Real>>,
    (mut control_settings, mut control_placed, mut control_effects): (ControlSettings, ControlPlaced, ControlEffects),
    render_state: (
        Option<Res<crate::render::lighting::static_lights::RenderStaticLightInstances>>,
        Option<Res<crate::render::statics::statics_collect::StaticArtCollectDebugState>>,
        Option<Res<crate::render::assets::art::SpriteArtPageAtlas>>,
        Option<Res<crate::render::assets::art::GroundArtPageAtlas>>,
        Option<Res<crate::render::picking::gpu_picking::VisibleStaticPick>>,
        Option<Res<crate::render::picking::terrain_cursor::TerrainCursor>>,
        Option<Res<crate::render::lighting::client_light_sprites::RenderClientLightSprites>>,
        Option<Res<crate::world::z_view::ZViewLimit>>,
        Option<Res<crate::world::caves::CavesRes>>,
        (Option<Res<crate::render::statics::static_batches::RenderStaticInstances>>,
            Option<Res<crate::render::statics::static_batches::RenderStaticLandInstances>>),
        Option<Res<MobileDrawProgress>>, Option<Res<crate::render::assets::art::ArtSpriteLevels>>,
        Option<Res<MobileMirror>>, Option<Res<EffectCounts>>),
) {
    let (static_lights, art_stats, sprite_atlas, ground_atlas, picking, terrain_cursor, light_sprites, z_view,
        caves, static_instances, mobiles, art_levels, mobile_mirror, effects) = render_state;
    let (windows, inspect_text, land_chunks, land_meshes, chunk_sync, land_cache) = view;
    let (mut capture_pending, mut switch, mut digests) = locals;
    if static_instances.0.as_ref().is_none_or(|sprites| sprites.is_changed())
        || static_instances.1.as_ref().is_none_or(|ground| ground.is_changed())
    {
        digests.art = None;
    }
    if static_lights.as_ref().is_none_or(|lights| lights.is_changed()) {
        digests.static_lights = None;
    }
    if light_sprites.as_ref().is_none_or(|sprites| sprites.is_changed()) {
        digests.light_sprites = None;
    }
    if capture_pending.as_ref().is_some_and(|(path, started)|
        path.exists() || time.elapsed_secs_f64() - started > CAPTURE_PENDING_SECONDS) {
        *capture_pending = None;
    }
    let mut buffer = [0u8; MAX_COMMAND_BYTES + 1];
    for _ in 0..COMMANDS_PER_FRAME {
        let (size, peer) = match socket.socket.recv_from(&mut buffer) {
            Ok(value) => value,
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
            Err(error) => { log::warn!("Development control receive failed: {error}"); break; }
        };
        let Some(peer) = peer.as_pathname() else { continue; };
        let result: Result<Value, String> = (|| {
            if size > MAX_COMMAND_BYTES { return Err("command exceeds 4096 bytes".into()); }
            let command: ControlCommand = serde_json::from_slice(&buffer[..size]).map_err(|error| error.to_string())?;
            match command {
                ControlCommand::Teleport { x, y, z, map } => {
                    let (mut player, mut transform) = player_query.single_mut().map_err(|error| error.to_string())?;
                    teleport_player(&mut player, &mut transform, UOVec4::new(x, y, z, map), &world)?;
                    // Same-map teleports also invalidate the previous visible chunks.
                    recompute.write(RecomputeVisibleChunksEvent {});
                    Ok(json!({"ok": true, "position": [x, y, z, map]}))
                }
                ControlCommand::Status {} => {
                    let (player, _) = player_query.single().map_err(|error| error.to_string())?;
                    let position = player.current_pos.map(|p| json!([p.x, p.y, p.z, p.m]));
                    let rendered = player.prev_rendered_pos.map(|p| json!([p.x, p.y, p.z, p.m]));
                    // A land source switch re-bakes every chunk's texture slots; chunks whose textures are still
                    // streaming stay pending too. A chunk drawn with a mesh other than the view's is left from the
                    // views before: a scale handoff still keeps it, or the LOD swap has not reached it yet.
                    let view_mesh = land_meshes.as_ref()
                        .map(|handles| settled_land_mesh(handles, control_settings.zoom()));
                    let (mut unbuilt_chunks, mut pending_bakes, mut stale_mesh_chunks) = (0, 0, 0);
                    for (mesh, pending) in &land_chunks {
                        unbuilt_chunks += usize::from(mesh.is_none());
                        pending_bakes += usize::from(pending);
                        stale_mesh_chunks += usize::from(mesh.zip(view_mesh)
                            .is_some_and(|(mesh, view)| mesh.0.id() != view));
                    }
                    // Spawns and despawns the chunk sync spreads over frames, and a scale handoff in flight.
                    let chunk_sync_pending = chunk_sync.as_ref().is_some_and(|sync| sync.pending_spawns != 0
                        || sync.pending_despawns != 0 || sync.transition_target_scale.is_some());
                    let terrain = atlas.as_ref().zip(uploads.as_ref()).map(|(atlas, uploads)| {
                        let uploads = uploads.snapshot();
                        json!({"metadata_revision": atlas.content_revision,
                            "submitted_metadata_revision": uploads.submitted_metadata_revision,
                            "metadata_pending": atlas.has_pending_uploads() || uploads.pending_ops != 0,
                            "cached_chunks": terrain_bases.as_ref().map(|bases| bases.cached_chunk_count()),
                            "stack_cache": terrain_bases.as_ref().map(|bases| {
                                let (layers, chunks, pages, overflowed) = bases.stack_cache_usage();
                                json!({"layers": layers, "chunks": chunks, "pages": pages,
                                    "overflowed_chunks": overflowed})
                            }),
                            "unbuilt_chunks": unbuilt_chunks, "pending_bakes": pending_bakes,
                            "stale_mesh_chunks": stale_mesh_chunks, "chunk_sync_pending": chunk_sync_pending,
                            // The land page atlas bound (page_atlas.rs): its pages, those resident and its layers;
                            // pending counts its pages still loading and a source switch's atlas, which replaces it
                            // once the view's pages are resident.
                            "land_pages": land_cache.as_ref().and_then(|cache| cache.land_pages.as_ref()
                                .map(|pages| json!({"pages": pages.page_count(),
                                    "resident": pages.resident_page_count(), "layers": pages.layer_count(),
                                    "layer_bytes": pages.layer_bytes(),
                                    "pending": pages.pending_page_count() + cache.incoming_land_pages.as_ref()
                                        .map_or(0, |incoming| incoming.pending_page_count().max(1))}))),
                        })
                    });
                    let uniforms = control_settings.uniforms();
                    let settings = control_settings.settings();
                    // Terrain metadata can settle before sprite pages and
                    // collection retries. Capture clients must wait for both.
                    let land_invalidated_chunks = art_stats.as_ref().map_or(0, |state| state.land_invalidated_chunks);
                    let caves_invalidated_chunks = art_stats.as_ref().map_or(0, |state| state.caves_invalidated_chunks);
                    let placed_invalidated_chunks =
                        art_stats.as_ref().map_or(0, |state| state.placed_invalidated_chunks);
                    let art = art_stats.as_ref().and_then(|state| state.last.as_ref()).map(|stats| json!({
                        "map_id": stats.map_id, "visible_chunks": stats.visible_chunks,
                        "land_invalidated_chunks": land_invalidated_chunks,
                        "caves_invalidated_chunks": caves_invalidated_chunks,
                        "placed_invalidated_chunks": placed_invalidated_chunks,
                        "atlas_misses": stats.atlas_misses, "emitted_instances": stats.emitted_instances,
                        "pending_chunk_builds": stats.pending_chunk_builds,
                        "pending_pages": sprite_atlas.as_ref().map_or(0, |a| a.pending_page_count())
                            + ground_atlas.as_ref().map_or(0, |a| a.pending_page_count()),
                        "level_bytes": art_levels.as_ref().map_or(0, |levels| levels.bytes()),
                        "digest": static_instances.0.as_ref().zip(static_instances.1.as_ref()).map(|(sprites, ground)|
                            format!("{:016x}", *digests.art.get_or_insert_with(|| crate::render::statics::
                                static_batches::static_instances_digest(&sprites.0, &ground.0)))),
                    }));
                    Ok(json!({"ok": true, "position": position, "rendered_position": rendered,
                        "elapsed_seconds": time.elapsed_secs_f64(),
                        "fps": frame_rate.frames_per_second(),
                        "frame_ms": frame_rate.frame_ms(), "total_frames": frame_rate.total_frames(),
                        "longest_frame_ms": frame_rate.longest_frame_ms(),
                        "long_frames": crate::diagnostics::frame_rate::LONG_FRAME_THRESHOLDS.iter()
                            .zip(frame_rate.long_frames())
                            .map(|(threshold, count)| (format!("over_{}ms", threshold.as_millis()), json!(count)))
                            .collect::<serde_json::Map<_, _>>(),
                        "terrain": terrain, "art": art, "placed": control_placed.status(),
                        "scene": control_placed.scene_status(),
                        "picking": picking.as_ref().map(|p| {
                            let (serial, pending, ready, pixel, render_seen, encoded) = p.status();
                            json!({"serial": serial, "pending": pending, "ready": ready, "pixel": pixel,
                                "render_seen_serial": render_seen, "encoded_serial": encoded})
                        }),
                        "terrain_cursor": terrain_cursor.as_ref().map(|cursor| json!({
                            "pointer": cursor.pointer, "hit": cursor.hit.map(|hit| json!({
                                "logical": [hit.logical.x as i32, hit.logical.y as i32, hit.logical.z as i32, hit.logical.m as i32],
                                "graphic": hit.graphic, "world_position": hit.world_position}))})),
                        "render": uniforms.as_ref().map(|state| json!({
                            "preset": state.active_preset, "global_lighting": state.global_lighting,
                            "effects": state.effects, "local_lights": state.local_lights,
                            "land_texture_variation": state.land_texture_variation,
                            "light_cover": state.light_cover, "light_cover_rule": format!("{:?}", state.light_cover_rule()),
                            "player_floor_rule": state.player_floor_rule,
                            "mobile_sharpening": state.mobile_sharpening,
                            "covered_sun": state.covered_sun,
                            "local_light_intensity": state.effects.local_light_intensity,
                            "fog_clouds": state.lighting.fog_clouds, "uniforms_dirty": state.dirty})),
                        "static_lights": static_lights.as_ref().map(|lights| json!({"instances": lights.0.len(),
                            "digest": format!("{:016x}",
                                *digests.static_lights.get_or_insert_with(|| lights.digest()))})),
                        "client_light_sprites": light_sprites.as_ref().map(|sprites| json!({"instances": sprites.instances.len(),
                            "digest": format!("{:016x}",
                                *digests.light_sprites.get_or_insert_with(|| sprites.digest()))})),
                        "z_view": z_view.as_ref().map(|limit| json!({"max_z": limit.0.max_z,
                            "max_ground_z": limit.0.max_ground_z, "hide_roofs": limit.0.hide_roofs,
                            "roof_layer": limit.0.roof_layer,
                            "area_cells": limit.0.area.map(|area| area.len())})),
                        "cave_surroundings": settings.map(|settings| settings.world_rendering.cave_surroundings),
                        "control": control_settings.status().as_object().cloned().map(|mut control| {
                            control.insert("switch_serial".into(), switch.serial.into());
                            control.insert("frames_since_switch".into(),
                                frame_rate.total_frames().saturating_sub(switch.frame).into());
                            control
                        }),
                        "player_cave": caves.as_ref().and_then(|caves| caves.player()).map(|cave| json!({
                            "floor_z": cave.floor_z(), "cells": cave.inside_cells()})),
                        "mobiles": mobiles.as_ref().map(|progress| json!({"mobiles": progress.mobiles,
                            "instances": progress.instances, "waiting_layers": progress.waiting_layers,
                            "dropped": progress.dropped,
                            "mirrored": mobile_mirror.as_ref().map_or(0, |mirror| mirror.len())})),
                        "effects": effects.as_deref(),
                        "input": {"queued_frames": input.queued_frames(), "context_focus_override": input.focused,
                            "pointer": pointer.0.map(|position| [position.x, position.y])},
                        "cursor_inspect": inspect_text.single().ok().map(|text| &text.0),
                        "window": windows.single().ok().map(|(_, window)| json!({
                            "logical_size": [window.width(), window.height()], "scale_factor": window.scale_factor(),
                            "focused": window.focused}))}))
                }
                ControlCommand::FrameTimes { after } => {
                    let (first, lengths) = frame_rate.frame_times_us(after, FRAME_TIMES_PER_REPLY);
                    Ok(json!({"ok": true, "first_frame": first, "frame_us": lengths,
                        "total_frames": frame_rate.total_frames()}))
                }
                ControlCommand::Capture { path } => {
                    capture_path(&path)?;
                    if input.queued_frames() != 0 { return Err("input is still queued; wait for input.queued_frames == 0".into()); }
                    if capture_pending.is_some() { return Err("another capture is pending".into()); }
                    commands.spawn(Screenshot::primary_window()).observe(save_to_disk(path.clone()));
                    *capture_pending = Some((path.clone(), time.elapsed_secs_f64()));
                    Ok(json!({"ok": true, "capture_queued": path}))
                }
                ControlCommand::Preset { style, time } => {
                    let changed = control_settings.set_preset(&style, &time)?;
                    Ok(switched(&mut switch, changed, frame_rate.total_frames(),
                        json!({"preset": format!("{style}.{time}")})))
                }
                ControlCommand::Sources { art, land } => {
                    let changed = control_settings.set_sources(art, land)?;
                    Ok(switched(&mut switch, changed, frame_rate.total_frames(), json!({"art": art, "land": land})))
                }
                ControlCommand::Set { key, value } => {
                    let setting = ControlSetting::parse(&key, value)?;
                    let changed = control_settings.set(setting, &mut recompute)?;
                    Ok(switched(&mut switch, changed, frame_rate.total_frames(), json!({"key": key})))
                }
                ControlCommand::ReloadLand {} => {
                    commands.queue(|world: &mut World| {
                        let mut evicted = 0;
                        if let Some(mut planes) = world.get_resource_mut::<crate::content::MapPlanesRes>() {
                            for plane in planes.0.iter_mut().flatten() {
                                evicted += plane.evict_idle_blocks(std::time::Duration::ZERO);
                            }
                        }
                        if let Some(mut cache) = world.get_resource_mut::<
                            crate::render::statics::static_chunk_cache::StaticChunkRenderCache>() {
                            cache.rebuild_all();
                        }
                        log::info!("Control reload_land: evicted {evicted} map blocks; rebuilding the statics");
                    });
                    Ok(switched(&mut switch, true, frame_rate.total_frames(), json!({"reload_land": true})))
                }
                ControlCommand::FreeCameraPose { position, turn, look_at } => {
                    if !control_settings.settings().is_some_and(|settings| settings.app.window.free_camera) {
                        return Err("free_camera_pose needs the free camera ([window] free_camera)".into());
                    }
                    let pose = free_camera_pose(position, turn, look_at)?;
                    commands.queue(move |world: &mut World| {
                        let mut cameras = world.query_filtered::<&mut Transform, With<PlayerCamera>>();
                        cameras.iter_mut(world).for_each(|mut transform| *transform = pose);
                    });
                    Ok(switched(&mut switch, true, frame_rate.total_frames(), json!({"free_camera_pose": true})))
                }
                ControlCommand::SpawnMobile { x, y, z, body, mount, facing, clip_secs, hue, map } => {
                    let map = map_or_players(map, &player_query, "spawn_mobile")?;
                    let clip_secs = ClipSecs::new(clip_secs.unwrap_or_default());
                    let kind = PlacedKind::Mobile { body, facing, mount, clip_secs };
                    placed::place(control_placed.objects(), placed::control_object(kind, (x, y, z, map), hue, 0))
                }
                ControlCommand::ClearMobiles {} => Ok(placed::clear_mobiles(control_placed.objects())),
                ControlCommand::PlaceItem { graphic, x, y, z, hue, flags, map } => {
                    let map = map_or_players(map, &player_query, "place_item")?;
                    let object = placed::control_object(PlacedKind::Item { graphic }, (x, y, z, map), hue, flags);
                    placed::place(control_placed.objects(), object)
                }
                ControlCommand::PlaceMulti { id, x, y, z, hue, map } => {
                    let map = map_or_players(map, &player_query, "place_multi")?;
                    let object = placed::control_object(PlacedKind::Multi { multi_id: id }, (x, y, z, map), hue, 0);
                    placed::place(control_placed.objects(), object)
                }
                ControlCommand::PlaceLight { light_id, x, y, z, hue, intensity, texture, scale, map } => {
                    let map = map_or_players(map, &player_query, "place_light")?;
                    let intensity = intensity.map_or_else(LightIntensity::default, LightIntensity::new);
                    let scale = scale.map(LightSpriteScale::new);
                    let kind = PlacedKind::Light { light_id, intensity, texture, scale };
                    placed::place(control_placed.objects(), placed::control_object(kind, (x, y, z, map), hue, 0))
                }
                ControlCommand::PlaceEffect(effect) => {
                    let map = map_or_players(effect.map, &player_query, "place_effect")?;
                    placed::place(control_placed.objects(), effect.object(map))
                }
                ControlCommand::Move { id, x, y, z, map } =>
                    placed::move_object(control_placed.objects(), id, (x, y, z, map)),
                ControlCommand::Remove { id } => placed::remove(control_placed.objects(), id),
                ControlCommand::ClearPlaced {} => Ok(placed::clear_placed(control_placed.objects())),
                ControlCommand::LoadScene { path } => control_placed.load_scene(&path),
                ControlCommand::UnloadScene {} => Ok(control_placed.unload_scene()),
                ControlCommand::PlayEffect(effect) => {
                    let places = effect_places(&player_query, &world, control_placed.objects())?;
                    control_effects.play(&effect, &places, control_settings.settings())
                }
                ControlCommand::CastSpell(cast) => {
                    let places = effect_places(&player_query, &world, control_placed.objects())?;
                    control_effects.cast(&cast, &places)
                }
                ControlCommand::ClearEffects { id } => Ok(control_effects.clear(id)),
                command => {
                    let (entity, window) = windows.single().map_err(|error| error.to_string())?;
                    input.enqueue(command, entity, Vec2::new(window.width(), window.height()))?;
                    Ok(json!({"ok": true, "input_queued_frames": input.queued_frames()}))
                }
            }
        })();
        let reply = result.unwrap_or_else(|error| json!({"ok": false, "error": error}));
        if let Err(error) = socket.socket.send_to(reply.to_string().as_bytes(), peer) {
            log::debug!("Development control reply failed: {error}");
        }
    }
}

/// The reply to an accepted switch; a change restarts the frame count readiness waits on.
fn switched(switch: &mut ControlSwitch, changed: bool, frame: u64, applied: Value) -> Value {
    if changed {
        switch.serial += 1;
        switch.frame = frame;
    }
    json!({"ok": true, "changed": changed, "applied": applied, "switch_serial": switch.serial})
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    static NEXT_DIRECTORY: AtomicUsize = AtomicUsize::new(0);

    #[test]
    fn protocol_rejects_unknown_actions_fields_and_coordinate_overflow() {
        for value in [r#"{"command":"execute","code":"bad"}"#, r#"{"command":"status","extra":true}"#,
            r#"{"command":"key","key":"F2","state":"repeat"}"#,
            r#"{"command":"key","key":"BadKey","state":"tap"}"#,
            r#"{"command":"click","x":1,"y":1,"button":"bad","state":"tap"}"#,
            r#"{"command":"teleport","x":65536,"y":561,"z":0,"map":0}"#] {
            assert!(serde_json::from_str::<ControlCommand>(value).is_err(), "{value}");
        }
        assert!(matches!(serde_json::from_str::<ControlCommand>(r#"{"command":"teleport","x":2518,"y":561,"z":0,"map":0}"#).unwrap(), ControlCommand::Teleport { x: 2518, y: 561, .. }));
    }

    /// `spawn_mobile` takes the fields the regression harness sends, and a hue and a map besides; the store checks
    /// the body, facing and clip time (`placed::tests`), the mirror draws it held at its clip time (`mirror::tests`).
    #[test]
    fn spawn_mobile_is_typed_and_may_add_a_hue_and_a_map() {
        for value in [r#"{"command":"spawn_mobile","x":1,"y":2,"z":0,"body":9,"mount":0}"#,
            r#"{"command":"spawn_mobile","x":1,"y":2,"z":40000,"body":9,"mount":0,"facing":0}"#,
            r#"{"command":"spawn_mobile","x":1,"y":2,"z":0,"body":9,"mount":0,"facing":0,"clip_secs":"late"}"#,
            r#"{"command":"spawn_mobile","x":1,"y":2,"z":0,"body":9,"mount":0,"facing":0,"flags":1}"#,
            r#"{"command":"clear_mobiles","all":true}"#] {
            assert!(serde_json::from_str::<ControlCommand>(value).is_err(), "{value}");
        }
        let ControlCommand::SpawnMobile { x, y, z, body, mount, facing, clip_secs, hue, map } =
            serde_json::from_str::<ControlCommand>(
                r#"{"command":"spawn_mobile","x":1409,"y":1596,"z":30,"body":12,"mount":0,"facing":3}"#).unwrap()
        else { panic!("spawn_mobile") };
        assert_eq!((x, y, z, body, mount, facing, clip_secs, hue, map), (1409, 1596, 30, 12, 0, 3, None, 0, None));
        let posed = concat!(r#"{"command":"spawn_mobile","x":1,"y":2,"z":0,"body":9,"mount":200,"facing":5,"#,
            r#""clip_secs":0.35,"hue":33,"map":1}"#);
        let ControlCommand::SpawnMobile { mount, clip_secs, hue, map, .. } =
            serde_json::from_str::<ControlCommand>(posed).unwrap()
        else { panic!("spawn_mobile") };
        assert_eq!((mount, clip_secs, hue, map), (200, Some(0.35), 33, Some(1)));
    }

    #[test]
    fn free_camera_pose_turns_the_isometric_view_or_looks_at_a_point() {
        const EYE: [f32; 3] = [1409.5, 20.0, 1596.5];
        const CLOSE: f32 = 1e-5;
        let ControlCommand::FreeCameraPose { position, turn, look_at } = serde_json::from_str::<ControlCommand>(
            r#"{"command":"free_camera_pose","position":[1409.5,20,1596.5],"turn":[90,0,0]}"#).unwrap()
        else { panic!("free_camera_pose") };
        assert_eq!((position, turn, look_at), (EYE, Some([90.0, 0.0, 0.0]), None));

        let still = free_camera_pose(EYE, None, None).unwrap();
        assert_eq!(still.translation, Vec3::from(EYE));
        assert!(still.forward().abs_diff_eq(Vec3::NEG_ONE.normalize(), CLOSE));
        // A quarter turn to the left faces what was at the left; pitching up lifts the view.
        let left = free_camera_pose(EYE, turn, None).unwrap();
        assert!(left.forward().abs_diff_eq(*still.left(), CLOSE) && left.up().abs_diff_eq(*still.up(), CLOSE));
        assert!(free_camera_pose(EYE, Some([0.0, 20.0, 0.0]), None).unwrap().forward().y > still.forward().y);
        let aimed = free_camera_pose(EYE, None, Some([1409.5, 20.0, 1600.0])).unwrap();
        assert!(aimed.forward().abs_diff_eq(Vec3::Z, CLOSE));

        for (turn, look_at) in [(Some([0.0; 3]), Some([0.0; 3])), (None, Some(EYE)), (Some([f32::INFINITY, 0.0, 0.0]), None)] {
            assert!(free_camera_pose(EYE, turn, look_at).is_err(), "{turn:?} {look_at:?}");
        }
        assert!(serde_json::from_str::<ControlCommand>(r#"{"command":"free_camera_pose","turn":[0,0,0]}"#).is_err());
    }

    #[test]
    fn placed_object_commands_are_typed_and_refuse_unknown_fields() {
        for value in [r#"{"command":"place_item","graphic":3821,"x":1,"y":2}"#,
            r#"{"command":"place_item","graphic":3821,"x":1,"y":2,"z":0,"amount":5}"#,
            r#"{"command":"place_item","graphic":70000,"x":1,"y":2,"z":0}"#,
            r#"{"command":"place_item","graphic":3821,"x":1,"y":2,"z":0,"flags":256}"#,
            r#"{"command":"place_multi","id":100,"x":1,"y":2}"#,
            r#"{"command":"place_multi","id":70000,"x":1,"y":2,"z":0}"#,
            r#"{"command":"place_multi","id":100,"x":1,"y":2,"z":0,"flags":0}"#,
            r#"{"command":"place_light","light_id":1,"x":1,"y":2}"#,
            r#"{"command":"place_light","light_id":1,"x":1,"y":2,"z":0,"flags":0}"#,
            r#"{"command":"place_light","light_id":1,"x":1,"y":2,"z":0,"intensity":"bright"}"#,
            r#"{"command":"place_light","light_id":1,"x":1,"y":2,"z":0,"texture":-1}"#,
            r#"{"command":"place_effect","effect":1,"x":1,"y":2}"#,
            r#"{"command":"place_effect","effect":1,"x":1,"y":2,"z":0,"speed":7}"#,
            r#"{"command":"place_effect","effect":1,"x":1,"y":2,"z":0,"parteffect":70000}"#,
            r#"{"command":"place_effect","effect":1,"x":1,"y":2,"z":0,"flight":{"x":3,"y":2,"z":0}}"#,
            r#"{"command":"place_effect","effect":1,"x":1,"y":2,"z":0,"flight":{"x":3,"y":2,"z":0,"speed":7,"hue":2}}"#,
            r#"{"command":"move","id":4294967296,"x":1,"y":2}"#, r#"{"command":"move","x":1,"y":2,"z":0}"#,
            r#"{"command":"remove","id":-1}"#, r#"{"command":"remove","id":1,"all":true}"#,
            r#"{"command":"clear_placed","source":"scene"}"#, r#"{"command":"load_scene"}"#,
            r#"{"command":"load_scene","path":"a","base":"land"}"#, r#"{"command":"unload_scene","path":"a"}"#] {
            assert!(serde_json::from_str::<ControlCommand>(value).is_err(), "{value}");
        }
        let ControlCommand::PlaceItem { graphic, x, y, z, hue, flags, map } = serde_json::from_str::<ControlCommand>(
            r#"{"command":"place_item","graphic":3821,"x":2111,"y":790,"z":-5}"#).unwrap()
        else { panic!("place_item") };
        assert_eq!((graphic, x, y, z, hue, flags, map), (3821, 2111, 790, -5, 0, 0, None));
        let ControlCommand::PlaceItem { hue, flags, map, .. } = serde_json::from_str::<ControlCommand>(
            r#"{"command":"place_item","graphic":3821,"x":1,"y":2,"z":0,"hue":33,"flags":128,"map":1}"#).unwrap()
        else { panic!("place_item") };
        assert_eq!((hue, flags, map), (33, 128, Some(1)));
        assert!(matches!(serde_json::from_str::<ControlCommand>(
            r#"{"command":"place_multi","id":100,"x":1430,"y":1700,"z":0}"#).unwrap(),
            ControlCommand::PlaceMulti { id: 100, x: 1430, y: 1700, z: 0, hue: 0, map: None }));
        assert!(matches!(serde_json::from_str::<ControlCommand>(
            r#"{"command":"place_multi","id":100,"x":1,"y":2,"z":-5,"hue":33,"map":1}"#).unwrap(),
            ControlCommand::PlaceMulti { id: 100, x: 1, y: 2, z: -5, hue: 33, map: Some(1) }));
        assert!(matches!(serde_json::from_str::<ControlCommand>(
            r#"{"command":"place_light","light_id":2,"x":1430,"y":1700,"z":0}"#).unwrap(),
            ControlCommand::PlaceLight { light_id: 2, x: 1430, y: 1700, z: 0, hue: 0, intensity: None, texture: None,
                scale: None, map: None }));
        let ControlCommand::PlaceLight { hue, intensity, texture, scale, map, .. } = serde_json::from_str(concat!(
            r#"{"command":"place_light","light_id":29,"x":1,"y":2,"z":0,"hue":33,"intensity":2,"texture":25,"#,
            r#""scale":1.5,"map":1}"#)).unwrap()
        else { panic!("place_light") };
        assert_eq!((hue, intensity, texture, scale, map), (33, Some(2.0), Some(25), Some(1.5), Some(1)));
        for (value, map) in [(r#"{"command":"place_effect","effect":1,"x":1,"y":2,"z":0}"#, None),
            (r#"{"command":"place_effect","parteffect":5005,"x":1,"y":2,"z":0,"every":5,"map":1}"#, Some(1))] {
            assert!(matches!(serde_json::from_str::<ControlCommand>(value).unwrap(),
                ControlCommand::PlaceEffect(effect) if effect.map == map), "{value}");
        }
        assert!(matches!(serde_json::from_str::<ControlCommand>(
            r#"{"command":"move","id":4294967296,"x":1,"y":2,"z":3}"#).unwrap(),
            ControlCommand::Move { id: 4294967296, x: 1, y: 2, z: 3, map: None }));
        assert!(matches!(serde_json::from_str::<ControlCommand>(r#"{"command":"remove","id":4294967297}"#).unwrap(),
            ControlCommand::Remove { id: 4294967297 }));
        assert!(matches!(serde_json::from_str::<ControlCommand>(r#"{"command":"clear_placed"}"#).unwrap(),
            ControlCommand::ClearPlaced {}));
        let ControlCommand::LoadScene { path } =
            serde_json::from_str::<ControlCommand>(r#"{"command":"load_scene","path":"scenes/bank"}"#).unwrap()
        else { panic!("load_scene") };
        assert_eq!(path, std::path::Path::new("scenes/bank"));
        assert!(matches!(serde_json::from_str::<ControlCommand>(r#"{"command":"unload_scene"}"#).unwrap(),
            ControlCommand::UnloadScene {}));
    }

    /// The largest reply of frame times, each a hitch of 0.9999 s, fits what control.py reads.
    #[test]
    fn a_full_reply_of_frame_times_fits_the_client_buffer() {
        const CLIENT_BYTES: usize = 16384;
        let reply = json!({"ok": true, "first_frame": u64::MAX, "frame_us": vec![999_999; FRAME_TIMES_PER_REPLY],
            "total_frames": u64::MAX});
        assert!(reply.to_string().len() <= CLIENT_BYTES);
        assert!(matches!(serde_json::from_str::<ControlCommand>(r#"{"command":"frame_times","after":7}"#).unwrap(),
            ControlCommand::FrameTimes { after: 7 }));
        assert!(serde_json::from_str::<ControlCommand>(r#"{"command":"frame_times"}"#).is_err());
    }

    #[test]
    fn switch_commands_are_typed_and_refuse_missing_extra_and_unknown_values() {
        for value in [r#"{"command":"preset","style":"kr"}"#,
            r#"{"command":"preset","style":"kr","time":"night","save":true}"#,
            r#"{"command":"sources","art":"kr","land":"ec"}"#, r#"{"command":"sources","art":"cc"}"#,
            r#"{"command":"sources","art":"cc","land":"uop"}"#, r#"{"command":"set","key":"caves"}"#,
            r#"{"command":"set","key":"caves","value":"black","persist":true}"#] {
            assert!(serde_json::from_str::<ControlCommand>(value).is_err(), "{value}");
        }
        assert!(matches!(serde_json::from_str::<ControlCommand>(r#"{"command":"sources","art":"cc","land":"kr"}"#)
            .unwrap(), ControlCommand::Sources { art: ClientTextureSource::Cc, land: LandTextureSource::Kr }));
        let ControlCommand::Set { key, value } = serde_json::from_str::<ControlCommand>(
            r#"{"command":"set","key":"show_only_player_floor","value":true}"#).unwrap() else { panic!("set") };
        assert_eq!(ControlSetting::parse(&key, value).unwrap(), ControlSetting::ShowOnlyPlayerFloor(true));
        let ControlCommand::Preset { style, time } = serde_json::from_str::<ControlCommand>(
            r#"{"command":"preset","style":"painterly","time":"cave"}"#).unwrap() else { panic!("preset") };
        assert_eq!((style.as_str(), time.as_str()), ("painterly", "cave"));
    }

    #[test]
    fn only_a_change_restarts_the_switch_frame_count() {
        let mut switch = ControlSwitch::default();
        let reply = switched(&mut switch, false, 10, json!({}));
        assert_eq!((switch.serial, switch.frame, reply["changed"].as_bool()), (0, 0, Some(false)));
        let reply = switched(&mut switch, true, 12, json!({}));
        assert_eq!((switch.serial, switch.frame, reply["switch_serial"].as_u64()), (1, 12, Some(1)));
    }

    #[test]
    fn socket_is_private_refuses_existing_paths_and_cleans_only_its_own_inode() {
        let root = std::env::temp_dir().join(format!("dynamapper-control-{}-{}", std::process::id(), NEXT_DIRECTORY.fetch_add(1, Ordering::Relaxed)));
        fs::create_dir(&root).unwrap();
        let path = root.join("control.sock");
        let server = ControlSocket::bind(path.clone()).unwrap();
        assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        assert!(ControlSocket::bind(path.clone()).is_err());
        let client_path = root.join("client.sock");
        let client = UnixDatagram::bind(&client_path).unwrap();
        client.send_to(b"status", &path).unwrap();
        let mut buffer = [0u8; 16];
        assert_eq!(server.socket.recv_from(&mut buffer).unwrap().0, 6);
        fs::remove_file(&path).unwrap();
        fs::write(&path, "replacement").unwrap();
        drop(server);
        assert_eq!(fs::read_to_string(&path).unwrap(), "replacement");
        assert!(ControlSocket::bind(path.clone()).is_err());
        fs::remove_file(&path).unwrap();
        drop(ControlSocket::bind(path.clone()).unwrap());
        assert!(!path.exists());
        drop(client);
        fs::remove_file(client_path).unwrap();
        fs::remove_dir(root).unwrap();
    }

    #[test]
    fn capture_refuses_existing_files_symlinks_and_invalid_destinations() {
        let root = std::env::temp_dir().join(format!("dynamapper-capture-{}-{}", std::process::id(), NEXT_DIRECTORY.fetch_add(1, Ordering::Relaxed)));
        fs::create_dir(&root).unwrap();
        let path = root.join("reference.png");
        fs::write(&path, "reference").unwrap();
        assert!(capture_path(&path).is_err());
        let link = root.join("alias.png");
        std::os::unix::fs::symlink(&path, &link).unwrap();
        assert!(capture_path(&link).is_err());
        assert!(capture_path(Path::new("relative.png")).is_err());
        assert!(capture_path(&root.join("missing/capture.png")).is_err());
        assert!(capture_path(&root.join("capture.jpg")).is_err());
        assert!(capture_path(&root.join("new.png")).is_ok());
        assert_eq!(fs::read_to_string(&path).unwrap(), "reference");
        fs::remove_file(link).unwrap();
        fs::remove_file(path).unwrap();
        fs::remove_dir(root).unwrap();
    }
}
